//! `kget update --wait-pid`, as the macOS app runs it, from the download to
//! the swap: a signed app in a real DMG, served by a fake release server.
//! The "installed" app is in a temporary folder, named by `KGET_UPDATE_EXE`;
//! with `KGET_TEST` set, nothing is opened, only recorded.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

mod common;

use kget::native_host::framing;
use kget::native_host::install::DEFAULT_FIREFOX_EXTENSION_ID;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tempfile::TempDir;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const VERSION: &str = "99.0.0";

/// Starts one program at a time. macOS cannot create a pipe that is closed in
/// other programs from the start: Rust marks it right after. A program that
/// another test starts in between keeps the stdin of an update open, and the
/// update does not see that it was cancelled.
fn spawn(command: &mut Command) -> Child {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    command.spawn().unwrap()
}

fn run(program: &str, args: &[&str]) {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = spawn(&mut command).wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{program} {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A `KGet.app` in `dir` whose main program just waits.
fn make_app(dir: &Path, version: &str) -> PathBuf {
    let app = dir.join("KGet.app");
    let macos = app.join("Contents/MacOS");
    std::fs::create_dir_all(&macos).unwrap();
    std::fs::write(
        app.join("Contents/Info.plist"),
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\">\n<dict>\n\
             <key>CFBundleExecutable</key>\n<string>KGet</string>\n\
             <key>CFBundleIdentifier</key>\n<string>com.davimf721.kget</string>\n\
             <key>CFBundleShortVersionString</key>\n<string>{version}</string>\n</dict>\n</plist>\n"
        ),
    )
    .unwrap();
    let main = macos.join("KGet");
    std::fs::write(&main, "#!/bin/sh\nwhile true; do sleep 0.1; done\n").unwrap();
    std::fs::set_permissions(&main, std::fs::Permissions::from_mode(0o755)).unwrap();
    app
}

struct Fixture {
    root: TempDir,
    server: MockServer,
    app: PathBuf,
}

impl Fixture {
    /// Version 1.0.0 installed and [`VERSION`] released; `sums` changes the
    /// published SHA-256.
    async fn new(sums: impl Fn(String) -> String) -> Self {
        Self::slow(sums, Duration::ZERO, Duration::ZERO).await
    }

    /// The question for the newest release is answered after `delay`, and
    /// the one for its SHA256SUMS after `sums_delay`.
    async fn slow(sums: impl Fn(String) -> String, delay: Duration, sums_delay: Duration) -> Self {
        // Short: the daemon's socket path has at most 103 bytes.
        let root = tempfile::Builder::new().prefix("ku").tempdir().unwrap();
        let dir = |name: &str| {
            let d = root.path().join(name);
            std::fs::create_dir_all(&d).unwrap();
            d
        };
        let app = make_app(&dir("Apps"), "1.0.0");
        std::fs::hard_link(common::kget().path(), app.join("Contents/MacOS/kget-bin"))
            .or_else(|_| {
                std::fs::copy(common::kget().path(), app.join("Contents/MacOS/kget-bin"))
                    .map(|_| ())
            })
            .unwrap();
        dir("config");

        let new = make_app(&dir("new"), VERSION);
        run("codesign", &["-s", "-", "--force", new.to_str().unwrap()]);
        let dmg = root.path().join("new.dmg");
        #[rustfmt::skip]
        run("hdiutil", &["create", "-quiet", "-fs", "HFS+", "-volname", "KGetTest",
            "-srcfolder", root.path().join("new").to_str().unwrap(), dmg.to_str().unwrap()]);
        let bytes = std::fs::read(&dmg).unwrap();

        let server = MockServer::start().await;
        let asset = format!("KGet-{VERSION}-macOS-Native.dmg");
        let sums_name = format!("SHA256SUMS-{VERSION}.txt");
        let hash = sums(format!("{:x}", Sha256::digest(&bytes)));
        let files = [
            (asset.clone(), bytes),
            (sums_name, format!("{hash}  {asset}\n").into_bytes()),
        ];
        let assets: Vec<Value> = files
            .iter()
            .map(|(n, _)| json!({"name": n, "browser_download_url": format!("{}/{n}", server.uri())}))
            .collect();
        let release = json!({
            "tag_name": format!("v{VERSION}"),
            "html_url": format!("https://github.com/davimf721/KGet/releases/tag/v{VERSION}"),
            "assets": assets,
        });
        Mock::given(method("GET"))
            .and(path("/latest"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(release)
                    .set_delay(delay),
            )
            .mount(&server)
            .await;
        for (name, body) in files {
            let wait = if name.starts_with("SHA256SUMS") {
                sums_delay
            } else {
                Duration::ZERO
            };
            Mock::given(method("GET"))
                .and(path(format!("/{name}")))
                .respond_with(
                    ResponseTemplate::new(200)
                        .set_body_bytes(body)
                        .set_delay(wait),
                )
                .mount(&server)
                .await;
        }
        Self { root, server, app }
    }

    fn command(&self, program: &Path) -> Command {
        let mut c = common::isolated(program);
        c.env("KGET_TEST", "1")
            .env("KGET_CONFIG_DIR", self.root.path().join("config"))
            .env("KGET_RUNTIME_DIR", self.root.path().join("config"))
            .env("KGET_KEYCHAIN", "off")
            .env("KGET_UPDATE_URL", format!("{}/latest", self.server.uri()))
            .env("KGET_UPDATE_EXE", self.app.join("Contents/MacOS/kget-bin"))
            .env(
                "KGET_OPEN_COMMAND",
                format!("record:{}", self.root.path().join("opened").display()),
            )
            .env_remove("KGET_DAEMON_TRANSPORT");
        for proxy in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
            c.env_remove(proxy).env_remove(proxy.to_lowercase());
        }
        c
    }

    fn open_the_app(&self) -> Killed {
        let app = self.app.join("Contents/MacOS/KGet");
        Killed(spawn(&mut Command::new(app)))
    }

    fn update(&self, app_pid: u32) -> Killed {
        let mut c = self.command(Path::new(common::kget().path()));
        c.args(["update", "--jsonl", "--relaunch", "--wait-pid"])
            .arg(app_pid.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        Killed(spawn(&mut c))
    }

    fn installed_version(&self) -> String {
        let plist = std::fs::read_to_string(self.app.join("Contents/Info.plist")).unwrap();
        let version = [VERSION, "1.0.0"].into_iter().find(|v| plist.contains(v));
        version.unwrap_or("?").into()
    }

    /// Everything in the folder of the installed app.
    fn apps(&self) -> Vec<String> {
        std::fs::read_dir(self.app.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect()
    }

    fn opened(&self) -> Option<String> {
        std::fs::read_to_string(self.root.path().join("opened")).ok()
    }
}

struct Killed(Child);

impl Drop for Killed {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Killed {
    /// Events up to the end of the output, or to `last`.
    fn events(&mut self, last: &str) -> Vec<Value> {
        let mut events: Vec<Value> = Vec::new();
        for line in BufReader::new(self.0.stdout.take().unwrap()).lines() {
            events.push(serde_json::from_str(&line.unwrap()).expect("every line is JSON"));
            if events.last().unwrap()["event"] == last {
                break;
            }
        }
        events
    }
}

fn names(events: &[Value]) -> Vec<&str> {
    let mut names: Vec<_> = events
        .iter()
        .map(|e| e["event"].as_str().unwrap())
        .collect();
    names.dedup();
    names
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_open_app_is_replaced_once_it_quits_and_opened_again() {
    let f = Fixture::new(|h| h).await;
    let mut app = f.open_the_app();
    let mut daemon = Killed(spawn(
        f.command(&f.app.join("Contents/MacOS/kget-bin"))
            .args(["daemon", "--foreground"])
            .stderr(Stdio::null()),
    ));
    let socket = f.root.path().join("config/daemon.sock");
    let deadline = Instant::now() + Duration::from_secs(40);
    while !socket.exists() {
        assert!(Instant::now() < deadline, "the daemon did not start");
        std::thread::sleep(Duration::from_millis(50));
    }

    let mut update = f.update(app.0.id());
    // `events` drops the reader, as an app that quits does.
    let events = update.events("update_ready");
    assert_eq!(
        names(&events),
        ["update", "progress", "phase", "update_ready"]
    );
    assert_eq!(events.last().unwrap()["version"], VERSION);
    assert_eq!(f.installed_version(), "1.0.0", "replaced while open");
    assert!(
        daemon.0.try_wait().unwrap().is_none(),
        "daemon stopped early"
    );

    update
        .0
        .stdin
        .take()
        .unwrap()
        .write_all(b"install\n")
        .unwrap();
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(f.installed_version(), "1.0.0", "replaced before it quit");
    app.0.kill().unwrap();
    app.0.wait().unwrap();
    // Reaped here, or the update would wait for a process that has ended.
    assert!(daemon.0.wait().unwrap().success());

    let log = || std::fs::read_to_string(f.root.path().join("config/update.log"));
    assert!(update.0.wait().unwrap().success(), "{:?}", log());
    assert_eq!(f.installed_version(), VERSION);
    assert_eq!(f.apps(), ["KGet.app"]);
    let opened = f.opened().expect("the app was not opened again");
    assert!(opened.starts_with("open\t") && opened.trim_end().ends_with("/KGet.app"));
    assert!(!log().unwrap().contains("not stopped"), "{:?}", log());
}

/// A daemon that the kget of the browser extension started is its child, and
/// that kget stays open during the update.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_daemon_that_the_browser_extension_started_is_stopped_too() {
    let f = Fixture::new(|h| h).await;
    let mut app = f.open_the_app();
    let mut host = Killed(spawn(
        f.command(&f.app.join("Contents/MacOS/kget-bin"))
            .args(["native-host", "/x/com.kget.native_host.json"])
            .arg(DEFAULT_FIREFOX_EXTENSION_ID)
            .env("KGET_NATIVE_HOST_DIR", f.root.path().join("nm"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null()),
    ));
    // It starts the daemon to answer, and does not follow it.
    framing::write_message(
        host.0.stdin.as_mut().unwrap(),
        &json!({"id": 1, "type": "version"}),
    )
    .unwrap();
    let reply = framing::read_message(host.0.stdout.as_mut().unwrap(), framing::MAX_OUTGOING);
    let reply = reply.unwrap().unwrap();
    assert!(reply["result"]["daemon"]["pid"].is_u64(), "{reply}");

    let mut update = f.update(app.0.id());
    let events = update.events("update_ready");
    assert_eq!(events.last().unwrap()["event"], "update_ready");
    let mut stdin = update.0.stdin.take().unwrap();
    stdin.write_all(b"install\n").unwrap();
    app.0.kill().unwrap();
    app.0.wait().unwrap();
    let start = Instant::now();
    assert!(update.0.wait().unwrap().success());
    let took = start.elapsed();
    let log = std::fs::read_to_string(f.root.path().join("config/update.log")).unwrap();
    assert_eq!(f.installed_version(), VERSION);
    assert!(!log.contains("not stopped"), "after {took:?}: {log}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_changes_when_the_app_quits_without_asking() {
    let f = Fixture::new(|h| h).await;
    let app = f.open_the_app();
    let mut update = f.update(app.0.id());
    let events = update.events("update_ready");
    assert_eq!(events.last().unwrap()["event"], "update_ready");
    drop(update.0.stdin.take());
    drop(app);
    assert!(update.0.wait().unwrap().success());
    assert_eq!(f.installed_version(), "1.0.0");
    assert_eq!(f.apps(), ["KGet.app"], "the new app was left behind");
    assert_eq!(f.opened(), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wrong_sha256_changes_nothing() {
    let f = Fixture::new(|_| "0".repeat(64)).await;
    let app = f.open_the_app();
    let mut update = f.update(app.0.id());
    let events = update.events("");
    assert_eq!(events.last().unwrap()["event"], "error", "{events:?}");
    assert_eq!(events.last().unwrap()["code"], "update_bad_checksum");
    assert_eq!(update.0.wait().unwrap().code(), Some(1));
    assert_eq!(f.installed_version(), "1.0.0");
    assert_eq!(f.apps(), ["KGet.app"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn says_when_the_app_cannot_be_replaced_where_it_is() {
    let f = Fixture::new(|h| h).await;
    let folder = f.app.parent().unwrap();
    let mode = |m| std::fs::set_permissions(folder, std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o555);
    let events = f.update(1).events("");
    mode(0o755);
    assert_eq!(events[0]["code"], "update_move_app", "{events:?}");

    // And a kget that is not inside the app never touches one.
    let mut c = f.command(Path::new(common::kget().path()));
    c.env("KGET_UPDATE_EXE", common::kget().path())
        .args(["update", "--jsonl", "--wait-pid", "1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped());
    let events = Killed(spawn(&mut c)).events("");
    assert_eq!(events[0]["code"], "update_not_app", "{events:?}");
}

/// Cancelled while GitHub has not answered yet: nothing is downloaded.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelling_before_the_answer_downloads_nothing() {
    for delay in [2, 60] {
        let f = Fixture::slow(|h| h, Duration::from_secs(delay), Duration::ZERO).await;
        let app = f.open_the_app();
        let mut update = f.update(app.0.id());
        while f.server.received_requests().await.unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let start = Instant::now();
        drop(update.0.stdin.take());
        update.events("");
        assert!(update.0.wait().unwrap().success());
        assert!(start.elapsed() < Duration::from_secs(20), "{delay}");
        let asked = f.server.received_requests().await.unwrap();
        assert_eq!(asked.len(), 1, "{delay}: {asked:?}");
        assert_eq!(f.apps(), ["KGet.app"]);
    }
}

/// Cancelled while the SHA256SUMS is on its way: the app is not requested.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelling_before_the_hashes_does_not_ask_for_the_app() {
    let f = Fixture::slow(|h| h, Duration::ZERO, Duration::from_secs(2)).await;
    let app = f.open_the_app();
    let mut update = f.update(app.0.id());
    while f.server.received_requests().await.unwrap().len() < 2 {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    drop(update.0.stdin.take());
    let events = update.events("");
    assert_eq!(names(&events), ["update"], "{events:?}");
    assert!(update.0.wait().unwrap().success());
    let asked = f.server.received_requests().await.unwrap();
    let asked: Vec<_> = asked.iter().map(|r| r.url.path()).collect();
    let sums = format!("/SHA256SUMS-{VERSION}.txt");
    assert_eq!(asked, ["/latest", sums.as_str()]);
    assert_eq!(f.installed_version(), "1.0.0");
    assert_eq!(f.apps(), ["KGet.app"]);
}
