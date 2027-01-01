//! yt-dlp integration for downloading video content.
//!
//! Routes YouTube, Vimeo, and other video platform URLs through the `yt-dlp`
//! command-line tool (or `youtube-dl` as a fallback) when available.
//!
//! # Locating yt-dlp
//!
//! GUI apps on macOS start with a minimal `PATH` (`/usr/bin:/bin:…`), so the
//! binary is searched, in order, in:
//!
//! 1. `KGET_YTDLP_PATH` (explicit path, highest priority)
//! 2. `ytdlp_path` in `config.json`
//! 3. every directory of `PATH`
//! 4. on macOS and Linux: `/opt/homebrew/bin`, `/usr/local/bin`,
//!    `/opt/local/bin`, `~/.local/bin` and `~/Library/Python/*/bin`;
//!    on Windows: the folders of winget, Scoop, Chocolatey, pipx and
//!    `pip --user`, because an app that was open during the installation
//!    keeps the old `PATH`
//!
//! The search runs no external process and its result is cached.
//!
//! yt-dlp needs ffmpeg to merge the separate video and audio streams of the
//! best formats. A GUI app's yt-dlp child inherits the same minimal `PATH`
//! and would not find ffmpeg, so KGet looks for ffmpeg in the same places and
//! passes it with `--ffmpeg-location`. Without ffmpeg, it asks for formats
//! that come as one file instead (KGE-45). ffmpeg is searched first in
//! `KGET_FFMPEG_PATH`, then in the folder of the yt-dlp in use (where a
//! Windows yt-dlp.exe finds an ffmpeg.exe next to it), then in the yt-dlp
//! search directories. Like the yt-dlp lookup, the result is cached: a
//! long-running process (the daemon, the GUI, the macOS app) sees an ffmpeg
//! installed after it started only once it is restarted.

use std::collections::VecDeque;
use std::error::Error;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

/// Environment variable with an explicit yt-dlp path (highest priority).
pub const YTDLP_PATH_ENV: &str = "KGET_YTDLP_PATH";

const CANDIDATES: &[&str] = if cfg!(windows) {
    &["yt-dlp.exe", "youtube-dl.exe"]
} else {
    &["yt-dlp", "youtube-dl"]
};

#[cfg(not(windows))]
const FALLBACK_DIRS: &[&str] = &["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"];

/// Known video platform URL patterns.
const VIDEO_HOSTS: &[&str] = &[
    "youtube.com/watch",
    "youtube.com/shorts",
    "youtu.be/",
    "vimeo.com/",
    "dailymotion.com/video",
    "twitch.tv/",
    "twitter.com/i/status",
    "x.com/i/status",
    "instagram.com/reel",
    "instagram.com/p/",
    "tiktok.com/",
    "facebook.com/watch",
    "facebook.com/videos",
    "bilibili.com/video",
    "rumble.com/v",
    "odysee.com/@",
];

/// Returns `true` if the URL points to a known video platform or an HLS
/// playlist (`.m3u8`).
pub fn is_video_url(url: &str) -> bool {
    let lower = url.to_lowercase();
    VIDEO_HOSTS.iter().any(|h| lower.contains(h)) || is_hls_url(&lower)
}

fn is_hls_url(lower: &str) -> bool {
    let path = lower.split(['?', '#']).next().unwrap_or(lower);
    path.starts_with("http") && path.ends_with(".m3u8")
}

fn is_executable(p: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        p.metadata()
            .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        p.is_file()
    }
}

/// Common install locations outside `PATH`.
#[cfg(not(windows))]
fn fallback_dirs() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = FALLBACK_DIRS.iter().map(PathBuf::from).collect();
    if let Some(home) = dirs::home_dir() {
        // pipx / pip --user (Linux and macOS)
        out.push(home.join(".local/bin"));
        // pip --user on macOS: ~/Library/Python/3.x/bin
        out.extend(subdirs(&home.join("Library/Python")).map(|d| d.join("bin")));
    }
    out
}

/// Common install locations outside `PATH`.
#[cfg(windows)]
fn fallback_dirs() -> Vec<PathBuf> {
    windows_fallback_dirs(dirs::home_dir(), |name| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    })
}

