//! Tests must not touch the computer they run on. On 2026-12-27 one run of the
//! suite cleaned links of a real history, and another put a Mac to sleep.

mod common;

use std::path::Path;

/// Only `tests/common` starts `kget`: there it gets `KGET_TEST` and a
/// temporary `KGET_CONFIG_DIR`.
#[test]
fn only_the_shared_helper_starts_kget() {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    // Split, so that this file does not find itself.
    let forbidden = [
        concat!("CARGO_BIN", "_EXE"),
        concat!("cargo", "_bin"),
        concat!("Command::new(common", "::kget"),
        concat!("Command::new(crate::common", "::kget"),
        concat!("Command::new(kget", ")"),
        concat!("Command::new(BIN", ")"),
    ];
    let mut checked = 0;
    for entry in std::fs::read_dir(tests).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        for (n, line) in text.lines().enumerate() {
            for word in forbidden {
                assert!(
                    !line.contains(word),
                    "{}:{}: start kget with common::command() or common::isolated(), \
                     not with {word}",
                    path.display(),
                    n + 1
                );
            }
        }
        checked += 1;
    }
    assert!(checked > 20, "only {checked} files");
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
