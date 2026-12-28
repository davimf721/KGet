//! Shared by the integration tests: the only place that starts the `kget`
//! program, and the configuration of the tests that call the library.
//! `isolation_tests.rs` checks that no other file starts it.

#![allow(dead_code)] // each test program uses a part of it

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{LazyLock, Once};

/// Configuration, history and daemon files of what this test program starts,
/// when a test does not choose its own directory.
static CONFIG: LazyLock<PathBuf> = LazyLock::new(|| {
    let dir = tempfile::Builder::new().prefix("kget-tests-").tempdir();
    dir.unwrap().keep()
});

/// `kget`, set up as in [`isolated`].
pub fn command() -> Command {
    isolated(kget().path())
}

/// `program`, which is a `kget` or starts one, unable to touch this computer:
/// it opens, suspends and installs nothing (`KGET_TEST`), and uses neither
/// the real configuration nor the keychain. `KGET_TEST` is set here, not only
/// by `.cargo/config.toml`: without it, a test run by hand once put a
/// computer to sleep.
pub fn isolated(program: impl AsRef<OsStr>) -> Command {
    let mut cmd = Command::new(program);
    cmd.env("KGET_TEST", "1")
        .env("KGET_CONFIG_DIR", &*CONFIG)
        .env("KGET_KEYCHAIN", "off")
        .env_remove("KGET_RUNTIME_DIR")
        .env_remove("KGET_OPEN_COMMAND")
        .env_remove("KGET_POWER_COMMAND");
    cmd
}

/// For tests that call the library: its configuration and history are in a
/// temporary directory from here on, for the whole test program.
pub fn isolate() -> &'static Path {
    static SET: Once = Once::new();
    SET.call_once(|| kget::config::set_config_dir_override(Some(CONFIG.clone())));
    &CONFIG
}

/// The built `kget`. Not a path, so that `Command::new` does not take it: only
/// [`command`] and [`isolated`] may start it.
pub struct Kget(&'static str);

impl Kget {
    /// To copy the file, or to give to a program that starts it.
    pub fn path(&self) -> &'static str {
        self.0
    }
}

/// The built `kget`, already started once. To start it, use [`command`].
///
/// The first start of a newly built program can take many seconds (macOS
/// checks it, an antivirus on Windows too), and the tests have time limits.
pub fn kget() -> Kget {
    const BIN: &str = env!("CARGO_BIN_EXE_kget");
    static STARTED_ONCE: Once = Once::new();
    STARTED_ONCE.call_once(|| {
        let out = isolated(BIN).arg("--version").output().unwrap();
        assert!(out.status.success(), "kget --version: {out:?}");
    });
    Kget(BIN)
}
