//! The daemon's methods, independent of the transport.
//!
//! [`Service`] wraps a [`JobManager`] with input validation, path policy,
//! redaction and (optionally) the persistent queue. The daemon serves it over
//! its socket; `kget mcp` uses it directly when no daemon is running. Both
//! implement [`Backend`], so frontends do not care which one they talk to.

use super::paths::PathPolicy;
use super::protocol::{
    self, HistoryParams, IdParams, ListParams, RepeatParams, RpcError, SubmitParams,
    SubscribeParams, ThrottleParams, WaitParams, codes, parse_params, redact_info,
};
use super::store::JobStore;
use super::when_done::{Step, WhenDoneCell};
use super::{Logger, PROTOCOL_VERSION};
use crate::bandwidth::MeteredState;
use crate::dedupe::DuplicatePolicy;
use crate::jobs::{DownloadState, JobError, JobEvent, JobId, JobInfo, JobManager};
use crate::protocol::Protocol;
use crate::queue::{DownloadHistory, HistoryEntry, redact_url};
use crate::runner::{self, DownloadJob};
use crate::utils;
use crate::when_done::{LastRun, WhenDone, WhenDoneAction};
use crate::ytdlp::VideoQuality;
use crate::{OverwritePolicy, events::JsonEvent};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

/// Longest URL accepted by `submit`.
const MAX_URL_LEN: usize = 8192;
/// Most extra headers per job.
const MAX_HEADERS: usize = 64;

/// Something that answers daemon methods: the in-process [`Service`] or a
/// [`DaemonClient`](super::client::DaemonClient).
pub trait Backend: Send + Sync {
    /// Call `method` (see [`protocol`](super::protocol)) with JSON `params`.
    fn call(&self, method: &str, params: Value) -> Result<Value, RpcError>;

    /// Receive [`JobEvent`]s (as JSON) matching `params` until the receiver
    /// is dropped.
    fn subscribe(&self, params: SubscribeParams) -> Result<Receiver<Value>, RpcError>;

    /// `"daemon"` or `"in-process"`.
    fn mode(&self) -> &'static str;
}

/// Daemon methods over a [`JobManager`]. Cheap to clone.
#[derive(Clone)]
pub struct Service {
    inner: Arc<ServiceInner>,
}

struct ServiceInner {
    manager: JobManager,
    policy: PathPolicy,
    store: Option<Arc<Mutex<JobStore>>>,
    logger: Arc<Logger>,
    started_at: u64,
    transport: Mutex<String>,
    shutdown: Arc<AtomicBool>,
    /// Serializes `submit` so two jobs never reserve the same file name
    ///
    /// For a path that many queued jobs share, the last number given to it.
    submit_lock: Mutex<HashMap<PathBuf, u32>>,
    /// The configuration came from `config.json`, so `config.reload` may
    /// reread it. Off for a configuration handed in by an embedder.
    config_reload: AtomicBool,
    /// What to do when the queue finishes (`when_done.*`)
    when_done: WhenDoneCell,
}

impl std::fmt::Debug for Service {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Service")
            .field("manager", &self.inner.manager)
            .field("policy", &self.inner.policy)
            .finish()
    }
}

impl Service {
    /// A service over `manager`, writing only where `policy` allows.
    pub fn new(manager: JobManager, policy: PathPolicy) -> Self {
        Self::build(manager, policy, None, Arc::new(Logger::disabled()))
    }

    /// Like [`new`](Self::new), saving jobs in `store` and logging to `logger`.
    pub fn with_store(
        manager: JobManager,
        policy: PathPolicy,
        store: JobStore,
        logger: Arc<Logger>,
    ) -> Self {
        Self::build(manager, policy, Some(Arc::new(Mutex::new(store))), logger)
    }

    fn build(
        manager: JobManager,
        policy: PathPolicy,
        store: Option<Arc<Mutex<JobStore>>>,
        logger: Arc<Logger>,
    ) -> Self {
        Self {
            inner: Arc::new(ServiceInner {
                manager,
                policy,
                store,
                logger,
                started_at: super::unix_now(),
                transport: Mutex::new("in-process".into()),
                shutdown: Arc::new(AtomicBool::new(false)),
                submit_lock: Mutex::default(),
                config_reload: AtomicBool::new(false),
                when_done: WhenDoneCell::default(),
            }),
        }
    }

    /// Let `config.reload` replace the configuration with `config.json`.
    /// Only for a manager whose configuration was read from that file: a
    /// service is built with reload refused, so a client of the socket
    /// cannot swap a configuration an embedder handed in.
    pub fn allow_config_reload(&self) {
        self.inner.config_reload.store(true, Ordering::Relaxed);
    }

    /// The job manager.
    pub fn manager(&self) -> &JobManager {
        &self.inner.manager
    }

    /// Where clients may write.
    pub fn policy(&self) -> &PathPolicy {
        &self.inner.policy
    }

    /// Set to `true` by the `shutdown` method.
    pub fn shutdown_flag(&self) -> Arc<AtomicBool> {
        self.inner.shutdown.clone()
    }

    /// Transport name reported by `version`.
    pub fn set_transport(&self, name: &str) {
        *self
            .inner
            .transport
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = name.to_string();
    }

    pub(crate) fn logger(&self) -> &Logger {
        &self.inner.logger
    }

    /// The when-done state (see [`crate::when_done`]).
    pub fn when_done(&self) -> &WhenDoneCell {
        &self.inner.when_done
    }

    /// Restore metered mode and the jobs saved in the store into the
    /// manager. Returns how many jobs were restored.
    pub fn restore_saved(&self) -> usize {
        let Some(store) = &self.inner.store else {
            return 0;
        };
        let (saved, metered, when_done) = {
            let store = store.lock().unwrap_or_else(|e| e.into_inner());
            let _ = store.prune_finished(super::store::MAX_FINISHED);
            let metered = store
                .setting(super::store::METERED_SETTING)
                .ok()
                .flatten()
                .and_then(|v| serde_json::from_str::<MeteredState>(&v).ok());
            let when_done = store
                .setting(super::when_done::SETTING)
                .ok()
                .flatten()
                .and_then(|v| serde_json::from_str::<WhenDone>(&v).ok());
            (store.load_marked().unwrap_or_default(), metered, when_done)
        };
        if let Some(setting) = when_done.filter(|w| w.action != WhenDoneAction::Off)
            && self.inner.when_done.set(setting).is_ok()
        {
            self.logger().info(&format!(
                "when the queue finishes: {}",
                self.inner.when_done.setting().describe()
            ));
        }
        // Before the jobs, so none starts unthrottled in between.
        if let Some(state) = metered.filter(|m| m.on) {
            self.inner.manager.set_metered(state);
            self.logger()
                .info(&format!("metered mode is on ({})", state.mode.as_str()));
        }
        let mut n = 0;
        for job in saved {
            let id = job.0.id;
            let state = job.0.state;
            if self.inner.manager.restore_saved(job) {
                n += 1;
                self.logger()
                    .info(&format!("restored job {id} (was {state})"));
            }
        }
        n
    }

    /// Mirror every state change into the store until the handle is stopped.
    pub fn start_persistence(&self) -> Option<PersistHandle> {
        let store = self.inner.store.clone()?;
        // Not an owner of the store: the manager outlives the service, and the
        // database is only joined with its write-ahead file, which may hold a
        // secret of a link, when its last owner lets go.
        let (jobs, logger) = (Arc::downgrade(&store), self.inner.logger.clone());
        self.inner.manager.set_saver(Arc::new(move |job| {
            let Some(jobs) = jobs.upgrade() else {
                return;
            };
            // The job is read under this lock, as below: a newer state is
            // never replaced by an older one.
            let store = crate::guard::lock(&jobs);
            if let Some((info, partial)) = job()
                && let Err(e) = store.save_marked(&info, &partial)
            {
                logger.warn(&format!("cannot save job {}: {e}", info.id));
            }
        }));
        let rx = self.inner.manager.subscribe();
        let stop = Arc::new(AtomicBool::new(false));
        let manager = self.inner.manager.clone();
        let logger = self.inner.logger.clone();
        let flag = stop.clone();
        let thread = std::thread::Builder::new()
            .name("kget-daemon-persist".into())
            .spawn(move || {
                let mut upkeep = Upkeep::default();
                while !flag.load(Ordering::SeqCst) {
                    let event = match rx.recv_timeout(Duration::from_millis(200)) {
                        Ok(ev) => {
                            upkeep.event();
                            ev
                        }
                        Err(RecvTimeoutError::Timeout) => {
                            // The events stopped: once, not after each one.
                            let failed = crate::guard::catch(|| {
                                upkeep.rest(&crate::guard::lock(&store), &manager)
                            });
                            if failed.unwrap_or(false) {
                                // Once for each failure, not for each pause.
                                logger.warn(
                                    "the upkeep of jobs.db failed; \
                                     it is tried again after the next change, and on stop",
                                );
                            }
                            continue;
                        }
                        Err(RecvTimeoutError::Disconnected) => break,
                    };
                    // A panic while logging or saving one event is logged and
                    // skipped; persistence carries on with the next one.
                    let logged = crate::guard::catch(|| log_event(&logger, &event));
                    if logged.is_err() {
                        // Not the panic's message: it can quote a URL.
                        logger.warn(&format!("logging job {} panicked", event.id()));
                    }
                    let result = crate::guard::catch(|| {
                        mirror(&crate::guard::lock(&store), &manager, &event)
                    });
                    match result {
                        Ok(Ok(())) => {}
                        Ok(Err(e)) => {
                            logger.warn(&format!("cannot save job {}: {e}", event.id()));
                        }
                        Err(msg) => {
                            logger.warn(&format!("saving job {} panicked: {msg}", event.id()));
                        }
                    }
                }
            })
            .ok()?;
        Some(PersistHandle { stop, thread })
    }

    /// Save every job as it should be restored: jobs in `active` (queued or
    /// running before shutdown) that are now paused are saved as queued.
    pub fn save_for_restart(&self, active: &HashSet<JobId>) {
        let Some(store) = &self.inner.store else {
            return;
        };
        let store = store.lock().unwrap_or_else(|e| e.into_inner());
        for (mut info, partial) in self.inner.manager.saved_all() {
            let interrupted = !info.state.is_finished() || info.state == DownloadState::Paused;
            if active.contains(&info.id) && interrupted {
                info.state = DownloadState::Queued;
            }
            if let Err(e) = store.save_marked(&info, &partial) {
                self.logger()
                    .warn(&format!("cannot save job {}: {e}", info.id));
            }
        }
        let _ = store.tidy();
    }

    /// Answer one method call.
    pub fn handle(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        let m = &self.inner.manager;
        match method {
            "version" => Ok(self.version()),
            "submit" => {
                let params: SubmitParams = parse_params(params)?;
                let at = params.scheduled_at;
                self.check_schedule(at)?;
                let (id, url) = {
                    // Until the new job is in the list, no other may choose
                    // its name.
                    let mut numbers = crate::guard::lock(&self.inner.submit_lock);
                    let job = self.build_job_with(params, &mut numbers)?;
                    #[cfg(test)]
                    tests::hold_submit(&job);
                    let url = redact_url(&job.url);
                    (m.submit_scheduled(job, at), url)
                };
                match at {
                    Some(at) => self
                        .logger()
                        .info(&format!("submit job {id} scheduled at {at}: {url}")),
                    None => self.logger().info(&format!("submit job {id}: {url}")),
                }
                self.snapshot(id)
            }
            "list" => {
                let p: ListParams = parse_params(params)?;
                let mut jobs: Vec<Value> = m
                    .list()
                    .iter()
                    .filter(|j| p.states.is_empty() || p.states.contains(&j.state))
                    .map(redact_info)
                    .collect();
                if let Some(limit) = p.limit {
                    let skip = jobs.len().saturating_sub(limit);
                    jobs.drain(..skip);
                }
                Ok(json!({ "jobs": jobs }))
            }
            "get" => {
                let p: IdParams = parse_params_required(params)?;
                self.snapshot(p.id)
            }
            "wait" => {
                let p: WaitParams = parse_params_required(params)?;
                let secs = p.timeout_secs.unwrap_or(60).min(3600);
                if m.get(p.id).is_none() {
                    return Err(crate::jobs::JobError::NotFound(p.id).into());
                }
                let finished = m.wait(p.id, Some(Duration::from_secs(secs))).is_some();
                Ok(json!({ "finished": finished, "job": self.snapshot(p.id)? }))
            }
            "cancel" | "pause" | "resume" => {
                let p: IdParams = parse_params_required(params)?;
                match method {
                    "cancel" => m.cancel(p.id)?,
                    "pause" => m.pause(p.id)?,
                    _ => m.resume(p.id)?,
                }
                self.logger().info(&format!("{method} job {}", p.id));
                self.snapshot(p.id)
            }
            "remove" => {
                let p: IdParams = parse_params_required(params)?;
                let info = m.remove(p.id)?;
                self.logger().info(&format!("remove job {}", p.id));
                Ok(redact_info(&info))
            }
            "repeat" => {
                let p: RepeatParams = parse_params_required(params)?;
                let id = self.repeat(&p)?;
                self.logger()
                    .info(&format!("repeat job {} as job {id}", p.id));
                self.snapshot(id)
            }
            "history.query" => {
                let p: HistoryParams = parse_params(params)?;
                let query = p
                    .filter()
                    .query()
                    .map_err(|e| RpcError::invalid_params(e.to_string()))?;
                let entries: Vec<_> = DownloadHistory::query(&query)
                    .map_err(RpcError::internal)?
                    .into_iter()
                    .map(HistoryEntry::redacted)
                    .collect();
                let total = DownloadHistory::count(&query).map_err(RpcError::internal)?;
                Ok(json!({ "entries": entries, "total": total }))
            }
            "config.get" => Ok(self.config_json()),
            "config.reload" => self.reload_config(),
            "throttle.get" => Ok(self.throttle_json()),
            "throttle.set" => {
                let p: ThrottleParams = parse_params_required(params)?;
                self.set_throttle(p)?;
                Ok(self.throttle_json())
            }
            "when_done.get" => Ok(self.when_done_json(None)),
            "when_done.set" => {
                let p: WhenDone = parse_params_required(params)?;
                self.inner
                    .when_done
                    .set(p)
                    .map_err(RpcError::invalid_params)?;
                self.save_when_done()?;
                let setting = self.inner.when_done.setting();
                self.logger().info(&format!(
                    "when the queue finishes: {}",
                    log_setting(&setting)
                ));
                Ok(self.when_done_json(None))
            }
            "when_done.cancel" => {
                let cancelled = self.inner.when_done.cancel();
                if cancelled {
                    self.logger()
                        .info("when-done countdown cancelled by a client");
                }
                Ok(self.when_done_json(Some(cancelled)))
            }
            "shutdown" => {
                self.logger().info("shutdown requested by a client");
                self.inner.shutdown.store(true, Ordering::SeqCst);
                Ok(json!({ "ok": true }))
            }
            "subscribe" | "unsubscribe" | "auth" => Err(RpcError::new(
                codes::INVALID_REQUEST,
                format!("'{method}' is only available on a daemon connection"),
            )),
            other => Err(RpcError::method_not_found(other)),
        }
    }

    fn when_done_json(&self, cancelled: Option<bool>) -> Value {
        let mut status = self.inner.when_done.status();
        status.cancelled = cancelled;
        serde_json::to_value(status).unwrap_or(Value::Null)
    }

    /// Save the when-done setting for the next start.
    fn save_when_done(&self) -> Result<(), RpcError> {
        if let Some(store) = &self.inner.store {
            let json = serde_json::to_string(&self.inner.when_done.setting())
                .map_err(RpcError::internal)?;
            crate::guard::lock(store)
                .set_setting(super::when_done::SETTING, &json)
                .map_err(RpcError::internal)?;
        }
        Ok(())
    }

    /// The queue has finished: no job is queued (scheduled ones included),
    /// running, verifying or paused.
    pub fn queue_idle(&self) -> bool {
        self.inner.manager.all_states(|state| {
            matches!(
                state,
                DownloadState::Completed | DownloadState::Failed | DownloadState::Cancelled
            )
        })
    }

