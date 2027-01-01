//! Integration tests for KGet CLI
//!
//! These tests verify the command-line interface behavior.

mod common;

use assert_cmd::Command;
use predicates::prelude::*;

/// Isolated config directory, so tests never touch the developer's real config.
fn test_config_dir() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("kget-cli-tests-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Get the kget command for testing (never touches the real keychain)
fn kget() -> Command {
    let mut cmd = Command::from_std(common::command());
    cmd.env("KGET_CONFIG_DIR", test_config_dir());
    cmd.env("KGET_KEYCHAIN", "off");
    cmd
}

/// kget with its own empty config directory.
fn kget_in(dir: &std::path::Path) -> Command {
    let mut cmd = Command::from_std(common::command());
    cmd.env("KGET_CONFIG_DIR", dir);
    cmd.env("KGET_KEYCHAIN", "off");
    cmd
}

// ============================================================================
// CLI Basic Tests
// ============================================================================

#[test]
fn test_cli_version_short() {
    kget()
        .arg("-v")
        .assert()
        .success()
        .stdout(predicate::str::contains("Kget"));
}

#[test]
fn test_cli_version_long() {
    kget()
        .arg("--version")
        .assert()
        .success()
        .stdout(predicate::str::contains("Kget"));
}

#[test]
fn test_cli_help_short() {
    kget()
        .arg("-h")
        .assert()
        .success()
        .stdout(predicate::str::contains("Usage"));
}

#[test]
fn test_cli_help_long() {
    kget()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("download"))
        .stdout(predicate::str::contains("URL"));
}

// ============================================================================
// CLI Argument Parsing Tests
// ============================================================================

#[test]
fn test_cli_quiet_mode_flag() {
    kget()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("-q"))
        .stdout(predicate::str::contains("--quiet"));
}

#[test]
fn test_cli_advanced_mode_flag() {
    kget()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("-a"))
        .stdout(predicate::str::contains("--advanced"));
}

#[test]
fn test_cli_output_flag() {
    kget()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("-O"))
        .stdout(predicate::str::contains("--output"));
}

#[test]
fn test_cli_proxy_flags() {
    kget()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("--proxy"))
        .stdout(predicate::str::contains("--proxy-user"))
        .stdout(predicate::str::contains("--proxy-pass"));
}

#[test]
fn test_cli_torrent_flag() {
    kget()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("-t"))
        .stdout(predicate::str::contains("--torrent"));
}

/// Windows gives the main thread 1 MiB of stack; building the clap command
/// in a debug build needs about that much, so it runs on its own thread.
/// The same limit on Unix reproduces the overflow without that thread.
#[cfg(unix)]
#[test]
fn test_cli_runs_with_a_one_mib_main_stack() {
    let bin = common::kget().path();
    for args in ["-h", "queue throttle -h", "--version"] {
        let out = common::isolated("sh")
            .arg("-c")
            .arg(format!("ulimit -s 1024 && exec \"$0\" {args}"))
            .arg(bin)
            .env("KGET_CONFIG_DIR", tempfile::tempdir().unwrap().path())
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "kget {args} with a 1 MiB stack: {:?}\n{}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn test_cli_ftp_flag() {
    kget()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("--ftp"));
}

#[test]
fn test_cli_sftp_flag() {
    kget()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("--sftp"));
}

#[test]
fn test_cli_speed_limit_flag() {
    kget()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("--limit"))
        .stdout(predicate::str::contains("-l"));
}

#[test]
fn test_cli_cache_flag_is_hidden_but_accepted() {
    kget()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("--no-cache").not());
    kget().args(["--no-cache", "--doctor"]).assert().success();
}

#[test]
fn test_cli_interactive_flag() {
    kget()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("-i"))
        .stdout(predicate::str::contains("--interactive"));
}

#[test]
fn test_cli_jsonl_flag() {
    kget()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("--jsonl"));
}

// ============================================================================
// Error Handling Tests
// ============================================================================

#[test]
fn test_cli_invalid_url_handling() {
    // This should fail gracefully with an invalid URL
    kget()
        .args(["-q", "not-a-valid-url-at-all"])
        .assert()
        .failure();
}

#[test]
fn test_cli_nonexistent_proxy() {
    // Using a non-existent proxy should fail
    kget()
        .args([
            "-q",
            "-p",
            "http://nonexistent-proxy:9999",
            "https://example.com/test.txt",
        ])
        .timeout(std::time::Duration::from_secs(10))
        .assert()
        .failure();
}

// ============================================================================
// Feature Tests
// ============================================================================

#[test]
fn test_cli_gui_flag_present() {
    kget()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("--gui"));
}

// ============================================================================
// Version String Format
// ============================================================================

#[test]
fn test_version_format() {
    let output = kget()
        .arg("-v")
        .output()
        .expect("Failed to execute command");

    let version_string = String::from_utf8_lossy(&output.stdout);

    // Should contain "Kget" and a version number
    assert!(version_string.contains("Kget"));
    // Version should be in format X.Y.Z
    assert!(version_string.contains('.'));
}

// ============================================================================
// Integration with Config
// ============================================================================

#[test]
fn test_config_directory_creation() {
    use kget::Config;

    common::isolate();
    // Loading config should not panic even if directory doesn't exist
    let result = Config::load();
    assert!(result.is_ok());
}

#[test]
fn test_config_save_and_load() {
    use kget::Config;

    // This test verifies the serialization/deserialization cycle
    let config = Config::default();
    let json = serde_json::to_string_pretty(&config).unwrap();
    let loaded: Config = serde_json::from_str(&json).unwrap();

    assert_eq!(config.proxy.enabled, loaded.proxy.enabled);
    assert_eq!(
        config.optimization.compression,
        loaded.optimization.compression
    );
    assert_eq!(config.torrent.dht_enabled, loaded.torrent.dht_enabled);
}

// ============================================================================
// Torrent Backend Detection
// ============================================================================

#[cfg(feature = "torrent-native")]
#[test]
fn test_cli_native_torrent_backend_available() {
    // When torrent-native feature is enabled, the binary should handle magnet links
    // This just verifies the binary compiled with the feature
    kget().arg("--version").assert().success();
}

// ============================================================================
// Magnet Link Detection
// ============================================================================

