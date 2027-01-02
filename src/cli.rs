//! Terminal helpers shared by the `kget` command line and interactive mode.
//!
//! Per-run configuration overrides (`--proxy`, `--limit`, torrent flags),
//! `--save-config`, `--doctor`, and the history commands live here so the binary only parses
//! arguments and launches modes.

use crate::config::{Config, ProxyType};
use crate::queue::{DownloadHistory, EntryStatus, HistoryEntry, HistoryQuery};
use crate::utils;
use crate::ytdlp::ytdlp_binary;

type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// Settings given on the command line that override the saved
/// configuration for one run (never persisted unless the caller saves).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConfigOverrides {
    /// Proxy URL (enables the proxy)
    pub proxy: Option<String>,
    /// Proxy user name
    pub proxy_user: Option<String>,
    /// Proxy password
    pub proxy_pass: Option<String>,
    /// Proxy type (`http`, `https`, `socks5`); inferred from the URL when omitted
    pub proxy_type: Option<String>,
    /// Speed limit in bytes/second (0 = unlimited)
    pub speed_limit: Option<u64>,
    /// Enable torrent support
    pub torrent: bool,
    /// Maximum number of torrent peers
    pub max_peers: Option<usize>,
    /// Maximum number of torrent seeds
    pub max_seeds: Option<usize>,
    /// Torrent listening port
    pub torrent_port: Option<u16>,
    /// Disable DHT
    pub no_dht: bool,
    /// Do not send an origin `Referer` with HTTP downloads
    pub no_auto_referer: bool,
}

impl ConfigOverrides {
    /// Apply the overrides to `config`.
    pub fn apply(&self, config: &mut Config) {
        if let Some(url) = &self.proxy {
            config.proxy.enabled = true;
            config.proxy.url = Some(url.clone());
            config.proxy.proxy_type = match self.proxy_type.as_deref() {
                Some(t) => ProxyType::parse(t),
                None => ProxyType::from_url(url),
            };
        } else if let Some(t) = self.proxy_type.as_deref() {
            config.proxy.proxy_type = ProxyType::parse(t);
        }
        if let Some(u) = &self.proxy_user {
            config.proxy.username = Some(u.clone());
        }
        if let Some(p) = &self.proxy_pass {
            config.proxy.password = Some(p.clone());
        }
        if let Some(l) = self.speed_limit {
            config.optimization.speed_limit = (l > 0).then_some(l);
        }
        if self.torrent {
            config.torrent.enabled = true;
        }
        if let Some(v) = self.max_peers {
            config.torrent.set_peer_limit(v);
        }
        if let Some(v) = self.max_seeds {
            config.torrent.max_seeds = v;
        }
        if let Some(v) = self.torrent_port {
            config.torrent.port = Some(v);
        }
        if self.no_dht {
            config.torrent.dht_enabled = false;
        }
        if self.no_auto_referer {
            config.optimization.auto_referer = false;
        }
    }

    /// A copy of `config` with the overrides applied.
    pub fn applied_to(&self, config: &Config) -> Config {
        let mut config = config.clone();
        self.apply(&mut config);
        config
    }
}

/// What `kget --doctor` found, printed as text or, with `--jsonl`, as one
/// `{"v":1,"event":"doctor",…}` line.
#[derive(Debug, Clone, serde::Serialize)]
pub struct DoctorReport {
    /// This build's version
    pub version: String,
    /// `std::env::consts::OS`
    pub os: String,
    /// `std::env::consts::ARCH`
    pub arch: String,
    /// Directory of `config.json` and `history.db`
    pub config_dir: Option<String>,
    /// Why the config directory is unavailable
    pub config_error: Option<String>,
    /// The `PATH` KGet searches for helpers
    pub path: String,
    /// yt-dlp binary, `None` when not found
    pub ytdlp: Option<String>,
    /// ffmpeg binary, which yt-dlp uses to merge video and audio
    pub ffmpeg: Option<String>,
    /// Extraction helpers (`unzip`, `tar`, `7z`), `None` when missing
    pub tools: Vec<DoctorTool>,
    /// Compile-time features
    pub features: DoctorFeatures,
    /// System keychain state
    pub keychain: String,
    /// Hugging Face token state
    pub hf_auth: String,
    /// Hugging Face hub cache
    pub hf_cache: String,
    /// Ollama models directory
    pub ollama: String,
    /// Proxy URL, `None` when disabled
    pub proxy: Option<String>,
    /// Speed limit in bytes per second, `None` when unlimited
    pub speed_limit: Option<u64>,
    /// Connections per turbo download
    pub connections: usize,
    /// Smart rules
    pub rules: DoctorRules,
    /// Latest release, or why it could not be checked
    pub update: DoctorUpdate,
    /// Bandwidth profiles and metered mode
    pub bandwidth: DoctorBandwidth,
    /// The running daemon, if any
    pub daemon: DoctorDaemon,
}

