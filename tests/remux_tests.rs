//! `--remux` against a fake ffmpeg (set through `KGET_FFMPEG_PATH`), so the
//! file handling is tested without ffmpeg. One test needs what only the real
//! ffmpeg knows (which tracks a container takes) and runs where it is
//! installed.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command as Std;
use std::sync::OnceLock;

use assert_cmd::Command;
use predicates::prelude::*;
use tempfile::TempDir;

/// Writes `remuxed` to its last argument. `FAKE_MODE`: `fail` writes more
/// error output than a pipe holds, then exits 1 after a partial file;
/// `race` creates `FAKE_CREATE` while "running"; `slow` writes a partial
/// file, creates `FAKE_STARTED` and then takes a minute.
const FAKE: &str = r#"
use std::io::Write;
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Ok(log) = std::env::var("FAKE_LOG") {
        std::fs::write(log, args.join("\n")).unwrap();
    }
    let output = args.last().unwrap();
    match std::env::var("FAKE_MODE").as_deref() {
        Ok("fail") => {
            std::fs::write(output, "partial").unwrap();
            for _ in 0..20_000 {
                eprintln!("non monotonically increasing dts to muxer");
            }
            std::io::stderr().write_all(b"Invalid data found: boom\n").unwrap();
            std::process::exit(1);
        }
        Ok("race") => std::fs::write(std::env::var("FAKE_CREATE").unwrap(), "theirs").unwrap(),
        Ok("slow") => {
            std::fs::write(output, "partial").unwrap();
            std::fs::write(std::env::var("FAKE_STARTED").unwrap(), "").unwrap();
            std::thread::sleep(std::time::Duration::from_secs(60));
        }
        _ => {}
    }
    std::fs::write(output, "remuxed").unwrap();
}
"#;

fn fake_ffmpeg() -> &'static Path {
    static FAKE_BIN: OnceLock<PathBuf> = OnceLock::new();
    FAKE_BIN.get_or_init(|| {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("fake-ffmpeg");
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("fake.rs");
        std::fs::write(&source, FAKE).unwrap();
        let binary = dir.join(format!("ffmpeg{}", std::env::consts::EXE_SUFFIX));
        let status = Std::new("rustc")
            .arg("--edition=2021")
            .arg(&source)
            .arg("-o")
            .arg(&binary)
            .status()
            .unwrap();
        assert!(status.success());
        binary
    })
}

/// `kget --remux <format>` run inside `dir` with `ffmpeg`.
fn remux_with(dir: &TempDir, ffmpeg: &Path, format: &str) -> Command {
    let mut cmd = Command::from_std(common::command());
    cmd.env("KGET_CONFIG_DIR", dir.path().join("config"))
        .env("KGET_FFMPEG_PATH", ffmpeg)
        .current_dir(dir.path())
        .args(["--remux", format]);
    cmd
}

/// `kget --remux mp4` run inside `dir`, with the fake ffmpeg.
fn remux(dir: &TempDir) -> Command {
    remux_with(dir, fake_ffmpeg(), "mp4")
}

/// The ffmpeg of this computer, if it has one.
fn real_ffmpeg() -> Option<PathBuf> {
    let name = format!("ffmpeg{}", std::env::consts::EXE_SUFFIX);
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(&name))
        .find(|p| p.is_file())
}

fn read(dir: &TempDir, name: &str) -> String {
    std::fs::read_to_string(dir.path().join(name)).unwrap()
}

fn files(dir: &TempDir) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n != "config")
        .collect();
    names.sort();
    names
}

fn with_input(name: &str) -> TempDir {
    let dir = TempDir::new().unwrap();
    std::fs::write(dir.path().join(name), "source").unwrap();
    dir
}

