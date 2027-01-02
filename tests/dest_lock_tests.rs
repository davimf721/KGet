//! Two KGet on the same destination: the second one is refused before it
//! touches anything, and the first one ends with the right file. It used to
//! go on: with `-c`, both appended to the same `.part`, and the first one
//! ended well with a file that was too long.

mod common;

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use kget::{DownloadOptions, Optimizer, ProxyConfig};
use tempfile::TempDir;

const LOCK: &str = ".a.bin.kget-lock";

fn pattern(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i * 7 % 251) as u8).collect()
}

/// A range server that sends the first half of what is asked and then only
/// a byte now and then, until `go` is set: the download it serves is still
/// running for as long as the test needs, and for two minutes at most. It
/// counts the requests for `a.bin?second`.
struct Slow {
    url: String,
    go: Arc<AtomicBool>,
    requests: Arc<AtomicUsize>,
}

fn slow(body: Vec<u8>) -> Slow {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/a.bin", listener.local_addr().unwrap());
    let go = Arc::new(AtomicBool::new(false));
    let requests = Arc::new(AtomicUsize::new(0));
    let body = Arc::new(body);
    {
        let (go, requests) = (go.clone(), requests.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (go, requests, body) = (go.clone(), requests.clone(), body.clone());
                std::thread::spawn(move || {
                    let _ = answer(stream, &body, &go, &requests);
                });
            }
        });
    }
    Slow { url, go, requests }
}

