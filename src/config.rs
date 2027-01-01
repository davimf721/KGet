//! Configuration management for KGet.
//!
//! This module provides configuration structures for all KGet features:
//! proxy settings, optimization parameters, torrent options, and protocol-specific configs.
//!
//! Configuration is stored in JSON format at:
//! - macOS: `~/Library/Application Support/kget/config.json`
//! - Linux: `~/.config/kget/config.json`
//! - Windows: `%APPDATA%\kget\config.json`
//!
//! Set the `KGET_CONFIG_DIR` environment variable to use a different directory
//! (useful for tests, portable installs and sandboxed frontends).
//!
//! Missing fields in an existing `config.json` fall back to their defaults, and a
//! corrupt file is backed up to `config.json.bak` instead of preventing startup.
//!
//! # Example
//!
//! ```rust,no_run
//! use kget::Config;
//!
//! // Load existing config or create default
//! let config = Config::load().unwrap_or_default();
//!
//! // Modify and save
//! let mut config = config;
//! config.optimization.max_connections = 8;
//! config.save().unwrap();
//! ```

use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::PathBuf;

/// Proxy configuration for routing downloads through a proxy server.
///
/// Supports HTTP, HTTPS, and SOCKS5 proxies with optional authentication.
///
/// # Example
///
/// ```rust
/// use kget::{ProxyConfig, ProxyType};
///
/// let proxy = ProxyConfig {
///     enabled: true,
///     url: Some("http://proxy.example.com:8080".to_string()),
///     username: Some("user".to_string()),
///     password: Some("pass".to_string()),
///     proxy_type: ProxyType::Http,
/// };
/// ```
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ProxyConfig {
    /// Whether to use the proxy for downloads
    pub enabled: bool,
    /// Proxy server URL (e.g., "http://proxy:8080" or "socks5://127.0.0.1:1080")
    pub url: Option<String>,
    /// Username for proxy authentication (optional)
    pub username: Option<String>,
    /// Password for proxy authentication (optional). Never written to
    /// `config.json`: `kget --save-config` keeps it in the system keychain
    /// (see [`crate::credentials`]).
    #[serde(skip_serializing)]
    pub password: Option<String>,
    /// Type of proxy protocol to use
    pub proxy_type: ProxyType,
}

/// Supported proxy protocol types.
///
/// The type describes how KGet talks **to the proxy**; every type is used for
/// both `http://` and `https://` downloads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProxyType {
    /// Proxy that speaks plain HTTP (`http://proxy:3128`)
    Http,
    /// Proxy reached over TLS (`https://proxy:443`)
    Https,
    /// SOCKS5 proxy (`socks5://host:1080`); DNS is resolved by the proxy
    Socks5,
}

impl ProxyType {
    /// Parse a proxy type name (`http`, `https`, `socks5`, `socks5h`, `socks`).
    /// Unknown values map to [`ProxyType::Http`].
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "https" => ProxyType::Https,
            "socks5" | "socks5h" | "socks" => ProxyType::Socks5,
            _ => ProxyType::Http,
        }
    }

    /// Infer the proxy type from the scheme of a proxy URL.
    pub fn from_url(url: &str) -> Self {
        let lower = url.trim().to_ascii_lowercase();
        if lower.starts_with("socks") {
            ProxyType::Socks5
        } else if lower.starts_with("https://") {
            ProxyType::Https
        } else {
            ProxyType::Http
        }
    }
}

impl std::fmt::Debug for ProxyConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProxyConfig")
            .field("enabled", &self.enabled)
            .field("url", &self.url)
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "<redacted>"))
            .field("proxy_type", &self.proxy_type)
            .finish()
    }
}

impl Default for ProxyConfig {
    /// Create a disabled proxy configuration.
    fn default() -> Self {
        Self {
            enabled: false,
            url: None,
            username: None,
            password: None,
            proxy_type: ProxyType::Http,
        }
    }
}

