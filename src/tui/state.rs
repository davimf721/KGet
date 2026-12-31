//! TUI model: the job list built from [`JobEvent`]s, the UI state, and the
//! key handling that turns input into [`Action`]s.
//!
//! Nothing here touches the terminal or the job source, so the reducer and
//! the key map are unit tested directly.

use kget::events::{JsonEvent, TorrentStats};
use kget::jobs::{DownloadState, JobEvent, JobId, JobInfo};
use kget::queue::{EntryStatus, HistoryEntry, HistoryQuery};
use kget::when_done::WhenDoneStatus;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::collections::VecDeque;

/// Samples kept for the aggregate speed sparkline.
pub const SPEED_SAMPLES: usize = 120;

/// Maximum history entries loaded at once.
pub const HISTORY_LIMIT: usize = 500;

/// One file of a torrent job.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FileRow {
    pub name: String,
    pub size: u64,
    pub downloaded: u64,
    /// `Some(false)` when excluded by `--select` / `--select-glob`
    pub selected: Option<bool>,
}

/// One job of the queue.
#[derive(Debug, Clone, PartialEq)]
pub struct JobRow {
    pub id: JobId,
    pub url: String,
    pub name: String,
    pub protocol: String,
    pub advanced: bool,
    pub state: DownloadState,
    pub bytes: u64,
    pub total: Option<u64>,
    pub percent: Option<f64>,
    pub speed_bps: u64,
    pub eta_secs: Option<u64>,
    /// Requested output (file or folder)
    pub output: Option<String>,
    /// Where the data was saved
    pub path: Option<String>,
    pub error: Option<String>,
    /// Latest status message from the engine
    pub status: Option<String>,
    pub files: Vec<FileRow>,
    pub torrent: Option<TorrentStats>,
    /// Start time set by the daemon (`kget queue add --at`), Unix seconds
    pub scheduled_at: Option<u64>,
}

impl JobRow {
    pub fn from_info(info: &JobInfo) -> Self {
        Self {
            id: info.id,
            url: info.job.url.clone(),
            name: display_name(&info.job.url),
            protocol: info.protocol.as_str().to_string(),
            advanced: info.job.advanced,
            state: info.state,
            bytes: info.progress.bytes,
            total: info.progress.total,
            percent: info.progress.percent,
            speed_bps: info.progress.speed_bps,
            eta_secs: info.progress.eta_secs,
            output: info.job.output.clone(),
            path: info.path.clone(),
            error: info.error.clone(),
            status: None,
            files: Vec::new(),
            torrent: info.progress.torrent.clone(),
            scheduled_at: info.scheduled_at,
        }
    }

    /// Start time of a job still waiting for it (`now` in Unix seconds).
    pub fn starts_at(&self, now: u64) -> Option<u64> {
        self.scheduled_at
            .filter(|&at| self.state == DownloadState::Queued && at > now)
    }

    /// State shown to the user: `scheduled` while the job waits for its
    /// start time, like `kget queue list`.
    pub fn state_label(&self, now: u64) -> &'static str {
        match self.starts_at(now) {
            Some(_) => "scheduled",
            None => self.state.as_str(),
        }
    }

    /// Path to open or reveal: the saved file, else the output.
    pub fn open_target(&self) -> Option<String> {
        self.path.clone().or_else(|| self.output.clone())
    }
}

/// Short name for a URL or magnet link.
pub fn display_name(url: &str) -> String {
    if url.to_ascii_lowercase().starts_with("magnet:") {
        if let Some(dn) = url
            .split(['?', '&'])
            .find_map(|kv| kv.strip_prefix("dn="))
            .filter(|dn| !dn.is_empty())
        {
            let dn = dn.replace('+', " ");
            return urlencoding::decode(&dn)
                .map(|c| c.into_owned())
                .unwrap_or(dn);
        }
        return "magnet link".into();
    }
    match kget::utils::get_filename_from_url_or_default(url, "") {
        n if !n.is_empty() => n,
        _ => kget::queue::redact_url(url),
    }
}

/// `url` for a line on the screen, without its credentials (as in the history).
pub fn shown_url(url: &str) -> String {
    match (url::Url::parse(url), url.split_once("://")) {
        (Err(_), Some((scheme, rest))) => {
            let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
            // `host:99999/a@b`: the `@` belongs to the path.
            let port = host.rsplit_once(':').map(|(_, port)| port);
            let in_path = port.is_some_and(|p| p.bytes().all(|b| b.is_ascii_digit()));
            let rest = match host.rsplit_once('@') {
                Some((user, _)) => &rest[user.len() + 1..],
                None if in_path => rest,
                None => rest.rsplit('@').next().unwrap_or(rest),
            };
            format!("{scheme}://{rest}")
        }
        _ => kget::queue::redact_url(url),
    }
}

/// A pattern typed in the URL box, waiting for an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatternPrompt {
    /// As typed
    pub text: String,
    /// How many links it stands for, with the first and the last one, or why
    /// it cannot be expanded
    pub links: Result<(usize, String, String), String>,
}

impl PatternPrompt {
    /// `None` when `text` is one plain link.
    fn new(text: &str) -> Option<Self> {
        let links = match kget::runner::expand_url_patterns(text) {
            Ok(urls) if urls.len() == 1 && urls[0] == text => return None,
            Ok(urls) => Ok((
                urls.len(),
                urls.first().map(|u| shown_url(u)).unwrap_or_default(),
                urls.last().map(|u| shown_url(u)).unwrap_or_default(),
            )),
            Err(e) => Err(e),
        };
        Some(Self {
            text: text.to_string(),
            links,
        })
    }
}

