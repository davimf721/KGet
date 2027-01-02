//! Application-facing orchestration shared by GUI frontends.
//!
//! This module keeps UI worker plumbing out of `main.rs` so the binary can stay
//! thin and future frontends can reuse the same command/message contract.
//!
//! Every download is identified by a [`JobId`] chosen by the frontend, so
//! several downloads can run at the same time: messages carry the id of the
//! job they belong to and [`DownloadCommand::Cancel`] stops only that job.
//!
//! The worker is a thin adapter over a [`JobSource`]: the queue of a running
//! `kget daemon` when there is one (downloads then outlive the app), else a
//! [`JobManager`] in this process. Commands become source calls and
//! [`JobEvent`]s are translated back into [`WorkerToGuiMessage`]s. New
//! frontends should use [`crate::source`] directly.
//!
//! With a daemon, the jobs already in its queue are announced with
//! [`WorkerToGuiMessage::Attached`] under ids the worker picks (from
//! [`ATTACHED_ID_BASE`] up); the frontend keeps its own ids below that.

use crate::config::Config;
use crate::events::JsonEvent;
use crate::jobs::{BandwidthStatus, DownloadState, JobEvent, JobInfo, JobManager};
use crate::protocol::{self, Protocol};
use crate::runner::DownloadJob;
use crate::source::{DaemonSource, JobSource, LocalSource};
use crate::torrent::TorrentJobOptions;
use crate::when_done::{WhenDone, WhenDoneStatus};
use std::collections::HashMap;
use std::fmt;
use std::sync::mpsc::{Receiver as MpscReceiver, RecvTimeoutError, Sender as MpscSender};
use std::thread;
use std::time::{Duration, Instant};

/// Identifier of one download job. In [`DownloadCommand`] and
/// [`WorkerToGuiMessage`] it is chosen by the frontend; a [`JobManager`]
/// assigns its own.
pub use crate::jobs::JobId;

/// First id the worker gives a job it did not start (see
/// [`WorkerToGuiMessage::Attached`]). Frontend ids must stay below it.
pub const ATTACHED_ID_BASE: JobId = 1 << 40;

/// How often the worker asks for the bandwidth status (profiles change by
/// the clock, and another client may switch metered mode).
const BANDWIDTH_POLL: Duration = Duration::from_secs(10);

/// How often the worker asks a daemon what happens when its queue finishes:
/// a shutdown countdown (60 s by default) must show up at once, and another
/// client may change or cancel it.
const WHEN_DONE_POLL: Duration = Duration::from_secs(2);

/// Command sent from a frontend to the download worker.
///
/// New commands may be added in minor versions (`#[non_exhaustive]`).
// One command per user action: the size of `Start` does not matter.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum DownloadCommand {
    /// Start a new job.
    Start {
        id: JobId,
        url: String,
        output_path: String,
        is_advanced: bool,
        verify_iso: bool,
        expected_sha256: Option<String>,
        /// Start no earlier than this time (Unix seconds); `None` = now
        scheduled_at: Option<u64>,
        /// Tags, torrent files and other settings (new settings go there)
        options: StartOptions,
    },
    /// Cancel one running job (its partial data is kept for resume).
    Cancel { id: JobId },
    /// Queue a paused, cancelled or failed job again: the same job, so it
    /// keeps its start time, its daemon id and its partial data. If the
    /// queue no longer has it, the worker answers
    /// [`WorkerToGuiMessage::Forgotten`].
    Resume { id: JobId },
    /// Forget a job: a finished one at once, a running one once it stops.
    /// With a daemon, it leaves the daemon's queue too.
    Remove { id: JobId },
    /// `config.json` changed (rules, tags, folders): jobs started from now
    /// on use `config`. A daemon rereads the saved file instead; if it
    /// cannot, the worker answers [`WorkerToGuiMessage::Notice`].
    ConfigChanged { config: Box<Config> },
    /// Turn metered mode on or off; answered with
    /// [`WorkerToGuiMessage::Bandwidth`] (or a [`WorkerToGuiMessage::Notice`]).
    SetMetered { on: bool },
    /// Pause every queued and running job. Each one answers with
    /// [`WorkerToGuiMessage::Paused`]; starting it again continues its
    /// partial data.
    PauseAll,
    /// Choose what the daemon does when its queue finishes (shut down,
    /// sleep, run a command, nothing); answered with
    /// [`WorkerToGuiMessage::WhenDone`], or a [`WorkerToGuiMessage::Notice`]
    /// without a daemon.
    SetWhenDone { setting: WhenDone },
    /// Stop a shutdown or sleep countdown; answered like
    /// [`SetWhenDone`](Self::SetWhenDone).
    CancelWhenDone,
}

/// Message sent from the download worker back to a frontend.
///
/// New messages may be added in minor versions (`#[non_exhaustive]`): match
/// with a `_` arm and ignore the ones you do not know.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum WorkerToGuiMessage {
    /// Progress update (about five per second).
    Progress {
        id: JobId,
        /// 0.0 – 1.0 (0.0 when the size is unknown)
        fraction: f32,
        bytes: u64,
        total: Option<u64>,
        speed_bps: u64,
        eta_secs: Option<u64>,
    },
    /// Human-readable status message.
    StatusUpdate { id: JobId, text: String },
    /// Swarm statistics of a torrent (peers, upload speed, ratio, seeding).
    TorrentStats {
        id: JobId,
        stats: crate::events::TorrentStats,
    },
    /// A run of the job saved its file. Sent before
    /// [`Completed`](Self::Completed), and before [`Paused`](Self::Paused) or
    /// [`Cancelled`](Self::Cancelled) when what was recorded of a live
    /// stream until then is a finished file. The next run saves another:
    /// forget this one at [`Started`](Self::Started).
    Saved {
        id: JobId,
        path: String,
        bytes: u64,
        /// As in [`JsonEvent::Saved`]: `None` for the recording that a
        /// stopped live stream closed.
        kept_existing: Option<bool>,
    },
    /// The job finished; `path` is where the data was saved.
    Completed { id: JobId, path: String },
    /// The job failed.
    Error { id: JobId, message: String },
    /// The job was cancelled.
    Cancelled { id: JobId },
    /// The job was paused (see [`DownloadCommand::PauseAll`]). Its partial
    /// data is kept; [`DownloadCommand::Resume`] continues it.
    Paused { id: JobId },
    /// The job waits in the queue: for a free slot, or until `scheduled_at`
    /// (Unix seconds) when that is in the future.
    Queued {
        id: JobId,
        scheduled_at: Option<u64>,
    },
    /// The job left the queue and is downloading.
    Started { id: JobId },
    /// A job of the daemon's queue this frontend did not start (it was
    /// there when the app opened, or another client added it).
    Attached { id: JobId, info: Box<JobInfo> },
    /// The job is gone from the queue (removed here or by another client).
    Removed { id: JobId },
    /// Answer to [`DownloadCommand::Resume`] for a job the queue no longer
    /// has (its submit failed, or the daemon was lost): start it again.
    Forgotten { id: JobId },
    /// The server refused the login of this FTP, SFTP, WebDAV or HTTP
    /// download (error code `auth_failed` or `http_401`). Sent just before
    /// the job's [`Error`](Self::Error): ask for a user name and password
    /// and start it again with [`StartOptions::login`].
    LoginRequired { id: JobId },
    /// A matching rule's `run` command finished (after the file was saved,
    /// before [`Completed`](Self::Completed)). `ok` is false when it could
    /// not start, exited with a non-zero status or ran out of time; the
    /// download still succeeded. `output` is the end of what it printed.
    RuleCommand {
        id: JobId,
        rule: String,
        program: String,
        ok: bool,
        message: String,
        output: String,
    },
    /// Where downloads run: the daemon (they outlive the app) or this
    /// process. Sent first, and again if the daemon stops. `download_dir`
    /// is the only folder the queue saves into, when it has one.
    Backend {
        daemon: bool,
        label: String,
        download_dir: Option<std::path::PathBuf>,
    },
    /// Bandwidth limit, time-of-day profile and metered mode, sent at start,
    /// when they change and after [`DownloadCommand::SetMetered`].
    Bandwidth { status: BandwidthStatus },
    /// What the daemon does when its queue finishes, and a shutdown or
    /// sleep counting down. Sent only with a daemon that has it: at start,
    /// when it changes and after [`DownloadCommand::SetWhenDone`] or
    /// [`DownloadCommand::CancelWhenDone`].
    WhenDone { status: WhenDoneStatus },
    /// Something the user should read that is not about one download.
    Notice { text: String },
}

impl WorkerToGuiMessage {
    /// The job this message belongs to; 0 for messages about the app
    /// ([`Backend`](Self::Backend), [`Bandwidth`](Self::Bandwidth),
    /// [`Notice`](Self::Notice)). Prefer [`job_id`](Self::job_id).
    pub fn id(&self) -> JobId {
        self.job_id().unwrap_or(0)
    }

