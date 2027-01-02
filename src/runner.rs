//! Shared download dispatcher used by every frontend.
//!
//! The CLI (`kget <url>`, `--batch`), the interactive REPL, the egui GUI
//! worker and the [`JobManager`](crate::jobs::JobManager) all run downloads
//! through [`run_job`], so protocol dispatch, resume, checksum verification,
//! history recording, auto-extraction and JSONL events behave the same
//! everywhere.
//!
//! A download is described by a [`DownloadJob`]; process-wide state (config,
//! cancel token) lives in a [`RunContext`] and output is controlled by a
//! [`Reporter`]: human-readable text unless `quiet`, structured [`JsonEvent`]s
//! when an event sink is set.
//!
//! # Example
//!
//! ```rust,no_run
//! use kget::runner::{DownloadJob, Reporter, RunContext, run_job};
//!
//! let mut job = DownloadJob::new("https://example.com/file.iso");
//! job.output = Some("./downloads/".into());
//! job.advanced = true;
//!
//! let ctx = RunContext::new(kget::Config::default());
//! let outcome = run_job(&job, &ctx, &Reporter::quiet())?;
//! # Ok::<(), Box<dyn std::error::Error + Send + Sync>>(())
//! ```

use crate::advanced_download::{AdvancedDownloader, ResumePolicy};
use crate::checksum::{ChecksumAlgorithm, compute_checksum, parse_sidecar};
use crate::config::Config;
use crate::credentials::{CredentialResolver, SavePolicy};
use crate::dedupe::DuplicatePolicy;
use crate::events::{FileEntry, FileProgressEntry, JsonEvent, Phase, SpeedMeter};
use crate::ftp::FtpDownloader;
use crate::metalink;
use crate::optimization::Optimizer;
use crate::organize::{Preempted, check_duplicate, dedupe_after, rules_for};
use crate::protocol::{self, Protocol};
use crate::queue::{DownloadHistory, EntryStatus, HistoryEntry, redact_url, redact_urls_in_text};
use crate::sftp::SftpDownloader;
use crate::torrent::{TorrentCallbacks, TorrentJobOptions, TorrentOptions, TorrentOutcome};
use crate::utils;
use crate::webdav::WebDavDownloader;
use crate::ytdlp::{VideoEvent, VideoQuality, download_video_with_cancel, ytdlp_binary};
use crate::{ByteProgressCallback, DownloadOptions, KgetError, OverwritePolicy};
use serde::{Deserialize, Serialize};
use std::error::Error;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::download::NameStep;

type BoxError = Box<dyn Error + Send + Sync>;

// ============================================================================
// Job description
// ============================================================================

/// Everything needed to run one download.
///
/// Build it with [`DownloadJob::new`] (or `..Default::default()`) so fields
/// added in future versions do not break your code.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DownloadJob {
    /// URL, magnet link or path of a `.torrent` / `.meta4` file
    pub url: String,
    /// Output file or directory (`None` = file name from the URL in the
    /// current directory; torrents use the configured torrent directory)
    pub output: Option<String>,
    /// Protocol forced by a flag; `None` = detect from the URL
    pub protocol: Option<Protocol>,
    /// Parallel, resumable HTTP download (turbo mode)
    pub advanced: bool,
    /// Compute and report the SHA-256 of ISO files (single-stream HTTP)
    pub verify_iso: bool,
    /// Expected SHA-256 hash
    pub sha256: Option<String>,
    /// Expected checksum (`--checksum <algorithm>:<hex>`)
    pub checksum: Option<(ChecksumAlgorithm, String)>,
    /// URL of a checksum file (`SHA256SUMS`, `file.iso.sha256`…)
    pub checksum_url: Option<String>,
    /// Extra HTTP headers
    pub headers: Vec<(String, String)>,
    /// yt-dlp quality preset
    pub quality: VideoQuality,
    /// Continue an existing `<file>.part`
    pub resume: bool,
    /// Behaviour when the destination already exists
    pub overwrite: OverwritePolicy,
    /// Maximum attempts per request
    pub retries: u32,
    /// Connect / per-read timeout in seconds (0 = no read timeout)
    pub timeout: u64,
    /// Extract the archive after a successful download
    pub extract: bool,
    /// Save the passwords this download used (from the URL or a prompt) in
    /// the system keychain (`--save-credentials`)
    pub save_credentials: bool,
    /// Only download files matching one of these globs (`hf://`; `--include`)
    pub include: Vec<String>,
    /// Skip files matching any of these globs (`hf://`; `--exclude`)
    pub exclude: Vec<String>,
    /// Branch, tag or commit (`hf://`; `--revision`)
    pub revision: Option<String>,
    /// Write into the Hugging Face hub cache layout (`--hf-cache`)
    pub hf_cache: bool,
    /// Files downloaded at the same time by multi-file sources
    /// (`hf://`, `ollama://`; `-j`)
    pub parallel_files: usize,
    /// Tags recorded in the history (`--tag`), merged with the tags of the
    /// matching smart rule
    pub tags: Vec<String>,
    /// Apply the smart rules ([`crate::rules`]): `Some(true)` = `--organize`,
    /// `Some(false)` = `--no-organize`, `None` = `config.rules_enabled`
    pub organize: Option<bool>,
    /// Directory used when `output` is `None` (e.g. the interactive `cd`
    /// directory); rule folders are created inside it
    pub base_dir: Option<String>,
    /// What to do when the URL was already downloaded and the file is still
    /// there (`--duplicates`); `None` = ask on a terminal (CLI/REPL with
    /// [`RunContext::credential_prompts`]), download again otherwise
    pub duplicates: Option<DuplicatePolicy>,
    /// Replace the downloaded file by a hard link when the history already
    /// has a file with the same SHA-256 (`--dedupe`)
    pub dedupe: bool,
    /// Torrent file selection and seeding limits
    #[serde(skip_serializing_if = "TorrentJobOptions::is_default")]
    pub torrent: TorrentJobOptions,
    /// Torrent: seconds without a byte after which the download gives up
    /// with the error `torrent_stalled` (`--torrent-stall-timeout`). `None`:
    /// the time of `KGET_TORRENT_STALL_TIMEOUT`, else the one of
    /// `torrent.stall_timeout_secs` in the configuration, else 10 minutes
    /// for a torrent that has nothing and 60 for one that has some data.
    /// 0: it waits forever.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub torrent_stall_timeout_secs: Option<u64>,
    /// HTTP version of a turbo download (`--http-version`); `None` = the
    /// configuration's `optimization.http_version`, else auto
    #[serde(skip_serializing_if = "Option::is_none")]
    pub http_version: Option<crate::http::HttpVersion>,
    /// Send an origin `Referer` (`Some(false)` = `--no-auto-referer`);
    /// `None` = the configuration's `optimization.auto_referer`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_referer: Option<bool>,
}

impl Default for DownloadJob {
    fn default() -> Self {
        Self::new(String::new())
    }
}

impl DownloadJob {
    /// A link of the job lost a secret when it was saved, so it cannot run
    /// (see [`crate::privacy::link_secret_removed`]).
    pub fn lost_link_secret(&self) -> bool {
        let lost = crate::privacy::link_secret_removed;
        lost(&self.url) || self.checksum_url.as_deref().is_some_and(lost)
    }

    /// A job for `url` with default options.
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            output: None,
            protocol: None,
            advanced: false,
            verify_iso: false,
            sha256: None,
            checksum: None,
            checksum_url: None,
            headers: Vec::new(),
            quality: VideoQuality::Best,
            resume: false,
            overwrite: OverwritePolicy::Overwrite,
            retries: crate::http::DEFAULT_RETRIES,
            timeout: crate::http::DEFAULT_TIMEOUT_SECS,
            extract: false,
            save_credentials: false,
            include: Vec::new(),
            exclude: Vec::new(),
            revision: None,
            hf_cache: false,
            parallel_files: 4,
            tags: Vec::new(),
            organize: None,
            base_dir: None,
            duplicates: None,
            dedupe: false,
            torrent: TorrentJobOptions::default(),
            torrent_stall_timeout_secs: None,
            http_version: None,
            auto_referer: None,
        }
    }

    /// The protocol this job uses: the forced one, or detected from the URL.
    pub fn protocol(&self) -> Protocol {
        self.protocol.unwrap_or_else(|| protocol::detect(&self.url))
    }
}

/// How a job ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Data saved by KGet (path when known: single file downloads)
    Saved(Option<PathBuf>),
    /// Handed to an external application (e.g. the system torrent client)
    HandedOff,
}

// ============================================================================
// Context and reporting
// ============================================================================

/// Process-wide state for a download run.
#[derive(Clone)]
pub struct RunContext {
    /// Configuration (proxy, limits, torrent settings…) for this run
    pub config: Config,
    /// Set to `true` to stop the download; partial data is kept
    pub cancel: Arc<AtomicBool>,
    /// When set, receives [`is_cancel_aware`] for the protocol of each job as
    /// it starts (used by the CLI's Ctrl+C handler)
    pub cancel_aware: Option<Arc<AtomicBool>>,
    /// Append every job to the persistent download history (default `true`)
    pub record_history: bool,
    /// Ask on the terminal for passwords that are neither in the URL nor in
    /// the system keychain, and offer to save them; also ask whether to
    /// download an already-downloaded URL again (default `false`).
    ///
    /// Only the CLI and the interactive REPL set this; it has no effect when
    /// the reporter has an event sink (`--jsonl`, GUI, job manager) or when
    /// stdin/stderr are not terminals, so background jobs never block on a
    /// prompt.
    pub credential_prompts: bool,
    /// Global limit shared with other jobs (set by the job queue; `None` =
    /// only the configured per-download limit)
    pub limiter: Option<crate::bandwidth::RateLimiter>,
}

impl RunContext {
    /// A context with a fresh cancel token that records history.
    pub fn new(config: Config) -> Self {
        Self {
            config,
            cancel: Arc::new(AtomicBool::new(false)),
            cancel_aware: None,
            record_history: true,
            credential_prompts: false,
            limiter: None,
        }
    }

    /// Use `cancel` as the cancel token.
    pub fn with_cancel(mut self, cancel: Arc<AtomicBool>) -> Self {
        self.cancel = cancel;
        self
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }
}

/// Receives structured events (`started`, `progress`, `verified`, …).
pub type EventSink = Arc<dyn Fn(&JsonEvent) + Send + Sync>;

/// Where the output of a job goes.
#[derive(Clone, Default)]
pub struct Reporter {
    /// Suppress human-readable output (progress bars, messages)
    pub quiet: bool,
    /// Structured events; `Some` means a machine consumer is listening (JSONL,
    /// GUI, job manager), which also implies non-interactive behaviour.
    ///
    /// Checksum verification and archive extraction are announced with a
    /// [`JsonEvent::Phase`] event, whether the hash is computed by the runner
    /// (`--checksum`) or inside the engine (`--sha256`, ISO verification).
    pub events: Option<EventSink>,
}

impl std::fmt::Debug for Reporter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reporter")
            .field("quiet", &self.quiet)
            .field("events", &self.events.is_some())
            .finish()
    }
}

impl Reporter {
    /// Human-readable output on the terminal (`quiet = false`, no events).
    pub fn terminal() -> Self {
        Self::default()
    }

    /// No output at all.
    pub fn quiet() -> Self {
        Self {
            quiet: true,
            ..Self::default()
        }
    }

    /// Quiet, with every event sent to `sink`.
    pub fn events(sink: EventSink) -> Self {
        Self {
            quiet: true,
            events: Some(sink),
        }
    }

    /// `kget --jsonl` output: quiet, events printed to stdout as JSON Lines.
    ///
    /// With `tag_url`, every line gets an extra `"url"` field (batch mode).
    pub fn jsonl_stdout(tag_url: Option<String>) -> Self {
        Self::events(jsonl_stdout_sink(tag_url))
    }

    /// Every event of a job goes through here (`--jsonl`, the queue, the
    /// daemon): messages lose the credentials of the URLs in them.
    pub(crate) fn emit(&self, ev: &JsonEvent) {
        let Some(sink) = &self.events else { return };
        let mut ev = ev.clone();
        if let JsonEvent::Error { message, .. } | JsonEvent::Status { message } = &mut ev {
            *message = redact_urls_in_text(message);
        }
        sink(&ev);
    }

    fn jsonl(&self) -> bool {
        self.events.is_some()
    }
}

/// Event sink printing each event to stdout as one JSON line (`kget --jsonl`).
///
/// With `tag_url`, every line gets an extra `"url"` field (batch mode),
/// without its credentials.
pub fn jsonl_stdout_sink(tag_url: Option<String>) -> EventSink {
    let tag_url = tag_url.as_deref().map(redact_url);
    Arc::new(move |ev: &JsonEvent| match &tag_url {
        Some(url) => {
            let mut v: serde_json::Value = serde_json::from_str(&ev.to_line()).unwrap_or_default();
            if let Some(obj) = v.as_object_mut() {
                obj.insert("url".into(), url.clone().into());
            }
            println!("{v}");
        }
        None => ev.emit(),
    })
}

