//! Stopping a video download stops what yt-dlp started too.
//!
//! yt-dlp downloads some videos through ffmpeg (a live stream, for one), and
//! that ffmpeg inherits the pipes that KGet reads. Stopping yt-dlp alone left
//! ffmpeg downloading, and KGet waiting for it: the job was shown as cancelled
//! while the download went on, and Resume or quitting waited until it ended.
//!
//! The yt-dlp here is a fake that starts a second process, as the real one
//! starts ffmpeg. That process writes a number to a file ten times per
//! second, for half a minute: while the number grows, it is alive.

mod common;

use kget::jobs::{DownloadState, JobManager};
use kget::runner::DownloadJob;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tempfile::TempDir;

/// Started by KGet as yt-dlp, with `-o <folder>/<template>`: starts itself
/// again as the "ffmpeg", which keeps the same output, and waits for it.
/// With a file named `stubborn` in the folder, neither stops when asked to
/// (`SIGINT`). With `apart`, only the "ffmpeg" does not, and it holds no
/// output of yt-dlp; with `errors`, it holds the error output alone. With
/// `closes`, the "yt-dlp" does as the real one with a live stream: once its
/// ffmpeg stopped, it gives the recording its final name and says so.
/// Its arguments are left in the file `args`.
const FAKE: &str = r#"
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

#[cfg(unix)]
unsafe extern "C" {
    fn signal(signum: i32, handler: usize) -> usize;
}

fn stay(dir: &PathBuf, ffmpeg: bool) {
    let only_ffmpeg = dir.join("apart").exists() || dir.join("errors").exists();
    let closes = !ffmpeg && dir.join("closes").exists();
    #[cfg(unix)]
    if dir.join("stubborn").exists() || (ffmpeg && only_ffmpeg) || closes {
        // SIGINT (2) is ignored (SIG_IGN is 1).
        unsafe { signal(2, 1) };
    }
    let _ = (dir, ffmpeg, only_ffmpeg, closes);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version") {
        println!("2026.01.01");
        return;
    }
    if args.first().map(String::as_str) == Some("as-ffmpeg") {
        let dir = PathBuf::from(&args[1]);
        stay(&dir, true);
        // What a program ignores is ignored by the ones it starts: with
        // `closes`, the "ffmpeg" stops when asked (SIG_DFL is 0).
        #[cfg(unix)]
        if dir.join("closes").exists() {
            unsafe { signal(2, 0) };
        }
        for beat in 0..300 {
            std::fs::write(dir.join("beat"), beat.to_string()).unwrap();
            // What ffmpeg writes goes where yt-dlp's output goes.
            let _ = writeln!(std::io::stdout(), "frame {beat}");
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        return;
    }
    let template = args.iter().position(|a| a == "-o").map(|i| &args[i + 1]).unwrap();
    let dir = PathBuf::from(template).parent().unwrap().to_path_buf();
    std::fs::write(dir.join("args"), args.join("\n")).unwrap();
    stay(&dir, false);
    let itself = std::env::current_exe().unwrap();
    let mut ffmpeg = Command::new(itself);
    ffmpeg.arg("as-ffmpeg").arg(&dir).stdin(Stdio::null());
    if dir.join("apart").exists() || dir.join("errors").exists() {
        ffmpeg.stdout(Stdio::null());
    }
    if dir.join("apart").exists() {
        ffmpeg.stderr(Stdio::null());
    }
    let mut ffmpeg = ffmpeg.spawn().unwrap();
    println!("KGETPROG 5.0%|1.00MiB/s|00:30");
    let _ = ffmpeg.wait();
    if dir.join("closes").exists() {
        let recording = dir.join("recording.mp4");
        std::fs::write(&recording, "video").unwrap();
        println!("KGETSAVED {}", recording.display());
    }
}
"#;

fn fake_ytdlp() -> &'static Path {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT.get_or_init(|| {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("fake-ytdlp-tree");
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

fn manager() -> JobManager {
    common::isolate();
    static SET: std::sync::Once = std::sync::Once::new();
    // SAFETY: before anything of this test program reads the environment in
    // another thread: the one test here calls this first.
    SET.call_once(|| unsafe { std::env::set_var("KGET_YTDLP_PATH", fake_ytdlp()) });
    let m = JobManager::with_concurrency(kget::Config::default(), 1);
    m.set_record_history(false);
    m
}

fn beat(dir: &Path) -> Option<u32> {
    std::fs::read_to_string(dir.join("beat")).ok()?.parse().ok()
}

