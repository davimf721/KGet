//! Torrents in the desktop app: choosing the files of a torrent before it
//! downloads, and its swarm statistics.
//!
//! The file list is [`kget::torrent::list_files`], the one `kget --list-files`
//! prints, and the choice becomes the 0-based indices of
//! [`kget::torrent::FileSelection`], the same numbers `--select` takes. The
//! statistics are the `torrent_stats` event of `kget --jsonl`.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

use eframe::egui;
use kget::config::TorrentConfig;
use kget::events::{TorrentStall, TorrentStats};

use super::{Colors, format_bytes};

/// Files of a torrent: path inside it and size.
type Files = Vec<(String, u64)>;

/// The files chosen for one torrent.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Chosen {
    /// Magnet link or `.torrent` the choice belongs to
    pub source: String,
    /// 0-based indices to download; empty = every file
    pub indices: Vec<usize>,
    /// Files chosen and files in the torrent
    pub count: usize,
    pub total: usize,
    /// Size of the chosen files
    pub bytes: u64,
}

impl Chosen {
    /// From the ticked boxes; `None` when nothing is ticked.
    fn from_ticks(source: &str, files: &[(String, u64)], ticked: &[bool]) -> Option<Self> {
        let indices: Vec<usize> = ticked
            .iter()
            .enumerate()
            .filter_map(|(i, on)| on.then_some(i))
            .collect();
        if indices.is_empty() {
            return None;
        }
        let bytes = indices.iter().map(|i| files[*i].1).sum();
        let count = indices.len();
        Some(Self {
            source: source.to_string(),
            // Every file is the same as no selection.
            indices: if count == files.len() {
                Vec::new()
            } else {
                indices
            },
            count,
            total: files.len(),
            bytes,
        })
    }

    /// "3 of 10 files, 4.2 GB".
    pub fn summary(&self) -> String {
        format!(
            "{} of {} files, {}",
            self.count,
            self.total,
            format_bytes(self.bytes)
        )
    }
}

enum State {
    Loading(mpsc::Receiver<Result<Files, String>>),
    Failed(String),
    Ready { files: Files, ticked: Vec<bool> },
}

/// What happened in the window this frame.
pub(super) enum PickerOutcome {
    /// Use these files
    Chosen(Chosen),
    /// Closed without a choice
    Closed,
}

/// The "Choose files" window of one torrent.
pub(super) struct FilePicker {
    source: String,
    state: State,
    /// Stops reading the metadata when the window closes
    cancel: Arc<AtomicBool>,
    /// Earlier choice for the same torrent, ticked again
    keep: Option<Chosen>,
}

impl FilePicker {
    /// Start reading the file list of `source` in the background (a magnet
    /// link asks the swarm for the metadata, which can take a while).
    pub fn open(source: &str, config: TorrentConfig, previous: Option<&Chosen>) -> Self {
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let (src, stop) = (source.to_string(), cancel.clone());
        std::thread::spawn(move || {
            let files =
                kget::torrent::list_files(&src, &config, Some(stop)).map_err(|e| e.to_string());
            let _ = tx.send(files);
        });
        Self {
            source: source.to_string(),
            state: State::Loading(rx),
            cancel,
            keep: previous.filter(|c| c.source == source).cloned(),
        }
    }

    fn poll(&mut self) {
        let State::Loading(rx) = &self.state else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(files)) => {
                let ticked = ticks_for(files.len(), self.keep.as_ref());
                self.state = State::Ready { files, ticked };
            }
            Ok(Err(e)) => self.state = State::Failed(e),
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                self.state = State::Failed("Reading the torrent stopped".into())
            }
        }
    }

    /// Draw the window. Returns an outcome once it closes.
    pub fn show(&mut self, ctx: &egui::Context, c: &Colors) -> Option<PickerOutcome> {
        self.poll();
        let mut open = true;
        let mut outcome = None;
        egui::Window::new("Choose Files")
            .collapsible(false)
            .resizable(true)
            .default_size([560.0, 420.0])
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label(
                    egui::RichText::new(short(&self.source, 80))
                        .size(11.0)
                        .color(c.text_muted),
                );
                ui.add_space(6.0);
                match &mut self.state {
                    State::Loading(_) => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("Reading the file list from the swarm…");
                        });
                        ctx.request_repaint_after(std::time::Duration::from_millis(200));
                        if ui.button("Cancel").clicked() {
                            outcome = Some(PickerOutcome::Closed);
                        }
                    }
                    State::Failed(e) => {
                        ui.label(egui::RichText::new(e.as_str()).color(c.error));
                        ui.add_space(6.0);
                        if ui.button("Close").clicked() {
                            outcome = Some(PickerOutcome::Closed);
                        }
                    }
                    State::Ready { files, ticked } => {
                        outcome = file_list(ui, c, &self.source, files, ticked);
                    }
                }
            });
        if !open {
            outcome = Some(PickerOutcome::Closed);
        }
        if outcome.is_some() {
            self.cancel.store(true, Ordering::Relaxed);
        }
        outcome
    }
}