/// Whether downloads over `proto` stop cleanly when cancelled (others can only
/// be interrupted by exiting the process).
pub fn is_cancel_aware(proto: Protocol) -> bool {
    matches!(
        proto,
        Protocol::Http
            | Protocol::WebDav
            | Protocol::Ftp
            | Protocol::Sftp
            | Protocol::Torrent
            | Protocol::Video
            | Protocol::HuggingFace
            | Protocol::Ollama
    )
}

/// Whether running the same job again continues the `.part` a cancelled run
/// left. Turbo HTTP always resumes, FTP and SFTP do unless the file is
/// overwritten, and plain HTTP and WebDAV only with `resume` (`-c`); the
/// other protocols resume on their own.
pub fn resumes_on_rerun(job: &DownloadJob) -> bool {
    match job.protocol() {
        Protocol::Http => job.advanced || job.resume,
        Protocol::WebDav => job.resume,
        Protocol::Ftp | Protocol::Sftp => job.resume || job.overwrite != OverwritePolicy::Overwrite,
        _ => true,
    }
}

/// What the CLI prints after a cancelled `job`: how to resume it.
pub fn cancelled_message(job: &DownloadJob) -> &'static str {
    if resumes_on_rerun(job) {
        "Download cancelled; run the same command again to resume."
    } else {
        "Download cancelled; run the same command again with -c to resume (without it the download starts over)."
    }
}

// ============================================================================
// Running a job
// ============================================================================

/// Run one job: download, verify, record it in the history, extract, and
/// emit events through `reporter`.
pub fn run_job(
    job: &DownloadJob,
    ctx: &RunContext,
    reporter: &Reporter,
) -> Result<Outcome, BoxError> {
    run_job_with(
        job,
        ctx,
        reporter,
        &|_| None,
        &|path| path.to_path_buf(),
        &|_| {},
    )
}

/// [`run_job`], with `place` called once the smart rules chose the folder and
/// before anything is written: it may change the job's output, and returns
/// what the job may replace there. `reserve` gets the name that the HTTP
/// engine found out, before it writes, and returns the one to use. `named` is
/// called when a file this job downloaded has its final name, before its
/// checksum is known.
pub(crate) fn run_job_with(
    job: &DownloadJob,
    ctx: &RunContext,
    reporter: &Reporter,
    place: &dyn Fn(&mut DownloadJob) -> Option<Placed>,
    reserve: &dyn Fn(&Path) -> PathBuf,
    named: &dyn Fn(&Path),
) -> Result<Outcome, BoxError> {
    let proto = job.protocol();
    if let Some(flag) = &ctx.cancel_aware {
        flag.store(is_cancel_aware(proto), Ordering::SeqCst);
    }
    // Smart rules may change the destination, tags and per-download settings.
    let mut job = job.clone();
    let mut ruled_ctx = ctx.clone();
    let (tags, rule_command, rule_check) =
        match rules_for(&mut job, &mut ruled_ctx, reporter, proto) {
            Ok((tags, run)) => (tags, run, Ok(())),
            Err(e) => (job.tags.clone(), None, Err(e)),
        };
    let placed = match &rule_check {
        Ok(()) => place(&mut job),
        Err(_) => None,
    };
    // The queue did it when it placed the job.
    if rule_check.is_ok()
        && placed.is_none()
        && let Some(file) = target_file(&job)
    {
        crate::place::recover(&file, None);
    }
    if rule_check.is_ok()
        && placed.is_none()
        && needs_free_name(&job)
        && let Some(file) = target_file(&job).filter(|file| file.exists())
    {
        let free = utils::numbered_path(&file, Path::exists);
        job.output = Some(free.to_string_lossy().into_owned());
    }
    let job = &job;
    let ctx = &ruled_ctx;
    if job.lost_link_secret() {
        // Nothing is asked of the server, or added to the history.
        let e = KgetError::LinkSecretRemoved;
        reporter.emit(&JsonEvent::Error {
            code: e.code(),
            message: e.to_string(),
            retryable: false,
        });
        return Err(e.into());
    }
    reporter.emit(&JsonEvent::Started {
        url: redact_url(&job.url),
        protocol: proto.as_str().to_string(),
        advanced: job.advanced,
        output: job.output.clone().unwrap_or_default(),
    });

    // A proxy password saved with `--save-config` lives in the keychain.
    let with_proxy_password;
    let ctx = {
        let mut proxy = ctx.config.proxy.clone();
        if crate::credentials::fill_proxy_password(&mut proxy) {
            let mut filled = ctx.clone();
            filled.config.proxy = proxy;
            with_proxy_password = filled;
            &with_proxy_password
        } else {
            ctx
        }
    };
    let name = FinalName {
        overwrite: job.overwrite == OverwritePolicy::Overwrite,
        placed,
        checks: has_checksum(job).then(|| {
            Arc::new(Checks {
                job: job.clone(),
                ctx: ctx.clone(),
                reporter: reporter.clone(),
                proto,
                sha256: Mutex::default(),
            })
        }),
        chosen: Arc::default(),
    };
    let creds = Arc::new(credential_resolver(job, ctx, reporter));
    let started = std::time::Instant::now();
    let mut content_sha: Option<String> = None;
    // The file that a job which did not complete left with its final name
    let mut closed: Option<PathBuf> = None;
    let mut skipped = false;
    // `--no-clobber` kept an existing file: it was not downloaded, so it is
    // neither checked nor removed, and no checksum is claimed for it.
    let mut kept = false;
    // The saved file was there before the job, which did not create it
    // (`kept_existing`). Wider than `kept`: an engine may also find the
    // complete file and download nothing (`hf://`, torrents). In doubt,
    // true: a client may delete the file of a job that says false.
    let mut existed = false;
    // A checksum was computed (or checked by the engine) for this file.
    let mut checked = false;
    let job_started = std::time::SystemTime::now();
    // The file `--no-clobber` would keep, when its name is known up front.
    let existing = (job.overwrite == OverwritePolicy::Skip)
        .then(|| {
            absolute(&utils::resolve_output_path(
                job.output.clone(),
                &job.url,
                "download",
            ))
        })
        .filter(|p| p.exists());
    let result = match rule_check.and_then(|()| check_duplicate(job, ctx, reporter, proto)) {
        Err(e) => Err(e),
        Ok(Some(Preempted::Skipped(path))) => {
            skipped = true;
            existed = true;
            Ok(Outcome::Saved(Some(path)))
        }
        Ok(Some(Preempted::Linked(path, sha))) => {
            content_sha = sha;
            Ok(Outcome::Saved(Some(path)))
        }
        Ok(None) => {
            let result = dispatch(job, ctx, reporter, proto, &creds, &mut kept, &name, reserve);
            if result.is_err()
                && let Some(path) = name.chosen()
            {
                // Saved, but its checksum could not be found; or a live
                // stream that was stopped and closed its recording.
                named(&path);
                // The recording that a stopped live stream closed is the
                // file of the job, as the one of a complete download is:
                // the queue and the apps show it, with its size. Without
                // `kept_existing`, which lets a client delete the file: the
                // job goes on when it is resumed, into another file, and a
                // client that still has this path would delete a recording
                // that cannot be made again.
                if proto == Protocol::Video
                    && ctx.cancelled()
                    && let Ok(meta) = std::fs::metadata(&path)
                    && meta.is_file()
                {
                    reporter.emit(&JsonEvent::Saved {
                        path: path.to_string_lossy().into_owned(),
                        bytes: meta.len(),
                        kept_existing: None,
                    });
                }
                closed = Some(path);
            }
            result.and_then(|outcome| {
                // Before `dedupe_after`, which may put a link to an older
                // file in the place of the one this job downloaded.
                if let Outcome::Saved(Some(path)) = &outcome {
                    existed = kept || untouched_since(path, job_started);
                    if !existed {
                        named(path);
                    }
                }
                // Checksums and dedupe apply to single files, not hf:// directories.
                if let Outcome::Saved(Some(path)) = &outcome
                    && path.is_file()
                {
                    // The HTTP engine (also WebDAV) skips an existing file
                    // under --no-clobber without saying so, and yt-dlp never
                    // replaces one: it is the file that existed before the
                    // job, or (for a name the server or yt-dlp chose) one
                    // not modified since well before it started.
                    kept = kept
                        || ((job.overwrite == OverwritePolicy::Skip || proto == Protocol::Video)
                            && (existing.as_deref() == Some(path.as_path())
                                || untouched_since(path, job_started)));
                    existed |= kept;
                    if kept {
                        note_kept(job, reporter, path);
                    } else {
                        let verified = match name.checked() {
                            Some(sha256) => sha256,
                            None => verify_saved(job, ctx, reporter, proto, path)?,
                        };
                        checked = has_checksum(job);
                        content_sha = dedupe_after(job, reporter, path, verified);
                    }
                }
                Ok(outcome)
            })
        }
    };
    // Offer to save / save accepted passwords once the progress output is done.
    creds.finish();

    let cancelled = ctx.cancelled();
    if ctx.record_history && !skipped && !matches!(proto, Protocol::Metalink) {
        let elapsed = started.elapsed();
        record_history(
            job,
            proto,
            &result,
            cancelled,
            elapsed,
            &tags,
            FileCheck {
                sha256: content_sha,
                checked,
                closed: closed.filter(|_| proto == Protocol::Video),
            },
        );
    }

    match &result {
        Ok(Outcome::Saved(path)) => {
            if let Some(p) = path {
                if job.extract && !skipped && utils::is_extractable(p) {
                    reporter.emit(&JsonEvent::Phase {
                        phase: Phase::Extracting,
                        algorithm: None,
                    });
                    if let Err(e) = crate::auto_extract(p, reporter.quiet) {
                        eprintln!("Warning: auto-extract: {e}");
                    }
                }
                let bytes = if p.is_dir() {
                    crate::fetch::dir_size(p)
                } else {
                    std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)
                };
                reporter.emit(&JsonEvent::Saved {
                    path: p.to_string_lossy().into_owned(),
                    bytes,
                    kept_existing: Some(existed),
                });
                // The rule's command, for a file this job saved or linked
                // (not one --no-clobber kept or a skipped duplicate).
                if let Some(cmd) = &rule_command
                    && !skipped
                    && !kept
                    && !cancelled
                {
                    let path = std::path::absolute(p).unwrap_or_else(|_| p.clone());
                    let values = crate::rules::command::Values {
                        path: &path,
                        url: &job.url,
                        size: bytes,
                    };
                    // The command stops on a cancel (the first Ctrl+C in
                    // the CLI), whatever the protocol was.
                    if let Some(flag) = &ctx.cancel_aware {
                        flag.store(true, Ordering::SeqCst);
                    }
                    crate::rules::command::run_after(cmd, &values, &ctx.cancel, reporter);
                }
            }
            reporter.emit(&JsonEvent::Completed);
        }
        Ok(Outcome::HandedOff) => {
            reporter.emit(&JsonEvent::Status {
                message: "Opened in the system torrent client; KGet did not download the data"
                    .into(),
            });
            reporter.emit(&JsonEvent::Completed);
        }
        Err(e) => {
            let (code, retryable) = error_code(e.as_ref(), cancelled);
            if let Some(KgetError::ChecksumMismatch { algorithm, got, .. }) =
                e.downcast_ref::<KgetError>()
            {
                reporter.emit(&JsonEvent::Verified {
                    algorithm: algorithm.clone(),
                    hash: got.clone(),
                    ok: false,
                });
            }
            reporter.emit(&JsonEvent::Error {
                code,
                message: e.to_string(),
                retryable,
            });
        }
    }
    result
}

/// Credentials for `user@host` URLs (FTP, SFTP, WebDAV): the URL, then the
/// system keychain, then — only with [`RunContext::credential_prompts`] and no
/// event sink — a terminal prompt.
fn credential_resolver(
    job: &DownloadJob,
    ctx: &RunContext,
    reporter: &Reporter,
) -> CredentialResolver {
    let machine = reporter.jsonl();
    let mut creds = CredentialResolver::system()
        .quiet(machine)
        .interactive(ctx.credential_prompts && !machine);
    if job.save_credentials {
        creds = creds.save_policy(SavePolicy::Always);
    }
    creds
}

