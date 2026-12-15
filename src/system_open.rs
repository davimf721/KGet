//! The one way kget opens something with the system: [`open`] checks
//! [`allow`], then runs `open` (macOS), `xdg-open` (Linux), or on Windows
//! `ShellExecuteW` (open) and `explorer /select,` (reveal). Magnet links,
//! files, folders and the Transmission web page all go through it.
//!
//! Windows never goes through `cmd.exe`: its command line treats
//! `& | < > ^ %` as syntax, and a file name chosen by a server may contain
//! them. `ShellExecuteW` takes the target as one string and parses nothing.
//!
//! `KGET_OPEN_COMMAND` replaces the system opener:
//!
//! - unset, empty or `system`: the system opener;
//! - `none`: do nothing, and succeed;
//! - `record:<file>`: append `<action>\t<target>` (action `open` or
//!   `reveal`) to `<file>` and do nothing else, so a test can check what
//!   kget would have opened;
//! - `fail`, or any other value: refuse with an error.
//!
//! When `KGET_TEST` is set, unset means `fail`: a test can never start the
//! real handler (on a Mac with KGet.app installed, every magnet link opened
//! a KGet window). `.cargo/config.toml` sets `KGET_TEST` for everything cargo
//! runs (`cargo test`, and also `cargo run`: use `KGET_OPEN_COMMAND=system`
//! there to try the real opener).

use std::ffi::OsStr;
use std::io::{self, Write};
use std::path::PathBuf;

/// Replaces the system opener; see the module documentation.
pub const OPEN_COMMAND_ENV: &str = "KGET_OPEN_COMMAND";
/// Marks a test run: the system opener is refused unless asked for.
pub const TEST_ENV: &str = "KGET_TEST";

/// What the caller wants the system to do with the target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Open with the default application (or handler, for a link).
    Open,
    /// Show in the file manager.
    Reveal,
}

impl Action {
    fn name(self) -> &'static str {
        match self {
            Action::Open => "open",
            Action::Reveal => "reveal",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Mode {
    System,
    Nothing,
    Record(PathBuf),
    Fail(String),
}

fn mode(open_command: Option<&OsStr>, test: bool) -> Mode {
    let value = match open_command {
        Some(v) if !v.is_empty() => v,
        _ if test => {
            return Mode::Fail(format!(
                "{TEST_ENV} is set, so kget does not open anything with the system; \
                 set {OPEN_COMMAND_ENV} to none, record:<file> or system"
            ));
        }
        _ => return Mode::System,
    };
    let Some(value) = value.to_str() else {
        return Mode::Fail(format!("{OPEN_COMMAND_ENV} is not valid Unicode"));
    };
    match value {
        "system" => Mode::System,
        "none" => Mode::Nothing,
        "fail" => Mode::Fail(format!("{OPEN_COMMAND_ENV}=fail")),
        _ => match value.strip_prefix("record:") {
            Some(file) if !file.is_empty() => Mode::Record(PathBuf::from(file)),
            _ => Mode::Fail(format!(
                "Unknown {OPEN_COMMAND_ENV} value {value:?} (use system, none, record:<file> or fail)"
            )),
        },
    }
}

fn apply(mode: Mode, action: Action, target: &OsStr) -> io::Result<bool> {
    match mode {
        Mode::System => Ok(true),
        Mode::Nothing => Ok(false),
        Mode::Record(file) => {
            let line = format!("{}\t{}\n", action.name(), target.to_string_lossy());
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(file)?
                .write_all(line.as_bytes())?;
            Ok(false)
        }
        Mode::Fail(why) => Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "Not opening {} with the system: {why}",
                target.to_string_lossy()
            ),
        )),
    }
}

/// Open (`Action::Open`) or show in the file manager (`Action::Reveal`)
/// `target` with the system, after [`allow`]. The opener gets no stdin,
/// stdout or stderr (the native host's stdout is its protocol) and is not
/// waited for. `Ok(true)`: the system opener was started; `Ok(false)`:
/// `KGET_OPEN_COMMAND` handled it instead.
pub fn open(action: Action, target: &OsStr) -> io::Result<bool> {
    let target = absolute_target(target)?;
    if !allow(action, &target)? {
        return Ok(false);
    }
    platform_open(action, &target)?;
    Ok(true)
}

/// Whether `target` is a link (`magnet:`, `http:`, ...) rather than a path.
/// A one-letter scheme is a Windows drive (`C:`), so it is a path.
fn is_link(target: &OsStr) -> bool {
    let Some((scheme, _)) = target.to_str().and_then(|t| t.split_once(':')) else {
        return false;
    };
    scheme.len() >= 2
        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
}

/// A path made absolute, so that no opener looks a bare name up in a search
/// path (`ShellExecuteW`) or reads a leading `-` as an option (macOS
/// `open`). Links are returned as they are.
fn absolute_target(target: &OsStr) -> io::Result<std::borrow::Cow<'_, OsStr>> {
    use std::borrow::Cow;
    if is_link(target) {
        return Ok(Cow::Borrowed(target));
    }
    Ok(Cow::Owned(std::path::absolute(target)?.into_os_string()))
}

