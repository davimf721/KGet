//! Stopping a live stream, with the real yt-dlp and ffmpeg.
//!
//! A live stream (an HLS playlist without `EXT-X-ENDLIST`) never ends by
//! itself, and yt-dlp downloads it through ffmpeg. Stopping yt-dlp alone left
//! that ffmpeg downloading for as long as the stream lasted.
//!
//! The stream is served here, on the loopback. The test is skipped where
//! yt-dlp or ffmpeg is not installed; `video_cancel_tests` covers the same
//! with programs of its own everywhere.

mod common;

use kget::jobs::{DownloadState, JobManager};
use kget::protocol::Protocol;
use kget::queue::{DownloadHistory, EntryStatus, HistoryQuery};
use kget::runner::DownloadJob;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tempfile::TempDir;

/// Seconds of each piece of the stream.
const PIECE: u64 = 2;

fn installed(name: &str) -> Option<PathBuf> {
    let name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(&name))
        .find(|file| file.is_file())
}

/// The pieces of the stream, without the playlist.
#[derive(Default)]
struct Pieces {
    /// How many were asked for
    asked: AtomicUsize,
    /// The server takes the request and does not answer yet
    held: AtomicBool,
}

/// A stream that goes on: three pieces from "now", and no end.
fn serve(piece: Vec<u8>) -> (String, Arc<AtomicUsize>, Arc<Pieces>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/live.m3u8", listener.local_addr().unwrap());
    let asked = Arc::new(AtomicUsize::new(0));
    let pieces = Arc::new(Pieces::default());
    let (count, start) = (asked.clone(), Instant::now());
    let served = pieces.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (count, piece, pieces) = (count.clone(), piece.clone(), served.clone());
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut stream = stream;
                loop {
                    let mut request = String::new();
                    if reader.read_line(&mut request).unwrap_or(0) == 0 {
                        return;
                    }
                    let mut line = String::new();
                    while reader.read_line(&mut line).unwrap_or(0) > 2 {
                        line.clear();
                    }
                    count.fetch_add(1, Ordering::Relaxed);
                    let (kind, body) = if request.contains(".m3u8") {
                        let first = start.elapsed().as_secs() / PIECE;
                        let mut list = format!(
                            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:{PIECE}\n\
                             #EXT-X-MEDIA-SEQUENCE:{first}\n"
                        );
                        for n in first..first + 3 {
                            list +=
                                &format!("#EXT-X-DISCONTINUITY\n#EXTINF:{PIECE}.0,\npiece{n}.ts\n");
                        }
                        ("application/vnd.apple.mpegurl", list.into_bytes())
                    } else {
                        pieces.asked.fetch_add(1, Ordering::Relaxed);
                        while pieces.held.load(Ordering::Relaxed) {
                            std::thread::sleep(Duration::from_millis(20));
                        }
                        ("video/mp2t", piece.clone())
                    };
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\r\n",
                        body.len()
                    );
                    let whole = !request.starts_with("HEAD");
                    if stream.write_all(head.as_bytes()).is_err()
                        || (whole && stream.write_all(&body).is_err())
                    {
                        return;
                    }
                }
            });
        }
    });
    (url, asked, pieces)
}

fn piece_of_video(ffmpeg: &Path, dir: &Path) -> Vec<u8> {
    let file = dir.join("piece.ts");
    let made = common::isolated(ffmpeg)
        .args(["-v", "error", "-f", "lavfi", "-i"])
        .arg(format!("testsrc=duration={PIECE}:size=160x120:rate=10"))
        .args(["-f", "mpegts"])
        .arg(&file)
        .output()
        .unwrap();
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    std::fs::read(&file).unwrap()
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
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Start the stream, `stop` it once pieces are being downloaded, and check
/// that the job leaves the running state soon and nobody asks for more.
fn stopped(
    case: &str,
    url: &str,
    asked: &AtomicUsize,
    stop: impl FnOnce(&JobManager, u64),
) -> DownloadState {
    let dir = TempDir::new().unwrap();
    let m = JobManager::with_concurrency(kget::Config::default(), 1);
    m.set_record_history(false);
    let mut job = DownloadJob::new(url);
    job.protocol = Some(Protocol::Video);
    job.output = Some(dir.path().to_string_lossy().into_owned());
    let id = m.submit(job);

    // The playlist is read again for every piece: the stream is being followed.
    let before = asked.load(Ordering::Relaxed);
    let followed = wait_for(Duration::from_secs(60), || {
        (asked.load(Ordering::Relaxed) >= before + 8).then_some(())
    });
    let info = m.get(id).unwrap();
    assert!(
        followed.is_some() && info.state == DownloadState::Running,
        "{case}: the stream was not followed: {:?} {:?}",
        info.state,
        info.error
    );

    let at = Instant::now();
    stop(&m, id);
    let state = wait_for(Duration::from_secs(15), || {
        let state = m.get(id)?.state;
        (state != DownloadState::Running).then_some(state)
    });
    let took = at.elapsed();
    let state = state.unwrap_or_else(|| panic!("{case}: still running after {took:?}"));
    assert!(took < Duration::from_secs(10), "{case}: {took:?}");

    // Nobody follows the stream any more: three pieces of silence.
    std::thread::sleep(Duration::from_millis(500));
    let then = asked.load(Ordering::Relaxed);
    std::thread::sleep(Duration::from_secs(3 * PIECE));
    let later = asked.load(Ordering::Relaxed);
    assert_eq!(later, then, "{case}: the stream is still being downloaded");
    state
}

/// The files of `dir` with their content, by name.
fn files(dir: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|f| f.unwrap().path())
        .map(|p| {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            (name, std::fs::read(&p).unwrap())
        })
        .collect()
}