/// Machine-readable error code and retryability for a failed job (the
/// `code` / `retryable` fields of the JSONL `error` event).
pub fn error_code(e: &(dyn Error + Send + Sync + 'static), cancelled: bool) -> (String, bool) {
    match e.downcast_ref::<KgetError>() {
        Some(k) => (k.code(), k.is_retryable(&[408, 429, 500, 502, 503, 504])),
        None if cancelled => ("cancelled".into(), false),
        // Its peers may be back later.
        None if e.is::<crate::torrent::Stalled>() => ("torrent_stalled".into(), true),
        // The server answered with an error that is not a passing one.
        None if e.is::<crate::download::EndNotConfirmed>() => ("end_not_confirmed".into(), false),
        // Another KGet is writing there, and will be for a while.
        None if e.is::<crate::dest_lock::DestinationInUse>() => {
            ("destination_in_use".into(), false)
        }
        // The same request gets the same answer.
        None if e.is::<crate::download::RangeIgnored>() => ("error".into(), false),
        None => ("error".into(), true),
    }
}

/// `files` event entries for a torrent's file list; with a selection, each
/// entry says whether it will be downloaded.
pub fn torrent_file_entries(
    files: Vec<(String, u64)>,
    select: &crate::torrent::FileSelection,
) -> Vec<FileEntry> {
    let names: Vec<&str> = files.iter().map(|(n, _)| n.as_str()).collect();
    let selected = if select.is_empty() {
        None
    } else {
        Some(select.resolve(&names).ok().flatten().unwrap_or_default())
    };
    files
        .into_iter()
        .enumerate()
        .map(|(i, (name, size))| FileEntry {
            name,
            size,
            selected: selected.as_ref().map(|s| s.contains(&i)),
        })
        .collect()
}

/// `progress` event derived from a torrent's swarm statistics. 100% means
/// every byte is there, never a rounded 99.99%.
fn torrent_progress(stats: &crate::events::TorrentStats) -> JsonEvent {
    let total = (stats.size > 0).then_some(stats.size);
    let percent = total.map(|t| {
        if stats.downloaded >= t {
            100.0
        } else {
            (stats.downloaded as f64 / t as f64 * 100.0).min(99.9)
        }
    });
    let eta_secs = match total {
        Some(t) if t <= stats.downloaded => Some(0),
        Some(t) if stats.download_bps > 0 => Some((t - stats.downloaded) / stats.download_bps),
        _ => None,
    };
    JsonEvent::Progress {
        bytes: stats.downloaded,
        total,
        percent,
        speed_bps: stats.download_bps,
        eta_secs,
        progress: percent.map(|p| p / 100.0),
    }
}

/// What the history may say about the saved file's content.
struct FileCheck {
    /// SHA-256 computed from the file (never a typed one).
    sha256: Option<String>,
    /// A checksum asked for was checked.
    checked: bool,
    /// The recording that a live stream closed when it was stopped
    closed: Option<PathBuf>,
}

/// History entry for a finished job (best-effort; never fails the download).
fn record_history(
    job: &DownloadJob,
    proto: Protocol,
    result: &Result<Outcome, BoxError>,
    cancelled: bool,
    elapsed: std::time::Duration,
    tags: &[String],
    check: FileCheck,
) {
    let output_dir = job
        .output
        .as_deref()
        .map(utils::expand_tilde)
        .unwrap_or_else(|| ".".into());
    let mut entry = HistoryEntry::new(&history_url(job, proto), &output_dir, job.sha256.as_deref());
    // `-o file.bin`: record that name, so a failed or cancelled entry can be
    // retried/resumed from the right `.part` file.
    if matches!(
        proto,
        Protocol::Http | Protocol::Ftp | Protocol::Sftp | Protocol::WebDav
    ) && let Some(o) = job.output.as_deref()
        && !o.ends_with('/')
        && !o.ends_with(std::path::MAIN_SEPARATOR)
        && !Path::new(&output_dir).is_dir()
    {
        let file = Path::new(&output_dir);
        entry.set_saved_file(file);
        if file.parent().is_none_or(|d| d.as_os_str().is_empty()) {
            entry.output_dir = ".".into();
        }
    }
    let (status, error_msg) = match result {
        Ok(Outcome::Saved(path)) => {
            if let Some(p) = path {
                entry.set_saved_file(p);
                // Multi-file downloads (hf://, ollama://) save a directory.
                if p.is_dir() {
                    entry.bytes_total = Some(crate::fetch::dir_size(p));
                }
            }
            (EntryStatus::Completed, None)
        }
        Ok(Outcome::HandedOff) => (EntryStatus::HandedOff, None),
        Err(_) if cancelled => {
            // The stopped recording of a live stream is a file to open.
            if let Some(p) = check.closed.as_deref().filter(|p| p.is_file()) {
                entry.set_saved_file(p);
            }
            (EntryStatus::Cancelled, None)
        }
        Err(e) => (EntryStatus::Failed, Some(e.to_string())),
    };
    // Duration (and so the average speed) includes checksum verification.
    entry.set_elapsed(elapsed);
    entry.protocol = Some(proto.as_str().to_string());
    entry.checksum_ok = match result {
        Err(e) if matches!(e.downcast_ref(), Some(KgetError::ChecksumMismatch { .. })) => {
            Some(false)
        }
        // Only a file that was checked (post_verify, or the HTTP engine);
        // not a torrent, a directory, or a file kept by --no-clobber.
        Ok(Outcome::Saved(Some(_))) if check.checked => Some(true),
        _ => None,
    };
    entry.tags = tags.to_vec();
    if status == EntryStatus::Completed {
        entry.sha256 = check.sha256;
    }
    let _ = DownloadHistory::append(entry, status, error_msg);
}

/// `--sha256`, `--checksum` or `--checksum-url` was given.
fn has_checksum(job: &DownloadJob) -> bool {
    job.sha256.is_some() || job.checksum.is_some() || job.checksum_url.is_some()
}

/// `path` was last modified more than two seconds before `since`, so it
/// existed before the job (the margin covers coarse file system clocks,
/// such as FAT's two seconds).
fn untouched_since(path: &Path, since: std::time::SystemTime) -> bool {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .is_ok_and(|t| t + std::time::Duration::from_secs(2) < since)
}

/// Say that an existing file was kept, and that its checksum was not
/// checked when one was asked for.
fn note_kept(job: &DownloadJob, reporter: &Reporter, path: &Path) {
    if !has_checksum(job) {
        return;
    }
    let message = format!(
        "{} already exists and was kept (--no-clobber); its checksum was not checked",
        path.display()
    );
    if reporter.events.is_some() {
        reporter.emit(&JsonEvent::Status { message });
    } else if !reporter.quiet {
        println!("{message}");
    }
}

/// Whether `proto`'s engine already compared the file with `--sha256`
/// (and failed on a mismatch): the HTTP engine, which WebDAV and Hugging
/// Face files also go through. Any other protocol (FTP, SFTP, video,
/// Ollama...) is checked by [`verify`].
fn engine_checks_sha256(proto: Protocol) -> bool {
    matches!(
        proto,
        Protocol::Http | Protocol::WebDav | Protocol::HuggingFace
    )
}

/// Checksum verification for `--checksum` / `--checksum-url`, and for
/// `--sha256` when the engine did not check it ([`engine_checks_sha256`]).
/// Returns the file's SHA-256 only when it was computed (here or by the
/// engine), never a value that was only typed in.
///
/// `file` has the data and `path` is its final name: the single-file engines
/// are checked before the file gets it ([`FinalName::save`]).
fn verify(
    job: &DownloadJob,
    ctx: &RunContext,
    reporter: &Reporter,
    proto: Protocol,
    file: &Path,
    path: &Path,
) -> Result<Option<String>, BoxError> {
    let mut expected = job.checksum.clone();
    if expected.is_none()
        && let Some(sidecar) = &job.checksum_url
    {
        let found = sidecar_checksum(job, ctx, sidecar, path)?;
        expected = Some(found);
    }
    let typed_sha256 = job.sha256.as_ref().map(|h| h.trim().to_ascii_lowercase());
    let mut checks: Vec<(ChecksumAlgorithm, String)> = expected.into_iter().collect();
    if let Some(h) = &typed_sha256 {
        if engine_checks_sha256(proto) {
            // Checked by the engine, which fails on a mismatch.
            if checks.is_empty() {
                reporter.emit(&JsonEvent::Verified {
                    algorithm: "sha256".into(),
                    hash: h.clone(),
                    ok: true,
                });
            }
        } else if !checks
            .iter()
            .any(|(a, w)| *a == ChecksumAlgorithm::Sha256 && w.trim().eq_ignore_ascii_case(h))
        {
            checks.push((ChecksumAlgorithm::Sha256, h.clone()));
        }
    }
    if checks.is_empty() {
        return Ok(typed_sha256.filter(|_| engine_checks_sha256(proto)));
    }
    let mut sha256 = typed_sha256.filter(|_| engine_checks_sha256(proto));
    for (algo, want) in checks {
        if let Some(got) = verify_one(reporter, file, algo, &want)? {
            sha256 = Some(got);
        }
    }
    Ok(sha256)
}

/// [`verify`] for a file that already has its final name, as the engine gave
/// it: it is removed on a mismatch, unless another program changed it.
fn verify_saved(
    job: &DownloadJob,
    ctx: &RunContext,
    reporter: &Reporter,
    proto: Protocol,
    path: &Path,
) -> Result<Option<String>, BoxError> {
    let mark = crate::jobs::file_mark(path);
    #[cfg(test)]
    crate::place::tests::act(crate::place::tests::Moment::Checking, path);
    verify(job, ctx, reporter, proto, path, path).map_err(|e| {
        if is_mismatch(&e) {
            let _ = crate::place::remove_marked(path, mark.as_deref());
            return e;
        }
        with_state(e, &not_checked(path))
    })
}

fn is_mismatch(e: &BoxError) -> bool {
    matches!(
        e.downcast_ref::<KgetError>(),
        Some(KgetError::ChecksumMismatch { .. })
    )
}

fn not_checked(path: &Path) -> String {
    format!(
        "The downloaded file was kept, but NOT checked: {}",
        path.display()
    )
}

/// The checksum could not be found: say what became of the file.
fn with_state(e: BoxError, state: &str) -> BoxError {
    match e.downcast::<KgetError>() {
        Ok(e) => match *e {
            KgetError::SidecarError(m) => KgetError::SidecarError(format!("{m}. {state}")),
            KgetError::Network(m) => KgetError::Network(format!("{m}. {state}")),
            e => e,
        }
        .into(),
        Err(e) => e,
    }
}

/// The checksums a job asked for, compared before the file has its name.
struct Checks {
    job: DownloadJob,
    ctx: RunContext,
    reporter: Reporter,
    proto: Protocol,
    /// Set once they are right, with the SHA-256 if it was computed
    sha256: Mutex<Option<Option<String>>>,
}

/// The checksum that the file at the URL `sidecar` gives for `path`.
fn sidecar_checksum(
    job: &DownloadJob,
    ctx: &RunContext,
    sidecar: &str,
    path: &Path,
) -> Result<(ChecksumAlgorithm, String), KgetError> {
    let client = crate::http::build_client(&ctx.config.proxy, &Default::default())?;
    let resp = client.get(sidecar).send()?;
    if !resp.status().is_success() {
        return Err(KgetError::SidecarError(format!(
            "HTTP {} fetching {}",
            resp.status(),
            redact_url(sidecar)
        )));
    }
    let text = resp.text()?;
    let name = utils::file_name_or(path, "");
    parse_sidecar(&text, &name)
        .or_else(|| {
            let from_url = utils::get_filename_from_url_or_default(&job.url, "");
            parse_sidecar(&text, &from_url)
        })
        .ok_or_else(|| {
            KgetError::SidecarError(format!(
                "No entry for '{name}' found in {}",
                redact_url(sidecar)
            ))
        })
}

/// Compute `algo` of `path` and compare it with `want`; a mismatch
/// fails. Returns the hash when it is a SHA-256.
fn verify_one(
    reporter: &Reporter,
    path: &Path,
    algo: ChecksumAlgorithm,
    want: &str,
) -> Result<Option<String>, BoxError> {
    if !reporter.quiet {
        println!("Verifying {}...", algo.name());
    }
    reporter.emit(&JsonEvent::Phase {
        phase: Phase::Verifying,
        algorithm: Some(algo.name().into()),
    });
    let got = compute_checksum(path, &algo)?;
    let want = want.trim().to_ascii_lowercase();
    let ok = got == want;
    if ok {
        // A mismatch is reported once, with the error, by `run_job`.
        reporter.emit(&JsonEvent::Verified {
            algorithm: algo.name().into(),
            hash: got.clone(),
            ok,
        });
    } else {
        return Err(Box::new(KgetError::ChecksumMismatch {
            algorithm: algo.name().into(),
            expected: want,
            got,
        }));
    }
    if !reporter.quiet {
        println!("{} OK: {}", algo.name().to_uppercase(), got);
    }
    Ok((algo == ChecksumAlgorithm::Sha256).then_some(got))
}

/// Progress callback that emits `progress` events.
fn event_progress(reporter: &Reporter) -> Option<ByteProgressCallback> {
    let sink = reporter.events.clone()?;
    let meter = Mutex::new(SpeedMeter::new());
    Some(Arc::new(move |bytes, total| {
        let ev = crate::guard::lock(&meter).progress(bytes, total);
        sink(&ev);
    }))
}

/// Status callback that emits `status` events, preceded by a `phase` event
/// when the engine announces a checksum computation.
fn event_status(reporter: &Reporter) -> impl Fn(String) + Send + Sync + 'static {
    let sink = reporter.events.clone();
    move |message: String| {
        // Progress is reported through structured progress events.
        if let Some(sink) = &sink
            && !message.starts_with("PROGRESS:")
        {
            if let Some(phase) = JsonEvent::phase_from_status(&message) {
                sink(&phase);
            }
            sink(&JsonEvent::Status { message });
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn dispatch(
    job: &DownloadJob,
    ctx: &RunContext,
    reporter: &Reporter,
    proto: Protocol,
    creds: &Arc<CredentialResolver>,
    kept: &mut bool,
    name: &FinalName,
    reserve: &dyn Fn(&Path) -> PathBuf,
) -> Result<Outcome, BoxError> {
    let config = &ctx.config;
    let optimizer = Optimizer::from_config(config.optimization.clone())
        .with_auto_referer(job.auto_referer.unwrap_or(config.optimization.auto_referer))
        .with_limiter(ctx.limiter.clone());
    let jsonl = reporter.jsonl();
    let quiet = reporter.quiet || jsonl;
    let status = event_status(reporter);
    // HTTP and WebDAV
    let mut on_name = |path: &Path, step: NameStep<'_>| {
        let NameStep::Save(part) = step else {
            return Ok(reserve(path));
        };
        name.save(part, path)
    };

    match proto {
        Protocol::HuggingFace => {
            let opts = crate::hf::HfOptions {
                revision: job.revision.clone(),
                include: job.include.clone(),
                exclude: job.exclude.clone(),
                output: job.output.clone(),
                hf_cache: job.hf_cache,
                expected_sha256: job.sha256.clone(),
                ..Default::default()
            };
            let done = crate::hf::download(&job.url, &opts, &transfer_options(job, ctx, reporter))?;
            report_model(&done, quiet);
            Ok(Outcome::Saved(Some(done.path)))
        }
        Protocol::Ollama => {
            let opts = crate::ollama::OllamaOptions {
                output: job.output.clone(),
                ..Default::default()
            };
            let done =
                crate::ollama::download(&job.url, &opts, &transfer_options(job, ctx, reporter))?;
            report_model(&done, quiet);
            Ok(Outcome::Saved(Some(done.path)))
        }
        Protocol::Video => {
            if ytdlp_binary().is_none() {
                let msg = crate::ytdlp::ytdlp_not_found_message();
                if !jsonl {
                    eprintln!("{msg}");
                }
                return Err(Box::new(KgetError::Protocol(msg)));
            }
            let output_dir = job.output.as_deref().unwrap_or(".");
            if !quiet {
                println!(
                    "Video detected — routing to {} (quality: {:?})",
                    ytdlp_binary().unwrap_or_default(),
                    job.quality
                );
            }
            let meter = Mutex::new(SpeedMeter::new());
            let cancel = Some(ctx.cancel.clone());
            let saved = download_video_with_cancel(
                &job.url,
                output_dir,
                &job.quality,
                cancel,
                |ev| match ev {
                    // Known also when the download is stopped: a live stream
                    // that is asked to stop closes its file with this name.
                    VideoEvent::Saved(path) if name.noted(&path) => {}
                    VideoEvent::Progress(p) if jsonl => {
                        let mut e = crate::guard::lock(&meter).progress(0, None);
                        if let JsonEvent::Progress {
                            percent, progress, ..
                        } = &mut e
                        {
                            *percent = Some(p.percent);
                            *progress = Some(p.percent / 100.0);
                        }
                        reporter.emit(&e);
                    }
                    VideoEvent::Progress(p) if !quiet => {
                        println!(
                            "PROGRESS: {:.1}% SPEED: {} ETA: {}",
                            p.percent, p.speed, p.eta
                        )
                    }
                    VideoEvent::Saved(path) if !jsonl => println!("SAVED: {path}"),
                    // Structured for --jsonl, so the apps can show it (KGE-45).
                    VideoEvent::Log(l) if l == crate::ytdlp::FFMPEG_MISSING_NOTE => {
                        if jsonl {
                            status(l);
                        } else if !quiet {
                            eprintln!("Note: {l}");
                        }
                    }
                    VideoEvent::Log(l) if !quiet => println!("{}", redact_urls_in_text(&l)),
                    _ => {}
                },
            )?;
            Ok(Outcome::Saved(Some(PathBuf::from(saved))))
        }
        Protocol::WebDav => {
            if job.advanced {
                // Say so rather than ignore -a in silence (KGE-110).
                let note = "Turbo (-a) is not used for WebDAV: downloading in one stream";
                if reporter.events.is_none() && !quiet {
                    eprintln!("Note: {note}");
                }
                status(note.into());
            }
            let output = utils::resolve_output_path(job.output.clone(), &job.url, "webdav_output");
            let options = DownloadOptions {
                expected_sha256: job.sha256.clone(),
                extra_headers: job.headers.clone(),
                resume: job.resume,
                overwrite: job.overwrite,
                retries: job.retries,
                timeout_secs: job.timeout,
                cancel: Some(ctx.cancel.clone()),
                progress_callback: event_progress(reporter),
                ..Default::default()
            };
            let path = WebDavDownloader::new(
                job.url.clone(),
                output,
                quiet,
                config.proxy.clone(),
                optimizer,
            )
            .with_options(options)
            .with_credentials(creds.clone())
            .download_to_path_with(Some(&status), &mut on_name)?;
            Ok(Outcome::Saved(Some(path)))
        }
        Protocol::Metalink => {
            let output_dir = job.output.as_deref().unwrap_or(".");
            metalink::download_metalink_with_status(
                &job.url,
                output_dir,
                quiet,
                config.proxy.clone(),
                optimizer,
                jsonl.then_some(&status as &(dyn Fn(String) + Send + Sync)),
            )?;
            Ok(Outcome::Saved(None))
        }
        Protocol::Ftp => {
            let output = utils::resolve_output_path(job.output.clone(), &job.url, "ftp_output");
            let mut dl = FtpDownloader::new(
                job.url.clone(),
                output.clone(),
                quiet,
                config.proxy.clone(),
                optimizer,
            )
            .with_config(config.ftp.clone())
            .with_credentials(creds.clone())
            .with_cancel_token(ctx.cancel.clone())
            .with_final_name(name.clone())
            .with_resume(job.resume || job.overwrite != OverwritePolicy::Overwrite);
            if let Some(cb) = event_progress(reporter) {
                dl = dl.with_progress_callback(cb);
            }
            if job.overwrite == OverwritePolicy::Skip && Path::new(&output).exists() {
                *kept = true;
                return Ok(Outcome::Saved(Some(absolute(&output))));
            }
            dl.download()?;
            Ok(Outcome::Saved(Some(name.path(absolute(&output)))))
        }
        Protocol::Sftp => {
            let output = utils::resolve_output_path(job.output.clone(), &job.url, "sftp_output");
            if job.overwrite == OverwritePolicy::Skip && Path::new(&output).exists() {
                *kept = true;
                return Ok(Outcome::Saved(Some(absolute(&output))));
            }
            let mut dl = SftpDownloader::new(
                job.url.clone(),
                output.clone(),
                quiet,
                config.proxy.clone(),
                optimizer,
            )
            .with_key_path(config.sftp.key_path.clone())
            .with_credentials(creds.clone())
            .with_cancel_token(ctx.cancel.clone())
            .with_final_name(name.clone())
            .with_resume(job.resume || job.overwrite != OverwritePolicy::Overwrite);
            if let Some(cb) = event_progress(reporter) {
                dl = dl.with_progress_callback(cb);
            }
            dl.download()?;
            Ok(Outcome::Saved(Some(name.path(absolute(&output)))))
        }
        Protocol::Torrent => {
            let output_dir = job
                .output
                .clone()
                .or_else(|| config.torrent.download_dir.clone())
                .unwrap_or_else(|| "torrent_output".to_string());
            let output_dir = utils::expand_tilde(&output_dir);
            // Once the backend reports swarm stats, progress events carry
            // real byte counts and speeds; the bare fraction callback stops.
            let have_stats = Arc::new(AtomicBool::new(false));
            let callbacks = match &reporter.events {
                Some(sink) => {
                    let sink = sink.clone();
                    let have_stats = have_stats.clone();
                    TorrentCallbacks {
                        status: Some(Arc::new(event_status(reporter))),
                        progress: Some(Arc::new(move |p| {
                            if have_stats.load(Ordering::Relaxed) {
                                return;
                            }
                            let pct = p as f64 * 100.0;
                            sink(&JsonEvent::Progress {
                                bytes: 0,
                                total: None,
                                percent: Some(pct),
                                speed_bps: 0,
                                eta_secs: None,
                                progress: Some(p as f64),
                            });
                        })),
                    }
                }
                None => TorrentCallbacks::default(),
            };
            let sizes: Arc<Mutex<Vec<u64>>> = Arc::default();
            let on_file_progress: Option<crate::torrent::FileProgressCb> =
                reporter.events.clone().map(|sink| {
                    let sizes = sizes.clone();
                    Arc::new(move |done: Vec<u64>| {
                        let sizes = crate::guard::lock(&sizes);
                        let files = done
                            .iter()
                            .enumerate()
                            .map(|(idx, &downloaded)| {
                                let size = sizes.get(idx).copied().unwrap_or(0);
                                let pct = if size > 0 {
                                    (downloaded as f64 / size as f64 * 1000.0).round() / 10.0
                                } else {
                                    100.0
                                };
                                FileProgressEntry {
                                    idx,
                                    downloaded,
                                    size,
                                    pct,
                                }
                            })
                            .collect();
                        sink(&JsonEvent::FileProgress { files });
                    }) as crate::torrent::FileProgressCb
                });
            let on_files: Option<crate::torrent::FilesCb> = reporter.events.clone().map(|sink| {
                let sizes = sizes.clone();
                let select = job.torrent.select.clone();
                Arc::new(move |files: Vec<(String, u64)>| {
                    *crate::guard::lock(&sizes) = files.iter().map(|(_, size)| *size).collect();
                    sink(&JsonEvent::Files {
                        files: torrent_file_entries(files, &select),
                    });
                }) as crate::torrent::FilesCb
            });
            let on_stats: Option<crate::torrent::StatsCb> = reporter.events.clone().map(|sink| {
                let have_stats = have_stats.clone();
                Arc::new(move |stats: crate::events::TorrentStats| {
                    have_stats.store(true, Ordering::Relaxed);
                    // Before the file list comes there is nothing to measure.
                    let measured = stats.stall != Some(crate::events::TorrentStall::Metadata);
                    if !stats.seeding && measured {
                        sink(&torrent_progress(&stats));
                    }
                    sink(&JsonEvent::TorrentStats(Box::new(stats)));
                }) as crate::torrent::StatsCb
            });
            let patience = job.torrent_stall_timeout_secs;
            let outcome = crate::torrent::with_stall_timeout(patience, || {
                crate::torrent::download_torrent(
                    &job.url,
                    &output_dir,
                    quiet,
                    config.proxy.clone(),
                    optimizer,
                    callbacks,
                    TorrentOptions {
                        config: config.torrent.clone(),
                        cancel: Some(ctx.cancel.clone()),
                        on_files,
                        on_file_progress,
                        on_stats,
                        selection: job.torrent.select.clone(),
                        seed: job.torrent.seed_limits(&config.torrent),
                    },
                )
            })?;
            Ok(match outcome {
                TorrentOutcome::Downloaded => Outcome::Saved(None),
                TorrentOutcome::HandedOff => Outcome::HandedOff,
            })
        }
        Protocol::Http if job.advanced => {
            let output = utils::resolve_output_path(job.output.clone(), &job.url, "download");
            let output_abs = absolute(&output);
            if output_abs.exists() {
                match job.overwrite {
                    OverwritePolicy::Skip => {
                        if !quiet {
                            println!("File already exists, skipping: {}", output_abs.display());
                        }
                        *kept = true;
                        return Ok(Outcome::Saved(Some(output_abs)));
                    }
                    OverwritePolicy::Rename | OverwritePolicy::Overwrite => {}
                }
            }
            let mut downloader = AdvancedDownloader::new(
                job.url.clone(),
                output_abs.to_string_lossy().into_owned(),
                quiet,
                config.proxy.clone(),
                optimizer,
            )?;
            if let Some(expected_sha256) = job.sha256.clone() {
                downloader.set_expected_sha256(expected_sha256);
            }
            downloader.set_extra_headers(job.headers.clone());
            downloader.set_cancel_token(ctx.cancel.clone());
            downloader.set_retries(job.retries);
            downloader.set_final_name(name.clone());
            downloader.set_timeout_secs(job.timeout)?;
            if let Some(v) = job.http_version.or(config.optimization.http_version) {
                downloader.set_http_version(v.ensure_available()?)?;
            }
            if !std::io::stdin().is_terminal() || jsonl {
                downloader.set_resume_policy(ResumePolicy::AlwaysResume);
            }
            if let Some(cb) = event_progress(reporter) {
                downloader.set_byte_progress_callback(move |b, t| cb(b, t));
            }
            if jsonl {
                downloader.set_status_callback(event_status(reporter));
            }
            downloader.download()?;
            Ok(Outcome::Saved(Some(name.path(output_abs))))
        }
        Protocol::Http => {
            let options = DownloadOptions {
                quiet_mode: quiet,
                output_path: job.output.clone(),
                verify_iso: job.verify_iso || job.sha256.is_some(),
                expected_sha256: job.sha256.clone(),
                extra_headers: job.headers.clone(),
                resume: job.resume,
                overwrite: job.overwrite,
                retries: job.retries,
                timeout_secs: job.timeout,
                cancel: Some(ctx.cancel.clone()),
                progress_callback: event_progress(reporter),
            };
            let path = crate::download::download_to_path_with(
                &job.url,
                config.proxy.clone(),
                optimizer,
                options,
                jsonl.then_some(&status as &(dyn Fn(String) + Send + Sync)),
                &mut on_name,
                None,
            )?;

            let is_iso = path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("iso"));
            if is_iso
                && !quiet
                && job.sha256.is_none()
                && job.checksum.is_none()
                && std::io::stdin().is_terminal()
            {
                println!("\nThis is an ISO file. Would you like to verify its integrity? (y/N)");
                let mut input = String::new();
                if std::io::stdin().read_line(&mut input).is_ok()
                    && input.trim().eq_ignore_ascii_case("y")
                {
                    let cb = |m: String| println!("{m}");
                    crate::verify_file_sha256(&path, None, Some(&cb))?;
                }
            }
            Ok(Outcome::Saved(Some(path)))
        }
    }
}

/// Transfer settings of a multi-file job (`hf://`, `ollama://`).
fn transfer_options(
    job: &DownloadJob,
    ctx: &RunContext,
    reporter: &Reporter,
) -> crate::fetch::TransferOptions {
    crate::fetch::TransferOptions {
        proxy: ctx.config.proxy.clone(),
        // Model hubs are APIs: no synthesized `Referer`.
        optimizer: Optimizer::from_config(ctx.config.optimization.clone())
            .with_auto_referer(false)
            .with_limiter(ctx.limiter.clone()),
        cancel: ctx.cancel.clone(),
        retries: job.retries,
        timeout: job.timeout,
        headers: job.headers.clone(),
        parallel_files: job.parallel_files,
        quiet: reporter.quiet || reporter.jsonl(),
        events: reporter.events.clone(),
    }
}

fn report_model(done: &crate::fetch::ModelDownload, quiet: bool) {
    if !quiet {
        println!(
            "Downloaded {} file(s) ({} already present), {} → {}",
            done.files,
            done.skipped,
            humansize::format_size(done.bytes, humansize::BINARY),
            done.path.display()
        );
    }
}

/// The URL recorded in the history: a local `.torrent` or `.meta4` file as
/// an absolute path, so a retry works from any folder (KGE-110).
fn history_url(job: &DownloadJob, proto: Protocol) -> String {
    let local_file = matches!(proto, Protocol::Torrent | Protocol::Metalink)
        && !job.url.contains("://")
        && Path::new(&job.url).is_file();
    if local_file {
        absolute(&job.url).to_string_lossy().into_owned()
    } else {
        job.url.clone()
    }
}

/// What a job of the queue may replace.
#[derive(Clone)]
pub(crate) struct Placed {
    /// The file it is to write to
    pub(crate) file: PathBuf,
    /// The [`file_mark`](crate::jobs::file_mark) of the file it may replace
    pub(crate) mark: Option<String>,
    /// `overwrite` was asked for in the folder of a rule: that includes a
    /// file whose name only the server tells
    pub(crate) asked: bool,
    /// Reserves a free name in the queue, next to the path it gets
    pub(crate) free: Arc<dyn Fn(&Path) -> PathBuf + Send + Sync>,
    /// The `.part` is complete and about to get its name: the queue saves so
    pub(crate) complete: Arc<dyn Fn(&Path) + Send + Sync>,
}

/// Gives the complete file of an engine its final name. Whatever happened
/// since the job started, and even at that moment, a file that the job may
/// not replace stays, and the new one gets a free name.
#[derive(Clone)]
pub(crate) struct FinalName {
    /// Without the queue: to replace the file is the policy
    overwrite: bool,
    placed: Option<Placed>,
    checks: Option<Arc<Checks>>,
    /// The name the file got
    chosen: Arc<Mutex<Option<PathBuf>>>,
}

impl FinalName {
    /// Check the complete file `part` and move it to `path`, or to a free name
    /// next to it. Returns the path it got. One with a wrong checksum is
    /// removed, and the file at `path` is not touched.
    pub(crate) fn save(&self, part: &Path, path: &Path) -> Result<PathBuf, BoxError> {
        let state = crate::download::state_path_for(path);
        let discard = || {
            let _ = std::fs::remove_file(part);
            let _ = std::fs::remove_file(&state);
        };
        // Without its checksum the file may still be good, and large: it is
        // kept, unless it would replace one, and the error says so.
        let unchecked = match self.check(part, path) {
            Err(e) if is_mismatch(&e) => {
                discard();
                return Err(e);
            }
            result => result.err(),
        };
        // Each time another program took the name first. No limit would be a
        // loop without end on a disk that answers wrong.
        for _ in 0..1_000 {
            let there = Self::there(path);
            let replace = there.as_ref().is_some_and(|m| self.may_replace(path, m));
            if replace && let Some(e) = unchecked {
                discard();
                let state = "The file that was there before was not touched; the downloaded one was not checked and is gone";
                return Err(with_state(e, state));
            }
            let to = match &there {
                Some(_) if !replace => self.free(path),
                _ => path.to_path_buf(),
            };
            if let Some(placed) = &self.placed {
                (placed.complete)(part);
            }
            #[cfg(test)]
            crate::place::tests::act(crate::place::tests::Moment::Chosen, &to);
            let moved = match there.filter(|_| replace) {
                // Asked for, whatever file is there.
                _ if self.replaces_any(path) && unchecked.is_none() => {
                    std::fs::rename(part, &to).map(|()| true)
                }
                Some(mark) => crate::place::replace_marked(part, &to, &mark),
                None => match crate::place::rename_new(part, &to) {
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
                    done => done.map(|()| true),
                },
            };
            if moved.map_err(|e| crate::download::not_moved(part, &to, &e))? {
                *crate::guard::lock(&self.chosen) = Some(to.clone());
                return match unchecked {
                    Some(e) => {
                        let _ = std::fs::remove_file(&state);
                        Err(with_state(e, &not_checked(&to)))
                    }
                    None => Ok(to),
                };
            }
        }
        Err(format!("No free name next to {}", path.display()).into())
    }

    fn check(&self, part: &Path, path: &Path) -> Result<(), BoxError> {
        if let Some(c) = &self.checks {
            #[cfg(test)]
            crate::place::tests::act(crate::place::tests::Moment::Checking, path);
            let sha256 = verify(&c.job, &c.ctx, &c.reporter, c.proto, part, path)?;
            *crate::guard::lock(&c.sha256) = Some(sha256);
        }
        Ok(())
    }

    /// `Some` once [`Self::save`] checked the file, with its SHA-256 if it was
    /// computed.
    fn checked(&self) -> Option<Option<String>> {
        crate::guard::lock(&self.checks.as_ref()?.sha256).clone()
    }

    /// An engine that names its own file (yt-dlp) says the name it got.
    /// Always false, for a `match` guard that only takes note.
    fn noted(&self, path: &str) -> bool {
        *crate::guard::lock(&self.chosen) = Some(PathBuf::from(path));
        false
    }

    /// The path [`Self::save`] gave.
    fn chosen(&self) -> Option<PathBuf> {
        crate::guard::lock(&self.chosen).clone()
    }

    /// The mark of what has the name `path`. A link to a file that does not
    /// exist has the name too.
    fn there(path: &Path) -> Option<String> {
        crate::jobs::file_mark(path)
            .or_else(|| std::fs::symlink_metadata(path).ok().map(|_| String::new()))
    }

    fn free(&self, path: &Path) -> PathBuf {
        match &self.placed {
            Some(placed) => (placed.free)(path),
            None => utils::numbered_path(path, |p| utils::is_taken(p) || crate::jobs::has_part(p)),
        }
    }

    /// The job was asked to replace what is at `path`, whatever it is.
    fn replaces_any(&self, path: &Path) -> bool {
        let Some(placed) = &self.placed else {
            return self.overwrite;
        };
        let key = |p: &Path| utils::name_key(Path::new(p.file_name().unwrap_or_default()));
        placed.asked && key(path) != key(&placed.file)
    }

    fn may_replace(&self, path: &Path, there: &str) -> bool {
        let own = self.placed.as_ref().and_then(|p| p.mark.as_deref());
        crate::jobs::is_marked(there, own) || self.replaces_any(path)
    }

    /// The path the engine was told to use, else `path`.
    fn path(&self, path: PathBuf) -> PathBuf {
        let chosen = self.chosen.lock().unwrap_or_else(|e| e.into_inner());
        chosen
            .clone()
            .map_or(path, |p| absolute(&p.to_string_lossy()))
    }
}

/// The name of a job with [`OverwritePolicy::Rename`] must be free before the
/// download starts. Only plain HTTP and WebDAV find a free one by themselves,
/// and not when they continue a `.part`.
pub(crate) fn needs_free_name(job: &DownloadJob) -> bool {
    let engine_renames = match job.protocol() {
        Protocol::Http => !job.advanced,
        Protocol::WebDav => true,
        _ => false,
    };
    job.overwrite == OverwritePolicy::Rename && (job.resume || !engine_renames)
}

/// The file `job` writes to, as far as its output and URL tell. `None` for the
/// kinds that save into a folder.
pub(crate) fn target_file(job: &DownloadJob) -> Option<PathBuf> {
    let default_name = match job.protocol() {
        Protocol::Http => "download",
        Protocol::WebDav => "webdav_output",
        Protocol::Ftp => "ftp_output",
        Protocol::Sftp => "sftp_output",
        _ => return None,
    };
    let path = utils::resolve_output_path(job.output.clone(), &job.url, default_name);
    Some(absolute(&path))
}

/// What a video job locks while it runs (see [`crate::ytdlp::lock_key`]);
/// `None` for any other job.
pub(crate) fn video_lock(job: &DownloadJob) -> Option<PathBuf> {
    matches!(job.protocol(), Protocol::Video).then(|| {
        let folder = job.output.as_deref().unwrap_or(".");
        crate::ytdlp::lock_key(folder, &job.url, &job.quality)
    })
}

fn absolute(p: &str) -> PathBuf {
    let p = PathBuf::from(p);
    if p.is_absolute() {
        p
    } else {
        std::env::current_dir().map(|d| d.join(&p)).unwrap_or(p)
    }
}

// ============================================================================
// Batch
// ============================================================================

/// Most URLs `--glob` may produce, for one URL or for a whole batch.
pub const MAX_URL_EXPANSION_LIMIT: usize = 10_000;

/// One piece of a URL under `--glob`.
enum GlobPart {
    Literal(String),
    List(Vec<String>),
    /// `count` values from `start`, `step` apart
    Range {
        start: u64,
        step: u64,
        count: usize,
        descending: bool,
        /// Zero-padded width of numbers
        width: usize,
        letters: bool,
    },
}

impl GlobPart {
    fn count(&self) -> usize {
        match self {
            GlobPart::Literal(_) => 1,
            GlobPart::List(items) => items.len(),
            GlobPart::Range { count, .. } => *count,
        }
    }

    fn item(&self, i: usize) -> String {
        match self {
            GlobPart::Literal(s) => s.clone(),
            GlobPart::List(items) => items[i].clone(),
            GlobPart::Range {
                start,
                step,
                descending,
                width,
                letters,
                ..
            } => {
                // `i * step` never exceeds the distance between the ends.
                let offset = i as u64 * step;
                let value = if *descending {
                    start - offset
                } else {
                    start + offset
                };
                if *letters {
                    char::from(value as u8).to_string()
                } else {
                    format!("{value:0width$}")
                }
            }
        }
    }
}

/// Why a URL pattern cannot be expanded (see [`UrlPatternError`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum UrlPatternErrorKind {
    /// More than [`MAX_URL_EXPANSION_LIMIT`] URLs
    TooManyUrls,
    /// The step is zero or not a number (`[1-9:0]`)
    InvalidStep,
    /// The ends of a letter range differ in case (`[a-Z]`)
    MixedCase,
    /// A number over 64 bits
    NumberTooLarge,
}

