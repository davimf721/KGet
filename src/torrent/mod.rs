//! BitTorrent download support.
//!
//! This module provides torrent downloading capabilities through multiple backends:
//!
//! - **Native** (`torrent-native` feature): Built-in BitTorrent client using librqbit
//! - **Transmission** (`torrent-transmission` feature): Transmission daemon RPC
//! - **External**: Opens magnet links in the system's default torrent client
//!
//! # Native Torrent Client
//!
//! The native client provides full BitTorrent protocol support:
//! - Magnet link parsing and metadata download
//! - DHT (Distributed Hash Table) for peer discovery
//! - Parallel piece downloading
//! - Progress callbacks for UI integration
//!
//! # Example
//!
//! ```rust,no_run
//! use kget::torrent::{download_magnet, TorrentCallbacks};
//! use kget::{ProxyConfig, Optimizer};
//! use std::sync::Arc;
//!
//! let callbacks = TorrentCallbacks {
//!     status: Some(Arc::new(|msg| println!("{}", msg))),
//!     progress: Some(Arc::new(|p| println!("{:.1}%", p * 100.0))),
//! };
//!
//! download_magnet(
//!     "magnet:?xt=urn:btih:...",
//!     "./downloads",
//!     false,
//!     ProxyConfig::default(),
//!     Optimizer::new(),
//!     callbacks,
//! ).expect("Torrent download failed");
//! ```
//!
//! # Backend Selection
//!
//! The backend is selected via the `KGET_TORRENT_BACKEND` environment variable:
//! - `native`: Use built-in client (requires `torrent-native` feature)
//! - `transmission`: Use Transmission RPC (requires `torrent-transmission` feature)
//! - Any other value: Open in system's default torrent client
//!
//! If not set, defaults to `native` when available, otherwise `external`.

use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use crate::config::{ProxyConfig, TorrentConfig};
use crate::optimization::Optimizer;

mod external;
pub mod selection;
mod settings;
#[cfg(feature = "torrent-native")]
mod stall;

pub use selection::{
    FileSelection, SeedLimits, SeedStop, TorrentJobOptions, glob_match, parse_select,
};

#[cfg(feature = "torrent-transmission")]
mod transmission;

#[cfg(feature = "torrent-native")]
mod native;

/// Type alias for status message callbacks.
pub type StatusCb = Arc<dyn Fn(String) + Send + Sync>;

/// Type alias for progress callbacks (0.0 to 1.0).
pub type ProgressCb = Arc<dyn Fn(f32) + Send + Sync>;

/// Callbacks for torrent download progress and status updates.
///
/// Both callbacks are optional. If not provided, no updates are sent.
///
/// # Example
///
/// ```rust
/// use kget::torrent::TorrentCallbacks;
/// use std::sync::Arc;
///
/// // With callbacks
/// let callbacks = TorrentCallbacks {
///     status: Some(Arc::new(|msg| println!("Status: {}", msg))),
///     progress: Some(Arc::new(|p| println!("Progress: {:.1}%", p * 100.0))),
/// };
///
/// // Without callbacks
/// let silent = TorrentCallbacks::default();
/// ```
#[derive(Default, Clone)]
pub struct TorrentCallbacks {
    /// Callback for human-readable status messages
    pub status: Option<StatusCb>,
    /// Callback for progress updates (0.0 to 1.0)
    pub progress: Option<ProgressCb>,
}

/// Callback receiving the torrent's file list `(relative name, size)`.
pub type FilesCb = Arc<dyn Fn(Vec<(String, u64)>) + Send + Sync>;

/// Callback receiving the bytes downloaded per file (same order as the file list).
pub type FileProgressCb = Arc<dyn Fn(Vec<u64>) + Send + Sync>;

/// Callback receiving swarm statistics (peers, speeds, ratio) about once per
/// second while downloading and seeding.
pub type StatsCb = Arc<dyn Fn(crate::events::TorrentStats) + Send + Sync>;