#[test]
fn writes_the_output_and_keeps_every_track() {
    let dir = with_input("v.ts");
    let log = dir.path().join("args.log");
    remux(&dir)
        .env("FAKE_LOG", &log)
        .arg("v.ts")
        .assert()
        .success();
    assert_eq!(read(&dir, "v.mp4"), "remuxed");
    let args = read(&dir, "args.log");
    assert!(args.starts_with("-nostdin\n-y\n-i\n"), "{args}");
    // Every track, less the data tracks.
    assert!(args.contains("\n-map\n0\n-map\n-0:d\n-c\ncopy\n"), "{args}");
    assert!(args.ends_with("output.mp4"), "{args}");
    assert_eq!(files(&dir), ["args.log", "v.mp4", "v.ts"]);
}

#[test]
fn refuses_to_overwrite_its_input() {
    let dir = with_input("video.mp4");
    let same_file = |args: &[&str]| {
        remux(&dir)
            .args(args)
            .assert()
            .failure()
            .stderr(predicate::str::contains("same file"));
        assert_eq!(read(&dir, "video.mp4"), "source");
    };
    same_file(&["video.mp4"]);
    same_file(&["--no-clobber", "video.mp4"]);
    same_file(&["-O", "./video.mp4", "video.mp4"]);

    std::fs::hard_link(dir.path().join("video.mp4"), dir.path().join("hard.mp4")).unwrap();
    same_file(&["-O", "hard.mp4", "video.mp4"]);

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("video.mp4", dir.path().join("soft.mp4")).unwrap();
        same_file(&["-O", "soft.mp4", "video.mp4"]);
    }
}

/// On case-insensitive disks `video.mp4` is `video.MP4`.
#[cfg(any(windows, target_os = "macos"))]
#[test]
fn refuses_a_name_that_differs_only_in_case() {
    let dir = with_input("video.MP4");
    remux(&dir)
        .arg("video.MP4")
        .assert()
        .failure()
        .stderr(predicate::str::contains("same file"));
    assert_eq!(read(&dir, "video.MP4"), "source");
}

#[test]
fn an_existing_output_is_replaced_unless_no_clobber() {
    let dir = with_input("v.ts");
    std::fs::write(dir.path().join("v.mp4"), "old").unwrap();
    let log = dir.path().join("args.log");
    remux(&dir)
        .env("FAKE_LOG", &log)
        .args(["--no-clobber", "v.ts"])
        .assert()
        .success()
        .stdout(predicate::str::contains("skipping"));
    assert_eq!(read(&dir, "v.mp4"), "old");
    assert!(!log.exists(), "ffmpeg was not run");

    remux(&dir).arg("v.ts").assert().success();
    assert_eq!(read(&dir, "v.mp4"), "remuxed");
}

#[test]
fn no_clobber_keeps_an_output_that_appears_while_ffmpeg_runs() {
    let dir = with_input("v.ts");
    remux(&dir)
        .env("FAKE_MODE", "race")
        .env("FAKE_CREATE", dir.path().join("v.mp4"))
        .args(["--no-clobber", "v.ts"])
        .assert()
        .success()
        .stdout(predicate::str::contains("skipping"));
    assert_eq!(read(&dir, "v.mp4"), "theirs");
    assert_eq!(files(&dir), ["v.mp4", "v.ts"]);
}

#[test]
fn a_failure_shows_ffmpeg_output_and_leaves_files_alone() {
    let dir = with_input("v.ts");
    std::fs::write(dir.path().join("v.mp4"), "old").unwrap();
    remux(&dir)
        .env("FAKE_MODE", "fail")
        .arg("v.ts")
        .timeout(std::time::Duration::from_secs(60))
        .assert()
        .failure()
        .stderr(predicate::str::contains("Invalid data found: boom"));
    assert_eq!(read(&dir, "v.mp4"), "old");
    assert_eq!(files(&dir), ["v.mp4", "v.ts"]);
}

#[test]
fn a_format_that_is_not_an_extension_is_rejected() {
    let dir = with_input("v.ts");
    for format in ["a/b", "../mp4", ""] {
        remux_with(&dir, fake_ffmpeg(), format)
            .arg("v.ts")
            .assert()
            .failure()
            .stderr(predicate::str::contains("Invalid --remux format"));
    }
    assert_eq!(files(&dir), ["v.ts"]);
}

