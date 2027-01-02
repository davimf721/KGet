//! `kget` binary: parses the command line and launches a mode (CLI download,
//! batch, interactive REPL, terminal UI, GUI, history, doctor).
//!
//! All download logic lives in the library: [`kget::runner`] (dispatch,
//! verification, history, JSONL), [`kget::cli`] (terminal helpers) and
//! [`kget::app`] / [`kget::jobs`] (GUI worker and job manager).

// Same lint policy as the library: a panic on bad input is a bug here too.
#![cfg_attr(
    not(test),
    warn(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::todo,
        clippy::unimplemented
    )
)]

#[cfg(not(feature = "gui"))]
use clap::CommandFactory;
use clap::Parser;
use std::error::Error;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

mod interactive;

#[cfg(feature = "gui")]
mod gui;

#[cfg(feature = "tui")]
mod tui;

use kget::cli::{self, ConfigOverrides, HistoryFilter};
use kget::config::Config;
use kget::daemon::cli as daemon_cli;
use kget::daemon::protocol::SubmitParams;
use kget::protocol::Protocol;
use kget::queue::redact_urls_in_text;
use kget::runner::{self, DownloadJob, Reporter, RunContext};
use kget::utils;
use kget::ytdlp::VideoQuality;
use kget::{KgetError, OverwritePolicy};

type BoxError = Box<dyn Error + Send + Sync>;

#[derive(Parser, Debug)]
#[command(author, version, about, long_about = None)]
#[command(disable_version_flag = true)]
struct Args {
    /// Show version information
    #[arg(short = 'v', long = "version", action = clap::ArgAction::Version)]
    version: (),

    #[command(subcommand)]
    command: Option<Command>,

    /// Run the download through the background daemon (started if needed).
    /// The first Ctrl+C stops following and leaves the job in the daemon
    #[arg(long = "via-daemon")]
    via_daemon: bool,

    /// Expand patterns in URLs: [01-10], [a-z], [1-9:2], {us,eu} (at most 10000 URLs;
    /// -O is then a directory; \[ and \{ are literal brackets)
    #[arg(long = "glob")]
    glob: bool,

    /// URL file for the download
    #[arg(default_value_t = String::new())]
    url: String,

    /// Output file name or directory
    #[arg(short = 'O', long = "output")]
    output: Option<String>,

    /// Silent mode (no progress bar)
    #[arg(short = 'q', long = "quiet")]
    quiet: bool,

    /// Use advanced download (parallel and resumable)
    #[arg(short = 'a', long = "advanced")]
    advanced: bool,

    /// Use torrent download (magnet links, .torrent files)
    #[arg(short = 't', long = "torrent")]
    torrent: bool,

    /// Proxy URL (ex: http://proxy:8080, socks5://127.0.0.1:1080)
    #[arg(short = 'p', long = "proxy")]
    proxy: Option<String>,

    /// Proxy user
    #[arg(long = "proxy-user")]
    proxy_user: Option<String>,

    /// Proxy password (never written to config.json)
    #[arg(long = "proxy-pass")]
    proxy_pass: Option<String>,

    /// Proxy type (http, https, socks5); inferred from the proxy URL when omitted
    #[arg(long = "proxy-type")]
    proxy_type: Option<String>,

    /// Speed limit in bytes/second (0 = unlimited)
    #[arg(short = 'l', long = "limit")]
    speed_limit: Option<u64>,

    /// Deprecated: the download cache was removed (no effect)
    #[arg(long = "no-cache", hide = true)]
    no_cache: bool,

    /// Most peers one torrent connects to (default 128)
    #[arg(long = "max-peers")]
    max_peers: Option<usize>,

    /// Maximum number of seeds for torrent download
    #[arg(long = "max-seeds")]
    max_seeds: Option<usize>,

    /// Port for torrent connections
    #[arg(long = "torrent-port")]
    torrent_port: Option<u16>,

    /// Disable DHT for torrents
    #[arg(long = "no-dht")]
    no_dht: bool,

    /// HTTP version for turbo downloads: auto, 1.1, 2 or 3 (3 needs a build with --features http3)
    #[arg(long = "http-version", value_name = "VERSION", value_parser = parse_http_version)]
    http_version: Option<kget::http::HttpVersion>,

    /// Do not send the URL's origin as Referer with HTTP downloads (default: sent unless -H gives one)
    #[arg(long = "no-auto-referer")]
    no_auto_referer: bool,

    /// Torrent: download only these files, by number as shown by --list-files (e.g. 1,3-5; repeatable)
    #[arg(long = "select", value_name = "LIST")]
    select: Vec<String>,

    /// Torrent: download only files whose path matches this pattern (e.g. "*.mkv"; repeatable)
    #[arg(long = "select-glob", value_name = "PATTERN")]
    select_glob: Vec<String>,

    /// Torrent: print the files of a magnet link or .torrent and exit (needs torrent-native)
    #[arg(long = "list-files")]
    list_files: bool,

    /// Torrent: keep seeding after the download until this share ratio (e.g. 1.5)
    #[arg(long = "seed-ratio", value_name = "RATIO")]
    seed_ratio: Option<String>,

    /// Torrent: keep seeding after the download for this long (e.g. 30m, 2h; bare number = minutes)
    #[arg(long = "seed-time", value_name = "DURATION")]
    seed_time: Option<String>,

    /// Torrent: give up after this long without any data (e.g. 30m, 2h; bare number = minutes;
    /// 0 = wait forever). Default: 10m with nothing downloaded, 60m with some data
    #[arg(long = "torrent-stall-timeout", value_name = "DURATION")]
    torrent_stall_timeout: Option<String>,

    /// Expected SHA256 hash for automatic verification after download
    #[arg(long = "sha256")]
    sha256: Option<String>,

    /// Expected checksum as <algorithm>:<hex> (sha256, sha512, sha1, md5, blake3)
    #[arg(long = "checksum")]
    checksum: Option<String>,

    /// URL of a checksum file (SHA256SUMS, file.iso.sha256…) used to verify the download
    #[arg(long = "checksum-url")]
    checksum_url: Option<String>,

    /// Continue a partially downloaded file (<file>.part)
    #[arg(short = 'c', long = "continue")]
    continue_download: bool,

    /// Do not overwrite an existing file; skip the download instead
    #[arg(long = "no-clobber", conflicts_with = "continue_download")]
    no_clobber: bool,

    /// Maximum attempts per request
    #[arg(long = "retries", default_value_t = kget::http::DEFAULT_RETRIES)]
    retries: u32,

    /// I/O timeout in seconds (connect and each read; 0 = no read timeout)
    #[arg(long = "timeout", default_value_t = kget::http::DEFAULT_TIMEOUT_SECS)]
    timeout: u64,

    /// Persist the given options (proxy, limit, torrent settings) to config.json;
    /// the proxy password goes to the system keychain
    #[arg(long = "save-config")]
    save_config: bool,

    /// Save passwords used by this download (URL or prompt) in the system keychain
    #[arg(long = "save-credentials")]
    save_credentials: bool,

    /// Manage saved passwords: list | status | add <target> | delete <target>
    #[arg(long = "credentials", num_args = 1..=2, value_names = ["ACTION", "TARGET"])]
    credentials: Option<Vec<String>>,

    /// Print diagnostics (paths, yt-dlp, tools, features) and exit
    #[arg(long = "doctor")]
    doctor: bool,

    /// Check whether a newer KGet is available (asks GitHub) and exit
    #[arg(long = "check-update")]
    check_update: bool,

    /// Use GUI mode
    #[arg(long = "gui")]
    gui: bool,

    /// Use FTP download (auto-detected for ftp:// URLs)
    #[arg(long = "ftp")]
    ftp: bool,

    /// Use SFTP download (auto-detected for sftp:// URLs)
    #[arg(long = "sftp")]
    sftp: bool,

    /// Use interactive mode
    #[arg(short = 'i', long = "interactive")]
    interactive: bool,

    /// Emit versioned JSON Lines events (one JSON object per line) for machine consumers
    #[arg(long = "jsonl")]
    jsonl: bool,

