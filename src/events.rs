//! Event types: [`DownloadEvent`] (emitted by [`DownloadBuilder::spawn`]) and
//! [`JsonEvent`], the versioned JSON Lines protocol printed by `kget --jsonl`.
//!
//! [`DownloadBuilder::spawn`]: crate::DownloadBuilder::spawn
//!
//! The channel-based API lets callers react to progress without dealing with
//! closure lifetimes or shared mutable state.
//!
//! # Example
//!
//! ```rust,no_run
//! use kget::{builder, DownloadEvent};
//!
//! let (handle, events) = kget::builder("https://example.com/file.zip").spawn();
//!
//! for event in events {
//!     match event {
//!         DownloadEvent::Progress { percent, speed_bps, .. } =>
//!             println!("{:.1}%  ({} B/s)", percent, speed_bps),
//!         DownloadEvent::Completed { path, .. } =>
//!             println!("Saved to {path}"),
//!         DownloadEvent::Error(msg) =>
//!             eprintln!("Failed: {msg}"),
//!         _ => {}
//!     }
//! }
//!
//! handle.join().unwrap().unwrap();
//! ```

/// An event emitted by an in-progress download.
#[derive(Debug)]
pub enum DownloadEvent {
    /// Periodic progress update.
    Progress {
        /// Completion percentage (0.0 – 100.0).
        percent: f64,
        /// Current transfer speed in bytes per second.
        speed_bps: u64,
        /// Estimated seconds remaining (`None` if unknown).
        eta_secs: Option<u64>,
    },

    /// Informational message from the download engine (e.g. "Connecting…").
    Status(String),

    /// The download finished successfully.
    Completed {
        /// Absolute path of the saved file.  Empty for in-memory downloads.
        path: String,
        /// SHA-256 digest of the file, if verification was requested.
        sha256: Option<String>,
    },

    /// The download failed.  Contains the error message.
    Error(String),
}

/// Version of the JSONL protocol (the `"v"` field of every event).
///
/// The version changes only on breaking changes: an event or field removed,
/// renamed or given a different meaning. New event types and new fields are
/// additive and keep the version, so consumers must ignore events and fields
/// they do not know.
pub const JSONL_VERSION: u32 = 1;

/// Start of the status message the engine sends right before it hashes a file.
///
/// Built with [`verifying_status`]; `kget --jsonl` turns it into a
/// [`JsonEvent::Phase`] event (see [`JsonEvent::phase_from_status`]).
pub const VERIFYING_STATUS_PREFIX: &str = "Calculating ";

/// Status message announcing a checksum computation, e.g.
/// `"Calculating SHA256 hash..."` for `algorithm = "sha256"`.
pub fn verifying_status(algorithm: &str) -> String {
    format!(
        "{VERIFYING_STATUS_PREFIX}{} hash...",
        algorithm.to_ascii_uppercase()
    )
}

/// Post-transfer phase announced by a `phase` event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// A checksum of the downloaded file is being computed
    Verifying,
    /// The downloaded archive is being unpacked (`--extract`)
    Extracting,
}

/// One file inside a torrent (`files` event).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct FileEntry {
    /// Path relative to the torrent root (or the `hf://` / `ollama://` source)
    pub name: String,
    /// Size in bytes
    pub size: u64,
    /// Whether the file will be downloaded (present when a selection was
    /// given with `--select` / `--select-glob`, or with `--list-files`)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected: Option<bool>,
}

/// Status of one tracker of a torrent (inside a `torrent_stats` event).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TrackerStatus {
    /// Announce URL (or host)
    pub url: String,
    /// Backend-specific state (`"active"`, `"waiting"`, `"error"`, …)
    pub status: String,
    /// Seeders reported by the tracker's last scrape
    pub seeders: Option<u64>,
    /// Leechers reported by the tracker's last scrape
    pub leechers: Option<u64>,
    /// Result of the last announce (error text when it failed)
    pub message: Option<String>,
}