    /// The job this message belongs to, if it is about one.
    pub fn job_id(&self) -> Option<JobId> {
        match self {
            WorkerToGuiMessage::Progress { id, .. }
            | WorkerToGuiMessage::StatusUpdate { id, .. }
            | WorkerToGuiMessage::TorrentStats { id, .. }
            | WorkerToGuiMessage::Saved { id, .. }
            | WorkerToGuiMessage::Completed { id, .. }
            | WorkerToGuiMessage::Error { id, .. }
            | WorkerToGuiMessage::Cancelled { id }
            | WorkerToGuiMessage::Paused { id }
            | WorkerToGuiMessage::Queued { id, .. }
            | WorkerToGuiMessage::Started { id }
            | WorkerToGuiMessage::Attached { id, .. }
            | WorkerToGuiMessage::Removed { id }
            | WorkerToGuiMessage::Forgotten { id }
            | WorkerToGuiMessage::LoginRequired { id }
            | WorkerToGuiMessage::RuleCommand { id, .. } => Some(*id),
            WorkerToGuiMessage::Backend { .. }
            | WorkerToGuiMessage::Bandwidth { .. }
            | WorkerToGuiMessage::WhenDone { .. }
            | WorkerToGuiMessage::Notice { .. } => None,
        }
    }
}

impl fmt::Display for WorkerToGuiMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WorkerToGuiMessage::Progress { id, fraction, .. } => {
                write!(f, "[{id}] Progress({fraction:.2})")
            }
            WorkerToGuiMessage::StatusUpdate { id, text } => write!(f, "[{id}] Status: {text}"),
            WorkerToGuiMessage::TorrentStats { id, stats } => write!(
                f,
                "[{id}] Torrent: {} peers, ratio {:.2}",
                stats.peers, stats.ratio
            ),
            WorkerToGuiMessage::Saved { id, path, .. } => write!(f, "[{id}] Saved: {path}"),
            WorkerToGuiMessage::Completed { id, path } => write!(f, "[{id}] Completed: {path}"),
            WorkerToGuiMessage::Error { id, message } => write!(f, "[{id}] Error: {message}"),
            WorkerToGuiMessage::Cancelled { id } => write!(f, "[{id}] Cancelled"),
            WorkerToGuiMessage::Paused { id } => write!(f, "[{id}] Paused"),
            WorkerToGuiMessage::Queued { id, scheduled_at } => match scheduled_at {
                Some(at) => write!(f, "[{id}] Queued until {at}"),
                None => write!(f, "[{id}] Queued"),
            },
            WorkerToGuiMessage::Started { id } => write!(f, "[{id}] Started"),
            WorkerToGuiMessage::Attached { id, info } => {
                write!(
                    f,
                    "[{id}] Attached: {} ({})",
                    crate::queue::redact_url(&info.job.url),
                    info.state
                )
            }
            WorkerToGuiMessage::Removed { id } => write!(f, "[{id}] Removed"),
            WorkerToGuiMessage::Forgotten { id } => write!(f, "[{id}] Not in the queue"),
            WorkerToGuiMessage::LoginRequired { id } => write!(f, "[{id}] Login required"),
            WorkerToGuiMessage::RuleCommand {
                id, rule, message, ..
            } => write!(f, "[{id}] Rule '{rule}': {message}"),
            WorkerToGuiMessage::Backend { label, .. } => write!(f, "Backend: {label}"),
            WorkerToGuiMessage::Bandwidth { status } => match status.limit {
                Some(limit) => write!(f, "Bandwidth: {limit} B/s"),
                None => write!(f, "Bandwidth: unlimited"),
            },
            WorkerToGuiMessage::WhenDone { status } => {
                write!(f, "When done: {}", status.setting.describe())
            }
            WorkerToGuiMessage::Notice { text } => write!(f, "Notice: {text}"),
        }
    }
}

/// Jobs the desktop app runs at a time without a daemon: a link with a pattern
/// can add thousands, and each opens connections of its own.
const LOCAL_CONCURRENCY: usize = 8;

/// The queue of the desktop app without a daemon.
fn local_queue(config: Config) -> JobManager {
    JobManager::with_concurrency(config, LOCAL_CONCURRENCY)
}

/// Spawn the blocking download worker used by the desktop GUI.
///
/// Uses the running daemon's queue if there is one (never starts a
/// daemon); otherwise the jobs run in this process, 8 at a time.
pub fn spawn_download_worker(
    config: Config,
    download_rx: MpscReceiver<DownloadCommand>,
    status_tx: MpscSender<WorkerToGuiMessage>,
) -> thread::JoinHandle<()> {
    let source: Box<dyn JobSource> = match crate::source::DaemonSource::connect(false) {
        Ok(daemon) => Box::new(daemon),
        Err(_) => Box::new(LocalSource::new(local_queue(config.clone()))),
    };
    spawn_download_worker_with_source(source, config, download_rx, status_tx)
}

/// Like [`spawn_download_worker`], but runs the jobs on an existing
/// [`JobManager`] (shared with other clients, with its own concurrency limit).
pub fn spawn_download_worker_with_manager(
    manager: JobManager,
    download_rx: MpscReceiver<DownloadCommand>,
    status_tx: MpscSender<WorkerToGuiMessage>,
) -> thread::JoinHandle<()> {
    let config = manager.config();
    let source = Box::new(LocalSource::new(manager));
    spawn_download_worker_with_source(source, config, download_rx, status_tx)
}

/// Like [`spawn_download_worker`], with any [`JobSource`]. If a daemon
/// source loses its daemon, new jobs run in this process with `fallback`.
pub fn spawn_download_worker_with_source(
    source: Box<dyn JobSource>,
    fallback: Config,
    download_rx: MpscReceiver<DownloadCommand>,
    status_tx: MpscSender<WorkerToGuiMessage>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        Worker::new(source, fallback, status_tx).run(download_rx);
    })
}

/// A fresh connection to the daemon, if it answers (does not start one).
type Reconnect = Box<dyn FnMut() -> Option<Box<dyn JobSource>> + Send>;

fn reconnect_to_daemon() -> Reconnect {
    Box::new(|| {
        DaemonSource::connect(false)
            .ok()
            .map(|s| Box::new(s) as Box<dyn JobSource>)
    })
}

/// Settings of a [`DownloadCommand::Start`] beyond the URL and the output.
///
/// `#[non_exhaustive]`: start from [`StartOptions::default`] and set the
/// fields, so settings added later do not break the code that builds it.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct StartOptions {
    /// Tags recorded in the history (`--tag`), merged with the matching
    /// smart rule's
    pub tags: Vec<String>,
    /// Torrent: files to download (`--select`) and seeding limits
    pub torrent: TorrentJobOptions,
    /// User name and password typed in the app for an FTP, SFTP, WebDAV or
    /// HTTP download (see [`WorkerToGuiMessage::LoginRequired`]). Ignored
    /// by other protocols.
    pub login: Option<Login>,
}

/// A user name and password for one download, typed in a frontend.
///
/// FTP, SFTP and WebDAV get them in the job's URL, HTTP as an
/// `Authorization: Basic` header (so they never show in a URL that an
/// error message may quote). Saving them in the keychain is up to the
/// frontend ([`crate::credentials`]); a job kept by the daemon holds them in
/// its private queue file, like a URL with a password given to the CLI.
/// `Debug` does not show the password.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Login {
    pub user: String,
    pub password: String,
}

impl fmt::Debug for Login {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Login")
            .field("user", &self.user)
            .field("password", &"<redacted>")
            .finish()
    }
}

impl Login {
    /// Put the login on `job` (see [`Login`]). Returns `false` when its
    /// protocol takes no login or its URL cannot carry one.
    pub fn apply(&self, job: &mut DownloadJob) -> bool {
        let Ok(mut url) = url::Url::parse(&job.url) else {
            return false;
        };
        match job.protocol() {
            Protocol::Ftp | Protocol::Sftp | Protocol::WebDav => {
                // The url crate leaves '%' as it is and the engine decodes
                // the user and password: encode them whole.
                if url.set_username(&urlencoding::encode(&self.user)).is_err() {
                    return false;
                }
                let password = urlencoding::encode(&self.password);
                let password = (!self.password.is_empty()).then_some(password.as_ref());
                if url.set_password(password).is_err() {
                    return false;
                }
            }
            Protocol::Http => {
                // A user in the URL would make reqwest send a second
                // Authorization header.
                if url.set_username("").is_err() || url.set_password(None).is_err() {
                    return false;
                }
                let pair = format!("{}:{}", self.user, self.password);
                job.headers
                    .retain(|(k, _)| !k.eq_ignore_ascii_case("authorization"));
                job.headers.push((
                    "Authorization".into(),
                    format!("Basic {}", crate::webdav::base64_encode(pair.as_bytes())),
                ));
            }
            _ => return false,
        }
        job.url = url.to_string();
        true
    }
}

/// Whether a failed job's error `code` means the server wants a (different)
/// login that the user can type: `auth_failed` (FTP, SFTP) or `http_401`
/// (HTTP, WebDAV).
pub fn wants_login(protocol: Protocol, code: &str) -> bool {
    match protocol {
        Protocol::Ftp | Protocol::Sftp => code == "auth_failed",
        Protocol::Http | Protocol::WebDav => code == "http_401",
        _ => false,
    }
}

impl StartOptions {
    /// Put these settings on `job`.
    pub fn apply(&self, job: &mut DownloadJob) {
        job.tags = self.tags.clone();
        job.torrent = self.torrent.clone();
        if let Some(login) = &self.login {
            login.apply(job);
        }
    }

    /// The settings of an existing job (to start it again). The login is
    /// not read back from the job.
    pub fn of(job: &DownloadJob) -> Self {
        Self {
            tags: job.tags.clone(),
            torrent: job.torrent.clone(),
            login: None,
        }
    }
}