    /// Download from a Metalink manifest (.meta4 or .metalink file/URL)
    #[arg(long = "metalink")]
    metalink: bool,

    /// Download all URLs listed in a file (one per line, # for comments; "-" = stdin)
    #[arg(long = "batch")]
    batch: Option<String>,

    /// Number of simultaneous downloads in batch mode, and of files at a time for hf:// and ollama://
    #[arg(short = 'j', long = "jobs", default_value_t = 4)]
    jobs: usize,

    /// hf://: only download files matching this glob (repeatable: --include "*.gguf")
    #[arg(long = "include", value_name = "GLOB")]
    include: Vec<String>,

    /// hf://: skip files matching this glob (repeatable: --exclude "*fp32*")
    #[arg(long = "exclude", value_name = "GLOB")]
    exclude: Vec<String>,

    /// hf://: branch, tag or commit to download (default: main, or the URL's @revision)
    #[arg(long = "revision", value_name = "REV")]
    revision: Option<String>,

    /// hf://: write into the Hugging Face hub cache (HF_HUB_CACHE / HF_HOME) so transformers reuses it
    #[arg(long = "hf-cache")]
    hf_cache: bool,

    /// Extra HTTP header sent with the request (repeatable: -H "Referer: https://…")
    #[arg(short = 'H', long = "header")]
    header: Vec<String>,

    /// Auto-extract archive after a successful download (.zip, .tar.gz, .7z …)
    #[arg(long = "extract")]
    extract: bool,

    /// Remux a local media file to another container (e.g. mp4, mkv) with ffmpeg, without re-encoding
    #[arg(
        long = "remux",
        value_name = "FORMAT",
        conflicts_with_all = ["batch", "via_daemon", "preview_zip", "expand_url", "jsonl"]
    )]
    remux: Option<String>,

    /// List the files inside a remote or local ZIP archive without downloading it
    #[arg(long = "preview-zip", conflicts_with_all = ["batch", "via_daemon"])]
    preview_zip: bool,

    /// Print the URLs a pattern stands for (see --glob) and exit, without downloading.
    /// With --jsonl, one `url_list` event that also has the path of each file.
    /// URLs come out as typed, with any user name and password: keep them out of logs
    #[arg(long = "expand-url", conflicts_with_all = ["batch", "via_daemon", "preview_zip"])]
    expand_url: bool,

    /// Schedule the download to start at a specific local time (HH:MM, 24-hour).
    /// This terminal waits until then; with --via-daemon the daemon keeps the
    /// schedule, and the first Ctrl+C stops following and leaves the job
    /// scheduled (manage it with `kget queue list` / `kget queue cancel <id>`)
    #[arg(long = "at")]
    at: Option<String>,

    /// Show download history
    #[arg(long = "history")]
    history: bool,

    /// Clear download history (all, or --history-clear completed|failed)
    #[arg(long = "history-clear")]
    history_clear: Option<String>,

    /// History filter: status (completed, failed, cancelled, handed_off; repeatable)
    #[arg(long = "status", requires = "history")]
    history_status: Vec<String>,

    /// History filter: domain (also matches subdomains)
    #[arg(long = "domain", requires = "history")]
    history_domain: Option<String>,

    /// History filter: file type (video, audio, image, archive, document, disk, package) or extensions (iso,zip)
    #[arg(long = "type", requires = "history")]
    history_type: Option<String>,

    /// History filter: protocol (http, ftp, sftp, webdav, torrent, video)
    #[arg(long = "protocol", requires = "history")]
    history_protocol: Option<String>,

    /// History filter: started on/after (YYYY-MM-DD, 'YYYY-MM-DD HH:MM', today, 7d, 12h; UTC)
    #[arg(long = "since", requires = "history")]
    history_since: Option<String>,

    /// History filter: started on/before (YYYY-MM-DD includes that day; UTC)
    #[arg(long = "until", requires = "history")]
    history_until: Option<String>,

    /// History filter: text in the URL or filename
    #[arg(long = "search", requires = "history")]
    history_search: Option<String>,

    /// History order: newest, oldest, largest, smallest, name, fastest
    #[arg(long = "sort", requires = "history", default_value = "newest")]
    history_sort: String,

    /// Maximum number of history entries shown (0 = all)
    #[arg(long = "history-limit", requires = "history", default_value_t = 50)]
    history_limit: usize,

    /// Skip this many history entries (paging)
    #[arg(long = "history-offset", requires = "history", default_value_t = 0)]
    history_offset: usize,

    /// Print the history as a JSON array (with --jsonl: one object per line)
    #[arg(long = "json", requires = "history")]
    history_json: bool,

    /// Download via WebDAV (webdav:// or webdavs:// URLs); auto-detected from scheme
    #[arg(long = "webdav")]
    webdav: bool,

    /// Download the link itself as a file over HTTP, without yt-dlp (e.g. an .m3u8 channel list)
    #[arg(long = "http", conflicts_with = "ytdlp")]
    http: bool,

    /// Route URL through yt-dlp (auto-detected for known video platforms and .m3u8 links)
    #[arg(long = "ytdlp")]
    ytdlp: bool,

    /// Video quality for yt-dlp downloads: best, 1080p, 720p, 480p, 360p, audio
    #[arg(long = "quality", default_value = "best")]
    quality: String,

    /// Sort this download into a folder with the smart rules (see --rules)
    #[arg(long = "organize", conflicts_with = "no_organize")]
    organize: bool,

    /// Do not apply the smart rules, even if enabled in the config
    #[arg(long = "no-organize")]
    no_organize: bool,

    /// Tag recorded in the history (repeatable); with --history: only entries with this tag
    #[arg(long = "tag")]
    tag: Vec<String>,

    /// Already-downloaded URL: skip, ask, download or link (default: ask on a terminal, else download)
    #[arg(long = "duplicates", value_name = "POLICY")]
    duplicates: Option<String>,

    /// Replace the download with a hard link when identical content is already in the history
    #[arg(long = "dedupe")]
    dedupe: bool,

    /// Manage smart rules: list | test <url> | add key=value… | remove <name> | enable|disable [name] | suggest
    #[arg(long = "rules", num_args = 1.., value_names = ["ACTION", "ARGS"])]
    rules: Option<Vec<String>>,

    /// With --rules suggest: also ask Claude (needs ANTHROPIC_API_KEY; sends only aggregated counts after confirmation)
    #[arg(long = "ai", requires = "rules")]
    ai: bool,

    /// With --rules suggest: add the suggested rules without asking
    #[arg(long = "apply", requires = "rules")]
    apply: bool,
}

/// `--http-version`: a known version that this build supports.
fn parse_http_version(s: &str) -> Result<kget::http::HttpVersion, String> {
    s.parse::<kget::http::HttpVersion>()?.ensure_available()
}

/// Subcommands (`kget <url>` keeps working without one).
#[derive(clap::Subcommand, Debug)]
enum Command {
    /// Run the background download daemon (`daemon status`, `daemon stop`)
    Daemon(DaemonArgs),
    /// Save one setting in config.json and tell the running daemon
    Config {
        #[command(subcommand)]
        action: ConfigAction,
    },
    /// Manage the daemon's download queue
    Queue {
        #[command(subcommand)]
        action: QueueAction,
    },
    /// Serve the Model Context Protocol on stdin/stdout for AI agents
    Mcp(McpArgs),
    /// Full-screen terminal UI (uses the running daemon when there is one)
    Tui(TuiArgs),
    /// Native-messaging host for the browser extension (started by the browser)
    #[command(hide = true)]
    NativeHost(NativeHostArgs),
    /// Update KGet to the latest release, the way it was installed
    Update(UpdateArgs),
}

