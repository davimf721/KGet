//! Two KGet on the same video, to the same folder: the second one is refused
//! before yt-dlp is started, and the first one ends with the right file. They
//! used to go on: both yt-dlp wrote to the same `.part`, and the first KGet
//! ended well with a file that was too long.
//!
//! The yt-dlp here is a program of this test: it downloads nothing.

mod common;

use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use tempfile::TempDir;

/// What the yt-dlp of the test writes: 30 pieces of this size, one every
/// tenth of a second.
const PIECE: usize = 1000;
const WHOLE: u64 = 30 * PIECE as u64;

/// It adds a line to `started` in the folder each time it runs. A link with
/// `live` is a live stream: it says so, and records to a file with its own
/// name. A link with `old` is read by a yt-dlp that does not say whether the
/// video is live. Any other goes to `film.mp4`, continuing `film.mp4.part`
/// as yt-dlp does; asked for the audio alone, to `film.m4a`.
const FAKE: &str = r#"
use std::io::Write;
use std::path::Path;

fn add(file: &Path, bytes: &[u8]) {
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(file).unwrap();
    f.write_all(bytes).unwrap();
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out = args.iter().position(|a| a == "-o").map(|i| args[i + 1].clone()).unwrap();
    let dir = Path::new(&out).parent().unwrap().to_path_buf();
    let url = args.last().unwrap();
    add(&dir.join("started"), b"x\n");
    let live = url.contains("live");
    if !url.contains("old") {
        println!("KGETLIVE {}", if live { "True" } else { "NA" });
    }
    let audio = args.iter().position(|a| a == "-f").is_some_and(|i| args[i + 1].starts_with("bestaudio"));
    let name = if live {
        format!("live-{}.mp4", std::process::id())
    } else if audio {
        "film.m4a".to_string()
    } else {
        "film.mp4".to_string()
    };
    let part = dir.join(format!("{name}.part"));
    for _ in 0..30 {
        add(&part, &[b'v'; 1000]);
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let done = dir.join(&name);
    std::fs::rename(&part, &done).unwrap();
    println!("KGETSAVED {}", done.display());
}
"#;

fn fake_ytdlp() -> &'static Path {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT.get_or_init(|| {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("fake-ytdlp-lock");
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("fake.rs");
        std::fs::write(&source, FAKE).unwrap();
        let binary = dir.join(format!("yt-dlp{}", std::env::consts::EXE_SUFFIX));
        let built = std::process::Command::new("rustc")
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

fn kget(link: &str, dir: &Path) -> std::process::Command {
    let mut cmd = common::command();
    cmd.arg(link)
        .arg("--jsonl")
        .arg("-O")
        .arg(dir)
        .env("KGET_YTDLP_PATH", fake_ytdlp())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn lock_files(dir: &Path) -> Vec<String> {
    let mut locks = names(dir);
    locks.retain(|n| n.ends_with(".kget-lock"));
    locks
}

fn starts(dir: &Path) -> usize {
    std::fs::read_to_string(dir.join("started"))
        .map(|s| s.lines().count())
        .unwrap_or(0)
}

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let since = Instant::now();
    while !done() {
        assert!(since.elapsed() < Duration::from_secs(30), "waiting: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A `kget` that is downloading `link` to `dir`: its yt-dlp has begun to
/// write.
fn downloading(link: &str, dir: &Path, part: impl Fn(&str) -> bool) -> Child {
    let first = kget(link, dir).spawn().unwrap();
    wait_for("the .part of the first one", || {
        names(dir).iter().any(|n| part(n))
    });
    first
}

#[cfg(unix)]
fn file_number(path: &Path) -> u64 {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path).unwrap().ino()
}

#[cfg(not(unix))]
fn file_number(_: &Path) -> u64 {
    0
}

/// The second `kget` ends at once with `destination_in_use`: no yt-dlp is
/// started for it and the `.part` of the first one stays the same file. The
/// first one ends with the whole video, and no lock file is left. Also with a
/// yt-dlp that does not say whether the video is live: the lock stays.
#[test]
fn a_second_kget_on_the_same_video_is_refused_at_once() {
    for (link, again) in [
        (
            "https://vimeo.com/123?h=abc",
            "HTTPS://me:pw@Vimeo.com/123?h=abc#t=5",
        ),
        ("https://vimeo.com/old-7", "https://vimeo.com/old-7"),
    ] {
        let dir = TempDir::new().unwrap();
        let dir = dir.path();
        let part = dir.join("film.mp4.part");
        let mut first = downloading(link, dir, |n| n == "film.mp4.part");
        let number = file_number(&part);

        // The lock file: a hash in its name, the number of the process in it.
        let locks = lock_files(dir);
        assert_eq!(locks.len(), 1, "{:?}", names(dir));
        let hash = locks[0]
            .strip_prefix(".kget-video-")
            .and_then(|rest| rest.strip_suffix(".kget-lock"))
            .unwrap_or_else(|| panic!("{locks:?}"));
        assert!(
            hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
            "{locks:?}"
        );
        let holder = std::fs::read_to_string(dir.join(&locks[0])).unwrap();
        assert_eq!(holder.trim(), first.id().to_string());

        // From inside the folder, which is then `.`: the same folder, and
        // the message names it whole.
        let second = kget(again, Path::new("."))
            .current_dir(dir)
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&second.stdout);
        assert!(!second.status.success(), "{link}: {out}");
        assert!(!out.contains("this video to: ."), "{out}");
        assert!(out.contains(r#""code":"destination_in_use""#), "{out}");
        assert!(out.contains("this video to"), "{out}");
        assert!(out.contains(&format!("(process {})", first.id())), "{out}");
        assert!(!out.contains("kget-video-"), "{out}");
        // While the first one was still downloading, and without a yt-dlp.
        assert!(first.try_wait().unwrap().is_none(), "{link}");
        assert_eq!(starts(dir), 1, "{link}");
        assert_eq!(file_number(&part), number, "{link}");
        assert_eq!(lock_files(dir), locks, "{link}");

        let status = first.wait().unwrap();
        assert!(status.success(), "{link}: {status:?}");
        assert_eq!(names(dir), ["film.mp4", "started"], "{link}");
        let len = std::fs::metadata(dir.join("film.mp4")).unwrap().len();
        assert_eq!(len, WHOLE, "{link}");
        assert_eq!(starts(dir), 1, "{link}");
    }
}

/// The video and its audio alone, at the same time, to the same folder: two
/// files, and neither is refused. Another resolution is the same file as the
/// video, and is refused.
#[test]
fn the_video_and_its_audio_alone_are_two_downloads() {
    let dir = TempDir::new().unwrap();
    let dir = dir.path();
    let link = "https://vimeo.com/123";
    let mut video = downloading(link, dir, |n| n == "film.mp4.part");

    let smaller = kget(link, dir)
        .args(["--quality", "360p"])
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&smaller.stdout);
    assert!(out.contains(r#""code":"destination_in_use""#), "{out}");
    assert_eq!(starts(dir), 1);

    let audio = kget(link, dir)
        .args(["--quality", "audio"])
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&audio.stdout);
    assert!(audio.status.success(), "{out}");
    assert!(video.wait().unwrap().success());

    assert_eq!(names(dir), ["film.m4a", "film.mp4", "started"]);
    for name in ["film.m4a", "film.mp4"] {
        assert_eq!(std::fs::metadata(dir.join(name)).unwrap().len(), WHOLE);
    }
    assert_eq!(starts(dir), 2);
}

/// Two recordings of the same live stream to the same folder are two files,
/// as before: once yt-dlp says the video is live, the lock is let go.
#[test]
fn two_recordings_of_a_live_stream_are_not_refused() {
    let dir = TempDir::new().unwrap();
    let dir = dir.path();
    let link = "https://vimeo.com/live-1";
    let first = downloading(link, dir, |n| n.starts_with("live-"));
    wait_for("the lock of a live recording to be let go", || {
        lock_files(dir).is_empty()
    });

    let second = kget(link, dir).output().unwrap();
    let out = String::from_utf8_lossy(&second.stdout);
    assert!(second.status.success(), "{out}");
    let first = first.wait_with_output().unwrap();
    assert!(first.status.success(), "{first:?}");

    assert_eq!(starts(dir), 2);
    let names = names(dir);
    assert_eq!(names.len(), 3, "{names:?}");
    for name in names.iter().filter(|n| n.as_str() != "started") {
        assert!(
            name.starts_with("live-") && name.ends_with(".mp4"),
            "{names:?}"
        );
        assert_eq!(std::fs::metadata(dir.join(name)).unwrap().len(), WHOLE);
    }
}

#[cfg(unix)]
fn signal(child: &Child, name: &str) {
    let sent = std::process::Command::new("kill")
        .arg(format!("-{name}"))
        .arg(child.id().to_string())
        .status()
        .unwrap();
    assert!(sent.success());
}

/// Ctrl+C lets the lock go and deletes its file.
#[cfg(unix)]
#[test]
fn a_stopped_video_download_leaves_no_lock_file() {
    let dir = TempDir::new().unwrap();
    let dir = dir.path();
    let mut first = downloading("https://vimeo.com/123", dir, |n| n == "film.mp4.part");
    assert_eq!(lock_files(dir).len(), 1);
    signal(&first, "INT");
    assert!(!first.wait().unwrap().success());
    assert_eq!(lock_files(dir), Vec::<String>::new(), "{:?}", names(dir));
}

/// A `kget` that was killed leaves its lock file, which locks nothing: the
/// next download of the video goes on, and deletes it at the end.
#[cfg(unix)]
#[test]
fn the_lock_file_of_a_killed_kget_does_not_stop_the_next_one() {
    let dir = TempDir::new().unwrap();
    let dir = dir.path();
    let link = "https://vimeo.com/123";
    let mut first = downloading(link, dir, |n| n == "film.mp4.part");
    signal(&first, "KILL");
    first.wait().unwrap();
    assert_eq!(lock_files(dir).len(), 1, "{:?}", names(dir));
    // The yt-dlp of the killed one is not stopped by anybody: it ends.
    wait_for("the yt-dlp left behind", || dir.join("film.mp4").exists());

    let next = kget(link, dir).output().unwrap();
    let out = String::from_utf8_lossy(&next.stdout);
    assert!(next.status.success(), "{out}");
    assert_eq!(lock_files(dir), Vec::<String>::new(), "{:?}", names(dir));
}
