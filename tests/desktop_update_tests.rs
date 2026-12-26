//! `kget update --wait-pid` on Windows and Linux, from the download to the
//! new files in place, with a fake release server (the macOS one is in
//! `app_update_tests.rs`). The "installed" app is a `kget-gui` and a `kget`
//! in a temporary folder, named by `KGET_UPDATE_EXE`; with `KGET_TEST` set,
//! no installer runs and nothing is opened, only recorded.
#![cfg(all(any(windows, target_os = "linux"), target_arch = "x86_64"))]

mod common;

use kget::self_update::{binary_asset, gui_asset};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use tempfile::TempDir;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const VERSION: &str = "99.0.0";

fn assets() -> [String; 2] {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    [
        gui_asset(VERSION, os, arch).unwrap(),
        binary_asset(VERSION, os, arch, cfg!(target_env = "musl")).unwrap(),
    ]
}

struct Fixture {
    root: TempDir,
    server: MockServer,
}

struct Killed(Child);

impl Drop for Killed {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Fixture {
    /// `new <file>` released for each file, sent after `delay`; `sums`
    /// changes the published SHA-256.
    async fn new(sums: impl Fn(String) -> String, delay: Duration) -> Self {
        Self::slow(sums, delay, Duration::ZERO).await
    }

    /// The question for the newest release is answered after `answer`.
    async fn slow(sums: impl Fn(String) -> String, delay: Duration, answer: Duration) -> Self {
        let root = TempDir::new().unwrap();
        std::fs::create_dir(root.path().join("app")).unwrap();
        std::fs::create_dir(root.path().join("config")).unwrap();
        let server = MockServer::start().await;
        let get = |at: String, answer: ResponseTemplate| {
            Mock::given(method("GET"))
                .and(path(at))
                .respond_with(answer)
                .mount(&server)
        };
        let mut lines = String::new();
        let mut listed = Vec::new();
        let sums_name = format!("SHA256SUMS-{VERSION}.txt");
        for name in assets() {
            let body = format!("new {name}");
            let hash = sums(format!("{:x}", Sha256::digest(&body)));
            lines += &format!("{hash}  {name}\n");
            let answer = ResponseTemplate::new(200).set_body_string(body);
            get(format!("/{name}"), answer.set_delay(delay)).await;
            listed.push(name);
        }
        get(
            format!("/{sums_name}"),
            ResponseTemplate::new(200).set_body_string(lines),
        )
        .await;
        listed.push(sums_name);
        let listed: Vec<Value> = listed
            .iter()
            .map(|n| json!({"name": n, "browser_download_url": format!("{}/{n}", server.uri())}))
            .collect();
        let release = json!({
            "tag_name": format!("v{VERSION}"),
            "html_url": format!("https://github.com/davimf721/KGet/releases/tag/v{VERSION}"),
            "assets": listed,
        });
        get(
            "/latest".into(),
            ResponseTemplate::new(200)
                .set_body_json(release)
                .set_delay(answer),
        )
        .await;
        let f = Self { root, server };
        for name in ["kget-gui", "kget"] {
            std::fs::write(f.installed(name), "old").unwrap();
        }
        f
    }

    fn installed(&self, name: &str) -> PathBuf {
        let name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
        self.root.path().join("app").join(name)
    }

    fn contents(&self) -> [String; 2] {
        ["kget-gui", "kget"].map(|n| std::fs::read_to_string(self.installed(n)).unwrap())
    }

    /// How many files the folder of the app has.
    fn files(&self) -> usize {
        std::fs::read_dir(self.root.path().join("app"))
            .unwrap()
            .count()
    }

    fn update(&self, app_pid: u32) -> Killed {
        let mut c = Command::new(common::kget());
        c.args(["update", "--jsonl", "--relaunch", "--wait-pid"])
            .arg(app_pid.to_string())
            .env("KGET_TEST", "1")
            .env("KGET_CONFIG_DIR", self.root.path().join("config"))
            .env("KGET_RUNTIME_DIR", self.root.path().join("config"))
            .env("KGET_KEYCHAIN", "off")
            .env("KGET_UPDATE_URL", format!("{}/latest", self.server.uri()))
            .env("KGET_UPDATE_EXE", self.installed("kget"))
            .env(
                "KGET_OPEN_COMMAND",
                format!("record:{}", self.root.path().join("opened").display()),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        for name in ["APPIMAGE", "APPDIR", "SCOOP", "SCOOP_GLOBAL"] {
            c.env_remove(name);
        }
        for proxy in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
            c.env_remove(proxy).env_remove(proxy.to_lowercase());
        }
        Killed(c.spawn().unwrap())
    }

