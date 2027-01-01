//! Shared HTTP client construction and request helpers.
//!
//! Every HTTP-based downloader (simple, turbo, Metalink, builder, checksum
//! sidecars) builds its client here, so proxy handling, timeouts and the
//! user agent behave the same everywhere.
//!
//! # Proxies
//!
//! The [`ProxyType`] describes how KGet talks to the proxy; the proxy is used
//! for **both** `http://` and `https://` targets. A proxy that is enabled but
//! invalid is an error — KGet never silently falls back to a direct connection.
//!
//! # HTTP versions
//!
//! HTTP/2 is negotiated through TLS ALPN (`h2`) on every client; plain
//! `http://` URLs and servers without HTTP/2 stay on HTTP/1.1. Proxies keep
//! working: HTTPS targets are tunnelled (`CONNECT` / SOCKS) and negotiate h2
//! end-to-end. [`HttpVersion`] forces a version when needed.
//!
//! HTTP/3 (QUIC) is experimental and needs both the `http3` cargo feature and
//! `RUSTFLAGS="--cfg reqwest_unstable"`, because reqwest's HTTP/3 support is
//! unstable. QUIC runs over UDP and cannot go through HTTP or SOCKS proxies, so
//! [`HttpVersion::Http3`] is ignored when a proxy is enabled.
//!
//! # Referer and redirects
//!
//! reqwest's automatic `Referer` is off: it sends the whole previous URL, with
//! its path and query, to the next host. A `Referer` given with the request
//! goes along when a redirect is followed, so requests that may carry one use a
//! client that stops at redirects to another origin ([`build_download_client`])
//! and [`send`], which follows them with the `Referer` cut to its origin, or
//! without it when an `https` page would be named to an `http` host (what
//! browsers do by default).

use crate::config::{ProxyConfig, ProxyType};
use crate::error::KgetError;
use reqwest::blocking::{Client, RequestBuilder, Response};
use reqwest::header::{self, HeaderMap, HeaderValue};
use reqwest::{StatusCode, Url, redirect};
use std::sync::OnceLock;
use std::time::Duration;

/// The runtime that drives every async (turbo) download.
///
/// It is process-wide and never dropped: pooled connections (and QUIC
/// endpoints) belong to the runtime that opened them, so one shared runtime
/// lets downloads reuse them.
pub(crate) fn io_runtime() -> Result<&'static tokio::runtime::Runtime, KgetError> {
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    if let Some(rt) = RUNTIME.get() {
        return Ok(rt);
    }
    // I/O-bound work: a few threads serve 32 connections. On very fast
    // links copying the bodies is the bottleneck, so allow up to 8.
    let workers = std::thread::available_parallelism()
        .map_or(2, |n| n.get())
        .clamp(2, 8);
    // Built outside `get_or_init` so a failure (no threads left) is an error
    // the next download can retry, not a panic. If two threads race here,
    // the loser's runtime is dropped unused.
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(workers)
        .thread_name("kget-io")
        .enable_all()
        .build()
        .map_err(|e| KgetError::Other(format!("Cannot start the download runtime: {e}")))?;
    Ok(RUNTIME.get_or_init(|| rt))
}

/// Which HTTP version a client speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HttpVersion {
    /// HTTP/2 when the server offers it through TLS ALPN, HTTP/1.1 otherwise.
    #[default]
    Auto,
    /// Never use HTTP/2.
    Http1Only,
    /// Speak HTTP/2 without negotiation (also over cleartext `http://`, "h2c").
    /// Only for servers known to support it.
    Http2PriorKnowledge,
    /// HTTP/3 over QUIC without negotiation. Without the `http3` feature (and
    /// `--cfg reqwest_unstable`), or with a proxy enabled, this behaves like
    /// [`Auto`](HttpVersion::Auto).
    Http3,
}

impl HttpVersion {
    /// Whether HTTP/3 is compiled in (`http3` feature + `--cfg reqwest_unstable`).
    pub const fn http3_available() -> bool {
        cfg!(all(feature = "http3", reqwest_unstable))
    }

