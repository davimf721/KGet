//! `kget update` against a fake release (wiremock). `KGET_UPDATE_EXE` points
//! the command at a file in a temporary folder, so no test replaces a real
//! binary; `KGET_TEST` (set by `.cargo/config.toml`) keeps every package
//! manager and installer from running.

mod common;

use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::Path;
use std::process::{Output, Stdio};
use tempfile::TempDir;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const NEW: &[u8] = b"#!/bin/sh\necho new kget\n";

/// Release file of the `kget` executable for the machine running the test.
fn host_asset(version: &str) -> String {
    kget::self_update::binary_asset(
        version,
        std::env::consts::OS,
        std::env::consts::ARCH,
        cfg!(target_env = "musl"),
    )
    .expect("the release has a binary for this machine")
}

/// A release `v99.0.0` with the host's binary and `SHA256SUMS-99.0.0.txt`;
/// `sum` is the hash written in that file.
async fn fake_release(server: &MockServer, sum: &str) {
    let asset = host_asset("99.0.0");
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/repos/davimf721/KGet/releases/latest"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "tag_name": "v99.0.0",
            "html_url": "https://github.com/davimf721/KGet/releases/tag/v99.0.0",
            "draft": false,
            "prerelease": false,
            "assets": [
                {"name": asset, "browser_download_url": format!("{base}/dl/{asset}")},
                {"name": "SHA256SUMS-99.0.0.txt",
                 "browser_download_url": format!("{base}/dl/SHA256SUMS-99.0.0.txt")},
            ],
        })))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/dl/{asset}")))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(NEW))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/dl/SHA256SUMS-99.0.0.txt"))
        .respond_with(ResponseTemplate::new(200).set_body_string(format!("{sum}  {asset}\n")))
        .mount(server)
        .await;
}

fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// Run `kget update` with `exe` as the "installed" executable.
fn update(server: &MockServer, exe: &Path, extra: &[&str]) -> Output {
    update_with(server, exe, extra, &[])
}

/// `kget update` with `env` added. `KGET_TEST` is set here, not only by
/// `.cargo/config.toml`, so running this binary some other way still
/// starts no package manager.
fn update_with(server: &MockServer, exe: &Path, extra: &[&str], env: &[(&str, &Path)]) -> Output {
    let config = TempDir::new().unwrap();
    common::command()
        .arg("update")
        .args(extra)
        .env("KGET_TEST", "1")
        .env("KGET_CONFIG_DIR", config.path())
        .env("KGET_KEYCHAIN", "off")
        .env(
            "KGET_UPDATE_URL",
            format!("{}/repos/davimf721/KGet/releases/latest", server.uri()),
        )
        .env("KGET_UPDATE_EXE", exe)
        .env_remove("APPIMAGE")
        .env_remove("APPDIR")
        .env_remove("SCOOP")
        .env_remove("SCOOP_GLOBAL")
        .env_remove("HTTP_PROXY")
        .env_remove("HTTPS_PROXY")
        .env_remove("ALL_PROXY")
        .env_remove("http_proxy")
        .env_remove("https_proxy")
        .env_remove("all_proxy")
        .envs(env.iter().map(|(k, v)| (*k, v.as_os_str())))
        .stdin(Stdio::null())
        .output()
        .expect("run kget")
}

/// A standalone `kget` in a fresh folder, outside any package manager's.
fn standalone() -> (TempDir, std::path::PathBuf) {
    let dir = TempDir::new().unwrap();
    let exe = dir
        .path()
        .join(if cfg!(windows) { "kget.exe" } else { "kget" });
    std::fs::write(&exe, b"old kget").unwrap();
    (dir, exe)
}

