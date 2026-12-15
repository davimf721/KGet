//! The one gate in front of every "open with the system" call: `open`
//! (macOS), `xdg-open` (Linux), `explorer` and `cmd /C start` (Windows).
//! Magnet links, files, folders and the Transmission web page all go
//! through [`allow`] before the platform command runs.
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

    /// Every call that starts a system opener must go through `allow` first,
    /// in the same function.
    #[test]
    fn every_system_opener_is_gated() {
        let openers = [
            "Command::new(\"open\")",
            "Command::new(\"xdg-open\")",
            "Command::new(\"explorer\")",
            "\"/C\", \"start\"",
        ];
        let mut ungated = Vec::new();
        let mut stack = vec![PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src")];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|e| e == "rs")
                    && !path.ends_with("system_open.rs")
                {
                    // Each call must have allow( earlier in its own
                    // function, between the last `fn ` and the call.
                    let text = std::fs::read_to_string(&path).unwrap();
                    for opener in openers {
                        for (at, _) in text.match_indices(opener) {
                            let start = text[..at].rfind("fn ").unwrap_or(0);
                            if !text[start..at].contains("allow(") {
                                let line = text[..at].lines().count();
                                ungated.push(format!("{}:{line}", path.display()));
                            }
                        }
                    }
                }
            }
        }
        assert!(
            ungated.is_empty(),
            "system opener without system_open::allow: {ungated:?}"
        );
    }
}
