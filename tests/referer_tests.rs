//! The synthesized origin `Referer`: across redirects, with a user header,
//! and turned off, for the simple and the turbo downloader.

mod common;

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use assert_cmd::Command;
use kget::config::OptimizationConfig;
use kget::{AdvancedDownloader, DownloadOptions, Optimizer, ProxyConfig};
use tempfile::TempDir;

const SIZE: usize = 5 * 1024 * 1024;

/// `Referer` of every request a server got.
type Seen = Arc<Mutex<Vec<Option<String>>>>;

/// Serve `SIZE` bytes with range support, or redirect everything to `target`.
fn serve(host: &str, target: Option<String>) -> (String, Seen) {
    common::isolate();
    let listener = TcpListener::bind((host, 0)).unwrap();
    let base = format!("http://{host}:{}", listener.local_addr().unwrap().port());
    let seen: Seen = Arc::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (log, target) = (log.clone(), target.clone());
            std::thread::spawn(move || answer(stream, target, log));
        }
    });
    (base, seen)
}

fn answer(mut stream: std::net::TcpStream, target: Option<String>, log: Seen) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut request = String::new();
    let _ = reader.read_line(&mut request);
    let (mut referer, mut range) = (None, None);
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            break;
        }
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        if name.eq_ignore_ascii_case("referer") {
            referer = Some(value.trim().to_string());
        } else if name.eq_ignore_ascii_case("range") {
            range = value.trim().strip_prefix("bytes=").map(str::to_string);
        }
    }
    log.lock().unwrap().push(referer);
    // A path-only target redirects within this server, once.
    let target = target.filter(|t| request.split(' ').nth(1) != Some(t));
    if let Some(target) = target {
        let _ = write!(
            stream,
            "HTTP/1.1 302 Found\r\nLocation: {target}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        return;
    }
    let span = range.as_deref().and_then(|r| {
        let (a, b) = r.split_once('-')?;
        Some((a.parse().ok()?, b.parse().map_or(SIZE, |b: usize| b + 1)))
    });
    let (status, start, end, extra) = match span {
        Some((s, e)) => (
            "206 Partial Content",
            s,
            e,
            format!("Content-Range: bytes {s}-{}/{SIZE}\r\n", e - 1),
        ),
        None => ("200 OK", 0, SIZE, String::new()),
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\n{extra}Connection: close\r\n\r\n",
        end - start
    );
    if !request.starts_with("HEAD") {
        let _ = stream.write_all(&vec![7u8; end - start]);
    }
}

/// A mirror that redirects to another host: (URL, mirror log, target log).
fn redirecting() -> (String, Seen, Seen) {
    let (b, b_seen) = serve("localhost", None);
    let (a, a_seen) = serve("127.0.0.1", Some(format!("{b}/file.bin")));
    (format!("{a}/dir/file.bin?token=1"), a_seen, b_seen)
}

fn download(url: &str, turbo: bool, auto_referer: bool, headers: &[(&str, &str)]) {
    let dir = TempDir::new().unwrap();
    let out = dir.path().join("file.bin").to_string_lossy().into_owned();
    let optimizer = Optimizer::from_config(OptimizationConfig {
        auto_referer,
        max_connections: 2,
        ..Default::default()
    });
    let headers: Vec<(String, String)> = headers
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    if turbo {
        let mut dl = AdvancedDownloader::new(
            url.to_string(),
            out.clone(),
            true,
            ProxyConfig::default(),
            optimizer,
        )
        .unwrap();
        dl.set_extra_headers(headers);
        dl.download().unwrap();
    } else {
        let options = DownloadOptions {
            quiet_mode: true,
            output_path: Some(out.clone()),
            extra_headers: headers,
            ..Default::default()
        };
        kget::download_to_path(url, ProxyConfig::default(), optimizer, options, None).unwrap();
    }
    assert_eq!(std::fs::metadata(out).unwrap().len(), SIZE as u64);
}

fn all(seen: &Seen, want: Option<&str>) {
    let seen = seen.lock().unwrap();
    assert!(!seen.is_empty());
    assert!(
        seen.iter().all(|r| r.as_deref() == want),
        "expected {want:?}, got {seen:?}"
    );
}

fn origin(url: &str) -> String {
    format!("{}/", url.split("/dir/").next().unwrap())
}

#[test]
fn redirect_to_another_host() {
    for turbo in [false, true] {
        let (url, mirror, target) = redirecting();
        download(&url, turbo, true, &[]);
        all(&mirror, Some(&origin(&url)));
        // The mirror's origin, never its path or `?token=1` (KGE-121).
        all(&target, Some(&origin(&url)));
    }
}

