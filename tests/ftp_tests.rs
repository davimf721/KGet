//! FTP pause, cancel and resume through the job manager, against a small FTP
//! server in this file that sends at a steady pace (and can stall).
//!
//! History recording is disabled so the tests never touch the user's
//! config directory.

use kget::jobs::{DownloadState, JobManager};
use kget::runner::DownloadJob;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tempfile::TempDir;

const SIZE: usize = 2 * 1024 * 1024;
const CHUNK: usize = 16 * 1024;
/// 16 KiB every 20 ms, about 800 KiB/s: the file takes over 2 s.
const CHUNK_DELAY: Duration = Duration::from_millis(20);

fn payload() -> Arc<Vec<u8>> {
    Arc::new((0..SIZE).map(|i| (i * 31 % 251) as u8).collect())
}

/// Who may log in.
#[derive(Clone)]
enum Account {
    /// Any user and password
    Any,
    /// Only this user with this password; anything else gets reply 530
    Only(&'static str, &'static str),
}

/// The secret of [`Account::Only`] in these tests: a neutral constant, not
/// anything that looks like a real password.
const FTP_FIXTURE: &str = "kge-100-ftp-fixture";

/// A user name and secret with characters a URL must encode.
const ODD_USER: &str = "al%41ce@corp";
const ODD_FIXTURE: &str = "kge%41-100@:/fixture";

/// A one-file FTP server: login, SIZE, REST, PASV and RETR.
struct FtpServer {
    addr: SocketAddr,
    /// The REST offset of every RETR (0 without REST).
    retr_offsets: Arc<Mutex<Vec<u64>>>,
}

impl FtpServer {
    /// `stall_after`: stop sending for a long time once this many bytes of a
    /// transfer have gone out.
    fn start(data: Arc<Vec<u8>>, stall_after: Option<usize>) -> Self {
        Self::start_with_login(data, stall_after, Account::Any)
    }

    fn start_with_login(data: Arc<Vec<u8>>, stall_after: Option<usize>, login: Account) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let retr_offsets = Arc::new(Mutex::new(Vec::new()));
        let offsets = retr_offsets.clone();
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(conn) = conn else { return };
                let (data, offsets, login) = (data.clone(), offsets.clone(), login.clone());
                std::thread::spawn(move || {
                    let _ = serve(conn, &data, &offsets, stall_after, &login);
                });
            }
        });
        Self { addr, retr_offsets }
    }

    fn url(&self, name: &str) -> String {
        format!("ftp://{}/{name}", self.addr)
    }

    fn offsets(&self) -> Vec<u64> {
        self.retr_offsets.lock().unwrap().clone()
    }
}

