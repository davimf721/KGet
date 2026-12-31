//! Tests must not touch the computer they run on. On 2026-12-27 one run of the
//! suite cleaned links of a real history, and another put a Mac to sleep.

mod common;

use std::path::Path;

/// Programs that are not written out in `Command::new`, and are not `kget`.
const OTHER_PROGRAMS: [(&str, &str); 4] = [
    ("app_update_tests.rs", "program"), // codesign, ditto...
    ("app_update_tests.rs", "app"),     // a shell script that waits
    ("sftp_tests.rs", "sshd"),
    ("video_cancel_tests.rs", "itself"), // in the source of its fake yt-dlp
];

/// What in `text` could start `kget` without `tests/common`. The other half
/// of the guard is that `Command::new` does not take `common::kget()`.
fn starts_of_kget(file: &str, text: &str) -> Vec<String> {
    // rustfmt breaks long calls into lines.
    let text: String = text.split_whitespace().collect();
    let mut found = Vec::new();
    for word in [concat!("CARGO_BIN", "_EXE"), concat!("cargo", "_bin")] {
        if text.contains(word) {
            found.push(word.to_string());
        }
    }
    for (at, call) in text.match_indices(concat!("Command", "::new(")) {
        let rest = &text[at + call.len()..];
        let program = &rest[..rest.find(')').unwrap_or(rest.len())];
        if !rest.starts_with('"') && !OTHER_PROGRAMS.contains(&(file, program)) {
            found.push(format!("{call}{program})"));
        }
    }
    found
}

/// Only `tests/common` starts `kget`: there it gets `KGET_TEST` and a
/// temporary `KGET_CONFIG_DIR`.
#[test]
fn only_the_shared_helper_starts_kget() {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut checked = 0;
    for entry in std::fs::read_dir(tests).unwrap() {
        let path = entry.unwrap().path();
        let file = path.file_name().unwrap().to_str().unwrap();
        // This one has the examples below.
        if !file.ends_with(".rs") || file == "isolation_tests.rs" {
            continue;
        }
        let found = starts_of_kget(file, &std::fs::read_to_string(&path).unwrap());
        assert!(
            found.is_empty(),
            "{file}: start kget with common::command() or common::isolated(); another program \
             goes in OTHER_PROGRAMS. Found: {found:?}"
        );
        checked += 1;
    }
    assert!(checked > 20, "only {checked} files");
}

#[test]
fn the_check_finds_every_way_to_start_kget() {
    for text in [
        "Command::new(common::kget())",
        "let bin = common::kget();\n    Command::new(bin)",
        "let bin = common::kget().path();\n    std::process::Command::new(bin).arg(\"x\")",
        "Command::new(\n        common::kget()\n            .path(),\n    )",
        "std::process::Command\n    ::new(crate::common::kget().path())",
        "Command::new(env!(\"CARGO_BIN_EXE_kget\"))",
        "Command::cargo_bin(\"kget\")",
        "Command::new(program)", // allowed only in app_update_tests.rs
    ] {
        assert!(!starts_of_kget("a_tests.rs", text).is_empty(), "{text}");
    }
    for text in [
        "common::command()",
        "common::isolated(\"sh\")",
        "Command::new(\"kill\")",
        "Command::new(\n        \"kill\",\n    )",
    ] {
        assert!(starts_of_kget("a_tests.rs", text).is_empty(), "{text}");
    }
    assert!(starts_of_kget("sftp_tests.rs", "Command::new(sshd)").is_empty());
}

#[test]
fn the_shared_helper_isolates_what_it_starts() {
    let cmd = common::command();
    let var = |name: &str| {
        let found = cmd.get_envs().find(|(k, _)| *k == name);
        found.and_then(|(_, v)| v).map(|v| v.to_owned())
    };
    assert_eq!(var("KGET_TEST").unwrap(), "1");
    assert_eq!(var("KGET_KEYCHAIN").unwrap(), "off");
    let config = var("KGET_CONFIG_DIR").unwrap();
    assert!(Path::new(&config).starts_with(std::env::temp_dir()));
}

/// In a test, `kget` stops before it opens the configuration of the user.
/// The home directory is a temporary one, in case it does not.
#[test]
fn kget_in_a_test_refuses_the_real_configuration() {
    let home = tempfile::tempdir().unwrap();
    let mut cmd = common::command();
    cmd.arg("--history")
        .env_remove("KGET_CONFIG_DIR")
        .current_dir(home.path());
    for name in ["HOME", "XDG_CONFIG_HOME", "APPDATA", "USERPROFILE"] {
        cmd.env(name, home.path());
    }
    let out = cmd.output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{stderr}");
    assert!(stderr.contains("KGET_CONFIG_DIR is not"), "{stderr}");
    let left: Vec<_> = std::fs::read_dir(home.path()).unwrap().collect();
    assert!(left.is_empty(), "{left:?}");
}
