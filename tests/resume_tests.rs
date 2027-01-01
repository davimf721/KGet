//! Regression tests for 1.7.1: `.part`/`.kget` resume, truncated bodies,
//! transient errors, checksum verification and raw (undecoded) bodies.
//!
//! A tiny blocking HTTP server is used instead of wiremock because these tests
//! need to send bodies shorter than their `Content-Length`.

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kget::{AdvancedDownloader, Config, DownloadOptions, Optimizer, ProxyConfig};
use sha2::Digest;
use tempfile::TempDir;

#[derive(Clone, Default)]
struct Behavior {
    /// Advertise and honour `Range` requests
    ranges: bool,
    /// Send only this many body bytes on the first body-carrying GET
    truncate_first: Option<usize>,
    /// Truncate every body to this many bytes
    truncate_all: Option<usize>,
    /// Answer the first GET with this status (and `Retry-After: 1`)
    fail_first_with: Option<u16>,
    /// Extra response headers
    headers: Vec<(&'static str, &'static str)>,
    /// Send the body in 16 KiB pieces with this pause between them
    chunk_delay: Option<Duration>,
}

struct Server {
    base: String,
    /// `Range` header of every GET (empty string when absent)
    ranges: Arc<Mutex<Vec<String>>>,
}

fn serve(body: Vec<u8>, b: Behavior) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let log: Arc<Mutex<Vec<String>>> = Arc::default();
    let gets = Arc::new(AtomicUsize::new(0));
    let body_gets = Arc::new(AtomicUsize::new(0));
    let body = Arc::new(body);
    {
        let log = log.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let (log, gets, body_gets, body, b) = (
                    log.clone(),
                    gets.clone(),
                    body_gets.clone(),
                    body.clone(),
                    b.clone(),
                );
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut request_line = String::new();
                    if reader.read_line(&mut request_line).is_err() {
                        return;
                    }
                    let mut range = String::new();
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                            break;
                        }
                        if let Some(v) = line.to_ascii_lowercase().strip_prefix("range:") {
                            range = v.trim().to_string();
                        }
                    }
                    let is_head = request_line.starts_with("HEAD");
                    let mut extra = String::new();
                    for (k, v) in &b.headers {
                        extra.push_str(&format!("{k}: {v}\r\n"));
                    }
                    if b.ranges {
                        extra.push_str("Accept-Ranges: bytes\r\nETag: \"abc\"\r\n");
                    }

                    if is_head {
                        let _ = write!(
                            stream,
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n",
                            body.len()
                        );
                        return;
                    }

                    log.lock().unwrap().push(range.clone());
                    let n = gets.fetch_add(1, Ordering::SeqCst);
                    if n == 0
                        && let Some(code) = b.fail_first_with
                    {
                        let _ = write!(
                            stream,
                            "HTTP/1.1 {code} Busy\r\nRetry-After: 1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        );
                        return;
                    }

                    let (status, start, end) = match parse_range(&range, body.len()) {
                        Some((s, e)) if b.ranges => ("206 Partial Content", s, e),
                        _ => ("200 OK", 0, body.len()),
                    };
                    let mut head = format!(
                        "HTTP/1.1 {status}\r\nContent-Length: {}\r\n{extra}Connection: close\r\n",
                        end - start
                    );
                    if status.starts_with("206") {
                        head.push_str(&format!(
                            "Content-Range: bytes {}-{}/{}\r\n",
                            start,
                            end - 1,
                            body.len()
                        ));
                    }
                    head.push_str("\r\n");
                    let _ = stream.write_all(head.as_bytes());

                    let mut slice = &body[start..end];
                    let probe = range == "bytes=0-0";
                    if !probe {
                        let k = body_gets.fetch_add(1, Ordering::SeqCst);
                        if let Some(t) =
                            b.truncate_all
                                .or(if k == 0 { b.truncate_first } else { None })
                        {
                            slice = &slice[..t.min(slice.len())];
                        }
                    }
                    match b.chunk_delay {
                        Some(delay) => {
                            for piece in slice.chunks(16 * 1024) {
                                if stream.write_all(piece).is_err() {
                                    return;
                                }
                                std::thread::sleep(delay);
                            }
                        }
                        None => {
                            let _ = stream.write_all(slice);
                        }
                    }
                    let _ = stream.flush();
                });
            }
        });
    }
    Server { base, ranges: log }
}

fn parse_range(h: &str, len: usize) -> Option<(usize, usize)> {
    let spec = h.strip_prefix("bytes=")?;
    let (a, b) = spec.split_once('-')?;
    let start: usize = a.parse().ok()?;
    let end = if b.is_empty() {
        len
    } else {
        b.parse::<usize>().ok()? + 1
    };
    (start < end && end <= len).then_some((start, end))
}

fn pattern(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i * 7 % 251) as u8).collect()
}

fn sha256_hex(data: &[u8]) -> String {
    hex::encode(sha2::Sha256::digest(data))
}

fn optimizer(connections: usize) -> Optimizer {
    let mut cfg = Config::default().optimization;
    cfg.max_connections = connections;
    Optimizer::from_config(cfg)
}

fn simple(
    url: &str,
    out: &std::path::Path,
    opts: DownloadOptions,
) -> Result<std::path::PathBuf, String> {
    let options = DownloadOptions {
        quiet_mode: true,
        output_path: Some(out.to_string_lossy().into_owned()),
        ..opts
    };
    kget::download_to_path(url, ProxyConfig::default(), Optimizer::new(), options, None)
        .map_err(|e| e.to_string())
}

fn advanced(
    url: &str,
    out: &std::path::Path,
    connections: usize,
    sha: Option<&str>,
) -> Result<(), String> {
    let mut dl = AdvancedDownloader::new(
        url.to_string(),
        out.to_string_lossy().into_owned(),
        true,
        ProxyConfig::default(),
        optimizer(connections),
    )
    .map_err(|e| e.to_string())?;
    if let Some(h) = sha {
        dl.set_expected_sha256(h);
    }
    dl.download().map_err(|e| e.to_string())
}

// ── Simple downloader (P0-8) ────────────────────────────────────────────────

#[test]
fn simple_body_shorter_than_content_length_resumes() {
    let body = pattern(300_000);
    let srv = serve(
        body.clone(),
        Behavior {
            ranges: true,
            truncate_first: Some(1000),
            ..Default::default()
        },
    );
    let dir = TempDir::new().unwrap();
    let out = dir.path().join("f.bin");
    let path = simple(&format!("{}/f.bin", srv.base), &out, Default::default()).unwrap();
    assert_eq!(path, out);
    assert_eq!(std::fs::read(&out).unwrap(), body);
    let ranges = srv.ranges.lock().unwrap().clone();
    assert!(
        ranges.contains(&"bytes=1000-".to_string()),
        "resumed at the exact offset: {ranges:?}"
    );
    assert!(!dir.path().join("f.bin.part").exists());
}

#[test]
fn simple_leaves_part_file_on_failure_and_no_final_file() {
    let body = pattern(50_000);
    let srv = serve(
        body,
        Behavior {
            truncate_all: Some(100),
            ..Default::default()
        },
    );
    let dir = TempDir::new().unwrap();
    let out = dir.path().join("f.bin");
    let opts = DownloadOptions {
        retries: 2,
        ..Default::default()
    };
    let err = simple(&format!("{}/f.bin", srv.base), &out, opts).unwrap_err();
    assert!(
        err.contains("Incomplete") || err.contains("interrupted"),
        "{err}"
    );
    assert!(
        !out.exists(),
        "a truncated file must never get the final name"
    );
    assert!(dir.path().join("f.bin.part").exists());
}

