//! KGet desktop app in Tauri 2: a prototype for the egui or Tauri decision
//! (KGE-128). It adds a URL, shows progress, and pauses, resumes, cancels
//! and removes. Everything about downloads comes from `kget::source`: the
//! daemon's queue when it is running, else a `JobManager` in this process.
#![cfg_attr(windows, windows_subsystem = "windows")]

use kget::jobs::{DownloadState, JobId, JobInfo};
use kget::source::{JobSource, connect_or_local};
use kget::{Config, DownloadJob, OverwritePolicy};
use serde::Serialize;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

/// How often the page may get a new list: five times a second, like the
/// progress messages of the egui app.
const TICK: Duration = Duration::from_millis(200);

struct Engine {
    source: Mutex<Box<dyn JobSource>>,
    folder: String,
    started: Instant,
}

impl Engine {
    fn source(&self) -> MutexGuard<'_, Box<dyn JobSource>> {
        self.source.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// What the page sees of a job. Headers and logins stay in this process.
#[derive(Serialize, Clone)]
struct JobView {
    id: JobId,
    name: String,
    state: DownloadState,
    bytes: u64,
    total: Option<u64>,
    percent: Option<f64>,
    speed_bps: u64,
    eta_secs: Option<u64>,
    error: Option<String>,
}

impl From<JobInfo> for JobView {
    fn from(info: JobInfo) -> Self {
        let saved = info.path.as_deref().map(std::path::Path::new);
        let name = saved
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| name_in_url(&info.job.url));
        JobView {
            id: info.id,
            name,
            state: info.state,
            bytes: info.progress.bytes,
            total: info.progress.total,
            percent: info.progress.percent,
            speed_bps: info.progress.speed_bps,
            eta_secs: info.progress.eta_secs,
            error: info.error,
        }
    }
}

/// The last part of a URL's path, without query or login.
fn name_in_url(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let path = path.split_once("://").map_or(path, |(_, rest)| rest);
    match path.trim_end_matches('/').rsplit_once('/') {
        Some((_, name)) => name.to_string(),
        None => path.rsplit('@').next().unwrap_or(path).to_string(),
    }
}

fn views(source: &dyn JobSource) -> Vec<JobView> {
    source.snapshot().into_iter().map(JobView::from).collect()
}

#[derive(Serialize)]
struct Start {
    jobs: Vec<JobView>,
    folder: String,
    queue: String,
}

// `async` runs a command off the window's thread: a daemon may take a while
// to answer.
#[tauri::command(async)]
fn start(engine: State<'_, Engine>) -> Start {
    let source = engine.source();
    Start {
        jobs: views(source.as_ref()),
        folder: engine.folder.clone(),
        // The local label counts slots, and here they are unlimited.
        queue: match source.is_daemon() {
            true => source.label(),
            false => "in this app".into(),
        },
    }
}

#[tauri::command(async)]
fn add(
    engine: State<'_, Engine>,
    url: String,
    turbo: bool,
    sha256: String,
) -> Result<JobId, String> {
    let url = url.trim();
    if url.is_empty() {
        return Err("Enter a URL to download".into());
    }
    let mut job = DownloadJob::new(url);
    job.output = Some(engine.folder.clone());
    job.advanced = turbo;
    job.resume = true;
    job.overwrite = OverwritePolicy::Rename;
    job.sha256 = Some(sha256.trim().to_string()).filter(|s| !s.is_empty());
    engine.source().submit(job)
}

#[tauri::command(async)]
fn act(engine: State<'_, Engine>, id: JobId, action: String) -> Result<(), String> {
    let source = engine.source();
    match action.as_str() {
        "pause" => source.pause(id),
        "resume" => source.resume(id),
        "cancel" => source.cancel(id),
        "remove" => source.remove(id),
        other => Err(format!("Unknown action {other}")),
    }
}

/// The page has painted: show the window, as eframe does after its first
/// frame, and say how long that took when a measurement asks.
#[tauri::command]
fn painted(
    window: WebviewWindow,
    engine: State<'_, Engine>,
    metrics: String,
) -> Result<(), String> {
    window.show().map_err(|e| e.to_string())?;
    if std::env::var_os("KGET_PROTO_TIMING").is_some() {
        println!(
            "painted_ms={} {metrics}",
            engine.started.elapsed().as_millis()
        );
    }
    // Tests drive the page with a script (measure/e2e.js).
    if let Some(path) = std::env::var_os("KGET_PROTO_SCRIPT") {
        let script = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        window.eval(script).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Result of `layout-check.html`: print it and end with its exit code.
#[tauri::command]
fn checked(app: AppHandle, report: String, ok: bool) {
    println!("{report}");
    app.exit(i32::from(!ok));
}

/// Sends the list to the page when something changed since the last tick.
fn send_changes(app: AppHandle) {
    loop {
        std::thread::sleep(TICK);
        let engine = app.state::<Engine>();
        let list = {
            let mut source = engine.source();
            if source.poll_events().is_empty() {
                continue;
            }
            views(source.as_ref())
        };
        if app.emit("jobs", list).is_err() {
            return;
        }
    }
}

fn main() {
    let started = Instant::now();
    let config = Config::load().unwrap_or_default();
    let folder = config.gui_download_dir().to_string_lossy().into_owned();
    let page = match std::env::var_os("KGET_PROTO_LAYOUT") {
        Some(_) => "layout-check.html",
        None => "index.html",
    };
    let app = tauri::Builder::default()
        .manage(Engine {
            source: Mutex::new(connect_or_local(config, usize::MAX)),
            folder,
            started,
        })
        .invoke_handler(tauri::generate_handler![start, add, act, painted, checked])
        .setup(move |app| {
            // Same size and minimum as the egui app (src/gui.rs).
            WebviewWindowBuilder::new(app, "main", WebviewUrl::App(page.into()))
                .title("KGet Tauri prototype")
                .inner_size(980.0, 680.0)
                .min_inner_size(640.0, 480.0)
                .visible(false)
                .build()?;
            let handle = app.handle().clone();
            std::thread::spawn(move || send_changes(handle));
            Ok(())
        })
        .build(tauri::generate_context!());
    match app {
        Ok(app) => app.run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                app.state::<Engine>().source().shutdown();
            }
        }),
        Err(e) => {
            eprintln!("KGet: could not start: {e}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_never_shows_the_login_or_query_of_a_url() {
        assert_eq!(
            name_in_url("https://a.example/x/file.iso?token=s3"),
            "file.iso"
        );
        assert_eq!(name_in_url("ftp://bob:pw@a.example"), "a.example");
        assert_eq!(name_in_url("ftp://bob:pw@a.example/dir/"), "dir");
        assert_eq!(name_in_url("magnet:?xt=urn:btih:abc"), "magnet:");
    }
}
