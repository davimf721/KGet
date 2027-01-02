//! `kget update --jsonl --wait-pid <pid>`: how a desktop app updates itself
//! while it is open. The macOS app runs the `kget-bin` inside its bundle
//! (KGE-147); the Windows and Linux app calls [`start`], which runs its own
//! executable in a hidden mode (KGE-148). Both talk over stdin and stdout:
//!
//! 1. The new version is downloaded and checked against the release's
//!    `SHA256SUMS`. Events: `update`, `progress`, `phase` (`verifying`),
//!    then `update_ready`. Closing stdin cancels, and nothing is left.
//! 2. The app writes [`INSTALL`] and a newline to stdin, and quits. If stdin
//!    closes without it, nothing changes.
//! 3. Once `<pid>` is gone, a daemon of this installation is stopped (its
//!    jobs are saved), the new version is put in place, and with
//!    `--relaunch` the app is opened again. If that fails, the old version
//!    is kept and opened. The browser extension may start the old daemon
//!    again meanwhile: it is stopped too, and the new one started.
//!
//! What step 3 does depends on how KGet was installed ([`Change`]):
//!
//! | Installation | Change |
//! |---|---|
//! | `KGet.app` | the two apps are swapped |
//! | a binary copied by hand, an AppImage | the files are replaced, all or none |
//! | the `.msi` (also from winget) | `msiexec` installs the new one; Windows asks for permission |
//! | Scoop | `scoop update kget` |
//! | the `.deb` | `pkexec apt-get install`; the system asks for the password |
//!
//! For the others (AUR, Nix, rpm, `cargo install`, ...) [`support`] gives
//! the command to show instead.
//!
//! After `update_ready` nothing is written to stdout, whose reader is gone:
//! step 3 is recorded in `update.log` in the config directory, and its
//! result is what [`last_result`] gives to the app that opens next. An app
//! that does not quit within [`QUIT_LIMIT`] is left as it was.
//!
//! On Windows a running executable cannot be replaced, so the update runs
//! from a copy outside the installation; from an AppImage too, whose files
//! are gone once the app quits. There, `kget update --wait-pid` starts that
//! copy with the same stdin and stdout and ends at once: read the events
//! until stdout closes.

use crate::config::Config;
use crate::events::{JsonEvent, Phase, UpdateEvent};
use crate::self_update::{self as su, Install, UpdateFailed};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

/// The line the app writes to stdin to install the update.
pub const INSTALL: &str = "install";
/// How long the app may take to quit after asking for the update.
pub const QUIT_LIMIT: Duration = Duration::from_secs(60);
const DAEMON_LIMIT: Duration = Duration::from_secs(15);
/// A download that does not notice a cancellation (a stalled server) is
/// ended after this long.
const CANCEL_LIMIT: Duration = Duration::from_secs(3);
const RESULT_FILE: &str = "update-result.json";
const COPY_PREFIX: &str = "update-engine-";

/// The process is `kget-gui`, not `kget` (see [`this_is_the_app`]).
static IS_APP: AtomicBool = AtomicBool::new(false);

/// `kget-gui` calls this first: its executable is the desktop app whatever
/// its file is called, and an update must not put `kget` there.
pub fn this_is_the_app() {
    IS_APP.store(true, Ordering::Relaxed);
}

/// What the app can offer when there is a new version.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Support {
    /// [`start`] can update this installation
    Button,
    /// Something else updates it: `message` says what, and `command`, if
    /// there is one, is what to run in a terminal
    Command {
        command: Option<String>,
        message: String,
    },
}

/// Can the app update this installation? No network; on Linux it asks the
/// package manager who owns the executable, so call it off the UI thread.
pub fn support() -> Support {
    match su::Probe::current() {
        Ok(probe) => support_of(
            &probe,
            &su::detect(&probe, su::package_owner),
            IS_APP.load(Ordering::Relaxed),
        ),
        Err(e) => Support::Command {
            command: None,
            message: format!("cannot find the kget executable: {e}"),
        },
    }
}

/// How the update that the last app asked for ended.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub struct LastUpdate {
    /// The version it was going to install
    pub version: String,
    pub updated: bool,
    /// When updated: `update_restart`, if Windows has to restart to finish,
    /// `update_old_daemon`, if the daemon of the old version goes on, or
    /// nothing. When not: `update_cancelled` (the password or permission
    /// window was closed), `update_no_permission`, `update_app_open` (the
    /// app did not quit; it was not opened again), `update_scoop_behind` (Scoop
    /// does not have that version yet), `update_in_use` (Scoop and the
    /// `.msi` do not update while another kget runs), `update_bad_checksum`
    /// or `update_failed`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    pub message: String,
}

/// The result of the last update, once: the next call gives `None`. Ask
/// when the app opens, and when the process of [`start`] ends after
/// [`INSTALL`] while the app is still open.
pub fn last_result() -> Option<LastUpdate> {
    let path = crate::config::config_dir().ok()?.join(RESULT_FILE);
    let text = std::fs::read(&path).ok()?;
    let _ = std::fs::remove_file(path);
    serde_json::from_slice(&text).ok()
}

/// Starts the update of this app and returns the process: read its events
/// from stdout and write [`INSTALL`] to its stdin, or close stdin to cancel
/// (killing it instead may leave the download behind until the next
/// update). `relaunch`: open the app again afterwards.
pub fn start(relaunch: bool) -> std::io::Result<Child> {
    let mut args = EngineArgs {
        app_pid: std::process::id(),
        relaunch,
        installed: None,
        app: IS_APP.load(Ordering::Relaxed),
    };
    let probe = su::Probe::current()?;
    let in_appimage = probe
        .appdir
        .as_ref()
        .is_some_and(|d| probe.exe.starts_with(d));
    let program = if cfg!(windows) || in_appimage {
        args.installed = Some(probe.exe);
        copy_outside(&std::env::current_exe()?)?
    } else {
        std::env::current_exe()?
    };
    let mut command = Command::new(program);
    command
        .args(args.command_line())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    outlive_the_app(&mut command);
    command.spawn()
}

/// What the hidden modes of `kget` and `kget-gui` get.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineArgs {
    /// The app to wait for
    pub app_pid: u32,
    /// Open the app again
    pub relaunch: bool,
    /// The installed executable, when a copy of it is running
    pub installed: Option<PathBuf>,
    /// The executable is `kget-gui`
    pub app: bool,
}

impl EngineArgs {
    fn command_line(&self) -> Vec<std::ffi::OsString> {
        let mut args: Vec<std::ffi::OsString> = if self.app {
            vec!["--update-app".into()]
        } else {
            vec!["update".into(), "--jsonl".into()]
        };
        args.push("--wait-pid".into());
        args.push(self.app_pid.to_string().into());
        if self.relaunch {
            args.push("--relaunch".into());
        }
        if let Some(exe) = &self.installed {
            args.push("--installed-exe".into());
            args.push(exe.into());
        }
        args
    }
}

/// Runs the update for the app with process id `app_pid`; returns the exit
/// code. See [`run_engine`].
pub fn run(config: &Config, app_pid: u32, relaunch: bool) -> i32 {
    let args = EngineArgs {
        app_pid,
        relaunch,
        installed: None,
        app: false,
    };
    run_engine(config, &args)
}

/// The update. Failures up to `update_ready` are `error` events:
/// `update_not_app` (this `kget` has no app to update), `update_move_app`
/// (macOS: the app is in a place where it cannot be replaced),
/// `update_no_permission` (its folder cannot be written),
/// `update_no_pkexec` (nothing to ask for the password with),
/// `update_manual` (see [`support`]), `update_check_failed`,
/// `update_in_use` (the `.msi`: another kget of the installation is open),
/// `update_bad_checksum` and `update_failed`.
pub fn run_engine(config: &Config, args: &EngineArgs) -> i32 {
    remove_old_copies();
    if cfg!(windows) && args.installed.is_none() {
        return match run_from_a_copy(args) {
            Ok(()) => 0,
            Err(e) => refuse(failed(format!("cannot start the update: {e}"))),
        };
    }
    #[cfg(windows)]
    {
        // A folder that a process is in cannot be replaced, and the app
        // usually starts in its own.
        let _ = std::env::set_current_dir(std::env::temp_dir());
    }
    let app = Orders::listen();
    let ready = match prepare(config, args, &app) {
        // What was prepared is removed.
        Ok(Some(_)) if app.cancelled() => return 0,
        Ok(Some(ready)) => ready,
        Ok(None) => {
            JsonEvent::Completed.emit();
            return 0;
        }
        // The download was stopped on purpose; other reasons are still told.
        Err(("update_failed", ..)) if app.cancelled() => return 0,
        Err(refusal) => return refuse(refusal),
    };
    UpdateEvent::UpdateReady {
        version: ready.version.clone(),
    }
    .emit();
    if !app.asked_to_install() {
        return 0;
    }
    if let Ok(dir) = crate::config::config_dir() {
        let _ = std::fs::remove_file(dir.join(RESULT_FILE));
    }
    let mut log = Log::open();
    let Ready {
        app,
        version,
        change,
        work,
    } = ready;
    let (owned, kget) = (change.owned(&app), app.kget.clone());
    let msi = matches!(change, Change::Msi(_));
    let start_daemon = || match &kget {
        Some(kget) => crate::daemon::client::spawn_daemon(kget, &[])
            .map(|_| ())
            .map_err(|e| e.to_string()),
        None => Ok(()), // the macOS app starts it
    };
    let daemon_pid = || crate::daemon::DaemonPaths::resolve().ok()?.read_pid();
    let asked = std::cell::Cell::new(None);
    let steps = Steps {
        app_quit: Box::new(|| wait_for_exit(args.app_pid, QUIT_LIMIT) && !app.is_open()),
        stop_daemon: Box::new(|| {
            asked.set(daemon_pid());
            stop_daemon_of(&owned)
        }),
        change: Box::new(|| change.apply(&app, &version)),
        start_daemon: Box::new(start_daemon),
        renew_daemon: Box::new(|stopped, stuck| {
            if kget.is_none() {
                return Ok(None); // the macOS app looks at its version
            }
            let paths = crate::daemon::DaemonPaths::resolve().map_err(|e| e.to_string())?;
            if stuck && is_still_there(asked.get(), daemon_pid(), is_running) {
                // Not once more: the app waits to be opened.
                // Nor does it say which version it is.
                return Ok(Some("the old version".into()));
            }
            renew_daemon(
                &version,
                // One that was stuck did stop, only later.
                stopped || stuck,
                |limit| daemon_that_answers(&paths, limit),
                |daemon| whose_daemon(daemon, &owned, msi),
                |daemon| stop_daemon(&paths, daemon.pid),
                start_daemon,
            )
        }),
        record: Box::new(write_result),
        relaunch: Box::new(|| if args.relaunch { app.open() } else { Ok(()) }),
    };
    let done = install(&app.exe, &version, steps, &mut |line| log.write(line));
    drop(work);
    i32::from(!done)
}

