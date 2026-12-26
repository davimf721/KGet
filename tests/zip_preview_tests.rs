//! `--preview-zip`: large and ZIP64 archives, broken ones, and servers with
//! and without `Range` support.

mod common;

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use assert_cmd::Command;
use kget::{
    KgetError, ProxyConfig, ZipEntryInfo, ZipPreviewOptions, inspect_zip_target, preview_zip,
};
use predicates::prelude::*;
use tempfile::TempDir;

/// A ZIP with `(name, size)` entries; only the central directory matters
/// here, so file data is a filler of `data` bytes.
struct Zip<'a> {
    entries: &'a [(&'a str, u64)],
    data: usize,
    comment: &'a [u8],
    zip64: bool,
}

impl Default for Zip<'_> {
    fn default() -> Self {
        Zip {
            entries: &[],
            data: 0,
            comment: b"",
            zip64: false,
        }
    }
}

fn put(out: &mut Vec<u8>, value: u64, bytes: usize) {
    out.extend_from_slice(&value.to_le_bytes()[..bytes]);
}

impl Zip<'_> {
    fn build(&self) -> Vec<u8> {
        let mut out = vec![0x55; self.data];
        let start = out.len() as u64;
        for &(name, size) in self.entries {
            let wide = self.zip64;
            let narrow = if wide { 0xFFFF_FFFF } else { size };
            put(&mut out, 0x0201_4b50, 4);
            put(&mut out, 0, 8); // versions, flags, method
            put(&mut out, 0, 4); // time, date
            put(&mut out, 0xDEAD_BEEF, 4);
            put(&mut out, narrow, 4);
            put(&mut out, narrow, 4);
            put(&mut out, name.len() as u64, 2);
            put(&mut out, if wide { 4 + 16 } else { 0 }, 2);
            put(&mut out, 0, 8); // comment, disk, attributes
            put(&mut out, 0, 6); // attributes, offset
            out.extend_from_slice(name.as_bytes());
            if wide {
                put(&mut out, 1, 2);
                put(&mut out, 16, 2);
                put(&mut out, size, 8);
                put(&mut out, size, 8);
            }
        }
        let size = out.len() as u64 - start;
        let count = self.entries.len() as u64;
        if self.zip64 {
            let record = out.len() as u64;
            put(&mut out, 0x0606_4b50, 4);
            put(&mut out, 44, 8);
            put(&mut out, 45, 2);
            put(&mut out, 45, 2);
            put(&mut out, 0, 8); // disks
            put(&mut out, count, 8);
            put(&mut out, count, 8);
            put(&mut out, size, 8);
            put(&mut out, start, 8);
            put(&mut out, 0x0706_4b50, 4);
            put(&mut out, 0, 4);
            put(&mut out, record, 8);
            put(&mut out, 1, 4);
        }
        put(&mut out, 0x0605_4b50, 4);
        put(&mut out, 0, 4);
        if self.zip64 {
            put(&mut out, 0xFFFF, 2);
            put(&mut out, 0xFFFF, 2);
            put(&mut out, 0xFFFF_FFFF, 4);
            put(&mut out, 0xFFFF_FFFF, 4);
        } else {
            put(&mut out, count, 2);
            put(&mut out, count, 2);
            put(&mut out, size, 4);
            put(&mut out, start, 4);
        }
        put(&mut out, self.comment.len() as u64, 2);
        out.extend_from_slice(self.comment);
        out
    }
}

fn simple_zip() -> Vec<u8> {
    Zip {
        entries: &[("a.txt", 3), ("dir/", 0)],
        data: 100_000,
        ..Default::default()
    }
    .build()
}

/// More than 64 KiB of central directory.
fn big_zip() -> Vec<u8> {
    let names: Vec<String> = (0..2000)
        .map(|i| format!("folder/file-{i:05}.bin"))
        .collect();
    let entries: Vec<(&str, u64)> = names.iter().map(|n| (n.as_str(), 1)).collect();
    Zip {
        entries: &entries,
        data: 200_000,
        ..Default::default()
    }
    .build()
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Ranges,
    IgnoresRange,
    NotFound,
    /// The second request sees another version of the file
    Changes,
    WrongRange,
    /// WEBrick: 416 to a suffix longer than the file, 304 to `If-Range`
    Webrick,
    /// Like `Webrick`, but the answer after the 304 has no validator
    WebrickNoValidator,
    /// Like `Webrick`, with `Last-Modified` instead of `ETag`; whether the
    /// answer after the 304 still has the same date
    WebrickDated(bool),
}