#[test]
fn simple_continue_flag_resumes_existing_part() {
    let body = pattern(200_000);
    let srv = serve(
        body.clone(),
        Behavior {
            ranges: true,
            ..Default::default()
        },
    );
    let dir = TempDir::new().unwrap();
    let out = dir.path().join("f.bin");
    std::fs::write(dir.path().join("f.bin.part"), &body[..50_000]).unwrap();
    let opts = DownloadOptions {
        resume: true,
        ..Default::default()
    };
    simple(&format!("{}/f.bin", srv.base), &out, opts).unwrap();
    assert_eq!(std::fs::read(&out).unwrap(), body);
    // The last 4096 bytes on disk are requested again and compared.
    assert_eq!(
        srv.ranges.lock().unwrap().clone(),
        vec!["bytes=45904-".to_string()]
    );
}

#[test]
fn simple_continue_against_server_without_ranges_restarts_cleanly() {
    // The server answers the resume request with 200 + the whole body; this
    // used to underflow the speed-limit counter (panic in debug builds).
    let body = pattern(200_000);
    let srv = serve(body.clone(), Behavior::default());
    let dir = TempDir::new().unwrap();
    let out = dir.path().join("f.bin");
    std::fs::write(dir.path().join("f.bin.part"), &body[..50_000]).unwrap();
    let opts = DownloadOptions {
        resume: true,
        ..Default::default()
    };
    simple(&format!("{}/f.bin", srv.base), &out, opts).unwrap();
    assert_eq!(std::fs::read(&out).unwrap(), body);
    assert!(!dir.path().join("f.bin.part").exists());
}

#[test]
fn simple_429_respects_retry_after() {
    let body = pattern(10_000);
    let srv = serve(
        body.clone(),
        Behavior {
            fail_first_with: Some(429),
            ..Default::default()
        },
    );
    let dir = TempDir::new().unwrap();
    let out = dir.path().join("f.bin");
    let started = Instant::now();
    simple(&format!("{}/f.bin", srv.base), &out, Default::default()).unwrap();
    assert!(
        started.elapsed() >= Duration::from_millis(900),
        "waited for Retry-After"
    );
    assert_eq!(std::fs::read(&out).unwrap(), body);
}

#[test]
fn simple_no_clobber_skips_existing_file() {
    let srv = serve(pattern(10), Behavior::default());
    let dir = TempDir::new().unwrap();
    let out = dir.path().join("keep.txt");
    std::fs::write(&out, b"original").unwrap();
    let opts = DownloadOptions {
        overwrite: kget::OverwritePolicy::Skip,
        ..Default::default()
    };
    simple(&format!("{}/keep.txt", srv.base), &out, opts).unwrap();
    assert_eq!(std::fs::read(&out).unwrap(), b"original");
    assert!(srv.ranges.lock().unwrap().is_empty(), "no request was made");
}

#[test]
fn download_does_not_brotli_decode() {
    // Not valid brotli on purpose: a decoding client would fail or alter it.
    let body = pattern(4096);
    let srv = serve(
        body.clone(),
        Behavior {
            headers: vec![("Content-Encoding", "br")],
            ..Default::default()
        },
    );
    let dir = TempDir::new().unwrap();
    let out = dir.path().join("archive.tar.br");
    simple(
        &format!("{}/archive.tar.br", srv.base),
        &out,
        Default::default(),
    )
    .unwrap();
    assert_eq!(
        std::fs::read(&out).unwrap(),
        body,
        "bytes saved exactly as sent"
    );
}

#[test]
fn content_disposition_name_is_sanitized_not_rejected() {
    let srv = serve(
        pattern(10),
        Behavior {
            headers: vec![(
                "Content-Disposition",
                "attachment; filename=\"../evil/name.txt\"",
            )],
            ..Default::default()
        },
    );
    let dir = TempDir::new().unwrap();
    let options = DownloadOptions {
        quiet_mode: true,
        output_path: Some(format!("{}/", dir.path().display())),
        ..Default::default()
    };
    let path = kget::download_to_path(
        &format!("{}/download", srv.base),
        ProxyConfig::default(),
        Optimizer::new(),
        options,
        None,
    )
    .unwrap();
    assert_eq!(path.parent().unwrap(), dir.path());
    assert_eq!(path.file_name().unwrap(), "_evil_name.txt");
}

#[test]
fn simple_sha256_mismatch_fails_without_final_file() {
    let srv = serve(pattern(1000), Behavior::default());
    let dir = TempDir::new().unwrap();
    let out = dir.path().join("f.bin");
    let opts = DownloadOptions {
        expected_sha256: Some("0".repeat(64)),
        ..Default::default()
    };
    let err = simple(&format!("{}/f.bin", srv.base), &out, opts).unwrap_err();
    assert!(err.contains("mismatch"), "{err}");
    assert!(!out.exists());
}

// ── Overlap resume verification ─────────────────────────────────────────────

/// What the scripted server answers to one request.
struct Reply {
    status: &'static str,
    content_range: Option<String>,
    body: Vec<u8>,
    /// Bytes of `body` actually sent before the connection is dropped
    send: usize,
    /// Send the body in pieces of this size with a pause between them
    slow: Option<usize>,
    etag: Option<String>,
    /// Send no `Content-Length`: the body ends where the connection does
    no_length: bool,
}

impl Reply {
    fn ok(body: &[u8]) -> Self {
        Reply {
            status: "200 OK",
            content_range: None,
            body: body.to_vec(),
            send: body.len(),
            slow: None,
            etag: None,
            no_length: false,
        }
    }

    fn partial(file: &[u8], start: usize) -> Self {
        let mut r = Reply::ok(&file[start..]);
        r.status = "206 Partial Content";
        r.content_range = Some(format!("bytes {start}-{}/{}", file.len() - 1, file.len()));
        r
    }
}

/// Server whose answer is chosen from the request number and `Range` header.
fn scripted(reply: impl Fn(usize, &str) -> Reply + Send + 'static) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let log: Arc<Mutex<Vec<String>>> = Arc::default();
    let seen = log.clone();
    std::thread::spawn(move || {
        for (n, stream) in listener.incoming().flatten().enumerate() {
            let mut stream = stream;
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut range = String::new();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("range:") {
                    range = v.trim().to_string();
                }
            }
            seen.lock().unwrap().push(range.clone());
            let r = reply(n, &range);
            let mut extra = r
                .content_range
                .map(|v| format!("Content-Range: {v}\r\n"))
                .unwrap_or_default();
            if let Some(etag) = r.etag {
                extra += &format!("ETag: \"{etag}\"\r\n");
            }
            if !r.no_length {
                extra += &format!("Content-Length: {}\r\n", r.body.len());
            }
            let _ = write!(
                stream,
                "HTTP/1.1 {}\r\n{extra}Connection: close\r\n\r\n",
                r.status
            );
            let body = &r.body[..r.send];
            match r.slow {
                Some(size) => {
                    for piece in body.chunks(size) {
                        if stream.write_all(piece).is_err() {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(20));
                    }
                }
                None => {
                    let _ = stream.write_all(body);
                }
            }
        }
    });
    Server { base, ranges: log }
}

fn start_of(range: &str) -> Option<usize> {
    range
        .strip_prefix("bytes=")?
        .strip_suffix('-')?
        .parse()
        .ok()
}

