//! `kget mcp` tests: MCP sessions driven through stdin/stdout of the built
//! binary, with an in-process job manager (no daemon) and a wiremock server.

mod common;

use assert_cmd::Command as AssertCommand;
use serde_json::{Value, json};
use sha2::Digest;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;
use tempfile::TempDir;
use wiremock::matchers::{header_exists, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// Isolated config/runtime dirs (no daemon is ever found) and a root dir.
struct Env {
    _tmp: TempDir,
    config: std::path::PathBuf,
    runtime: std::path::PathBuf,
    root: std::path::PathBuf,
}

impl Env {
    fn new() -> Self {
        let tmp = tempfile::Builder::new()
            .prefix("km")
            .tempdir_in(std::env::temp_dir())
            .unwrap();
        let base = tmp.path().to_path_buf();
        let e = Self {
            config: base.join("c"),
            runtime: base.join("r"),
            root: base.join("root"),
            _tmp: tmp,
        };
        std::fs::create_dir_all(&e.root).unwrap();
        e
    }

    fn apply(&self, cmd: &mut Command) {
        cmd.env("KGET_CONFIG_DIR", &self.config)
            .env("KGET_RUNTIME_DIR", &self.runtime)
            .env("KGET_KEYCHAIN", "off")
            .args(["mcp", "--no-daemon", "--root"])
            .arg(&self.root);
    }
}

fn initialize() -> Value {
    json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
        "protocolVersion":"2025-06-18","capabilities":{},
        "clientInfo":{"name":"kget-tests","version":"0"}}})
}

/// Run a whole session at once (stdin closed at the end) and return every
/// output line as JSON.
fn one_shot(env: &Env, messages: &[Value]) -> Vec<Value> {
    let input: String = messages.iter().map(|m| format!("{m}\n")).collect();
    let mut cmd = common::command();
    env.apply(&mut cmd);
    let out = AssertCommand::from_std(cmd)
        .write_stdin(input)
        .timeout(Duration::from_secs(60))
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).expect("stdout carries only JSON-RPC"))
        .collect()
}

#[test]
fn initialize_and_list_tools() {
    let env = Env::new();
    let out = one_shot(
        &env,
        &[
            initialize(),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
            json!({"jsonrpc":"2.0","id":3,"method":"ping"}),
            json!({"jsonrpc":"2.0","id":4,"method":"resources/list"}),
        ],
    );
    assert_eq!(out.len(), 4, "notifications get no answer: {out:?}");
    let init = &out[0]["result"];
    assert_eq!(init["protocolVersion"], "2025-06-18");
    assert_eq!(init["serverInfo"]["name"], "kget");
    assert!(init["capabilities"]["tools"].is_object());

    let tools = out[1]["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    for expected in [
        "download",
        "download_status",
        "list_downloads",
        "cancel_download",
        "pause_download",
        "resume_download",
        "search_history",
        "verify_checksum",
        "preview_zip",
        "get_config",
    ] {
        assert!(names.contains(&expected), "{expected} in {names:?}");
    }
    // Every schema is a closed JSON Schema object whose required keys exist.
    for t in tools {
        let s = &t["inputSchema"];
        assert_eq!(s["type"], "object");
        assert_eq!(s["additionalProperties"], false);
        for r in s["required"].as_array().into_iter().flatten() {
            assert!(s["properties"][r.as_str().unwrap()].is_object());
        }
        assert!(t["description"].as_str().unwrap().len() > 20);
    }
    assert_eq!(out[2]["result"], json!({}));
    assert_eq!(out[3]["error"]["code"], -32601);
}

/// A live session: send messages and read answers as they come.
struct Session {
    child: Child,
    /// `None` once closed
    stdin: Option<ChildStdin>,
    lines: Receiver<Value>,
    notifications: Vec<Value>,
}

