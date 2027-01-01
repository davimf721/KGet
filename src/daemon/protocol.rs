//! Wire protocol of the daemon: newline-delimited JSON-RPC 2.0.
//!
//! Each request and response is one JSON object on one line (UTF-8, at most
//! [`MAX_REQUEST_BYTES`](super::MAX_REQUEST_BYTES)). Batches (arrays) are
//! accepted. The protocol is versioned with [`PROTOCOL_VERSION`] (returned by
//! `version`); new methods and fields may be added within a version, removals
//! or incompatible changes bump it.
//!
//! | Method | Params | Result |
//! |--------|--------|--------|
//! | `version` | – | `{protocol, kget, pid, started_at, transport, download_dir, allow_outside_download_dir, torrent_native, methods}` |
//! | `auth` | `{token}` | `{ok: true}` — first request on the TCP transport |
//! | `submit` | [`SubmitParams`] | job snapshot |
//! | `list` | `{states?: [state], limit?}` | `{jobs: [job]}` |
//! | `get` | `{id}` | job snapshot |
//! | `wait` | `{id, timeout_secs?}` | `{finished, job}` |
//! | `cancel` / `pause` / `resume` / `remove` | `{id}` | job snapshot |
//! | `repeat` | [`RepeatParams`] | snapshot of the new job |
//! | `subscribe` | `{ids?: [id], progress?: bool}` | `{subscribed: true}`, then `job.event` notifications |
//! | `unsubscribe` | – | `{subscribed: false}` |
//! | `history.query` | [`HistoryParams`] | `{entries: [entry], total}` |
//! | `config.get` | – | `{config, download_dir, allow_outside_download_dir, max_concurrent}` |
//! | `config.reload` | – | same as `config.get`, after rereading `config.json` (rules, tags, bandwidth, profiles; the `daemon` section stays as started); running jobs go on. `INVALID_STATE` if the file is empty or does not parse, or if the daemon was started with a configuration other than `config.json` |
//! | `throttle.get` | – | bandwidth status (below) |
//! | `throttle.set` | [`ThrottleParams`] | bandwidth status |
//! | `when_done.get` | – | [`WhenDoneStatus`](crate::when_done::WhenDoneStatus) |
//! | `when_done.set` | [`WhenDone`](crate::when_done::WhenDone) | same as `when_done.get` |
//! | `when_done.cancel` | – | same, with `cancelled: true` if a countdown was stopped |
//! | `shutdown` | – | `{ok: true}`; running jobs are saved and resumed on the next start |
//!
//! A job snapshot is a [`JobInfo`](crate::jobs::JobInfo) with credentials
//! removed from URLs and header values replaced by `"<redacted>"`:
//!
//! ```json
//! {"id":1,"state":"running","protocol":"http","created_at":1760000000,
//!  "started_at":1760000001,"finished_at":null,"path":null,"error":null,
//!  "handed_off":false,"scheduled_at":null,"progress":{"bytes":1024,
//!  "total":4096,"percent":25.0,"speed_bps":2048,"eta_secs":1},
//!  "job":{"url":"https://example.com/a.iso",…}}
//! ```
//!
//! **Scheduled jobs** (KGet 1.9): `submit` with `scheduled_at` (Unix
//! seconds) queues a job that starts no earlier than that time. Until then
//! its state is `queued` and its snapshot has `scheduled_at` in the future;
//! clients compare it with the current time to show "starts at …". The time
//! survives a daemon restart; a time that passed while the daemon was
//! stopped starts the job when the daemon starts again. `submit` rejects a
//! `scheduled_at` more than [`SCHEDULE_PAST_GRACE_SECS`] in the past or more
//! than [`SCHEDULE_MAX_AHEAD_SECS`] ahead (a timestamp in milliseconds is a
//! common mistake). `cancel` before the time means the job never starts.
//!
//! **Repeating a completed job**: `repeat` queues a new job with the options
//! of a completed one, which stays in the list; other states answer
//! `INVALID_STATE` (`resume` continues those). It downloads again even if the
//! URL is in the history. By default no existing file is touched: a file is
//! saved next to the first one as `name (1).ext`, and a torrent, Metalink,
//! video or model in a new folder, beside the first file or, for torrents and
//! Metalink, which report no path, in the download directory of the job. With
//! `replace: true` a file takes the place of the first one once it is complete
//! and its checksum is right, and the other kinds run again in the same
//! folder, like a new `submit` of the link: what is complete there may be
//! kept. Models in the Ollama or Hugging Face stores always run again in
//! place. A login written in the URL is only sure to be there until the daemon
//! restarts; one saved in the keychain stays. A daemon without `repeat` does
//! not list it in `methods` of `version`.
//!
//! ```json
//! {"jsonrpc":"2.0","id":1,"method":"repeat","params":{"id":7,"replace":false}}
//! ```
//!
//! **Bandwidth** (KGet 1.9): every job shares one global limit, set by the
//! time-of-day profiles in `config.bandwidth` or by metered mode (see
//! [`crate::bandwidth`]). `throttle.get` returns a
//! [`BandwidthStatus`](crate::jobs::BandwidthStatus):
//!
//! ```json
//! {"metered":{"on":false,"mode":"limit","limit":0},"limit":2097152,"paused":false,
//!  "profile":{"name":"work","start":"08:00","end":"18:00","limit":2097152},
//!  "next_change_at":1797372000}
//! ```
//!
//! `throttle.set` switches metered mode; it is saved and survives a restart.
//! A job paused by metered mode in `pause` mode has `metered_pause: true` in
//! its snapshot, and turning metered mode off resumes it.
//!
//! `kept_existing` in a finished job's snapshot (KGet 1.10) is true when the
//! file at `path` was there before the job, which did not download it. A
//! client that deletes files must do so only when it is false: null or
//! absent means that it may not. That is the case of a job of an older
//! version, where it is not known, and of a live stream that was paused or
//! cancelled (KGet 1.11.0): its snapshot has the `path` and the size of the
//! recording that was closed, and no `kept_existing`, because the job
//! records into another file when it is resumed and a recording cannot be
//! downloaded again. `path` is cleared when the job runs again.
//!
//! **When the queue finishes** (KGet 1.9): `when_done.set` chooses what the
//! daemon does once no job is left queued, scheduled, running or paused
//! after one finished: `shutdown` or `sleep` (after a countdown that
//! `when_done.cancel` stops), or `command` (a program and its arguments, no
//! shell). It fires once unless `always` is true, and survives a restart.
//! See [`crate::when_done`]. The MCP server and the browser extension do
//! not offer these methods.
//!
//! ```json
//! {"jsonrpc":"2.0","id":1,"method":"when_done.set","params":{"action":"command","command":["notify-send","KGet","done"]}}
//! ```
//!
//! Events are notifications on the subscribed connection; `params` is a
//! [`JobEvent`](crate::jobs::JobEvent):
//!
//! ```json
//! {"jsonrpc":"2.0","method":"job.event","params":{"type":"state","id":1,"state":"completed","error":null}}
//! {"jsonrpc":"2.0","method":"job.event","params":{"type":"download","id":1,"event":{"event":"progress","bytes":1024,…}}}
//! {"jsonrpc":"2.0","method":"job.event","params":{"type":"removed","id":1}}
//! ```