/// The Windows install locations, with the home folder and the environment
/// passed in.
///
/// A folder directly under `C:\ProgramData` is never guessed: any user of the
/// computer can create one there and put a program in it. The shared folders
/// of Scoop and Chocolatey count only when their variables name them.
#[cfg(windows)]
fn windows_fallback_dirs(
    home: Option<PathBuf>,
    var: impl Fn(&str) -> Option<PathBuf>,
) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(local) = var("LOCALAPPDATA") {
        let winget = local.join("Microsoft").join("WinGet");
        out.push(winget.join("Links"));
        // Where winget may not create links, the program stays in its package
        // folder: yt-dlp.yt-dlp_*\yt-dlp.exe, yt-dlp.FFmpeg_*\ffmpeg-*\bin.
        for package in subdirs(&winget.join("Packages")) {
            let ours = package
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("yt-dlp."));
            if ours {
                out.extend(subdirs(&package).map(|d| d.join("bin")));
                out.push(package);
            }
        }
    }
    if let Some(files) = var("ProgramFiles") {
        out.push(files.join("WinGet").join("Links"));
    }
    if let Some(scoop) = var("SCOOP").or_else(|| home.as_ref().map(|h| h.join("scoop"))) {
        out.push(scoop.join("shims"));
    }
    if let Some(scoop) = var("SCOOP_GLOBAL") {
        out.push(scoop.join("shims"));
    }
    if let Some(choco) = var("ChocolateyInstall") {
        out.push(choco.join("bin"));
    }
    if let Some(home) = home {
        // pipx
        out.push(home.join(".local").join("bin"));
    }
    if let Some(roaming) = var("APPDATA") {
        // pip --user: %APPDATA%\Python\Python3xx\Scripts
        out.extend(subdirs(&roaming.join("Python")).map(|d| d.join("Scripts")));
    }
    out
}

/// The entries of `dir`; none if it cannot be read.
fn subdirs(dir: &Path) -> impl Iterator<Item = PathBuf> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
}

/// Directories searched, in order: `PATH`, then common install locations.
pub fn ytdlp_search_dirs() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();

    out.extend(fallback_dirs());
    let mut seen = std::collections::HashSet::new();
    out.retain(|d| !d.as_os_str().is_empty() && seen.insert(d.clone()));
    out
}

/// Locate yt-dlp without caching (see the module docs for the search order).
pub fn locate_ytdlp() -> Option<String> {
    let explicit = std::env::var_os(YTDLP_PATH_ENV)
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            crate::config::Config::load()
                .ok()
                .and_then(|c| c.ytdlp_path)
                .filter(|p| !p.trim().is_empty())
                .map(|p| PathBuf::from(crate::utils::expand_tilde(p.trim())))
        });
    if let Some(p) = explicit
        && is_executable(&p)
    {
        return Some(p.to_string_lossy().into_owned());
    }
    find_in_search_dirs(CANDIDATES)
}

/// First executable named one of `names` in [`ytdlp_search_dirs`].
fn find_in_search_dirs(names: &[&str]) -> Option<String> {
    ytdlp_search_dirs().into_iter().find_map(|dir| {
        names
            .iter()
            .map(|name| dir.join(name))
            .find(|c| is_executable(c))
            .map(|c| c.to_string_lossy().into_owned())
    })
}

/// Environment variable with an explicit ffmpeg path (highest priority).
pub const FFMPEG_PATH_ENV: &str = "KGET_FFMPEG_PATH";

/// Locate ffmpeg without caching: `KGET_FFMPEG_PATH`, then the folder of the
/// yt-dlp in use, then the same directories as yt-dlp (`PATH`, then the
/// common install locations).
pub fn locate_ffmpeg() -> Option<String> {
    let explicit = std::env::var_os(FFMPEG_PATH_ENV)
        .filter(|p| !p.is_empty())
        .map(PathBuf::from);
    let ytdlp_dir = locate_ytdlp().and_then(|y| Path::new(&y).parent().map(Path::to_path_buf));
    find_ffmpeg(explicit, ytdlp_dir, ytdlp_search_dirs())
}

/// The ffmpeg lookup itself, with its inputs passed in (see [`locate_ffmpeg`]).
fn find_ffmpeg(
    explicit: Option<PathBuf>,
    ytdlp_dir: Option<PathBuf>,
    search_dirs: Vec<PathBuf>,
) -> Option<String> {
    if let Some(p) = explicit
        && is_executable(&p)
    {
        return Some(p.to_string_lossy().into_owned());
    }
    let name = if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };
    ytdlp_dir
        .into_iter()
        .chain(search_dirs)
        .map(|dir| dir.join(name))
        .find(|c| is_executable(c))
        .map(|c| c.to_string_lossy().into_owned())
}

/// Returns the absolute path of ffmpeg, or `None`.
///
/// The result is cached for the lifetime of the process, so the daemon and
/// the apps notice an ffmpeg installed after they started only once they are
/// restarted.
pub fn ffmpeg_binary() -> Option<String> {
    static CACHE: OnceLock<Option<String>> = OnceLock::new();
    CACHE.get_or_init(locate_ffmpeg).clone()
}

#[cfg(target_os = "macos")]
macro_rules! ffmpeg_install_hint {
    () => {
        "brew install ffmpeg"
    };
}
#[cfg(windows)]
macro_rules! ffmpeg_install_hint {
    () => {
        "winget install ffmpeg, or: scoop install ffmpeg"
    };
}
#[cfg(not(any(target_os = "macos", windows)))]
macro_rules! ffmpeg_install_hint {
    () => {
        "sudo apt install ffmpeg, or your distribution's package manager"
    };
}