impl Session {
    fn start(env: &Env) -> Self {
        let mut cmd = common::command();
        env.apply(&mut cmd);
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().unwrap();
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let v: Value = serde_json::from_str(&line).expect("JSON on stdout");
                if tx.send(v).is_err() {
                    break;
                }
            }
        });
        let mut s = Self {
            child,
            stdin,
            lines,
            notifications: Vec::new(),
        };
        assert!(s.request(initialize())["result"].is_object());
        s.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
        s
    }

    fn send(&mut self, msg: Value) {
        let stdin = self.stdin.as_mut().unwrap();
        writeln!(stdin, "{msg}").unwrap();
        stdin.flush().unwrap();
    }

    /// Send a request and wait for its answer, keeping notifications.
    fn request(&mut self, msg: Value) -> Value {
        let id = msg["id"].clone();
        self.send(msg);
        loop {
            let v = self
                .lines
                .recv_timeout(Duration::from_secs(60))
                .expect("answer");
            if v["id"] == id && v.get("method").is_none() {
                return v;
            }
            self.notifications.push(v);
        }
    }

    fn tool(&mut self, id: u64, name: &str, args: Value) -> Value {
        self.request(json!({"jsonrpc":"2.0","id":id,"method":"tools/call",
            "params":{"name":name,"arguments":args,"_meta":{"progressToken":format!("p{id}")}}}))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn download_status_verify_and_errors() {
    let server = MockServer::start().await;
    let body: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    Mock::given(method("GET"))
        .and(path("/model.bin"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(body.clone()))
        .mount(&server)
        .await;
    let url = format!("{}/model.bin", server.uri());
    let sha = hex::encode(sha2::Sha256::digest(&body));

    tokio::task::spawn_blocking(move || {
        let env = Env::new();
        let mut s = Session::start(&env);

        let r = s.tool(
            10,
            "download",
            json!({"url": url, "dir": "models", "checksum": format!("sha256:{sha}")}),
        );
        let res = &r["result"];
        assert_eq!(res["isError"], false, "{r}");
        let data = &res["structuredContent"];
        assert_eq!(data["state"], "completed");
        let saved = std::path::PathBuf::from(data["path"].as_str().unwrap());
        assert!(saved.starts_with(env.root.canonicalize().unwrap().join("models")));
        assert_eq!(std::fs::read(&saved).unwrap(), body);
        assert_eq!(res["content"][0]["type"], "text");
        // Progress notifications, if any, belong to this request and grow.
        let mut last = -1.0;
        for n in &s.notifications {
            assert_eq!(n["method"], "notifications/progress");
            assert_eq!(n["params"]["progressToken"], "p10");
            let p = n["params"]["progress"].as_f64().unwrap();
            assert!(p > last);
            last = p;
        }

        let id = data["id"].as_u64().unwrap();
        let st = s.tool(11, "download_status", json!({"id": id}));
        assert_eq!(st["result"]["structuredContent"]["state"], "completed");
        let list = s.tool(12, "list_downloads", json!({}));
        assert_eq!(
            list["result"]["structuredContent"]["jobs"]
                .as_array()
                .unwrap()
                .len(),
            1
        );

        // Same name again: a free name is chosen, nothing is overwritten.
        let again = s.tool(
            13,
            "download",
            json!({"url": url, "dir": "models", "wait": false}),
        );
        let p = again["result"]["structuredContent"]["path"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(p.ends_with("model (1).bin"), "{p}");

        let v = s.tool(
            14,
            "verify_checksum",
            json!({"path": "models/model.bin", "expected": sha}),
        );
        assert_eq!(v["result"]["structuredContent"]["matches"], true, "{v}");
        let v = s.tool(
            15,
            "verify_checksum",
            json!({"path": "models/model.bin", "expected": "md5:00000000000000000000000000000000"}),
        );
        assert_eq!(v["result"]["isError"], true);
        assert_eq!(v["result"]["structuredContent"]["matches"], false);

        // Writes and reads outside the root are tool errors.
        for (n, args) in [
            (16, json!({"url": url, "dir": "../escape"})),
            (17, json!({"url": url, "filename": "../../escape.bin"})),
            (18, json!({"url": url, "dir": "/"})),
        ] {
            let r = s.tool(n, "download", args);
            assert_eq!(r["result"]["isError"], true, "{r}");
        }
        let r = s.tool(19, "verify_checksum", json!({"path": "/etc/hosts"}));
        assert_eq!(r["result"]["isError"], true);
        assert!(!env.root.parent().unwrap().join("escape").exists());
        assert!(
            !env.root
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .join("escape.bin")
                .exists()
        );

        // Unknown tools and bad ids.
        assert_eq!(s.tool(20, "rm_rf", json!({}))["error"]["code"], -32602);
        assert_eq!(
            s.tool(21, "cancel_download", json!({"id": 999}))["result"]["isError"],
            true
        );

        let cfg = s.tool(22, "get_config", json!({}));
        let c = &cfg["result"]["structuredContent"];
        assert_eq!(c["backend"], "in-process");
        assert_eq!(c["allowed_root"], json!(env.root.canonicalize().unwrap()));
        assert!(c["config"]["proxy"].get("password").is_none());
    })
    .await
    .unwrap();
}

#[test]
fn parse_errors_keep_the_session_alive() {
    let env = Env::new();
    let input = [
        initialize(),
        json!("not an object"),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
    ];
    let mut cmd = common::command();
    env.apply(&mut cmd);
    let text: String = format!("{}\n{{broken json\n{}\n{}\n", input[0], input[1], input[2]);
    let out = AssertCommand::from_std(cmd)
        .write_stdin(text)
        .timeout(Duration::from_secs(60))
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let lines: Vec<Value> = String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines[1]["error"]["code"], -32700);
    assert_eq!(lines[2]["error"]["code"], -32600);
    assert!(lines[3]["result"]["tools"].is_array());
}

/// An argument of the wrong type is an error that names it, and nothing is
/// queued. Each one used to be read as "not given": `"0"` as text was not
/// "wait forever" but the default time, a checksum sent as a number was a
/// download without any check, a `start_at` as a number started at once and
/// a `select` as a number downloaded the whole torrent.
#[test]
fn an_argument_of_the_wrong_type_is_an_error() {
    let env = Env::new();
    let mut s = Session::start(&env);
    let url = "http://127.0.0.1:9/a.iso";
    let wrong = [
        ("torrent_stall_timeout_secs", json!("0")),
        ("torrent_stall_timeout_secs", json!(-5)),
        ("seed_time_secs", json!("3600")),
        ("seed_time_secs", json!(1.5)),
        ("checksum", json!(123)),
        ("start_at", json!(1_900_000_000)),
        ("select", json!(3)),
    ];
    for (id, (key, value)) in (20..).zip(wrong) {
        let r = s.tool(
            id,
            "download",
            json!({"url": url, "wait": false, key: value}),
        );
        assert_eq!(r["result"]["isError"], true, "{key}: {r}");
        let text = r["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains(key), "{text}");
        if key == "start_at" {
            // `download_status` shows it as a number: say what is expected.
            assert!(text.contains("RFC 3339"), "{text}");
        }
    }
    let list = s.tool(40, "list_downloads", json!({}));
    assert_eq!(
        list["result"]["structuredContent"]["jobs"],
        json!([]),
        "nothing was queued: {list}"
    );

    // The other tools too.
    for (id, (tool, args)) in (50..).zip([
        ("download_status", json!({"id": "1"})),
        ("list_downloads", json!({"limit": "5"})),
        ("search_history", json!({"limit": "5"})),
        ("verify_checksum", json!({"path": 5})),
        ("preview_zip", json!({"path": "a.zip", "limit": "5"})),
    ]) {
        let r = s.tool(id, tool, args);
        assert_eq!(r["result"]["isError"], true, "{tool}: {r}");
        let text = r["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("must be"), "{tool}: {text}");
    }
    // A whole number written as 5.0 is one, and `null` is "not given".
    let r = s.tool(60, "list_downloads", json!({"limit": 5.0, "state": null}));
    assert_eq!(r["result"]["isError"], false, "{r}");

    // A list given as a single text is a list of one, as it always was:
    // whatever the download then does, it is not refused for its type.
    let lists = ["tags", "include", "exclude", "select_glob"];
    for (id, key) in (70..).step_by(2).zip(lists) {
        for (id, value) in [(id, json!("a")), (id + 1, json!(["a", "b"]))] {
            let r = s.tool(
                id,
                "download",
                json!({"url": url, "wait": false, key: value}),
            );
            let text = r["result"]["content"][0]["text"].as_str().unwrap();
            assert!(!text.contains(&format!("'{key}' must be")), "{text}");
        }
    }
}

#[test]
fn scheduling_without_a_daemon_is_refused() {
    // `--no-daemon`: the queue lives in this process and would vanish with
    // the session, so start_at is refused instead of silently lost.
    let env = Env::new();
    let mut s = Session::start(&env);
    let url = "http://127.0.0.1:9/later.iso";

    let past = s.tool(
        20,
        "download",
        json!({"url": url, "start_at": "2020-01-01 00:00"}),
    );
    assert_eq!(past["result"]["isError"], true, "{past}");
    let text = past["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("in the past"), "{text}");

    let when = (chrono::Local::now() + chrono::Duration::days(2))
        .format("%Y-%m-%d %H:%M")
        .to_string();
    let r = s.tool(21, "download", json!({"url": url, "start_at": when}));
    assert_eq!(r["result"]["isError"], true, "{r}");
    let text = r["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("needs the KGet daemon"), "{text}");
    let list = s.tool(22, "list_downloads", json!({}));
    assert_eq!(list["result"]["structuredContent"]["jobs"], json!([]));
}

/// The index of a ZIP with `count` files of 5 bytes, `f0.txt`, `f1.txt`...
/// A preview reads nothing else.
fn zip_with(count: u16) -> Vec<u8> {
    zip_named(count, |i| format!("f{i}.txt"))
}

fn zip_named(count: u16, name: impl Fn(u16) -> String) -> Vec<u8> {
    let mut out = Vec::new();
    for i in 0..count {
        let name = name(i);
        let mut entry = [0u8; 46];
        entry[..4].copy_from_slice(b"PK\x01\x02");
        entry[20..24].copy_from_slice(&5u32.to_le_bytes()); // compressed
        entry[24..28].copy_from_slice(&5u32.to_le_bytes()); // uncompressed
        entry[28..30].copy_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&entry);
        out.extend_from_slice(name.as_bytes());
    }
    let mut end = [0u8; 22];
    end[..4].copy_from_slice(b"PK\x05\x06");
    end[8..10].copy_from_slice(&count.to_le_bytes());
    end[10..12].copy_from_slice(&count.to_le_bytes());
    end[12..16].copy_from_slice(&(out.len() as u32).to_le_bytes());
    out.extend_from_slice(&end);
    out
}

/// KGE-132: a server that refuses requests without a `Referer`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn auto_referer_and_remote_zip_preview() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/a.zip"))
        .and(header_exists("referer"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(zip_with(3)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(403))
        .with_priority(9)
        .mount(&server)
        .await;
    let url = format!("{}/a.zip", server.uri());
    tokio::task::spawn_blocking(move || {
        let env = Env::new();
        let mut s = Session::start(&env);
        for (id, tool) in [(10, "preview_zip"), (20, "download")] {
            let r = s.tool(id, tool, json!({"url": url}));
            assert_eq!(r["result"]["isError"], false, "{tool}: {r}");
            let r = s.tool(id + 1, tool, json!({"url": url, "auto_referer": false}));
            assert_eq!(r["result"]["isError"], true, "{tool}: {r}");
            assert!(r.to_string().contains("403"), "{tool}: {r}");
        }
        let own = json!({"url": url, "auto_referer": false, "headers": {"Referer": "https://a.example/"}});
        let r = s.tool(30, "preview_zip", own);
        let data = &r["result"]["structuredContent"];
        assert_eq!((&data["files"], &data["size"]), (&json!(3), &json!(15)), "{r}");
        assert_eq!(data["entries"][0]["name"], "f0.txt");
        assert_eq!(data["truncated"], false);
        // Only the `download` wrote a file.
        assert_eq!(std::fs::read_dir(&env.root).unwrap().count(), 1);
    })
    .await
    .unwrap();
}

/// 1000 names of 60 KB, the longest a hostile archive can use.
#[test]
fn zip_preview_answers_stay_small() {
    let env = Env::new();
    let zip = zip_named(1000, |i| format!("{i}{}", "n".repeat(60_000)));
    std::fs::write(env.root.join("long.zip"), zip).unwrap();
    let mut s = Session::start(&env);
    for (id, limit, max) in [(10, 200, 200_000), (11, 2000, 2_000_000)] {
        let r = s.tool(
            id,
            "preview_zip",
            json!({"path": "long.zip", "limit": limit}),
        );
        let size = r.to_string().len();
        assert!(size < max, "limit {limit}: {size} bytes");
        let data = &r["result"]["structuredContent"];
        assert_eq!(data["total_entries"], 1000);
        assert_eq!(data["truncated"], true);
        assert_eq!(data["entries"][0]["name_truncated"], true);
        let text = r["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("too long to show in full"), "{size}");
    }
}

#[test]
fn zip_preview_reads_only_inside_the_root() {
    let env = Env::new();
    std::fs::write(env.root.join("in.zip"), zip_with(5)).unwrap();
    let outside = env.root.parent().unwrap().join("secret.zip");
    std::fs::write(&outside, zip_with(1)).unwrap();
    let mut s = Session::start(&env);

    let r = s.tool(10, "preview_zip", json!({"path": "in.zip", "limit": 2}));
    let data = &r["result"]["structuredContent"];
    assert_eq!(r["result"]["isError"], false, "{r}");
    assert_eq!(data["entries"].as_array().unwrap().len(), 2);
    assert_eq!(
        (&data["files"], &data["total_entries"]),
        (&json!(5), &json!(5))
    );
    assert_eq!(data["truncated"], true);

    let outside = outside.to_str().unwrap();
    let refused = vec![
        json!({"path": outside}),
        json!({"path": "../secret.zip"}),
        json!({"path": "."}),
        // `url` is no way around the restriction.
        json!({"url": outside}),
        json!({"url": "../secret.zip"}),
        json!({"url": format!("file://{outside}")}),
        json!({"url": "http://127.0.0.1:9/a.zip", "path": "in.zip"}),
        json!({}),
    ];
    #[cfg(unix)]
    let refused = {
        std::os::unix::fs::symlink(outside, env.root.join("link.zip")).unwrap();
        [refused, vec![json!({"path": "link.zip"})]].concat()
    };
    for (id, args) in (20..).zip(&refused) {
        let r = s.tool(id, "preview_zip", args.clone());
        assert_eq!(r["result"]["isError"], true, "{args}: {r}");
        assert!(!r.to_string().contains("f0.txt"), "{args}: {r}");
    }
}

/// The spec: a cancelled request gets no answer; the session goes on.
#[test]
fn a_cancelled_zip_preview_stops() {
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/a.zip", silent.local_addr().unwrap());
    let env = Env::new();
    let mut s = Session::start(&env);
    s.send(json!({"jsonrpc":"2.0","id":10,"method":"tools/call",
        "params":{"name":"preview_zip","arguments":{"url":url}}}));
    let (_held, _) = silent.accept().unwrap();
    s.send(json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":10}}));
    assert_eq!(
        s.request(json!({"jsonrpc":"2.0","id":11,"method":"ping"}))["result"],
        json!({})
    );
    // The session ends at once: no worker is left waiting for the server.
    let ended = std::time::Instant::now();
    drop(s.stdin.take());
    assert!(s.child.wait().unwrap().success());
    assert!(
        ended.elapsed() < Duration::from_secs(15),
        "{:?}",
        ended.elapsed()
    );
    assert!(s.lines.try_iter().all(|m| m["id"] != 10));
}
