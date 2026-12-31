//! `kget config set`: save one setting in `config.json` and tell the running
//! daemon, with an answer an app can read (see [`ConfigEvent`]).

use crate::config::Config;
use crate::daemon::DaemonPaths;
use crate::daemon::client::DaemonClient;
use crate::daemon::protocol::{RpcError, codes};
use crate::daemon::transport::Endpoint;
use crate::events::{ConfigEvent, DaemonApply};
use serde_json::Value;
use std::io::ErrorKind;
use std::path::Path;

/// The settings `kget config set` can save.
pub const KEYS: &[&str] = &[
    "daemon.download_dir",
    "ytdlp_path",
    "bandwidth.limit",
    "optimization.auto_referer",
    "privacy.hide_link_secrets",
];

/// Why [`set`] saved nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigSetError {
    /// `config_unreadable`, `config_unknown_key`, `config_invalid_value` or
    /// `config_write_failed`
    pub code: &'static str,
    /// Text for people
    pub message: String,
}

impl std::fmt::Display for ConfigSetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ConfigSetError {}

fn error(code: &'static str, message: impl Into<String>) -> ConfigSetError {
    let message = message.into();
    ConfigSetError { code, message }
}

/// Save `value` as the setting `key` (one of [`KEYS`]) and make a running
/// daemon reread the file. An empty `value` goes back to the default. The
/// rest of `config.json` stays as it is, and the write is atomic.
///
/// # Errors
///
/// Nothing was saved: see [`ConfigSetError::code`]. A daemon that did not
/// follow is not an error; the event says so.
pub fn set(key: &str, value: &str) -> Result<ConfigEvent, ConfigSetError> {
    let parsed = parse(key, value)?;
    // Strict: an empty or half-edited file is refused, not replaced.
    Config::load_strict()
        .map_err(|e| error("config_unreadable", format!("{e}; nothing was changed")))?;
    let path: Vec<&str> = key.split('.').collect();
    Config::set_value(&path, parsed.clone())
        .map_err(|e| error("config_write_failed", format!("cannot save {key}: {e}")))?;
    let (daemon, daemon_message) = apply_to_daemon(key, &parsed);
    Ok(ConfigEvent::Config {
        key: key.to_string(),
        value: parsed,
        daemon,
        daemon_message,
    })
}

/// `value` as it is stored; `null` is the default, except for on/off settings.
fn parse(key: &str, value: &str) -> Result<Value, ConfigSetError> {
    if !KEYS.contains(&key) {
        return Err(error(
            "config_unknown_key",
            format!("unknown setting '{key}' (settings: {})", KEYS.join(", ")),
        ));
    }
    let value = value.trim();
    // On by default, both.
    if matches!(
        key,
        "optimization.auto_referer" | "privacy.hide_link_secrets"
    ) {
        // Never `null`: `config.json` would not load with it.
        return match value {
            "true" | "" => Ok(true.into()),
            "false" => Ok(false.into()),
            _ => Err(error(
                "config_invalid_value",
                format!("{key}: '{value}' is neither true nor false"),
            )),
        };
    }
    if value.is_empty() {
        return Ok(Value::Null);
    }
    if key == "bandwidth.limit" {
        let rate = value.strip_suffix("/s").unwrap_or(value);
        let limit = crate::rules::parse_size(rate)
            .map_err(|e| error("config_invalid_value", format!("{key}: {e}")))?;
        return Ok(if limit == 0 {
            Value::Null
        } else {
            limit.into()
        });
    }
    // The daemon runs in another folder: a relative path would mean another
    // place there.
    let full = crate::utils::expand_tilde(value);
    if !Path::new(&full).is_absolute() {
        return Err(error(
            "config_invalid_value",
            format!("{key}: '{value}' is not an absolute path"),
        ));
    }
    Ok(full.into())
}

/// Make a running daemon reread `config.json`, and say whether it now uses
/// `value`.
fn apply_to_daemon(key: &str, value: &Value) -> (DaemonApply, Option<String>) {
    let failed = |message: String| (DaemonApply::Failed, Some(message));
    let paths = match DaemonPaths::resolve() {
        Ok(paths) => paths,
        Err(e) => return failed(e.to_string()),
    };
    // Only "nobody listens" means that no daemon runs. One that is frozen or
    // answers something else is there, and still has the old setting.
    let Some(endpoint) = Endpoint::discover(&paths) else {
        return (DaemonApply::NotRunning, None);
    };
    match endpoint.connect() {
        Ok(_) => {}
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused) => {
            return (DaemonApply::NotRunning, None);
        }
        Err(e) => return failed(format!("cannot reach the KGet daemon: {e}")),
    }
    match DaemonClient::connect(&paths) {
        Ok(client) => outcome(key, value, client.call("config.reload", Value::Null)),
        Err(e) => outcome(key, value, Err(e)),
    }
}

