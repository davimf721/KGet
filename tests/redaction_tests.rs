//! The password of a URL (`https://user:password@host/`) and the secrets in its
//! query (`?token=...`) show up nowhere: not on the terminal, in `--jsonl`, in the daemon's answers, events and
//! log, in the MCP server or in the history.

use kget::daemon::client::DaemonClient;
use kget::daemon::protocol::SubscribeParams;
use kget::daemon::{Backend, DaemonPaths};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use tempfile::TempDir;
use wiremock::matchers::{method, path_regex};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// Stands for the password and the token in every URL of these tests.
const MARK: &str = "marked-pw";
/// The query of those URLs, as it is shown.
const HIDDEN: &str = "?token=***&v=1";

struct Dirs {
    root: TempDir,
}

impl Dirs {
    fn new() -> Self {
        // Short: a Unix socket goes in here.
        let root = tempfile::Builder::new()
            .prefix("kr")
            .tempdir_in(std::env::temp_dir())
            .unwrap();
        for dir in ["c", "r", "dl"] {
            std::fs::create_dir(root.path().join(dir)).unwrap();
        }
        Self { root }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.path().join(name)
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_kget"));
        cmd.args(args)
            .current_dir(self.path("dl"))
            .env("KGET_CONFIG_DIR", self.path("c"))
            .env("KGET_RUNTIME_DIR", self.path("r"))
            .env("KGET_KEYCHAIN", "off")
            .env_remove("KGET_DAEMON_TRANSPORT")
            .stdin(Stdio::null());
        cmd
    }

    /// Everything a run prints; it must contain `expected`, not the password.
    fn check(&self, args: &[&str], expected: &str) {
        let out = self.command(args).output().unwrap();
        let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
        text += &String::from_utf8_lossy(&out.stderr);
        assert!(text.contains(expected), "{args:?}: no {expected:?}: {text}");
        assert_clean(&format!("{args:?}"), &text);
    }

    /// No file in the config directory has the password, except `but`.
    fn check_files(&self, but: &[&str]) {
        let mut names = Vec::new();
        for file in std::fs::read_dir(self.path("c")).unwrap() {
            let file = file.unwrap();
            let name = file.file_name().to_string_lossy().into_owned();
            if !but.iter().any(|b| name.starts_with(b)) {
                // The lock file cannot be read on Windows while it is held.
                let bytes = std::fs::read(file.path()).unwrap_or_default();
                assert_clean(&name, &String::from_utf8_lossy(&bytes));
            }
            names.push(name);
        }
        assert!(names.iter().any(|n| n == "history.db"), "{names:?}");
    }
}

#[track_caller]
fn assert_clean(what: &str, text: &str) {
    if let Some(at) = text.find(MARK) {
        let around: String = text[..at].chars().rev().take(80).collect();
        let around: String = around.chars().rev().collect();
        panic!("{what} shows the password after {around:?}");
    }
}