type Refusal = (&'static str, String, bool);

fn failed(message: impl ToString) -> Refusal {
    ("update_failed", message.to_string(), true)
}

fn refuse((code, message, retryable): Refusal) -> i32 {
    JsonEvent::Error {
        code: code.into(),
        message,
        retryable,
    }
    .emit();
    1
}

/// What the app says on stdin.
struct Orders {
    install: mpsc::Receiver<bool>,
    cancelled: Arc<AtomicBool>,
    network: Arc<Mutex<Network>>,
}

/// Is the update waiting for a server? Such a wait can last a minute, so a
/// cancelled update does not wait: it ends the process.
enum Network {
    /// With the folder of the download, once there is one
    Waiting(Option<PathBuf>),
    /// Between downloads and the end; what is done there removes its files
    Done,
}

impl Orders {
    fn listen() -> Self {
        let (tx, install) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let network = Arc::new(Mutex::new(Network::Waiting(None)));
        let (flag, state) = (cancelled.clone(), network.clone());
        std::thread::spawn(move || {
            let yes = asked_to_install(std::io::stdin().lock());
            flag.store(!yes, Ordering::Relaxed);
            let _ = tx.send(yes);
            if yes {
                return;
            }
            std::thread::sleep(CANCEL_LIMIT);
            // Held to the end: nothing starts to download meanwhile.
            let state = state.lock().unwrap_or_else(|e| e.into_inner());
            if let Network::Waiting(folder) = &*state {
                if let Some(folder) = folder {
                    let _ = std::fs::remove_dir_all(folder);
                }
                std::process::exit(0);
            }
        });
        Self {
            install,
            cancelled,
            network,
        }
    }

    fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    fn asked_to_install(&self) -> bool {
        self.install.recv().unwrap_or(false)
    }

    /// Before each request.
    fn go_on(&self) -> Result<(), Refusal> {
        if self.cancelled() {
            return Err(failed("the update was cancelled"));
        }
        Ok(())
    }

    /// Creates the folder of the download, unless the update was cancelled.
    fn work_folder(&self, beside: Option<&Path>) -> Result<tempfile::TempDir, Refusal> {
        let mut network = self.network.lock().unwrap_or_else(|e| e.into_inner());
        self.go_on()?;
        let work = work_folder(beside)?;
        *network = Network::Waiting(Some(work.path().to_path_buf()));
        Ok(work)
    }

    fn downloaded(&self) {
        *self.network.lock().unwrap_or_else(|e| e.into_inner()) = Network::Done;
    }
}

/// The app that is opened again, where it will be after the update.
#[derive(Debug, Clone, PartialEq, Eq)]
struct App {
    /// Its executable, or `KGet.app`
    exe: PathBuf,
    /// `--gui` when it is `kget`
    args: Vec<&'static str>,
    /// The `kget` that a stopped daemon is started with
    kget: Option<PathBuf>,
}

impl App {
    /// Is a second one still open? Only macOS can tell; elsewhere the app is
    /// one process, the one that was waited for.
    fn is_open(&self) -> bool {
        cfg!(target_os = "macos") && su::app_is_running(&self.exe)
    }

    fn open(&self) -> Result<(), String> {
        use crate::system_open::{Action, allow, open};
        if cfg!(target_os = "macos") {
            return open(Action::Open, self.exe.as_os_str())
                .map(|_| ())
                .map_err(|e| e.to_string());
        }
        // A test only records it.
        if !allow(Action::Open, self.exe.as_os_str()).map_err(|e| e.to_string())? {
            return Ok(());
        }
        let mut command = Command::new(&self.exe);
        command
            .args(&self.args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // Of the AppImage that quit; the new one sets its own.
        for name in ["APPIMAGE", "APPDIR", "ARGV0", "OWD"] {
            command.env_remove(name);
        }
        outlive_the_app(&mut command);
        command.spawn().map(|_| ()).map_err(|e| e.to_string())
    }
}

/// A new version, ready to be put in place; what is not used is removed.
struct Ready {
    app: App,
    version: String,
    change: Change,
    /// Holds the downloaded files
    work: Option<tempfile::TempDir>,
}

/// How the new version is put in place.
enum Change {
    /// `fresh` takes the place of the app
    #[cfg(target_os = "macos")]
    MacApp { fresh: FreshApp },
    /// Each file goes to its path
    Files(Vec<(tempfile::NamedTempFile, PathBuf)>),
    /// `msiexec`
    Msi(Package),
    /// `scoop update kget`; the folder is Scoop's `apps/kget`
    Scoop { folder: PathBuf },
    /// `apt-get install`, through this `pkexec` unless already root
    Deb {
        package: Package,
        pkexec: Option<PathBuf>,
    },
}

/// A downloaded installer. It is checked again right before it runs with
/// more rights than KGet has.
struct Package {
    path: PathBuf,
    name: String,
    sha256: String,
}

impl Package {
    fn check(&self) -> Result<(), Failed> {
        su::check_sum(&self.path, &self.name, &self.sha256)
            .map_err(|e| Failed::new("update_bad_checksum", e))
    }
}

/// The new `KGet.app`, next to the old one.
#[cfg(target_os = "macos")]
struct FreshApp(PathBuf);

#[cfg(target_os = "macos")]
impl Drop for FreshApp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Why the new version is not in place.
#[derive(Debug, PartialEq, Eq)]
struct Failed {
    code: &'static str,
    message: String,
}

impl Failed {
    fn new(code: &'static str, message: impl ToString) -> Self {
        let message = message.to_string();
        Self { code, message }
    }
}

impl From<UpdateFailed> for Failed {
    fn from(e: UpdateFailed) -> Self {
        Self::new("update_failed", e)
    }
}

impl Change {
    /// The files and folders whose daemon has to stop.
    fn owned(&self, app: &App) -> Vec<PathBuf> {
        match self {
            #[cfg(target_os = "macos")]
            Change::MacApp { .. } => vec![app.exe.clone()],
            Change::Scoop { folder } => vec![folder.clone()],
            _ => app.kget.iter().chain([&app.exe]).cloned().collect(),
        }
    }

    fn apply(self, app: &App, version: &str) -> Result<Done, Failed> {
        let mut scoop = None;
        let out = match self {
            #[cfg(target_os = "macos")]
            Change::MacApp { fresh } => {
                su::swap_app(&fresh.0, &app.exe)?;
                return Ok(Done::Updated);
            }
            Change::Files(files) => {
                su::replace_all(files)?;
                return Ok(Done::Updated);
            }
            Change::Msi(package) => {
                // Again: one may have been opened after the download.
                if let Some(message) = su::others_open(&app.exe, true, &[])? {
                    return Err(Failed::new(su::IN_USE, message));
                }
                package.check()?;
                let mut msiexec = Command::new(find("msiexec")?);
                msiexec.arg("/i").arg(&package.path);
                msiexec.args(su::MSI_OPTIONS);
                let out = run_installer(msiexec, "the installer", msi_exit)?;
                if out.done == Done::Restart {
                    // A file in use is still the old one: do not look at it.
                    return Ok(Done::Restart);
                }
                out
            }
            Change::Scoop { folder } => {
                let mut powershell = Command::new(find("powershell")?);
                powershell.args(["-NoProfile", "-NonInteractive", "-Command"]);
                // The first one brings the list of new versions.
                powershell.arg("scoop update; scoop update kget");
                // Modules of PowerShell 7 break the Scoop of Windows
                // PowerShell (see `self_update::window_environment`).
                powershell.env_remove("PSModulePath");
                scoop = Some(folder);
                run_installer(powershell, "Scoop", |_| None)?
            }
            Change::Deb { package, pkexec } => {
                package.check()?;
                let mut command = match &pkexec {
                    Some(pkexec) => {
                        let mut c = Command::new(pkexec);
                        c.arg("apt-get");
                        c
                    }
                    None => Command::new("apt-get"),
                };
                command.args(["install", "-y", "-o", "DPkg::Lock::Timeout=60"]);
                command.arg(&package.path);
                let explain = if pkexec.is_some() {
                    pkexec_exit
                } else {
                    |_| None
                };
                run_installer(command, "apt-get", explain)?
            }
        };
        // A package manager may succeed without having the new version.
        let found = version_of(&app.exe);
        if found.as_deref() == Some(version) {
            return Ok(Done::Updated);
        }
        if let Some(why) = scoop.and_then(|f| scoop_did_nothing(&out.text, &f, version)) {
            return Err(why);
        }
        let message = format!(
            "the installer finished, but the version installed is {}. {}",
            found.as_deref().unwrap_or("unknown"),
            out.end
        );
        Err(Failed::new("update_failed", message.trim_end()))
    }
}

/// How a change that worked ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Done {
    Updated,
    /// Windows has to restart to put the last files in place
    Restart,
}

/// Why Scoop ended without an error and without the new version, if known.
fn scoop_did_nothing(text: &str, folder: &Path, version: &str) -> Option<Failed> {
    // `test_running_process` of Scoop, which gives no exit code of its own.
    if text.contains("Running process detected") {
        let message = "a kget is still running, maybe for the browser extension; close the \
                       browser and try again";
        return Some(Failed::new("update_in_use", message));
    }
    scoop_is_behind(folder, version).then(|| {
        Failed::new(
            "update_scoop_behind",
            format!("Scoop does not have KGet {version} yet; try again tomorrow"),
        )
    })
}

/// Do Scoop's lists have KGet, but not `version`? `folder` is `apps/kget`.
fn scoop_is_behind(folder: &Path, version: &str) -> bool {
    let Some(buckets) = folder.ancestors().nth(2).map(|root| root.join("buckets")) else {
        return false;
    };
    let mut found = false;
    for bucket in std::fs::read_dir(buckets).into_iter().flatten().flatten() {
        for list in ["bucket/kget.json", "kget.json"] {
            let Ok(text) = std::fs::read(bucket.path().join(list)) else {
                continue;
            };
            let list: serde_json::Value = serde_json::from_slice(&text).unwrap_or_default();
            if list["version"] == version {
                return false;
            }
            found |= list["version"].is_string();
        }
    }
    found
}

fn find(program: &str) -> Result<PathBuf, Failed> {
    su::find_program(program, std::env::var_os("PATH").as_deref())
        .ok_or_else(|| Failed::new("update_failed", format!("{program} not found")))
}

/// An installer that worked.
#[derive(Debug)]
struct Installed {
    done: Done,
    /// What it wrote, and the last lines of that
    text: String,
    end: String,
}

/// Runs an installer without a window of its own. `explain` knows the exit
/// codes that say more than "failed".
fn run_installer(
    mut command: Command,
    name: &str,
    explain: impl Fn(i32) -> Option<Result<Done, Failed>>,
) -> Result<Installed, Failed> {
    no_window(&mut command);
    let out = command
        .stdin(Stdio::null())
        .output()
        .map_err(|e| Failed::new("update_failed", format!("cannot run {name}: {e}")))?;
    let text = [out.stdout, out.stderr].concat();
    let text = String::from_utf8_lossy(&text).into_owned();
    let lines: Vec<_> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let end = lines[lines.len().saturating_sub(4)..].join(" / ");
    if out.status.success() {
        let done = Done::Updated;
        return Ok(Installed { done, text, end });
    }
    if let Some(known) = out.status.code().and_then(explain) {
        return known.map(|done| Installed { done, text, end });
    }
    let code = out.status.code().map_or("?".into(), |c| c.to_string());
    let message = format!("{name} failed (exit {code}) {end}");
    Err(Failed::new("update_failed", message.trim_end()))
}

/// `pkexec`: 126 is the password window closed, 127 a refusal.
fn pkexec_exit(code: i32) -> Option<Result<Done, Failed>> {
    let (code, message) = match code {
        126 => ("update_cancelled", "the password window was closed"),
        127 => (
            "update_no_permission",
            "the system did not give permission to install the update",
        ),
        _ => return None,
    };
    Some(Err(Failed::new(code, message)))
}

/// Exit codes of Windows Installer.
fn msi_exit(code: i32) -> Option<Result<Done, Failed>> {
    let (code, message) = match code {
        3010 | 1641 => return Some(Ok(Done::Restart)),
        1602 => ("update_cancelled", "the installation was cancelled"),
        1625 | 1925 => (
            "update_no_permission",
            "Windows did not give permission to install the update",
        ),
        1618 => (
            "update_failed",
            "another installation is in progress; try again when it ends",
        ),
        _ => return None,
    };
    Some(Err(Failed::new(code, message)))
}

/// The version that `exe --version` prints (`kget-gui 1.10.0`).
fn version_of(exe: &Path) -> Option<String> {
    let mut command = Command::new(exe);
    no_window(&mut command);
    let out = command
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    text.split_whitespace().last().map(String::from)
}

fn support_of(probe: &su::Probe, install: &Install, is_app: bool) -> Support {
    let manual = |command: Option<String>, message: &str| Support::Command {
        command,
        message: message.into(),
    };
    let run = |command: &str, message: &str| manual(Some(command.into()), message);
    let release_file = match install {
        #[cfg(target_os = "macos")]
        Install::MacApp { .. } => return Support::Button,
        Install::Msi | Install::Scoop { global: false } => return Support::Button,
        Install::Deb if su::is_root() || find("pkexec").is_ok() => true,
        Install::Deb => {
            return run(
                "kget update",
                "This system has no pkexec to ask for the password with: update KGet in a terminal.",
            );
        }
        Install::AppImage { .. } => true,
        // The kget of a release has no window: it must not replace one that
        // was built with it.
        Install::Standalone { exe } => is_app || su::is_gui_name(exe),
        Install::Scoop { global: true } => {
            return run(
                "scoop update -g kget",
                "KGet was installed with Scoop for all users: run this in a terminal opened as \
                 administrator.",
            );
        }
        Install::Homebrew { .. } => {
            let command = format!("brew upgrade {}", su::BREW_FORMULA);
            return manual(Some(command), "KGet was installed with Homebrew.");
        }
        Install::Cargo { bin_dir } => {
            let command = format!("cargo {}", su::cargo_install_args(bin_dir).join(" "));
            return manual(Some(command), "KGet was installed with cargo.");
        }
        Install::Pacman => {
            return run(
                "yay -Syu kget",
                "KGet was installed with pacman (the AUR): use your AUR helper.",
            );
        }
        Install::Unmanaged { exe, reason } => {
            let path = exe.to_string_lossy().replace('\\', "/");
            let command = if path.starts_with("/nix/store/") {
                Some("nix profile upgrade kget")
            } else if su::built_from_source(&path) {
                Some("git pull && cargo build --release --features gui")
            } else if reason.contains("rpm package") {
                Some("sudo dnf upgrade kget")
            } else {
                None // another program's copy of KGet
            };
            return manual(command.map(String::from), reason);
        }
        #[cfg(not(target_os = "macos"))]
        Install::MacApp { .. } => false,
    };
    if release_file && probe.os != "macos" && std::env::consts::ARCH == "x86_64" {
        return Support::Button;
    }
    manual(
        None,
        &format!(
            "The release has no app for this system: see {}",
            crate::update::RELEASE_LINK_PREFIX
        ),
    )
}

/// The app to open after the update, and Scoop's folder if it is there.
/// `None`: this `kget` has no app.
fn app_of(install: &Install, exe: &Path, is_app: bool) -> Option<(App, Option<PathBuf>)> {
    let exe = without_verbatim(exe);
    let suffix = if cfg!(windows) { ".exe" } else { "" };
    let mut folder = None;
    let mut dir = exe.parent()?.to_path_buf();
    if let Install::Scoop { .. } = install {
        // apps/kget/<version>; `current` is a link to the newest one.
        let kget = dir.parent()?.to_path_buf();
        dir = kget.join("current");
        folder = Some(kget);
    }
    if let Install::AppImage { path } = install {
        let app = App {
            exe: path.clone(),
            args: Vec::new(),
            kget: None,
        };
        return Some((app, None));
    }
    let kget = dir.join(format!("kget{suffix}"));
    // Scoop's `current` is not there while it is being replaced, but now it is.
    let gui = if is_app || su::is_gui_name(&exe) {
        dir.join(exe.file_name()?)
    } else {
        dir.join(format!("kget-gui{suffix}"))
    };
    let app = if gui.is_file() {
        App {
            exe: gui,
            args: Vec::new(),
            kget: kget.is_file().then_some(kget),
        }
    } else if cfg!(feature = "gui") && !is_app {
        App {
            exe: exe.clone(),
            args: vec!["--gui"],
            kget: Some(exe),
        }
    } else {
        return None;
    };
    Some((app, folder))
}

/// `C:\...` for `\\?\C:\...`, which `canonicalize` gives on Windows and some
/// programs do not take.
fn without_verbatim(path: &Path) -> PathBuf {
    match path.to_str().and_then(|p| p.strip_prefix(r"\\?\")) {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => rest.into(),
        _ => path.to_path_buf(),
    }
}

/// Downloads and checks the new version. `None`: already up to date.
fn prepare(config: &Config, args: &EngineArgs, orders: &Orders) -> Result<Option<Ready>, Refusal> {
    let mut probe = su::Probe::current()
        .map_err(|e| failed(format!("cannot find the kget executable: {e}")))?;
    if let Some(exe) = &args.installed {
        probe.exe = std::fs::canonicalize(exe).unwrap_or_else(|_| exe.clone());
    }
    su::cleanup_old(&probe.exe);
    let is_app = args.app || su::is_gui_name(&probe.exe);
    if cfg!(target_os = "macos") {
        return prepare_mac(config, &probe, orders);
    }
    let install = su::detect(&probe, su::package_owner);
    let Some((app, folder)) = app_of(&install, &probe.exe, is_app) else {
        let message = "There is no KGet app next to this kget: use kget update.";
        return Err(("update_not_app", message.into(), false));
    };
    // A release kget that updates the kget-gui beside it.
    let has_app = is_app || app.args.is_empty();
    match support_of(&probe, &install, has_app) {
        Support::Button => {}
        Support::Command { .. } if matches!(install, Install::Deb) => {
            let message = "This system has no pkexec to ask for the password with: run kget \
                           update in a terminal.";
            return Err(("update_no_pkexec", message.into(), false));
        }
        Support::Command { command, message } => {
            let message = command.map_or(message.clone(), |c| format!("{message} Run: {c}"));
            return Err(("update_manual", message, false));
        }
    }
    let test = std::env::var_os(crate::system_open::TEST_ENV).is_some();
    if test && !matches!(install, Install::Standalone { .. }) {
        let message = format!(
            "{} is set, so KGet does not update {install}",
            crate::system_open::TEST_ENV
        );
        return Err(("update_failed", message, false));
    }
    let release = crate::update::latest_release(&config.proxy)
        .map_err(|e| ("update_check_failed", e.to_string(), e.retryable))?;
    orders.go_on()?;
    UpdateEvent::from_info(&release.info).emit();
    if !release.info.newer {
        return Ok(None);
    }
    if matches!(install, Install::Msi) {
        // The app quits before the installer runs.
        let app_pid = [args.app_pid];
        if let Some(message) = su::others_open(&app.exe, true, &app_pid).map_err(failed)? {
            return Err((su::IN_USE, message, true));
        }
    }
    let version = release.info.latest.clone();
    if let Some(folder) = folder {
        return Ok(Some(Ready {
            app,
            version,
            change: Change::Scoop { folder },
            work: None,
        }));
    }
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let musl = cfg!(target_env = "musl");
    let steps = match &install {
        Install::Standalone { exe } => {
            su::standalone_steps(exe, is_app, &version, os, arch, musl).unwrap_or_default()
        }
        _ => su::plan(&install, &version, os, arch, musl),
    };
    // (release file, where it goes)
    let mut files = Vec::new();
    for step in steps {
        files.push(match step {
            su::Step::Replace { asset, target } => (asset, Some(target)),
            su::Step::InstallDeb { asset } | su::Step::WingetOrMsi { asset } => (asset, None),
            other => return Err(("update_manual", other.to_string(), false)),
        });
    }
    let named = std::env::var_os(su::EXE_ENV);
    for target in files.iter().filter_map(|(_, t)| t.as_deref()) {
        if test && !su::test_may_replace(target, named.as_deref()) {
            let message = format!("a test must not replace {}", target.display());
            return Err(("update_failed", message, false));
        }
    }
    // Files are downloaded next to what they replace: the same disk, and the
    // place that has to be writable.
    let beside = files.iter().find_map(|(_, t)| t.as_ref()?.parent());
    let work = orders.work_folder(beside)?;
    let count = files.len();
    let mut meter = Meter::new(count);
    let mut fetched = Vec::new();
    for (asset, target) in files {
        fetched.push((
            fetch(config, &release, &asset, &work, &mut meter, orders)?,
            asset,
            target,
        ));
        meter.next_file();
    }
    orders.downloaded();
    let change = if count == 1 && fetched[0].2.is_none() {
        let (file, name, _) = fetched.remove(0);
        let path = work.path().join(&name);
        file.file
            .persist(&path)
            .map_err(|e| failed(format!("cannot save {name}: {}", e.error)))?;
        let package = Package {
            path,
            name,
            sha256: file.sha256,
        };
        if matches!(install, Install::Msi) {
            Change::Msi(package)
        } else {
            let pkexec = if su::is_root() {
                None
            } else {
                find("pkexec").ok()
            };
            Change::Deb { package, pkexec }
        }
    } else {
        Change::Files(
            fetched
                .into_iter()
                .filter_map(|(f, _, target)| Some((f.file, target?)))
                .collect(),
        )
    };
    Ok(Some(Ready {
        app,
        version,
        change,
        work: Some(work),
    }))
}

/// A private folder for the downloads: in `beside`, or the system's
/// temporary folder.
fn work_folder(beside: Option<&Path>) -> Result<tempfile::TempDir, Refusal> {
    let Some(dir) = beside else {
        return tempfile::tempdir()
            .map_err(|e| failed(format!("cannot create a temporary folder: {e}")));
    };
    remove_old_downloads(dir);
    tempfile::Builder::new()
        .prefix(".kget-update-")
        .tempdir_in(dir)
        .map_err(|e| {
            use std::io::ErrorKind::{PermissionDenied, ReadOnlyFilesystem};
            let message = format!("KGet cannot write to {}: {e}", dir.display());
            match e.kind() {
                PermissionDenied | ReadOnlyFilesystem => ("update_no_permission", message, false),
                _ => failed(message),
            }
        })
}

/// Folders left by an update that was killed more than a day ago.
fn remove_old_downloads(dir: &Path) {
    let day = Duration::from_secs(24 * 3600);
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let old = || {
            let modified = entry.metadata().ok()?.modified().ok()?;
            Some(modified.elapsed().ok()? > day)
        };
        if name.to_string_lossy().starts_with(".kget-update-") && old() == Some(true) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

fn fetch(
    config: &Config,
    release: &crate::update::LatestRelease,
    asset: &str,
    work: &tempfile::TempDir,
    meter: &mut Meter,
    orders: &Orders,
) -> Result<su::Fetched, Refusal> {
    orders.go_on()?;
    su::fetch_release_file(
        release,
        &config.proxy,
        asset,
        work.path(),
        &|| !orders.cancelled(),
        &mut |bytes, total| {
            meter.report(bytes, total);
            !orders.cancelled()
        },
        &|| {
            JsonEvent::Phase {
                phase: Phase::Verifying,
                algorithm: Some("sha256".into()),
            }
            .emit()
        },
    )
    .map_err(|e| match e {
        su::FetchFailed::Checksum(e) => ("update_bad_checksum", e.to_string(), true),
        su::FetchFailed::Other(e) => failed(e),
    })
}

#[cfg(not(target_os = "macos"))]
fn prepare_mac(_: &Config, _: &su::Probe, _: &Orders) -> Result<Option<Ready>, Refusal> {
    Ok(None)
}

/// Downloads, checks and copies the new `KGet.app`.
#[cfg(target_os = "macos")]
fn prepare_mac(
    config: &Config,
    probe: &su::Probe,
    orders: &Orders,
) -> Result<Option<Ready>, Refusal> {
    if is_translocated(&probe.exe) {
        return Err(move_app());
    }
    let install = su::detect(probe, su::package_owner);
    let Install::MacApp { bundle } = &install else {
        let message = "This kget is not inside KGet.app, so it cannot update the app.";
        return Err(("update_not_app", message.into(), false));
    };
    let parent = bundle.parent().ok_or_else(move_app)?;
    if tempfile::tempfile_in(parent).is_err() {
        return Err(move_app());
    }
    let release = crate::update::latest_release(&config.proxy)
        .map_err(|e| ("update_check_failed", e.to_string(), e.retryable))?;
    orders.go_on()?;
    UpdateEvent::from_info(&release.info).emit();
    if !release.info.newer {
        return Ok(None);
    }
    let version = release.info.latest.clone();
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let steps = su::plan(&install, &version, os, arch, false);
    let asset = match steps.as_slice() {
        [su::Step::ReplaceApp { asset, .. }] => asset,
        [su::Step::Manual(m)] => return Err(("update_manual", m.clone(), false)),
        _ => return Err(("update_failed", "bug: unexpected update plan".into(), false)),
    };
    let work = orders.work_folder(None)?;
    let dmg = fetch(config, &release, asset, &work, &mut Meter::new(1), orders)?;
    orders.downloaded();
    let fresh = su::copy_new_app(dmg.file.path(), work.path(), bundle).map_err(failed)?;
    let fresh = FreshApp(fresh);
    check_new_app(&fresh.0, &version).map_err(failed)?;
    Ok(Some(Ready {
        app: App {
            exe: bundle.clone(),
            args: Vec::new(),
            kget: None,
        },
        version,
        change: Change::MacApp { fresh },
        work: None,
    }))
}

#[cfg(target_os = "macos")]
fn move_app() -> Refusal {
    let message = "KGet cannot be replaced where it is now. Move KGet to the Applications folder, \
                   open it from there and try again.";
    ("update_move_app", message.into(), false)
}

/// macOS runs a downloaded app that was never moved from a hidden,
/// read-only copy of its folder.
#[cfg(target_os = "macos")]
fn is_translocated(exe: &Path) -> bool {
    exe.components()
        .any(|c| c.as_os_str() == "AppTranslocation")
}

/// The copy is whole, and the version the release announced.
#[cfg(target_os = "macos")]
fn check_new_app(fresh: &Path, version: &str) -> Result<(), UpdateFailed> {
    if !su::is_kget_app(fresh) || su::app_version(fresh).as_deref() != Some(version) {
        return Err(UpdateFailed(format!(
            "the downloaded app is not KGet {version}; nothing was changed"
        )));
    }
    let valid = Command::new("codesign")
        .args(["--verify", "--deep", "--strict"])
        .arg(fresh)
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

/// What [`install`] does, in this order.
struct Steps<'a> {
    app_quit: Box<dyn FnOnce() -> bool + 'a>,
    /// `true`: it was running, and has to be started again
    stop_daemon: Box<dyn FnOnce() -> Result<bool, NotStopped> + 'a>,
    change: Box<dyn FnOnce() -> Result<Done, Failed> + 'a>,
    /// The one that was stopped, when there is no new version
    start_daemon: Box<dyn FnOnce() -> Result<(), String> + 'a>,
    /// [`renew_daemon`], after the update: was one stopped, or did it not
    /// stop?
    renew_daemon: Box<dyn FnOnce(bool, bool) -> Result<Option<String>, String> + 'a>,
    /// Before `relaunch`: the app reads it when it opens
    record: Box<dyn FnOnce(&LastUpdate) + 'a>,
    relaunch: Box<dyn FnOnce() -> Result<(), String> + 'a>,
}

/// Step 3. The app is opened again unless it never quit.
fn install(app: &Path, version: &str, steps: Steps, log: &mut dyn FnMut(&str)) -> bool {
    let result = |end: Result<Done, Failed>| {
        let (updated, code, message) = match end {
            Ok(Done::Updated) => (true, None, format!("updated to {version}")),
            Ok(Done::Restart) => (
                true,
                Some("update_restart"),
                format!("updated to {version}; restart Windows to finish"),
            ),
            Err(f) => (false, Some(f.code), f.message),
        };
        LastUpdate {
            version: version.into(),
            updated,
            code: code.map(String::from),
            message,
        }
    };
    log(&format!("updating {} to {version}", app.display()));
    if !(steps.app_quit)() {
        let message = "the app did not quit; nothing was changed";
        log(message);
        (steps.record)(&result(Err(Failed::new("update_app_open", message))));
        return false;
    }
    let stop = (steps.stop_daemon)();
    if let Err(e) = &stop {
        // It keeps its own open files; the new app can still talk to it.
        log(&format!("the daemon was not stopped: {e}"));
    }
    let (stopped, stuck) = (stop == Ok(true), stop == Err(NotStopped::Stuck));
    let change = (steps.change)();
    // Until Windows restarts, the file may still be the old one.
    let replaced = matches!(change, Ok(Done::Updated));
    let mut done = result(change);
    match &done.code {
        Some(code) if !done.updated => log(&format!("not updated: {} ({code})", done.message)),
        _ => log(&done.message),
    }
    let daemon = if replaced {
        (steps.renew_daemon)(stopped, stuck)
    } else if stopped {
        (steps.start_daemon)().map(|()| None)
    } else {
        Ok(None)
    };
    match daemon {
        Ok(None) => {}
        Ok(Some(old)) => {
            let notice = format!(
                "the KGet daemon that is running is still {old}; it changes when you run kget \
                 daemon stop, or restart the computer"
            );
            log(&notice);
            done.code = Some("update_old_daemon".into());
            done.message = format!("{}; {notice}", done.message);
        }
        Err(e) => log(&format!("the daemon was not started again: {e}")),
    }
    (steps.record)(&done);
    if let Err(e) = (steps.relaunch)() {
        log(&format!("the app was not opened again: {e}"));
    }
    done.updated
}

fn write_result(result: &LastUpdate) {
    let Ok(dir) = crate::config::config_dir() else {
        return;
    };
    if let Ok(text) = serde_json::to_vec(result) {
        let _ = std::fs::write(dir.join(RESULT_FILE), text);
    }
}

/// `exe` in a new folder of the config directory, which only the user can
/// write to.
fn copy_outside(exe: &Path) -> std::io::Result<PathBuf> {
    let dir = crate::config::config_dir()?;
    std::fs::create_dir_all(&dir)?;
    let folder = tempfile::Builder::new()
        .prefix(COPY_PREFIX)
        .tempdir_in(dir)?;
    let copy = folder
        .path()
        .join(exe.file_name().unwrap_or("kget".as_ref()));
    std::fs::copy(exe, &copy)?;
    let _ = folder.keep(); // the next update removes it
    Ok(copy)
}

/// Copies of earlier updates; one that is running stays.
fn remove_old_copies() {
    let Ok(dir) = crate::config::config_dir() else {
        return;
    };
    let running = std::env::current_exe().ok();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let ours = entry.file_name().to_string_lossy().starts_with(COPY_PREFIX);
        if ours && !running.as_ref().is_some_and(|r| r.starts_with(&path)) {
            let _ = std::fs::remove_dir_all(path);
        }
    }
}

/// Windows, `kget update --wait-pid` run from the installation: a copy goes
/// on with this process's stdin and stdout.
fn run_from_a_copy(args: &EngineArgs) -> std::io::Result<()> {
    let args = EngineArgs {
        installed: Some(su::Probe::current()?.exe),
        ..args.clone()
    };
    let mut command = Command::new(copy_outside(&std::env::current_exe()?)?);
    command.args(args.command_line());
    outlive_the_app(&mut command);
    command.spawn().map(|_| ())
}

/// Not ended with the app: by Ctrl+C in its terminal, or with its console.
fn outlive_the_app(command: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        command.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    #[cfg(not(any(unix, windows)))]
    let _ = command;
}

/// No console window for a console program started by the app.
fn no_window(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = command;
}

#[cfg(unix)]
pub(crate) fn is_running(pid: u32) -> bool {
    let Some(pid) = i32::try_from(pid).ok().filter(|p| *p > 0) else {
        return false;
    };
    // SAFETY: signal 0 sends nothing; it only checks that the process exists.
    unsafe { libc::kill(pid, 0) == 0 }
}

/// A process this user cannot look at counts as running.
#[cfg(windows)]
pub(crate) fn is_running(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_INVALID_PARAMETER, GetLastError, WAIT_OBJECT_0,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };
    // SAFETY: plain calls; the handle is checked, used and closed here.
    unsafe {
        let process = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if process.is_null() {
            return GetLastError() != ERROR_INVALID_PARAMETER;
        }
        let ended = WaitForSingleObject(process, 0) == WAIT_OBJECT_0;
        CloseHandle(process);
        !ended
    }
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

/// Stops the daemon if its executable is one of `owned`, or inside one of
/// those folders; `true` if it did. A daemon of another kget is left alone.
fn stop_daemon_of(owned: &[PathBuf]) -> Result<bool, NotStopped> {
    use crate::daemon::{DaemonPaths, client::DaemonClient};
    let paths = DaemonPaths::resolve().map_err(|e| NotStopped::Other(e.to_string()))?;
    let Some(pid) = paths.read_pid().filter(|p| is_running(*p)) else {
        return Ok(false);
    };
    let ours = |exe: PathBuf| owned.iter().any(|o| is_inside(&exe, o));
    if !executable_of(pid).is_some_and(ours) {
        return Ok(false);
    }
    DaemonClient::connect(&paths).map_err(NotStopped::from)?;
    stop_daemon(&paths, pid).map(|()| true)
}

/// Why [`stop_daemon`] did not stop it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum NotStopped {
    /// It is still there after the time it has: do not ask again.
    Stuck,
    Other(String),
}

impl From<crate::daemon::protocol::RpcError> for NotStopped {
    fn from(e: crate::daemon::protocol::RpcError) -> Self {
        match e.code {
            crate::daemon::protocol::codes::TIMEOUT => Self::Stuck,
            _ => Self::Other(e.message),
        }
    }
}

impl std::fmt::Display for NotStopped {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::Stuck => f.write_str("it did not stop in time"),
            Self::Other(why) => f.write_str(why),
        }
    }
}

