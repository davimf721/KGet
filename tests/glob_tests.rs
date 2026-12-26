//! `--glob` end to end: opt-in, single URL and `--batch`, and the limit.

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
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("kget"));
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
    for args in [&["--glob", &url][..], &["--batch", "list.txt"][..]] {
        kget(&dir)
            .args(["-q", "-O", "out.zip"])
            .args(args)
            .assert()
            .failure()
            .stderr(contains("out.zip' is an existing file").and(contains("-O is the folder")));
    }
    assert!(requests(&seen).is_empty());
    assert_eq!(std::fs::read(dir.path().join("out.zip")).unwrap(), b"mine");
}