/// One extraction helper.
#[derive(Debug, Clone, serde::Serialize)]
pub struct DoctorTool {
    pub name: String,
    pub path: Option<String>,
}

/// Compile-time features.
#[derive(Debug, Clone, serde::Serialize)]
pub struct DoctorFeatures {
    pub gui: bool,
    pub torrent_native: bool,
    pub torrent_transmission: bool,
    pub keychain: bool,
}

/// Smart rules: whether organizing is on, and the rules with a command.
#[derive(Debug, Clone, serde::Serialize)]
pub struct DoctorRules {
    pub organizing: bool,
    pub count: usize,
    pub commands: Vec<DoctorRuleCommand>,
}

/// A rule that runs a command after its downloads. Only the program and
/// the number of arguments: an argument may carry a token (a webhook URL),
/// and the report is meant to be pasted into bug reports.
#[derive(Debug, Clone, serde::Serialize)]
pub struct DoctorRuleCommand {
    pub rule: String,
    pub enabled: bool,
    pub program: String,
    pub arguments: usize,
    /// Why the program cannot start, if it cannot
    pub problem: Option<String>,
}

/// The update check.
#[derive(Debug, Clone, serde::Serialize)]
pub struct DoctorUpdate {
    pub latest: Option<String>,
    pub newer: Option<bool>,
    pub url: Option<String>,
    pub error: Option<String>,
    /// The line shown to people
    pub message: String,
}

/// Bandwidth profiles and metered mode from the config.
#[derive(Debug, Clone, serde::Serialize)]
pub struct DoctorBandwidth {
    /// `bandwidth.limit`: the whole queue, while no profile is in force
    pub limit: Option<u64>,
    pub profiles: Vec<DoctorProfile>,
    pub problems: Vec<String>,
    /// `limit` or `pause`
    pub metered_mode: String,
    pub metered_limit: u64,
}

/// One bandwidth profile.
#[derive(Debug, Clone, serde::Serialize)]
pub struct DoctorProfile {
    pub label: String,
    pub start: String,
    pub end: String,
    pub limit: Option<u64>,
    pub active: bool,
}

/// The daemon as the doctor saw it.
#[derive(Debug, Clone, serde::Serialize)]
pub struct DoctorDaemon {
    pub running: bool,
    /// `throttle.get` result
    pub throttle: Option<serde_json::Value>,
    pub when_done: Option<String>,
    pub error: Option<String>,
}

