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
use crate::daemon::protocol::{SubmitParams, SubscribeParams};
use crate::jobs::{BandwidthStatus, JobEvent, JobId, JobInfo, JobManager};
use crate::queue::{DownloadHistory, HistoryEntry, HistoryQuery};
use crate::runner::DownloadJob;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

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

    /// The jobs run in the background daemon and outlive the frontend.
    fn is_daemon(&self) -> bool {
        false
    }

    /// False once the source can no longer deliver events (the daemon
    /// stopped). Known after a [`poll_events`](Self::poll_events) call.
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
    connected: bool,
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
        let label = match version.get("download_dir").and_then(|d| d.as_str()) {
            Some(dir) => format!("daemon, {dir}"),
            None => "daemon".to_string(),
        };
        Ok(Self {
            client,
            events,
            label,
            connected: true,
        })
    }

    fn action(&self, method: &str, id: JobId) -> Result<(), String> {
        self.client
            .call(method, serde_json::json!({ "id": id }))
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    fn throttle(&self, method: &str, params: serde_json::Value) -> Result<BandwidthStatus, String> {
        let status = self
            .client
            .call(method, params)
            .map_err(|e| crate::daemon::protocol::explain_old_daemon(e).to_string())?;
        serde_json::from_value(status)
            .map_err(|e| format!("Unexpected answer from the daemon: {e}"))
    }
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
        let info = self
            .client
            .submit(&params)
            .map_err(|e| crate::daemon::protocol::explain_old_daemon(e).to_string())?;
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
            .unwrap_or_default()
            .into_iter()
            .filter_map(|v| serde_json::from_value(v).ok())
            .collect()
    }

    fn get(&self, id: JobId) -> Option<JobInfo> {
        let info = self.client.get(id).ok()?;
        serde_json::from_value(info).ok()
    }

    fn poll_events(&mut self) -> Vec<JobEvent> {
        let mut events = Vec::new();
        loop {
            match self.events.try_recv() {
                Ok(v) => events.extend(serde_json::from_value(v).ok()),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.connected = false;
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

    fn is_daemon(&self) -> bool {
        true
    }

    fn is_connected(&self) -> bool {
        self.connected
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::DownloadState;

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