fn answer(
    mut stream: std::net::TcpStream,
    body: &[u8],
    go: &AtomicBool,
    requests: &AtomicUsize,
) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut first = String::new();
    reader.read_line(&mut first)?;
    let mut range = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line.trim().is_empty() {
            break;
        }
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
            let (a, b) = value.trim().split_once('-').unwrap_or((value.trim(), ""));
            range = Some((a.parse::<usize>().unwrap_or(0), b.parse::<usize>().ok()));
        }
    }
    if first.contains("?second") {
        requests.fetch_add(1, Ordering::SeqCst);
    }
    let (start, end) = match range {
        Some((a, b)) => (
            a.min(body.len()),
            b.map_or(body.len(), |b| (b + 1).min(body.len())),
        ),
        None => (0, body.len()),
    };
    let mut head = String::from(if range.is_some() {
        "HTTP/1.1 206 Partial Content\r\n"
    } else {
        "HTTP/1.1 200 OK\r\n"
    });
    if range.is_some() {
        let last = end.saturating_sub(1);
        head.push_str(&format!(
            "Content-Range: bytes {start}-{last}/{}\r\n",
            body.len()
        ));
    }
    head.push_str(&format!(
        "Content-Length: {}\r\nAccept-Ranges: bytes\r\nETag: \"x\"\r\nConnection: close\r\n\r\n",
        end - start
    ));
    stream.write_all(head.as_bytes())?;
    if first.starts_with("HEAD") {
        return Ok(());
    }
    let mut sent = start;
    if end - start >= 1000 {
        sent = start + (end - start) / 2;
        stream.write_all(&body[start..sent])?;
        stream.flush()?;
        let begun = Instant::now();
        while !go.load(Ordering::SeqCst)
            && sent + 1 < end
            && begun.elapsed() < Duration::from_secs(120)
        {
            stream.write_all(&body[sent..sent + 1])?;
            stream.flush()?;
            sent += 1;
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    stream.write_all(&body[sent..end])?;
    stream.flush()
}

fn names(dir: &Path) -> Vec<String> {
    let mut all: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    all.sort();
    all
}

/// Wait until `what` is true, for a minute at most.
fn until(what: impl Fn() -> bool, about: &str) {
    let begun = Instant::now();
    while !what() {
        assert!(begun.elapsed() < Duration::from_secs(60), "never: {about}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn kget(url: &str, out: &Path, more: &[&str]) -> std::process::Command {
    let mut cmd = common::command();
    cmd.arg(url)
        .arg("--jsonl")
        .arg("-O")
        .arg(out)
        .args(more)
        .stdin(Stdio::null());
    cmd
}

/// The second `kget`, with and without `-c`, in both modes: it ends at once
/// with `destination_in_use`, asks the server nothing and leaves the folder
/// as it was; the first one ends with the whole file, and nothing else is
/// left next to it.
#[test]
fn a_second_kget_on_the_same_file_is_refused_at_once() {
    let body = pattern(400_000);
    let cases: [(&[&str], &[&str]); 4] = [
        (&[], &[]),
        (&[], &["-c"]),
        (&["-a"], &[]),
        (&["-a"], &["-c"]),
    ];
    for (mode, second) in cases {
        let case = format!("{mode:?} then {second:?}");
        let srv = slow(body.clone());
        let dir = TempDir::new().unwrap();
        let out = dir.path().join("a.bin");
        let mut first = kget(&srv.url, &out, mode)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        until(|| dir.path().join(LOCK).exists(), "the first one's lock");
        until(
            || dir.path().join("a.bin.part").exists(),
            "the first one's .part",
        );

        let begun = Instant::now();
        // The first one asks more than once in turbo mode: the second one's
        // requests are told apart by their link.
        let again = format!("{}?second", srv.url);
        let refused = kget(&again, &out, mode).args(second).output().unwrap();
        let stdout = String::from_utf8_lossy(&refused.stdout);
        assert!(!refused.status.success(), "{case}: {stdout}");
        assert!(
            stdout.contains("destination_in_use"),
            "{case}: {stdout}{}",
            String::from_utf8_lossy(&refused.stderr)
        );
        // It read who has the lock, which the lock itself must not keep it
        // from reading.
        let who = format!("(process {})", first.id());
        assert!(stdout.contains(&who), "{case}: no {who} in {stdout}");
        assert!(!stdout.contains("\"completed\""), "{case}: {stdout}");
        assert!(begun.elapsed() < Duration::from_secs(30), "{case}");
        assert_eq!(srv.requests.load(Ordering::SeqCst), 0, "{case}");
        assert!(
            first.try_wait().unwrap().is_none(),
            "{case}: the first ended"
        );
        assert!(dir.path().join(LOCK).exists(), "{case}");

        srv.go.store(true, Ordering::SeqCst);
        assert!(first.wait().unwrap().success(), "{case}");
        assert!(std::fs::read(&out).unwrap() == body, "{case}: another file");
        assert_eq!(names(dir.path()), ["a.bin"], "{case}");
    }
}

/// A `kget` that was killed leaves its lock file behind, and it locks
/// nothing: the next one continues the download and takes the file away.
#[test]
fn a_kget_that_was_killed_does_not_keep_the_destination() {
    // Large enough for its first half to reach the disk: the download
    // writes what it got a quarter of a megabyte at a time.
    let body = pattern(1_200_000);
    let srv = slow(body.clone());
    let dir = TempDir::new().unwrap();
    let out = dir.path().join("a.bin");
    let mut first = kget(&srv.url, &out, &[])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let part = dir.path().join("a.bin.part");
    until(
        || std::fs::metadata(&part).is_ok_and(|m| m.len() > 0),
        "bytes in the .part",
    );
    first.kill().unwrap();
    first.wait().unwrap();
    assert!(dir.path().join(LOCK).exists(), "{:?}", names(dir.path()));

    srv.go.store(true, Ordering::SeqCst);
    let again = kget(&srv.url, &out, &["-c"]).output().unwrap();
    assert!(
        again.status.success(),
        "{}{}",
        String::from_utf8_lossy(&again.stdout),
        String::from_utf8_lossy(&again.stderr)
    );
    assert!(std::fs::read(&out).unwrap() == body, "another file");
    assert_eq!(names(dir.path()), ["a.bin"]);
}

/// Two downloads of one process (two jobs of the daemon, two calls of the
/// library) are two writers too. The error has its code, is not one to try
/// again, and reaches the library whole.
#[test]
fn two_downloads_of_one_process_are_two_writers() {
    common::isolate();
    let body = pattern(400_000);
    let srv = slow(body.clone());
    let dir = TempDir::new().unwrap();
    let out = dir.path().join("a.bin");
    let options = || DownloadOptions {
        quiet_mode: true,
        output_path: Some(out.to_string_lossy().into_owned()),
        ..Default::default()
    };
    let download = |options| {
        kget::download_to_path(
            &srv.url,
            ProxyConfig::default(),
            Optimizer::new(),
            options,
            None,
        )
    };
    std::thread::scope(|s| {
        let first = s.spawn(|| download(options()).map_err(|e| e.to_string()));
        until(|| dir.path().join(LOCK).exists(), "the first one's lock");
        until(
            || dir.path().join("a.bin.part").exists(),
            "the first one's .part",
        );

        for resume in [false, true] {
            let e = download(DownloadOptions {
                resume,
                ..options()
            })
            .unwrap_err();
            assert_eq!(
                kget::runner::error_code(e.as_ref(), false),
                ("destination_in_use".to_string(), false)
            );
            let text = e.to_string();
            assert!(text.contains("Nothing was changed"), "{text}");
            #[cfg(unix)]
            assert!(text.contains("of this KGet"), "{text}");
            let e = kget::KgetError::from(e);
            assert!(!e.is_retryable(&[403, 503]), "{e:?}");
            assert!(e.to_string().contains("Nothing was changed"), "{e}");
        }

        srv.go.store(true, Ordering::SeqCst);
        first.join().unwrap().unwrap();
    });
    assert!(std::fs::read(&out).unwrap() == body, "another file");
    assert_eq!(names(dir.path()), ["a.bin"]);
}