/// The [`DownloadJob`] for a GUI [`DownloadCommand::Start`].
pub fn gui_job(
    url: &str,
    output_path: &str,
    is_advanced: bool,
    verify_iso: bool,
    expected_sha256: Option<String>,
) -> DownloadJob {
    let mut job = DownloadJob::new(url);
    job.output = Some(match protocol::detect(url) {
        // yt-dlp picks the file name; the GUI passes a file path.
        Protocol::Video => std::path::Path::new(output_path)
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| ".".into()),
        _ => output_path.to_string(),
    });
    job.advanced = is_advanced;
    job.verify_iso = verify_iso;
    job.sha256 = expected_sha256;
    // Continue a `.part` left by a cancelled attempt.
    job.resume = true;
    job
}

/// A job tracked by the worker.
struct Tracked {
    gui_id: JobId,
    output_path: String,
    saved: Option<String>,
    /// Remove it from the source once it stops ([`DownloadCommand::Remove`]
    /// of a job that was still running).
    remove_when_done: bool,
    /// URL and output as the source stored them. A daemon that comes back
    /// may be another one (its queue deleted, another config dir) whose ids
    /// start again at 1: the same id is then a different download.
    identity: (String, Option<String>),
    /// This run was refused: another download is writing to its file.
    in_use: bool,
}

/// What a card says first of a file that another download is writing to. The
/// engine's own text, with the path and the process, comes after an empty line.
/// Not "after it finishes": Retry would replace the complete file.
const IN_USE: &str = "Another download is already saving this file. Nothing was changed. \
                      Try again only if it stops before the end.";

/// The daemon does not know the method: `DaemonSource` turns an
/// [`RpcError`](crate::daemon::protocol::RpcError) into its `Display`,
/// `"<message> (code <code>)"`; a test ties the two together.
fn is_method_not_found(error: &str) -> bool {
    error.ends_with(&format!(
        "(code {})",
        crate::daemon::protocol::codes::METHOD_NOT_FOUND
    ))
}

fn identity(job: &DownloadJob) -> (String, Option<String>) {
    // The daemon hides credentials and, if its settings say so, secrets.
    let url = crate::queue::strip_userinfo(&job.url);
    (crate::privacy::mask_link(&url), job.output.clone())
}

struct Worker {
    source: Box<dyn JobSource>,
    fallback: Config,
    tx: MpscSender<WorkerToGuiMessage>,
    /// By source job id
    jobs: HashMap<JobId, Tracked>,
    /// Frontend id to source job id
    by_gui: HashMap<JobId, JobId>,
    bandwidth: Option<BandwidthStatus>,
    bandwidth_at: Instant,
    /// Last when-done status sent (daemon only)
    when_done: Option<WhenDoneStatus>,
    when_done_at: Instant,
    /// The daemon of this connection has no when-done (it answered
    /// `METHOD_NOT_FOUND`): not asked again until the next connection.
    when_done_missing: bool,
    /// Jobs of a daemon that stopped answering, by frontend id. They may
    /// still run there, so they are never started again in this process
    /// while that daemon could still be writing their files.
    lost: HashMap<JobId, (JobId, Tracked)>,
    reconnect: Reconnect,
}

impl Worker {
    fn new(
        source: Box<dyn JobSource>,
        fallback: Config,
        tx: MpscSender<WorkerToGuiMessage>,
    ) -> Self {
        Self {
            source,
            fallback,
            tx,
            jobs: HashMap::new(),
            by_gui: HashMap::new(),
            bandwidth: None,
            bandwidth_at: Instant::now(),
            when_done: None,
            when_done_at: Instant::now(),
            when_done_missing: false,
            lost: HashMap::new(),
            reconnect: reconnect_to_daemon(),
        }
    }

    fn send(&self, message: WorkerToGuiMessage) {
        let _ = self.tx.send(message);
    }