/// Without a torrent backend, a magnet link is handed to the system's
/// handler. KGET_OPEN_COMMAND records that instead of starting it (on a Mac
/// with KGet.app installed, this test used to open a KGet window per run).
#[cfg(not(feature = "torrent-native"))]
#[test]
fn test_cli_magnet_link_detection() {
    let dir = test_config_dir().join("magnet-handoff");
    std::fs::create_dir_all(&dir).unwrap();
    let record = dir.join("opened.txt");
    let _ = std::fs::remove_file(&record);
    let magnet = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=test";
    kget_in(&dir)
        .env("KGET_OPEN_COMMAND", format!("record:{}", record.display()))
        .args(["-q", magnet])
        .timeout(std::time::Duration::from_secs(20))
        .assert()
        .success();
    assert_eq!(
        std::fs::read_to_string(&record).unwrap(),
        format!("open\t{magnet}\n")
    );
}

/// A magnet link with characters that are syntax for cmd.exe reaches the
/// system opener as one intact target.
#[cfg(not(feature = "torrent-native"))]
#[test]
fn magnet_with_special_characters_reaches_the_opener_intact() {
    let dir = test_config_dir().join("magnet-special");
    std::fs::create_dir_all(&dir).unwrap();
    let record = dir.join("opened.txt");
    let _ = std::fs::remove_file(&record);
    let magnet = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=a^b%PATH%|c&calc";
    kget_in(&dir)
        .env("KGET_OPEN_COMMAND", format!("record:{}", record.display()))
        .args(["-q", magnet])
        .timeout(std::time::Duration::from_secs(20))
        .assert()
        .success();
    assert_eq!(
        std::fs::read_to_string(&record).unwrap(),
        format!("open\t{magnet}\n")
    );
}

/// A file name a server could choose (`&`, `^`, `%` and spaces, all valid
/// on Windows) reaches the system opener intact from the REPL's `open` and
/// `reveal`.
#[test]
fn repl_open_passes_a_special_file_name_intact() {
    let dir = test_config_dir().join("open-special");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("report&calc ^x %PATH% y.txt");
    std::fs::write(&file, b"x").unwrap();
    let record = dir.join("opened.txt");
    let _ = std::fs::remove_file(&record);
    let path = file.display().to_string();
    kget_in(&dir)
        .env("KGET_OPEN_COMMAND", format!("record:{}", record.display()))
        .arg("--interactive")
        .write_stdin(format!("open '{path}'\nreveal '{path}'\nexit\n"))
        .timeout(std::time::Duration::from_secs(20))
        .assert()
        .success();
    assert_eq!(
        std::fs::read_to_string(&record).unwrap(),
        format!("open\t{path}\nreveal\t{path}\n")
    );
}

/// A relative name reaches the opener as an absolute path, so a name that
/// starts with `-` is never read as an option and a bare name is never
/// looked up in a search path.
#[test]
fn repl_open_makes_a_relative_name_absolute() {
    let dir = test_config_dir().join("open-relative");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("-aCalculator");
    std::fs::write(&file, b"x").unwrap();
    let record = dir.join("opened.txt");
    let _ = std::fs::remove_file(&record);
    kget_in(&dir)
        .env("KGET_OPEN_COMMAND", format!("record:{}", record.display()))
        .current_dir(&dir)
        .arg("--interactive")
        .write_stdin("open -aCalculator\nexit\n")
        .timeout(std::time::Duration::from_secs(20))
        .assert()
        .success();
    let line = std::fs::read_to_string(&record).unwrap();
    let opened = line
        .strip_prefix("open\t")
        .and_then(|l| l.strip_suffix('\n'))
        .unwrap_or_else(|| panic!("{line:?}"));
    let opened = std::path::Path::new(opened);
    assert!(opened.is_absolute(), "{line:?}");
    assert_eq!(
        opened.canonicalize().unwrap(),
        file.canonicalize().unwrap(),
        "{line:?}"
    );
}

/// The guard: in a test run (KGET_TEST, set by .cargo/config.toml) kget
/// refuses to start the system opener unless KGET_OPEN_COMMAND allows it.
#[cfg(not(feature = "torrent-native"))]
#[test]
fn test_cli_magnet_refuses_the_system_opener_in_tests() {
    let dir = test_config_dir().join("magnet-guard");
    std::fs::create_dir_all(&dir).unwrap();
    kget_in(&dir)
        .env("KGET_TEST", "1")
        .env_remove("KGET_OPEN_COMMAND")
        .args([
            "-q",
            "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567",
        ])
        .timeout(std::time::Duration::from_secs(20))
        .assert()
        .failure()
        .stderr(predicate::str::contains("KGET_OPEN_COMMAND"));
}

// ============================================================================
// Environment Variable Tests
// ============================================================================

#[test]
fn test_cli_respects_env_vars() {
    // Test that KGET_QUIET environment variable works
    kget()
        .env("KGET_QUIET", "1")
        .arg("--help")
        .assert()
        .success();
}

#[test]
fn test_cli_torrent_backend_env() {
    // Test that KGET_TORRENT_BACKEND env var is recognized
    kget()
        .env("KGET_TORRENT_BACKEND", "native")
        .arg("--help")
        .assert()
        .success();
}

// ============================================================================
// Output Format Tests
// ============================================================================