/// The contents of a ZIP, on screen while the mode is [`Mode::Zip`].
#[derive(Debug, Clone)]
pub struct ZipView {
    pub title: String,
    pub state: ZipState,
    pub scroll: usize,
    /// Text of the URL box it was opened from, to go back to
    back: Option<String>,
}

#[derive(Debug, Clone)]
pub enum ZipState {
    Loading,
    Ready(Vec<kget::ZipEntryInfo>),
    Failed(String),
}

/// Top-level view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Queue,
    History,
}

/// Pane receiving the arrow keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    /// Queue list (Queue tab) or history list (History tab)
    List,
    /// Detail pane (Queue tab): scrolls the file list
    Detail,
}

/// Modal input state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    Normal,
    /// Typing a URL to add
    AddUrl(String),
    /// The URL typed is a pattern: add all its links?
    Pattern(PatternPrompt),
    /// Showing [`App::zip`]
    Zip,
    /// Typing a history search
    Search(String),
    Help,
    /// `q` with active downloads: waiting for confirmation
    ConfirmQuit,
}

/// Something the event loop must do against the job source or the system.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Submit(String),
    /// Queue every link of a pattern
    SubmitPattern(String),
    /// List the ZIP at this URL or path into [`App::zip`]
    PreviewZip(String),
    /// The ZIP list was closed
    ClosePreview,
    Pause(JobId),
    Resume(JobId),
    Cancel(JobId),
    Remove(JobId),
    /// Download a history entry's URL again
    Redownload(String),
    /// Reveal this path in the file manager
    Reveal(String),
    /// Reload the history list
    LoadHistory,
    Quit,
}

/// The whole UI model.
#[derive(Debug, Clone)]
pub struct App {
    pub source_label: String,
    pub jobs: Vec<JobRow>,
    pub tab: Tab,
    pub focus: Focus,
    pub mode: Mode,
    /// Selected row in the queue
    pub selected: usize,
    /// Scroll offset of the detail pane's file list
    pub detail_scroll: usize,
    pub history: Vec<HistoryEntry>,
    pub history_selected: usize,
    pub history_search: String,
    pub history_status: Option<EntryStatus>,
    /// Aggregate download speed, oldest first
    pub speed: VecDeque<u64>,
    /// One-line message in the footer (errors, confirmations)
    pub message: Option<String>,
    /// An event mentioned a job missing from `jobs`
    pub needs_sync: bool,
    /// The daemon's when-done action, when one is set
    pub when_done: Option<WhenDoneStatus>,
    /// The jobs belong to a daemon: they keep going when the window quits
    pub daemon: bool,
    /// The ZIP contents shown in [`Mode::Zip`]
    pub zip: Option<ZipView>,
    /// Links of a pattern not queued yet
    pub adding: usize,
}

impl App {
    pub fn new(source_label: impl Into<String>) -> Self {
        Self {
            source_label: source_label.into(),
            jobs: Vec::new(),
            tab: Tab::Queue,
            focus: Focus::List,
            mode: Mode::Normal,
            selected: 0,
            detail_scroll: 0,
            history: Vec::new(),
            history_selected: 0,
            history_search: String::new(),
            history_status: None,
            speed: VecDeque::with_capacity(SPEED_SAMPLES),
            message: None,
            needs_sync: false,
            when_done: None,
            daemon: false,
            zip: None,
            adding: 0,
        }
    }

    // ------------------------------------------------------------------
    // Reducer
    // ------------------------------------------------------------------

    /// Replace the job list with snapshots (start-up, unknown job ids),
    /// keeping what only events carry (status, files).
    pub fn sync(&mut self, infos: &[JobInfo]) {
        let mut rows: Vec<JobRow> = infos.iter().map(JobRow::from_info).collect();
        for row in &mut rows {
            if let Some(old) = self.jobs.iter().find(|j| j.id == row.id) {
                row.status = old.status.clone();
                row.files = old.files.clone();
                // Not of an earlier run: a job that runs again has no file
                // yet (a live stream that was paused and resumed).
                let again = matches!(row.state, DownloadState::Queued | DownloadState::Running);
                if !again {
                    row.path = row.path.clone().or_else(|| old.path.clone());
                }
                row.torrent = row.torrent.clone().or_else(|| old.torrent.clone());
            }
        }
        self.jobs = rows;
        self.needs_sync = false;
        self.clamp_selection();
    }

    /// Apply one job event to the model.
    pub fn apply(&mut self, event: JobEvent) {
        let id = event.id();
        if let JobEvent::Removed { .. } = event {
            self.jobs.retain(|j| j.id != id);
            self.clamp_selection();
            return;
        }
        let Some(row) = self.jobs.iter_mut().find(|j| j.id == id) else {
            self.needs_sync = true;
            return;
        };
        match event {
            JobEvent::State { state, error, .. } => {
                row.state = state;
                if state == DownloadState::Running {
                    row.error = None;
                    row.speed_bps = 0;
                    // Of an earlier run, if the job was resumed: the file,
                    // and its name, which the row had taken.
                    if row.path.take().is_some() {
                        row.name = display_name(&row.url);
                    }
                }
                if state.is_finished() {
                    row.speed_bps = 0;
                    row.eta_secs = None;
                }
                if state == DownloadState::Completed {
                    row.percent = Some(100.0);
                }
                if error.is_some() {
                    row.error = error;
                }
            }
            JobEvent::Download { event, .. } => apply_download(row, event),
            JobEvent::Removed { .. } => {}
        }
    }

