//! `kget daemon` tests: the real binary in the foreground, driven over its
//! socket with [`DaemonClient`] against a wiremock HTTP server.
//!
//! Every daemon gets its own config, runtime and download directories under
//! the system temp dir (Unix sockets cannot live on every filesystem), so the
//! tests never touch the developer's config or a running daemon.

mod common;

use kget::daemon::DaemonPaths;
use kget::daemon::client::DaemonClient;
use kget::daemon::protocol::{SubmitParams, SubscribeParams, codes};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
#[cfg(unix)]
use std::path::Path;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use tempfile::TempDir;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// Directories of one test daemon.
struct Dirs {
    _root: TempDir,
    config: PathBuf,
    runtime: PathBuf,
    downloads: PathBuf,
}

impl Dirs {
    fn new() -> Self {
        let root = tempfile::Builder::new()
            .prefix("kd")
            .tempdir_in(std::env::temp_dir())
            .unwrap();
        let base = root.path().to_path_buf();
        let d = Self {
            config: base.join("c"),
            runtime: base.join("r"),
            downloads: base.join("dl"),
            _root: root,
        };
        std::fs::create_dir_all(&d.config).unwrap();
        d
    }

    fn paths(&self) -> DaemonPaths {
        DaemonPaths::in_dirs(&self.config, &self.runtime)
    }

    fn command(&self) -> Command {
        let mut cmd = common::command();
        cmd.env("KGET_CONFIG_DIR", &self.config)
            .env("KGET_RUNTIME_DIR", &self.runtime)
            .env("KGET_KEYCHAIN", "off")
            .env_remove("KGET_DAEMON_TRANSPORT");
        cmd
    }
}

/// A daemon process, killed on drop.
struct Daemon {
    child: Child,
}

impl Daemon {
    fn start(dirs: &Dirs, extra_env: &[(&str, &str)], extra_args: &[&str]) -> Self {
        let mut cmd = dirs.command();
        cmd.args(["daemon", "--foreground", "--download-dir"])
            .arg(&dirs.downloads)
            .args(extra_args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        let child = cmd.spawn().expect("spawn kget daemon");
        let d = Self { child };
        let deadline = Instant::now() + Duration::from_secs(20);
        while DaemonClient::connect(&dirs.paths()).is_err() {
            assert!(Instant::now() < deadline, "daemon did not start");
            std::thread::sleep(Duration::from_millis(50));
        }
        d
    }

    /// Ask it to stop and wait for the process to exit.
    fn shutdown(mut self, dirs: &Dirs) {
        DaemonClient::connect(&dirs.paths())
            .unwrap()
            .shutdown()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                assert!(status.success(), "daemon exit status {status}");
                return;
            }
            assert!(Instant::now() < deadline, "daemon did not stop");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn client(dirs: &Dirs) -> DaemonClient {
    DaemonClient::connect(&dirs.paths()).expect("connect to daemon")
}

async fn mount(server: &MockServer, name: &str, body: &[u8]) {
    Mock::given(method("GET"))
        .and(path(format!("/{name}")))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(body.to_vec()))
        .mount(server)
        .await;
}

fn wait_state(c: &DaemonClient, id: u64, states: &[&str]) -> Value {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let j = c.get(id).unwrap();
        if states.contains(&j["state"].as_str().unwrap_or("")) {
            return j;
        }
        assert!(
            Instant::now() < deadline,
            "job {id} stuck in {}",
            j["state"]
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn submit_streams_events_until_completed() {
    let server = MockServer::start().await;
    let body = vec![7u8; 200_000];
    mount(&server, "data.bin", &body).await;
    let url = format!("{}/data.bin", server.uri());

    tokio::task::spawn_blocking(move || {
        let dirs = Dirs::new();
        let daemon = Daemon::start(&dirs, &[], &[]);
        let c = client(&dirs);

        let v = c.call("version", Value::Null).unwrap();
        assert_eq!(v["torrent_native"], cfg!(feature = "torrent-native"));
        assert_eq!(v["protocol"], 1);
        // Unix sockets by default; Windows falls back to token-guarded TCP.
        let expected_transport = if cfg!(unix) { "unix" } else { "tcp" };
        assert_eq!(v["transport"], expected_transport);

        let events = c.events(&SubscribeParams::default()).unwrap();
        let mut params = SubmitParams::new(url);
        params.dir = Some("sub".into());
        let job = c.submit(&params).unwrap();
        let id = job["id"].as_u64().unwrap();
        assert_eq!(id, 1);

        let mut seen = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            let Ok(ev) = events.recv_timeout(Duration::from_secs(1)) else {
                continue;
            };
            let done = ev["type"] == "state" && ev["state"] == "completed";
            seen.push(ev);
            if done {
                break;
            }
        }
        let kinds: Vec<String> = seen
            .iter()
            .map(|e| match e["type"].as_str().unwrap() {
                "state" => format!("state:{}", e["state"].as_str().unwrap()),
                "download" => format!("download:{}", e["event"]["event"].as_str().unwrap()),
                other => other.to_string(),
            })
            .collect();
        for expected in [
            "state:queued",
            "state:running",
            "download:started",
            "download:saved",
            "download:completed",
            "state:completed",
        ] {
            assert!(
                kinds.iter().any(|k| k == expected),
                "{expected} in {kinds:?}"
            );
        }

        let info = c.get(id).unwrap();
        let saved = PathBuf::from(info["path"].as_str().unwrap());
        assert!(saved.starts_with(dirs.downloads.canonicalize().unwrap().join("sub")));
        assert_eq!(std::fs::read(&saved).unwrap(), body);

        // The CLI client sees the same queue.
        let out = dirs
            .command()
            .args(["queue", "list", "--json"])
            .output()
            .unwrap();
        assert!(out.status.success());
        let list: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(list[0]["state"], "completed");

        // remove forgets it.
        c.call("remove", json!({"id": id})).unwrap();
        assert_eq!(
            c.get(id).unwrap_err().code,
            codes::JOB_NOT_FOUND,
            "removed job"
        );
        daemon.shutdown(&dirs);
        assert!(!dirs.paths().socket().exists(), "socket removed on exit");
    })
    .await
    .unwrap();
}

#[cfg(unix)]
#[test]
fn socket_and_files_are_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let dirs = Dirs::new();
    let _daemon = Daemon::start(&dirs, &[], &[]);
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    let paths = dirs.paths();
    assert_eq!(mode(&paths.socket()), 0o600, "socket");
    assert_eq!(mode(&paths.runtime_dir), 0o700, "runtime dir");
    assert_eq!(mode(&paths.database()), 0o600, "jobs.db");
    assert_eq!(mode(&paths.log()), 0o600, "daemon.log");
    assert_eq!(mode(&paths.pid()), 0o600, "pid file");
}

#[test]
fn rejects_paths_outside_the_download_dir() {
    let dirs = Dirs::new();
    let _daemon = Daemon::start(&dirs, &[], &[]);
    let c = client(&dirs);
    let outside = tempfile::tempdir().unwrap();
    let cases: Vec<(Value, i64)> = vec![
        (
            json!({"url": "https://example.com/f", "dir": "../escape"}),
            codes::PATH_NOT_ALLOWED,
        ),
        (
            json!({"url": "https://example.com/f", "dir": "a/../../escape"}),
            codes::PATH_NOT_ALLOWED,
        ),
        (
            json!({"url": "https://example.com/f", "dir": outside.path()}),
            codes::PATH_NOT_ALLOWED,
        ),
        (
            json!({"url": "https://example.com/f", "filename": "../../x"}),
            codes::PATH_NOT_ALLOWED,
        ),
        (
            json!({"url": "https://example.com/f", "filename": "/etc/passwd"}),
            codes::PATH_NOT_ALLOWED,
        ),
        (json!({"url": "file:///etc/passwd"}), codes::INVALID_PARAMS),
        (
            json!({"url": "https://example.com/f", "bogus": true}),
            codes::INVALID_PARAMS,
        ),
        (json!({"dir": "x"}), codes::INVALID_PARAMS),
    ];
    for (params, code) in cases {
        let err = c.call("submit", params.clone()).unwrap_err();
        assert_eq!(err.code, code, "{params}: {err}");
    }
    assert!(c.list().unwrap().is_empty(), "nothing was queued");
    assert_eq!(
        std::fs::read_dir(outside.path()).unwrap().count(),
        0,
        "nothing written outside"
    );
    // The CLI reports the same error.
    let out = dirs
        .command()
        .args(["queue", "add", "https://example.com/f", "-O"])
        .arg(outside.path().join("f"))
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("outside the allowed directory"));
}

#[test]
fn raw_protocol_errors() {
    let dirs = Dirs::new();
    let _daemon = Daemon::start(&dirs, &[], &[]);
    #[cfg(unix)]
    {
        let stream = std::os::unix::net::UnixStream::connect(dirs.paths().socket()).unwrap();
        let mut w = stream.try_clone().unwrap();
        let mut r = BufReader::new(stream);
        let mut send = |line: &str| -> Value {
            // The daemon stops reading an oversized line, so writing may fail.
            let _ = w
                .write_all(line.as_bytes())
                .and_then(|_| w.write_all(b"\n"));
            let mut resp = String::new();
            r.read_line(&mut resp).unwrap();
            serde_json::from_str(&resp).unwrap()
        };
        assert_eq!(send("not json")["error"]["code"], codes::PARSE_ERROR);
        assert_eq!(
            send(r#"{"id":1,"method":"version"}"#)["error"]["code"],
            codes::INVALID_REQUEST
        );
        assert_eq!(
            send(r#"{"jsonrpc":"2.0","id":2,"method":"nope"}"#)["error"]["code"],
            codes::METHOD_NOT_FOUND
        );
        let batch = send(
            r#"[{"jsonrpc":"2.0","id":3,"method":"version"},{"jsonrpc":"2.0","id":4,"method":"list"}]"#,
        );
        assert_eq!(batch.as_array().unwrap().len(), 2);
        assert_eq!(batch[1]["result"]["jobs"], json!([]));
        // Oversized requests are refused and the connection closed.
        let huge = format!(
            r#"{{"jsonrpc":"2.0","id":5,"method":"version","params":"{}"}}"#,
            "x".repeat(2 << 20)
        );
        assert_eq!(send(&huge)["error"]["code"], codes::REQUEST_TOO_LARGE);
    }
}

#[test]
fn tcp_transport_requires_the_token() {
    let dirs = Dirs::new();
    let _daemon = Daemon::start(&dirs, &[("KGET_DAEMON_TRANSPORT", "tcp")], &[]);
    let endpoint_file = dirs.paths().tcp_endpoint();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&endpoint_file)
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    let ep: Value =
        serde_json::from_str(&std::fs::read_to_string(&endpoint_file).unwrap()).unwrap();
    let port = ep["port"].as_u64().unwrap() as u16;

    let exchange = |lines: &[String]| -> Vec<Value> {
        let s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut w = s.try_clone().unwrap();
        let mut r = BufReader::new(s);
        let mut out = Vec::new();
        for l in lines {
            if w.write_all(format!("{l}\n").as_bytes()).is_err() {
                break;
            }
            let mut resp = String::new();
            if r.read_line(&mut resp).unwrap_or(0) == 0 {
                break;
            }
            out.push(serde_json::from_str(&resp).unwrap());
        }
        out
    };
    let list = r#"{"jsonrpc":"2.0","id":2,"method":"list"}"#.to_string();
    // No auth: refused and disconnected.
    let r = exchange(&[list.clone(), list.clone()]);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0]["error"]["code"], codes::UNAUTHORIZED);
    // Wrong token: refused.
    let bad = r#"{"jsonrpc":"2.0","id":1,"method":"auth","params":{"token":"0000"}}"#.to_string();
    let r = exchange(&[bad, list.clone()]);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0]["error"]["code"], codes::UNAUTHORIZED);
    // Right token: works.
    let good =
        json!({"jsonrpc":"2.0","id":1,"method":"auth","params":{"token": ep["token"]}}).to_string();
    let r = exchange(&[good, list]);
    assert_eq!(r.len(), 2);
    assert_eq!(r[1]["result"]["jobs"], json!([]));
    // And the client library authenticates by itself.
    assert_eq!(
        client(&dirs).call("version", Value::Null).unwrap()["transport"],
        "tcp"
    );
}