/// Resume `part` against `srv` and return the result and the requested ranges.
fn resume(srv: &Server, part: &[u8]) -> (Result<Vec<u8>, String>, Vec<String>, TempDir) {
    let dir = TempDir::new().unwrap();
    let out = dir.path().join("f.bin");
    std::fs::write(dir.path().join("f.bin.part"), part).unwrap();
    let opts = DownloadOptions {
        resume: true,
        retries: 3,
        ..Default::default()
    };
    let result =
        simple(&format!("{}/f.bin", srv.base), &out, opts).map(|_| std::fs::read(&out).unwrap());
    let ranges = srv.ranges.lock().unwrap().clone();
    (result, ranges, dir)
}

/// A well-behaved range server for `file`.
fn honest(file: Vec<u8>) -> Server {
    scripted(move |_, range| match start_of(range) {
        Some(s) if s < file.len() => Reply::partial(&file, s),
        Some(_) => {
            let mut r = Reply::ok(b"");
            r.status = "416 Range Not Satisfiable";
            r.content_range = Some(format!("bytes */{}", file.len()));
            r
        }
        None => Reply::ok(&file),
    })
}

#[test]
fn resume_complete_part_finishes_from_a_206() {
    let body = pattern(200_000);
    let srv = honest(body.clone());
    let (result, ranges, _dir) = resume(&srv, &body);
    assert_eq!(result.unwrap(), body);
    assert_eq!(ranges, ["bytes=195904-"]);
}

#[test]
fn resume_complete_small_part_finishes_from_a_416() {
    let body = pattern(300);
    let srv = honest(body.clone());
    let (result, ranges, _dir) = resume(&srv, &body);
    assert_eq!(result.unwrap(), body);
    assert_eq!(ranges, ["bytes=300-"]);
}

#[test]
fn resume_part_under_512_bytes_skips_the_overlap() {
    let body = pattern(2000);
    let srv = honest(body.clone());
    let (result, ranges, _dir) = resume(&srv, &body[..300]);
    assert_eq!(result.unwrap(), body);
    assert_eq!(ranges, ["bytes=300-"]);
}

#[test]
fn resume_with_changed_content_restarts() {
    let body = pattern(100_000);
    let srv = honest(body.clone());
    let mut stale = body[..50_000].to_vec();
    stale[49_999] ^= 0xff;
    let (result, ranges, _dir) = resume(&srv, &stale);
    assert_eq!(result.unwrap(), body);
    assert_eq!(ranges, ["bytes=45904-", ""]);
}

#[test]
fn resume_of_a_part_longer_than_the_new_file_restarts() {
    let body = pattern(100_000);
    let new = body[..48_000].to_vec();
    let srv = honest(new.clone());
    let (result, ranges, _dir) = resume(&srv, &body[..50_000]);
    assert_eq!(result.unwrap(), new);
    assert_eq!(ranges, ["bytes=45904-", ""]);
}

#[test]
fn resume_never_appends_a_206_with_the_wrong_start() {
    let body = pattern(100_000);
    let file = body.clone();
    // Ignores the requested start and always answers from 50000.
    let srv = scripted(move |_, range| match start_of(range) {
        Some(_) => Reply::partial(&file, 50_000),
        None => Reply::ok(&file),
    });
    let (result, ranges, _dir) = resume(&srv, &body[..50_000]);
    assert_eq!(result.unwrap(), body);
    assert_eq!(ranges, ["bytes=45904-", ""]);
}

#[test]
fn resume_never_appends_a_206_without_content_range() {
    let body = pattern(100_000);
    let file = body.clone();
    let srv = scripted(move |_, range| match start_of(range) {
        Some(s) => {
            let mut r = Reply::partial(&file, s);
            r.content_range = None;
            r
        }
        None => Reply::ok(&file),
    });
    let (result, ranges, _dir) = resume(&srv, &body[..50_000]);
    assert_eq!(result.unwrap(), body);
    assert_eq!(ranges, ["bytes=45904-", ""]);
}

/// A server that answers everything with a 206 that has no `Content-Range`.
/// In a resume nothing of it is appended. To the request for the whole file
/// that follows, it is what a 200 would be: nothing in it says that a part
/// is missing, so what the server sent is the file. Two requests, no loop.
#[test]
fn a_server_that_always_sends_206s_without_content_range_ends_in_two_requests() {
    let body = pattern(100_000);
    let file = body.clone();
    let srv = scripted(move |_, _| {
        let mut r = Reply::partial(&file, 70_000);
        r.content_range = None;
        r
    });
    let (result, ranges, _dir) = resume(&srv, &body[..50_000]);
    assert_same(&result.unwrap(), &body[70_000..]);
    assert_eq!(ranges, ["bytes=45904-", ""]);
}

/// `file` from `start`, at most `cap` bytes, with `total` in `Content-Range`.
fn capped(file: &[u8], start: usize, cap: usize, total: &str) -> Reply {
    let end = file.len().min(start + cap);
    let mut r = Reply::ok(&file[start..end]);
    r.status = "206 Partial Content";
    r.content_range = Some(format!("bytes {start}-{}/{total}", end - 1));
    r
}

/// The answer names no size and ends inside the `.part`: it says nothing
/// about the end of the file, and its bytes match, so the download goes on
/// from the end of the `.part`, piece by piece, instead of starting over.
/// This server has nothing after the last byte and says so with an empty
/// 206, which ends the download.
#[test]
fn resume_continues_when_a_range_without_total_ends_inside_the_part() {
    let body = pattern(100_000);
    let file = body.clone();
    let srv = scripted(move |_, range| match start_of(range) {
        Some(s) => capped(&file, s, 1000, "*"),
        None => Reply::ok(&file),
    });
    let (result, ranges, _dir) = resume(&srv, &body[..50_000]);
    assert_same(&result.unwrap(), &body);
    assert_eq!(
        ranges[..3],
        ["bytes=45904-", "bytes=50000-", "bytes=51000-"]
    );
    assert_eq!(ranges.last().unwrap(), "bytes=100000-");
    assert_eq!(ranges.len(), 52, "one request per piece: {ranges:?}");
}

#[test]
fn resume_advances_when_the_server_caps_ranges_below_the_overlap() {
    // 4096: the answer ends exactly where the `.part` does.
    for cap in [1000, 4096] {
        let body = pattern(50_000 + cap);
        let file = body.clone();
        let srv = scripted(move |_, range| {
            capped(
                &file,
                start_of(range).unwrap(),
                cap,
                &file.len().to_string(),
            )
        });
        let (result, ranges, _dir) = resume(&srv, &body[..50_000]);
        assert_eq!(result.unwrap(), body);
        assert_eq!(ranges, ["bytes=45904-", "bytes=50000-"]);
    }
}

#[test]
fn a_dropped_connection_in_the_overlap_keeps_the_part() {
    let body = pattern(100_000);
    let file = body.clone();
    let srv = scripted(move |n, range| {
        let mut r = Reply::partial(&file, start_of(range).unwrap());
        if n == 0 {
            r.send = 100;
        }
        r
    });
    let (result, ranges, _dir) = resume(&srv, &body[..50_000]);
    assert_eq!(result.unwrap(), body);
    assert_eq!(ranges, ["bytes=45904-", "bytes=45904-"]);
}