/// What the answer to `config.reload` means for the setting `key`.
fn outcome(
    key: &str,
    value: &Value,
    reply: Result<Value, RpcError>,
) -> (DaemonApply, Option<String>) {
    let reply = match reply {
        Ok(reply) => reply,
        // Another version (`config.reload` is new in KGet 1.9): it reads the
        // file only when it starts.
        Err(e) if matches!(e.code, codes::METHOD_NOT_FOUND | codes::VERSION_MISMATCH) => {
            return (DaemonApply::RestartRequired, None);
        }
        Err(e) => return (DaemonApply::Failed, Some(e.message)),
    };
    if key == "ytdlp_path"
        && let Some(path) = reply["ytdlp_path_env"].as_str()
        && value.as_str() != Some(path)
    {
        // A restart with the same environment would not help.
        let message = format!(
            "the daemon was started with {}={path}, which wins over config.json",
            crate::ytdlp::YTDLP_PATH_ENV
        );
        return (DaemonApply::Failed, Some(message));
    }
    let in_use = if key == "daemon.download_dir" {
        // `config.reload` keeps the `daemon` section: the folder is fixed
        // when the daemon starts.
        let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let wanted = crate::config::DaemonConfig {
            download_dir: value.as_str().map(str::to_string),
            ..Default::default()
        };
        let used = reply["download_dir"].as_str().map(Path::new);
        used.is_some_and(|used| real(used) == real(&wanted.resolved_download_dir()))
    } else {
        // A daemon that does not know the setting (an older KGet) leaves it
        // out of the configuration it returns.
        let pointer = format!("/config/{}", key.replace('.', "/"));
        reply.pointer(&pointer).unwrap_or(&Value::Null) == value
    };
    if in_use {
        (DaemonApply::Reloaded, None)
    } else {
        (DaemonApply::RestartRequired, None)
    }
}

/// `kget config set`; returns the exit code (0 when the setting was saved).
pub fn command(key: &str, value: &str, json: bool) -> i32 {
    match set(key, value) {
        Ok(event) if json => {
            event.emit();
            0
        }
        Ok(ConfigEvent::Config {
            key,
            value,
            daemon,
            daemon_message,
        }) => {
            match value {
                Value::Null => println!("{key} is back to its default."),
                Value::String(s) => println!("{key} = {s}"),
                other => println!("{key} = {other}"),
            }
            match daemon {
                DaemonApply::NotRunning => {}
                DaemonApply::Reloaded => println!("The running KGet daemon now uses it."),
                DaemonApply::RestartRequired => println!(
                    "The running KGet daemon uses it after a restart (`kget daemon stop`, then `kget daemon`)."
                ),
                DaemonApply::Failed => eprintln!(
                    "Warning: the running KGet daemon does not use it: {}",
                    daemon_message.unwrap_or_default()
                ),
            }
            0
        }
        Err(e) => {
            if json {
                crate::events::JsonEvent::Error {
                    code: e.code.into(),
                    message: e.message,
                    retryable: false,
                }
                .emit();
            } else {
                eprintln!("Error: {e}");
            }
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn values_are_checked_and_normalised() {
        let limit = |v| parse("bandwidth.limit", v);
        assert_eq!(limit("2097152").unwrap(), json!(2097152));
        assert_eq!(limit("500K/s").unwrap(), json!(512000));
        for unlimited in ["0", "", "  "] {
            assert_eq!(limit(unlimited).unwrap(), Value::Null, "{unlimited:?}");
        }
        for bad in ["fast", "-5", "1.2.3", "10 apples"] {
            assert_eq!(
                limit(bad).unwrap_err().code,
                "config_invalid_value",
                "{bad}"
            );
        }
        let home = dirs::home_dir().unwrap().join("Files");
        for key in ["daemon.download_dir", "ytdlp_path"] {
            assert_eq!(parse(key, "~/Files").unwrap(), json!(home));
            assert_eq!(parse(key, "").unwrap(), Value::Null);
            assert_eq!(parse(key, "a/b").unwrap_err().code, "config_invalid_value");
        }
        for key in ["optimization.auto_referer", "privacy.hide_link_secrets"] {
            assert_eq!(parse(key, "false").unwrap(), json!(false));
            for on in ["true", "", " "] {
                assert_eq!(parse(key, on).unwrap(), json!(true), "{on:?}");
            }
            for bad in ["yes", "1", "null"] {
                let error = parse(key, bad).unwrap_err();
                assert_eq!(error.code, "config_invalid_value", "{bad}");
            }
        }
        assert_eq!(
            parse("proxy.password", "x").unwrap_err().code,
            "config_unknown_key"
        );
    }

    #[test]
    fn the_reply_of_the_daemon_says_whether_it_follows() {
        let status = |key: &str, value: Value, reply| outcome(key, &value, reply).0;
        let reply = |v: Value| Ok::<_, RpcError>(v);
        let limited = json!({"config": {"bandwidth": {"limit": 1000}}});
        // KGet 1.9 reloads the file but does not know `bandwidth.limit`.
        let old = json!({"config": {"bandwidth": {"profiles": []}}});
        let key = "bandwidth.limit";
        use DaemonApply::*;
        assert_eq!(status(key, json!(1000), reply(limited)), Reloaded);
        assert_eq!(
            status(key, json!(1000), reply(old.clone())),
            RestartRequired
        );
        assert_eq!(status(key, Value::Null, reply(old)), Reloaded);

        // Before 1.9.2 there was no automatic `Referer`.
        let key = "optimization.auto_referer";
        let old = json!({"config": {"optimization": {"max_connections": 4}}});
        let off = json!({"config": {"optimization": {"auto_referer": false}}});
        assert_eq!(status(key, json!(false), reply(old)), RestartRequired);
        assert_eq!(status(key, json!(false), reply(off)), Reloaded);

        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let uses = json!({"download_dir": a.path().canonicalize().unwrap()});
        let key = "daemon.download_dir";
        assert_eq!(status(key, json!(a.path()), reply(uses.clone())), Reloaded);
        assert_eq!(status(key, json!(b.path()), reply(uses)), RestartRequired);

        let unknown = RpcError::method_not_found("config.reload");
        assert_eq!(status(key, Value::Null, Err(unknown)), RestartRequired);
        let other_version = RpcError::new(codes::VERSION_MISMATCH, "protocol 2");
        assert_eq!(
            status(key, Value::Null, Err(other_version)),
            RestartRequired
        );
        let refused = RpcError::new(codes::INVALID_STATE, "no");
        assert_eq!(
            outcome(key, &Value::Null, Err(refused)),
            (Failed, Some("no".into()))
        );
    }
}