    /// Name used by `--http-version` and `config.json`: `auto`, `1.1`, `2`, `3`.
    pub fn as_str(&self) -> &'static str {
        match self {
            HttpVersion::Auto => "auto",
            HttpVersion::Http1Only => "1.1",
            HttpVersion::Http2PriorKnowledge => "2",
            HttpVersion::Http3 => "3",
        }
    }

    /// Fail with a clear message when HTTP/3 is requested but not compiled in.
    pub fn ensure_available(self) -> Result<Self, String> {
        if self == HttpVersion::Http3 && !Self::http3_available() {
            return Err("HTTP/3 is not available in this build: rebuild with \
                 `--features http3` and RUSTFLAGS=\"--cfg reqwest_unstable\""
                .into());
        }
        Ok(self)
    }
}

impl std::fmt::Display for HttpVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for HttpVersion {
    type Err = String;

    /// `auto`, `1.1` (or `1`, `http1`), `2` (`h2`, `http2`), `3` (`h3`, `http3`).
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().trim_start_matches("http/") {
            "auto" | "" => Ok(HttpVersion::Auto),
            "1" | "1.1" | "http1" | "http1.1" => Ok(HttpVersion::Http1Only),
            "2" | "h2" | "http2" => Ok(HttpVersion::Http2PriorKnowledge),
            "3" | "h3" | "http3" => Ok(HttpVersion::Http3),
            other => Err(format!(
                "unknown HTTP version '{other}' (expected auto, 1.1, 2 or 3)"
            )),
        }
    }
}

impl serde::Serialize for HttpVersion {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> serde::Deserialize<'de> for HttpVersion {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

/// User agent sent with every request.
pub const USER_AGENT: &str = concat!("KGet/", env!("CARGO_PKG_VERSION"));

/// Default number of attempts per request.
pub const DEFAULT_RETRIES: u32 = 3;

/// Default I/O timeout in seconds.
pub const DEFAULT_TIMEOUT_SECS: u64 = 60;

/// Timeouts applied to a client.
#[derive(Debug, Clone, Copy)]
pub struct ClientOptions {
    /// Maximum time to establish a TCP/TLS connection.
    pub connect_timeout: Duration,
    /// Timeout for each operation (sending the request and each read), not the
    /// whole transfer. `None` disables it.
    pub io_timeout: Option<Duration>,
    /// HTTP version policy (default: negotiate HTTP/2 via ALPN).
    pub http_version: HttpVersion,
}

impl Default for ClientOptions {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(20),
            io_timeout: Some(Duration::from_secs(DEFAULT_TIMEOUT_SECS)),
            http_version: HttpVersion::Auto,
        }
    }
}

impl ClientOptions {
    /// Options with the same value used for the connect and I/O timeouts
    /// (`0` disables the I/O timeout).
    pub fn with_timeout_secs(secs: u64) -> Self {
        if secs == 0 {
            return Self {
                io_timeout: None,
                ..Self::default()
            };
        }
        Self {
            connect_timeout: Duration::from_secs(secs.min(60)),
            io_timeout: Some(Duration::from_secs(secs)),
            ..Self::default()
        }
    }

    /// The same options with another HTTP version policy.
    pub fn with_http_version(self, http_version: HttpVersion) -> Self {
        Self {
            http_version,
            ..self
        }
    }
}

/// The URL of the proxy with its user and password, for a program that KGet
/// starts. `None` when no proxy is enabled; an invalid one is an error.
pub(crate) fn proxy_url(proxy: &ProxyConfig) -> Result<Option<Url>, KgetError> {
    // The same checks as for KGet's own requests.
    if make_proxy(proxy)?.is_none() {
        return Ok(None);
    }
    let raw = normalize_proxy_url(proxy.url.as_deref().unwrap_or(""), proxy.proxy_type);
    let invalid = || KgetError::Protocol("Invalid proxy URL".into());
    let mut url = Url::parse(&raw).map_err(|_| invalid())?;
    if let (Some(u), Some(pw)) = (&proxy.username, &proxy.password) {
        // Encoded here: `url` keeps a `%` as it is, and the reader decodes it.
        url.set_username(&urlencoding::encode(u))
            .map_err(|_| invalid())?;
        url.set_password(Some(&urlencoding::encode(pw)))
            .map_err(|_| invalid())?;
    }
    Ok(Some(url))
}