impl Drop for FilePicker {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// Ticks for a new list: the previous choice of the same torrent, or all.
fn ticks_for(len: usize, previous: Option<&Chosen>) -> Vec<bool> {
    match previous {
        Some(p) if !p.indices.is_empty() && p.total == len => {
            let mut t = vec![false; len];
            for i in &p.indices {
                if let Some(slot) = t.get_mut(*i) {
                    *slot = true;
                }
            }
            t
        }
        _ => vec![true; len],
    }
}

fn file_list(
    ui: &mut egui::Ui,
    c: &Colors,
    source: &str,
    files: &[(String, u64)],
    ticked: &mut [bool],
) -> Option<PickerOutcome> {
    let mut outcome = None;
    ui.horizontal(|ui| {
        if ui.small_button("All").clicked() {
            ticked.iter_mut().for_each(|t| *t = true);
        }
        if ui.small_button("None").clicked() {
            ticked.iter_mut().for_each(|t| *t = false);
        }
    });
    ui.add_space(4.0);
    let row = ui.text_style_height(&egui::TextStyle::Body) + 6.0;
    egui::ScrollArea::vertical()
        .max_height(ui.available_height() - 60.0)
        .auto_shrink([false, true])
        .show_rows(ui, row, files.len(), |ui, range| {
            for i in range {
                ui.horizontal(|ui| {
                    // The number `kget --list-files` shows and --select takes.
                    ui.label(
                        egui::RichText::new(format!("{:>3}", i + 1))
                            .monospace()
                            .color(c.text_muted),
                    );
                    ui.checkbox(&mut ticked[i], files[i].0.as_str());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(egui::RichText::new(format_bytes(files[i].1)).color(c.text_muted));
                    });
                });
            }
        });
    ui.separator();
    let chosen = Chosen::from_ticks(source, files, ticked);
    ui.horizontal(|ui| {
        match &chosen {
            Some(ch) => ui.label(ch.summary()),
            None => ui.label(egui::RichText::new("Choose at least one file").color(c.warning)),
        };
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .add_enabled(chosen.is_some(), egui::Button::new("Use These Files"))
                .clicked()
            {
                outcome = chosen.clone().map(PickerOutcome::Chosen);
            }
            if ui.button("Cancel").clicked() {
                outcome = Some(PickerOutcome::Closed);
            }
        });
    });
    outcome
}

fn short(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        let head: String = text.chars().take(max - 3).collect();
        format!("{head}…")
    }
}

/// `1h 02m 03s`.
fn duration(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 {
        format!("{h}h {m:02}m {s:02}s")
    } else if m > 0 {
        format!("{m}m {s:02}s")
    } else {
        format!("{s}s")
    }
}

/// Seconds without data before a card says so. Peers often take this long to
/// answer, and the engine names a missing file list from the first second.
const STALL_SHOWN_AFTER: u64 = 15;

/// Why a torrent card stands still, for the person; `None` while data comes
/// or it is too early to tell.
pub(super) fn stall_notice(s: &TorrentStats) -> Option<String> {
    let secs = s.stalled_secs.filter(|n| *n >= STALL_SHOWN_AFTER)?;
    Some(format!(
        "{} ({}). KGet keeps trying.",
        s.stall?.text(),
        duration(secs)
    ))
}

/// The file list of a magnet link did not come yet: no size, no percent.
pub(super) fn waits_for_files(s: &TorrentStats) -> bool {
    s.stall == Some(TorrentStall::Metadata)
}

