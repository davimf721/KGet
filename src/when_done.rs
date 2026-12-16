//! What the daemon does when its queue finishes (`kget queue when-done`).
//!
//! The queue has finished when a job reaches `completed`, `failed` or
//! `cancelled`, or a paused job is removed, and no job is left queued
//! (scheduled ones included), running, verifying or paused. Then the daemon does the chosen [`WhenDoneAction`]:
//!
//! - `shutdown` / `sleep`: after a countdown ([`DEFAULT_COUNTDOWN_SECS`],
//!   cancelled by `kget queue when-done cancel`), with the system's own
//!   command ([`power_command`]); the countdown is skipped if a job starts
//!   meanwhile. A refusal (no permission) is written to `daemon.log`.
//! - `command`: runs a program with its arguments, never through a shell,
//!   with no stdin and a time limit ([`COMMAND_TIMEOUT`]). On Windows the
//!   system itself starts a `.bat` or `.cmd` file through `cmd.exe`, so
//!   point it at an `.exe` to keep that guarantee.
//!
//! By default the action fires once and the setting goes back to `off`;
//! with `always` it stays armed.
//!
//! Only the local command line, the TUI and the desktop app set it: the MCP
//! server and the browser extension's native host have no way to reach
//! `when_done.set` (a test checks their sources).
//!
//! `KGET_POWER_COMMAND` replaces the system's shutdown and sleep commands,
//! like `KGET_OPEN_COMMAND` does for the opener (see
//! [`system_open`](crate::system_open)):
//!
//! - unset, empty or `system`: the system command;
//! - `none`: do nothing, and succeed;
//! - `record:<file>`: append the action (`shutdown` or `sleep`) as a line to
//!   `<file>` and do nothing else;
//! - `fail`, or any other value: refuse with an error.
//!
//! When `KGET_TEST` is set (`.cargo/config.toml` sets it for everything
//! cargo runs), unset means `fail`: no test ever shuts the machine down.
//! `KGET_WHEN_DONE_COUNTDOWN` sets the countdown in seconds (tests use 1).

use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Replaces the system's shutdown and sleep commands; see the module docs.
pub const POWER_COMMAND_ENV: &str = "KGET_POWER_COMMAND";
/// Countdown before shutdown or sleep, in seconds.
pub const COUNTDOWN_ENV: &str = "KGET_WHEN_DONE_COUNTDOWN";
/// Default countdown before shutdown or sleep.
pub const DEFAULT_COUNTDOWN_SECS: u64 = 60;
/// Longest countdown `KGET_WHEN_DONE_COUNTDOWN` may ask for (one hour).
pub const MAX_COUNTDOWN_SECS: u64 = 3600;
/// How long a `command` may run before it is killed.
pub const COMMAND_TIMEOUT: Duration = Duration::from_secs(600);
/// Most arguments of a `command`, program included.
pub const MAX_COMMAND_ARGS: usize = 64;
/// Longest argument of a `command`, in bytes.
pub const MAX_ARG_LEN: usize = 4096;
/// Bytes of a command's stderr (and stdout) kept for the log.
const STDERR_TAIL: usize = 2048;

/// What to do when the queue finishes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WhenDoneAction {
    /// Nothing
    #[default]
    Off,
    /// Shut the computer down
    Shutdown,
    /// Put the computer to sleep (suspend)
    Sleep,
    /// Run [`WhenDone::command`]
    Command,
}

impl WhenDoneAction {
    /// Lowercase name (`"off"`, `"shutdown"`, ...).
    pub fn as_str(self) -> &'static str {
        match self {
            WhenDoneAction::Off => "off",
            WhenDoneAction::Shutdown => "shutdown",
            WhenDoneAction::Sleep => "sleep",
            WhenDoneAction::Command => "command",
        }
    }

    /// Shutdown or sleep: these wait for a countdown first.
    pub fn is_power(self) -> bool {
        matches!(self, WhenDoneAction::Shutdown | WhenDoneAction::Sleep)
    }
}

/// The when-done setting; also the parameters of `when_done.set`.
///
/// ```json
/// {"action":"command","command":["/usr/local/bin/notify","done"],"always":false}
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WhenDone {
    /// The action (required)
    pub action: WhenDoneAction,
    /// `command` only: the program and its arguments, one item each (no
    /// shell: quotes, `$VAR`, `|` and `;` mean nothing)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub command: Vec<String>,
    /// Keep the setting after it fires (default: back to `off`)
    #[serde(default)]
    pub always: bool,
}