/// The configured proxy, or `None` for a direct connection.
fn make_proxy(proxy: &ProxyConfig) -> Result<Option<reqwest::Proxy>, KgetError> {
    if !proxy.enabled {
        return Ok(None);
    }
    let raw = proxy
        .url
        .as_deref()
        .filter(|u| !u.trim().is_empty())
        .ok_or_else(|| KgetError::Protocol("Proxy is enabled but no URL is set".into()))?;
    let url = normalize_proxy_url(raw, proxy.proxy_type);
    // Proxy::all covers http:// and https:// targets; the proxy's own
    // protocol comes from the scheme of its URL.
    let mut p = reqwest::Proxy::all(&url)
        .map_err(|e| KgetError::Protocol(format!("Invalid proxy '{url}': {e}")))?;
    if let (Some(u), Some(pw)) = (&proxy.username, &proxy.password) {
        p = p.basic_auth(u, pw);
    }
    Ok(Some(p))
}

/// Apply the version policy to a (blocking or async) `ClientBuilder`.
macro_rules! apply_version {
    ($b:expr, $version:expr, $proxied:expr) => {{
        let b = $b;
        match $version {
            HttpVersion::Auto => b,
            HttpVersion::Http1Only => b.http1_only(),
            HttpVersion::Http2PriorKnowledge => b.http2_prior_knowledge(),
            #[cfg(all(feature = "http3", reqwest_unstable))]
            HttpVersion::Http3 if !$proxied => b.http3_prior_knowledge(),
            HttpVersion::Http3 => b,
        }
    }};
}

/// Redirects to another origin followed by [`send`] for one request.
const MAX_CROSS_ORIGIN_REDIRECTS: usize = 10;

fn is_web(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
}

/// reqwest's default policy, but stop at a redirect to another origin.
fn same_origin_redirects() -> redirect::Policy {
    redirect::Policy::custom(|attempt| {
        let next = attempt.url();
        let leaves = attempt
            .previous()
            .last()
            .is_some_and(|previous| previous.origin() != next.origin());
        // Other schemes go on to reqwest, which reports the error.
        if leaves && is_web(next) {
            attempt.stop()
        } else {
            redirect::Policy::default().redirect(attempt)
        }
    })
}

/// Where a response that stopped at a redirect points to, if it did.
fn redirect_target(status: StatusCode, from: &Url, headers: &HeaderMap) -> Option<Url> {
    if !matches!(status.as_u16(), 301 | 302 | 303 | 307 | 308) {
        return None;
    }
    let location = headers.get(header::LOCATION)?.as_bytes();
    let mut to = from.join(std::str::from_utf8(location).ok()?).ok()?;
    // Credentials come from the user, never from a server's answer.
    let _ = to.set_username("");
    let _ = to.set_password(None);
    (is_web(&to) && to.origin() != from.origin()).then_some(to)
}

/// Adapt request headers to a redirect from `from` to another origin: no
/// credentials (as reqwest does), and never the path or query of a `Referer`.
fn leave_origin(headers: &mut HeaderMap, from: &Url, to: &Url) {
    for name in [
        header::AUTHORIZATION,
        header::COOKIE,
        header::PROXY_AUTHORIZATION,
        header::WWW_AUTHENTICATE,
    ] {
        headers.remove(name);
    }
    headers.remove("cookie2");
    let Some(referer) = headers.remove(header::REFERER) else {
        return;
    };
    let origin = referer.to_str().ok().and_then(synthesize_origin_referer);
    // Nothing about an https page goes out in clear text, be it the one that
    // redirects or the one a user's Referer names.
    let from_https =
        from.scheme() == "https" || origin.as_ref().is_some_and(|o| o.starts_with("https:"));
    if from_https && to.scheme() == "http" {
        return;
    }
    if let Some(origin) = origin
        && let Ok(origin) = HeaderValue::from_str(&origin)
    {
        headers.insert(header::REFERER, origin);
    }
}

/// Send a request without a body, following redirects to other origins with
/// a safe `Referer` (see the [module documentation](self)).
///
/// `client` comes from [`build_download_client`]; any other client follows
/// the redirects itself. After too many redirects the last response is
/// returned, with its 3xx status.
///
/// # Errors
///
/// Same as [`reqwest::blocking::Client::execute`].
#[doc(hidden)]
pub fn send(client: &Client, req: RequestBuilder) -> reqwest::Result<Response> {
    let mut request = req.build()?;
    let mut hops = 0;
    loop {
        let next = request.try_clone();
        let resp = client.execute(request)?;
        let target = redirect_target(resp.status(), resp.url(), resp.headers());
        let (Some(mut next), Some(to)) = (next, target) else {
            return Ok(resp);
        };
        if hops == MAX_CROSS_ORIGIN_REDIRECTS {
            return Ok(resp);
        }
        hops += 1;
        leave_origin(next.headers_mut(), resp.url(), &to);
        *next.url_mut() = to;
        request = next;
    }
}