/// How to install ffmpeg on this platform.
pub const FFMPEG_INSTALL_HINT: &str = ffmpeg_install_hint!();

/// Shown when ffmpeg is missing: what changes and how to fix it.
pub const FFMPEG_MISSING_NOTE: &str = concat!(
    "ffmpeg not found: downloading a format that comes as one file, which may be lower quality. ",
    "For the best quality, install ffmpeg (",
    ffmpeg_install_hint!(),
    ") and restart KGet."
);

/// Returns the absolute path of yt-dlp (or youtube-dl), or `None`.
///
/// The result is cached for the lifetime of the process.
pub fn ytdlp_binary() -> Option<String> {
    static CACHE: OnceLock<Option<String>> = OnceLock::new();
    CACHE.get_or_init(locate_ytdlp).clone()
}

/// How to install yt-dlp on this platform.
pub const YTDLP_INSTALL_HINT: &str = if cfg!(windows) {
    "winget install yt-dlp.yt-dlp, or: scoop install yt-dlp"
} else if cfg!(target_os = "macos") {
    "brew install yt-dlp, or: pipx install yt-dlp"
} else {
    "pipx install yt-dlp, or your distribution's package manager"
};

/// Error message listing the searched locations and how to fix it.
pub fn ytdlp_not_found_message() -> String {
    let (searched, example) = if cfg!(windows) {
        (
            " the folders of winget, Scoop, Chocolatey, pipx and pip",
            r"C:\path\to\yt-dlp.exe",
        )
    } else {
        (
            ": /opt/homebrew/bin, /usr/local/bin, /opt/local/bin, ~/.local/bin",
            "/path/to/yt-dlp",
        )
    };
    format!(
        "yt-dlp not found. Searched PATH and{searched}\n\
         Install with: {YTDLP_INSTALL_HINT}\n\
         Or set {YTDLP_PATH_ENV}={example}\n\
         If KGet was already open, restart it afterwards."
    )
}

/// Returns `true` if yt-dlp or youtube-dl is available in PATH.
pub fn ytdlp_available() -> bool {
    ytdlp_binary().is_some()
}

/// Quality preset for video downloads.
///
/// Passed to yt-dlp via `-f <format>`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum VideoQuality {
    #[default]
    Best,
    P1080,
    P720,
    P480,
    P360,
    AudioOnly,
    Custom(String),
}

impl std::str::FromStr for VideoQuality {
    type Err = std::convert::Infallible;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(match s {
            "1080p" | "1080" => VideoQuality::P1080,
            "720p" | "720" => VideoQuality::P720,
            "480p" | "480" => VideoQuality::P480,
            "360p" | "360" => VideoQuality::P360,
            "audio" => VideoQuality::AudioOnly,
            "best" | "" => VideoQuality::Best,
            other => VideoQuality::Custom(other.to_string()),
        })
    }
}

/// Serialized as its preset name (`"best"`, `"720p"`, `"audio"`, …).
impl serde::Serialize for VideoQuality {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> serde::Deserialize<'de> for VideoQuality {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Ok(VideoQuality::parse(&s))
    }
}

impl VideoQuality {
    /// Parse a quality name (`best`, `1080p`, `720p`, `480p`, `360p`, `audio`,
    /// or a raw yt-dlp format string).
    pub fn parse(s: &str) -> Self {
        s.parse().unwrap_or_default()
    }

    /// The preset name accepted by [`VideoQuality::parse`] (`best`, `720p`,
    /// `audio`, … or the raw format string).
    pub fn as_str(&self) -> &str {
        match self {
            VideoQuality::Best => "best",
            VideoQuality::P1080 => "1080p",
            VideoQuality::P720 => "720p",
            VideoQuality::P480 => "480p",
            VideoQuality::P360 => "360p",
            VideoQuality::AudioOnly => "audio",
            VideoQuality::Custom(f) => f,
        }
    }

    pub fn yt_dlp_format(&self) -> &str {
        match self {
            VideoQuality::Best => "bestvideo+bestaudio/best",
            VideoQuality::P1080 => "bestvideo[height<=1080]+bestaudio/best[height<=1080]/best",
            VideoQuality::P720 => "bestvideo[height<=720]+bestaudio/best[height<=720]/best",
            VideoQuality::P480 => "bestvideo[height<=480]+bestaudio/best[height<=480]/best",
            VideoQuality::P360 => "bestvideo[height<=360]+bestaudio/best[height<=360]/best",
            VideoQuality::AudioOnly => "bestaudio/best",
            VideoQuality::Custom(f) => f,
        }
    }

