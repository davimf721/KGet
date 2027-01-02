//! HLS streams (`.m3u8` links), which KGet downloads with yt-dlp.
//!
//! What KGet asks of yt-dlp is checked with a fake one, everywhere. What comes
//! of it is checked with the real yt-dlp and ffmpeg, where they are installed
//! (`KGET_LIVE_TEST_REQUIRED`: a skip is a failure). Everything is served on
//! the loopback.

mod common;

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, OnceLock};
use tempfile::TempDir;

const SECRET: &str = "Bearer it's-a-secret";

// ── The server ───────────────────────────────────────────────────────────────

/// Answers by the last part of the path and the folder before it. It takes the
/// requests for a proxy too, so `http://video.invalid/…` works through it.
#[derive(Clone, Default)]
struct Server {
    /// `segment.ts` of each folder; the others get the one of `a`
    videos: Arc<BTreeMap<&'static str, Vec<u8>>>,
    /// The request lines
    asked: Arc<Mutex<Vec<String>>>,
}

impl Server {
    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }

    /// Serve on a port of its own. With `socks`, each connection starts with
    /// the handshake of a SOCKS5 proxy, whatever host it asks for.
    fn listen(&self, socks: bool) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = self.clone();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let server = server.clone();
                std::thread::spawn(move || {
                    if socks && socks_handshake(&mut stream).is_err() {
                        return;
                    }
                    let _ = server.answer(stream);
                });
            }
        });
        port
    }

    fn answer(&self, mut stream: TcpStream) -> std::io::Result<()> {
        let mut reader = BufReader::new(stream.try_clone()?);
        loop {
            let mut request = String::new();
            if reader.read_line(&mut request)? == 0 {
                return Ok(());
            }
            let mut headers = String::new();
            while reader.read_line(&mut headers)? > 2 {}
            self.asked.lock().unwrap().push(request.trim().to_string());
            let path = request.split(' ').nth(1).unwrap_or("");
            let mut parts = path.rsplit('/');
            let (file, folder) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));

            let end = "#EXT-X-ENDLIST\n";
            let list = |rest: &str| {
                format!(
                    "#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXTINF:1.0,\nsegment.ts\n\
                     #EXT-X-DISCONTINUITY\n#EXTINF:1.0,\n{rest}"
                )
            };
            let allowed = folder != "locked"
                || headers
                    .lines()
                    .any(|h| h.eq_ignore_ascii_case(&format!("Authorization: {SECRET}")));
            let (status, body) = match (file, folder) {
                _ if !allowed => ("403 Forbidden", Vec::new()),
                ("index.m3u8", "gap") => ("200 OK", list(&format!("missing.ts\n{end}")).into()),
                ("index.m3u8", "live") => ("200 OK", list("segment.ts\n").into()),
                ("index.m3u8", _) => ("200 OK", list(&format!("segment.ts\n{end}")).into()),
                ("segment.ts", _) => {
                    let video = self.videos.get(folder).or(self.videos.get("a"));
                    ("200 OK", video.cloned().unwrap_or_default())
                }
                _ => ("404 Not Found", Vec::new()),
            };
            let kind = if file.ends_with(".m3u8") {
                "application/vnd.apple.mpegurl"
            } else {
                "video/mp2t"
            };
            write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\r\n",
                body.len()
            )?;
            if !request.starts_with("HEAD") {
                stream.write_all(&body)?;
            }
        }
    }
}

fn socks_handshake(stream: &mut TcpStream) -> std::io::Result<()> {
    let mut read = |n: usize| {
        let mut buf = vec![0; n];
        stream.read_exact(&mut buf).map(|()| buf)
    };
    let methods = read(2)?[1];
    read(methods.into())?;
    stream.write_all(&[5, 0])?;
    let mut read = |n: usize| {
        let mut buf = vec![0; n];
        stream.read_exact(&mut buf).map(|()| buf)
    };
    let address = match read(4)?[3] {
        1 => 4,
        4 => 16,
        _ => read(1)?[0].into(),
    };
    read(address + 2)?;
    stream.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0])
}