/// Ends with the test, also when it fails.
struct Daemon(std::process::Child);

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The daemon of `exe`, once it answers in `config`.
fn daemon(exe: &Path, config: &Path) -> Daemon {
    let daemon = common::isolated(exe)
        .args(["daemon", "--foreground"])
        .env("KGET_CONFIG_DIR", config)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start the daemon");
    let daemon = Daemon(daemon);
    let paths = kget::daemon::DaemonPaths::in_dirs(config, config);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while kget::daemon::client::DaemonClient::connect(&paths).is_err() {
        assert!(
            std::time::Instant::now() < deadline,
            "the daemon did not start"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    daemon
}

/// What `kget update` says about the daemon, as `status` events.
fn said_of_the_daemon(out: &Output) -> Vec<String> {
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).expect("every line is JSON"))
        .filter(|e| e["event"] == "status")
        .map(|e| e["message"].as_str().unwrap().to_string())
        .filter(|m| m.contains("daemon"))
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_old_daemon_that_goes_on_is_told_and_not_stopped() {
    let server = MockServer::start().await;
    fake_release(&server, &sha256(NEW)).await;
    let (_dir, exe) = standalone();
    std::fs::copy(common::kget().path(), &exe).unwrap();
    // A short path: on Unix a socket goes in there.
    let config = tempfile::Builder::new().prefix("ku").tempdir().unwrap();
    let env = [
        ("KGET_CONFIG_DIR", config.path()),
        ("KGET_RUNTIME_DIR", config.path()),
    ];

    let mut running = daemon(&exe, config.path());
    let out = update_with(&server, &exe, &["--jsonl", "--yes"], &env);
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(std::fs::read(&exe).unwrap(), NEW);
    let said = said_of_the_daemon(&out);
    assert_eq!(said.len(), 1, "{}", text(&out));
    let version = format!("still {} ", env!("CARGO_PKG_VERSION"));
    assert!(said[0].contains(&version), "{said:?}");
    assert!(said[0].contains("kget daemon stop"), "{said:?}");
    assert!(running.0.try_wait().unwrap().is_none(), "it was stopped");
    drop(running);

    // The daemon of another kget is not its business.
    let (_other_dir, other) = standalone();
    std::fs::copy(common::kget().path(), &other).unwrap();
    let running = daemon(&other, config.path());
    std::fs::write(&exe, b"old kget").unwrap();
    let out = update_with(&server, &exe, &["--jsonl", "--yes"], &env);
    assert!(out.status.success(), "{}", text(&out));
    assert!(said_of_the_daemon(&out).is_empty(), "{}", text(&out));
    drop(running);

    // Without one there is nothing to say.
    std::fs::write(&exe, b"old kget").unwrap();
    let out = update_with(&server, &exe, &["--jsonl", "--yes"], &env);
    assert!(out.status.success(), "{}", text(&out));
    assert!(said_of_the_daemon(&out).is_empty(), "{}", text(&out));
}

/// What is said of a daemon that does not answer: the one of the kget that is
/// updated, or of another. Gives its process too.
#[cfg(unix)]
async fn said_of_a_frozen_daemon(of_another: bool) -> (Vec<String>, u32) {
    let server = MockServer::start().await;
    fake_release(&server, &sha256(NEW)).await;
    let (_dir, exe) = standalone();
    let (_other_dir, other) = standalone();
    let owner = if of_another { &other } else { &exe };
    std::fs::copy(common::kget().path(), owner).unwrap();
    let config = tempfile::Builder::new().prefix("ku").tempdir().unwrap();
    let running = daemon(owner, config.path());
    let pid = running.0.id();
    // SAFETY: a signal to a child of this test that was not waited for.
    assert_eq!(unsafe { libc::kill(pid as i32, libc::SIGSTOP) }, 0);
    let env = [
        ("KGET_CONFIG_DIR", config.path()),
        ("KGET_RUNTIME_DIR", config.path()),
    ];
    let out = update_with(&server, &exe, &["--jsonl", "--yes"], &env);
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(std::fs::read(&exe).unwrap(), NEW);
    (said_of_the_daemon(&out), pid)
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_daemon_that_does_not_answer_is_told_with_its_process() {
    let (said, pid) = said_of_a_frozen_daemon(false).await;
    assert_eq!(said.len(), 1, "{said:?}");
    let process = format!("(process {pid}) does not answer");
    assert!(said[0].contains(&process), "{said:?}");
    assert!(said[0].contains("kget daemon stop"), "{said:?}");
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_frozen_daemon_of_another_kget_is_not_told() {
    let (said, _) = said_of_a_frozen_daemon(true).await;
    assert!(said.is_empty(), "{said:?}");
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_standalone_binary_is_replaced_after_the_checksum() {
    let server = MockServer::start().await;
    fake_release(&server, &sha256(NEW)).await;
    let (dir, exe) = standalone();

    let out = update(&server, &exe, &["--jsonl", "--yes"]);
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(std::fs::read(&exe).unwrap(), NEW);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&exe).unwrap().permissions().mode();
        assert_eq!(mode & 0o111, 0o111, "the new file is executable");
    }
    // No temporary file is left next to it (on Windows, the old one is
    // kept as kget.exe.old until the next update).
    let left: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.ends_with(".old"))
        .collect();
    assert_eq!(left.len(), 1, "{left:?}");

    let events: Vec<Value> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).expect("every line is JSON"))
        .collect();
    assert_eq!(events[0]["event"], "update");
    assert_eq!(events[0]["latest"], "99.0.0");
    assert_eq!(events.last().unwrap()["event"], "completed");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wrong_checksum_changes_nothing() {
    let server = MockServer::start().await;
    fake_release(&server, &"0".repeat(64)).await;
    let (dir, exe) = standalone();

    let out = update(&server, &exe, &["-y"]);
    assert!(!out.status.success());
    assert!(text(&out).contains("does not match"), "{}", text(&out));
    assert_eq!(std::fs::read(&exe).unwrap(), b"old kget");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

/// `retryable` of the `error` event: whether the same may work later.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn says_whether_trying_again_may_work() {
    for (status, retryable) in [(503, true), (429, true), (404, false)] {
        let server = MockServer::start().await;
        // The first one mounted answers.
        Mock::given(method("GET"))
            .and(path(format!("/dl/{}", host_asset("99.0.0"))))
            .respond_with(ResponseTemplate::new(status))
            .mount(&server)
            .await;
        fake_release(&server, &sha256(NEW)).await;
        let (_dir, exe) = standalone();
        let out = update(&server, &exe, &["--jsonl", "--yes"]);
        assert!(!out.status.success(), "{}", text(&out));
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        let last: Value = serde_json::from_str(stdout.lines().last().unwrap()).unwrap();
        assert_eq!(last["event"], "error", "{stdout}");
        assert_eq!(last["code"], "update_failed", "{stdout}");
        assert_eq!(last["retryable"], retryable, "HTTP {status}: {stdout}");
        assert_eq!(std::fs::read(&exe).unwrap(), b"old kget");
    }
}