#[test]
fn test_cli_quiet_produces_minimal_output() {
    // In quiet mode, help should still work but download would be silent
    kget()
        .args(["-q", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Usage"));
}

// ============================================================================
// Concurrent Execution Tests
// ============================================================================

#[test]
fn test_cli_multiple_help_calls() {
    use std::thread;

    // Run multiple instances simultaneously - should not conflict
    let handles: Vec<_> = (0..3)
        .map(|_| {
            thread::spawn(|| {
                kget().arg("--help").assert().success();
            })
        })
        .collect();

    for handle in handles {
        handle.join().unwrap();
    }
}

// ============================================================================
// 1.7.1 regressions
// ============================================================================

#[test]
fn cli_flags_do_not_persist_config() {
    let dir = tempfile::tempdir().unwrap();
    kget_in(dir.path())
        .args([
            "-q",
            "-l",
            "100",
            "--proxy",
            "http://127.0.0.1:9",
            "--retries",
            "1",
            "--timeout",
            "2",
            "http://127.0.0.1:9/file.bin",
        ])
        .assert()
        .failure();
    assert!(
        !dir.path().join("config.json").exists(),
        "CLI flags must not be written to config.json"
    );
}

#[test]
fn save_config_never_stores_proxy_password() {
    let dir = tempfile::tempdir().unwrap();
    kget_in(dir.path())
        .args([
            "--save-config",
            "--proxy",
            "socks5://127.0.0.1:1080",
            "--proxy-user",
            "me",
            "--proxy-pass",
            "secret",
            "-l",
            "2048",
        ])
        .assert()
        .success();
    let text = std::fs::read_to_string(dir.path().join("config.json")).unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["proxy"]["password"], serde_json::Value::Null);
    assert_eq!(v["proxy"]["username"], "me");
    assert_eq!(v["proxy"]["proxy_type"], "Socks5");
    assert_eq!(v["optimization"]["speed_limit"], 2048);
}

#[test]
fn save_config_puts_proxy_password_in_keychain() {
    let dir = tempfile::tempdir().unwrap();
    // In-memory keychain: nothing reaches the real credential store.
    kget_in(dir.path())
        .env("KGET_KEYCHAIN", "mock")
        .args([
            "--save-config",
            "--proxy",
            "http://proxy.local:3128",
            "--proxy-user",
            "me",
            "--proxy-pass",
            "pa55w0rd",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Proxy password saved in the system keychain (http://me@proxy.local:3128)",
        ))
        .stdout(predicate::str::contains("pa55w0rd").not());
    let text = std::fs::read_to_string(dir.path().join("config.json")).unwrap();
    assert!(
        !text.contains("pa55w0rd"),
        "password leaked into config.json"
    );
}

#[test]
fn save_config_without_keychain_warns_and_drops_password() {
    let dir = tempfile::tempdir().unwrap();
    kget_in(dir.path())
        .args([
            "--save-config",
            "--proxy",
            "http://proxy.local:3128",
            "--proxy-user",
            "me",
            "--proxy-pass",
            "pa55w0rd",
        ])
        .assert()
        .success()
        .stderr(predicate::str::contains("proxy password not saved"));
    let text = std::fs::read_to_string(dir.path().join("config.json")).unwrap();
    assert!(!text.contains("pa55w0rd"));
}

#[test]
fn credentials_commands() {
    kget()
        .env("KGET_KEYCHAIN", "mock")
        .args(["--credentials", "list"])
        .assert()
        .success()
        .stdout(predicate::str::contains("No saved credentials"));
    kget()
        .env("KGET_KEYCHAIN", "mock")
        .args(["--credentials", "add", "sftp://alice@example.com"])
        .write_stdin("pw-from-stdin\n")
        .assert()
        .success()
        .stdout(predicate::str::contains("sftp://alice@example.com"))
        .stdout(predicate::str::contains("pw-from-stdin").not());
    kget()
        .env("KGET_KEYCHAIN", "mock")
        .args(["--credentials", "delete", "sftp://alice@example.com"])
        .assert()
        .success()
        .stdout(predicate::str::contains("No saved password"));
    kget()
        .args(["--credentials", "status"])
        .assert()
        .success()
        .stdout(predicate::str::contains("disabled by KGET_KEYCHAIN"));
    kget()
        .args(["--credentials", "list"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("unavailable"));
    kget()
        .env("KGET_KEYCHAIN", "mock")
        .args(["--credentials", "delete", "not-a-target"])
        .assert()
        .failure();
}

#[test]
fn config_with_missing_fields_still_starts() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("config.json"),
        r#"{"proxy":{"enabled":false}}"#,
    )
    .unwrap();
    kget_in(dir.path()).arg("--doctor").assert().success();
}

#[test]
fn corrupt_config_is_backed_up_not_fatal() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("config.json"), "{not json").unwrap();
    kget_in(dir.path())
        .arg("--doctor")
        .assert()
        .success()
        .stderr(predicate::str::contains("invalid config"));
    assert!(dir.path().join("config.json.bak").exists());
}

#[test]
fn jsonl_output_is_valid_json_per_line() {
    let dir = tempfile::tempdir().unwrap();
    let out = kget_in(dir.path())
        .current_dir(dir.path())
        .args([
            "--jsonl",
            "--retries",
            "1",
            "--timeout",
            "2",
            "http://127.0.0.1:9/x.bin",
        ])
        .output()
        .unwrap();
    let stdout = String::from_utf8(out.stdout).unwrap();
    let mut events = Vec::new();
    for line in stdout.lines().filter(|l| !l.trim().is_empty()) {
        let v: serde_json::Value =
            serde_json::from_str(line).unwrap_or_else(|e| panic!("not JSON: {line:?} ({e})"));
        assert_eq!(v["v"], 1, "every event carries the protocol version");
        events.push(v["event"].as_str().unwrap().to_string());
    }
    assert_eq!(events.first().map(String::as_str), Some("started"));
    assert_eq!(events.last().map(String::as_str), Some("error"));
}

#[test]
fn doctor_reports_environment() {
    kget()
        .arg("--doctor")
        .assert()
        .success()
        .stdout(predicate::str::contains("KGet"))
        .stdout(predicate::str::contains("yt-dlp"))
        .stdout(predicate::str::contains("Features"));
}

