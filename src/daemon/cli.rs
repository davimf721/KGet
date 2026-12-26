//! Terminal side of `kget daemon …` and `kget queue …`.
//!
//! The binary only parses arguments; these functions talk to the daemon and
//! print tables, progress lines or (`--json`) machine-readable output. They
//! return the process exit code.

use super::DaemonPaths;
use super::client::DaemonClient;
use super::protocol::{RpcError, SubmitParams, SubscribeParams};
use serde_json::{Value, json};
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// Connect to the daemon, starting it when `autostart` is set.
pub fn client(autostart: bool) -> Result<DaemonClient, BoxError> {
    let result = if autostart {
        DaemonClient::ensure_running()
    } else {
        DaemonClient::connect_default()
    };
    result.map_err(|e| {
        // A frozen daemon is running: starting another would not help.
        if autostart || e.code == super::protocol::codes::TIMEOUT {
            e.message.into()
        } else {
            format!("{} (start it with `kget daemon`)", e.message).into()
        }
    })
}

/// `kget daemon` without `--foreground`: start it in the background.
pub fn start_background(extra_args: &[String]) -> Result<i32, BoxError> {
    let paths = DaemonPaths::resolve()?;
    if let Ok(c) = DaemonClient::connect(&paths) {
        let v = c.call("version", Value::Null)?;
        println!("The KGet daemon is already running (pid {}).", v["pid"]);
        return Ok(0);
    }
    let exe = std::env::current_exe()?;
    let c = DaemonClient::ensure_running_with(&paths, &exe, extra_args)?;
    let v = c.call("version", Value::Null)?;
    println!(
        "KGet daemon started (pid {}). Downloads go to {}.\nLog: {}",
        v["pid"],
        v["download_dir"].as_str().unwrap_or("?"),
        paths.log().display()
    );
    Ok(0)
}

/// `kget daemon status`.
pub fn status(json_out: bool) -> Result<i32, BoxError> {
    let paths = DaemonPaths::resolve()?;
    match DaemonClient::connect(&paths) {
        Ok(c) => {
            let v = c.call("version", Value::Null)?;
            let jobs = c.list()?;
            if json_out {
                println!(
                    "{}",
                    json!({"running": true, "daemon": v, "jobs": jobs.len()})
                );
            } else {
                println!(
                    "KGet daemon {} running (pid {}, protocol {}, {} transport)",
                    v["kget"].as_str().unwrap_or("?"),
                    v["pid"],
                    v["protocol"],
                    v["transport"].as_str().unwrap_or("?")
                );
                println!(
                    "Download dir: {}",
                    v["download_dir"].as_str().unwrap_or("?")
                );
                println!("Jobs:         {}", jobs.len());
                println!("Log:          {}", paths.log().display());
            }
            Ok(0)
        }
        Err(e) => {
            if json_out {
                println!("{}", json!({"running": false, "error": e.message}));
            } else {
                println!("The KGet daemon is not running.");
            }
            Ok(3)
        }
    }
}

/// `kget daemon reload`: the running daemon rereads `config.json`.
/// Exit code 3 if no daemon is running.
pub fn reload() -> Result<i32, BoxError> {
    let paths = DaemonPaths::resolve()?;
    let Ok(c) = DaemonClient::connect(&paths) else {
        println!("The KGet daemon is not running.");
        return Ok(3);
    };
    let v = call_reload(&c)?;
    let rules = v["config"]["rules"].as_array().map_or(0, Vec::len);
    println!("KGet daemon reloaded config.json ({rules} rule(s)); running jobs go on.");
    Ok(0)
}

/// `config.reload`; a daemon older than KGet 1.9 does not know it.
fn call_reload(c: &DaemonClient) -> Result<Value, RpcError> {
    c.call("config.reload", Value::Null).map_err(|e| {
        if e.code == super::protocol::codes::METHOD_NOT_FOUND {
            RpcError::new(
                e.code,
                "The running KGet daemon is older than this kget and cannot reload config.json. \
                 Restart it (`kget daemon stop`, then `kget daemon`).",
            )
        } else {
            e
        }
    })
}