fn serve(
    conn: TcpStream,
    data: &[u8],
    offsets: &Mutex<Vec<u64>>,
    stall_after: Option<usize>,
    login: &Account,
) -> std::io::Result<()> {
    let mut out = conn.try_clone()?;
    let mut lines = BufReader::new(conn);
    out.write_all(b"220 test server\r\n")?;
    let mut rest = 0u64;
    let mut passive: Option<TcpListener> = None;
    let mut line = String::new();
    let mut user = String::new();
    loop {
        line.clear();
        if lines.read_line(&mut line)? == 0 {
            return Ok(());
        }
        let (cmd, arg) = line
            .trim_end()
            .split_once(' ')
            .unwrap_or((line.trim_end(), ""));
        match cmd.to_ascii_uppercase().as_str() {
            "USER" => {
                user = arg.to_string();
                out.write_all(b"331 send the password\r\n")?
            }
            "PASS" => match login {
                Account::Only(u, p) if user != *u || arg != *p => {
                    out.write_all(b"530 login incorrect\r\n")?
                }
                _ => out.write_all(b"230 logged in\r\n")?,
            },
            "TYPE" => out.write_all(b"200 ok\r\n")?,
            "SIZE" => out.write_all(format!("213 {}\r\n", data.len()).as_bytes())?,
            "REST" => {
                rest = arg.parse().unwrap();
                out.write_all(b"350 restarting\r\n")?;
            }
            "PASV" => {
                let l = TcpListener::bind("127.0.0.1:0")?;
                let port = l.local_addr()?.port();
                passive = Some(l);
                out.write_all(
                    format!(
                        "227 Entering Passive Mode (127,0,0,1,{},{})\r\n",
                        port >> 8,
                        port & 0xff
                    )
                    .as_bytes(),
                )?;
            }
            "RETR" => {
                let (mut dc, _) = passive.take().expect("PASV before RETR").accept()?;
                offsets.lock().unwrap().push(rest);
                out.write_all(b"150 sending\r\n")?;
                let mut sent = 0;
                let mut stalled = false;
                let mut complete = true;
                for chunk in data[rest as usize..].chunks(CHUNK) {
                    if !stalled && stall_after.is_some_and(|s| sent >= s) {
                        stalled = true;
                        std::thread::sleep(Duration::from_secs(30));
                    }
                    if dc.write_all(chunk).is_err() {
                        complete = false;
                        break;
                    }
                    sent += chunk.len();
                    std::thread::sleep(CHUNK_DELAY);
                }
                drop(dc);
                rest = 0;
                out.write_all(if complete {
                    b"226 done\r\n"
                } else {
                    b"426 aborted\r\n"
                })?;
            }
            "QUIT" => {
                out.write_all(b"221 bye\r\n")?;
                return Ok(());
            }
            _ => out.write_all(b"502 not implemented\r\n")?,
        }
    }
}

fn manager() -> JobManager {
    let m = JobManager::with_concurrency(kget::Config::default(), 2);
    m.set_record_history(false);
    m
}

fn job(server: &FtpServer, dir: &TempDir, name: &str) -> (DownloadJob, PathBuf) {
    let out = dir.path().join(name);
    let mut job = DownloadJob::new(server.url("file.bin"));
    job.output = Some(out.to_string_lossy().into_owned());
    job.retries = 1;
    (job, out)
}

fn part_len(out: &Path) -> u64 {
    let part = kget::download::part_path_for(out);
    std::fs::metadata(part).map(|m| m.len()).unwrap_or(0)
}

