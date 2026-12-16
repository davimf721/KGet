//! Is there a newer KGet? (`kget --check-update`, `--doctor`, the desktop
//! app.)
//!
//! [`check`] asks GitHub for the latest release
//! ([`RELEASES_URL`]) through the shared HTTP client (so the proxy applies),
//! with a [`TIMEOUT`] of 3 seconds for the whole request, and compares its
//! tag with this build's version. It never panics and never blocks longer
//! than that: without a network it returns an [`UpdateError`] quickly.
//!
//! [`check_daily`] is for the desktop app: it asks at most once a day
//! (the time of the last attempt is kept in `update-check.json` in the
//! config directory) and does nothing when `gui.check_updates` is off.
//! The command line never checks on its own, only with `--check-update`
//! and `--doctor`.
//!
//! `KGET_UPDATE_URL` replaces [`RELEASES_URL`] (tests point it at a fake
//! server). When `KGET_TEST` is set and `KGET_UPDATE_URL` is not, nothing
//! is asked: a test never reaches GitHub.

use crate::config::{Config, ProxyConfig};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The latest release of KGet on GitHub.
pub const RELEASES_URL: &str = "https://api.github.com/repos/davimf721/KGet/releases/latest";
/// Where a release lives when the answer has no link.
pub const RELEASE_PAGE: &str = "https://github.com/davimf721/KGet/releases/tag/";
/// Replaces [`RELEASES_URL`].
pub const UPDATE_URL_ENV: &str = "KGET_UPDATE_URL";
/// Longest the whole request may take.
pub const TIMEOUT: Duration = Duration::from_secs(3);
/// How often [`check_daily`] asks.
pub const DAILY: Duration = Duration::from_secs(24 * 3600);
/// File in the config directory that remembers the last check.
pub const STATE_FILE: &str = "update-check.json";
/// Largest answer read from the server.
const MAX_BODY: u64 = 1 << 20;

/// Result of a check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateInfo {
    /// This build's version (`1.9.0`)
    pub current: String,
    /// The latest release's version, without a leading `v`
    pub latest: String,
    /// `latest` is newer than `current`
    pub newer: bool,
    /// Page of the latest release
    pub url: String,
}

impl UpdateInfo {
    /// One line for people.
    pub fn line(&self) -> String {
        if self.newer {
            format!(
                "KGet {} is available (you have {}): {}",
                self.latest, self.current, self.url
            )
        } else {
            format!("KGet {} is up to date.", self.current)
        }
    }
}

/// Why a check gave no answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateError(pub String);

impl std::fmt::Display for UpdateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Could not check for updates: {}", self.0)
    }
}

impl std::error::Error for UpdateError {}

/// The URL to ask: `KGET_UPDATE_URL`, else [`RELEASES_URL`]; refused when
/// `KGET_TEST` is set without `KGET_UPDATE_URL`.
pub fn release_url() -> Result<String, UpdateError> {
    resolve_url(
        std::env::var(UPDATE_URL_ENV).ok().as_deref(),
        cfg!(test) || std::env::var_os(crate::system_open::TEST_ENV).is_some(),
    )
}

fn resolve_url(env: Option<&str>, test: bool) -> Result<String, UpdateError> {
    match env.map(str::trim).filter(|u| !u.is_empty()) {
        Some(url) => Ok(url.to_string()),
        None if test => Err(UpdateError(format!(
            "{} is set, so kget does not ask GitHub; set {UPDATE_URL_ENV} to a test server",
            crate::system_open::TEST_ENV
        ))),
        None => Ok(RELEASES_URL.to_string()),
    }
}

/// Ask for the latest release (see the [module documentation](self)).
pub fn check(proxy: &ProxyConfig) -> Result<UpdateInfo, UpdateError> {
    check_url(&release_url()?, proxy, TIMEOUT)
}