impl DoctorReport {
    /// Look at the environment, the config and the daemon (this checks for
    /// updates over the network).
    pub fn collect(config: &Config) -> Self {
        use crate::bandwidth;
        let (config_dir, config_error) = match crate::config::config_dir() {
            Ok(d) => (Some(d.display().to_string()), None),
            Err(e) => (None, Some(e.to_string())),
        };
        let bw = &config.bandwidth;
        let now = chrono::Local::now().time();
        let active = bandwidth::active_profile(&bw.profiles, now).map(|(i, _)| i);
        let profiles = bw
            .profiles
            .iter()
            .enumerate()
            .map(|(i, p)| DoctorProfile {
                label: p.label(),
                start: p.start.trim().to_string(),
                end: p.end.trim().to_string(),
                limit: p.limit_bps(),
                active: active == Some(i),
            })
            .collect();
        let daemon = match crate::daemon::client::DaemonClient::connect_default() {
            Ok(c) => match c.call("throttle.get", serde_json::Value::Null) {
                Ok(status) => DoctorDaemon {
                    running: true,
                    throttle: Some(status),
                    when_done: crate::daemon::cli::when_done_line(&c),
                    error: None,
                },
                Err(e) => DoctorDaemon {
                    running: true,
                    throttle: None,
                    when_done: None,
                    error: Some(e.message),
                },
            },
            Err(_) => DoctorDaemon {
                running: false,
                throttle: None,
                when_done: None,
                error: None,
            },
        };
        let update = match crate::update::check(&config.proxy) {
            Ok(info) => DoctorUpdate {
                latest: Some(info.latest.clone()),
                newer: Some(info.newer),
                url: Some(info.url.clone()),
                error: None,
                message: info.line(),
            },
            Err(e) => DoctorUpdate {
                latest: None,
                newer: None,
                url: None,
                error: Some(e.message.clone()),
                message: e.to_string(),
            },
        };
        DoctorReport {
            version: env!("CARGO_PKG_VERSION").to_string(),
            os: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
            config_dir,
            config_error,
            path: std::env::var("PATH").unwrap_or_default(),
            ytdlp: ytdlp_binary(),
            ffmpeg: crate::ytdlp::ffmpeg_binary(),
            tools: ["unzip", "tar", "7z"]
                .into_iter()
                .map(|t| DoctorTool {
                    name: t.to_string(),
                    path: utils::which_in_path(t).map(|p| p.display().to_string()),
                })
                .collect(),
            features: DoctorFeatures {
                gui: cfg!(feature = "gui"),
                torrent_native: cfg!(feature = "torrent-native"),
                torrent_transmission: cfg!(feature = "torrent-transmission"),
                keychain: cfg!(feature = "keychain"),
            },
            keychain: crate::credentials::status(),
            hf_auth: crate::hf::auth_status(),
            hf_cache: crate::hf::hub_cache_dir().display().to_string(),
            ollama: crate::ollama::models_dir().display().to_string(),
            // Without the proxy's user and password.
            proxy: config.proxy.enabled.then(|| {
                config
                    .proxy
                    .url
                    .as_deref()
                    .map(crate::queue::redact_url)
                    .unwrap_or_else(|| "enabled, but no URL".into())
            }),
            speed_limit: config.optimization.speed_limit,
            connections: config.optimization.max_connections,
            rules: DoctorRules {
                organizing: config.rules_enabled,
                count: config.rules.len(),
                commands: config
                    .rules
                    .iter()
                    .filter(|r| !r.action.run.is_empty())
                    .map(|r| DoctorRuleCommand {
                        rule: r.name.clone(),
                        enabled: r.enabled,
                        program: r.action.run.first().cloned().unwrap_or_default(),
                        arguments: r.action.run.len().saturating_sub(1),
                        problem: crate::rules::command::program_problem(&r.action.run),
                    })
                    .collect(),
            },
            update,
            bandwidth: DoctorBandwidth {
                limit: bw.limit.filter(|l| *l > 0),
                profiles,
                problems: bandwidth::profile_problems(bw),
                metered_mode: match bw.metered.mode {
                    bandwidth::MeteredMode::Limit => "limit".into(),
                    bandwidth::MeteredMode::Pause => "pause".into(),
                },
                metered_limit: bw
                    .metered
                    .limit
                    .filter(|l| *l > 0)
                    .unwrap_or(bandwidth::DEFAULT_METERED_LIMIT),
            },
            daemon,
        }
    }

