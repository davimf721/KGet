//! Where a frontend gets download jobs and events from, and where it sends
//! commands: the same calls whether the downloads run in this process or in
//! a running `kget daemon`.
//!
//! [`LocalSource`] runs downloads in this process on a [`JobManager`];
//! [`DaemonSource`] drives the queue of the background daemon (requests for
//! commands, its event stream for updates), so downloads keep going after
//! the frontend exits. The terminal UI and the desktop app use this layer;
//! it holds no UI code.
//!
//! ```no_run
//! use kget::source::{connect_or_local, JobSource};
//!
//! let config = kget::Config::load().unwrap_or_default();
//! let mut source = connect_or_local(config, usize::MAX);
//! let id = source.submit(kget::DownloadJob::new("https://example.com/a.iso")).unwrap();
//! for event in source.poll_events() {
//!     println!("{event:?}");
//! }
//! # let _ = id;
//! ```

use crate::bandwidth::MeteredState;
use crate::config::Config;
use crate::daemon::client::DaemonClient;
use crate::daemon::protocol::{RpcError, SubmitParams, SubscribeParams, codes};
use crate::jobs::{BandwidthStatus, JobEvent, JobId, JobInfo, JobManager};
use crate::queue::{DownloadHistory, HistoryEntry, HistoryQuery};
use crate::runner::DownloadJob;
use crate::when_done::{WhenDone, WhenDoneStatus};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

/// Why a queue other than the daemon's has no when-done action.
const NO_WHEN_DONE: &str =
    "Only the background daemon's queue can act when it finishes (kget daemon)";

/// Commands and events of a set of download jobs.
///
/// Methods added after the first version have default implementations, so
/// a source written against an older version keeps compiling.
pub trait JobSource: Send {
    /// Short description (`"local, 3 at a time"`, `"daemon, ~/Downloads"`).
    fn label(&self) -> String;
    /// Queue a download.
    fn submit(&self, job: DownloadJob) -> Result<JobId, String>;
    /// Pause a queued or running job.
    fn pause(&self, id: JobId) -> Result<(), String>;
    /// Queue a paused, cancelled or failed job again.
    fn resume(&self, id: JobId) -> Result<(), String>;
    /// Cancel a queued or running job.
    fn cancel(&self, id: JobId) -> Result<(), String>;
    /// Forget a finished job.
    fn remove(&self, id: JobId) -> Result<(), String>;
    /// Snapshots of every job (used at start-up and when an event mentions
    /// a job the frontend does not know yet).
    fn snapshot(&self) -> Vec<JobInfo>;
    /// Events received since the last call (never blocks).
    fn poll_events(&mut self) -> Vec<JobEvent>;
    /// Persistent download history.
    fn history(&self, query: &HistoryQuery) -> Result<Vec<HistoryEntry>, String>;
    /// Stop active jobs before the frontend exits (partial data is kept).
    /// A daemon's jobs keep running.
    fn shutdown(&mut self);

    /// Queue a download that starts no earlier than `scheduled_at` (Unix
    /// seconds; `None` = as soon as a slot is free). See
    /// [`crate::runner::parse_start_time`] for turning `03:00` into one.
    fn submit_at(&self, job: DownloadJob, scheduled_at: Option<u64>) -> Result<JobId, String> {
        match scheduled_at {
            None => self.submit(job),
            Some(_) => Err("This queue cannot schedule downloads".into()),
        }
    }

    /// Snapshot of one job.
    fn get(&self, id: JobId) -> Option<JobInfo> {
        self.snapshot().into_iter().find(|info| info.id == id)
    }

    /// Bandwidth limit in force, its time-of-day profile and metered mode.
    fn bandwidth(&self) -> Result<BandwidthStatus, String> {
        Err("This queue has no bandwidth control".into())
    }

    /// Turn metered mode on (with the configured mode and limit) or off.
    fn set_metered(&self, _on: bool) -> Result<BandwidthStatus, String> {
        Err("This queue has no bandwidth control".into())
    }