/// Stops the daemon `pid`, and no other that took its place.
fn stop_daemon(paths: &crate::daemon::DaemonPaths, pid: u32) -> Result<(), NotStopped> {
    use crate::daemon::{client::DaemonClient, transport::Endpoint};
    let other = |why: &str| NotStopped::Other(why.into());
    let endpoint = Endpoint::discover(paths).ok_or_else(|| other("it does not answer"))?;
    if paths.read_pid() != Some(pid) {
        return Err(other("another one took its place"));
    }
    // Not `connect`: an old one may speak another protocol.
    let client = DaemonClient::new(endpoint, paths.clone());
    client.shutdown()?;
    if !wait_for_exit(pid, DAEMON_LIMIT) {
        return Err(NotStopped::Stuck);
    }
    Ok(())
}

/// Is the daemon that did not stop, `asked`, the one of `daemon.pid` `now`? It
/// may have stopped later, and another one, even the new one, have started.
fn is_still_there(asked: Option<u32>, now: Option<u32>, runs: impl Fn(u32) -> bool) -> bool {
    asked.is_some_and(|pid| now == Some(pid) && runs(pid))
}

/// The daemon that answers, and what it says of itself.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Daemon {
    pid: u32,
    version: String,
}

/// `Stuck`: it took the question and gave no answer in time.
fn ask_daemon(paths: &crate::daemon::DaemonPaths) -> Result<Daemon, NotStopped> {
    use crate::daemon::{client::DaemonClient, transport::Endpoint};
    let none = || NotStopped::Other("no daemon answers".into());
    let client = DaemonClient::new(Endpoint::discover(paths).ok_or_else(none)?, paths.clone());
    let said = client.call("version", serde_json::Value::Null)?;
    let pid = said["pid"].as_u64().and_then(|pid| pid.try_into().ok());
    Ok(Daemon {
        pid: pid.ok_or_else(none)?,
        version: said["kget"].as_str().ok_or_else(none)?.into(),
    })
}