/// `--doctor --jsonl` prints one `doctor` event and no text.
#[test]
fn doctor_jsonl_is_one_json_event() {
    let dir = tempfile::tempdir().unwrap();
    let out = kget_in(dir.path())
        .env("KGET_TEST", "1")
        .args(["--doctor", "--jsonl"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 1, "{stdout}");
    let v: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
    assert_eq!(v["v"], 1);
    assert_eq!(v["event"], "doctor");
    assert_eq!(v["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(
        v["config_dir"].as_str().map(std::path::PathBuf::from),
        Some(dir.path().to_path_buf())
    );
    assert!(v["features"]["keychain"].is_boolean());
    assert_eq!(v["rules"]["organizing"], false);
    assert!(v["tools"].as_array().is_some_and(|t| t.len() == 3));
    // Tests never reach GitHub: the check reports why it did not run.
    assert!(v["update"]["error"].is_string(), "{v}");
    assert_eq!(v["daemon"]["running"], false);
    assert!(v["proxy"].is_null());

    // A proxy shows without its user and password, in both forms.
    std::fs::write(
        dir.path().join("config.json"),
        r#"{"proxy": {"enabled": true, "url": "http://u:x@proxy.example:8080"}}"#,
    )
    .unwrap();
    for jsonl in [true, false] {
        let mut cmd = kget_in(dir.path());
        cmd.env("KGET_TEST", "1").arg("--doctor");
        if jsonl {
            cmd.arg("--jsonl");
        }
        let out = String::from_utf8(cmd.output().unwrap().stdout).unwrap();
        assert!(out.contains("proxy.example:8080"), "{out}");
        assert!(!out.contains("u:x@"), "{out}");
    }
}

/// `kget --doctor | head` once panicked on the closed pipe ("failed
/// printing to stdout"); now it ends quietly, and so do the listings.
#[cfg(unix)]
#[test]
fn a_closed_stdout_ends_doctor_and_listings_quietly() {
    use std::process::Stdio;
    let dir = tempfile::tempdir().unwrap();
    // --history and --rules list had the same panic.
    let runs: [&[&str]; 4] = [
        &["--doctor"],
        &["--doctor", "--jsonl"],
        &["--history"],
        &["--rules", "list"],
    ];
    for args in runs {
        let mut cmd = common::command();
        cmd.env("KGET_CONFIG_DIR", dir.path())
            .env("KGET_KEYCHAIN", "off")
            .env("KGET_TEST", "1")
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd.spawn().unwrap();
        // Close the reading end before kget writes anything.
        drop(child.stdout.take());
        let out = child.wait_with_output().unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!stderr.contains("panicked"), "{args:?}: {stderr}");
        // A listing may end by SIGPIPE, as `ls | head` does; never code 101.
        assert_ne!(out.status.code(), Some(101), "{args:?}: {stderr}");
    }
}

#[test]
fn invalid_checksum_spec_is_rejected() {
    kget()
        .args(["--checksum", "crc32:zz", "http://127.0.0.1:9/x"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("checksum"));
}

#[test]
fn new_flags_are_documented() {
    kget()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("--continue"))
        .stdout(predicate::str::contains("--no-clobber"))
        .stdout(predicate::str::contains("--retries"))
        .stdout(predicate::str::contains("--timeout"))
        .stdout(predicate::str::contains("--jobs"))
        .stdout(predicate::str::contains("--save-config"))
        .stdout(predicate::str::contains("--doctor"));
}

#[test]
fn history_redacts_credentials_from_cli_downloads() {
    let dir = tempfile::tempdir().unwrap();
    kget_in(dir.path())
        .current_dir(dir.path())
        .args([
            "-q",
            "--retries",
            "1",
            "--timeout",
            "2",
            "http://user:hunter2@127.0.0.1:9/x.bin",
        ])
        .assert()
        .failure();
    let out = kget_in(dir.path())
        .args(["--history", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let history = String::from_utf8(out.stdout).unwrap();
    assert!(!history.contains("hunter2"));
    assert!(history.contains("127.0.0.1"));
    let raw = std::fs::read(dir.path().join("history.db")).unwrap();
    assert!(!raw.windows(7).any(|w| w == b"hunter2"));
}

/// Run `kget --history <args>` in `dir` and parse the JSON array.
fn history_json(dir: &std::path::Path, args: &[&str]) -> Vec<serde_json::Value> {
    let out = kget_in(dir)
        .arg("--history")
        .arg("--json")
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn names(v: &[serde_json::Value]) -> Vec<&str> {
    v.iter().map(|e| e["filename"].as_str().unwrap()).collect()
}

#[test]
fn history_filters_and_json_output() {
    let dir = tempfile::tempdir().unwrap();
    // A history.json from KGet 1.7 in KGET_CONFIG_DIR is migrated on first use
    std::fs::write(
        dir.path().join("history.json"),
        r#"[
 {"id":"1","url":"https://example.com/a.iso","filename":"a.iso","output_dir":"/d","status":"completed",
  "bytes_total":10,"sha256":null,"expected_sha256":null,"created_at":1790812800,"finished_at":null,"error":null},
 {"id":"2","url":"https://cdn.example.com/b.mp4","filename":"b.mp4","output_dir":"/d","status":"failed",
  "bytes_total":null,"sha256":null,"expected_sha256":null,"created_at":1791504000,"finished_at":null,"error":"x"},
 {"id":"3","url":"https://other.org/c.zip","filename":"c.zip","output_dir":"/d","status":"failed",
  "bytes_total":99,"sha256":null,"expected_sha256":null,"created_at":1791590400,"finished_at":null,"error":"y"}
]"#,
    )
    .unwrap();

    assert_eq!(
        names(&history_json(dir.path(), &[])),
        ["c.zip", "b.mp4", "a.iso"]
    );
    assert!(dir.path().join("history.json.bak").exists());
    assert_eq!(
        names(&history_json(dir.path(), &["--status", "failed"])),
        ["c.zip", "b.mp4"]
    );
    assert_eq!(
        names(&history_json(dir.path(), &["--domain", "example.com"])),
        ["b.mp4", "a.iso"]
    );
    assert_eq!(
        names(&history_json(
            dir.path(),
            &["--status", "failed", "--domain", "example.com"]
        )),
        ["b.mp4"]
    );
    // 2026-10-01 = 1790812800, 2026-10-09 = 1791504000, 2026-10-10 = 1791590400
    assert_eq!(
        names(&history_json(dir.path(), &["--since", "2026-10-02"])),
        ["c.zip", "b.mp4"]
    );
    assert_eq!(
        names(&history_json(dir.path(), &["--until", "2026-10-09"])),
        ["b.mp4", "a.iso"]
    );
    assert_eq!(
        names(&history_json(dir.path(), &["--search", "C.ZIP"])),
        ["c.zip"]
    );
    assert_eq!(
        names(&history_json(dir.path(), &["--type", "video"])),
        ["b.mp4"]
    );
    assert_eq!(
        names(&history_json(
            dir.path(),
            &["--sort", "largest", "--history-limit", "1"]
        )),
        ["c.zip"]
    );
    assert_eq!(
        names(&history_json(dir.path(), &["--history-offset", "2"])),
        ["a.iso"]
    );
    let entry = &history_json(dir.path(), &["--search", "a.iso"])[0];
    assert_eq!(entry["status"], "completed");
    assert_eq!(entry["output_dir"], "/d");
    assert_eq!(entry["bytes_total"], 10);

    // --jsonl: one object per line
    let out = kget_in(dir.path())
        .args(["--history", "--json", "--jsonl"])
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert_eq!(text.lines().count(), 3);
    for line in text.lines() {
        serde_json::from_str::<serde_json::Value>(line).unwrap();
    }

    // Human table
    kget_in(dir.path())
        .args(["--history", "--status", "failed"])
        .assert()
        .success()
        .stdout(predicate::str::contains("c.zip"))
        .stdout(predicate::str::contains("a.iso").not());

    // Bad values are reported
    kget_in(dir.path())
        .args(["--history", "--status", "bogus"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("unknown status"));
    kget_in(dir.path())
        .args(["--history", "--since", "someday"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("invalid date"));
    // Filters need --history
    kget_in(dir.path())
        .args(["--status", "failed"])
        .assert()
        .failure();

    // --history-clear failed removes only failures
    kget_in(dir.path())
        .args(["--history-clear", "failed"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Removed 2"));
    assert_eq!(names(&history_json(dir.path(), &[])), ["a.iso"]);
}

#[test]
fn history_survives_concurrent_processes() {
    let dir = tempfile::tempdir().unwrap();
    // Several kget processes recording at the same time (each fails fast)
    let children: Vec<_> = (0..6)
        .map(|i| {
            common::command()
                .env("KGET_CONFIG_DIR", dir.path())
                .current_dir(dir.path())
                .args([
                    "-q",
                    "--retries",
                    "1",
                    "--timeout",
                    "2",
                    &format!("http://127.0.0.1:9/file{i}.bin"),
                ])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .unwrap()
        })
        .collect();
    for mut c in children {
        c.wait().unwrap();
    }
    let all = history_json(dir.path(), &["--status", "failed"]);
    assert_eq!(all.len(), 6);
    let mut files = names(&all);
    files.sort();
    assert_eq!(
        files,
        [
            "file0.bin",
            "file1.bin",
            "file2.bin",
            "file3.bin",
            "file4.bin",
            "file5.bin"
        ]
    );
    assert!(all.iter().all(|e| e["protocol"] == "http"));
}

// ============================================================================
// JSONL `phase` events (verification / extraction)
// ============================================================================

/// Tiny blocking HTTP server that answers every request with `body`
/// (honouring `Range` requests, so turbo mode uses parallel chunks).
fn serve_body(body: Vec<u8>) -> String {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let body = std::sync::Arc::new(body);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let body = body.clone();
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request_line = String::new();
                if reader.read_line(&mut request_line).is_err() {
                    return;
                }
                let mut range: Option<(usize, usize)> = None;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("range:")
                        && let Some((a, b)) = v.trim().trim_start_matches("bytes=").split_once('-')
                    {
                        let last = body.len() - 1;
                        let start = a.parse().unwrap_or(0);
                        let end = b.parse().unwrap_or(last).min(last);
                        range = Some((start, end));
                    }
                }
                let (status, slice, extra) = match range {
                    Some((s, e)) => (
                        "206 Partial Content",
                        &body[s..=e],
                        format!("Content-Range: bytes {s}-{e}/{}\r\n", body.len()),
                    ),
                    None => ("200 OK", &body[..], String::new()),
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\n{extra}Connection: close\r\n\r\n",
                    slice.len()
                );
                let _ = stream.write_all(head.as_bytes());
                if !request_line.starts_with("HEAD") {
                    let _ = stream.write_all(slice);
                }
            });
        }
    });
    base
}

fn sha256_hex(data: &[u8]) -> String {
    use sha2::Digest;
    hex::encode(sha2::Sha256::digest(data))
}

/// Run kget with `args` in `dir`; return the parsed JSONL events.
fn jsonl_events(dir: &std::path::Path, args: &[&str]) -> Vec<serde_json::Value> {
    let out = kget_in(dir).current_dir(dir).args(args).output().unwrap();
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(
        out.status.success(),
        "kget failed: {stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    stdout
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("not JSON: {l:?} ({e})")))
        .collect()
}

