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
    let stopping = paths.read_pid();
    c.shutdown()?;
    // Wait for this one to go away (jobs are paused and saved first). Another
    // may start right after it, so what counts is whose process id is in the
    // file. Whether the process still exists does not: on Unix one that ended
    // stays until its parent collects it, and the extension's kget never does.
    for _ in 0..100 {
        let now = paths.read_pid();
        if now.is_some() && now != stopping {
            println!("KGet daemon stopped.");
            println!("{}", started_again(now, extension_is_open(&paths)));
            return Ok(0);
        }
        if now.is_none() && DaemonClient::connect(&paths).is_err() {
            println!("KGet daemon stopped; unfinished jobs resume on the next start.");
            if extension_is_open(&paths) {
                println!("{}", started_again(None, true));
            }
            return Ok(0);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("The daemon did not stop within 10 seconds".into())
}

fn extension_is_open(paths: &DaemonPaths) -> bool {
    !crate::native_host::open_hosts(&paths.runtime_dir).is_empty()
}

/// What [`stop`] says about the next daemon: `pid` when it already runs.
/// `extension`: the browser extension is using KGet.
fn started_again(pid: Option<u32>, extension: bool) -> String {
    match (pid, extension) {
        (Some(pid), true) => format!(
            "Another one was started right after it (pid {pid}), probably by the browser \
             extension. Close the browser before you stop it."
        ),
        (Some(pid), false) => format!(
            "Another one was started right after it (pid {pid}) by another program that uses KGet."
        ),
        (None, _) => "The browser extension is using KGet and may start it again; close the \
                      browser to keep it stopped."
            .into(),
    }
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

/// One submit per URL of an expanded pattern (`--glob`), with the options of
/// `job`. As in a local `--glob`, `-O` is then the folder and no file is
/// replaced: with `--no-clobber` or `--continue`, only the first URL of each
/// name keeps that option, the others get a free name.
///
/// # Errors
///
/// `-O` is an existing file.
pub fn glob_submits(
    job: &crate::DownloadJob,
    urls: &[String],
    cwd: &std::path::Path,
) -> Result<Vec<SubmitParams>, BoxError> {
    use crate::OverwritePolicy;

    let mut job = job.clone();
    if let [only] = urls {
        job.url.clone_from(only);
        return Ok(vec![SubmitParams::from_job(&job, cwd)]);
    }
    if let Some(out) = job.output.take().filter(|o| !o.is_empty()) {
        let dir = cwd.join(crate::utils::expand_tilde(&out));
        crate::runner::check_output_folder(&dir)?;
        // The separator says that it is a folder, even before it exists.
        job.output = Some(dir.join("").to_string_lossy().into_owned());
    }
    let mut names = std::collections::HashSet::new();
    Ok(urls
        .iter()
        .map(|url| {
            job.url.clone_from(url);
            let mut params = SubmitParams::from_job(&job, cwd);
            let name = crate::utils::get_filename_from_url_or_default(url, "download");
            let repeated = !names.insert(name.to_lowercase());
            if repeated || (job.overwrite == OverwritePolicy::Overwrite && !job.resume) {
                params.overwrite = Some(OverwritePolicy::Rename);
                params.resume = false;
            }
            params
        })
        .collect())
}

/// Submit every job and `print` each one as it enters the queue (the daemon
/// saves the queue every time, so a long list takes a while). Setting
/// `detach` ends the list early; an error says how many are already queued.
fn submit_all(
    c: &DaemonClient,
    all: &[SubmitParams],
    detach: Option<&AtomicBool>,
    print: impl Fn(&Value),
) -> Result<Vec<Value>, BoxError> {
    let mut jobs = Vec::with_capacity(all.len());
    for params in all {
        if detach.is_some_and(|d| d.load(Ordering::SeqCst)) {
            eprintln!("Stopped: {} of {} URLs were queued.", jobs.len(), all.len());
            break;
        }
        match c
            .submit(params)
            .map_err(super::protocol::explain_old_daemon)
        {
            Ok(job) => {
                print(&job);
                jobs.push(job);
            }
            Err(e) if jobs.is_empty() => return Err(e.into()),
            Err(e) => {
                return Err(format!(
                    "{}: {e} ({} of {} URLs were queued before it; see `kget queue list`)",
                    crate::queue::redact_url(&params.url),
                    jobs.len(),
                    all.len()
                )
                .into());
            }
        }
    }
    Ok(jobs)
}

/// [`add`] for several downloads (`kget queue add --glob`). With `wait`, the
/// exit code is 0 only if all of them completed. `json_out` prints one job
/// per line.
pub fn add_all(
    all: &[SubmitParams],
    wait: bool,
    json_out: bool,
    autostart: bool,
) -> Result<i32, BoxError> {
    if let [only] = all {
        return add(only, wait, json_out, autostart);
    }
    let c = client(autostart)?;
    let events = if wait {
        Some(c.events(&SubscribeParams::default())?)
    } else {
        None
    };
    let jobs = submit_all(&c, all, None, |job| {
        if json_out && !wait {
            println!("{job}");
        } else if !json_out {
            print_submitted(job);
        }
    })?;
    let shown = if json_out {
        Shown::DaemonJson
    } else {
        Shown::Text
    };
    match events {
        Some(rx) => follow_all(&c, &jobs, &rx, Some(shown), None),
        None => Ok(0),
    }
}

fn print_submitted(job: &Value) {
    let id = job["id"].as_u64().unwrap_or(0);
    let output = job["job"]["output"]
        .as_str()
        .or(job["job"]["url"].as_str())
        .unwrap_or_default();
    match job["scheduled_at"].as_u64() {
        Some(at) => println!(
            "Scheduled job {id} for {}: {output}",
            crate::runner::format_local_time(at)
        ),
        None => println!("Queued job {id}: {output}"),
    }
}

/// `--jsonl` line of one of several jobs: like `--batch`, with the `url` it
/// belongs to, and the `job_id`, since a URL may be there twice.
fn print_tagged(line: &str, id: u64, url: &str) {
    if let Ok(Value::Object(mut line)) = serde_json::from_str(line) {
        line.insert("job_id".into(), id.into());
        line.insert("url".into(), url.into());
        println!("{}", Value::Object(line));
    }
}

/// Follow several jobs until all have finished (0 if all completed, else 1)
/// or `detach` is set ([`DETACHED`]). `shown` is `None` for no output.
fn follow_all(
    c: &DaemonClient,
    jobs: &[Value],
    rx: &std::sync::mpsc::Receiver<Value>,
    shown: Option<Shown>,
    detach: Option<&AtomicBool>,
) -> Result<i32, BoxError> {
    /// How often the daemon is asked directly, in case an event was lost.
    const CHECK: Duration = Duration::from_secs(5);

    // The URL of each unfinished job, and whether its last line was printed.
    let mut pending: std::collections::BTreeMap<u64, (String, bool)> = jobs
        .iter()
        .filter_map(|j| {
            let url = j["job"]["url"].as_str().unwrap_or_default().to_string();
            Some((j["id"].as_u64()?, (url, false)))
        })
        .collect();
    let total = pending.len();
    let mut completed = 0;
    // Not in the queue at the last check. Its final event may still be
    // waiting in `rx`, so the job counts as removed at the second check.
    let mut missing = std::collections::HashSet::new();
    let mut last_check = Instant::now();
    loop {
        if detach.is_some_and(|d| d.load(Ordering::SeqCst)) {
            detached_all(c, &pending, shown)?;
            return Ok(DETACHED);
        }
        if pending.is_empty() {
            break;
        }
        // `(id, job)` of what ended; no job = removed from the queue.
        let mut over: Vec<(u64, Option<Value>)> = Vec::new();
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(ev) => {
                let Some(id) = ev["id"].as_u64() else {
                    continue;
                };
                let Some((url, ended)) = pending.get_mut(&id) else {
                    continue;
                };
                match shown {
                    Some(Shown::DaemonJson) => println!("{ev}"),
                    Some(Shown::Jsonl) if ev["type"] == "download" => {
                        *ended |=
                            matches!(ev["event"]["event"].as_str(), Some("completed" | "error"));
                        if let Some(line) = jsonl_line(&ev["event"]) {
                            print_tagged(&line, id, url);
                        }
                    }
                    _ => {}
                }
                if ev["type"] == "removed" {
                    over.push((id, None));
                } else if ev["type"] == "state" && is_finished(&ev["state"]) {
                    over.push((id, Some(ended_job(c, id, &ev)?)));
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Err("Lost the daemon connection".into()),
        }
        if last_check.elapsed() >= CHECK {
            last_check = Instant::now();
            let mut known: std::collections::HashMap<u64, Value> = c
                .list()?
                .into_iter()
                .filter_map(|j| Some((j["id"].as_u64()?, j)))
                .collect();
            for id in pending.keys() {
                match known.remove(id) {
                    Some(job) if is_finished(&job["state"]) => over.push((*id, Some(job))),
                    Some(_) => {}
                    None if !missing.insert(*id) => over.push((*id, None)),
                    None => {}
                }
            }
        }
        for (id, job) in over {
            let Some((url, ended)) = pending.remove(&id) else {
                continue;
            };
            if shown == Some(Shown::Jsonl) && !ended {
                print_tagged(&end_event(job.as_ref()).to_line(), id, &url);
            }
            match (&job, shown) {
                (Some(job), Some(shown)) => completed += usize::from(finish(job, shown) == 0),
                (Some(job), None) => completed += usize::from(job["state"] == "completed"),
                (None, Some(Shown::Text)) => eprintln!("job {id}: removed from the queue"),
                (None, _) => {}
            }
        }
    }
    if shown == Some(Shown::Text) {
        println!("{completed} of {total} downloads completed.");
    }
    Ok(if completed == total { 0 } else { 1 })
}

/// What Ctrl+C says about the jobs that stay in the daemon.
fn detached_all(
    c: &DaemonClient,
    pending: &std::collections::BTreeMap<u64, (String, bool)>,
    shown: Option<Shown>,
) -> Result<(), BoxError> {
    if shown == Some(Shown::Jsonl) {
        for job in c.list()? {
            let Some((id, (url, _))) = job["id"].as_u64().and_then(|id| pending.get_key_value(&id))
            else {
                continue;
            };
            let event = crate::events::DaemonJobEvent::Detached {
                job_id: *id,
                state: job["state"].as_str().unwrap_or("unknown").to_string(),
                scheduled_at: scheduled_start(&job),
            };
            print_tagged(&event.to_line(), *id, url);
        }
    } else {
        eprintln!(
            "Detached: {} job(s) stay in the daemon. \
             See them with `kget queue list`; cancel one with `kget queue cancel <id>`.",
            pending.len()
        );
    }
    Ok(())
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
                        end_event(Some(&job)).emit();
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
            let job = ended_job(c, id, &ev)?;
            if shown == Shown::Jsonl && !ended {
                end_event(Some(&job)).emit();
            }
            return Ok(finish(&job, shown));
        }
        if ev["type"] == "removed" {
            if shown == Shown::Jsonl && !ended {
                end_event(None).emit();
            }
            return Ok(1);
        }
    }
}

/// The job of a final `state` event. Events are read later than they happen:
/// another client may have removed the job meanwhile, and then the event is
/// what is left of it.
fn ended_job(c: &DaemonClient, id: u64, event: &Value) -> Result<Value, RpcError> {
    match c.get(id) {
        Err(e) if e.code == super::protocol::codes::JOB_NOT_FOUND => {
            Ok(json!({"id": id, "state": event["state"], "error": event["error"]}))
        }
        answer => answer,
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

/// Last `--jsonl` event for a job that ended without relaying `completed` or
/// `error` (cancelled or paused before it started, removed from the queue,
/// or its last event lost on a reconnect), so the stream always ends with a
/// terminal event. A cancel looks exactly as in a local download; `None` is
/// a job removed from the queue.
fn end_event(job: Option<&Value>) -> crate::events::JsonEvent {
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
        );
    };
    match job["state"].as_str().unwrap_or("unknown") {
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
    }
}

/// Print a daemon download event as a `--jsonl` line, in the same shape as a
/// local download. A known event is rebuilt from this kget's [`JsonEvent`],
/// so a field that only a newer daemon sends is dropped; an unknown event is
/// passed on as is.
fn print_jsonl(event: &Value) {
    if let Some(line) = jsonl_line(event) {
        println!("{line}");
    }
}

fn jsonl_line(event: &Value) -> Option<String> {
    match serde_json::from_value::<crate::events::JsonEvent>(event.clone()) {
        Ok(ev) => Some(ev.to_line()),
        // A newer daemon's event: pass it on; consumers ignore what they
        // do not know.
        Err(_) => {
            let mut line = event.clone();
            line.as_object_mut()?
                .insert("v".into(), crate::events::JSONL_VERSION.into());
            Some(line.to_string())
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
    if let Some(why) = waiting_line(j) {
        println!("{why}");
    }
}

/// Why a running torrent gets nothing, and for how long: a line under its
/// row in `kget queue list`. The apps show the same.
fn waiting_line(j: &Value) -> Option<String> {
    let torrent = &j["progress"]["torrent"];
    let why: crate::events::TorrentStall = serde_json::from_value(torrent["stall"].clone()).ok()?;
    if j["state"] != "running" {
        return None;
    }
    let time = torrent["stalled_secs"]
        .as_u64()
        .map(|secs| match secs {
            0..60 => format!(" ({secs} s)"),
            _ => format!(" ({} min)", secs / 60),
        })
        .unwrap_or_default();
    Some(format!("{:>5}  {}{time}", "", why.text()))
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

/// [`download_via_daemon`] for several downloads (`kget --glob
/// --via-daemon`); 0 if all of them completed. In `--jsonl`, every line also
/// has the `url` and `job_id` it belongs to.
pub fn download_all_via_daemon(
    all: &[SubmitParams],
    output: ViaDaemonOutput,
    detach: &AtomicBool,
) -> Result<i32, BoxError> {
    if let [only] = all {
        return download_via_daemon(only, output, detach);
    }
    let c = client(true)?;
    let rx = c.events(&SubscribeParams::default())?;
    let jobs = submit_all(&c, all, Some(detach), |job| match output {
        ViaDaemonOutput::Text => print_submitted(job),
        ViaDaemonOutput::Jsonl => {
            let id = job["id"].as_u64().unwrap_or(0);
            let event = crate::events::DaemonJobEvent::Queued {
                job_id: id,
                scheduled_at: job["scheduled_at"].as_u64(),
            };
            let url = job["job"]["url"].as_str().unwrap_or_default();
            print_tagged(&event.to_line(), id, url);
        }
        ViaDaemonOutput::Quiet => {}
    })?;
    let shown = match output {
        ViaDaemonOutput::Text => Some(Shown::Text),
        ViaDaemonOutput::Jsonl => Some(Shown::Jsonl),
        ViaDaemonOutput::Quiet => None,
    };
    follow_all(&c, &jobs, &rx, shown, Some(detach))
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
    /// The row of a running torrent that gets nothing is followed by the
    /// reason that the daemon already sends.
    #[test]
    fn the_list_says_why_a_torrent_waits() {
        let job = |state: &str, torrent: Value| serde_json::json!({ "id": 3, "state": state, "progress": { "torrent": torrent } });
        let stalled = serde_json::json!({ "stall": "no_peers", "stalled_secs": 130 });
        let line = super::waiting_line(&job("running", stalled.clone())).unwrap();
        assert_eq!(line, "       No peers found yet (2 min)");
        let soon = serde_json::json!({ "stall": "waiting", "stalled_secs": 20 });
        let line = super::waiting_line(&job("running", soon)).unwrap();
        assert!(
            line.ends_with("waiting for a peer to send data (20 s)"),
            "{line}"
        );
        // Not after it stopped, nor while data comes, nor for another download.
        assert_eq!(super::waiting_line(&job("paused", stalled)), None);
        assert_eq!(
            super::waiting_line(&job("running", serde_json::json!({ "peers": 4 }))),
            None
        );
        assert_eq!(
            super::waiting_line(&serde_json::json!({ "id": 1, "state": "running" })),
            None
        );
    }

    use super::*;

    /// Part of the `--jsonl` contract (`tests/contract/jsonl-v1.json`).
    #[test]
    fn the_codes_of_a_job_that_ended_in_the_queue_stay() {
        let code = |job: Option<Value>| match end_event(job.as_ref()) {
            crate::events::JsonEvent::Error { code, .. } => code,
            other => panic!("{other:?}"),
        };
        assert_eq!(code(None), "removed");
        assert_eq!(code(Some(json!({"state": "paused"}))), "paused");
        assert_eq!(code(Some(json!({"state": "cancelled"}))), "cancelled");
        assert_eq!(code(Some(json!({"state": "failed"}))), "error");
    }

    #[test]
    fn glob_submits_never_share_or_replace_a_file() {
        use crate::OverwritePolicy::{Overwrite, Rename, Skip};
        let cwd = tempfile::tempdir().unwrap();
        let urls = [
            "https://h/us/f.zip",
            "https://h/eu/F.zip",
            "https://h/g.zip",
        ]
        .map(String::from);
        let submit = |overwrite, resume, output: Option<&str>, n: usize| {
            let job = crate::DownloadJob {
                overwrite,
                resume,
                output: output.map(String::from),
                ..Default::default()
            };
            glob_submits(&job, &urls[..n], cwd.path())
        };
        let policies = |overwrite, resume| -> Vec<_> {
            let all = submit(overwrite, resume, None, 3).unwrap();
            all.iter()
                .map(|p| (p.overwrite.unwrap(), p.resume))
                .collect()
        };
        let free = (Rename, false);
        assert_eq!(policies(Overwrite, false), [free; 3]);
        assert_eq!(policies(Skip, false), [(Skip, false), free, (Skip, false)]);
        assert_eq!(
            policies(Overwrite, true),
            [(Overwrite, true), free, (Overwrite, true)]
        );
        // `-O` is a folder with several URLs, and the file with one.
        let all = submit(Overwrite, false, Some("out"), 2).unwrap();
        for p in &all {
            let dir = std::path::PathBuf::from(p.dir.as_deref().unwrap());
            assert_eq!((dir, p.filename.as_deref()), (cwd.path().join("out"), None));
        }
        let one = submit(Overwrite, false, Some("out"), 1).unwrap();
        assert_eq!(one[0].filename.as_deref(), Some("out"));
        assert_eq!(one[0].overwrite, Some(Overwrite));
        std::fs::write(cwd.path().join("out"), b"mine").unwrap();
        let err = submit(Overwrite, false, Some("out"), 2).unwrap_err();
        assert!(err.to_string().contains("existing file"), "{err}");
    }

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