#[test]
fn cancel_works_while_the_overlap_is_read() {
    let body = pattern(100_000);
    let file = body.clone();
    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = cancel.clone();
    let srv = scripted(move |_, range| {
        let mut r = Reply::partial(&file, start_of(range).unwrap());
        // Never reaches the 4096 bytes of the overlap.
        r.send = 2000;
        r.slow = Some(20);
        flag.store(true, Ordering::SeqCst);
        r
    });
    let dir = TempDir::new().unwrap();
    let out = dir.path().join("f.bin");
    let part = dir.path().join("f.bin.part");
    std::fs::write(&part, &body[..50_000]).unwrap();
    let opts = DownloadOptions {
        resume: true,
        retries: 1,
        cancel: Some(cancel),
        ..Default::default()
    };
    let err = simple(&format!("{}/f.bin", srv.base), &out, opts).unwrap_err();
    assert!(err.to_lowercase().contains("cancel"), "{err}");
    assert_eq!(std::fs::read(&part).unwrap(), &body[..50_000]);
}

// ── Turbo downloader (P0-1, P0-2, P0-7) ─────────────────────────────────────

const MIB: usize = 1024 * 1024;

#[test]
fn advanced_short_chunk_is_retried_from_offset() {
    let body = pattern(10 * MIB);
    let srv = serve(
        body.clone(),
        Behavior {
            ranges: true,
            truncate_first: Some(1000),
            ..Default::default()
        },
    );
    let dir = TempDir::new().unwrap();
    let out = dir.path().join("a.bin");
    advanced(&format!("{}/a.bin", srv.base), &out, 2, None).unwrap();
    assert_eq!(std::fs::read(&out).unwrap(), body, "no holes in the file");
    let ranges = srv.ranges.lock().unwrap().clone();
    // 2 connections → chunks start at 0, 4 MiB and 8 MiB; one of them was cut short.
    let resumed = [1000, 4 * MIB + 1000, 8 * MIB + 1000].iter().any(|off| {
        ranges
            .iter()
            .any(|r| r.starts_with(&format!("bytes={off}-")))
    });
    assert!(
        resumed,
        "the short chunk was resumed from its offset: {ranges:?}"
    );
    assert!(!dir.path().join("a.bin.part").exists());
    assert!(!dir.path().join("a.bin.kget").exists());
}

#[test]
fn advanced_503_then_206_succeeds_with_backoff() {
    let body = pattern(5 * MIB);
    let srv = serve(
        body.clone(),
        Behavior {
            ranges: true,
            fail_first_with: Some(503),
            ..Default::default()
        },
    );
    let dir = TempDir::new().unwrap();
    let out = dir.path().join("a.bin");
    advanced(&format!("{}/a.bin", srv.base), &out, 2, None).unwrap();
    assert_eq!(std::fs::read(&out).unwrap(), body);
}

#[test]
fn advanced_preallocated_file_without_state_is_not_trusted() {
    let body = pattern(5 * MIB);
    let srv = serve(
        body.clone(),
        Behavior {
            ranges: true,
            ..Default::default()
        },
    );
    let dir = TempDir::new().unwrap();
    let out = dir.path().join("a.bin");
    // Zero-filled files with the full size, as left by 1.7.0 or a crash.
    std::fs::write(&out, vec![0u8; body.len()]).unwrap();
    std::fs::write(dir.path().join("a.bin.part"), vec![0u8; body.len()]).unwrap();
    advanced(&format!("{}/a.bin", srv.base), &out, 2, None).unwrap();
    assert_eq!(std::fs::read(&out).unwrap(), body);
}

#[test]
fn advanced_resume_after_interrupt_completes_correctly() {
    let body = pattern(10 * MIB);
    let srv = serve(
        body.clone(),
        Behavior {
            ranges: true,
            ..Default::default()
        },
    );
    let dir = TempDir::new().unwrap();
    let out = dir.path().join("a.bin");
    let url = format!("{}/a.bin", srv.base);

    // 1 connection → 2 chunks of 5 MiB. Chunk 0 complete, chunk 1 half done.
    let half = 5 * MIB + 5 * MIB / 2;
    let mut part = body[..half].to_vec();
    part.resize(body.len(), 0);
    std::fs::write(dir.path().join("a.bin.part"), &part).unwrap();
    let state = serde_json::json!({
        "version": 1,
        "url": url,
        "total_size": body.len(),
        "etag": "\"abc\"",
        "last_modified": null,
        "chunks": [
            { "start": 0, "end": 5 * MIB, "done": 5 * MIB },
            { "start": 5 * MIB, "end": 10 * MIB, "done": 5 * MIB / 2 },
        ],
    });
    std::fs::write(dir.path().join("a.bin.kget"), state.to_string()).unwrap();

    advanced(&url, &out, 1, None).unwrap();
    assert_eq!(std::fs::read(&out).unwrap(), body);
    let ranges = srv.ranges.lock().unwrap().clone();
    let body_ranges: Vec<_> = ranges.iter().filter(|r| *r != "bytes=0-0").collect();
    assert_eq!(
        body_ranges,
        vec![&format!("bytes={}-{}", half, body.len() - 1)],
        "only the missing bytes are requested"
    );
}

#[test]
fn advanced_quiet_with_sha256_mismatch_fails() {
    let body = pattern(5 * MIB);
    let srv = serve(
        body,
        Behavior {
            ranges: true,
            ..Default::default()
        },
    );
    let dir = TempDir::new().unwrap();
    let out = dir.path().join("a.bin");
    let err = advanced(
        &format!("{}/a.bin", srv.base),
        &out,
        2,
        Some(&"0".repeat(64)),
    )
    .unwrap_err();
    assert!(err.contains("mismatch"), "{err}");
    assert!(!out.exists());
}

#[test]
fn advanced_no_range_server_still_verifies_sha256() {
    let body = pattern(100_000);
    let srv = serve(body.clone(), Behavior::default());
    let dir = TempDir::new().unwrap();
    let out = dir.path().join("a.bin");
    let url = format!("{}/a.bin", srv.base);
    let err = advanced(&url, &out, 2, Some(&"0".repeat(64))).unwrap_err();
    assert!(err.contains("mismatch"), "{err}");
    advanced(&url, &out, 2, Some(&sha256_hex(&body))).unwrap();
    assert_eq!(std::fs::read(&out).unwrap(), body);
}

// ── Proxy (P0-4) ────────────────────────────────────────────────────────────

#[test]
fn proxy_http_type_applies_to_https_targets() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    {
        let seen = seen.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut stream = stream;
                let mut buf = [0u8; 1024];
                let n = stream.read(&mut buf).unwrap_or(0);
                let first = String::from_utf8_lossy(&buf[..n])
                    .lines()
                    .next()
                    .unwrap_or("")
                    .to_string();
                seen.lock().unwrap().push(first);
                let _ = stream.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n");
            }
        });
    }
    let proxy = ProxyConfig {
        enabled: true,
        url: Some(format!("http://{addr}")),
        ..ProxyConfig::default()
    };
    let dir = TempDir::new().unwrap();
    let options = DownloadOptions {
        quiet_mode: true,
        output_path: Some(dir.path().join("x").to_string_lossy().into_owned()),
        retries: 1,
        ..Default::default()
    };
    let _ = kget::download(
        "https://example.invalid/x",
        proxy,
        Optimizer::new(),
        options,
        None,
    );
    let seen = seen.lock().unwrap().clone();
    assert!(
        seen.iter()
            .any(|l| l.starts_with("CONNECT example.invalid:443")),
        "HTTPS target went through the HTTP proxy: {seen:?}"
    );
}