fn event_index(events: &[serde_json::Value], pred: impl Fn(&serde_json::Value) -> bool) -> usize {
    events
        .iter()
        .position(pred)
        .unwrap_or_else(|| panic!("event not found in {events:#?}"))
}

/// A verifying `phase` event for `algorithm` arrives before `completed`.
fn assert_verifying_phase(events: &[serde_json::Value], algorithm: &str) -> usize {
    let phase = event_index(events, |e| {
        e["event"] == "phase" && e["phase"] == "verifying" && e["algorithm"] == algorithm
    });
    assert_eq!(events[phase]["v"], 1);
    let completed = event_index(events, |e| e["event"] == "completed");
    assert!(phase < completed);
    phase
}

#[test]
fn jsonl_checksum_emits_verifying_phase() {
    let body = b"kget phase event test body".repeat(1000);
    let base = serve_body(body.clone());
    let dir = tempfile::tempdir().unwrap();
    let checksum = format!("sha512:{}", {
        use sha2::Digest;
        hex::encode(sha2::Sha512::digest(&body))
    });
    let url = format!("{base}/file.bin");
    let events = jsonl_events(dir.path(), &["--jsonl", "--checksum", &checksum, &url]);
    let phase = assert_verifying_phase(&events, "sha512");
    let verified = event_index(&events, |e| e["event"] == "verified" && e["ok"] == true);
    assert!(phase < verified);
}