    /// The yt-dlp format to use when ffmpeg is missing: one that comes as a
    /// single file, so nothing has to be merged. A custom format is kept.
    pub fn yt_dlp_format_without_ffmpeg(&self) -> &str {
        match self {
            VideoQuality::Best => "best",
            VideoQuality::P1080 => "best[height<=1080]/best",
            VideoQuality::P720 => "best[height<=720]/best",
            VideoQuality::P480 => "best[height<=480]/best",
            VideoQuality::P360 => "best[height<=360]/best",
            VideoQuality::AudioOnly => "bestaudio[ext=m4a]/bestaudio",
            VideoQuality::Custom(f) => f,
        }
    }
}

/// Progress reported by yt-dlp.
#[derive(Debug, Clone, PartialEq)]
pub struct VideoProgress {
    /// 0.0 – 100.0
    pub percent: f64,
    /// Speed as printed by yt-dlp (e.g. `3.20MiB/s`)
    pub speed: String,
    /// ETA as printed by yt-dlp (e.g. `00:31`)
    pub eta: String,
}

/// Event emitted while yt-dlp runs.
#[derive(Debug, Clone, PartialEq)]
pub enum VideoEvent {
    /// Download progress
    Progress(VideoProgress),
    /// Any other line printed by yt-dlp
    Log(String),
    /// Final file path, after merging / post-processing
    Saved(String),
}

/// Parse one stdout line produced with KGet's `--progress-template` / `--print`.
pub fn parse_ytdlp_line(line: &str) -> VideoEvent {
    if let Some(rest) = line.strip_prefix("KGETPROG ") {
        let mut it = rest.split('|');
        let percent = it
            .next()
            .unwrap_or("")
            .trim()
            .trim_end_matches('%')
            .trim()
            .parse()
            .unwrap_or(0.0);
        return VideoEvent::Progress(VideoProgress {
            percent,
            speed: it.next().unwrap_or("").trim().to_string(),
            eta: it.next().unwrap_or("").trim().to_string(),
        });
    }
    if let Some(path) = line.strip_prefix("KGETSAVED ") {
        return VideoEvent::Saved(path.trim().to_string());
    }
    VideoEvent::Log(line.to_string())
}

/// How long yt-dlp and its ffmpeg have to stop by themselves when a download
/// is cancelled, before they are stopped at once.
const STOP_GRACE: std::time::Duration = std::time::Duration::from_secs(5);

/// The name of the file: the title, and for a live stream the field that
/// [`live_name`] makes.
const OUTPUT_TEMPLATE: &str = "%(kget_name,title)s.%(ext)s";

/// The `--parse-metadata` argument that, for a live stream alone, sets the
/// field `kget_name` to the title with the date and time `now`, to the second.
///
/// yt-dlp puts the date and the minute in the title of a live stream, and
/// takes a file that already has the name for the whole video: a stream that
/// was paused and recorded again in the same minute ended as complete, with
/// the first recording alone. With the second, each recording has a file of
/// its own. The whole date and time come from this one reading of the clock
/// (the plain title is `fulltitle`): a minute from yt-dlp and a second read
/// later could name two recordings alike at the turn of a minute.
fn live_name(now: chrono::DateTime<chrono::Local>) -> String {
    let stamp = now.format("%Y-%m-%d %H_%M_%S");
    format!("%(is_live&live|)s%(fulltitle)s {stamp}:(?s)^live(?P<kget_name>.+)$")
}

/// The name of the file for `url`.
///
/// yt-dlp takes the title of an HLS stream from the name of its playlist,
/// which is `index.m3u8` or `master.m3u8` on most sites. Two streams in one
/// folder then had one name: the second was taken for the first, or continued
/// its `.part`. A part of the link's hash keeps them apart, and the same link
/// still continues its own download.
fn output_template(url: &str) -> String {
    use sha2::Digest as _;
    if !is_hls_url(&url.to_lowercase()) {
        return OUTPUT_TEMPLATE.to_string();
    }
    let hash = hex::encode(sha2::Sha256::digest(url.as_bytes()));
    OUTPUT_TEMPLATE.replace(".%(ext)s", &format!(" [{}].%(ext)s", &hash[..8]))
}

/// Options of [`download_video_with_options`].
///
/// Build it with `..Default::default()`, so that fields added in future
/// versions do not break your code.
#[derive(Clone, Default)]
pub struct VideoOptions {
    /// Setting it to `true` stops yt-dlp, with the ffmpeg it started
    pub cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    /// Proxy for every request of yt-dlp
    pub proxy: crate::config::ProxyConfig,
    /// Extra HTTP headers. yt-dlp sends them to every host that the video
    /// uses, except `Cookie`, which stays with the host of the link.
    pub headers: Vec<(String, String)>,
}