#[test]
fn invalid_proxy_is_an_error_not_a_direct_connection() {
    let proxy = ProxyConfig {
        enabled: true,
        url: Some("::not a url::".into()),
        ..ProxyConfig::default()
    };
    assert!(
        AdvancedDownloader::new(
            "http://x/".into(),
            "x".into(),
            true,
            proxy,
            Optimizer::new()
        )
        .is_err()
    );
}

// ── Builder (P1-10) ─────────────────────────────────────────────────────────

#[test]
fn builder_does_not_retry_404() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    {
        let hits = hits.clone();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut buf = [0u8; 1024];
                let _ = stream.read(&mut buf);
                hits.fetch_add(1, Ordering::SeqCst);
                let _ = stream.write_all(
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
            }
        });
    }
    let dir = TempDir::new().unwrap();
    let err = kget::builder(format!("http://{addr}/missing.bin"))
        .output(dir.path().join("m.bin").to_string_lossy())
        .quiet(true)
        .download()
        .unwrap_err();
    assert!(matches!(err, kget::KgetError::NotFound(_)), "{err:?}");
    assert_eq!(hits.load(Ordering::SeqCst), 1, "404 is permanent");
}

/// Two Ctrl+C in a row while turbo mode saves its `.kget` (the macOS app
/// pauses with one SIGINT and cancels with a second): the state on disk is
/// always whole and true, no temporary file is left, and `-c` finishes the
/// file correctly. The signals land at a different moment each round, so
/// they hit the periodic saves as well as the final one.
#[cfg(unix)]
#[test]
fn two_sigints_during_a_turbo_state_save_leave_a_valid_kget() {
    use std::process::{Command, Stdio};

    let body = pattern(6 * 1024 * 1024);
    let server = serve(
        body.clone(),
        Behavior {
            ranges: true,
            chunk_delay: Some(Duration::from_millis(20)),
            ..Default::default()
        },
    );
    let dir = TempDir::new().unwrap();
    let out = dir.path().join("big.bin");
    let part = kget::download::part_path_for(&out);
    let mut state_path = out.clone().into_os_string();
    state_path.push(".kget");
    let state_path = std::path::PathBuf::from(state_path);
    let kget = |extra: &[&str]| {
        let mut cmd = common::command();
        cmd.env("KGET_CONFIG_DIR", dir.path().join("config"))
            .env("KGET_KEYCHAIN", "off")
            .args(["-a", "-c", "-q"])
            .args(extra)
            .arg(format!("{}/big.bin", server.base))
            .arg("-O")
            .arg(&out)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        cmd
    };
    // The first launch of a new binary can take seconds on macOS.
    assert!(kget(&["--version"]).status().unwrap().success());

    // Bytes marked done in the saved state, if it parses.
    let saved_done = || -> Option<u64> {
        let state: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&state_path).ok()?).ok()?;
        Some(
            state["chunks"]
                .as_array()?
                .iter()
                .filter_map(|c| c["done"].as_u64())
                .sum(),
        )
    };

    let mut rounds_with_progress = 0;
    for round in 0..8u64 {
        let before = saved_done().unwrap_or(0);
        let mut child = kget(&[]).spawn().unwrap();
        // Signal once this run has saved progress of its own, at a
        // different point of the 1 s save cycle each round.
        let deadline = Instant::now() + Duration::from_secs(20);
        while saved_done().unwrap_or(0) <= before && child.try_wait().unwrap().is_none() {
            assert!(
                Instant::now() < deadline,
                "round {round}: no progress saved"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(round * 130));
        // Either kill may find the process gone: the first SIGINT can end it
        // (or the download can finish) before the second. The child is not
        // reaped until `wait` below, so its pid cannot be reused meanwhile;
        // macOS still answers ESRCH for an exited, unreaped process, so the
        // kills' own status says nothing. The exit code and the .kget below
        // are what this test checks.
        Command::new("sh")
            .arg("-c")
            .arg(format!(
                "kill -INT {0} 2>/dev/null; sleep 0.00{1}; kill -INT {0} 2>/dev/null; exit 0",
                child.id(),
                round % 4
            ))
            .status()
            .unwrap();
        let status = child.wait().unwrap();
        if out.exists() {
            break; // finished before the signals
        }
        assert_eq!(status.code(), Some(130), "round {round}");

        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "round {round}: {leftovers:?}");

        let Ok(raw) = std::fs::read(&state_path) else {
            continue; // cancelled before the first save
        };
        let state: serde_json::Value = serde_json::from_slice(&raw)
            .unwrap_or_else(|e| panic!("round {round}: .kget is not JSON ({e})"));
        let total = state["total_size"].as_u64().unwrap();
        assert_eq!(total, body.len() as u64);
        let on_disk = std::fs::read(&part).unwrap();
        let mut next = 0;
        for c in state["chunks"].as_array().unwrap() {
            let (start, end, done) = (
                c["start"].as_u64().unwrap(),
                c["end"].as_u64().unwrap(),
                c["done"].as_u64().unwrap(),
            );
            assert_eq!(start, next, "round {round}: chunks tile the file");
            assert!(done <= end - start);
            let (a, b) = (start as usize, (start + done) as usize);
            assert!(
                on_disk.get(a..b) == Some(&body[a..b]),
                "round {round}: bytes {a}..{b} marked done are not in the .part"
            );
            next = end;
        }
        assert_eq!(next, total, "round {round}: chunks tile the file");
        rounds_with_progress += 1;
    }
    assert!(
        rounds_with_progress >= 4,
        "only {rounds_with_progress} rounds"
    );

    let finished = kget(&[]).status().unwrap();
    assert!(finished.success());
    assert_eq!(std::fs::read(&out).unwrap(), body);
    assert!(!state_path.exists() && !part.exists());
}

/// The same file, by SHA-256 (and a failure that does not print the bytes).
fn assert_same(saved: &[u8], file: &[u8]) {
    assert_eq!(
        (saved.len(), sha256_hex(saved)),
        (file.len(), sha256_hex(file)),
        "the saved file is not the one of the server"
    );
}

/// A range server that sends at most `cap` bytes per answer and names the
/// size of the file in `Content-Range` only with `names_total` (`*`
/// without). A range that starts after the end gets `beyond`.
fn capped_server_with(
    file: Vec<u8>,
    cap: usize,
    names_total: bool,
    beyond: impl Fn(&[u8]) -> Reply + Send + 'static,
) -> Server {
    scripted(move |_, range| match start_of(range) {
        Some(s) if s < file.len() => {
            let total = if names_total {
                file.len().to_string()
            } else {
                "*".into()
            };
            capped(&file, s, cap, &total)
        }
        Some(_) => beyond(&file),
        None => Reply::ok(&file),
    })
}

/// [`capped_server_with`] that answers 416 after the end, as servers do.
fn capped_server(file: Vec<u8>, cap: usize, names_total: bool) -> Server {
    capped_server_with(file, cap, names_total, move |file| {
        let mut r = Reply::ok(b"");
        r.status = "416 Range Not Satisfiable";
        // Also without a size when the 206s name none.
        r.content_range = Some(if names_total {
            format!("bytes */{}", file.len())
        } else {
            "bytes */*".into()
        });
        r
    })
}

/// The whole answer fits in the overlap: with it no new byte would ever come.
#[test]
fn a_server_that_sends_less_than_the_overlap_still_makes_progress() {
    let body = pattern(51_000);
    let srv = capped_server(body.clone(), 1000, true);
    let (result, ranges, _dir) = resume(&srv, &body[..50_000]);
    assert_same(&result.unwrap(), &body);
    assert_eq!(ranges, ["bytes=45904-", "bytes=50000-"]);
}