/// KGE-178: what comes after the final name (extraction, the command of a
/// rule) only runs on a file whose checksum is right.
#[test]
fn nothing_runs_on_a_file_before_its_checksum_is_right() {
    // A zip with one empty file, `a.txt`.
    let mut zip = b"PK\x03\x04\x0a\0\0\0\0\0\0\0\x21\0".to_vec();
    zip.extend([0; 12]);
    zip.extend(b"\x05\0\0\0a.txt");
    let start = zip.len() as u32;
    zip.extend(b"PK\x01\x02\x0a\0\x0a\0\0\0\0\0\0\0\x21\0");
    zip.extend([0; 12]);
    zip.extend(b"\x05\0");
    zip.extend([0; 16]);
    zip.extend(b"a.txt");
    let size = zip.len() as u32 - start;
    zip.extend(b"PK\x05\x06\0\0\0\0\x01\0\x01\0");
    zip.extend(size.to_le_bytes());
    zip.extend(start.to_le_bytes());
    zip.extend([0; 2]);
    let good = sha256_hex(&zip);
    let base = serve_body(zip);
    let url = format!("{base}/f.zip");
    let config = tempfile::tempdir().unwrap();
    let rules = serde_json::json!({
        "rules_enabled": true,
        "rules": [{
            "name": "run",
            "match": { "extensions": ["zip"] },
            "action": { "run": [common::kget().path(), "--version"] }
        }]
    });
    std::fs::write(config.path().join("config.json"), rules.to_string()).unwrap();
    for turbo in [false, true] {
        for right in [true, false] {
            let case = format!("turbo: {turbo}, right: {right}");
            let dir = tempfile::tempdir().unwrap();
            let sum = match right {
                true => format!("sha256:{good}"),
                false => format!("sha256:{}", "0".repeat(64)),
            };
            let mut cmd = kget_in(config.path());
            cmd.current_dir(dir.path());
            cmd.args(["--jsonl", "--extract", "--checksum", &sum, &url]);
            if turbo {
                cmd.arg("-a");
            }
            let out = cmd.output().unwrap();
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            let events: Vec<serde_json::Value> = text
                .lines()
                .map(|l| serde_json::from_str(l).unwrap())
                .collect();
            let steps: Vec<String> = events
                .iter()
                .filter_map(|e| match e["event"].as_str().unwrap() {
                    "phase" => Some(e["phase"].as_str().unwrap().to_string()),
                    "verified" => Some(format!("verified {}", e["ok"])),
                    s @ ("saved" | "rule_command" | "completed" | "error") => Some(s.into()),
                    _ => None,
                })
                .collect();
            let want: &[&str] = match right {
                true => &[
                    "verifying",
                    "verified true",
                    "extracting",
                    "saved",
                    "rule_command",
                    "completed",
                ],
                false => &["verifying", "verified false", "error"],
            };
            assert_eq!(steps, want, "{case}: {text}");
            assert_eq!(dir.path().join("f.zip").exists(), right, "{case}");
            if !right {
                let left = std::fs::read_dir(dir.path()).unwrap().count();
                assert_eq!(left, 0, "{case}: nothing is left");
            }
        }
    }
}

#[test]
fn jsonl_sha256_emits_verifying_phase_simple_and_turbo() {
    let body = b"0123456789abcdef".repeat(64 * 1024);
    let base = serve_body(body.clone());
    let hash = sha256_hex(&body);
    for advanced in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let url = format!("{base}/image.bin");
        let mut args = vec!["--jsonl", "--sha256", &hash, &url];
        if advanced {
            args.push("-a");
        }
        let events = jsonl_events(dir.path(), &args);
        assert_verifying_phase(&events, "sha256");
        // The engine's status message is kept for older consumers.
        assert!(
            events.iter().any(|e| e["event"] == "status"
                && e["message"].as_str().unwrap_or("").contains("SHA256")),
            "advanced={advanced}: {events:#?}"
        );
        if advanced {
            // Parallel ranges were used, not the single-stream fallback.
            assert!(
                events.iter().any(|e| e["message"]
                    .as_str()
                    .is_some_and(|m| m.starts_with("File size verified"))),
                "{events:#?}"
            );
        }
    }
}

#[test]
fn jsonl_metalink_emits_verifying_phase() {
    let body = b"metalink body".repeat(500);
    let base = serve_body(body.clone());
    let dir = tempfile::tempdir().unwrap();
    let manifest = dir.path().join("files.meta4");
    std::fs::write(
        &manifest,
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<metalink xmlns="urn:ietf:params:xml:ns:metalink">
  <file name="data.bin">
    <size>{}</size>
    <hash type="sha-256">{}</hash>
    <url priority="1">{base}/data.bin</url>
  </file>
</metalink>"#,
            body.len(),
            sha256_hex(&body)
        ),
    )
    .unwrap();
    let out_dir = dir.path().join("out");
    let events = jsonl_events(
        dir.path(),
        &[
            "--jsonl",
            "-O",
            out_dir.to_str().unwrap(),
            manifest.to_str().unwrap(),
        ],
    );
    assert_verifying_phase(&events, "sha256");
    assert_eq!(std::fs::read(out_dir.join("data.bin")).unwrap(), body);
}

#[test]
fn jsonl_batch_phase_events_carry_url() {
    let body = b"batch body".repeat(100);
    let base = serve_body(body.clone());
    let dir = tempfile::tempdir().unwrap();
    let url = format!("{base}/one.bin");
    let list = dir.path().join("urls.txt");
    std::fs::write(&list, format!("{url}\n")).unwrap();
    let checksum = format!("sha256:{}", sha256_hex(&body));
    let out_dir = dir.path().join("out");
    let events = jsonl_events(
        dir.path(),
        &[
            "--jsonl",
            "--checksum",
            &checksum,
            "--batch",
            list.to_str().unwrap(),
            "-O",
            out_dir.to_str().unwrap(),
        ],
    );
    let phase = assert_verifying_phase(&events, "sha256");
    assert_eq!(events[phase]["url"], url.as_str());
}

#[test]
fn jsonl_extract_emits_extracting_phase() {
    // Not a real archive: the phase is announced before the tool runs, and a
    // failed extraction is only a warning.
    let base = serve_body(b"not really a tarball".to_vec());
    let dir = tempfile::tempdir().unwrap();
    let url = format!("{base}/archive.tar.gz");
    let events = jsonl_events(dir.path(), &["--jsonl", "--extract", &url]);
    let phase = event_index(&events, |e| e["event"] == "phase");
    assert_eq!(events[phase]["phase"], "extracting");
    assert!(events[phase].get("algorithm").is_none());
    let saved = event_index(&events, |e| e["event"] == "saved");
    assert!(phase < saved);
}

/// yt-dlp never replaces a video that is already there and reports the old
/// file as saved: a wrong `--sha256` must not remove it, with or without
/// `--no-clobber`. A video it does write is still checked (KGE-105).
#[cfg(unix)]
#[test]
fn a_video_ytdlp_kept_is_never_removed_by_the_checksum() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::TempDir::new().unwrap();
    let fake = dir.path().join("yt-dlp");
    std::fs::write(
        &fake,
        "#!/bin/sh\n\
         if [ -n \"$KGET_FAKE_WRITE\" ]; then printf 'fresh' > \"$KGET_FAKE_VIDEO\"; fi\n\
         echo \"KGETSAVED $KGET_FAKE_VIDEO\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let videos = dir.path().join("videos");
    std::fs::create_dir_all(&videos).unwrap();
    let video = videos.join("clip.mp4");
    let wrong = "0".repeat(64);
    let run = |extra: &[&str], write: bool| {
        let mut cmd = kget_in(&dir.path().join("config"));
        cmd.env("KGET_YTDLP_PATH", &fake)
            .env("KGET_FAKE_VIDEO", &video)
            .args(["--ytdlp", "https://video.invalid/watch?v=1", "-O"])
            .arg(&videos)
            .args(["--sha256", &wrong, "--jsonl"])
            .args(extra);
        if write {
            cmd.env("KGET_FAKE_WRITE", "1");
        }
        let out = cmd.output().unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
        )
    };

    for extra in [&[][..], &["--no-clobber"][..]] {
        std::fs::write(&video, b"the user's video").unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        std::fs::File::options()
            .write(true)
            .open(&video)
            .unwrap()
            .set_modified(old)
            .unwrap();
        let (ok, stdout) = run(extra, false);
        assert!(ok, "{extra:?}: {stdout}");
        assert_eq!(
            std::fs::read(&video).unwrap(),
            b"the user's video",
            "{extra:?}"
        );
        assert!(!stdout.contains("\"verified\""), "{extra:?}: {stdout}");
    }

    // A video yt-dlp wrote now is checked: the wrong hash fails and removes it.
    std::fs::remove_file(&video).unwrap();
    let (ok, stdout) = run(&[], true);
    assert!(!ok, "{stdout}");
    assert!(stdout.contains("checksum_mismatch"), "{stdout}");
    assert!(!video.exists());
}