#[test]
fn urls_and_missing_files_are_rejected() {
    let dir = TempDir::new().unwrap();
    let log = dir.path().join("args.log");
    for (input, message) in [
        ("https://example.com/v.ts", "local files"),
        ("missing.ts", "not found"),
    ] {
        remux(&dir)
            .env("FAKE_LOG", &log)
            .args(["-O", "out.mp4", input])
            .assert()
            .failure()
            .stderr(predicate::str::contains(message));
    }
    assert!(!log.exists());
}

/// ffmpeg takes the container from the name of the output, so `--remux mp4
/// -O x.mkv` wrote an mkv without a word.
#[test]
fn a_format_that_the_output_name_contradicts_is_rejected() {
    let dir = with_input("v.ts");
    let log = dir.path().join("args.log");
    remux(&dir)
        .env("FAKE_LOG", &log)
        .args(["-O", "x.mkv", "v.ts"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("name different formats"))
        .stderr(predicate::str::contains("--remux mkv"));
    assert!(!log.exists(), "ffmpeg was started");
    assert_eq!(files(&dir), ["v.ts"]);

    // The same format in other letters, and a name without an extension,
    // say nothing against it.
    for out in ["x.MP4", "plain"] {
        remux(&dir).args(["-O", out, "v.ts"]).assert().success();
        assert_eq!(read(&dir, out), "remuxed");
    }
}

/// A `.mov` from a camera or a phone has a timecode track (`tmcd`), which is
/// data: with every track mapped, ffmpeg refuses to write the mp4 and the mkv.
#[test]
fn a_file_with_a_data_track_is_remuxed_without_it() {
    let Some(ffmpeg) = real_ffmpeg() else {
        eprintln!("skipped: no ffmpeg on this computer");
        return;
    };
    let dir = TempDir::new().unwrap();
    let made = Std::new(&ffmpeg)
        .current_dir(dir.path())
        .args(["-v", "error", "-nostdin", "-f", "lavfi", "-i"])
        .arg("testsrc=d=1:s=64x64:r=10")
        .args(["-f", "lavfi", "-i", "sine=d=1"])
        .args(["-timecode", "01:00:00:00", "-c:v", "mpeg4", "-c:a", "aac"])
        .arg("in.mov")
        .output()
        .unwrap();
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    let tracks = |name: &str| {
        // ffmpeg prints the streams of its input to the error output.
        let seen = Std::new(&ffmpeg)
            .current_dir(dir.path())
            .args(["-hide_banner", "-nostdin", "-i", name])
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&seen.stderr).into_owned();
        let count = |kind: &str| text.matches(&format!(": {kind}: ")).count();
        (count("Video"), count("Audio"), text.contains("tmcd"))
    };
    assert_eq!(tracks("in.mov"), (1, 1, true), "the input has a data track");

    for format in ["mp4", "mkv"] {
        remux_with(&dir, &ffmpeg, format)
            .arg("in.mov")
            .assert()
            .success();
        let (video, audio, _) = tracks(&format!("in.{format}"));
        assert_eq!((video, audio), (1, 1), "{format}");
    }
    assert_eq!(files(&dir), ["in.mkv", "in.mov", "in.mp4"]);
}