#[derive(clap::Args, Debug)]
struct UpdateArgs {
    /// Only show what would be done; change nothing
    #[arg(long = "check")]
    check: bool,
    /// Replace a standalone binary without asking (needed without a terminal and with --jsonl)
    #[arg(short = 'y', long = "yes")]
    yes: bool,
    /// Print JSON Lines events instead of text
    #[arg(long = "jsonl")]
    jsonl: bool,
    /// Used by the desktop apps: get the new app ready, then replace it once this process quits
    #[arg(
        long = "wait-pid",
        value_name = "PID",
        hide = true,
        conflicts_with = "check"
    )]
    wait_pid: Option<u32>,
    /// With --wait-pid: open the app again after replacing it
    #[arg(long = "relaunch", hide = true, requires = "wait_pid")]
    relaunch: bool,
    /// With --wait-pid: the installed executable, when this is a copy of it
    #[arg(long = "installed-exe", hide = true, requires = "wait_pid")]
    installed_exe: Option<std::path::PathBuf>,
}

#[derive(clap::Args, Debug)]
struct TuiArgs {
    /// Use the background daemon, starting it if needed (downloads continue after quitting)
    #[arg(long = "daemon", conflicts_with = "local")]
    daemon: bool,
    /// Run downloads in this process even when a daemon is running
    #[arg(long = "local")]
    local: bool,
}

#[derive(clap::Args, Debug)]
struct DaemonArgs {
    #[command(subcommand)]
    action: Option<DaemonAction>,

    /// Stay in the foreground (log to stderr too) instead of detaching
    #[arg(long = "foreground")]
    foreground: bool,

    /// Directory downloads are saved in (default: daemon.download_dir, else ~/Downloads)
    #[arg(long = "download-dir")]
    download_dir: Option<PathBuf>,

    /// Let clients write outside the download directory
    #[arg(long = "allow-outside-download-dir")]
    allow_outside: bool,

    /// Number of downloads running at the same time
    #[arg(short = 'j', long = "max-concurrent")]
    max_concurrent: Option<usize>,
}

#[derive(clap::Subcommand, Debug)]
enum DaemonAction {
    /// Show whether the daemon is running (exit code 3 if not)
    Status {
        /// Print JSON
        #[arg(long = "json")]
        json: bool,
    },
    /// Stop the daemon; unfinished jobs resume on the next start
    Stop,
    /// Make the running daemon reread config.json (rules, tags, bandwidth); running jobs go on
    Reload,
}

#[derive(clap::Subcommand, Debug)]
enum ConfigAction {
    /// Save one setting; an empty value goes back to the default
    Set {
        /// daemon.download_dir, ytdlp_path, bandwidth.limit (whole queue, bytes per second or 500K, 2M)
        /// optimization.auto_referer or privacy.hide_link_secrets (true or false)
        key: String,
        /// New value ("" = the default)
        #[arg(allow_hyphen_values = true)]
        value: String,
        /// Print one JSON line
        #[arg(long = "json")]
        json: bool,
    },
    /// Whether secrets in links are hidden, and how many old links lost theirs
    Privacy {
        /// The user was told about this many cleaned links: do not count them again
        #[arg(long = "seen", value_name = "COUNT")]
        seen: Option<u64>,
        /// Print one JSON line: hide_link_secrets (the setting KGet uses), link_secrets_cleaned,
        /// and setting_sure, false when config.json could not be read or has the name of the
        /// setting written wrong (hide_link_secrets is still what KGet uses, the default when
        /// the file could not be read, and no saved link is cleaned until it is corrected)
        #[arg(long = "json")]
        json: bool,
    },
}

#[derive(clap::Subcommand, Debug)]
enum QueueAction {
    /// Add a download to the queue (starts the daemon if needed)
    Add(Box<QueueAddArgs>),
    /// List jobs
    List {
        /// Print JSON
        #[arg(long = "json")]
        json: bool,
    },
    /// Show one job
    Status {
        /// Job id
        id: u64,
        /// Print JSON
        #[arg(long = "json")]
        json: bool,
    },
    /// Cancel a job (partial data is kept)
    Cancel {
        /// Job id
        id: u64,
    },
    /// Pause a job
    Pause {
        /// Job id
        id: u64,
    },
    /// Resume a paused, cancelled or failed job
    Resume {
        /// Job id
        id: u64,
    },
    /// Remove a finished job from the queue
    #[command(alias = "remove")]
    Rm {
        /// Job id
        id: u64,
    },
    /// Metered-network mode: show it, or turn it on or off
    Throttle {
        /// on or off (omit to show the bandwidth state)
        #[arg(value_parser = ["on", "off"])]
        state: Option<String>,
        /// Pause the queue instead of limiting it
        #[arg(long = "pause", conflicts_with = "limit")]
        pause: bool,
        /// Limit the whole queue to this rate per second (500K, 2M)
        #[arg(long = "limit", value_name = "RATE")]
        limit: Option<String>,
        /// Print JSON
        #[arg(long = "json")]
        json: bool,
    },
    /// What to do when the queue finishes: shut down, sleep or run a command
    #[command(name = "when-done")]
    WhenDone {
        /// shutdown, sleep, command, off, or cancel (stops a countdown);
        /// omit to show the setting
        #[arg(value_parser = ["shutdown", "sleep", "command", "off", "cancel"])]
        action: Option<String>,
        /// For `command`: the program and its arguments, run without a
        /// shell. One quoted string is split into words (quotes group,
        /// nothing is expanded); put arguments that start with `-` after `--`
        command: Vec<String>,
        /// Keep the setting after it fires (default: once, then off)
        #[arg(long = "always")]
        always: bool,
        /// Print JSON
        #[arg(long = "json")]
        json: bool,
    },
    /// Print job events as they happen (until the given jobs finish)
    Watch {
        /// Job ids (none = every job, until Ctrl+C)
        ids: Vec<u64>,
        /// Print JSON lines
        #[arg(long = "json")]
        json: bool,
    },
}

#[derive(clap::Args, Debug)]
struct QueueAddArgs {
    /// URL, magnet link or .torrent/.meta4 file
    url: String,
    /// Expand patterns in the URL ([01-10], [a-z], [1-9:2], {us,eu}) and queue
    /// one job per URL; -O is then a directory
    #[arg(long = "glob")]
    glob: bool,
    /// Output file or directory (must be inside the daemon's download directory)
    #[arg(short = 'O', long = "output")]
    output: Option<String>,
    /// Parallel, resumable HTTP download
    #[arg(short = 'a', long = "advanced")]
    advanced: bool,
    /// Expected SHA256 hash
    #[arg(long = "sha256")]
    sha256: Option<String>,
    /// Expected checksum as <algorithm>:<hex>
    #[arg(long = "checksum")]
    checksum: Option<String>,
    /// URL of a checksum file
    #[arg(long = "checksum-url")]
    checksum_url: Option<String>,
    /// Extra HTTP header (repeatable)
    #[arg(short = 'H', long = "header")]
    header: Vec<String>,
    /// Continue a partially downloaded file
    #[arg(short = 'c', long = "continue")]
    continue_download: bool,
    /// Skip the download when the file exists
    #[arg(long = "no-clobber", conflicts_with = "rename")]
    no_clobber: bool,
    /// Save under a free name ("file (1).zip") when the file exists
    #[arg(long = "rename")]
    rename: bool,
    /// Maximum attempts per request
    #[arg(long = "retries", default_value_t = kget::http::DEFAULT_RETRIES)]
    retries: u32,
    /// I/O timeout in seconds
    #[arg(long = "timeout", default_value_t = kget::http::DEFAULT_TIMEOUT_SECS)]
    timeout: u64,
    /// Extract the archive after downloading
    #[arg(long = "extract")]
    extract: bool,
    /// Video quality for yt-dlp downloads
    #[arg(long = "quality", default_value = "best")]
    quality: String,
    /// Force FTP
    #[arg(long = "ftp")]
    ftp: bool,
    /// Force SFTP
    #[arg(long = "sftp")]
    sftp: bool,
    /// Force torrent
    #[arg(short = 't', long = "torrent")]
    torrent: bool,
    /// Force WebDAV
    #[arg(long = "webdav")]
    webdav: bool,
    /// Download the link itself as a file over HTTP, without yt-dlp (e.g. an .m3u8 channel list)
    #[arg(long = "http", conflicts_with = "ytdlp")]
    http: bool,
    /// Force yt-dlp
    #[arg(long = "ytdlp")]
    ytdlp: bool,
    /// Force Metalink
    #[arg(long = "metalink")]
    metalink: bool,
    /// Wait for the download to finish, showing progress
    #[arg(short = 'w', long = "wait")]
    wait: bool,
    /// Print JSON
    #[arg(long = "json")]
    json: bool,
    /// Fail instead of starting the daemon when it is not running
    #[arg(long = "no-start")]
    no_start: bool,
    /// Tag recorded in the history (repeatable)
    #[arg(long = "tag")]
    tag: Vec<String>,
    /// Apply the smart rules (folders inside the download directory)
    #[arg(long = "organize", conflicts_with = "no_organize")]
    organize: bool,
    /// Do not apply the smart rules
    #[arg(long = "no-organize")]
    no_organize: bool,
    /// hf://: only files matching this glob (repeatable)
    #[arg(long = "include")]
    include: Vec<String>,
    /// hf://: skip files matching this glob (repeatable)
    #[arg(long = "exclude")]
    exclude: Vec<String>,
    /// hf://: branch, tag or commit
    #[arg(long = "revision")]
    revision: Option<String>,
    /// hf://: write into the Hugging Face cache (daemon needs --allow-outside-download-dir)
    #[arg(long = "hf-cache")]
    hf_cache: bool,
    /// Torrent: file numbers to download (e.g. 1,3-5; repeatable)
    #[arg(long = "select", value_name = "LIST")]
    select: Vec<String>,
    /// Torrent: download files matching this pattern (repeatable)
    #[arg(long = "select-glob", value_name = "PATTERN")]
    select_glob: Vec<String>,
    /// Torrent: seed until this share ratio
    #[arg(long = "seed-ratio", value_name = "RATIO")]
    seed_ratio: Option<String>,
    /// Torrent: seed for this long (30m, 2h; bare number = minutes)
    #[arg(long = "seed-time", value_name = "DURATION")]
    seed_time: Option<String>,
    /// Torrent: give up after this long without any data (30m, 2h; 0 waits forever)
    #[arg(long = "torrent-stall-timeout", value_name = "DURATION")]
    torrent_stall_timeout: Option<String>,
    /// Start at this local time: HH:MM (next occurrence) or "YYYY-MM-DD HH:MM";
    /// the daemon keeps the schedule even after the terminal is closed
    #[arg(long = "at", value_name = "TIME")]
    at: Option<String>,
    /// Do not send the URL's origin as Referer
    #[arg(long = "no-auto-referer")]
    no_auto_referer: bool,
}

