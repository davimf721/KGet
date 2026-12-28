//! `--glob` end to end: opt-in, single URL and `--batch`, and the limit.

mod common;

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use assert_cmd::Command;
use predicates::prelude::PredicateBooleanExt;
use predicates::str::contains;
use tempfile::TempDir;

/// Path of every request.
type Seen = Arc<Mutex<Vec<String>>>;

/// Answers every request with the three bytes `abc`.
fn serve() -> (String, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen: Seen = Arc::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request = String::new();
            let _ = reader.read_line(&mut request);
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap_or(0) > 0 && line != "\r\n" {
                line.clear();
            }
            let path = request.split(' ').nth(1).unwrap_or_default();
            log.lock().unwrap().push(path.to_string());
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc");
        }
    });
    (base, seen)
}

fn kget(dir: &TempDir) -> Command {
    let mut cmd = Command::from_std(common::command());
    cmd.env("KGET_CONFIG_DIR", dir.path().join("config"))
        .env("KGET_KEYCHAIN", "off")
        .current_dir(dir.path());
    cmd
}

fn requests(seen: &Seen) -> Vec<String> {
    let mut paths = seen.lock().unwrap().clone();
    paths.sort();
    paths
}

#[test]
fn without_glob_brackets_are_part_of_the_url() {
    let (base, seen) = serve();
    let dir = TempDir::new().unwrap();
    kget(&dir)
        .args(["-q", "-O", "one.bin"])
        .arg(format!("{base}/f[1-2]"))
        .assert()
        .success();
    let list = dir.path().join("list.txt");
    std::fs::write(&list, format!("{base}/g[1-2]\n")).unwrap();
    kget(&dir)
        .args(["-q", "-O", "batch", "--batch", "list.txt"])
        .assert()
        .success();
    let paths = requests(&seen);
    assert_eq!(paths.len(), 2, "{paths:?}");
    assert!(paths.iter().all(|p| p.contains("1-2")), "{paths:?}");
}

#[test]
fn glob_downloads_every_url_into_the_output_directory() {
    let (base, seen) = serve();
    let dir = TempDir::new().unwrap();
    kget(&dir)
        .args(["-q", "--glob", "-O", "out.zip"])
        .arg(format!("{base}/[a-b]/f[1-2].bin"))
        .assert()
        .success();
    assert_eq!(
        requests(&seen),
        ["/a/f1.bin", "/a/f2.bin", "/b/f1.bin", "/b/f2.bin"]
    );
    assert_eq!(
        std::fs::read_dir(dir.path().join("out.zip"))
            .unwrap()
            .count(),
        4
    );
}

#[test]
fn glob_applies_escapes_to_a_single_url() {
    let (base, seen) = serve();
    let dir = TempDir::new().unwrap();
    kget(&dir)
        .args(["-q", "--glob", "-O", "one.bin"])
        .arg(format!("{base}/f\\[1-2\\]-[7-7]"))
        .assert()
        .success();
    let paths = requests(&seen);
    assert_eq!(paths.len(), 1, "{paths:?}");
    assert!(
        paths[0].ends_with("-7") && !paths[0].contains("%5C"),
        "{paths:?}"
    );
    assert!(dir.path().join("one.bin").is_file());
}

#[test]
fn a_batch_over_the_limit_downloads_nothing() {
    let (base, seen) = serve();
    let dir = TempDir::new().unwrap();
    for lines in [
        format!("{base}/ok\n{base}/[1-20000]\n"),
        format!("{base}/a[1-6000]\n{base}/b[1-6000]\n"),
    ] {
        std::fs::write(dir.path().join("list.txt"), lines).unwrap();
        kget(&dir)
            .args(["--glob", "-O", "out", "--batch", "list.txt"])
            .assert()
            .failure()
            .stderr(contains("10000"));
    }
    kget(&dir)
        .args(["--glob"])
        .arg(format!("{base}/[1-20000]"))
        .assert()
        .failure()
        .stderr(contains("10000"));
    assert!(requests(&seen).is_empty());
}

/// `--via-daemon` takes one URL (KGE-131); it would ignore the file.
#[test]
fn glob_via_daemon_does_not_take_a_batch() {
    let dir = TempDir::new().unwrap();
    std::fs::write(dir.path().join("list.txt"), "http://127.0.0.1:9/f[1-2]\n").unwrap();
    kget(&dir)
        .args(["--glob", "--via-daemon", "--batch", "list.txt"])
        .assert()
        .failure()
        .stderr(contains("--via-daemon"));
}