    fn run(mut self, commands: MpscReceiver<DownloadCommand>) {
        self.announce();
        loop {
            match commands.recv_timeout(Duration::from_millis(50)) {
                Ok(command) => self.command(command),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    // The app is closing. A daemon's downloads keep running;
                    // local ones stop with their partial data kept.
                    if !self.source.is_daemon() {
                        for job_id in self.jobs.keys() {
                            let _ = self.source.cancel(*job_id);
                        }
                    }
                    break;
                }
            }
            for event in self.source.poll_events() {
                self.event(event);
            }
            if !self.source.is_connected() {
                self.daemon_lost();
            }
            if self.bandwidth_at.elapsed() >= BANDWIDTH_POLL {
                self.refresh_bandwidth(false);
            }
            if self.when_done_at.elapsed() >= WHEN_DONE_POLL {
                self.refresh_when_done(false);
            }
        }
    }

    /// Where downloads run, the bandwidth status and (with a daemon) the
    /// jobs already in its queue.
    fn announce(&mut self) {
        self.send(WorkerToGuiMessage::Backend {
            daemon: self.source.is_daemon(),
            label: self.source.label(),
            download_dir: self.source.download_dir(),
        });
        self.refresh_bandwidth(true);
        // A new connection: maybe another daemon.
        self.when_done = None;
        self.when_done_missing = false;
        self.refresh_when_done(true);
        let mut infos = self.source.snapshot();
        infos.sort_by_key(|info| info.id);
        for info in infos {
            self.attach(info);
        }
    }

    fn attach(&mut self, info: JobInfo) {
        if self.jobs.contains_key(&info.id) {
            return;
        }
        let gui_id = ATTACHED_ID_BASE + info.id;
        let output_path = info
            .path
            .clone()
            .or_else(|| info.job.output.clone())
            .unwrap_or_default();
        self.jobs.insert(
            info.id,
            Tracked {
                gui_id,
                output_path,
                saved: info.path.clone(),
                remove_when_done: false,
                identity: identity(&info.job),
                in_use: false,
            },
        );
        self.by_gui.insert(gui_id, info.id);
        self.send(WorkerToGuiMessage::Attached {
            id: gui_id,
            info: Box::new(info),
        });
    }

    fn refresh_bandwidth(&mut self, always: bool) {
        self.bandwidth_at = Instant::now();
        if let Ok(status) = self.source.bandwidth()
            && (always || self.bandwidth.as_ref() != Some(&status))
        {
            self.bandwidth = Some(status.clone());
            self.send(WorkerToGuiMessage::Bandwidth { status });
        }
    }

    /// Only a daemon has a when-done action. An older daemon without it
    /// answers `METHOD_NOT_FOUND`: nothing is sent, and it is not asked
    /// again until the next connection ([`Self::announce`]). Other failures
    /// are asked again at the next poll.
    fn refresh_when_done(&mut self, always: bool) {
        self.when_done_at = Instant::now();
        if !self.source.is_daemon() {
            self.when_done = None;
            return;
        }
        if self.when_done_missing {
            return;
        }
        match self.source.when_done() {
            Ok(status) => {
                if always || self.when_done.as_ref() != Some(&status) {
                    self.when_done = Some(status.clone());
                    self.send(WorkerToGuiMessage::WhenDone { status });
                }
            }
            Err(e) if is_method_not_found(&e) => self.when_done_missing = true,
            // A passing failure: ask again at the next poll.
            Err(_) => {}
        }
    }

    fn when_done_answer(&mut self, answer: Result<WhenDoneStatus, String>, what: &str) {
        self.when_done_at = Instant::now();
        match answer {
            Ok(status) => {
                self.when_done = Some(status.clone());
                self.send(WorkerToGuiMessage::WhenDone { status });
            }
            Err(e) => self.send(WorkerToGuiMessage::Notice {
                text: format!("Could not {what}: {e}"),
            }),
        }
    }

    fn command(&mut self, command: DownloadCommand) {
        match command {
            DownloadCommand::Start {
                id,
                url,
                output_path,
                is_advanced,
                verify_iso,
                expected_sha256,
                scheduled_at,
                options,
            } => {
                self.send(WorkerToGuiMessage::StatusUpdate {
                    id,
                    text: format!("Initializing: {}", crate::queue::redact_url(&url)),
                });
                let mut job = gui_job(&url, &output_path, is_advanced, verify_iso, expected_sha256);
                options.apply(&mut job);
                let submitted = identity(&job);
                match self.source.submit_at(job, scheduled_at) {
                    Ok(job_id) => {
                        // The daemon trims the URL and resolves the output.
                        let identity = self
                            .source
                            .get(job_id)
                            .map(|info| identity(&info.job))
                            .unwrap_or(submitted);
                        self.jobs.insert(
                            job_id,
                            Tracked {
                                gui_id: id,
                                output_path,
                                saved: None,
                                remove_when_done: false,
                                identity,
                                in_use: false,
                            },
                        );
                        self.by_gui.insert(id, job_id);
                    }
                    Err(message) => self.send(WorkerToGuiMessage::Error { id, message }),
                }
            }
            DownloadCommand::Cancel { id } => {
                if let Some(job_id) = self.by_gui.get(&id)
                    && self.source.cancel(*job_id).is_ok()
                {
                    self.send(WorkerToGuiMessage::StatusUpdate {
                        id,
                        text: "Cancelling download...".into(),
                    });
                }
            }
            DownloadCommand::Resume { id } => {
                let Some(job_id) = self.by_gui.get(&id).copied() else {
                    if self.lost.contains_key(&id) {
                        self.resume_lost(id);
                    } else {
                        self.send(WorkerToGuiMessage::Forgotten { id });
                    }
                    return;
                };
                if let Err(message) = self.source.resume(job_id) {
                    if self.source.get(job_id).is_some() {
                        // It is there but cannot resume (e.g. it already runs).
                        self.send(WorkerToGuiMessage::Error { id, message });
                    } else {
                        self.forget(job_id);
                        self.send(WorkerToGuiMessage::Forgotten { id });
                    }
                }
            }
            DownloadCommand::Remove { id } => {
                let Some(job_id) = self.by_gui.get(&id).copied() else {
                    return;
                };
                let finished = self
                    .source
                    .get(job_id)
                    .is_none_or(|info| info.state.is_finished());
                if finished {
                    let _ = self.source.remove(job_id);
                    self.forget(job_id);
                } else if let Some(tracked) = self.jobs.get_mut(&job_id) {
                    tracked.remove_when_done = true;
                    let _ = self.source.cancel(job_id);
                }
            }
            DownloadCommand::PauseAll => {
                for job_id in self.jobs.keys() {
                    // Jobs that already finished refuse; they report their own end.
                    let _ = self.source.pause(*job_id);
                }
            }
            DownloadCommand::ConfigChanged { config } => {
                // Also for the queue this process starts if the daemon stops.
                self.fallback = (*config).clone();
                if !self.source.set_config(*config) && self.source.is_daemon() {
                    self.send(WorkerToGuiMessage::Notice {
                        text: "The KGet daemon did not reload config.json (an older daemon, or \
                               the file cannot be read); restart it to use the changes."
                            .into(),
                    });
                }
            }
            DownloadCommand::SetMetered { on } => match self.source.set_metered(on) {
                Ok(status) => {
                    self.bandwidth = Some(status.clone());
                    self.bandwidth_at = Instant::now();
                    self.send(WorkerToGuiMessage::Bandwidth { status });
                }
                Err(e) => self.send(WorkerToGuiMessage::Notice {
                    text: format!("Could not switch metered mode: {e}"),
                }),
            },
            DownloadCommand::SetWhenDone { setting } => {
                let answer = self.source.set_when_done(setting);
                self.when_done_answer(answer, "set what happens when the queue finishes");
            }
            DownloadCommand::CancelWhenDone => {
                let answer = self.source.cancel_when_done();
                self.when_done_answer(answer, "cancel the countdown");
            }
        }
    }

    fn forget(&mut self, job_id: JobId) {
        if let Some(tracked) = self.jobs.remove(&job_id) {
            self.by_gui.remove(&tracked.gui_id);
        }
    }

    fn event(&mut self, event: JobEvent) {
        let job_id = event.id();
        if !self.jobs.contains_key(&job_id) {
            // Added by another client (or before this one subscribed).
            match (&event, self.source.get(job_id)) {
                (JobEvent::Removed { .. }, _) | (_, None) => return,
                (_, Some(info)) => {
                    // The snapshot already shows this event's effect.
                    self.attach(info);
                    return;
                }
            }
        }
        let gone = matches!(event, JobEvent::Removed { .. });
        let source = &self.source;
        let Some(tracked) = self.jobs.get_mut(&job_id) else {
            return;
        };
        // As it starts, it gets another file name if its own is taken.
        if let JobEvent::Download {
            event: JsonEvent::Started { .. },
            ..
        } = &event
            && let Some(info) = source.get(job_id)
        {
            tracked.identity = identity(&info.job);
        }
        let (message, stopped) = translate(|id| source.get(id), tracked, event);
        let remove = stopped && tracked.remove_when_done;
        if let Some(m) = message {
            self.send(m);
        }
        if remove {
            let _ = self.source.remove(job_id);
        }
        if remove || gone {
            self.forget(job_id);
        }
    }

    /// The daemon's event stream ended: say so, and run new jobs here.
    fn daemon_lost(&mut self) {
        let gui_ids: Vec<JobId> = self.jobs.values().map(|t| t.gui_id).collect();
        for id in gui_ids {
            self.send(WorkerToGuiMessage::Error {
                id,
                message: "Lost the KGet daemon (it stopped or does not answer). If it is still \
                          running, the download goes on there; reopen KGet to see it."
                    .into(),
            });
        }
        self.by_gui.clear();
        for (job_id, tracked) in self.jobs.drain() {
            self.lost.insert(tracked.gui_id, (job_id, tracked));
        }
        self.source = Box::new(LocalSource::new(local_queue(self.fallback.clone())));
        self.send(WorkerToGuiMessage::Notice {
            text: "The KGet daemon stopped or does not answer; new downloads run in this app."
                .into(),
        });
        self.send(WorkerToGuiMessage::Backend {
            daemon: false,
            label: self.source.label(),
            download_dir: None,
        });
        self.refresh_bandwidth(true);
    }

    /// Resume or Retry of a job from a daemon that stopped answering. Asks
    /// that daemon again; never starts the job in this process while the
    /// daemon may still be writing its file.
    fn resume_lost(&mut self, id: JobId) {
        let Some((job_id, known)) = self
            .lost
            .get(&id)
            .map(|(job_id, tracked)| (*job_id, tracked.identity.clone()))
        else {
            return;
        };
        let Some(daemon) = (self.reconnect)() else {
            self.send(WorkerToGuiMessage::Error {
                id,
                message: "The KGet daemon still does not answer. This download may still be \
                          running there, so it is not started again here (two copies would \
                          write the same file). Start the daemon or reopen KGet to see it."
                    .into(),
            });
            return;
        };
        if daemon
            .get(job_id)
            .is_none_or(|info| identity(&info.job) != known)
        {
            // The daemon no longer has it (or the id is now another
            // download): nothing else writes this file.
            self.lost.remove(&id);
            self.send(WorkerToGuiMessage::Forgotten { id });
            return;
        }
        let busy = self
            .source
            .snapshot()
            .iter()
            .any(|info| !info.state.is_finished());
        if busy {
            self.send(WorkerToGuiMessage::Error {
                id,
                message: "The KGet daemon is back and still has this download. Downloads \
                          started since then run in this app, so it keeps them; reopen KGet \
                          to see this one in the daemon."
                    .into(),
            });
            return;
        }
        self.use_daemon_again(daemon);
        if let Some(job_id) = self.by_gui.get(&id).copied()
            && let Some(info) = self.source.get(job_id)
            && matches!(
                info.state,
                DownloadState::Paused | DownloadState::Failed | DownloadState::Cancelled
            )
            && let Err(message) = self.source.resume(job_id)
        {
            self.send(WorkerToGuiMessage::Error { id, message });
        }
    }

    /// Go back to a daemon that answers again: its jobs get their cards
    /// back with their current state, and new downloads go there.
    fn use_daemon_again(&mut self, daemon: Box<dyn JobSource>) {
        let mut local = std::mem::replace(&mut self.source, daemon);
        local.shutdown();
        // Jobs of this process are all finished; their cards stay as they are.
        self.jobs.clear();
        self.by_gui.clear();
        let lost: Vec<_> = self.lost.drain().collect();
        for (gui_id, (job_id, tracked)) in lost {
            let Some(info) = self
                .source
                .get(job_id)
                .filter(|info| identity(&info.job) == tracked.identity)
            else {
                continue;
            };
            self.jobs.insert(job_id, tracked);
            self.by_gui.insert(gui_id, job_id);
            // Refreshes the card in place.
            self.send(WorkerToGuiMessage::Attached {
                id: gui_id,
                info: Box::new(info),
            });
        }
        self.send(WorkerToGuiMessage::Notice {
            text: "The KGet daemon answers again; downloads run there.".into(),
        });
        self.announce();
    }
}