fn wait_for(what: &str, timeout: Duration, mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + timeout;
    while !cond() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Stop the job with `stop` and return how long it took to reach `state`.
fn stop_and_time(
    m: &JobManager,
    id: u64,
    stop: impl FnOnce(&JobManager, u64),
    state: DownloadState,
) -> Duration {
    let t0 = Instant::now();
    stop(m, id);
    wait_for("the job to stop", Duration::from_secs(20), || {
        m.get(id).unwrap().state == state
    });
    t0.elapsed()
}

#[test]
fn ftp_pause_stops_mid_file_and_resume_continues_at_the_offset() {
    let data = payload();
    let server = FtpServer::start(data.clone(), None);
    let dir = TempDir::new().unwrap();
    let (job, out) = job(&server, &dir, "paused.bin");
    let m = manager();
    let id = m.submit(job);

    wait_for("256 KiB", Duration::from_secs(20), || {
        part_len(&out) >= 256 * 1024
    });
    let took = stop_and_time(&m, id, |m, id| m.pause(id).unwrap(), DownloadState::Paused);
    assert!(took < Duration::from_secs(1), "pause took {took:?}");

    let kept = part_len(&out);
    assert!(kept > 0 && kept < SIZE as u64, "partial file kept: {kept}");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(part_len(&out), kept, "nothing is written after the pause");
    assert!(!out.exists());

    m.resume(id).unwrap();
    let info = m.wait(id, Some(Duration::from_secs(30))).unwrap();
    assert_eq!(info.state, DownloadState::Completed, "{:?}", info.error);
    assert_eq!(std::fs::read(&out).unwrap(), *data);
    assert_eq!(
        server.offsets(),
        vec![0, kept],
        "the resume asks for REST {kept}"
    );
}

#[test]
fn ftp_cancel_stops_mid_file_and_keeps_the_partial_file() {
    let server = FtpServer::start(payload(), None);
    let dir = TempDir::new().unwrap();
    let (job, out) = job(&server, &dir, "cancelled.bin");
    let m = manager();
    let id = m.submit(job);

    wait_for("256 KiB", Duration::from_secs(20), || {
        part_len(&out) >= 256 * 1024
    });
    let took = stop_and_time(
        &m,
        id,
        |m, id| m.cancel(id).unwrap(),
        DownloadState::Cancelled,
    );
    assert!(took < Duration::from_secs(1), "cancel took {took:?}");
    let kept = part_len(&out);
    assert!(kept > 0 && kept < SIZE as u64, "partial file kept: {kept}");
    assert!(!out.exists());
}

#[test]
fn ftp_pause_stops_a_stalled_transfer() {
    // The server goes silent for 30 s after 256 KiB: the read must not
    // block the pause until it sends again.
    let server = FtpServer::start(payload(), Some(256 * 1024));
    let dir = TempDir::new().unwrap();
    let (job, out) = job(&server, &dir, "stalled.bin");
    let m = manager();
    let id = m.submit(job);

    wait_for("the stall", Duration::from_secs(20), || {
        part_len(&out) >= 256 * 1024
    });
    std::thread::sleep(Duration::from_millis(300));
    let took = stop_and_time(&m, id, |m, id| m.pause(id).unwrap(), DownloadState::Paused);
    assert!(took < Duration::from_secs(1), "pause took {took:?}");
    assert_eq!(part_len(&out), 256 * 1024);
}

/// The CLI's first Ctrl+C cancels an FTP download cleanly: it says so,
/// exits with 130 within a second and keeps the `.part`, which the next run
/// with `-c` resumes (as the macOS app does). In `--jsonl` mode stderr stays
/// free of the hint.
#[cfg(unix)]
#[test]
fn cli_ctrl_c_cancels_ftp_cleanly_and_the_next_run_resumes() {
    use std::process::{Command, Stdio};

    let data = payload();
    let server = FtpServer::start(data.clone(), None);
    let dir = TempDir::new().unwrap();
    let out = dir.path().join("cli.bin");
    // stderr goes to a file: an unread pipe fills up and blocks kget.
    let stderr_path = dir.path().join("stderr.txt");
    let run = |jsonl: bool| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_kget"));
        cmd.env("KGET_CONFIG_DIR", dir.path().join("config"))
            .env("KGET_KEYCHAIN", "off")
            .arg(server.url("file.bin"))
            .arg("-c")
            .arg("-O")
            .arg(&out)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(std::fs::File::create(&stderr_path).unwrap());
        if jsonl {
            cmd.arg("--jsonl");
        }
        cmd.spawn().unwrap()
    };

    // The first launch of a freshly built binary can take seconds (macOS
    // checks new executables); keep it out of the timed waits.
    let warm = Command::new(env!("CARGO_BIN_EXE_kget"))
        .arg("--version")
        .output()
        .unwrap();
    assert!(warm.status.success());

    let mut resumed_at = Vec::new();
    for jsonl in [false, true] {
        let before = part_len(&out);
        resumed_at.push(before);
        let mut child = run(jsonl);
        wait_for("256 KiB more", Duration::from_secs(20), || {
            if let Ok(Some(status)) = child.try_wait() {
                let err = std::fs::read_to_string(&stderr_path).unwrap_or_default();
                panic!("kget exited early ({status}): {err}");
            }
            part_len(&out) >= before + 256 * 1024
        });
        let t0 = Instant::now();
        let killed = Command::new("kill")
            .args(["-INT", &child.id().to_string()])
            .status()
            .unwrap();
        assert!(killed.success());
        let result = child.wait_with_output().unwrap();
        let stderr = std::fs::read_to_string(&stderr_path).unwrap();
        let took = t0.elapsed();
        assert_eq!(result.status.code(), Some(130), "{stderr}");
        assert!(took < Duration::from_secs(1), "Ctrl+C took {took:?}");
        assert_eq!(stderr.contains("press Ctrl+C again"), !jsonl, "{stderr}");
        assert!(part_len(&out) > before && !out.exists());
    }

    resumed_at.push(part_len(&out));
    let done = run(false).wait_with_output().unwrap();
    assert!(
        done.status.success(),
        "{}",
        std::fs::read_to_string(&stderr_path).unwrap()
    );
    assert_eq!(std::fs::read(&out).unwrap(), *data);
    assert_eq!(server.offsets(), resumed_at, "each run resumes the .part");
}