/// KGE-122: it was only "File exists (os error 17)".
#[test]
fn an_output_that_is_a_file_is_named_in_the_error() {
    let (base, seen) = serve();
    let dir = TempDir::new().unwrap();
    std::fs::write(dir.path().join("out.zip"), b"mine").unwrap();
    std::fs::write(dir.path().join("list.txt"), format!("{base}/a\n")).unwrap();
    let url = format!("{base}/f[1-2].bin");
    for args in [
        &["--glob", &url][..],
        &["--batch", "list.txt"],
        &["--expand-url", &url],
    ] {
        kget(&dir)
            .args(["-q", "-O", "out.zip"])
            .args(args)
            .assert()
            .failure()
            .stderr(contains("out.zip' is an existing file").and(contains("-O is the folder")));
    }
    let out = kget(&dir)
        .args(["--expand-url", "--jsonl", "-O", "out.zip", &url])
        .assert()
        .failure();
    let event: serde_json::Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(event["event"], "error");
    assert_eq!(event["code"], "output_is_a_file");
    assert!(requests(&seen).is_empty());
    assert_eq!(std::fs::read(dir.path().join("out.zip")).unwrap(), b"mine");
}

/// KGE-126: what the macOS app reads before it starts anything.
#[test]
fn expand_url_lists_urls_and_destinations_without_downloading() {
    let (base, seen) = serve();
    let dir = TempDir::new().unwrap();
    let out = kget(&dir)
        .args(["--expand-url", "--jsonl", "-O", "out"])
        .arg(format!("{base}/{{us,eu}}/f.zip"))
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let event: serde_json::Value = serde_json::from_slice(&out).expect("one JSON line");
    assert_eq!(event["v"], 1);
    assert_eq!(event["event"], "url_list");
    assert_eq!(event["count"], 2);
    assert_eq!(
        event["urls"],
        serde_json::json!([format!("{base}/us/f.zip"), format!("{base}/eu/f.zip")])
    );
    let outputs: Vec<std::path::PathBuf> = event["outputs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o.as_str().unwrap().into())
        .collect();
    let names: Vec<_> = outputs.iter().map(|p| p.file_name().unwrap()).collect();
    assert_eq!(names, ["f.zip", "f (1).zip"]);
    assert!(outputs.iter().all(|p| p.is_absolute()), "{outputs:?}");
    assert!(outputs[0].parent().unwrap().ends_with("out"), "{outputs:?}");

    kget(&dir)
        .arg("--expand-url")
        .arg(format!("{base}/f[1-2]"))
        .assert()
        .success()
        .stdout(format!("{base}/f1\n{base}/f2\n"));
    assert!(requests(&seen).is_empty());
    assert!(!dir.path().join("out").exists());
}

#[test]
fn expand_url_reports_a_bad_pattern_as_an_event() {
    let dir = TempDir::new().unwrap();
    for (pattern, code) in [
        ("[1-5:0]", "invalid_url_pattern"),
        ("[1-10001]", "too_many_urls"),
    ] {
        let out = kget(&dir)
            .args(["--expand-url", "--jsonl"])
            .arg(format!("https://h/{pattern}"))
            .assert()
            .failure()
            .get_output()
            .stdout
            .clone();
        let event: serde_json::Value = serde_json::from_slice(&out).expect("one JSON line");
        assert_eq!(event["event"], "error");
        assert_eq!(event["code"], code);
        assert_eq!(event["retryable"], false);
    }
}

/// One URL: the destination listed is the file `--glob` writes, with `-O` as
/// a file, as a folder and absent, also when the file already exists.
#[test]
fn expand_url_with_one_url_lists_what_glob_writes() {
    let (base, _) = serve();
    let dir = TempDir::new().unwrap();
    std::fs::create_dir(dir.path().join("folder")).unwrap();
    std::fs::write(dir.path().join("f1"), b"old").unwrap();
    for (args, expected) in [
        (&["-O", "out"][..], "out"),
        (&["-O", "folder"], "folder/f1"),
        (&["-O", "new/"], "new/f1"),
        (&[], "f1"),
    ] {
        let url = format!("{base}/f[1-1]");
        let out = kget(&dir)
            .args(["--expand-url", "--jsonl"])
            .args(args)
            .arg(&url)
            .assert()
            .success();
        let event: serde_json::Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
        let listed = std::path::PathBuf::from(event["outputs"][0].as_str().unwrap());
        assert!(
            listed.is_absolute() && listed.ends_with(expected),
            "{listed:?}"
        );
        let before = std::fs::read(&listed).ok();
        kget(&dir)
            .arg("--glob")
            .args(args)
            .arg(&url)
            .assert()
            .success();
        assert_ne!(std::fs::read(&listed).ok(), before, "{listed:?}");
    }
}