/// A URL pattern that cannot be expanded.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct UrlPatternError {
    /// What is wrong
    pub kind: UrlPatternErrorKind,
    /// The text between the brackets, when one range is at fault
    pub range: Option<String>,
    /// The URL at fault, without its password, when several were expanded
    pub url: Option<String>,
}

impl UrlPatternError {
    fn too_many() -> Self {
        UrlPatternError {
            kind: UrlPatternErrorKind::TooManyUrls,
            range: None,
            url: None,
        }
    }

    fn in_range(kind: UrlPatternErrorKind, range: &str) -> Self {
        UrlPatternError {
            kind,
            range: Some(range.to_string()),
            url: None,
        }
    }

    /// Stable machine-readable code (the JSONL `error` event):
    /// `too_many_urls` or `invalid_url_pattern`.
    pub fn code(&self) -> &'static str {
        match self.kind {
            UrlPatternErrorKind::TooManyUrls => "too_many_urls",
            _ => "invalid_url_pattern",
        }
    }
}

impl std::fmt::Display for UrlPatternError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(url) = &self.url {
            write!(f, "{url}: ")?;
        }
        let range = self.range.as_deref().unwrap_or_default();
        match self.kind {
            UrlPatternErrorKind::TooManyUrls => write!(
                f,
                "the URL patterns give more than {MAX_URL_EXPANSION_LIMIT} URLs"
            ),
            UrlPatternErrorKind::InvalidStep => write!(f, "invalid step in range '{range}'"),
            UrlPatternErrorKind::MixedCase => {
                write!(f, "range '{range}' mixes upper and lower case")
            }
            UrlPatternErrorKind::NumberTooLarge => {
                write!(f, "number too large in range '{range}'")
            }
        }
    }
}

