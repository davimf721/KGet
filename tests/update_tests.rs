//! `kget --check-update` against a fake GitHub (wiremock). No test asks the
//! real GitHub: `KGET_UPDATE_URL` points every run at a local server, and
//! without it `KGET_TEST` (set by `.cargo/config.toml`) refuses to ask.

mod common;

use serde_json::Value;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};
use tempfile::TempDir;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Run `kget --check-update` with its own config directory (no user proxy
/// or settings) and `KGET_UPDATE_URL` set to `url` (or unset).
fn check(url: Option<&str>, extra: &[&str]) -> (Output, Duration) {
    let config = TempDir::new().unwrap();
    let mut cmd = Command::new(common::kget());
    cmd.arg("--check-update")
        .args(extra)
        .env("KGET_CONFIG_DIR", config.path())
        .env("KGET_KEYCHAIN", "off")
        .env_remove("HTTP_PROXY")
        .env_remove("HTTPS_PROXY")
        .env_remove("ALL_PROXY")
        .env_remove("http_proxy")
        .env_remove("https_proxy")
        .env_remove("all_proxy")
        .stdin(Stdio::null());
    match url {
        Some(u) => cmd.env("KGET_UPDATE_URL", u),
        None => cmd.env_remove("KGET_UPDATE_URL"),
    };
    let started = Instant::now();
    let out = cmd.output().expect("run kget");
    (out, started.elapsed())
}

/// [`check`] that must end within `limit`. Tried up to three times: a slow
/// `kget` is slow every time, a machine busy with something else is not.
fn check_within(limit: Duration, url: Option<&str>) -> Output {
    let mut times = Vec::new();
    while times.len() < 3 {
        let (out, took) = check(url, &[]);
        if took < limit {
            return out;
        }
        times.push(took);
    }
    panic!("took {times:?}, more than {limit:?}");
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

async fn fake_release(server: &MockServer, tag: &str) {
    Mock::given(method("GET"))
        .and(path("/repos/davimf721/KGet/releases/latest"))
        .and(header("accept", "application/vnd.github+json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "tag_name": tag,
            "html_url": format!("https://github.com/davimf721/KGet/releases/tag/{tag}"),
            "draft": false,
            "prerelease": false,
        })))
        .mount(server)
        .await;
}

fn latest_url(server: &MockServer) -> String {
    format!("{}/repos/davimf721/KGet/releases/latest", server.uri())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_newer_release_is_reported_in_text_and_jsonl() {
    let server = MockServer::start().await;
    fake_release(&server, "v99.0.0").await;
    let url = latest_url(&server);

    let (out, _) = check(Some(&url), &[]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(
        text.contains(&format!("KGet 99.0.0 is available (you have {VERSION})")),
        "{text}"
    );
    assert!(
        text.contains("https://github.com/davimf721/KGet/releases/tag/v99.0.0"),
        "{text}"
    );

    let (out, _) = check(Some(&url), &["--jsonl"]);
    assert!(out.status.success());
    let lines: Vec<String> = stdout(&out).lines().map(str::to_string).collect();
    assert_eq!(lines.len(), 1, "{lines:?}");
    let v: Value = serde_json::from_str(&lines[0]).unwrap();
    assert_eq!(v["v"], 1);
    assert_eq!(v["event"], "update");
    assert_eq!(v["newer"], true);
    assert_eq!(v["latest"], "99.0.0");
    assert_eq!(v["current"], VERSION);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_same_version_is_up_to_date() {
    let server = MockServer::start().await;
    fake_release(&server, &format!("v{VERSION}")).await;
    let (out, _) = check(Some(&latest_url(&server)), &[]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(
        stdout(&out).trim(),
        format!("KGet {VERSION} is up to date.")
    );
    let (out, _) = check(Some(&latest_url(&server)), &["--jsonl"]);
    let v: Value = serde_json::from_str(stdout(&out).trim()).unwrap();
    assert_eq!(v["newer"], false);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn server_errors_fail_with_a_clear_message() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&server)
        .await;
    let (out, _) = check(Some(&latest_url(&server)), &[]);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(
        err.contains("Could not check for updates") && err.contains("rate limit"),
        "{err}"
    );
    let (out, _) = check(Some(&latest_url(&server)), &["--jsonl"]);
    assert_eq!(out.status.code(), Some(1));
    let v: Value = serde_json::from_str(stdout(&out).trim()).unwrap();
    assert_eq!(v["event"], "error");
    assert_eq!(v["code"], "update_check_failed");
}

#[test]
fn offline_ends_fast_with_a_clear_message() {
    // Nothing listens on port 9 of localhost.
    let out = check_within(
        Duration::from_secs(10),
        Some("http://127.0.0.1:9/releases/latest"),
    );
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(err.contains("Could not check for updates"), "{err}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_that_never_answers_times_out_in_3_seconds() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(30)))
        .mount(&server)
        .await;
    let out = check_within(Duration::from_secs(10), Some(&latest_url(&server)));
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("no answer within 3 s"),
        "{}",
        stderr(&out)
    );
}

/// The check goes through the configured proxy: the release host does not
/// exist, so only the proxy can answer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_proxy_is_used() {
    let proxy = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "tag_name": "v99.0.0",
        })))
        .mount(&proxy)
        .await;
    let (out, _) = check(
        Some("http://kget-update.invalid/repos/davimf721/KGet/releases/latest"),
        &["--proxy", &proxy.uri()],
    );
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("99.0.0 is available"));
    assert_eq!(proxy.received_requests().await.unwrap().len(), 1);
}

#[test]
fn tests_never_ask_the_real_github() {
    let out = check_within(Duration::from_secs(10), None);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("does not ask GitHub"),
        "{}",
        stderr(&out)
    );
}