    /// The report for people, one finding per line.
    pub fn text(&self) -> String {
        use crate::bandwidth::format_rate;
        let mut s = String::new();
        let mut line = |l: String| {
            s.push_str(&l);
            s.push('\n');
        };
        line(format!("KGet {}", self.version));
        line(format!("OS:       {} ({})", self.os, self.arch));
        match (&self.config_dir, &self.config_error) {
            (Some(d), _) => line(format!("Config:   {d}")),
            (None, e) => line(format!(
                "Config:   unavailable ({})",
                e.as_deref().unwrap_or("?")
            )),
        }
        line(format!("PATH:     {}", self.path));
        match &self.ytdlp {
            Some(p) => line(format!("yt-dlp:   {p}")),
            None => line(format!(
                "yt-dlp:   NOT FOUND\n{}",
                crate::ytdlp::ytdlp_not_found_message()
            )),
        }
        match &self.ffmpeg {
            Some(p) => line(format!("ffmpeg:   {p}")),
            None => line(format!(
                "ffmpeg:   NOT FOUND (videos come as one file, maybe lower quality; {})",
                crate::ytdlp::FFMPEG_INSTALL_HINT
            )),
        }
        for t in &self.tools {
            match &t.path {
                Some(p) => line(format!("{:<9} {p}", t.name)),
                None => line(format!("{:<9} missing (needed for --extract)", t.name)),
            }
        }
        let f = &self.features;
        line(format!(
            "Features: gui={} torrent-native={} torrent-transmission={} keychain={}",
            f.gui, f.torrent_native, f.torrent_transmission, f.keychain
        ));
        line(format!("Keychain: {}", self.keychain));
        line(format!("HF auth:  {}", self.hf_auth));
        line(format!("HF cache: {}", self.hf_cache));
        line(format!("Ollama:   {}", self.ollama));
        line(format!(
            "Proxy:    {}",
            self.proxy.as_deref().unwrap_or("disabled")
        ));
        line(format!(
            "Limit:    {}",
            self.speed_limit
                .map(|l| format!("{l} B/s"))
                .unwrap_or_else(|| "unlimited".into())
        ));
        line(format!("Connections: {}", self.connections));
        line(format!(
            "Rules:    organizing {}, {} rule(s)",
            if self.rules.organizing { "on" } else { "off" },
            self.rules.count
        ));
        for r in &self.rules.commands {
            line(format!(
                "Rules:    '{}'{} runs after the download: {} ({} argument(s); `kget --rules list` shows them)",
                r.rule,
                if r.enabled { "" } else { " (disabled)" },
                r.program,
                r.arguments
            ));
            if !self.rules.organizing {
                line("          organizing is off: the command runs only with --organize".into());
            }
            if let Some(p) = &r.problem {
                line(format!("          problem: {p}"));
            }
        }
        line(format!("Update:   {}", self.update.message));
        let bw = &self.bandwidth;
        if bw.limit.is_some() {
            line(format!(
                "Limit:    {} for the whole queue",
                format_rate(bw.limit)
            ));
        }
        if bw.profiles.is_empty() {
            line("Profiles: none (no global limit by time of day)".into());
        } else {
            line("Profiles:".into());
            for p in &bw.profiles {
                line(format!(
                    "  {:<12} {}-{}  {}{}",
                    p.label,
                    p.start,
                    p.end,
                    format_rate(p.limit),
                    if p.active { "  (in force now)" } else { "" }
                ));
            }
        }
        for problem in &bw.problems {
            line(format!("  problem: {problem}"));
        }
        line(format!(
            "Metered:  `kget queue throttle on` would {}",
            if bw.metered_mode == "pause" {
                "pause the queue".to_string()
            } else {
                format!("limit the queue to {}", format_rate(Some(bw.metered_limit)))
            }
        ));
        let d = &self.daemon;
        match (&d.throttle, &d.error) {
            (Some(status), _) => {
                line(format!(
                    "Daemon:   {}",
                    crate::daemon::cli::bandwidth_line(status)
                ));
                if let Some(w) = &d.when_done {
                    line(format!("Daemon:   {w}"));
                }
            }
            (None, Some(e)) => line(format!(
                "Daemon:   running, bandwidth state unavailable ({e})"
            )),
            (None, None) => {
                line("Daemon:   not running (profiles apply to the daemon's queue)".into())
            }
        }
        s
    }

    /// The report as one JSON line (`"event":"doctor"`, `"v":1`).
    pub fn json_line(&self) -> String {
        let mut v = serde_json::to_value(self).unwrap_or_default();
        if let Some(obj) = v.as_object_mut() {
            obj.insert("event".into(), "doctor".into());
            obj.insert("v".into(), crate::events::JSONL_VERSION.into());
        }
        v.to_string()
    }
}

/// Print diagnostics (`kget --doctor`, interactive `doctor`).
pub fn print_doctor(config: &Config) {
    doctor(config, false);
}

/// `kget --doctor`, as text or (`jsonl`) one JSON line. The report is
/// written in one go and a closed stdout (`kget --doctor | head`) is not an
/// error.
pub fn doctor(config: &Config, jsonl: bool) {
    use std::io::Write;
    let report = DoctorReport::collect(config);
    let out = if jsonl {
        report.json_line() + "\n"
    } else {
        report.text()
    };
    let mut stdout = std::io::stdout().lock();
    let _ = stdout
        .write_all(out.as_bytes())
        .and_then(|_| stdout.flush());
}

/// `kget --check-update`: one line (or one JSON line with `--jsonl`). Exit
/// code 0 when the check worked (newer or not), 1 when it could not.
pub fn check_update(config: &Config, jsonl: bool) -> i32 {
    match crate::update::check(&config.proxy) {
        Ok(info) => {
            if jsonl {
                crate::events::UpdateEvent::from_info(&info).emit();
            } else {
                println!("{}", info.line());
            }
            0
        }
        Err(e) => {
            if jsonl {
                crate::events::JsonEvent::Error {
                    code: "update_check_failed".into(),
                    message: e.message.clone(),
                    retryable: e.retryable,
                }
                .emit();
            } else {
                eprintln!("{e}");
            }
            1
        }
    }
}