// ── kget ─────────────────────────────────────────────────────────────────────

/// Run `kget <args> -O <dir>`; returns whether it succeeded, and its output.
fn kget(ytdlp: &Path, dir: &Path, args: &[&str]) -> (bool, String) {
    let out = common::command()
        .env("KGET_YTDLP_PATH", ytdlp)
        .env("KGET_FAKE_DIR", dir)
        .args(args)
        .arg("-O")
        .arg(dir)
        .output()
        .unwrap();
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    let text = text(&out.stdout) + &text(&out.stderr);
    (out.status.success(), text)
}

/// The files of `dir` with their content, by name.
fn files(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|f| f.unwrap().path())
        .map(|p| {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            (name, std::fs::read(&p).unwrap())
        })
        .collect()
}

// ── With a fake yt-dlp ───────────────────────────────────────────────────────

/// Leaves its arguments, one per line, and its standard input in
/// `KGET_FAKE_DIR`, and says that it saved the first of them.
const FAKE: &str = r#"
use std::io::Read;

fn main() {
    let dir = std::path::PathBuf::from(std::env::var_os("KGET_FAKE_DIR").unwrap());
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::fs::write(dir.join("args"), args.join("\n")).unwrap();
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input).unwrap();
    std::fs::write(dir.join("stdin"), input).unwrap();
    println!("KGETSAVED {}", dir.join("args").display());
}
"#;

fn fake_ytdlp() -> &'static Path {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT.get_or_init(|| {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("fake-ytdlp-hls");
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("fake.rs");
        std::fs::write(&source, FAKE).unwrap();
        let binary = dir.join(format!("yt-dlp{}", std::env::consts::EXE_SUFFIX));
        let built = Command::new("rustc")
            .arg("--edition=2024")
            .arg(&source)
            .arg("-o")
            .arg(&binary)
            .output()
            .unwrap();
        assert!(
            built.status.success(),
            "{}",
            String::from_utf8_lossy(&built.stderr)
        );
        binary
    })
}

/// The arguments and the standard input that yt-dlp gets.
fn asked_of_ytdlp(args: &[&str]) -> (Vec<String>, String) {
    let dir = TempDir::new().unwrap();
    let (ok, text) = kget(fake_ytdlp(), dir.path(), args);
    assert!(ok, "{text}");
    let read = |name: &str| std::fs::read_to_string(dir.path().join(name)).unwrap();
    (
        read("args").lines().map(String::from).collect(),
        read("stdin"),
    )
}

fn template(args: &[String]) -> &str {
    &args[args.iter().position(|a| a == "-o").unwrap() + 1]
}

#[test]
fn an_hls_stream_has_its_own_name_and_no_gaps() {
    const STRICT: &str = "--abort-on-unavailable-fragments";
    let (a, input) = asked_of_ytdlp(&["https://video.invalid/a/index.m3u8"]);
    let (b, _) = asked_of_ytdlp(&["https://video.invalid/b/index.m3u8"]);
    assert!(a.iter().any(|x| x == STRICT), "{a:?}");
    let name = |args: &[String]| {
        template(args)
            .rsplit(['/', '\\'])
            .next()
            .unwrap()
            .to_string()
    };
    assert_ne!(name(&a), name(&b));
    // Nothing private: no configuration, and nothing to read.
    assert!(!a.iter().any(|x| x == "--config-locations"), "{a:?}");
    assert_eq!(input, "");

    let (video, _) = asked_of_ytdlp(&["https://www.youtube.com/watch?v=aaaaaaaaaaa"]);
    assert!(!video.iter().any(|x| x == STRICT), "{video:?}");
    assert!(template(&video).ends_with("%(kget_name,title)s.%(ext)s"));
}

