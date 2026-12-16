//! The `run` action of a smart rule: a command run after each download the
//! rule matched.
//!
//! ```json
//! {
//!   "name": "Notify",
//!   "match": { "extensions": ["iso"] },
//!   "action": { "run": ["/usr/local/bin/notify", "--file", "{path}"], "run_timeout": 60 }
//! }
//! ```
//!
//! The program and its arguments are a list and run with no shell, no
//! stdin and a time limit ([`DEFAULT_TIMEOUT`], or `run_timeout` seconds).
//! In each argument `{path}` (absolute path of the saved file or folder),
//! `{name}` (its file name), `{url}` (the URL, credentials removed) and
//! `{size}` (bytes) are replaced; any other `{word}` is refused when the
//! rule is checked. The program itself is fixed: it cannot be a
//! placeholder, so a URL never chooses what runs.
//!
//! The command runs once the file is in place (after `--extract`), and only
//! for a file the job saved or linked: not for one `--no-clobber` kept, a
//! skipped duplicate, a failed or cancelled download, or a torrent handed to
//! the system's app. Its exit status and the end of its output are reported
//! with a `rule_command` event (in the daemon's log, too); a failure is a
//! warning and never fails the download.
//!
//! The command comes only from `config.json` (the user's rules): a job sent
//! through the MCP server, the browser extension or the daemon's socket
//! cannot set or change it (a test checks those sources, and the daemon
//! refuses unknown job fields). On Windows a `.bat` or `.cmd` file is
//! started by the system through `cmd.exe`; point the rule at an `.exe` to
//! keep the no-shell guarantee.

use crate::events::JsonEvent;
use crate::runner::Reporter;
use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

/// Time limit of a rule's command without `run_timeout`.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(600);
/// Longest `run_timeout`, in seconds (one hour).
pub const MAX_TIMEOUT_SECS: u64 = 3600;
/// Placeholders replaced in the arguments.
pub const PLACEHOLDERS: &[&str] = &["path", "name", "url", "size"];

/// A matching rule's command, carried from the rules to the end of the job
/// (never through the job itself, which clients may send).
#[derive(Debug, Clone, PartialEq)]
pub struct RuleCommand {
    /// Name of the rule
    pub rule: String,
    /// Program and arguments, placeholders not yet replaced
    pub argv: Vec<String>,
    /// Time limit
    pub timeout: Duration,
}

/// What the placeholders stand for.
#[derive(Debug, Clone)]
pub struct Values<'a> {
    pub path: &'a Path,
    pub url: &'a str,
    pub size: u64,
}