/// KGE-122: without a terminal nobody can confirm, so the binary stays.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_standalone_binary_needs_yes_without_a_terminal() {
    let server = MockServer::start().await;
    fake_release(&server, &sha256(NEW)).await;
    let (dir, exe) = standalone();

    let out = update(&server, &exe, &[]);
    let t = text(&out);
    assert!(!out.status.success(), "{t}");
    // The resolved path: Windows' TEMP can be a short name (RUNNER~1).
    let shown = std::fs::canonicalize(&exe).unwrap();
    assert!(
        t.contains("--yes") && t.contains(shown.to_str().unwrap()),
        "{t}"
    );

    let out = update(&server, &exe, &["--jsonl"]);
    assert!(!out.status.success(), "{}", text(&out));
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let last: Value = serde_json::from_str(stdout.lines().last().unwrap()).unwrap();
    assert_eq!(last["event"], "error", "{stdout}");
    assert_eq!(last["code"], "confirmation_required", "{stdout}");

    assert_eq!(std::fs::read(&exe).unwrap(), b"old kget");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    let requests = server.received_requests().await.unwrap();
    assert!(
        requests.iter().all(|r| !r.url.path().starts_with("/dl/")),
        "nothing is downloaded before the confirmation"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn check_only_changes_nothing() {
    let server = MockServer::start().await;
    fake_release(&server, &sha256(NEW)).await;
    let (_dir, exe) = standalone();

    let out = update(&server, &exe, &["--check"]);
    assert!(out.status.success(), "{}", text(&out));
    let t = text(&out);
    assert!(t.contains("Installed with: a standalone binary"), "{t}");
    assert!(
        t.contains(&format!("Would download {}", host_asset("99.0.0"))),
        "{t}"
    );
    assert_eq!(std::fs::read(&exe).unwrap(), b"old kget");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn package_managers_are_not_run_under_kget_test() {
    let server = MockServer::start().await;
    fake_release(&server, &sha256(NEW)).await;
    // Homebrew does not exist on Windows (and detection there compares the
    // path in lower case), so Windows checks Scoop, its package manager.
    let (folder, name, manager) = if cfg!(windows) {
        ("scoop/apps/kget/current", "kget.exe", "Scoop")
    } else {
        ("Cellar/kget/1.9.0/bin", "kget", "Homebrew")
    };
    let dir = TempDir::new().unwrap();
    let bin = dir.path().join(folder);
    std::fs::create_dir_all(&bin).unwrap();
    let exe = bin.join(name);
    std::fs::write(&exe, b"old kget").unwrap();

    let out = update(&server, &exe, &[]);
    let t = text(&out);
    assert!(!out.status.success(), "{t}");
    assert!(t.contains(&format!("Installed with: {manager}")), "{t}");
    assert!(t.contains("KGET_TEST is set"), "{t}");
}

/// A kget started from the terminal of another AppImage (an editor)
/// inherits its APPIMAGE: that file must not be taken for KGet's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_programs_appimage_is_left_alone() {
    let server = MockServer::start().await;
    fake_release(&server, &sha256(NEW)).await;
    let (dir, exe) = standalone();
    let editor = dir.path().join("Cursor.AppImage");
    std::fs::write(&editor, b"the editor").unwrap();
    let mount = TempDir::new().unwrap();

    let out = update_with(
        &server,
        &exe,
        &["--yes"],
        &[("APPIMAGE", &editor), ("APPDIR", mount.path())],
    );
    let t = text(&out);
    assert!(out.status.success(), "{t}");
    assert!(t.contains("Installed with: a standalone binary"), "{t}");
    assert_eq!(std::fs::read(&editor).unwrap(), b"the editor");
    assert_eq!(std::fs::read(&exe).unwrap(), NEW);
}