/// `(Range, If-Range)` of every request.
type Seen = Arc<Mutex<Vec<(String, String)>>>;

fn serve(body: Vec<u8>, mode: Mode) -> (String, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/a.zip", listener.local_addr().unwrap());
    let seen: Seen = Arc::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let (mut range, mut if_range) = (String::new(), String::new());
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                let lower = line.to_ascii_lowercase();
                if let Some(v) = lower.strip_prefix("range:") {
                    range = v.trim().to_string();
                } else if let Some(v) = lower.strip_prefix("if-range:") {
                    if_range = v.trim().to_string();
                }
            }
            let n = {
                let mut log = log.lock().unwrap();
                log.push((range.clone(), if_range.clone()));
                log.len()
            };
            let len = body.len();
            let span = range.strip_prefix("bytes=").and_then(|r| {
                let (a, b) = r.split_once('-')?;
                if a.is_empty() {
                    Some((len.saturating_sub(b.parse().ok()?), len - 1))
                } else {
                    Some((a.parse().ok()?, b.parse().ok()?))
                }
            });
            let etag = if mode == Mode::Changes && n > 1 {
                "\"two\""
            } else {
                "\"one\""
            };
            let (status, extra, part) = match (mode, span) {
                (Mode::NotFound, _) => ("404 Not Found", String::new(), &body[..0]),
                (Mode::Webrick | Mode::WebrickNoValidator | Mode::WebrickDated(_), _)
                    if !if_range.is_empty() =>
                {
                    ("304 Not Modified", String::new(), &body[..0])
                }
                (Mode::Webrick, _)
                    if range
                        .strip_prefix("bytes=-")
                        .is_some_and(|n| n.parse::<usize>().unwrap() > len) =>
                {
                    ("416 Range Not Satisfiable", String::new(), &body[..0])
                }
                (Mode::IgnoresRange, _) | (_, None) => ("200 OK", String::new(), &body[..]),
                (_, Some((a, b))) => {
                    let shown = if mode == Mode::WrongRange { a + 1 } else { a };
                    (
                        "206 Partial Content",
                        {
                            let validator = match mode {
                                Mode::WebrickNoValidator if n > 1 => String::new(),
                                Mode::WebrickDated(same) => {
                                    let day = if same || n == 1 { 1 } else { 2 };
                                    format!("Last-Modified: day {day}\r\n")
                                }
                                _ => format!("ETag: {etag}\r\n"),
                            };
                            format!("Content-Range: bytes {shown}-{b}/{len}\r\n{validator}")
                        },
                        &body[a..=b],
                    )
                }
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n",
                part.len()
            );
            let _ = stream.write_all(part);
        }
    });
    (url, seen)
}

/// Redirects every request to `target`, which is another origin (its port).
fn redirect_to(target: String) -> (String, Arc<Mutex<usize>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/a.zip", listener.local_addr().unwrap());
    let hits: Arc<Mutex<usize>> = Arc::default();
    let count = hits.clone();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap_or(0) > 0 && line != "\r\n" {
                line.clear();
            }
            *count.lock().unwrap() += 1;
            let _ = write!(
                stream,
                "HTTP/1.1 302 Found\r\nLocation: {target}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
        }
    });
    (url, hits)
}

fn inspect(url: &str) -> Result<Vec<ZipEntryInfo>, String> {
    let client =
        kget::http::build_download_client(&ProxyConfig::default(), &Default::default()).unwrap();
    inspect_zip_target(url, &client, &[]).map_err(|e| e.to_string())
}

fn inspect_file(bytes: &[u8]) -> Result<Vec<ZipEntryInfo>, String> {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("a.zip");
    std::fs::write(&path, bytes).unwrap();
    inspect(path.to_str().unwrap())
}

#[test]
fn a_directory_over_64_kib_is_fetched_with_a_second_request() {
    let zip = big_zip();
    let (url, seen) = serve(zip.clone(), Mode::Ranges);
    let entries = inspect(&url).unwrap();
    assert_eq!(entries.len(), 2000);
    assert_eq!(entries[1999].name, "folder/file-01999.bin");
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 2, "{seen:?}");
    assert_eq!(seen[0].0, "bytes=-65577");
    assert!(seen[1].0.starts_with("bytes=200000-"), "{seen:?}");
    assert_eq!(seen[1].1, "\"one\"");
    assert_eq!(inspect_file(&zip).unwrap(), entries);
}

