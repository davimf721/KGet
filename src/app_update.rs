//! `kget update --jsonl --wait-pid <pid>`: how the macOS app updates itself
//! while it is open (KGE-147). The app runs the `kget-bin` inside its own
//! bundle and talks to it over stdin and stdout:
//!
//! 1. The new app is downloaded, checked against the release's
//!    `SHA256SUMS` and copied next to the current one. Events: `update`,
//!    `progress`, `phase` (`verifying`), then `update_ready`.
//! 2. The app writes [`INSTALL`] and a newline to stdin, and quits. If stdin
//!    closes without it (the app quit or gave up), the copy is removed and
//!    nothing changes.
//! 3. Once `<pid>` is gone, a daemon running from the bundle is stopped (its
//!    jobs are saved), the two apps are swapped, and with `--relaunch` the
//!    app is opened again. If the swap fails, the old app is put back and
//!    opened.
//!
//! After `update_ready` nothing is written to stdout, whose reader is gone:
//! step 3 is recorded in `update.log` in the config directory. An app that
//! does not quit within [`QUIT_LIMIT`] is left as it was.

use crate::config::Config;
use crate::events::{JsonEvent, Phase, UpdateEvent};
use crate::self_update::{self as su, Install, UpdateFailed};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The line the app writes to stdin to install the update.
pub const INSTALL: &str = "install";
/// How long the app may take to quit after asking for the update.
pub const QUIT_LIMIT: Duration = Duration::from_secs(60);
const DAEMON_LIMIT: Duration = Duration::from_secs(15);

/// Runs the update for the app with process id `app_pid`; returns the exit
/// code. Failures up to `update_ready` are `error` events: `update_not_app`
/// (this `kget` is not inside `KGet.app`), `update_move_app` (the app is in
/// a place where it cannot be replaced), `update_check_failed` and
/// `update_failed`.
pub fn run(config: &Config, app_pid: u32, relaunch: bool) -> i32 {
    let ready = match prepare(config) {
        Ok(Some(ready)) => ready,
        Ok(None) => {
            JsonEvent::Completed.emit();
            return 0;
        }
        Err((code, message, retryable)) => {
            JsonEvent::Error {
                code: code.into(),
                message,
                retryable,
            }
            .emit();
            return 1;
        }
    };
    UpdateEvent::UpdateReady {
        version: ready.version.clone(),
    }
    .emit();
    if !asked_to_install(std::io::stdin().lock()) {
        return 0; // `ready` removes the copy
    }
    let mut log = Log::open();
    let done = install(
        &ready,
        || wait_for_exit(app_pid, QUIT_LIMIT),
        || stop_daemon_of(&ready.bundle),
        || {
            if relaunch {
                open_app(&ready.bundle)
            }
        },
        &mut |line| log.write(line),
    );
    i32::from(!done)
}

/// The new app, next to the one it replaces; removed if it is not used.
struct Ready {
    bundle: PathBuf,
    fresh: PathBuf,
    version: String,
}

impl Drop for Ready {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.fresh);
    }
}