/// yt-dlp gets the ffmpeg from `KGET_FFMPEG_PATH`, or else the one next to
/// it; and a file it reports but never wrote is an error (KGE-45).
#[cfg(unix)]
#[test]
fn a_video_uses_the_right_ffmpeg_and_fails_when_the_file_is_missing() {
    use std::os::unix::fs::PermissionsExt;
    let exe = |p: &std::path::Path, body: &str| {
        std::fs::write(p, body).unwrap();
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    let dir = tempfile::TempDir::new().unwrap();
    let tools = dir.path().join("tools");
    std::fs::create_dir_all(&tools).unwrap();
    let fake = tools.join("yt-dlp");
    let args = dir.path().join("args.txt");
    exe(
        &fake,
        "#!/bin/sh\n\
         for a in \"$@\"; do echo \"$a\"; done > \"$KGET_FAKE_ARGS\"\n\
         echo 'KGETSAVED /nonexistent/kge-45/clip.mp4'\n",
    );
    let next_to_ytdlp = tools.join("ffmpeg");
    exe(&next_to_ytdlp, "#!/bin/sh\n");
    let explicit = dir.path().join("my-ffmpeg");
    exe(&explicit, "#!/bin/sh\n");

    let run = |ffmpeg_env: Option<&std::path::Path>| {
        let mut cmd = kget_in(&dir.path().join("config"));
        cmd.env("KGET_YTDLP_PATH", &fake)
            .env("KGET_FAKE_ARGS", &args)
            .env_remove("KGET_FFMPEG_PATH")
            .args(["--ytdlp", "https://video.invalid/watch?v=1", "-O"])
            .arg(dir.path().join("videos"))
            .arg("--jsonl");
        if let Some(p) = ffmpeg_env {
            cmd.env("KGET_FFMPEG_PATH", p);
        }
        let out = cmd.output().unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let args = std::fs::read_to_string(&args).unwrap();
        (out.status.success(), text, args)
    };
    let location = |args: &str| {
        let lines: Vec<&str> = args.lines().collect();
        let i = lines
            .iter()
            .position(|l| *l == "--ffmpeg-location")
            .expect(args);
        lines[i + 1].to_string()
    };

    let (ok, text, got) = run(Some(&explicit));
    assert!(!ok, "{text}");
    assert!(
        text.contains("/nonexistent/kge-45/clip.mp4") && text.contains("does not exist"),
        "{text}"
    );
    assert_eq!(location(&got), explicit.to_str().unwrap(), "{got}");
    assert!(got.contains("--merge-output-format"), "{got}");

    let (ok, text, got) = run(None);
    assert!(!ok, "{text}");
    assert_eq!(location(&got), next_to_ytdlp.to_str().unwrap(), "{got}");
}

/// Text a turbo download used to write in text mode that reads like debug
/// output. A terminal can put it right after the progress bar, on the same
/// line, so the check looks anywhere in the output.
const TURBO_DEBUG_TEXT: [&str; 7] = [
    "PROGRESS:",
    "Starting advanced download",
    "Querying server",
    "Total file size",
    "Server supports range requests",
    " chunks with ",
    "File size verified",
];

fn assert_no_turbo_debug_lines(output: &str) {
    for text in TURBO_DEBUG_TEXT {
        assert!(!output.contains(text), "{text:?} in:\n{output}");
    }
}

/// About 1.5 MB at 512 KiB/s (`TURBO_LIMIT`). The limiter lets the first
/// second's worth through at once, so the rest takes about two seconds: long
/// enough for the ticker that wrote the old `PROGRESS:` lines every 0.5 s.
fn turbo_body() -> Vec<u8> {
    b"kget turbo text output ".repeat(64 * 1024)
}

const TURBO_LIMIT: &str = "524288";

#[test]
fn turbo_text_output_has_no_debug_lines_in_a_pipe() {
    let body = turbo_body();
    let base = serve_body(body.clone());
    let dir = tempfile::tempdir().unwrap();
    let url = format!("{base}/turbo.bin");
    let out = kget_in(dir.path())
        .current_dir(dir.path())
        .args(["-a", "-l", TURBO_LIMIT, &url])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stdout}\n{stderr}");
    assert_eq!(std::fs::read(dir.path().join("turbo.bin")).unwrap(), body);
    assert_no_turbo_debug_lines(&stdout);
    assert_no_turbo_debug_lines(&stderr);
    assert!(
        stdout.contains("Advanced download completed successfully!"),
        "{stdout}"
    );

    // --jsonl keeps its status events.
    let dir = tempfile::tempdir().unwrap();
    let events = jsonl_events(dir.path(), &["--jsonl", "-a", &url]);
    assert!(
        events.iter().any(|e| e["event"] == "status"
            && e["message"]
                .as_str()
                .is_some_and(|m| m.starts_with("File size verified"))),
        "{events:#?}"
    );
}