use crate::OverwritePolicy;
use crate::jobs::{DownloadState, JobError, JobId, JobInfo};
use crate::protocol::Protocol;
use crate::runner::DownloadJob;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};
use std::fmt;
use std::path::Path;

/// Version of the daemon protocol.
pub const PROTOCOL_VERSION: u32 = 1;

/// How far in the past `submit`'s `scheduled_at` may be (clock jitter
/// between a client computing "the next 03:00" and the daemon); such a job
/// starts at once.
pub const SCHEDULE_PAST_GRACE_SECS: u64 = 60;

/// How far ahead `submit`'s `scheduled_at` may be (366 days).
pub const SCHEDULE_MAX_AHEAD_SECS: u64 = 366 * 24 * 3600;

/// Method name of event notifications sent after `subscribe`.
pub const EVENT_METHOD: &str = "job.event";

/// Every method the daemon serves.
pub const METHODS: &[&str] = &[
    "version",
    "auth",
    "submit",
    "list",
    "get",
    "wait",
    "cancel",
    "pause",
    "resume",
    "remove",
    "repeat",
    "subscribe",
    "unsubscribe",
    "history.query",
    "config.get",
    "config.reload",
    "throttle.get",
    "throttle.set",
    "when_done.get",
    "when_done.set",
    "when_done.cancel",
    "shutdown",
];