/// A pause also ends the wait for the queue's shared speed limit: at
/// 16 KiB/s one 64 KiB block alone is a 4 s wait.
#[test]
fn ftp_pause_interrupts_the_bandwidth_limit_wait() {
    let server = FtpServer::start(payload(), None);
    let dir = TempDir::new().unwrap();
    let (job, out) = job(&server, &dir, "limited.bin");
    let mut config = kget::Config::default();
    config.bandwidth.profiles = vec![kget::bandwidth::BandwidthProfile {
        name: Some("all day".into()),
        start: "00:00".into(),
        end: "00:00".into(),
        limit: Some(16 * 1024),
    }];
    let m = JobManager::with_concurrency(config, 1);
    m.set_record_history(false);
    let id = m.submit(job);

    wait_for("the first blocks", Duration::from_secs(20), || {
        part_len(&out) >= 64 * 1024
    });
    std::thread::sleep(Duration::from_millis(300));
    let took = stop_and_time(&m, id, |m, id| m.pause(id).unwrap(), DownloadState::Paused);
    assert!(took < Duration::from_secs(1), "pause took {took:?}");
    assert!(part_len(&out) < SIZE as u64);
}

/// The error code of a job run with events, and whether it saved the file.
fn run_with_events(url: String, out: &Path) -> (Option<String>, bool) {
    let mut job = DownloadJob::new(url);
    job.output = Some(out.to_string_lossy().into_owned());
    job.retries = 1;
    let mut ctx = kget::runner::RunContext::new(kget::Config::default());
    ctx.record_history = false;
    let code: Arc<Mutex<Option<String>>> = Arc::default();
    let seen = code.clone();
    let reporter = kget::runner::Reporter::events(Arc::new(move |e| {
        if let kget::events::JsonEvent::Error { code, .. } = e {
            *seen.lock().unwrap() = Some(code.clone());
        }
    }));
    let ok = kget::runner::run_job(&job, &ctx, &reporter).is_ok();
    let code = code.lock().unwrap().clone();
    (code, ok)
}

/// A refused login (reply 530) is reported as `auth_failed`, so a frontend
/// knows to ask for a user name and password; the right ones then work.
#[test]
fn ftp_refused_login_is_auth_failed_and_the_right_login_works() {
    let data = Arc::new(b"only for alice".to_vec());
    let server =
        FtpServer::start_with_login(data.clone(), None, Account::Only("alice", FTP_FIXTURE));
    let dir = TempDir::new().unwrap();

    // Anonymous: the server wants a login.
    let out = dir.path().join("anonymous.bin");
    let (code, ok) = run_with_events(server.url("file.bin"), &out);
    assert!(!ok);
    assert_eq!(code.as_deref(), Some("auth_failed"));

    // A wrong secret in the URL: refused too, and not retryable.
    let wrong = format!("ftp://alice:not-{FTP_FIXTURE}@{}/file.bin", server.addr);
    let (code, ok) = run_with_events(wrong, &dir.path().join("wrong.bin"));
    assert!(!ok);
    assert_eq!(code.as_deref(), Some("auth_failed"));
    let err = kget::KgetError::AuthFailed(String::new());
    assert!(!err.is_retryable(&[500]));

    let right = format!("ftp://alice:{FTP_FIXTURE}@{}/file.bin", server.addr);
    let out = dir.path().join("right.bin");
    let (code, ok) = run_with_events(right, &out);
    assert_eq!(code, None);
    assert!(ok);
    assert_eq!(std::fs::read(&out).unwrap(), *data);
}