#[test]
fn second_instance_refuses_to_start() {
    let dirs = Dirs::new();
    let _daemon = Daemon::start(&dirs, &[], &[]);
    let out = dirs
        .command()
        .args(["daemon", "--foreground", "--download-dir"])
        .arg(&dirs.downloads)
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("already running"));
    // The first one still answers.
    client(&dirs).call("version", Value::Null).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn queue_survives_a_restart() {
    let server = MockServer::start().await;
    let body = b"resumed after restart".to_vec();
    // The first request hangs (the daemon is stopped meanwhile); later ones answer.
    Mock::given(method("GET"))
        .and(path("/slow.bin"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_bytes(body.clone())
                .set_delay(Duration::from_secs(60)),
        )
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    mount(&server, "slow.bin", &body).await;
    mount(&server, "later.bin", b"later").await;
    let uri = server.uri();
    let runtime = tokio::runtime::Handle::current();

    tokio::task::spawn_blocking(move || {
        let dirs = Dirs::new();
        let daemon = Daemon::start(&dirs, &[], &["--max-concurrent", "1"]);
        let c = client(&dirs);
        let a = c
            .submit(&SubmitParams::new(format!("{uri}/slow.bin")))
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        let b = c
            .submit(&SubmitParams::new(format!("{uri}/later.bin")))
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        wait_state(&c, a, &["running"]);
        // Only the first request hangs: stop the daemon once it is out.
        let deadline = Instant::now() + Duration::from_secs(20);
        while runtime
            .block_on(server.received_requests())
            .unwrap()
            .is_empty()
        {
            assert!(Instant::now() < deadline, "no request");
            std::thread::sleep(Duration::from_millis(20));
        }
        c.call("pause", json!({"id": b})).unwrap();
        daemon.shutdown(&dirs);

        let daemon = Daemon::start(&dirs, &[], &["--max-concurrent", "1"]);
        let c = client(&dirs);
        let jobs = c.list().unwrap();
        assert_eq!(jobs.len(), 2, "{jobs:?}");
        // The interrupted job keeps its id and finishes; the paused one stays paused.
        let done = wait_state(&c, a, &["completed", "failed"]);
        assert_eq!(done["state"], "completed", "{done}");
        assert_eq!(std::fs::read(done["path"].as_str().unwrap()).unwrap(), body);
        assert_eq!(c.get(b).unwrap()["state"], "paused");
        c.call("resume", json!({"id": b})).unwrap();
        assert_eq!(
            wait_state(&c, b, &["completed", "failed"])["state"],
            "completed"
        );
        // New ids continue after the restored ones.
        let next = c
            .submit(&SubmitParams::new(format!("{uri}/later.bin")))
            .unwrap();
        assert_eq!(next["id"].as_u64().unwrap(), b + 1);
        assert!(
            next["job"]["output"]
                .as_str()
                .unwrap()
                .ends_with("later (1).bin"),
            "existing file is not overwritten: {next}"
        );
        daemon.shutdown(&dirs);
    })
    .await
    .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mcp_uses_a_running_daemon() {
    let server = MockServer::start().await;
    mount(&server, "m.bin", b"via daemon").await;
    let url = format!("{}/m.bin", server.uri());

    tokio::task::spawn_blocking(move || {
        let dirs = Dirs::new();
        let _daemon = Daemon::start(&dirs, &[], &[]);
        let when = (chrono::Local::now() + chrono::Duration::days(2))
            .format("%Y-%m-%d %H:%M")
            .to_string();
        let input = [
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"0"}}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"download","arguments":{"url": url, "dir": "agent"}}}),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"get_config","arguments":{}}}),
            json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"download","arguments":{"url": format!("{url}?later"), "dir": "agent", "start_at": when}}}),
        ]
        .iter()
        .map(|v| format!("{v}\n"))
        .collect::<String>();
        let mut child = dirs
            .command()
            .args(["mcp", "--root"])
            .arg(&dirs.downloads)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        // Keep stdin open until both answers arrived.
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(input.as_bytes()).unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let mut answers = std::collections::HashMap::new();
        while answers.len() < 4 {
            let msg: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
            if let Some(id) = msg["id"].as_u64() {
                answers.insert(id, msg);
            }
        }
        drop(stdin);
        assert!(child.wait().unwrap().success());
        let dl = &answers[&2]["result"];
        assert_eq!(dl["isError"], false, "{dl}");
        assert_eq!(dl["structuredContent"]["state"], "completed");
        assert_eq!(answers[&3]["result"]["structuredContent"]["backend"], "daemon");
        let sched = &answers[&4]["result"];
        assert_eq!(sched["isError"], false, "{sched}");
        assert_eq!(sched["structuredContent"]["state"], "queued");
        let sched_id = sched["structuredContent"]["id"].as_u64().unwrap();
        // The jobs live in the daemon: the schedule outlives the MCP session.
        let c = client(&dirs);
        assert_eq!(c.list().unwrap().len(), 2);
        let kept = c.get(sched_id).unwrap();
        assert_eq!(kept["state"], "queued");
        assert!(kept["scheduled_at"].as_u64().is_some(), "{kept}");
        assert!(kept["started_at"].is_null());
    })
    .await
    .unwrap();
}

/// Run `kget queue …` against the test daemon; returns (success, stdout, stderr).
fn queue_cli(dirs: &Dirs, args: &[&str]) -> (bool, String, String) {
    let out = dirs
        .command()
        .arg("queue")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .expect("run kget queue");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scheduled_jobs_survive_a_restart_and_start_on_time() {
    let server = MockServer::start().await;
    mount(&server, "night.iso", b"night").await;
    mount(&server, "soon.bin", b"soon").await;
    let uri = server.uri();

    tokio::task::spawn_blocking(move || {
        let dirs = Dirs::new();
        let daemon = Daemon::start(&dirs, &[], &[]);
        let night_url = format!("{uri}/night.iso");

        // A full date in the past is rejected and nothing is queued.
        let (ok, _, err) = queue_cli(
            &dirs,
            &["add", &night_url, "--at", "2020-01-01 00:00", "--no-start"],
        );
        assert!(!ok);
        assert!(err.contains("in the past"), "{err}");
        assert!(client(&dirs).list().unwrap().is_empty());

        // Two days ahead (local time), through the CLI.
        let when = (chrono::Local::now() + chrono::Duration::days(2))
            .format("%Y-%m-%d %H:%M")
            .to_string();
        let (ok, out, err) = queue_cli(&dirs, &["add", &night_url, "--at", &when, "--no-start"]);
        assert!(ok, "{out}{err}");
        assert!(
            out.contains("Scheduled job 1") && out.contains(&when),
            "{out}"
        );
        let (ok, out, _) = queue_cli(&dirs, &["list"]);
        assert!(ok);
        assert!(
            out.contains("scheduled") && out.contains(&format!("at {when}")),
            "{out}"
        );
        let job = client(&dirs).get(1).unwrap();
        assert_eq!(job["state"], "queued");
        let at = job["scheduled_at"].as_u64().unwrap();

        // Restart: the schedule is kept and nothing starts early.
        daemon.shutdown(&dirs);
        let daemon = Daemon::start(&dirs, &[], &[]);
        let c = client(&dirs);
        let job = c.get(1).unwrap();
        assert_eq!(job["state"], "queued", "{job}");
        assert_eq!(job["scheduled_at"], at);
        assert!(job["started_at"].is_null(), "{job}");

        // Cancel before the time.
        let (ok, out, err) = queue_cli(&dirs, &["cancel", "1"]);
        assert!(ok, "{out}{err}");
        let job = c.get(1).unwrap();
        assert_eq!(job["state"], "cancelled");
        assert!(job["started_at"].is_null());

        // Two seconds ahead over JSON-RPC: the daemon starts it by itself,
        // with no client waiting, and not before its time.
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let mut p = SubmitParams::new(format!("{uri}/soon.bin"));
        p.scheduled_at = Some(now + 2);
        let soon = c.submit(&p).unwrap();
        assert_eq!(soon["state"], "queued");
        let id = soon["id"].as_u64().unwrap();
        drop(c);
        let c = client(&dirs);
        let done = wait_state(&c, id, &["completed", "failed"]);
        assert_eq!(done["state"], "completed", "{done}");
        assert!(done["started_at"].as_u64().unwrap() >= now + 2, "{done}");
        assert_eq!(
            std::fs::read(done["path"].as_str().unwrap()).unwrap(),
            b"soon"
        );

        // Past times over JSON-RPC are rejected too.
        let mut p = SubmitParams::new(format!("{uri}/soon.bin"));
        p.scheduled_at = Some(now - 3600);
        assert_eq!(c.submit(&p).unwrap_err().code, codes::INVALID_PARAMS);
        daemon.shutdown(&dirs);
    })
    .await
    .unwrap();

    // The cancelled night job never reached the server.
    let night_hits = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path() == "/night.iso")
        .count();
    assert_eq!(night_hits, 0);
}

#[test]
fn bandwidth_profiles_and_metered_mode_through_the_cli() {
    let dirs = Dirs::new();
    std::fs::write(
        dirs.config.join("config.json"),
        json!({"bandwidth": {"profiles": [
            {"name": "always", "start": "00:00", "end": "00:00", "limit": 1048576},
            {"name": "broken", "start": "8am", "end": "18:00", "limit": 1}
        ]}})
        .to_string(),
    )
    .unwrap();
    let daemon = Daemon::start(&dirs, &[], &[]);

    let (ok, out, err) = queue_cli(&dirs, &["list"]);
    assert!(ok, "{out}{err}");
    assert!(
        out.contains("Bandwidth: profile 'always' (00:00-00:00), 1 MiB/s"),
        "{out}"
    );
    let st = client(&dirs).call("throttle.get", Value::Null).unwrap();
    assert_eq!(st["limit"], 1048576);
    assert_eq!(st["profile"]["name"], "always");

    // Metered mode wins over the profile.
    let (ok, out, err) = queue_cli(&dirs, &["throttle", "on", "--limit", "100K"]);
    assert!(ok, "{out}{err}");
    assert!(out.contains("metered mode, 100 KiB/s"), "{out}");
    let (ok, _, err) = queue_cli(&dirs, &["throttle", "on", "--limit", "0"]);
    assert!(!ok && err.contains("above 0"), "{err}");
    let (ok, _, err) = queue_cli(&dirs, &["throttle", "off", "--pause"]);
    assert!(!ok && err.contains("only go with `on`"), "{err}");

    let doctor = dirs.command().arg("--doctor").output().unwrap();
    let text = String::from_utf8_lossy(&doctor.stdout);
    assert!(
        text.contains("always") && text.contains("(in force now)"),
        "{text}"
    );
    assert!(text.contains("problem: profile 'broken'"), "{text}");
    assert!(
        text.contains("Daemon:   Bandwidth: metered mode, 100 KiB/s"),
        "{text}"
    );

    // Metered mode survives a restart; off returns to the profile.
    daemon.shutdown(&dirs);
    let daemon = Daemon::start(&dirs, &[], &[]);
    let (ok, out, _) = queue_cli(&dirs, &["throttle"]);
    assert!(ok && out.contains("metered mode, 100 KiB/s"), "{out}");
    let (ok, out, _) = queue_cli(&dirs, &["throttle", "off"]);
    assert!(ok && out.contains("profile 'always'"), "{out}");
    let (ok, out, _) = queue_cli(&dirs, &["throttle", "on", "--pause", "--json"]);
    assert!(ok, "{out}");
    let st: Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(st["paused"], true);
    daemon.shutdown(&dirs);
}