/// How many files of `dir` have something in them. For while the programs
/// run: a file that is renamed or removed meanwhile does not count. Nor does
/// the lock file of the video, which is there until yt-dlp says that the
/// video is a live stream: it is no recording.
fn written(dir: &Path) -> usize {
    let found = std::fs::read_dir(dir).into_iter().flatten().flatten();
    found
        .filter(|f| !f.file_name().to_string_lossy().ends_with(".kget-lock"))
        .filter(|f| std::fs::metadata(f.path()).is_ok_and(|m| m.len() > 0))
        .count()
}

/// Pause, resume in the same minute, pause again: the stream is recorded
/// again, in another file, and the first recording is as it was left. yt-dlp
/// names a live stream by the minute, and took the first file for the whole
/// video: the resumed job ended as completed.
fn paused_and_resumed(url: &str, asked: &AtomicUsize) {
    // Both recordings start in one minute: not near its end.
    let second = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
        % 60;
    if second > 20 {
        std::thread::sleep(Duration::from_secs(61 - second));
    }
    let dir = TempDir::new().unwrap();
    let m = JobManager::with_concurrency(kget::Config::default(), 1);
    let mut job = DownloadJob::new(url);
    job.protocol = Some(Protocol::Video);
    job.output = Some(dir.path().to_string_lossy().into_owned());
    let id = m.submit(job);

    // The requests alone do not say that something was recorded: ffmpeg writes
    // the first byte seconds after the sixth one, and a pause before it opened
    // the file leaves none.
    let followed = |case: &str, recordings: usize| {
        let before = asked.load(Ordering::Relaxed);
        let followed = wait_for(Duration::from_secs(60), || {
            (asked.load(Ordering::Relaxed) >= before + 6 && written(dir.path()) >= recordings)
                .then_some(())
        });
        let info = m.get(id).unwrap();
        assert!(
            followed.is_some() && info.state == DownloadState::Running,
            "{case}: the stream is not being recorded: {:?} {:?} {:?}",
            info.state,
            info.error,
            files(dir.path()).keys()
        );
    };
    let pause = |case: &str| {
        m.pause(id).unwrap();
        let state = wait_for(Duration::from_secs(15), || {
            let state = m.get(id)?.state;
            (state != DownloadState::Running).then_some(state)
        });
        assert_eq!(state, Some(DownloadState::Paused), "{case}");
    };

    followed("first", 1);
    // yt-dlp said that this is a live stream, and the lock of the video was
    // let go: another recording of it would not be refused.
    let locks: Vec<_> = files(dir.path())
        .into_keys()
        .filter(|n| n.ends_with(".kget-lock"))
        .collect();
    assert!(locks.is_empty(), "{locks:?}");
    pause("first");
    let first = files(dir.path());
    assert_eq!(first.len(), 1, "{:?}", first.keys());
    // The paused job has its recording, with the size.
    let info = m.get(id).unwrap();
    let (name, content) = first.iter().next().unwrap();
    if name.ends_with(".mp4") {
        let path = info.path.clone().unwrap_or_default();
        assert!(path.ends_with(name.as_str()), "{path} is not {name}");
        assert_eq!(info.progress.bytes, content.len() as u64);
    }

    m.resume(id).unwrap();
    followed("resumed", 2);
    pause("resumed");
    let both = files(dir.path());
    assert_eq!(both.len(), 2, "{:?}", both.keys());
    for (name, content) in &first {
        assert_eq!(both.get(name), Some(content), "{name} was changed");
    }

    // The history has the two runs, each with the file it left, when the
    // programs closed it in time (a `.part` is not a file to open).
    let runs = DownloadHistory::query(&HistoryQuery::new().status(EntryStatus::Cancelled)).unwrap();
    let mut named: Vec<_> = runs.iter().map(|e| e.filename.clone()).collect();
    named.sort();
    let closed: Vec<_> = both
        .keys()
        .filter(|n| n.ends_with(".mp4"))
        .cloned()
        .collect();
    assert_eq!(runs.len(), 2, "{named:?}");
    // Where the test may not be skipped (CI), it may not check nothing
    // either: with every recording left as a `.part`, the loop is empty.
    assert!(
        !closed.is_empty() || std::env::var_os("KGET_LIVE_TEST_REQUIRED").is_none(),
        "no recording was closed: {:?}",
        both.keys()
    );
    for name in &closed {
        assert!(
            named.contains(name),
            "{name} is not in the history: {named:?}"
        );
    }
    eprintln!("recordings: {:?}; history: {named:?}", both.keys());
}