/// JSON-RPC error codes. `-32700…-32600` are standard, `-320xx` are KGet's.
pub mod codes {
    /// The line is not valid JSON
    pub const PARSE_ERROR: i64 = -32700;
    /// Not a JSON-RPC 2.0 request
    pub const INVALID_REQUEST: i64 = -32600;
    /// Unknown method
    pub const METHOD_NOT_FOUND: i64 = -32601;
    /// Missing or malformed parameters
    pub const INVALID_PARAMS: i64 = -32602;
    /// Unexpected server error
    pub const INTERNAL_ERROR: i64 = -32603;
    /// No job with this id
    pub const JOB_NOT_FOUND: i64 = -32001;
    /// The operation is not allowed in the job's state
    pub const INVALID_STATE: i64 = -32002;
    /// The output path is outside the allowed directory or malformed
    pub const PATH_NOT_ALLOWED: i64 = -32003;
    /// Missing or wrong token (TCP transport)
    pub const UNAUTHORIZED: i64 = -32004;
    /// The request line exceeds the size limit
    pub const REQUEST_TOO_LARGE: i64 = -32005;
    /// The daemon is shutting down
    pub const SHUTTING_DOWN: i64 = -32006;
    /// Client and daemon speak incompatible protocol versions
    pub const VERSION_MISMATCH: i64 = -32007;
    /// Set by the client, never sent by the daemon: it did not answer in
    /// time (it is stopped, frozen or overloaded)
    pub const TIMEOUT: i64 = -32008;
    /// The link was saved without its secret (`JobInfo::link_secret_removed`,
    /// or `***` in the link of a `submit`): it cannot be downloaded
    pub const LINK_SECRET_REMOVED: i64 = -32009;
}

/// JSON-RPC error object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcError {
    /// Error code (see [`codes`])
    pub code: i64,
    /// Human-readable message (never contains secrets)
    pub message: String,
    /// Extra structured data
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl RpcError {
    /// Error with `code` and `message`.
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }

    /// [`codes::INVALID_PARAMS`]
    pub fn invalid_params(message: impl Into<String>) -> Self {
        Self::new(codes::INVALID_PARAMS, message)
    }

    /// [`codes::INTERNAL_ERROR`]
    pub fn internal(message: impl fmt::Display) -> Self {
        Self::new(codes::INTERNAL_ERROR, message.to_string())
    }

    /// [`codes::LINK_SECRET_REMOVED`], with the code of the `error` event in
    /// `data.code`
    pub fn link_secret_removed() -> Self {
        let e = crate::KgetError::LinkSecretRemoved;
        Self {
            data: Some(json!({ "code": e.code() })),
            ..Self::new(codes::LINK_SECRET_REMOVED, e.to_string())
        }
    }

    /// [`codes::METHOD_NOT_FOUND`]
    pub fn method_not_found(method: &str) -> Self {
        Self::new(
            codes::METHOD_NOT_FOUND,
            format!("Unknown method '{method}'"),
        )
    }
}

impl fmt::Display for RpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (code {})", self.message, self.code)
    }
}

impl std::error::Error for RpcError {}

impl From<JobError> for RpcError {
    fn from(e: JobError) -> Self {
        let code = match e {
            JobError::NotFound(_) => codes::JOB_NOT_FOUND,
            JobError::InvalidState { .. } => codes::INVALID_STATE,
        };
        Self::new(code, e.to_string())
    }
}

impl From<super::PathError> for RpcError {
    fn from(e: super::PathError) -> Self {
        Self::new(codes::PATH_NOT_ALLOWED, e.to_string())
    }
}

/// A daemon older than this client rejects a `submit` field it does not know
/// (`deny_unknown_fields`), e.g. `scheduled_at` sent to a KGet 1.8 daemon
/// still running after an upgrade. Turn that into advice, for any field;
/// other errors pass through unchanged.
pub fn explain_old_daemon(e: RpcError) -> RpcError {
    const RESTART: &str = "Restart it (`kget daemon stop`, then `kget daemon`) and try again.";
    if e.code != codes::INVALID_PARAMS {
        return e;
    }
    let field = e
        .message
        .split_once("unknown field `")
        .and_then(|(_, rest)| rest.split_once('`'))
        .map(|(field, _)| field.to_string());
    match field.as_deref() {
        Some("scheduled_at") => RpcError::new(
            codes::INVALID_PARAMS,
            format!(
                "The running KGet daemon is older than this kget and cannot schedule downloads. {RESTART}"
            ),
        ),
        Some(field) => RpcError::new(
            codes::INVALID_PARAMS,
            format!(
                "The running KGet daemon is older than this kget and does not know `{field}`. {RESTART}"
            ),
        ),
        None => e,
    }
}