/// Why a torrent receives nothing (`stall` of a `torrent_stats` event). KGet
/// keeps trying by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TorrentStall {
    /// Nobody sent the file list of the magnet link yet
    Metadata,
    /// No tracker, DHT node or peer named a peer
    NoPeers,
    /// Peers are known, but none is connected
    Unreachable,
    /// Peers are connected, but none sends data
    Waiting,
    /// A reason of a newer KGet
    #[serde(other)]
    Unknown,
}

impl TorrentStall {
    /// One line in English for a person. The macOS app has a copy of these
    /// words (`stallNotice` in `macos-app/KGet/DownloadManager.swift`): change
    /// both.
    pub fn text(self) -> &'static str {
        match self {
            Self::Metadata => "Looking for peers that have this torrent",
            Self::NoPeers => "No peers found yet",
            Self::Unreachable => {
                "No peer can be reached; this network may block BitTorrent, or the peers are offline"
            }
            Self::Waiting => "Connected, waiting for a peer to send data",
            Self::Unknown => "Waiting for data",
        }
    }
}

/// Swarm statistics of a torrent (`torrent_stats` event, about once per
/// second while downloading and seeding).
///
/// Fields a backend cannot report are `null` (the native client does not
/// know which peers are seeders, nor tracker states).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TorrentStats {
    /// Connected peers
    pub peers: u64,
    /// Peers being connected to
    pub peers_connecting: Option<u64>,
    /// Peers known from DHT, trackers and PEX
    pub peers_known: Option<u64>,
    /// Connected peers that have the whole torrent
    pub seeders: Option<u64>,
    /// Connected peers that are still downloading
    pub leechers: Option<u64>,
    /// Download speed in bytes per second
    pub download_bps: u64,
    /// Upload speed in bytes per second
    pub upload_bps: u64,
    /// Bytes of the selected files downloaded
    pub downloaded: u64,
    /// Bytes uploaded during this run
    pub uploaded: u64,
    /// Size of the selected files in bytes
    pub size: u64,
    /// `uploaded / size`
    pub ratio: f64,
    /// The data is complete and the torrent is seeding (`--seed-ratio` /
    /// `--seed-time`)
    pub seeding: bool,
    /// Seconds spent seeding so far
    pub seeding_secs: Option<u64>,
    /// Ratio at which seeding stops
    pub seed_ratio_limit: Option<f64>,
    /// Seconds after which seeding stops
    pub seed_time_limit_secs: Option<u64>,
    /// Number of files selected for download, out of `files_total`
    pub files_selected: Option<usize>,
    /// Number of files in the torrent
    pub files_total: Option<usize>,
    /// Tracker states (empty when the backend does not report them)
    pub trackers: Vec<TrackerStatus>,
    /// Why nothing comes: from the start while the file list of a magnet link
    /// is missing ([`TorrentStall::Metadata`]), otherwise after 15 seconds
    /// without data. `null` when data comes, while the files on disk are
    /// checked, while seeding, and when the backend cannot tell.
    pub stall: Option<TorrentStall>,
    /// Seconds without data, counted across reconnections (`null` when
    /// `stall` is)
    pub stalled_secs: Option<u64>,
}

/// Progress of one file inside a torrent (`file_progress` event).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct FileProgressEntry {
    /// Index in the `files` event
    pub idx: usize,
    /// Bytes downloaded
    pub downloaded: u64,
    /// File size in bytes
    pub size: u64,
    /// 0.0 – 100.0
    pub pct: f64,
}