/// 200 for `/ok...`, 401 for `/auth...`, 404 for the rest. Returns the URL up
/// to the path, with the password, and the address alone.
async fn serve(server: &MockServer) -> (String, String) {
    for (path, answer) in [
        (
            "^/ok",
            ResponseTemplate::new(200).set_body_bytes(b"hello".to_vec()),
        ),
        ("^/auth", ResponseTemplate::new(401)),
    ] {
        Mock::given(method("GET"))
            .and(path_regex(path))
            .respond_with(answer)
            .mount(server)
            .await;
    }
    let host = server.address().to_string();
    (format!("http://me:{MARK}@{host}"), host)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_cli_and_the_history_never_show_the_password_of_a_url() {
    let server = MockServer::start().await;
    let (url, host) = serve(&server).await;
    tokio::task::spawn_blocking(move || {
        let dirs = Dirs::new();
        let at = |path: &str| format!("{url}/{path}?token={MARK}&v=1");
        let refused = format!("401 for http://{host}/auth{HIDDEN}");
        let missing = format!("Not Found: http://{host}/gone{HIDDEN}");
        dirs.check(&["--jsonl", &at("ok1")], "\"completed\"");
        dirs.check(&["--jsonl", &at("auth")], &refused);
        dirs.check(&["--jsonl", "-a", &at("gone")], "\"error\"");
        dirs.check(&[&at("auth")], &refused);
        dirs.check(&[&at("gone")], &missing);
        let pattern = at("ok[2-3]");
        let tag = format!("\"url\":\"http://{host}/ok2{HIDDEN}\"");
        dirs.check(&["--glob", "--jsonl", &pattern], &tag);
        dirs.check(
            &["--glob", &at("ok[4-5]")],
            &format!("[OK]   http://{host}/ok4{HIDDEN}"),
        );
        let list = dirs.path("list.txt");
        std::fs::write(&list, format!("{}\n{}\n", at("ok6"), at("gone"))).unwrap();
        let list = list.to_str().unwrap();
        dirs.check(
            &["--batch", list],
            &format!("[FAIL] http://{host}/gone{HIDDEN}"),
        );
        dirs.check(&["--batch", list, "--jsonl"], &missing);
        let sidecar = at("gone.sha256");
        let args = ["--jsonl", "--checksum-url", &sidecar, &at("ok7")];
        dirs.check(
            &args,
            &format!("fetching http://{host}/gone.sha256{HIDDEN}"),
        );
        for bad in [&["--expand-url"][..], &["--expand-url", "--jsonl"]] {
            let urls = format!("http://h/{{{},b}}/[1-5:0]", at("a"));
            dirs.check(&[bad, &[urls.as_str()]].concat(), "invalid step");
        }
        dirs.check(&["--preview-zip", &at("gone.zip")], "gone.zip");
        dirs.check(&["--preview-zip", "--jsonl", &at("gone.zip")], "gone.zip");
        // The file name comes from the URL.
        dirs.check(&["--jsonl", &url], "\"error\"");
        dirs.check(&["--jsonl", "-a", &url], "\"error\"");
        // Not valid URLs: a port out of range, a slash in the password, no
        // scheme.
        for url in [
            format!("http://me:{MARK}@localhost:99999/x"),
            format!("http://me:a/{MARK}@localhost:9/x"),
            format!("me:{MARK}@localhost:9/x"),
        ] {
            dirs.check(&["--jsonl", &url], "\"error\"");
            dirs.check(&[&url], "");
        }
        dirs.check(&["--history"], "failed");
        dirs.check(&["--history", "--json"], &refused);
        dirs.check_files(&[]);
    })
    .await
    .unwrap();
}

/// Killed on drop.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start_daemon(dirs: &Dirs) -> (Running, DaemonClient) {
    let mut cmd = dirs.command(&["daemon", "--foreground", "--download-dir"]);
    cmd.arg(dirs.path("dl"))
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let daemon = Running(cmd.spawn().unwrap());
    let paths = DaemonPaths::in_dirs(dirs.path("c"), dirs.path("r"));
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        match DaemonClient::connect(&paths) {
            Ok(client) => return (daemon, client),
            Err(e) => assert!(Instant::now() < deadline, "daemon did not start: {e:?}"),
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_daemon_never_shows_the_password_of_a_url() {
    let server = MockServer::start().await;
    let (url, host) = serve(&server).await;
    tokio::task::spawn_blocking(move || {
        let dirs = Dirs::new();
        let (mut daemon, client) = start_daemon(&dirs);
        let events = client.subscribe(SubscribeParams::default()).unwrap();
        let at = |path: &str| format!("{url}/{path}?token={MARK}&v=1");
        let refused = format!("401 for http://{host}/auth");
        dirs.check(&["queue", "add", "--wait", &at("auth1")], &refused);
        dirs.check(
            &["queue", "add", "--wait", "--json", &at("auth2")],
            &refused,
        );
        dirs.check(&["--via-daemon", "--jsonl", &at("auth3")], &refused);
        dirs.check(&["--via-daemon", "--jsonl", &at("ok")], "\"completed\"");
        dirs.check(&["queue", "list"], "");
        dirs.check(&["queue", "list", "--json"], &refused);

        // The raw events, as the macOS app gets them.
        let (mut state, mut error) = (false, false);
        while let Ok(event) = events.recv_timeout(Duration::from_secs(2)) {
            let text = event.to_string();
            assert_clean("job.event", &text);
            if text.contains(&refused) {
                assert!(text.contains(HIDDEN), "{text}");
            }
            state |= event["type"] == "state" && text.contains(&refused);
            error |= event["event"]["event"] == "error" && text.contains(&refused);
        }
        assert!(state && error, "state: {state}, error: {error}");

        client.shutdown().unwrap();
        daemon.0.wait().unwrap();
        // The queue needs the password to start a download again.
        dirs.check_files(&["jobs.db"]);
    })
    .await
    .unwrap();
}

/// An agent reads these, and so does the service that runs it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_mcp_server_never_shows_the_password_of_a_url() {
    let server = MockServer::start().await;
    let (url, host) = serve(&server).await;
    tokio::task::spawn_blocking(move || {
        let dirs = Dirs::new();
        let mut cmd = dirs.command(&["mcp", "--no-daemon", "--root"]);
        cmd.arg(dirs.path("dl"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut mcp = Running(cmd.spawn().unwrap());
        let mut stdin = mcp.0.stdin.take().unwrap();
        let mut lines = BufReader::new(mcp.0.stdout.take().unwrap()).lines();
        let mut all = String::new();
        let mut request = |id: u64, method: &str, params: Value| {
            let message = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
            writeln!(stdin, "{message}").unwrap();
            loop {
                let line = lines.next().unwrap().unwrap();
                all += &line;
                let answer: Value = serde_json::from_str(&line).unwrap();
                if answer["id"] == id {
                    return;
                }
            }
        };
        request(
            1,
            "initialize",
            json!({"protocolVersion": "2025-06-18", "capabilities": {},
                   "clientInfo": {"name": "t", "version": "1"}}),
        );
        let call = |name: &str, arguments: Value| {
            json!({"name": name, "arguments": arguments, "_meta": {"progressToken": "p"}})
        };
        for (id, path) in [(2, "ok"), (3, "auth")] {
            let url = format!("{url}/{path}?token={MARK}&v=1");
            request(id, "tools/call", call("download", json!({ "url": url })));
        }
        request(4, "tools/call", call("list_downloads", json!({})));
        assert_clean("the MCP session", &all);
        assert!(all.contains(&format!("% of http://{host}/ok{HIDDEN}")), "{all}");
        assert!(all.contains(&format!("401 for http://{host}/auth{HIDDEN}")), "{all}");
    })
    .await
    .unwrap();
}

/// A server that stops half way, for a partial download. Answers a byte range
/// and a whole request.
fn stalling_server() -> String {
    const SIZE: usize = 4 * 1024 * 1024;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let host = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let (mut line, mut range) = (String::new(), None);
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                while reader.read_line(&mut line).unwrap_or(0) > 2 {
                    let lower = line.to_ascii_lowercase();
                    if let Some(r) = lower.trim().strip_prefix("range: bytes=") {
                        let (a, b) = r.split_once('-').unwrap();
                        let start: usize = a.parse().unwrap();
                        range = Some((start, b.parse().unwrap_or(SIZE - 1)));
                    }
                    line.clear();
                }
                let (status, (start, end)) = match range {
                    Some(r) => ("206 Partial Content", r),
                    None => ("200 OK", (0, SIZE - 1)),
                };
                let len = end + 1 - start;
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {len}\r\nAccept-Ranges: bytes\r\n\
                     Content-Range: bytes {start}-{end}/{SIZE}\r\nETag: \"one\"\r\n\r\n"
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&vec![7; if len < 1024 { len } else { len / 2 }]);
                std::thread::sleep(Duration::from_secs(60));
            });
        }
    });
    format!("http://me:{MARK}@{host}")
}