/// Successful response.
pub fn success(id: &Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

/// Error response.
pub fn failure(id: &Value, error: &RpcError) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": error})
}

/// Notification (no id, no response).
pub fn notification(method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "method": method, "params": params})
}

/// Request with a numeric id.
pub fn request(id: u64, method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

/// Deserialize `params` (`null` = defaults) into `T`.
pub fn parse_params<T: for<'de> Deserialize<'de> + Default>(params: Value) -> Result<T, RpcError> {
    if params.is_null() {
        return Ok(T::default());
    }
    serde_json::from_value(params).map_err(|e| RpcError::invalid_params(e.to_string()))
}

// ============================================================================
// Parameters
// ============================================================================

/// Parameters of `submit`.
///
/// Only `url` is required. `dir` is relative to the daemon's download
/// directory (or absolute inside it); `filename` is a single file name.
///
/// ```json
/// {"url":"https://example.com/a.iso","dir":"isos","filename":"a.iso",
///  "checksum":"sha256:9f86d0…","headers":{"Referer":"https://example.com/"},
///  "scheduled_at":1797735600}
/// ```
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SubmitParams {
    /// URL, magnet link, or absolute path of a local `.torrent` / `.meta4`
    pub url: String,
    /// Output directory (default: the download directory)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    /// Output file name (default: from the URL)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
    /// Force a protocol (`http`, `ftp`, `sftp`, `webdav`, `torrent`, `metalink`, `video`)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub protocol: Option<Protocol>,
    /// Parallel, resumable HTTP download (turbo mode)
    #[serde(alias = "turbo")]
    pub advanced: bool,
    /// Expected SHA-256 (hex)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    /// Expected checksum as `<algorithm>:<hex>` (sha256, sha512, sha1, md5, blake3)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checksum: Option<String>,
    /// URL of a checksum file (`SHA256SUMS`, `file.iso.sha256`…)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checksum_url: Option<String>,
    /// Extra HTTP headers: `{"Name": "value"}` or `[["Name", "value"], …]`
    #[serde(
        deserialize_with = "header_list",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub headers: Vec<(String, String)>,
    /// yt-dlp quality (`best`, `1080p`, `720p`, `480p`, `360p`, `audio`)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quality: Option<String>,
    /// Continue an existing partial file
    pub resume: bool,
    /// When the file exists: `rename` (default: `file (1).zip`), `overwrite` or `skip`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overwrite: Option<OverwritePolicy>,
    /// Maximum attempts per request
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retries: Option<u32>,
    /// Connect / read timeout in seconds
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u64>,
    /// Extract the archive after downloading
    pub extract: bool,
    /// `hf://`: only files matching one of these globs
    #[serde(
        deserialize_with = "string_or_list",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub include: Vec<String>,
    /// `hf://`: skip files matching any of these globs
    #[serde(
        deserialize_with = "string_or_list",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub exclude: Vec<String>,
    /// `hf://`: branch, tag or commit
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// `hf://`: write into the Hugging Face hub cache (outside the download
    /// directory, so only allowed with `allow_outside_download_dir`)
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hf_cache: bool,
    /// Tags recorded in the history (merged with the matching smart rule's)
    #[serde(
        deserialize_with = "string_or_list",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub tags: Vec<String>,
    /// Apply the smart rules: `true` / `false`, absent = `rules_enabled` in
    /// the daemon's configuration. Rule folders are created inside `dir`
    /// (default: the download directory). Ignored when `filename` is given,
    /// and when `dir` is given without `organize: true`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub organize: Option<bool>,
    /// The URL was already downloaded and the file is still there: `skip`,
    /// `download` (default) or `link`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duplicates: Option<crate::dedupe::DuplicatePolicy>,
    /// Replace the file by a hard link when the history already has a file
    /// with the same SHA-256
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub dedupe: bool,
    /// Torrent: files to download by number, as `kget --list-files` shows
    /// them (`"1,3-5"`, 1-based)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub select: Option<String>,
    /// Torrent: files to download by path pattern (`"*.mkv"`)
    #[serde(
        deserialize_with = "string_or_list",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub select_glob: Vec<String>,
    /// Torrent: keep seeding until this share ratio
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seed_ratio: Option<f64>,
    /// Torrent: keep seeding for this many seconds
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seed_time_secs: Option<u64>,
    /// Torrent: seconds without a byte after which this job gives up with
    /// the error `torrent_stalled` (0 = it waits forever). Absent: the
    /// `KGET_TORRENT_STALL_TIMEOUT` of the daemon, else
    /// `torrent.stall_timeout_secs` of its configuration, else 10 minutes
    /// for a torrent that has nothing and 60 for one that has some data
    #[serde(skip_serializing_if = "Option::is_none")]
    pub torrent_stall_timeout_secs: Option<u64>,
    /// Do not start before this time (Unix seconds); see the
    /// [module documentation](self) for the limits
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scheduled_at: Option<u64>,
    /// `false` = do not send an origin `Referer` (`--no-auto-referer`);
    /// absent = `optimization.auto_referer` in the daemon's configuration
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_referer: Option<bool>,
}

impl SubmitParams {
    /// Parameters for `url` with default options.
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            ..Self::default()
        }
    }

    /// Parameters for a job built by the command line. A relative output is
    /// taken relative to `cwd` (the client's directory, not the daemon's);
    /// an output that is an existing directory or ends with a separator is
    /// the directory, anything else the file.
    pub fn from_job(job: &DownloadJob, cwd: &Path) -> Self {
        let (dir, filename) = match job.output.as_deref().filter(|o| !o.is_empty()) {
            None => (None, None),
            Some(out) => {
                let expanded = crate::utils::expand_tilde(out);
                let is_dir_hint = expanded.ends_with('/') || expanded.ends_with('\\');
                let path = cwd.join(&expanded);
                let single_file = !matches!(
                    job.protocol(),
                    Protocol::Torrent
                        | Protocol::Metalink
                        | Protocol::HuggingFace
                        | Protocol::Ollama
                );
                if is_dir_hint || path.is_dir() || !single_file {
                    (Some(path.to_string_lossy().into_owned()), None)
                } else {
                    (
                        path.parent().map(|p| p.to_string_lossy().into_owned()),
                        path.file_name().map(|n| n.to_string_lossy().into_owned()),
                    )
                }
            }
        };
        Self {
            url: job.url.clone(),
            dir,
            filename,
            protocol: job.protocol,
            advanced: job.advanced,
            sha256: job.sha256.clone(),
            checksum: job
                .checksum
                .as_ref()
                .map(|(alg, hex)| format!("{}:{hex}", alg.name())),
            checksum_url: job.checksum_url.clone(),
            headers: job.headers.clone(),
            quality: Some(job.quality.as_str().to_string()),
            resume: job.resume,
            overwrite: Some(job.overwrite),
            retries: Some(job.retries),
            timeout: Some(job.timeout),
            extract: job.extract,
            include: job.include.clone(),
            exclude: job.exclude.clone(),
            revision: job.revision.clone(),
            hf_cache: job.hf_cache,
            tags: job.tags.clone(),
            organize: job.organize,
            duplicates: job.duplicates,
            dedupe: job.dedupe,
            select: (!job.torrent.select.indices.is_empty()).then(|| {
                job.torrent
                    .select
                    .indices
                    .iter()
                    .map(|i| (i + 1).to_string())
                    .collect::<Vec<_>>()
                    .join(",")
            }),
            select_glob: job.torrent.select.globs.clone(),
            seed_ratio: job.torrent.seed_ratio,
            seed_time_secs: job.torrent.seed_time_secs,
            torrent_stall_timeout_secs: job.torrent_stall_timeout_secs,
            scheduled_at: None,
            auto_referer: job.auto_referer,
        }
    }
}