/// A machine-readable event printed by `kget --jsonl`, one JSON object per line.
///
/// Every line carries `"v": 1` and an `"event"` tag:
///
/// ```text
/// {"v":1,"event":"started","url":"…","protocol":"http","advanced":false,"output":"/abs/x.iso"}
/// {"v":1,"event":"progress","bytes":524288,"total":1048576,"percent":50.0,"speed_bps":3145728,"eta_secs":12}
/// {"v":1,"event":"torrent_stats","peers":12,"upload_bps":40960,"ratio":0.4,"seeding":false,…}
/// {"v":1,"event":"phase","phase":"verifying","algorithm":"sha256"}
/// {"v":1,"event":"verified","algorithm":"sha256","hash":"…","ok":true}
/// {"v":1,"event":"phase","phase":"extracting"}
/// {"v":1,"event":"saved","path":"/abs/x.iso","bytes":1048576,"kept_existing":false}
/// {"v":1,"event":"completed"}
/// {"v":1,"event":"error","code":"http_404","message":"…","retryable":false}
/// ```
///
/// `kget --check-update --jsonl` prints one [`UpdateEvent`] line instead
/// (KGet 1.9), or an `error` line with code `update_check_failed`:
///
/// ```text
/// {"v":1,"event":"update","current":"1.9.0","latest":"1.9.1","newer":true,"url":"https://github.com/…"}
/// ```
///
/// `kget update --jsonl --wait-pid <pid>`, which the macOS app runs to update
/// itself, prints that line, then `progress` and `phase`, then (KGet 1.10):
///
/// ```text
/// {"v":1,"event":"update_ready","version":"1.10.1"}
/// ```
///
/// `kget --doctor --jsonl` prints one `doctor` line with the same facts as
/// the text report ([`crate::cli::DoctorReport`]) (KGet 1.9):
///
/// ```text
/// {"v":1,"event":"doctor","version":"1.9.0","os":"macos","features":{…},"rules":{…},"update":{…},"daemon":{…},…}
/// ```
///
/// Smart rules and duplicate detection add (KGet 1.8):
///
/// ```text
/// {"v":1,"event":"rule","name":"builtin:videos","output":"./Videos/","tags":["talks"]}
/// {"v":1,"event":"duplicate","kind":"url","action":"skip","path":"/abs/x.iso","existing_id":"…"}
/// {"v":1,"event":"duplicate","kind":"content","action":"linked","path":"/abs/old.iso","existing_id":"…","sha256":"…"}
/// ```
///
/// A rule with a `run` command adds, after `saved` (KGet 1.9):
///
/// ```text
/// {"v":1,"event":"rule_command","rule":"Notify","program":"notify","ok":true,"exit_code":0,"message":"notify exited with exit status: 0"}
/// ```
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum JsonEvent {
    /// The download started.
    Started {
        url: String,
        protocol: String,
        advanced: bool,
        output: String,
    },
    /// Remote metadata became known.
    Meta {
        total: Option<u64>,
        filename: String,
        resumable: bool,
    },
    /// Periodic progress update (throttled to ~5 per second).
    Progress {
        bytes: u64,
        total: Option<u64>,
        percent: Option<f64>,
        speed_bps: u64,
        eta_secs: Option<u64>,
        /// Legacy 0.0–1.0 fraction (kept for pre-1.7.1 consumers)
        progress: Option<f64>,
    },
    /// Human-readable status message.
    Status { message: String },
    /// Files contained in a torrent.
    Files { files: Vec<FileEntry> },
    /// Per-file progress of a torrent (about once per second).
    FileProgress { files: Vec<FileProgressEntry> },
    /// Swarm statistics of a torrent: peers, speeds, ratio, seeding state
    /// (about once per second, but only once, with 0 bytes downloaded, while
    /// the files already on disk are checked: on a large torrent that can
    /// take minutes without any event).
    TorrentStats(Box<TorrentStats>),
    /// A post-transfer phase started: checksum verification (`algorithm` is
    /// the lowercase name, e.g. `"sha256"`) or archive extraction. The phase
    /// ends with the next `verified`, `saved`, `completed` or `error` event.
    Phase {
        phase: Phase,
        #[serde(skip_serializing_if = "Option::is_none")]
        algorithm: Option<String>,
    },
    /// Result of a checksum verification.
    Verified {
        algorithm: String,
        hash: String,
        ok: bool,
    },
    /// A smart rule matched (sent before `started`); `output` is the
    /// destination chosen by the rule, empty when it only sets tags/options.
    Rule {
        name: String,
        output: String,
        tags: Vec<String>,
    },
    /// The download duplicates an earlier one.
    ///
    /// `kind` is `"url"` (same URL already downloaded, file intact; sent
    /// before the transfer) or `"content"` (same SHA-256 as another file,
    /// sent after it). `action` is what KGet did: `skip`, `download`,
    /// `link` (linked/copied instead of downloading), `linked` (new file
    /// replaced by a hard link, `--dedupe`) or `kept`. `path` is the
    /// existing file.
    Duplicate {
        kind: String,
        action: String,
        path: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        existing_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        sha256: Option<String>,
    },
    /// The file is at its final location. `kept_existing` is true when it
    /// was there before the job, which downloaded nothing (KGet 1.10; absent
    /// from older versions, where it is not known).
    ///
    /// Usually followed by `completed`. A live stream that is paused or
    /// cancelled closes its recording and sends this event too, in a run
    /// that then ends as cancelled, and on purpose without `kept_existing`:
    /// the job records into another file when it is resumed, so the file of
    /// this event is not one that a client may delete for the job.
    Saved {
        path: String,
        bytes: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kept_existing: Option<bool>,
    },
    /// A matching rule's `run` command finished (after `saved`, before
    /// `completed`). `ok` is false when it could not start, exited with a
    /// non-zero status or ran out of time; the download still succeeded.
    /// `output` is the end of its stdout and stderr.
    RuleCommand {
        rule: String,
        program: String,
        ok: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        exit_code: Option<i32>,
        message: String,
        #[serde(skip_serializing_if = "String::is_empty", default)]
        output: String,
    },
    /// The download finished successfully.
    Completed,
    /// The download failed.
    Error {
        code: String,
        message: String,
        retryable: bool,
    },
}