    /// Record one sample of the aggregate speed (call about once a second).
    pub fn sample_speed(&mut self) {
        let total: u64 = self
            .jobs
            .iter()
            .filter(|j| j.state.is_active())
            .map(|j| j.speed_bps)
            .sum();
        if self.speed.len() == SPEED_SAMPLES {
            self.speed.pop_front();
        }
        self.speed.push_back(total);
    }

    /// Current aggregate download speed.
    pub fn total_speed(&self) -> u64 {
        self.jobs
            .iter()
            .filter(|j| j.state.is_active())
            .map(|j| j.speed_bps)
            .sum()
    }

    /// Jobs running or waiting for a slot; a job waiting for its start time
    /// is not counted.
    pub fn active_count(&self) -> usize {
        let now = unix_now();
        self.jobs
            .iter()
            .filter(|j| !j.state.is_finished() && j.starts_at(now).is_none())
            .count()
    }

    /// Jobs a quit would pause: every unfinished one, scheduled included,
    /// unless the jobs belong to a daemon, which keeps them going.
    pub fn paused_on_quit(&self) -> usize {
        if self.daemon {
            return 0;
        }
        self.jobs.iter().filter(|j| !j.state.is_finished()).count()
    }

    pub fn selected_job(&self) -> Option<&JobRow> {
        self.jobs.get(self.selected)
    }

    pub fn selected_history(&self) -> Option<&HistoryEntry> {
        self.history.get(self.history_selected)
    }

    pub fn set_history(&mut self, entries: Vec<HistoryEntry>) {
        self.history = entries;
        self.history_selected = self
            .history_selected
            .min(self.history.len().saturating_sub(1));
    }

    /// The history query for the current search and status filter.
    pub fn history_query(&self) -> HistoryQuery {
        let mut q = HistoryQuery::new().limit(HISTORY_LIMIT);
        if !self.history_search.trim().is_empty() {
            q = q.search(self.history_search.trim());
        }
        if let Some(s) = &self.history_status {
            q = q.status(s.clone());
        }
        q
    }

    fn clamp_selection(&mut self) {
        self.selected = self.selected.min(self.jobs.len().saturating_sub(1));
    }

    // ------------------------------------------------------------------
    // Input
    // ------------------------------------------------------------------