    /// What happens when the queue finishes (see [`crate::when_done`]).
    /// Only the daemon's queue has it.
    fn when_done(&self) -> Result<WhenDoneStatus, String> {
        Err(NO_WHEN_DONE.into())
    }

    /// Choose what happens when the queue finishes: shut down, sleep, run
    /// a command, or nothing. For the local command line, the TUI and the
    /// desktop app only; the MCP server and the browser extension never
    /// offer it.
    fn set_when_done(&self, _setting: WhenDone) -> Result<WhenDoneStatus, String> {
        Err(NO_WHEN_DONE.into())
    }

    /// Stop a shutdown or sleep countdown (`cancelled` says whether one was
    /// running).
    fn cancel_when_done(&self) -> Result<WhenDoneStatus, String> {
        Err(NO_WHEN_DONE.into())
    }

    /// Use `config` (rules, folders, limits) for jobs started from now on.
    /// `false` when the source keeps its own, or could not take it. A
    /// daemon rereads `config.json` instead (`config.reload`), so save the
    /// file before calling this.
    fn set_config(&self, _config: Config) -> bool {
        false
    }

    /// The jobs run in the background daemon and outlive the frontend.
    fn is_daemon(&self) -> bool {
        false
    }

    /// The only folder this queue saves into, when it has one (a daemon
    /// started without `--allow-outside-download-dir`).
    fn download_dir(&self) -> Option<std::path::PathBuf> {
        None
    }

    /// False once the source can no longer be used: the daemon stopped (its
    /// event stream ended) or did not answer a request in time.
    fn is_connected(&self) -> bool {
        true
    }
}

/// The running daemon if there is one, else a [`LocalSource`] on a new
/// [`JobManager`] running `concurrency` jobs at a time. Never starts a
/// daemon.
pub fn connect_or_local(config: Config, concurrency: usize) -> Box<dyn JobSource> {
    match DaemonSource::connect(false) {
        Ok(daemon) => Box::new(daemon),
        Err(_) => Box::new(LocalSource::new(JobManager::with_concurrency(
            config,
            concurrency,
        ))),
    }
}

/// Jobs run in this process by a [`JobManager`].
pub struct LocalSource {
    manager: JobManager,
    events: Receiver<JobEvent>,
}

impl LocalSource {
    pub fn new(manager: JobManager) -> Self {
        let events = manager.subscribe();
        Self { manager, events }
    }

    /// The manager running the jobs.
    pub fn manager(&self) -> &JobManager {
        &self.manager
    }
}

impl JobSource for LocalSource {
    fn label(&self) -> String {
        format!("local, {} at a time", self.manager.max_concurrent())
    }

    fn submit(&self, job: DownloadJob) -> Result<JobId, String> {
        Ok(self.manager.submit(job))
    }

    fn submit_at(&self, job: DownloadJob, scheduled_at: Option<u64>) -> Result<JobId, String> {
        Ok(self.manager.submit_scheduled(job, scheduled_at))
    }

    fn pause(&self, id: JobId) -> Result<(), String> {
        self.manager.pause(id).map_err(|e| e.to_string())
    }

    fn resume(&self, id: JobId) -> Result<(), String> {
        self.manager.resume(id).map_err(|e| e.to_string())
    }

    fn cancel(&self, id: JobId) -> Result<(), String> {
        self.manager.cancel(id).map_err(|e| e.to_string())
    }