impl WhenDone {
    /// Check the setting before it is stored: a `command` needs a program,
    /// other actions take none; sizes are bounded and NUL is refused.
    pub fn validate(&self) -> Result<(), String> {
        match self.action {
            WhenDoneAction::Command => {
                let Some(program) = self.command.first() else {
                    return Err("action 'command' needs the program to run".into());
                };
                if program.trim().is_empty() {
                    return Err("the program to run is empty".into());
                }
                if self.command.len() > MAX_COMMAND_ARGS {
                    return Err(format!(
                        "at most {MAX_COMMAND_ARGS} arguments (program included)"
                    ));
                }
                if self.command.iter().any(|a| a.len() > MAX_ARG_LEN) {
                    return Err(format!("an argument is longer than {MAX_ARG_LEN} bytes"));
                }
                if self.command.iter().any(|a| a.contains('\0')) {
                    return Err("an argument contains a NUL character".into());
                }
                Ok(())
            }
            _ if !self.command.is_empty() => Err(format!(
                "'command' only goes with action 'command', not '{}'",
                self.action.as_str()
            )),
            _ => Ok(()),
        }
    }

    /// One line for people: `shut down (once)`, `run /x/y a b (always)`.
    pub fn describe(&self) -> String {
        let what = match self.action {
            WhenDoneAction::Off => return "nothing".into(),
            WhenDoneAction::Shutdown => "shut down".to_string(),
            WhenDoneAction::Sleep => "sleep".to_string(),
            WhenDoneAction::Command => format!(
                "run {}",
                shlex::try_join(self.command.iter().map(String::as_str),)
                    .unwrap_or_else(|_| self.command.join(" "))
            ),
        };
        format!("{what} ({})", if self.always { "always" } else { "once" })
    }
}

/// A shutdown or sleep waiting for its countdown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pending {
    /// `shutdown` or `sleep`
    pub action: WhenDoneAction,
    /// When it happens (Unix seconds)
    pub at: u64,
}

/// The last time the action fired.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastRun {
    /// What fired
    pub action: WhenDoneAction,
    /// When (Unix seconds)
    pub at: u64,
    /// It worked (exit status 0)
    pub ok: bool,
    /// What happened, or why it failed
    pub message: String,
}

/// Result of `when_done.get`, `when_done.set` and `when_done.cancel`.
///
/// ```json
/// {"setting":{"action":"shutdown","always":false},"countdown_secs":60,
///  "pending":{"action":"shutdown","at":1797372060},"last":null}
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WhenDoneStatus {
    /// What happens when the queue finishes next
    pub setting: WhenDone,
    /// Countdown before shutdown or sleep, in seconds
    pub countdown_secs: u64,
    /// A shutdown or sleep counting down now
    #[serde(default)]
    pub pending: Option<Pending>,
    /// The last time the action fired since the daemon started
    #[serde(default)]
    pub last: Option<LastRun>,
    /// `when_done.cancel` only: a countdown was stopped
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancelled: Option<bool>,
}

impl WhenDoneStatus {
    /// One line for `kget queue list`, `--doctor` and the TUI, given the
    /// current time (Unix seconds).
    pub fn line(&self, now: u64) -> String {
        if let Some(p) = self.pending {
            return format!(
                "When done: {} in {} s (`kget queue when-done cancel` stops it)",
                if p.action == WhenDoneAction::Sleep {
                    "sleep"
                } else {
                    "shut down"
                },
                p.at.saturating_sub(now)
            );
        }
        match self.setting.action {
            WhenDoneAction::Off => "When done: nothing".into(),
            _ => format!(
                "When done: {}, when the queue finishes",
                self.setting.describe()
            ),
        }
    }
}

/// Split the command line typed after `kget queue when-done command`: one
/// argument is split like a POSIX shell would split words (quotes group,
/// nothing is expanded), several are taken as they are.
pub fn parse_command(args: &[String]) -> Result<Vec<String>, String> {
    match args {
        [] => Err("give the program to run".into()),
        [one] => {
            let words = shlex::split(one).ok_or("unbalanced quotes in the command")?;
            if words.is_empty() {
                return Err("give the program to run".into());
            }
            Ok(words)
        }
        many => Ok(many.to_vec()),
    }
}