    /// Handle a key press; returns the actions to run.
    pub fn on_key(&mut self, key: KeyEvent) -> Vec<Action> {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            return vec![Action::Quit];
        }
        match self.mode.clone() {
            Mode::Zip => self.on_zip_key(key.code),
            Mode::Pattern(prompt) => {
                self.mode = Mode::Normal;
                match key.code {
                    KeyCode::Enter | KeyCode::Char('y') if prompt.links.is_ok() => {
                        vec![Action::SubmitPattern(prompt.text)]
                    }
                    KeyCode::Char('t') => vec![Action::Submit(prompt.text)],
                    KeyCode::Esc | KeyCode::Char('n') => {
                        self.mode = Mode::AddUrl(prompt.text);
                        Vec::new()
                    }
                    _ => {
                        self.mode = Mode::Pattern(prompt);
                        Vec::new()
                    }
                }
            }
            Mode::Help => {
                self.mode = Mode::Normal;
                Vec::new()
            }
            Mode::ConfirmQuit => match key.code {
                KeyCode::Char('q') | KeyCode::Char('y') | KeyCode::Enter => vec![Action::Quit],
                _ => {
                    self.mode = Mode::Normal;
                    self.message = None;
                    Vec::new()
                }
            },
            Mode::AddUrl(mut text) => match key.code {
                KeyCode::Esc => {
                    self.mode = Mode::Normal;
                    Vec::new()
                }
                KeyCode::Enter => {
                    self.mode = Mode::Normal;
                    let url = text.trim().to_string();
                    if url.is_empty() {
                        Vec::new()
                    } else if let Some(prompt) = PatternPrompt::new(&url) {
                        self.mode = Mode::Pattern(prompt);
                        Vec::new()
                    } else {
                        vec![Action::Submit(url)]
                    }
                }
                KeyCode::Tab => {
                    let target = text.trim().to_string();
                    self.open_zip(target, Some(text))
                }
                KeyCode::Backspace => {
                    text.pop();
                    self.mode = Mode::AddUrl(text);
                    Vec::new()
                }
                KeyCode::Char(c) => {
                    text.push(c);
                    self.mode = Mode::AddUrl(text);
                    Vec::new()
                }
                _ => Vec::new(),
            },
            Mode::Search(mut text) => match key.code {
                KeyCode::Esc => {
                    self.mode = Mode::Normal;
                    Vec::new()
                }
                KeyCode::Enter => {
                    self.mode = Mode::Normal;
                    self.history_search = text;
                    self.history_selected = 0;
                    vec![Action::LoadHistory]
                }
                KeyCode::Backspace => {
                    text.pop();
                    self.mode = Mode::Search(text);
                    Vec::new()
                }
                KeyCode::Char(c) => {
                    text.push(c);
                    self.mode = Mode::Search(text);
                    Vec::new()
                }
                _ => Vec::new(),
            },
            Mode::Normal => self.on_normal_key(key),
        }
    }

    /// Paste (bracketed paste) into the input box.
    pub fn on_paste(&mut self, text: &str) {
        let clean: String = text.chars().filter(|c| !c.is_control()).collect();
        match &mut self.mode {
            Mode::AddUrl(t) | Mode::Search(t) => t.push_str(&clean),
            Mode::Normal => self.mode = Mode::AddUrl(clean),
            _ => {}
        }
    }

    /// Show the contents of the ZIP at `target`, a URL or a local file.
    fn open_zip(&mut self, target: String, back: Option<String>) -> Vec<Action> {
        let web = url::Url::parse(&target).is_ok_and(|u| matches!(u.scheme(), "http" | "https"));
        if !web && !std::path::Path::new(&target).is_file() {
            self.message = Some("Only the ZIP of an http(s) link or a local file".into());
            return Vec::new();
        }
        self.message = None;
        self.mode = Mode::Zip;
        self.zip = Some(ZipView {
            title: shown_url(&target),
            state: ZipState::Loading,
            scroll: 0,
            back,
        });
        vec![Action::PreviewZip(target)]
    }

    fn on_zip_key(&mut self, code: KeyCode) -> Vec<Action> {
        let delta = match code {
            KeyCode::Up | KeyCode::Char('k') => -1,
            KeyCode::Down | KeyCode::Char('j') => 1,
            KeyCode::PageUp => -10,
            KeyCode::PageDown => 10,
            KeyCode::Home | KeyCode::Char('g') => i64::MIN / 2,
            KeyCode::End | KeyCode::Char('G') => i64::MAX / 2,
            KeyCode::Esc | KeyCode::Enter | KeyCode::Tab | KeyCode::Char('z' | 'q') => {
                self.mode = match self.zip.take().and_then(|z| z.back) {
                    Some(text) => Mode::AddUrl(text),
                    None => Mode::Normal,
                };
                return vec![Action::ClosePreview];
            }
            _ => 0,
        };
        self.scroll_zip(delta);
        Vec::new()
    }

    fn scroll_zip(&mut self, delta: i64) {
        if let Some(ZipView {
            state: ZipState::Ready(entries),
            scroll,
            ..
        }) = &mut self.zip
        {
            let last = entries.len().saturating_sub(1) as i64;
            *scroll = (*scroll as i64).saturating_add(delta).clamp(0, last) as usize;
        }
    }

    fn on_normal_key(&mut self, key: KeyEvent) -> Vec<Action> {
        self.message = None;
        match key.code {
            KeyCode::Char('q') => {
                let paused = self.paused_on_quit();
                if self.adding > 0 {
                    self.mode = Mode::ConfirmQuit;
                    self.message = Some(format!(
                        "{} link(s) not added yet. Quit? (y/n)",
                        self.adding
                    ));
                    Vec::new()
                } else if paused > 0 {
                    self.mode = Mode::ConfirmQuit;
                    self.message = Some(format!(
                        "{paused} unfinished download(s) will be paused. Quit? (y/n)"
                    ));
                    Vec::new()
                } else {
                    vec![Action::Quit]
                }
            }
            KeyCode::Char('?') => {
                self.mode = Mode::Help;
                Vec::new()
            }
            KeyCode::Char('a') => {
                self.mode = Mode::AddUrl(String::new());
                Vec::new()
            }
            KeyCode::Tab => {
                self.cycle_pane(true);
                self.pane_actions()
            }
            KeyCode::BackTab => {
                self.cycle_pane(false);
                self.pane_actions()
            }
            KeyCode::Char('1') => {
                self.tab = Tab::Queue;
                self.focus = Focus::List;
                Vec::new()
            }
            KeyCode::Char('2') => {
                self.tab = Tab::History;
                self.focus = Focus::List;
                vec![Action::LoadHistory]
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.move_selection(-1);
                Vec::new()
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.move_selection(1);
                Vec::new()
            }
            KeyCode::PageUp => {
                self.move_selection(-10);
                Vec::new()
            }
            KeyCode::PageDown => {
                self.move_selection(10);
                Vec::new()
            }
            KeyCode::Home | KeyCode::Char('g') => {
                self.move_selection(i64::MIN / 2);
                Vec::new()
            }
            KeyCode::End | KeyCode::Char('G') => {
                self.move_selection(i64::MAX / 2);
                Vec::new()
            }
            _ => match self.tab {
                Tab::Queue => self.on_queue_key(key.code),
                Tab::History => self.on_history_key(key.code),
            },
        }
    }

    fn on_queue_key(&mut self, code: KeyCode) -> Vec<Action> {
        let Some(job) = self.selected_job() else {
            return Vec::new();
        };
        let (id, state) = (job.id, job.state);
        let invalid = |what: &str| format!("Cannot {what} job {id}: it is {state}");
        match code {
            KeyCode::Char('p') | KeyCode::Char(' ') => match state {
                DownloadState::Paused => vec![Action::Resume(id)],
                s if !s.is_finished() => vec![Action::Pause(id)],
                _ => {
                    self.message = Some(invalid("pause"));
                    Vec::new()
                }
            },
            KeyCode::Char('c') => {
                if state.is_finished() {
                    self.message = Some(invalid("cancel"));
                    Vec::new()
                } else {
                    vec![Action::Cancel(id)]
                }
            }
            KeyCode::Char('r') => match state {
                DownloadState::Failed | DownloadState::Cancelled | DownloadState::Paused => {
                    vec![Action::Resume(id)]
                }
                DownloadState::Completed => vec![Action::Submit(job.url.clone())],
                _ => {
                    self.message = Some(invalid("retry"));
                    Vec::new()
                }
            },
            KeyCode::Char('d') | KeyCode::Delete => {
                if state.is_finished() {
                    vec![Action::Remove(id)]
                } else {
                    self.message = Some(format!(
                        "Job {id} is {state}: pause or cancel it before removing"
                    ));
                    Vec::new()
                }
            }
            KeyCode::Char('o') => match job.open_target() {
                Some(p) => vec![Action::Reveal(p)],
                None => {
                    self.message = Some("Nothing saved yet".into());
                    Vec::new()
                }
            },
            KeyCode::Char('z') => {
                let saved = job.path.clone().filter(|p| {
                    state == DownloadState::Completed && std::path::Path::new(p).is_file()
                });
                let target = saved.unwrap_or_else(|| job.url.clone());
                self.open_zip(target, None)
            }
            _ => Vec::new(),
        }
    }

    fn on_history_key(&mut self, code: KeyCode) -> Vec<Action> {
        match code {
            KeyCode::Char('/') => {
                self.mode = Mode::Search(self.history_search.clone());
                Vec::new()
            }
            KeyCode::Char('f') => {
                self.history_status = match self.history_status {
                    None => Some(EntryStatus::Completed),
                    Some(EntryStatus::Completed) => Some(EntryStatus::Failed),
                    Some(EntryStatus::Failed) => Some(EntryStatus::Cancelled),
                    Some(EntryStatus::Cancelled) => Some(EntryStatus::HandedOff),
                    Some(EntryStatus::HandedOff) => None,
                };
                self.history_selected = 0;
                vec![Action::LoadHistory]
            }
            KeyCode::Char('r') | KeyCode::Enter => match self.selected_history() {
                Some(e) => vec![Action::Redownload(e.url.clone())],
                None => Vec::new(),
            },
            KeyCode::Char('o') => match self.selected_history() {
                Some(e) => {
                    let path = std::path::Path::new(&e.output_dir).join(&e.filename);
                    vec![Action::Reveal(path.to_string_lossy().into_owned())]
                }
                None => Vec::new(),
            },
            KeyCode::Char('z') => match self.selected_history() {
                Some(e) => {
                    let path = std::path::Path::new(&e.output_dir).join(&e.filename);
                    let target = if e.status == EntryStatus::Completed && path.is_file() {
                        path.to_string_lossy().into_owned()
                    } else {
                        e.url.clone()
                    };
                    self.open_zip(target, None)
                }
                None => Vec::new(),
            },
            KeyCode::Char('R') => vec![Action::LoadHistory],
            _ => Vec::new(),
        }
    }

    /// Tab order: queue list → detail pane → history → queue list.
    fn cycle_pane(&mut self, forward: bool) {
        let order = [
            (Tab::Queue, Focus::List),
            (Tab::Queue, Focus::Detail),
            (Tab::History, Focus::List),
        ];
        let pos = order
            .iter()
            .position(|p| *p == (self.tab, self.focus))
            .unwrap_or(0);
        let next = if forward {
            (pos + 1) % order.len()
        } else {
            (pos + order.len() - 1) % order.len()
        };
        (self.tab, self.focus) = order[next];
    }

    fn pane_actions(&self) -> Vec<Action> {
        if self.tab == Tab::History {
            vec![Action::LoadHistory]
        } else {
            Vec::new()
        }
    }

    /// Move the cursor of the focused list by `delta` rows.
    pub fn move_selection(&mut self, delta: i64) {
        match self.mode {
            Mode::Zip => return self.scroll_zip(delta),
            Mode::Pattern(_) => return,
            _ => {}
        }
        let step = |cur: usize, len: usize| -> usize {
            if len == 0 {
                return 0;
            }
            (cur as i64).saturating_add(delta).clamp(0, len as i64 - 1) as usize
        };
        match (self.tab, self.focus) {
            (Tab::Queue, Focus::List) => {
                let before = self.selected;
                self.selected = step(self.selected, self.jobs.len());
                if before != self.selected {
                    self.detail_scroll = 0;
                }
            }
            (Tab::Queue, Focus::Detail) => {
                let files = self.selected_job().map_or(0, |j| j.files.len());
                self.detail_scroll = step(self.detail_scroll, files);
            }
            (Tab::History, _) => {
                self.history_selected = step(self.history_selected, self.history.len());
            }
        }
    }
}