/// Headers and the proxy, with its password, reach yt-dlp; but not in its
/// command line, which every program of the computer can read.
#[test]
fn headers_and_proxy_are_not_in_the_command_line() {
    let header = format!("Authorization: {SECRET}");
    for url in [
        "https://video.invalid/a/index.m3u8",
        "https://www.youtube.com/watch?v=aaaaaaaaaaa",
    ] {
        let (args, input) = asked_of_ytdlp(&[
            url,
            "-H",
            &header,
            "--proxy",
            "http://127.0.0.1:9",
            "--proxy-user",
            "me",
            "--proxy-pass",
            "pa ss",
        ]);
        let at = args.iter().position(|a| a == "--config-locations").unwrap();
        assert_eq!(args[at + 1], "-");
        for secret in ["Authorization", "secret", "127.0.0.1", "pa ss", "pa%20ss"] {
            assert!(
                !args.iter().any(|a| a.contains(secret)),
                "{secret}: {args:?}"
            );
        }
        assert_eq!(
            input,
            "--proxy 'http://me:pa%20ss@127.0.0.1:9/'\n\
             --add-headers 'Authorization:Bearer it'\"'\"'s-a-secret'\n"
        );
        // ffmpeg knows this proxy: a live stream can go through it.
        assert!(!args.iter().any(|a| a == "--match-filters"), "{args:?}");
    }
}

#[test]
fn an_m3u8_link_can_be_saved_as_a_file() {
    let server = Server::default();
    let url = format!("http://127.0.0.1:{}/a/index.m3u8", server.listen(false));
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("channels.m3u8");
    let out = common::command()
        .env("KGET_YTDLP_PATH", dir.path().join("none"))
        .args(["--http", &url, "-O"])
        .arg(&file)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let list = std::fs::read_to_string(&file).unwrap();
    assert!(
        list.starts_with("#EXTM3U\n") && list.ends_with("#EXT-X-ENDLIST\n"),
        "{list}"
    );
    assert!(!server.asked().iter().any(|r| r.contains("segment")));

    let both = common::command().args(["--http", "--ytdlp", &url]).output();
    assert_eq!(both.unwrap().status.code(), Some(2));
}

// ── With the real yt-dlp and ffmpeg ──────────────────────────────────────────

struct Real {
    ytdlp: PathBuf,
    server: Server,
    port: u16,
}

/// A server with two videos, or `None` where the programs are not installed.
fn real() -> Option<Real> {
    let installed = |name: &str| {
        let name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
        std::env::split_paths(&std::env::var_os("PATH")?)
            .map(|dir| dir.join(&name))
            .find(|file| file.is_file())
    };
    let (Some(ytdlp), Some(ffmpeg)) = (installed("yt-dlp"), installed("ffmpeg")) else {
        assert!(
            std::env::var_os("KGET_LIVE_TEST_REQUIRED").is_none(),
            "yt-dlp and ffmpeg are not both installed"
        );
        eprintln!("skipped: yt-dlp and ffmpeg are not both installed");
        return None;
    };
    let scratch = TempDir::new().unwrap();
    let video = |source: &str| {
        let file = scratch.path().join(format!("{source}.ts"));
        let made = common::isolated(&ffmpeg)
            .args(["-v", "error", "-f", "lavfi", "-i"])
            .arg(format!("{source}=duration=1:size=160x120:rate=10"))
            .args(["-f", "mpegts"])
            .arg(&file)
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
        std::fs::read(&file).unwrap()
    };
    let server = Server {
        videos: Arc::new([("a", video("testsrc")), ("b", video("smptebars"))].into()),
        ..Default::default()
    };
    let port = server.listen(false);
    Some(Real {
        ytdlp,
        server,
        port,
    })
}

impl Real {
    fn kget(&self, dir: &Path, folder: &str, args: &[&str]) -> (bool, String) {
        let url = format!("http://127.0.0.1:{}/{folder}/index.m3u8", self.port);
        kget(&self.ytdlp, dir, &[&[url.as_str()], args].concat())
    }
}