/// `kget update [--check]`: install the latest release the way this copy
/// was installed (see [`crate::self_update`]). Returns the exit code.
///
/// A standalone binary is replaced only after a confirmation on the
/// terminal; [`self_update_with`] can skip it.
pub fn self_update(config: &Config, jsonl: bool, check_only: bool) -> i32 {
    self_update_with(config, jsonl, check_only, false)
}

/// [`self_update`]; `yes` (`--yes`) replaces a standalone binary without
/// asking. Without it, `jsonl` or a missing terminal leaves the binary as it
/// is, with the error `confirmation_required`.
pub fn self_update_with(config: &Config, jsonl: bool, check_only: bool, yes: bool) -> i32 {
    use crate::events::JsonEvent;
    use crate::self_update::{self as su, Outcome, Step};
    use std::io::IsTerminal;
    let say = |message: String| {
        if jsonl {
            JsonEvent::Status { message }.emit();
        } else {
            println!("{message}");
        }
    };
    let error = |code: &str, message: String, retryable: bool| {
        if jsonl {
            JsonEvent::Error {
                code: code.into(),
                message,
                retryable,
            }
            .emit();
        } else {
            eprintln!("{message}");
        }
        1
    };
    let probe = match su::Probe::current() {
        Ok(p) => p,
        Err(e) => {
            return error(
                "update_failed",
                format!("cannot find the kget executable: {e}"),
                false,
            );
        }
    };
    su::cleanup_old(&probe.exe);
    let release = match crate::update::latest_release(&config.proxy) {
        Ok(r) => r,
        Err(e) => return error("update_check_failed", e.to_string(), e.retryable),
    };
    if jsonl {
        crate::events::UpdateEvent::from_info(&release.info).emit();
    }
    let install = su::detect(&probe, su::package_owner);
    say(format!("Installed with: {install}"));
    if !release.info.newer {
        say(release.info.line());
        if jsonl {
            JsonEvent::Completed.emit();
        }
        return 0;
    }
    let steps = su::plan(
        &install,
        &release.info.latest,
        std::env::consts::OS,
        std::env::consts::ARCH,
        cfg!(target_env = "musl"),
    );
    say(format!(
        "KGet {} -> {}",
        release.info.current, release.info.latest
    ));
    if check_only {
        for step in &steps {
            say(format!("Would {step}"));
        }
        if jsonl {
            JsonEvent::Completed.emit();
        }
        return 0;
    }
    // Nobody but the user put that file there, so they decide (KGE-122).
    let replaced: Vec<String> = steps
        .iter()
        .filter_map(|s| match s {
            Step::Replace { target, .. } => Some(target.display().to_string()),
            _ => None,
        })
        .collect();
    if matches!(install, su::Install::Standalone { .. }) && !replaced.is_empty() && !yes {
        let files = replaced.join(", ");
        if jsonl || !std::io::stdin().is_terminal() || !std::io::stderr().is_terminal() {
            return error(
                "confirmation_required",
                format!(
                    "This update replaces {files}. Nothing was changed: run `kget update --yes` \
                     to replace it without being asked."
                ),
                false,
            );
        }
        if !crate::credentials::tty_confirm(&format!("Replace {files}? [y/N] ")) {
            return error("cancelled", "Nothing was changed.".into(), false);
        }
    }
    match su::execute_steps(&steps, &release, &config.proxy, jsonl, &say) {
        Ok(Outcome::Updated) => {
            say(format!("KGet updated to {}.", release.info.latest));
            if jsonl {
                JsonEvent::Completed.emit();
            }
            0
        }
        Ok(Outcome::Finished { program }) => {
            // The package manager may not have the new version yet, so
            // this does not claim one.
            say(format!(
                "{program} finished. Run kget --version to see the version now installed \
                 ({} is the latest release).",
                release.info.latest
            ));
            if jsonl {
                JsonEvent::Completed.emit();
            }
            0
        }
        Ok(Outcome::Started) => {
            say(format!(
                "The update to {} continues in the new window; kget exits now so it can be replaced.",
                release.info.latest
            ));
            if jsonl {
                JsonEvent::Completed.emit();
            }
            0
        }
        Ok(Outcome::Manual(m)) => error("update_manual", m, false),
        Err(su::NotUpdated::InUse(message)) => error(su::IN_USE, message, true),
        Err(su::NotUpdated::TryAgain(e)) => error("update_failed", e.to_string(), true),
        Err(su::NotUpdated::Failed(e)) => error("update_failed", e.to_string(), false),
    }
}