/// `HH:MM` two minutes ago: `kget --at` reads it as tomorrow, so the job
/// never starts during the test.
fn time_spec_tomorrow() -> String {
    (chrono::Local::now() - chrono::Duration::minutes(2))
        .format("%H:%M")
        .to_string()
}

/// A `kget` client run whose stdout lines arrive on a channel and whose
/// stderr goes to a file.
struct ClientRun {
    child: Child,
    lines: std::sync::mpsc::Receiver<String>,
    stderr: PathBuf,
    _stderr_dir: TempDir,
}

impl ClientRun {
    fn spawn(dirs: &Dirs, args: &[&str]) -> Self {
        let stderr_dir = TempDir::new().unwrap();
        let stderr = stderr_dir.path().join("stderr");
        std::fs::create_dir_all(&dirs.downloads).unwrap();
        let mut child = dirs
            .command()
            .args(args)
            .current_dir(&dirs.downloads)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(std::fs::File::create(&stderr).unwrap())
            .spawn()
            .expect("spawn kget");
        let out = child.stdout.take().unwrap();
        let (tx, lines) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        Self {
            child,
            lines,
            stderr,
            _stderr_dir: stderr_dir,
        }
    }

    /// Wait for a stdout line that contains `needle`.
    fn expect_line(&self, needle: &str) -> String {
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut seen = Vec::new();
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            match self.lines.recv_timeout(left) {
                Ok(line) if line.contains(needle) => return line,
                Ok(line) => seen.push(line),
                Err(_) => break,
            }
        }
        panic!(
            "no line with {needle:?}; stdout: {seen:?}; stderr: {}",
            self.stderr()
        );
    }

    fn stderr(&self) -> String {
        std::fs::read_to_string(&self.stderr).unwrap_or_default()
    }

    /// Exit code, waiting at most `max`.
    fn exit_code(&mut self, max: Duration) -> i32 {
        let deadline = Instant::now() + max;
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status.code().unwrap_or(-1);
            }
            if Instant::now() > deadline {
                let _ = self.child.kill();
                panic!(
                    "kget did not exit within {max:?}; stderr: {}",
                    self.stderr()
                );
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[cfg(unix)]
    fn interrupt(&self) {
        let ok = Command::new("kill")
            .args(["-INT", &self.child.id().to_string()])
            .status()
            .unwrap()
            .success();
        assert!(ok, "kill -INT failed");
    }
}