/// Start `cmd` detached from our stdio and reap it in the background.
#[cfg(not(windows))]
fn spawn_detached(mut cmd: std::process::Command) -> io::Result<()> {
    use std::process::Stdio;
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(target_os = "macos")]
fn platform_open(action: Action, target: &OsStr) -> io::Result<()> {
    let mut cmd = std::process::Command::new("open");
    if action == Action::Reveal {
        cmd.arg("-R");
    }
    cmd.arg(target);
    spawn_detached(cmd)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn platform_open(action: Action, target: &OsStr) -> io::Result<()> {
    let path = std::path::Path::new(target);
    // xdg-open cannot select a file: reveal opens its folder.
    let target = match action {
        Action::Reveal => path.parent().unwrap_or(path).as_os_str(),
        Action::Open => target,
    };
    let mut cmd = std::process::Command::new("xdg-open");
    cmd.arg(target);
    spawn_detached(cmd)
}

#[cfg(windows)]
fn platform_open(action: Action, target: &OsStr) -> io::Result<()> {
    match action {
        Action::Open => shell_execute(target),
        Action::Reveal => {
            use std::os::windows::process::CommandExt;
            use std::process::Stdio;
            // explorer parses its own command line (not cmd syntax); Windows
            // paths cannot contain `"`, so quoting the path is enough. A
            // trailing `\` (a drive root) would escape the closing quote.
            let path = target.to_string_lossy();
            let path = path.trim_end_matches('\\');
            let mut child = std::process::Command::new("explorer")
                .raw_arg(format!("/select,\"{path}\""))
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
            std::thread::spawn(move || child.wait());
            Ok(())
        }
    }
}

/// The target as a NUL-terminated UTF-16 string, exactly as given.
#[cfg(windows)]
fn to_wide(target: &OsStr) -> io::Result<Vec<u16>> {
    use std::os::windows::ffi::OsStrExt;
    let mut wide: Vec<u16> = target.encode_wide().collect();
    if wide.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path contains a NUL character",
        ));
    }
    wide.push(0);
    Ok(wide)
}

/// `ShellExecuteW` with the default verb: the file, folder or link is one
/// UTF-16 string, with no command line and no environment expansion.
#[cfg(windows)]
fn shell_execute(target: &OsStr) -> io::Result<()> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let file = to_wide(target)?;
    // SAFETY: `file` is a NUL-terminated UTF-16 string that outlives the
    // call; a null window, verb (the default one), parameters and directory
    // are allowed.
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            std::ptr::null(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    // Values above 32 mean success.
    if result as isize > 32 {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "Windows could not open {} (ShellExecuteW error {})",
            target.to_string_lossy(),
            result as isize
        )))
    }
}