/// [`check`] against `url`, with `timeout` for the whole request.
pub fn check_url(
    url: &str,
    proxy: &ProxyConfig,
    timeout: Duration,
) -> Result<UpdateInfo, UpdateError> {
    let opts = crate::http::ClientOptions {
        connect_timeout: timeout,
        io_timeout: Some(timeout),
        ..Default::default()
    };
    let client = crate::http::build_client(proxy, &opts).map_err(|e| UpdateError(e.to_string()))?;
    let resp = client
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .timeout(timeout)
        .send()
        .map_err(|e| UpdateError(describe_request_error(&e)))?;
    let status = resp.status();
    if !status.is_success() {
        let why = match status.as_u16() {
            403 | 429 => "GitHub refused the request (rate limit); try again later".to_string(),
            404 => "no release found".to_string(),
            code => format!("the server answered HTTP {code}"),
        };
        return Err(UpdateError(why));
    }
    let mut body = Vec::new();
    use std::io::Read;
    resp.take(MAX_BODY)
        .read_to_end(&mut body)
        .map_err(|e| UpdateError(format!("cannot read the answer: {e}")))?;
    parse_release(&body, env!("CARGO_PKG_VERSION"))
}

fn describe_request_error(e: &reqwest::Error) -> String {
    if e.is_timeout() {
        format!("no answer within {} s", TIMEOUT.as_secs())
    } else if e.is_connect() {
        "no connection (offline, or the proxy or firewall blocks it)".into()
    } else {
        // reqwest's text may include the URL; it has no credentials here.
        e.to_string()
    }
}

/// Fields of GitHub's release object that matter here.
#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
}

/// Turn a release object into an [`UpdateInfo`] for `current`.
fn parse_release(body: &[u8], current: &str) -> Result<UpdateInfo, UpdateError> {
    let r: Release = serde_json::from_slice(body)
        .map_err(|e| UpdateError(format!("unexpected answer from the server: {e}")))?;
    if r.draft || r.prerelease {
        return Err(UpdateError(
            "the server returned a draft or pre-release as the latest release".into(),
        ));
    }
    let latest = r.tag_name.trim().trim_start_matches(['v', 'V']).to_string();
    let newer = match (Version::parse(&latest), Version::parse(current)) {
        (Some(l), Some(c)) => l > c,
        _ => {
            return Err(UpdateError(format!(
                "cannot read the release version {:?}",
                r.tag_name
            )));
        }
    };
    let url = r
        .html_url
        .filter(|u| u.starts_with("https://") || u.starts_with("http://"))
        .unwrap_or_else(|| format!("{RELEASE_PAGE}{}", r.tag_name.trim()));
    Ok(UpdateInfo {
        current: current.to_string(),
        latest,
        newer,
        url,
    })
}

/// `MAJOR.MINOR.PATCH[-pre]`; a missing part counts as 0, a pre-release
/// comes before its release (`1.9.0-rc.1 < 1.9.0`), and pre-releases
/// compare by their dot-separated parts.
#[derive(Debug, PartialEq, Eq)]
struct Version {
    core: [u64; 3],
    pre: Vec<String>,
}

impl Version {
    fn parse(s: &str) -> Option<Self> {
        let s = s.trim().trim_start_matches(['v', 'V']);
        let s = s.split('+').next()?; // build metadata does not count
        let (core, pre) = match s.split_once('-') {
            Some((c, p)) => (c, p.split('.').map(str::to_string).collect()),
            None => (s, Vec::new()),
        };
        let mut parts = core.split('.');
        let mut nums = [0u64; 3];
        for (i, slot) in nums.iter_mut().enumerate() {
            match parts.next() {
                Some(p) => *slot = p.parse().ok()?,
                None if i > 0 => break,
                None => return None,
            }
        }
        if parts.next().is_some() {
            return None;
        }
        Some(Self { core: nums, pre })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.core
            .cmp(&other.core)
            .then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => {
                    for (a, b) in self.pre.iter().zip(&other.pre) {
                        let o = match (a.parse::<u64>(), b.parse::<u64>()) {
                            (Ok(x), Ok(y)) => x.cmp(&y),
                            (Ok(_), Err(_)) => Ordering::Less,
                            (Err(_), Ok(_)) => Ordering::Greater,
                            (Err(_), Err(_)) => a.cmp(b),
                        };
                        if o != Ordering::Equal {
                            return o;
                        }
                    }
                    self.pre.len().cmp(&other.pre.len())
                }
            })
    }
}