fn header_list<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<(String, String)>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Headers {
        Map(std::collections::BTreeMap<String, String>),
        List(Vec<(String, String)>),
    }
    Ok(match Option::<Headers>::deserialize(d)? {
        None => Vec::new(),
        Some(Headers::Map(m)) => m.into_iter().collect(),
        Some(Headers::List(l)) => l,
    })
}

/// Parameters of `throttle.set`.
///
/// ```json
/// {"on": true, "mode": "limit", "limit": 524288}
/// ```
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThrottleParams {
    /// Turn metered mode on or off
    pub on: bool,
    /// `limit` or `pause` (default: `bandwidth.metered.mode` in the config)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<crate::bandwidth::MeteredMode>,
    /// Bytes per second in `limit` mode (default: `bandwidth.metered.limit`,
    /// else 256 KiB/s)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u64>,
}

/// `{id}` (`get`, `cancel`, `pause`, `resume`, `remove`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct IdParams {
    /// Job id
    pub id: JobId,
}

/// Parameters of `repeat`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RepeatParams {
    /// Id of a completed job
    pub id: JobId,
    /// Replace the file it saved, instead of saving `name (1).ext`
    #[serde(default)]
    pub replace: bool,
}

/// Parameters of `wait`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WaitParams {
    /// Job id
    pub id: JobId,
    /// Give up after this many seconds (default 60, at most 3600)
    pub timeout_secs: Option<u64>,
}