/// The countdown before shutdown or sleep: [`COUNTDOWN_ENV`] if it is a
/// number (at most [`MAX_COUNTDOWN_SECS`]), else [`DEFAULT_COUNTDOWN_SECS`].
pub fn countdown_from_env() -> Duration {
    let secs = std::env::var(COUNTDOWN_ENV)
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map(|s| s.min(MAX_COUNTDOWN_SECS))
        .unwrap_or(DEFAULT_COUNTDOWN_SECS);
    Duration::from_secs(secs)
}

// ----------------------------------------------------------------------------
// Shutdown and sleep
// ----------------------------------------------------------------------------

#[derive(Debug, PartialEq, Eq)]
enum PowerMode {
    System,
    Nothing,
    Record(PathBuf),
    Fail(String),
}

fn power_mode(value: Option<&std::ffi::OsStr>, test: bool) -> PowerMode {
    let value = match value {
        Some(v) if !v.is_empty() => v,
        _ if test => {
            return PowerMode::Fail(format!(
                "{} is set, so kget never shuts down or suspends the computer; \
                 set {POWER_COMMAND_ENV} to none, record:<file> or system",
                crate::system_open::TEST_ENV
            ));
        }
        _ => return PowerMode::System,
    };
    let Some(value) = value.to_str() else {
        return PowerMode::Fail(format!("{POWER_COMMAND_ENV} is not valid Unicode"));
    };
    match value {
        "system" => PowerMode::System,
        "none" => PowerMode::Nothing,
        "fail" => PowerMode::Fail(format!("{POWER_COMMAND_ENV}=fail")),
        _ => match value.strip_prefix("record:") {
            Some(file) if !file.is_empty() => PowerMode::Record(PathBuf::from(file)),
            _ => PowerMode::Fail(format!(
                "Unknown {POWER_COMMAND_ENV} value {value:?} (use system, none, record:<file> or fail)"
            )),
        },
    }
}

/// Shut down or put the computer to sleep, through [`POWER_COMMAND_ENV`].
/// `Ok` carries a short description of what happened, `Err` why not (no
/// permission, unsupported system, refused in tests).
pub fn power(action: WhenDoneAction) -> Result<String, String> {
    if !action.is_power() {
        return Err(format!("'{}' is not shutdown or sleep", action.as_str()));
    }
    let test = cfg!(test) || std::env::var_os(crate::system_open::TEST_ENV).is_some();
    match power_mode(std::env::var_os(POWER_COMMAND_ENV).as_deref(), test) {
        PowerMode::System => {
            let argv = power_command(action)?;
            run_argv(&argv, Duration::from_secs(60)).map_err(|e| {
                format!(
                    "cannot {} the computer: {e} (the user running the daemon may not have permission)",
                    if action == WhenDoneAction::Sleep {
                        "suspend"
                    } else {
                        "shut down"
                    }
                )
            })
        }
        PowerMode::Nothing => Ok(format!("{POWER_COMMAND_ENV}=none: nothing done")),
        PowerMode::Record(file) => {
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&file)
                .and_then(|mut f| f.write_all(format!("{}\n", action.as_str()).as_bytes()))
                .map_err(|e| format!("cannot write {}: {e}", file.display()))?;
            Ok(format!("recorded in {}", file.display()))
        }
        PowerMode::Fail(why) => Err(format!("not doing {}: {why}", action.as_str())),
    }
}