/// One JSON line with `"v":1` added.
fn versioned_line(event: &impl serde::Serialize) -> String {
    let mut v = serde_json::to_value(event).unwrap_or_default();
    if let Some(obj) = v.as_object_mut() {
        obj.insert("v".into(), JSONL_VERSION.into());
    }
    v.to_string()
}

/// Print one line to stdout and flush it.
fn print_line(line: &str) {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

/// Events about the daemon job that `kget --via-daemon --jsonl` adds to the
/// [`JsonEvent`] stream (same `"v": 1` protocol).
///
/// ```text
/// {"v":1,"event":"queued","job_id":7,"scheduled_at":1797631200}
/// {"v":1,"event":"detached","job_id":7,"state":"queued","scheduled_at":1797631200}
/// ```
///
/// `queued` comes first, once the daemon accepted the job. `job_id` is the
/// id that `kget queue status|cancel <id>` and the daemon protocol use;
/// `scheduled_at` is the start time in Unix seconds, or `null` when the job
/// starts as soon as a slot is free. The download events that follow
/// (`started`, `progress`, `saved`, `completed`, `error`, ...) have the same
/// shape as for a local download.
///
/// `detached` is the last line when Ctrl+C stops following the job (exit
/// code 130): the job stays in the daemon. `state` is its state at that
/// moment (`queued`, `running`, `paused`, ... as in `kget queue list --json`);
/// `scheduled_at` is set while it still waits for its start time.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum DaemonJobEvent {
    /// The daemon accepted the job.
    Queued {
        job_id: u64,
        scheduled_at: Option<u64>,
    },
    /// This process stopped following the job; it stays in the daemon.
    Detached {
        job_id: u64,
        state: String,
        scheduled_at: Option<u64>,
    },
}