/// Parameters of `list`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ListParams {
    /// Only jobs in these states (empty = all)
    pub states: Vec<DownloadState>,
    /// Newest `limit` jobs only
    pub limit: Option<usize>,
}

/// Parameters of `subscribe`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SubscribeParams {
    /// Only events of these jobs (empty = all)
    pub ids: Vec<JobId>,
    /// Include `progress` / `file_progress` download events (default `true`)
    pub progress: bool,
}

impl Default for SubscribeParams {
    fn default() -> Self {
        Self {
            ids: Vec::new(),
            progress: true,
        }
    }
}

/// Parameters of `auth`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AuthParams {
    /// Contents of the token in `daemon.tcp`
    pub token: String,
}

/// Parameters of `history.query`; same filters as `kget --history`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HistoryParams {
    /// Text in the URL or file name
    pub search: Option<String>,
    /// Statuses (`completed`, `failed`, `cancelled`, `handed_off`)
    #[serde(deserialize_with = "string_or_list")]
    pub status: Vec<String>,
    /// Domain (also matches subdomains)
    pub domain: Option<String>,
    /// Tags (every one must be present)
    #[serde(deserialize_with = "string_or_list")]
    pub tags: Vec<String>,
    /// File type (`video`, `archive`, …) or extensions (`iso,zip`)
    pub file_type: Option<String>,
    /// Protocol (`http`, `ftp`, …)
    pub protocol: Option<String>,
    /// Lower date bound (`YYYY-MM-DD`, `today`, `7d`, …; UTC)
    pub since: Option<String>,
    /// Upper date bound
    pub until: Option<String>,
    /// `newest` (default), `oldest`, `largest`, `smallest`, `name`, `fastest`
    pub sort: Option<String>,
    /// Maximum entries (default 50, at most 500)
    pub limit: Option<usize>,
    /// Entries to skip
    pub offset: usize,
}

impl HistoryParams {
    /// The equivalent `kget --history` filter.
    pub fn filter(&self) -> crate::cli::HistoryFilter {
        crate::cli::HistoryFilter {
            status: self.status.clone(),
            domain: self.domain.clone(),
            file_type: self.file_type.clone(),
            protocol: self.protocol.clone(),
            since: self.since.clone(),
            until: self.until.clone(),
            search: self.search.clone(),
            tags: self.tags.clone(),
            sort: self.sort.clone().unwrap_or_default(),
            limit: self.limit.unwrap_or(50).clamp(1, 500),
            offset: self.offset,
        }
    }
}

fn string_or_list<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany {
        One(String),
        Many(Vec<String>),
    }
    Ok(match Option::<OneOrMany>::deserialize(d)? {
        None => Vec::new(),
        Some(OneOrMany::One(s)) => vec![s],
        Some(OneOrMany::Many(v)) => v,
    })
}

// ============================================================================
// Redaction
// ============================================================================