/// Configuration for download optimization features.
///
/// Controls speed limiting and parallel connections.
///
/// `compression`, `compression_level`, `cache_enabled` and `cache_dir` are kept
/// only so existing `config.json` files keep loading; they have no effect.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OptimizationConfig {
    /// Unused since 1.7.1 (kept for config compatibility)
    pub compression: bool,
    /// Unused since 1.7.1 (kept for config compatibility)
    pub compression_level: u8,
    /// Unused since 1.7.1 (kept for config compatibility)
    pub cache_enabled: bool,
    /// Unused since 1.7.1 (kept for config compatibility)
    pub cache_dir: String,
    /// Speed limit in bytes per second (None = unlimited)
    pub speed_limit: Option<u64>,
    /// Maximum parallel connections per download (1-32)
    pub max_connections: usize,
    /// HTTP version of turbo (`-a`) downloads: `auto` (HTTP/2 via ALPN when
    /// offered), `1.1`, `2` (prior knowledge) or `3` (needs the `http3`
    /// build); `--http-version` overrides it for one run
    #[serde(skip_serializing_if = "Option::is_none")]
    pub http_version: Option<crate::http::HttpVersion>,
    /// Send the URL's origin as `Referer` with HTTP file downloads when no
    /// `Referer` header was given (default `true`); `--no-auto-referer`
    /// turns it off for one run
    pub auto_referer: bool,
}

impl Default for OptimizationConfig {
    fn default() -> Self {
        Self {
            compression: false,
            compression_level: 6,
            cache_enabled: false,
            cache_dir: "~/.cache/kget".to_string(),
            speed_limit: None,
            max_connections: 4,
            http_version: None,
            auto_referer: true,
        }
    }
}

// Function to provide the default value for max_peer_connections
fn default_torrent_max_peer_connections() -> u32 {
    50
}

// Function to provide the default value for max_upload_slots
fn default_torrent_max_upload_slots() -> u32 {
    4
}

/// Configuration for BitTorrent downloads.
///
/// These settings apply when using the native torrent client (`torrent-native` feature)
/// or the Transmission RPC integration (`torrent-transmission` feature).
///
/// # Example
///
/// ```rust
/// use kget::Config;
///
/// let mut config = Config::default();
/// config.torrent.enabled = true;
/// config.torrent.download_dir = Some("/home/user/Downloads".to_string());
/// config.torrent.max_peers = 100;
/// ```
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TorrentConfig {
    /// Enable torrent download support
    pub enabled: bool,
    /// Default download directory (None = use current directory)
    pub download_dir: Option<String>,
    /// Not read while it is 50: KGet 1.9 and older saved that number for
    /// everyone and never used it. See [`Self::peer_limit`].
    pub max_peers: usize,
    /// Most peers one torrent connects to (`--max-peers`; None = 128)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_limit: Option<usize>,
    /// Maximum number of seeds to upload to
    pub max_seeds: usize,
    /// Custom listen port for incoming connections (None = random)
    pub port: Option<u16>,
    /// Enable DHT (Distributed Hash Table) for peer discovery
    pub dht_enabled: bool,
    /// Maximum peer connections per torrent
    pub max_peer_connections: u32,
    /// Maximum upload slots per torrent
    pub max_upload_slots: u32,
    /// Keep seeding after a download until this share ratio
    /// (uploaded / size) is reached (None = do not seed; `--seed-ratio`)
    pub seed_ratio: Option<f64>,
    /// Keep seeding after a download for this many seconds
    /// (None = do not seed; `--seed-time`)
    pub seed_time_secs: Option<u64>,
    /// Seconds without a byte after which a torrent gives up with the error
    /// `torrent_stalled`. None: 10 minutes for a torrent that has nothing
    /// and 60 for one that has some data. 0: it waits forever. A job's own
    /// time (`--torrent-stall-timeout`) and `KGET_TORRENT_STALL_TIMEOUT`
    /// come before this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stall_timeout_secs: Option<u64>,
}

/// `max_peers` of a KGet that did not use it.
const OLD_MAX_PEERS: usize = 50;

impl TorrentConfig {
    /// Most peers one torrent connects to, if the user chose a number.
    pub fn peer_limit(&self) -> Option<usize> {
        let edited = Some(self.max_peers).filter(|n| *n != OLD_MAX_PEERS);
        // With 0 nothing would ever come.
        self.peer_limit.or(edited).map(|n| n.max(1))
    }

    /// Choose the most peers one torrent connects to.
    pub fn set_peer_limit(&mut self, limit: usize) {
        self.max_peers = limit;
        self.peer_limit = Some(limit);
    }
}