/// Result of `kget config set <key> <value> --json` (same `"v": 1`
/// protocol); see [`crate::config_set`].
///
/// ```text
/// {"v":1,"event":"config","key":"bandwidth.limit","value":2097152,"daemon":"reloaded"}
/// ```
///
/// When nothing was saved, the line is an `error` event with the code
/// `config_unreadable`, `config_unknown_key`, `config_invalid_value` or
/// `config_write_failed`.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum ConfigEvent {
    /// The setting was saved.
    Config {
        key: String,
        /// As stored in `config.json`; `null` = the default. Always `true` or
        /// `false` for `optimization.auto_referer`
        value: serde_json::Value,
        daemon: DaemonApply,
        /// Why the daemon does not use it, for people (only with `failed`)
        #[serde(default, skip_serializing_if = "Option::is_none")]
        daemon_message: Option<String>,
    },
}

/// What the running daemon did with a saved setting ([`ConfigEvent`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DaemonApply {
    /// It uses the setting now.
    Reloaded,
    /// No daemon is running.
    NotRunning,
    /// It uses the setting only after a restart.
    RestartRequired,
    /// It does not use the setting: it did not reread `config.json`, or its
    /// environment (`KGET_YTDLP_PATH`) wins.
    Failed,
}

/// Result of `kget config privacy --json` (same `"v": 1` protocol).
///
/// ```text
/// {"v":1,"event":"privacy","hide_link_secrets":true,"link_secrets_cleaned":12}
/// ```
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum PrivacyEvent {
    /// How the secrets in links are treated (see [`crate::privacy`]).
    Privacy {
        /// `privacy.hide_link_secrets` in `config.json`
        hide_link_secrets: bool,
        /// Links saved by an older KGet, or while the setting was off, that
        /// lost their secret and the user was not told about. Tell once, then
        /// run `kget config privacy --seen <this number>`
        link_secrets_cleaned: u64,
    },
}

impl PrivacyEvent {
    /// Serialize to a single JSON line (including `"v":1`).
    pub fn to_line(&self) -> String {
        versioned_line(self)
    }

    /// Print the event to stdout as one line.
    pub fn emit(&self) {
        print_line(&self.to_line());
    }
}

impl ConfigEvent {
    /// Serialize to a single JSON line (including `"v":1`).
    pub fn to_line(&self) -> String {
        versioned_line(self)
    }

    /// Print the event to stdout as one line.
    pub fn emit(&self) {
        print_line(&self.to_line());
    }
}

/// Result of `kget --check-update --jsonl` (same `"v": 1` protocol); see
/// [`crate::update`].
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum UpdateEvent {
    /// The latest release, and whether it is newer than this build.
    Update {
        current: String,
        latest: String,
        newer: bool,
        url: String,
    },
    /// `kget update --wait-pid`: the new macOS app is downloaded, checked and
    /// ready to be put in place; see `app_update.rs` (KGet 1.10).
    UpdateReady { version: String },
}

impl UpdateEvent {
    /// The event for a successful check.
    pub fn from_info(info: &crate::update::UpdateInfo) -> Self {
        UpdateEvent::Update {
            current: info.current.clone(),
            latest: info.latest.clone(),
            newer: info.newer,
            url: info.url.clone(),
        }
    }

    /// Serialize to a single JSON line (including `"v":1`).
    pub fn to_line(&self) -> String {
        versioned_line(self)
    }

    /// Print the event to stdout as one line.
    pub fn emit(&self) {
        print_line(&self.to_line());
    }
}