/// Call before starting the system opener for `target`. `Ok(true)`: go on
/// and start it. `Ok(false)`: `KGET_OPEN_COMMAND` handled it (nothing to
/// start). `Err`: refused, which is the default in tests.
pub fn allow(action: Action, target: &OsStr) -> io::Result<bool> {
    let test = cfg!(test) || std::env::var_os(TEST_ENV).is_some();
    apply(
        mode(std::env::var_os(OPEN_COMMAND_ENV).as_deref(), test),
        action,
        target,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(v: Option<&str>, test: bool) -> Mode {
        mode(v.map(OsStr::new), test)
    }

    #[test]
    fn default_is_the_system_opener_outside_tests() {
        assert_eq!(m(None, false), Mode::System);
        assert_eq!(m(Some(""), false), Mode::System);
        assert_eq!(m(Some("system"), false), Mode::System);
    }

    #[test]
    fn tests_refuse_the_system_opener_unless_asked() {
        assert!(matches!(m(None, true), Mode::Fail(_)));
        assert!(matches!(m(Some(""), true), Mode::Fail(_)));
        assert_eq!(m(Some("system"), true), Mode::System);
        assert_eq!(m(Some("none"), true), Mode::Nothing);
    }

    #[test]
    fn values() {
        assert_eq!(m(Some("none"), false), Mode::Nothing);
        assert!(matches!(m(Some("fail"), false), Mode::Fail(_)));
        assert_eq!(
            m(Some("record:/x/y.txt"), false),
            Mode::Record(PathBuf::from("/x/y.txt"))
        );
        // An unknown value or an empty record path refuses; it never falls
        // back to the system opener.
        assert!(matches!(m(Some("record:"), false), Mode::Fail(_)));
        assert!(matches!(m(Some("xdg-open"), false), Mode::Fail(_)));
    }

    #[test]
    fn allow_refuses_in_unit_tests_without_the_variable() {
        // cfg!(test) counts as the test marker even without KGET_TEST.
        if std::env::var_os(OPEN_COMMAND_ENV).is_none() {
            let err = allow(Action::Open, OsStr::new("magnet:?xt=urn:btih:x")).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        }
    }

    #[test]
    fn record_appends_one_line_per_call_and_starts_nothing() {
        let dir = std::env::temp_dir().join(format!("kget-open-record-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("opened.txt");
        let _ = std::fs::remove_file(&file);
        let rec = || Mode::Record(file.clone());
        assert!(
            !apply(
                rec(),
                Action::Open,
                OsStr::new("magnet:?xt=urn:btih:a&dn=b")
            )
            .unwrap()
        );
        assert!(!apply(rec(), Action::Reveal, OsStr::new("/d/f.iso")).unwrap());
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "open\tmagnet:?xt=urn:btih:a&dn=b\nreveal\t/d/f.iso\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Rust source files under `src/`, with their text.
    fn sources() -> Vec<(PathBuf, String)> {
        let mut files = Vec::new();
        let mut stack = vec![PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src")];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    let text = std::fs::read_to_string(&path).unwrap();
                    files.push((path, text));
                }
            }
        }
        files
    }

    /// Only this module starts a system opener, so every one goes through
    /// `allow` (and, on Windows, never through cmd).
    #[test]
    fn every_system_opener_is_in_this_module() {
        let q = '"';
        let openers = [
            format!("Command::new({q}open{q})"),
            format!("Command::new({q}xdg-open{q})"),
            format!("Command::new({q}explorer{q})"),
            "ShellExecute".to_string(),
        ];
        let elsewhere: Vec<String> = sources()
            .into_iter()
            .filter(|(path, text)| {
                !path.ends_with("system_open.rs") && openers.iter().any(|o| text.contains(o))
            })
            .map(|(path, _)| path.display().to_string())
            .collect();
        assert!(
            elsewhere.is_empty(),
            "system opener outside system_open::open: {elsewhere:?}"
        );
    }

    /// No code starts cmd.exe: its command line treats `& | < > ^ %` in a
    /// file name as syntax. Comments are skipped; the patterns are built at
    /// run time so this test does not match itself.
    #[test]
    fn nothing_runs_cmd() {
        let q = '"';
        let patterns = [
            format!("Command::new({q}cmd"),
            format!("{q}cmd.exe{q}"),
            format!("{q}/C{q}"),
            format!("{q}/c{q}"),
            format!("{q}start{q}, {q}{q}"),
        ];
        let mut found = Vec::new();
        for (path, text) in sources() {
            for (n, line) in text.lines().enumerate() {
                let code = line.trim_start();
                if code.starts_with("//") {
                    continue;
                }
                if patterns.iter().any(|p| code.contains(p.as_str())) {
                    found.push(format!("{}:{}: {}", path.display(), n + 1, code));
                }
            }
        }
        assert!(found.is_empty(), "cmd.exe started in: {found:#?}");
    }

    /// Paths reach the opener absolute (no search-path lookup, no leading
    /// `-` read as an option); links and absolute paths are unchanged.
    #[test]
    fn paths_are_made_absolute_and_links_are_not() {
        let cwd = std::env::current_dir().unwrap();
        for rel in ["-aCalculator", "calc", "sub/report&calc ^x %PATH%.txt"] {
            let abs = absolute_target(OsStr::new(rel)).unwrap();
            assert!(std::path::Path::new(&*abs).is_absolute(), "{rel}");
            assert_eq!(std::path::Path::new(&*abs), cwd.join(rel), "{rel}");
        }
        for link in [
            "magnet:?xt=urn:btih:a&dn=-x",
            "http://127.0.0.1:9091/transmission/web/",
            "https://e.com/a b",
        ] {
            assert_eq!(absolute_target(OsStr::new(link)).unwrap(), OsStr::new(link));
        }
        let abs = cwd.join("x.iso");
        assert_eq!(absolute_target(abs.as_os_str()).unwrap(), abs.as_os_str());
        assert!(!is_link(OsStr::new("C:\\d\\x.iso")));
        assert!(!is_link(OsStr::new("-a:b")));
    }

    /// On Windows the target reaches ShellExecuteW unchanged, with no
    /// quoting added.
    #[cfg(windows)]
    #[test]
    fn the_target_reaches_shell_execute_intact() {
        for t in [
            "C:\\Users\\ana\\Downloads\\relatorio&calc",
            "C:\\d\\report&calc ^x %PATH% y.txt",
            "magnet:?xt=urn:btih:a&dn=b^c%PATH%|d e",
        ] {
            let wide = to_wide(OsStr::new(t)).unwrap();
            assert_eq!(wide.last(), Some(&0));
            assert_eq!(String::from_utf16(&wide[..wide.len() - 1]).unwrap(), t);
        }
        assert!(to_wide(OsStr::new("a\0b")).is_err());
    }

    /// Targets with characters that are syntax for cmd.exe reach the
    /// opener as one intact string.
    #[test]
    fn special_characters_reach_the_opener_intact() {
        let dir = std::env::temp_dir().join(format!("kget-open-special-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("opened.txt");
        let targets = [
            "C:\\Users\\ana\\Downloads\\relatorio&calc",
            "report&calc ^x %PATH% y.txt",
            "a|b<c>d^^e%%f&&g",
            "magnet:?xt=urn:btih:a&dn=b^c%PATH%|d e",
        ];
        for t in targets {
            assert!(!apply(Mode::Record(file.clone()), Action::Open, OsStr::new(t)).unwrap());
        }
        let want: String = targets.iter().map(|t| format!("open\t{t}\n")).collect();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), want);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