    fn remove(&self, id: JobId) -> Result<(), String> {
        self.manager
            .remove(id)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    fn snapshot(&self) -> Vec<JobInfo> {
        self.manager.list()
    }

    fn get(&self, id: JobId) -> Option<JobInfo> {
        self.manager.get(id)
    }

    fn poll_events(&mut self) -> Vec<JobEvent> {
        self.events.try_iter().collect()
    }

    fn history(&self, query: &HistoryQuery) -> Result<Vec<HistoryEntry>, String> {
        DownloadHistory::query(query).map_err(|e| e.to_string())
    }

    fn shutdown(&mut self) {
        for info in self.manager.list() {
            if !info.state.is_finished() {
                let _ = self.manager.pause(info.id);
            }
        }
        // Give the workers a moment to flush their partial data.
        self.manager.wait_idle(Some(Duration::from_secs(5)));
    }

    fn bandwidth(&self) -> Result<BandwidthStatus, String> {
        Ok(self.manager.bandwidth_status())
    }

    fn set_config(&self, config: Config) -> bool {
        self.manager.set_config(config);
        true
    }

    /// Lasts while this process runs; the daemon saves it instead.
    fn set_metered(&self, on: bool) -> Result<BandwidthStatus, String> {
        let state = if on {
            MeteredState::on(&self.manager.config().bandwidth.metered)
        } else {
            MeteredState::default()
        };
        self.manager.set_metered(state);
        Ok(self.manager.bandwidth_status())
    }
}

/// Jobs run by the background daemon (`kget daemon`).
pub struct DaemonSource {
    client: DaemonClient,
    events: Receiver<serde_json::Value>,
    label: String,
    /// Where the daemon saves, if it refuses other folders
    download_dir: Option<std::path::PathBuf>,
    /// Cleared when the event stream ends or a request times out
    connected: AtomicBool,
}

impl DaemonSource {
    /// Attach to the running daemon; with `start`, start one if needed.
    pub fn connect(start: bool) -> Result<Self, String> {
        let client = if start {
            DaemonClient::ensure_running()
        } else {
            DaemonClient::connect_default()
        }
        .map_err(|e| e.to_string())?;
        Self::with_client(client)
    }

    /// Attach through an existing client.
    pub fn with_client(client: DaemonClient) -> Result<Self, String> {
        // Subscribe before the first snapshot so no event is missed.
        let events = client
            .events(&SubscribeParams::default())
            .map_err(|e| e.to_string())?;
        let version = client
            .call("version", serde_json::Value::Null)
            .map_err(|e| e.to_string())?;
        let dir = version.get("download_dir").and_then(|d| d.as_str());
        let label = match dir {
            Some(dir) => format!("daemon, {dir}"),
            None => "daemon".to_string(),
        };
        let outside = version
            .get("allow_outside_download_dir")
            .and_then(|a| a.as_bool())
            .unwrap_or(false);
        let download_dir = dir.filter(|_| !outside).map(std::path::PathBuf::from);
        Ok(Self {
            client,
            events,
            label,
            download_dir,
            connected: AtomicBool::new(true),
        })
    }

    /// The error text of `e`; a daemon that does not answer counts as lost.
    fn failed(&self, e: RpcError) -> String {
        if e.code == codes::TIMEOUT {
            self.connected.store(false, Ordering::Relaxed);
        }
        if e.code == codes::PATH_NOT_ALLOWED
            && !e.message.contains("--allow-outside-download-dir")
            && let Some(dir) = &self.download_dir
        {
            return folder_refused(dir, &e.message);
        }
        crate::daemon::protocol::explain_old_daemon(e).to_string()
    }

    fn call(&self, method: &str, params: serde_json::Value) -> Result<serde_json::Value, String> {
        self.client.call(method, params).map_err(|e| self.failed(e))
    }

    fn action(&self, method: &str, id: JobId) -> Result<(), String> {
        self.call(method, serde_json::json!({ "id": id }))
            .map(|_| ())
    }

    fn when_done_call(
        &self,
        method: &str,
        params: serde_json::Value,
    ) -> Result<WhenDoneStatus, String> {
        let status = self.call(method, params)?;
        serde_json::from_value(status)
            .map_err(|e| format!("Unexpected answer from the daemon: {e}"))
    }