/// Waits up to `limit` for one that is starting.
fn daemon_that_answers(paths: &crate::daemon::DaemonPaths, limit: Duration) -> Option<Daemon> {
    let start = Instant::now();
    loop {
        let daemon = ask_daemon(paths).ok();
        if daemon.is_some() || start.elapsed() >= limit {
            return daemon;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// A daemon that goes on after an update.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum OldDaemon {
    Version(String),
    /// The process of one that does not answer, so its version is not known
    Silent(u32),
}

/// The daemon that goes on after an update to `version` if it is an old one
/// and not surely of another installation. It is only looked at. `owned`: the
/// files and folders that were updated.
pub(crate) fn old_daemon(owned: &[PathBuf], version: &str) -> Option<OldDaemon> {
    let paths = crate::daemon::DaemonPaths::resolve().ok()?;
    match ask_daemon(&paths) {
        Ok(daemon) => {
            let old =
                daemon.version != version && whose_daemon(&daemon, owned, false) != Whose::Another;
            old.then_some(OldDaemon::Version(daemon.version))
        }
        Err(NotStopped::Stuck) => {
            // Only what is surely a daemon of ours: the person may end it.
            let pid = paths.read_pid()?;
            let ours = whose_executable(&executable_of(pid)?, "", owned, false) == Whose::Ours;
            ours.then_some(OldDaemon::Silent(pid))
        }
        Err(NotStopped::Other(_)) => None,
    }
}

/// Of which installation is a daemon?
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Whose {
    Ours,
    Another,
    /// It is left alone, and the person told.
    Unknown,
}

/// Like [`stop_daemon_of`], but after the update, which gives the executable
/// that is running another path. `msi`: Windows Installer did it.
fn whose_daemon(daemon: &Daemon, owned: &[PathBuf], msi: bool) -> Whose {
    match executable_of(daemon.pid) {
        Some(exe) => whose_executable(&exe, &daemon.version, owned, msi),
        None => Whose::Unknown,
    }
}

fn whose_executable(exe: &Path, version: &str, owned: &[PathBuf], msi: bool) -> Whose {
    let exists = exe.exists();
    // Linux says so of a file that was replaced.
    let shown = exe.to_string_lossy();
    let exe = match shown.strip_suffix(" (deleted)") {
        Some(before) if !exists => Path::new(before),
        _ => exe,
    };
    let name = |p: &Path| {
        p.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    };
    // `replace_all` moves it to `kget.old` first.
    let moved_aside = |o: &PathBuf| {
        su::is_old_of(&name(exe), &name(o))
            && matches!((exe.parent(), o.parent()), (Some(a), Some(b)) if is_inside(a, b))
    };
    if owned.iter().any(|o| is_inside(exe, o) || moved_aside(o)) {
        return Whose::Ours;
    }
    // Windows Installer moves a file in use to `C:\Config.Msi\<n>.rbf`, until
    // Windows restarts. No other installation runs at the same time as ours,
    // and the version is the one that it replaced.
    let in_config_msi = exe
        .parent()
        .is_some_and(|folder| name(folder).eq_ignore_ascii_case("Config.Msi"));
    if in_config_msi {
        let ours = msi && version == env!("CARGO_PKG_VERSION");
        return if ours { Whose::Ours } else { Whose::Unknown };
    }
    if exists {
        Whose::Another
    } else {
        Whose::Unknown
    }
}

/// Leaves the daemon of `version` running if one was `stopped` for the update
/// or the old one is back: the browser extension may start it again before its
/// file is replaced, and then it would go on. Gives the version of an old one
/// that stays.
fn renew_daemon(
    version: &str,
    stopped: bool,
    mut answers: impl FnMut(Duration) -> Option<Daemon>,
    whose: impl Fn(&Daemon) -> Whose,
    mut stop: impl FnMut(&Daemon) -> Result<(), NotStopped>,
    mut start: impl FnMut() -> Result<(), String>,
) -> Result<Option<String>, String> {
    let mut wanted = stopped;
    let mut limit = Duration::ZERO;
    // More than once: the extension may be faster again. The last time only
    // looks.
    for last in [false, false, false, false, true] {
        match answers(limit) {
            Some(daemon) if daemon.version == version => return Ok(None),
            Some(daemon) => {
                match whose(&daemon) {
                    Whose::Another => return Ok(None),
                    Whose::Unknown => return Ok(Some(daemon.version)),
                    Whose::Ours => {}
                }
                if last {
                    return Ok(Some(daemon.version));
                }
                match stop(&daemon) {
                    Ok(()) => wanted = true,
                    Err(NotStopped::Stuck) => return Ok(Some(daemon.version)),
                    Err(NotStopped::Other(_)) => {}
                }
            }
            None if !wanted => return Ok(None),
            None if !limit.is_zero() => return Err("it did not answer in time".into()),
            None => {}
        }
        if wanted && !last {
            start()?;
            limit = crate::daemon::client::START_TIMEOUT;
        }
    }
    Ok(None)
}

fn is_inside(exe: &Path, folder: &Path) -> bool {
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    real(exe).starts_with(real(folder))
}

#[cfg(target_os = "linux")]
pub(crate) fn executable_of(pid: u32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/exe")).ok()
}

#[cfg(all(unix, not(target_os = "linux")))]
pub(crate) fn executable_of(pid: u32) -> Option<PathBuf> {
    let out = Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "comm="])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    let path = String::from_utf8(out.stdout).ok()?;
    let path = path.trim_end_matches('\n');
    (!path.is_empty()).then(|| PathBuf::from(path))
}