/// Save `config` to `config.json` (`kget --save-config`) and return its path.
///
/// The proxy password is never written to the file: it goes to the system
/// keychain (a warning is printed when that is not possible).
pub fn save_config(config: &Config) -> Result<std::path::PathBuf, BoxError> {
    if config.proxy.password.is_some() {
        match crate::credentials::store_proxy_password(&config.proxy) {
            Ok(t) => println!("Proxy password saved in the system keychain ({t})."),
            Err(e) => eprintln!("Warning: proxy password not saved: {e}"),
        }
    }
    let mut to_save = config.clone();
    to_save.proxy.password = None;
    to_save.save()?;
    Ok(Config::path()?)
}

/// `kget --history` filter flags, as given on the command line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HistoryFilter {
    /// Statuses (`completed`, `failed`, …); each item may be comma-separated
    pub status: Vec<String>,
    /// Domain (also matches subdomains)
    pub domain: Option<String>,
    /// File type (`video`, `archive`, …) or extensions (`iso,zip`)
    pub file_type: Option<String>,
    /// Protocol (`http`, `ftp`, …)
    pub protocol: Option<String>,
    /// Lower date bound (`YYYY-MM-DD`, `today`, `7d`, …; UTC)
    pub since: Option<String>,
    /// Upper date bound (a bare `YYYY-MM-DD` includes that day; UTC)
    pub until: Option<String>,
    /// Text in the URL or file name
    pub search: Option<String>,
    /// Tags the entries must all have
    pub tags: Vec<String>,
    /// Sort order (`newest`, `oldest`, `largest`, `smallest`, `name`, `fastest`);
    /// empty = newest
    pub sort: String,
    /// Maximum number of entries (0 = all)
    pub limit: usize,
    /// Entries to skip (paging)
    pub offset: usize,
}

impl HistoryFilter {
    /// The history query described by the flags.
    pub fn query(&self) -> Result<HistoryQuery, BoxError> {
        let mut q = HistoryQuery::new().offset(self.offset);
        if !self.sort.is_empty() {
            q = q.sort(self.sort.parse()?);
        }
        if self.limit > 0 {
            q = q.limit(self.limit);
        }
        for s in self.status.iter().flat_map(|s| s.split(',')) {
            q = q.status(s.parse()?);
        }
        if let Some(d) = &self.domain {
            q = q.domain(d);
        }
        if let Some(t) = &self.file_type {
            q = q.file_type(t);
        }
        if let Some(p) = &self.protocol {
            q = q.protocol(p);
        }
        if let Some(s) = &self.since {
            q = q.since(crate::queue::parse_date_bound(s, false)?);
        }
        if let Some(s) = &self.until {
            q = q.until(crate::queue::parse_date_bound(s, true)?);
        }
        if let Some(s) = &self.search {
            q = q.search(s);
        }
        for t in self.tags.iter().flat_map(|t| t.split(',')) {
            q = q.tag(t);
        }
        Ok(q)
    }
}

/// What to tell the user about links that lost their secret in a cleaning, once.
pub fn link_secrets_notice(count: u64) -> Option<String> {
    let links = match count {
        0 => return None,
        1 => "the secret of 1 old link was".to_string(),
        n => format!("the secrets of {n} old links were"),
    };
    Some(format!(
        "Notice: for your safety, {links} removed from the KGet history (a token, signature or \
         password in the link). They cannot be brought back: to download one of those files \
         again, copy its link from the site. `kget config set privacy.hide_link_secrets false` \
         keeps whole links from now on."
    ))
}

/// Print [`link_secrets_notice`] to a person at a terminal, the first time.
pub fn tell_link_secrets_cleaned() {
    use std::io::IsTerminal;
    if !std::io::stderr().is_terminal() {
        return;
    }
    let count = DownloadHistory::link_secrets_cleaned().unwrap_or(0);
    if let Some(notice) = link_secrets_notice(count) {
        eprintln!("{notice}\n");
        let _ = DownloadHistory::link_secrets_cleaned_seen(count);
    }
}