#[test]
fn zip64_sizes_and_offsets() {
    let huge = 5 * 1024 * 1024 * 1024;
    let zip = Zip {
        entries: &[("huge.iso", huge), ("b", 7)],
        data: 100_000,
        zip64: true,
        ..Default::default()
    }
    .build();
    let (url, _) = serve(zip.clone(), Mode::Ranges);
    for entries in [inspect(&url).unwrap(), inspect_file(&zip).unwrap()] {
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].uncompressed_size, huge);
        assert_eq!(entries[0].compressed_size, huge);
        assert_eq!(entries[1].uncompressed_size, 7);
    }
}

#[test]
fn data_before_the_archive_is_tolerated() {
    for zip64 in [false, true] {
        let zip = Zip {
            entries: &[("a", 1)],
            zip64,
            ..Default::default()
        }
        .build();
        let sfx = [vec![0x4d; 100_000], zip].concat();
        assert_eq!(inspect_file(&sfx).unwrap()[0].name, "a", "zip64: {zip64}");
    }
}

#[test]
fn comment_and_empty_archive() {
    let zip = Zip {
        entries: &[("a", 1)],
        comment: &[b'c'; 60_000],
        ..Default::default()
    }
    .build();
    assert_eq!(inspect_file(&zip).unwrap().len(), 1);
    assert!(inspect_file(&Zip::default().build()).unwrap().is_empty());
}

#[test]
fn broken_directories_are_errors_not_partial_lists() {
    let zip = Zip {
        entries: &[("first", 1), ("second", 1)],
        ..Default::default()
    }
    .build();
    let eocd = zip.len() - 22;
    let patched = |at: usize, value: &[u8]| {
        let mut z = zip.clone();
        z[at..at + value.len()].copy_from_slice(value);
        z
    };
    // More entries declared than the directory holds, and fewer.
    for count in [3u16, 1, 0xFFFE] {
        let count = count.to_le_bytes();
        let bad = patched(eocd + 8, &[count, count].concat());
        let err = inspect_file(&bad).unwrap_err();
        assert!(err.contains("entries"), "{err}");
    }
    // Truncated: bytes cut out of the middle of the directory.
    let cut = [&zip[..40], &zip[eocd..]].concat();
    assert!(inspect_file(&cut).is_err());
    // Size and offset that cannot be right.
    for at in [eocd + 12, eocd + 16] {
        assert!(inspect_file(&patched(at, &u32::MAX.to_le_bytes())).is_err());
    }
    // A directory too large to fetch.
    let err = inspect_file(&patched(eocd + 12, &(65u32 << 20).to_le_bytes())).unwrap_err();
    assert!(err.contains("too large"), "{err}");
    assert!(inspect_file(b"not a zip").is_err());
}

#[test]
fn servers_without_range_support() {
    let (url, _) = serve(simple_zip(), Mode::IgnoresRange);
    assert_eq!(inspect(&url).unwrap().len(), 2);

    let large = Zip {
        entries: &[("a", 1)],
        data: 9 * 1024 * 1024,
        ..Default::default()
    }
    .build();
    let (url, _) = serve(large, Mode::IgnoresRange);
    let err = inspect(&url).unwrap_err();
    assert!(err.contains("does not support Range"), "{err}");
}

#[test]
fn bad_answers_are_errors() {
    for (mode, expected) in [
        (Mode::NotFound, "404"),
        (Mode::Changes, "changed"),
        (Mode::WrongRange, "different range"),
    ] {
        let (url, _) = serve(big_zip(), mode);
        let err = inspect(&url).unwrap_err();
        assert!(err.contains(expected), "{err}");
    }
}

#[test]
fn cli_escapes_names_and_prints_json() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("a.zip");
    let zip = Zip {
        entries: &[("evil\x1b[2J\u{202e}.txt", 3)],
        ..Default::default()
    }
    .build();
    std::fs::write(&path, zip).unwrap();
    let kget = || {
        let mut cmd = Command::new(common::kget());
        cmd.env("KGET_CONFIG_DIR", dir.path().join("config"))
            .env("KGET_KEYCHAIN", "off")
            .arg("--preview-zip");
        cmd
    };
    kget()
        .arg(&path)
        .assert()
        .success()
        .stdout(predicate::str::contains(r"evil\u{1b}[2J\u{202e}.txt"))
        .stdout(predicate::str::contains('\x1b').not());
    let out = kget().arg("--jsonl").arg(&path).output().unwrap();
    let line: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(line["event"], "zip_preview");
    assert_eq!(line["v"], 1);
    assert_eq!(line["files"], 1);
    assert_eq!(line["entries"][0]["uncompressed_size"], 3);
    let out = kget().args(["--jsonl", "missing.zip"]).output().unwrap();
    assert!(!out.status.success());
    let line: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(line["code"], "zip_preview_failed");
}