/// After a command saved `config.json`: tell a running daemon to reload it.
/// Silent when no daemon runs; a failure is a warning, never an error (the
/// file is saved either way).
pub fn notify_config_changed() {
    let Ok(paths) = DaemonPaths::resolve() else {
        return;
    };
    let Ok(c) = DaemonClient::connect(&paths) else {
        return;
    };
    match call_reload(&c) {
        Ok(_) => println!("The running KGet daemon now uses this configuration."),
        Err(e) => eprintln!(
            "Warning: the running KGet daemon did not reload config.json ({}); run `kget daemon reload`",
            e.message
        ),
    }
}

/// `kget daemon stop`.
pub fn stop() -> Result<i32, BoxError> {
    let paths = DaemonPaths::resolve()?;
    let Ok(c) = DaemonClient::connect(&paths) else {
        println!("The KGet daemon is not running.");
        return Ok(0);
    };
    c.shutdown()?;
    // Wait for the socket to go away (jobs are paused and saved first).
    for _ in 0..100 {
        if DaemonClient::connect(&paths).is_err() && !paths.pid().exists() {
            println!("KGet daemon stopped; unfinished jobs resume on the next start.");
            return Ok(0);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("The daemon did not stop within 10 seconds".into())
}

/// `kget queue add`.
pub fn add(
    params: &SubmitParams,
    wait: bool,
    json_out: bool,
    autostart: bool,
) -> Result<i32, BoxError> {
    let c = client(autostart)?;
    // Subscribe before submitting so no event is missed.
    let events = if wait {
        Some(c.events(&SubscribeParams::default())?)
    } else {
        None
    };
    let job = c
        .submit(params)
        .map_err(super::protocol::explain_old_daemon)?;
    let id = job["id"].as_u64().unwrap_or(0);
    if json_out && !wait {
        println!("{job}");
    } else if !json_out {
        let output = job["job"]["output"].as_str().unwrap_or_default();
        match job["scheduled_at"].as_u64() {
            Some(at) => println!(
                "Scheduled job {id} for {}: {output}",
                crate::runner::format_local_time(at)
            ),
            None => println!("Queued job {id}: {output}"),
        }
    }
    match events {
        Some(rx) => follow(
            &c,
            id,
            rx,
            if json_out {
                Shown::DaemonJson
            } else {
                Shown::Text
            },
            None,
        ),
        None => Ok(0),
    }
}

/// How [`follow`] prints a job's events.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shown {
    /// A progress line, then the final job line
    Text,
    /// The daemon's own events and the final job, as JSON (`queue ... --json`)
    DaemonJson,
    /// The `--jsonl` protocol: each download event exactly as a local
    /// download prints it
    Jsonl,
}

/// Print events of job `id` until it finishes; exit code 0 when completed.
fn follow(
    c: &DaemonClient,
    id: u64,
    rx: std::sync::mpsc::Receiver<Value>,
    shown: Shown,
    detach: Option<&AtomicBool>,
) -> Result<i32, BoxError> {
    // Wake often enough to notice a detach at once; ask the daemon at most
    // once a second.
    let tick = if detach.is_some() {
        Duration::from_millis(100)
    } else {
        Duration::from_secs(1)
    };
    let mut last_get = Instant::now();
    // --jsonl: whether a `completed` or `error` line was relayed.
    let mut ended = false;
    loop {
        if detach.is_some_and(|d| d.load(Ordering::SeqCst)) {
            if shown == Shown::Text {
                eprintln!();
            }
            return Ok(DETACHED);
        }
        let ev = match rx.recv_timeout(tick) {
            Ok(ev) => ev,
            Err(RecvTimeoutError::Timeout) => {
                if last_get.elapsed() < Duration::from_secs(1) {
                    continue;
                }
                last_get = Instant::now();
                // Missed the final event (e.g. reconnect): ask directly.
                let job = c.get(id)?;
                if is_finished(&job["state"]) {
                    if shown == Shown::Jsonl && !ended {
                        jsonl_end(Some(&job));
                    }
                    return Ok(finish(&job, shown));
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return Err("Lost the daemon connection".into()),
        };
        if ev["id"].as_u64() != Some(id) {
            continue;
        }
        match shown {
            Shown::DaemonJson => println!("{ev}"),
            Shown::Jsonl if ev["type"] == "download" => {
                ended |= matches!(ev["event"]["event"].as_str(), Some("completed" | "error"));
                print_jsonl(&ev["event"])
            }
            Shown::Text if ev["type"] == "download" && ev["event"]["event"] == "progress" => {
                print_progress(&ev["event"])
            }
            _ => {}
        }
        if ev["type"] == "state" && is_finished(&ev["state"]) {
            if shown == Shown::Text {
                eprintln!();
            }
            let job = c.get(id)?;
            if shown == Shown::Jsonl && !ended {
                jsonl_end(Some(&job));
            }
            return Ok(finish(&job, shown));
        }
        if ev["type"] == "removed" {
            if shown == Shown::Jsonl && !ended {
                jsonl_end(None);
            }
            return Ok(1);
        }
    }
}

fn finish(job: &Value, shown: Shown) -> i32 {
    match shown {
        Shown::DaemonJson => println!("{job}"),
        Shown::Text => {
            print_job_line(job);
            if let Some(err) = job["error"].as_str() {
                eprintln!("Error: {err}");
            }
        }
        // The download events already ended with `completed` or `error`.
        Shown::Jsonl => {}
    }
    if job["state"] == "completed" { 0 } else { 1 }
}

/// Last `--jsonl` line for a job that ended without relaying `completed` or
/// `error` (cancelled or paused before it started, removed from the queue,
/// or its last event lost on a reconnect), so the stream always ends with a
/// terminal event. A cancel looks exactly as in a local download; `None` is
/// a job removed from the queue.
fn jsonl_end(job: Option<&Value>) {
    use crate::events::JsonEvent;
    let error = |code: &str, message: String, retryable: bool| JsonEvent::Error {
        code: code.to_string(),
        message,
        retryable,
    };
    let Some(job) = job else {
        return error(
            "removed",
            "The job was removed from the daemon queue".into(),
            false,
        )
        .emit();
    };
    let event = match job["state"].as_str().unwrap_or("unknown") {
        "completed" => JsonEvent::Completed,
        "cancelled" => {
            let e = crate::KgetError::Cancelled;
            error(&e.code(), e.to_string(), false)
        }
        "paused" => error(
            "paused",
            "The job was paused in the daemon queue".into(),
            false,
        ),
        state => {
            let message = job["error"]
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| format!("The job ended as {state}"));
            // Same code as `runner::error_code` gives an unclassified failure.
            error("error", message, true)
        }
    };
    event.emit();
}

/// Print a daemon download event as a `--jsonl` line, in the same shape as a
/// local download. A known event is rebuilt from this kget's [`JsonEvent`],
/// so a field that only a newer daemon sends is dropped; an unknown event is
/// passed on as is.
fn print_jsonl(event: &Value) {
    match serde_json::from_value::<crate::events::JsonEvent>(event.clone()) {
        Ok(ev) => ev.emit(),
        // A newer daemon's event: pass it on; consumers ignore what they
        // do not know.
        Err(_) => {
            let mut line = event.clone();
            if let Some(obj) = line.as_object_mut() {
                obj.insert("v".into(), crate::events::JSONL_VERSION.into());
                println!("{line}");
            }
        }
    }
}

fn is_finished(state: &Value) -> bool {
    matches!(
        state.as_str(),
        Some("completed" | "failed" | "cancelled" | "paused")
    )
}

fn print_progress(p: &Value) {
    let bytes = p["bytes"].as_u64().unwrap_or(0);
    let size = humansize::format_size(bytes, humansize::BINARY);
    let speed = humansize::format_size(p["speed_bps"].as_u64().unwrap_or(0), humansize::BINARY);
    let pct = p["percent"]
        .as_f64()
        .map(|x| format!("{x:5.1}%"))
        .unwrap_or_else(|| "   ? ".into());
    eprint!("\r{pct}  {size:>10}  {speed:>10}/s   ");
    let _ = std::io::stderr().flush();
}

/// `kget queue throttle [on|off] [--pause | --limit RATE]`.
pub fn throttle(
    state: Option<&str>,
    pause: bool,
    limit: Option<&str>,
    json_out: bool,
) -> Result<i32, BoxError> {
    let c = client(false)?;
    let status = match state {
        None => {
            if pause || limit.is_some() {
                return Err("--pause and --limit need `on`".into());
            }
            c.call("throttle.get", Value::Null)
        }
        Some(on_off) => {
            let on = on_off == "on";
            if !on && (pause || limit.is_some()) {
                return Err("--pause and --limit only go with `on`".into());
            }
            let mut params = json!({ "on": on });
            if pause {
                params["mode"] = json!("pause");
            }
            if let Some(rate) = limit {
                params["mode"] = json!("limit");
                params["limit"] = json!(parse_rate(rate)?);
            }
            c.call("throttle.set", params)
        }
    }
    .map_err(|e| {
        if e.code == super::protocol::codes::METHOD_NOT_FOUND {
            "The running KGet daemon is older than this kget and has no bandwidth control. Restart it (`kget daemon stop`, then `kget daemon`).".into()
        } else {
            BoxError::from(e)
        }
    })?;
    if json_out {
        println!("{status}");
    } else {
        println!("{}", bandwidth_line(&status));
    }
    Ok(0)
}

/// `kget queue when-done [shutdown|sleep|command <cmd>|off|cancel] [--always]`.
pub fn when_done(
    action: Option<&str>,
    command: &[String],
    always: bool,
    json_out: bool,
) -> Result<i32, BoxError> {
    use crate::when_done::{WhenDone, WhenDoneAction, WhenDoneStatus, parse_command};
    if action != Some("command") && !command.is_empty() {
        return Err("only `command` takes a program and arguments".into());
    }
    if always && !matches!(action, Some("shutdown" | "sleep" | "command")) {
        return Err("--always goes with shutdown, sleep or command".into());
    }
    let (method, params) = match action {
        None => ("when_done.get", Value::Null),
        Some("cancel") => ("when_done.cancel", Value::Null),
        Some(name) => {
            let action = match name {
                "shutdown" => WhenDoneAction::Shutdown,
                "sleep" => WhenDoneAction::Sleep,
                "command" => WhenDoneAction::Command,
                _ => WhenDoneAction::Off,
            };
            let command = if action == WhenDoneAction::Command {
                parse_command(command)?
            } else {
                Vec::new()
            };
            let setting = WhenDone {
                action,
                command,
                always,
            };
            setting.validate()?;
            ("when_done.set", serde_json::to_value(setting)?)
        }
    };
    let c = client(false)?;
    let value = c.call(method, params).map_err(|e| {
        if e.code == super::protocol::codes::METHOD_NOT_FOUND {
            "The running KGet daemon is older than this kget and has no when-done action. Restart it (`kget daemon stop`, then `kget daemon`).".into()
        } else {
            BoxError::from(e)
        }
    })?;
    if json_out {
        println!("{value}");
        return Ok(0);
    }
    let status: WhenDoneStatus = serde_json::from_value(value)?;
    match status.cancelled {
        Some(true) => println!("Countdown stopped."),
        Some(false) => println!("No countdown was running."),
        None => {}
    }
    println!("{}", status.line(super::unix_now()));
    if let Some(last) = &status.last {
        println!(
            "Last run: {} at {}: {}",
            last.action.as_str(),
            crate::runner::format_local_time(last.at),
            last.message
        );
    }
    Ok(0)
}

/// The `when_done.get` line, if the daemon has the method.
pub fn when_done_line(c: &DaemonClient) -> Option<String> {
    let v = c.call("when_done.get", Value::Null).ok()?;
    let status: crate::when_done::WhenDoneStatus = serde_json::from_value(v).ok()?;
    Some(status.line(super::unix_now()))
}

/// `500K`, `2M`, `1.5MiB/s` (binary units) as bytes per second, above 0.
fn parse_rate(rate: &str) -> Result<u64, BoxError> {
    let t = rate.trim();
    let t = t.strip_suffix("/s").unwrap_or(t);
    match crate::rules::parse_size(t)? {
        0 => Err("the rate must be above 0; use --pause to stop the queue".into()),
        n => Ok(n),
    }
}

/// One line describing a `throttle.get` result.
pub fn bandwidth_line(s: &Value) -> String {
    let rate = |v: &Value| crate::bandwidth::format_rate(v.as_u64());
    let m = &s["metered"];
    if m["on"] == true {
        return if s["paused"] == true {
            "Bandwidth: metered mode, queue paused (`kget queue throttle off` resumes it)".into()
        } else {
            format!(
                "Bandwidth: metered mode, {} for the whole queue",
                rate(&s["limit"])
            )
        };
    }
    let until = s["next_change_at"]
        .as_u64()
        .map(|t| format!(" until {}", crate::runner::format_local_time(t)))
        .unwrap_or_default();
    match s["profile"].as_object() {
        Some(p) => {
            let name = p.get("name").and_then(Value::as_str);
            let range = format!(
                "{}-{}",
                p.get("start").and_then(Value::as_str).unwrap_or("?"),
                p.get("end").and_then(Value::as_str).unwrap_or("?")
            );
            let label = match name {
                Some(n) if !n.trim().is_empty() => format!("'{n}' ({range})"),
                _ => range,
            };
            format!("Bandwidth: profile {label}, {}{until}", rate(&s["limit"]))
        }
        None if s["limit"].as_u64().is_some_and(|l| l > 0) => format!(
            "Bandwidth: {} for the whole queue{until}",
            rate(&s["limit"])
        ),
        None => format!("Bandwidth: no global limit{until}"),
    }
}

/// `kget queue list`.
pub fn list(json_out: bool) -> Result<i32, BoxError> {
    let c = client(false)?;
    let jobs = c.list()?;
    if json_out {
        println!("{}", Value::Array(jobs));
        return Ok(0);
    }
    // Older daemons have no throttle.get: just leave the line out.
    if let Ok(status) = c.call("throttle.get", Value::Null) {
        println!("{}", bandwidth_line(&status));
    }
    if let Some(line) = when_done_line(&c) {
        println!("{line}");
    }
    if jobs.is_empty() {
        println!("The queue is empty.");
    } else {
        println!("{}", header_line());
        println!("{}", "-".repeat(80));
        for j in &jobs {
            print_job_line(j);
        }
    }
    Ok(0)
}

/// `scheduled` for a queued job whose start time is still ahead (by the
/// client's clock, on the same machine as the daemon), else the state.
fn state_label(j: &Value) -> &str {
    let state = j["state"].as_str().unwrap_or("?");
    match scheduled_start(j) {
        Some(_) => "scheduled",
        None => state,
    }
}

/// Start time of a job still waiting for it.
fn scheduled_start(j: &Value) -> Option<u64> {
    let at = j["scheduled_at"].as_u64()?;
    (j["state"] == "queued" && at > super::unix_now()).then_some(at)
}

fn print_job_line(j: &Value) {
    println!("{}", job_line(j));
}

/// One row of `kget queue list`, aligned with the header.
fn job_line(j: &Value) -> String {
    let pct = j["progress"]["percent"]
        .as_f64()
        .map(|x| format!("{x:.1}%"))
        .unwrap_or_default();
    let size = j["progress"]["total"]
        .as_u64()
        .or(j["progress"]["bytes"].as_u64().filter(|b| *b > 0))
        .map(|b| humansize::format_size(b, humansize::BINARY))
        .unwrap_or_default();
    let target = j["path"]
        .as_str()
        .or(j["job"]["output"].as_str())
        .filter(|s| !s.is_empty())
        .or(j["job"]["url"].as_str())
        .unwrap_or_default();
    let when = scheduled_start(j)
        .map(|at| format!("at {}  ", crate::runner::format_local_time(at)))
        .unwrap_or_default();
    // A JSON number ignores the width: format the id itself.
    let id = j["id"].as_u64().map(|i| i.to_string()).unwrap_or_default();
    format!(
        "{:>5}  {:<10} {:>7} {:>10}  {when}{}",
        id,
        state_label(j),
        pct,
        size,
        target
    )
}

/// The header of `kget queue list`.
fn header_line() -> String {
    format!(
        "{:>5}  {:<10} {:>7} {:>10}  File / URL",
        "ID", "State", "Done", "Size"
    )
}

/// `kget queue status <id>`.
pub fn job_status(id: u64, json_out: bool) -> Result<i32, BoxError> {
    let j = client(false)?.get(id)?;
    if json_out {
        println!("{j}");
    } else {
        println!("Job {id}");
        println!("  State:    {}", state_label(&j));
        match (scheduled_start(&j), j["scheduled_at"].as_u64()) {
            (Some(at), _) => println!("  Starts:   {}", crate::runner::format_local_time(at)),
            (None, Some(at)) => {
                println!("  Scheduled: {}", crate::runner::format_local_time(at))
            }
            (None, None) => {}
        }
        println!("  URL:      {}", j["job"]["url"].as_str().unwrap_or(""));
        println!(
            "  Output:   {}",
            j["path"]
                .as_str()
                .or(j["job"]["output"].as_str())
                .unwrap_or("")
        );
        let p = &j["progress"];
        println!(
            "  Progress: {} of {}",
            humansize::format_size(p["bytes"].as_u64().unwrap_or(0), humansize::BINARY),
            p["total"]
                .as_u64()
                .map(|t| humansize::format_size(t, humansize::BINARY))
                .unwrap_or_else(|| "?".into())
        );
        if let Some(e) = j["error"].as_str() {
            println!("  Error:    {e}");
        }
    }
    Ok(0)
}

/// `kget queue cancel|pause|resume|rm <id>`.
pub fn job_action(method: &str, id: u64, json_out: bool) -> Result<i32, BoxError> {
    let j = client(false)?.call(method, json!({ "id": id }))?;
    if json_out {
        println!("{j}");
    } else {
        let done = match method {
            "cancel" => "Cancelled",
            "pause" => "Paused",
            "resume" => "Resumed",
            _ => "Removed",
        };
        println!("{done} job {id}.");
    }
    Ok(0)
}

/// `kget queue watch [ids…]`: print events until Ctrl+C (or until every
/// given job has finished).
pub fn watch(ids: &[u64], json_out: bool) -> Result<i32, BoxError> {
    let c = client(false)?;
    let rx = c.events(&SubscribeParams {
        ids: ids.to_vec(),
        progress: true,
    })?;
    let mut pending: std::collections::HashSet<u64> = ids.iter().copied().collect();
    for id in ids {
        if let Ok(j) = c.get(*id)
            && is_finished(&j["state"])
        {
            pending.remove(id);
        }
    }
    if !ids.is_empty() && pending.is_empty() {
        return Ok(0);
    }
    for ev in rx {
        if json_out {
            println!("{ev}");
        } else {
            match ev["type"].as_str() {
                Some("state") => println!(
                    "job {}: {}{}",
                    ev["id"],
                    ev["state"].as_str().unwrap_or("?"),
                    ev["error"]
                        .as_str()
                        .map(|e| format!(" ({e})"))
                        .unwrap_or_default()
                ),
                Some("removed") => println!("job {}: removed", ev["id"]),
                Some("download") if ev["event"]["event"] == "progress" => {
                    let p = &ev["event"];
                    println!(
                        "job {}: {} {}",
                        ev["id"],
                        p["percent"]
                            .as_f64()
                            .map(|x| format!("{x:.1}%"))
                            .unwrap_or_default(),
                        humansize::format_size(p["bytes"].as_u64().unwrap_or(0), humansize::BINARY)
                    )
                }
                _ => {}
            }
        }
        let _ = std::io::stdout().flush();
        if let Some(id) = ev["id"].as_u64()
            && (ev["type"] == "removed" || (ev["type"] == "state" && is_finished(&ev["state"])))
        {
            pending.remove(&id);
            if !ids.is_empty() && pending.is_empty() {
                return Ok(0);
            }
        }
    }
    Err(RpcError::internal("The daemon closed the connection").into())
}

/// Output of [`download_via_daemon`].
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ViaDaemonOutput {
    /// Progress and messages for a person
    Text,
    /// Nothing on stdout (`--quiet`)
    Quiet,
    /// The `--jsonl` protocol, with [`DaemonJobEvent`](crate::events::DaemonJobEvent)s
    Jsonl,
}

/// `kget --via-daemon` (with `--at`, `params.scheduled_at` is set and the
/// daemon keeps the schedule): submit the job and follow it to the end; 0 if
/// it completed, else 1. When `detach` is set (the first Ctrl+C), it stops
/// following, leaves the job in the daemon and returns 130.
pub fn download_via_daemon(
    params: &SubmitParams,
    output: ViaDaemonOutput,
    detach: &AtomicBool,
) -> Result<i32, BoxError> {
    use crate::events::DaemonJobEvent;

    let c = client(true)?;
    let rx = c.events(&SubscribeParams::default())?;
    let job = c
        .submit(params)
        .map_err(super::protocol::explain_old_daemon)?;
    let id = job["id"].as_u64().unwrap_or(0);
    match output {
        ViaDaemonOutput::Text => {
            if let Some(at) = job["scheduled_at"].as_u64() {
                let output = job["job"]["output"].as_str().unwrap_or_default();
                println!(
                    "Scheduled job {id} for {}: {output}",
                    crate::runner::format_local_time(at)
                );
            }
        }
        ViaDaemonOutput::Jsonl => DaemonJobEvent::Queued {
            job_id: id,
            scheduled_at: job["scheduled_at"].as_u64(),
        }
        .emit(),
        ViaDaemonOutput::Quiet => {}
    }
    let code = match output {
        ViaDaemonOutput::Quiet => {
            drop(rx);
            wait_quietly(&c, id, Some(detach))?
        }
        ViaDaemonOutput::Text => follow(&c, id, rx, Shown::Text, Some(detach))?,
        ViaDaemonOutput::Jsonl => follow(&c, id, rx, Shown::Jsonl, Some(detach))?,
    };
    if code == DETACHED {
        let job = c.get(id)?;
        if output == ViaDaemonOutput::Jsonl {
            DaemonJobEvent::Detached {
                job_id: id,
                state: job["state"].as_str().unwrap_or("unknown").to_string(),
                scheduled_at: scheduled_start(&job),
            }
            .emit();
            return Ok(code);
        }
        let where_ = match (scheduled_start(&job), job["state"].as_str()) {
            (Some(at), _) => format!(
                "stays scheduled for {}",
                crate::runner::format_local_time(at)
            ),
            (None, Some("queued")) => "stays queued".to_string(),
            (None, Some("paused")) => "stays paused".to_string(),
            (None, Some("running" | "verifying")) => "keeps running".to_string(),
            // Finished between the Ctrl+C and this check.
            (None, state) => format!("is {}", state.unwrap_or("unknown")),
        };
        eprintln!(
            "Detached: job {id} {where_} in the daemon. \
             See it with `kget queue list`; cancel it with `kget queue cancel {id}`."
        );
    }
    Ok(code)
}

/// Exit code when the user stops following a daemon job (Ctrl+C).
const DETACHED: i32 = 130;

/// Wait for the job without printing progress.
fn wait_quietly(c: &DaemonClient, id: u64, detach: Option<&AtomicBool>) -> Result<i32, BoxError> {
    // Short waits when the user may detach, so Ctrl+C is noticed at once.
    let secs = if detach.is_some() { 1 } else { 3600 };
    loop {
        if detach.is_some_and(|d| d.load(Ordering::SeqCst)) {
            return Ok(DETACHED);
        }
        let v = c.call("wait", json!({"id": id, "timeout_secs": secs}))?;
        if v["finished"] == true {
            return Ok(if v["job"]["state"] == "completed" {
                0
            } else {
                1
            });
        }
    }
}

/// Whether a daemon is already running (never starts one).
pub fn daemon_running() -> bool {
    DaemonClient::connect_default().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_list_rows_line_up_with_the_header() {
        let job = serde_json::json!({
            "id": 7,
            "state": "completed",
            "progress": {"percent": 100.0, "total": 1024},
            "path": "/dl/a.bin",
            "job": {"url": "https://h/a.bin"}
        });
        let (header, row) = (header_line(), job_line(&job));
        assert!(header.starts_with("   ID  State"), "{header:?}");
        assert!(row.starts_with("    7  completed"), "{row:?}");
        let col = |line: &str, word: &str| line.find(word).unwrap() + word.len();
        assert_eq!(col(&header, "ID"), col(&row, "7"));
        assert_eq!(col(&header, "Size"), col(&row, "1 KiB"));
    }
}