/// `kget config privacy`: the setting, and how many links the user was not
/// told about yet. `seen`: that many were told.
pub fn privacy(seen: Option<u64>, json: bool) -> Result<(), BoxError> {
    let setting_sure = crate::privacy::setting_sure();
    let hide_link_secrets = match crate::Config::load_strict() {
        Ok(config) => config.privacy.hide_link_secrets,
        // An app asks to know exactly this: it gets an answer, not an error.
        Err(_) if json => crate::privacy::hide_link_secrets(),
        Err(e) => return Err(e),
    };
    if let Some(count) = seen.filter(|n| *n > 0) {
        DownloadHistory::link_secrets_cleaned_seen(count)?;
    }
    let link_secrets_cleaned = DownloadHistory::link_secrets_cleaned()?;
    if json {
        let event = crate::events::PrivacyEvent::Privacy {
            hide_link_secrets,
            link_secrets_cleaned,
        };
        // `setting_sure` is of this command, not of the event of the library.
        let mut line: serde_json::Value = serde_json::from_str(&event.to_line())?;
        line["setting_sure"] = setting_sure.into();
        println!("{line}");
        return Ok(());
    }
    println!("privacy.hide_link_secrets = {hide_link_secrets}");
    if let Some(name) = crate::privacy::setting_in_doubt() {
        println!(
            "Warning: config.json has `{name}`, which is not a setting of KGet. If you meant \
             `privacy.hide_link_secrets`, set it with `kget config set` and remove that name. \
             Until then, the links saved by KGet 1.9 are not cleaned."
        );
    }
    if let Some(notice) = link_secrets_notice(link_secrets_cleaned) {
        println!("{notice}");
    }
    Ok(())
}

/// Print the history entries matching `query` (`kget --history`): a table,
/// or with `json` a JSON array (one object per line when `jsonl` is also set).
pub fn print_history(query: &HistoryQuery, json: bool, jsonl: bool) -> Result<(), BoxError> {
    let entries: Vec<_> = (DownloadHistory::query(query)?.into_iter())
        .map(HistoryEntry::redacted)
        .collect();
    if json && jsonl {
        for e in &entries {
            println!("{}", serde_json::to_string(e)?);
        }
    } else if json {
        println!("{}", serde_json::to_string_pretty(&entries)?);
    } else if entries.is_empty() {
        println!("No download history.");
    } else {
        println!(
            "{:<16} {:<22} {:<12} {:>10}  File",
            "ID", "Date (UTC)", "Status", "Size"
        );
        println!("{}", "-".repeat(98));
        for e in &entries {
            let size = e
                .bytes_total
                .map(|b| humansize::format_size(b, humansize::BINARY))
                .unwrap_or_default();
            let tags = if e.tags.is_empty() {
                String::new()
            } else {
                format!("  [{}]", e.tags.join(", "))
            };
            println!(
                "{:<16} {:<22} {:<12} {:>10}  {}{tags}",
                e.id,
                e.created_at_display(),
                e.status,
                size,
                e.filename
            );
        }
        let total = DownloadHistory::count(query)?;
        if total > entries.len() {
            println!(
                "\nShowing {} of {} entries (use --history-limit/--history-offset).",
                entries.len(),
                total
            );
        }
    }
    Ok(())
}

/// Remove history entries and return how many were removed
/// (`kget --history-clear`, interactive `history clear`).
///
/// `scope`: `completed` (or `done`) removes everything except failures (so
/// they can still be retried), `failed` removes only failures, anything else
/// clears the whole history.
pub fn clear_history(scope: &str) -> Result<usize, BoxError> {
    DownloadHistory::delete(&clear_scope_query(scope))
}

/// The entries `--history-clear <scope>` removes.
fn clear_scope_query(scope: &str) -> HistoryQuery {
    match scope {
        "completed" | "done" => HistoryQuery::new()
            .status(EntryStatus::Completed)
            .status(EntryStatus::Cancelled)
            .status(EntryStatus::HandedOff),
        "failed" => HistoryQuery::new().status(EntryStatus::Failed),
        _ => HistoryQuery::new(),
    }
}

/// Torrent options given on the command line (`--select`, `--select-glob`,
/// `--seed-ratio`, `--seed-time`).
pub fn torrent_job_options(
    select: &[String],
    select_glob: &[String],
    seed_ratio: Option<&str>,
    seed_time: Option<&str>,
) -> Result<crate::torrent::TorrentJobOptions, BoxError> {
    let mut opts = crate::torrent::TorrentJobOptions::default();
    for spec in select {
        opts.select.add_spec(spec)?;
    }
    opts.select.globs = select_glob.to_vec();
    if let Some(r) = seed_ratio {
        opts.seed_ratio = Some(crate::torrent::selection::parse_seed_ratio(r)?);
    }
    if let Some(t) = seed_time {
        opts.seed_time_secs = Some(
            crate::torrent::selection::parse_duration_secs(t)
                .map_err(|e| format!("--seed-time: {e}"))?,
        );
    }
    Ok(opts)
}