type Refusal = (&'static str, String, bool);

/// Downloads, checks and copies the new app. `None`: already up to date.
fn prepare(config: &Config) -> Result<Option<Ready>, Refusal> {
    let failed = |e: UpdateFailed| ("update_failed", e.to_string(), true);
    let probe = su::Probe::current().map_err(|e| {
        let message = format!("cannot find the kget executable: {e}");
        ("update_failed", message, false)
    })?;
    if is_translocated(&probe.exe) {
        return Err(move_app());
    }
    let Install::MacApp { bundle } = su::detect(&probe, su::package_owner) else {
        let message = "This kget is not inside KGet.app, so it cannot update the app.";
        return Err(("update_not_app", message.into(), false));
    };
    let parent = bundle.parent().ok_or_else(move_app)?;
    if tempfile::tempfile_in(parent).is_err() {
        return Err(move_app());
    }
    let release = crate::update::latest_release(&config.proxy)
        .map_err(|e| ("update_check_failed", e.to_string(), e.retryable))?;
    UpdateEvent::from_info(&release.info).emit();
    if !release.info.newer {
        return Ok(None);
    }
    let version = release.info.latest.clone();
    let steps = su::plan(
        &Install::MacApp {
            bundle: bundle.clone(),
        },
        &version,
        std::env::consts::OS,
        std::env::consts::ARCH,
        false,
    );
    let asset = match steps.as_slice() {
        [su::Step::ReplaceApp { asset, .. }] => asset,
        [su::Step::Manual(m)] => return Err(("update_manual", m.clone(), false)),
        _ => return Err(("update_failed", "bug: unexpected update plan".into(), false)),
    };
    let work = tempfile::tempdir()
        .map_err(|e| UpdateFailed(format!("cannot create a temporary folder: {e}")))
        .map_err(failed)?;
    let mut meter = Meter::new();
    let dmg = su::fetch_release_file(
        &release,
        &config.proxy,
        asset,
        work.path(),
        &mut |bytes, total| meter.report(bytes, total),
        &|| {
            JsonEvent::Phase {
                phase: Phase::Verifying,
                algorithm: Some("sha256".into()),
            }
            .emit()
        },
    )
    .map_err(failed)?;
    let fresh = su::copy_new_app(dmg.path(), work.path(), &bundle).map_err(failed)?;
    let ready = Ready {
        bundle,
        fresh,
        version,
    };
    check_new_app(&ready).map_err(failed)?;
    Ok(Some(ready))
}

fn move_app() -> Refusal {
    let message = "KGet cannot be replaced where it is now. Move KGet to the Applications folder, \
                   open it from there and try again.";
    ("update_move_app", message.into(), false)
}

/// macOS runs a downloaded app that was never moved from a hidden,
/// read-only copy of its folder.
fn is_translocated(exe: &Path) -> bool {
    exe.components()
        .any(|c| c.as_os_str() == "AppTranslocation")
}

/// The copy is whole, and the version the release announced.
fn check_new_app(ready: &Ready) -> Result<(), UpdateFailed> {
    let found = su::app_version(&ready.fresh);
    if !su::is_kget_app(&ready.fresh) || found.as_deref() != Some(ready.version.as_str()) {
        return Err(UpdateFailed(format!(
            "the downloaded app is not KGet {}; nothing was changed",
            ready.version
        )));
    }
    let valid = Command::new("codesign")
        .args(["--verify", "--deep", "--strict"])
        .arg(&ready.fresh)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !valid {
        return Err(UpdateFailed(
            "the signature of the downloaded app is not valid; nothing was changed".into(),
        ));
    }
    Ok(())
}

fn asked_to_install(mut input: impl BufRead) -> bool {
    let mut line = String::new();
    input.read_line(&mut line).is_ok() && line.trim_end() == INSTALL
}

/// Step 3. The app is opened again unless it never quit.
fn install(
    ready: &Ready,
    app_quit: impl FnOnce() -> bool,
    stop_daemon: impl FnOnce() -> Result<(), String>,
    relaunch: impl FnOnce(),
    log: &mut dyn FnMut(&str),
) -> bool {
    let (bundle, version) = (ready.bundle.display(), &ready.version);
    log(&format!("updating {bundle} to {version}"));
    if !app_quit() || su::app_is_running(&ready.bundle) {
        log("the app did not quit; nothing was changed");
        return false;
    }
    if let Err(e) = stop_daemon() {
        // It keeps its own open files; the new app can still talk to it.
        log(&format!("the daemon was not stopped: {e}"));
    }
    let done = match su::swap_app(&ready.fresh, &ready.bundle) {
        Ok(()) => {
            log(&format!("updated to {version}"));
            true
        }
        Err(e) => {
            log(&format!("not updated: {e}"));
            false
        }
    };
    relaunch();
    done
}

fn is_running(pid: u32) -> bool {
    let Some(pid) = i32::try_from(pid).ok().filter(|p| *p > 0) else {
        return false;
    };
    // SAFETY: signal 0 sends nothing; it only checks that the process exists.
    unsafe { libc::kill(pid, 0) == 0 }
}

fn wait_for_exit(pid: u32, limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    while is_running(pid) {
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    true
}

/// Stops the daemon if its executable is in `bundle`. The new app starts it
/// again and its jobs go on. A daemon of another kget is left alone.
fn stop_daemon_of(bundle: &Path) -> Result<(), String> {
    use crate::daemon::{DaemonPaths, client::DaemonClient};
    let paths = DaemonPaths::resolve().map_err(|e| e.to_string())?;
    let Some(pid) = paths.read_pid().filter(|p| is_running(*p)) else {
        return Ok(());
    };
    if !executable_of(pid).is_some_and(|exe| is_inside(&exe, bundle)) {
        return Ok(());
    }
    let client = DaemonClient::connect(&paths).map_err(|e| e.message)?;
    client.shutdown().map_err(|e| e.message)?;
    if !wait_for_exit(pid, DAEMON_LIMIT) {
        return Err("it did not stop in time".into());
    }
    Ok(())
}

fn is_inside(exe: &Path, bundle: &Path) -> bool {
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    real(exe).starts_with(real(bundle))
}

fn executable_of(pid: u32) -> Option<PathBuf> {
    let out = Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "comm="])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    let path = String::from_utf8(out.stdout).ok()?;
    let path = path.trim_end_matches('\n');
    (!path.is_empty()).then(|| PathBuf::from(path))
}