#[cfg(windows)]
pub(crate) fn executable_of(pid: u32) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    let mut path = vec![0u16; 32 * 1024];
    let mut len = path.len() as u32;
    // SAFETY: the buffer has `len` elements; the handle is checked, used and
    // closed here.
    let found = unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let found =
            QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, path.as_mut_ptr(), &mut len);
        CloseHandle(process);
        found
    };
    (found != 0).then(|| std::ffi::OsString::from_wide(&path[..len as usize]).into())
}

/// `progress` events, at most five a second, over all the files.
struct Meter {
    start: Instant,
    last: Option<Instant>,
    files: usize,
    /// Files already downloaded, and their bytes
    done: (usize, u64),
    current: u64,
}

impl Meter {
    fn new(files: usize) -> Self {
        Self {
            start: Instant::now(),
            last: None,
            files,
            done: (0, 0),
            current: 0,
        }
    }

    fn next_file(&mut self) {
        self.done = (self.done.0 + 1, self.done.1 + self.current);
        self.current = 0;
    }

    fn report(&mut self, bytes: u64, total: Option<u64>) {
        self.current = bytes;
        let done = total == Some(bytes);
        if !done
            && self
                .last
                .is_some_and(|t| t.elapsed() < Duration::from_millis(200))
        {
            return;
        }
        self.last = Some(Instant::now());
        self.event(bytes, total).emit();
    }