impl QueueAddArgs {
    fn params(&self) -> Result<Vec<SubmitParams>, BoxError> {
        let mut job = DownloadJob::new(absolute_source(&self.url));
        job.output = self.output.clone();
        job.protocol = if self.ytdlp {
            Some(Protocol::Video)
        } else if self.http {
            Some(Protocol::Http)
        } else if self.webdav {
            Some(Protocol::WebDav)
        } else if self.metalink {
            Some(Protocol::Metalink)
        } else if self.ftp {
            Some(Protocol::Ftp)
        } else if self.sftp {
            Some(Protocol::Sftp)
        } else if self.torrent {
            Some(Protocol::Torrent)
        } else {
            None
        };
        job.advanced = self.advanced;
        job.sha256 = self.sha256.clone();
        job.checksum = match self.checksum.as_deref() {
            Some(spec) => Some(runner::parse_checksum_spec(spec)?),
            None => None,
        };
        job.checksum_url = self.checksum_url.clone();
        job.headers = runner::parse_extra_headers(&self.header);
        job.quality = VideoQuality::parse(&self.quality);
        job.resume = self.continue_download;
        job.overwrite = if self.no_clobber {
            OverwritePolicy::Skip
        } else if self.rename {
            OverwritePolicy::Rename
        } else {
            OverwritePolicy::Overwrite
        };
        job.retries = self.retries.max(1);
        job.timeout = self.timeout;
        job.extract = self.extract;
        job.tags = self.tag.clone();
        job.organize = match (self.organize, self.no_organize) {
            (true, _) => Some(true),
            (_, true) => Some(false),
            _ => None,
        };
        job.include = self.include.clone();
        job.exclude = self.exclude.clone();
        job.revision = self.revision.clone();
        job.hf_cache = self.hf_cache;
        job.torrent = cli::torrent_job_options(
            &self.select,
            &self.select_glob,
            self.seed_ratio.as_deref(),
            self.seed_time.as_deref(),
        )?;
        job.torrent_stall_timeout_secs = stall_timeout_arg(self.torrent_stall_timeout.as_deref())?;
        job.auto_referer = self.no_auto_referer.then_some(false);
        let urls = if self.glob {
            runner::expand_url_patterns(&job.url)?
        } else {
            vec![job.url.clone()]
        };
        let scheduled_at = match self.at.as_deref() {
            Some(at) => Some(runner::parse_start_time(at)?),
            None => None,
        };
        let mut all = daemon_cli::glob_submits(&job, &urls, &std::env::current_dir()?)?;
        for params in &mut all {
            params.scheduled_at = scheduled_at;
        }
        Ok(all)
    }
}

#[derive(clap::Args, Debug)]
struct McpArgs {
    /// Directory the agent may download into (default: daemon.download_dir, else ~/Downloads)
    #[arg(long = "root")]
    root: Option<PathBuf>,
    /// Never use the daemon; run downloads inside this process
    #[arg(long = "no-daemon", conflicts_with = "start_daemon")]
    no_daemon: bool,
    /// Start the daemon if it is not running, and always use it
    #[arg(long = "start-daemon")]
    start_daemon: bool,
}

#[derive(clap::Args, Debug)]
#[command(args_conflicts_with_subcommands = true)]
struct NativeHostArgs {
    #[command(subcommand)]
    action: Option<NativeHostAction>,
    /// Arguments the browser passes (the calling extension's origin)
    #[arg(allow_hyphen_values = true, trailing_var_arg = true)]
    caller: Vec<String>,
}

#[derive(clap::Subcommand, Debug)]
enum NativeHostAction {
    /// Register the host with browsers (writes the native messaging manifests)
    Install {
        /// chrome, chromium, edge, brave, firefox or all
        #[arg(long = "browser", default_value = "all")]
        browser: String,
        /// Extra extension ID to allow (Chromium ID or Firefox add-on ID); repeatable
        #[arg(long = "extension-id")]
        extension_id: Vec<String>,
    },
    /// Remove the host's manifests
    Uninstall {
        /// chrome, chromium, edge, brave, firefox or all
        #[arg(long = "browser", default_value = "all")]
        browser: String,
    },
}

/// A local `.torrent` / `.meta4` path made absolute (the daemon has its own
/// working directory); URLs are returned unchanged.
fn absolute_source(url: &str) -> String {
    let p = std::path::Path::new(url);
    if !url.contains("://")
        && !url.starts_with("magnet:")
        && p.is_relative()
        && p.exists()
        && let Ok(abs) = std::path::absolute(p)
    {
        return abs.to_string_lossy().into_owned();
    }
    url.to_string()
}