/// The `.kget` next to a partial download is in the download folder.
#[test]
fn an_interrupted_download_leaves_no_password_behind() {
    let url = stalling_server();
    for (name, args) in [("one.bin", &[][..]), ("two.bin", &["-a"])] {
        let dirs = Dirs::new();
        let url = format!("{url}/{name}?token={MARK}");
        let run = dirs
            .command(args)
            .arg(&url)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let run = Running(run);
        let state = dirs.path("dl").join(format!("{name}.kget"));
        let deadline = Instant::now() + Duration::from_secs(60);
        while !state.exists() {
            assert!(Instant::now() < deadline, "{name}: no partial download");
            std::thread::sleep(Duration::from_millis(20));
        }
        drop(run);
        for file in std::fs::read_dir(dirs.path("dl")).unwrap() {
            let path = file.unwrap().path();
            let bytes = std::fs::read(&path).unwrap();
            assert_clean(&path.to_string_lossy(), &String::from_utf8_lossy(&bytes));
        }
    }
}

#[test]
fn a_wrong_command_and_the_interactive_mode_do_not_repeat_the_password() {
    let dirs = Dirs::new();
    let url = format!("http://me:{MARK}@127.0.0.1:9");
    dirs.check(&["http://h/f", &url], "unexpected argument");
    dirs.check(&["--connections", &url, "http://h/f"], "--connections");
    dirs.check(&["queue", "add", "http://h/f", &url], "unexpected argument");

    for proxy in [&url, &format!("me:{MARK}@127.0.0.1:9")] {
        let mut repl = dirs.command(&["--interactive"]);
        repl.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut repl = repl.spawn().unwrap();
        let typed = format!("config set proxy {proxy}\nconfig\nexit\n");
        let mut stdin = repl.stdin.take().unwrap();
        stdin.write_all(typed.as_bytes()).unwrap();
        drop(stdin);
        let out = repl.wait_with_output().unwrap();
        let text = String::from_utf8_lossy(&[out.stdout, out.stderr].concat()).into_owned();
        assert_eq!(text.matches("127.0.0.1:9").count(), 2, "{text}");
        assert_clean("the interactive mode", &text);
    }
}