/// Translate one source event into a frontend message; the flag is `true`
/// when the job stopped (finished, failed, cancelled or paused).
fn translate(
    get: impl Fn(JobId) -> Option<JobInfo>,
    tracked: &mut Tracked,
    event: JobEvent,
) -> (Option<WorkerToGuiMessage>, bool) {
    let id = tracked.gui_id;
    match event {
        JobEvent::Download { event, .. } => {
            let message = match event {
                JsonEvent::Progress {
                    bytes,
                    total,
                    percent,
                    speed_bps,
                    eta_secs,
                    progress,
                } => Some(WorkerToGuiMessage::Progress {
                    id,
                    fraction: percent.map(|p| p / 100.0).or(progress).unwrap_or(0.0) as f32,
                    bytes,
                    total,
                    speed_bps,
                    eta_secs,
                }),
                JsonEvent::Status { message } => {
                    Some(WorkerToGuiMessage::StatusUpdate { id, text: message })
                }
                JsonEvent::Saved {
                    path,
                    bytes,
                    kept_existing,
                } => {
                    tracked.saved = Some(path.clone());
                    Some(WorkerToGuiMessage::Saved {
                        id,
                        path,
                        bytes,
                        kept_existing,
                    })
                }
                JsonEvent::TorrentStats(stats) => {
                    Some(WorkerToGuiMessage::TorrentStats { id, stats: *stats })
                }
                JsonEvent::RuleCommand {
                    rule,
                    program,
                    ok,
                    message,
                    output,
                    ..
                } => Some(WorkerToGuiMessage::RuleCommand {
                    id,
                    rule,
                    program,
                    ok,
                    message,
                    output,
                }),
                // Comes before the job's `Failed` state, so the frontend
                // knows why the Error that follows happened.
                JsonEvent::Error { code, .. }
                    if wants_login(protocol::detect(&tracked.identity.0), &code) =>
                {
                    Some(WorkerToGuiMessage::LoginRequired { id })
                }
                // Also before that state, which has only the text.
                JsonEvent::Error { code, .. } => {
                    tracked.in_use = code == "destination_in_use";
                    None
                }
                _ => None,
            };
            (message, false)
        }
        JobEvent::State {
            id: job_id,
            state,
            error,
        } => match state {
            DownloadState::Queued => (
                Some(WorkerToGuiMessage::Queued {
                    id,
                    scheduled_at: get(job_id).and_then(|info| info.scheduled_at),
                }),
                false,
            ),
            DownloadState::Running => {
                // Of the run before.
                tracked.saved = None;
                tracked.in_use = false;
                (Some(WorkerToGuiMessage::Started { id }), false)
            }
            DownloadState::Verifying => (
                Some(WorkerToGuiMessage::StatusUpdate {
                    id,
                    text: "Verifying checksum...".into(),
                }),
                false,
            ),
            DownloadState::Completed => {
                let path = tracked
                    .saved
                    .clone()
                    .or_else(|| get(job_id).and_then(|i| i.path))
                    .unwrap_or_else(|| tracked.output_path.clone());
                (Some(WorkerToGuiMessage::Completed { id, path }), true)
            }
            DownloadState::Failed => {
                let mut message = error.unwrap_or_else(|| "Download failed".into());
                if tracked.in_use {
                    message = format!("{IN_USE}\n\n{message}");
                }
                (Some(WorkerToGuiMessage::Error { id, message }), true)
            }
            DownloadState::Paused => (Some(WorkerToGuiMessage::Paused { id }), true),
            DownloadState::Cancelled => (Some(WorkerToGuiMessage::Cancelled { id }), true),
        },
        JobEvent::Removed { .. } => (Some(WorkerToGuiMessage::Removed { id }), true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tracked() -> Tracked {
        Tracked {
            gui_id: 7,
            output_path: "/tmp/a.iso".into(),
            saved: None,
            remove_when_done: false,
            identity: (
                "https://example.com/a.iso".into(),
                Some("/tmp/a.iso".into()),
            ),
            in_use: false,
        }
    }

    fn state(state: DownloadState) -> JobEvent {
        JobEvent::State {
            id: 1,
            state,
            error: None,
        }
    }

    /// The desktop app's tray counts a download from its first message, so
    /// the worker answers Start before it submits the job (which may then
    /// wait in the queue).
    #[test]
    fn start_is_answered_before_the_job_runs() {
        let dir = tempfile::tempdir().unwrap();
        let manager = JobManager::with_concurrency(Config::default(), 1);
        manager.set_record_history(false);
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let (msg_tx, msg_rx) = std::sync::mpsc::channel();
        let _worker = spawn_download_worker_with_manager(manager, cmd_rx, msg_tx);
        cmd_tx
            .send(DownloadCommand::Start {
                id: 9,
                url: "http://127.0.0.1:9/never.iso".into(),
                output_path: dir.path().join("never.iso").to_string_lossy().into_owned(),
                is_advanced: false,
                verify_iso: false,
                expected_sha256: None,
                scheduled_at: None,
                options: StartOptions::default(),
            })
            .unwrap();
        // Messages about the app (where downloads run, bandwidth) come first.
        let first = std::iter::from_fn(|| msg_rx.recv_timeout(Duration::from_secs(5)).ok())
            .find(|m| m.job_id().is_some())
            .unwrap();
        assert!(
            matches!(&first, WorkerToGuiMessage::StatusUpdate { id: 9, text } if text.starts_with("Initializing")),
            "{first}"
        );
    }

    /// Neutral stand-in for a typed password in these tests.
    const LOGIN_FIXTURE: &str = "kge-100-login-fixture";

    fn login() -> Login {
        Login {
            user: "alice".into(),
            password: LOGIN_FIXTURE.into(),
        }
    }

    #[test]
    fn a_login_goes_in_the_url_or_in_a_header_and_debug_hides_it() {
        let mut ftp = DownloadJob::new("ftp://files.example.com/a.iso");
        assert!(login().apply(&mut ftp));
        assert_eq!(
            ftp.url,
            format!("ftp://alice:{LOGIN_FIXTURE}@files.example.com/a.iso")
        );

        // '%', '@', ':' and '/' reach the engine as typed (it decodes).
        let odd = Login {
            user: "al%41ce@corp".into(),
            password: format!("{LOGIN_FIXTURE}%41@:/"),
        };
        let mut job = DownloadJob::new("ftp://files.example.com/a.iso");
        assert!(odd.apply(&mut job));
        let url = url::Url::parse(&job.url).unwrap();
        assert_eq!(url.host_str(), Some("files.example.com"));
        assert_eq!(urlencoding::decode(url.username()).unwrap(), odd.user);
        assert_eq!(
            urlencoding::decode(url.password().unwrap()).unwrap(),
            odd.password
        );

        // An empty password leaves the keychain to the engine.
        let mut sftp = DownloadJob::new("sftp://host.example.com/a.iso");
        let user_only = Login {
            password: String::new(),
            ..login()
        };
        assert!(user_only.apply(&mut sftp));
        assert_eq!(sftp.url, "sftp://alice@host.example.com/a.iso");

        let mut http = DownloadJob::new("https://bob@example.com/a.iso");
        assert!(login().apply(&mut http));
        assert_eq!(http.url, "https://example.com/a.iso");
        let expected = crate::webdav::base64_encode(format!("alice:{LOGIN_FIXTURE}").as_bytes());
        assert_eq!(
            http.headers,
            vec![("Authorization".to_string(), format!("Basic {expected}"))]
        );

        let mut torrent = DownloadJob::new("magnet:?xt=urn:btih:abc");
        assert!(!login().apply(&mut torrent));

        let shown = format!("{:?}", login());
        assert!(shown.contains("alice") && !shown.contains(LOGIN_FIXTURE));
        assert!(
            !format!(
                "{:?}",
                StartOptions {
                    login: Some(login()),
                    ..Default::default()
                }
            )
            .contains(LOGIN_FIXTURE)
        );
    }

    #[test]
    fn a_refused_login_is_announced_before_the_error() {
        let mut ftp = tracked();
        ftp.identity.0 = "ftp://files.example.com/a.iso".into();
        let error = |code: &str| JobEvent::Download {
            id: 1,
            event: JsonEvent::Error {
                code: code.into(),
                message: "refused".into(),
                retryable: false,
            },
        };
        let (m, stopped) = translate(|_| None, &mut ftp, error("auth_failed"));
        assert!(matches!(
            m,
            Some(WorkerToGuiMessage::LoginRequired { id: 7 })
        ));
        assert!(!stopped);
        // HTTP asks on 401; other codes and protocols do not.
        let (m, _) = translate(|_| None, &mut tracked(), error("http_401"));
        assert!(matches!(
            m,
            Some(WorkerToGuiMessage::LoginRequired { id: 7 })
        ));
        let (m, _) = translate(|_| None, &mut tracked(), error("http_404"));
        assert!(m.is_none());
        assert!(!wants_login(Protocol::Torrent, "http_401"));
        assert!(!wants_login(Protocol::Ftp, "http_401"));
    }

    /// Told by the code of the event, never by its text.
    #[test]
    fn a_file_that_another_download_saves_is_explained_first() {
        let mut job = tracked();
        let error = |code: &str| JobEvent::Download {
            id: 1,
            event: JsonEvent::Error {
                code: code.into(),
                message: "long text".into(),
                retryable: false,
            },
        };
        let mut failed = |code: &str| {
            translate(|_| None, &mut job, state(DownloadState::Running));
            assert!(translate(|_| None, &mut job, error(code)).0.is_none());
            let end = JobEvent::State {
                id: 1,
                state: DownloadState::Failed,
                error: Some("long text".into()),
            };
            match translate(|_| None, &mut job, end) {
                (Some(WorkerToGuiMessage::Error { message, .. }), true) => message,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(
            failed("destination_in_use"),
            format!("{IN_USE}\n\nlong text")
        );
        // The next run failed for another reason.
        assert_eq!(failed("error"), "long text");
    }

    #[test]
    fn a_rules_command_reaches_the_card_without_stopping_the_job() {
        let event = JobEvent::Download {
            id: 1,
            event: JsonEvent::RuleCommand {
                rule: "Notify".into(),
                program: "notify".into(),
                ok: false,
                exit_code: Some(2),
                message: "notify exited with exit status: 2".into(),
                output: "no display".into(),
            },
        };
        let (m, stopped) = translate(|_| None, &mut tracked(), event);
        assert!(!stopped);
        let Some(m) = m else { panic!("no message") };
        assert_eq!(m.job_id(), Some(7));
        assert!(matches!(
            &m,
            WorkerToGuiMessage::RuleCommand { rule, program, ok: false, message, output, .. }
                if rule == "Notify" && program == "notify" && message.ends_with("2")
                    && output == "no display"
        ));
        assert_eq!(
            m.to_string(),
            "[7] Rule 'Notify': notify exited with exit status: 2"
        );
    }

    #[test]
    fn the_file_of_a_run_reaches_the_card_and_is_not_of_the_next_run() {
        let mut job = tracked();
        let saved = JobEvent::Download {
            id: 1,
            event: JsonEvent::Saved {
                path: "/dl/live 1.mp4".into(),
                bytes: 2048,
                kept_existing: Some(false),
            },
        };
        let (m, stopped) = translate(|_| None, &mut job, saved);
        assert!(!stopped);
        let Some(m) = m else { panic!("no message") };
        assert_eq!(m.job_id(), Some(7));
        assert_eq!(m.to_string(), "[7] Saved: /dl/live 1.mp4");
        assert!(matches!(
            m,
            WorkerToGuiMessage::Saved {
                bytes: 2048,
                kept_existing: Some(false),
                ..
            }
        ));

        translate(|_| None, &mut job, state(DownloadState::Paused));
        translate(|_| None, &mut job, state(DownloadState::Running));
        let (done, _) = translate(|_| None, &mut job, state(DownloadState::Completed));
        let Some(WorkerToGuiMessage::Completed { path, .. }) = done else {
            panic!("not completed")
        };
        assert_eq!(path, job.output_path);
    }

    #[test]
    fn paused_and_cancelled_jobs_end_with_their_own_message() {
        let (paused, done) = translate(|_| None, &mut tracked(), state(DownloadState::Paused));
        assert!(done);
        assert!(matches!(paused, Some(WorkerToGuiMessage::Paused { id: 7 })));
        let (cancelled, done) =
            translate(|_| None, &mut tracked(), state(DownloadState::Cancelled));
        assert!(done);
        assert!(matches!(
            cancelled,
            Some(WorkerToGuiMessage::Cancelled { id: 7 })
        ));
    }

    /// A worker on a local queue, its command sender and its messages.
    fn local_worker() -> (
        JobManager,
        std::sync::mpsc::Sender<DownloadCommand>,
        std::sync::mpsc::Receiver<WorkerToGuiMessage>,
    ) {
        let manager = JobManager::with_concurrency(Config::default(), 1);
        manager.set_record_history(false);
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let (msg_tx, msg_rx) = std::sync::mpsc::channel();
        let _ = spawn_download_worker_with_manager(manager.clone(), cmd_rx, msg_tx);
        (manager, cmd_tx, msg_rx)
    }

    fn wait_for(
        rx: &std::sync::mpsc::Receiver<WorkerToGuiMessage>,
        what: impl Fn(&WorkerToGuiMessage) -> bool,
    ) -> WorkerToGuiMessage {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let m = rx.recv_timeout(left).expect("message from the worker");
            if what(&m) {
                return m;
            }
        }
    }

    fn start(id: JobId, dir: &std::path::Path, scheduled_at: Option<u64>) -> DownloadCommand {
        DownloadCommand::Start {
            id,
            url: "http://127.0.0.1:9/never.iso".into(),
            output_path: dir.join("never.iso").to_string_lossy().into_owned(),
            is_advanced: false,
            verify_iso: false,
            expected_sha256: None,
            scheduled_at,
            options: StartOptions::default(),
        }
    }

    #[test]
    fn the_worker_says_where_downloads_run_and_the_bandwidth_first() {
        let (_manager, _tx, rx) = local_worker();
        let first = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(
            matches!(&first, WorkerToGuiMessage::Backend { daemon: false, .. }),
            "{first}"
        );
        let second = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(
            matches!(second, WorkerToGuiMessage::Bandwidth { .. }),
            "{second}"
        );
        assert_eq!(first.job_id(), None);
        assert_eq!(first.id(), 0);
    }

    #[test]
    fn a_scheduled_start_waits_and_remove_takes_it_out_of_the_queue() {
        let dir = tempfile::tempdir().unwrap();
        let (manager, tx, rx) = local_worker();
        let later = manager.now() + 3600;
        tx.send(start(5, dir.path(), Some(later))).unwrap();
        let queued = wait_for(&rx, |m| {
            matches!(m, WorkerToGuiMessage::Queued { id: 5, .. })
        });
        assert!(
            matches!(queued, WorkerToGuiMessage::Queued { scheduled_at: Some(at), .. } if at == later),
            "{queued}"
        );
        assert_eq!(manager.list().len(), 1);

        // Still queued, so it is cancelled first and then forgotten.
        tx.send(DownloadCommand::Remove { id: 5 }).unwrap();
        wait_for(&rx, |m| {
            matches!(m, WorkerToGuiMessage::Cancelled { id: 5 })
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        while !manager.list().is_empty() {
            assert!(Instant::now() < deadline, "job still in the queue");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn resume_keeps_the_job_and_its_start_time() {
        let dir = tempfile::tempdir().unwrap();
        let (manager, tx, rx) = local_worker();
        let later = manager.now() + 3600;
        tx.send(start(3, dir.path(), Some(later))).unwrap();
        wait_for(&rx, |m| {
            matches!(m, WorkerToGuiMessage::Queued { id: 3, .. })
        });
        tx.send(DownloadCommand::PauseAll).unwrap();
        wait_for(&rx, |m| matches!(m, WorkerToGuiMessage::Paused { id: 3 }));
        let job_id = manager.list()[0].id;

        tx.send(DownloadCommand::Resume { id: 3 }).unwrap();
        let queued = wait_for(&rx, |m| {
            matches!(m, WorkerToGuiMessage::Queued { id: 3, .. })
        });
        assert!(
            matches!(queued, WorkerToGuiMessage::Queued { scheduled_at: Some(at), .. } if at == later),
            "{queued}"
        );
        // The same job, still waiting for its time.
        let jobs = manager.list();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].id, job_id);
        assert!(jobs[0].is_waiting_for_schedule(manager.now()));

        // A job the queue does not have is answered with Forgotten.
        tx.send(DownloadCommand::Resume { id: 99 }).unwrap();
        wait_for(&rx, |m| {
            matches!(m, WorkerToGuiMessage::Forgotten { id: 99 })
        });
    }

    #[test]
    fn a_started_job_is_known_by_its_new_file_name() {
        let dir = tempfile::tempdir().unwrap();
        let config = Config::default();
        let manager = JobManager::with_concurrency(config.clone(), 1);
        manager.set_record_history(false);
        let source = LocalSource::new(manager.clone());
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut worker = Worker::new(Box::new(source), config, tx);
        worker.command(start(1, dir.path(), Some(manager.now() + 3600)));
        let job_id = manager.list()[0].id;
        manager.cancel(job_id).unwrap();
        let mut renamed = manager.remove(job_id).unwrap();
        renamed.job.output = Some(dir.path().join("never (1).iso").to_string_lossy().into());
        assert!(manager.restore(renamed.clone()));
        worker.event(JobEvent::Download {
            id: job_id,
            event: JsonEvent::Started {
                url: renamed.job.url.clone(),
                protocol: "http".into(),
                advanced: false,
                output: renamed.job.output.clone().unwrap(),
            },
        });
        assert_eq!(worker.jobs[&job_id].identity, identity(&renamed.job));
    }

    /// A daemon that can stop answering and come back: a local queue that
    /// says it is the daemon's, and that outlives the worker's connection.
    struct FlakyDaemon {
        inner: LocalSource,
        alive: std::sync::Arc<std::sync::atomic::AtomicBool>,
    }

    impl JobSource for FlakyDaemon {
        fn label(&self) -> String {
            "daemon".into()
        }
        fn submit(&self, job: DownloadJob) -> Result<JobId, String> {
            self.inner.submit(job)
        }
        fn submit_at(&self, job: DownloadJob, at: Option<u64>) -> Result<JobId, String> {
            self.inner.submit_at(job, at)
        }
        fn pause(&self, id: JobId) -> Result<(), String> {
            self.inner.pause(id)
        }
        fn resume(&self, id: JobId) -> Result<(), String> {
            self.inner.resume(id)
        }
        fn cancel(&self, id: JobId) -> Result<(), String> {
            self.inner.cancel(id)
        }
        fn remove(&self, id: JobId) -> Result<(), String> {
            self.inner.remove(id)
        }
        fn snapshot(&self) -> Vec<JobInfo> {
            self.inner.snapshot()
        }
        fn get(&self, id: JobId) -> Option<JobInfo> {
            self.inner.get(id)
        }
        fn poll_events(&mut self) -> Vec<JobEvent> {
            self.inner.poll_events()
        }
        fn history(
            &self,
            query: &crate::queue::HistoryQuery,
        ) -> Result<Vec<crate::queue::HistoryEntry>, String> {
            self.inner.history(query)
        }
        fn shutdown(&mut self) {}
        fn is_daemon(&self) -> bool {
            true
        }
        fn is_connected(&self) -> bool {
            self.alive.load(std::sync::atomic::Ordering::Relaxed)
        }
    }

    type Flaky = (
        JobManager,
        std::sync::Arc<std::sync::atomic::AtomicBool>,
        std::sync::mpsc::Sender<DownloadCommand>,
        std::sync::mpsc::Receiver<WorkerToGuiMessage>,
    );

    /// A worker on a [`FlakyDaemon`] whose reconnect works while it is alive.
    fn flaky_worker() -> Flaky {
        flaky_worker_back_on(None)
    }

    /// As [`flaky_worker`]; the daemon that answers again is `back`, if
    /// given (another daemon), instead of the first one.
    fn flaky_worker_back_on(back: Option<JobManager>) -> Flaky {
        use std::sync::atomic::Ordering::Relaxed;
        let daemon = JobManager::with_concurrency(Config::default(), 1);
        daemon.set_record_history(false);
        let alive = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let first = FlakyDaemon {
            inner: LocalSource::new(daemon.clone()),
            alive: alive.clone(),
        };
        let connect = {
            let (daemon, alive) = (back.unwrap_or_else(|| daemon.clone()), alive.clone());
            move || FlakyDaemon {
                inner: LocalSource::new(daemon.clone()),
                alive: alive.clone(),
            }
        };
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let (msg_tx, rx) = std::sync::mpsc::channel();
        let mut worker = Worker::new(Box::new(first), Config::default(), msg_tx);
        worker.reconnect = {
            let alive = alive.clone();
            Box::new(move || {
                alive
                    .load(Relaxed)
                    .then(|| Box::new(connect()) as Box<dyn JobSource>)
            })
        };
        let _worker = thread::spawn(move || worker.run(cmd_rx));
        (daemon, alive, cmd_tx, rx)
    }

    #[test]
    fn without_a_daemon_only_some_downloads_run_at_a_time() {
        let dir = tempfile::tempdir().unwrap();
        // It takes connections and never answers.
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let link = format!("http://{}/f.iso", silent.local_addr().unwrap());
        let manager = local_queue(Config::default());
        manager.set_record_history(false);
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let (msg_tx, _rx) = std::sync::mpsc::channel();
        let _ = spawn_download_worker_with_manager(manager.clone(), cmd_rx, msg_tx);
        for id in 0..20 {
            let mut command = start(id, dir.path(), None);
            if let DownloadCommand::Start { url, .. } = &mut command {
                *url = link.clone();
            }
            cmd_tx.send(command).unwrap();
        }
        let count = |state| manager.list().iter().filter(|j| j.state == state).count();
        let deadline = Instant::now() + Duration::from_secs(10);
        while manager.list().len() < 20 || count(DownloadState::Running) < LOCAL_CONCURRENCY {
            assert!(Instant::now() < deadline, "the downloads did not start");
            thread::sleep(Duration::from_millis(10));
        }
        // One too many would start by now.
        thread::sleep(Duration::from_millis(200));
        assert_eq!(count(DownloadState::Running), LOCAL_CONCURRENCY);
        assert_eq!(count(DownloadState::Queued), 20 - LOCAL_CONCURRENCY);
        for job in manager.list() {
            let _ = manager.cancel(job.id);
        }
    }

    #[test]
    fn retry_after_the_daemon_is_lost_never_starts_a_second_copy() {
        use std::sync::atomic::Ordering::Relaxed;
        let dir = tempfile::tempdir().unwrap();
        let (daemon, alive, cmd_tx, rx) = flaky_worker();
        let later = daemon.now() + 3600;
        cmd_tx.send(start(4, dir.path(), Some(later))).unwrap();
        wait_for(&rx, |m| {
            matches!(m, WorkerToGuiMessage::Queued { id: 4, .. })
        });
        let job_id = daemon.list()[0].id;

        // The daemon stops answering: the card fails, new downloads run here.
        alive.store(false, Relaxed);
        wait_for(&rx, |m| {
            matches!(m, WorkerToGuiMessage::Error { id: 4, .. })
        });
        wait_for(&rx, |m| {
            matches!(m, WorkerToGuiMessage::Backend { daemon: false, .. })
        });

        // Retry while it is still silent: an error, never a fresh start.
        cmd_tx.send(DownloadCommand::Resume { id: 4 }).unwrap();
        let answer = wait_for(&rx, |m| {
            matches!(
                m,
                WorkerToGuiMessage::Error { id: 4, .. } | WorkerToGuiMessage::Forgotten { id: 4 }
            )
        });
        assert!(
            matches!(&answer, WorkerToGuiMessage::Error { message, .. } if message.contains("not started again")),
            "{answer}"
        );

        // It answers again: the same job, back on its card, still waiting.
        alive.store(true, Relaxed);
        cmd_tx.send(DownloadCommand::Resume { id: 4 }).unwrap();
        let back = wait_for(&rx, |m| {
            matches!(
                m,
                WorkerToGuiMessage::Attached { id: 4, .. }
                    | WorkerToGuiMessage::Forgotten { id: 4 }
            )
        });
        assert!(
            matches!(&back, WorkerToGuiMessage::Attached { info, .. }
                if info.id == job_id && info.scheduled_at == Some(later)),
            "{back}"
        );
        wait_for(&rx, |m| {
            matches!(m, WorkerToGuiMessage::Backend { daemon: true, .. })
        });
        assert_eq!(daemon.list().len(), 1, "no second job");

        // And it is followed there again: pausing it reaches the daemon.
        cmd_tx.send(DownloadCommand::PauseAll).unwrap();
        wait_for(&rx, |m| matches!(m, WorkerToGuiMessage::Paused { id: 4 }));
        assert_eq!(daemon.get(job_id).unwrap().state, DownloadState::Paused);
    }

    #[test]
    fn another_daemon_with_the_same_job_id_is_not_taken_for_the_lost_one() {
        use std::sync::atomic::Ordering::Relaxed;
        let dir = tempfile::tempdir().unwrap();
        // Another daemon (new queue): its first job, a paused download of
        // someone else, has the same id as the lost one.
        let other = JobManager::with_concurrency(Config::default(), 1);
        other.set_record_history(false);
        let mut theirs = DownloadJob::new("http://127.0.0.1:9/theirs.iso");
        theirs.output = Some(dir.path().join("theirs.iso").to_string_lossy().into_owned());
        let their_id = other.submit_scheduled(theirs, Some(other.now() + 3600));
        other.pause(their_id).unwrap();

        let (daemon, alive, cmd_tx, rx) = flaky_worker_back_on(Some(other.clone()));
        cmd_tx
            .send(start(4, dir.path(), Some(daemon.now() + 3600)))
            .unwrap();
        wait_for(&rx, |m| {
            matches!(m, WorkerToGuiMessage::Queued { id: 4, .. })
        });
        assert_eq!(daemon.list()[0].id, their_id, "same id in both queues");
        alive.store(false, Relaxed);
        wait_for(&rx, |m| {
            matches!(m, WorkerToGuiMessage::Backend { daemon: false, .. })
        });

        alive.store(true, Relaxed);
        cmd_tx.send(DownloadCommand::Resume { id: 4 }).unwrap();
        let answer = wait_for(&rx, |m| {
            matches!(
                m,
                WorkerToGuiMessage::Error { id: 4, .. }
                    | WorkerToGuiMessage::Forgotten { id: 4 }
                    | WorkerToGuiMessage::Attached { id: 4, .. }
            )
        });
        assert!(
            matches!(answer, WorkerToGuiMessage::Forgotten { id: 4 }),
            "{answer}"
        );
        // Their download is left alone.
        assert_eq!(other.get(their_id).unwrap().state, DownloadState::Paused);
    }

    #[test]
    fn a_daemon_back_while_this_app_downloads_or_without_the_job() {
        use std::sync::atomic::Ordering::Relaxed;
        let dir = tempfile::tempdir().unwrap();
        let (daemon, alive, cmd_tx, rx) = flaky_worker();
        let later = daemon.now() + 3600;
        cmd_tx.send(start(4, dir.path(), Some(later))).unwrap();
        wait_for(&rx, |m| {
            matches!(m, WorkerToGuiMessage::Queued { id: 4, .. })
        });
        let job_id = daemon.list()[0].id;
        alive.store(false, Relaxed);
        wait_for(&rx, |m| {
            matches!(m, WorkerToGuiMessage::Backend { daemon: false, .. })
        });

        // A download of this app waits for its time: the app keeps its
        // queue, and the daemon's job is left to the daemon.
        cmd_tx.send(start(5, dir.path(), Some(later))).unwrap();
        wait_for(&rx, |m| {
            matches!(m, WorkerToGuiMessage::Queued { id: 5, .. })
        });
        alive.store(true, Relaxed);
        cmd_tx.send(DownloadCommand::Resume { id: 4 }).unwrap();
        let answer = wait_for(&rx, |m| {
            matches!(
                m,
                WorkerToGuiMessage::Error { id: 4, .. }
                    | WorkerToGuiMessage::Forgotten { id: 4 }
                    | WorkerToGuiMessage::Attached { id: 4, .. }
            )
        });
        assert!(
            matches!(&answer, WorkerToGuiMessage::Error { message, .. } if message.contains("is back")),
            "{answer}"
        );

        // The daemon no longer has it: nothing writes its file, so the app
        // may start it again.
        daemon.cancel(job_id).unwrap();
        daemon.remove(job_id).unwrap();
        cmd_tx.send(DownloadCommand::Resume { id: 4 }).unwrap();
        wait_for(&rx, |m| {
            matches!(m, WorkerToGuiMessage::Forgotten { id: 4 })
        });
    }

    #[test]
    fn start_options_and_config_changes_reach_the_queue() {
        let dir = tempfile::tempdir().unwrap();
        let (manager, tx, rx) = local_worker();
        let mut options = StartOptions {
            tags: vec!["linux".into()],
            ..Default::default()
        };
        options.torrent.select.indices = vec![0, 2];
        let mut cmd = start(6, dir.path(), Some(manager.now() + 3600));
        if let DownloadCommand::Start { options: o, .. } = &mut cmd {
            *o = options.clone();
        }
        tx.send(cmd).unwrap();
        wait_for(&rx, |m| {
            matches!(m, WorkerToGuiMessage::Queued { id: 6, .. })
        });
        let job = manager.list()[0].job.clone();
        assert_eq!(job.tags, vec!["linux"]);
        assert_eq!(job.torrent.select.indices, vec![0, 2]);
        // The same settings come back from the job to start it again.
        assert_eq!(StartOptions::of(&job), options);

        let mut config = Config::default();
        config.rules_enabled = !manager.config().rules_enabled;
        tx.send(DownloadCommand::ConfigChanged {
            config: Box::new(config.clone()),
        })
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while manager.config().rules_enabled != config.rules_enabled {
            assert!(Instant::now() < deadline, "config not applied");
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// A daemon that cannot reload `config.json` (older than KGet 1.9, or a
    /// file it cannot read): the frontend is told, so it does not say the
    /// change is in use.
    #[test]
    fn a_daemon_that_does_not_reload_the_config_is_reported() {
        let (_daemon, _alive, tx, rx) = flaky_worker();
        tx.send(DownloadCommand::ConfigChanged {
            config: Box::new(Config::default()),
        })
        .unwrap();
        wait_for(
            &rx,
            |m| matches!(m, WorkerToGuiMessage::Notice { text } if text.contains("did not reload")),
        );
    }

    /// A daemon with a when-done setting that another client can change.
    struct WhenDoneDaemon {
        inner: LocalSource,
        status: std::sync::Arc<std::sync::Mutex<WhenDoneStatus>>,
        /// `when_done.get` fails with this (an older daemon, a passing failure)
        fails: Option<String>,
        /// Questions asked
        asked: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }

    impl JobSource for WhenDoneDaemon {
        fn label(&self) -> String {
            "daemon".into()
        }
        fn submit(&self, job: DownloadJob) -> Result<JobId, String> {
            self.inner.submit(job)
        }
        fn submit_at(&self, job: DownloadJob, at: Option<u64>) -> Result<JobId, String> {
            self.inner.submit_at(job, at)
        }
        fn pause(&self, id: JobId) -> Result<(), String> {
            self.inner.pause(id)
        }
        fn resume(&self, id: JobId) -> Result<(), String> {
            self.inner.resume(id)
        }
        fn cancel(&self, id: JobId) -> Result<(), String> {
            self.inner.cancel(id)
        }
        fn remove(&self, id: JobId) -> Result<(), String> {
            self.inner.remove(id)
        }
        fn snapshot(&self) -> Vec<JobInfo> {
            self.inner.snapshot()
        }
        fn get(&self, id: JobId) -> Option<JobInfo> {
            self.inner.get(id)
        }
        fn poll_events(&mut self) -> Vec<JobEvent> {
            self.inner.poll_events()
        }
        fn history(
            &self,
            query: &crate::queue::HistoryQuery,
        ) -> Result<Vec<crate::queue::HistoryEntry>, String> {
            self.inner.history(query)
        }
        fn shutdown(&mut self) {}
        fn is_daemon(&self) -> bool {
            true
        }
        fn when_done(&self) -> Result<WhenDoneStatus, String> {
            self.asked
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if let Some(e) = &self.fails {
                return Err(e.clone());
            }
            Ok(self.status.lock().unwrap().clone())
        }
        fn set_when_done(&self, setting: WhenDone) -> Result<WhenDoneStatus, String> {
            setting.validate()?;
            let mut status = self.status.lock().unwrap();
            status.setting = setting;
            Ok(status.clone())
        }
        fn cancel_when_done(&self) -> Result<WhenDoneStatus, String> {
            let mut status = self.status.lock().unwrap();
            status.cancelled = Some(status.pending.take().is_some());
            Ok(status.clone())
        }
    }

    #[test]
    fn the_daemons_when_done_is_shown_set_and_its_countdown_cancelled() {
        use crate::when_done::{Pending, WhenDoneAction};
        let manager = JobManager::with_concurrency(Config::default(), 1);
        manager.set_record_history(false);
        let status = std::sync::Arc::new(std::sync::Mutex::new(WhenDoneStatus {
            countdown_secs: 60,
            ..Default::default()
        }));
        let daemon = WhenDoneDaemon {
            inner: LocalSource::new(manager),
            status: status.clone(),
            fails: None,
            asked: Default::default(),
        };
        let (tx, cmd_rx) = std::sync::mpsc::channel();
        let (msg_tx, rx) = std::sync::mpsc::channel();
        let worker = Worker::new(Box::new(daemon), Config::default(), msg_tx);
        let _worker = thread::spawn(move || worker.run(cmd_rx));
        let is_when_done =
            |m: &WorkerToGuiMessage| matches!(m, WorkerToGuiMessage::WhenDone { .. });

        // Announced at start.
        let first = wait_for(&rx, is_when_done);
        assert!(
            matches!(&first, WorkerToGuiMessage::WhenDone { status } if status.setting.action == WhenDoneAction::Off)
        );
        assert_eq!(first.job_id(), None);

        let shutdown = WhenDone {
            action: WhenDoneAction::Shutdown,
            command: vec![],
            always: true,
        };
        tx.send(DownloadCommand::SetWhenDone {
            setting: shutdown.clone(),
        })
        .unwrap();
        let set = wait_for(&rx, is_when_done);
        assert!(
            matches!(&set, WorkerToGuiMessage::WhenDone { status } if status.setting == shutdown)
        );

        // The queue finished: the countdown shows up without asking.
        status.lock().unwrap().pending = Some(Pending {
            action: WhenDoneAction::Shutdown,
            at: 4_000_000_000,
        });
        let counting = wait_for(&rx, is_when_done);
        assert!(
            matches!(&counting, WorkerToGuiMessage::WhenDone { status } if status.pending.is_some())
        );

        tx.send(DownloadCommand::CancelWhenDone).unwrap();
        let cancelled = wait_for(&rx, is_when_done);
        assert!(matches!(
            &cancelled,
            WorkerToGuiMessage::WhenDone { status }
                if status.pending.is_none() && status.cancelled == Some(true)
        ));

        // A refused setting is a notice; the status stays.
        tx.send(DownloadCommand::SetWhenDone {
            setting: WhenDone {
                action: WhenDoneAction::Command,
                command: vec![],
                always: false,
            },
        })
        .unwrap();
        let refused = wait_for(&rx, |m| {
            matches!(
                m,
                WorkerToGuiMessage::Notice { .. } | WorkerToGuiMessage::WhenDone { .. }
            )
        });
        assert!(
            matches!(&refused, WorkerToGuiMessage::Notice { text } if text.contains("needs the program")),
            "{refused}"
        );
        assert_eq!(status.lock().unwrap().setting, shutdown);
    }

    /// Questions a daemon failing with `fails` gets over a bit more than
    /// two polls, and no WhenDone is sent.
    fn questions_when_failing_with(fails: String) -> usize {
        let manager = JobManager::with_concurrency(Config::default(), 1);
        manager.set_record_history(false);
        let asked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let daemon = WhenDoneDaemon {
            inner: LocalSource::new(manager),
            status: Default::default(),
            fails: Some(fails),
            asked: asked.clone(),
        };
        let (_tx, cmd_rx) = std::sync::mpsc::channel::<DownloadCommand>();
        let (msg_tx, rx) = std::sync::mpsc::channel();
        let worker = Worker::new(Box::new(daemon), Config::default(), msg_tx);
        let _worker = thread::spawn(move || worker.run(cmd_rx));
        let deadline = Instant::now() + WHEN_DONE_POLL * 2 + Duration::from_millis(500);
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            match rx.recv_timeout(left) {
                Ok(m) => assert!(!matches!(m, WorkerToGuiMessage::WhenDone { .. }), "{m}"),
                Err(_) => break,
            }
        }
        asked.load(std::sync::atomic::Ordering::Relaxed)
    }

    #[test]
    fn an_older_daemon_without_when_done_is_asked_once() {
        use crate::daemon::protocol::{RpcError, codes};
        // What DaemonSource makes of the daemon's answer.
        let unknown = RpcError::new(codes::METHOD_NOT_FOUND, "Method not found").to_string();
        assert!(is_method_not_found(&unknown), "{unknown}");
        assert_eq!(questions_when_failing_with(unknown), 1);

        // A passing failure is asked again.
        let timeout = RpcError::new(codes::TIMEOUT, "no answer").to_string();
        assert!(!is_method_not_found(&timeout));
        assert!(questions_when_failing_with(timeout) >= 2);
    }

    #[test]
    fn without_a_daemon_there_is_no_when_done() {
        let (_manager, tx, rx) = local_worker();
        tx.send(DownloadCommand::SetWhenDone {
            setting: WhenDone::default(),
        })
        .unwrap();
        let answer = wait_for(&rx, |m| {
            matches!(
                m,
                WorkerToGuiMessage::Notice { .. } | WorkerToGuiMessage::WhenDone { .. }
            )
        });
        assert!(
            matches!(answer, WorkerToGuiMessage::Notice { .. }),
            "{answer}"
        );
        // Nor is one polled.
        let deadline = Instant::now() + WHEN_DONE_POLL * 2;
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            match rx.recv_timeout(left) {
                Ok(m) => assert!(!matches!(m, WorkerToGuiMessage::WhenDone { .. }), "{m}"),
                Err(_) => break,
            }
        }
    }

    #[test]
    fn metered_mode_is_switched_through_the_worker() {
        let (_manager, tx, rx) = local_worker();
        wait_for(&rx, |m| matches!(m, WorkerToGuiMessage::Bandwidth { .. }));
        tx.send(DownloadCommand::SetMetered { on: true }).unwrap();
        let on = wait_for(&rx, |m| matches!(m, WorkerToGuiMessage::Bandwidth { .. }));
        assert!(matches!(on, WorkerToGuiMessage::Bandwidth { status } if status.metered.on));
        tx.send(DownloadCommand::SetMetered { on: false }).unwrap();
        let off = wait_for(&rx, |m| matches!(m, WorkerToGuiMessage::Bandwidth { .. }));
        assert!(matches!(off, WorkerToGuiMessage::Bandwidth { status } if !status.metered.on));
    }

    #[test]
    fn gui_jobs_resume_and_use_folders_for_video() {
        let job = gui_job("https://example.com/a.iso", "/tmp/a.iso", true, true, None);
        assert_eq!(job.output.as_deref(), Some("/tmp/a.iso"));
        assert!(job.advanced && job.verify_iso && job.resume);
        let video = gui_job(
            "https://www.youtube.com/watch?v=x",
            "/tmp/dl/watch",
            false,
            false,
            None,
        );
        assert_eq!(video.output.as_deref(), Some("/tmp/dl"));
    }
}