impl Error for UrlPatternError {}

/// The pattern written between a pair of brackets or braces: `Ok(None)` when
/// it is not one (it stays literal), an error when it is a range that cannot
/// be expanded.
fn parse_glob_group(content: &str) -> Result<Option<GlobPart>, UrlPatternError> {
    let content = content.trim();
    if content.contains(',') {
        let items: Vec<String> = content
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        return Ok((!items.is_empty()).then_some(GlobPart::List(items)));
    }
    let (range, step) = match content.split_once(':') {
        Some((range, step)) => (range, Some(step.trim())),
        None => (content, None),
    };
    let Some((from, to)) = range.split_once('-') else {
        return Ok(None);
    };
    let (from, to) = (from.trim(), to.trim());
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let letter = |s: &str| s.len() == 1 && s.as_bytes()[0].is_ascii_alphabetic();
    let letters = letter(from) && letter(to);
    if !letters && !(digits(from) && digits(to)) {
        return Ok(None);
    }
    let step =
        match step {
            None => 1,
            Some(s) => s.parse::<u64>().ok().filter(|s| *s > 0).ok_or_else(|| {
                UrlPatternError::in_range(UrlPatternErrorKind::InvalidStep, content)
            })?,
        };
    let (start, end, width) = if letters {
        let (a, b) = (from.as_bytes()[0], to.as_bytes()[0]);
        if a.is_ascii_lowercase() != b.is_ascii_lowercase() {
            return Err(UrlPatternError::in_range(
                UrlPatternErrorKind::MixedCase,
                content,
            ));
        }
        (u64::from(a), u64::from(b), 0)
    } else {
        let number = |s: &str| {
            s.parse::<u64>().map_err(|_| {
                UrlPatternError::in_range(UrlPatternErrorKind::NumberTooLarge, content)
            })
        };
        let padded = |s: &str| if s.starts_with('0') { s.len() } else { 0 };
        (number(from)?, number(to)?, padded(from).max(padded(to)))
    };
    let count = (start.abs_diff(end) / step)
        .checked_add(1)
        .filter(|n| *n <= MAX_URL_EXPANSION_LIMIT as u64)
        .ok_or_else(UrlPatternError::too_many)?;
    Ok(Some(GlobPart::Range {
        start,
        step,
        count: count as usize,
        descending: start > end,
        width,
        letters,
    }))
}