impl Drop for ClientRun {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Wait until the daemon has `count` jobs.
#[cfg(unix)]
fn wait_jobs(c: &DaemonClient, count: usize) -> Vec<Value> {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let jobs = c.list().unwrap();
        if jobs.len() >= count {
            return jobs;
        }
        assert!(
            Instant::now() < deadline,
            "the daemon has {} jobs",
            jobs.len()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// `kget --via-daemon --at` hands the schedule to the daemon instead of
/// waiting in this terminal. It follows the job to the end (exit 1 when the
/// job is cancelled); the first Ctrl+C detaches with 130 and the job stays
/// scheduled.
#[cfg(unix)]
#[test]
fn via_daemon_at_hands_the_schedule_to_the_daemon() {
    let dirs = Dirs::new();
    let daemon = Daemon::start(&dirs, &[], &[]);
    let c = client(&dirs);
    let spec = time_spec_tomorrow();
    let expected = kget::runner::next_start_time(&spec).unwrap();
    let when = kget::runner::format_local_time(expected);
    let out = dirs.downloads.join("night.iso");
    let out = out.to_str().unwrap();
    // Never fetched: the job never starts.
    let url = "http://127.0.0.1:9/night.iso";
    let args = ["--via-daemon", "--at", &spec, "-O", out, url];

    // Ctrl+C detaches: exit 130 at once, the job stays scheduled.
    let mut run = ClientRun::spawn(&dirs, &args);
    run.expect_line(&format!("Scheduled job 1 for {when}"));
    let job = c.get(1).unwrap();
    assert_eq!(job["state"], "queued", "{job}");
    assert_eq!(job["scheduled_at"].as_u64(), Some(expected), "{job}");
    let sent = Instant::now();
    run.interrupt();
    assert_eq!(run.exit_code(Duration::from_secs(5)), 130);
    assert!(
        sent.elapsed() < Duration::from_secs(2),
        "{:?}",
        sent.elapsed()
    );
    let err = run.stderr();
    assert!(
        err.contains(&format!("Detached: job 1 stays scheduled for {when}"))
            && err.contains("kget queue cancel 1")
            && err.contains("kget queue list"),
        "{err}"
    );
    assert!(!err.contains("Stopping"), "{err}");
    let job = c.get(1).unwrap();
    assert_eq!(job["state"], "queued", "{job}");
    assert_eq!(job["scheduled_at"].as_u64(), Some(expected), "{job}");

    // It follows the job to the end: cancelling it in the daemon ends the run with 1.
    let mut run = ClientRun::spawn(&dirs, &args);
    run.expect_line("Scheduled job 2 for");
    c.call("cancel", json!({"id": 2})).unwrap();
    assert_eq!(run.exit_code(Duration::from_secs(10)), 1);

    // --quiet prints nothing, but detaches and follows the same way.
    let quiet = ["--quiet", "--via-daemon", "--at", &spec, "-O", out, url];
    let mut run = ClientRun::spawn(&dirs, &quiet);
    wait_jobs(&c, 3);
    let sent = Instant::now();
    run.interrupt();
    assert_eq!(run.exit_code(Duration::from_secs(5)), 130);
    assert!(
        sent.elapsed() < Duration::from_secs(3),
        "{:?}",
        sent.elapsed()
    );
    assert!(run.stderr().contains("Detached: job 3"), "{}", run.stderr());
    assert_eq!(c.get(3).unwrap()["state"], "queued");

    let mut run = ClientRun::spawn(&dirs, &quiet);
    wait_jobs(&c, 4);
    c.call("cancel", json!({"id": 4})).unwrap();
    assert_eq!(run.exit_code(Duration::from_secs(10)), 1);
    assert!(
        run.lines.try_iter().next().is_none(),
        "--quiet printed to stdout"
    );

    daemon.shutdown(&dirs);
}

/// The time of a job is in the queue file, not only in the memory of the
/// daemon that took the job: after a restart each job has the one it was
/// given, 0 (wait forever) is still 0 and not "none", and a job that named
/// no time still has none.
#[cfg(unix)]
#[test]
fn the_stall_timeout_of_a_job_survives_a_restart() {
    let dirs = Dirs::new();
    let daemon = Daemon::start(&dirs, &[], &[]);
    // Scheduled for tomorrow: the torrents never start.
    let spec = time_spec_tomorrow();
    let magnet = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567";
    for time in [Some("2h"), Some("0"), None] {
        let mut args = vec!["add", "--at", &spec, magnet];
        if let Some(time) = time {
            args.extend(["--torrent-stall-timeout", time]);
        }
        let (ok, out, err) = queue_cli(&dirs, &args);
        assert!(ok, "{out}{err}");
    }
    let timeouts = |dirs: &Dirs| -> Vec<Value> {
        let c = client(dirs);
        (1..=3)
            .map(|id| {
                let job = c.get(id).unwrap();
                assert_eq!(job["state"], "queued", "{job}");
                job["job"]["torrent_stall_timeout_secs"].clone()
            })
            .collect()
    };
    let before = timeouts(&dirs);
    assert_eq!(before, [json!(7200), json!(0), Value::Null]);

    daemon.shutdown(&dirs);
    let daemon = Daemon::start(&dirs, &[], &[]);
    assert_eq!(timeouts(&dirs), before);
    daemon.shutdown(&dirs);
}

/// The time after which a torrent without data gives up reaches the daemon
/// as the job's own, from `kget queue add` and from `kget --via-daemon`
/// (which refused the option before the daemon had the parameter). 0, which
/// waits forever, is not lost on the way.
#[cfg(unix)]
#[test]
fn the_stall_timeout_of_a_torrent_reaches_the_daemon() {
    let dirs = Dirs::new();
    let daemon = Daemon::start(&dirs, &[], &[]);
    let c = client(&dirs);
    // Scheduled for tomorrow: the torrents never start.
    let spec = time_spec_tomorrow();
    let magnet = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567";
    let timeout = |id: u64| {
        let job = c.get(id).unwrap();
        assert_eq!(job["state"], "queued", "{job}");
        job["job"]["torrent_stall_timeout_secs"].clone()
    };

    let add = |args: &[&str]| {
        let out = dirs
            .command()
            .args(["queue", "add", "--at", &spec, magnet])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    add(&["--torrent-stall-timeout", "2h"]);
    assert_eq!(timeout(1), json!(7200));
    add(&["--torrent-stall-timeout", "0"]);
    assert_eq!(timeout(2), json!(0));
    add(&[]);
    assert!(timeout(3).is_null(), "a job that names no time has none");

    let args = [
        "--via-daemon",
        "--at",
        &spec,
        "--torrent-stall-timeout",
        "0",
        magnet,
    ];
    let mut run = ClientRun::spawn(&dirs, &args);
    run.expect_line("Scheduled job 4 for");
    assert_eq!(timeout(4), json!(0));
    run.interrupt();
    assert_eq!(run.exit_code(Duration::from_secs(5)), 130);

    daemon.shutdown(&dirs);
}

/// Without --via-daemon, `kget --at` still waits in this terminal; with a
/// daemon running it only prints a hint.
#[test]
fn plain_at_hints_at_a_running_daemon_and_waits_here() {
    let dirs = Dirs::new();
    let spec = time_spec_tomorrow();
    let out = dirs.downloads.join("x.iso");
    let args = [
        "--at",
        &spec,
        "-O",
        out.to_str().unwrap(),
        "http://127.0.0.1:9/x.iso",
    ];
    let hint = "A KGet daemon is running; add --via-daemon";

    // No daemon: no hint.
    let run = ClientRun::spawn(&dirs, &args);
    run.expect_line("waiting");
    assert!(!run.stderr().contains(hint), "{}", run.stderr());
    drop(run);

    let daemon = Daemon::start(&dirs, &[], &[]);
    let run = ClientRun::spawn(&dirs, &args);
    run.expect_line("waiting");
    assert!(run.stderr().contains(hint), "{}", run.stderr());
    drop(run);
    // The job stayed in this process: nothing reached the daemon.
    assert!(client(&dirs).list().unwrap().is_empty());

    // --jsonl and --quiet runs print no hint.
    for flag in ["--jsonl", "--quiet"] {
        let mut flagged = vec![flag];
        flagged.extend(args);
        let run = ClientRun::spawn(&dirs, &flagged);
        std::thread::sleep(Duration::from_millis(500));
        assert!(!run.stderr().contains(hint), "{flag}: {}", run.stderr());
    }
    daemon.shutdown(&dirs);
}

/// `kget --via-daemon` without --at: the first Ctrl+C stops following, the
/// download keeps running in the daemon, and the message says so (KGE-91).
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn via_daemon_ctrl_c_detaches_a_running_download() {
    let server = MockServer::start().await;
    // The response takes 60 s, so the job is still running when Ctrl+C comes.
    Mock::given(method("GET"))
        .and(path("/slow.iso"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_bytes(b"slow".to_vec())
                .set_delay(Duration::from_secs(60)),
        )
        .mount(&server)
        .await;
    let url = format!("{}/slow.iso", server.uri());

    tokio::task::spawn_blocking(move || {
        let dirs = Dirs::new();
        let daemon = Daemon::start(&dirs, &[], &[]);
        let c = client(&dirs);
        let out = dirs.downloads.join("slow.iso");
        let out = out.to_str().unwrap().to_string();

        for (id, quiet) in [(1, false), (2, true)] {
            let mut args = vec!["--via-daemon", "-O", out.as_str(), url.as_str()];
            if quiet {
                args.insert(0, "--quiet");
            }
            let mut run = ClientRun::spawn(&dirs, &args);
            wait_jobs(&c, id as usize);
            wait_state(&c, id, &["running"]);
            let sent = Instant::now();
            run.interrupt();
            assert_eq!(run.exit_code(Duration::from_secs(5)), 130, "quiet={quiet}");
            assert!(
                sent.elapsed() < Duration::from_secs(2),
                "quiet={quiet}: {:?}",
                sent.elapsed()
            );
            let err = run.stderr();
            assert!(
                err.contains(&format!("Detached: job {id} keeps running in the daemon"))
                    && err.contains(&format!("kget queue cancel {id}"))
                    && err.contains("kget queue list"),
                "quiet={quiet}: {err}"
            );
            assert!(!err.contains("Stopping"), "quiet={quiet}: {err}");
            assert!(!err.contains("Scheduled"), "quiet={quiet}: {err}");
            assert_eq!(c.get(id).unwrap()["state"], "running", "quiet={quiet}");
            c.call("cancel", json!({"id": id})).unwrap();
        }
        daemon.shutdown(&dirs);
    })
    .await
    .unwrap();
}

/// Parse `--jsonl` stdout; every line must be a `"v":1` event.
fn jsonl_lines(stdout: &str) -> Vec<Value> {
    stdout
        .lines()
        .map(|l| {
            let v: Value = serde_json::from_str(l).unwrap_or_else(|e| panic!("{e}: {l}"));
            assert_eq!(v["v"], 1, "{l}");
            assert!(v["event"].is_string(), "{l}");
            v
        })
        .collect()
}

/// Sorted keys of an event, to compare shapes.
fn keys(v: &Value) -> Vec<String> {
    let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
    k.sort();
    k
}

/// `kget --via-daemon --at ... --jsonl` (KGE-93): the first line names the
/// daemon job and its start time; after Ctrl+C the last line is `detached`.
#[cfg(unix)]
#[test]
fn via_daemon_jsonl_names_the_job_and_reports_the_detach() {
    let dirs = Dirs::new();
    let daemon = Daemon::start(&dirs, &[], &[]);
    let spec = time_spec_tomorrow();
    let expected = kget::runner::next_start_time(&spec).unwrap();
    let out = dirs.downloads.join("night.iso");
    let args = [
        "--jsonl",
        "--via-daemon",
        "--at",
        &spec,
        "-O",
        out.to_str().unwrap(),
        "http://127.0.0.1:9/night.iso",
    ];
    let mut run = ClientRun::spawn(&dirs, &args);
    let first = run.expect_line("\"event\"");
    let queued = &jsonl_lines(&first)[0];
    assert_eq!(queued["event"], "queued", "{first}");
    assert_eq!(queued["job_id"], 1, "{first}");
    assert_eq!(queued["scheduled_at"].as_u64(), Some(expected), "{first}");

    run.interrupt();
    assert_eq!(run.exit_code(Duration::from_secs(5)), 130);
    let rest: Vec<String> = run.lines.try_iter().collect();
    let events = jsonl_lines(&rest.join("\n"));
    let last = events.last().expect("a detached line");
    assert_eq!(last["event"], "detached", "{rest:?}");
    assert_eq!(last["job_id"], 1, "{rest:?}");
    assert_eq!(last["state"], "queued", "{rest:?}");
    assert_eq!(last["scheduled_at"].as_u64(), Some(expected), "{rest:?}");
    // The event replaces the human message.
    assert!(!run.stderr().contains("Detached"), "{}", run.stderr());
    assert_eq!(client(&dirs).get(1).unwrap()["state"], "queued");
    daemon.shutdown(&dirs);
}

/// A download through the daemon prints the same JSONL events, in the same
/// shape, as the same download run locally; only `queued` is added.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn via_daemon_jsonl_matches_a_local_download() {
    let server = MockServer::start().await;
    mount(&server, "ok.bin", b"hello daemon jsonl").await;
    let uri = server.uri();

    tokio::task::spawn_blocking(move || {
        let dirs = Dirs::new();
        let daemon = Daemon::start(&dirs, &[], &[]);
        let local_dir = TempDir::new().unwrap();
        let run = |via_daemon: bool, name: &str| {
            let dir = if via_daemon {
                dirs.downloads.clone()
            } else {
                local_dir.path().to_path_buf()
            };
            std::fs::create_dir_all(&dir).unwrap();
            let mut cmd = dirs.command();
            cmd.arg("--jsonl");
            if via_daemon {
                cmd.arg("--via-daemon");
            }
            let out = cmd
                .args(["-O", dir.join(name).to_str().unwrap()])
                .arg(format!("{uri}/{name}"))
                .current_dir(&dir)
                .stdin(Stdio::null())
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
            (out.status.code(), jsonl_lines(&stdout))
        };

        for (name, ok) in [("ok.bin", true), ("missing.bin", false)] {
            let (local_code, local) = run(false, name);
            let (daemon_code, daemon_events) = run(true, name);
            assert_eq!(daemon_code, local_code, "{name}");
            assert_eq!(daemon_code, Some(if ok { 0 } else { 1 }), "{name}");

            let queued = &daemon_events[0];
            assert_eq!(queued["event"], "queued", "{daemon_events:?}");
            assert!(queued["job_id"].as_u64().is_some(), "{queued}");
            assert!(queued["scheduled_at"].is_null(), "{queued}");

            let kinds = |evs: &[Value]| -> Vec<String> {
                evs.iter()
                    .map(|e| e["event"].as_str().unwrap().to_string())
                    .filter(|k| k != "progress" && k != "status")
                    .collect()
            };
            assert_eq!(
                kinds(&daemon_events[1..]),
                kinds(&local),
                "{name}: daemon {daemon_events:?}\nlocal {local:?}"
            );
            for ev in &daemon_events[1..] {
                if let Some(twin) = local.iter().find(|l| l["event"] == ev["event"]) {
                    assert_eq!(keys(ev), keys(twin), "{name}: {ev} vs {twin}");
                }
            }
            let last = daemon_events.last().unwrap();
            if ok {
                assert_eq!(last["event"], "completed", "{daemon_events:?}");
            } else {
                assert_eq!(last["event"], "error", "{daemon_events:?}");
                let local_err = local.last().unwrap();
                assert_eq!(last["code"], local_err["code"], "{last} vs {local_err}");
            }
        }
        daemon.shutdown(&dirs);
    })
    .await
    .unwrap();
}

/// A daemon job that ends without a download event (cancelled or paused
/// while it waits for its time) still ends the --jsonl stream with an
/// `error` line; a cancel has the same code and message as a local one.
#[cfg(unix)]
#[test]
fn via_daemon_jsonl_always_ends_with_a_terminal_event() {
    let dirs = Dirs::new();
    let daemon = Daemon::start(&dirs, &[], &[]);
    let c = client(&dirs);
    let spec = time_spec_tomorrow();
    let out = dirs.downloads.join("later.iso");
    let args = [
        "--jsonl",
        "--via-daemon",
        "--at",
        &spec,
        "-O",
        out.to_str().unwrap(),
        "http://127.0.0.1:9/later.iso",
    ];
    for (id, method, code, message) in [
        (1, "cancel", "cancelled", "Download cancelled"),
        (
            2,
            "pause",
            "paused",
            "The job was paused in the daemon queue",
        ),
    ] {
        let mut run = ClientRun::spawn(&dirs, &args);
        let first = run.expect_line("\"queued\"");
        assert_eq!(jsonl_lines(&first)[0]["job_id"], id, "{first}");
        c.call(method, json!({ "id": id })).unwrap();
        assert_eq!(run.exit_code(Duration::from_secs(10)), 1, "{method}");
        let rest: Vec<String> = run.lines.try_iter().collect();
        let events = jsonl_lines(&rest.join("\n"));
        assert_eq!(
            events.last(),
            Some(
                &json!({"v": 1, "event": "error", "code": code, "message": message, "retryable": false})
            ),
            "{method}: {rest:?}"
        );
    }
    daemon.shutdown(&dirs);
}

/// The desktop app's worker (KGE-82): with a daemon running, a download
/// started from the app goes on after the app closes and is there when the
/// app opens again; scheduling, metered mode and remove go to the daemon.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn gui_worker_uses_the_daemon_queue_across_sessions() {
    use kget::app::{
        ATTACHED_ID_BASE, DownloadCommand, WorkerToGuiMessage, spawn_download_worker_with_source,
    };
    use kget::jobs::DownloadState;
    use kget::source::DaemonSource;
    use std::sync::mpsc;

    let server = MockServer::start().await;
    let body = vec![3u8; 300_000];
    mount(&server, "gui.bin", &body).await;
    let url = format!("{}/gui.bin", server.uri());
    let never = format!("{}/later.bin", server.uri());

    tokio::task::spawn_blocking(move || {
        let dirs = Dirs::new();
        let daemon = Daemon::start(&dirs, &[], &[]);
        let open = || {
            let source = DaemonSource::with_client(client(&dirs)).unwrap();
            let (cmd_tx, cmd_rx) = mpsc::channel();
            let (msg_tx, msg_rx) = mpsc::channel();
            let worker = spawn_download_worker_with_source(
                Box::new(source),
                kget::Config::default(),
                cmd_rx,
                msg_tx,
            );
            (cmd_tx, msg_rx, worker)
        };
        let next = |rx: &mpsc::Receiver<WorkerToGuiMessage>,
                    what: &dyn Fn(&WorkerToGuiMessage) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(30);
            loop {
                let left = deadline.saturating_duration_since(Instant::now());
                let m = rx.recv_timeout(left).expect("message from the worker");
                if what(&m) {
                    return m;
                }
            }
        };
        let start = |id, url: &str, name: &str, scheduled_at| DownloadCommand::Start {
            id,
            url: url.to_string(),
            output_path: dirs.downloads.join(name).to_string_lossy().into_owned(),
            is_advanced: false,
            verify_iso: false,
            expected_sha256: None,
            scheduled_at,
            options: kget::app::StartOptions::default(),
        };

        // First session: one download now, one at a later time.
        let (tx, rx, worker) = open();
        let backend = next(&rx, &|m| matches!(m, WorkerToGuiMessage::Backend { .. }));
        assert!(
            matches!(&backend, WorkerToGuiMessage::Backend { daemon: true, .. }),
            "{backend}"
        );
        // The daemon saves only inside its folder, and says so.
        let WorkerToGuiMessage::Backend {
            download_dir: Some(daemon_dir),
            ..
        } = &backend
        else {
            panic!("no download_dir in {backend}");
        };
        assert!(dirs.downloads.ends_with(daemon_dir.file_name().unwrap()));
        let outside = tempfile::tempdir().unwrap();
        tx.send(DownloadCommand::Start {
            id: 9,
            url: url.clone(),
            output_path: outside.path().join("x.bin").to_string_lossy().into_owned(),
            is_advanced: false,
            verify_iso: false,
            expected_sha256: None,
            scheduled_at: None,
            options: kget::app::StartOptions::default(),
        })
        .unwrap();
        let refused = next(&rx, &|m| matches!(m, WorkerToGuiMessage::Error { id: 9, .. }));
        let WorkerToGuiMessage::Error { message, .. } = refused else {
            unreachable!()
        };
        assert!(
            message.starts_with("KGet's daemon only saves inside ")
                && message.contains("--allow-outside-download-dir"),
            "{message}"
        );
        let later = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            + 3600;
        tx.send(start(1, &url, "gui.bin", None)).unwrap();
        tx.send(start(2, &never, "later.bin", Some(later))).unwrap();
        next(&rx, &|m| {
            matches!(m, WorkerToGuiMessage::Queued { id: 2, scheduled_at: Some(at) } if *at == later)
        });
        // Close the app: the daemon's jobs must not be cancelled.
        drop(tx);
        worker.join().unwrap();

        let c = client(&dirs);
        let done = wait_state(&c, 1, &["completed"]);
        assert_eq!(std::fs::read(done["path"].as_str().unwrap()).unwrap(), body);
        assert_eq!(c.get(2).unwrap()["state"], "queued");

        // Second session: both jobs come back, under ids the worker picks.
        let (tx, rx, worker) = open();
        let mut attached = Vec::new();
        while attached.len() < 2 {
            if let WorkerToGuiMessage::Attached { id, info } =
                next(&rx, &|m| matches!(m, WorkerToGuiMessage::Attached { .. }))
            {
                assert!(id >= ATTACHED_ID_BASE);
                attached.push((id, info));
            }
        }
        let (_, finished) = attached.iter().find(|(_, i)| i.job.url == url).unwrap();
        assert_eq!(finished.state, DownloadState::Completed);
        assert!(finished.path.is_some());
        let (waiting_id, waiting) = attached.iter().find(|(_, i)| i.job.url == never).unwrap();
        assert_eq!(waiting.scheduled_at, Some(later));

        // Metered mode is the daemon's.
        tx.send(DownloadCommand::SetMetered { on: true }).unwrap();
        next(&rx, &|m| {
            matches!(m, WorkerToGuiMessage::Bandwidth { status } if status.metered.on)
        });
        assert_eq!(c.call("throttle.get", Value::Null).unwrap()["metered"]["on"], true);
        tx.send(DownloadCommand::SetMetered { on: false }).unwrap();
        next(&rx, &|m| {
            matches!(m, WorkerToGuiMessage::Bandwidth { status } if !status.metered.on)
        });

        // Pause and Resume keep the daemon's job: same id, same start time.
        tx.send(DownloadCommand::PauseAll).unwrap();
        next(&rx, &|m| matches!(m, WorkerToGuiMessage::Paused { id } if id == waiting_id));
        assert_eq!(c.get(2).unwrap()["state"], "paused");
        tx.send(DownloadCommand::Resume { id: *waiting_id }).unwrap();
        next(&rx, &|m| matches!(m, WorkerToGuiMessage::Queued { id, .. } if id == waiting_id));
        let resumed = c.get(2).unwrap();
        assert_eq!(resumed["state"], "queued");
        assert_eq!(resumed["scheduled_at"], later);

        // Remove takes the scheduled job out of the daemon's queue.
        tx.send(DownloadCommand::Remove { id: *waiting_id }).unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        while c.get(2).is_ok() {
            assert!(Instant::now() < deadline, "scheduled job still in the queue");
            std::thread::sleep(Duration::from_millis(50));
        }
        drop(tx);
        worker.join().unwrap();
        daemon.shutdown(&dirs);
    })
    .await
    .unwrap();
}

/// KGE-97: a rule added with `kget --rules add` applies to the daemon's next
/// job without a restart (the CLI tells the running daemon to reload), and a
/// broken config.json does not wipe what the daemon has.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rules_added_by_the_cli_apply_to_the_next_job_without_restart() {
    let server = MockServer::start().await;
    mount(&server, "data.bin", &[1u8; 4096]).await;
    let url = format!("{}/data.bin", server.uri());

    tokio::task::spawn_blocking(move || {
        let dirs = Dirs::new();
        let daemon = Daemon::start(&dirs, &[], &[]);
        let c = client(&dirs);
        assert!(
            c.call("version", Value::Null).unwrap()["methods"]
                .as_array()
                .unwrap()
                .contains(&json!("config.reload"))
        );

        for args in [
            &["--rules", "add", "name=bins", "ext=bin", "folder=Bins"][..],
            &["--rules", "enable"][..],
        ] {
            let out = dirs.command().args(args).output().unwrap();
            assert!(out.status.success(), "{args:?}: {out:?}");
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(
                stdout.contains("running KGet daemon now uses"),
                "{args:?}: {stdout}"
            );
        }

        let job = c.submit(&SubmitParams::new(url)).unwrap();
        let id = job["id"].as_u64().unwrap();
        let done = wait_state(&c, id, &["completed", "failed"]);
        assert_eq!(done["state"], "completed", "{done}");
        assert!(
            dirs.downloads.join("Bins").join("data.bin").is_file(),
            "the rule did not apply: {done}"
        );

        // A broken or empty file (an editor truncates before it writes):
        // reload fails and the daemon keeps its rules; `--rules add` refuses
        // to save over it, so nothing reaches the daemon.
        let file = dirs.config.join("config.json");
        for broken in ["{ not json", ""] {
            std::fs::write(&file, broken).unwrap();
            let out = dirs.command().args(["daemon", "reload"]).output().unwrap();
            assert!(!out.status.success(), "{broken:?}: {out:?}");
            assert!(
                String::from_utf8_lossy(&out.stderr).contains("keeps its current configuration"),
                "{broken:?}: {out:?}"
            );
            let out = dirs
                .command()
                .args(["--rules", "add", "name=isos", "ext=iso", "folder=Isos"])
                .output()
                .unwrap();
            assert!(!out.status.success(), "{broken:?}: {out:?}");
            assert!(
                String::from_utf8_lossy(&out.stderr).contains("nothing was changed"),
                "{broken:?}: {out:?}"
            );
            assert_eq!(std::fs::read_to_string(&file).unwrap(), broken);
            let cfg = c.call("config.get", Value::Null).unwrap();
            assert_eq!(cfg["config"]["rules"].as_array().unwrap().len(), 1, "{cfg}");
            assert_eq!(cfg["config"]["rules"][0]["name"], "bins", "{cfg}");
            assert_eq!(cfg["config"]["rules_enabled"], true, "{cfg}");
        }

        daemon.shutdown(&dirs);

        // No daemon: `daemon reload` says so with exit code 3.
        let out = dirs.command().args(["daemon", "reload"]).output().unwrap();
        assert_eq!(out.status.code(), Some(3), "{out:?}");
    })
    .await
    .unwrap();
}

/// KGE-97: the desktop app saves a rule and sends `ConfigChanged`; its worker
/// has the real daemon reload `config.json` (no notice to restart), and the
/// daemon's next job follows the rule.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_desktop_app_has_the_daemon_reload_its_rules() {
    use kget::app::{DownloadCommand, WorkerToGuiMessage, spawn_download_worker_with_source};
    use kget::source::DaemonSource;
    use std::sync::mpsc;