/// Quote `value` for a yt-dlp configuration file, which is split like a
/// line of a POSIX shell.
fn quoted(value: &str) -> String {
    format!("'{}'", value.replace('\'', r#"'"'"'"#))
}

/// The options that may hold a secret, as a yt-dlp configuration. It goes to
/// the standard input of yt-dlp: any program of the computer can read a
/// command line. Empty when there is nothing to say.
fn private_config(
    proxy: Option<&url::Url>,
    headers: &[(String, String)],
) -> Result<String, String> {
    let mut config = String::new();
    if let Some(proxy) = proxy {
        config += &format!("--proxy {}\n", quoted(proxy.as_str()));
    }
    for (name, value) in headers {
        // Also what keeps a line break out of the configuration.
        if reqwest::header::HeaderName::from_bytes(name.as_bytes()).is_err()
            || reqwest::header::HeaderValue::from_str(value).is_err()
        {
            return Err(format!("The header {name:?} is not valid in HTTP"));
        }
        config += &format!("--add-headers {}\n", quoted(&format!("{name}:{value}")));
    }
    Ok(config)
}

/// Download a video URL using yt-dlp and return the path of the saved file.
///
/// stdout is parsed into [`VideoEvent`]s; stderr is drained on a separate
/// thread (so yt-dlp can never block on a full pipe) and its last error line
/// is included in the returned error.
///
/// yt-dlp runs in a process group of its own (a Job Object on Windows), so a
/// Ctrl+C in the terminal does not reach it: a program that wants to stop it
/// uses [`download_video_with_cancel`].
pub fn download_video<F>(
    url: &str,
    output_dir: &str,
    quality: &VideoQuality,
    on_event: F,
) -> Result<String, Box<dyn Error + Send + Sync>>
where
    F: Fn(VideoEvent) + Send + Sync,
{
    download_video_with_cancel(url, output_dir, quality, None, on_event)
}

/// Like [`download_video`]; setting `cancel` to `true` stops yt-dlp, with
/// the ffmpeg it started, and returns [`KgetError::Cancelled`](crate::KgetError::Cancelled).
///
/// It uses no proxy of KGet: see [`download_video_with_options`].
pub fn download_video_with_cancel<F>(
    url: &str,
    output_dir: &str,
    quality: &VideoQuality,
    cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    on_event: F,
) -> Result<String, Box<dyn Error + Send + Sync>>
where
    F: Fn(VideoEvent) + Send + Sync,
{
    let options = VideoOptions {
        cancel,
        ..Default::default()
    };
    download_video_with_options(url, output_dir, quality, options, on_event)
}

/// Like [`download_video`], with a proxy, extra HTTP headers and a way to
/// stop it (then the error is [`KgetError::Cancelled`](crate::KgetError::Cancelled)).
///
/// The proxy and the headers are not in the command line of yt-dlp. For a live
/// stream, yt-dlp itself puts the headers in the one of ffmpeg.
///
/// ffmpeg, which records live streams, only knows `http://` proxies and
/// connects directly with any other: a live stream is an error then.
pub fn download_video_with_options<F>(
    url: &str,
    output_dir: &str,
    quality: &VideoQuality,
    options: VideoOptions,
    on_event: F,
) -> Result<String, Box<dyn Error + Send + Sync>>
where
    F: Fn(VideoEvent) + Send + Sync,
{
    use std::sync::atomic::Ordering;
    let cancel = options.cancel;
    let proxy = crate::http::proxy_url(&options.proxy)?;
    let private = private_config(proxy.as_ref(), &options.headers)?;
    let no_live = proxy.is_some_and(|p| p.scheme() != "http");
    let bin = ytdlp_binary().ok_or_else(ytdlp_not_found_message)?;
    let output_dir = crate::utils::expand_tilde(output_dir);
    std::fs::create_dir_all(&output_dir)?;
    let template = Path::new(&output_dir).join(output_template(url));

    let ffmpeg = ffmpeg_binary();
    let format = if ffmpeg.is_some() {
        quality.yt_dlp_format()
    } else {
        on_event(VideoEvent::Log(FFMPEG_MISSING_NOTE.to_string()));
        quality.yt_dlp_format_without_ffmpeg()
    };

    let mut cmd = Command::new(&bin);
    cmd.arg("-f")
        .arg(format)
        .arg("--parse-metadata")
        .arg(live_name(chrono::Local::now()))
        .arg("-o")
        .arg(&template)
        .arg("--no-playlist")
        .arg("--newline")
        .arg("--progress")
        // Easy-to-parse progress line, independent of language or version
        .arg("--progress-template")
        .arg("download:KGETPROG %(progress._percent_str)s|%(progress._speed_str)s|%(progress._eta_str)s")
        // Final path, printed after merging/post-processing
        .arg("--print")
        .arg("after_move:KGETSAVED %(filepath)s");
    if let Some(ffmpeg) = &ffmpeg {
        cmd.arg("--ffmpeg-location").arg(ffmpeg);
        if *quality == VideoQuality::AudioOnly {
            cmd.arg("-x").arg("--audio-format").arg("m4a");
        } else {
            cmd.arg("--merge-output-format").arg("mp4");
        }
    }
    if is_hls_url(&url.to_lowercase()) {
        // By default a missing segment is skipped and reported as success
        cmd.arg("--abort-on-unavailable-fragments");
    }
    if no_live {
        // Several filters are alternatives: one of the user's would let a
        // live stream through.
        cmd.args(["--no-match-filters", "--match-filters", "!is_live"]);
    }
    if !private.is_empty() {
        cmd.args(["--config-locations", "-"]);
    }
    // "--" keeps a URL starting with "-" from being read as a flag
    cmd.arg("--")
        .arg(url)
        .stdin(if private.is_empty() {
            Stdio::null()
        } else {
            Stdio::piped()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    // In a tree of its own: yt-dlp downloads some videos through ffmpeg (a
    // live stream, for one), and that ffmpeg holds the same output pipes.
    let (mut child, started) =
        crate::process::spawn(&mut cmd).map_err(|e| format!("Failed to start {bin}: {e}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        // On a thread: with many headers the pipe can fill up. An error means
        // that yt-dlp ended, and its own output says why.
        std::thread::spawn(move || stdin.write_all(private.as_bytes()));
    }

    let stderr = child.stderr.take().ok_or("yt-dlp stderr unavailable")?;
    // Each is set when that output ended: nothing that holds it is left.
    let out_done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let err_done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let ended = err_done.clone();
    let stderr_tail = std::thread::spawn(move || {
        let mut tail = VecDeque::with_capacity(20);
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if tail.len() == 20 {
                tail.pop_front();
            }
            tail.push_back(line);
        }
        ended.store(true, Ordering::Relaxed);
        tail.into_iter().collect::<Vec<_>>().join("\n")
    });

    let stdout = child.stdout.take();
    // Stop yt-dlp, with the ffmpeg it started, when the download is cancelled
    // (Ctrl+C, Pause in the app). Stopping yt-dlp alone left ffmpeg
    // downloading, and the reading below waited for it to end.
    let child = std::sync::Arc::new(std::sync::Mutex::new(child));
    // Kept until the end also when nothing can cancel: KGet stops it when
    // it quits (`process::kill_running`).
    let started = std::sync::Arc::new(started);
    let watcher = cancel.clone().map(|cancel| {
        let (out_done, err_done) = (out_done.clone(), err_done.clone());
        let (child, started) = (child.clone(), started.clone());
        std::thread::spawn(move || {
            let is = |flag: &std::sync::atomic::AtomicBool| flag.load(Ordering::Relaxed);
            while !is(&out_done) && !is(&cancel) {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            if !is(&cancel) {
                return;
            }
            // First as Ctrl+C in a terminal does, so that ffmpeg closes its
            // file: for as long as one of the outputs is held by somebody.
            if started.interrupt() {
                let asked = std::time::Instant::now();
                while !(is(&out_done) && is(&err_done)) && asked.elapsed() < STOP_GRACE {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
            }
            // Then at once, always: a program that holds neither output may
            // be left, and one that ignored the request. yt-dlp is only
            // waited for after this thread ends, so the tree is still its own.
            started.kill();
            // Where the tree could not be made, yt-dlp at least.
            let _ = crate::guard::lock(&child).kill();
        })
    });

    let mut saved: Option<String> = None;
    if let Some(stdout) = stdout {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            let ev = parse_ytdlp_line(&line);
            if let VideoEvent::Saved(p) = &ev {
                saved = Some(p.clone());
            }
            on_event(ev);
        }
    }
    // After the watcher: once yt-dlp is waited for, the number of its tree
    // can belong to another program.
    out_done.store(true, Ordering::Relaxed);
    if let Some(w) = watcher {
        let _ = w.join();
    }
    let status = crate::guard::lock(&child)
        .wait()
        .map_err(|e| format!("yt-dlp process error: {e}"))?;
    drop(started);
    let err_tail = stderr_tail.join().unwrap_or_default();
    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err(Box::new(crate::KgetError::Cancelled));
    }
    if !status.success() {
        let last = err_tail
            .lines()
            .rev()
            .find(|l| l.contains("ERROR"))
            .or_else(|| err_tail.lines().last())
            .unwrap_or("");
        return Err(format!(
            "yt-dlp failed (exit {}): {}",
            status.code().unwrap_or(-1),
            last.trim()
        )
        .into());
    }
    if saved.is_none() && no_live {
        // The filter above leaves no message in the output.
        return Err(
            "yt-dlp downloaded nothing. A live stream can only be recorded through an \
             http:// proxy: ffmpeg would ignore the configured one and connect directly"
                .into(),
        );
    }
    let saved = saved.ok_or("yt-dlp finished but did not report the output file")?;
    // yt-dlp reports the merged name even when the merge did not happen.
    if !Path::new(&saved).is_file() {
        let hint = if ffmpeg.is_none() {
            format!(" (ffmpeg was not found; install it: {FFMPEG_INSTALL_HINT})")
        } else {
            String::new()
        };
        return Err(format!("yt-dlp reported {saved}, but that file does not exist{hint}").into());
    }
    Ok(saved)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `index.m3u8` of two sites are two files, and the same link is always
    /// the same one. Other videos keep the name they had.
    #[test]
    fn the_name_of_an_hls_stream_depends_on_its_link() {
        let a = output_template("https://a.example/1/index.m3u8?t=1");
        assert_eq!(a, output_template("https://a.example/1/index.m3u8?t=1"));
        for other in [
            "https://a.example/2/index.m3u8?t=1",
            "https://a.example/1/index.m3u8?t=2",
            // A path can differ by its case alone.
            "https://a.example/1/INDEX.m3u8?t=1",
        ] {
            assert_ne!(a, output_template(other), "{other}");
        }
        let (title, rest) = a.split_once(" [").unwrap();
        assert_eq!(title, "%(kget_name,title)s");
        let (hash, ext) = rest.split_once(']').unwrap();
        assert_eq!((hash.len(), ext), (8, ".%(ext)s"));
        assert!(hash.bytes().all(|b| b.is_ascii_hexdigit()), "{hash}");
        assert_eq!(output_template("https://youtu.be/x"), OUTPUT_TEMPLATE);
    }

    #[test]
    fn the_private_configuration_is_quoted_and_checked() {
        let header = |n: &str, v: &str| [(n.to_string(), v.to_string())];
        assert_eq!(private_config(None, &[]).unwrap(), "");
        let proxy = url::Url::parse("socks5h://u:p%27w@h:1").unwrap();
        assert_eq!(
            private_config(Some(&proxy), &header("X-A", r#"it's # "b" \"#)).unwrap(),
            "--proxy 'socks5h://u:p%27w@h:1'\n--add-headers 'X-A:it'\"'\"'s # \"b\" \\'\n"
        );
        // A line break would be an option of its own. The value is a secret.
        for (name, value) in [
            ("A", "secret\n--exec x"),
            ("A\nB", "secret"),
            ("", "secret"),
        ] {
            let error = private_config(None, &header(name, value)).unwrap_err();
            assert!(!error.contains("secret"), "{error}");
        }
    }

    /// The date and time of a live recording's name are one reading of
    /// the clock: the minute cannot be of one moment and the second of
    /// another, which named two recordings alike at the turn of a minute.
    #[test]
    fn the_name_of_a_live_recording_is_one_reading_of_the_clock() {
        use chrono::TimeZone;
        let at = |h, m, s| {
            chrono::Local
                .with_ymd_and_hms(2026, 12, 31, h, m, s)
                .unwrap()
        };
        let name = live_name(at(17, 21, 59));
        let (from, to) = name.split_once(':').unwrap();
        assert_eq!(from, "%(is_live&live|)s%(fulltitle)s 2026-12-31 17_21_59");
        assert_eq!(to, "(?s)^live(?P<kget_name>.+)$");
        // A second later, in the next minute, and a minute earlier.
        assert!(live_name(at(17, 22, 0)).contains(" 2026-12-31 17_22_00:"));
        assert_ne!(live_name(at(17, 21, 0)), live_name(at(17, 22, 0)));
        // The minute that yt-dlp puts in the title is not in the name.
        assert!(!OUTPUT_TEMPLATE.contains("%(title)s%("));
        assert!(OUTPUT_TEMPLATE.starts_with("%(kget_name,title)s"));
    }

    #[test]
    fn parses_progress_and_saved_lines() {
        assert_eq!(
            parse_ytdlp_line("KGETPROG  42.3%|3.20MiB/s|00:31"),
            VideoEvent::Progress(VideoProgress {
                percent: 42.3,
                speed: "3.20MiB/s".into(),
                eta: "00:31".into(),
            })
        );
        assert_eq!(
            parse_ytdlp_line("KGETSAVED /tmp/My Video.mp4"),
            VideoEvent::Saved("/tmp/My Video.mp4".into())
        );
        assert_eq!(
            parse_ytdlp_line("[info] x"),
            VideoEvent::Log("[info] x".into())
        );
    }

    /// An executable file named like ffmpeg on this platform, in `dir`.
    fn fake_ffmpeg(dir: &Path) -> PathBuf {
        let p = dir.join(if cfg!(windows) {
            "ffmpeg.exe"
        } else {
            "ffmpeg"
        });
        std::fs::write(&p, "#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        p
    }

    #[test]
    fn ffmpeg_lookup_order() {
        let explicit_dir = tempfile::tempdir().unwrap();
        let ytdlp_dir = tempfile::tempdir().unwrap();
        let path_dir = tempfile::tempdir().unwrap();
        let explicit = explicit_dir.path().join("my-ffmpeg");
        std::fs::rename(fake_ffmpeg(explicit_dir.path()), &explicit).unwrap();
        let next_to_ytdlp = fake_ffmpeg(ytdlp_dir.path());
        let in_path = fake_ffmpeg(path_dir.path());
        let s = |p: &Path| Some(p.to_string_lossy().into_owned());
        let dirs = || vec![path_dir.path().to_path_buf()];

        // KGET_FFMPEG_PATH wins.
        assert_eq!(
            find_ffmpeg(
                Some(explicit.clone()),
                Some(ytdlp_dir.path().into()),
                dirs()
            ),
            s(&explicit)
        );
        // Then the folder of yt-dlp, before PATH (yt-dlp.exe and ffmpeg.exe
        // side by side outside PATH on Windows).
        let missing = explicit_dir.path().join("nothing-here");
        assert_eq!(
            find_ffmpeg(Some(missing), Some(ytdlp_dir.path().into()), dirs()),
            s(&next_to_ytdlp)
        );
        assert_eq!(find_ffmpeg(None, None, dirs()), s(&in_path));
        assert_eq!(find_ffmpeg(None, None, vec![]), None);
    }

    #[test]
    fn ffmpeg_note_names_the_install_hint() {
        assert!(FFMPEG_MISSING_NOTE.contains(FFMPEG_INSTALL_HINT));
        assert_eq!(
            FFMPEG_INSTALL_HINT.contains("brew"),
            cfg!(target_os = "macos")
        );
        assert_eq!(FFMPEG_INSTALL_HINT.contains("winget"), cfg!(windows));
    }

    #[test]
    fn ytdlp_message_fits_the_platform() {
        let msg = ytdlp_not_found_message();
        assert!(msg.contains(YTDLP_INSTALL_HINT), "{msg}");
        assert!(msg.contains(YTDLP_PATH_ENV), "{msg}");
        assert_eq!(msg.contains("winget"), cfg!(windows), "{msg}");
        assert_eq!(msg.contains("/opt/homebrew"), !cfg!(windows), "{msg}");
        assert_eq!(msg.contains("brew install"), cfg!(target_os = "macos"));
    }

    #[cfg(windows)]
    #[test]
    fn windows_install_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let t = tmp.path();
        let packages = t.join(r"local\Microsoft\WinGet\Packages");
        let ytdlp = packages.join("yt-dlp.yt-dlp_Source");
        let ffmpeg = packages.join(r"yt-dlp.FFmpeg_Source\ffmpeg-n8\bin");
        let other = packages.join("Other.Tool_Source");
        let pip = t.join(r"roaming\Python\Python313\Scripts");
        for d in [&ytdlp, &ffmpeg, &other, &pip] {
            std::fs::create_dir_all(d).unwrap();
        }
        let base = |name: &str| match name {
            "LOCALAPPDATA" => Some(t.join("local")),
            "APPDATA" => Some(t.join("roaming")),
            "ProgramFiles" => Some(t.join("files")),
            "ProgramData" => Some(t.join("data")),
            _ => None,
        };
        let home = t.join("home");

        let dirs = windows_fallback_dirs(Some(home.clone()), base);
        for d in [
            t.join(r"local\Microsoft\WinGet\Links"),
            ytdlp,
            ffmpeg,
            t.join(r"files\WinGet\Links"),
            home.join(r"scoop\shims"),
            home.join(r".local\bin"),
            pip,
        ] {
            assert!(dirs.contains(&d), "{d:?} missing in {dirs:?}");
        }
        assert!(!dirs.contains(&other), "{dirs:?}");
        // Any user can create folders in ProgramData: nothing is guessed there.
        assert!(!dirs.iter().any(|d| d.starts_with(t.join("data"))));

        // The variables of Scoop and Chocolatey say where they are.
        let dirs = windows_fallback_dirs(Some(home.clone()), |name| match name {
            "SCOOP" => Some(t.join("my-scoop")),
            "SCOOP_GLOBAL" => Some(t.join("all-scoop")),
            "ChocolateyInstall" => Some(t.join("choco")),
            _ => base(name),
        });
        for d in [r"my-scoop\shims", r"all-scoop\shims", r"choco\bin"] {
            assert!(dirs.contains(&t.join(d)), "{d} missing in {dirs:?}");
        }
        assert!(!dirs.contains(&home.join(r"scoop\shims")));

        assert!(windows_fallback_dirs(None, |_| None).is_empty());
    }

    #[test]
    fn formats_without_ffmpeg_need_no_merge() {
        for q in [
            VideoQuality::Best,
            VideoQuality::P1080,
            VideoQuality::P720,
            VideoQuality::P480,
            VideoQuality::P360,
            VideoQuality::AudioOnly,
        ] {
            assert!(!q.yt_dlp_format_without_ffmpeg().contains('+'), "{q:?}");
        }
        let custom = VideoQuality::Custom("bv*+ba".into());
        assert_eq!(custom.yt_dlp_format_without_ffmpeg(), "bv*+ba");
    }

    #[test]
    fn quality_from_str() {
        assert_eq!(VideoQuality::parse("720p"), VideoQuality::P720);
        assert_eq!(VideoQuality::parse(""), VideoQuality::Best);
    }
}