/// `kget daemon|queue|mcp …`.
fn run_command(cmd: &Command) -> Result<i32, BoxError> {
    match cmd {
        Command::Config {
            action: ConfigAction::Set { key, value, json },
        } => Ok(kget::config_set::command(key, value, *json)),
        Command::Config {
            action: ConfigAction::Privacy { seen, json },
        } => cli::privacy(*seen, *json).map(|()| 0),
        Command::Daemon(d) => match &d.action {
            Some(DaemonAction::Status { json }) => daemon_cli::status(*json),
            Some(DaemonAction::Stop) => daemon_cli::stop(),
            Some(DaemonAction::Reload) => daemon_cli::reload(),
            None if d.foreground => {
                let options = kget::daemon::DaemonOptions {
                    download_dir: d.download_dir.clone(),
                    allow_outside_download_dir: d.allow_outside.then_some(true),
                    max_concurrent: d.max_concurrent,
                    echo_log: true,
                    ..Default::default()
                };
                kget::daemon::run(options)?;
                Ok(0)
            }
            None => {
                let mut extra = Vec::new();
                if let Some(dir) = &d.download_dir {
                    extra.push("--download-dir".to_string());
                    extra.push(std::path::absolute(dir)?.to_string_lossy().into_owned());
                }
                if d.allow_outside {
                    extra.push("--allow-outside-download-dir".to_string());
                }
                if let Some(n) = d.max_concurrent {
                    extra.push(format!("--max-concurrent={n}"));
                }
                daemon_cli::start_background(&extra)
            }
        },
        Command::Queue { action } => match action {
            QueueAction::Add(a) => daemon_cli::add_all(&a.params()?, a.wait, a.json, !a.no_start),
            QueueAction::List { json } => daemon_cli::list(*json),
            QueueAction::Status { id, json } => daemon_cli::job_status(*id, *json),
            QueueAction::Cancel { id } => daemon_cli::job_action("cancel", *id, false),
            QueueAction::Pause { id } => daemon_cli::job_action("pause", *id, false),
            QueueAction::Resume { id } => daemon_cli::job_action("resume", *id, false),
            QueueAction::Rm { id } => daemon_cli::job_action("remove", *id, false),
            QueueAction::Watch { ids, json } => daemon_cli::watch(ids, *json),
            QueueAction::Throttle {
                state,
                pause,
                limit,
                json,
            } => daemon_cli::throttle(state.as_deref(), *pause, limit.as_deref(), *json),
            QueueAction::WhenDone {
                action,
                command,
                always,
                json,
            } => daemon_cli::when_done(action.as_deref(), command, *always, *json),
        },
        // Handled in `real_main` (needs the global flags).
        Command::Tui(t) => launch_tui(Config::load()?, t),
        Command::Mcp(m) => {
            let mode = if m.no_daemon {
                kget::mcp::BackendMode::InProcess
            } else if m.start_daemon {
                kget::mcp::BackendMode::Daemon
            } else {
                kget::mcp::BackendMode::Auto
            };
            kget::mcp::serve_stdio(kget::mcp::McpOptions {
                root: m.root.clone(),
                mode,
            })?;
            Ok(0)
        }
        Command::NativeHost(n) => native_host_command(n),
        // Handled in `real_main` (needs the global flags).
        Command::Update(u) => Ok(cli::self_update_with(
            &Config::load()?,
            u.jsonl,
            u.check,
            u.yes,
        )),
    }
}

/// `kget native-host [install|uninstall]`.
fn native_host_command(n: &NativeHostArgs) -> Result<i32, BoxError> {
    use kget::native_host::install::{self, Browser, InstallOptions, Layout};
    let browsers = |name: &str| {
        Browser::parse_list(name).ok_or_else(|| {
            format!("unknown browser '{name}' (chrome, chromium, edge, brave, firefox or all)")
        })
    };
    let report = match &n.action {
        None => return kget::native_host::run(&n.caller),
        Some(NativeHostAction::Install {
            browser,
            extension_id,
        }) => install::install(
            &InstallOptions {
                browsers: browsers(browser)?,
                extension_ids: extension_id.clone(),
                exe: std::env::current_exe()?,
                only_present: browser.eq_ignore_ascii_case("all"),
            },
            &Layout::resolve()?,
        )?,
        Some(NativeHostAction::Uninstall { browser }) => {
            install::uninstall(&browsers(browser)?, &Layout::resolve()?)?
        }
    };
    for line in report {
        println!("{line}");
    }
    Ok(0)
}

impl Args {
    /// Protocol explicitly requested with a flag.
    fn forced_protocol(&self) -> Option<Protocol> {
        if self.ytdlp {
            Some(Protocol::Video)
        } else if self.http {
            Some(Protocol::Http)
        } else if self.webdav {
            Some(Protocol::WebDav)
        } else if self.metalink {
            Some(Protocol::Metalink)
        } else if self.ftp {
            Some(Protocol::Ftp)
        } else if self.sftp {
            Some(Protocol::Sftp)
        } else if self.torrent {
            Some(Protocol::Torrent)
        } else {
            None
        }
    }

    /// Flags that override the configuration for this run.
    fn overrides(&self) -> ConfigOverrides {
        ConfigOverrides {
            proxy: self.proxy.clone(),
            proxy_user: self.proxy_user.clone(),
            proxy_pass: self.proxy_pass.clone(),
            proxy_type: self.proxy_type.clone(),
            speed_limit: self.speed_limit,
            torrent: self.torrent,
            max_peers: self.max_peers,
            max_seeds: self.max_seeds,
            torrent_port: self.torrent_port,
            no_dht: self.no_dht,
            no_auto_referer: self.no_auto_referer,
        }
    }

    /// The `--history` filter flags.
    fn history_filter(&self) -> HistoryFilter {
        HistoryFilter {
            status: self.history_status.clone(),
            domain: self.history_domain.clone(),
            file_type: self.history_type.clone(),
            protocol: self.history_protocol.clone(),
            since: self.history_since.clone(),
            until: self.history_until.clone(),
            search: self.history_search.clone(),
            tags: self.tag.clone(),
            sort: self.history_sort.clone(),
            limit: self.history_limit,
            offset: self.history_offset,
        }
    }

    /// The download described by the flags.
    fn job(&self) -> Result<DownloadJob, BoxError> {
        let mut job = DownloadJob::new(self.url.clone());
        job.output = self.output.clone();
        job.protocol = self.forced_protocol();
        job.advanced = self.advanced;
        job.sha256 = self.sha256.clone();
        job.checksum = match self.checksum.as_deref() {
            Some(spec) => Some(runner::parse_checksum_spec(spec)?),
            None => None,
        };
        job.checksum_url = self.checksum_url.clone();
        job.headers = runner::parse_extra_headers(&self.header);
        job.quality = VideoQuality::parse(&self.quality);
        job.resume = self.continue_download;
        job.overwrite = if self.no_clobber {
            OverwritePolicy::Skip
        } else {
            OverwritePolicy::Overwrite
        };
        job.retries = self.retries.max(1);
        job.timeout = self.timeout;
        job.extract = self.extract;
        job.save_credentials = self.save_credentials;
        job.include = self.include.clone();
        job.exclude = self.exclude.clone();
        job.revision = self.revision.clone();
        job.hf_cache = self.hf_cache;
        job.parallel_files = self.jobs;
        job.tags = self.tag.clone();
        job.organize = match (self.organize, self.no_organize) {
            (true, _) => Some(true),
            (_, true) => Some(false),
            _ => None,
        };
        job.duplicates = match self.duplicates.as_deref() {
            Some(p) => Some(p.parse()?),
            None => None,
        };
        job.dedupe = self.dedupe;
        job.torrent = self.torrent_options()?;
        job.torrent_stall_timeout_secs = stall_timeout_arg(self.torrent_stall_timeout.as_deref())?;
        job.http_version = self.http_version;
        job.auto_referer = self.no_auto_referer.then_some(false);
        Ok(job)
    }

    /// `--select`, `--select-glob`, `--seed-ratio` and `--seed-time`.
    fn torrent_options(&self) -> Result<kget::torrent::TorrentJobOptions, BoxError> {
        cli::torrent_job_options(
            &self.select,
            &self.select_glob,
            self.seed_ratio.as_deref(),
            self.seed_time.as_deref(),
        )
    }

    /// The output for a single download.
    fn reporter(&self) -> Reporter {
        if self.jsonl {
            Reporter::jsonl_stdout(None)
        } else {
            Reporter {
                quiet: self.quiet,
                ..Reporter::default()
            }
        }
    }
}

// ============================================================================
// Entry point
// ============================================================================

/// The seconds of `--torrent-stall-timeout`, of a download and of
/// `kget queue add`.
fn stall_timeout_arg(value: Option<&str>) -> Result<Option<u64>, BoxError> {
    value
        .map(kget::torrent::selection::parse_duration_secs)
        .transpose()
        .map_err(|e| format!("--torrent-stall-timeout: {e}").into())
}