#[test]
fn redirect_with_a_user_referer() {
    for turbo in [false, true] {
        let (url, mirror, target) = redirecting();
        let page = "http://mine.example/page?token=2";
        download(&url, turbo, true, &[("referer", page)]);
        all(&mirror, Some(page));
        // Another host gets only its origin (KGE-121).
        all(&target, Some("http://mine.example/"));

        // An https page is not named to another plain http host.
        let (url, mirror, target) = redirecting();
        let page = "https://mine.example/page";
        download(&url, turbo, true, &[("referer", page)]);
        all(&mirror, Some(page));
        all(&target, None);
    }
}

#[test]
fn redirect_within_a_host_keeps_the_referer() {
    for turbo in [false, true] {
        for (headers, want) in [
            (&[][..], None),
            (
                &[("Referer", "https://mine.example/page")][..],
                Some("https://mine.example/page"),
            ),
        ] {
            let (base, seen) = serve("127.0.0.1", Some("/file.bin".into()));
            let url = format!("{base}/dir/file.bin?token=1");
            download(&url, turbo, true, headers);
            all(&seen, Some(want.unwrap_or(&origin(&url))));
        }
    }
}

#[test]
fn a_redirect_loop_between_hosts_ends_with_an_error() {
    let a = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = a.local_addr().unwrap().port();
    let (b, _) = serve("127.0.0.1", Some(format!("http://127.0.0.1:{port}/x")));
    std::thread::spawn(move || {
        for stream in a.incoming().flatten() {
            answer(stream, Some(format!("{b}/x")), Seen::default());
        }
    });
    let err = kget::builder(format!("http://127.0.0.1:{port}/x")).download_to_bytes();
    assert!(err.unwrap_err().to_string().contains("302"));
}

/// The builder uses the same client for the checksum file.
#[test]
fn a_checksum_file_on_another_host_is_still_followed() {
    let (sums, sums_seen) = serve("localhost", None);
    let (mirror, _) = serve("127.0.0.1", Some(format!("{sums}/x.sha256")));
    let (file, _) = serve("127.0.0.1", None);
    let dir = TempDir::new().unwrap();
    // The answer is not a checksum list, so the download itself may fail.
    let _ = kget::builder(format!("{file}/x"))
        .output(dir.path().join("x").to_string_lossy())
        .verify_from(format!("{mirror}/x.sha256"))
        .download();
    all(&sums_seen, None);
}

#[test]
fn turned_off_sends_no_referer() {
    for turbo in [false, true] {
        let (url, mirror, target) = redirecting();
        download(&url, turbo, false, &[]);
        all(&mirror, None);
        all(&target, None);
    }
}

fn kget(config_dir: &std::path::Path) -> Command {
    let mut cmd = Command::from_std(common::command());
    cmd.env("KGET_CONFIG_DIR", config_dir);
    cmd.env("KGET_KEYCHAIN", "off");
    cmd
}

#[test]
fn flag_and_config_setting_reach_single_and_batch_downloads() {
    let (base, seen) = serve("127.0.0.1", None);
    let want = format!("{base}/");
    let dir = TempDir::new().unwrap();
    let list = dir.path().join("list.txt");
    std::fs::write(&list, format!("{base}/b.bin\n")).unwrap();
    let out = dir.path().join("out");
    std::fs::create_dir(&out).unwrap();
    let out_arg = format!("{}/", out.display());
    let url = format!("{base}/a.bin");

    let run = |args: &[&str], expected: Option<&str>| {
        seen.lock().unwrap().clear();
        kget(dir.path())
            .args(["-q", "-O", &out_arg])
            .args(args)
            .assert()
            .success();
        all(&seen, expected);
    };
    let batch = list.to_str().unwrap();
    run(&[&url], Some(&want));
    run(&["--no-auto-referer", &url], None);
    run(&["--no-auto-referer", "-a", &url], None);
    run(&["--no-auto-referer", "--batch", batch], None);

    std::fs::write(
        dir.path().join("config.json"),
        r#"{"optimization":{"auto_referer":false}}"#,
    )
    .unwrap();
    run(&[&url], None);
    run(&["-a", &url], None);
    run(&["--batch", batch], None);
}

#[test]
fn old_configurations_keep_the_referer_on() {
    let config: OptimizationConfig = serde_json::from_str(r#"{"max_connections":2}"#).unwrap();
    assert!(config.auto_referer);
}