/// Runs kget with a pseudo-terminal as stdin, stdout and stderr, so the
/// progress bar draws, and returns everything it wrote.
#[cfg(unix)]
fn kget_in_a_terminal(dir: &std::path::Path, args: &[&str]) -> (bool, String) {
    use std::io::Read;
    use std::os::fd::FromRawFd;
    let (mut master, mut slave) = (0, 0);
    // SAFETY: openpty writes two new descriptors; the null pointers ask for
    // no name, default termios and default window size.
    let rc = unsafe {
        libc::openpty(
            &mut master,
            &mut slave,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    assert_eq!(rc, 0, "openpty failed");
    // SAFETY: both descriptors were just opened and are owned here.
    let (master, slave) = unsafe {
        (
            std::fs::File::from_raw_fd(master),
            std::fs::File::from_raw_fd(slave),
        )
    };
    let mut child = common::command()
        .env("KGET_CONFIG_DIR", dir)
        .env("KGET_KEYCHAIN", "off")
        .current_dir(dir)
        .args(args)
        .stdin(slave.try_clone().unwrap())
        .stdout(slave.try_clone().unwrap())
        .stderr(slave)
        .spawn()
        .unwrap();
    let reader = std::thread::spawn(move || {
        let mut master = master;
        let mut all = Vec::new();
        let mut buf = [0u8; 4096];
        // The read fails with EIO once the child closes the terminal.
        while let Ok(n) = master.read(&mut buf) {
            if n == 0 {
                break;
            }
            all.extend_from_slice(&buf[..n]);
        }
        all
    });
    let ok = child.wait().unwrap().success();
    let all = reader.join().unwrap();
    (ok, String::from_utf8_lossy(&all).into_owned())
}

#[cfg(unix)]
#[test]
fn turbo_text_output_has_no_debug_lines_in_a_terminal() {
    let body = turbo_body();
    let base = serve_body(body.clone());
    let dir = tempfile::tempdir().unwrap();
    let url = format!("{base}/turbo.bin");
    let (ok, output) = kget_in_a_terminal(dir.path(), &["-a", "-l", TURBO_LIMIT, &url]);
    assert!(ok, "{output}");
    assert_eq!(std::fs::read(dir.path().join("turbo.bin")).unwrap(), body);
    assert_no_turbo_debug_lines(&output);
    assert!(
        output.contains("Advanced download completed successfully!"),
        "{output}"
    );
}

/// KGE-166: the name comes in the answer, after the job chose what to protect.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_checksum_brings_back_the_file_the_server_named() {
    use sha2::{Digest, Sha256};
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};
    let server = MockServer::start().await;
    let answer = ResponseTemplate::new(200)
        .insert_header("Content-Disposition", "attachment; filename=\"f.bin\"")
        .set_body_string("new");
    Mock::given(path("/get"))
        .respond_with(answer)
        .mount(&server)
        .await;

    let config = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    // `get` is the name in the URL.
    std::fs::write(dir.path().join("f.bin"), "first").unwrap();
    std::fs::write(dir.path().join("get"), "another").unwrap();
    let files = || {
        let mut all: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|f| f.unwrap().path())
            .map(|p| {
                let name = p.file_name().unwrap().to_string_lossy().into_owned();
                (name, std::fs::read_to_string(p).unwrap())
            })
            .collect();
        all.sort();
        all
    };
    let with = |f: &str| {
        vec![
            ("f.bin".to_string(), f.to_string()),
            ("get".to_string(), "another".to_string()),
        ]
    };
    let run = |args: &[&str]| {
        kget_in(config.path())
            .current_dir(dir.path())
            .arg(format!("{}/get", server.uri()))
            .args(args)
            .assert()
    };
    let wrong = format!("sha256:{}", "0".repeat(64));
    let missing = format!("{}/none.sha256", server.uri());
    let folder = format!("{}/", dir.path().display());
    for args in [
        &["--checksum", wrong.as_str()][..],
        &["--checksum", &wrong, "-O", &folder],
        &["--checksum-url", &missing],
    ] {
        run(args).failure();
        assert_eq!(files(), with("first"), "{args:?}");
    }
    let good = format!("sha256:{}", hex::encode(Sha256::digest(b"new")));
    run(&["--checksum", &good]).success();
    assert_eq!(files(), with("new"));
}

/// KGE-168: the file looks good in its folder, so the error must say more.
#[test]
fn an_unreadable_checksum_file_says_what_became_of_the_download() {
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};
    let rt = tokio::runtime::Runtime::new().unwrap();
    let server = rt.block_on(async {
        let server = MockServer::start().await;
        for (at, body) in [("/f.bin", "new"), ("/other.sha256", "no checksums here")] {
            Mock::given(path(at))
                .respond_with(ResponseTemplate::new(200).set_body_string(body))
                .mount(&server)
                .await;
        }
        server
    });
    let config = tempfile::tempdir().unwrap();
    for (sums, code) in [
        (format!("{}/none", server.uri()), "sidecar"),
        (format!("{}/other.sha256", server.uri()), "sidecar"),
        ("http://127.0.0.1:9/none".to_string(), "network"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("f.bin");
        let run = || {
            let result = kget_in(config.path())
                .arg(format!("{}/f.bin", server.uri()))
                .args(["--jsonl", "--checksum-url", &sums, "-O"])
                .arg(&out)
                .assert()
                .failure();
            let text = String::from_utf8_lossy(&result.get_output().stdout).into_owned();
            text.lines()
                .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
                .find(|e| e["event"] == "error" || e["type"] == "error")
                .unwrap_or_else(|| panic!("no error event: {text}"))
        };
        let error = run();
        let message = error["message"].as_str().unwrap();
        assert!(message.contains("kept, but NOT checked"), "{message}");
        assert!(message.contains("f.bin"), "{message}");
        assert_eq!(error["code"], code, "{message}");
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "new");

        std::fs::write(&out, "first").unwrap();
        let error = run();
        let message = error["message"].as_str().unwrap();
        assert!(
            message.contains("was there before was not touched"),
            "{message}"
        );
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "first");
    }
}

/// `--torrent-stall-timeout` has no parameter in the daemon yet: with
/// `--via-daemon` it is refused, not dropped, and a bad time is an error.
#[test]
fn the_torrent_stall_timeout_is_checked_before_anything_starts() {
    let dir = tempfile::TempDir::new().unwrap();
    let magnet = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567";
    kget_in(dir.path())
        .args(["--via-daemon", "--torrent-stall-timeout", "0", magnet])
        .assert()
        .failure()
        .stderr(predicate::str::contains("KGET_TORRENT_STALL_TIMEOUT"));
    assert!(
        !dir.path().join("daemon.pid").exists(),
        "no daemon was started"
    );
    kget_in(dir.path())
        .args(["--torrent-stall-timeout", "soon", magnet])
        .assert()
        .failure()
        .stderr(predicate::str::contains("--torrent-stall-timeout"));
}