/// `--jsonl` promises events and `--remux` has none: the two together are
/// refused, and nothing is written.
#[test]
fn remux_with_jsonl_is_refused() {
    let dir = with_input("v.ts");
    remux(&dir)
        .args(["--jsonl", "v.ts"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("--jsonl"));
    assert_eq!(files(&dir), ["v.ts"]);
}

/// Ctrl+C in the middle: ffmpeg is ended, the hidden folder with its partial
/// output is removed, the file that was there stays as it was and the exit
/// code is 130. The signal used to end kget first, and the folder stayed.
#[cfg(unix)]
#[test]
fn ctrl_c_leaves_no_partial_output_behind() {
    let dir = with_input("v.ts");
    std::fs::write(dir.path().join("v.mp4"), "old").unwrap();
    // Outside `dir`, which is listed at the end.
    let marks = TempDir::new().unwrap();
    let started = marks.path().join("started");
    let mut kget = common::command();
    kget.env("KGET_CONFIG_DIR", dir.path().join("config"))
        .env("KGET_FFMPEG_PATH", fake_ffmpeg())
        .env("FAKE_MODE", "slow")
        .env("FAKE_STARTED", &started)
        .current_dir(dir.path())
        .args(["--remux", "mp4", "v.ts"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let mut kget = kget.spawn().unwrap();
    let begun = std::time::Instant::now();
    while !started.exists() {
        assert!(
            begun.elapsed() < std::time::Duration::from_secs(60),
            "the fake ffmpeg never started"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(
        files(&dir).iter().any(|n| n.starts_with(".kget-remux-")),
        "ffmpeg writes in a hidden folder: {:?}",
        files(&dir)
    );

    let sent = std::time::Instant::now();
    let ok = Std::new("kill")
        .args(["-INT", &kget.id().to_string()])
        .status()
        .unwrap()
        .success();
    assert!(ok, "kill -INT failed");
    let status = kget.wait().unwrap();
    assert!(
        sent.elapsed() < std::time::Duration::from_secs(30),
        "kget waited for ffmpeg instead of ending it"
    );
    assert_eq!(status.code(), Some(130));
    assert_eq!(files(&dir), ["v.mp4", "v.ts"]);
    assert_eq!(read(&dir, "v.mp4"), "old");
}

/// The same on Windows, where the console sends the signal. A process in a
/// group of its own does not get Ctrl+C, so this sends Ctrl+Break, which
/// `kget` handles in the same way and which the fake ffmpeg gets too, as a
/// program started from a terminal does.
#[cfg(windows)]
#[test]
fn ctrl_break_leaves_no_partial_output_behind() {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::Console::{
        AllocConsole, CTRL_BREAK_EVENT, GenerateConsoleCtrlEvent,
    };
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

    // The event goes to the processes of this console: have one, also where
    // the tests run without a terminal. It fails when there is one already.
    unsafe { AllocConsole() };

    let dir = with_input("v.ts");
    std::fs::write(dir.path().join("v.mp4"), "old").unwrap();
    // Outside `dir`, which is listed at the end.
    let marks = TempDir::new().unwrap();
    let started = marks.path().join("started");
    let mut kget = common::command();
    kget.env("KGET_CONFIG_DIR", dir.path().join("config"))
        .env("KGET_FFMPEG_PATH", fake_ffmpeg())
        .env("FAKE_MODE", "slow")
        .env("FAKE_STARTED", &started)
        .current_dir(dir.path())
        .args(["--remux", "mp4", "v.ts"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(CREATE_NEW_PROCESS_GROUP);
    let mut kget = kget.spawn().unwrap();
    let begun = std::time::Instant::now();
    while !started.exists() {
        if begun.elapsed() > std::time::Duration::from_secs(60) {
            let _ = kget.kill();
            panic!("the fake ffmpeg never started");
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(
        files(&dir).iter().any(|n| n.starts_with(".kget-remux-")),
        "ffmpeg writes in a hidden folder: {:?}",
        files(&dir)
    );

    let sent = std::time::Instant::now();
    // To the group that `kget` leads: its id is the process id.
    if unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, kget.id()) } == 0 {
        let e = std::io::Error::last_os_error();
        let _ = kget.kill();
        panic!("Ctrl+Break could not be sent: {e}");
    }
    let status = loop {
        if let Some(status) = kget.try_wait().unwrap() {
            break status;
        }
        if sent.elapsed() > std::time::Duration::from_secs(30) {
            let _ = kget.kill();
            panic!("kget did not end after Ctrl+Break");
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    assert_eq!(status.code(), Some(130));
    assert_eq!(files(&dir), ["v.mp4", "v.ts"]);
    assert_eq!(read(&dir, "v.mp4"), "old");
}