/// Result of `kget --expand-url --jsonl` (same `"v": 1` protocol): the URLs
/// a pattern stands for. Nothing is downloaded.
///
/// ```text
/// {"v":1,"event":"url_list","count":2,"urls":["https://h/f1","https://h/f2"],"outputs":["/abs/f1","/abs/f2"]}
/// ```
///
/// `outputs` has one item per URL, in the same order: the path that
/// `kget --glob` would save it to (pass it with `-O`), a folder for sources
/// with several files, or `null` when the source chooses the place
/// (`ollama://`). A pattern that cannot be expanded is an `error` event with
/// code `invalid_url_pattern` or `too_many_urls`; several URLs with `-O`
/// naming an existing file, one with code `output_is_a_file`.
///
/// Unlike in the other events, the URLs keep the user name and password they
/// were typed with, because an app needs them to download: do not log this
/// line.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum UrlListEvent {
    /// The expanded URLs.
    UrlList {
        count: usize,
        urls: Vec<String>,
        outputs: Vec<Option<String>>,
    },
}

impl UrlListEvent {
    /// The event for jobs from [`crate::expand_url_jobs`].
    pub fn from_jobs(jobs: &[crate::DownloadJob]) -> Self {
        UrlListEvent::UrlList {
            count: jobs.len(),
            urls: jobs.iter().map(|j| j.url.clone()).collect(),
            outputs: jobs.iter().map(|j| j.output.clone()).collect(),
        }
    }

    /// Serialize to a single JSON line (including `"v":1`).
    pub fn to_line(&self) -> String {
        versioned_line(self)
    }

    /// Print the event to stdout as one line.
    pub fn emit(&self) {
        print_line(&self.to_line());
    }
}

impl DaemonJobEvent {
    /// Serialize to a single JSON line (including `"v":1`).
    pub fn to_line(&self) -> String {
        versioned_line(self)
    }

    /// Print the event to stdout as one line.
    pub fn emit(&self) {
        print_line(&self.to_line());
    }
}

impl JsonEvent {
    /// Serialize to a single JSON line (including `"v":1`).
    pub fn to_line(&self) -> String {
        versioned_line(self)
    }

    /// The `phase` event announced by an engine status message, if any.
    ///
    /// Recognizes messages built with [`verifying_status`].
    pub fn phase_from_status(message: &str) -> Option<JsonEvent> {
        let rest = message.strip_prefix(VERIFYING_STATUS_PREFIX)?;
        let (algorithm, _) = rest.split_once(" hash...")?;
        if algorithm.is_empty() || !algorithm.chars().all(|c| c.is_ascii_alphanumeric()) {
            return None;
        }
        Some(JsonEvent::Phase {
            phase: Phase::Verifying,
            algorithm: Some(algorithm.to_ascii_lowercase()),
        })
    }

    /// Print the event to stdout as one line.
    pub fn emit(&self) {
        print_line(&self.to_line());
    }
}

/// Tracks bytes over time to compute speed and ETA for progress events.
#[derive(Debug, Clone)]
pub struct SpeedMeter {
    start: std::time::Instant,
    start_bytes: Option<u64>,
}

impl Default for SpeedMeter {
    fn default() -> Self {
        Self::new()
    }
}

impl SpeedMeter {
    /// Start measuring now.
    pub fn new() -> Self {
        Self {
            start: std::time::Instant::now(),
            start_bytes: None,
        }
    }

    /// Build a `progress` event for `bytes` of `total`.
    pub fn progress(&mut self, bytes: u64, total: Option<u64>) -> JsonEvent {
        let base = *self.start_bytes.get_or_insert(bytes);
        let secs = self.start.elapsed().as_secs_f64().max(0.001);
        let speed_bps = (bytes.saturating_sub(base) as f64 / secs) as u64;
        let percent = total.map(|t| (bytes as f64 / t.max(1) as f64 * 100.0).min(100.0));
        let eta_secs = match total {
            Some(t) if speed_bps > 0 && t > bytes => Some((t - bytes) / speed_bps),
            Some(t) if t <= bytes => Some(0),
            _ => None,
        };
        JsonEvent::Progress {
            bytes,
            total,
            percent,
            speed_bps,
            eta_secs,
            progress: percent.map(|p| p / 100.0),
        }
    }
}
