//! Secrets in the query of a link (`privacy.hide_link_secrets`): what is saved,
//! what can still be repeated, and the cleaning of the links that an older
//! KGet saved whole. That no text shows a secret is in `redaction_tests.rs`.
//!
//! Every process here has a config directory of its own.

mod common;

use kget::daemon::DaemonPaths;
use kget::daemon::client::DaemonClient;
use kget::daemon::protocol::codes;
use kget::daemon::service::Backend;
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use tempfile::TempDir;
use wiremock::matchers::{method, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// Stands for the secret in every link of these tests.
const MARK: &str = "marked-token";

struct Dirs(TempDir);

impl Dirs {
    fn new() -> Self {
        // Short: a Unix socket goes in here.
        let root = tempfile::Builder::new()
            .prefix("kp")
            .tempdir_in(std::env::temp_dir())
            .unwrap();
        for dir in ["c", "r", "dl"] {
            std::fs::create_dir(root.path().join(dir)).unwrap();
        }
        Self(root)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }

    fn config(&self, text: &str) {
        std::fs::write(self.path("c/config.json"), text).unwrap();
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = common::command();
        cmd.args(args)
            .current_dir(self.path("dl"))
            .env("KGET_CONFIG_DIR", self.path("c"))
            .env("KGET_RUNTIME_DIR", self.path("r"))
            .env("KGET_KEYCHAIN", "off")
            .env_remove("KGET_DAEMON_TRANSPORT")
            .stdin(Stdio::null());
        cmd
    }

    /// Everything a run prints.
    fn run(&self, args: &[&str]) -> String {
        let out = self.command(args).output().unwrap();
        let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
        text += &String::from_utf8_lossy(&out.stderr);
        text
    }

    fn history(&self) -> Vec<Value> {
        let text = self.run(&["--history", "--json", "--history-limit", "0"]);
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("{e}: {text}"))
    }

    /// Links cleaned and not told about, as an app asks for it.
    fn cleaned(&self) -> u64 {
        let text = self.run(&["config", "privacy", "--json"]);
        let event: Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{e}: {text}"));
        assert_eq!(event["event"], "privacy");
        event["link_secrets_cleaned"].as_u64().unwrap()
    }

    /// Files of the config directory with the secret in their bytes.
    fn with_secret(&self) -> Vec<String> {
        let files = std::fs::read_dir(self.path("c")).unwrap();
        let mut names: Vec<_> = files
            .map(|file| file.unwrap())
            .filter(|file| {
                let bytes = std::fs::read(file.path()).unwrap_or_default();
                bytes.windows(MARK.len()).any(|w| w == MARK.as_bytes())
            })
            .map(|file| file.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// Lines typed in the interactive mode.
    fn interactive(&self, lines: &str) {
        use std::io::Write;
        let mut cmd = self.command(&["--interactive"]);
        cmd.stdin(Stdio::piped()).stdout(Stdio::null());
        let mut child = cmd.stderr(Stdio::null()).spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(lines.as_bytes()).unwrap();
        drop(stdin);
        child.wait().unwrap();
    }

    /// The history and queue as KGet 1.9.3 left them, with 40 links that have
    /// a secret and 20 that have none.
    fn old_files(&self) {
        let conn = Connection::open(self.path("c/history.db")).unwrap();
        conn.execute_batch(
            "CREATE TABLE history (
                seq INTEGER PRIMARY KEY, id TEXT NOT NULL UNIQUE, url TEXT NOT NULL,
                filename TEXT NOT NULL, output_dir TEXT NOT NULL, status TEXT NOT NULL,
                domain TEXT NOT NULL DEFAULT '', protocol TEXT, bytes_total INTEGER, sha256 TEXT,
                expected_sha256 TEXT, checksum_ok INTEGER, created_at INTEGER NOT NULL,
                finished_at INTEGER, duration_ms INTEGER, avg_speed INTEGER, error TEXT,
                tags TEXT NOT NULL DEFAULT '');
             PRAGMA user_version = 3;",
        )
        .unwrap();
        for n in 0..60 {
            let query = if n % 3 == 0 {
                format!("page={n}")
            } else {
                format!("X-Amz-Expires=60&X-Amz-Signature={MARK}")
            };
            let url = format!("https://h.example/f{n}.zip?{query}");
            conn.execute(
                "INSERT INTO history (id, url, filename, output_dir, status, created_at, error)
                 VALUES (?1, ?2, ?3, '.', 'failed', ?4, ?5)",
                params![
                    format!("id{n}"),
                    url,
                    format!("f{n}.zip"),
                    1000 + n,
                    format!("HTTP error 403 for {url}")
                ],
            )
            .unwrap();
        }
        let bak = json!([{"url": format!("https://h.example/a?token={MARK}"), "error": "no"}]);
        std::fs::write(self.path("c/history.json.bak"), bak.to_string()).unwrap();
        std::fs::write(
            self.path("c/history.json.corrupt"),
            format!("[{{\"url\":\"https://h.example/a?key={MARK}\""),
        )
        .unwrap();
    }
}

/// `kget daemon`, killed on drop.
struct Daemon(Child, DaemonClient);

impl Daemon {
    fn start(dirs: &Dirs) -> Self {
        let mut cmd = dirs.command(&["daemon", "--foreground", "--download-dir"]);
        cmd.arg(dirs.path("dl"))
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut child = cmd.spawn().unwrap();
        let paths = DaemonPaths::in_dirs(dirs.path("c"), dirs.path("r"));
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            match DaemonClient::connect(&paths) {
                Ok(client) => return Self(child, client),
                Err(e) if Instant::now() > deadline => {
                    let _ = child.kill();
                    panic!("daemon did not start: {e:?}");
                }
                Err(_) => std::thread::sleep(Duration::from_millis(50)),
            }
        }
    }

    fn call(&self, method: &str, params: Value) -> Value {
        Backend::call(&self.1, method, params).unwrap_or_else(|e| panic!("{method}: {e}"))
    }

    fn download(&self, url: &str) -> Value {
        let job = self.call("submit", json!({ "url": url }));
        let done = self.call("wait", json!({"id": job["id"], "timeout_secs": 60}));
        assert_eq!(done["job"]["state"], "completed", "{done}");
        done["job"].clone()
    }

    fn stop(mut self) {
        self.1.shutdown().unwrap();
        self.0.wait().unwrap();
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn in_an_hour() -> u64 {
    let now = std::time::SystemTime::now();
    let now = now.duration_since(std::time::UNIX_EPOCH).unwrap();
    now.as_secs() + 3600
}

/// A server that sends a file only for the right token.
async fn serve() -> (MockServer, String) {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(query_param("token", MARK))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"hello".to_vec()))
        .mount(&server)
        .await;
    let url = format!("http://{}/a.bin?token={MARK}", server.address());
    (server, url)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_download_uses_the_whole_link_and_the_history_marks_what_was_lost() {
    let (_server, url) = serve().await;
    tokio::task::spawn_blocking(move || {
        let dirs = Dirs::new();
        let shown = url.replace(MARK, "***");
        assert!(dirs.run(&["--jsonl", &url]).contains("\"completed\""));
        assert_eq!(std::fs::read(dirs.path("dl/a.bin")).unwrap(), b"hello");
        let entry = &dirs.history()[0];
        assert_eq!(entry["url"], shown.as_str());
        assert_eq!(entry["link_secret_removed"], true);
        assert_eq!(dirs.with_secret(), [""; 0]);
        assert_eq!(dirs.cleaned(), 0, "nothing old was cleaned");

        // The link of the history says why it does not work, and is not
        // recorded as another failed download.
        let text = dirs.run(&["--jsonl", &shown]);
        let last: Value =
            serde_json::from_str(text.lines().rfind(|l| l.starts_with('{')).unwrap()).unwrap();
        assert_eq!(last["code"], "link_secret_removed", "{text}");
        assert_eq!(last["retryable"], false);
        assert_eq!(dirs.history().len(), 1);

        // As before 1.10 with the setting off, for the next downloads.
        dirs.run(&["config", "set", "privacy.hide_link_secrets", "false"]);
        assert!(dirs.run(&["--jsonl", &url]).contains(&url));
        let entries = dirs.history();
        let whole = entries.iter().find(|e| e["url"] == url.as_str()).unwrap();
        assert_eq!(whole["link_secret_removed"], false);
        assert_eq!(
            entries.len(),
            2,
            "what was hidden stays hidden: {entries:?}"
        );
        assert!(entries.iter().any(|e| e["url"] == shown.as_str()));

        // On again: the one saved whole is cleaned at the next opening.
        dirs.run(&["config", "set", "privacy.hide_link_secrets", "true"]);
        assert_eq!(dirs.cleaned(), 1);
        assert_eq!(dirs.with_secret(), [""; 0]);
    })
    .await
    .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_job_repeats_while_the_daemon_has_its_whole_link() {
    let (_server, url) = serve().await;
    tokio::task::spawn_blocking(move || {
        let dirs = Dirs::new();
        let shown = url.replace(MARK, "***");
        let daemon = Daemon::start(&dirs);
        let job = daemon.download(&url);
        assert_eq!(job["job"]["url"], shown.as_str());
        assert_eq!(job["link_secret_removed"], false, "it can be repeated");
        let again = daemon.call("repeat", json!({"id": job["id"]}));
        let again = daemon.call("wait", json!({"id": again["id"], "timeout_secs": 60}));
        assert_eq!(again["job"]["state"], "completed", "{again}");
        // A job that did not finish needs its link after a restart.
        let waiting = daemon.call("submit", json!({"url": url, "scheduled_at": in_an_hour()}));
        daemon.stop();
        assert_eq!(dirs.with_secret(), ["jobs.db"]);
        // Its time comes while the daemon is stopped.
        let conn = Connection::open(dirs.path("c/jobs.db")).unwrap();
        conn.execute(
            "UPDATE jobs SET scheduled_at = 1, info = json_set(info, '$.scheduled_at', 1)
             WHERE id = ?1",
            params![waiting["id"].as_i64()],
        )
        .unwrap();
        drop(conn);

        let daemon = Daemon::start(&dirs);
        let restored = daemon.call("get", json!({"id": job["id"]}));
        assert_eq!(restored["link_secret_removed"], true, "{restored}");
        for (method, params) in [
            ("repeat", json!({"id": job["id"]})),
            ("submit", json!({ "url": shown })),
        ] {
            let error = Backend::call(&daemon.1, method, params).unwrap_err();
            assert_eq!(error.code, codes::LINK_SECRET_REMOVED, "{method}: {error}");
            assert_eq!(error.data.unwrap()["code"], "link_secret_removed");
        }
        assert_eq!(waiting["state"], "queued");
        let done = daemon.call("wait", json!({"id": waiting["id"], "timeout_secs": 60}));
        assert_eq!(done["job"]["state"], "completed", "{done}");
        daemon.stop();
        assert_eq!(dirs.with_secret(), [""; 0]);
    })
    .await
    .unwrap();
}

#[test]
fn the_old_links_are_cleaned_once_and_the_user_is_told_once() {
    let dirs = Dirs::new();
    dirs.old_files();
    assert_eq!(
        dirs.with_secret(),
        ["history.db", "history.json.bak", "history.json.corrupt"]
    );
    // Whoever opens it first, the number is there for the app.
    let entries = dirs.history();
    assert_eq!(entries.len(), 60);
    assert_eq!(dirs.with_secret(), [""; 0]);
    for entry in &entries {
        let url = entry["url"].as_str().unwrap();
        let lost = entry["link_secret_removed"].as_bool().unwrap();
        assert_eq!(url.contains("X-Amz-Expires=60&X-Amz-Signature=***"), lost);
        assert_eq!(url.contains("page="), !lost);
        let error = format!("HTTP error 403 for {url}");
        assert_eq!(entry["error"], error.as_str());
    }
    assert_eq!(dirs.cleaned(), 40);
    assert_eq!(dirs.cleaned(), 40, "until the app says that it told");
    let text = dirs.run(&["config", "privacy"]);
    assert!(text.contains("40 old links"), "{text}");
    dirs.run(&["config", "privacy", "--seen", "40"]);
    assert_eq!(dirs.cleaned(), 0);
}

/// What was not told yet stays when more was cleaned in between.
#[test]
fn only_the_links_that_were_told_stop_counting() {
    let dirs = Dirs::new();
    dirs.old_files();
    assert_eq!(dirs.cleaned(), 40);
    dirs.run(&["config", "privacy", "--seen", "39"]);
    assert_eq!(dirs.cleaned(), 1);
    dirs.run(&["config", "privacy", "--seen", "99"]);
    assert_eq!(dirs.cleaned(), 0);
}

/// The setting is read before anything is cleaned, whichever process is the
/// first one to run after the update.
#[test]
fn nothing_is_cleaned_with_the_setting_off_or_unreadable() {
    let off = r#"{"privacy": {"hide_link_secrets": false}}"#;
    let not_a_bool = r#"{"privacy": {"hide_link_secrets": "no"}}"#;
    let kept = ["history.db", "history.json.bak", "history.json.corrupt"];
    std::thread::scope(|s| {
        for config in [off, not_a_bool, "{\"privacy\"", ""] {
            s.spawn(move || {
                let dirs = Dirs::new();
                dirs.old_files();
                dirs.config(config);
                for args in [
                    &["--history"][..],
                    &["native-host"],
                    &["mcp", "--no-daemon"],
                    &["queue", "list"],
                    &["--rules", "list"],
                ] {
                    dirs.run(args);
                    assert_eq!(dirs.with_secret(), kept, "{config}: {args:?}");
                }
                if config != off {
                    return;
                }
                let daemon = Daemon::start(&dirs);
                let answer = daemon.call("history.query", json!({}));
                assert!(answer.to_string().contains(MARK), "{answer}");
                daemon.stop();
                assert_eq!(dirs.with_secret(), kept, "the daemon");
                assert_eq!(dirs.cleaned(), 0);
                assert_eq!(dirs.with_secret(), kept);
            });
        }
    });
}

/// The daemon may be the first one, and cleans its list of completed jobs too.
#[test]
fn the_daemon_cleans_the_history_and_its_completed_jobs() {
    let dirs = Dirs::new();
    dirs.old_files();
    dirs.config(r#"{"privacy": {"hide_link_secrets": false}}"#);
    let daemon = Daemon::start(&dirs);
    let at = in_an_hour();
    let url = format!("https://h.example/a?token={MARK}");
    let job = daemon.call("submit", json!({"url": url, "scheduled_at": at}));
    daemon.stop();
    // As a completed job of KGet 1.9.3, and one that waits.
    let conn = Connection::open(dirs.path("c/jobs.db")).unwrap();
    let text: String = conn
        .query_row("SELECT info FROM jobs", [], |r| r.get(0))
        .unwrap();
    let mut info: Value = serde_json::from_str(&text).unwrap();
    info["id"] = json!(77);
    info["state"] = json!("completed");
    info.as_object_mut().unwrap().remove("link_secret_removed");
    conn.execute(
        "INSERT INTO jobs (id, state, info, updated_at) VALUES (77, 'completed', ?1, 0)",
        params![info.to_string()],
    )
    .unwrap();
    drop(conn);
    assert!(dirs.with_secret().contains(&"daemon.log".to_string()));
    std::fs::copy(dirs.path("c/daemon.log"), dirs.path("c/daemon.log.1")).unwrap();

    dirs.config("{}");
    let daemon = Daemon::start(&dirs);
    let done = daemon.call("get", json!({"id": 77}));
    assert_eq!(done["link_secret_removed"], true, "{done}");
    let waiting = daemon.call("get", json!({"id": job["id"]}));
    assert_eq!(waiting["link_secret_removed"], false, "{waiting}");
    daemon.call("history.query", json!({}));
    daemon.stop();
    assert_eq!(dirs.with_secret(), ["jobs.db"], "the one that waits");
    assert_eq!(dirs.cleaned(), 40);
}

/// What is typed there is saved for the arrow keys.
#[test]
fn the_interactive_mode_does_not_save_the_secret_of_a_typed_link() {
    let dirs = Dirs::new();
    let line =
        format!("get \"http://me:{MARK}@127.0.0.1:9/f?token={MARK}&v=1\" --retries 0\nexit\n");
    dirs.interactive(&line);
    assert_eq!(dirs.with_secret(), [""; 0]);
    let saved = std::fs::read_to_string(dirs.path("c/repl_history.txt")).unwrap();
    assert!(
        saved.contains("http://127.0.0.1:9/f?token=***&v=1"),
        "{saved}"
    );
    // As an older KGet left it.
    let old = saved.replace("***", MARK);
    let old_file = || std::fs::write(dirs.path("c/repl_history.txt"), &old).unwrap();
    old_file();
    dirs.interactive("exit\n");
    assert_eq!(dirs.with_secret(), [""; 0]);
    old_file();
    dirs.config(r#"{"privacy": {"hide_link_secrets": false}}"#);
    dirs.interactive("exit\n");
    assert_eq!(dirs.with_secret(), ["repl_history.txt"]);
}

/// Two links that look the same once their secret is hidden are two files: the
/// partial data of one is not continued with the other.
#[test]
fn a_partial_download_is_continued_only_with_its_own_link() {
    use std::io::{BufRead, BufReader, Write};
    const SIZE: usize = 4 * 1024 * 1024;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let host = listener.local_addr().unwrap();
    // `key=1` is a file of 1s and stops half way the first time.
    std::thread::spawn(move || {
        let mut stalled = std::collections::HashSet::new();
        for mut stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let (mut line, mut first, mut start) = (String::new(), String::new(), 0);
            while reader.read_line(&mut line).unwrap_or(0) > 2 {
                if first.is_empty() {
                    first = line.clone();
                }
                if let Some(r) = line.to_lowercase().trim().strip_prefix("range: bytes=") {
                    start = r.split('-').next().unwrap().parse().unwrap();
                }
                line.clear();
            }
            let path = first.split(' ').nth(1).unwrap_or_default().to_string();
            let byte = path.bytes().last().unwrap_or(b'0') - b'0';
            let len = SIZE - start;
            let status = if start > 0 {
                "206 Partial Content"
            } else {
                "200 OK"
            };
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {len}\r\nAccept-Ranges: bytes\r\n\
                 Content-Range: bytes {start}-{}/{SIZE}\r\nConnection: close\r\n\r\n",
                SIZE - 1
            );
            let _ = stream.write_all(head.as_bytes());
            let whole = byte != 1 || !stalled.insert(path);
            let _ = stream.write_all(&vec![byte; if whole { len } else { len / 2 }]);
            // Dropped: an interrupted transfer when not whole.
        }
    });
    let dirs = Dirs::new();
    let link = |file: &str, key: u8| format!("http://{host}/{file}?key={key}");
    let args = |url: String| ["-c", "--retries", "0", "-O", "f.bin", &url].map(String::from);
    let run = |url: String| {
        let args = args(url);
        dirs.run(&args.each_ref().map(String::as_str))
    };
    run(link("a", 1));
    assert!(dirs.path("dl/f.bin.part").is_file(), "a partial download");
    let state = std::fs::read_to_string(dirs.path("dl/f.bin.kget")).unwrap();
    assert!(state.contains("key=***"), "{state}");
    // Another link that looks the same: from the start.
    let text = run(link("a", 2));
    assert_eq!(
        std::fs::read(dirs.path("dl/f.bin")).unwrap(),
        vec![2; SIZE],
        "{text}"
    );

    std::fs::remove_file(dirs.path("dl/f.bin")).unwrap();
    run(link("b", 1));
    // The same link: continues.
    let text = run(link("b", 1));
    assert!(text.contains("Resuming"), "{text}");
    assert_eq!(std::fs::read(dirs.path("dl/f.bin")).unwrap(), vec![1; SIZE]);
}

/// KGet 1.9 still runs, such as its daemon, after 1.10 cleaned the history. SQLite
/// uses the numbers of deleted rows again.
#[test]
fn what_an_old_process_writes_later_is_cleaned_too() {
    let dirs = Dirs::new();
    dirs.old_files();
    assert_eq!(dirs.cleaned(), 40);
    let old = Connection::open(dirs.path("c/history.db")).unwrap();
    let link = format!("https://h.example/late.zip?token={MARK}");
    let add = |id: &str| {
        old.execute(
            "INSERT INTO history (id, url, filename, output_dir, status, created_at)
             VALUES (?1, ?2, 'f', '.', 'completed', 1)",
            params![id, link],
        )
        .unwrap();
    };
    let whole = || {
        old.query_row(
            "SELECT count(*) FROM history WHERE url LIKE '%' || ?1 || '%'",
            [MARK],
            |r| r.get::<_, i64>(0),
        )
        .unwrap()
    };

    dirs.run(&["--history-clear", "all"]);
    assert!(dirs.history().is_empty());
    add("after-clear");
    assert_eq!(whole(), 1);
    assert_eq!(dirs.cleaned(), 41);
    assert_eq!(whole(), 0);

    // The old process deletes and adds by itself, and changes a row in place.
    add("last");
    dirs.history();
    old.execute("DELETE FROM history WHERE id = 'last'", [])
        .unwrap();
    add("in-its-place");
    dirs.history();
    assert_eq!(whole(), 0);
    old.execute(
        "UPDATE history SET url = ?1 WHERE id = 'after-clear'",
        [&link],
    )
    .unwrap();
    dirs.history();
    assert_eq!(whole(), 0);
    drop(old);
    dirs.history();
    assert_eq!(dirs.with_secret(), [""; 0]);
}

/// A later version that knows more names looks again at what this one cleaned.
#[test]
fn other_rules_clean_everything_again() {
    let dirs = Dirs::new();
    dirs.old_files();
    assert_eq!(dirs.cleaned(), 40);
    let conn = Connection::open(dirs.path("c/history.db")).unwrap();
    // Seen by a version that did not know this name, so nothing lowers the mark.
    conn.execute_batch("DROP TRIGGER history_changed").unwrap();
    conn.execute(
        "UPDATE history SET url = 'https://h/a?rlkey=' || ?1 WHERE seq = 1",
        [MARK],
    )
    .unwrap();
    assert_eq!(dirs.cleaned(), 40);
    conn.execute(
        "UPDATE notes SET value = 0 WHERE key = 'links_clean_rules'",
        [],
    )
    .unwrap();
    assert_eq!(dirs.cleaned(), 41);
}

/// Who wrote the setting wrong wanted it off: there is no way back.
#[test]
fn a_misspelled_setting_cleans_nothing_and_is_told() {
    for (config, name) in [
        (
            r#"{"privacy": {"hide_link_secret": false}}"#,
            "privacy.hide_link_secret",
        ),
        (r#"{"hide_link_secrets": false}"#, "hide_link_secrets"),
    ] {
        let dirs = Dirs::new();
        dirs.old_files();
        dirs.config(config);
        assert_eq!(dirs.cleaned(), 0, "{config}");
        assert!(dirs.with_secret().contains(&"history.db".to_string()));
        // Shown with the secret hidden all the same.
        let shown = dirs.run(&["--history", "--json", "--history-limit", "0"]);
        assert!(!shown.contains(MARK));
        let told = dirs.run(&["config", "privacy"]);
        assert!(
            told.contains(&format!("config.json has `{name}`")),
            "{told}"
        );
        // Corrected.
        dirs.config("{}");
        assert_eq!(dirs.cleaned(), 40);
    }
}

/// `kget config privacy --json` says whether the setting was read for sure,
/// for the apps, which do not read the text. It is the answer that decides
/// whether old links are cleaned: they are exactly when the setting is on
/// and sure.
#[test]
fn the_command_says_whether_the_setting_was_read_for_sure() {
    let cases: [(Option<&str>, bool, bool); 9] = [
        (None, true, true),
        (Some("{}"), true, true),
        (
            Some(r#"{"privacy": {"hide_link_secrets": true}}"#),
            true,
            true,
        ),
        (
            Some(r#"{"privacy": {"hide_link_secrets": false}}"#),
            false,
            true,
        ),
        // Not `true` or `false`, cut in the middle, empty.
        (
            Some(r#"{"privacy": {"hide_link_secrets": "no"}}"#),
            true,
            false,
        ),
        (Some("{\"privacy\""), true, false),
        (Some(""), true, false),
        // The name written wrong, or in the wrong place.
        (
            Some(r#"{"privacy": {"hide_link_secret": false}}"#),
            true,
            false,
        ),
        (Some(r#"{"hide_link_secrets": false}"#), true, false),
    ];
    for (config, hide, sure) in cases {
        let dirs = Dirs::new();
        dirs.old_files();
        if let Some(config) = config {
            dirs.config(config);
        }
        let out = dirs
            .command(&["config", "privacy", "--json"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{config:?}: {out:?}");
        let text = String::from_utf8(out.stdout).unwrap();
        assert_eq!(text.lines().count(), 1, "{config:?}: {text}");
        let line: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(line["v"], 1, "{config:?}");
        assert_eq!(line["event"], "privacy", "{config:?}");
        assert_eq!(line["hide_link_secrets"], hide, "{config:?}");
        assert_eq!(line["setting_sure"], sure, "{config:?}");
        // The same answer as the cleaning itself.
        let cleaned = !dirs.with_secret().contains(&"history.db".to_string());
        assert_eq!(cleaned, hide && sure, "{config:?}");
        assert_eq!(
            line["link_secrets_cleaned"].as_u64().unwrap() > 0,
            hide && sure,
            "{config:?}"
        );
    }
}

/// A `config.json` that may not be read: not sure, and an answer all the same.
#[cfg(unix)]
#[test]
fn a_setting_that_may_not_be_read_is_not_sure() {
    use std::os::unix::fs::PermissionsExt;
    let dirs = Dirs::new();
    dirs.config(r#"{"privacy": {"hide_link_secrets": true}}"#);
    let file = dirs.path("c/config.json");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&file).is_ok() {
        // Root reads anything.
        return;
    }
    let text = dirs.run(&["config", "privacy", "--json"]);
    let line: Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{e}: {text}"));
    assert_eq!(line["setting_sure"], false, "{text}");
    // No path of the file, and nothing else, in what an app reads.
    assert_eq!(line.as_object().unwrap().len(), 5, "{text}");
}
