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
/// The only release links shown as they are; any other becomes
/// [`RELEASE_PAGE`] plus the tag.
pub const RELEASE_LINK_PREFIX: &str = "https://github.com/davimf721/KGet/";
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
pub struct UpdateError {
    /// What went wrong, for people
    pub message: String,
    /// Trying again later may work (no network, timeout, rate limit,
    /// server error); `false` when it would fail the same way
    pub retryable: bool,
}

impl UpdateError {
    /// A failure that trying again later may fix.
    pub fn retry(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retryable: true,
        }
    }

    /// A failure that trying again will not fix.
    pub fn fatal(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retryable: false,
        }
    }
}

impl std::fmt::Display for UpdateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Could not check for updates: {}", self.message)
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
        None if test => Err(UpdateError::fatal(format!(
            "{} is set, so kget does not ask GitHub; set {UPDATE_URL_ENV} to a test server",
            crate::system_open::TEST_ENV
        ))),
        None => Ok(RELEASES_URL.to_string()),
    }
}

/// Ask for the latest release (see the [module documentation](self)). A
/// proxy password saved in the system keychain (`--save-config`, the
/// Settings tab) is used, as for downloads.
pub fn check(proxy: &ProxyConfig) -> Result<UpdateInfo, UpdateError> {
    check_with_password(&release_url()?, proxy, |p| {
        crate::credentials::fill_proxy_password(p);
    })
}

/// [`check_url`] after `fill` adds a saved proxy password to a copy of
/// `proxy`.
fn check_with_password(
    url: &str,
    proxy: &ProxyConfig,
    fill: impl FnOnce(&mut ProxyConfig),
) -> Result<UpdateInfo, UpdateError> {
    let mut proxy = proxy.clone();
    fill(&mut proxy);
    check_url(url, &proxy, TIMEOUT)
}

/// [`check`] against `url`, with `timeout` for the whole request.
pub fn check_url(
    url: &str,
    proxy: &ProxyConfig,
    timeout: Duration,
) -> Result<UpdateInfo, UpdateError> {
    parse_release(
        &fetch_release(url, proxy, timeout)?,
        env!("CARGO_PKG_VERSION"),
    )
}

/// A file attached to a release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseAsset {
    /// File name (`kget-1.9.1-macos-arm64`)
    pub name: String,
    /// Where to download it
    pub browser_download_url: String,
}

/// The latest release with its files (`kget update`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LatestRelease {
    pub info: UpdateInfo,
    pub assets: Vec<ReleaseAsset>,
}

/// Like [`check`], also returning the release's files. Uses a longer
/// timeout than [`TIMEOUT`]: someone is waiting for the update.
pub fn latest_release(proxy: &ProxyConfig) -> Result<LatestRelease, UpdateError> {
    let mut proxy = proxy.clone();
    crate::credentials::fill_proxy_password(&mut proxy);
    let body = fetch_release(&release_url()?, &proxy, Duration::from_secs(15))?;
    let info = parse_release(&body, env!("CARGO_PKG_VERSION"))?;
    let assets = serde_json::from_slice::<Release>(&body)
        .map(|r| r.assets)
        .unwrap_or_default();
    Ok(LatestRelease { info, assets })
}

/// GET `url` and return the body (at most [`MAX_BODY`] bytes).
fn fetch_release(
    url: &str,
    proxy: &ProxyConfig,
    timeout: Duration,
) -> Result<Vec<u8>, UpdateError> {
    let opts = crate::http::ClientOptions {
        connect_timeout: timeout,
        io_timeout: Some(timeout),
        ..Default::default()
    };
    let client =
        crate::http::build_client(proxy, &opts).map_err(|e| UpdateError::fatal(e.to_string()))?;
    let resp = client
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .timeout(timeout)
        .send()
        .map_err(|e| describe_request_error(&e, timeout))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(match status.as_u16() {
            403 | 429 => {
                UpdateError::retry("GitHub refused the request (rate limit); try again later")
            }
            404 => UpdateError::fatal("no release found"),
            407 => {
                UpdateError::fatal("the proxy refused the login; check the proxy user and password")
            }
            code if code >= 500 => UpdateError::retry(format!("the server answered HTTP {code}")),
            code => UpdateError::fatal(format!("the server answered HTTP {code}")),
        });
    }
    let mut body = Vec::new();
    use std::io::Read;
    resp.take(MAX_BODY)
        .read_to_end(&mut body)
        .map_err(|e| UpdateError::retry(format!("cannot read the answer: {e}")))?;
    Ok(body)
}