/// Byte range of an IPv6 literal host (`[::1]`), which is never a pattern.
fn ipv6_host(url: &str) -> Option<std::ops::Range<usize>> {
    let begin = url.find("://")? + 3;
    let end = url[begin..]
        .find(['/', '?', '#'])
        .map_or(url.len(), |i| begin + i);
    let host = url[begin..end].rfind('@').map_or(begin, |i| begin + i + 1);
    let inner = url[host..end].strip_prefix('[')?;
    let close = inner.find(']')?;
    let address = inner[..close].split('%').next()?;
    address.parse::<std::net::Ipv6Addr>().ok()?;
    Some(host..host + close + 2)
}

/// Index of the bracket that closes the one at `open`.
fn closing_bracket(bytes: &[u8], open: usize) -> Option<usize> {
    let close = if bytes[open] == b'[' { b']' } else { b'}' };
    let mut depth = 0usize;
    let mut i = open;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i += 1;
        } else if bytes[i] == bytes[open] {
            depth += 1;
        } else if bytes[i] == close {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn parse_glob(url: &str) -> Result<Vec<GlobPart>, UrlPatternError> {
    let bytes = url.as_bytes();
    let ipv6 = ipv6_host(url);
    let mut parts = Vec::new();
    let mut literal = String::new();
    // Start of the not yet copied text.
    let mut copied = 0;
    let mut i = 0;
    while i < bytes.len() {
        if let Some(host) = &ipv6
            && i == host.start
        {
            i = host.end;
            continue;
        }
        match bytes[i] {
            b'\\' if matches!(bytes.get(i + 1), Some(b'[' | b']' | b'{' | b'}' | b'\\')) => {
                literal.push_str(&url[copied..i]);
                // Keep the escaped character, drop the backslash.
                copied = i + 1;
                i += 2;
            }
            b'[' | b'{' => {
                let Some(close) = closing_bracket(bytes, i) else {
                    i += 1;
                    continue;
                };
                let content = &url[i + 1..close];
                if content.contains('"') {
                    // JSON, e.g. `?filter={"a":1,"b":2}`.
                    i = close + 1;
                } else if content.contains(['[', '{']) {
                    i += 1;
                } else if let Some(group) = parse_glob_group(content)? {
                    literal.push_str(&url[copied..i]);
                    parts.push(GlobPart::Literal(std::mem::take(&mut literal)));
                    parts.push(group);
                    i = close + 1;
                    copied = i;
                } else {
                    i += 1;
                }
            }
            _ => i += 1,
        }
    }
    literal.push_str(&url[copied..]);
    parts.push(GlobPart::Literal(literal));
    Ok(parts)
}

/// Expand the patterns of one URL (`--glob`): ranges `[01-10]`, `[a-z]`,
/// `[1-9:2]` and lists `[us,eu]` or `{us,eu}`; several patterns give every
/// combination. `\[`, `\{` and `\\` stand for the character itself.
///
/// Only `http`, `https`, `ftp` and `sftp` URLs are touched; anything else
/// (magnets, local paths) comes back unchanged.
///
/// # Errors
///
/// More than [`MAX_URL_EXPANSION_LIMIT`] URLs, or a range that cannot be
/// expanded (step 0, mixed case, numbers over 64 bits).
pub fn expand_url_patterns(url: &str) -> Result<Vec<String>, String> {
    expand_url(url).map_err(|e| e.to_string())
}

/// [`expand_url_patterns`] with a typed error.
fn expand_url(url: &str) -> Result<Vec<String>, UrlPatternError> {
    let supported = url.split_once("://").is_some_and(|(scheme, _)| {
        ["http", "https", "ftp", "sftp"]
            .iter()
            .any(|s| scheme.eq_ignore_ascii_case(s))
    });
    if !supported {
        return Ok(vec![url.to_string()]);
    }
    let parts = parse_glob(url)?;
    // The size of the product, before anything is built.
    parts
        .iter()
        .try_fold(1usize, |total, part| {
            total
                .checked_mul(part.count())
                .filter(|n| *n <= MAX_URL_EXPANSION_LIMIT)
        })
        .ok_or_else(UrlPatternError::too_many)?;
    let mut urls = vec![String::new()];
    for part in &parts {
        if let GlobPart::Literal(text) = part {
            urls.iter_mut().for_each(|u| u.push_str(text));
        } else {
            urls = urls
                .iter()
                .flat_map(|prefix| (0..part.count()).map(move |i| prefix.clone() + &part.item(i)))
                .collect();
        }
    }
    Ok(urls)
}

/// [`expand_url_patterns`] over a whole batch; the limit applies to the total.
///
/// # Errors
///
/// Same as [`expand_url_patterns`].
pub fn expand_url_list(urls: &[String]) -> Result<Vec<String>, String> {
    expand_urls(urls).map_err(|e| e.to_string())
}

/// [`expand_url_list`] with a typed error.
fn expand_urls(urls: &[String]) -> Result<Vec<String>, UrlPatternError> {
    let mut all = Vec::new();
    for url in urls {
        let expanded = expand_url(url).map_err(|e| UrlPatternError {
            url: Some(redact_url(url)),
            ..e
        })?;
        all.extend(expanded);
        if all.len() > MAX_URL_EXPANSION_LIMIT {
            return Err(UrlPatternError::too_many());
        }
    }
    Ok(all)
}

/// The downloads described by `text` (one URL per line, with the patterns of
/// [`expand_url_patterns`]), ready for [`run_job`] or
/// [`JobManager`](crate::JobManager). Nothing is downloaded or created.
///
/// Options are copied from `template`. Every file gets its own destination
/// inside `output_dir`, also when two URLs end in the same name. Without an
/// explicit `template.output`, the smart rules of `config` choose a folder
/// inside `output_dir`; with one, files go straight into `output_dir`.
/// For several URLs, these are the destinations `kget --glob` uses. (For one
/// URL, the CLI does as without `--glob`: `-O` may name the file.)
///
/// ```rust
/// use kget::{Config, DownloadJob, expand_url_jobs};
///
/// let jobs = expand_url_jobs(
///     "https://example.com/{us,eu}/file.zip",
///     "downloads".as_ref(),
///     &DownloadJob::default(),
///     &Config::default(),
/// )?;
/// assert_eq!(jobs.len(), 2);
/// assert_ne!(jobs[0].output, jobs[1].output);
/// # Ok::<(), kget::UrlPatternError>(())
/// ```
///
/// # Errors
///
/// More than [`MAX_URL_EXPANSION_LIMIT`] URLs in total, or a range that
/// cannot be expanded; see [`UrlPatternErrorKind`].
pub fn expand_url_jobs(
    text: &str,
    output_dir: &Path,
    template: &DownloadJob,
    config: &Config,
) -> Result<Vec<DownloadJob>, UrlPatternError> {
    let urls = expand_urls(&parse_url_list(text))?;
    Ok(batch_jobs_with(&urls, output_dir, template, config))
}

/// URLs listed in a batch file: one per line, blank lines and `#` comments
/// ignored.
pub fn parse_url_list(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_string)
        .collect()
}

/// One job per URL, each with a unique destination inside `output_dir` so two
/// `…/file.zip` URLs never collide. Options are copied from `template`.
pub fn batch_jobs(urls: &[String], output_dir: &Path, template: &DownloadJob) -> Vec<DownloadJob> {
    batch_jobs_with(urls, output_dir, template, &Config::default())
}

/// [`batch_jobs`] with smart rules from `config`: without an explicit output
/// in `template`, each URL goes to its rule's folder inside `output_dir`.
fn batch_jobs_with(
    urls: &[String],
    output_dir: &Path,
    template: &DownloadJob,
    config: &Config,
) -> Vec<DownloadJob> {
    let mut names = utils::UniqueNames::default();
    urls.iter()
        .map(|url| {
            let mut job = template.clone();
            job.url = url.clone();
            let proto = job.protocol();
            if proto == Protocol::Ollama || (proto == Protocol::HuggingFace && template.hf_cache) {
                // Into the Ollama models directory / hub cache, where tools find it.
                job.output = None;
                return job;
            }
            let dir = crate::organize::batch_dir(url, template, config, output_dir);
            let output_dir = dir.as_path();
            job.output = Some(match proto {
                // A whole repository or folder gets its own sub-directory.
                Protocol::HuggingFace => match crate::hf::HfRef::parse(url) {
                    Ok(r) if r.path.is_none() => {
                        output_dir.join(r.name()).to_string_lossy().into_owned()
                    }
                    _ => output_dir.to_string_lossy().into_owned(),
                },
                Protocol::Http | Protocol::WebDav | Protocol::Ftp | Protocol::Sftp => {
                    let name = utils::get_filename_from_url_or_default(url, "download");
                    let path = if template.overwrite == OverwritePolicy::Overwrite {
                        names.free(output_dir, &name)
                    } else {
                        // -c / --no-clobber must find the existing file under its own name
                        names.first_or_free(output_dir, &name)
                    };
                    path.to_string_lossy().into_owned()
                }
                _ => output_dir.to_string_lossy().into_owned(),
            });
            job
        })
        .collect()
}

/// Error when `-O` names a file but several URLs need a folder.
pub fn check_output_folder(output_dir: &Path) -> Result<(), BoxError> {
    if output_dir.exists() && !output_dir.is_dir() {
        return Err(format!(
            "'{}' is an existing file: with several URLs, -O is the folder they are saved in",
            output_dir.display()
        )
        .into());
    }
    Ok(())
}