    /// Watch the queue and fire the when-done action until the handle is
    /// stopped (see [`crate::when_done`]).
    pub fn start_when_done(&self) -> Option<PersistHandle> {
        let rx = self.inner.manager.subscribe();
        // Paused jobs, so that removing the last one (`remove` accepts a
        // paused job and only sends `Removed`) also ends the queue. Removing
        // a job that had already finished does not count.
        let mut paused: HashSet<JobId> = self
            .inner
            .manager
            .list()
            .into_iter()
            .filter(|j| j.state == DownloadState::Paused)
            .map(|j| j.id)
            .collect();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let service = self.clone();
        let thread = std::thread::Builder::new()
            .name("kget-daemon-when-done".into())
            .spawn(move || {
                while !flag.load(Ordering::SeqCst) {
                    let finished = match rx.recv_timeout(Duration::from_millis(250)) {
                        Ok(JobEvent::State { id, state, .. }) => {
                            if state == DownloadState::Paused {
                                paused.insert(id);
                            } else {
                                paused.remove(&id);
                            }
                            matches!(
                                state,
                                DownloadState::Completed
                                    | DownloadState::Failed
                                    | DownloadState::Cancelled
                            )
                        }
                        Ok(JobEvent::Removed { id }) => paused.remove(&id),
                        Ok(_) | Err(RecvTimeoutError::Timeout) => false,
                        Err(RecvTimeoutError::Disconnected) => break,
                    };
                    let cell = &service.inner.when_done;
                    let now = super::unix_now();
                    if finished && let Some(step) = cell.on_finished(service.queue_idle(), now) {
                        service.when_done_step(step);
                    }
                    if cell.has_pending()
                        && let Some(step) = cell.on_tick(service.queue_idle(), now)
                    {
                        service.when_done_step(step);
                    }
                }
            })
            .ok()?;
        Some(PersistHandle { stop, thread })
    }

    /// Carry out a when-done step: log it, save the setting, and start the
    /// command or the shutdown on its own thread.
    fn when_done_step(&self, step: Step) {
        let log = self.logger();
        // The setting may have been used up (once) or re-armed.
        if let Err(e) = self.save_when_done() {
            log.warn(&format!("cannot save the when-done setting: {e}"));
        }
        let (what, setting) = match step {
            Step::Countdown(p) => {
                log.warn(&format!(
                    "the queue has finished: {} in {} s; `kget queue when-done cancel` stops it",
                    if p.action == WhenDoneAction::Sleep {
                        "sleep"
                    } else {
                        "shutting down"
                    },
                    p.at.saturating_sub(super::unix_now())
                ));
                return;
            }
            Step::Aborted(action) => {
                log.info(&format!(
                    "a download started again: no {}; when-done stays armed",
                    action.as_str()
                ));
                return;
            }
            Step::Run(setting) => {
                log.info(&format!(
                    "the queue has finished: running {}",
                    log_setting(&setting)
                ));
                (WhenDoneAction::Command, Some(setting))
            }
            Step::Power(action) => {
                log.warn(&format!("the queue has finished: {} now", action.as_str()));
                (action, None)
            }
        };
        let service = self.clone();
        let started = std::thread::Builder::new()
            .name("kget-when-done-action".into())
            .spawn(move || {
                let result = match &setting {
                    Some(setting) => crate::when_done::run_command(setting),
                    None => crate::when_done::power(what),
                };
                // A refusal (no permission, tests) goes to daemon.log, never
                // silently.
                match &result {
                    Ok(msg) => service
                        .logger()
                        .info(&format!("when-done {}: {msg}", what.as_str())),
                    Err(msg) => service
                        .logger()
                        .error(&format!("when-done {} failed: {msg}", what.as_str())),
                }
                let (ok, message) = match result {
                    Ok(m) => (true, m),
                    Err(m) => (false, m),
                };
                service.inner.when_done.record(LastRun {
                    action: what,
                    at: super::unix_now(),
                    ok,
                    message,
                });
            });
        if let Err(e) = started {
            log.error(&format!("cannot start the when-done action: {e}"));
        }
    }

    fn snapshot(&self, id: JobId) -> Result<Value, RpcError> {
        self.inner
            .manager
            .get(id)
            .map(|info| redact_info(&info))
            .ok_or_else(|| crate::jobs::JobError::NotFound(id).into())
    }

    fn version(&self) -> Value {
        json!({
            "protocol": PROTOCOL_VERSION,
            "kget": env!("CARGO_PKG_VERSION"),
            "pid": std::process::id(),
            "started_at": self.inner.started_at,
            "transport": *self.inner.transport.lock().unwrap_or_else(|e| e.into_inner()),
            "download_dir": self.inner.policy.root(),
            "allow_outside_download_dir": self.inner.policy.allows_outside(),
            // Without it, a torrent goes to the system's torrent app.
            "torrent_native": cfg!(feature = "torrent-native"),
            "methods": protocol::METHODS,
        })
    }

    fn throttle_json(&self) -> Value {
        serde_json::to_value(self.inner.manager.bandwidth_status()).unwrap_or(Value::Null)
    }

    /// Switch metered mode and save it for the next start.
    fn set_throttle(&self, p: ThrottleParams) -> Result<(), RpcError> {
        let config = self.inner.manager.config().bandwidth.metered;
        let state = if p.on {
            let mut s = MeteredState::on(&config);
            if let Some(mode) = p.mode {
                s.mode = mode;
            }
            if let Some(limit) = p.limit {
                if limit == 0 {
                    return Err(RpcError::invalid_params(
                        "limit must be greater than 0; use mode 'pause' to stop the queue",
                    ));
                }
                s.limit = limit;
            }
            s
        } else {
            MeteredState::default()
        };
        self.inner.manager.set_metered(state);
        self.logger().info(&format!(
            "metered mode {}",
            if state.on { state.mode.as_str() } else { "off" }
        ));
        if let Some(store) = &self.inner.store {
            let json = serde_json::to_string(&state).map_err(RpcError::internal)?;
            crate::guard::lock(store)
                .set_setting(super::store::METERED_SETTING, &json)
                .map_err(RpcError::internal)?;
        }
        Ok(())
    }

    /// `config.reload`: reread `config.json` and use it for jobs started from
    /// now on (rules, tags, bandwidth and the profile timer through
    /// [`JobManager::set_config`]); running jobs go on. The `daemon` section
    /// (download directory, writes outside it, concurrency) stays as the
    /// daemon started, with its command-line overrides: it decides the path
    /// policy, which does not change while running. A file that cannot be
    /// read or parsed changes nothing. Refused unless
    /// [`allow_config_reload`](Self::allow_config_reload) was called.
    fn reload_config(&self) -> Result<Value, RpcError> {
        if !self.inner.config_reload.load(Ordering::Relaxed) {
            return Err(RpcError::new(
                codes::INVALID_STATE,
                "This daemon was started with an explicit configuration, not config.json; \
                 it does not reload config.json",
            ));
        }
        let mut fresh = crate::config::Config::load_strict().map_err(|e| {
            RpcError::new(
                codes::INVALID_STATE,
                format!("{e}; the daemon keeps its current configuration"),
            )
        })?;
        fresh.daemon = self.inner.manager.config().daemon;
        let rules = fresh.rules.len();
        self.inner.manager.set_config(fresh);
        self.logger()
            .info(&format!("config.json reloaded ({rules} rule(s))"));
        Ok(self.config_json())
    }

    fn config_json(&self) -> Value {
        let mut config = self.inner.manager.config();
        config.proxy.password = None;
        config.proxy.url = config.proxy.url.as_deref().map(redact_url);
        json!({
            "config": config,
            "download_dir": self.inner.policy.root(),
            "allow_outside_download_dir": self.inner.policy.allows_outside(),
            "max_concurrent": self.inner.manager.max_concurrent(),
            // Wins over `config.ytdlp_path` for as long as this process lives.
            "ytdlp_path_env": std::env::var(crate::ytdlp::YTDLP_PATH_ENV)
                .ok()
                .filter(|p| !p.is_empty()),
        })
    }

    /// Validate `params` and turn them into a job writing inside the policy.
    pub fn build_job(&self, p: SubmitParams) -> Result<DownloadJob, RpcError> {
        self.build_job_with(p, &mut crate::guard::lock(&self.inner.submit_lock))
    }

    /// [`build_job`](Self::build_job) for a caller that holds
    /// `ServiceInner::submit_lock` (`numbers`).
    fn build_job_with(
        &self,
        p: SubmitParams,
        numbers: &mut HashMap<PathBuf, u32>,
    ) -> Result<DownloadJob, RpcError> {
        let url = p.url.trim().to_string();
        validate_source(&url)?;
        let lost = crate::privacy::link_secret_removed;
        if lost(&url) || p.checksum_url.as_deref().is_some_and(lost) {
            return Err(RpcError::link_secret_removed());
        }
        let mut job = DownloadJob::new(url);
        job.protocol = p.protocol;
        job.advanced = p.advanced;
        job.sha256 = p.sha256.map(|s| s.trim().to_ascii_lowercase());
        if let Some(h) = &job.sha256
            && (h.len() != 64 || !h.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(RpcError::invalid_params(
                "sha256 must be 64 hexadecimal characters",
            ));
        }
        job.checksum = match p.checksum.as_deref() {
            Some(spec) => Some(
                runner::parse_checksum_spec(spec)
                    .map_err(|e| RpcError::invalid_params(e.to_string()))?,
            ),
            None => None,
        };
        if let Some(u) = &p.checksum_url {
            let ok = url::Url::parse(u)
                .map(|u| matches!(u.scheme(), "http" | "https"))
                .unwrap_or(false);
            if !ok {
                return Err(RpcError::invalid_params(
                    "checksum_url must be an http(s) URL",
                ));
            }
        }
        job.checksum_url = p.checksum_url;
        job.headers = validate_headers(p.headers)?;
        if let Some(q) = p.quality.as_deref() {
            job.quality = VideoQuality::parse(q);
        }
        job.resume = p.resume;
        job.retries = p.retries.unwrap_or(job.retries).clamp(1, 20);
        job.timeout = p.timeout.unwrap_or(job.timeout).min(3600);
        job.extract = p.extract;
        job.include = p.include;
        job.exclude = p.exclude;
        job.revision = p.revision.map(|r| r.trim().to_string());
        if job
            .revision
            .as_deref()
            .is_some_and(|r| r.is_empty() || r.chars().any(char::is_control))
        {
            return Err(RpcError::invalid_params("invalid revision"));
        }
        job.hf_cache = p.hf_cache;
        job.tags = crate::rules::normalise_tags(p.tags.iter().map(String::as_str))
            .map_err(|e| RpcError::invalid_params(e.to_string()))?;
        job.organize = p.organize;
        job.duplicates = p.duplicates;
        job.dedupe = p.dedupe;
        job.auto_referer = p.auto_referer;
        if let Some(spec) = p.select.as_deref() {
            job.torrent
                .select
                .add_spec(spec)
                .map_err(RpcError::invalid_params)?;
        }
        job.torrent.select.globs = p.select_glob;
        if let Some(r) = p.seed_ratio {
            if !r.is_finite() || r <= 0.0 {
                return Err(RpcError::invalid_params(
                    "seed_ratio must be greater than 0",
                ));
            }
            job.torrent.seed_ratio = Some(r);
        }
        job.torrent.seed_time_secs = p.seed_time_secs;
        job.torrent_stall_timeout_secs = p.torrent_stall_timeout_secs;

        let policy = &self.inner.policy;
        let proto = job.protocol();
        // Ollama models (without `dir`) and the hub cache go where those
        // tools look for them, outside the download directory.
        let tool_dir = (proto == Protocol::Ollama && p.dir.is_none())
            || (proto == Protocol::HuggingFace && job.hf_cache);
        if tool_dir {
            if !policy.allows_outside() {
                return Err(RpcError::new(
                    codes::PATH_NOT_ALLOWED,
                    if proto == Protocol::Ollama {
                        "ollama:// installs into the Ollama models directory, outside the download directory; pass dir to save plain files, or start the daemon with --allow-outside-download-dir"
                    } else {
                        "hf_cache writes into the Hugging Face cache, outside the download directory; start the daemon with --allow-outside-download-dir"
                    },
                ));
            }
            if p.dir.is_some() || p.filename.is_some() {
                return Err(RpcError::invalid_params(
                    "dir and filename cannot be combined with hf_cache",
                ));
            }
            job.overwrite = OverwritePolicy::Overwrite;
            return Ok(job);
        }
        let dir = policy.resolve_dir(p.dir.as_deref())?;
        std::fs::create_dir_all(&dir)
            .map_err(|e| RpcError::internal(format!("Cannot create {}: {e}", dir.display())))?;
        let dir_str = dir.to_string_lossy().into_owned();
        let overwrite = p.overwrite.unwrap_or(OverwritePolicy::Rename);
        // Smart rules pick a folder inside `dir` (default: the download
        // directory; rendered rule folders are relative and can never escape
        // it) unless the client named the file, or gave `dir` without asking
        // for `organize` explicitly (an explicit destination wins, as in the CLI).
        let organize = p.filename.is_none()
            && (p.dir.is_none() || job.organize == Some(true))
            && crate::organize::organizing(&job, &self.inner.manager.config());
        if organize {
            if overwrite == OverwritePolicy::Rename
                && !job.resume
                && matches!(
                    proto,
                    Protocol::Http | Protocol::Ftp | Protocol::Sftp | Protocol::WebDav
                )
                && let Some(path) = self.organized_free_path(&job, &dir, numbers)?
            {
                job.output = Some(path.to_string_lossy().into_owned());
                job.overwrite = OverwritePolicy::Overwrite;
                return Ok(job);
            }
            job.base_dir = Some(dir_str);
            job.output = None;
            job.overwrite = overwrite;
            return Ok(job);
        }
        match proto {
            Protocol::Http | Protocol::Ftp | Protocol::Sftp | Protocol::WebDav => {
                let name = match p.filename.as_deref() {
                    Some(n) => n.trim().to_string(),
                    None => utils::get_filename_from_url_or_default(&job.url, "download"),
                };
                let mut path = policy.resolve_file(Some(&dir_str), &name)?;
                if overwrite == OverwritePolicy::Rename && !job.resume {
                    // Pick the free name now, so the job resumes into the same
                    // file after a restart.
                    path = self.numbered(dir.join(&name), &job.url, None, numbers);
                    job.overwrite = OverwritePolicy::Overwrite;
                } else {
                    job.overwrite = overwrite;
                }
                job.output = Some(path.to_string_lossy().into_owned());
            }
            Protocol::Torrent
            | Protocol::Metalink
            | Protocol::Video
            | Protocol::HuggingFace
            | Protocol::Ollama => {
                if p.filename.is_some() {
                    return Err(RpcError::invalid_params(
                        "filename is not supported for torrents, Metalink, video and model downloads; use dir",
                    ));
                }
                job.overwrite = match overwrite {
                    OverwritePolicy::Rename => OverwritePolicy::Overwrite,
                    other => other,
                };
                let mut out = dir_str;
                if !out.ends_with(std::path::MAIN_SEPARATOR) {
                    out.push(std::path::MAIN_SEPARATOR);
                }
                job.output = Some(out);
            }
        }
        Ok(job)
    }

    /// Queue a completed job again as a new one; see [`RepeatParams`].
    fn repeat(&self, p: &RepeatParams) -> Result<JobId, RpcError> {
        let m = &self.inner.manager;
        let info = m.get(p.id).ok_or(JobError::NotFound(p.id))?;
        if info.state != DownloadState::Completed {
            return Err(JobError::InvalidState {
                id: p.id,
                state: info.state,
                action: "repeat",
            }
            .into());
        }
        // Until the new job is in the list, no other may choose its name.
        let _guard = self
            .inner
            .submit_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if info.link_secret_removed || info.job.lost_link_secret() {
            return Err(RpcError::link_secret_removed());
        }
        let job = self.repeat_job(&info, p.replace)?;
        Ok(m.submit(job))
    }

    /// The job that downloads what the completed `info` did.
    fn repeat_job(&self, info: &JobInfo, replace: bool) -> Result<DownloadJob, RpcError> {
        let mut job = info.job.clone();
        job.resume = false;
        // Asked for: not skipped or linked because the URL is in the history.
        job.duplicates = Some(DuplicatePolicy::Download);
        job.overwrite = OverwritePolicy::Overwrite;

        // The download directory may have changed since that job ran.
        let policy = &self.inner.policy;
        if job.output.is_none() && job.base_dir.is_none() {
            // Saved in the store of Ollama or Hugging Face.
            if !policy.allows_outside() {
                return Err(RpcError::new(
                    codes::PATH_NOT_ALLOWED,
                    "this model is stored outside the download directory; start the daemon with --allow-outside-download-dir",
                ));
            }
            return Ok(job);
        }
        let saved = info.path.as_deref().map(PathBuf::from);
        if let Some(file) = saved.clone().or_else(|| runner::target_file(&job))
            && runner::target_file(&job).is_some()
        {
            let dir = file.parent().unwrap_or(policy.root()).to_string_lossy();
            let mut name = utils::file_name_or(&file, "download");
            if !replace {
                // Repeating `name (1).ext` gives `name (2).ext`.
                let from_url = utils::get_filename_from_url_or_default(&job.url, "download");
                let (stem, ext) = utils::split_name(&from_url);
                if utils::is_numbered(&name, &stem, &ext) {
                    name = from_url;
                }
            }
            let mut path = policy.resolve_file(Some(&dir), &name)?;
            if !replace {
                let (stem, ext) = utils::split_name(&name);
                path = self.free_path(path, &job.url, &stem, &ext);
            }
            job.output = Some(path.to_string_lossy().into_owned());
            return Ok(job);
        }

        // With smart rules only the saved path tells the folder of the rule.
        let ruled = match (&job.output, &saved) {
            (None, Some(path)) if !replace => path.parent().map(|d| d.to_string_lossy()),
            _ => None,
        };
        let folder = (job.output.as_deref())
            .or(ruled.as_deref())
            .or(job.base_dir.as_deref());
        let folder = policy.resolve_dir(folder)?;
        if !replace {
            let name = match &saved {
                Some(path) if path.is_dir() => utils::file_name_or(path, "download"),
                Some(path) => utils::split_name(&utils::file_name_or(path, "download")).0,
                None if job.url.starts_with("magnet:") => "torrent".into(),
                None => {
                    let name = utils::get_filename_from_url_or_default(&job.url, "download");
                    utils::split_name(&name).0
                }
            };
            let name = utils::sanitize_filename(&name);
            // Beside the folder of an earlier repeat, not inside it.
            let own = utils::file_name_or(&folder, "");
            let parent = match folder.parent() {
                Some(up) if folder != policy.root() && utils::is_numbered(&own, &name, "") => up,
                _ => &folder,
            };
            let dir = parent.to_string_lossy();
            let mut out = self
                .free_path(policy.resolve_file(Some(&dir), &name)?, &job.url, &name, "")
                .to_string_lossy()
                .into_owned();
            out.push(std::path::MAIN_SEPARATOR);
            job.output = Some(out);
        }
        Ok(job)
    }