/// A password saved in the keychain (`kget --credentials add
/// ftp://alice@host`, or the app's "Save in the keychain") is used for a
/// URL that names the user, as every frontend's jobs do through `run_job`.
#[test]
fn ftp_uses_the_password_saved_in_the_keychain() {
    use kget::credentials::{CredentialResolver, Keychain, Target};
    let data = Arc::new(b"saved login".to_vec());
    let server =
        FtpServer::start_with_login(data.clone(), None, Account::Only("alice", FTP_FIXTURE));
    let dir = TempDir::new().unwrap();
    let url = format!("ftp://alice@{}/file.bin", server.addr);
    let keychain = Keychain::mock();
    keychain
        .store(&Target::from_url(&url).unwrap(), FTP_FIXTURE)
        .unwrap();
    let out = dir.path().join("saved.bin");
    kget::ftp::FtpDownloader::new(
        url,
        out.to_string_lossy().into_owned(),
        true,
        kget::config::ProxyConfig::default(),
        kget::optimization::Optimizer::new(),
    )
    .with_credentials(Arc::new(CredentialResolver::with_keychain(keychain)))
    .download()
    .unwrap();
    assert_eq!(std::fs::read(&out).unwrap(), *data);
}

/// What the desktop app does: an FTP download without a login is refused
/// with `LoginRequired` (then `Error`), and starting it again with the user
/// name and password typed in the app downloads the file.
#[test]
fn the_app_asks_for_a_login_and_downloads_with_it() {
    use kget::app::{DownloadCommand, Login, StartOptions, WorkerToGuiMessage as M};
    let data = Arc::new(b"through the app".to_vec());
    let server =
        FtpServer::start_with_login(data.clone(), None, Account::Only(ODD_USER, ODD_FIXTURE));
    let dir = TempDir::new().unwrap();
    let out = dir.path().join("app.bin");
    let (tx, rx_worker) = std::sync::mpsc::channel();
    let (tx_gui, rx) = std::sync::mpsc::channel();
    let _worker = kget::app::spawn_download_worker_with_manager(manager(), rx_worker, tx_gui);
    let start = |id, login: Option<Login>| {
        let mut options = StartOptions::default();
        options.login = login;
        DownloadCommand::Start {
            id,
            url: server.url("file.bin"),
            output_path: out.to_string_lossy().into_owned(),
            is_advanced: false,
            verify_iso: false,
            expected_sha256: None,
            scheduled_at: None,
            options,
        }
    };
    let next = |what: &dyn Fn(&M) -> bool| loop {
        let m = rx.recv_timeout(Duration::from_secs(20)).expect("a message");
        if what(&m) {
            return m;
        }
    };

    tx.send(start(1, None)).unwrap();
    let m = next(&|m| {
        matches!(
            m,
            M::LoginRequired { .. } | M::Error { .. } | M::Completed { .. }
        )
    });
    assert!(matches!(m, M::LoginRequired { id: 1 }), "{m}");
    let m = next(&|m| m.job_id() == Some(1) && matches!(m, M::Error { .. }));
    assert!(matches!(m, M::Error { id: 1, .. }), "{m}");

    let login = Login {
        user: ODD_USER.into(),
        password: ODD_FIXTURE.into(),
    };
    tx.send(start(2, Some(login))).unwrap();
    let m = next(&|m| {
        m.job_id() == Some(2)
            && matches!(
                m,
                M::LoginRequired { .. } | M::Error { .. } | M::Completed { .. }
            )
    });
    assert!(matches!(m, M::Completed { id: 2, .. }), "{m}");
    assert_eq!(std::fs::read(&out).unwrap(), *data);
}