    fn throttle(&self, method: &str, params: serde_json::Value) -> Result<BandwidthStatus, String> {
        let status = self.call(method, params)?;
        serde_json::from_value(status)
            .map_err(|e| format!("Unexpected answer from the daemon: {e}"))
    }
}

/// Why the daemon refused a folder, and what to do about it.
pub fn folder_refused(dir: &std::path::Path, detail: &str) -> String {
    let mut text = format!(
        "KGet's daemon only saves inside {}; pick a folder there or start the daemon with \
         --allow-outside-download-dir",
        dir.display()
    );
    if !detail.is_empty() {
        text.push_str(&format!(" ({detail})"));
    }
    text
}

/// Whether `folder` is outside `dir`, after resolving `.` and `..` and
/// following links in the part of each path that exists (the folder may
/// not have been created yet).
pub fn is_outside(folder: &std::path::Path, dir: &std::path::Path) -> bool {
    !resolve_path(folder).starts_with(resolve_path(dir))
}

fn resolve_path(path: &std::path::Path) -> std::path::PathBuf {
    use std::path::{Component, PathBuf};
    let mut lexical = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                lexical.pop();
            }
            other => lexical.push(other),
        }
    }
    let mut existing = lexical.clone();
    let mut missing = Vec::new();
    while !existing.exists() {
        match existing.file_name() {
            Some(name) => {
                missing.push(name.to_owned());
                existing.pop();
            }
            None => break,
        }
    }
    let mut resolved = existing.canonicalize().unwrap_or(existing);
    resolved.extend(missing.iter().rev());
    resolved
}

impl JobSource for DaemonSource {
    fn label(&self) -> String {
        self.label.clone()
    }

    fn submit(&self, job: DownloadJob) -> Result<JobId, String> {
        self.submit_at(job, None)
    }

    fn submit_at(&self, job: DownloadJob, scheduled_at: Option<u64>) -> Result<JobId, String> {
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        let mut params = SubmitParams::from_job(&job, &cwd);
        params.scheduled_at = scheduled_at;
        let info = self.client.submit(&params).map_err(|e| self.failed(e))?;
        info.get("id")
            .and_then(|id| id.as_u64())
            .ok_or_else(|| "The daemon returned no job id".to_string())
    }

    fn pause(&self, id: JobId) -> Result<(), String> {
        self.action("pause", id)
    }

    fn resume(&self, id: JobId) -> Result<(), String> {
        self.action("resume", id)
    }

    fn cancel(&self, id: JobId) -> Result<(), String> {
        self.action("cancel", id)
    }

    fn remove(&self, id: JobId) -> Result<(), String> {
        self.action("remove", id)
    }

    fn snapshot(&self) -> Vec<JobInfo> {
        self.client
            .list()
            .map_err(|e| self.failed(e))
            .unwrap_or_default()
            .into_iter()
            .filter_map(|v| serde_json::from_value(v).ok())
            .collect()
    }

    fn get(&self, id: JobId) -> Option<JobInfo> {
        let info = self.client.get(id).map_err(|e| self.failed(e)).ok()?;
        serde_json::from_value(info).ok()
    }