    /// `path`, or the first `stem (1)ext` beside it that neither exists nor
    /// belongs to a job that keeps it from a new one for `url`.
    fn free_path(&self, path: PathBuf, url: &str, stem: &str, ext: &str) -> PathBuf {
        let taken = |p: &Path| {
            let key = utils::name_key(p);
            let same = |other: &Path| utils::name_key(other) == key;
            self.inner.manager.is_reserved(p, url, same) || p.exists()
        };
        if !taken(&path) {
            return path;
        }
        (1u32..)
            .map(|i| path.with_file_name(format!("{stem} ({i}){ext}")))
            .find(|p| !taken(p))
            .unwrap_or(path)
    }

    /// Reject a `scheduled_at` in the past (beyond the grace) or too far
    /// ahead, measured on the manager's clock.
    fn check_schedule(&self, at: Option<u64>) -> Result<(), RpcError> {
        let Some(at) = at else {
            return Ok(());
        };
        let now = self.inner.manager.now();
        if at.saturating_add(protocol::SCHEDULE_PAST_GRACE_SECS) < now {
            return Err(RpcError::invalid_params(format!(
                "scheduled_at {at} is in the past (now {now}); omit it to start now"
            )));
        }
        if at > now.saturating_add(protocol::SCHEDULE_MAX_AHEAD_SECS) {
            return Err(RpcError::invalid_params(format!(
                "scheduled_at {at} is more than a year ahead; it is in Unix seconds, not milliseconds"
            )));
        }
        Ok(())
    }

    /// A free path for an organized `job` whose file name is also the name of
    /// an unfinished or paused one; `None` when there is no such job.
    ///
    /// The runner picks the rule's folder when the job starts and only sees
    /// finished files, so two jobs with the same name would write to the same
    /// one. The folder comes from the URL alone, as in `kget --batch`.
    fn organized_free_path(
        &self,
        job: &DownloadJob,
        dir: &std::path::Path,
        numbers: &mut HashMap<PathBuf, u32>,
    ) -> Result<Option<PathBuf>, RpcError> {
        let name = utils::get_filename_from_url_or_default(&job.url, "download");
        if !self.inner.manager.has_url_name(&job.url) {
            return Ok(None);
        }
        let folder = crate::organize::batch_dir(&job.url, job, &self.inner.manager.config(), dir);
        let path = self
            .inner
            .policy
            .resolve_file(Some(&folder.to_string_lossy()), &name)?;
        std::fs::create_dir_all(&folder)
            .map_err(|e| RpcError::internal(format!("Cannot create {}: {e}", folder.display())))?;
        // The other job may still be on its way to this name.
        let path_in_folder = folder.join(&name);
        Ok(Some(self.numbered(
            path_in_folder,
            &job.url,
            Some(&path),
            numbers,
        )))
    }

    /// `path`, or the first number beside it that neither exists nor is the
    /// output of a job that keeps it from a new one for `url`, nor `taken`. Names that differ only in
    /// case count as the same: on macOS and Windows they are.
    ///
    /// `numbers` is `ServiceInner::submit_lock`: when thousands of queued jobs
    /// have the same name, the search goes on where the last one ended.
    fn numbered(
        &self,
        path: PathBuf,
        url: &str,
        taken: Option<&Path>,
        numbers: &mut HashMap<PathBuf, u32>,
    ) -> PathBuf {
        /// Up to here it is always the first free one.
        const SHORT: u32 = 100;
        let queued = |p: &Path| self.inner.manager.is_reserved(p, url, |_| true);
        let is_taken = |p: &Path| taken == Some(p) || queued(p) || p.exists();
        if !is_taken(&path) {
            return path;
        }
        let name = utils::file_name_or(&path, "download");
        let (stem, ext) = utils::split_name(&name);
        let number = |i: u32| path.with_file_name(format!("{stem} ({i}){ext}"));
        // Only while that job waits: later the numbers before it may be free.
        let last = numbers.get(&path).copied();
        let from = last.filter(|n| queued(&number(*n))).unwrap_or(1);
        let Some(free) = (from..).find(|i| !is_taken(&number(*i))) else {
            return path;
        };
        if free > SHORT {
            numbers.insert(path.clone(), free);
        } else if last.is_some() {
            numbers.remove(&path);
        }
        number(free)
    }
}

impl Backend for Service {
    fn call(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        self.handle(method, params)
    }

    fn subscribe(&self, params: SubscribeParams) -> Result<Receiver<Value>, RpcError> {
        let rx = self.inner.manager.subscribe();
        let (tx, out) = mpsc::channel();
        std::thread::Builder::new()
            .name("kget-subscriber".into())
            .spawn(move || {
                for event in rx {
                    if !event_matches(&event, &params) {
                        continue;
                    }
                    let Ok(v) = serde_json::to_value(&event) else {
                        continue;
                    };
                    if tx.send(v).is_err() {
                        break;
                    }
                }
            })
            .map_err(RpcError::internal)?;
        Ok(out)
    }

    fn mode(&self) -> &'static str {
        "in-process"
    }
}

/// Handle of the persistence thread.
#[derive(Debug)]
pub struct PersistHandle {
    stop: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

impl PersistHandle {
    /// Stop mirroring state changes and wait for the thread.
    pub fn stop(self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.thread.join();
    }
}

/// The setting for `daemon.log`: the program of a command, not its
/// arguments (they may carry a token).
fn log_setting(setting: &WhenDone) -> String {
    match setting.action {
        WhenDoneAction::Command => format!(
            "command {} ({} argument(s), {})",
            setting.command.first().map(String::as_str).unwrap_or("?"),
            setting.command.len().saturating_sub(1),
            if setting.always { "always" } else { "once" }
        ),
        _ => setting.describe(),
    }
}

/// Whether `event` passes the `subscribe` filter.
pub fn event_matches(event: &JobEvent, params: &SubscribeParams) -> bool {
    if !params.ids.is_empty() && !params.ids.contains(&event.id()) {
        return false;
    }
    if !params.progress
        && let JobEvent::Download { event, .. } = event
    {
        return !matches!(
            event,
            JsonEvent::Progress { .. } | JsonEvent::FileProgress { .. }
        );
    }
    true
}

fn parse_params_required<T: for<'de> serde::Deserialize<'de>>(
    params: Value,
) -> Result<T, RpcError> {
    serde_json::from_value(params).map_err(|e| RpcError::invalid_params(e.to_string()))
}

/// Accept URLs with a supported scheme and absolute paths of existing local
/// `.torrent` / Metalink files.
fn validate_source(url: &str) -> Result<(), RpcError> {
    if url.is_empty() {
        return Err(RpcError::invalid_params("url is required"));
    }
    if url.len() > MAX_URL_LEN {
        return Err(RpcError::invalid_params("url is too long"));
    }
    if url.chars().any(char::is_control) {
        return Err(RpcError::invalid_params("url contains control characters"));
    }
    // `ollama://name:tag` is not a valid URL authority (the tag is not a
    // port), so model references are checked by their own parsers.
    let lower_url = url.to_ascii_lowercase();
    if lower_url.starts_with("hf://") {
        return crate::hf::HfRef::parse(url)
            .map(|_| ())
            .map_err(|e| RpcError::invalid_params(e.to_string()));
    }
    if crate::ollama::is_ollama_url(url) {
        return crate::ollama::OllamaRef::parse(url)
            .map(|_| ())
            .map_err(|e| RpcError::invalid_params(e.to_string()));
    }
    if let Ok(u) = url::Url::parse(url)
        && u.scheme().len() > 1
    {
        return match u.scheme() {
            "http" | "https" | "ftp" | "ftps" | "sftp" | "webdav" | "webdavs" | "magnet" => Ok(()),
            other => Err(RpcError::invalid_params(format!(
                "unsupported URL scheme '{other}'"
            ))),
        };
    }
    let path = Path::new(url);
    let lower = url.to_ascii_lowercase();
    let manifest = [".torrent", ".meta4", ".metalink"]
        .iter()
        .any(|ext| lower.ends_with(ext));
    if path.is_absolute() && manifest && path.is_file() {
        return Ok(());
    }
    Err(RpcError::invalid_params(
        "url must be an http(s), ftp(s), sftp, webdav(s), magnet, hf or ollama URL, or the absolute path of a local .torrent/.meta4 file",
    ))
}

pub(crate) fn validate_headers(
    headers: Vec<(String, String)>,
) -> Result<Vec<(String, String)>, RpcError> {
    if headers.len() > MAX_HEADERS {
        return Err(RpcError::invalid_params(format!(
            "at most {MAX_HEADERS} headers"
        )));
    }
    for (name, value) in &headers {
        let name_ok = !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b));
        if !name_ok {
            return Err(RpcError::invalid_params(format!(
                "invalid header name '{name}'"
            )));
        }
        if value.chars().any(|c| c == '\r' || c == '\n' || c == '\0') {
            return Err(RpcError::invalid_params(format!(
                "header '{name}' contains a line break"
            )));
        }
    }
    Ok(headers)
}

/// The log line for a job that ended (completed, failed or cancelled), and
/// whether it ended well. URLs in the error lose their credentials.
fn end_line(id: JobId, state: DownloadState, error: Option<&str>) -> Option<(bool, String)> {
    match state {
        DownloadState::Completed => Some((true, format!("job {id} completed"))),
        DownloadState::Cancelled => Some((true, format!("job {id} cancelled"))),
        DownloadState::Failed => Some((
            false,
            match error {
                Some(e) => format!("job {id} failed: {}", redact_urls_in(e)),
                None => format!("job {id} failed"),
            },
        )),
        _ => None,
    }
}

/// Log how a job ended, and the result and output of a rule's command.
fn log_event(logger: &Logger, event: &JobEvent) {
    if let JobEvent::Download {
        id,
        event:
            JsonEvent::RuleCommand {
                rule,
                ok,
                message,
                output,
                ..
            },
    } = event
    {
        let mut line = format!("job {id}: rule '{rule}' command: {message}");
        if !output.is_empty() {
            line.push_str(&format!("\n{output}"));
        }
        if *ok {
            logger.info(&line);
        } else {
            logger.warn(&line);
        }
    }
    if let JobEvent::State { id, state, error } = event
        && let Some((ok, line)) = end_line(*id, *state, error.as_deref())
    {
        if ok {
            logger.info(&line);
        } else {
            logger.warn(&line);
        }
    }
}