/// The system's own command for `action`, program first.
///
/// - macOS: System Events' `shut down` through `osascript` (apps are asked
///   to quit, no root needed; the first time macOS asks for Automation
///   permission, and without it the log shows error -1743), `pmset sleepnow`;
/// - Linux: `systemctl poweroff` / `systemctl suspend` (allowed for the
///   user of the active session by polkit);
/// - Windows: `shutdown /s /t 0`; sleep calls `SetSuspendState` instead
///   (an empty list here).
pub fn power_command(action: WhenDoneAction) -> Result<Vec<OsString>, String> {
    let argv: &[&str] = match action {
        WhenDoneAction::Shutdown if cfg!(target_os = "macos") => &[
            "/usr/bin/osascript",
            "-e",
            "tell application \"System Events\" to shut down",
        ],
        WhenDoneAction::Sleep if cfg!(target_os = "macos") => &["/usr/bin/pmset", "sleepnow"],
        WhenDoneAction::Shutdown if cfg!(target_os = "linux") => &["systemctl", "poweroff"],
        WhenDoneAction::Sleep if cfg!(target_os = "linux") => &["systemctl", "suspend"],
        WhenDoneAction::Shutdown if cfg!(windows) => &["shutdown.exe", "/s", "/t", "0"],
        WhenDoneAction::Sleep if cfg!(windows) => &[],
        WhenDoneAction::Shutdown | WhenDoneAction::Sleep => {
            return Err(format!(
                "{} is not supported on {}",
                action.as_str(),
                std::env::consts::OS
            ));
        }
        _ => return Err(format!("'{}' is not shutdown or sleep", action.as_str())),
    };
    Ok(argv.iter().map(OsString::from).collect())
}

/// Windows sleep: `SetSuspendState` (sleep, not hibernate).
#[cfg(windows)]
fn windows_sleep() -> Result<String, String> {
    use windows_sys::Win32::System::Power::SetSuspendState;
    // SAFETY: plain call with three flags: no hibernate, no forced suspend
    // (apps may object), wake events stay enabled.
    let ok = unsafe { SetSuspendState(false, false, false) };
    if ok {
        Ok("SetSuspendState".into())
    } else {
        Err(format!(
            "SetSuspendState failed: {}",
            std::io::Error::last_os_error()
        ))
    }
}

/// Run `argv` (program first) with no shell, no stdin and no stdout; wait
/// at most `timeout`, then kill it. `Ok`: exit status 0, with a short
/// description; `Err`: could not start, non-zero exit (with the end of its
/// stderr) or timeout.
pub fn run_argv(argv: &[OsString], timeout: Duration) -> Result<String, String> {
    #[cfg(windows)]
    if argv.is_empty() {
        return windows_sleep();
    }
    let done = run_program(argv, timeout, false, None)?;
    let (shown, status, err) = (done.program, done.status, done.stderr);
    if status.success() {
        Ok(format!("{shown} exited with {status}"))
    } else if err.is_empty() {
        Err(format!("{shown} exited with {status}"))
    } else {
        Err(format!("{shown} exited with {status}: {err}"))
    }
}

/// A program [`run_program`] ran to the end.
#[derive(Debug)]
pub(crate) struct Finished {
    /// The program, as given
    pub program: String,
    pub status: std::process::ExitStatus,
    /// End of its standard output (empty unless asked for)
    pub stdout: String,
    /// End of its standard error
    pub stderr: String,
}

/// How long the end of a program's output is waited for once it exited:
/// something it left running in the background may hold the pipes open
/// (a viewer started by `xdg-open`), and must not hold the job.
const PIPE_GRACE: Duration = Duration::from_secs(2);