impl Default for TorrentConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            download_dir: None,
            max_peers: OLD_MAX_PEERS,
            peer_limit: None,
            max_seeds: 25,
            port: None,
            dht_enabled: true,
            max_peer_connections: default_torrent_max_peer_connections(),
            max_upload_slots: default_torrent_max_upload_slots(),
            seed_ratio: None,
            seed_time_secs: None,
            stall_timeout_secs: None,
        }
    }
}

/// Configuration for FTP downloads.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FtpConfig {
    /// Use passive mode for FTP connections (recommended for NAT/firewall)
    pub passive_mode: bool,
    /// Default FTP port (21)
    pub default_port: u16,
}

impl Default for FtpConfig {
    fn default() -> Self {
        Self {
            passive_mode: true,
            default_port: 21,
        }
    }
}

/// Configuration for SFTP (SSH File Transfer Protocol) downloads.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SftpConfig {
    /// Default SFTP port (22)
    pub default_port: u16,
    /// Path to SSH private key file for authentication
    pub key_path: Option<String>,
}

impl Default for SftpConfig {
    fn default() -> Self {
        Self {
            default_port: 22,
            key_path: None,
        }
    }
}

/// Settings of the background daemon (`kget daemon`) and the MCP server
/// (`kget mcp`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DaemonConfig {
    /// Directory jobs submitted to the daemon are saved in, and the only one
    /// they may write to unless `allow_outside_download_dir` is set
    /// (`None` = the OS download directory, e.g. `~/Downloads`)
    pub download_dir: Option<String>,
    /// Let clients choose output paths outside `download_dir`
    pub allow_outside_download_dir: bool,
    /// Number of jobs the daemon runs at the same time
    pub max_concurrent: usize,
}

impl Default for DaemonConfig {
    fn default() -> Self {
        Self {
            download_dir: None,
            allow_outside_download_dir: false,
            max_concurrent: crate::jobs::DEFAULT_MAX_CONCURRENT,
        }
    }
}

impl DaemonConfig {
    /// The download directory: the configured one (with `~` expanded), else
    /// the OS download directory, else `~/Downloads`, else `./downloads`.
    pub fn resolved_download_dir(&self) -> PathBuf {
        if let Some(dir) = self
            .download_dir
            .as_deref()
            .filter(|d| !d.trim().is_empty())
        {
            return PathBuf::from(crate::utils::expand_tilde(dir));
        }
        dirs::download_dir()
            .or_else(|| dirs::home_dir().map(|h| h.join("Downloads")))
            .unwrap_or_else(|| PathBuf::from("downloads"))
    }
}

/// What KGet shows and records about downloads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrivacyConfig {
    /// Hide the secrets in the query of a link (`?token=...`,
    /// `?X-Amz-Signature=...`) in messages, events, logs and the history; see
    /// [`crate::privacy`]. A link saved without its secret cannot be
    /// downloaded again from the history. On by default. The user name and
    /// password of a URL are left out with either value.
    pub hide_link_secrets: bool,
}

impl Default for PrivacyConfig {
    fn default() -> Self {
        Self {
            hide_link_secrets: true,
        }
    }
}