/// The same when the answer is exactly the overlap: nothing new in it.
#[test]
fn an_answer_of_exactly_the_overlap_is_not_taken_for_the_whole_file() {
    let body = pattern(54_000);
    let srv = capped_server(body.clone(), 4096, true);
    let (result, ranges, _dir) = resume(&srv, &body[..50_000]);
    assert_same(&result.unwrap(), &body);
    assert_eq!(ranges, ["bytes=45904-", "bytes=50000-"]);
}

/// What the short answer brought is still compared.
#[test]
fn a_short_answer_that_differs_restarts() {
    let body = pattern(51_000);
    let srv = capped_server(body.clone(), 1000, true);
    let mut stale = body[..50_000].to_vec();
    stale[46_000] ^= 0xff;
    let (result, ranges, _dir) = resume(&srv, &stale);
    assert_same(&result.unwrap(), &body);
    assert_eq!(ranges, ["bytes=45904-", ""]);
}

// ── A server that names no size (`bytes S-E/*`) ─────────────────────────────

/// The end of an answer is not the end of the file. A server that sends at
/// most `cap` bytes per answer and names no size: the download asks for
/// piece after piece and ends at the 416. It used to end at the first
/// answer, and the file was given as complete with half of it missing.
#[test]
fn a_file_of_unknown_size_sent_in_pieces_is_saved_whole() {
    // Under the overlap, exactly the overlap (the answer ends where the
    // `.part` does) and over it.
    for (cap, requests) in [(1000, 52), (4096, 15), (5000, 12)] {
        let body = pattern(100_000);
        let srv = capped_server(body.clone(), cap, false);
        let (result, ranges, _dir) = resume(&srv, &body[..50_000]);
        assert_same(&result.expect("the download ends"), &body);
        assert_eq!(ranges[0], "bytes=45904-", "cap {cap}");
        assert_eq!(
            ranges.last().unwrap(),
            "bytes=100000-",
            "cap {cap}: ends at the 416"
        );
        assert_eq!(ranges.len(), requests, "cap {cap}: {ranges:?}");
    }
}

/// `bytes S-E/*` that ends before the end of the `.part`: "what is left"
/// is not computed from `E`, and nothing is downloaded again.
#[test]
fn a_206_of_unknown_size_that_ends_inside_the_part_is_not_the_end() {
    let body = pattern(51_000);
    let srv = capped_server(body.clone(), 1000, false);
    let (result, ranges, _dir) = resume(&srv, &body[..50_000]);
    assert_same(&result.unwrap(), &body);
    assert_eq!(ranges, ["bytes=45904-", "bytes=50000-", "bytes=51000-"]);
}

/// A complete `.part` on such a server: the overlap matches, the request
/// for what comes after it is answered 416, and the file is done without
/// one byte downloaded again.
#[test]
fn a_complete_part_on_a_server_of_unknown_size_finishes() {
    let body = pattern(50_000);
    let srv = capped_server(body.clone(), 4096, false);
    let (result, ranges, _dir) = resume(&srv, &body);
    assert_same(&result.unwrap(), &body);
    assert_eq!(ranges, ["bytes=45904-", "bytes=50000-"]);
}

/// The same `.part` on a server that answers a range after the end with
/// the whole file (200): it is downloaded again once, and that is all.
#[test]
fn a_200_to_a_range_after_the_end_downloads_the_file_once_more() {
    let body = pattern(50_000);
    let srv = capped_server_with(body.clone(), 4096, false, Reply::ok);
    let (result, ranges, _dir) = resume(&srv, &body);
    assert_same(&result.unwrap(), &body);
    assert_eq!(ranges, ["bytes=45904-", "bytes=50000-"]);
}

/// And on one that answers it with an empty 206: no byte after the ones on
/// disk, which is the end.
#[test]
fn an_empty_206_after_the_part_is_the_end() {
    let body = pattern(50_000);
    let srv = capped_server_with(body.clone(), 4096, false, |file| {
        capped(file, file.len(), 4096, "*")
    });
    let (result, ranges, _dir) = resume(&srv, &body);
    assert_same(&result.unwrap(), &body);
    assert_eq!(ranges, ["bytes=45904-", "bytes=50000-"]);
}

/// A server that sends the same piece whatever is asked: the second answer
/// does not start where the request did, so nothing of it is appended, and
/// the request for the whole file that follows ends the download with an
/// error. Three requests, not a loop.
#[test]
fn a_server_that_repeats_one_piece_fails_instead_of_looping() {
    let body = pattern(100_000);
    let file = body.clone();
    let srv = scripted(move |_, _| capped(&file, 45_904, 4096, "*"));
    let (result, ranges, dir) = resume(&srv, &body[..50_000]);
    let err = result.unwrap_err();
    assert!(err.contains("206"), "{err}");
    assert_eq!(ranges, ["bytes=45904-", "bytes=50000-", ""]);
    assert!(!dir.path().join("f.bin").exists());
}

// ── A server that sends the file in pieces and names its size ───────────────

/// An answer that is all of the range the server named is a piece of the
/// file, not a failed attempt: with a size known, eleven pieces used to be
/// eleven failures, and the download gave up at the third.
#[test]
fn pieces_of_a_file_of_known_size_are_not_failed_attempts() {
    let body = pattern(100_000);
    let srv = capped_server(body.clone(), 5000, true);
    let (result, ranges, _dir) = resume(&srv, &body[..50_000]);
    assert_same(&result.expect("three attempts are enough"), &body);
    assert_eq!(
        ranges[..3],
        ["bytes=45904-", "bytes=50904-", "bytes=55904-"]
    );
    assert_eq!(ranges.len(), 11, "{ranges:?}");
}

/// The same for a download that never had a `.part`: the first answer names
/// the size and is cut, and the server sends the rest in pieces that name
/// none. The size of the first answer is the one that ends the download.
#[test]
fn a_cut_download_goes_on_in_pieces_to_the_size_first_named() {
    let body = pattern(100_000);
    let file = body.clone();
    let srv = scripted(move |n, range| match start_of(range) {
        Some(s) => capped(&file, s, 5000, "*"),
        None => {
            let mut r = Reply::ok(&file);
            if n == 0 {
                r.send = 50_000;
            }
            r
        }
    });
    let dir = TempDir::new().unwrap();
    let out = dir.path().join("f.bin");
    let opts = DownloadOptions {
        retries: 3,
        ..Default::default()
    };
    simple(&format!("{}/f.bin", srv.base), &out, opts).unwrap();
    assert_same(&std::fs::read(&out).unwrap(), &body);
    let ranges = srv.ranges.lock().unwrap().clone();
    assert_eq!(ranges[..3], ["", "bytes=50000-", "bytes=55000-"]);
    assert_eq!(ranges.len(), 11, "{ranges:?}");
}

// ── A 206 to a request for the whole file ───────────────────────────────────

/// A download that has no `.part`: the result and the requested ranges.
fn fresh(srv: &Server) -> (Result<Vec<u8>, String>, Vec<String>, TempDir) {
    let dir = TempDir::new().unwrap();
    let out = dir.path().join("f.bin");
    let opts = DownloadOptions {
        retries: 3,
        ..Default::default()
    };
    let result =
        simple(&format!("{}/f.bin", srv.base), &out, opts).map(|_| std::fs::read(&out).unwrap());
    let ranges = srv.ranges.lock().unwrap().clone();
    (result, ranges, dir)
}