/// What `update-check.json` keeps between runs of the desktop app.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CheckState {
    /// Last attempt (Unix seconds), successful or not
    pub checked_at: u64,
    /// Answer of the last successful check
    pub latest: Option<UpdateInfo>,
}

/// Path of [`STATE_FILE`] in the config directory.
pub fn state_path() -> Option<PathBuf> {
    crate::config::config_dir().ok().map(|d| d.join(STATE_FILE))
}

/// For the desktop app: `Some` with a newer release, else `None`. Asks
/// GitHub at most once per [`DAILY`] (the attempt is remembered even when
/// it fails, so an offline machine is not asked again at every start);
/// in between, the remembered answer is used. `None` right away when
/// `gui.check_updates` is off. Blocks up to [`TIMEOUT`]: call it from a
/// background thread.
pub fn check_daily(config: &Config) -> Option<UpdateInfo> {
    if !config.gui.check_updates {
        return None;
    }
    let path = state_path()?;
    check_daily_at(&path, crate::daemon::unix_now(), || check(&config.proxy))
}

fn check_daily_at(
    path: &Path,
    now: u64,
    ask: impl FnOnce() -> Result<UpdateInfo, UpdateError>,
) -> Option<UpdateInfo> {
    let mut state: CheckState = std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    // A clock moved back counts as due.
    let due = now < state.checked_at || now - state.checked_at >= DAILY.as_secs();
    if due {
        state.checked_at = now;
        if let Ok(info) = ask() {
            state.latest = Some(info);
        }
        if let Ok(json) = serde_json::to_vec_pretty(&state) {
            let _ = crate::config::write_atomic(path, &json, false);
        }
    }
    // Compare again with this build: after an update the remembered
    // release is no longer newer.
    let mut info = state.latest?;
    let (Some(latest), Some(current)) = (
        Version::parse(&info.latest),
        Version::parse(env!("CARGO_PKG_VERSION")),
    ) else {
        return None;
    };
    info.current = env!("CARGO_PKG_VERSION").to_string();
    info.newer = latest > current;
    info.newer.then_some(info)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap_or_else(|| panic!("{s}"))
    }

    #[test]
    fn versions_compare() {
        assert!(v("1.9.1") > v("1.9.0"));
        assert!(v("1.10.0") > v("1.9.9"));
        assert!(v("2.0") > v("1.99.99"));
        assert!(v("v1.9.0") == v("1.9.0"));
        assert!(v("1.9.0") > v("1.9.0-rc.2"));
        assert!(v("1.9.0-rc.10") > v("1.9.0-rc.2"));
        assert!(v("1.9.0-rc.1") > v("1.9.0-beta.5"));
        assert!(v("1.9.0+build.7") == v("1.9.0"));
        for bad in ["", "abc", "1.x.0", "1.2.3.4", "-1"] {
            assert!(Version::parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn release_objects() {
        let body = br#"{"tag_name":"v99.0.0","html_url":"https://github.com/davimf721/KGet/releases/tag/v99.0.0","draft":false,"prerelease":false}"#;
        let i = parse_release(body, "1.9.0").unwrap();
        assert!(i.newer);
        assert_eq!(i.latest, "99.0.0");
        assert!(i.line().contains("99.0.0 is available (you have 1.9.0)"));
        let i = parse_release(br#"{"tag_name":"v1.9.0"}"#, "1.9.0").unwrap();
        assert!(!i.newer);
        assert_eq!(i.url, format!("{RELEASE_PAGE}v1.9.0"));
        assert_eq!(i.line(), "KGet 1.9.0 is up to date.");
        // A link that is not http(s) is replaced by the release page.
        let i = parse_release(
            br#"{"tag_name":"v2.0.0","html_url":"javascript:alert(1)"}"#,
            "1.9.0",
        )
        .unwrap();
        assert!(i.url.starts_with(RELEASE_PAGE));
        assert!(parse_release(b"<html>", "1.9.0").is_err());
        assert!(parse_release(br#"{"tag_name":"nightly"}"#, "1.9.0").is_err());
        assert!(parse_release(br#"{"tag_name":"v9.0.0","prerelease":true}"#, "1.9.0").is_err());
    }

    #[test]
    fn tests_never_ask_github() {
        assert!(resolve_url(None, true).is_err());
        assert!(resolve_url(Some("  "), true).is_err());
        assert_eq!(resolve_url(None, false).unwrap(), RELEASES_URL);
        assert_eq!(
            resolve_url(Some("http://127.0.0.1:1/x"), true).unwrap(),
            "http://127.0.0.1:1/x"
        );
        if std::env::var_os(UPDATE_URL_ENV).is_none() {
            let e = check(&ProxyConfig::default()).unwrap_err();
            assert!(e.to_string().contains("does not ask GitHub"), "{e}");
        }
    }

    #[test]
    fn offline_fails_fast_with_a_clear_message() {
        // Nothing listens on port 9 of localhost: refused at once.
        let started = std::time::Instant::now();
        let e = check_url(
            "http://127.0.0.1:9/releases/latest",
            &ProxyConfig::default(),
            TIMEOUT,
        )
        .unwrap_err();
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(
            e.to_string().starts_with("Could not check for updates"),
            "{e}"
        );
    }

    #[test]
    fn daily_check_asks_once_a_day_and_remembers() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(STATE_FILE);
        let newer = UpdateInfo {
            current: "1.0.0".into(),
            latest: "99.0.0".into(),
            newer: true,
            url: "https://example.com/r".into(),
        };
        let asked = std::cell::Cell::new(0);
        let ask = |r: Result<UpdateInfo, UpdateError>| {
            asked.set(asked.get() + 1);
            r
        };
        let t0 = 1_800_000_000;
        // First run: asks, offline: nothing to show, attempt remembered.
        assert_eq!(
            check_daily_at(&path, t0, || ask(Err(UpdateError("offline".into())))),
            None
        );
        assert_eq!(asked.get(), 1);
        // Same day: does not ask again.
        assert_eq!(
            check_daily_at(&path, t0 + 3600, || ask(Ok(newer.clone()))),
            None
        );
        assert_eq!(asked.get(), 1);
        // Next day: asks and shows the newer release.
        let got = check_daily_at(&path, t0 + DAILY.as_secs(), || ask(Ok(newer.clone()))).unwrap();
        assert_eq!(asked.get(), 2);
        assert_eq!(got.latest, "99.0.0");
        assert_eq!(got.current, env!("CARGO_PKG_VERSION"));
        // The answer is remembered for the rest of the day, without asking.
        let again = check_daily_at(&path, t0 + DAILY.as_secs() + 60, || {
            ask(Err(UpdateError("x".into())))
        });
        assert_eq!(again.unwrap().latest, "99.0.0");
        assert_eq!(asked.get(), 2);
        // A remembered release that is not newer than this build: nothing.
        let old = UpdateInfo {
            latest: "0.1.0".into(),
            newer: false,
            ..newer
        };
        assert_eq!(
            check_daily_at(&path, t0 + 3 * DAILY.as_secs(), || ask(Ok(old))),
            None
        );
    }

    #[test]
    fn daily_check_respects_the_setting() {
        let mut config = Config::default();
        assert!(config.gui.check_updates, "on by default");
        config.gui.check_updates = false;
        assert_eq!(check_daily(&config), None);
        let json: Config = serde_json::from_str(r#"{"gui":{"clipboard_monitor":true}}"#).unwrap();
        assert!(json.gui.check_updates);
    }
}