/// Download `urls` into `output_dir`, `jobs` at a time, and return
/// `(succeeded, failed)`.
///
/// Shared by `kget --batch` and the interactive `batch` command. Prints a
/// summary and one `[OK]` / `[FAIL]` line per URL, or — with `jsonl` — only
/// JSON Lines events tagged with their `"url"`.
pub fn run_urls(
    urls: Vec<String>,
    output_dir: &Path,
    jobs: usize,
    template: &DownloadJob,
    ctx: &RunContext,
    jsonl: bool,
) -> Result<(usize, usize), BoxError> {
    check_output_folder(output_dir)?;
    std::fs::create_dir_all(output_dir)
        .map_err(|e| format!("Cannot create the folder '{}': {e}", output_dir.display()))?;
    let jobs = jobs.clamp(1, 64);
    if !jsonl {
        println!("Batch: {} URL(s) queued, {} at a time", urls.len(), jobs);
    }

    let batch = batch_jobs_with(&urls, output_dir, template, &ctx.config);
    for job in &batch {
        if let Some(dir) = job.output.as_deref().map(Path::new).and_then(Path::parent) {
            let _ = std::fs::create_dir_all(dir);
        }
    }

    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(jobs)
        .thread_name(|i| format!("kget-batch-{i}"))
        .build()?;
    let results: Vec<Result<(), String>> = pool.install(|| {
        use rayon::prelude::*;
        batch
            .par_iter()
            .map(|job| {
                let reporter = if jsonl {
                    Reporter::jsonl_stdout(Some(job.url.clone()))
                } else {
                    Reporter::quiet()
                };
                let r = run_job(job, ctx, &reporter)
                    .map(|_| ())
                    .map_err(|e| redact_urls_in_text(&e.to_string()));
                if !jsonl {
                    let url = redact_url(&job.url);
                    match &r {
                        Ok(()) => println!("[OK]   {url}"),
                        Err(e) => eprintln!("[FAIL] {url} — {e}"),
                    }
                }
                r
            })
            .collect()
    });

    let failed = results.iter().filter(|r| r.is_err()).count();
    let succeeded = results.len() - failed;
    if !jsonl {
        println!(
            "Batch complete: {} succeeded, {} failed.",
            succeeded, failed
        );
    }
    Ok((succeeded, failed))
}

// ============================================================================
// Option parsing and scheduling
// ============================================================================

/// Parse `<algorithm>:<hex>` (or a bare hex digest whose length identifies the
/// algorithm) as given to `--checksum`.
pub fn parse_checksum_spec(spec: &str) -> Result<(ChecksumAlgorithm, String), BoxError> {
    let (algo, hex) = match spec.split_once(':') {
        Some((a, h)) => (
            ChecksumAlgorithm::parse(a)
                .ok_or_else(|| format!("Unknown checksum algorithm '{a}'"))?,
            h,
        ),
        None => (
            ChecksumAlgorithm::from_hex_len(spec)
                .ok_or("Cannot infer checksum algorithm; use <algorithm>:<hex>")?,
            spec,
        ),
    };
    let hex = hex.trim().to_ascii_lowercase();
    if hex.is_empty() || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("Invalid checksum '{spec}'").into());
    }
    Ok((algo, hex))
}

/// Parse `-H "Name: value"` (also `Name:value`); invalid headers are reported
/// on stderr and skipped.
pub fn parse_extra_headers(raw: &[String]) -> Vec<(String, String)> {
    raw.iter()
        .filter_map(|h| match h.split_once(':') {
            Some((k, v)) if !k.trim().is_empty() => {
                Some((k.trim().to_string(), v.trim().to_string()))
            }
            _ => {
                eprintln!("Warning: ignoring invalid header '{h}' (expected \"Name: value\")");
                None
            }
        })
        .collect()
}

/// When a queued download should start, as Unix seconds (`kget queue add
/// --at`, the MCP `start_at` argument). Accepted forms:
///
/// - `HH:MM` — the next occurrence of that local time (today, or tomorrow
///   when it has passed), like `kget --at`; never in the past.
/// - `YYYY-MM-DD HH:MM[:SS]` (also with `T` instead of the space) — local time.
/// - RFC 3339 with an offset (`2026-12-20T03:00:00-03:00`).
///
/// A full date that is not in the future is an error. A local time skipped
/// by a DST jump starts one hour later; an ambiguous one (clocks going back)
/// is the earlier of the two.
pub fn parse_start_time(spec: &str) -> Result<u64, BoxError> {
    parse_start_time_at(spec, &chrono::Local::now())
}

/// [`parse_start_time`] relative to `now` (its time zone is the local one).
pub fn parse_start_time_at<Tz: chrono::TimeZone>(
    spec: &str,
    now: &chrono::DateTime<Tz>,
) -> Result<u64, BoxError> {
    use chrono::{NaiveDateTime, NaiveTime};

    let spec = spec.trim();
    let tz = now.timezone();
    let resolve = |naive: NaiveDateTime| {
        tz.from_local_datetime(&naive)
            .earliest()
            .or_else(|| {
                tz.from_local_datetime(&(naive + chrono::Duration::hours(1)))
                    .earliest()
            })
            .map(|t| t.timestamp())
            .ok_or_else(|| {
                BoxError::from(format!("'{spec}' does not exist in the local time zone"))
            })
    };

    let ts = if let Ok(time) = NaiveTime::parse_from_str(spec, "%H:%M") {
        let mut date = now.date_naive();
        if now.time() >= time {
            date = date.succ_opt().ok_or("Invalid date")?;
        }
        resolve(date.and_time(time))?
    } else {
        let local = [
            "%Y-%m-%d %H:%M",
            "%Y-%m-%d %H:%M:%S",
            "%Y-%m-%dT%H:%M",
            "%Y-%m-%dT%H:%M:%S",
        ]
        .iter()
        .find_map(|f| NaiveDateTime::parse_from_str(spec, f).ok());
        let ts = match local {
            Some(naive) => resolve(naive)?,
            None => chrono::DateTime::parse_from_rfc3339(spec)
                .map_err(|_| {
                    format!(
                        "Invalid time '{spec}'. Expected HH:MM, \"YYYY-MM-DD HH:MM\" or an RFC 3339 timestamp"
                    )
                })?
                .timestamp(),
        };
        if ts <= now.timestamp() {
            return Err(format!("The time '{spec}' is in the past").into());
        }
        ts
    };
    u64::try_from(ts).map_err(|_| format!("The time '{spec}' is out of range").into())
}

/// `YYYY-MM-DD HH:MM` in local time for a Unix timestamp (seconds).
pub fn format_local_time(ts: u64) -> String {
    use chrono::TimeZone;
    i64::try_from(ts)
        .ok()
        .and_then(|t| chrono::Local.timestamp_opt(t, 0).single())
        .map(|t| t.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|| ts.to_string())
}

/// Unix time of the next occurrence of `time` (`HH:MM`, local time), the
/// form `kget --at` takes.
pub fn next_start_time(time: &str) -> Result<u64, BoxError> {
    chrono::NaiveTime::parse_from_str(time.trim(), "%H:%M")
        .map_err(|_| format!("Invalid time '{time}'. Expected HH:MM (24-hour)"))?;
    parse_start_time(time)
}

