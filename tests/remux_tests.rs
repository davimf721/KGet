//! `--remux` against a fake ffmpeg (set through `KGET_FFMPEG_PATH`), so the
//! file handling is tested without ffmpeg.

use std::path::{Path, PathBuf};
use std::process::Command as Std;
use std::sync::OnceLock;

use assert_cmd::Command;
use predicates::prelude::*;
use tempfile::TempDir;

/// Writes `remuxed` to its last argument. `FAKE_MODE`: `fail` writes more
/// error output than a pipe holds, then exits 1 after a partial file;
/// `race` creates `FAKE_CREATE` while "running".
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

/// `kget --remux mp4` run inside `dir`.
fn remux(dir: &TempDir) -> Command {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("kget"));
    cmd.env("KGET_CONFIG_DIR", dir.path().join("config"))
        .env("KGET_KEYCHAIN", "off")
        .env("KGET_FFMPEG_PATH", fake_ffmpeg())
        .current_dir(dir.path())
        .args(["--remux", "mp4"]);
    cmd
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
    assert!(args.contains("\n-map\n0\n-c\ncopy\n"), "{args}");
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
        let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("kget"));
        cmd.env("KGET_CONFIG_DIR", dir.path().join("config"))
            .env("KGET_KEYCHAIN", "off")
            .env("KGET_FFMPEG_PATH", fake_ffmpeg())
            .current_dir(dir.path())
            .args(["--remux", format, "v.ts"])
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