/// [`send`] for the async client.
pub(crate) async fn send_async(
    client: &reqwest::Client,
    req: reqwest::RequestBuilder,
) -> reqwest::Result<reqwest::Response> {
    let mut request = req.build()?;
    let mut hops = 0;
    loop {
        let next = request.try_clone();
        let resp = client.execute(request).await?;
        let target = redirect_target(resp.status(), resp.url(), resp.headers());
        let (Some(mut next), Some(to)) = (next, target) else {
            return Ok(resp);
        };
        if hops == MAX_CROSS_ORIGIN_REDIRECTS {
            return Ok(resp);
        }
        hops += 1;
        leave_origin(next.headers_mut(), resp.url(), &to);
        *next.url_mut() = to;
        request = next;
    }
}

/// Build a blocking client honouring the proxy configuration.
///
/// # Errors
///
/// Returns [`KgetError::Protocol`] when the proxy is enabled without a URL or
/// the URL is invalid.
pub fn build_client(proxy: &ProxyConfig, opts: &ClientOptions) -> Result<Client, KgetError> {
    blocking_client(proxy, opts, redirect::Policy::default())
}

/// [`build_client`] for requests that may carry a `Referer`: stops at a
/// redirect to another origin, which [`send`] then follows.
///
/// # Errors
///
/// Same as [`build_client`].
#[doc(hidden)]
pub fn build_download_client(
    proxy: &ProxyConfig,
    opts: &ClientOptions,
) -> Result<Client, KgetError> {
    blocking_client(proxy, opts, same_origin_redirects())
}

fn blocking_client(
    proxy: &ProxyConfig,
    opts: &ClientOptions,
    redirects: redirect::Policy,
) -> Result<Client, KgetError> {
    let mut b = Client::builder()
        .user_agent(USER_AGENT)
        .referer(false)
        .redirect(redirects)
        .connect_timeout(opts.connect_timeout)
        .timeout(opts.io_timeout);
    if let Some(p) = make_proxy(proxy)? {
        b = b.proxy(p);
    }
    b = apply_version!(b, opts.http_version, proxy.enabled);
    #[cfg(test)]
    let b = b.tls_danger_accept_invalid_certs(true); // local TLS servers
    b.build()
        .map_err(|e| KgetError::Protocol(format!("Failed to create HTTP client: {e}")))
}

/// Build an async client (used by the turbo engine) honouring the proxy
/// configuration.
///
/// The I/O timeout applies to each read (`read_timeout`), never to the whole
/// transfer. HTTP/2 uses adaptive flow-control windows so a single connection
/// can carry several fast streams.
///
/// # Errors
///
/// Same as [`build_client`].
pub fn build_async_client(
    proxy: &ProxyConfig,
    opts: &ClientOptions,
) -> Result<reqwest::Client, KgetError> {
    async_client(proxy, opts, redirect::Policy::default())
}

/// [`build_async_client`] for requests that may carry a `Referer`: stops at
/// a redirect to another origin, which [`send_async`] then follows.
pub(crate) fn build_async_download_client(
    proxy: &ProxyConfig,
    opts: &ClientOptions,
) -> Result<reqwest::Client, KgetError> {
    async_client(proxy, opts, same_origin_redirects())
}

fn async_client(
    proxy: &ProxyConfig,
    opts: &ClientOptions,
    redirects: redirect::Policy,
) -> Result<reqwest::Client, KgetError> {
    let mut b = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .referer(false)
        .redirect(redirects)
        .connect_timeout(opts.connect_timeout)
        .http2_adaptive_window(true);
    if let Some(t) = opts.io_timeout {
        b = b.read_timeout(t);
    }
    if let Some(p) = make_proxy(proxy)? {
        b = b.proxy(p);
    }
    b = apply_version!(b, opts.http_version, proxy.enabled);
    #[cfg(test)]
    let b = b.tls_danger_accept_invalid_certs(true); // local TLS servers
    // The HTTP/3 (QUIC) endpoint binds its UDP socket to the current runtime:
    // outside one, bind it to the shared download runtime.
    let rt = if opts.http_version == HttpVersion::Http3
        && tokio::runtime::Handle::try_current().is_err()
    {
        Some(io_runtime()?)
    } else {
        None
    };
    let _guard = rt.map(|rt| rt.enter());
    b.build()
        .map_err(|e| KgetError::Protocol(format!("Failed to create HTTP client: {e}")))
}