/// `text` with every URL in it passed through [`redact_url`] and cut at its
/// query or fragment (`?...`): a signed URL (`?X-Amz-Signature=`,
/// `?token=`) carries its secret there, and the log is meant to be shared.
fn redact_urls_in(text: &str) -> String {
    crate::queue::redact_urls_in_text(text)
        .split(' ')
        .map(|word| {
            let Some(scheme_end) = word.find("://") else {
                return word.to_string();
            };
            // The scheme starts after the last character that cannot be in one.
            let start = word[..scheme_end]
                .trim_end_matches(|c: char| c.is_ascii_alphanumeric() || "+-.".contains(c))
                .len();
            let rest = &word[start..];
            let end = rest
                .find([')', '(', ',', ';', '"', '\'', '>', '<'])
                .unwrap_or(rest.len());
            let mut url = redact_url(&rest[..end]);
            if let Some(i) = url.find(['?', '#']) {
                let mark = if url[i..].starts_with('?') {
                    "?..."
                } else {
                    "#..."
                };
                url.truncate(i);
                url.push_str(mark);
            }
            format!("{}{url}{}", &word[..start], &rest[end..])
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The upkeep of the store's file, done when no event came for a moment: many
/// changes in a row are followed by one upkeep, and one that failed (the
/// disk is full) is not tried again at every pause, five times a second, but
/// after the next event. The stop of the daemon tries in any case.
#[derive(Default)]
struct Upkeep {
    failed: bool,
}

impl Upkeep {
    fn event(&mut self) {
        self.failed = false;
    }

    /// Put the file in order when the queue has nothing left to do: the
    /// upkeep disturbs no download then. True when it failed just now.
    fn rest(&mut self, store: &JobStore, manager: &JobManager) -> bool {
        if self.failed || !manager.wait_idle(Some(Duration::ZERO)) {
            return false;
        }
        self.failed = !store.tidy();
        self.failed
    }
}

/// Write what `event` changed to the store.
fn mirror(
    store: &JobStore,
    manager: &JobManager,
    event: &JobEvent,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    match event {
        JobEvent::Removed { id } => store.delete(*id),
        JobEvent::State { id, .. }
        | JobEvent::Download {
            id,
            // Started: it may have got another file name.
            event: JsonEvent::Saved { .. } | JsonEvent::Started { .. },
        } => match manager.saved(*id) {
            Some((info, partial)) => store.save_marked(&info, &partial),
            None => Ok(()),
        },
        JobEvent::Download { .. } => Ok(()),
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn the_log_says_how_a_job_ended_without_credentials() {
        assert_eq!(
            end_line(3, DownloadState::Completed, None),
            Some((true, "job 3 completed".into()))
        );
        assert_eq!(
            end_line(4, DownloadState::Cancelled, None),
            Some((true, "job 4 cancelled".into()))
        );
        assert_eq!(end_line(5, DownloadState::Running, None), None);
        assert_eq!(end_line(5, DownloadState::Paused, None), None);
        let (ok, line) = end_line(
            6,
            DownloadState::Failed,
            Some(
                "HTTP 404 Not Found: https://me:x@h.example/a.bin (url \"ftp://u:p@f.example/x\")",
            ),
        )
        .unwrap();
        assert!(!ok);
        assert_eq!(
            line,
            "job 6 failed: HTTP 404 Not Found: https://h.example/a.bin (url \"ftp://f.example/x\")"
        );
        assert_eq!(redact_urls_in("no url here: a/b"), "no url here: a/b");
        for before in ["\u{201c}", "é", "日本"] {
            assert_eq!(
                redact_urls_in(&format!("{before}https://e.example/a?token=x, no")),
                format!("{before}https://e.example/a?..., no")
            );
        }
        // A signed URL keeps its secret in the query: the log never has it.
        let (_, line) = end_line(
            7,
            DownloadState::Failed,
            Some(
                "error sending request for url (https://b.s3.example/x.iso?X-Amz-Signature=abc&X-Amz-Credential=def)",
            ),
        )
        .unwrap();
        assert_eq!(
            line,
            "job 7 failed: error sending request for url (https://b.s3.example/x.iso?...)"
        );
        assert!(!line.contains("X-Amz"), "{line}");
        assert_eq!(
            redact_urls_in("see https://h.example/p#frag-token now"),
            "see https://h.example/p#... now"
        );
    }
    use super::*;
    use crate::runner::RunContext;

    /// The upkeep of the file comes once the events stopped, whatever the
    /// last one was, and once for many: a removal is not followed by its own.
    #[test]
    fn the_upkeep_comes_once_after_many_removals() {
        let dir = tempfile::tempdir().unwrap();
        let store = JobStore::open(dir.path().join("jobs.db")).unwrap();
        let m = JobManager::new(crate::Config::default());
        let job = |id: u64, state: &str| -> JobInfo {
            serde_json::from_value(json!({
                "id": id,
                "job": { "url": "http://me:pw@127.0.0.1:9/f.bin" },
                "protocol": "http",
                "state": state,
                "created_at": 1,
                "progress": crate::jobs::JobProgress::default(),
                "handed_off": false,
            }))
            .unwrap()
        };
        // A job that has not completed is saved as it is.
        for id in 1..=400 {
            store.save(&job(id, "paused")).unwrap();
        }
        assert_eq!(store.upkeep(), (false, 0));

        for id in 1..=400 {
            mirror(&store, &m, &JobEvent::Removed { id }).unwrap();
        }
        assert!(store.load_all().unwrap().is_empty());
        assert_eq!(store.upkeep(), (true, 0), "an upkeep for each removal");
        let mut upkeep = Upkeep::default();
        assert!(!upkeep.rest(&store, &m));
        assert_eq!(store.upkeep(), (false, 1));
        // Nothing changed since: nothing to do.
        assert!(!upkeep.rest(&store, &m));
        assert_eq!(store.upkeep(), (false, 1));

        // The same after a change of state; and not while a job is waited for.
        assert!(m.restore(job(500, "completed")));
        let changed = JobEvent::State {
            id: 500,
            state: DownloadState::Completed,
            error: None,
        };
        store.save(&job(500, "paused")).unwrap();
        mirror(&store, &m, &changed).unwrap();
        upkeep.event();
        assert_eq!(store.upkeep(), (true, 1));
        assert!(!upkeep.rest(&store, &m));
        assert_eq!(store.upkeep(), (false, 2));

        // An upkeep that fails (a full disk) says so once and is not tried
        // again at every pause: after the next event, and when the store is
        // closed.
        store.refuse_upkeeps(4);
        store.save(&job(500, "paused")).unwrap();
        mirror(&store, &m, &changed).unwrap();
        upkeep.event();
        let said: Vec<bool> = (0..50).map(|_| upkeep.rest(&store, &m)).collect();
        assert_eq!(said.iter().filter(|failed| **failed).count(), 1);
        assert!(said[0]);
        assert_eq!(store.upkeep(), (true, 3), "tried again without an event");
        upkeep.event();
        assert!(
            upkeep.rest(&store, &m),
            "the next event lets it try, and it fails again"
        );
        assert_eq!(store.upkeep(), (true, 4));
        upkeep.event();
        assert!(!upkeep.rest(&store, &m));
        assert_eq!(store.upkeep(), (false, 5));
    }

    fn service() -> (Service, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let policy = PathPolicy::new(dir.path(), false).unwrap();
        let m = JobManager::new(crate::Config::default());
        m.set_record_history(false);
        (Service::new(m, policy), dir)
    }

    /// KGE-131: the runner only sees finished files, so it would give both
    /// jobs the same one.
    #[test]
    fn organized_jobs_with_the_same_name_get_their_own_files() {
        let (s, dir) = service();
        let config = crate::Config {
            rules_enabled: true,
            rules: vec![
                serde_json::from_value(json!({
                    "name": "zips",
                    "match": { "extensions": ["zip"] },
                    "action": { "folder": "Zips" }
                }))
                .unwrap(),
            ],
            ..Default::default()
        };
        s.inner.manager.set_config(config);
        s.inner.manager.set_max_concurrent(1);
        let later = Some(s.inner.manager.now() + 3600);
        let submit = |url: &str| -> Option<PathBuf> {
            let p = SubmitParams {
                scheduled_at: later,
                ..SubmitParams::new(url)
            };
            let job = s
                .handle("submit", serde_json::to_value(p).unwrap())
                .unwrap();
            job["job"]["output"].as_str().map(PathBuf::from)
        };
        assert_eq!(
            submit("https://h/us/f.zip"),
            None,
            "the runner applies the rule"
        );
        let zips = s.inner.policy.root().join("Zips");
        assert_eq!(submit("https://h/eu/f.zip"), Some(zips.join("f (1).zip")));
        assert_eq!(submit("https://h/asia/F.zip"), Some(zips.join("F (2).zip")));
        assert_eq!(submit("https://h/other.zip"), None);
        drop(dir);
    }

    /// A paused job keeps its file name, also when nothing of it is on the
    /// disk yet: the answer of `submit` already has the new job's own.
    #[test]
    fn a_new_job_does_not_get_the_name_of_a_paused_one() {
        let (s, _dir) = service();
        let later = s.inner.manager.now() + 3600;
        let submit = |url: &str| {
            let p = json!({ "url": url, "scheduled_at": later });
            let job = s.handle("submit", p).unwrap();
            let output = job["job"]["output"].as_str().unwrap().to_string();
            (job["id"].as_u64().unwrap(), output)
        };
        let (first, output) = submit("https://h/f.bin?key=one");
        s.handle("pause", json!({ "id": first })).unwrap();

        let (_, other) = submit("https://h/F.bin?key=two");
        assert!(other.ends_with("F (1).bin"), "{other}");
        // The same link goes on with the paused job's data.
        assert_eq!(submit("https://h/f.bin?key=one").1, output);
    }

    #[test]
    fn an_organized_job_does_not_get_the_name_of_a_paused_one() {
        let (s, _dir) = service();
        let rule = json!({
            "name": "zips",
            "match": { "extensions": ["zip"] },
            "action": { "folder": "Zips" }
        });
        s.inner.manager.set_config(crate::Config {
            rules_enabled: true,
            rules: vec![serde_json::from_value(rule).unwrap()],
            ..Default::default()
        });
        let later = s.inner.manager.now() + 3600;
        let submit = |url: &str| {
            let p = json!({ "url": url, "scheduled_at": later });
            s.handle("submit", p).unwrap()
        };
        let first = submit("https://h/f.zip?key=one");
        s.handle("pause", json!({ "id": first["id"] })).unwrap();
        let other = submit("https://h/f.zip?key=two");
        let zips = s.inner.policy.root().join("Zips");
        assert_eq!(
            other["job"]["output"].as_str().map(PathBuf::from),
            Some(zips.join("f (1).zip"))
        );
    }

    /// The paused job never started, and the other one is no longer in the
    /// list: only the name says that the file is not the paused job's.
    #[test]
    fn a_resumed_job_does_not_replace_the_file_of_another_link() {
        use wiremock::matchers::query_param;
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let rt = tokio::runtime::Runtime::new().unwrap();
        let server = rt.block_on(async {
            let server = MockServer::start().await;
            for key in ["one", "two"] {
                Mock::given(query_param("key", key))
                    .respond_with(ResponseTemplate::new(200).set_body_string(key))
                    .mount(&server)
                    .await;
            }
            server
        });
        let link = |key: &str| format!("{}/f.bin?key={key}", server.uri());
        let (s, _dir) = service();
        let (m, clock) = clocked_manager(1_000);
        let s = Service::new(m, s.inner.policy.clone());
        let run = |id: &Value| {
            let done = s.handle("wait", json!({ "id": id, "timeout_secs": 20 }));
            let job = done.unwrap()["job"].take();
            assert_eq!(job["state"], "completed", "{job}");
            PathBuf::from(job["path"].as_str().unwrap())
        };

        let p = json!({ "url": link("one"), "scheduled_at": 2_000 });
        let first = s.handle("submit", p).unwrap()["id"].take();
        s.handle("pause", json!({ "id": first })).unwrap();
        let second = s.handle("submit", json!({ "url": link("two") })).unwrap()["id"].take();
        let theirs = run(&second);
        s.handle("remove", json!({ "id": second })).unwrap();

        clock.store(3_000, Ordering::SeqCst);
        s.handle("resume", json!({ "id": first })).unwrap();
        let mine = run(&first);
        assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "two");
        assert_eq!(std::fs::read_to_string(&mine).unwrap(), "one");
    }

    /// A queue saved by an older version, which gave both jobs one name.
    #[test]
    fn a_restored_job_does_not_replace_the_file_of_another() {
        use wiremock::matchers::path;
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let rt = tokio::runtime::Runtime::new().unwrap();
        let server = rt.block_on(async {
            let server = MockServer::start().await;
            Mock::given(path("/f.bin"))
                .respond_with(ResponseTemplate::new(200).set_body_string("mine"))
                .mount(&server)
                .await;
            server
        });
        let (s, dir) = service();
        let m = &s.inner.manager;
        let file = dir.path().canonicalize().unwrap().join("f.bin");
        const DAY: u64 = 86_400;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        // `replaces`: the job may replace that file. `started`: days ago.
        // `part`: the job had not finished when the daemon died.
        let run = |id: u64, state: &str, replaces: bool, started: u64, part: bool| {
            std::fs::write(&file, "theirs").unwrap();
            // A file keeps its date when it is moved here.
            let old = std::time::SystemTime::now() - Duration::from_secs(30 * DAY);
            let theirs = std::fs::File::options().write(true).open(&file).unwrap();
            theirs.set_modified(old).unwrap();
            let partial = dir.path().join("f.bin.part");
            let _ = std::fs::remove_file(&partial);
            if part {
                std::fs::write(&partial, "mi").unwrap();
            }
            let mut info = json!({
                "id": id,
                "job": {
                    "url": format!("{}/f.bin", server.uri()),
                    "output": file,
                    "overwrite": "overwrite",
                },
                "protocol": "http",
                "state": state,
                "created_at": now - 50 * DAY,
                "started_at": now - started * DAY,
                "progress": crate::jobs::JobProgress::default(),
                "handed_off": false,
            });
            // An older version has no such field.
            if replaces {
                info["replaces"] = crate::jobs::file_mark(&file).into();
            }
            assert!(m.restore(serde_json::from_value(info).unwrap()));
            if state == "failed" {
                m.resume(id).unwrap();
            }
            let done = m.wait(id, Some(Duration::from_secs(20))).unwrap();
            assert_eq!(done.state, DownloadState::Completed, "{:?}", done.error);
            m.remove(id).unwrap();
            let path = PathBuf::from(done.path.unwrap());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine");
            let kept = std::fs::read_to_string(&file).unwrap() == "theirs";
            assert_eq!(kept, path != file);
            kept
        };
        assert!(run(1, "failed", false, 40, false), "nothing says it may");
        assert!(!run(2, "failed", true, 40, false), "it was to replace it");
        // A daemon of 1.10.0 died: it did not note which file is the job's.
        for state in ["running", "verifying"] {
            assert!(run(3, state, false, 40, false), "not known to be its own");
            assert!(run(4, state, false, 40, true), "the job had a .part");
            assert!(run(5, state, false, 1, false), "older than the start");
        }
    }

    /// The first try leaves `f.bin` not checked, or KGet deletes it. Then
    /// something happens to the file, perhaps the daemon restarts, and the
    /// job is resumed: it replaces its own file and nothing else.
    #[test]
    fn a_resumed_job_replaces_only_its_own_file() {
        use wiremock::matchers::path;
        use wiremock::{Mock, MockServer, ResponseTemplate};

        #[derive(Clone, Copy, Debug, PartialEq)]
        enum Then {
            Nothing,
            DeletedByKget,
            Deleted,
            Moved,
            Edited,
            /// By a file of the same size, with an old date
            Swapped,
            /// The queue is of an older version
            Forgotten,
        }
        use Then::*;
        let old = std::time::SystemTime::now() - Duration::from_secs(30 * 86_400);
        let rt = tokio::runtime::Runtime::new().unwrap();
        for then in [
            Nothing,
            DeletedByKget,
            Deleted,
            Moved,
            Edited,
            Swapped,
            Forgotten,
        ] {
            for (restart, removed) in [(false, false), (false, true), (true, false), (true, true)] {
                let case = format!("{then:?}, restart {restart}, removed {removed}");
                let server = rt.block_on(async {
                    let server = MockServer::start().await;
                    let ok = |b: String| ResponseTemplate::new(200).set_body_string(b);
                    let sum = hex::encode(&<sha2::Sha256 as sha2::Digest>::digest(b"mine")[..]);
                    let first = if then == DeletedByKget {
                        ok(format!("{}  f.bin\n", "0".repeat(64)))
                    } else {
                        ResponseTemplate::new(503)
                    };
                    for (at, answer, times) in [
                        ("/a/f.bin", ok("mine".into()), u64::MAX),
                        ("/b/f.bin", ok("theirs".into()), u64::MAX),
                        ("/sum", first, 1),
                        ("/sum", ok(format!("{sum}  f.bin\n")), u64::MAX),
                    ] {
                        let mock = Mock::given(path(at)).respond_with(answer);
                        mock.up_to_n_times(times).mount(&server).await;
                    }
                    server
                });
                let (mut s, dir) = service();
                let link = |name: &str| format!("{}/{name}", server.uri());
                let go = |s: &Service, p: Value| {
                    let id = s.handle("submit", p).unwrap()["id"].as_u64().unwrap();
                    let m = &s.inner.manager;
                    (id, m.wait(id, Some(Duration::from_secs(20))).unwrap())
                };
                let p =
                    json!({ "url": link("a/f.bin"), "checksum_url": link("sum"), "retries": 1 });
                let (first, info) = go(&s, p);
                assert_eq!(info.state, DownloadState::Failed, "{case}");

                let file = dir.path().join("f.bin");
                // The files that are not the job's.
                let mut others = Vec::new();
                match then {
                    Nothing | Forgotten => {}
                    DeletedByKget => assert!(!file.exists(), "{case}"),
                    Deleted => std::fs::remove_file(&file).unwrap(),
                    Moved => {
                        let to = dir.path().join("kept.bin");
                        std::fs::rename(&file, &to).unwrap();
                        others.push((to, "mine"));
                    }
                    Edited => {
                        std::fs::write(&file, "edited").unwrap();
                        others.push((file.clone(), "edited"));
                    }
                    Swapped => {
                        let new = dir.path().join("new");
                        std::fs::write(&new, "yarn").unwrap();
                        let open = std::fs::File::options().write(true).open(&new);
                        open.unwrap().set_modified(old).unwrap();
                        std::fs::rename(&new, &file).unwrap();
                        others.push((file.clone(), "yarn"));
                    }
                }
                if then == Forgotten {
                    others.push((file.clone(), "mine"));
                }
                let (second, info) = go(&s, json!({ "url": link("b/f.bin") }));
                assert_eq!(info.state, DownloadState::Completed, "{case}");
                others.push((PathBuf::from(info.path.unwrap()), "theirs"));

                if removed {
                    s.inner.manager.remove(second).unwrap();
                }
                if restart || then == Forgotten {
                    let m = JobManager::new(crate::Config::default());
                    m.set_record_history(false);
                    for info in s.inner.manager.list() {
                        let mut saved = serde_json::to_value(info).unwrap();
                        if then == Forgotten {
                            saved.as_object_mut().unwrap().remove("replaces");
                        }
                        assert!(m.restore(serde_json::from_value(saved).unwrap()));
                    }
                    s = Service::new(m, s.inner.policy.clone());
                }
                let m = &s.inner.manager;
                m.resume(first).unwrap();
                let done = m.wait(first, Some(Duration::from_secs(20))).unwrap();
                assert_eq!(
                    done.state,
                    DownloadState::Completed,
                    "{case}: {:?}",
                    done.error
                );
                let mine = PathBuf::from(done.path.unwrap());
                assert_eq!(std::fs::read_to_string(&mine).unwrap(), "mine", "{case}");
                for (path, text) in &others {
                    let now = std::fs::read_to_string(path).unwrap();
                    assert_eq!(&now, text, "{case}: {}", path.display());
                }
                let files = std::fs::read_dir(dir.path()).unwrap().count();
                assert_eq!(files, others.len() + 1, "{case}: no copy is left");
            }
        }
    }

    /// The folder of a rule is only known when the job starts.
    #[test]
    fn an_organized_job_replaces_a_file_only_when_asked() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let server = rt.block_on(wiremock::MockServer::start());
        let body = wiremock::ResponseTemplate::new(200).set_body_string("mine");
        rt.block_on(
            wiremock::Mock::given(wiremock::matchers::any())
                .respond_with(body)
                .mount(&server),
        );
        let (s, _dir) = service();
        let rule = json!({
            "name": "zips",
            "match": { "extensions": ["zip"] },
            "action": { "folder": "Zips" }
        });
        s.inner.manager.set_config(crate::Config {
            rules_enabled: true,
            rules: vec![serde_json::from_value(rule).unwrap()],
            ..Default::default()
        });
        let file = s.inner.policy.root().join("Zips/f.zip");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        for (overwrite, name) in [("overwrite", "f.zip"), ("rename", "f (1).zip")] {
            std::fs::write(&file, "theirs").unwrap();
            let p = json!({ "url": format!("{}/f.zip", server.uri()), "overwrite": overwrite });
            let id = s.handle("submit", p).unwrap()["id"].take();
            let done = s.handle("wait", json!({ "id": id, "timeout_secs": 20 }));
            let path = done.unwrap()["job"]["path"].as_str().unwrap().to_string();
            assert!(path.ends_with(name), "{overwrite}: {path}");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine");
        }
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "theirs");
    }

    /// A rule chooses the folder when the job starts, and `f.zip` is already
    /// there. Turbo does not look for a free name by itself. A job that fails
    /// gets no right to that file, and neither does its second try.
    #[test]
    fn an_organized_job_keeps_the_file_that_is_there() {
        use wiremock::matchers::path;
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let rt = tokio::runtime::Runtime::new().unwrap();
        let body = "mine".repeat(1_000);
        let sum = hex::encode(&<sha2::Sha256 as sha2::Digest>::digest(body.as_bytes())[..]);
        let bad = "0".repeat(64);
        for advanced in [false, true] {
            // The first answer for the checksum (none asked for, 503 or a wrong
            // one), and whether the link itself fails before it.
            for (first, link_fails) in [
                (None, false),
                (Some((503, &bad)), false),
                (Some((200, &bad)), false),
                (None, true),
            ] {
                if advanced && link_fails {
                    continue; // Turbo asks again after the first answer.
                }
                let case = format!("advanced {advanced}, {first:?}, link fails: {link_fails}");
                let server = rt.block_on(async {
                    let server = MockServer::start().await;
                    let mut answers = Vec::new();
                    if link_fails {
                        answers.push(("/f.zip", 404, String::new(), 1));
                    }
                    answers.push(("/f.zip", 200, body.clone(), u64::MAX));
                    if let Some((status, sum)) = first {
                        answers.push(("/sum", status, format!("{sum}  f.zip\n"), 1));
                    }
                    answers.push(("/sum", 200, format!("{sum}  f.zip\n"), u64::MAX));
                    for (at, status, text, times) in answers {
                        Mock::given(path(at))
                            .respond_with(ResponseTemplate::new(status).set_body_string(text))
                            .up_to_n_times(times)
                            .mount(&server)
                            .await;
                    }
                    server
                });
                let (s, _dir) = service();
                let rule = json!({
                    "name": "zips",
                    "match": { "extensions": ["zip"] },
                    "action": { "folder": "Zips" }
                });
                s.inner.manager.set_config(crate::Config {
                    rules_enabled: true,
                    rules: vec![serde_json::from_value(rule).unwrap()],
                    ..Default::default()
                });
                let file = s.inner.policy.root().join("Zips/f.zip");
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(&file, "theirs").unwrap();
                let mut p = json!({
                    "url": format!("{}/f.zip", server.uri()),
                    "advanced": advanced,
                    "retries": 1,
                });
                if first.is_some() {
                    p["checksum_url"] = format!("{}/sum", server.uri()).into();
                }
                let id = s.handle("submit", p).unwrap()["id"].as_u64().unwrap();
                let m = &s.inner.manager;
                let mut done = m.wait(id, Some(Duration::from_secs(20))).unwrap();
                if first.is_some() || link_fails {
                    assert_eq!(done.state, DownloadState::Failed, "{case}");
                    assert_eq!(std::fs::read_to_string(&file).unwrap(), "theirs", "{case}");
                    let own = done
                        .replaces
                        .is_some_and(|m| Some(m) == crate::jobs::file_mark(&file));
                    assert!(!own, "{case}: it may not replace that file");
                    m.resume(id).unwrap();
                    done = m.wait(id, Some(Duration::from_secs(20))).unwrap();
                }
                assert_eq!(
                    done.state,
                    DownloadState::Completed,
                    "{case}: {:?}",
                    done.error
                );
                let mine = std::fs::read_to_string(done.path.unwrap()).unwrap();
                assert_eq!(mine, body, "{case}");
                assert_eq!(std::fs::read_to_string(&file).unwrap(), "theirs", "{case}");
            }
        }
    }

    /// An HTTP server. `answer` gives the body for a path, and the name in
    /// `Content-Disposition`. Half of a body is sent, then `half` is called
    /// with the path, then the rest is sent.
    fn site(
        answer: impl Fn(&str) -> (Vec<u8>, Option<&'static str>) + Send + Sync + 'static,
        half: impl Fn(&str) + Send + Sync + 'static,
    ) -> String {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (answer, half) = (Arc::new(answer), Arc::new(half));
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let (answer, half) = (answer.clone(), half.clone());
                std::thread::spawn(move || {
                    let mut lines = BufReader::new(stream.try_clone().unwrap())
                        .lines()
                        .map_while(Result::ok);
                    let first = lines.next().unwrap_or_default();
                    let mut words = first.split(' ');
                    let (method, path) = (words.next().unwrap(), words.next().unwrap_or("/"));
                    let range = (lines.by_ref().take_while(|l| !l.is_empty()))
                        .filter_map(|l| {
                            l.to_lowercase()
                                .strip_prefix("range: bytes=")
                                .map(String::from)
                        })
                        .last();
                    let (body, name) = answer(path);
                    let (mut from, mut to) = (0, body.len());
                    if let Some((a, b)) = range.as_deref().and_then(|r| r.split_once('-')) {
                        from = a.parse().unwrap();
                        to = b.parse().map_or(to, |b: usize| (b + 1).min(to));
                    }
                    let mut head = format!(
                        "HTTP/1.1 {}\r\nAccept-Ranges: bytes\r\nConnection: close\r\nContent-Length: {}\r\n",
                        if range.is_some() {
                            "206 Partial"
                        } else {
                            "200 OK"
                        },
                        to - from
                    );
                    if range.is_some() {
                        head +=
                            &format!("Content-Range: bytes {from}-{}/{}\r\n", to - 1, body.len());
                    }
                    if let Some(name) = name {
                        head +=
                            &format!("Content-Disposition: attachment; filename=\"{name}\"\r\n");
                    }
                    let _ = stream.write_all((head + "\r\n").as_bytes());
                    if method == "HEAD" {
                        return;
                    }
                    let mid = (from + to) / 2;
                    let _ = stream.write_all(&body[from..mid]);
                    half(path);
                    let _ = stream.write_all(&body[mid..to]);
                });
            }
        });
        base
    }

    /// Waits up to 20 seconds.
    fn until(what: &str, mut cond: impl FnMut() -> bool) {
        let start = std::time::Instant::now();
        while !cond() {
            assert!(start.elapsed() < Duration::from_secs(20), "waiting: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// `.zip` files go to `Zips`, returned.
    fn zips_rule(s: &Service) -> PathBuf {
        let rule = json!({
            "name": "zips",
            "match": { "extensions": ["zip"] },
            "action": { "folder": "Zips" }
        });
        s.inner.manager.set_config(crate::Config {
            rules_enabled: true,
            rules: vec![serde_json::from_value(rule).unwrap()],
            ..Default::default()
        });
        let zips = s.inner.policy.root().join("Zips");
        std::fs::create_dir_all(&zips).unwrap();
        zips
    }

    /// The link and how it is downloaded
    fn with_engine(engine: &str, url: String) -> Value {
        let url = match engine {
            "webdav" => url.replacen("http://", "webdav://", 1),
            _ => url,
        };
        json!({ "url": url, "advanced": engine == "turbo", "retries": 1 })
    }

    /// The link is `get.zip`, the server calls it `report.zip`, and there is
    /// a `report.zip` in the folder of the rule. WebDAV keeps the name of the
    /// link.
    #[test]
    fn a_name_the_server_gives_does_not_replace_the_file_that_is_there() {
        let body = Arc::new(vec![b'm'; 300_000]);
        for engine in ["http", "webdav"] {
            for how in ["resume asked", "failed", "paused", "overwrite asked"] {
                let case = format!("{engine}, {how}");
                let hold = Arc::new(std::sync::atomic::AtomicBool::new(how == "paused"));
                let sums = Arc::new(std::sync::atomic::AtomicUsize::new(0));
                let sum = hex::encode(&<sha2::Sha256 as sha2::Digest>::digest(&body[..])[..]);
                let (b, h) = (body.clone(), hold.clone());
                let u = site(
                    move |path| match path {
                        "/sum" if sums.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 => {
                            (format!("{}  x\n", "0".repeat(64)).into(), None)
                        }
                        "/sum" => (sum.clone().into(), None),
                        _ => (b.to_vec(), Some("report.zip")),
                    },
                    move |_| {
                        for _ in 0..4_000 {
                            if !h.load(std::sync::atomic::Ordering::SeqCst) {
                                break;
                            }
                            std::thread::sleep(Duration::from_millis(5));
                        }
                    },
                );
                let (s, _dir) = service();
                let zips = zips_rule(&s);
                let theirs = zips.join("report.zip");
                std::fs::write(&theirs, "theirs").unwrap();
                let mut p = with_engine(engine, format!("{u}/get.zip"));
                match how {
                    "resume asked" => p["resume"] = true.into(),
                    "failed" => p["checksum_url"] = format!("{u}/sum").into(),
                    "overwrite asked" => p["overwrite"] = "overwrite".into(),
                    _ => {}
                }
                let m = &s.inner.manager;
                let id = s.handle("submit", p).unwrap()["id"].as_u64().unwrap();
                let wait = || m.wait(id, Some(Duration::from_secs(20))).unwrap();
                if how == "failed" {
                    assert_eq!(wait().state, DownloadState::Failed, "{case}");
                    m.resume(id).unwrap();
                }
                if how == "paused" {
                    until("some bytes", || m.get(id).unwrap().progress.bytes > 0);
                    m.pause(id).unwrap();
                    hold.store(false, std::sync::atomic::Ordering::SeqCst);
                    assert_eq!(wait().state, DownloadState::Paused, "{case}");
                    m.resume(id).unwrap();
                }
                let done = wait();
                assert_eq!(
                    done.state,
                    DownloadState::Completed,
                    "{case}: {:?}",
                    done.error
                );
                let path = PathBuf::from(done.path.unwrap());
                assert!(std::fs::read(&path).unwrap() == *body, "{case}");
                let replaced = engine == "http" && how == "overwrite asked";
                let name = match (engine, replaced) {
                    ("webdav", _) => "get.zip",
                    (_, true) => "report.zip",
                    (_, false) => "report (1).zip",
                };
                assert_eq!(path.file_name().unwrap(), name, "{case}");
                if !replaced {
                    assert_eq!(std::fs::read(&theirs).unwrap(), b"theirs", "{case}");
                }
                let files = std::fs::read_dir(&zips).unwrap().count();
                let want = if replaced { 1 } else { 2 };
                assert_eq!(files, want, "{case}: no copy or partial file is left");
            }
        }
    }

    /// Two links with one file name, at the same time: neither writes to the
    /// `.part` of the other. The server sends the second half of each file
    /// once both have the first.
    #[test]
    fn two_downloads_at_once_never_share_a_partial_file() {
        for engine in ["http", "webdav", "turbo"] {
            for (link, there) in [
                ("f.zip", true),
                ("f.zip", false),
                ("get.zip", true),
                ("get.zip", false),
            ] {
                if engine == "turbo" && link == "get.zip" {
                    continue; // It takes the name from the link only.
                }
                let case = format!("{engine}, {link}, file there: {there}");
                let seen = Arc::new(Mutex::new(std::collections::HashSet::new()));
                let u = site(
                    move |path| {
                        let body = vec![path.as_bytes()[1]; 300_000];
                        (body, path.ends_with("get.zip").then_some("f.zip"))
                    },
                    move |path| {
                        seen.lock().unwrap().insert(path.to_string());
                        for _ in 0..1_000 {
                            if seen.lock().unwrap().len() == 2 {
                                break;
                            }
                            std::thread::sleep(Duration::from_millis(5));
                        }
                    },
                );
                let (s, _dir) = service();
                let zips = zips_rule(&s);
                if there {
                    std::fs::write(zips.join("f.zip"), "theirs").unwrap();
                }
                let ids = ["a", "b"].map(|site| {
                    let p = with_engine(engine, format!("{u}/{site}/{link}"));
                    (site, s.handle("submit", p).unwrap()["id"].as_u64().unwrap())
                });
                for (site, id) in ids {
                    let m = &s.inner.manager;
                    let done = m.wait(id, Some(Duration::from_secs(20))).unwrap();
                    assert_eq!(
                        done.state,
                        DownloadState::Completed,
                        "{case}: {:?}",
                        done.error
                    );
                    let got = std::fs::read(done.path.unwrap()).unwrap();
                    assert!(got == vec![site.as_bytes()[0]; 300_000], "{case}, {site}");
                }
                if there {
                    let theirs = std::fs::read(zips.join("f.zip")).unwrap();
                    assert_eq!(theirs, b"theirs", "{case}");
                }
                let files = std::fs::read_dir(&zips).unwrap().count();
                assert_eq!(files, 2 + usize::from(there), "{case}");
            }
        }
    }

    /// Another program creates the file while the job is downloading.
    #[test]
    fn a_file_created_during_the_download_is_kept() {
        for engine in ["http", "webdav", "turbo"] {
            let (s, dir) = service();
            let file = dir.path().join("f.bin");
            let theirs = file.clone();
            let u = site(
                |_| (vec![b'm'; 300_000], None),
                move |_| {
                    let part = crate::download::part_path_for(&theirs);
                    until("the .part", || part.exists() || theirs.exists());
                    std::fs::write(&theirs, "theirs").unwrap();
                },
            );
            let p = with_engine(engine, format!("{u}/f.bin"));
            let id = s.handle("submit", p).unwrap()["id"].as_u64().unwrap();
            let m = &s.inner.manager;
            let done = m.wait(id, Some(Duration::from_secs(20))).unwrap();
            assert_eq!(
                done.state,
                DownloadState::Completed,
                "{engine}: {:?}",
                done.error
            );
            let path = PathBuf::from(done.path.unwrap());
            assert_eq!(path.file_name().unwrap(), "f (1).bin", "{engine}");
            assert!(
                std::fs::read(&path).unwrap() == vec![b'm'; 300_000],
                "{engine}"
            );
            assert_eq!(std::fs::read(&file).unwrap(), b"theirs", "{engine}");
        }
    }

    /// An FTP server with one file.
    fn ftp_site(body: Vec<u8>) -> String {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("ftp://{}", listener.local_addr().unwrap());
        let body = Arc::new(body);
        std::thread::spawn(move || {
            for mut out in listener.incoming().flatten() {
                let body = body.clone();
                std::thread::spawn(move || {
                    let lines = BufReader::new(out.try_clone().unwrap()).lines();
                    let mut data = None;
                    out.write_all(b"220 hi\r\n").unwrap();
                    for line in lines.map_while(Result::ok) {
                        let answer = match line.split(' ').next().unwrap() {
                            "USER" => "331 password".into(),
                            "PASS" => "230 in".into(),
                            "TYPE" => "200 ok".into(),
                            "SIZE" => format!("213 {}", body.len()),
                            "PASV" => {
                                let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
                                let port = l.local_addr().unwrap().port();
                                data = Some(l);
                                format!("227 ok (127,0,0,1,{},{})", port >> 8, port & 255)
                            }
                            "RETR" => {
                                out.write_all(b"150 sending\r\n").unwrap();
                                let (mut to, _) = data.take().unwrap().accept().unwrap();
                                to.write_all(&body).unwrap();
                                "226 done".into()
                            }
                            "QUIT" => "221 bye".into(),
                            _ => "502 no".to_string(),
                        };
                        if out.write_all(format!("{answer}\r\n").as_bytes()).is_err() {
                            break;
                        }
                    }
                });
            }
        });
        base
    }

    /// Another program puts its file there after the job chose the name, right
    /// before the complete file gets it. SFTP saves with the same function.
    #[test]
    fn a_file_created_at_the_very_last_moment_is_kept() {
        use crate::place::tests::{Moment, on};
        let body = vec![b'm'; 300_000];
        for engine in ["http", "webdav", "turbo", "ftp"] {
            for how in ["free", "free twice", "replaced", "removed"] {
                let case = format!("{engine}, {how}");
                let u = match engine {
                    "ftp" => ftp_site(body.clone()),
                    _ => {
                        let sent = body.clone();
                        site(move |_| (sent.clone(), None), |_| {})
                    }
                };
                let (s, dir) = service();
                let file = dir.path().join("f.bin");
                let mut p = with_engine(engine, format!("{u}/f.bin"));
                if matches!(how, "replaced" | "removed") {
                    std::fs::write(&file, "old").unwrap();
                    p["overwrite"] = "overwrite".into();
                }
                // Another file each time, as a program that saves does.
                let theirs = |name: &str| {
                    let (to, tmp) = (dir.path().join(name), dir.path().join("tmp"));
                    let path = to.clone();
                    on(Moment::Chosen, &path, move || {
                        std::fs::write(&tmp, "theirs").unwrap();
                        std::fs::rename(&tmp, &to).unwrap();
                    });
                };
                match how {
                    "removed" => {
                        let gone = file.clone();
                        on(Moment::Chosen, &file, move || {
                            std::fs::remove_file(gone).unwrap();
                        });
                    }
                    "free twice" => ["f.bin", "f (1).bin"].map(theirs).into_iter().collect(),
                    _ => theirs("f.bin"),
                }
                let id = s.handle("submit", p).unwrap()["id"].as_u64().unwrap();
                let m = &s.inner.manager;
                let done = m.wait(id, Some(Duration::from_secs(20))).unwrap();
                let error = &done.error;
                assert_eq!(done.state, DownloadState::Completed, "{case}: {error:?}");
                let path = PathBuf::from(done.path.unwrap());
                let (name, kept) = match how {
                    "removed" => ("f.bin", vec![]),
                    "free twice" => ("f (2).bin", vec!["f.bin", "f (1).bin"]),
                    _ => ("f (1).bin", vec!["f.bin"]),
                };
                assert_eq!(path.file_name().unwrap(), name, "{case}");
                assert!(std::fs::read(&path).unwrap() == body, "{case}");
                for name in &kept {
                    let text = std::fs::read(dir.path().join(name)).unwrap();
                    assert_eq!(text, b"theirs", "{case}: {name}");
                }
                let files = std::fs::read_dir(dir.path()).unwrap().count();
                assert_eq!(files, 1 + kept.len(), "{case}: nothing else is left");
            }
        }
    }

    /// Links to nothing have a name too, also `f (1).bin`.
    #[cfg(unix)]
    #[test]
    fn a_link_to_nothing_put_there_last_is_not_a_free_name() {
        use crate::place::tests::{Moment, on};
        let u = site(|_| (b"mine".to_vec(), None), |_| {});
        let (s, dir) = service();
        let names = ["f.bin", "f (1).bin"].map(|name| dir.path().join(name));
        let links = names.clone();
        on(Moment::Chosen, &names[0], move || {
            for link in links {
                std::os::unix::fs::symlink("/nope/x", link).unwrap();
            }
        });
        let p = with_engine("http", format!("{u}/f.bin"));
        let id = s.handle("submit", p).unwrap()["id"].as_u64().unwrap();
        let m = &s.inner.manager;
        let done = m.wait(id, Some(Duration::from_secs(20))).unwrap();
        assert_eq!(done.state, DownloadState::Completed, "{:?}", done.error);
        let path = PathBuf::from(done.path.unwrap());
        assert_eq!(path.file_name().unwrap(), "f (2).bin");
        for link in names {
            assert!(std::fs::read_link(link).is_ok());
        }
    }

    /// KGet stopped while the file to be replaced was aside and nothing had
    /// its name. The job cannot finish now, and the person keeps that file.
    #[test]
    fn a_job_that_cannot_finish_gives_the_file_aside_its_name_back() {
        use crate::place::tests::{Moment, REFUSE, on};
        use std::sync::atomic::{AtomicBool, Ordering};
        let gone = Arc::new(AtomicBool::new(false));
        let fails = gone.clone();
        let u = site(
            move |_| {
                if fails.load(Ordering::SeqCst) {
                    std::panic::resume_unwind(Box::new("no answer"));
                }
                (b"mine".to_vec(), None)
            },
            |_| {},
        );
        let (s, dir) = service();
        let file = dir.path().join("f.bin");
        std::fs::write(&file, "old").unwrap();
        // As on a disk that cannot swap: only the job's thread sees this.
        on(Moment::Chosen, &file, || REFUSE.set(true));
        on(Moment::Aside, &file, || {
            std::panic::resume_unwind(Box::new("stopped"))
        });
        let mut p = with_engine("http", format!("{u}/f.bin"));
        p["overwrite"] = "overwrite".into();
        p["retries"] = 1.into();
        let id = s.handle("submit", p).unwrap()["id"].as_u64().unwrap();
        let m = &s.inner.manager;
        let wait = || m.wait(id, Some(Duration::from_secs(20))).unwrap();
        assert_eq!(wait().state, DownloadState::Failed);
        assert!(!file.exists(), "it is aside");

        gone.store(true, Ordering::SeqCst);
        m.resume(id).unwrap();
        assert_eq!(wait().state, DownloadState::Failed);
        assert_eq!(std::fs::read(&file).unwrap(), b"old");

        gone.store(false, Ordering::SeqCst);
        m.resume(id).unwrap();
        let done = wait();
        assert_eq!(done.state, DownloadState::Completed, "{:?}", done.error);
        assert_eq!(std::fs::read(&file).unwrap(), b"mine");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    /// KGet stops right after the two files swap names, in the job's thread.
    /// The same link asked again must not continue the first file.
    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    #[test]
    fn a_job_stopped_during_the_swap_continues_no_other_file() {
        use crate::place::tests::{Moment, on};
        let body = vec![b'm'; 300_000];
        for engine in ["http", "webdav", "turbo", "ftp"] {
            let u = match engine {
                "ftp" => ftp_site(body.clone()),
                _ => {
                    let sent = body.clone();
                    site(move |_| (sent.clone(), None), |_| {})
                }
            };
            let (s, dir) = service();
            let file = dir.path().join("f.bin");
            std::fs::write(&file, "old").unwrap();
            on(Moment::Swapped, &file, || {
                std::panic::resume_unwind(Box::new("stopped"))
            });
            for state in [DownloadState::Failed, DownloadState::Completed] {
                let mut p = with_engine(engine, format!("{u}/f.bin"));
                p["overwrite"] = "overwrite".into();
                let id = s.handle("submit", p).unwrap()["id"].as_u64().unwrap();
                let m = &s.inner.manager;
                let done = m.wait(id, Some(Duration::from_secs(20))).unwrap();
                assert_eq!(done.state, state, "{engine}: {:?}", done.error);
                assert!(std::fs::read(&file).unwrap() == body, "{engine}, {state}");
            }
            let left: Vec<_> = (std::fs::read_dir(dir.path()).unwrap())
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            assert!(!left.iter().any(|n| n.ends_with(".swap")), "{left:?}");
        }
    }

    /// KGE-178: the daemon is killed right before or after the complete file
    /// gets its name. What the queue on the disk says at that moment must be
    /// enough to know the job's file from the one of another program.
    #[test]
    fn a_daemon_killed_at_the_name_knows_its_own_file() {
        use crate::place::tests::{Moment, on};
        let body = vec![b'm'; 300_000];
        for engine in ["http", "webdav", "turbo", "ftp"] {
            for then in ["own", "swapped", "part swapped"] {
                let case = format!("{engine}, {then}");
                let u = match engine {
                    "ftp" => ftp_site(body.clone()),
                    _ => {
                        let sent = body.clone();
                        site(move |_| (sent.clone(), None), |_| {})
                    }
                };
                let config = tempfile::tempdir().unwrap();
                let downloads = tempfile::tempdir().unwrap();
                let db = config.path().join("jobs.db");
                let policy = || PathPolicy::new(downloads.path(), false).unwrap();
                let start = || {
                    let m = JobManager::new(crate::Config::default());
                    m.set_record_history(false);
                    let store = JobStore::open(&db).unwrap();
                    let s = Service::with_store(m, policy(), store, Arc::new(Logger::disabled()));
                    let persist = s.start_persistence().unwrap();
                    (s, persist)
                };
                let (s, persist) = start();
                let file = downloads.path().join("f.bin");
                let part = downloads.path().join("f.bin.part");
                let (tx, rx) = std::sync::mpsc::channel();
                let (from, saved) = (db.clone(), part.clone());
                on(Moment::Chosen, &file, move || {
                    let there = JobStore::open(from).unwrap().load_marked().unwrap();
                    tx.send((there, std::fs::read(saved).unwrap())).unwrap();
                });
                let p = with_engine(engine, format!("{u}/f.bin"));
                let id = s.handle("submit", p).unwrap()["id"].as_u64().unwrap();
                let done = s.inner.manager.wait(id, Some(Duration::from_secs(20)));
                assert_eq!(done.unwrap().state, DownloadState::Completed, "{case}");
                let (mut jobs, complete) = rx.recv().unwrap();
                assert!(complete == body, "{case}");
                persist.stop();
                drop(s);

                let theirs = downloads.path().join("tmp");
                std::fs::write(&theirs, "theirs").unwrap();
                match then {
                    "swapped" => std::fs::rename(&theirs, &file).unwrap(),
                    // Killed before the name, and then another `.part`.
                    "part swapped" => {
                        std::fs::rename(&theirs, &part).unwrap();
                        std::fs::rename(&file, downloads.path().join("moved")).unwrap();
                    }
                    _ => std::fs::remove_file(&theirs).unwrap(),
                }
                let m = JobManager::new(crate::Config::default());
                m.set_record_history(false);
                assert_eq!(jobs.len(), 1, "{case}");
                assert!(!jobs[0].0.state.is_finished(), "{case}");
                assert!(m.restore_saved(jobs.remove(0)));
                let done = m.wait(id, Some(Duration::from_secs(20))).unwrap();
                assert_eq!(
                    done.state,
                    DownloadState::Completed,
                    "{case}: {:?}",
                    done.error
                );
                let path = PathBuf::from(done.path.unwrap());
                assert!(std::fs::read(&path).unwrap() == body, "{case}");
                let name = if then == "swapped" {
                    "f (1).bin"
                } else {
                    "f.bin"
                };
                assert_eq!(path.file_name().unwrap(), name, "{case}");
                if then == "swapped" {
                    assert_eq!(std::fs::read(&file).unwrap(), b"theirs", "{case}");
                }
            }
        }
    }

    /// Another program puts its file at the final name while the checksum is
    /// compared. The download does not have that name yet.
    #[test]
    fn a_file_created_during_the_checksum_is_kept() {
        use crate::place::tests::{Moment, on};
        let body = vec![b'm'; 300_000];
        let good = hex::encode(&<sha2::Sha256 as sha2::Digest>::digest(&body)[..]);
        for engine in ["http", "webdav", "turbo", "ftp"] {
            for sum in ["right", "wrong", "missing"] {
                for old in [false, true] {
                    let case = format!("{engine}, {sum} checksum, file there: {old}");
                    let text = match sum {
                        "right" => format!("{good}  f.bin\n"),
                        "wrong" => format!("{}  f.bin\n", "0".repeat(64)),
                        _ => "nothing".into(),
                    };
                    let sent = body.clone();
                    let http = site(
                        move |path| match path {
                            "/sum" => (text.clone().into(), None),
                            _ => (sent.clone(), None),
                        },
                        |_| {},
                    );
                    let u = match engine {
                        "ftp" => ftp_site(body.clone()),
                        _ => http.clone(),
                    };
                    let (s, dir) = service();
                    let file = dir.path().join("f.bin");
                    let mut p = with_engine(engine, format!("{u}/f.bin"));
                    p["checksum_url"] = format!("{http}/sum").into();
                    if old {
                        std::fs::write(&file, "old").unwrap();
                        p["overwrite"] = "overwrite".into();
                    }
                    let (to, tmp) = (file.clone(), dir.path().join("tmp"));
                    let seen = Arc::new(Mutex::new(None));
                    let saw = seen.clone();
                    on(Moment::Checking, &file, move || {
                        *saw.lock().unwrap() = Some(std::fs::read(&to).ok());
                        std::fs::write(&tmp, "theirs").unwrap();
                        std::fs::rename(&tmp, &to).unwrap();
                    });
                    let id = s.handle("submit", p).unwrap()["id"].as_u64().unwrap();
                    let m = &s.inner.manager;
                    let done = m.wait(id, Some(Duration::from_secs(20))).unwrap();
                    let want = match sum {
                        "right" => DownloadState::Completed,
                        _ => DownloadState::Failed,
                    };
                    assert_eq!(done.state, want, "{case}: {:?}", done.error);
                    let before = old.then(|| b"old".to_vec());
                    let seen = seen.lock().unwrap().clone();
                    assert_eq!(seen, Some(before), "{case}: while it is checked");
                    assert_eq!(std::fs::read(&file).unwrap(), b"theirs", "{case}");
                    // Without its checksum, the file is kept: it may be good.
                    let ours = dir.path().join("f (1).bin");
                    let kept = sum != "wrong";
                    assert_eq!(ours.exists(), kept, "{case}");
                    assert!(!kept || std::fs::read(&ours).unwrap() == body, "{case}");
                    let files = std::fs::read_dir(dir.path()).unwrap().count();
                    assert_eq!(files, 1 + usize::from(kept), "{case}: nothing is left");
                }
            }
        }
    }

    /// Another program takes the name of the first job, and the second one has
    /// the next name but wrote nothing yet: that one is not free either.
    #[test]
    fn the_last_free_name_is_not_one_that_another_job_reserved() {
        let (s, dir) = service();
        let file = dir.path().join("f.bin");
        let theirs = file.clone();
        let wait = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let hold = wait.clone();
        let u = site(
            move |path| {
                let second = path.starts_with("/b/");
                for _ in 0..4_000 {
                    if !second || !hold.load(std::sync::atomic::Ordering::SeqCst) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                (vec![path.as_bytes()[1]; 300_000], None)
            },
            move |path| {
                if path.starts_with("/a/") {
                    let part = crate::download::part_path_for(&theirs);
                    until("the .part", || part.exists());
                    until("the second job", || theirs.with_file_name("go").exists());
                    std::fs::write(&theirs, "theirs").unwrap();
                }
            },
        );
        let m = &s.inner.manager;
        let submit = |site: &str| {
            let p = json!({ "url": format!("{u}/{site}/f.bin"), "retries": 1 });
            s.handle("submit", p).unwrap()["id"].as_u64().unwrap()
        };
        let done = |id: u64, name: &str, byte: u8| {
            let done = m.wait(id, Some(Duration::from_secs(20))).unwrap();
            assert_eq!(done.state, DownloadState::Completed, "{:?}", done.error);
            let path = PathBuf::from(done.path.unwrap());
            assert_eq!(path.file_name().unwrap(), name);
            assert!(std::fs::read(&path).unwrap() == vec![byte; 300_000]);
        };
        let first = submit("a");
        until("it runs", || crate::download::part_path_for(&file).exists());
        let second = submit("b");
        until("it runs", || {
            m.get(second).unwrap().state == DownloadState::Running
        });
        std::fs::write(dir.path().join("go"), "").unwrap();
        done(first, "f (2).bin", b'a');
        wait.store(false, std::sync::atomic::Ordering::SeqCst);
        done(second, "f (1).bin", b'b');
        assert_eq!(std::fs::read(&file).unwrap(), b"theirs");
    }

    /// `overwrite` with a checksum, and another program puts a new file there
    /// during the download: the copy of the first file does not come back
    /// over it.
    #[test]
    fn the_first_file_does_not_come_back_over_a_newer_one() {
        let body = vec![b'm'; 300_000];
        let good = hex::encode(&<sha2::Sha256 as sha2::Digest>::digest(&body)[..]);
        for engine in ["http", "webdav", "turbo"] {
            for (sum, name) in [(good.clone(), Some("f (1).bin")), ("0".repeat(64), None)] {
                let case = format!("{engine}, right checksum: {}", name.is_some());
                let (s, dir) = service();
                let file = dir.path().join("f.bin");
                std::fs::write(&file, "old").unwrap();
                let (theirs, sent) = (file.clone(), body.clone());
                let u = site(
                    move |path| match path {
                        "/sum" => (format!("{sum}  f.bin\n").into(), None),
                        _ => (sent.clone(), None),
                    },
                    move |path| {
                        if path == "/sum" || std::fs::read(&theirs).unwrap() == b"new" {
                            return;
                        }
                        let part = crate::download::part_path_for(&theirs);
                        until("the .part", || part.exists());
                        // Each connection of turbo has its own.
                        let id = format!("{:?}", std::thread::current().id());
                        let tmp = theirs.with_file_name(format!("tmp-{id}"));
                        std::fs::write(&tmp, "new").unwrap();
                        std::fs::rename(&tmp, &theirs).unwrap();
                    },
                );
                let mut p = with_engine(engine, format!("{u}/f.bin"));
                p["overwrite"] = "overwrite".into();
                p["checksum_url"] = format!("{u}/sum").into();
                let id = s.handle("submit", p).unwrap()["id"].as_u64().unwrap();
                let m = &s.inner.manager;
                let done = m.wait(id, Some(Duration::from_secs(20))).unwrap();
                assert_eq!(std::fs::read(&file).unwrap(), b"new", "{case}");
                let completed = done.state == DownloadState::Completed;
                assert_eq!(completed, name.is_some(), "{case}: {:?}", done.error);
                if let Some(name) = name {
                    let path = PathBuf::from(done.path.unwrap());
                    assert_eq!(path.file_name().unwrap(), name, "{case}");
                    assert!(std::fs::read(&path).unwrap() == body, "{case}");
                }
                let files = std::fs::read_dir(dir.path()).unwrap().count();
                assert_eq!(files, 1 + usize::from(completed), "{case}: no copy is left");
            }
        }
    }

    /// `overwrite` with a checksum that fails: the first file comes back, and
    /// the resumed job still replaces it.
    #[test]
    fn a_job_asked_to_replace_a_file_still_does_after_it_failed() {
        use wiremock::matchers::path;
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let rt = tokio::runtime::Runtime::new().unwrap();
        let sum = hex::encode(&<sha2::Sha256 as sha2::Digest>::digest(b"mine")[..]);
        let server = rt.block_on(async {
            let server = MockServer::start().await;
            for (at, text, times) in [
                ("/f.bin", "mine".to_string(), u64::MAX),
                ("/sum", format!("{}  f.bin\n", "0".repeat(64)), 1),
                ("/sum", format!("{sum}  f.bin\n"), u64::MAX),
            ] {
                Mock::given(path(at))
                    .respond_with(ResponseTemplate::new(200).set_body_string(text))
                    .up_to_n_times(times)
                    .mount(&server)
                    .await;
            }
            server
        });
        let (s, dir) = service();
        let m = &s.inner.manager;
        let file = dir.path().join("f.bin");
        std::fs::write(&file, "old").unwrap();
        let p = json!({
            "url": format!("{}/f.bin", server.uri()),
            "checksum_url": format!("{}/sum", server.uri()),
            "overwrite": "overwrite",
        });
        let id = s.handle("submit", p).unwrap()["id"].as_u64().unwrap();
        let wait = || m.wait(id, Some(Duration::from_secs(20))).unwrap();
        assert_eq!(wait().state, DownloadState::Failed);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "old");
        m.resume(id).unwrap();
        assert_eq!(wait().state, DownloadState::Completed);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "mine");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    /// The name was free when the job got it.
    #[test]
    fn a_waiting_job_does_not_replace_a_file_put_there_meanwhile() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let server = rt.block_on(wiremock::MockServer::start());
        let body = wiremock::ResponseTemplate::new(200).set_body_string("mine");
        rt.block_on(
            wiremock::Mock::given(wiremock::matchers::any())
                .respond_with(body)
                .mount(&server),
        );
        let (s, dir) = service();
        let (m, clock) = clocked_manager(1_000);
        let s = Service::new(m, s.inner.policy.clone());
        let p = json!({ "url": format!("{}/f.bin", server.uri()), "scheduled_at": 2_000 });
        let id = s.handle("submit", p).unwrap()["id"].take();
        let file = dir.path().join("f.bin");
        std::fs::write(&file, "theirs").unwrap();
        clock.store(3_000, Ordering::SeqCst);
        s.inner.manager.poll_schedule();
        let done = s.handle("wait", json!({ "id": id, "timeout_secs": 20 }));
        let path = done.unwrap()["job"]["path"].as_str().unwrap().to_string();
        assert!(path.ends_with("f (1).bin"), "{path}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "theirs");
    }

    /// The server of the checksum fails once: the file stays, not checked,
    /// and the job downloads it again in its place.
    #[test]
    fn a_resumed_job_replaces_the_file_it_could_not_check() {
        use wiremock::matchers::path;
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let rt = tokio::runtime::Runtime::new().unwrap();
        let sum = hex::encode(&<sha2::Sha256 as sha2::Digest>::digest(b"mine")[..]);
        let server = rt.block_on(async {
            let server = MockServer::start().await;
            let ok = |body: String| ResponseTemplate::new(200).set_body_string(body);
            Mock::given(path("/f.bin"))
                .respond_with(ok("mine".into()))
                .mount(&server)
                .await;
            // Twice: the second time after a restart.
            Mock::given(path("/f.bin.sha256"))
                .respond_with(ResponseTemplate::new(503))
                .up_to_n_times(2)
                .mount(&server)
                .await;
            Mock::given(path("/f.bin.sha256"))
                .respond_with(ok(format!("{sum}  f.bin\n")))
                .mount(&server)
                .await;
            server
        });
        let (s, dir) = service();
        let m = &s.inner.manager;
        let url = format!("{}/f.bin", server.uri());
        let p = json!({ "url": url, "checksum_url": format!("{url}.sha256"), "retries": 1 });
        let id = s.handle("submit", p).unwrap()["id"].as_u64().unwrap();
        let wait = || m.wait(id, Some(Duration::from_secs(20))).unwrap();
        assert_eq!(wait().state, DownloadState::Failed);
        m.resume(id).unwrap();
        assert_eq!(wait().state, DownloadState::Failed);
        // As the store writes and reads it.
        let saved = serde_json::to_string(&m.remove(id).unwrap()).unwrap();
        assert!(m.restore(serde_json::from_str(&saved).unwrap()));
        m.resume(id).unwrap();
        let done = wait();
        assert_eq!(done.state, DownloadState::Completed, "{:?}", done.error);
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["f.bin"]);
    }

    /// A `.part` with no `.kget` beside it does not say whose it is.
    #[test]
    fn a_job_that_never_started_does_not_continue_the_part_of_another() {
        use wiremock::{Mock, MockServer, Request, ResponseTemplate, matchers::any};

        let mine = "m".repeat(4000);
        let body = mine.clone();
        let answer = move |r: &Request| {
            let range = r.headers.get("range").and_then(|v| v.to_str().ok());
            let from = range
                .and_then(|v| v.strip_prefix("bytes=")?.split('-').next())
                .and_then(|n| n.parse::<usize>().ok());
            match from {
                Some(n) => ResponseTemplate::new(206)
                    .insert_header("content-range", format!("bytes {n}-3999/4000"))
                    .set_body_string(&body[n..]),
                None => ResponseTemplate::new(200).set_body_string(&body[..]),
            }
        };
        let rt = tokio::runtime::Runtime::new().unwrap();
        let server = rt.block_on(MockServer::start());
        rt.block_on(Mock::given(any()).respond_with(answer).mount(&server));
        for advanced in [false, true] {
            let (s, dir) = service();
            let m = &s.inner.manager;
            let p = json!({
                "url": format!("{}/f.bin", server.uri()),
                "scheduled_at": m.now() + 3600,
                "advanced": advanced,
            });
            let id = s.handle("submit", p).unwrap()["id"].as_u64().unwrap();
            m.pause(id).unwrap();
            let mut info = m.remove(id).unwrap();
            info.scheduled_at = None;
            std::fs::write(dir.path().join("f.bin.part"), "t".repeat(1000)).unwrap();
            assert!(m.restore(info));
            m.resume(id).unwrap();
            let done = m.wait(id, Some(Duration::from_secs(20))).unwrap();
            assert_eq!(done.state, DownloadState::Completed, "{:?}", done.error);
            let got = std::fs::read_to_string(done.path.unwrap()).unwrap();
            assert!(got == mine, "advanced={advanced}: another file's bytes");
        }
    }

    /// Asked for when the file was there: also after a pause.
    #[test]
    fn a_job_knows_whether_it_replaces_a_file() {
        let (s, _dir) = service();
        let later = s.inner.manager.now() + 3600;
        std::fs::write(s.inner.policy.root().join("old.bin"), "old").unwrap();
        let replaces = |name: &str, more: Value| {
            let mut p = json!({ "url": format!("https://h/{name}"), "scheduled_at": later });
            let more = more.as_object().unwrap().clone();
            p.as_object_mut().unwrap().extend(more);
            s.handle("submit", p).unwrap()["replaces"].is_string()
        };
        assert!(!replaces("old.bin", json!({})), "it gets a free name");
        assert!(replaces("old.bin", json!({ "overwrite": "overwrite" })));
        assert!(!replaces("new.bin", json!({ "overwrite": "overwrite" })));
        assert!(replaces("old.bin", json!({ "resume": true })));
        assert!(!replaces("old.bin", json!({ "overwrite": "skip" })));
    }

    /// The submit of a job of this host takes a while (test builds only).
    const SLOW_SUBMIT: &str = "https://slow-submit.test/";

    pub(super) fn hold_submit(job: &DownloadJob) {
        if job.url.starts_with(SLOW_SUBMIT) {
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Two programs may add downloads at the same moment.
    #[test]
    fn jobs_submitted_at_the_same_time_get_their_own_files() {
        const CLIENTS: usize = 4;
        let (s, _dir) = service();
        let later = s.inner.manager.now() + 3600;
        let together = std::sync::Barrier::new(CLIENTS);
        let submit = |client: usize| {
            together.wait();
            let url = format!("{SLOW_SUBMIT}{client}/f.bin");
            let p = json!({ "url": url, "scheduled_at": later });
            let job = s.handle("submit", p).unwrap();
            job["job"]["output"].as_str().unwrap().to_string()
        };
        let mut outputs: Vec<String> = std::thread::scope(|scope| {
            let submit = &submit;
            let clients: Vec<_> = (0..CLIENTS)
                .map(|client| scope.spawn(move || submit(client)))
                .collect();
            clients.into_iter().map(|c| c.join().unwrap()).collect()
        });
        outputs.sort();
        outputs.dedup();
        assert_eq!(outputs.len(), CLIENTS, "two jobs share a file: {outputs:?}");
    }

    #[test]
    fn build_job_places_files_inside_the_root() {
        let (s, dir) = service();
        let root = dir.path().canonicalize().unwrap();
        let job = s
            .build_job(SubmitParams::new("https://example.com/a/file.iso"))
            .unwrap();
        assert_eq!(
            job.output.as_deref(),
            Some(root.join("file.iso").to_str().unwrap())
        );
        std::fs::write(root.join("file.iso"), b"x").unwrap();
        let job = s
            .build_job(SubmitParams::new("https://example.com/a/file.iso"))
            .unwrap();
        assert_eq!(
            job.output.as_deref(),
            Some(root.join("file (1).iso").to_str().unwrap())
        );
        let mut p = SubmitParams::new("magnet:?xt=urn:btih:abc");
        p.dir = Some("t".into());
        let job = s.build_job(p).unwrap();
        assert!(job.output.unwrap().ends_with(std::path::MAIN_SEPARATOR));
    }

    #[test]
    fn build_job_maps_model_rule_and_torrent_options() {
        let (s, dir) = service();
        let root = dir.path().canonicalize().unwrap();
        let mut p = SubmitParams::new("hf://org/repo");
        p.include = vec!["*.safetensors".into()];
        p.exclude = vec!["*.bin".into()];
        p.revision = Some("v1".into());
        p.tags = vec!["Models".into()];
        let job = s.build_job(p).unwrap();
        assert_eq!(job.include, vec!["*.safetensors"]);
        assert_eq!(job.exclude, vec!["*.bin"]);
        assert_eq!(job.revision.as_deref(), Some("v1"));
        assert_eq!(job.tags, vec!["models"]);
        assert!(job.output.unwrap().starts_with(root.to_str().unwrap()));

        let mut p = SubmitParams::new("magnet:?xt=urn:btih:abc");
        p.select = Some("1,3-4".into());
        p.select_glob = vec!["*.mkv".into()];
        p.seed_ratio = Some(1.5);
        p.seed_time_secs = Some(60);
        assert_eq!(
            s.build_job(p.clone()).unwrap().torrent_stall_timeout_secs,
            None,
            "a job that names no time takes the one of the daemon"
        );
        p.torrent_stall_timeout_secs = Some(0);
        let job = s.build_job(p.clone()).unwrap();
        assert_eq!(job.torrent_stall_timeout_secs, Some(0));
        assert_eq!(job.torrent.select.indices, vec![0, 2, 3]);
        assert_eq!(job.torrent.select.globs, vec!["*.mkv"]);
        assert_eq!(job.torrent.seed_ratio, Some(1.5));
        assert_eq!(job.torrent.seed_time_secs, Some(60));
        // The CLI conversion round-trips the torrent options.
        let back = SubmitParams::from_job(&job, &root);
        assert_eq!(back.select.as_deref(), Some("1,3,4"));
        assert_eq!(back.seed_ratio, Some(1.5));
        assert_eq!(back.torrent_stall_timeout_secs, Some(0));
        p.seed_ratio = Some(0.0);
        assert_eq!(s.build_job(p).unwrap_err().code, codes::INVALID_PARAMS);
    }

    #[test]
    fn no_auto_referer_reaches_the_job() {
        let (s, dir) = service();
        // Clients that predate the field leave it to the configuration.
        let old: SubmitParams =
            serde_json::from_value(serde_json::json!({"url": "https://x.example/a"})).unwrap();
        assert_eq!(s.build_job(old).unwrap().auto_referer, None);

        let mut p = SubmitParams::new("https://x.example/a");
        assert!(
            serde_json::to_value(&p)
                .unwrap()
                .get("auto_referer")
                .is_none()
        );
        p.auto_referer = Some(false);
        let job = s.build_job(p).unwrap();
        assert_eq!(job.auto_referer, Some(false));
        let back = SubmitParams::from_job(&job, dir.path());
        assert_eq!(back.auto_referer, Some(false));
    }

    #[test]
    fn tool_directories_need_allow_outside() {
        let (s, _dir) = service();
        let mut p = SubmitParams::new("hf://org/repo");
        p.hf_cache = true;
        assert_eq!(s.build_job(p).unwrap_err().code, codes::PATH_NOT_ALLOWED);
        let err = s
            .build_job(SubmitParams::new("ollama://llama3.2:1b"))
            .unwrap_err();
        assert_eq!(err.code, codes::PATH_NOT_ALLOWED);
        // With `dir`, Ollama saves plain files inside the download directory.
        let mut p = SubmitParams::new("ollama://llama3.2:1b");
        p.dir = Some("models".into());
        assert!(s.build_job(p).unwrap().output.is_some());

        let open = tempfile::tempdir().unwrap();
        let policy = PathPolicy::new(open.path(), true).unwrap();
        let s = Service::new(JobManager::new(crate::Config::default()), policy);
        let mut p = SubmitParams::new("hf://org/repo");
        p.hf_cache = true;
        let job = s.build_job(p).unwrap();
        assert!(job.hf_cache && job.output.is_none());
        let mut p = SubmitParams::new("hf://org/repo");
        p.hf_cache = true;
        p.dir = Some("x".into());
        assert_eq!(s.build_job(p).unwrap_err().code, codes::INVALID_PARAMS);
    }

    /// A service handed its configuration (an embedder, `DaemonOptions::config`)
    /// never swaps it for `config.json` on a client's `config.reload`.
    #[test]
    fn reload_is_refused_for_a_configuration_handed_in() {
        let (s, _dir) = service();
        let mut config = crate::Config::default();
        config.rules_enabled = !config.rules_enabled;
        s.manager().set_config(config.clone());
        let err = s.handle("config.reload", Value::Null).unwrap_err();
        assert_eq!(err.code, codes::INVALID_STATE);
        assert!(err.message.contains("explicit configuration"), "{err}");
        assert_eq!(s.manager().config().rules_enabled, config.rules_enabled);
    }

    #[test]
    fn organized_jobs_stay_inside_the_download_dir() {
        let (s, dir) = service();
        let root = dir.path().canonicalize().unwrap();
        let mut p = SubmitParams::new("http://127.0.0.1:9/disc.iso");
        p.organize = Some(true);
        let job = s.build_job(p).unwrap();
        assert_eq!(job.output, None);
        assert_eq!(job.base_dir.as_deref(), root.to_str());

        // The built-in "Disk Images" rule picks a folder under base_dir.
        let mut job = job;
        let mut ctx = RunContext::new(crate::Config::default());
        let (tags, _) = crate::organize::rules_for(
            &mut job,
            &mut ctx,
            &crate::runner::Reporter::quiet(),
            Protocol::Http,
        )
        .unwrap();
        assert!(tags.is_empty() || tags.iter().all(|t| !t.is_empty()));
        let out = PathBuf::from(job.output.unwrap());
        assert!(out.starts_with(&root), "{}", out.display());
        assert_ne!(out, root);

        // An explicit dir wins unless organize is asked for.
        let mut p = SubmitParams::new("http://127.0.0.1:9/disc.iso");
        p.dir = Some("isos".into());
        let job = s.build_job(p.clone()).unwrap();
        assert!(job.output.is_some() && job.base_dir.is_none());
        p.organize = Some(true);
        let job = s.build_job(p).unwrap();
        assert_eq!(job.base_dir.as_deref(), root.join("isos").to_str());
    }

    #[test]
    fn a_repeated_job_keeps_what_the_first_one_saved() {
        let (s, dir) = service();
        let root = dir.path().canonicalize().unwrap();
        // A completed job: its URL and output, and the path it reported.
        let done = |url: &str, output: Option<&Path>, path: Option<&Path>| {
            let later = s.manager().now() + 3600;
            let id = s
                .manager()
                .submit_scheduled(DownloadJob::new(url), Some(later));
            let mut info = s.manager().get(id).unwrap();
            info.state = DownloadState::Completed;
            info.job.output = output.map(|o| o.to_string_lossy().into_owned());
            info.path = path.map(|p| p.to_string_lossy().into_owned());
            info
        };
        let output = |info: &JobInfo, replace| {
            let job = s.repeat_job(info, replace).unwrap();
            assert_eq!(job.duplicates, Some(DuplicatePolicy::Download));
            job.output.map(PathBuf::from)
        };
        let in_root = |name: &str| Some(root.join(name));

        // The server chose the name.
        std::fs::write(root.join("report.pdf"), b"x").unwrap();
        let file = done(
            "http://127.0.0.1:9/get?id=1",
            Some(&root.join("get")),
            Some(&root.join("report.pdf")),
        );
        assert_eq!(output(&file, false), in_root("report (1).pdf"));
        assert_eq!(output(&file, true), in_root("report.pdf"));
        // Gone since: nothing to keep.
        std::fs::remove_file(root.join("report.pdf")).unwrap();
        assert_eq!(output(&file, false), in_root("report.pdf"));

        // Kinds that save into a folder.
        let model = root.join("Llama-3.2-1B");
        std::fs::create_dir(&model).unwrap();
        let hf = done("hf://org/Llama-3.2-1B", Some(&root), Some(&model));
        assert_eq!(output(&hf, false), in_root("Llama-3.2-1B (1)"));
        assert_eq!(output(&hf, true), in_root(""));
        let again = root.join("Llama-3.2-1B (1)");
        std::fs::create_dir_all(again.join("Llama-3.2-1B")).unwrap();
        let hf = done(
            "hf://org/Llama-3.2-1B",
            Some(&again),
            Some(&again.join("Llama-3.2-1B")),
        );
        assert_eq!(output(&hf, false), in_root("Llama-3.2-1B (2)"));
        // In the folder a smart rule chose.
        std::fs::create_dir(root.join("Movies")).unwrap();
        let clip = root.join("Movies").join("clip.mp4");
        std::fs::write(&clip, b"x").unwrap();
        let mut video = done("https://youtu.be/abc", None, Some(&clip));
        video.job.base_dir = Some(root.to_string_lossy().into_owned());
        assert_eq!(
            output(&video, false),
            Some(root.join("Movies").join("clip"))
        );
        assert_eq!(output(&video, true), None, "the rule chooses again");
        let magnet = done("magnet:?xt=urn:btih:abc", Some(&root), None);
        assert_eq!(output(&magnet, false), in_root("torrent"));
        let list = done("http://127.0.0.1:9/set.meta4", Some(&root), None);
        std::fs::create_dir(root.join("set")).unwrap();
        assert_eq!(output(&list, false), in_root("set (1)"));

        // Saved by a daemon with another download directory, or in the
        // models directory of Ollama.
        let other = tempfile::tempdir().unwrap();
        let out = other.path().join("a.bin");
        let ollama = done("ollama://llama3.2:1b", None, None);
        for replace in [false, true] {
            for info in [
                &done("http://127.0.0.1:9/a.bin", Some(&out), Some(&out)),
                &ollama,
            ] {
                let err = s.repeat_job(info, replace).unwrap_err();
                assert_eq!(err.code, codes::PATH_NOT_ALLOWED);
            }
        }
    }

    #[test]
    fn build_job_rejects_bad_input() {
        let (s, _dir) = service();
        let bad = |f: &dyn Fn(&mut SubmitParams)| {
            let mut p = SubmitParams::new("https://example.com/f");
            f(&mut p);
            s.build_job(p).unwrap_err().code
        };
        assert_eq!(
            bad(&|p| p.dir = Some("../x".into())),
            codes::PATH_NOT_ALLOWED
        );
        assert_eq!(bad(&|p| p.dir = Some("/".into())), codes::PATH_NOT_ALLOWED);
        assert_eq!(
            bad(&|p| p.filename = Some("../../etc/passwd".into())),
            codes::PATH_NOT_ALLOWED
        );
        assert_eq!(
            bad(&|p| p.url = "file:///etc/passwd".into()),
            codes::INVALID_PARAMS
        );
        assert_eq!(
            bad(&|p| p.url = "/etc/passwd".into()),
            codes::INVALID_PARAMS
        );
        assert_eq!(
            bad(&|p| p.headers = vec![("X".into(), "a\r\nEvil: 1".into())]),
            codes::INVALID_PARAMS
        );
        assert_eq!(
            bad(&|p| p.sha256 = Some("zz".into())),
            codes::INVALID_PARAMS
        );
    }

    /// A manager on a fake clock (Unix seconds) shared with the test.
    fn clocked_manager(t0: u64) -> (JobManager, Arc<std::sync::atomic::AtomicU64>) {
        let m = JobManager::new(crate::Config::default());
        m.set_record_history(false);
        let clock = Arc::new(std::sync::atomic::AtomicU64::new(t0));
        let c = clock.clone();
        m.set_clock(move || c.load(Ordering::SeqCst));
        (m, clock)
    }

    const NOW: u64 = 1_800_000_000;
    /// Refused connection: a job that starts fails at once, offline.
    const DEAD_URL: &str = "http://127.0.0.1:9/f.bin";

    #[test]
    fn submit_validates_scheduled_at() {
        let dir = tempfile::tempdir().unwrap();
        let (m, _clock) = clocked_manager(NOW);
        let s = Service::new(m, PathPolicy::new(dir.path(), false).unwrap());
        let submit = |at: u64| s.handle("submit", json!({"url": DEAD_URL, "scheduled_at": at}));

        // In the past beyond the grace, or absurdly far ahead (milliseconds).
        let past = submit(NOW - protocol::SCHEDULE_PAST_GRACE_SECS - 1).unwrap_err();
        assert_eq!(past.code, codes::INVALID_PARAMS);
        assert!(past.message.contains("in the past"), "{}", past.message);
        let ms = submit(NOW * 1000).unwrap_err();
        assert_eq!(ms.code, codes::INVALID_PARAMS);
        assert!(s.manager().list().is_empty(), "a rejected job was queued");

        // Within the grace: accepted and started now.
        let job = submit(NOW - 5).unwrap();
        assert_eq!(job["scheduled_at"], NOW - 5);
        let id = job["id"].as_u64().unwrap();
        let done = s.manager().wait(id, Some(Duration::from_secs(30))).unwrap();
        assert!(done.started_at.is_some());

        // In the future: queued, waiting, visible in the snapshot and list.
        let job = submit(NOW + 3600).unwrap();
        assert_eq!(job["state"], "queued");
        assert_eq!(job["scheduled_at"], NOW + 3600);
        assert!(job["started_at"].is_null());
        let listed = s.handle("list", json!({"states": ["queued"]})).unwrap();
        assert_eq!(listed["jobs"][0]["scheduled_at"], NOW + 3600);

        // Cancel before the time: it never starts.
        let id = job["id"].as_u64().unwrap();
        let cancelled = s.handle("cancel", json!({"id": id})).unwrap();
        assert_eq!(cancelled["state"], "cancelled");
        assert!(cancelled["started_at"].is_null());
    }

    #[test]
    fn schedules_survive_a_restart_without_firing_early() {
        let config = tempfile::tempdir().unwrap();
        let downloads = tempfile::tempdir().unwrap();
        let db = config.path().join("jobs.db");
        let policy = || PathPolicy::new(downloads.path(), false).unwrap();
        let logger = || Arc::new(Logger::disabled());

        // First daemon: two scheduled jobs; one will be cancelled.
        let (m, _clock) = clocked_manager(NOW);
        let s = Service::with_store(m, policy(), JobStore::open(&db).unwrap(), logger());
        let persist = s.start_persistence().unwrap();
        let submit = |at: u64| -> u64 {
            s.handle("submit", json!({"url": DEAD_URL, "scheduled_at": at}))
                .unwrap()["id"]
                .as_u64()
                .unwrap()
        };
        let soon = submit(NOW + 600);
        let later = submit(NOW + 7200);
        let dropped = submit(NOW + 900);
        s.handle("cancel", json!({"id": dropped})).unwrap();
        // What `kget daemon stop` does: pause the active jobs, then save.
        persist.stop();
        let active: HashSet<JobId> = s
            .manager()
            .list()
            .into_iter()
            .filter(|j| !j.state.is_finished())
            .map(|j| j.id)
            .collect();
        assert_eq!(active.len(), 2);
        for id in &active {
            s.manager().pause(*id).unwrap();
        }
        s.save_for_restart(&active);
        drop(s);

        // Second daemon, 5 minutes later: nothing is due yet.
        let (m, clock) = clocked_manager(NOW + 300);
        let s = Service::with_store(m, policy(), JobStore::open(&db).unwrap(), logger());
        assert_eq!(s.restore_saved(), 3);
        let m = s.manager();
        for (id, at) in [(soon, NOW + 600), (later, NOW + 7200)] {
            let info = m.get(id).unwrap();
            assert_eq!(info.state, DownloadState::Queued, "job {id}");
            assert_eq!(info.scheduled_at, Some(at));
            assert!(info.started_at.is_none(), "job {id} started early");
        }
        assert_eq!(m.get(dropped).unwrap().state, DownloadState::Cancelled);
        assert_eq!(m.running(), 0);

        // At the first job's time only that one starts.
        clock.store(NOW + 600, Ordering::SeqCst);
        m.poll_schedule();
        assert!(
            m.wait(soon, Some(Duration::from_secs(30)))
                .unwrap()
                .started_at
                .is_some()
        );
        let later_info = m.get(later).unwrap();
        assert!(later_info.started_at.is_none());
        assert!(later_info.is_waiting_for_schedule(m.now()));
        // The cancelled job stays cancelled even after its time.
        clock.store(NOW + 1000, Ordering::SeqCst);
        m.poll_schedule();
        assert!(m.get(dropped).unwrap().started_at.is_none());
    }

    #[test]
    fn throttle_switches_metered_mode_and_survives_a_restart() {
        let config = tempfile::tempdir().unwrap();
        let downloads = tempfile::tempdir().unwrap();
        let db = config.path().join("jobs.db");
        let open = || {
            let m = JobManager::new(crate::Config::default());
            m.set_record_history(false);
            Service::with_store(
                m,
                PathPolicy::new(downloads.path(), false).unwrap(),
                JobStore::open(&db).unwrap(),
                Arc::new(Logger::disabled()),
            )
        };

        let s = open();
        let st = s.handle("throttle.get", Value::Null).unwrap();
        assert_eq!(st["metered"]["on"], false);
        assert!(st["limit"].is_null() && st["profile"].is_null());

        // Defaults come from the config (256 KiB/s in limit mode).
        let st = s.handle("throttle.set", json!({"on": true})).unwrap();
        assert_eq!(st["metered"]["mode"], "limit");
        assert_eq!(st["limit"], crate::bandwidth::DEFAULT_METERED_LIMIT);
        let st = s
            .handle("throttle.set", json!({"on": true, "mode": "pause"}))
            .unwrap();
        assert_eq!(st["paused"], true);
        for bad in [
            json!({}),
            json!({"on": true, "limit": 0}),
            json!({"on": true, "mode": "slow"}),
            json!({"on": true, "x": 1}),
        ] {
            assert_eq!(
                s.handle("throttle.set", bad.clone()).unwrap_err().code,
                codes::INVALID_PARAMS,
                "{bad}"
            );
        }
        drop(s);

        // Next start: still paused, so a restored job does not start.
        let s = open();
        s.restore_saved();
        assert!(s.manager().metered().pauses());
        let id = s.handle("submit", json!({"url": DEAD_URL})).unwrap()["id"]
            .as_u64()
            .unwrap();
        s.manager().poll_schedule();
        assert!(s.manager().get(id).unwrap().started_at.is_none());

        let st = s.handle("throttle.set", json!({"on": false})).unwrap();
        assert_eq!(st["metered"]["on"], false);
        assert!(
            s.manager()
                .wait(id, Some(Duration::from_secs(30)))
                .unwrap()
                .started_at
                .is_some()
        );
        drop(s);
        let s = open();
        s.restore_saved();
        assert!(!s.manager().metered().on);
    }

    #[test]
    fn unknown_methods_and_ids() {
        let (s, _dir) = service();
        assert_eq!(
            s.handle("nope", Value::Null).unwrap_err().code,
            codes::METHOD_NOT_FOUND
        );
        assert_eq!(
            s.handle("get", json!({"id": 9})).unwrap_err().code,
            codes::JOB_NOT_FOUND
        );
        assert_eq!(
            s.handle("get", Value::Null).unwrap_err().code,
            codes::INVALID_PARAMS
        );
        let v = s.handle("version", Value::Null).unwrap();
        assert_eq!(v["protocol"], PROTOCOL_VERSION);
    }

    fn wait_until(what: &str, mut ok: impl FnMut() -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        while !ok() {
            assert!(std::time::Instant::now() < deadline, "timed out: {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// A job that fails at once: nothing listens on port 9 of localhost.
    fn submit_failing(s: &Service) -> JobId {
        let v = s
            .handle(
                "submit",
                json!({"url": "http://127.0.0.1:9/x.bin", "retries": 1, "timeout": 2}),
            )
            .unwrap();
        v["id"].as_u64().unwrap()
    }

    #[test]
    fn when_done_set_validates_and_survives_a_restart() {
        let config = tempfile::tempdir().unwrap();
        let downloads = tempfile::tempdir().unwrap();
        let db = config.path().join("jobs.db");
        let open = || {
            let m = JobManager::new(crate::Config::default());
            m.set_record_history(false);
            Service::with_store(
                m,
                PathPolicy::new(downloads.path(), false).unwrap(),
                JobStore::open(&db).unwrap(),
                Arc::new(Logger::disabled()),
            )
        };
        let s = open();
        let st = s.handle("when_done.get", Value::Null).unwrap();
        assert_eq!(st["setting"]["action"], "off");
        assert!(st["pending"].is_null());
        for bad in [
            json!({}),
            json!({"action": "reboot"}),
            json!({"action": "command"}),
            json!({"action": "command", "command": []}),
            json!({"action": "shutdown", "command": ["x"]}),
            json!({"action": "sleep", "x": 1}),
        ] {
            let e = s.handle("when_done.set", bad.clone());
            assert_eq!(e.unwrap_err().code, codes::INVALID_PARAMS, "{bad}");
        }
        let st = s
            .handle(
                "when_done.set",
                json!({"action": "command", "command": ["notify-send", "done"], "always": true}),
            )
            .unwrap();
        assert_eq!(st["setting"]["command"], json!(["notify-send", "done"]));
        let st = s.handle("when_done.cancel", Value::Null).unwrap();
        assert_eq!(st["cancelled"], false);
        drop(s);

        let s = open();
        s.restore_saved();
        let st = s.handle("when_done.get", Value::Null).unwrap();
        assert_eq!(st["setting"]["action"], "command");
        assert_eq!(st["setting"]["always"], true);
        assert!(protocol::METHODS.contains(&"when_done.set"));
    }

    #[cfg(unix)]
    #[test]
    fn a_finished_queue_runs_the_command_once() {
        let (s, dir) = service();
        let marker = dir.path().join("queue-done");
        let watch = s.start_when_done().unwrap();
        s.handle(
            "when_done.set",
            json!({"action": "command", "command": ["touch", marker.to_str().unwrap()]}),
        )
        .unwrap();
        submit_failing(&s);
        wait_until("the command ran", || marker.exists());
        wait_until("the run was recorded", || {
            s.when_done().status().last.is_some()
        });
        let st = s.when_done().status();
        assert!(st.last.as_ref().unwrap().ok, "{st:?}");
        // Once: the setting is back to off and the next queue does nothing.
        assert_eq!(st.setting.action, WhenDoneAction::Off);
        std::fs::remove_file(&marker).unwrap();
        let id = submit_failing(&s);
        wait_until("the second job failed", || {
            s.manager().get(id).unwrap().state == DownloadState::Failed
        });
        std::thread::sleep(Duration::from_millis(600));
        assert!(!marker.exists());
        watch.stop();
    }

    /// `remove` accepts a paused job and sends only `Removed`: removing
    /// the last paused job ends the queue too. Removing a job that had
    /// already finished does not fire.
    #[cfg(unix)]
    #[test]
    fn removing_the_last_paused_job_finishes_the_queue() {
        let (s, dir) = service();
        let marker = dir.path().join("queue-done");
        let watch = s.start_when_done().unwrap();
        let done = submit_failing(&s);
        wait_until("the first job failed", || {
            s.manager().get(done).unwrap().state == DownloadState::Failed
        });
        // A job that never starts: scheduled an hour ahead, then paused.
        let at = super::super::unix_now() + 3600;
        let v = s
            .handle(
                "submit",
                json!({"url": "http://127.0.0.1:9/y.bin", "scheduled_at": at}),
            )
            .unwrap();
        let held = v["id"].as_u64().unwrap();
        s.handle("pause", json!({"id": held})).unwrap();
        s.handle(
            "when_done.set",
            json!({"action": "command", "command": ["touch", marker.to_str().unwrap()]}),
        )
        .unwrap();
        // Removing the finished job: the paused one still waits.
        s.handle("remove", json!({"id": done})).unwrap();
        std::thread::sleep(Duration::from_millis(600));
        assert!(!marker.exists());
        s.handle("remove", json!({"id": held})).unwrap();
        wait_until("the command ran", || marker.exists());
        watch.stop();
    }

    #[test]
    fn shutdown_counts_down_and_tests_never_power_off() {
        if std::env::var_os(crate::when_done::POWER_COMMAND_ENV).is_some() {
            return;
        }
        let (s, _dir) = service();
        s.when_done().set_countdown(Duration::ZERO);
        let watch = s.start_when_done().unwrap();
        s.handle("when_done.set", json!({"action": "shutdown"}))
            .unwrap();
        submit_failing(&s);
        wait_until("the shutdown was tried", || {
            s.when_done().status().last.is_some()
        });
        // The test gate refused it; the refusal is recorded, not hidden.
        let last = s.when_done().status().last.unwrap();
        assert_eq!(last.action, WhenDoneAction::Shutdown);
        assert!(!last.ok);
        assert!(
            last.message.contains("never shuts down"),
            "{}",
            last.message
        );
        watch.stop();
    }

    #[test]
    fn a_countdown_can_be_cancelled() {
        let (s, _dir) = service();
        let watch = s.start_when_done().unwrap();
        s.handle("when_done.set", json!({"action": "sleep"}))
            .unwrap();
        submit_failing(&s);
        wait_until("the countdown started", || s.when_done().has_pending());
        let st = s.handle("when_done.get", Value::Null).unwrap();
        assert_eq!(st["pending"]["action"], "sleep");
        let st = s.handle("when_done.cancel", Value::Null).unwrap();
        assert_eq!(st["cancelled"], true);
        assert!(st["pending"].is_null());
        assert_eq!(st["setting"]["action"], "off");
        assert!(s.when_done().status().last.is_none());
        watch.stop();
    }
}