fn open_app(bundle: &Path) {
    let _ = crate::system_open::open(crate::system_open::Action::Open, bundle.as_os_str());
}

/// `progress` events, at most five a second.
struct Meter {
    start: Instant,
    last: Option<Instant>,
}

impl Meter {
    fn new() -> Self {
        Self {
            start: Instant::now(),
            last: None,
        }
    }

    fn report(&mut self, bytes: u64, total: Option<u64>) {
        let done = total == Some(bytes);
        if !done
            && self
                .last
                .is_some_and(|t| t.elapsed() < Duration::from_millis(200))
        {
            return;
        }
        self.last = Some(Instant::now());
        let speed = (bytes as f64 / self.start.elapsed().as_secs_f64().max(0.001)) as u64;
        let fraction = total.filter(|t| *t > 0).map(|t| bytes as f64 / t as f64);
        JsonEvent::Progress {
            bytes,
            total,
            percent: fraction.map(|f| f * 100.0),
            speed_bps: speed,
            eta_secs: total
                .filter(|_| speed > 0)
                .map(|t| t.saturating_sub(bytes) / speed),
            progress: fraction,
        }
        .emit();
    }
}

/// `update.log`, started again on every update.
struct Log(Option<std::fs::File>);

impl Log {
    fn open() -> Self {
        let path = crate::config::config_dir().map(|d| d.join("update.log"));
        Self(path.ok().and_then(|p| std::fs::File::create(p).ok()))
    }