/// Add a scheme to a bare `host:port` proxy address according to its type.
pub fn normalize_proxy_url(url: &str, kind: ProxyType) -> String {
    let url = url.trim();
    if url.contains("://") {
        return url.to_string();
    }
    match kind {
        ProxyType::Http => format!("http://{url}"),
        ProxyType::Https => format!("https://{url}"),
        // socks5h: DNS is resolved by the proxy (no DNS leak)
        ProxyType::Socks5 => format!("socks5h://{url}"),
    }
}

/// The origin of an `http`/`https` URL as a `Referer` value
/// (`scheme://host[:port]/`); never its user info, path or query.
///
/// Some mirrors reject downloads that arrive without one.
pub fn synthesize_origin_referer(target_url: &str) -> Option<String> {
    let parsed = url::Url::parse(target_url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    Some(format!("{}/", parsed.origin().ascii_serialization()))
}

/// `headers` for a file download from `url`: with `auto_referer`, adds the
/// origin `Referer` unless the user already supplied one.
pub(crate) fn download_headers(
    url: &str,
    headers: &[(String, String)],
    auto_referer: bool,
) -> Vec<(String, String)> {
    let mut headers = headers.to_vec();
    if auto_referer
        && !headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("referer"))
        && let Some(origin) = synthesize_origin_referer(url)
    {
        headers.push(("Referer".to_string(), origin));
    }
    headers
}

/// Apply user-supplied headers, skipping names/values that are not valid HTTP.
pub fn apply_headers(mut req: RequestBuilder, headers: &[(String, String)]) -> RequestBuilder {
    for (name, value) in headers {
        if let (Ok(n), Ok(v)) = (
            reqwest::header::HeaderName::from_bytes(name.as_bytes()),
            reqwest::header::HeaderValue::from_str(value),
        ) {
            req = req.header(n, v);
        }
    }
    req
}

/// [`apply_headers`] for the async client.
pub fn apply_headers_async(
    mut req: reqwest::RequestBuilder,
    headers: &[(String, String)],
) -> reqwest::RequestBuilder {
    for (name, value) in headers {
        if let (Ok(n), Ok(v)) = (
            reqwest::header::HeaderName::from_bytes(name.as_bytes()),
            reqwest::header::HeaderValue::from_str(value),
        ) {
            req = req.header(n, v);
        }
    }
    req
}

/// Delay requested by a `Retry-After: <seconds>` header (capped at 5 minutes).
pub fn retry_after(resp: &Response) -> Option<Duration> {
    retry_after_header(resp.headers())
}