/// Main configuration structure containing all KGet settings.
///
/// This is the top-level configuration object that aggregates
/// all protocol-specific and feature configurations.
///
/// # Loading Configuration
///
/// ```rust,no_run
/// use kget::Config;
///
/// // Load from file or use defaults
/// let config = Config::load().unwrap_or_default();
/// println!("Max connections: {}", config.optimization.max_connections);
/// ```
///
/// # Saving Configuration
///
/// ```rust,no_run
/// use kget::Config;
///
/// let mut config = Config::default();
/// config.optimization.max_connections = 16;
/// config.save().expect("Failed to save config");
/// ```
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Proxy server settings
    pub proxy: ProxyConfig,
    /// Download optimization settings
    pub optimization: OptimizationConfig,
    /// BitTorrent configuration
    pub torrent: TorrentConfig,
    /// FTP protocol configuration
    pub ftp: FtpConfig,
    /// SFTP protocol configuration
    pub sftp: SftpConfig,
    /// Explicit path to the yt-dlp binary (the `KGET_YTDLP_PATH` env var wins)
    pub ytdlp_path: Option<String>,
    /// Apply the smart rules ([`crate::rules`]) to every download
    /// (`--organize` / `--no-organize` override it for one run)
    pub rules_enabled: bool,
    /// Also apply the built-in rules (Videos, Music, Images, …) after the
    /// user rules when organizing
    pub builtin_rules: bool,
    /// Root folder that rule destinations are created in (`None` = the
    /// current directory)
    pub organize_dir: Option<String>,
    /// User-defined smart rules, in order: the first match wins
    pub rules: Vec<crate::rules::Rule>,
    /// Daemon and MCP server settings
    pub daemon: DaemonConfig,
    /// Time-of-day bandwidth profiles and metered mode, applied by the job
    /// queue (daemon, GUI, TUI, MCP); see [`crate::bandwidth`]
    pub bandwidth: crate::bandwidth::BandwidthConfig,
    /// Desktop app (egui) settings
    pub gui: GuiConfig,
    /// What is hidden in messages and in the history
    pub privacy: PrivacyConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            proxy: ProxyConfig::default(),
            optimization: OptimizationConfig::default(),
            torrent: TorrentConfig::default(),
            ftp: FtpConfig::default(),
            sftp: SftpConfig::default(),
            ytdlp_path: None,
            rules_enabled: false,
            builtin_rules: true,
            organize_dir: None,
            rules: Vec::new(),
            daemon: DaemonConfig::default(),
            bandwidth: Default::default(),
            gui: GuiConfig::default(),
            privacy: PrivacyConfig::default(),
        }
    }
}

/// Settings of the desktop app (`kget-gui`, `kget --gui`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GuiConfig {
    /// Watch the clipboard and offer to download links copied while the app
    /// runs. Off by default: reading the clipboard is opt-in.
    pub clipboard_monitor: bool,
    /// Folder the app saves downloads in, as last chosen in it (`None` =
    /// `daemon.download_dir`, else the OS download folder; see
    /// [`Config::gui_download_dir`]).
    pub download_dir: Option<String>,
    /// Look for a newer KGet at most once a day and show a notice with the
    /// link (see [`crate::update::check_daily`]). On by default.
    pub check_updates: bool,
}

impl Default for GuiConfig {
    fn default() -> Self {
        Self {
            clipboard_monitor: false,
            download_dir: None,
            check_updates: true,
        }
    }
}

/// Directory set by [`set_config_dir_override`].
static CONFIG_DIR_OVERRIDE: std::sync::RwLock<Option<PathBuf>> = std::sync::RwLock::new(None);

/// Use `dir` as the config directory for the rest of the process, ahead of
/// `KGET_CONFIG_DIR` and the OS default; `None` restores the normal lookup.
///
/// Meant for embedders (`kget-ffi`): sandboxed apps pass their container
/// directory, and iOS has no OS config dir at all. Unlike setting the
/// environment variable, this is safe while other threads are running.
pub fn set_config_dir_override(dir: Option<PathBuf>) {
    *CONFIG_DIR_OVERRIDE
        .write()
        .unwrap_or_else(|e| e.into_inner()) = dir;
}

/// Directory holding `config.json` and `history.db`.
///
/// Honours [`set_config_dir_override`], then `KGET_CONFIG_DIR`; otherwise
/// `<OS config dir>/kget`.
///
/// # Panics
///
/// If the last one would be used while `KGET_TEST` is set, which
/// `.cargo/config.toml` of this repository does for everything cargo runs.
pub fn config_dir() -> Result<PathBuf, io::Error> {
    if let Some(dir) = CONFIG_DIR_OVERRIDE
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
    {
        return Ok(dir);
    }
    if let Some(dir) = std::env::var_os("KGET_CONFIG_DIR").filter(|d| !d.is_empty()) {
        return Ok(PathBuf::from(dir));
    }
    // A test that got here once cleaned the links of a real history, with no
    // way back. Not an error: many callers go on without the directory.
    #[cfg(test)]
    return Ok(unit_test_dir());
    #[cfg(not(test))]
    if std::env::var_os(crate::system_open::TEST_ENV).is_some() {
        refuse_real_config();
    }
    #[cfg(not(test))]
    dirs::config_dir()
        .map(|d| d.join("kget"))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Not able to find config directory"))
}