/// Apply one download event (the `--jsonl` objects) to a job row.
fn apply_download(row: &mut JobRow, event: JsonEvent) {
    match event {
        JsonEvent::Started {
            protocol, output, ..
        } => {
            row.protocol = protocol;
            if !output.is_empty() {
                row.output = Some(output);
            }
        }
        JsonEvent::Meta {
            total, filename, ..
        } => {
            if total.is_some() {
                row.total = total;
            }
            if !filename.is_empty() {
                row.name = filename;
            }
        }
        JsonEvent::Progress {
            bytes,
            total,
            percent,
            speed_bps,
            eta_secs,
            ..
        } => {
            // Bare-fraction torrent updates carry no byte counts.
            if bytes > 0 || total.is_some() {
                row.bytes = bytes;
                row.total = total.or(row.total);
            }
            row.percent = percent.or(row.percent);
            row.speed_bps = speed_bps;
            row.eta_secs = eta_secs;
        }
        JsonEvent::Status { message } => row.status = Some(message),
        JsonEvent::Files { files } => {
            row.files = files
                .into_iter()
                .map(|f| FileRow {
                    name: f.name,
                    size: f.size,
                    downloaded: 0,
                    selected: f.selected,
                })
                .collect();
        }
        JsonEvent::FileProgress { files } => {
            for f in files {
                if let Some(r) = row.files.get_mut(f.idx) {
                    r.downloaded = f.downloaded;
                }
            }
        }
        JsonEvent::TorrentStats(stats) => {
            if stats.seeding {
                row.status = Some("Seeding".into());
                row.speed_bps = 0;
            }
            row.torrent = Some(*stats);
        }
        JsonEvent::Phase { phase, algorithm } => {
            row.status = Some(match (phase, algorithm) {
                (kget::events::Phase::Verifying, Some(a)) => format!("Verifying {a}"),
                (kget::events::Phase::Verifying, None) => "Verifying".into(),
                (kget::events::Phase::Extracting, _) => "Extracting".into(),
            });
        }
        JsonEvent::Verified { algorithm, ok, .. } => {
            row.status = Some(if ok {
                format!("{algorithm} verified")
            } else {
                format!("{algorithm} mismatch")
            });
        }
        JsonEvent::Saved { path, bytes, .. } => {
            if let Some(name) = std::path::Path::new(&path).file_name() {
                row.name = name.to_string_lossy().into_owned();
            }
            row.path = Some(path);
            row.bytes = bytes;
        }
        JsonEvent::Completed => {
            row.percent = Some(100.0);
        }
        JsonEvent::Rule { name, output, .. } => {
            row.status = Some(format!("Rule '{name}'"));
            if !output.is_empty() {
                row.output = Some(output);
            }
        }
        JsonEvent::Duplicate { kind, action, .. } => {
            row.status = Some(format!("Duplicate ({kind}): {action}"));
        }
        JsonEvent::RuleCommand {
            rule, ok, message, ..
        } => {
            row.status = Some(if ok {
                format!("Rule '{rule}' ran its command")
            } else {
                format!("Rule '{rule}' command failed: {message}")
            });
        }
        JsonEvent::Error { message, .. } => row.error = Some(message),
    }
}