/// [`retry_after`] on a raw header map (works for blocking and async responses).
pub fn retry_after_header(headers: &reqwest::header::HeaderMap) -> Option<Duration> {
    headers
        .get(reqwest::header::RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()
        .map(|s| Duration::from_secs(s.min(300)))
}

/// Exponential backoff: 500 ms, 1 s, 2 s, … capped at 30 s.
pub fn backoff_delay(attempt: u32) -> Duration {
    let ms = 500u64.saturating_mul(1u64 << attempt.saturating_sub(1).min(6));
    Duration::from_millis(ms.min(30_000))
}

/// Whether a status code is worth retrying (rate limiting, timeouts, 5xx).
pub fn is_transient_status(status: u16) -> bool {
    matches!(status, 408 | 429) || (500..=599).contains(&status)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_version_names_round_trip() {
        for v in [
            HttpVersion::Auto,
            HttpVersion::Http1Only,
            HttpVersion::Http2PriorKnowledge,
            HttpVersion::Http3,
        ] {
            assert_eq!(v.as_str().parse::<HttpVersion>().unwrap(), v);
            let json = serde_json::to_string(&v).unwrap();
            assert_eq!(serde_json::from_str::<HttpVersion>(&json).unwrap(), v);
        }
        assert_eq!(
            "HTTP/2".parse::<HttpVersion>().unwrap(),
            HttpVersion::Http2PriorKnowledge
        );
        assert!("4".parse::<HttpVersion>().is_err());
        assert_eq!(
            HttpVersion::Http3.ensure_available().is_ok(),
            HttpVersion::http3_available()
        );
        let c: crate::config::OptimizationConfig =
            serde_json::from_str(r#"{"http_version":"1.1"}"#).unwrap();
        assert_eq!(c.http_version, Some(HttpVersion::Http1Only));
    }

    #[test]
    fn normalizes_bare_proxy_addresses() {
        assert_eq!(normalize_proxy_url("h:1", ProxyType::Http), "http://h:1");
        assert_eq!(
            normalize_proxy_url("h:1", ProxyType::Socks5),
            "socks5h://h:1"
        );
        assert_eq!(
            normalize_proxy_url("socks5://h:1", ProxyType::Http),
            "socks5://h:1"
        );
    }

    #[test]
    fn proxy_url_has_the_user_and_password() {
        let mut proxy = ProxyConfig {
            url: Some("h:1080".into()),
            username: Some("me@x".into()),
            password: Some("a:b/c'd%41".into()),
            proxy_type: ProxyType::Socks5,
            ..ProxyConfig::default()
        };
        assert!(proxy_url(&proxy).unwrap().is_none(), "not enabled");
        proxy.enabled = true;
        let url = proxy_url(&proxy).unwrap().unwrap();
        assert_eq!(url.as_str(), "socks5h://me%40x:a%3Ab%2Fc%27d%2541@h:1080");
        proxy.url = None;
        assert!(proxy_url(&proxy).is_err());
    }

    #[test]
    fn enabled_proxy_without_url_is_an_error() {
        let proxy = ProxyConfig {
            enabled: true,
            ..ProxyConfig::default()
        };
        assert!(build_client(&proxy, &ClientOptions::default()).is_err());
    }

    #[test]
    fn socks_proxy_is_accepted() {
        let proxy = ProxyConfig {
            enabled: true,
            url: Some("socks5://127.0.0.1:1080".into()),
            proxy_type: ProxyType::Socks5,
            ..ProxyConfig::default()
        };
        assert!(build_client(&proxy, &ClientOptions::default()).is_ok());
        let h2 = ClientOptions::default().with_http_version(HttpVersion::Http2PriorKnowledge);
        assert!(build_async_client(&proxy, &h2).is_ok());
    }

    #[test]
    fn http3_request_with_proxy_falls_back() {
        // QUIC cannot use the proxy; the client must still build (as Auto).
        let proxy = ProxyConfig {
            enabled: true,
            url: Some("http://127.0.0.1:3128".into()),
            ..ProxyConfig::default()
        };
        let opts = ClientOptions::default().with_http_version(HttpVersion::Http3);
        build_async_client(&proxy, &opts).unwrap();
        build_async_client(&ProxyConfig::default(), &opts).unwrap();
    }

    /// Live check of the HTTP/3 path:
    /// `RUSTFLAGS="--cfg reqwest_unstable" cargo test --features http3 --lib -- --ignored live_http3`
    #[cfg(all(feature = "http3", reqwest_unstable))]
    #[test]
    #[ignore = "needs network access to an HTTP/3 server"]
    fn live_http3_request() {
        let opts = ClientOptions::default().with_http_version(HttpVersion::Http3);
        let client = build_async_client(&ProxyConfig::default(), &opts).unwrap();
        let version = io_runtime().unwrap().block_on(async {
            let resp = client
                .head("https://cloudflare-quic.com/")
                .version(reqwest::Version::HTTP_3)
                .send()
                .await
                .unwrap();
            resp.version()
        });
        assert_eq!(version, reqwest::Version::HTTP_3);
    }

    #[test]
    fn backoff_grows_and_caps() {
        assert_eq!(backoff_delay(1), Duration::from_millis(500));
        assert_eq!(backoff_delay(2), Duration::from_secs(1));
        assert!(backoff_delay(20) <= Duration::from_secs(30));
    }

    #[test]
    fn origin_referer_synthesis() {
        for (url, want) in [
            (
                "https://cdn.example.com/downloads/setup.exe",
                Some("https://cdn.example.com/"),
            ),
            (
                "http://user:secret@example.com:8080/private/a.zip?token=123#x",
                Some("http://example.com:8080/"),
            ),
            ("https://example.com:443/a", Some("https://example.com/")),
            ("http://[::1]:81/a", Some("http://[::1]:81/")),
            ("ftp://files.example.com/file.bin", None),
            ("not a url", None),
        ] {
            assert_eq!(synthesize_origin_referer(url).as_deref(), want, "{url}");
        }
    }

    #[test]
    fn download_headers_add_a_referer_only_when_wanted() {
        let url = "https://example.com/a";
        assert_eq!(
            download_headers(url, &[], true),
            [("Referer".to_string(), "https://example.com/".to_string())]
        );
        assert!(download_headers(url, &[], false).is_empty());
        let user = vec![("rEfErEr".to_string(), "https://mine/".to_string())];
        assert_eq!(download_headers(url, &user, true), user);
    }

    #[test]
    fn leaving_an_origin_never_reveals_a_path() {
        let page = "https://mine.example/page?token=1";
        for (from, to, referer, want) in [
            (
                "https://a/x",
                "https://b/y",
                page,
                Some("https://mine.example/"),
            ),
            ("http://a/x", "http://b/y", page, None),
            (
                "http://a/x",
                "http://b/y",
                "http://m/p?t=1",
                Some("http://m/"),
            ),
            ("https://a/x", "http://b/y", "http://m/p", None),
            (
                "http://a/x",
                "https://a/x",
                page,
                Some("https://mine.example/"),
            ),
            ("https://a/x", "http://b/y", page, None),
            ("https://a/x", "http://a/x", "https://a/", None),
            ("https://a/x", "https://b/y", "not a url", None),
        ] {
            let mut headers = HeaderMap::new();
            headers.insert(header::REFERER, HeaderValue::from_static(referer));
            headers.insert(header::AUTHORIZATION, HeaderValue::from_static("Bearer t"));
            headers.insert(header::COOKIE, HeaderValue::from_static("s=1"));
            headers.insert(header::RANGE, HeaderValue::from_static("bytes=0-0"));
            leave_origin(&mut headers, &from.parse().unwrap(), &to.parse().unwrap());
            let got = headers.remove(header::REFERER);
            assert_eq!(
                got.as_ref().map(|v| v.to_str().unwrap()),
                want,
                "{from} {to}"
            );
            assert_eq!(headers.len(), 1, "only Range stays: {headers:?}");
        }
    }

    #[test]
    fn only_redirects_to_another_web_origin_are_followed_here() {
        let from: Url = "https://a/dir/x".parse().unwrap();
        let target = |status: u16, location: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(header::LOCATION, location.parse().unwrap());
            redirect_target(StatusCode::from_u16(status).unwrap(), &from, &headers)
                .map(|u| u.to_string())
        };
        for status in [301, 302, 303, 307, 308] {
            assert_eq!(target(status, "//b/y").as_deref(), Some("https://b/y"));
        }
        assert_eq!(target(302, "http://a/x").as_deref(), Some("http://a/x"));
        assert_eq!(target(302, "https://u:p@b/").as_deref(), Some("https://b/"));
        assert_eq!(target(302, "/other"), None);
        assert_eq!(target(302, "ftp://b/y"), None);
        assert_eq!(target(200, "https://b/y"), None);
        assert_eq!(target(304, "https://b/y"), None);
    }

    /// `Referer` of every request a server got.
    type Seen = std::sync::Arc<std::sync::Mutex<Vec<Option<String>>>>;
    const SIZE: usize = 5 * 1024 * 1024;

    /// Read one request and answer it: a redirect to `location`, or `SIZE`
    /// bytes with range support.
    fn answer(
        stream: &mut (impl std::io::Read + std::io::Write),
        location: Option<&str>,
        log: &Seen,
    ) {
        use std::io::BufRead;
        let mut head = Vec::new();
        let mut reader = std::io::BufReader::new(&mut *stream);
        while !head.ends_with(b"\r\n\r\n") {
            if reader.read_until(b'\n', &mut head).unwrap_or(0) == 0 {
                return;
            }
        }
        let head = String::from_utf8(head).unwrap();
        let field = |name: &str| {
            head.lines()
                .filter_map(|l| l.split_once(": "))
                .find(|(n, _)| n.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.to_string())
        };
        log.lock().unwrap().push(field("referer"));
        if let Some(location) = location {
            let _ = write!(
                stream,
                "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            return;
        }
        let (status, start, end) = match field("range") {
            Some(range) => {
                let (a, b) = range["bytes=".len()..].split_once('-').unwrap();
                let end = b.parse().map_or(SIZE, |b: usize| b + 1);
                ("206 Partial Content", a.parse().unwrap(), end)
            }
            None => ("200 OK", 0, SIZE),
        };
        let _ = write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {start}-{}/{SIZE}\r\nConnection: close\r\n\r\n",
            end - start,
            end - 1
        );
        if !head.starts_with("HEAD") {
            let _ = stream.write_all(&vec![7u8; end - start]);
        }
    }

    /// A plain `http` server with the file: (origin, log).
    fn http_target() -> (String, Seen) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let seen = Seen::default();
        let log = seen.clone();
        std::thread::spawn(move || {
            for mut tcp in listener.incoming().flatten() {
                let log = log.clone();
                std::thread::spawn(move || answer(&mut tcp, None, &log));
            }
        });
        (origin, seen)
    }

    /// An `https` server that redirects everything: (origin, log).
    fn https_redirect(location: String) -> (String, Seen) {
        use std::sync::Arc;
        let made = rcgen::generate_simple_self_signed(["localhost".to_string()]).unwrap();
        let key = rustls::pki_types::PrivatePkcs8KeyDer::from(made.signing_key.serialize_der());
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![made.cert.der().clone()], key.into())
            .unwrap();
        let config = Arc::new(config);
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!(
            "https://localhost:{}",
            listener.local_addr().unwrap().port()
        );
        let seen = Seen::default();
        let log = seen.clone();
        std::thread::spawn(move || {
            for tcp in listener.incoming().flatten() {
                let (config, location, log) = (config.clone(), location.clone(), log.clone());
                std::thread::spawn(move || {
                    let conn = rustls::ServerConnection::new(config).unwrap();
                    let mut tls = rustls::StreamOwned::new(conn, tcp);
                    answer(&mut tls, Some(&location), &log);
                    tls.conn.send_close_notify();
                    let _ = std::io::Write::flush(&mut tls);
                });
            }
        });
        (origin, seen)
    }

    /// KGE-121: nothing about the `https` page reaches a plain `http` host,
    /// in the simple and in the turbo downloader.
    #[test]
    fn https_to_http_sends_no_referer_at_all() {
        let user = [(
            "Referer".to_string(),
            "https://mine.example/page?a=1".to_string(),
        )];
        for turbo in [false, true] {
            for (auto_referer, headers) in [(true, &[][..]), (false, &[][..]), (true, &user[..])] {
                let (target, target_seen) = http_target();
                let (mirror, mirror_seen) = https_redirect(format!("{target}/file.bin"));
                let url = format!("{mirror}/dir/file.bin?token=secret");
                let dir = tempfile::tempdir().unwrap();
                let out = dir.path().join("file.bin").to_string_lossy().into_owned();
                let optimizer = crate::Optimizer::from_config(crate::config::OptimizationConfig {
                    auto_referer,
                    max_connections: 2,
                    ..Default::default()
                });
                let proxy = ProxyConfig::default();
                if turbo {
                    let mut dl =
                        crate::AdvancedDownloader::new(url, out.clone(), true, proxy, optimizer)
                            .unwrap();
                    dl.set_extra_headers(headers.to_vec());
                    dl.download().unwrap();
                } else {
                    let options = crate::DownloadOptions {
                        quiet_mode: true,
                        output_path: Some(out.clone()),
                        extra_headers: headers.to_vec(),
                        ..Default::default()
                    };
                    crate::download_to_path(&url, proxy, optimizer, options, None).unwrap();
                }
                assert_eq!(std::fs::metadata(out).unwrap().len(), SIZE as u64);
                let want = match headers.first() {
                    Some((_, v)) => Some(v.clone()),
                    None => auto_referer.then(|| format!("{mirror}/")),
                };
                let mirror_seen = mirror_seen.lock().unwrap();
                assert!(!mirror_seen.is_empty());
                assert!(mirror_seen.iter().all(|r| *r == want), "{mirror_seen:?}");
                let target_seen = target_seen.lock().unwrap();
                assert!(!target_seen.is_empty());
                assert!(target_seen.iter().all(Option::is_none), "{target_seen:?}");
            }
        }
    }

    #[test]
    fn apply_headers_adds_nothing_by_itself() {
        let client = reqwest::blocking::Client::new();
        let req = apply_headers(client.get("https://example.com/a"), &[]);
        assert!(req.build().unwrap().headers().is_empty());
    }
}