    fn write(&mut self, line: &str) {
        if let Some(file) = &mut self.0 {
            let _ = writeln!(file, "{line}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(path: &Path, content: &str) {
        std::fs::create_dir_all(path.join("Contents/MacOS")).unwrap();
        std::fs::write(path.join("Contents/MacOS/KGet"), content).unwrap();
    }

    /// An installed "old" app and a prepared "new" one.
    fn ready(dir: &Path) -> Ready {
        let ready = Ready {
            bundle: dir.join("KGet.app"),
            fresh: dir.join(su::FRESH_APP),
            version: "9.9.9".into(),
        };
        app(&ready.bundle, "old");
        app(&ready.fresh, "new");
        ready
    }

    fn installed(dir: &Path) -> String {
        std::fs::read_to_string(dir.join("KGet.app/Contents/MacOS/KGet")).unwrap()
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn swaps_the_app_after_it_quits_and_the_daemon_stops_then_opens_it() {
        let dir = tempfile::tempdir().unwrap();
        let order = std::cell::RefCell::new(Vec::new());
        let r = ready(dir.path());
        let done = install(
            &r,
            || {
                order.borrow_mut().push("quit".to_string());
                true
            },
            || {
                order.borrow_mut().push(installed(dir.path()));
                Ok(())
            },
            || order.borrow_mut().push(installed(dir.path())),
            &mut |_| {},
        );
        drop(r);
        assert!(done);
        assert_eq!(*order.borrow(), ["quit", "old", "new"]);
        assert_eq!(names(dir.path()), ["KGet.app"]);
    }

    #[test]
    fn an_app_that_does_not_quit_stays_and_is_not_opened_again() {
        let dir = tempfile::tempdir().unwrap();
        let r = ready(dir.path());
        let mut log = Vec::new();
        let done = install(
            &r,
            || false,
            || panic!("the daemon was stopped"),
            || panic!("the app was opened"),
            &mut |l| log.push(l.to_string()),
        );
        drop(r);
        assert!(!done);
        assert_eq!(installed(dir.path()), "old");
        assert_eq!(names(dir.path()), ["KGet.app"], "the copy was left behind");
        assert!(log.last().unwrap().contains("did not quit"), "{log:?}");
    }

    #[test]
    fn a_failed_swap_keeps_the_old_app_and_opens_it() {
        let dir = tempfile::tempdir().unwrap();
        let r = ready(dir.path());
        std::fs::remove_dir_all(&r.fresh).unwrap(); // the second rename fails
        let opened = std::cell::Cell::new(false);
        let done = install(
            &r,
            || true,
            || Err("frozen".into()), // must not stop the update either
            || opened.set(true),
            &mut |_| {},
        );
        assert!(!done);
        assert!(opened.get());
        assert_eq!(installed(dir.path()), "old");
        assert_eq!(names(dir.path()), ["KGet.app"]);
    }

    #[test]
    fn installs_only_when_told_to() {
        assert!(asked_to_install("install\n".as_bytes()));
        for other in ["", "\n", "install now\n", "quit\n"] {
            assert!(!asked_to_install(other.as_bytes()), "{other:?}");
        }
    }

    #[test]
    fn waits_for_a_process_and_gives_up_on_time() {
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();
        let pid = child.id();
        assert!(!wait_for_exit(pid, Duration::from_millis(300)));
        assert!(
            executable_of(pid).is_some_and(|p| p.ends_with("sleep")),
            "{:?}",
            executable_of(pid)
        );
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(wait_for_exit(pid, Duration::from_secs(5)));
        assert!(!is_running(0), "0 is the whole process group");
    }

    #[test]
    fn a_daemon_of_another_kget_is_not_ours() {
        let bundle = Path::new("/Applications/KGet.app");
        let inside = "/Applications/KGet.app/Contents/MacOS/kget-bin";
        assert!(is_inside(Path::new(inside), bundle));
        for other in ["/opt/homebrew/bin/kget", "/Applications/KGet.app.old/kget"] {
            assert!(!is_inside(Path::new(other), bundle), "{other}");
        }
    }

    #[test]
    fn recognizes_a_translocated_app() {
        let path =
            "/private/var/folders/x/T/AppTranslocation/6F60/d/KGet.app/Contents/MacOS/kget-bin";
        assert!(is_translocated(Path::new(path)));
        assert!(!is_translocated(Path::new("/Applications/KGet.app")));
    }

    #[test]
    fn refuses_a_download_that_is_not_the_announced_version() {
        let dir = tempfile::tempdir().unwrap();
        let e = check_new_app(&ready(dir.path())).unwrap_err();
        assert!(e.to_string().contains("not KGet 9.9.9"), "{e}");
    }
}