    /// The size of a file is known only once its download starts, so `total`
    /// is there for the last one, and the fraction counts files.
    fn event(&self, bytes: u64, total: Option<u64>) -> JsonEvent {
        let (files, before) = self.done;
        let fraction = total
            .filter(|t| *t > 0)
            .map(|t| (files as f64 + bytes as f64 / t as f64) / self.files.max(1) as f64);
        let bytes = before + bytes;
        let total = total
            .filter(|_| files + 1 >= self.files)
            .map(|t| before + t);
        let speed = (bytes as f64 / self.start.elapsed().as_secs_f64().max(0.001)) as u64;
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
    use std::cell::RefCell;

    /// Runs [`install`] and returns what it did, the log and the result.
    fn run_steps(
        quits: bool,
        daemon: Result<bool, NotStopped>,
        change: Result<Done, Failed>,
    ) -> (Vec<&'static str>, String, LastUpdate) {
        run_steps_with(quits, daemon, change, None)
    }

    /// `old_daemon`: the version of one that stays.
    fn run_steps_with(
        quits: bool,
        daemon: Result<bool, NotStopped>,
        change: Result<Done, Failed>,
        old_daemon: Option<&str>,
    ) -> (Vec<&'static str>, String, LastUpdate) {
        let done = RefCell::new(Vec::new());
        let did = |what| done.borrow_mut().push(what);
        let mut log = String::new();
        let mut result = None;
        let steps = Steps {
            app_quit: Box::new(|| quits),
            stop_daemon: Box::new(|| {
                did("stop");
                daemon
            }),
            change: Box::new(|| {
                did("change");
                change
            }),
            start_daemon: Box::new(|| {
                did("start");
                Ok(())
            }),
            renew_daemon: Box::new(|stopped, stuck| {
                did(match (stopped, stuck) {
                    (true, _) => "renew",
                    (_, true) => "stuck",
                    _ => "look",
                });
                Ok(old_daemon.map(String::from))
            }),
            record: Box::new(|r| {
                did("record");
                result = Some(r.clone());
            }),
            relaunch: Box::new(|| {
                did("open");
                Ok(())
            }),
        };
        let updated = install(Path::new("/k/kget-gui"), "9.9.9", steps, &mut |l| {
            log.push_str(l);
            log.push('\n');
        });
        let result = result.unwrap();
        assert_eq!(updated, result.updated);
        (done.into_inner(), log, result)
    }

    #[test]
    fn the_daemon_comes_back_and_the_result_is_there_when_the_app_opens() {
        let (done, log, result) = run_steps(true, Ok(true), Ok(Done::Updated));
        assert_eq!(done, ["stop", "change", "renew", "record", "open"]);
        assert!(result.updated && result.code.is_none(), "{result:?}");
        assert_eq!(log, "updating /k/kget-gui to 9.9.9\nupdated to 9.9.9\n");
        // The old one may have been started meanwhile.
        let (done, ..) = run_steps(true, Ok(false), Ok(Done::Updated));
        assert_eq!(done, ["stop", "change", "look", "record", "open"]);
        // Nothing was replaced: the daemon of before is the right one.
        let failure = || Err(Failed::new("update_failed", "no"));
        let (done, ..) = run_steps(true, Ok(true), failure());
        assert_eq!(done, ["stop", "change", "start", "record", "open"]);
        let (done, ..) = run_steps(true, Ok(true), Ok(Done::Restart));
        assert_eq!(done, ["stop", "change", "start", "record", "open"]);
    }

    #[test]
    fn an_old_daemon_that_stays_is_told_and_is_not_a_failure() {
        let (_, log, result) = run_steps_with(true, Ok(true), Ok(Done::Updated), Some("9.9.8"));
        assert!(result.updated, "{result:?}");
        assert_eq!(result.code.as_deref(), Some("update_old_daemon"));
        assert!(result.message.contains("still 9.9.8"), "{result:?}");
        assert!(log.contains("kget daemon stop"), "{log}");
    }

    /// [`renew_daemon`] to 2.0 with the daemon `running` at first: what it
    /// did, and what it gave. `back`: how often the old one is faster.
    fn renew(
        stopped: bool,
        running: Option<&'static str>,
        whose: Whose,
        back: usize,
    ) -> (Vec<&'static str>, Result<Option<String>, String>) {
        renew_with(stopped, running, whose, back, None)
    }

    /// `fails`: why the daemon does not stop.
    fn renew_with(
        stopped: bool,
        running: Option<&'static str>,
        whose: Whose,
        back: usize,
        fails: Option<NotStopped>,
    ) -> (Vec<&'static str>, Result<Option<String>, String>) {
        let did = RefCell::new(Vec::new());
        let now = std::cell::Cell::new(running);
        let back = std::cell::Cell::new(back);
        let result = renew_daemon(
            "2.0",
            stopped,
            |_| {
                now.get().map(|version| Daemon {
                    pid: 7,
                    version: version.into(),
                })
            },
            |_| whose,
            |_| {
                did.borrow_mut().push("stop");
                if let Some(why) = &fails {
                    return Err(why.clone());
                }
                now.set(None);
                Ok(())
            },
            || {
                did.borrow_mut().push("start");
                if back.get() > 0 {
                    back.set(back.get() - 1);
                    now.set(Some("1.0"));
                } else if now.get().is_none() {
                    now.set(Some("2.0"));
                }
                Ok(())
            },
        );
        (did.into_inner(), result)
    }

    #[test]
    fn an_old_daemon_that_came_back_during_the_update_is_replaced() {
        use Whose::*;
        assert_eq!(
            renew(true, Some("1.0"), Ours, 0),
            (vec!["stop", "start"], Ok(None))
        );
        // Also if none was running before.
        assert_eq!(
            renew(false, Some("1.0"), Ours, 0),
            (vec!["stop", "start"], Ok(None))
        );
        assert_eq!(
            renew(true, None, Ours, 1),
            (vec!["start", "stop", "start"], Ok(None))
        );
        // The usual cases.
        assert_eq!(renew(true, None, Ours, 0), (vec!["start"], Ok(None)));
        assert_eq!(renew(true, Some("2.0"), Ours, 0), (vec![], Ok(None)));
        assert_eq!(renew(false, None, Ours, 0), (vec![], Ok(None)));
        // Never one that is not ours, or may not be.
        assert_eq!(renew(true, Some("1.0"), Another, 0), (vec![], Ok(None)));
        let (did, stays) = renew(true, Some("1.0"), Unknown, 0);
        assert_eq!((did, stays), (vec![], Ok(Some("1.0".into()))));
    }

    #[test]
    fn an_old_daemon_that_always_comes_back_is_told() {
        let (did, stays) = renew(true, Some("1.0"), Whose::Ours, 99);
        assert_eq!(did, ["stop", "start"].repeat(4));
        assert_eq!(stays, Ok(Some("1.0".into())));
    }

    #[test]
    fn a_daemon_that_stopped_late_is_not_taken_for_the_next_one() {
        assert!(is_still_there(Some(7), Some(7), |_| true));
        assert!(!is_still_there(Some(7), Some(8), |_| true), "the next one");
        assert!(!is_still_there(Some(7), Some(7), |_| false), "it ended");
        assert!(!is_still_there(Some(7), None, |_| true));
        assert!(!is_still_there(None, Some(8), |_| true));
    }

    #[test]
    fn a_daemon_that_does_not_stop_is_asked_only_once() {
        let stuck = Some(NotStopped::Stuck);
        let (did, stays) = renew_with(false, Some("1.0"), Whose::Ours, 0, stuck);
        assert_eq!((did, stays), (vec!["stop"], Ok(Some("1.0".into()))));
        // Nor after the update if it did not stop before it.
        let (done, log, result) =
            run_steps_with(true, Err(NotStopped::Stuck), Ok(Done::Updated), Some("1.0"));
        assert_eq!(done, ["stop", "change", "stuck", "record", "open"]);
        // Any other failure may be over by then: it is looked at again.
        let other = NotStopped::Other("another one took its place".into());
        let (done, ..) = run_steps(true, Err(other), Ok(Done::Updated));
        assert_eq!(done, ["stop", "change", "look", "record", "open"]);
        assert!(log.contains("still 1.0"), "{log}");
        assert_eq!(result.code.as_deref(), Some("update_old_daemon"));
    }

    #[test]
    fn knows_its_executable_after_the_update_moved_it() {
        let dir = tempfile::tempdir().unwrap();
        let kget = dir.path().join("kget");
        let other = dir.path().join("other");
        for file in [&kget, &other] {
            std::fs::write(file, "").unwrap();
        }
        let owned = [kget.clone()];
        let now = env!("CARGO_PKG_VERSION");
        let whose = |exe: &Path, version, msi| whose_executable(exe, version, &owned, msi);
        assert_eq!(whose(&kget, now, false), Whose::Ours);
        assert_eq!(whose(&dir.path().join("kget.old"), now, false), Whose::Ours);
        for (name, expected) in [("kget", Whose::Ours), ("gone", Whose::Unknown)] {
            let deleted = dir.path().join(format!("{name} (deleted)"));
            assert_eq!(whose(&deleted, now, false), expected, "{name}");
        }
        assert_eq!(whose(&other, now, true), Whose::Another);
        // What Windows says of a file that its installer moved.
        let moved = Path::new("/Config.Msi/22270.rbf");
        assert_eq!(whose(moved, now, true), Whose::Ours);
        assert_eq!(whose(moved, "0.1.0", true), Whose::Unknown);
        assert_eq!(whose(moved, now, false), Whose::Unknown);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_process_whose_file_was_replaced_is_still_ours() {
        let dir = tempfile::tempdir().unwrap();
        let sleep = std::fs::canonicalize("/bin/sleep").unwrap();
        // BusyBox goes by its name.
        let exe = dir.path().join("sleep");
        std::fs::copy(sleep, &exe).unwrap();
        let mut child = Command::new(&exe).arg("30").spawn().unwrap();
        let new = dir.path().join("new");
        std::fs::write(&new, "").unwrap();
        std::fs::rename(new, &exe).unwrap();
        let found = executable_of(child.id()).unwrap();
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(!is_inside(&found, &exe), "{found:?}");
        let whose = whose_executable(&found, "1.0", &[exe], false);
        assert_eq!(whose, Whose::Ours, "{found:?}");
    }

    #[test]
    fn a_restart_that_windows_wants_is_told_and_is_not_a_failure() {
        let (_, log, result) = run_steps(true, Ok(false), Ok(Done::Restart));
        assert!(result.updated, "{result:?}");
        assert_eq!(result.code.as_deref(), Some("update_restart"));
        assert!(log.contains("restart Windows"), "{log}");
        assert!(!log.contains("not updated"), "{log}");
    }

    #[test]
    fn knows_when_scoop_has_no_new_version_yet() {
        let root = tempfile::tempdir().unwrap();
        let app = root.path().join("apps/kget");
        let bucket = root.path().join("buckets/kget/bucket");
        std::fs::create_dir_all(&bucket).unwrap();
        assert!(!scoop_is_behind(&app, "9.9.9"), "no list, no claim");
        std::fs::write(bucket.join("kget.json"), r#"{"version":"9.9.8"}"#).unwrap();
        assert!(scoop_is_behind(&app, "9.9.9"));
        std::fs::write(bucket.join("kget.json"), r#"{"version":"9.9.9"}"#).unwrap();
        assert!(!scoop_is_behind(&app, "9.9.9"));

        // It has the version, but a kget is open.
        let text = "The following instances of \"kget\" are still running.\n\
                    Running process detected, skip updating.\n";
        let code = |text| scoop_did_nothing(text, &app, "9.9.9").map(|f| f.code);
        assert_eq!(code(text), Some("update_in_use"));
        assert_eq!(code("something else"), None);
    }

    #[test]
    fn a_failed_change_opens_the_old_app_and_says_why() {
        let failure = Failed::new("update_no_permission", "no");
        // A daemon that does not stop must not stop the update either.
        let (done, log, result) =
            run_steps(true, Err(NotStopped::Other("frozen".into())), Err(failure));
        assert_eq!(done, ["stop", "change", "record", "open"]);
        assert_eq!(result.code.as_deref(), Some("update_no_permission"));
        assert!(log.contains("not stopped: frozen"), "{log}");
        assert!(
            log.ends_with("not updated: no (update_no_permission)\n"),
            "{log}"
        );
    }

    #[test]
    fn an_app_that_does_not_quit_stays_and_is_not_opened_again() {
        let (done, log, result) = run_steps(false, Ok(true), Ok(Done::Updated));
        assert_eq!(done, ["record"]);
        assert_eq!(result.code.as_deref(), Some("update_app_open"));
        assert!(log.contains("did not quit"), "{log}");
    }

    #[test]
    fn installs_only_when_told_to() {
        assert!(asked_to_install("install\n".as_bytes()));
        for other in ["", "\n", "install now\n", "quit\n"] {
            assert!(!asked_to_install(other.as_bytes()), "{other:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn waits_for_a_process_and_gives_up_on_time() {
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();
        let pid = child.id();
        assert!(!wait_for_exit(pid, Duration::from_millis(300)));
        // BusyBox: `sleep` is a link to `busybox`.
        assert!(executable_of(pid).is_some(), "{pid}");
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(wait_for_exit(pid, Duration::from_secs(5)));
        assert!(!is_running(0), "0 is the whole process group");
    }

    #[test]
    fn knows_the_executable_of_a_process() {
        let me = std::process::id();
        assert!(is_running(me));
        let exe = executable_of(me).unwrap();
        assert!(
            is_inside(&exe, &std::env::current_exe().unwrap()),
            "{exe:?}"
        );
    }

    #[test]
    fn a_daemon_of_another_kget_is_not_ours() {
        let bundle = Path::new("/Applications/KGet.app");
        let inside = "/Applications/KGet.app/Contents/MacOS/kget-bin";
        assert!(is_inside(Path::new(inside), bundle));
        for other in ["/opt/homebrew/bin/kget", "/Applications/KGet.app.old/kget"] {
            assert!(!is_inside(Path::new(other), bundle), "{other}");
        }
        assert!(is_inside(
            Path::new("/usr/bin/kget"),
            Path::new("/usr/bin/kget")
        ));
        assert!(!is_inside(
            Path::new("/usr/bin/kget2"),
            Path::new("/usr/bin/kget")
        ));
    }

    #[test]
    fn exit_codes_of_the_installers() {
        let code = |r: Option<Result<Done, Failed>>| r.map(|r| r.map_err(|f| f.code));
        assert_eq!(code(pkexec_exit(126)), Some(Err("update_cancelled")));
        assert_eq!(code(pkexec_exit(127)), Some(Err("update_no_permission")));
        assert_eq!(code(pkexec_exit(100)), None, "of apt-get");
        assert_eq!(code(msi_exit(3010)), Some(Ok(Done::Restart)));
        assert_eq!(code(msi_exit(1602)), Some(Err("update_cancelled")));
        assert_eq!(code(msi_exit(1925)), Some(Err("update_no_permission")));
        assert_eq!(code(msi_exit(1603)), None);
    }

    /// An installed app that prints `version`, a package and a `pkexec`
    /// that runs `script` instead of asking for the password.
    #[cfg(unix)]
    fn deb(dir: &Path, version: &str, script: &str) -> (App, Change) {
        let program = |name: &str, text: &str| {
            use std::os::unix::fs::PermissionsExt;
            let path = dir.join(name);
            std::fs::write(&path, format!("#!/bin/sh\n{text}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            path
        };
        let app = App {
            exe: program("kget-gui", &format!("echo kget-gui {version}")),
            args: Vec::new(),
            kget: None,
        };
        let pkexec = Some(program("pkexec", script));
        let path = dir.join("kget.deb");
        std::fs::write(&path, "abc").unwrap();
        let package = Package {
            path,
            name: "kget.deb".into(),
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into(),
        };
        (app, Change::Deb { package, pkexec })
    }

    #[cfg(unix)]
    #[test]
    fn the_deb_is_installed_with_the_password_of_the_system() {
        let apply = |version: &str, script: &str| {
            let dir = tempfile::tempdir().unwrap();
            let (app, change) = deb(dir.path(), version, script);
            let result = change.apply(&app, "9.9.9");
            let args = std::fs::read_to_string(dir.path().join("args")).unwrap_or_default();
            (result, args)
        };
        let record = r#"echo "$@" > "$(dirname "$0")/args""#;
        let (result, args) = apply("9.9.9", record);
        assert_eq!(result, Ok(Done::Updated));
        assert!(args.starts_with("apt-get install -y "), "{args}");
        assert!(args.trim_end().ends_with("/kget.deb"), "{args}");

        let code = |script: &str| apply("1.0.0", script).0.unwrap_err().code;
        assert_eq!(code("exit 126"), "update_cancelled");
        assert_eq!(code("exit 127"), "update_no_permission");
        let failed = apply("1.0.0", "echo 'E: broken' >&2; exit 100")
            .0
            .unwrap_err();
        assert_eq!(failed.code, "update_failed");
        assert!(failed.message.contains("E: broken"), "{failed:?}");
        // apt-get was happy, but the old version is still there.
        let failed = apply("1.0.0", "exit 0").0.unwrap_err();
        assert!(failed.message.contains("installed is 1.0.0"), "{failed:?}");
    }

    /// Between the download and the installation other programs of the user
    /// can write to the file, and it is installed with more rights.
    #[cfg(unix)]
    #[test]
    fn a_package_changed_after_the_download_is_not_installed() {
        let dir = tempfile::tempdir().unwrap();
        let (app, change) = deb(dir.path(), "9.9.9", "touch \"$(dirname \"$0\")/ran\"");
        std::fs::write(dir.path().join("kget.deb"), "changed").unwrap();
        let failed = change.apply(&app, "9.9.9").unwrap_err();
        assert_eq!(failed.code, "update_bad_checksum");
        assert!(!dir.path().join("ran").exists());
    }

    fn probe(exe: &str, os: &'static str) -> su::Probe {
        su::Probe {
            exe: exe.into(),
            appimage: None,
            appdir: None,
            scoop_roots: Vec::new(),
            cargo_bin: Some("/home/me/.cargo/bin".into()),
            os,
        }
    }

    #[test]
    fn says_what_to_run_when_the_button_cannot_update() {
        let command = |exe: &str, os, owner| {
            let probe = probe(exe, os);
            match support_of(&probe, &su::detect(&probe, |_| owner), true) {
                Support::Button => "button".to_string(),
                Support::Command { command, .. } => command.unwrap_or_default(),
            }
        };
        let linux = |exe: &str, owner| command(exe, "linux", owner);
        assert_eq!(
            linux("/usr/bin/kget-gui", Some(su::Owner::Pacman)),
            "yay -Syu kget"
        );
        assert_eq!(
            linux("/usr/bin/kget-gui", Some(su::Owner::Rpm)),
            "sudo dnf upgrade kget"
        );
        assert_eq!(
            linux("/nix/store/x/bin/kget-gui", None),
            "nix profile upgrade kget"
        );
        assert_eq!(
            linux("/home/me/.cargo/bin/kget-gui", None),
            "cargo install Kget --locked --force"
        );
        assert_eq!(
            linux("/src/kget/target/release/kget-gui", None),
            "git pull && cargo build --release --features gui"
        );
        let windows = |exe: &str| command(exe, "windows", None);
        let global = r"C:\ProgramData\scoop\apps\kget\1.9.3\kget-gui.exe";
        assert_eq!(windows(global), "scoop update -g kget");
        for button in [
            r"C:\Program Files\KGet\kget-gui.exe",
            r"\\?\C:\Users\me\scoop\apps\kget\1.9.3\kget-gui.exe",
        ] {
            assert_eq!(windows(button), "button", "{button}");
        }
    }

    /// `kget --gui` of a hand-made build: the kget of a release has no
    /// window, so putting it there would take the app away.
    #[test]
    fn a_kget_with_a_window_is_not_replaced_by_one_without() {
        let probe = probe("/opt/kget/kget", "linux");
        let install = su::detect(&probe, |_| None);
        assert!(matches!(install, Install::Standalone { .. }));
        assert_ne!(support_of(&probe, &install, false), Support::Button);
    }

    #[test]
    fn a_custom_scoop_folder_is_recognized() {
        let mut probe = probe(r"\\?\D:\Tools\apps\kget\1.9.3\kget-gui.exe", "windows");
        probe.scoop_roots = vec![(r"D:\Tools".into(), false)];
        assert_eq!(
            su::detect(&probe, |_| None),
            Install::Scoop { global: false }
        );
        assert_eq!(
            without_verbatim(&probe.exe),
            Path::new(r"D:\Tools\apps\kget\1.9.3\kget-gui.exe")
        );
        let share = Path::new(r"\\?\UNC\server\kget.exe");
        assert_eq!(without_verbatim(share), share);
    }

    #[test]
    fn progress_goes_over_all_the_files() {
        let mut meter = Meter::new(2);
        let at = |meter: &Meter, bytes, total| match meter.event(bytes, total) {
            JsonEvent::Progress {
                bytes,
                total,
                progress,
                ..
            } => (bytes, total, progress),
            other => panic!("{other:?}"),
        };
        assert_eq!(at(&meter, 50, Some(100)), (50, None, Some(0.25)));
        meter.report(100, Some(100));
        meter.next_file();
        assert_eq!(at(&meter, 0, Some(300)), (100, Some(400), Some(0.5)));
        assert_eq!(at(&meter, 300, Some(300)), (400, Some(400), Some(1.0)));
    }

    #[test]
    fn the_hidden_mode_gets_what_the_app_asked() {
        let mut args = EngineArgs {
            app_pid: 7,
            relaunch: true,
            installed: None,
            app: false,
        };
        let line = |a: &EngineArgs| a.command_line().join(" ".as_ref()).into_string().unwrap();
        assert_eq!(line(&args), "update --jsonl --wait-pid 7 --relaunch");
        args.app = true;
        args.installed = Some("/k/kget-gui".into());
        assert_eq!(
            line(&args),
            "--update-app --wait-pid 7 --relaunch --installed-exe /k/kget-gui"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_failed_swap_keeps_the_old_mac_app() {
        let dir = tempfile::tempdir().unwrap();
        let main = |app: &str| dir.path().join(app).join("Contents/MacOS/KGet");
        for (name, text) in [("KGet.app", "old"), (su::FRESH_APP, "new")] {
            std::fs::create_dir_all(main(name).parent().unwrap()).unwrap();
            std::fs::write(main(name), text).unwrap();
        }
        let app = App {
            exe: dir.path().join("KGet.app"),
            args: Vec::new(),
            kget: None,
        };
        let change = || Change::MacApp {
            fresh: FreshApp(dir.path().join(su::FRESH_APP)),
        };
        change().apply(&app, "9.9.9").unwrap();
        assert_eq!(std::fs::read_to_string(main("KGet.app")).unwrap(), "new");
        // The copy is gone, so the second rename fails.
        assert!(change().apply(&app, "9.9.9").is_err());
        assert_eq!(std::fs::read_to_string(main("KGet.app")).unwrap(), "new");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn recognizes_a_translocated_app() {
        let path =
            "/private/var/folders/x/T/AppTranslocation/6F60/d/KGet.app/Contents/MacOS/kget-bin";
        assert!(is_translocated(Path::new(path)));
        assert!(!is_translocated(Path::new("/Applications/KGet.app")));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn refuses_a_download_that_is_not_the_announced_version() {
        let dir = tempfile::tempdir().unwrap();
        let e = check_new_app(dir.path(), "9.9.9").unwrap_err();
        assert!(e.to_string().contains("not KGet 9.9.9"), "{e}");
    }
}