#[test]
fn cli_honours_the_timeout() {
    // Accepts the connection and never answers.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/a.zip", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let _held: Vec<_> = listener.incoming().flatten().collect();
    });
    let dir = TempDir::new().unwrap();
    let kget = common::kget(); // before the clock starts
    let started = std::time::Instant::now();
    Command::new(kget)
        .env("KGET_CONFIG_DIR", dir.path())
        .env("KGET_KEYCHAIN", "off")
        .args(["--preview-zip", "--timeout", "2", &url])
        .assert()
        .failure();
    assert!(started.elapsed().as_secs() < 30);
}

/// KGE-122: servers that refuse the tail of a small file, or answer 304 to
/// the second request.
#[test]
fn webrick_answers_are_worked_around() {
    let small = Zip {
        entries: &[("a.txt", 3)],
        ..Default::default()
    }
    .build();
    let (url, seen) = serve(small, Mode::Webrick);
    assert_eq!(inspect(&url).unwrap()[0].name, "a.txt");
    let ranges: Vec<String> = seen.lock().unwrap().iter().map(|r| r.0.clone()).collect();
    assert_eq!(ranges, ["bytes=-65577", ""]);

    let (url, seen) = serve(big_zip(), Mode::Webrick);
    assert_eq!(inspect(&url).unwrap().len(), 2000);
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 3);
    assert_eq!(seen[1].0, seen[2].0, "the same range, without If-Range");
    assert_eq!((seen[1].1.as_str(), seen[2].1.as_str()), ("\"one\"", ""));

    // Nothing shows that the file is still the same one.
    let (url, _) = serve(big_zip(), Mode::WebrickNoValidator);
    let error = inspect(&url).unwrap_err();
    assert!(error.contains("changed on the server"), "{error}");
}

/// Every request, the repeated ones too, has to follow a redirect to another
/// host: the client itself stops there (KGE-121).
#[test]
fn webrick_behind_a_redirect_to_another_host() {
    let small = Zip {
        entries: &[("a.txt", 3)],
        ..Default::default()
    }
    .build();
    let (target, seen) = serve(small, Mode::Webrick);
    let (url, hits) = redirect_to(target);
    assert_eq!(inspect(&url).unwrap()[0].name, "a.txt");
    assert_eq!((seen.lock().unwrap().len(), *hits.lock().unwrap()), (2, 2));

    let (target, seen) = serve(big_zip(), Mode::Webrick);
    let (url, hits) = redirect_to(target);
    assert_eq!(inspect(&url).unwrap().len(), 2000);
    assert_eq!((seen.lock().unwrap().len(), *hits.lock().unwrap()), (3, 3));
}

#[test]
fn after_a_304_the_date_must_be_the_same() {
    let (url, seen) = serve(big_zip(), Mode::WebrickDated(true));
    assert_eq!(inspect(&url).unwrap().len(), 2000);
    assert_eq!(seen.lock().unwrap()[1].1, "day 1");
    let (url, _) = serve(big_zip(), Mode::WebrickDated(false));
    let error = inspect(&url).unwrap_err();
    assert!(error.contains("changed on the server"), "{error}");
}

/// Serves a small ZIP only to requests with a `Referer`; 403 to the others.
/// Records the `Referer` of every request.
fn serve_with_referer() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut referer = String::new();
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap_or(0) > 0 && line != "\r\n" {
                if line.to_ascii_lowercase().starts_with("referer:") {
                    referer = line["referer:".len()..].trim().to_string();
                }
                line.clear();
            }
            let (status, body) = if referer.is_empty() {
                ("403 Forbidden", Vec::new())
            } else {
                ("200 OK", simple_zip())
            };
            log.lock().unwrap().push(referer);
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(&body);
        }
    });
    (base, seen)
}

/// KGE-130: the download worked on such a server and the preview did not.
#[test]
fn the_preview_sends_the_automatic_referer() {
    let (base, seen) = serve_with_referer();
    let url = format!("{base}/a.zip?token=secret");
    let options = ZipPreviewOptions::default();
    assert_eq!(preview_zip(&url, &options).unwrap().len(), 2);

    let own = ZipPreviewOptions {
        headers: vec![("referer".into(), "https://mine.example/page".into())],
        ..Default::default()
    };
    preview_zip(&url, &own).unwrap();

    let off = ZipPreviewOptions {
        auto_referer: false,
        ..Default::default()
    };
    let error = preview_zip(&url, &off).unwrap_err();
    assert_eq!(error.code(), "http_403");
    assert_eq!(
        *seen.lock().unwrap(),
        [
            format!("{base}/"),
            "https://mine.example/page".into(),
            "".into()
        ]
    );
}