    let server = MockServer::start().await;
    mount(&server, "app.bin", &[2u8; 4096]).await;
    let url = format!("{}/app.bin", server.uri());

    tokio::task::spawn_blocking(move || {
        let dirs = Dirs::new();
        let daemon = Daemon::start(&dirs, &[], &[]);
        let c = client(&dirs);
        let source = DaemonSource::with_client(client(&dirs)).unwrap();
        let (tx, cmd_rx) = mpsc::channel();
        let (msg_tx, rx) = mpsc::channel();
        let _worker = spawn_download_worker_with_source(
            Box::new(source),
            kget::Config::default(),
            cmd_rx,
            msg_tx,
        );

        // What the Rules & Tags tab does: save config.json, then tell the
        // worker. The file is written while the daemon runs.
        let mut config = kget::Config::default();
        let (rule, _) =
            kget::rules::parse_rule_spec(&["name=apps", "ext=bin", "folder=Apps"]).unwrap();
        config.rules.push(rule);
        config.rules_enabled = true;
        std::fs::write(
            dirs.config.join("config.json"),
            serde_json::to_string_pretty(&config).unwrap(),
        )
        .unwrap();
        tx.send(DownloadCommand::ConfigChanged {
            config: Box::new(config),
        })
        .unwrap();
        // The worker handles commands in order: everything it says about
        // ConfigChanged comes before the answer to the Resume of a job it
        // does not have (Forgotten).
        tx.send(DownloadCommand::Resume { id: 777 }).unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match rx.recv_timeout(left).expect("message from the worker") {
                WorkerToGuiMessage::Notice { text } => panic!("unexpected notice: {text}"),
                WorkerToGuiMessage::Forgotten { id: 777 } => break,
                _ => {}
            }
        }
        let cfg = c.call("config.get", Value::Null).unwrap();
        assert_eq!(cfg["config"]["rules"][0]["name"], "apps", "{cfg}");

        let job = c.submit(&SubmitParams::new(url)).unwrap();
        let id = job["id"].as_u64().unwrap();
        let done = wait_state(&c, id, &["completed", "failed"]);
        assert_eq!(done["state"], "completed", "{done}");
        assert!(
            dirs.downloads.join("Apps").join("app.bin").is_file(),
            "the rule did not apply: {done}"
        );

        drop(tx);
        daemon.shutdown(&dirs);
    })
    .await
    .unwrap();
}

/// `kget queue when-done`: a `command` runs once when the queue finishes,
/// then the setting is off; `shutdown` goes through the test gate
/// (`KGET_POWER_COMMAND=record:`), so nothing is ever shut down.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn when_done_runs_the_command_once_and_never_powers_off_in_tests() {
    let server = MockServer::start().await;
    mount(&server, "a.bin", b"first").await;
    mount(&server, "b.bin", b"second").await;
    let dirs = Dirs::new();
    let record = dirs.config.join("power.txt");
    let marker = dirs.config.join("queue done");
    let gate = format!("record:{}", record.display());
    let daemon = Daemon::start(
        &dirs,
        &[
            ("KGET_POWER_COMMAND", gate.as_str()),
            ("KGET_WHEN_DONE_COUNTDOWN", "1"),
        ],
        &[],
    );

    let (ok, out, err) = queue_cli(&dirs, &["when-done"]);
    assert!(ok && out.contains("When done: nothing"), "{out}{err}");
    // Bad combinations are refused before reaching the daemon.
    for bad in [
        &["when-done", "off", "--always"][..],
        &["when-done", "shutdown", "now"][..],
        &["when-done", "command"][..],
        &["when-done", "command", "'unbalanced"][..],
    ] {
        let (ok, _, err) = queue_cli(&dirs, bad);
        assert!(!ok, "{bad:?} was accepted: {err}");
    }

    // Several words after `--` are taken as they are: no shell, so the
    // space in the file name needs no quoting.
    let m = marker.to_str().unwrap();
    let (ok, out, err) = queue_cli(&dirs, &["when-done", "command", "--", "touch", m]);
    assert!(ok, "{out}{err}");
    assert!(out.contains("When done: run touch"), "{out}");
    let (ok, out, _) = queue_cli(&dirs, &["list"]);
    assert!(ok && out.contains("When done: run touch"), "{out}");

    let c = client(&dirs);
    let id = c
        .submit(&SubmitParams::new(format!("{}/a.bin", server.uri())))
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    wait_state(&c, id, &["completed"]);
    let deadline = Instant::now() + Duration::from_secs(20);
    while !marker.exists() {
        assert!(
            Instant::now() < deadline,
            "the when-done command did not run"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let st = c.call("when_done.get", Value::Null).unwrap();
        if !st["last"].is_null() {
            assert_eq!(st["last"]["ok"], true, "{st}");
            assert_eq!(st["setting"]["action"], "off", "{st}");
            break;
        }
        assert!(Instant::now() < deadline, "no last run: {st}");
        std::thread::sleep(Duration::from_millis(50));
    }

    // Shutdown: the countdown ends and the gate records it instead.
    let (ok, out, err) = queue_cli(&dirs, &["when-done", "shutdown"]);
    assert!(ok && out.contains("shut down (once)"), "{out}{err}");
    let doctor = dirs.command().arg("--doctor").output().unwrap();
    let text = String::from_utf8_lossy(&doctor.stdout);
    assert!(text.contains("When done: shut down (once)"), "{text}");
    let id = c
        .submit(&SubmitParams::new(format!("{}/b.bin", server.uri())))
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    wait_state(&c, id, &["completed"]);
    // The action thread writes the record, then daemon.log, then the last
    // run: wait for the last step, so the other two are already there.
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let st = c.call("when_done.get", Value::Null).unwrap();
        if st["last"]["action"] == "shutdown" {
            assert_eq!(st["last"]["ok"], true, "{st}");
            break;
        }
        assert!(Instant::now() < deadline, "the shutdown did not run: {st}");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(std::fs::read_to_string(&record).unwrap(), "shutdown\n");
    let log = std::fs::read_to_string(dirs.config.join("daemon.log")).unwrap();
    assert!(log.contains("when-done shutdown: recorded in"), "{log}");
    let (ok, out, _) = queue_cli(&dirs, &["when-done"]);
    assert!(ok && out.contains("When done: nothing"), "{out}");
    assert!(out.contains("Last run: shutdown"), "{out}");
    daemon.shutdown(&dirs);
}

