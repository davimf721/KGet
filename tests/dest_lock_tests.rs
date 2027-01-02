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
/// counts the requests for `a.bin?second`. In the query of a link: `name=x`
/// is the name the server gives to the file, `fast` a body sent at once, and
/// `hold` an answer that does not begin until `head` is set.
struct Slow {
    url: String,
    /// The address, for links to other names.
    base: String,
    go: Arc<AtomicBool>,
    head: Arc<AtomicBool>,
    requests: Arc<AtomicUsize>,
    /// Every request.
    seen: Arc<AtomicUsize>,
}

fn slow(body: Vec<u8>) -> Slow {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let srv = Slow {
        url: format!("{base}/a.bin"),
        base,
        go: Arc::new(AtomicBool::new(false)),
        head: Arc::new(AtomicBool::new(false)),
        requests: Arc::new(AtomicUsize::new(0)),
        seen: Arc::new(AtomicUsize::new(0)),
    };
    let body = Arc::new(body);
    {
        let gates = (
            srv.go.clone(),
            srv.head.clone(),
            srv.requests.clone(),
            srv.seen.clone(),
        );
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let ((go, head, requests, seen), body) = (gates.clone(), body.clone());
                std::thread::spawn(move || {
                    let _ = answer(stream, &body, &go, &head, &requests, &seen);
                });
            }
        });
    }
    srv
}

fn answer(
    mut stream: std::net::TcpStream,
    body: &[u8],
    go: &AtomicBool,
    head_gate: &AtomicBool,
    requests: &AtomicUsize,
    seen: &AtomicUsize,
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
    seen.fetch_add(1, Ordering::SeqCst);
    let link = first.split(' ').nth(1).unwrap_or_default();
    let query = link.split_once('?').map_or("", |(_, q)| q);
    let has = |word: &str| query.split('&').any(|q| q == word);
    let waiting = Instant::now();
    while has("hold")
        && !head_gate.load(Ordering::SeqCst)
        && waiting.elapsed() < Duration::from_secs(120)
    {
        std::thread::sleep(Duration::from_millis(20));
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
    if let Some(name) = query.split('&').find_map(|q| q.strip_prefix("name=")) {
        head.push_str(&format!(
            "Content-Disposition: attachment; filename=\"{name}\"\r\n"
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
    if end - start >= 1000 && !has("fast") {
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

/// `kget <link>` in `dir`, with no name asked for: the name comes from the
/// link and then from the server.
fn kget_in(dir: &Path, link: &str) -> std::process::Command {
    let mut cmd = common::command();
    cmd.arg(link)
        .arg("--jsonl")
        .current_dir(dir)
        .stdin(Stdio::null());
    cmd
}

fn said(out: &std::process::Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// The server gives the name of the link written in another way (`File.zip`,
/// then `file.zip`). Where that is the same file it is the same lock, and
/// one `kget` alone is not refused by the lock it has itself.
#[test]
fn a_kget_alone_is_not_refused_by_its_own_lock() {
    let body = pattern(50_000);
    let srv = slow(body.clone());
    let dir = TempDir::new().unwrap();
    let link = format!("{}/File.zip?name=file.zip&fast", srv.base);
    let out = kget_in(dir.path(), &link).output().unwrap();
    assert!(out.status.success(), "{}", said(&out));
    let left = names(dir.path());
    assert_eq!(left.len(), 1, "{left:?}");
    assert!(left[0].eq_ignore_ascii_case("file.zip"), "{left:?}");
    assert!(std::fs::read(dir.path().join(&left[0])).unwrap() == body);
}

/// Two links that start with the same name (`download`) and get another
/// one from the server are two files. The second one is not refused while
/// the first one downloads, nor while it still waits for its server; and
/// the second one of the same file still is.
#[test]
fn two_links_with_the_same_first_name_are_two_downloads() {
    let body = pattern(400_000);
    for hold in [false, true] {
        let srv = slow(body.clone());
        let dir = TempDir::new().unwrap();
        let mark = if hold { "&hold" } else { "" };
        let mut first = kget_in(
            dir.path(),
            &format!("{}/download?name=a.zip{mark}", srv.base),
        )
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
        if hold {
            until(|| srv.seen.load(Ordering::SeqCst) > 0, "the first request");
            assert!(!dir.path().join("a.zip.part").exists(), "hold: {hold}");
        } else {
            until(|| dir.path().join("a.zip.part").exists(), "a.zip.part");
        }

        let other = format!("{}/download?name=b.zip&fast", srv.base);
        let second = kget_in(dir.path(), &other).output().unwrap();
        assert!(second.status.success(), "hold: {hold}: {}", said(&second));
        assert!(std::fs::read(dir.path().join("b.zip")).unwrap() == body);
        assert!(first.try_wait().unwrap().is_none(), "hold: {hold}");

        srv.head.store(true, Ordering::SeqCst);
        until(|| dir.path().join("a.zip.part").exists(), "a.zip.part");
        // The same file again, through another link: that one is refused.
        let same = format!("{}/download?name=a.zip&fast&again", srv.base);
        let refused = kget_in(dir.path(), &same).output().unwrap();
        assert!(!refused.status.success(), "hold: {hold}");
        assert!(
            said(&refused).contains("destination_in_use"),
            "{}",
            said(&refused)
        );

        srv.go.store(true, Ordering::SeqCst);
        assert!(first.wait().unwrap().success(), "hold: {hold}");
        assert!(std::fs::read(dir.path().join("a.zip")).unwrap() == body);
        assert_eq!(names(dir.path()), ["a.zip", "b.zip"], "hold: {hold}");
    }
}

/// The name a link starts with may be the one another link ends with
/// (`/download` that becomes `b.zip`, and `/download` that stays): while the
/// first one waits for its server it has no lock, and the second one is not
/// refused for a file that nobody else writes.
#[test]
fn a_name_that_may_change_is_not_locked() {
    let body = pattern(50_000);
    let srv = slow(body.clone());
    let dir = TempDir::new().unwrap();
    let mut first = kget_in(
        dir.path(),
        &format!("{}/download?name=b.zip&hold", srv.base),
    )
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .spawn()
    .unwrap();
    until(|| srv.seen.load(Ordering::SeqCst) > 0, "the first request");
    assert_eq!(names(dir.path()), Vec::<String>::new());

    let second = kget_in(dir.path(), &format!("{}/download?fast", srv.base))
        .output()
        .unwrap();
    assert!(second.status.success(), "{}", said(&second));
    assert!(std::fs::read(dir.path().join("download")).unwrap() == body);
    assert!(first.try_wait().unwrap().is_none());

    srv.head.store(true, Ordering::SeqCst);
    srv.go.store(true, Ordering::SeqCst);
    assert!(first.wait().unwrap().success());
    assert!(std::fs::read(dir.path().join("b.zip")).unwrap() == body);
    assert_eq!(names(dir.path()), ["b.zip", "download"]);
}