    /// What the app that opens next reads.
    fn result(&self) -> Option<Value> {
        let text = std::fs::read(self.root.path().join("config/update-result.json")).ok()?;
        serde_json::from_slice(&text).ok()
    }
}

/// Stands for the open app: a kget that waits for its stdin.
fn open_app() -> Killed {
    let mut c = Command::new(common::kget());
    c.arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    Killed(c.spawn().unwrap())
}

/// Events up to the end of the output, or to `last`. On Windows a copy of
/// kget writes them, after the first process has ended.
fn events(update: &mut Killed, last: &str) -> Vec<Value> {
    let mut events: Vec<Value> = Vec::new();
    for line in BufReader::new(update.0.stdout.take().unwrap()).lines() {
        events.push(serde_json::from_str(&line.unwrap()).expect("every line is JSON"));
        if events.last().unwrap()["event"] == last {
            break;
        }
    }
    events
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn both_programs_are_replaced_once_the_app_quits() {
    let f = Fixture::new(|h| h, Duration::ZERO).await;
    let mut app = open_app();
    let mut update = f.update(app.0.id());
    let events = events(&mut update, "update_ready");
    let mut names: Vec<_> = events
        .iter()
        .map(|e| e["event"].as_str().unwrap())
        .collect();
    names.dedup();
    assert_eq!(names.first(), Some(&"update"), "{events:?}");
    assert_eq!(names.last(), Some(&"update_ready"), "{events:?}");
    assert!(names.contains(&"progress") && names.contains(&"phase"));
    assert_eq!(f.contents(), ["old", "old"], "replaced while open");

    let mut stdin = update.0.stdin.take().unwrap();
    stdin.write_all(b"install\n").unwrap();
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(f.contents(), ["old", "old"], "replaced before it quit");
    assert_eq!(f.result(), None);
    app.0.kill().unwrap();
    app.0.wait().unwrap();

    let opened = f.root.path().join("opened");
    let deadline = Instant::now() + Duration::from_secs(30);
    while !opened.exists() {
        let log = std::fs::read_to_string(f.root.path().join("config/update.log"));
        assert!(Instant::now() < deadline, "{:?} {log:?}", f.result());
        std::thread::sleep(Duration::from_millis(50));
    }
    let [gui, kget] = assets();
    assert_eq!(f.contents(), [format!("new {gui}"), format!("new {kget}")]);
    let result = f.result().unwrap();
    assert_eq!(result["updated"], true, "{result}");
    assert_eq!(result["version"], VERSION);
    let opened = std::fs::read_to_string(opened).unwrap();
    assert!(opened.contains("kget-gui"), "{opened}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wrong_sha256_changes_nothing() {
    let f = Fixture::new(|_| "0".repeat(64), Duration::ZERO).await;
    let app = open_app();
    let events = events(&mut f.update(app.0.id()), "");
    assert_eq!(events.last().unwrap()["code"], "update_bad_checksum");
    assert_eq!(
        (f.contents(), f.files()),
        (["old", "old"].map(String::from), 2)
    );
}

/// The server does not answer, so the download cannot see that it was
/// cancelled.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn closing_stdin_cancels_a_stalled_download_and_leaves_nothing() {
    let f = Fixture::new(|h| h, Duration::from_secs(60)).await;
    let app = open_app();
    let mut update = f.update(app.0.id());
    let deadline = Instant::now() + Duration::from_secs(30);
    while f.files() == 2 {
        assert!(Instant::now() < deadline, "the download did not start");
        std::thread::sleep(Duration::from_millis(50));
    }
    let start = Instant::now();
    drop(update.0.stdin.take());
    let events = events(&mut update, "");
    assert!(
        start.elapsed() < Duration::from_secs(20),
        "waited for the server"
    );
    assert_eq!(events.last().unwrap()["event"], "update", "{events:?}");
    assert_eq!(
        (f.contents(), f.files()),
        (["old", "old"].map(String::from), 2)
    );
    assert_eq!(f.result(), None);
}

/// Cancelled while GitHub has not answered yet: nothing is downloaded.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelling_before_the_answer_downloads_nothing() {
    for answer in [2, 60] {
        let f = Fixture::slow(|h| h, Duration::ZERO, Duration::from_secs(answer)).await;
        let app = open_app();
        let mut update = f.update(app.0.id());
        while f.server.received_requests().await.unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let start = Instant::now();
        drop(update.0.stdin.take());
        events(&mut update, "");
        assert!(start.elapsed() < Duration::from_secs(20), "{answer}");
        let asked = f.server.received_requests().await.unwrap();
        assert_eq!(asked.len(), 1, "{answer}: {asked:?}");
        assert_eq!(f.files(), 2);
    }
}