/// Paused before the first byte of the stream arrived: there is no file, the
/// job does not say that there is one, and Resume records as usual.
fn paused_before_the_first_piece(url: &str, pieces: &Pieces) {
    let dir = TempDir::new().unwrap();
    let m = JobManager::with_concurrency(kget::Config::default(), 1);
    m.set_record_history(false);
    let mut job = DownloadJob::new(url);
    job.protocol = Some(Protocol::Video);
    job.output = Some(dir.path().to_string_lossy().into_owned());
    let pause = |id| {
        m.pause(id).unwrap();
        let state = wait_for(Duration::from_secs(15), || {
            let state = m.get(id)?.state;
            (state != DownloadState::Running).then_some(state)
        });
        assert_eq!(state, Some(DownloadState::Paused));
    };

    pieces.held.store(true, Ordering::Relaxed);
    let before = pieces.asked.load(Ordering::Relaxed);
    let id = m.submit(job);
    let asked = wait_for(Duration::from_secs(60), || {
        (pieces.asked.load(Ordering::Relaxed) > before).then_some(())
    });
    assert!(asked.is_some(), "no piece was asked for: {:?}", m.get(id));
    pause(id);
    let left = files(dir.path());
    assert!(left.is_empty(), "{:?}", left.keys());
    assert_eq!(m.get(id).unwrap().path, None);

    pieces.held.store(false, Ordering::Relaxed);
    m.resume(id).unwrap();
    let recorded = wait_for(Duration::from_secs(60), || {
        (written(dir.path()) == 1).then_some(())
    });
    assert!(recorded.is_some(), "nothing recorded: {:?}", m.get(id));
    pause(id);
    assert_eq!(written(dir.path()), 1, "{:?}", files(dir.path()).keys());
}

/// One test, one case after the other: `kill_running` stops every program
/// that KGet started.
#[test]
fn stopping_a_live_stream_stops_its_download() {
    let (Some(ytdlp), Some(ffmpeg)) = (installed("yt-dlp"), installed("ffmpeg")) else {
        // Where the two are installed on purpose (CI), a skip is a failure.
        assert!(
            std::env::var_os("KGET_LIVE_TEST_REQUIRED").is_none(),
            "yt-dlp and ffmpeg are not both installed"
        );
        eprintln!("skipped: yt-dlp and ffmpeg are not both installed");
        return;
    };
    common::isolate();
    // SAFETY: before anything of this test program reads the environment in
    // another thread: this is its only test.
    unsafe {
        std::env::set_var("KGET_YTDLP_PATH", &ytdlp);
        std::env::set_var("KGET_FFMPEG_PATH", &ffmpeg);
    }
    let scratch = TempDir::new().unwrap();
    let (url, asked, pieces) = serve(piece_of_video(&ffmpeg, scratch.path()));

    paused_and_resumed(&url, &asked);
    paused_before_the_first_piece(&url, &pieces);

    let paused = stopped("pause", &url, &asked, |m, id| m.pause(id).unwrap());
    assert_eq!(paused, DownloadState::Paused);

    let cancelled = stopped("cancel", &url, &asked, |m, id| m.cancel(id).unwrap());
    assert_eq!(cancelled, DownloadState::Cancelled);

    // KGet quits (a second Ctrl+C, the end of the daemon, the app closed).
    let quit = stopped("quit", &url, &asked, |_, _| kget::process::kill_running());
    assert!(
        matches!(quit, DownloadState::Failed | DownloadState::Completed),
        "{quit:?}"
    );
}