/// The swarm panel of a torrent card: every value of the `torrent_stats`
/// event that the backend reports (unknown ones are left out).
pub(super) fn swarm_rows(s: &TorrentStats) -> Vec<(&'static str, String)> {
    let mut rows = Vec::new();
    let mut peers = format!("{} connected", s.peers);
    if let Some(n) = s.peers_connecting {
        peers.push_str(&format!(", {n} connecting"));
    }
    if let Some(n) = s.peers_known {
        peers.push_str(&format!(", {n} known"));
    }
    rows.push(("Peers", peers));
    match (s.seeders, s.leechers) {
        (Some(a), Some(b)) => rows.push(("Seeders / leechers", format!("{a} / {b}"))),
        (Some(a), None) => rows.push(("Seeders", a.to_string())),
        (None, Some(b)) => rows.push(("Leechers", b.to_string())),
        (None, None) => {}
    }
    rows.push((
        "Speed",
        format!(
            "down {}/s, up {}/s",
            format_bytes(s.download_bps),
            format_bytes(s.upload_bps)
        ),
    ));
    if !waits_for_files(s) {
        rows.push((
            "Downloaded",
            format!("{} of {}", format_bytes(s.downloaded), format_bytes(s.size)),
        ));
    }
    rows.push(("Uploaded", format_bytes(s.uploaded)));
    let mut ratio = format!("{:.2}", s.ratio);
    if let Some(limit) = s.seed_ratio_limit {
        ratio.push_str(&format!(" (seeds until {limit:.2})"));
    }
    rows.push(("Ratio", ratio));
    if s.seeding {
        let mut seeding = s.seeding_secs.map(duration).unwrap_or_else(|| "yes".into());
        if let Some(limit) = s.seed_time_limit_secs {
            seeding.push_str(&format!(" of {}", duration(limit)));
        }
        rows.push(("Seeding", seeding));
    } else if let Some(limit) = s.seed_time_limit_secs {
        rows.push(("Seeds for", duration(limit)));
    }
    if let (Some(n), Some(total)) = (s.files_selected, s.files_total) {
        rows.push(("Files", format!("{n} of {total}")));
    }
    for t in &s.trackers {
        let mut line = t.status.clone();
        if let (Some(a), Some(b)) = (t.seeders, t.leechers) {
            line.push_str(&format!(", {a} seeders, {b} leechers"));
        }
        if let Some(m) = &t.message {
            line.push_str(&format!(" ({m})"));
        }
        rows.push((
            "Tracker",
            format!("{}: {line}", short(&kget::queue::redact_url(&t.url), 48)),
        ));
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files() -> Files {
        vec![
            ("a/1.mkv".into(), 1000),
            ("a/2.mkv".into(), 2000),
            ("a/readme.txt".into(), 10),
        ]
    }

    #[test]
    fn ticked_files_become_the_select_indices() {
        let chosen = Chosen::from_ticks("magnet:?x", &files(), &[true, false, true]).unwrap();
        assert_eq!(chosen.indices, vec![0, 2]);
        assert_eq!((chosen.count, chosen.total, chosen.bytes), (2, 3, 1010));
        // The numbers --select takes are these plus one.
        let mut sel = kget::torrent::FileSelection::default();
        sel.add_spec("1,3").unwrap();
        assert_eq!(sel.indices, chosen.indices);

        // Every file is no selection; none is no choice.
        let all = Chosen::from_ticks("magnet:?x", &files(), &[true; 3]).unwrap();
        assert!(all.indices.is_empty());
        assert_eq!(all.count, 3);
        assert!(Chosen::from_ticks("magnet:?x", &files(), &[false; 3]).is_none());
    }

    #[test]
    fn a_new_list_keeps_the_previous_choice_of_the_same_torrent() {
        let chosen = Chosen::from_ticks("m", &files(), &[false, true, false]).unwrap();
        assert_eq!(ticks_for(3, Some(&chosen)), vec![false, true, false]);
        // A list of another length (another torrent) starts with all.
        assert_eq!(ticks_for(2, Some(&chosen)), vec![true, true]);
        assert_eq!(ticks_for(2, None), vec![true, true]);
    }

    #[test]
    fn a_torrent_that_stands_still_says_why() {
        let still = |stall, secs| TorrentStats {
            stall,
            stalled_secs: secs,
            ..Default::default()
        };
        assert_eq!(stall_notice(&TorrentStats::default()), None);
        let early = still(Some(TorrentStall::Metadata), Some(14));
        assert_eq!(stall_notice(&early), None, "a normal wait");
        assert!(waits_for_files(&early), "but there is no size to show");
        for stall in [
            TorrentStall::Metadata,
            TorrentStall::NoPeers,
            TorrentStall::Unreachable,
            TorrentStall::Waiting,
            TorrentStall::Unknown,
        ] {
            let text = stall_notice(&still(Some(stall), Some(75))).unwrap();
            assert_eq!(
                text,
                format!("{} (1m 15s). KGet keeps trying.", stall.text())
            );
        }
        let rows = |s| swarm_rows(&still(Some(s), Some(20)));
        let sized = |rows: Vec<(&str, String)>| rows.iter().any(|(k, _)| *k == "Downloaded");
        assert!(!sized(rows(TorrentStall::Metadata)));
        assert!(sized(rows(TorrentStall::Waiting)));
    }

    #[test]
    fn the_swarm_panel_lists_what_the_backend_reports() {
        let stats = TorrentStats {
            peers: 12,
            peers_known: Some(80),
            seeders: Some(5),
            leechers: Some(7),
            download_bps: 2048,
            upload_bps: 1024,
            downloaded: 500,
            uploaded: 200,
            size: 1000,
            ratio: 0.2,
            seeding: true,
            seeding_secs: Some(3725),
            seed_ratio_limit: Some(1.5),
            files_selected: Some(2),
            files_total: Some(3),
            ..Default::default()
        };
        let rows = swarm_rows(&stats);
        let get = |k: &str| {
            rows.iter()
                .find(|(key, _)| *key == k)
                .map(|(_, v)| v.clone())
                .unwrap_or_default()
        };
        assert_eq!(get("Peers"), "12 connected, 80 known");
        assert_eq!(get("Seeders / leechers"), "5 / 7");
        assert_eq!(get("Ratio"), "0.20 (seeds until 1.50)");
        assert_eq!(get("Seeding"), "1h 02m 05s");
        assert_eq!(get("Files"), "2 of 3");
        // Values the native client does not know are left out.
        let rows = swarm_rows(&TorrentStats::default());
        assert!(!rows.iter().any(|(k, _)| k.starts_with("Seeders")));
        assert!(!rows.iter().any(|(k, _)| *k == "Files"));
    }
}