#[test]
fn cli_preview_follows_the_auto_referer_setting() {
    let (base, _) = serve_with_referer();
    let dir = TempDir::new().unwrap();
    let kget = |args: &[&str]| {
        Command::new(assert_cmd::cargo::cargo_bin!("kget"))
            .env("KGET_CONFIG_DIR", dir.path())
            .env("KGET_KEYCHAIN", "off")
            .args(["--preview-zip", &format!("{base}/a.zip")])
            .args(args)
            .assert()
    };
    kget(&[])
        .success()
        .stdout(predicate::str::contains("a.txt"));
    kget(&["--no-auto-referer"])
        .failure()
        .stderr(predicate::str::contains("403"));
}

/// Reads each request, sends `answer` and then nothing more. (An answer sent
/// before the request is a protocol error for the client.)
fn stalls_after(answer: &'static str) -> (String, Arc<Mutex<usize>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/a.zip", listener.local_addr().unwrap());
    let hits: Arc<Mutex<usize>> = Arc::default();
    let count = hits.clone();
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for mut stream in listener.incoming().flatten() {
            let mut request = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            while request.read_line(&mut line).unwrap_or(0) > 0 && line != "\r\n" {
                line.clear();
            }
            let _ = stream.write_all(answer.as_bytes());
            *count.lock().unwrap() += 1;
            held.push(stream);
        }
    });
    (url, hits)
}

#[test]
fn a_cancel_ends_the_preview_while_the_server_is_silent() {
    for answer in ["", "HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\nabc"] {
        let (url, hits) = stalls_after(answer);
        let cancel = Arc::new(AtomicBool::new(false));
        let options = ZipPreviewOptions {
            cancel: Some(cancel.clone()),
            ..Default::default()
        };
        let preview = std::thread::spawn(move || preview_zip(&url, &options));
        let waiting = Instant::now();
        while *hits.lock().unwrap() == 0 {
            assert!(waiting.elapsed().as_secs() < 30, "no request");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!preview.is_finished());
        let cancelled = Instant::now();
        cancel.store(true, Ordering::Relaxed);
        let error = preview.join().unwrap().unwrap_err();
        assert!(matches!(error, KgetError::Cancelled), "{error:?}");
        // The request alone would take 60 s to give up.
        assert!(cancelled.elapsed().as_secs() < 10);
    }
}

/// The request a cancelled preview leaves behind ends too, although a server
/// that sends a byte now and then never lets it time out.
#[test]
fn a_cancel_closes_the_connection_to_a_slow_server() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/a.zip", listener.local_addr().unwrap());
    let cancel = Arc::new(AtomicBool::new(false));
    let options = ZipPreviewOptions {
        cancel: Some(cancel.clone()),
        ..Default::default()
    };
    let preview = std::thread::spawn(move || preview_zip(&url, &options));
    let (mut stream, _) = listener.accept().unwrap();
    let mut request = BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    while request.read_line(&mut line).unwrap_or(0) > 0 && line != "\r\n" {
        line.clear();
    }
    let head = "HTTP/1.1 206 Partial Content\r\nContent-Length: 65577\r\n\
                Content-Range: bytes 34423-99999/100000\r\n\r\n";
    stream.write_all(head.as_bytes()).unwrap();
    let mut drip = || {
        std::thread::sleep(Duration::from_millis(50));
        stream.write_all(b"x")
    };
    for _ in 0..10 {
        drip().unwrap();
    }
    cancel.store(true, Ordering::Relaxed);
    let cancelled = Instant::now();
    while drip().is_ok() {
        assert!(cancelled.elapsed().as_secs() < 10, "still connected");
    }
    let error = preview.join().unwrap().unwrap_err();
    assert!(matches!(error, KgetError::Cancelled), "{error:?}");
}

#[test]
fn a_cancelled_preview_sends_no_other_request() {
    let (url, seen) = serve(big_zip(), Mode::Ranges);
    let options = ZipPreviewOptions {
        cancel: Some(Arc::new(AtomicBool::new(true))),
        ..Default::default()
    };
    let error = preview_zip(&url, &options).unwrap_err();
    assert_eq!(error.code(), "cancelled");
    std::thread::sleep(Duration::from_millis(300));
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn preview_reads_local_files_too() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("a.zip");
    std::fs::write(&path, simple_zip()).unwrap();
    let entries = preview_zip(path.to_str().unwrap(), &Default::default()).unwrap();
    assert_eq!(entries.len(), 2);
}