/// What the terminal shows for an error: its line, and after it what only
/// the command line can say (the message of a torrent that got no data
/// names no option, because the apps show it as it is).
fn error_lines(e: &(dyn Error + 'static)) -> Vec<String> {
    let mut lines = vec![format!("Error: {}", redact_urls_in_text(&e.to_string()))];
    if e.is::<kget::torrent::Stalled>() {
        lines.push(kget::torrent::Stalled::HINT.to_string());
    }
    lines
}

fn main() {
    let code = match real_main() {
        Ok(code) => code,
        Err(e) => {
            if matches!(e.downcast_ref::<KgetError>(), Some(KgetError::Cancelled)) {
                eprintln!("Download cancelled; run the same command again to resume.");
                130
            } else {
                for line in error_lines(e.as_ref()) {
                    eprintln!("{line}");
                }
                1
            }
        }
    };
    std::process::exit(code);
}

/// `kget --remux <FORMAT> <file>`
fn remux(args: &Args, format: &str) -> Result<i32, BoxError> {
    use kget::remuxer::{RemuxOptions, RemuxOutcome, remux_lossless_until};

    if args.url.is_empty() {
        return Err("--remux requires an input file path".into());
    }
    if format.is_empty() || !format.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(format!(
            "Invalid --remux format '{format}': use a file extension like mp4 or mkv"
        )
        .into());
    }
    let input = std::path::Path::new(&args.url);
    let output = match &args.output {
        Some(out) => PathBuf::from(utils::expand_tilde(out)),
        None => input.with_extension(format),
    };
    // ffmpeg chooses the container from the name of the output: a different
    // extension there would win over the format, without a word.
    if let Some(named) = output.extension().map(|e| e.to_string_lossy())
        && !named.eq_ignore_ascii_case(format)
    {
        return Err(format!(
            "--remux {format} and -O '{}' name different formats; use --remux {named} or an output that ends in .{format}",
            output.display()
        )
        .into());
    }
    let options = RemuxOptions {
        target_format: format.to_string(),
        faststart: true,
        overwrite: !args.no_clobber,
    };
    if !args.quiet {
        println!("Remuxing {} -> {}...", input.display(), output.display());
    }
    // Ctrl+C ends ffmpeg and removes what it wrote; without this the signal
    // would end kget first and leave the partial output in a hidden folder.
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let cancel = cancel.clone();
        let _ = ctrlc::set_handler(move || cancel.store(true, Ordering::SeqCst));
    }
    let outcome = match remux_lossless_until(&[input], &output, &options, &cancel) {
        Ok(outcome) => outcome,
        Err(_) if cancel.load(Ordering::SeqCst) => {
            if !args.quiet {
                eprintln!("\nRemux cancelled; nothing was written.");
            }
            return Ok(130);
        }
        Err(e) => return Err(e),
    };
    if !args.quiet {
        match outcome {
            RemuxOutcome::Written => println!("Remux completed: {}", output.display()),
            RemuxOutcome::Kept => {
                println!("File already exists, skipping: {}", output.display());
            }
        }
    }
    Ok(0)
}

/// `kget --preview-zip`; returns the exit code.
fn preview_zip(args: &Args, config: &Config) -> i32 {
    let options = kget::ZipPreviewOptions {
        headers: runner::parse_extra_headers(&args.header),
        timeout_secs: args.timeout,
        ..kget::ZipPreviewOptions::from_config(config)
    };
    match kget::preview_zip(&args.url, &options) {
        Ok(entries) if args.jsonl => {
            println!("{}", kget::zip_preview::zip_preview_json_line(&entries));
            0
        }
        Ok(entries) => {
            kget::zip_preview::print_zip_preview(&entries);
            0
        }
        Err(e) if args.jsonl => {
            kget::events::JsonEvent::Error {
                code: "zip_preview_failed".into(),
                message: redact_urls_in_text(&e.to_string()),
                retryable: false,
            }
            .emit();
            1
        }
        Err(e) => {
            eprintln!("Error: {}", redact_urls_in_text(&e.to_string()));
            1
        }
    }
}

/// `kget --expand-url`; returns the exit code.
fn expand_url(args: &Args, config: &Config) -> Result<i32, BoxError> {
    let dir = utils::expand_tilde(args.output.as_deref().unwrap_or("."));
    let dir = std::path::absolute(dir)?;
    let list = || -> Result<Vec<DownloadJob>, (String, BoxError)> {
        let template = args.job().map_err(|e| ("error".into(), e))?;
        let mut jobs = kget::expand_url_jobs(&args.url, &dir, &template, config)
            .map_err(|e| (e.code().into(), e.into()))?;
        match jobs.as_mut_slice() {
            [only] => single_destination(only, args.output.as_deref())
                .map_err(|e| ("error".into(), e.into()))?,
            _ => runner::check_output_folder(&dir).map_err(|e| ("output_is_a_file".into(), e))?,
        }
        Ok(jobs)
    };
    match list() {
        Ok(jobs) if args.jsonl => {
            kget::events::UrlListEvent::from_jobs(&jobs).emit();
            Ok(0)
        }
        Ok(jobs) => {
            for job in &jobs {
                println!("{}", job.url);
            }
            Ok(0)
        }
        Err((code, e)) if args.jsonl => {
            kget::events::JsonEvent::Error {
                code,
                message: redact_urls_in_text(&e.to_string()),
                retryable: false,
            }
            .emit();
            Ok(1)
        }
        Err((_, e)) => Err(e),
    }
}

/// A pattern that stands for one URL is downloaded like a plain one: `-O` may
/// be the file itself, and an existing file is not a reason for another name.
fn single_destination(job: &mut DownloadJob, output: Option<&str>) -> std::io::Result<()> {
    use kget::Protocol::{Ftp, Http, Sftp, WebDav};
    if !matches!(job.protocol(), Http | WebDav | Ftp | Sftp) {
        return Ok(());
    }
    let path = match (output, &job.output) {
        (Some(o), _) => utils::resolve_output_path(Some(o.into()), &job.url, "download").into(),
        (None, Some(o)) => std::path::Path::new(o).with_file_name(
            utils::get_filename_from_url_or_default(&job.url, "download"),
        ),
        (None, None) => return Ok(()),
    };
    job.output = Some(std::path::absolute(path)?.to_string_lossy().into_owned());
    Ok(())
}

/// Stack for building the clap command (see [`on_parse_stack`]).
const PARSE_STACK: usize = 8 * 1024 * 1024;

/// Run `f` on a thread with [`PARSE_STACK`] bytes of stack and return its
/// result (a panic is re-raised here; the thread failing to start is an
/// error).
///
/// The code clap's derive generates to build the command keeps every
/// argument in its own stack slot in debug builds: `Args`, `QueueAction` and
/// `QueueAddArgs` nest to about 1 MiB, the whole main-thread stack on
/// Windows. Only the build moves; the rest stays on the main thread, where
/// the GUI must run.
fn on_parse_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> std::io::Result<T> {
    let thread = std::thread::Builder::new()
        .name("kget-args".into())
        .stack_size(PARSE_STACK)
        .spawn(f)?;
    Ok(thread
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic)))
}

/// For listings that only print (`--history`, `--rules list`): when stdout
/// is closed early (`kget --history | head`), end quietly as other Unix
/// tools do, instead of panicking on the failed print. Rust ignores SIGPIPE;
/// this restores the default for this process only. Never used by modes
/// that download or serve a socket.
fn quit_quietly_on_a_closed_stdout() {
    #[cfg(unix)]
    // SAFETY: setting a signal disposition to SIG_DFL installs no handler
    // and has no other effect on this process's state.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
}