pub(super) fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use kget::events::{FileEntry, FileProgressEntry};
    use kget::runner::DownloadJob;

    pub(crate) fn info(id: JobId, url: &str, state: DownloadState) -> JobInfo {
        let job = DownloadJob::new(url);
        JobInfo {
            id,
            protocol: job.protocol(),
            job,
            state,
            created_at: 0,
            started_at: None,
            finished_at: None,
            progress: Default::default(),
            path: None,
            error: None,
            handed_off: false,
            scheduled_at: None,
            metered_pause: false,
            link_secret_removed: false,
            kept_existing: None,
            replaces: None,
        }
    }

    fn dl(id: JobId, event: JsonEvent) -> JobEvent {
        JobEvent::Download { id, event }
    }

    fn key(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
    }

    #[test]
    fn a_scheduled_job_is_not_active_and_a_daemon_quits_without_asking() {
        let mut later = info(2, "https://example.com/b.iso", DownloadState::Queued);
        later.scheduled_at = Some(unix_now() + 3600);
        let rows = [
            info(1, "https://example.com/a.iso", DownloadState::Completed),
            later,
        ];

        // Daemon: the scheduled job is not active, and quitting leaves it to
        // the daemon, so there is nothing to confirm (KGE-110).
        let mut app = App::new("daemon");
        app.daemon = true;
        app.sync(&rows);
        assert_eq!(app.active_count(), 0);
        assert_eq!(app.on_key(key('q')), vec![Action::Quit]);

        // In this process: quitting pauses the scheduled job too, so it asks,
        // without calling it active.
        let mut app = App::new("local");
        app.sync(&rows);
        assert_eq!(app.active_count(), 0);
        assert!(app.on_key(key('q')).is_empty());
        assert_eq!(app.mode, Mode::ConfirmQuit);
        let msg = app.message.clone().unwrap();
        assert!(
            msg.starts_with("1 unfinished download(s) will be paused"),
            "{msg}"
        );
        assert!(!msg.contains("active"), "{msg}");

        // A queued job waiting for a slot still counts as active.
        app.sync(&[info(3, "https://example.com/c.iso", DownloadState::Queued)]);
        assert_eq!(app.active_count(), 1);
    }

    #[test]
    fn events_update_rows() {
        let mut app = App::new("test");
        app.sync(&[info(1, "https://example.com/a.iso", DownloadState::Queued)]);
        assert_eq!(app.jobs[0].name, "a.iso");

        app.apply(JobEvent::State {
            id: 1,
            state: DownloadState::Running,
            error: None,
        });
        app.apply(dl(
            1,
            JsonEvent::Progress {
                bytes: 50,
                total: Some(100),
                percent: Some(50.0),
                speed_bps: 10,
                eta_secs: Some(5),
                progress: Some(0.5),
            },
        ));
        let row = &app.jobs[0];
        assert_eq!(row.state, DownloadState::Running);
        assert_eq!((row.bytes, row.total, row.speed_bps), (50, Some(100), 10));
        assert_eq!(app.total_speed(), 10);

        // A bare torrent fraction keeps the byte counts.
        app.apply(dl(
            1,
            JsonEvent::Progress {
                bytes: 0,
                total: None,
                percent: Some(60.0),
                speed_bps: 0,
                eta_secs: None,
                progress: Some(0.6),
            },
        ));
        assert_eq!((app.jobs[0].bytes, app.jobs[0].percent), (50, Some(60.0)));

        app.apply(dl(
            1,
            JsonEvent::Saved {
                path: "/tmp/dl/a.iso".into(),
                bytes: 100,
                kept_existing: Some(false),
            },
        ));
        app.apply(JobEvent::State {
            id: 1,
            state: DownloadState::Completed,
            error: None,
        });
        let row = &app.jobs[0];
        assert_eq!(row.path.as_deref(), Some("/tmp/dl/a.iso"));
        assert_eq!((row.speed_bps, row.percent), (0, Some(100.0)));

        app.apply(JobEvent::Removed { id: 1 });
        assert!(app.jobs.is_empty());
    }

    /// A live stream that is paused closes its recording, and the row shows
    /// it. Resumed, the job records into another file: the row forgets the
    /// earlier one, from the event and from a snapshot alike.
    #[test]
    fn a_resumed_job_forgets_the_file_of_its_earlier_run() {
        let state = |state| JobEvent::State {
            id: 1,
            state,
            error: None,
        };
        let recorded = |path: &str| {
            dl(
                1,
                JsonEvent::Saved {
                    path: path.into(),
                    bytes: 7,
                    kept_existing: None,
                },
            )
        };
        let mut app = App::new("test");
        let mut info = info(1, "https://example.com/live", DownloadState::Running);
        app.sync(std::slice::from_ref(&info));
        app.apply(recorded("/tmp/dl/live 17_21_05.mp4"));
        app.apply(state(DownloadState::Paused));
        assert_eq!(
            app.jobs[0].path.as_deref(),
            Some("/tmp/dl/live 17_21_05.mp4")
        );
        // A snapshot of the paused job that has no path keeps what is known.
        info.state = DownloadState::Paused;
        app.sync(std::slice::from_ref(&info));
        assert_eq!(
            app.jobs[0].path.as_deref(),
            Some("/tmp/dl/live 17_21_05.mp4")
        );

        // The row has the name of the file from the event, not from snapshots.
        app.apply(recorded("/tmp/dl/live 17_21_05.mp4"));
        assert_eq!(app.jobs[0].name, "live 17_21_05.mp4");
        app.apply(state(DownloadState::Running));
        assert_eq!(app.jobs[0].path, None);
        // The name is the one of the job again, not of the first recording.
        assert_eq!(app.jobs[0].name, display_name("https://example.com/live"));

        // The same when the row only learns of the new run from a snapshot.
        app.apply(recorded("/tmp/dl/live 17_21_05.mp4"));
        info.state = DownloadState::Running;
        app.sync(std::slice::from_ref(&info));
        assert_eq!(app.jobs[0].path, None);
        app.apply(recorded("/tmp/dl/live 17_22_40.mp4"));
        assert_eq!(
            app.jobs[0].path.as_deref(),
            Some("/tmp/dl/live 17_22_40.mp4")
        );
    }

    #[test]
    fn torrent_events_fill_files_and_stats() {
        let mut app = App::new("test");
        app.sync(&[info(
            7,
            "magnet:?xt=urn:btih:abc&dn=Big+Show",
            DownloadState::Running,
        )]);
        assert_eq!(app.jobs[0].name, "Big Show");
        app.apply(dl(
            7,
            JsonEvent::Files {
                files: vec![
                    FileEntry {
                        name: "a.mkv".into(),
                        size: 10,
                        selected: Some(true),
                    },
                    FileEntry {
                        name: "b.nfo".into(),
                        size: 1,
                        selected: Some(false),
                    },
                ],
            },
        ));
        app.apply(dl(
            7,
            JsonEvent::FileProgress {
                files: vec![FileProgressEntry {
                    idx: 0,
                    downloaded: 4,
                    size: 10,
                    pct: 40.0,
                }],
            },
        ));
        app.apply(dl(
            7,
            JsonEvent::TorrentStats(Box::new(TorrentStats {
                peers: 3,
                seeding: true,
                ..Default::default()
            })),
        ));
        let row = &app.jobs[0];
        assert_eq!(row.files[0].downloaded, 4);
        assert_eq!(row.files[1].selected, Some(false));
        assert_eq!(row.torrent.as_ref().unwrap().peers, 3);
        assert_eq!(row.status.as_deref(), Some("Seeding"));
    }

    #[test]
    fn unknown_jobs_request_a_sync() {
        let mut app = App::new("test");
        app.apply(JobEvent::State {
            id: 9,
            state: DownloadState::Queued,
            error: None,
        });
        assert!(app.needs_sync);
        app.sync(&[info(9, "https://e.com/x", DownloadState::Queued)]);
        assert!(!app.needs_sync);
        assert_eq!(app.jobs.len(), 1);
    }

    #[test]
    fn a_pattern_asks_before_it_adds_links() {
        let enter = || KeyEvent::from(KeyCode::Enter);
        let type_url = |text: &str| {
            let mut app = App::new("test");
            app.on_key(key('a'));
            app.on_paste(text);
            let actions = app.on_key(enter());
            (app, actions)
        };
        let text = "https://e.com/f[1-12].zip";
        let (mut app, actions) = type_url(text);
        assert!(actions.is_empty());
        let Mode::Pattern(prompt) = &app.mode else {
            panic!("{:?}", app.mode);
        };
        let (first, last) = ("https://e.com/f1.zip", "https://e.com/f12.zip");
        assert_eq!(prompt.links, Ok((12, first.into(), last.into())));
        assert!(app.on_key(key('x')).is_empty());
        let actions = app.on_key(enter());
        assert_eq!(actions, vec![Action::SubmitPattern(text.into())]);
        assert_eq!(app.mode, Mode::Normal);

        // Brackets that are part of the link.
        let (mut app, _) = type_url(text);
        assert_eq!(app.on_key(key('t')), vec![Action::Submit(text.into())]);
        let (mut app, _) = type_url(text);
        assert!(app.on_key(KeyCode::Esc.into()).is_empty());
        assert_eq!(app.mode, Mode::AddUrl(text.into()));

        // Too many links: Enter does nothing.
        let (mut app, _) = type_url("https://e.com/f[1-99999].zip");
        assert!(app.on_key(enter()).is_empty());
        assert!(matches!(&app.mode, Mode::Pattern(p) if p.links.is_err()));

        for plain in [
            "https://e.com/f.zip",
            "http://[::1]/f.zip",
            "magnet:?xt=urn:btih:abc&dn=[Group]+Show[1-3]",
        ] {
            assert_eq!(type_url(plain).1, vec![Action::Submit(plain.into())]);
        }
    }

    #[test]
    fn shown_links_keep_their_host_and_path() {
        for (url, shown) in [
            ("https://me:pw@e.com/a@b.zip", "https://e.com/a@b.zip"),
            // Not valid URLs: the port is too high, or the login has a `/`.
            ("http://h:99999/a@b.zip", "http://h:99999/a@b.zip"),
            ("http://me:pw@h:99999/a@b.zip", "http://h:99999/a@b.zip"),
            ("http://me:p/w@h/f.zip", "http://h/f.zip"),
        ] {
            assert_eq!(shown_url(url), shown);
        }
    }

    #[test]
    fn z_lists_a_zip_and_scrolls() {
        let mut app = App::new("test");
        app.sync(&[
            info(1, "https://e.com/a.zip", DownloadState::Failed),
            info(2, "ftp://e.com/b.zip", DownloadState::Failed),
        ]);
        let url = "https://e.com/a.zip".to_string();
        assert_eq!(app.on_key(key('z')), vec![Action::PreviewZip(url)]);
        let entry = kget::ZipEntryInfo {
            name: "a".into(),
            uncompressed_size: 1,
            compressed_size: 1,
            is_directory: false,
            crc32: 0,
            compression_method: 0,
        };
        app.zip.as_mut().unwrap().state = ZipState::Ready(vec![entry; 30]);
        app.on_key(key('j'));
        app.move_selection(1); // the wheel
        assert_eq!(app.zip.as_ref().unwrap().scroll, 2);
        app.on_key(key('G'));
        assert_eq!(app.zip.as_ref().unwrap().scroll, 29);
        assert_eq!(app.selected, 0);
        assert_eq!(app.on_key(KeyCode::Esc.into()), vec![Action::ClosePreview]);
        assert_eq!((&app.mode, app.zip.is_none()), (&Mode::Normal, true));

        app.selected = 1;
        assert!(app.on_key(key('z')).is_empty());
        assert!(app.message.as_deref().unwrap().contains("http(s)"));
    }

    #[test]
    fn quitting_with_links_left_to_add_asks() {
        let mut app = App::new("daemon");
        (app.daemon, app.adding) = (true, 7);
        assert!(app.on_key(key('q')).is_empty());
        assert!(app.message.as_deref().unwrap().contains("7 link(s)"));
        assert_eq!(app.on_key(key('y')), vec![Action::Quit]);
    }

    #[test]
    fn keys_map_to_actions() {
        let mut app = App::new("test");
        app.sync(&[
            info(1, "https://e.com/a", DownloadState::Running),
            info(2, "https://e.com/b", DownloadState::Failed),
        ]);
        assert_eq!(app.on_key(key('p')), vec![Action::Pause(1)]);
        assert_eq!(app.on_key(key('c')), vec![Action::Cancel(1)]);
        assert!(app.on_key(key('d')).is_empty());
        assert!(app.message.is_some());
        app.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(app.selected, 1);
        assert_eq!(app.on_key(key('r')), vec![Action::Resume(2)]);
        assert_eq!(app.on_key(key('d')), vec![Action::Remove(2)]);

        // Add a URL through the input box.
        assert!(app.on_key(key('a')).is_empty());
        for c in "https://x.y/z".chars() {
            app.on_key(key(c));
        }
        let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(
            app.on_key(enter),
            vec![Action::Submit("https://x.y/z".into())]
        );
        assert_eq!(app.mode, Mode::Normal);

        // Quitting with an active job asks first.
        assert!(app.on_key(key('q')).is_empty());
        assert_eq!(app.mode, Mode::ConfirmQuit);
        assert_eq!(app.on_key(key('y')), vec![Action::Quit]);
        let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        assert_eq!(app.on_key(ctrl_c), vec![Action::Quit]);
    }

    #[test]
    fn panes_and_history_filters() {
        let mut app = App::new("test");
        let tab = KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE);
        app.on_key(tab);
        assert_eq!((app.tab, app.focus), (Tab::Queue, Focus::Detail));
        assert_eq!(app.on_key(tab), vec![Action::LoadHistory]);
        assert_eq!(app.tab, Tab::History);

        assert_eq!(app.on_key(key('f')), vec![Action::LoadHistory]);
        assert_eq!(app.history_status, Some(EntryStatus::Completed));
        app.on_key(key('/'));
        for c in "iso".chars() {
            app.on_key(key(c));
        }
        let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(app.on_key(enter), vec![Action::LoadHistory]);
        let q = app.history_query();
        assert_eq!(q.search.as_deref(), Some("iso"));
        assert_eq!(q.statuses, vec![EntryStatus::Completed]);

        app.on_key(tab);
        assert_eq!((app.tab, app.focus), (Tab::Queue, Focus::List));
    }

    #[test]
    fn speed_samples_are_bounded() {
        let mut app = App::new("test");
        let mut running = info(1, "https://e.com/a", DownloadState::Running);
        running.progress.speed_bps = 7;
        app.sync(&[running]);
        for _ in 0..SPEED_SAMPLES + 5 {
            app.sample_speed();
        }
        assert_eq!(app.speed.len(), SPEED_SAMPLES);
        assert_eq!(app.speed.back(), Some(&7));
    }
}