/// Extra settings for [`download_torrent`].
#[derive(Clone, Default)]
pub struct TorrentOptions {
    /// Port, DHT and peer settings (native backend)
    pub config: TorrentConfig,
    /// Set to `true` to stop the download
    pub cancel: Option<Arc<AtomicBool>>,
    /// Called once the file list is known (native backend)
    pub on_files: Option<FilesCb>,
    /// Called about once per second with per-file progress (native backend)
    pub on_file_progress: Option<FileProgressCb>,
    /// Called about once per second with swarm statistics (native and
    /// Transmission backends)
    pub on_stats: Option<StatsCb>,
    /// Files to download (empty = all)
    pub selection: FileSelection,
    /// Seed after downloading until one of these limits is reached (native
    /// backend; Transmission applies the ratio on the daemon)
    pub seed: SeedLimits,
}

/// A torrent got no data for too long and gave up (error code
/// `torrent_stalled`). What it downloaded is kept, and running it again
/// continues from there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stalled {
    /// Seconds without a byte
    pub secs: u64,
    /// The torrent has some of its data
    pub has_data: bool,
}

impl std::fmt::Display for Stalled {
    /// Shown as it is by the apps, which have no command line: it names no
    /// option. See [`Stalled::HINT`].
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let time = match self.secs {
            0..60 => format!("{} s", self.secs),
            secs => format!("{} min", secs / 60),
        };
        let what = if self.has_data {
            "What was downloaded is kept"
        } else {
            "Nothing was downloaded"
        };
        write!(
            f,
            "No data from any peer for {time}: nobody who has this torrent can be reached now. \
             {what}; try again to continue."
        )
    }
}

impl Stalled {
    /// What the command line adds to the error.
    pub const HINT: &'static str =
        "To wait longer: --torrent-stall-timeout <duration> (30m, 2h; 0 waits forever).";
}

impl std::error::Error for Stalled {}

/// Environment variable with the time without a byte after which a torrent
/// gives up, written as for `--torrent-stall-timeout` (`30m`, `2h`, `90s`; a
/// bare number is minutes; 0 = it waits forever). The option wins, and this
/// wins over `torrent.stall_timeout_secs` of the configuration.
pub const STALL_TIMEOUT_ENV: &str = "KGET_TORRENT_STALL_TIMEOUT";

