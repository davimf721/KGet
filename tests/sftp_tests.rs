//! SFTP pause, cancel and resume through the job manager, against the
//! system's OpenSSH server (`sshd`, run as the current user on a free port
//! with throwaway keys) behind a proxy that slows the transfer down.
//!
//! Skipped, with a message, where `sshd` or `ssh-keygen` is missing or the
//! server does not start (Windows, minimal containers, and Linux without
//! root, where sshd wants `/run/sshd`). The server only offers SFTP, so an
//! orphan left by a killed test run gives no shell.
//!
//! One test per binary on purpose: it points `HOME` at a temporary
//! directory (the client records the host key in `~/.ssh/known_hosts`) and
//! hides the SSH agent, which must not race with other tests.

mod common;

use kget::jobs::{DownloadState, JobManager};
use kget::runner::DownloadJob;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tempfile::TempDir;

const SIZE: usize = 1024 * 1024;

const SSHD_PATHS: &[&str] = &["/usr/sbin/sshd", "/usr/local/sbin/sshd", "/sbin/sshd"];

/// `sshd -D` on 127.0.0.1, killed on drop.
struct Sshd {
    child: Child,
    port: u16,
}

impl Drop for Sshd {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn keygen(path: &Path) -> bool {
    Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-f"])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// Start sshd with a host key and `user_key.pub` as the only authorized key.
fn start_sshd(dir: &Path) -> Result<Sshd, String> {
    let sshd = SSHD_PATHS
        .iter()
        .find(|p| Path::new(p).exists())
        .ok_or("no sshd binary")?;
    if !keygen(&dir.join("host_key")) || !keygen(&dir.join("user_key")) {
        return Err("ssh-keygen failed".into());
    }
    let port = free_port();
    let config = dir.join("sshd_config");
    std::fs::write(
        &config,
        format!(
            "Port {port}\nListenAddress 127.0.0.1\nHostKey {d}/host_key\n\
             AuthorizedKeysFile {d}/user_key.pub\nPidFile {d}/sshd.pid\nStrictModes no\n\
             PasswordAuthentication no\nKbdInteractiveAuthentication no\nUsePAM no\n\
             Subsystem sftp internal-sftp\nForceCommand internal-sftp\nPermitTTY no\n\
             AllowTcpForwarding no\nX11Forwarding no\n",
            d = dir.display()
        ),
    )
    .unwrap();
    let child = Command::new(sshd)
        .args(["-D", "-e", "-f"])
        .arg(&config)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot run {sshd}: {e}"))?;
    let mut server = Sshd { child, port };
    let deadline = Instant::now() + Duration::from_secs(10);
    while TcpStream::connect(("127.0.0.1", port)).is_err() {
        if let Ok(Some(status)) = server.child.try_wait() {
            return Err(format!("sshd exited: {status}"));
        }
        if Instant::now() > deadline {
            return Err("sshd did not listen".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(server)
}

/// A TCP proxy to `port` that sends the server's bytes at about 128 KiB/s
/// and counts them per connection. A link this slow is where a stop used to
/// wait seconds for the close replies queued behind data in flight.
struct SlowProxy {
    port: u16,
    sent: Arc<Mutex<Vec<Arc<AtomicU64>>>>,
}

impl SlowProxy {
    fn start(target: u16) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let sent = Arc::new(Mutex::new(Vec::new()));
        let all = sent.clone();
        std::thread::spawn(move || {
            for client in listener.incoming() {
                let Ok(client) = client else { return };
                let Ok(server) = TcpStream::connect(("127.0.0.1", target)) else {
                    continue;
                };
                let counter = Arc::new(AtomicU64::new(0));
                all.lock().unwrap().push(counter.clone());
                let (c2, s2) = (client.try_clone().unwrap(), server.try_clone().unwrap());
                std::thread::spawn(move || pump(c2, s2, None));
                std::thread::spawn(move || pump(server, client, Some(counter)));
            }
        });
        Self { port, sent }
    }

    /// Bytes sent to the client on each connection so far, in order.
    fn sent(&self) -> Vec<u64> {
        self.sent
            .lock()
            .unwrap()
            .iter()
            .map(|c| c.load(Ordering::SeqCst))
            .collect()
    }
}

fn pump(mut from: TcpStream, mut to: TcpStream, slow: Option<Arc<AtomicU64>>) {
    let mut buf = [0u8; 8 * 1024];
    loop {
        let n = match from.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        if to.write_all(&buf[..n]).is_err() {
            break;
        }
        if let Some(count) = &slow {
            count.fetch_add(n as u64, Ordering::SeqCst);
            // 8 KiB every 64 ms.
            std::thread::sleep(Duration::from_millis(64 * n as u64 / buf.len() as u64));
        }
    }
    let _ = to.shutdown(Shutdown::Both);
    let _ = from.shutdown(Shutdown::Both);
}

fn user() -> String {
    std::env::var("USER")
        .ok()
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| {
            let out = Command::new("id").arg("-un").output().unwrap();
            String::from_utf8(out.stdout).unwrap().trim().to_string()
        })
}

fn part_len(out: &Path) -> u64 {
    std::fs::metadata(kget::download::part_path_for(out))
        .map(|m| m.len())
        .unwrap_or(0)
}

fn wait_for(what: &str, timeout: Duration, mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + timeout;
    while !cond() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn stop_and_time(m: &JobManager, id: u64, pause: bool) -> Duration {
    let t0 = Instant::now();
    let state = if pause {
        m.pause(id).unwrap();
        DownloadState::Paused
    } else {
        m.cancel(id).unwrap();
        DownloadState::Cancelled
    };
    wait_for("the job to stop", Duration::from_secs(20), || {
        m.get(id).unwrap().state == state
    });
    t0.elapsed()
}

#[test]
fn sftp_pause_cancel_and_resume_against_a_local_sshd() {
    let root = TempDir::new().unwrap();
    let sshd_dir = root.path().join("sshd");
    let home = root.path().join("home");
    let dl = root.path().join("dl");
    for d in [&sshd_dir, &home, &dl] {
        std::fs::create_dir_all(d).unwrap();
    }
    let server = match start_sshd(&sshd_dir) {
        Ok(s) => s,
        Err(why) => {
            eprintln!("skipped: no local SSH server ({why})");
            return;
        }
    };
    // SAFETY: the only test in this binary, before any download thread runs.
    unsafe {
        std::env::set_var("HOME", &home);
        std::env::set_var("KGET_KEYCHAIN", "off");
        std::env::remove_var("SSH_AUTH_SOCK");
    }

    let data: Vec<u8> = (0..SIZE).map(|i| (i * 31 % 251) as u8).collect();
    let remote = sshd_dir.join("file.bin");
    std::fs::write(&remote, &data).unwrap();
    let proxy = SlowProxy::start(server.port);

    common::isolate();
    let mut config = kget::Config::default();
    config.sftp.key_path = Some(sshd_dir.join("user_key").to_string_lossy().into_owned());
    let sftp_config = config.clone();
    let both_config = config.clone();
    let m = JobManager::with_concurrency(config, 1);
    m.set_record_history(false);
    let job = |name: &str| -> (DownloadJob, PathBuf) {
        let out = dl.join(name);
        let mut job = DownloadJob::new(format!(
            "sftp://{}@127.0.0.1:{}{}",
            user(),
            proxy.port,
            remote.display()
        ));
        job.output = Some(out.to_string_lossy().into_owned());
        job.retries = 1;
        (job, out)
    };

    // Pause mid-file, then resume from the partial file.
    let (j, out) = job("paused.bin");
    let id = m.submit(j);
    wait_for("128 KiB", Duration::from_secs(30), || {
        part_len(&out) >= 128 * 1024
    });
    let took = stop_and_time(&m, id, true);
    assert!(took < Duration::from_secs(1), "pause took {took:?}");
    let kept = part_len(&out);
    assert!(kept > 0 && kept < SIZE as u64, "partial file kept: {kept}");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(part_len(&out), kept, "nothing is written after the pause");

    m.resume(id).unwrap();
    let info = m.wait(id, Some(Duration::from_secs(60))).unwrap();
    assert_eq!(info.state, DownloadState::Completed, "{:?}", info.error);
    assert_eq!(std::fs::read(&out).unwrap(), data);
    let sent = proxy.sent();
    assert_eq!(
        sent.len(),
        2,
        "one connection before and one after the pause"
    );
    // A restart from byte 0 would send the whole file again.
    let missing = SIZE as u64 - kept;
    assert!(
        sent[1] < missing + 128 * 1024,
        "the resume sent {} bytes for the {missing} missing",
        sent[1]
    );

    // Cancel mid-file keeps the partial file.
    let (j, out) = job("cancelled.bin");
    let id = m.submit(j);
    wait_for("128 KiB", Duration::from_secs(30), || {
        part_len(&out) >= 128 * 1024
    });
    let took = stop_and_time(&m, id, false);
    assert!(took < Duration::from_secs(1), "cancel took {took:?}");
    let kept = part_len(&out);
    assert!(kept > 0 && kept < SIZE as u64, "partial file kept: {kept}");
    assert!(!out.exists());

    // A job paused before it started does not continue a `.part` that is
    // already there: it is of another link.
    let (j, out) = job("never-started.bin");
    let id = m.submit_scheduled(j, Some(m.now() + 3600));
    m.pause(id).unwrap();
    let mut info = m.remove(id).unwrap();
    info.scheduled_at = None;
    let part = kget::download::part_path_for(&out);
    std::fs::write(part, vec![b'T'; 100_000]).unwrap();
    assert!(m.restore(info));
    m.resume(id).unwrap();
    let info = m.wait(id, Some(Duration::from_secs(60))).unwrap();
    assert_eq!(info.state, DownloadState::Completed, "{:?}", info.error);
    assert!(std::fs::read(&out).unwrap() == data, "another file's bytes");

    // `Rename`: the file that is there is kept, in the queue and without it.
    let (mut j, out) = job("there.bin");
    std::fs::write(&out, "theirs").unwrap();
    j.overwrite = kget::OverwritePolicy::Rename;
    let info = m.wait(m.submit(j.clone()), Some(Duration::from_secs(60)));
    let info = info.unwrap();
    assert_eq!(info.state, DownloadState::Completed, "{:?}", info.error);
    let mut ctx = kget::runner::RunContext::new(sftp_config);
    ctx.record_history = false;
    let quiet = kget::runner::Reporter::quiet();
    kget::runner::run_job(&j, &ctx, &quiet).unwrap();
    assert_eq!(std::fs::read(&out).unwrap(), b"theirs");
    for free in ["there (1).bin", "there (2).bin"] {
        assert!(std::fs::read(dl.join(free)).unwrap() == data, "{free}");
    }

    // The same name at the same time, and a file that another program creates
    // during the download.
    let two = JobManager::with_concurrency(both_config, 2);
    two.set_record_history(false);
    let (j, out) = job("both.bin");
    let mut other = j.clone();
    other.url = other.url.replace("file.bin", "other.bin");
    let reversed: Vec<u8> = data.iter().rev().copied().collect();
    std::fs::write(sshd_dir.join("other.bin"), &reversed).unwrap();
    let ids = [two.submit(j), two.submit(other)];
    wait_for("some bytes", Duration::from_secs(30), || part_len(&out) > 0);
    std::fs::write(&out, "theirs").unwrap();
    for (id, want) in ids.into_iter().zip([&data, &reversed]) {
        let info = two.wait(id, Some(Duration::from_secs(90))).unwrap();
        assert_eq!(info.state, DownloadState::Completed, "{:?}", info.error);
        let path = info.path.unwrap();
        assert!(std::fs::read(&path).unwrap() == *want, "{path}");
    }
    assert_eq!(std::fs::read(&out).unwrap(), b"theirs");

    // `--sha256` is computed from the file, not taken on trust (KGE-105):
    // the right hash passes, a wrong one fails and removes the file.
    let real = kget::checksum::compute_checksum(&remote, &kget::ChecksumAlgorithm::Sha256).unwrap();
    let (mut j, out) = job("checked.bin");
    j.sha256 = Some(real.to_uppercase());
    let info = m.wait(m.submit(j), Some(Duration::from_secs(60))).unwrap();
    assert_eq!(info.state, DownloadState::Completed, "{:?}", info.error);
    assert_eq!(std::fs::read(&out).unwrap(), data);
    // KGE-178: stopped while the complete `.part` was checked. The next run
    // checks it, and does not download it again.
    let (mut j, out) = job("complete.bin");
    j.sha256 = Some(real.clone());
    j.resume = true;
    std::fs::write(kget::download::part_path_for(&out), &data).unwrap();
    let info = m.wait(m.submit(j), Some(Duration::from_secs(60))).unwrap();
    assert_eq!(info.state, DownloadState::Completed, "{:?}", info.error);
    assert!(std::fs::read(&out).unwrap() == data);
    let sent = *proxy.sent().last().unwrap();
    assert!(sent < 128 * 1024, "{sent} bytes were sent again");
    let (mut j, out) = job("wrong.bin");
    j.sha256 = Some("0".repeat(64));
    let info = m.wait(m.submit(j), Some(Duration::from_secs(60))).unwrap();
    assert_eq!(
        info.state,
        DownloadState::Failed,
        "a wrong --sha256 was accepted"
    );
    let err = info.error.unwrap_or_default().to_lowercase();
    assert!(err.contains("checksum") || err.contains("sha"), "{err}");
    assert!(!out.exists());
}