fn describe_request_error(e: &reqwest::Error, timeout: Duration) -> UpdateError {
    if e.is_timeout() {
        UpdateError::retry(format!("no answer within {} s", timeout.as_secs()))
    } else if e.is_connect() {
        UpdateError::retry("no connection (offline, or the proxy or firewall blocks it)")
    } else {
        // reqwest's text may include the URL; it has no credentials here.
        UpdateError::retry(e.to_string())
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
    #[serde(default)]
    assets: Vec<ReleaseAsset>,
}

/// `link` is one of KGet's own pages on GitHub ([`RELEASE_LINK_PREFIX`]),
/// as the browser will read it: `https://github.com/davimf721/KGet/...`
/// whose path, once normalized, still starts with `/davimf721/KGet/`.
/// Refused: anything the normalization would change (`/../`, `/./`,
/// `%2e`, a default port), an encoded `/` or `\`, a backslash, white
/// space or control characters, a user name or a port.
pub fn is_release_link(link: &str) -> bool {
    if !link.starts_with(RELEASE_LINK_PREFIX)
        || link
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
    {
        return false;
    }
    let lower = link.to_ascii_lowercase();
    if ["%2e", "%2f", "%5c"].iter().any(|e| lower.contains(e)) {
        return false;
    }
    let Ok(url) = url::Url::parse(link) else {
        return false;
    };
    url.as_str() == link
        && url.scheme() == "https"
        && url.host_str() == Some("github.com")
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.path().starts_with("/davimf721/KGet/")
}

/// Turn a release object into an [`UpdateInfo`] for `current`.
fn parse_release(body: &[u8], current: &str) -> Result<UpdateInfo, UpdateError> {
    let r: Release = serde_json::from_slice(body)
        .map_err(|e| UpdateError::fatal(format!("unexpected answer from the server: {e}")))?;
    if r.draft || r.prerelease {
        return Err(UpdateError::fatal(
            "the server returned a draft or pre-release as the latest release",
        ));
    }
    let latest = r.tag_name.trim().trim_start_matches(['v', 'V']).to_string();
    let newer = match (Version::parse(&latest), Version::parse(current)) {
        (Some(l), Some(c)) => l > c,
        _ => {
            return Err(UpdateError::fatal(format!(
                "cannot read the release version {:?}",
                r.tag_name
            )));
        }
    };
    // The link is shown in the app: only KGet's own release pages.
    let url = r
        .html_url
        .filter(|u| is_release_link(u))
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
    fn release_links_stay_in_kgets_repository() {
        for good in [
            "https://github.com/davimf721/KGet/releases/tag/v1.9.1",
            "https://github.com/davimf721/KGet/releases",
        ] {
            assert!(is_release_link(good), "{good}");
        }
        for bad in [
            "https://github.com/davimf721/KGet/../../outro/repo",
            "https://github.com/davimf721/KGet/releases/../../../outro/repo",
            "https://github.com/davimf721/KGet/./releases",
            "https://github.com/davimf721/KGet/%2e%2e/%2e%2e/outro/repo",
            "https://github.com/davimf721/KGet/%2E%2E/outro",
            "https://github.com/davimf721/KGet/.%2e/outro",
            "https://github.com/davimf721/KGet/..%2foutro",
            "https://github.com/davimf721/KGet/..\\..\\outro",
            "https://github.com/davimf721/KGet/x\ty",
            "https://github.com/davimf721/KGet/ x",
            "https://github.com/davimf721/KGet",
            "https://github.com/davimf721/KGetx/releases",
            "http://github.com/davimf721/KGet/releases",
            "https://github.com:443/davimf721/KGet/releases",
            "https://evil.example/davimf721/KGet/",
            "javascript:alert(1)",
            "",
        ] {
            assert!(!is_release_link(bad), "{bad}");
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
        // A link outside KGet's release pages is replaced by the release page.
        for link in [
            "javascript:alert(1)",
            "http://github.com/davimf721/KGet/releases/tag/v2.0.0",
            "https://evil.example/davimf721/KGet/",
            "https://github.com/davimf721/KGet.evil.example/x",
            "https://github.com/davimf721/KGet/../../outro/repo",
        ] {
            let body = serde_json::json!({"tag_name": "v2.0.0", "html_url": link}).to_string();
            let i = parse_release(body.as_bytes(), "1.9.0").unwrap();
            assert_eq!(i.url, format!("{RELEASE_PAGE}v2.0.0"), "{link}");
        }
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
            check_daily_at(&path, t0, || ask(Err(UpdateError::retry("offline")))),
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
            ask(Err(UpdateError::retry("x")))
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

    /// Standard base64 (for the expected `Proxy-Authorization` value).
    fn base64(input: &[u8]) -> String {
        const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in input.chunks(3) {
            let b = [
                chunk[0],
                *chunk.get(1).unwrap_or(&0),
                *chunk.get(2).unwrap_or(&0),
            ];
            let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
            for i in 0..4 {
                if i <= chunk.len() {
                    out.push(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
                } else {
                    out.push('=');
                }
            }
        }
        out
    }

    /// A one-request HTTP proxy that answers the release only with the
    /// expected `Proxy-Authorization`, else 407. Returns its address and
    /// the header it received.
    fn fake_proxy(expected: String) -> (String, std::thread::JoinHandle<Option<String>>) {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = format!("http://{}", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let (stream, _) = listener.accept().ok()?;
            let mut reader = BufReader::new(stream.try_clone().ok()?);
            let mut auth = None;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).ok()? == 0 || line.trim().is_empty() {
                    break;
                }
                if let Some((name, value)) = line.split_once(':')
                    && name.eq_ignore_ascii_case("proxy-authorization")
                {
                    auth = Some(value.trim().to_string());
                }
            }
            let mut stream = stream;
            let response = if auth.as_deref() == Some(expected.as_str()) {
                let body = r#"{"tag_name":"v99.0.0"}"#;
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
            } else {
                "HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic realm=\"t\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
            };
            let _ = stream.write_all(response.as_bytes());
            auth
        });
        (addr, handle)
    }

    /// A proxy password saved in the keychain reaches the proxy, as for
    /// downloads; without it the proxy's 407 gets a clear message.
    #[test]
    fn the_saved_proxy_password_is_used() {
        let user = "kget-test";
        // Built at run time: not a literal that looks like a secret.
        let secret = format!("p{}x", std::process::id());
        let expected = format!("Basic {}", base64(format!("{user}:{secret}").as_bytes()));
        let url = "http://kget-update.invalid/repos/davimf721/KGet/releases/latest";

        let (addr, handle) = fake_proxy(expected.clone());
        let proxy = ProxyConfig {
            enabled: true,
            url: Some(addr),
            username: Some(user.into()),
            password: None,
            ..ProxyConfig::default()
        };
        let keychain = crate::credentials::Keychain::mock();
        let mut saved = proxy.clone();
        saved.password = Some(secret.clone());
        crate::credentials::store_proxy_password_in(&saved, &keychain).unwrap();
        let info = check_with_password(url, &proxy, |p| {
            crate::credentials::fill_proxy_password_from(p, &keychain);
        })
        .unwrap();
        assert!(info.newer);
        assert_eq!(handle.join().unwrap().as_deref(), Some(expected.as_str()));

        // Nothing saved: the proxy refuses, and the message says why.
        let (addr, handle) = fake_proxy(expected);
        let proxy = ProxyConfig {
            url: Some(addr),
            ..proxy
        };
        let empty = crate::credentials::Keychain::mock();
        let e = check_with_password(url, &proxy, |p| {
            crate::credentials::fill_proxy_password_from(p, &empty);
        })
        .unwrap_err();
        assert!(e.message.contains("proxy refused the login"), "{e}");
        assert!(!e.retryable);
        let _ = handle.join();
    }

    #[test]
    fn retryable_only_when_trying_again_may_work() {
        assert!(!resolve_url(None, true).unwrap_err().retryable);
        assert!(!parse_release(b"{}", "1.0.0").unwrap_err().retryable);
        assert!(
            !parse_release(br#"{"tag_name":"x"}"#, "1.0.0")
                .unwrap_err()
                .retryable
        );
        let offline = check_url(
            "http://127.0.0.1:9/x",
            &ProxyConfig::default(),
            Duration::from_secs(2),
        )
        .unwrap_err();
        assert!(offline.retryable, "{offline}");
    }
}
