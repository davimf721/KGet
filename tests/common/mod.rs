//! Shared by the integration tests that start the `kget` program.

#![allow(dead_code)] // some tests that use it are Unix-only

use std::sync::Once;

/// Path of the built `kget`, already started once.
///
/// The first start of a newly built program can take many seconds (macOS
/// checks it, an antivirus on Windows too), and the tests have time limits.
pub fn kget() -> &'static str {
    const BIN: &str = env!("CARGO_BIN_EXE_kget");
    static STARTED_ONCE: Once = Once::new();
    STARTED_ONCE.call_once(|| {
        let config = tempfile::tempdir().unwrap();
        let out = std::process::Command::new(BIN)
            .arg("--version")
            .env("KGET_CONFIG_DIR", config.path())
            .output()
            .unwrap();
        assert!(out.status.success(), "kget --version: {out:?}");
    });
    BIN
}