/// Sleep until the next occurrence of `time` (format `HH:MM`, local time).
///
/// Uses the system time zone (including on Windows) and re-checks the clock
/// every 30 seconds, so DST changes and system sleep are handled.
pub fn wait_until(time: &str, quiet: bool) -> Result<(), BoxError> {
    use chrono::{Local, NaiveTime, TimeZone};

    let target_time = NaiveTime::parse_from_str(time.trim(), "%H:%M")
        .map_err(|_| format!("Invalid time '{time}'. Expected HH:MM (24-hour)"))?;

    let now = Local::now();
    let mut date = now.date_naive();
    if now.time() >= target_time {
        date = date.succ_opt().ok_or("Invalid date")?;
    }
    let target_at = |d: chrono::NaiveDate| {
        let naive = d.and_time(target_time);
        Local
            .from_local_datetime(&naive)
            .earliest()
            // Skipped by a DST jump: start one hour later.
            .or_else(|| {
                Local
                    .from_local_datetime(&(naive + chrono::Duration::hours(1)))
                    .earliest()
            })
    };
    let first = target_at(date).ok_or("Cannot compute the scheduled time")?;

    if !quiet {
        let secs = (first - now).num_seconds().max(0);
        println!(
            "Scheduled for {} — waiting {:02}h {:02}m {:02}s …",
            first.format("%Y-%m-%d %H:%M"),
            secs / 3600,
            (secs % 3600) / 60,
            secs % 60
        );
    }

    while let Some(target) = target_at(date) {
        let now = Local::now();
        if now >= target {
            break;
        }
        let remaining = (target - now).to_std().unwrap_or_default();
        std::thread::sleep(remaining.min(std::time::Duration::from_secs(30)));
    }

    if !quiet {
        println!("Starting scheduled download…");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A video, whose name yt-dlp gives: it is checked under that name.
    #[test]
    fn only_the_file_that_was_checked_is_removed() {
        use crate::place::tests::{Moment, on};
        let mut job = DownloadJob::new("https://video.example/v");
        job.checksum = Some((ChecksumAlgorithm::Md5, "00".into()));
        for changed in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let (file, tmp) = (dir.path().join("v.mp4"), dir.path().join("tmp"));
            std::fs::write(&file, "video").unwrap();
            if changed {
                let to = file.clone();
                on(Moment::Checking, &file, move || {
                    std::fs::write(&tmp, "theirs").unwrap();
                    std::fs::rename(&tmp, &to).unwrap();
                });
            }
            let (ctx, reporter) = (RunContext::new(Config::default()), Reporter::default());
            let e = verify_saved(&job, &ctx, &reporter, Protocol::Video, &file).unwrap_err();
            assert!(is_mismatch(&e), "{e}");
            let left = std::fs::read_dir(dir.path()).unwrap().count();
            assert_eq!(left, usize::from(changed));
            if changed {
                assert_eq!(std::fs::read(&file).unwrap(), b"theirs");
            }
        }
    }

    /// KGE-120: the event behind the JSONL output and the frontends.
    #[test]
    fn only_a_complete_torrent_is_100_percent() {
        let percent = |downloaded, size| {
            let stats = crate::events::TorrentStats {
                downloaded,
                size,
                ..Default::default()
            };
            match torrent_progress(&stats) {
                JsonEvent::Progress { percent, .. } => percent,
                other => panic!("{other:?}"),
            }
        };
        let size = 100_000_000_000;
        assert_eq!(percent(size - 1, size), Some(99.9));
        assert_eq!(percent(size, size), Some(100.0));
        assert_eq!(percent(size / 2, size), Some(50.0));
        assert_eq!(percent(0, 0), None);
    }

    #[test]
    fn a_local_torrent_goes_to_the_history_as_an_absolute_path() {
        // cargo runs tests in the crate root, where Cargo.toml exists.
        let local = DownloadJob::new("Cargo.toml");
        let url = history_url(&local, Protocol::Torrent);
        assert!(Path::new(&url).is_absolute(), "{url}");
        assert!(url.ends_with("Cargo.toml"));
        // Links and missing files stay as typed.
        for u in [
            "magnet:?xt=urn:btih:abc",
            "https://x.y/a.torrent",
            "missing.torrent",
        ] {
            assert_eq!(history_url(&DownloadJob::new(u), Protocol::Torrent), u);
        }
        assert_eq!(history_url(&local, Protocol::Http), "Cargo.toml");
    }

    #[test]
    fn ftp_and_sftp_stop_cleanly_on_cancel() {
        // The CLI's first Ctrl+C then cancels them (keeping the `.part`)
        // instead of exiting at once.
        assert!(is_cancel_aware(Protocol::Ftp));
        assert!(is_cancel_aware(Protocol::Sftp));
        assert!(!is_cancel_aware(Protocol::Metalink));
    }

    #[test]
    fn the_cancel_message_says_when_a_rerun_needs_c() {
        let job = |url: &str, advanced: bool, resume: bool, overwrite| {
            let mut j = DownloadJob::new(url.to_string());
            j.advanced = advanced;
            j.resume = resume;
            j.overwrite = overwrite;
            j
        };
        let o = OverwritePolicy::Overwrite;
        let needs_c = [
            job("https://h/a.bin", false, false, o),
            job("ftp://h/a.bin", false, false, o),
            job("sftp://h/a.bin", false, false, o),
        ];
        for j in &needs_c {
            assert!(!resumes_on_rerun(j), "{}", j.url);
            assert!(cancelled_message(j).contains("with -c"), "{}", j.url);
        }
        let resumes = [
            job("https://h/a.bin", true, false, o),
            job("https://h/a.bin", false, true, o),
            job("ftp://h/a.bin", false, true, o),
            job("ftp://h/a.bin", false, false, OverwritePolicy::Rename),
            job("hf://org/model", false, false, o),
        ];
        for j in &resumes {
            assert!(resumes_on_rerun(j), "{}", j.url);
            assert!(!cancelled_message(j).contains("-c"), "{}", j.url);
        }
    }

    #[test]
    fn start_time_parsing() {
        use chrono::{FixedOffset, TimeZone};
        let tz = FixedOffset::west_opt(3 * 3600).unwrap();
        let now = tz.with_ymd_and_hms(2026, 12, 15, 10, 0, 0).unwrap();
        let at =
            |y, mo, d, h, mi| tz.with_ymd_and_hms(y, mo, d, h, mi, 0).unwrap().timestamp() as u64;

        // HH:MM is the next occurrence: later today, else tomorrow.
        assert_eq!(
            parse_start_time_at("23:30", &now).unwrap(),
            at(2026, 12, 15, 23, 30)
        );
        assert_eq!(
            parse_start_time_at("09:59", &now).unwrap(),
            at(2026, 12, 16, 9, 59)
        );
        assert_eq!(
            parse_start_time_at("10:00", &now).unwrap(),
            at(2026, 12, 16, 10, 0)
        );

        // Full dates, local or with an offset.
        let want = at(2026, 12, 20, 3, 0);
        for spec in [
            "2026-12-20 03:00",
            "2026-12-20T03:00",
            " 2026-12-20 03:00:00 ",
            "2026-12-20T06:00:00Z",
            "2026-12-20T03:00:00-03:00",
        ] {
            assert_eq!(parse_start_time_at(spec, &now).unwrap(), want, "{spec}");
        }

        // A full date in the past (or exactly now) is rejected.
        for spec in [
            "2026-12-15 09:59",
            "2026-12-15 10:00",
            "2020-01-01T00:00:00Z",
        ] {
            let err = parse_start_time_at(spec, &now).unwrap_err().to_string();
            assert!(err.contains("in the past"), "{spec}: {err}");
        }
        for spec in ["", "25:00", "tomorrow", "2026-13-01 00:00", "12:00pm"] {
            let err = parse_start_time_at(spec, &now).unwrap_err().to_string();
            assert!(err.contains("Invalid time"), "{spec}: {err}");
        }
    }

    #[test]
    fn checksum_spec_parsing() {
        let (algo, hex) = parse_checksum_spec("md5:ABCDEF").unwrap();
        assert_eq!(algo, ChecksumAlgorithm::Md5);
        assert_eq!(hex, "abcdef");
        let sha256 = "a".repeat(64);
        assert_eq!(
            parse_checksum_spec(&sha256).unwrap().0,
            ChecksumAlgorithm::Sha256
        );
        assert!(parse_checksum_spec("nope:abc").is_err());
        assert!(parse_checksum_spec("sha256:xyz").is_err());
    }

    #[test]
    fn header_parsing() {
        let h = parse_extra_headers(&["Referer: https://x".into(), "bad".into(), "A:b".into()]);
        assert_eq!(
            h,
            vec![
                ("Referer".to_string(), "https://x".to_string()),
                ("A".to_string(), "b".to_string())
            ]
        );
    }

    #[test]
    fn url_list_and_unique_batch_outputs() {
        let urls = parse_url_list("# c\n\nhttp://a/f.zip\n  http://b/f.zip  \nmagnet:?xt=1\n");
        assert_eq!(urls.len(), 3);
        let dir = Path::new("out");
        let jobs = batch_jobs(&urls, dir, &DownloadJob::default());
        assert_ne!(jobs[0].output, jobs[1].output);
        assert_eq!(jobs[2].output.as_deref(), Some("out"));
    }

    fn glob(url: &str) -> Vec<String> {
        expand_url_patterns(url).unwrap()
    }

    /// KGE-126: the list the apps, the daemon and the MCP server build on.
    #[test]
    fn url_jobs_have_their_own_destinations() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("f.zip"), b"mine").unwrap();
        let config = Config {
            rules_enabled: false,
            ..Default::default()
        };
        let template = DownloadJob {
            retries: 7,
            ..Default::default()
        };
        let jobs = expand_url_jobs(
            "# list\nhttps://h/{us,eu}/f.zip\n\nhttps://h/g[1-2]",
            dir.path(),
            &template,
            &config,
        )
        .unwrap();
        let got: Vec<_> = jobs
            .iter()
            .map(|j| (j.url.as_str(), j.output.clone().unwrap()))
            .collect();
        let at = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
        assert_eq!(
            got,
            [
                ("https://h/us/f.zip", at("f (1).zip")),
                ("https://h/eu/f.zip", at("f (2).zip")),
                ("https://h/g1", at("g1")),
                ("https://h/g2", at("g2")),
            ]
        );
        assert!(jobs.iter().all(|j| j.retries == 7));
    }

    #[test]
    fn url_jobs_follow_the_rules_unless_the_folder_is_explicit() {
        let dir = tempfile::tempdir().unwrap();
        let config = Config {
            rules_enabled: true,
            rules: vec![
                serde_json::from_value(serde_json::json!({
                    "name": "zips",
                    "match": { "extensions": ["zip"] },
                    "action": { "folder": "Zips" }
                }))
                .unwrap(),
            ],
            ..Default::default()
        };
        let outputs = |template: &DownloadJob| -> Vec<_> {
            expand_url_jobs("https://h/{a,b}/f.zip", dir.path(), template, &config)
                .unwrap()
                .into_iter()
                .map(|j| PathBuf::from(j.output.unwrap()))
                .collect()
        };
        let zips = dir.path().join("Zips");
        assert_eq!(
            outputs(&DownloadJob::default()),
            [zips.join("f.zip"), zips.join("f (1).zip")]
        );
        let explicit = DownloadJob {
            output: Some(dir.path().to_string_lossy().into_owned()),
            ..Default::default()
        };
        assert_eq!(
            outputs(&explicit),
            [dir.path().join("f.zip"), dir.path().join("f (1).zip")]
        );
        assert!(!zips.exists(), "nothing is created");
    }

    #[test]
    fn url_job_errors_are_typed() {
        use UrlPatternErrorKind::*;
        for (pattern, kind, code, range) in [
            ("[1-5:0]", InvalidStep, "invalid_url_pattern", Some("1-5:0")),
            ("[a-Z]", MixedCase, "invalid_url_pattern", Some("a-Z")),
            (
                "[1-99999999999999999999]",
                NumberTooLarge,
                "invalid_url_pattern",
                Some("1-99999999999999999999"),
            ),
            ("[1-10001]", TooManyUrls, "too_many_urls", None),
        ] {
            let e = expand_url_jobs(
                &format!("https://h/ok\nhttps://me:hunter2@h/{pattern}"),
                Path::new("."),
                &DownloadJob::default(),
                &Config::default(),
            )
            .unwrap_err();
            assert_eq!(
                (e.kind, e.code(), e.range.as_deref()),
                (kind, code, range),
                "{pattern}"
            );
            let text = e.to_string();
            assert!(e.url.is_some() && !text.contains("hunter2"), "{text}");
        }
    }

    fn under(paths: &[&str]) -> Vec<String> {
        paths.iter().map(|p| format!("https://h/{p}")).collect()
    }

    #[test]
    fn glob_ranges_and_lists() {
        for (pattern, want) in [
            ("f[01-03]", &["f01", "f02", "f03"][..]),
            ("f[1-5:2]", &["f1", "f3", "f5"]),
            ("f[10-08]", &["f10", "f09", "f08"]),
            ("f[3-1]", &["f3", "f2", "f1"]),
            ("f[a-c]", &["fa", "fb", "fc"]),
            ("f[C-A:2]", &["fC", "fA"]),
            ("{us,eu}/f", &["us/f", "eu/f"]),
            ("[a-b][1-2]", &["a1", "a2", "b1", "b2"]),
            (
                "f[18446744073709551614-18446744073709551615]",
                &["f18446744073709551614", "f18446744073709551615"],
            ),
            (
                "f[0-18446744073709551615:18446744073709551615]",
                &["f0", "f18446744073709551615"],
            ),
        ] {
            assert_eq!(
                glob(&format!("https://h/{pattern}")),
                under(want),
                "{pattern}"
            );
        }
    }

    #[test]
    fn glob_patterns_of_different_lengths() {
        for (pattern, want) in [
            ("[us,asia]/f[1-2]", ["us/f1", "us/f2", "asia/f1", "asia/f2"]),
            ("[asia,us]/f[1-2]", ["asia/f1", "asia/f2", "us/f1", "us/f2"]),
            ("[9-10]/f[1-2]", ["9/f1", "9/f2", "10/f1", "10/f2"]),
            ("[10-9]/f[1-2]", ["10/f1", "10/f2", "9/f1", "9/f2"]),
        ] {
            assert_eq!(
                glob(&format!("https://h/{pattern}")),
                under(&want),
                "{pattern}"
            );
            let zipped: Vec<String> = under(&want).iter().map(|u| format!("{u}.zip")).collect();
            assert_eq!(
                glob(&format!("https://h/{pattern}.zip")),
                zipped,
                "{pattern}"
            );
        }
    }

    #[test]
    fn glob_leaves_other_text_alone() {
        for input in [
            "magnet:?xt=urn:btih:abc&dn=Show [01-03]",
            "/tmp/Show [01-03].torrent",
            "C:\\dir\\[1-2].meta4",
            "file[1-2]",
            "hf://org/repo[1-2]",
            "http://[::1]/f",
            "http://user@[2001:db8::1-2]:8080/f",
            "https://h/f?filter={\"a\":1,\"b\":2}",
            "https://h/f?filter=[{\"a\":[1,2]}]",
            "https://h/f[abc]",
            "https://h/f[]",
            "https://h/f[1-]",
            "https://h/f[-1-3]",
            "https://h/f[1-2",
            "https://h/a\\b",
        ] {
            // `[2001:db8::1-2]` is not an address, but not a range either.
            assert_eq!(glob(input), [input], "{input}");
        }
        assert_eq!(
            glob("http://[fe80::1%25eth0]:81/f[1-2]"),
            [
                "http://[fe80::1%25eth0]:81/f1",
                "http://[fe80::1%25eth0]:81/f2"
            ]
        );
    }

    #[test]
    fn glob_escapes() {
        assert_eq!(
            glob(r"https://h/a\[1-2]\{x,y}\\/f[1-2]"),
            under(&[r"a[1-2]{x,y}\/f1", r"a[1-2]{x,y}\/f2"])
        );
    }

    #[test]
    fn glob_rejects_bad_ranges() {
        for pattern in ["[1-5:0]", "[1-5:x]", "[a-Z]", "[1-99999999999999999999]"] {
            assert!(
                expand_url_patterns(&format!("https://h/{pattern}")).is_err(),
                "{pattern}"
            );
        }
    }

    #[test]
    fn glob_limit_is_an_error() {
        assert_eq!(glob("https://h/[1-10000]").len(), 10_000);
        assert_eq!(glob("https://h/[1-100]/[1-100]").len(), 10_000);
        for pattern in [
            "[1-10001]",
            "[0-18446744073709551615]",
            "[1-101]/[1-100]",
            "[1-10000]/[1-10000]/[1-10000]/[1-10000]/[1-10000]/[1-10000]",
        ] {
            let err = expand_url_patterns(&format!("https://h/{pattern}")).unwrap_err();
            assert!(err.contains("10000"), "{pattern}: {err}");
        }
        let batch = under(&["a[1-6000]", "b[1-6000]"]);
        assert!(
            expand_url_list(&batch).is_err(),
            "the limit is for the batch"
        );
    }

    #[test]
    fn batch_lists_are_not_expanded_by_default() {
        assert_eq!(
            parse_url_list("https://h/f?ids=[1,2,3]\n# c\nhttps://h/p[1-2]"),
            under(&["f?ids=[1,2,3]", "p[1-2]"])
        );
    }

    #[test]
    fn machine_consumers_never_get_credential_prompts() {
        let job = DownloadJob::new("sftp://alice@example.com/f.bin");
        let mut ctx = RunContext::new(Config::default());
        // Library default: no prompts at all.
        assert!(!credential_resolver(&job, &ctx, &Reporter::terminal()).can_prompt());
        // Even with prompts enabled, an event sink (JSONL, GUI, job manager)
        // keeps the resolver non-interactive.
        ctx.credential_prompts = true;
        let events = Reporter::events(Arc::new(|_: &JsonEvent| {}));
        assert!(!credential_resolver(&job, &ctx, &events).can_prompt());
    }

    #[test]
    fn job_roundtrips_through_json() {
        let mut job = DownloadJob::new("https://example.com/a.iso");
        job.protocol = Some(Protocol::Http);
        job.checksum = Some((ChecksumAlgorithm::Sha256, "ab".into()));
        job.quality = VideoQuality::P720;
        job.overwrite = OverwritePolicy::Skip;
        let json = serde_json::to_string(&job).unwrap();
        let back: DownloadJob = serde_json::from_str(&json).unwrap();
        assert_eq!(back, job);
        let minimal: DownloadJob = serde_json::from_str(r#"{"url":"https://x/y"}"#).unwrap();
        assert_eq!(minimal, DownloadJob::new("https://x/y"));
    }
}