/// Print the files of a magnet link or `.torrent` (`kget --list-files`): a
/// numbered table (the numbers `--select` takes), or with `jsonl` one `files`
/// event. With a selection, the files it picks are marked.
pub fn print_torrent_files(
    source: &str,
    config: &Config,
    select: &crate::torrent::FileSelection,
    jsonl: bool,
) -> Result<(), BoxError> {
    if !jsonl {
        eprintln!("Fetching torrent metadata...");
    }
    let files = crate::torrent::list_files(source, &config.torrent, None)?;
    if !select.is_empty() {
        // Report a bad selection before printing anything.
        let names: Vec<&str> = files.iter().map(|(n, _)| n.as_str()).collect();
        select.resolve(&names)?;
    }
    let entries = crate::runner::torrent_file_entries(files, select);
    if jsonl {
        crate::events::JsonEvent::Files { files: entries }.emit();
        return Ok(());
    }
    println!("{}", format_torrent_files(&entries));
    Ok(())
}

/// The `--list-files` table.
pub fn format_torrent_files(entries: &[crate::events::FileEntry]) -> String {
    let mut out = format!("{:>5}  {:>10}  File\n", "#", "Size");
    let mut total = 0u64;
    let mut picked = 0usize;
    for (i, e) in entries.iter().enumerate() {
        let mark = match e.selected {
            Some(true) => "*",
            Some(false) => " ",
            None => "",
        };
        if e.selected != Some(false) {
            total += e.size;
            picked += 1;
        }
        out.push_str(&format!(
            "{:>4}{mark:<1}  {:>10}  {}\n",
            i + 1,
            humansize::format_size(e.size, humansize::BINARY),
            e.name
        ));
    }
    out.push_str(&format!(
        "\n{picked} of {} file(s), {}",
        entries.len(),
        humansize::format_size(total, humansize::BINARY)
    ));
    if entries.iter().any(|e| e.selected.is_some()) {
        out.push_str(" selected (*)");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overrides_apply_to_config() {
        let o = ConfigOverrides {
            proxy: Some("socks5://127.0.0.1:1080".into()),
            speed_limit: Some(0),
            max_peers: Some(7),
            no_dht: true,
            ..Default::default()
        };
        let mut base = Config::default();
        base.optimization.speed_limit = Some(10);
        let c = o.applied_to(&base);
        assert!(c.proxy.enabled);
        assert_eq!(c.proxy.proxy_type, ProxyType::Socks5);
        assert_eq!(c.optimization.speed_limit, None);
        assert_eq!(c.torrent.peer_limit(), Some(7));
        assert!(!c.torrent.dht_enabled);
        // An empty override changes nothing.
        let same = ConfigOverrides::default().applied_to(&base);
        assert_eq!(same.optimization.speed_limit, Some(10));
    }

    #[test]
    fn torrent_flags_build_job_options() {
        let o = torrent_job_options(
            &["1,3-4".into(), "2".into()],
            &["*.mkv".into()],
            Some("1.5"),
            Some("30m"),
        )
        .unwrap();
        assert_eq!(o.select.indices, vec![0, 2, 3, 1]);
        assert_eq!(o.select.globs, vec!["*.mkv".to_string()]);
        assert_eq!(o.seed_ratio, Some(1.5));
        assert_eq!(o.seed_time_secs, Some(1800));
        assert!(torrent_job_options(&["0".into()], &[], None, None).is_err());
        assert!(torrent_job_options(&[], &[], Some("-1"), None).is_err());
        assert!(torrent_job_options(&[], &[], None, Some("soon")).is_err());
        assert!(
            torrent_job_options(&[], &[], None, None)
                .unwrap()
                .is_default()
        );
    }

    #[test]
    fn file_table_marks_selection() {
        let select = crate::torrent::FileSelection {
            indices: vec![1],
            globs: vec![],
        };
        let entries = crate::runner::torrent_file_entries(
            vec![("a.mkv".into(), 1024), ("b.srt".into(), 10)],
            &select,
        );
        assert_eq!(entries[0].selected, Some(false));
        assert_eq!(entries[1].selected, Some(true));
        let table = format_torrent_files(&entries);
        assert!(table.contains("   2*"), "{table}");
        assert!(
            table.contains("1 of 2 file(s), 10 B selected (*)"),
            "{table}"
        );
        let plain = crate::runner::torrent_file_entries(
            vec![("a".into(), 1)],
            &crate::torrent::FileSelection::default(),
        );
        assert_eq!(plain[0].selected, None);
    }
}