/// Without `KGET_POWER_COMMAND`, a test daemon refuses to shut down and
/// says so in daemon.log.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn when_done_shutdown_is_refused_in_tests_and_logged() {
    let server = MockServer::start().await;
    mount(&server, "c.bin", b"third").await;
    let dirs = Dirs::new();
    let mut cmd_env = vec![("KGET_WHEN_DONE_COUNTDOWN", "0")];
    // The developer's shell must not turn the gate off for this test.
    cmd_env.push(("KGET_POWER_COMMAND", ""));
    let daemon = Daemon::start(&dirs, &cmd_env, &[]);
    let c = client(&dirs);
    c.call("when_done.set", json!({"action": "sleep"})).unwrap();
    let id = c
        .submit(&SubmitParams::new(format!("{}/c.bin", server.uri())))
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    wait_state(&c, id, &["completed"]);
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let st = c.call("when_done.get", Value::Null).unwrap();
        if !st["last"].is_null() {
            assert_eq!(st["last"]["ok"], false, "{st}");
            break;
        }
        assert!(Instant::now() < deadline, "no last run: {st}");
        std::thread::sleep(Duration::from_millis(50));
    }
    let log = std::fs::read_to_string(dirs.config.join("daemon.log")).unwrap();
    assert!(
        log.contains("ERROR") && log.contains("when-done sleep failed"),
        "{log}"
    );
    daemon.shutdown(&dirs);
}

/// A completed job runs again as a new one, with what the daemon alone
/// knows: the password and the headers, which clients see redacted.
#[tokio::test(flavor = "multi_thread")]
async fn a_completed_job_can_be_repeated() {
    let server = MockServer::start().await;
    let answer = |body: &'static str, times| {
        Mock::given(method("GET"))
            .and(path("/f.bin"))
            .and(wiremock::matchers::basic_auth("me", "pw"))
            .and(wiremock::matchers::header("X-Token", "t"))
            .respond_with(ResponseTemplate::new(200).set_body_string(body))
            .up_to_n_times(times)
            .mount(&server)
    };
    answer("one", 1).await;
    answer("two", 2).await;
    answer("three", 1).await;
    let url = server.uri().replace("http://", "http://me:pw@") + "/f.bin";

    let dirs = Dirs::new();
    let daemon = Daemon::start(&dirs, &[], &[]);
    let c = client(&dirs);
    let read = |name: &str| std::fs::read_to_string(dirs.downloads.join(name)).unwrap();
    let ended = |job: Value| wait_state(&c, job["id"].as_u64().unwrap(), &["completed", "failed"]);
    let repeat = |params: Value| ended(c.call("repeat", params).unwrap());

    let first = ended(
        c.call(
            "submit",
            json!({"url": url, "headers": {"X-Token": "t"}, "retries": 1}),
        )
        .unwrap(),
    );
    assert_eq!(first["state"], "completed", "{first:#}");
    let id = first["id"].clone();

    let second = repeat(json!({ "id": id }));
    assert_eq!(second["state"], "completed", "{second:#}");
    assert_ne!(second["id"], id);
    assert_eq!(
        (read("f.bin").as_str(), read("f (1).bin").as_str()),
        ("one", "two")
    );
    let third = repeat(json!({"id": second["id"]}));
    assert!(third["path"].as_str().unwrap().ends_with("f (2).bin"));

    let replaced = repeat(json!({"id": id, "replace": true}));
    assert_eq!(replaced["state"], "completed", "{replaced:#}");
    assert_eq!(read("f.bin"), "three");
    // The server has no more answers: the file stays.
    let failed = repeat(json!({"id": id, "replace": true}));
    assert_eq!(failed["state"], "failed", "{failed:#}");
    assert_eq!(read("f.bin"), "three");

    assert_eq!(c.get(id.as_u64().unwrap()).unwrap()["state"], "completed");
    let code = |params: Value| c.call("repeat", params).unwrap_err().code;
    assert_eq!(code(json!({"id": failed["id"]})), codes::INVALID_STATE);
    assert_eq!(code(json!({"id": 999})), codes::JOB_NOT_FOUND);
    daemon.shutdown(&dirs);
}

/// The checksum is checked once the new file is in place: a mismatch must not
/// take the first file with it.
#[tokio::test(flavor = "multi_thread")]
async fn a_replacement_that_fails_its_checksum_brings_the_first_file_back() {
    use sha2::{Digest, Sha256};
    let server = MockServer::start().await;
    let good = hex::encode(Sha256::digest(b"good"));
    let answer = |file: &'static str, body: String, times| {
        Mock::given(method("GET"))
            .and(path(file))
            .respond_with(ResponseTemplate::new(200).set_body_string(body))
            .up_to_n_times(times)
            .mount(&server)
    };
    answer("/f.bin", "good".into(), 1).await;
    answer("/f.bin", "other".into(), 1).await;
    answer("/f.bin", "good".into(), 9).await;
    answer("/g.bin", "good".into(), 9).await;
    // The checksum file is gone when the job is repeated.
    answer("/g.sha256", format!("{good}  g.bin"), 1).await;

    let dirs = Dirs::new();
    let daemon = Daemon::start(&dirs, &[], &[]);
    let c = client(&dirs);
    let run = |method: &str, params: Value| {
        let id = c.call(method, params).unwrap()["id"].as_u64().unwrap();
        wait_state(&c, id, &["completed", "failed"])
    };
    let files = || {
        let mut all: Vec<_> = std::fs::read_dir(&dirs.downloads)
            .unwrap()
            .map(|f| f.unwrap().path())
            .map(|p| {
                (
                    p.file_name().unwrap().to_owned(),
                    std::fs::read_to_string(p).unwrap(),
                )
            })
            .collect();
        all.sort();
        all
    };
    let uri = server.uri();
    let f = run(
        "submit",
        json!({"url": format!("{uri}/f.bin"), "checksum": format!("sha256:{good}"), "retries": 1}),
    );
    let g = run(
        "submit",
        json!({"url": format!("{uri}/g.bin"), "checksum_url": format!("{uri}/g.sha256"), "retries": 1}),
    );
    let first: Vec<(std::ffi::OsString, String)> = vec![
        ("f.bin".into(), "good".into()),
        ("g.bin".into(), "good".into()),
    ];
    assert_eq!(files(), first);
    for job in [&f, &g] {
        let again = run("repeat", json!({"id": job["id"], "replace": true}));
        assert_eq!(again["state"], "failed", "{again:#}");
        assert_eq!(files(), first);
    }
    let again = run("repeat", json!({"id": f["id"], "replace": true}));
    assert_eq!(again["state"], "completed", "{again:#}");
    assert_eq!(files(), first, "nothing else is left in the folder");
    daemon.shutdown(&dirs);
}

/// KGE-178: the daemon is killed while a job connects, and nothing of the job
/// is on the disk. What another program puts there is not the job's.
#[test]
fn a_daemon_killed_while_a_job_connects_takes_no_file_of_another_program() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    let body = vec![b'm'; 300_000];
    for (engine, there) in [
        ("plain", "f.bin"),
        ("turbo", "f.bin"),
        ("plain", "f.bin.part"),
        ("turbo", "f.bin.part"),
    ] {
        let case = format!("{engine}, {there}");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/f.bin", listener.local_addr().unwrap());
        let (asked, open) = (
            Arc::new(AtomicUsize::new(0)),
            Arc::new(AtomicBool::new(false)),
        );
        let (count, answer, sent) = (asked.clone(), open.clone(), body.clone());
        // What the server did with each request, for the message of a failure.
        let served = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let notes = served.clone();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                count.fetch_add(1, Ordering::SeqCst);
                let (answer, sent, notes) = (answer.clone(), sent.clone(), notes.clone());
                std::thread::spawn(move || {
                    let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
                    let first = lines.next().and_then(Result::ok).unwrap_or_default();
                    let range = (lines.map_while(Result::ok).take_while(|l| !l.is_empty()))
                        .find_map(|l| {
                            l.to_lowercase()
                                .strip_prefix("range: bytes=")
                                .map(String::from)
                        });
                    if !answer.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_secs(60));
                        return;
                    }
                    let (from, to) = range.as_deref().and_then(|r| r.split_once('-')).map_or(
                        (0, sent.len()),
                        |(from, to)| {
                            let to = to.parse().map_or(sent.len(), |to: usize| to + 1);
                            (from.parse().unwrap(), to.min(sent.len()))
                        },
                    );
                    let status = match &range {
                        Some(_) => format!(
                            "206 Partial Content\r\nContent-Range: bytes {from}-{}/{}",
                            to - 1,
                            sent.len()
                        ),
                        None => "200 OK".into(),
                    };
                    let head = format!(
                        "HTTP/1.1 {status}\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\n\
                         Connection: close\r\n\r\n",
                        to - from
                    );
                    let wrote = stream.write_all(head.as_bytes()).and_then(|()| {
                        if first.starts_with("HEAD") {
                            return Ok(());
                        }
                        stream.write_all(&sent[from..to])
                    });
                    let note = format!("{} {range:?}: {from}..{to} {wrote:?}", first.trim());
                    notes.lock().unwrap().push(note);
                });
            }
        });

        let dirs = Dirs::new();
        let mut daemon = Daemon::start(&dirs, &[], &[]);
        let c = client(&dirs);
        let params = json!({ "url": url, "advanced": engine == "turbo", "retries": 1 });
        let id = c.submit(&serde_json::from_value(params).unwrap()).unwrap()["id"]
            .as_u64()
            .unwrap();
        let start = Instant::now();
        while asked.load(Ordering::SeqCst) == 0 {
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "{case}: no request"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        // The queue on the disk says that the job runs.
        std::thread::sleep(Duration::from_millis(1_100));
        daemon.child.kill().unwrap();
        drop(daemon);
        // No `.part`, no `.kget`, no data. The lock of the destination is
        // all that a kill may leave: one file with that name, holding the
        // number of the process and nothing else. It locks nothing.
        let left: Vec<String> = std::fs::read_dir(&dirs.downloads)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            left.iter().all(|n| n == ".f.bin.kget-lock"),
            "{case}: {left:?}"
        );
        for name in &left {
            let text = std::fs::read_to_string(dirs.downloads.join(name)).unwrap();
            assert!(
                (1..=10).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_digit()),
                "{case}: {text:?}"
            );
        }
        std::fs::write(dirs.downloads.join(there), "theirs").unwrap();

        open.store(true, Ordering::SeqCst);
        let _daemon = Daemon::start(&dirs, &[], &[]);
        let c = client(&dirs);
        let done = wait_state(&c, id, &["completed", "failed"]);
        assert_eq!(
            done["state"],
            "completed",
            "{case}: {done}\nthe server: {:#?}",
            served.lock().unwrap()
        );
        let path = PathBuf::from(done["path"].as_str().unwrap());
        assert!(
            std::fs::read(&path).unwrap() == body,
            "{case}: the data of the link"
        );
        if there == "f.bin" {
            assert_eq!(path.file_name().unwrap(), "f (1).bin", "{case}");
            let kept = std::fs::read(dirs.downloads.join(there)).unwrap();
            assert_eq!(kept, b"theirs", "{case}");
        }
        // The download after the kill went on to the end, and the lock that
        // the kill left is gone: the folder has the file of the link and
        // the one of the other program, nothing else.
        let end: Vec<String> = std::fs::read_dir(&dirs.downloads)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        let saved = path.file_name().unwrap().to_string_lossy().into_owned();
        assert!(end.contains(&saved), "{case}: {end:?}");
        assert!(
            end.iter().all(|n| *n == saved || n == there),
            "{case}: {end:?}"
        );
    }
}