    fn poll_events(&mut self) -> Vec<JobEvent> {
        let mut events = Vec::new();
        loop {
            match self.events.try_recv() {
                Ok(v) => events.extend(serde_json::from_value(v).ok()),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.connected.store(false, Ordering::Relaxed);
                    break;
                }
            }
        }
        events
    }

    fn history(&self, query: &HistoryQuery) -> Result<Vec<HistoryEntry>, String> {
        // The daemon is local and records into the same history database.
        DownloadHistory::query(query).map_err(|e| e.to_string())
    }

    fn shutdown(&mut self) {
        // Downloads belong to the daemon and keep running.
    }

    fn bandwidth(&self) -> Result<BandwidthStatus, String> {
        self.throttle("throttle.get", serde_json::Value::Null)
    }

    /// Saved by the daemon: it survives a restart.
    fn set_metered(&self, on: bool) -> Result<BandwidthStatus, String> {
        self.throttle("throttle.set", serde_json::json!({ "on": on }))
    }

    /// The daemon rereads `config.json` (`config.reload`); `config` itself
    /// is not sent. Its `daemon` section stays as the daemon started.
    fn set_config(&self, _config: Config) -> bool {
        self.call("config.reload", serde_json::Value::Null).is_ok()
    }

    fn when_done(&self) -> Result<WhenDoneStatus, String> {
        self.when_done_call("when_done.get", serde_json::Value::Null)
    }

    fn set_when_done(&self, setting: WhenDone) -> Result<WhenDoneStatus, String> {
        let params = serde_json::to_value(setting).map_err(|e| e.to_string())?;
        self.when_done_call("when_done.set", params)
    }

    fn cancel_when_done(&self) -> Result<WhenDoneStatus, String> {
        self.when_done_call("when_done.cancel", serde_json::Value::Null)
    }

    fn is_daemon(&self) -> bool {
        true
    }

    fn download_dir(&self) -> Option<std::path::PathBuf> {
        self.download_dir.clone()
    }

    fn is_connected(&self) -> bool {
        self.connected.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::daemon::DaemonPaths;
    use crate::daemon::transport::{Endpoint, TcpEndpoint};
    use crate::jobs::DownloadState;
    use serde_json::{Value, json};
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::time::Instant;

    /// A daemon that answers only `methods` (with `{}`; `version` with a
    /// protocol number) and never answers anything else, like a frozen one.
    /// After `subscribe` it sends one event `event_after` later.
    struct FakeDaemon {
        port: u16,
        _dir: tempfile::TempDir,
        paths: DaemonPaths,
    }

    impl FakeDaemon {
        fn start(methods: &'static [&'static str], event_after: Option<Duration>) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            std::thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    std::thread::spawn(move || {
                        let mut writer = stream.try_clone().unwrap();
                        let reader = BufReader::new(stream);
                        for line in reader.lines() {
                            let Ok(line) = line else { return };
                            let msg: Value = serde_json::from_str(&line).unwrap();
                            let method = msg["method"].as_str().unwrap_or("").to_string();
                            if !methods.contains(&method.as_str()) {
                                continue; // frozen: no answer, connection kept
                            }
                            let result = match method.as_str() {
                                "version" => {
                                    json!({"protocol": crate::daemon::protocol::PROTOCOL_VERSION})
                                }
                                _ => json!({}),
                            };
                            let answer =
                                json!({"jsonrpc": "2.0", "id": msg["id"], "result": result});
                            writeln!(writer, "{answer}").unwrap();
                            if method == "subscribe"
                                && let Some(after) = event_after
                            {
                                std::thread::sleep(after);
                                let event = json!({"jsonrpc": "2.0", "method": "job.event",
                                    "params": {"type": "removed", "id": 1}});
                                let _ = writeln!(writer, "{event}");
                            }
                        }
                    });
                }
            });
            let dir = tempfile::tempdir().unwrap();
            let paths = DaemonPaths::in_dirs(dir.path(), dir.path());
            Self {
                port,
                _dir: dir,
                paths,
            }
        }

        fn client(&self, timeout: Duration) -> DaemonClient {
            let endpoint = Endpoint::Tcp(TcpEndpoint {
                port: self.port,
                token: "t".into(),
            });
            DaemonClient::new(endpoint, self.paths.clone()).with_timeout(timeout)
        }
    }

    #[test]
    fn a_daemon_that_does_not_answer_times_out() {
        let daemon = FakeDaemon::start(&["auth"], None);
        let client = daemon.client(Duration::from_millis(300));
        let started = Instant::now();
        let err = client.call("version", Value::Null).unwrap_err();
        assert_eq!(err.code, codes::TIMEOUT, "{err:?}");
        assert!(started.elapsed() < Duration::from_secs(5));

        // `wait` may take its own timeout before the answer comes.
        let started = Instant::now();
        let err = client
            .call("wait", json!({"id": 1, "timeout_secs": 1}))
            .unwrap_err();
        assert_eq!(err.code, codes::TIMEOUT);
        assert!(started.elapsed() >= Duration::from_secs(1));

        // So does the default client, after REQUEST_TIMEOUT, not forever.
        assert_eq!(
            crate::daemon::client::REQUEST_TIMEOUT,
            Duration::from_secs(10)
        );
    }

    #[test]
    fn a_folder_outside_the_daemons_one_is_explained() {
        let root = tempfile::tempdir().unwrap();
        let dl = root.path().join("dl");
        std::fs::create_dir_all(dl.join("isos")).unwrap();
        assert!(!is_outside(&dl, &dl));
        assert!(!is_outside(&dl.join("isos"), &dl));
        assert!(!is_outside(&dl.join("new/sub"), &dl));
        assert!(is_outside(root.path(), &dl));
        assert!(is_outside(&dl.join("../elsewhere"), &dl));
        assert!(!is_outside(&dl.join("isos/../new"), &dl));
        // A link into the folder counts as inside.
        #[cfg(unix)]
        {
            let link = root.path().join("link");
            std::os::unix::fs::symlink(&dl, &link).unwrap();
            assert!(!is_outside(&link.join("isos"), &dl));
        }
        let text = folder_refused(&dl, "path not allowed");
        assert!(
            text.starts_with("KGet's daemon only saves inside "),
            "{text}"
        );
        assert!(text.contains("--allow-outside-download-dir"));
    }

    #[test]
    fn the_event_stream_has_no_timeout() {
        let quiet = Duration::from_millis(900);
        let daemon = FakeDaemon::start(&["auth", "subscribe"], Some(quiet));
        let client = daemon.client(Duration::from_millis(200));
        let events = client.events(&SubscribeParams::default()).unwrap();
        // Quiet for longer than the request timeout, then an event.
        let event = events.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(event["type"], "removed");
    }

    #[test]
    fn a_frozen_daemon_is_a_lost_one() {
        // Answers the connection set-up, then nothing.
        let daemon = FakeDaemon::start(&["auth", "subscribe", "version"], None);
        let source = DaemonSource::with_client(daemon.client(Duration::from_millis(300))).unwrap();
        assert!(source.is_connected());
        let started = Instant::now();
        assert!(source.bandwidth().is_err());
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(!source.is_connected());

        // The GUI worker then runs downloads in its own process.
        let source = DaemonSource::with_client(daemon.client(Duration::from_millis(300))).unwrap();
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let (msg_tx, msg_rx) = std::sync::mpsc::channel();
        let _worker = crate::app::spawn_download_worker_with_source(
            Box::new(source),
            Config::default(),
            cmd_rx,
            msg_tx,
        );
        cmd_tx
            .send(crate::app::DownloadCommand::SetMetered { on: true })
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match msg_rx
                .recv_timeout(left)
                .expect("the worker falls back to local")
            {
                crate::app::WorkerToGuiMessage::Backend { daemon: false, .. } => break,
                _ => continue,
            }
        }
    }

    fn local() -> LocalSource {
        let mut config = Config::default();
        config.bandwidth.metered.limit = Some(1234);
        LocalSource::new(JobManager::with_concurrency(config, 1))
    }

    #[test]
    fn a_local_job_scheduled_later_waits_in_the_queue() {
        let source = local();
        let later = source.manager().now() + 3600;
        let job = DownloadJob::new("http://127.0.0.1:9/never.bin");
        let id = source.submit_at(job, Some(later)).unwrap();
        let info = source.get(id).unwrap();
        assert_eq!(info.state, DownloadState::Queued);
        assert_eq!(info.scheduled_at, Some(later));
        assert!(info.is_waiting_for_schedule(source.manager().now()));
        source.cancel(id).unwrap();
    }

    #[test]
    fn local_metered_mode_uses_the_configured_limit_and_turns_off() {
        let source = local();
        let on = source.set_metered(true).unwrap();
        assert!(on.metered.on);
        assert_eq!(on.metered.limit, 1234);
        assert_eq!(source.bandwidth().unwrap(), on);
        let off = source.set_metered(false).unwrap();
        assert!(!off.metered.on);
        assert!(!source.is_daemon());
        assert!(source.is_connected());
    }
}