/// Run `argv` (program first, never empty) with no shell and no stdin, in
/// `cwd` when given, keeping the end of its stderr (and of its stdout with
/// `keep_stdout`); wait at most `timeout`, then kill it and, on Unix,
/// everything it started (its own process group). Returns at most
/// [`PIPE_GRACE`] after the program exits, even when a process it left in
/// the background keeps the pipes open. `Err`: could not start, or timeout.
pub(crate) fn run_program(
    argv: &[OsString],
    timeout: Duration,
    keep_stdout: bool,
    cwd: Option<&std::path::Path>,
) -> Result<Finished, String> {
    let Some((program, args)) = argv.split_first() else {
        return Err("no program to run".into());
    };
    let shown = program.to_string_lossy().into_owned();
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(if keep_stdout {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stderr(Stdio::piped());
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("cannot start {shown}: {e}"))?;
    // Read the pipes on their own threads, so a chatty program never blocks
    // on a full pipe while we wait for it; only the end is kept, in a buffer
    // shared with this thread so what was read is there even when the pipe
    // never closes.
    type Tail = (
        std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
        std::sync::mpsc::Receiver<()>,
    );
    fn drain<R: Read + Send + 'static>(r: Option<R>) -> Tail {
        let buf = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let (tx, rx) = std::sync::mpsc::channel();
        if let Some(mut s) = r {
            let shared = buf.clone();
            std::thread::spawn(move || {
                let mut chunk = [0u8; 8192];
                while let Ok(n) = s.read(&mut chunk) {
                    if n == 0 {
                        break;
                    }
                    let mut tail = crate::guard::lock(&shared);
                    tail.extend_from_slice(&chunk[..n]);
                    if tail.len() > 2 * STDERR_TAIL {
                        let cut = tail.len() - STDERR_TAIL;
                        tail.drain(..cut);
                    }
                }
                let _ = tx.send(());
            });
        } else {
            let _ = tx.send(());
        }
        (buf, rx)
    }
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() >= timeout => {
                kill_tree(&mut child);
                let _ = child.wait();
                return Err(format!(
                    "{shown} did not finish in {} s and was stopped",
                    timeout.as_secs()
                ));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => {
                kill_tree(&mut child);
                return Err(format!("cannot wait for {shown}: {e}"));
            }
        }
    };
    let grace = Instant::now() + PIPE_GRACE.min(timeout.saturating_sub(started.elapsed()));
    let tail = |(buf, done): Tail| {
        let _ = done.recv_timeout(grace.saturating_duration_since(Instant::now()));
        let b = crate::guard::lock(&buf).clone();
        let text = String::from_utf8_lossy(&b).trim().to_string();
        let start = text.len().saturating_sub(STDERR_TAIL);
        let start = (start..=text.len())
            .find(|i| text.is_char_boundary(*i))
            .unwrap_or(text.len());
        text[start..].to_string()
    };
    Ok(Finished {
        program: shown,
        status,
        stdout: tail(stdout),
        stderr: tail(stderr),
    })
}

/// Kill `child` and, on Unix, its whole process group.
fn kill_tree(child: &mut std::process::Child) {
    #[cfg(unix)]
    if let Ok(pid) = libc::pid_t::try_from(child.id()) {
        // SAFETY: plain syscall on the group this function's caller created
        // (process_group(0) makes the child its leader).
        unsafe {
            libc::killpg(pid, libc::SIGKILL);
        }
    }
    let _ = child.kill();
}