/// A job snapshot safe to hand to clients: credentials removed from URLs,
/// secrets in their query hidden (see [`crate::privacy`]) and
/// header values replaced by `"<redacted>"`.
pub fn redact_info(info: &JobInfo) -> Value {
    let mut info = info.clone();
    info.job.url = crate::queue::redact_url(&info.job.url);
    // A job saved by KGet 1.9.2 or older may have them in its error.
    info.error = info.error.as_deref().map(crate::queue::redact_urls_in_text);
    info.job.checksum_url = info
        .job
        .checksum_url
        .as_deref()
        .map(crate::queue::redact_url);
    for (_, value) in info.job.headers.iter_mut() {
        *value = "<redacted>".into();
    }
    serde_json::to_value(&info).unwrap_or(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn submit_params_accept_header_map_and_list() {
        let a: SubmitParams =
            serde_json::from_value(json!({"url": "u", "headers": {"A": "1"}})).unwrap();
        let b: SubmitParams =
            serde_json::from_value(json!({"url": "u", "headers": [["A", "1"]]})).unwrap();
        assert_eq!(a.headers, b.headers);
        assert!(serde_json::from_value::<SubmitParams>(json!({"url": "u", "bogus": 1})).is_err());
        let t: SubmitParams = serde_json::from_value(json!({"url": "u", "turbo": true})).unwrap();
        assert!(t.advanced);
        let s: SubmitParams =
            serde_json::from_value(json!({"url": "u", "scheduled_at": 1797735600u64})).unwrap();
        assert_eq!(s.scheduled_at, Some(1797735600));
        // Absent stays absent on the wire (older daemons reject unknown fields).
        let wire = serde_json::to_value(SubmitParams::new("u")).unwrap();
        assert!(wire.get("scheduled_at").is_none());
    }

    #[test]
    fn old_daemons_rejecting_scheduled_at_get_advice() {
        // What a KGet 1.8 daemon answers (serde's deny_unknown_fields).
        let old = RpcError::invalid_params(
            "unknown field `scheduled_at`, expected one of `url`, `dir`, `filename`",
        );
        let e = explain_old_daemon(old);
        assert_eq!(e.code, codes::INVALID_PARAMS);
        assert!(e.message.contains("kget daemon stop"), "{}", e.message);
        let other = RpcError::invalid_params("url is required");
        assert_eq!(explain_old_daemon(other.clone()), other);
    }

    /// The same advice for any field a newer kget sends: the raw
    /// "unknown field" of serde says nothing about what to do.
    #[test]
    fn old_daemons_rejecting_any_new_field_get_advice() {
        let old = RpcError::invalid_params(
            "unknown field `torrent_stall_timeout_secs`, expected one of `url`, `dir`",
        );
        let e = explain_old_daemon(old);
        assert_eq!(e.code, codes::INVALID_PARAMS);
        assert!(e.message.contains("kget daemon stop"), "{}", e.message);
        assert!(
            e.message.contains("`torrent_stall_timeout_secs`"),
            "{}",
            e.message
        );
        // Not an error about parameters: left as it is.
        let other = RpcError::new(codes::INTERNAL_ERROR, "unknown field `x`");
        assert_eq!(explain_old_daemon(other.clone()), other);
    }

    #[test]
    fn from_job_splits_output() {
        let cwd = tempfile::tempdir().unwrap();
        let mut job = DownloadJob::new("https://example.com/a.iso");
        job.output = Some("sub/b.iso".into());
        let p = SubmitParams::from_job(&job, cwd.path());
        assert_eq!(p.filename.as_deref(), Some("b.iso"));
        assert_eq!(
            p.dir.as_deref(),
            Some(cwd.path().join("sub").to_str().unwrap())
        );
        job.output = Some("out/".into());
        let p = SubmitParams::from_job(&job, cwd.path());
        assert_eq!(p.filename, None);
    }

    #[test]
    fn redaction_hides_secrets() {
        let mut job = DownloadJob::new("sftp://me:pa55w0rd@host/f?token=pa55w0rd");
        job.headers = vec![("Authorization".into(), "Bearer t0ken".into())];
        let info = JobInfo {
            id: 1,
            protocol: job.protocol(),
            job,
            state: DownloadState::Queued,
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
        };
        let text = redact_info(&info).to_string();
        assert!(!text.contains("pa55w0rd"), "{text}");
        assert!(!text.contains("t0ken"), "{text}");
        assert!(text.contains("Authorization"));
    }
}