/// [`capped_server`] of unknown size that also answers the request for the
/// whole file with a 206, from byte 0.
fn always_partial(file: Vec<u8>, cap: usize) -> Server {
    scripted(move |_, range| match start_of(range).unwrap_or(0) {
        s if s < file.len() => capped(&file, s, cap, "*"),
        _ => {
            let mut r = Reply::ok(b"");
            r.status = "416 Range Not Satisfiable";
            r.content_range = Some("bytes */*".into());
            r
        }
    })
}

/// `bytes 0-N/*` with the whole file in it: it was refused as "206 to a
/// request for the whole file". The file is saved, and the request for what
/// comes after it is what shows that it is all there.
#[test]
fn a_206_from_byte_0_without_a_size_is_saved() {
    let body = pattern(30_000);
    let srv = always_partial(body.clone(), 1_000_000);
    let (result, ranges, _dir) = fresh(&srv);
    assert_same(&result.unwrap(), &body);
    assert_eq!(ranges, ["", "bytes=30000-"]);
}

/// The same answer from a server that sends 5000 bytes at a time: it is the
/// first piece, and the others are asked for.
#[test]
fn a_206_from_byte_0_without_a_size_is_the_first_piece() {
    let body = pattern(30_000);
    let srv = always_partial(body.clone(), 5000);
    let (result, ranges, _dir) = fresh(&srv);
    assert_same(&result.unwrap(), &body);
    assert_eq!(
        ranges,
        [
            "",
            "bytes=5000-",
            "bytes=10000-",
            "bytes=15000-",
            "bytes=20000-",
            "bytes=25000-",
            "bytes=30000-"
        ]
    );
}

/// A 206 with no `Content-Range` to a request for the whole file is taken
/// as a 200 is. Nothing here shows that the file is whole: the server did
/// not say where the answer ends.
#[test]
fn a_206_without_content_range_to_a_plain_request_is_the_whole_file() {
    let body = pattern(30_000);
    let file = body.clone();
    let srv = scripted(move |_, _| {
        let mut r = Reply::ok(&file);
        r.status = "206 Partial Content";
        r
    });
    let (result, ranges, _dir) = fresh(&srv);
    assert_same(&result.unwrap(), &body);
    assert_eq!(ranges, [""]);
}

/// A 206 that says itself that it is a part (`bytes 0-4999/30000`) is still
/// refused, and so is one that does not start at byte 0.
#[test]
fn a_206_that_names_itself_a_part_of_the_file_is_refused() {
    let body = pattern(30_000);
    for content_range in ["bytes 0-4999/30000", "bytes 5000-9999/*"] {
        let file = body.clone();
        let srv = scripted(move |_, _| {
            let mut r = Reply::ok(&file[..5000]);
            r.status = "206 Partial Content";
            r.content_range = Some(content_range.into());
            r
        });
        let (result, ranges, dir) = fresh(&srv);
        let err = result.unwrap_err();
        assert!(err.contains("206"), "{content_range}: {err}");
        assert_eq!(ranges, [""], "{content_range}");
        assert!(!dir.path().join("f.bin").exists());
    }
}

// ── Servers that do not let the download end ────────────────────────────────

/// [`scripted`] that stops answering after `limit` requests, so that a
/// download that would go on for ever fails its test instead of hanging it.
fn stubborn(limit: usize, reply: impl Fn(usize, &str) -> Reply + Send + 'static) -> Server {
    scripted(move |n, range| {
        assert!(n < limit, "more than {limit} requests");
        reply(n, range)
    })
}

/// A server that ignores `Range` and always answers with the whole file as
/// `bytes 0-N/*`. Asked for what follows the file, it sends the same range
/// again: that body is all it has, and the file is saved after two requests.
/// Nothing shows that the file is whole; it was saved before the overlap
/// verification, and each answer started the download over after it.
#[test]
fn a_server_that_ignores_range_and_names_no_size_ends_in_two_requests() {
    let body = pattern(30_000);
    let file = body.clone();
    let srv = stubborn(10, move |_, _| capped(&file, 0, 1_000_000, "*"));
    let (result, ranges, _dir) = fresh(&srv);
    assert_same(&result.unwrap(), &body);
    assert_eq!(ranges, ["", "bytes=30000-"]);
}

/// The same server when its second answer is not the first one again (it
/// starts at byte 0 and is shorter): nothing can be appended, and starting
/// over would write the shorter piece over what was downloaded. The download
/// ends there, with what it has.
#[test]
fn a_first_piece_that_cannot_be_continued_ends_in_an_error() {
    let body = pattern(30_000);
    let file = body.clone();
    let srv = stubborn(20, move |_, range| match start_of(range) {
        Some(_) => capped(&file, 0, 10_000, "*"),
        None => capped(&file, 0, 1_000_000, "*"),
    });
    let (result, ranges, dir) = fresh(&srv);
    let err = result.unwrap_err();
    assert!(err.contains("ignored the range request"), "{err}");
    assert_eq!(ranges, ["", "bytes=30000-"]);
    assert!(!dir.path().join("f.bin").exists());
    let part = std::fs::read(dir.path().join("f.bin.part")).unwrap();
    assert_same(&part, &body);
}

/// A server whose ETag is another one in every answer: each piece looks
/// like another version of the file, and the download starts over. It ends
/// in an error after the attempts, not in a loop.
#[test]
fn an_etag_that_changes_in_every_answer_ends_in_an_error() {
    let body = pattern(30_000);
    let file = body.clone();
    let srv = stubborn(20, move |n, range| {
        let mut r = capped(&file, start_of(range).unwrap_or(0), 5000, "*");
        r.etag = Some(format!("v{n}"));
        r
    });
    let (result, ranges, dir) = fresh(&srv);
    let err = result.unwrap_err();
    assert!(err.contains("start over"), "{err}");
    assert_eq!(ranges.len(), 8, "{ranges:?}");
    assert!(!dir.path().join("f.bin").exists());
}

/// A 416 that names a size other than what was downloaded, after every
/// first piece: the same.
#[test]
fn a_416_of_another_size_after_every_first_piece_ends_in_an_error() {
    let body = pattern(30_000);
    let file = body.clone();
    let srv = stubborn(20, move |_, range| match start_of(range) {
        Some(_) => {
            let mut r = Reply::ok(b"");
            r.status = "416 Range Not Satisfiable";
            r.content_range = Some("bytes */7".into());
            r
        }
        None => capped(&file, 0, 5000, "*"),
    });
    let (result, ranges, dir) = fresh(&srv);
    let err = result.unwrap_err();
    assert!(err.contains("start over"), "{err}");
    assert_eq!(ranges.len(), 8, "{ranges:?}");
    assert!(!dir.path().join("f.bin").exists());
}

/// An answer that names bytes after the `.part` (`bytes 50000-54999/*`) and
/// sends none of them before the connection closes is a failed attempt. It
/// was taken for the end, and the `.part` was given as the complete file.
#[test]
fn an_answer_that_names_bytes_and_sends_none_is_not_the_end() {
    let body = pattern(100_000);
    let file = body.clone();
    let srv = stubborn(10, move |_, range| {
        let start = start_of(range).unwrap();
        let mut r = capped(&file, start, 4096, "*");
        if start >= 50_000 {
            r.no_length = true;
            r.send = 0;
        }
        r
    });
    let (result, ranges, dir) = resume(&srv, &body[..50_000]);
    let err = result.unwrap_err();
    assert!(err.contains("Incomplete download"), "{err}");
    assert_eq!(
        ranges,
        [
            "bytes=45904-",
            "bytes=50000-",
            "bytes=50000-",
            "bytes=50000-"
        ]
    );
    assert!(!dir.path().join("f.bin").exists());
    let part = std::fs::read(dir.path().join("f.bin.part")).unwrap();
    assert_same(&part, &body[..50_000]);
}