/// Check a `run` list: a program, at most
/// [`MAX_COMMAND_ARGS`](crate::when_done::MAX_COMMAND_ARGS) entries of at
/// most [`MAX_ARG_LEN`](crate::when_done::MAX_ARG_LEN) bytes, no NUL byte,
/// a program without placeholders, and only known placeholders.
pub fn validate(argv: &[String], timeout_secs: Option<u64>) -> Result<(), String> {
    let Some(program) = argv.first() else {
        return Err("run needs a program".into());
    };
    if program.trim().is_empty() {
        return Err("run needs a program".into());
    }
    if argv.len() > crate::when_done::MAX_COMMAND_ARGS {
        return Err(format!(
            "run has more than {} entries",
            crate::when_done::MAX_COMMAND_ARGS
        ));
    }
    for a in argv {
        if a.len() > crate::when_done::MAX_ARG_LEN {
            return Err(format!(
                "a run argument is longer than {} bytes",
                crate::when_done::MAX_ARG_LEN
            ));
        }
        if a.contains('\0') {
            return Err("a run argument contains a NUL byte".into());
        }
        for word in placeholders_in(a) {
            if !PLACEHOLDERS.contains(&word) {
                return Err(format!(
                    "unknown placeholder {{{word}}} in run (use {})",
                    PLACEHOLDERS
                        .iter()
                        .map(|p| format!("{{{p}}}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
        }
    }
    if !placeholders_in(program).is_empty() {
        return Err("the program to run cannot be a placeholder".into());
    }
    if let Some(t) = timeout_secs
        && !(1..=MAX_TIMEOUT_SECS).contains(&t)
    {
        return Err(format!("run_timeout must be 1-{MAX_TIMEOUT_SECS} seconds"));
    }
    Ok(())
}

/// The `{word}` names in `arg` (letters and `_` only).
fn placeholders_in(arg: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = arg;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        match after.find('}') {
            Some(close)
                if close > 0
                    && after[..close]
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_') =>
            {
                out.push(&after[..close]);
                rest = &after[close + 1..];
            }
            _ => rest = after,
        }
    }
    out
}

/// Replace the placeholders. An argument that is exactly `{path}` gets the
/// path as it is (not converted to text).
pub fn render(argv: &[String], v: &Values) -> Vec<OsString> {
    let name = v
        .path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let path_text = v.path.to_string_lossy();
    let url = crate::queue::redact_url(v.url);
    let size = v.size.to_string();
    argv.iter()
        .enumerate()
        .map(|(i, a)| {
            if i > 0 && a == "{path}" {
                return v.path.as_os_str().to_os_string();
            }
            if i == 0 {
                return OsString::from(a);
            }
            OsString::from(
                a.replace("{path}", &path_text)
                    .replace("{name}", &name)
                    .replace("{url}", &url)
                    .replace("{size}", &size),
            )
        })
        .collect()
}

/// Command line for `kget --rules list` and `--doctor`.
pub fn describe(argv: &[String]) -> String {
    shlex::try_join(argv.iter().map(String::as_str)).unwrap_or_else(|_| argv.join(" "))
}

/// Run `cmd` for a saved file and report it (`rule_command` event, or a
/// line in text mode). Never fails: a problem is a warning.
pub fn run_after(cmd: &RuleCommand, v: &Values, reporter: &Reporter) {
    let argv = render(&cmd.argv, v);
    let program = cmd.argv.first().cloned().unwrap_or_default();
    let (ok, exit_code, message, output) =
        match crate::when_done::run_program(&argv, cmd.timeout, true) {
            Ok(done) => {
                let output = [done.stdout, done.stderr]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n");
                (
                    done.status.success(),
                    done.status.code(),
                    format!("{} exited with {}", done.program, done.status),
                    output,
                )
            }
            Err(e) => (false, None, e, String::new()),
        };
    if reporter.events.is_some() {
        reporter.emit(&JsonEvent::RuleCommand {
            rule: cmd.rule.clone(),
            program,
            ok,
            exit_code,
            message,
            output,
        });
    } else if !ok {
        eprintln!("Warning: rule '{}' command: {message}", cmd.rule);
        if !output.is_empty() {
            eprintln!("{output}");
        }
    } else if !reporter.quiet {
        println!("Rule '{}' ran {message}", cmd.rule);
        if !output.is_empty() {
            println!("{output}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn validate_checks_program_placeholders_and_limits() {
        assert!(validate(&s(&["notify", "{path}", "{name}", "{url}", "{size}"]), None).is_ok());
        assert!(validate(&s(&["notify", "--file={path}", "{path}.done"]), Some(60)).is_ok());
        // Braces that are not a placeholder are text.
        assert!(validate(&s(&["jq", "{ .a }", "{}", "{a-b}"]), None).is_ok());
        assert!(validate(&[], None).is_err());
        assert!(validate(&s(&["  "]), None).is_err());
        assert!(
            validate(&s(&["{path}"]), None).is_err(),
            "program from the URL"
        );
        assert!(validate(&s(&["x{name}"]), None).is_err());
        let err = validate(&s(&["notify", "{home}"]), None).unwrap_err();
        assert!(err.contains("{home}"), "{err}");
        assert!(validate(&s(&["notify", "a\0b"]), None).is_err());
        assert!(validate(&vec!["x".to_string(); 65], None).is_err());
        assert!(validate(&s(&["notify", &"a".repeat(4097)]), None).is_err());
        assert!(validate(&s(&["notify"]), Some(0)).is_err());
        assert!(validate(&s(&["notify"]), Some(3601)).is_err());
    }

    #[test]
    fn render_replaces_placeholders_and_hides_credentials() {
        let path = Path::new("/data/dl/my file.iso");
        let v = Values {
            path,
            url: "https://alice:hunter@example.com/my%20file.iso",
            size: 42,
        };
        let out = render(
            &s(&[
                "{name}",
                "{path}",
                "--name={name}",
                "{url}",
                "{size} bytes",
                "{other}",
            ]),
            &v,
        );
        let out: Vec<String> = out.iter().map(|o| o.to_string_lossy().into()).collect();
        assert_eq!(out[0], "{name}", "the program is never replaced");
        assert_eq!(out[1], "/data/dl/my file.iso");
        assert_eq!(out[2], "--name=my file.iso");
        assert!(
            !out[3].contains("hunter") && !out[3].contains("alice"),
            "{}",
            out[3]
        );
        assert!(out[3].contains("example.com/my%20file.iso"), "{}", out[3]);
        assert_eq!(out[4], "42 bytes");
        assert_eq!(out[5], "{other}");
    }

    #[test]
    fn describe_quotes_arguments() {
        assert_eq!(
            describe(&s(&["notify", "--title", "Done {name}"])),
            "notify --title 'Done {name}'"
        );
    }

    /// Files under `dirs` (relative to `src/`) whose text contains one of
    /// `needles`.
    fn sources_with(dirs: &[&str], needles: &[&str]) -> Vec<String> {
        let src = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut stack: Vec<_> = dirs.iter().map(|d| src.join(d)).collect();
        let mut found = Vec::new();
        while let Some(path) = stack.pop() {
            if path.is_dir() {
                stack.extend(std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
            } else if let Ok(text) = std::fs::read_to_string(&path)
                && let Some(n) = needles.iter().find(|n| text.contains(*n))
            {
                found.push(format!("{} ({n})", path.display()));
            }
        }
        found
    }

    /// The MCP server, the extension's native host and the daemon's socket
    /// have no way to write rules or a command: they never save the
    /// configuration or touch a rule's `run`.
    #[test]
    fn remote_clients_cannot_set_the_command() {
        let found = sources_with(
            &[
                "mcp",
                "native_host",
                "daemon/protocol.rs",
                "daemon/service.rs",
            ],
            &[
                "save_config",
                "add_rule",
                ".rules.push",
                ".rules.insert",
                "rules::command",
                "run_timeout",
                "action.run",
            ],
        );
        assert!(found.is_empty(), "rules writable from: {found:?}");
        // A job sent to the daemon cannot carry one: unknown fields are refused.
        let p = serde_json::json!({"url": "https://example.com/a.iso", "run": ["touch", "x"]});
        assert!(serde_json::from_value::<crate::daemon::protocol::SubmitParams>(p).is_err());
        // The job itself has no such field (clients send jobs).
        let job = serde_json::to_value(crate::runner::DownloadJob::new("https://e.com/a")).unwrap();
        for key in ["run", "rules", "command", "run_timeout"] {
            assert!(job.get(key).is_none(), "DownloadJob has '{key}'");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_slow_command_is_stopped_and_a_failure_is_reported() {
        let r = crate::when_done::run_program(
            &["sleep".into(), "5".into()],
            Duration::from_millis(300),
            true,
        );
        assert!(r.unwrap_err().contains("was stopped"));
        let done = crate::when_done::run_program(
            &[
                "/bin/sh".into(),
                "-c".into(),
                "echo out; echo err >&2; exit 3".into(),
            ],
            Duration::from_secs(10),
            true,
        )
        .unwrap();
        assert_eq!(done.status.code(), Some(3));
        assert_eq!(done.stdout, "out");
        assert_eq!(done.stderr, "err");
    }
}