fn real_main() -> Result<i32, BoxError> {
    kget::privacy::follow_config();
    let args = on_parse_stack(Args::try_parse)?.unwrap_or_else(|e| {
        // It repeats what was typed, a URL with its password included.
        let text = e.render().to_string();
        let clean = redact_urls_in_text(&text);
        if clean == text {
            e.exit();
        }
        eprint!("{clean}");
        std::process::exit(e.exit_code())
    });
    if let Some(Command::Tui(t)) = &args.command {
        // Global flags (`--proxy`, `--limit`…) apply to in-process downloads.
        let mut config = Config::load()?;
        args.overrides().apply(&mut config);
        return launch_tui(config, t);
    }
    if let Some(Command::Update(u)) = &args.command {
        // Global flags (`--proxy`, `--jsonl`) apply to the update too.
        let mut config = Config::load()?;
        args.overrides().apply(&mut config);
        if let Some(app_pid) = u.wait_pid {
            let engine = kget::app_update::EngineArgs {
                app_pid,
                relaunch: u.relaunch,
                installed: u.installed_exe.clone(),
                app: false,
            };
            return Ok(kget::app_update::run_engine(&config, &engine));
        }
        let jsonl = args.jsonl || u.jsonl;
        return Ok(cli::self_update_with(&config, jsonl, u.check, u.yes));
    }
    if let Some(cmd) = &args.command {
        return run_command(cmd);
    }
    let mut config = Config::load()?;

    if args.doctor {
        cli::doctor(&config, args.jsonl);
        return Ok(0);
    }

    if args.check_update {
        args.overrides().apply(&mut config);
        return Ok(cli::check_update(&config, args.jsonl));
    }

    if let Some(cmd) = &args.credentials {
        let parts: Vec<&str> = cmd.iter().map(String::as_str).collect();
        println!("{}", kget::credentials::command(&parts)?);
        return Ok(0);
    }

    if let Some(cmd) = &args.rules {
        let parts: Vec<&str> = cmd.iter().map(String::as_str).collect();
        if matches!(parts.first(), Some(&"list") | Some(&"test")) {
            quit_quietly_on_a_closed_stdout();
        }
        let opts = kget::rules::CommandOptions {
            ai: args.ai,
            apply: args.apply,
        };
        // These commands save config.json: never over a file that does not
        // parse (that would save the defaults and, with a daemon running,
        // hand them to it at once).
        let mut config = Config::load_strict()
            .map_err(|e| format!("{e}; fix it before changing the rules (nothing was changed)"))?;
        let before = serde_json::to_string(&config.rules).ok();
        let enabled_before = config.rules_enabled;
        kget::rules::command(&parts, &mut config, opts)?;
        // add/remove/enable/disable/suggest --apply saved config.json: a
        // running daemon picks the change up without a restart.
        if serde_json::to_string(&config.rules).ok() != before
            || config.rules_enabled != enabled_before
        {
            daemon_cli::notify_config_changed();
        }
        return Ok(0);
    }

    // Not when a window opens: it tells the user itself.
    let in_terminal =
        args.interactive || args.history || !args.url.is_empty() || args.batch.is_some();
    if in_terminal && !args.jsonl && !args.history_json {
        cli::tell_link_secrets_cleaned();
    }

    if args.interactive {
        interactive::interactive_mode();
        return Ok(0);
    }

    if args.list_files {
        if args.url.is_empty() {
            return Err("--list-files needs a magnet link or .torrent file".into());
        }
        args.overrides().apply(&mut config);
        let opts = args.torrent_options()?;
        cli::print_torrent_files(&args.url, &config, &opts.select, args.jsonl)?;
        return Ok(0);
    }

    if let Some(ref format) = args.remux {
        return remux(&args, format.trim_start_matches('.'));
    }

    if args.preview_zip {
        if args.url.is_empty() {
            return Err("--preview-zip requires a URL or file path".into());
        }
        quit_quietly_on_a_closed_stdout();
        args.overrides().apply(&mut config);
        return Ok(preview_zip(&args, &config));
    }

    if args.expand_url {
        if args.url.is_empty() {
            return Err("--expand-url requires a URL".into());
        }
        quit_quietly_on_a_closed_stdout();
        return expand_url(&args, &config);
    }

    // History commands (don't require a URL)
    if args.history {
        quit_quietly_on_a_closed_stdout();
        cli::print_history(
            &args.history_filter().query()?,
            args.history_json,
            args.jsonl,
        )?;
        return Ok(0);
    }

    if let Some(ref scope) = args.history_clear {
        let removed = cli::clear_history(scope)?;
        println!("Removed {} history entries.", removed);
        return Ok(0);
    }

    let wants_cli = !args.url.is_empty()
        || args.batch.is_some()
        || args.ftp
        || args.sftp
        || args.torrent
        || args.metalink
        || args.webdav
        || args.http
        || args.ytdlp;
    let should_start_gui = args.gui || (!wants_cli && !args.save_config);

    if should_start_gui {
        return launch_gui(&args, config);
    }

    // Flags only override the configuration for this run.
    args.overrides().apply(&mut config);
    if args.save_config {
        let path = cli::save_config(&config)?;
        println!("Configuration saved to {}", path.display());
        if !wants_cli {
            return Ok(0);
        }
    }

    run_cli(&args, config)
}

/// CLI mode: one download, or a batch with `--batch`.
fn run_cli(args: &Args, config: Config) -> Result<i32, BoxError> {
    let cancel = Arc::new(AtomicBool::new(false));
    // Whether the current download stops cleanly on Ctrl+C (others exit immediately).
    let cancel_aware = Arc::new(AtomicBool::new(true));
    // `--via-daemon`: the first Ctrl+C only stops following the job, which
    // stays in the daemon (see `download_via_daemon`).
    let detaches = args.via_daemon && args.batch.is_none();
    {
        let c = cancel.clone();
        let aware = cancel_aware.clone();
        let jsonl = args.jsonl;
        let _ = ctrlc::set_handler(move || {
            // Second Ctrl+C, or a protocol that cannot stop cleanly: exit now.
            if c.swap(true, Ordering::SeqCst) || !aware.load(Ordering::SeqCst) {
                // Let a resume-state save in progress finish first.
                kget::config::exit_after_pending_writes(130, std::time::Duration::from_secs(2));
            }
            // Connecting or logging in can take a while to notice the cancel.
            if !jsonl && !detaches {
                eprintln!("\nStopping... partial data is kept (press Ctrl+C again to quit now).");
            }
        });
    }
    let mut ctx = RunContext::new(config).with_cancel(cancel);
    ctx.cancel_aware = Some(cancel_aware);
    // Ask for missing passwords on the terminal (never in --jsonl mode).
    ctx.credential_prompts = true;

    if args.glob && args.via_daemon && args.batch.is_some() {
        return Err("--glob with --via-daemon takes one URL, not a --batch file".into());
    }
    let mut job = args.job()?;
    // Expanded before `--at` waits, so a bad pattern is reported at once.
    let expanded = if args.glob && args.batch.is_none() {
        runner::expand_url_patterns(&job.url)?
    } else {
        Vec::new()
    };
    if let [only] = expanded.as_slice() {
        job.url.clone_from(only);
    }

    if args.via_daemon && args.batch.is_none() {
        let mut job = job;
        job.url = absolute_source(&job.url);
        let urls = if expanded.len() > 1 {
            expanded
        } else {
            vec![job.url.clone()]
        };
        let mut all = daemon_cli::glob_submits(&job, &urls, &std::env::current_dir()?)?;
        if let Some(ref at_time) = args.at {
            // The daemon keeps the schedule, so closing the terminal does not lose it.
            let at = runner::next_start_time(at_time)?;
            for params in &mut all {
                params.scheduled_at = Some(at);
            }
        }
        let output = if args.jsonl {
            daemon_cli::ViaDaemonOutput::Jsonl
        } else if args.quiet {
            daemon_cli::ViaDaemonOutput::Quiet
        } else {
            daemon_cli::ViaDaemonOutput::Text
        };
        return daemon_cli::download_all_via_daemon(&all, output, &ctx.cancel);
    }

    // Scheduled start (applies to both batch and single-URL)
    if let Some(ref at_time) = args.at {
        if args.batch.is_none() && !args.jsonl && !args.quiet {
            runner::next_start_time(at_time)?;
            if daemon_cli::daemon_running() {
                eprintln!(
                    "A KGet daemon is running; add --via-daemon to keep this schedule if the terminal closes."
                );
            }
        }
        runner::wait_until(at_time, args.quiet || args.jsonl)?;
    }

    if let Some(ref batch_file) = args.batch {
        return run_batch(batch_file, args, &job, &ctx);
    }

    if expanded.len() > 1 {
        let output_dir = PathBuf::from(utils::expand_tilde(args.output.as_deref().unwrap_or(".")));
        let (_, failed) =
            runner::run_urls(expanded, &output_dir, args.jobs, &job, &ctx, args.jsonl)?;
        if ctx.cancel.load(Ordering::SeqCst) {
            return Ok(130);
        }
        return Ok(if failed > 0 { 1 } else { 0 });
    }

    match runner::run_job(&job, &ctx, &args.reporter()) {
        Ok(_) => Ok(0),
        Err(e) if matches!(e.downcast_ref::<KgetError>(), Some(KgetError::Cancelled)) => {
            // Plain HTTP and WebDAV start over without -c: say so.
            eprintln!("{}", runner::cancelled_message(&job));
            Ok(130)
        }
        Err(e) => Err(e),
    }
}