/// An empty 206 whose `Content-Range` is not a range but names a size
/// (`bytes */100000`) is not the end of a `.part` of 50000 bytes.
#[test]
fn an_empty_206_that_names_another_size_is_not_the_end() {
    let body = pattern(100_000);
    let file = body.clone();
    let srv = stubborn(10, move |_, range| match start_of(range) {
        Some(s) if s < 50_000 => capped(&file[..50_000], s, 4096, "*"),
        Some(_) => {
            let mut r = Reply::ok(b"");
            r.status = "206 Partial Content";
            r.content_range = Some("bytes */100000".into());
            r
        }
        None => Reply::ok(&file),
    });
    let (result, ranges, _dir) = resume(&srv, &body[..50_000]);
    assert_same(&result.unwrap(), &body);
    assert_eq!(ranges, ["bytes=45904-", "bytes=50000-", ""]);
}

/// The request for what follows a complete `.part` is refused (a link that
/// works once, say): the error is not taken for the end. The download fails
/// with the status, and the `.part`, which has the whole file, is kept.
#[test]
fn an_error_to_the_request_after_the_end_keeps_the_part() {
    let body = pattern(50_000);
    let srv = capped_server_with(body.clone(), 4096, false, |_| {
        let mut r = Reply::ok(b"");
        r.status = "403 Forbidden";
        r
    });
    let (result, ranges, dir) = resume(&srv, &body);
    let err = result.unwrap_err();
    assert!(err.contains("403"), "{err}");
    assert_eq!(ranges, ["bytes=45904-", "bytes=50000-"]);
    assert!(!dir.path().join("f.bin").exists());
    let part = std::fs::read(dir.path().join("f.bin.part")).unwrap();
    assert_same(&part, &body);
}

/// That error has a code of its own and says all of it in its message: the
/// line that explained it was printed apart, and `--jsonl` and the quiet
/// mode showed only the status, as for any refused download.
#[test]
fn the_end_that_was_not_confirmed_has_its_own_error_code() {
    let body = pattern(50_000);
    let srv = capped_server_with(body.clone(), 4096, false, |_| {
        let mut r = Reply::ok(b"");
        r.status = "403 Forbidden";
        r
    });
    let dir = TempDir::new().unwrap();
    let out = dir.path().join("f.bin");
    std::fs::write(dir.path().join("f.bin.part"), &body).unwrap();
    let options = DownloadOptions {
        resume: true,
        retries: 3,
        quiet_mode: true,
        output_path: Some(out.to_string_lossy().into_owned()),
        ..Default::default()
    };
    let url = format!("{}/f.bin", srv.base);
    let e = kget::download_to_path(
        &url,
        ProxyConfig::default(),
        Optimizer::new(),
        options,
        None,
    )
    .unwrap_err();
    assert_eq!(
        kget::runner::error_code(e.as_ref(), false),
        ("end_not_confirmed".to_string(), false)
    );
    let text = e.to_string();
    assert!(text.contains("did not confirm the end"), "{text}");
    assert!(text.contains("50000 bytes"), "{text}");
    assert!(text.contains("403"), "{text}");
    // A link that works once: the `.part` may be whole, and nothing here
    // says that it is.
    assert!(text.contains("size or checksum"), "{text}");
    assert!(!text.contains("is complete"), "{text}");

    // A refusal of the download itself keeps the code of its status.
    let srv = scripted(|_, _| {
        let mut r = Reply::ok(b"");
        r.status = "403 Forbidden";
        r
    });
    let (result, _, _dir) = fresh(&srv);
    assert!(!result.unwrap_err().contains("confirm"));
}

/// A server that ignores `Range` and sends the first 5000 bytes of the file
/// as `bytes 0-4999/*`, whatever is asked. With a larger `.part` the download
/// started over, wrote that piece over the `.part`, got the same piece to the
/// next request and saved 5000 bytes as the whole file. It now fails, and the
/// `.part` is as it was.
#[test]
fn a_smaller_piece_from_byte_zero_never_replaces_a_larger_part() {
    let body = pattern(100_000);
    let file = body.clone();
    let srv = stubborn(10, move |_, _| capped(&file, 0, 5000, "*"));
    let (result, ranges, dir) = resume(&srv, &body[..50_000]);
    let err = result.unwrap_err();
    assert!(err.contains("ignored the range request"), "{err}");
    assert_eq!(ranges, ["bytes=45904-"]);
    assert!(!dir.path().join("f.bin").exists());
    let part = std::fs::read(dir.path().join("f.bin.part")).unwrap();
    assert_same(&part, &body[..50_000]);
}

/// That error is not one to try again: the same request gets the same
/// answer. `--jsonl` said `retryable: true`, and a program that obeys the
/// field would have asked for ever.
#[test]
fn a_server_that_cannot_continue_is_not_worth_another_try() {
    let body = pattern(100_000);
    let file = body.clone();
    let srv = stubborn(10, move |_, _| capped(&file, 0, 5000, "*"));
    let dir = TempDir::new().unwrap();
    let out = dir.path().join("f.bin");
    std::fs::write(dir.path().join("f.bin.part"), &body[..50_000]).unwrap();
    let options = DownloadOptions {
        resume: true,
        retries: 3,
        quiet_mode: true,
        output_path: Some(out.to_string_lossy().into_owned()),
        ..Default::default()
    };
    let e = kget::download_to_path(
        &format!("{}/f.bin", srv.base),
        ProxyConfig::default(),
        Optimizer::new(),
        options,
        None,
    )
    .unwrap_err();
    assert!(e.to_string().contains("ignored the range request"), "{e}");
    assert_eq!(
        kget::runner::error_code(e.as_ref(), false),
        ("error".to_string(), false)
    );
    // For the library too, with the message whole.
    let e = kget::KgetError::from(e);
    assert!(!e.is_retryable(&[403, 503]), "{e:?}");
    assert!(e.to_string().contains("ignored the range request"), "{e}");
}

/// `kget::builder()` took "the server did not confirm the end" for an error
/// to try again: the second attempt was refused at once, and whoever called
/// got a plain 403 without the explanation. It now ends at the first one.
#[test]
fn the_builder_does_not_retry_an_end_that_was_not_confirmed() {
    let body = pattern(50_000);
    let file = body.clone();
    let srv = scripted(move |_, range| match start_of(range) {
        Some(s) if s >= file.len() => {
            let mut r = Reply::ok(b"");
            r.status = "403 Forbidden";
            r
        }
        s => capped(&file, s.unwrap_or(0), file.len(), "*"),
    });
    let dir = TempDir::new().unwrap();
    let err = kget::builder(format!("{}/f.bin", srv.base))
        .output(dir.path().join("f.bin").to_string_lossy())
        .quiet(true)
        .download()
        .unwrap_err();
    let text = err.to_string();
    assert!(text.contains("did not confirm the end"), "{text}");
    assert!(text.contains("size or checksum"), "{text}");
    assert!(!err.is_retryable(&[403, 503]), "{err:?}");
    assert_eq!(*srv.ranges.lock().unwrap(), ["", "bytes=50000-"]);
    let part = std::fs::read(dir.path().join("f.bin.part")).unwrap();
    assert_same(&part, &body);
}