#[cfg(not(test))]
#[allow(clippy::panic)] // only under KGET_TEST: the test has to fail
fn refuse_real_config() -> ! {
    panic!(
        "{} is set and KGET_CONFIG_DIR is not: a test must not open the real configuration and \
         history of this computer. Give it a temporary directory; under `cargo run`, set \
         KGET_CONFIG_DIR to a directory for tests",
        crate::system_open::TEST_ENV
    )
}

/// The configuration of the unit tests of this library: one directory for each
/// run, in the temporary directory of the system.
#[cfg(test)]
fn unit_test_dir() -> PathBuf {
    static DIR: std::sync::LazyLock<PathBuf> = std::sync::LazyLock::new(|| {
        let dir = tempfile::Builder::new().prefix("kget-unit-").tempdir();
        dir.unwrap().keep()
    });
    DIR.clone()
}

/// Held (shared) by every [`write_atomic`] in progress; taken exclusively by
/// [`exit_after_pending_writes`].
static PENDING_WRITES: std::sync::RwLock<()> = std::sync::RwLock::new(());

/// Write `contents` to `path` atomically: a temporary file, flushed to disk,
/// then renamed over `path`. A reader sees the old file or the new one,
/// never part of it; [`exit_after_pending_writes`] lets a write in progress
/// finish, so no temporary file is left behind either.
pub(crate) fn write_atomic(
    path: &std::path::Path,
    contents: &[u8],
    private: bool,
) -> io::Result<()> {
    let _writing = PENDING_WRITES.read().unwrap_or_else(|e| e.into_inner());
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let mut tmp_name = path.file_name().unwrap_or_default().to_os_string();
    tmp_name.push(format!(".{}.tmp", std::process::id()));
    let tmp = path.with_file_name(tmp_name);
    {
        use std::io::Write;
        let mut file = fs::File::create(&tmp)?;
        file.write_all(contents)?;
        // Without it, a crash right after the rename can leave an empty
        // file on some filesystems.
        file.sync_all()?;
    }
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    let _ = private;
    fs::rename(&tmp, path).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

/// Wait until the atomic writes in progress (resume state, config, ...)
/// finish, at most `max`, then exit the process with `code`. No new write
/// starts in the meantime. For signal handlers that quit at once, such as a
/// second Ctrl+C.
pub fn exit_after_pending_writes(code: i32, max: std::time::Duration) -> ! {
    // A rule's command (and what it started) does not outlive KGet.
    crate::process::kill_running();
    let _hold = hold_pending_writes(max);
    std::process::exit(code)
}

/// Block new atomic writes once the ones in progress finish; `None` if they
/// take longer than `max`.
fn hold_pending_writes(
    max: std::time::Duration,
) -> Option<std::sync::RwLockWriteGuard<'static, ()>> {
    let deadline = std::time::Instant::now() + max;
    loop {
        match PENDING_WRITES.try_write() {
            Ok(guard) => return Some(guard),
            Err(std::sync::TryLockError::Poisoned(e)) => return Some(e.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            Err(std::sync::TryLockError::WouldBlock) => return None,
        }
    }
}

impl Config {
    /// Load configuration from the standard config file location.
    ///
    /// Returns `Config::default()` if the file doesn't exist. Missing fields use
    /// their defaults. A file that cannot be parsed is copied to
    /// `config.json.bak`, a warning is printed to stderr, and defaults are used.
    ///
    /// The process then follows its `privacy` section, as after
    /// [`load_strict`](Self::load_strict) and [`save`](Self::save).
    pub fn load() -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        Self::read().inspect(Self::apply_privacy)
    }

    fn read() -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let config_path = Self::path()?;
        let Ok(config_str) = fs::read_to_string(&config_path) else {
            return Ok(Self::default());
        };
        if config_str.trim().is_empty() {
            return Ok(Self::default());
        }
        match serde_json::from_str(&config_str) {
            Ok(config) => Ok(config),
            Err(e) => {
                let backup = config_path.with_extension("json.bak");
                let _ = fs::copy(&config_path, &backup);
                eprintln!(
                    "Warning: invalid config {} ({e}); using defaults. Backup: {}",
                    config_path.display(),
                    backup.display()
                );
                Ok(Self::default())
            }
        }
    }

    /// Like [`load`](Self::load), but a file that cannot be parsed, or is
    /// empty, is an error instead of the defaults, and nothing is written.
    /// Only a missing file gives the defaults. For reloading a running daemon
    /// and for commands that save the file: a half-edited file (an editor
    /// truncates it before writing) must not wipe the rules.
    pub fn load_strict() -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        Self::read_strict().inspect(Self::apply_privacy)
    }

    /// `privacy.hide_link_secrets` as `config.json` has it now, `None` if the
    /// file cannot be read. Writes nothing and prints nothing.
    pub(crate) fn saved_hide_link_secrets() -> Option<bool> {
        let config = Self::read_strict().ok()?;
        Some(config.privacy.hide_link_secrets)
    }

    /// Make [`crate::privacy`] follow this configuration in this process.
    pub fn apply_privacy(&self) {
        crate::privacy::set_hide_link_secrets(self.privacy.hide_link_secrets);
    }

    fn read_strict() -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let config_path = Self::path()?;
        let config_str = match fs::read_to_string(&config_path) {
            Ok(s) => s,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(format!("cannot read {}: {e}", config_path.display()).into()),
        };
        if config_str.trim().is_empty() {
            return Err(format!("{} is empty", config_path.display()).into());
        }
        // Serde would read an array as the fields in order, `[]` as the defaults.
        if !config_str.trim_start().starts_with('{') {
            let path = config_path.display();
            return Err(format!("invalid config {path}: it is not a JSON object").into());
        }
        serde_json::from_str(&config_str)
            .map_err(|e| format!("invalid config {}: {e}", config_path.display()).into())
    }

    /// Save the current configuration to the standard config file location.
    ///
    /// The write is atomic and, on Unix, the file is only readable by the owner
    /// (it may contain proxy credentials).
    ///
    /// # Errors
    ///
    /// Returns an error if the config file cannot be written.
    pub fn save(&self) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let config_path = Self::path()?;
        let config_str = serde_json::to_string_pretty(self)?;
        write_atomic(&config_path, config_str.as_bytes(), true)?;
        self.apply_privacy();
        Ok(())
    }

    /// Full path of `config.json` (see [`config_dir`]).
    pub fn path() -> Result<PathBuf, io::Error> {
        Ok(config_dir()?.join("config.json"))
    }

    /// Set one setting in `config.json` and leave the rest of the file as it
    /// is, including keys this version does not know (written by a newer
    /// KGet). `keys` is the path to the setting, e.g. `["gui",
    /// "clipboard_monitor"]`.
    ///
    /// Unlike [`load`](Self::load) followed by [`save`](Self::save), this
    /// never replaces a file it cannot parse with the defaults.
    ///
    /// # Errors
    ///
    /// Fails, without writing, when `config.json` is not valid JSON, when the
    /// result would not load as a [`Config`], or when the file cannot be
    /// written.
    pub fn set_value(
        keys: &[&str],
        value: serde_json::Value,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        Self::set_values(&[(keys, value)])
    }

    /// [`set_value`](Self::set_value) for several settings in one write:
    /// either all of them are saved or, on an error, none.
    pub fn set_values(
        changes: &[(&[&str], serde_json::Value)],
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        set_values_in(&Self::path()?, changes)?;
        if changes
            .iter()
            .any(|(keys, _)| keys.first() == Some(&"privacy"))
        {
            Self::read_strict()?.apply_privacy();
        }
        Ok(())
    }

    /// The folder the desktop app starts in: `gui.download_dir`, else the
    /// folder of the daemon and the MCP server (`daemon.download_dir`, else
    /// the OS download folder). `~` is expanded.
    pub fn gui_download_dir(&self) -> PathBuf {
        match self
            .gui
            .download_dir
            .as_deref()
            .filter(|d| !d.trim().is_empty())
        {
            Some(dir) => PathBuf::from(crate::utils::expand_tilde(dir)),
            None => self.daemon.resolved_download_dir(),
        }
    }
}