/// Clients open a connection per request: a long list of links must not wait
/// for the daemon to look for each one.
#[test]
fn many_requests_in_a_row_are_answered_at_once() {
    let dirs = Dirs::new();
    let daemon = Daemon::start(&dirs, &[], &[]);
    let c = client(&dirs);
    let started = Instant::now();
    for _ in 0..100 {
        c.call("version", Value::Null).unwrap();
    }
    let took = started.elapsed();
    // 5 s when each connection waits 50 ms to be accepted.
    assert!(took < Duration::from_secs(3), "{took:?}");
    daemon.shutdown(&dirs);
}

/// KGE-131: the client expands the pattern and submits one job per URL.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn queue_add_glob_queues_every_url_with_its_own_file() {
    let server = MockServer::start().await;
    for (name, body) in [("us/f.zip", "us"), ("eu/f.zip", "eu"), ("g[1-2]", "one")] {
        mount(&server, name, body.as_bytes()).await;
    }
    let uri = server.uri();
    tokio::task::spawn_blocking(move || {
        let dirs = Dirs::new();
        let daemon = Daemon::start(&dirs, &[], &[]);
        std::fs::create_dir_all(&dirs.downloads).unwrap();
        std::fs::write(dirs.downloads.join("f.zip"), b"mine").unwrap();
        let url = format!("{uri}/{{us,eu}}/f.zip");
        let (ok, out, err) = queue_cli(&dirs, &["add", "--glob", "--wait", &url]);
        assert!(ok, "{out}{err}");
        assert!(out.contains("2 of 2 downloads completed."), "{out}");
        let read = |name: &str| std::fs::read_to_string(dirs.downloads.join(name)).unwrap();
        assert_eq!(read("f.zip"), "mine", "never replaced");
        assert_eq!(
            (read("f (1).zip"), read("f (2).zip")),
            ("us".into(), "eu".into())
        );

        // `-O` is the folder; one JSON line per job.
        let folder = dirs.downloads.join("sub");
        let args = [
            "add",
            "--glob",
            "--json",
            "-O",
            folder.to_str().unwrap(),
            &url,
        ];
        let (ok, out, err) = queue_cli(&dirs, &args);
        assert!(ok, "{out}{err}");
        let jobs: Vec<Value> = out
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        let outputs: Vec<PathBuf> = jobs
            .iter()
            .map(|j| j["job"]["output"].as_str().unwrap().into())
            .collect();
        assert_eq!(outputs, [folder.join("f.zip"), folder.join("f (1).zip")]);

        // Nothing is queued by a bad pattern, or without `--glob`.
        let c = client(&dirs);
        let count = c.list().unwrap().len();
        let (ok, _, err) = queue_cli(&dirs, &["add", "--glob", &format!("{uri}/[1-5:0]")]);
        assert!(!ok && err.contains("invalid step"), "{err}");
        assert_eq!(c.list().unwrap().len(), count);
        let (ok, out, err) = queue_cli(&dirs, &["add", &format!("{uri}/g[1-2]")]);
        assert!(ok, "{out}{err}");
        assert_eq!(c.list().unwrap().len(), count + 1);
        daemon.shutdown(&dirs);
    })
    .await
    .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn via_daemon_glob_follows_every_job() {
    let server = MockServer::start().await;
    mount(&server, "f1.bin", b"one").await;
    mount(&server, "f2.bin", b"two").await;
    let uri = server.uri();
    tokio::task::spawn_blocking(move || {
        let dirs = Dirs::new();
        let daemon = Daemon::start(&dirs, &[], &[]);
        let run = |pattern: &str| {
            let out = dirs
                .command()
                .args(["--glob", "--via-daemon", "--jsonl", "-O"])
                .arg(dirs.downloads.join("out"))
                .arg(format!("{uri}/{pattern}"))
                .stdin(Stdio::null())
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
            (out.status.code(), jsonl_lines(&stdout))
        };
        let last_of = |events: &[Value], url: &str| {
            let mine: Vec<&Value> = events.iter().filter(|e| e["url"] == url).collect();
            assert_eq!(mine[0]["event"], "queued", "{events:?}");
            assert!(mine.iter().all(|e| e["job_id"] == mine[0]["job_id"]));
            mine.last().unwrap()["event"].as_str().unwrap().to_string()
        };
        let (code, events) = run("f[1-2].bin");
        assert_eq!(code, Some(0), "{events:?}");
        for n in 1..=2 {
            assert_eq!(last_of(&events, &format!("{uri}/f{n}.bin")), "completed");
        }
        assert_eq!(
            std::fs::read(dirs.downloads.join("out/f2.bin")).unwrap(),
            b"two"
        );

        // One of them fails: so does the command, after the others ended.
        let (code, events) = run("f[2-3].bin");
        assert_eq!(code, Some(1), "{events:?}");
        assert_eq!(last_of(&events, &format!("{uri}/f2.bin")), "completed");
        assert_eq!(last_of(&events, &format!("{uri}/f3.bin")), "error");
        daemon.shutdown(&dirs);
    })
    .await
    .unwrap();
}

#[cfg(unix)]
#[test]
fn via_daemon_glob_ctrl_c_leaves_every_job_in_the_daemon() {
    let dirs = Dirs::new();
    let daemon = Daemon::start(&dirs, &[], &[]);
    let c = client(&dirs);
    let spec = time_spec_tomorrow();
    let mut run = ClientRun::spawn(
        &dirs,
        &[
            "--glob",
            "--via-daemon",
            "--jsonl",
            "--at",
            &spec,
            "http://127.0.0.1:9/f[1-2].iso",
        ],
    );
    let jobs = wait_jobs(&c, 2);
    assert!(jobs.iter().all(|j| j["scheduled_at"].is_u64()), "{jobs:?}");
    run.expect_line("\"queued\"");
    run.expect_line("\"queued\"");
    run.interrupt();
    assert_eq!(run.exit_code(Duration::from_secs(5)), 130);
    let rest: Vec<String> = run.lines.try_iter().collect();
    let events = jsonl_lines(&rest.join("\n"));
    assert_eq!(events.len(), 2, "{events:?}");
    assert!(
        events.iter().all(|e| e["event"] == "detached"),
        "{events:?}"
    );
    assert_eq!(c.list().unwrap().len(), 2);
    daemon.shutdown(&dirs);
}

/// Every submit is saved to disk, so a long list takes a while: Ctrl+C must
/// not wait for its end.
#[cfg(unix)]
#[test]
fn via_daemon_glob_ctrl_c_stops_a_long_list() {
    let dirs = Dirs::new();
    let daemon = Daemon::start(&dirs, &[], &[]);
    let c = client(&dirs);
    let spec = time_spec_tomorrow();
    let url = "http://127.0.0.1:9/f[1-10000].iso";
    let args = ["--glob", "--via-daemon", "--jsonl", "--at", &spec, url];
    let mut run = ClientRun::spawn(&dirs, &args);
    run.expect_line("\"queued\"");
    run.interrupt();
    assert_eq!(run.exit_code(Duration::from_secs(20)), 130);
    let err = run.stderr();
    let queued = c.list().unwrap().len();
    assert!(queued < 10_000, "the whole list was queued");
    assert!(
        err.contains(&format!("Stopped: {queued} of 10000 URLs were queued.")),
        "{err}"
    );
    daemon.shutdown(&dirs);
}

/// Another client (the macOS app's "Clear Completed") removes a finished job
/// while the rest of a long list is still being submitted: the command reads
/// the job's last event later, and must follow the others to their end.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn glob_follows_the_others_when_a_finished_job_is_removed() {
    const COUNT: usize = 1000;
    let server = MockServer::start().await;
    mount(&server, "f1.bin", b"one").await;
    let url = format!("{}/f[1-{COUNT}].bin", server.uri());
    tokio::task::spawn_blocking(move || {
        for args in [
            &["--glob", "--via-daemon", "--jsonl"][..],
            &["queue", "add", "--glob", "--wait"],
        ] {
            let dirs = Dirs::new();
            let daemon = Daemon::start(&dirs, &[], &[]);
            let c = client(&dirs);
            let mut run = ClientRun::spawn(&dirs, &[args, &[url.as_str()]].concat());
            let first = run.lines.recv_timeout(Duration::from_secs(20)).unwrap();
            wait_state(&c, 1, &["completed"]);
            c.call("remove", json!({"id": 1})).unwrap();
            assert!(c.list().unwrap().len() < COUNT - 1, "submitted too fast");
            // The other URLs answer 404.
            assert_eq!(run.exit_code(Duration::from_secs(120)), 1);
            let lines: Vec<String> = std::iter::once(first).chain(run.lines.iter()).collect();
            if args.contains(&"--jsonl") {
                let events = jsonl_lines(&lines.join("\n"));
                for id in 1..=COUNT {
                    let last = events.iter().rfind(|e| e["job_id"] == id).unwrap();
                    let expected = if id == 1 { "completed" } else { "error" };
                    assert_eq!(last["event"], expected, "job {id}: {last}");
                }
            } else {
                let last = lines.last().unwrap();
                assert_eq!(last, &format!("1 of {COUNT} downloads completed."));
            }
            daemon.shutdown(&dirs);
        }
    })
    .await
    .unwrap();
}

/// `kget config set <key> <value> --json`: the exit code and the one line.
fn config_set(dirs: &Dirs, key: &str, value: &str) -> (Option<i32>, Value) {
    let mut cmd = dirs.command();
    let out = cmd
        .args(["config", "set", key, value, "--json"])
        .output()
        .unwrap();
    let line = String::from_utf8(out.stdout).unwrap();
    assert_eq!(line.lines().count(), 1, "{line}");
    (out.status.code(), serde_json::from_str(&line).unwrap())
}