/// Run the `command` of `setting` ([`run_argv`] with [`COMMAND_TIMEOUT`]).
pub fn run_command(setting: &WhenDone) -> Result<String, String> {
    setting.validate()?;
    let argv: Vec<OsString> = setting.command.iter().map(OsString::from).collect();
    run_argv(&argv, COMMAND_TIMEOUT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    fn m(v: Option<&str>, test: bool) -> PowerMode {
        power_mode(v.map(OsStr::new), test)
    }

    #[test]
    fn tests_never_reach_the_system_power_command() {
        assert!(matches!(m(None, true), PowerMode::Fail(_)));
        assert!(matches!(m(Some(""), true), PowerMode::Fail(_)));
        assert_eq!(m(None, false), PowerMode::System);
        assert_eq!(m(Some("none"), true), PowerMode::Nothing);
        assert_eq!(
            m(Some("record:/x/p.txt"), false),
            PowerMode::Record(PathBuf::from("/x/p.txt"))
        );
        assert!(matches!(m(Some("record:"), false), PowerMode::Fail(_)));
        assert!(matches!(m(Some("halt"), false), PowerMode::Fail(_)));
        // cfg!(test) counts as the marker: with the variable unset, the
        // real command is refused before anything starts.
        if std::env::var_os(POWER_COMMAND_ENV).is_none() {
            let err = power(WhenDoneAction::Shutdown).unwrap_err();
            assert!(err.contains("never shuts down"), "{err}");
            let err = power(WhenDoneAction::Sleep).unwrap_err();
            assert!(err.contains("never shuts down"), "{err}");
        }
        assert!(power(WhenDoneAction::Command).is_err());
    }

    #[test]
    fn power_commands_never_go_through_a_shell() {
        for action in [WhenDoneAction::Shutdown, WhenDoneAction::Sleep] {
            if let Ok(argv) = power_command(action) {
                for a in &argv {
                    let a = a.to_string_lossy();
                    // Built at run time so `system_open`'s cmd scan does not match it.
                    let shells = [
                        "sh",
                        "bash",
                        "zsh",
                        "cmd",
                        concat!("cmd", ".exe"),
                        "powershell",
                    ];
                    assert!(!shells.contains(&a.as_ref()), "{a}");
                }
            }
        }
        assert!(power_command(WhenDoneAction::Off).is_err());
    }

    #[test]
    fn validate_and_describe() {
        let cmd = |v: &[&str]| WhenDone {
            action: WhenDoneAction::Command,
            command: v.iter().map(|s| s.to_string()).collect(),
            always: false,
        };
        assert!(cmd(&[]).validate().is_err());
        assert!(cmd(&["  "]).validate().is_err());
        assert!(cmd(&["a\0b"]).validate().is_err());
        assert!(cmd(&["x"; MAX_COMMAND_ARGS + 1]).validate().is_err());
        assert!(cmd(&["notify-send", "done"]).validate().is_ok());
        let mut s = cmd(&["notify-send", "all done"]);
        assert_eq!(s.describe(), "run notify-send 'all done' (once)");
        s.always = true;
        assert!(s.describe().ends_with("(always)"));
        let bad = WhenDone {
            action: WhenDoneAction::Shutdown,
            command: vec!["x".into()],
            always: false,
        };
        assert!(bad.validate().is_err());
        assert_eq!(WhenDone::default().describe(), "nothing");
        let json: WhenDone = serde_json::from_str(r#"{"action":"sleep","always":true}"#).unwrap();
        assert_eq!(json.action, WhenDoneAction::Sleep);
        assert!(serde_json::from_str::<WhenDone>(r#"{"action":"reboot"}"#).is_err());
        assert!(serde_json::from_str::<WhenDone>(r#"{"action":"off","x":1}"#).is_err());
        assert!(serde_json::from_str::<WhenDone>("{}").is_err());
    }

    #[test]
    fn parse_command_splits_one_argument_and_keeps_several() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(
            parse_command(&s(&["notify-send 'KGet' \"all done\""])).unwrap(),
            s(&["notify-send", "KGet", "all done"])
        );
        // Nothing is expanded or treated as syntax.
        assert_eq!(
            parse_command(&s(&["echo $HOME; rm -rf x | y"])).unwrap(),
            s(&["echo", "$HOME;", "rm", "-rf", "x", "|", "y"])
        );
        assert_eq!(
            parse_command(&s(&["/My App/run", "a b"])).unwrap(),
            s(&["/My App/run", "a b"])
        );
        assert!(parse_command(&s(&["'open"])).is_err());
        assert!(parse_command(&s(&["   "])).is_err());
        assert!(parse_command(&[]).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn run_argv_reports_status_stderr_and_timeout() {
        let os = |v: &[&str]| v.iter().map(OsString::from).collect::<Vec<_>>();
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("ran");
        // No shell: `;` and `$HOME` reach touch as parts of a file name.
        let odd = dir.path().join("; rm x $HOME");
        let out = run_argv(
            &os(&["touch", marker.to_str().unwrap(), odd.to_str().unwrap()]),
            Duration::from_secs(10),
        );
        assert!(out.is_ok(), "{out:?}");
        assert!(marker.exists() && odd.exists());
        let err = run_argv(&os(&["ls", "/no/such/dir/kget"]), Duration::from_secs(10)).unwrap_err();
        assert!(err.contains("exited with"), "{err}");
        let err = run_argv(&os(&["/no/such/program"]), Duration::from_secs(10)).unwrap_err();
        assert!(err.contains("cannot start"), "{err}");
        let started = Instant::now();
        let err = run_argv(&os(&["sleep", "30"]), Duration::from_millis(300)).unwrap_err();
        assert!(err.contains("was stopped"), "{err}");
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    /// Only the local command line, the TUI and the desktop app may set the
    /// when-done action: the MCP server and the browser extension's native
    /// host must never name its methods.
    #[test]
    fn mcp_and_the_extension_cannot_set_it() {
        let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut stack = vec![src.join("mcp"), src.join("native_host")];
        let mut found = Vec::new();
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                } else if std::fs::read_to_string(&path)
                    .unwrap()
                    .to_ascii_lowercase()
                    .replace('-', "_")
                    .contains("when_done")
                {
                    found.push(path.display().to_string());
                }
            }
        }
        assert!(found.is_empty(), "when-done reachable from: {found:?}");
    }
}