/// Two streams with the same playlist name, in one folder: the second was
/// taken for the first, or continued the `.part` that the first had left.
#[test]
fn two_streams_with_one_playlist_name_are_not_mixed() {
    let Some(real) = real() else { return };
    let (alone, both, after_gap) = (
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
    );
    let good = |dir: &TempDir, folder: &str| {
        let (ok, text) = real.kget(dir.path(), folder, &[]);
        assert!(ok, "{folder}: {text}");
    };
    good(&alone, "b");
    let alone = files(alone.path());
    let (name, b) = alone.iter().next().unwrap();
    assert!(alone.len() == 1 && !b.is_empty(), "{:?}", alone.keys());

    good(&both, "a");
    good(&both, "b");
    let both = files(both.path());
    assert_eq!(both.len(), 2, "{:?}", both.keys());
    assert!(both[name] == *b, "b is not the video it is alone");
    assert!(both.iter().any(|(n, v)| n != name && v != b));

    // A missing segment is an error, and its `.part` is not continued by b.
    let (ok, text) = real.kget(after_gap.path(), "gap", &[]);
    assert!(!ok, "{text}");
    let left = files(after_gap.path());
    assert!(
        !left.is_empty() && !left.keys().any(|n| n.ends_with(".mp4")),
        "{:?}",
        left.keys()
    );
    good(&after_gap, "b");
    assert!(
        files(after_gap.path())[name] == *b,
        "b has a part of another video"
    );
}

#[test]
fn a_header_opens_a_stream_that_needs_it() {
    let Some(real) = real() else { return };
    let dir = TempDir::new().unwrap();
    let (ok, text) = real.kget(dir.path(), "locked", &[]);
    assert!(!ok && text.contains("403"), "{text}");
    let header = format!("Authorization: {SECRET}");
    let (ok, text) = real.kget(dir.path(), "locked", &["-H", &header]);
    assert!(ok, "{text}");
    assert!(!text.contains("secret"), "{text}");
}

/// Every request goes through the proxy, or there is none.
#[test]
fn a_stream_never_goes_around_the_proxy() {
    let Some(real) = real() else { return };
    let dir = TempDir::new().unwrap();

    let proxy = format!("http://127.0.0.1:{}", real.port);
    let through = "http://video.invalid/a/index.m3u8";
    let (ok, text) = kget(&real.ytdlp, dir.path(), &[through, "--proxy", &proxy]);
    assert!(ok, "{text}");
    let segment = "GET http://video.invalid/a/segment.ts HTTP/1.1".to_string();
    assert!(
        real.server.asked().contains(&segment),
        "{:?}",
        real.server.asked()
    );

    // A proxy that does not answer.
    let before = real.server.asked().len();
    let closed = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let (ok, text) = real.kget(dir.path(), "b", &["--proxy", &format!("http://{closed}")]);
    assert!(!ok, "{text}");
    assert_eq!(real.server.asked().len(), before, "connected directly");
}

/// yt-dlp records live streams with ffmpeg, which connects directly when the
/// proxy is not an `http://` one.
#[test]
fn a_live_stream_is_refused_when_ffmpeg_would_ignore_the_proxy() {
    let Some(real) = real() else { return };
    let dir = TempDir::new().unwrap();
    let behind = Server {
        asked: Default::default(),
        ..real.server.clone()
    };
    let proxy = format!("socks5://127.0.0.1:{}", behind.listen(true));

    let (ok, text) = real.kget(dir.path(), "live", &["--proxy", &proxy]);
    assert!(!ok && text.contains("http:// proxy"), "{text}");
    assert!(!behind.asked().is_empty(), "the proxy was not used: {text}");
    assert_eq!(files(dir.path()).len(), 0);

    // One that ends needs no ffmpeg to connect.
    let (ok, text) = real.kget(dir.path(), "a", &["--proxy", &proxy]);
    assert!(ok, "{text}");
    assert_eq!(
        real.server.asked(),
        Vec::<String>::new(),
        "connected directly"
    );
}