fn wait_for<T>(limit: Duration, mut look: impl FnMut() -> Option<T>) -> Option<T> {
    let start = Instant::now();
    loop {
        if let Some(found) = look() {
            return Some(found);
        }
        if start.elapsed() > limit {
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Start a video, `stop` it once its ffmpeg is alive, and check that the job
/// leaves the running state soon and that the ffmpeg is gone.
fn stopped(case: &str, kind: &str, stop: impl FnOnce(&JobManager, u64)) -> DownloadState {
    let dir = TempDir::new().unwrap();
    if !kind.is_empty() {
        std::fs::write(dir.path().join(kind), "").unwrap();
    }
    let m = manager();
    let mut job = DownloadJob::new("https://www.youtube.com/watch?v=aaaaaaaaaaa");
    job.output = Some(dir.path().to_string_lossy().into_owned());
    let id = m.submit(job);
    let alive = wait_for(Duration::from_secs(60), || {
        beat(dir.path()).filter(|n| *n >= 3)
    });
    assert!(alive.is_some(), "{case}: the fake ffmpeg never started");

    let asked = Instant::now();
    stop(&m, id);
    let state = wait_for(Duration::from_secs(15), || {
        let state = m.get(id)?.state;
        (state != DownloadState::Running).then_some(state)
    });
    let took = asked.elapsed();
    // The fake ffmpeg lives for 30 s: waiting for it is what the defect was.
    let state = state.unwrap_or_else(|| panic!("{case}: still running after {took:?}"));
    assert!(took < Duration::from_secs(10), "{case}: {took:?}");

    let then = beat(dir.path());
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(beat(dir.path()), then, "{case}: the ffmpeg is still alive");
    the_name_of_a_live_recording_has_its_second(dir.path());
    state
}

/// A live stream that is paused closes its recording: the run is in the
/// history with that file, which can be opened, and the job is paused.
#[cfg(unix)]
fn a_paused_recording_is_in_the_history() {
    use kget::queue::{DownloadHistory, EntryStatus, HistoryQuery};
    let dir = TempDir::new().unwrap();
    std::fs::write(dir.path().join("closes"), "").unwrap();
    let m = manager();
    m.set_record_history(true);
    let mut job = DownloadJob::new("https://www.youtube.com/watch?v=bbbbbbbbbbb");
    job.output = Some(dir.path().to_string_lossy().into_owned());
    let id = m.submit(job);
    let alive = wait_for(Duration::from_secs(60), || {
        beat(dir.path()).filter(|n| *n >= 3)
    });
    assert!(alive.is_some(), "the fake ffmpeg never started");
    m.pause(id).unwrap();
    let state = wait_for(Duration::from_secs(15), || {
        let state = m.get(id)?.state;
        (state != DownloadState::Running).then_some(state)
    });
    assert_eq!(state, Some(DownloadState::Paused));

    // The job has the file, as the queue and the apps show it.
    let info = m.get(id).unwrap();
    let recording = dir.path().join("recording.mp4");
    assert_eq!(
        info.path.as_deref().map(Path::new),
        Some(recording.as_path())
    );
    // Without `kept_existing`: no client may delete the recording for the
    // job, which records into another file when it is resumed.
    assert_eq!((info.progress.bytes, info.kept_existing), (5, None));

    let runs = wait_for(Duration::from_secs(5), || {
        let query = HistoryQuery::new().status(EntryStatus::Cancelled);
        Some(DownloadHistory::query(&query).unwrap()).filter(|runs| !runs.is_empty())
    })
    .expect("the paused run is not in the history");
    let names: Vec<_> = runs.iter().map(|e| e.filename.as_str()).collect();
    assert_eq!(names, ["recording.mp4"]);
    assert_eq!(runs[0].bytes_total, Some(5));
}

/// Each recording of a live stream gets a file of its own: yt-dlp is asked
/// for a name with the date and time to the second, for a live stream alone,
/// and all of it from one reading of the clock.
fn the_name_of_a_live_recording_has_its_second(dir: &Path) {
    let args = std::fs::read_to_string(dir.join("args")).unwrap();
    let args: Vec<&str> = args.lines().collect();
    let after = |flag: &str| args[args.iter().position(|a| *a == flag).unwrap() + 1];
    let (from, to) = after("--parse-metadata").split_once(':').unwrap();
    assert_eq!(to, "(?s)^live(?P<kget_name>.+)$");
    let stamp = from
        .strip_prefix("%(is_live&live|)s%(fulltitle)s ")
        .unwrap();
    let digits: String = stamp
        .chars()
        .map(|c| if c.is_ascii_digit() { '0' } else { c })
        .collect();
    assert_eq!(digits, "0000-00-00 00_00_00", "{stamp}");
    assert!(
        after("-o").ends_with("%(kget_name,title)s.%(ext)s"),
        "{}",
        after("-o")
    );
}

/// One test, one case after the other: `kill_running` stops every program
/// that KGet started, so the cases cannot run side by side.
#[test]
fn stopping_a_video_stops_the_ffmpeg_that_ytdlp_started() {
    let paused = stopped("pause", "", |m, id| m.pause(id).unwrap());
    assert_eq!(paused, DownloadState::Paused);

    let cancelled = stopped("cancel", "", |m, id| m.cancel(id).unwrap());
    assert_eq!(cancelled, DownloadState::Cancelled);

    // Programs that do not stop when asked are stopped at once after a moment.
    #[cfg(unix)]
    {
        // Also one that holds no output of yt-dlp, or its error output
        // alone, while yt-dlp itself stops when asked.
        for kind in ["stubborn", "apart", "errors"] {
            let cancelled = stopped(kind, kind, |m, id| m.cancel(id).unwrap());
            assert_eq!(cancelled, DownloadState::Cancelled, "{kind}");
        }
    }

    #[cfg(unix)]
    a_paused_recording_is_in_the_history();

    // KGet quits (a second Ctrl+C, the end of the daemon, the app closed).
    let quit = stopped("quit", "stubborn", |_, _| kget::process::kill_running());
    assert_eq!(quit, DownloadState::Failed);
}