/// [`Config::set_value`] on the config file at `path`.
#[cfg(test)]
fn set_value_in(
    path: &std::path::Path,
    keys: &[&str],
    value: serde_json::Value,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    set_values_in(path, &[(keys, value)])
}

/// [`Config::set_values`] on the config file at `path`.
fn set_values_in(
    path: &std::path::Path,
    changes: &[(&[&str], serde_json::Value)],
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    use serde_json::{Map, Value};

    // Reading, changing and writing are one step for other processes too.
    let _lock = lock_for_update(path, std::time::Duration::from_secs(10))?;
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.into()),
    };
    let mut root = if text.trim().is_empty() {
        Value::Object(Map::new())
    } else {
        serde_json::from_str(&text).map_err(|e| format!("config.json is invalid ({e})"))?
    };
    if !root.is_object() {
        return Err("config.json is invalid (it is not a JSON object)".into());
    }
    for (keys, value) in changes {
        let (last, parents) = keys.split_last().ok_or("no setting named")?;
        let mut node = &mut root;
        for key in parents {
            let object = node.as_object_mut().ok_or_else(|| {
                format!("config.json: '{key}' is inside a value that is not an object")
            })?;
            node = object
                .entry(key.to_string())
                .or_insert_with(|| Value::Object(Map::new()));
        }
        node.as_object_mut()
            .ok_or_else(|| {
                format!("config.json: '{last}' is inside a value that is not an object")
            })?
            .insert(last.to_string(), value.clone());
    }

    // Refuse a value of the wrong type rather than write a file that would
    // then load as the defaults.
    serde_json::from_value::<Config>(root.clone())
        .map_err(|e| format!("the new setting would make config.json invalid ({e})"))?;
    write_atomic(path, serde_json::to_string_pretty(&root)?.as_bytes(), true)?;
    Ok(())
}