thread_local! {
    /// See [`with_stall_timeout`].
    static STALL_TIMEOUT: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// Run `download` (a call of [`download_torrent`], in this thread) with
/// `secs` without a byte as the time after which the torrent gives up;
/// `None` leaves the defaults, 0 waits forever.
pub(crate) fn with_stall_timeout<T>(secs: Option<u64>, download: impl FnOnce() -> T) -> T {
    let before = STALL_TIMEOUT.replace(secs);
    let done = download();
    STALL_TIMEOUT.set(before);
    done
}

/// What [`with_stall_timeout`] set for this thread, else the environment's,
/// else the configuration's.
#[cfg_attr(not(feature = "torrent-native"), allow(dead_code))]
pub(crate) fn stall_timeout(config: &TorrentConfig) -> Option<u64> {
    let env = std::env::var(STALL_TIMEOUT_ENV).ok();
    stall_timeout_from(STALL_TIMEOUT.get(), env.as_deref(), config)
}

/// The time of the job, else the one of the environment, else the one of
/// the configuration. A variable that cannot be read counts as not set.
fn stall_timeout_from(job: Option<u64>, env: Option<&str>, config: &TorrentConfig) -> Option<u64> {
    job.or_else(|| env.and_then(stall_timeout_of))
        .or(config.stall_timeout_secs)
}

/// The seconds that `value` of [`STALL_TIMEOUT_ENV`] names. One that cannot
/// be read is told once and changes nothing.
fn stall_timeout_of(value: &str) -> Option<u64> {
    match selection::parse_duration_secs(value) {
        Ok(secs) => Some(secs),
        Err(e) => {
            static TOLD: std::sync::Once = std::sync::Once::new();
            TOLD.call_once(|| eprintln!("Warning: {STALL_TIMEOUT_ENV} is ignored: {e}"));
            None
        }
    }
}

/// Fetch the metadata of a magnet link or `.torrent` and return its files
/// `(path inside the torrent, size)` in torrent order, without downloading
/// (`kget --list-files`).
///
/// Requires the native client (`torrent-native` feature).
#[cfg_attr(not(feature = "torrent-native"), allow(unused_variables))]
pub fn list_files(
    source: &str,
    config: &TorrentConfig,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<Vec<(String, u64)>, Box<dyn Error + Send + Sync>> {
    let source = source.trim();
    if !is_supported_torrent_source(source) {
        return Err("Invalid or unsupported BitTorrent magnet link or .torrent file".into());
    }
    #[cfg(feature = "torrent-native")]
    {
        native::list_files_native(source, config, cancel)
    }
    #[cfg(not(feature = "torrent-native"))]
    {
        Err("Listing torrent files needs the native torrent client (rebuild with --features torrent-native)".into())
    }
}

/// How a torrent request ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TorrentOutcome {
    /// KGet downloaded the data itself.
    Downloaded,
    /// The link/file was opened in an external torrent client; nothing was
    /// downloaded by KGet.
    HandedOff,
}

fn emit_status(cb: &TorrentCallbacks, msg: impl Into<String>) {
    if let Some(f) = &cb.status {
        f(msg.into());
    }
}

fn emit_progress(cb: &TorrentCallbacks, p: f32) {
    if let Some(f) = &cb.progress {
        f(p.clamp(0.0, 1.0));
    }
}

fn selected_backend() -> String {
    std::env::var("KGET_TORRENT_BACKEND")
        .unwrap_or_else(|_| {
            // Default to native if available, otherwise external
            #[cfg(feature = "torrent-native")]
            {
                "native".to_string()
            }
            #[cfg(not(feature = "torrent-native"))]
            {
                "external".to_string()
            }
        })
        .to_lowercase()
}

/// Return true when a magnet link looks like a supported BitTorrent magnet.
pub fn is_supported_magnet_link(magnet: &str) -> bool {
    let lower = magnet.to_ascii_lowercase();
    lower.starts_with("magnet:?")
        && (lower.contains("xt=urn:btih:") || lower.contains("xt=urn:btmh:"))
}

/// Return true for a `.torrent` file path or an `http(s)://…/.torrent` URL.
pub fn is_torrent_file(source: &str) -> bool {
    let lower = source.trim().to_ascii_lowercase();
    let path = lower.split(['?', '#']).next().unwrap_or(&lower);
    path.ends_with(".torrent")
}

/// Return true when `source` is a magnet link or a `.torrent` file/URL.
pub fn is_supported_torrent_source(source: &str) -> bool {
    is_supported_magnet_link(source) || is_torrent_file(source)
}

/// Download a torrent from a magnet link.
///
/// This function automatically selects the best available backend:
/// 1. Native client (if `torrent-native` feature is enabled)
/// 2. Transmission RPC (if `torrent-transmission` feature is enabled)
/// 3. External client (opens in system default torrent app)
///
/// Override the backend with `KGET_TORRENT_BACKEND` environment variable.
///
/// # Arguments
///
/// * `magnet` - Magnet link starting with `magnet:?`
/// * `output_dir` - Directory to save downloaded files
/// * `quiet` - Suppress console output
/// * `proxy` - Proxy configuration (native backend only)
/// * `optimizer` - Optimizer for peer limits
/// * `cb` - Callbacks for progress and status updates
///
/// # Example
///
/// ```rust,no_run
/// use kget::torrent::{download_magnet, TorrentCallbacks};
/// use kget::{ProxyConfig, Optimizer};
/// use std::sync::Arc;
///
/// // Simple download
/// download_magnet(
///     "magnet:?xt=urn:btih:HASH&dn=filename",
///     "/home/user/Downloads",
///     false,
///     ProxyConfig::default(),
///     Optimizer::new(),
///     TorrentCallbacks::default(),
/// ).unwrap();
///
/// // With progress tracking
/// let callbacks = TorrentCallbacks {
///     status: Some(Arc::new(|msg| println!("{}", msg))),
///     progress: Some(Arc::new(|p| {
///         update_progress_bar(p);
///     })),
/// };
///
/// download_magnet(
///     "magnet:?xt=urn:btih:HASH",
///     "./downloads",
///     true, // quiet mode
///     ProxyConfig::default(),
///     Optimizer::new(),
///     callbacks,
/// ).unwrap();
///
/// fn update_progress_bar(p: f32) {
///     // Update UI
/// }
/// ```
///
/// # Errors
///
/// Returns an error if:
/// - Magnet link is invalid
/// - Network connection fails
/// - Output directory cannot be accessed
/// - Download is interrupted
pub fn download_magnet(
    magnet: &str,
    output_dir: &str,
    quiet: bool,
    proxy: ProxyConfig,
    optimizer: Optimizer,
    cb: TorrentCallbacks,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    download_torrent(
        magnet,
        output_dir,
        quiet,
        proxy,
        optimizer,
        cb,
        TorrentOptions::default(),
    )
    .map(|_| ())
}

/// Download a magnet link or `.torrent` file/URL, honouring [`TorrentOptions`].
///
/// Unlike [`download_magnet`], the result tells whether KGet downloaded the
/// data ([`TorrentOutcome::Downloaded`]) or only opened it in an external
/// client ([`TorrentOutcome::HandedOff`]).
#[cfg_attr(not(feature = "torrent-native"), allow(unused_variables))]
pub fn download_torrent(
    source: &str,
    output_dir: &str,
    quiet: bool,
    proxy: ProxyConfig,
    optimizer: Optimizer,
    cb: TorrentCallbacks,
    opts: TorrentOptions,
) -> Result<TorrentOutcome, Box<dyn Error + Send + Sync>> {
    let magnet = source.trim();
    if !is_supported_torrent_source(magnet) {
        return Err("Invalid or unsupported BitTorrent magnet link or .torrent file".into());
    }

    emit_progress(&cb, 0.0);

    match selected_backend().as_str() {
        "native" => {
            #[cfg(feature = "torrent-native")]
            {
                return native::download_magnet_native(
                    magnet, output_dir, quiet, proxy, optimizer, cb, opts,
                )
                .map(|_| TorrentOutcome::Downloaded);
            }

            #[cfg(not(feature = "torrent-native"))]
            {
                emit_status(
                    &cb,
                    "Native torrent backend not available (compile with --features torrent-native). Falling back to external client.",
                );
            }
        }
        "transmission" => {
            #[cfg(feature = "torrent-transmission")]
            {
                return transmission::download_via_transmission(
                    magnet, output_dir, quiet, proxy, optimizer, cb, opts,
                );
            }

            #[cfg(not(feature = "torrent-transmission"))]
            {
                emit_status(
                    &cb,
                    "Torrent backend 'transmission' not available (compile with --features torrent-transmission). Falling back to external client.",
                );
            }
        }
        _ => {}
    }

    emit_status(
        &cb,
        format!(
            "Opening in your default torrent client (KGet does not download it; the output folder is managed by that client): {}",
            magnet
        ),
    );

    external::open_magnet_in_default_client(magnet)?;
    Ok(TorrentOutcome::HandedOff)
}

#[cfg(test)]
mod stall_timeout_tests {
    /// The variable is written as the option is; what cannot be read
    /// changes nothing.
    #[test]
    fn the_variable_takes_what_the_option_takes() {
        let of = super::stall_timeout_of;
        assert_eq!(of("30m"), Some(1800));
        assert_eq!(of("5s"), Some(5));
        assert_eq!(of("2"), Some(120));
        assert_eq!(of("0"), Some(0));
        assert_eq!(of("soon"), None);
        assert_eq!(of(""), None);
    }

    /// The job's own time, then the variable, then the configuration; 0
    /// (wait forever) is a choice like any other, not "nothing chosen".
    #[test]
    fn the_job_comes_before_the_variable_and_the_variable_before_the_configuration() {
        let from = super::stall_timeout_from;
        let mut config = crate::config::TorrentConfig::default();
        assert_eq!(from(None, None, &config), None);
        config.stall_timeout_secs = Some(300);
        assert_eq!(from(None, None, &config), Some(300));
        assert_eq!(from(None, Some("2h"), &config), Some(7200));
        assert_eq!(from(Some(0), Some("2h"), &config), Some(0));
        assert_eq!(from(None, Some("0"), &config), Some(0));
        // A variable that cannot be read is as one that is not set.
        assert_eq!(from(None, Some("soon"), &config), Some(300));
        config.stall_timeout_secs = Some(0);
        assert_eq!(from(None, None, &config), Some(0));
    }

    #[test]
    fn the_message_counts_seconds_under_a_minute_and_names_no_option() {
        let text = |secs, has_data| super::Stalled { secs, has_data }.to_string();
        assert!(text(8, false).starts_with("No data from any peer for 8 s: "));
        assert!(text(600, false).starts_with("No data from any peer for 10 min: "));
        assert!(text(600, false).contains("Nothing was downloaded"));
        assert!(text(3600, true).contains("What was downloaded is kept"));
        assert!(!text(3600, true).contains("--"));
        assert!(super::Stalled::HINT.contains("--torrent-stall-timeout"));
    }
}