fn run_batch(
    batch_file: &str,
    args: &Args,
    template: &DownloadJob,
    ctx: &RunContext,
) -> Result<i32, BoxError> {
    use std::io::Read;

    let content = if batch_file == "-" {
        let mut s = String::new();
        std::io::stdin().read_to_string(&mut s)?;
        s
    } else {
        std::fs::read_to_string(batch_file)
            .map_err(|e| format!("Cannot read batch file '{}': {}", batch_file, e))?
    };

    let mut urls = runner::parse_url_list(&content);
    if args.glob {
        urls = runner::expand_url_list(&urls)?;
    }
    if urls.is_empty() {
        if !args.jsonl {
            println!("Batch file contains no URLs.");
        }
        return Ok(0);
    }

    let output_dir = PathBuf::from(utils::expand_tilde(args.output.as_deref().unwrap_or(".")));
    let (_, failed) = runner::run_urls(urls, &output_dir, args.jobs, template, ctx, args.jsonl)?;
    if ctx.cancel.load(Ordering::SeqCst) {
        return Ok(130);
    }
    Ok(if failed > 0 { 1 } else { 0 })
}

// ============================================================================
// Terminal UI
// ============================================================================

#[cfg(feature = "tui")]
fn launch_tui(config: Config, t: &TuiArgs) -> Result<i32, BoxError> {
    let mode = if t.daemon {
        tui::Mode::Daemon
    } else if t.local {
        tui::Mode::Local
    } else {
        tui::Mode::Auto
    };
    tui::run(config, mode)?;
    Ok(0)
}

#[cfg(not(feature = "tui"))]
fn launch_tui(_config: Config, _t: &TuiArgs) -> Result<i32, BoxError> {
    Err("The terminal UI was not compiled in (rebuild with --features tui)".into())
}

// ============================================================================
// GUI
// ============================================================================

#[cfg(feature = "gui")]
fn launch_gui(_args: &Args, config: Config) -> Result<i32, BoxError> {
    #[cfg(windows)]
    detach_owned_console();

    let result = gui::run(config, None);
    // A rule's command started by the app does not outlive it.
    kget::process::kill_running();
    if let Err(e) = result {
        eprintln!("Failed to launch GUI: {e}");
        return Err("Failed to launch GUI".into());
    }

    Ok(0)
}

#[cfg(not(feature = "gui"))]
fn launch_gui(args: &Args, _config: Config) -> Result<i32, BoxError> {
    if args.gui {
        eprintln!("GUI support was not compiled in. Rebuild with `--features gui` to enable it.");
        return Err("GUI not available (compile with --features gui)".into());
    }
    on_parse_stack(|| Args::command().print_help())??;
    Ok(0)
}

/// Hide the console window when the GUI was started by double-clicking
/// (i.e. this process is the only one attached to the console).
#[cfg(all(feature = "gui", windows))]
fn detach_owned_console() {
    use windows_sys::Win32::System::Console::{FreeConsole, GetConsoleProcessList};
    let mut pids = [0u32; 2];
    // SAFETY: the buffer is valid for 2 entries.
    let n = unsafe { GetConsoleProcessList(pids.as_mut_ptr(), pids.len() as u32) };
    if n == 1 {
        // SAFETY: detaching from our own console has no preconditions.
        unsafe {
            FreeConsole();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The hint of the command line comes after the line of the error, and
    /// only for the error it is about.
    #[test]
    fn the_hint_of_a_stalled_torrent_comes_after_its_error() {
        let stalled: BoxError = Box::new(kget::torrent::Stalled {
            secs: 600,
            has_data: false,
        });
        let lines = error_lines(stalled.as_ref());
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[0].starts_with("Error: No data from any peer for 10 min"));
        assert!(lines[1].contains("--torrent-stall-timeout"));

        let other: BoxError = "no such file".into();
        assert_eq!(error_lines(other.as_ref()), ["Error: no such file"]);
    }

    fn parse(args: &[&str]) -> Args {
        Args::try_parse_from(std::iter::once("kget").chain(args.iter().copied()))
            .unwrap_or_else(|e| panic!("{args:?}: {e}"))
    }

    /// `kget queue add --torrent-stall-timeout` reaches the daemon as the
    /// job's own time; without it the job names none.
    #[test]
    fn queue_add_sends_the_stall_timeout_of_the_job() {
        let magnet = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567";
        let params = |args: &[&str]| {
            let all: Vec<&str> = ["queue", "add"].iter().chain(args).copied().collect();
            match parse(&all).command {
                Some(Command::Queue {
                    action: QueueAction::Add(a),
                }) => a.params(),
                _ => panic!("{all:?}: not queue add"),
            }
        };
        let of = |args: &[&str]| params(args).unwrap()[0].torrent_stall_timeout_secs;
        assert_eq!(of(&[magnet]), None);
        assert_eq!(of(&[magnet, "--torrent-stall-timeout", "2h"]), Some(7200));
        assert_eq!(of(&[magnet, "--torrent-stall-timeout", "0"]), Some(0));
        let bad = params(&[magnet, "--torrent-stall-timeout", "soon"]).unwrap_err();
        assert!(bad.to_string().contains("--torrent-stall-timeout"), "{bad}");
    }

    #[test]
    fn subcommands_coexist_with_the_url_argument() {
        let a = parse(&["https://example.com/a.iso", "-a"]);
        assert!(a.command.is_none() && a.url == "https://example.com/a.iso" && a.advanced);
        assert!(matches!(parse(&["tui"]).command, Some(Command::Tui(_))));
        assert!(matches!(
            parse(&["tui", "--daemon"]).command,
            Some(Command::Tui(TuiArgs { daemon: true, .. }))
        ));
        assert!(matches!(
            parse(&["daemon", "status"]).command,
            Some(Command::Daemon(DaemonArgs {
                action: Some(DaemonAction::Status { .. }),
                ..
            }))
        ));
        assert!(matches!(parse(&["mcp"]).command, Some(Command::Mcp(_))));
        assert!(matches!(
            parse(&[
                "queue",
                "add",
                "hf://org/repo",
                "--include",
                "*.json",
                "--tag",
                "x"
            ])
            .command,
            Some(Command::Queue { .. })
        ));
        assert!(matches!(
            parse(&["native-host"]).command,
            Some(Command::NativeHost(NativeHostArgs { action: None, .. }))
        ));
        // Chrome passes the caller origin, Firefox the manifest path + id.
        assert!(matches!(
            parse(&["native-host", "chrome-extension://abc/"]).command,
            Some(Command::NativeHost(NativeHostArgs { action: None, ref caller })) if caller.len() == 1
        ));
        assert!(matches!(
            parse(&["native-host", "install", "--browser", "firefox"]).command,
            Some(Command::NativeHost(NativeHostArgs {
                action: Some(NativeHostAction::Install { ref browser, .. }),
                ..
            })) if browser == "firefox"
        ));
        assert_eq!(
            parse(&["https://x/y", "--http-version", "1.1"]).http_version,
            Some(kget::http::HttpVersion::Http1Only)
        );
        let h3 = Args::try_parse_from(["kget", "https://x/y", "--http-version", "3"]);
        assert_eq!(h3.is_ok(), kget::http::HttpVersion::http3_available());
        assert!(Args::try_parse_from(["kget", "u", "--http-version", "9"]).is_err());
        // A local file named like a subcommand is still downloadable as ./tui.
        assert_eq!(parse(&["./tui"]).url, "./tui");
    }
}