/// Hold `config.json.lock` (released on drop, also when the process dies), so
/// that two processes changing a setting at the same time do not lose one.
/// `path` itself cannot be the lock: each write replaces it.
fn lock_for_update(path: &std::path::Path, max: std::time::Duration) -> io::Result<fs::File> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".lock");
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path.with_file_name(name))?;
    let deadline = std::time::Instant::now() + max;
    while let Err(e) = fs2::FileExt::try_lock_exclusive(&lock) {
        if e.raw_os_error() != fs2::lock_contended_error().raw_os_error() {
            return Err(e);
        }
        if std::time::Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "another process keeps config.json locked",
            ));
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    Ok(lock)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `torrent.stall_timeout_secs`: a configuration saved before the key
    /// existed reads as "not chosen" and is written back without it; 0
    /// (wait forever) is kept, not taken for "not chosen".
    #[test]
    fn the_stall_timeout_of_torrents_is_an_optional_key() {
        let old: TorrentConfig = serde_json::from_str(r#"{"enabled":true}"#).unwrap();
        assert_eq!(old.stall_timeout_secs, None);
        let written = serde_json::to_value(&old).unwrap();
        assert!(written.get("stall_timeout_secs").is_none(), "{written}");

        let forever: TorrentConfig = serde_json::from_str(r#"{"stall_timeout_secs":0}"#).unwrap();
        assert_eq!(forever.stall_timeout_secs, Some(0));
        let written = serde_json::to_value(&forever).unwrap();
        assert_eq!(written["stall_timeout_secs"], 0);
    }

    #[test]
    fn a_lock_that_is_never_released_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let short = std::time::Duration::from_millis(100);
        let held = lock_for_update(&path, short).unwrap();
        let err = lock_for_update(&path, short).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        drop(held);
        lock_for_update(&path, short).unwrap();
    }

    #[test]
    fn an_exit_waits_for_the_atomic_write_in_progress() {
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let writer = std::thread::spawn(move || {
            // Stands for a write_atomic call that takes 300 ms.
            let _writing = PENDING_WRITES.read().unwrap();
            started_tx.send(()).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(300));
        });
        started_rx.recv().unwrap();
        let t0 = std::time::Instant::now();
        let held = hold_pending_writes(std::time::Duration::from_secs(5));
        assert!(held.is_some());
        assert!(t0.elapsed() >= std::time::Duration::from_millis(250));
        drop(held);
        writer.join().unwrap();
    }

    #[test]
    fn an_exit_gives_up_on_a_write_that_hangs() {
        let _writing = PENDING_WRITES.read().unwrap();
        let t0 = std::time::Instant::now();
        assert!(hold_pending_writes(std::time::Duration::from_millis(100)).is_none());
        assert!(t0.elapsed() < std::time::Duration::from_secs(2));
    }

    #[test]
    fn an_atomic_write_leaves_no_temporary_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f.kget");
        write_atomic(&path, b"old", false).unwrap();
        write_atomic(&path, b"new", false).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        let names: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from("f.kget")]);
    }

    #[test]
    fn the_clipboard_monitor_is_off_unless_the_user_turned_it_on() {
        // A config written before the `gui` section existed.
        let old: Config = serde_json::from_str(r#"{"rules_enabled": true}"#).unwrap();
        assert!(!old.gui.clipboard_monitor);
        assert!(!Config::default().gui.clipboard_monitor);

        let mut on = Config::default();
        on.gui.clipboard_monitor = true;
        let text = serde_json::to_string(&on).unwrap();
        let back: Config = serde_json::from_str(&text).unwrap();
        assert!(back.gui.clipboard_monitor);
    }

    #[test]
    fn set_values_writes_all_settings_or_none() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        fs::write(
            &path,
            r#"{"proxy": {"enabled": false, "later": 1}, "x": 2}"#,
        )
        .unwrap();
        set_values_in(
            &path,
            &[
                (&["proxy", "enabled"], true.into()),
                (&["proxy", "url"], "http://p:3128".into()),
                (&["optimization", "max_connections"], 8.into()),
            ],
        )
        .unwrap();
        let written: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            written,
            serde_json::json!({
                "proxy": {"enabled": true, "later": 1, "url": "http://p:3128"},
                "optimization": {"max_connections": 8},
                "x": 2
            })
        );
        // One bad value and nothing is written.
        let before = fs::read_to_string(&path).unwrap();
        assert!(
            set_values_in(
                &path,
                &[
                    (&["proxy", "enabled"], false.into()),
                    (&["optimization", "max_connections"], "lots".into()),
                ],
            )
            .is_err()
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
    }

    #[test]
    fn the_app_folder_is_its_own_then_the_daemon_one() {
        let mut config = Config::default();
        assert_eq!(
            config.gui_download_dir(),
            config.daemon.resolved_download_dir()
        );
        config.daemon.download_dir = Some("/srv/daemon".into());
        assert_eq!(config.gui_download_dir(), PathBuf::from("/srv/daemon"));
        config.gui.download_dir = Some("/data/in".into());
        assert_eq!(config.gui_download_dir(), PathBuf::from("/data/in"));
        config.gui.download_dir = Some("  ".into());
        assert_eq!(config.gui_download_dir(), PathBuf::from("/srv/daemon"));
    }

    #[test]
    fn set_value_changes_one_key_and_keeps_the_rest_of_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let key = ["gui", "clipboard_monitor"];

        // No file yet: one is written with just the setting.
        set_value_in(&path, &key, true.into()).unwrap();
        let written: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            written,
            serde_json::json!({"gui": {"clipboard_monitor": true}})
        );

        // Other settings and keys from a newer KGet stay as they were.
        fs::write(
            &path,
            r#"{"rules_enabled": true, "from_newer_kget": [1, 2], "gui": {"later": "x"}}"#,
        )
        .unwrap();
        set_value_in(&path, &key, false.into()).unwrap();
        let written: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            written,
            serde_json::json!({
                "rules_enabled": true,
                "from_newer_kget": [1, 2],
                "gui": {"later": "x", "clipboard_monitor": false}
            })
        );

        // A file that does not parse is left alone.
        let broken = r#"{"rules_enabled": true,}"#;
        fs::write(&path, broken).unwrap();
        let err = set_value_in(&path, &key, true.into()).unwrap_err();
        assert!(err.to_string().contains("config.json is invalid"), "{err}");
        assert_eq!(fs::read_to_string(&path).unwrap(), broken);

        // So is one the new value would make unloadable.
        fs::write(&path, "{}").unwrap();
        assert!(set_value_in(&path, &key, "yes".into()).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "{}");
        fs::write(&path, "[1]").unwrap();
        let err = set_value_in(&path, &key, true.into()).unwrap_err();
        assert!(err.to_string().contains("config.json is invalid"), "{err}");
    }
}