/// KGE-155: what the macOS app calls to save its settings.
#[test]
fn config_set_keeps_the_rest_of_the_file_and_refuses_a_broken_one() {
    let dirs = Dirs::new();
    let file = dirs.config.join("config.json");
    let read = || serde_json::from_str::<Value>(&std::fs::read_to_string(&file).unwrap()).unwrap();
    // No file yet, and no daemon.
    let (code, event) = config_set(&dirs, "bandwidth.limit", "2097152");
    assert_eq!(code, Some(0));
    assert_eq!(
        event,
        json!({"v": 1, "event": "config", "key": "bandwidth.limit", "value": 2097152,
               "daemon": "not_running"})
    );
    let before = json!({"from_the_future": {"a": [1]}, "rules_enabled": true,
        "bandwidth": {"limit": 5, "metered": {"mode": "pause", "limit": 9}}});
    std::fs::write(&file, before.to_string()).unwrap();
    let tool = dirs.config.join("yt-dlp");
    assert_eq!(
        config_set(&dirs, "ytdlp_path", tool.to_str().unwrap()).0,
        Some(0)
    );
    let (_, event) = config_set(&dirs, "bandwidth.limit", "");
    assert_eq!(event["value"], Value::Null);
    let mut expected = before;
    expected["ytdlp_path"] = json!(tool);
    expected["bandwidth"]["limit"] = Value::Null;
    assert_eq!(read(), expected);

    // Refused: an `error` event, exit code 1, and the file as it was.
    let refused = |key, value, code| {
        let before = std::fs::read(&file).unwrap();
        let (exit, event) = config_set(&dirs, key, value);
        assert_eq!(
            (exit, &event["event"]),
            (Some(1), &json!("error")),
            "{event}"
        );
        assert_eq!(
            (&event["v"], &event["code"]),
            (&json!(1), &json!(code)),
            "{event}"
        );
        assert_eq!(event["retryable"], false);
        assert_eq!(std::fs::read(&file).unwrap(), before);
    };
    refused("proxy.password", "x", "config_unknown_key");
    refused("bandwidth.limit", "-5", "config_invalid_value");
    refused("daemon.download_dir", "relative", "config_invalid_value");
    for broken in ["{ not json", "", "[]", r#"{"rules": 3}"#] {
        std::fs::write(&file, broken).unwrap();
        refused("bandwidth.limit", "1000", "config_unreadable");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode =
            |m| std::fs::set_permissions(&dirs.config, std::fs::Permissions::from_mode(m)).unwrap();
        std::fs::write(&file, "{}").unwrap();
        mode(0o500);
        // Root may write anyway.
        if std::fs::write(dirs.config.join("probe"), b"").is_err() {
            refused("bandwidth.limit", "1000", "config_write_failed");
        }
        mode(0o700);
    }
}

/// A reader (the daemon, an app) never sees a half-written `config.json`.
#[test]
fn config_set_writes_the_file_in_one_step() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let dirs = Dirs::new();
    let file = dirs.config.join("config.json");
    let filler = "x".repeat(4 << 20);
    std::fs::write(&file, json!({"filler": filler}).to_string()).unwrap();
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let reader = scope.spawn(|| {
            let mut limits = std::collections::BTreeSet::new();
            while !done.load(Ordering::SeqCst) {
                // On Windows, opening can fail while the file is replaced.
                let Ok(text) = std::fs::read_to_string(&file) else {
                    continue;
                };
                let v: Value = serde_json::from_str(&text).expect("a complete file");
                assert_eq!(v["filler"].as_str().map(str::len), Some(filler.len()));
                limits.insert(v["bandwidth"]["limit"].as_u64());
            }
            limits
        });
        for limit in 1..=5 {
            let (code, event) = config_set(&dirs, "bandwidth.limit", &limit.to_string());
            assert_eq!(code, Some(0), "{event}");
        }
        done.store(true, Ordering::SeqCst);
        assert!(reader.join().unwrap().len() > 1, "the reader saw no change");
    });
    let names = std::fs::read_dir(&dirs.config).unwrap();
    let names: Vec<_> = names.map(|e| e.unwrap().file_name()).collect();
    assert!(
        names.iter().all(|n| !n.to_string_lossy().ends_with(".tmp")),
        "{names:?}"
    );
}

/// The running daemon follows the limit at once, and says that the download
/// folder needs a restart.
#[test]
fn config_set_says_what_the_running_daemon_did() {
    let dirs = Dirs::new();
    let daemon = Daemon::start(&dirs, &[], &[]);
    let c = client(&dirs);
    let limit = || c.call("throttle.get", Value::Null).unwrap()["limit"].clone();
    assert_eq!(limit(), Value::Null);
    for (value, expected) in [("1M", json!(1 << 20)), ("0", Value::Null)] {
        let (_, event) = config_set(&dirs, "bandwidth.limit", value);
        assert_eq!(
            (&event["daemon"], &event["value"]),
            (&json!("reloaded"), &expected)
        );
        assert_eq!(limit(), expected);
    }
    let tool = dirs.config.join("yt-dlp");
    let (_, event) = config_set(&dirs, "ytdlp_path", tool.to_str().unwrap());
    assert_eq!(event["daemon"], "reloaded", "{event}");

    let folder = |dir: &std::path::Path| {
        config_set(&dirs, "daemon.download_dir", dir.to_str().unwrap()).1["daemon"].clone()
    };
    assert_eq!(folder(&dirs.downloads), "reloaded", "already its folder");
    let other = dirs.config.join("other");
    assert_eq!(folder(&other), "restart_required");
    let used = c.call("config.get", Value::Null).unwrap()["download_dir"].clone();
    assert_eq!(used, json!(dirs.downloads.canonicalize().unwrap()));
    daemon.shutdown(&dirs);
}

/// KGE-137: the switch in the macOS app.
#[tokio::test(flavor = "multi_thread")]
async fn config_set_turns_the_automatic_referer_off_and_on() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string("data"))
        .mount(&server)
        .await;
    let base = server.uri();
    tokio::task::spawn_blocking(move || {
        let dirs = Dirs::new();
        let daemon = Daemon::start(&dirs, &[], &[]);
        let c = client(&dirs);
        for (file, change) in [
            ("default", None),
            ("off", Some(("false", false))),
            ("on", Some(("", true))),
        ] {
            if let Some((value, stored)) = change {
                let (code, event) = config_set(&dirs, "optimization.auto_referer", value);
                assert_eq!(code, Some(0), "{event}");
                assert_eq!(
                    (&event["value"], &event["daemon"]),
                    (&json!(stored), &json!("reloaded"))
                );
            }
            let job = c
                .submit(&SubmitParams::new(format!("{base}/{file}")))
                .unwrap();
            wait_state(&c, job["id"].as_u64().unwrap(), &["completed"]);
        }
        daemon.shutdown(&dirs);
    })
    .await
    .unwrap();
    let requests = server.received_requests().await.unwrap();
    for (file, sent) in [("/default", true), ("/off", false), ("/on", true)] {
        let mut of_file = requests.iter().filter(|r| r.url.path() == file).peekable();
        assert!(of_file.peek().is_some(), "{file}");
        assert!(
            of_file.all(|r| r.headers.contains_key("referer") == sent),
            "{file}"
        );
    }
}

/// An app may save its settings all at once.
#[test]
fn config_set_at_the_same_time_loses_nothing() {
    let dirs = Dirs::new();
    let file = dirs.config.join("config.json");
    for round in 1..=10 {
        let path = dirs.config.join(format!("p{round}"));
        let path = path.to_str().unwrap();
        let limit = round.to_string();
        let settings = [
            ("daemon.download_dir", path),
            ("ytdlp_path", path),
            ("bandwidth.limit", limit.as_str()),
        ];
        std::thread::scope(|scope| {
            for (key, value) in settings {
                let dirs = &dirs;
                scope.spawn(move || assert_eq!(config_set(dirs, key, value).0, Some(0)));
            }
        });
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(v["daemon"]["download_dir"], path, "round {round}: {v}");
        assert_eq!(v["ytdlp_path"], path, "round {round}: {v}");
        assert_eq!(v["bandwidth"]["limit"], round, "round {round}: {v}");
    }
}

/// `KGET_YTDLP_PATH` in the daemon's environment wins over the setting.
#[test]
fn config_set_says_when_the_environment_of_the_daemon_wins() {
    let dirs = Dirs::new();
    let old = dirs.config.join("yt-old");
    let old = old.to_str().unwrap();
    let daemon = Daemon::start(&dirs, &[("KGET_YTDLP_PATH", old)], &[]);
    let new = dirs.config.join("yt-new");
    let (code, event) = config_set(&dirs, "ytdlp_path", new.to_str().unwrap());
    assert_eq!(
        (code, &event["daemon"]),
        (Some(0), &json!("failed")),
        "{event}"
    );
    let why = event["daemon_message"].as_str().unwrap();
    assert!(
        why.contains("KGET_YTDLP_PATH") && why.contains(old),
        "{why}"
    );
    let (_, event) = config_set(&dirs, "ytdlp_path", old);
    assert_eq!(event["daemon"], "reloaded", "the same path: {event}");
    daemon.shutdown(&dirs);
}

/// A daemon that does not answer is there, with the old setting; one that
/// was killed (its socket file stays) is not.
#[cfg(unix)]
#[test]
fn config_set_tells_a_frozen_daemon_from_none() {
    let dirs = Dirs::new();
    let daemon = Daemon::start(&dirs, &[], &[]);
    let signal = |name: &str| {
        let pid = daemon.child.id().to_string();
        assert!(
            Command::new("kill")
                .args([name, &pid])
                .status()
                .unwrap()
                .success()
        );
    };
    signal("-STOP");
    let (code, event) = config_set(&dirs, "bandwidth.limit", "2M");
    signal("-CONT");
    assert_eq!(
        (code, &event["daemon"]),
        (Some(0), &json!("failed")),
        "{event}"
    );
    assert!(event["daemon_message"].is_string(), "{event}");
    drop(daemon);
    let (_, event) = config_set(&dirs, "bandwidth.limit", "3M");
    assert_eq!(event["daemon"], "not_running", "{event}");
}

/// An error whose text has a link right after a curly quote is logged, and the
/// queue is still saved afterwards.
#[cfg(unix)]
#[test]
fn an_error_in_any_alphabet_does_not_stop_saving_the_queue() {
    use std::os::unix::fs::PermissionsExt;
    let dirs = Dirs::new();
    let fake = dirs.config.join("yt-dlp");
    let script = "#!/bin/sh\n[ \"$1\" = --version ] && echo 2026.01.01 && exit 0\n\
                  echo 'ERROR: \u{201c}https://e.example/a\u{201d} is not available' >&2\nexit 1\n";
    std::fs::write(&fake, script).unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let env = [("KGET_YTDLP_PATH", fake.to_str().unwrap())];
    let daemon = Daemon::start(&dirs, &env, &[]);
    let c = client(&dirs);
    let video = c
        .submit(&SubmitParams {
            url: "https://www.youtube.com/watch?v=aaaaaaaaaaa".into(),
            ..Default::default()
        })
        .unwrap();
    let failed = wait_state(&c, video["id"].as_u64().unwrap(), &["failed"]);
    let error = failed["error"].to_string();
    assert!(error.contains("\u{201c}https://e.example/a"), "{error}");

    let later = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 86_400;
    c.submit(&SubmitParams {
        url: "https://e.example/later.bin".into(),
        scheduled_at: Some(later),
        ..Default::default()
    })
    .unwrap();
    // Killed, so only what was saved along the way comes back.
    std::thread::sleep(Duration::from_secs(1));
    drop(daemon);

    let daemon = Daemon::start(&dirs, &env, &[]);
    let urls: Vec<_> = wait_jobs(&client(&dirs), 2)
        .iter()
        .map(|j| j["job"]["url"].as_str().unwrap_or_default().to_string())
        .collect();
    assert!(urls.iter().any(|u| u.ends_with("later.bin")), "{urls:?}");
    daemon.shutdown(&dirs);
}
