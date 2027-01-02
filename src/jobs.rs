//! Central job service: a download queue with bounded concurrency.
//!
//! [`JobManager`] owns every download submitted by any client (GUI, daemon,
//! MCP server, TUI…). It assigns a unique [`JobId`] to each job, starts at
//! most [`max_concurrent`](JobManager::max_concurrent) of them at a time and
//! broadcasts [`JobEvent`]s to any number of subscribers, each with its own
//! channel.
//!
//! Jobs run through the same dispatcher as the CLI ([`crate::runner`]), so
//! protocols, resume, checksums, history and extraction behave the same.
//!
//! The manager is cheap to clone (`Arc` inside) and `Send + Sync`, so a
//! daemon can share it across threads.
//!
//! # Scheduled jobs
//!
//! [`submit_scheduled`](JobManager::submit_scheduled) queues a job that must
//! not start before a given time. Until then it is `Queued` with
//! [`JobInfo::scheduled_at`] in the future and does not take a slot; a timer
//! thread moves it into the run queue when its time comes. The clock is
//! replaceable ([`JobManager::set_clock`]) so tests never wait in real time.
//!
//! # Bandwidth
//!
//! Every job shares one [`RateLimiter`](crate::bandwidth::RateLimiter). The
//! manager sets its limit from the time-of-day profiles in
//! `config.bandwidth` (the same timer thread switches ranges on time) or from
//! metered mode ([`JobManager::set_metered`]); running downloads follow the
//! new limit without restarting. See [`crate::bandwidth`].
//!
//! # Example
//!
//! ```rust,no_run
//! use kget::jobs::{DownloadState, JobEvent, JobManager};
//! use kget::runner::DownloadJob;
//!
//! let manager = JobManager::new(kget::Config::default());
//! let events = manager.subscribe();
//!
//! let id = manager.submit(DownloadJob::new("https://example.com/file.iso"));
//! for event in events {
//!     if let JobEvent::State { id: job, state, .. } = event
//!         && job == id
//!         && state.is_finished()
//!     {
//!         println!("{job} finished: {state}");
//!         break;
//!     }
//! }
//! ```

use crate::bandwidth::{self, BandwidthProfile, MeteredState, RateLimiter};
use crate::config::Config;
use crate::events::{JsonEvent, Phase};
use crate::protocol::Protocol;
use crate::runner::{self, DownloadJob, Outcome, Reporter, RunContext};
use crate::utils;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Identifier of one download job, unique within a [`JobManager`].
pub type JobId = u64;

/// Concurrency used by [`JobManager::new`].
pub const DEFAULT_MAX_CONCURRENT: usize = 3;

/// Longest the scheduler sleeps before looking at the clock again, so a
/// changed system clock or a machine waking from sleep is noticed.
const SCHEDULER_TICK: Duration = Duration::from_secs(30);

/// Source of the current time in Unix seconds (see [`JobManager::set_clock`]).
pub type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;

// ============================================================================
// Public types
// ============================================================================

/// Lifecycle state of a job.
///
/// ```text
/// Queued ──> Running ──> (Verifying) ──> Completed
///   │           │                    └─> Failed
///   │           ├──> Paused ──(resume)──> Queued
///   └───────────┴──> Cancelled ─(resume)─> Queued
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadState {
    /// Waiting for a free slot
    Queued,
    /// Transferring data
    Running,
    /// Checking the checksum of the downloaded file
    Verifying,
    /// Stopped by [`JobManager::pause`]; partial data is kept
    Paused,
    /// Stopped by [`JobManager::cancel`]; partial data is kept
    Cancelled,
    /// Finished successfully
    Completed,
    /// Finished with an error
    Failed,
}

impl DownloadState {
    /// Lowercase name (`"queued"`, `"running"`, …).
    pub fn as_str(&self) -> &'static str {
        match self {
            DownloadState::Queued => "queued",
            DownloadState::Running => "running",
            DownloadState::Verifying => "verifying",
            DownloadState::Paused => "paused",
            DownloadState::Cancelled => "cancelled",
            DownloadState::Completed => "completed",
            DownloadState::Failed => "failed",
        }
    }

    /// `Running` or `Verifying`.
    pub fn is_active(&self) -> bool {
        matches!(self, DownloadState::Running | DownloadState::Verifying)
    }

    /// The job is not queued or running (it can be resumed or removed).
    pub fn is_finished(&self) -> bool {
        matches!(
            self,
            DownloadState::Paused
                | DownloadState::Cancelled
                | DownloadState::Completed
                | DownloadState::Failed
        )
    }
}

impl fmt::Display for DownloadState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.as_str())
    }
}

/// Latest progress of a job.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct JobProgress {
    /// Bytes downloaded
    pub bytes: u64,
    /// Total size, when known
    pub total: Option<u64>,
    /// 0.0 – 100.0, when known
    pub percent: Option<f64>,
    /// Current speed in bytes per second
    pub speed_bps: u64,
    /// Estimated seconds remaining
    pub eta_secs: Option<u64>,
    /// Latest swarm statistics of a torrent job (peers, upload, ratio,
    /// seeding state)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub torrent: Option<crate::events::TorrentStats>,
}

/// Snapshot of a job, returned by [`JobManager::get`] and [`JobManager::list`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobInfo {
    /// Id assigned by the manager
    pub id: JobId,
    /// What to download
    pub job: DownloadJob,
    /// Protocol used (forced or detected)
    pub protocol: Protocol,
    /// Current state
    pub state: DownloadState,
    /// Unix timestamp (seconds) of [`JobManager::submit`]
    pub created_at: u64,
    /// Unix timestamp (seconds) of the latest start
    pub started_at: Option<u64>,
    /// Unix timestamp (seconds) of the latest finish
    pub finished_at: Option<u64>,
    /// Latest progress
    pub progress: JobProgress,
    /// Where the data was saved (single-file downloads)
    pub path: Option<String>,
    /// The file at `path` was there before the job, which did not download
    /// it: do not delete it with the job. `None` (jobs saved before KGet
    /// 1.10, or not finished) means it is not known.
    #[serde(default)]
    pub kept_existing: Option<bool>,
    /// Error message of a failed job
    pub error: Option<String>,
    /// The data was handed to an external application (system torrent client)
    pub handed_off: bool,
    /// Unix timestamp (seconds) before which the job does not start. A
    /// `Queued` job whose time is still in the future is waiting for it.
    /// Snapshots written before KGet 1.9 have no such field.
    #[serde(default)]
    pub scheduled_at: Option<u64>,
    /// Paused by metered mode in `pause` mode (not by a client); turning
    /// metered mode off resumes it
    #[serde(default)]
    pub metered_pause: bool,
    /// The queue no longer has the whole link of this completed job: a secret
    /// in it was not kept (see [`crate::privacy`]), so it cannot be repeated.
    /// `false` while the link is whole, also when `job.url` is shown with
    /// `***` in it.
    #[serde(default)]
    pub link_secret_removed: bool,
    /// Which file at its output the job may replace: the one that was there
    /// when it was submitted, or the one it downloaded. An opaque mark of
    /// that very file. A job that finds any other file there when it starts
    /// gets a free name. `None`: no file, as in jobs saved before KGet 1.10.
    #[serde(default)]
    pub replaces: Option<String>,
}

impl JobInfo {
    /// The job is queued and waits for its scheduled time (`now` in Unix
    /// seconds).
    pub fn is_waiting_for_schedule(&self, now: u64) -> bool {
        self.state == DownloadState::Queued && self.scheduled_at.is_some_and(|at| at > now)
    }
}

/// Event broadcast to every subscriber of a [`JobManager`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum JobEvent {
    /// A job changed state (including `Queued` when it is submitted or
    /// resumed). `error` is set for `Failed`.
    State {
        id: JobId,
        state: DownloadState,
        error: Option<String>,
    },
    /// A download event — the same objects `kget --jsonl` prints
    /// (`started`, `progress`, `status`, `verified`, `saved`, `error`…).
    Download { id: JobId, event: JsonEvent },
    /// A finished job was removed with [`JobManager::remove`].
    Removed { id: JobId },
}

impl JobEvent {
    /// The job this event belongs to.
    pub fn id(&self) -> JobId {
        match self {
            JobEvent::State { id, .. }
            | JobEvent::Download { id, .. }
            | JobEvent::Removed { id } => *id,
        }
    }
}

/// Global bandwidth state, returned by [`JobManager::bandwidth_status`] (and
/// the daemon's `throttle.get`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BandwidthStatus {
    /// Metered mode as switched at run time
    pub metered: MeteredState,
    /// Global limit in force now (bytes per second, `None` = unlimited)
    pub limit: Option<u64>,
    /// The queue is held by metered mode in `pause` mode
    pub paused: bool,
    /// Time-of-day profile in force (`None` outside every range, or while
    /// metered mode decides)
    pub profile: Option<BandwidthProfile>,
    /// When the profile in force may change next (Unix seconds, local
    /// clock reading; `None` without profiles)
    pub next_change_at: Option<u64>,
}

/// Error returned by [`JobManager`] operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobError {
    /// No job with this id
    NotFound(JobId),
    /// The operation is not allowed in the job's current state
    InvalidState {
        id: JobId,
        state: DownloadState,
        action: &'static str,
    },
}

impl fmt::Display for JobError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            JobError::NotFound(id) => write!(f, "No job with id {id}"),
            JobError::InvalidState { id, state, action } => {
                write!(f, "Cannot {action} job {id}: it is {state}")
            }
        }
    }
}

impl std::error::Error for JobError {}

// ============================================================================
// Manager
// ============================================================================

/// Download queue with bounded concurrency and event fan-out.
///
/// See the [module documentation](self) for an example.
#[derive(Clone)]
pub struct JobManager {
    inner: Arc<Inner>,
    /// Shared by every clone; when the last one is dropped the manager is
    /// closed (see [`Handles`])
    _handles: Arc<Handles>,
}

/// Dropped with the last [`JobManager`] clone. The scheduler thread may still
/// hold `Inner` for a while, so this marks the manager closed and wakes the
/// thread, which then exits without starting scheduled jobs.
struct Handles(Weak<Inner>);

impl Drop for Handles {
    fn drop(&mut self) {
        if let Some(inner) = self.0.upgrade() {
            inner.lock().closed = true;
            inner.timer.notify_all();
        }
    }
}

impl fmt::Debug for JobManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let st = self.inner.lock();
        f.debug_struct("JobManager")
            .field("jobs", &st.jobs.len())
            .field("queued", &st.queue.len())
            .field("scheduled", &st.scheduled.len())
            .field("running", &st.running)
            .field("max_concurrent", &st.max_concurrent)
            .finish()
    }
}

/// A job as the daemon keeps it on the disk: what clients see of it, and the
/// mark of its partial data (see `Entry::partial`), which they do not.
pub(crate) type Saved = (JobInfo, Option<String>);

/// The mark of a job whose partial data nothing is known about: one that
/// KGet 1.10.0 or older saved, or that [`JobManager::restore`] was given.
pub(crate) fn not_known() -> Option<String> {
    Some(String::new())
}

/// Saves the job that the function gives, at once.
pub(crate) type Saver = Arc<dyn Fn(&dyn Fn() -> Option<Saved>) + Send + Sync>;

struct Inner {
    state: Mutex<State>,
    changed: Condvar,
    /// Wakes the scheduler thread when the earliest scheduled time changes
    timer: Condvar,
    /// Global limit shared by every job
    limiter: RateLimiter,
    subscribers: Mutex<Vec<Sender<JobEvent>>>,
    /// See [`JobManager::set_saver`]
    saver: Mutex<Option<Saver>>,
    next_id: AtomicU64,
}

struct State {
    config: Config,
    record_history: bool,
    max_concurrent: usize,
    running: usize,
    queue: VecDeque<JobId>,
    /// Queued jobs waiting for their time, earliest first
    scheduled: BTreeSet<(u64, JobId)>,
    /// The scheduler thread is alive
    timer_running: bool,
    /// Every `JobManager` handle is gone: scheduled jobs never start
    closed: bool,
    /// Metered mode as switched at run time
    metered: MeteredState,
    clock: Clock,
    jobs: BTreeMap<JobId, Entry>,
    /// Jobs by [`Entry::file`]
    files: Index<PathBuf>,
    /// Jobs by their output path, see [`output_key`]
    outputs: Index<PathBuf>,
    /// Jobs by the file name of their URL, see [`folded`]
    url_names: Index<String>,
    /// Completed jobs so far
    completed: u64,
}

/// Which jobs have a name, so that a new job does not look at all of them:
/// with thousands queued, that made each one slower than the last (KGE-163).
/// [`State::insert`], [`State::take`] and [`State::rename`] keep it.
struct Index<K>(HashMap<K, Vec<JobId>>);

impl<K> Default for Index<K> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}

impl<K: Eq + std::hash::Hash> Index<K> {
    fn add(&mut self, key: K, id: JobId) {
        self.0.entry(key).or_default().push(id);
    }

    fn forget<Q>(&mut self, key: &Q, id: JobId)
    where
        K: std::borrow::Borrow<Q>,
        Q: Eq + std::hash::Hash + ?Sized,
    {
        if let Some(ids) = self.0.get_mut(key) {
            ids.retain(|other| *other != id);
            if ids.is_empty() {
                self.0.remove(key);
            }
        }
    }

    fn get<'a, Q>(
        &'a self,
        key: &Q,
        jobs: &'a BTreeMap<JobId, Entry>,
    ) -> impl Iterator<Item = &'a Entry>
    where
        K: std::borrow::Borrow<Q>,
        Q: Eq + std::hash::Hash + ?Sized,
    {
        let ids = self.0.get(key).into_iter().flatten();
        ids.filter_map(|id| jobs.get(id))
    }
}

/// A name or path for comparing: names that differ only in case are one file
/// on macOS and Windows.
fn folded(name: &str) -> String {
    name.to_lowercase()
}

/// A path and not text, so that `dir` and `dir/` are the same output.
fn output_key(output: &str) -> PathBuf {
    folded(output).into()
}

fn url_name(url: &str) -> String {
    folded(&utils::get_filename_from_url_or_default(url, "download"))
}

impl State {
    fn insert(&mut self, id: JobId, entry: Entry) {
        let job = &entry.info.job;
        let output = job.output.as_deref().map(output_key);
        let (name, file) = (url_name(&job.url), entry.file.clone());
        self.jobs.insert(id, entry);
        self.url_names.add(name, id);
        if let Some(output) = output {
            self.outputs.add(output, id);
        }
        if let Some(file) = file {
            self.files.add(file, id);
        }
    }

    fn take(&mut self, id: JobId) -> Option<Entry> {
        let entry = self.jobs.remove(&id)?;
        let job = &entry.info.job;
        self.url_names.forget(&url_name(&job.url), id);
        if let Some(output) = &job.output {
            self.outputs.forget(&output_key(output), id);
        }
        if let Some(file) = &entry.file {
            self.files.forget(file, id);
        }
        Some(entry)
    }

    /// Job `id` writes to `file`, and to `output` if it is a new one.
    fn rename(&mut self, id: JobId, file: PathBuf, output: Option<String>) {
        let Some(entry) = self.jobs.get_mut(&id) else {
            return;
        };
        if let Some(old) = entry.file.replace(file.clone()) {
            self.files.forget(&old, id);
        }
        self.files.add(file, id);
        if let Some(output) = output {
            let key = output_key(&output);
            if let Some(old) = entry.info.job.output.replace(output) {
                self.outputs.forget(&output_key(&old), id);
            }
            self.outputs.add(key, id);
        }
    }

    /// Put a queued job in the run queue, or in the schedule when its time
    /// (`at`) is still in the future. Returns `true` when it was scheduled.
    fn enqueue(&mut self, id: JobId, at: Option<u64>) -> bool {
        match at {
            Some(at) if at > (self.clock)() => {
                self.scheduled.insert((at, id));
                true
            }
            _ => {
                self.queue.push_back(id);
                false
            }
        }
    }

    /// Job `id` starts and will write to the file of `job`, its smart rules
    /// applied. When that file belongs to another job, give this one
    /// `name (1).ext`, as the daemon does.
    ///
    /// It belongs to a job that started and is not finished, to a paused one
    /// (but its own URL continues it), to a cancelled or failed one while its
    /// `.part` is there, and to one that completed while this one waited in
    /// the queue.
    ///
    /// The file on the disk (`there`, its [`file_mark`]) is also left alone,
    /// unless the job is to replace that very file ([`JobInfo::replaces`]):
    /// its own partial data is in a `.part`. The owner may be gone from the
    /// list, or no job at all, and older versions gave two jobs the same name.
    ///
    /// `folder` is the [`utils::real_folder`] of that file.
    fn place(&mut self, id: JobId, job: &mut DownloadJob, folder: &Path, there: Option<&str>) {
        let Some(entry) = self.jobs.get(&id) else {
            return;
        };
        let foreign = there.is_some_and(|mark| !is_marked(mark, entry.info.replaces.as_deref()))
            && match job.overwrite {
                crate::OverwritePolicy::Overwrite => true,
                crate::OverwritePolicy::Rename => runner::needs_free_name(job),
                crate::OverwritePolicy::Skip => false,
            };
        let Some(file) = runner::target_file(job) else {
            return;
        };
        let (key, free) = self.free_name(id, job, &file, folder, foreign);
        if let Some(free) = &free {
            job.output = Some(free.clone());
        }
        // The policy for the engine. With plain HTTP the server may give
        // another name, and `Rename` still has to look at it. But a file of
        // the job itself is replaced, under the name it has.
        // FTP and SFTP continue any `.part` unless the policy is `Overwrite`,
        // and only `resume` says that it is the job's.
        let own = there.is_some() && !foreign && free.is_none();
        let settled = match (job.overwrite, job.protocol()) {
            (crate::OverwritePolicy::Rename, Protocol::Ftp | Protocol::Sftp) => true,
            (crate::OverwritePolicy::Skip, Protocol::Ftp | Protocol::Sftp) => there.is_none(),
            (crate::OverwritePolicy::Rename, _) if own && runner::needs_free_name(job) => {
                job.output = Some(file.to_string_lossy().into_owned());
                true
            }
            _ => false,
        };
        if settled {
            job.overwrite = crate::OverwritePolicy::Overwrite;
        }
        self.rename(id, key, free);
    }

    /// The key of `file` for [`Entry::file`], or of `name (1).ext` and that
    /// path, when the file there is `foreign` or another job has the name.
    fn free_name(
        &self,
        id: JobId,
        job: &DownloadJob,
        file: &Path,
        folder: &Path,
        foreign: bool,
    ) -> (PathBuf, Option<String>) {
        let waited_from = self.jobs.get(&id).map_or(0, |e| e.waited_from);
        let key_of = |p: &Path| utils::name_key(&folder.join(p.file_name().unwrap_or_default()));
        let mut key = key_of(file);
        let taken = |key: &PathBuf, path: &Path| {
            self.files.get(key, &self.jobs).any(|e| {
                let same_url = e.info.job.url == job.url;
                e.info.id != id
                    && match e.info.state {
                        DownloadState::Paused => !same_url,
                        DownloadState::Completed => {
                            !same_url
                                && job.overwrite != crate::OverwritePolicy::Skip
                                && e.completed.is_some_and(|n| n > waited_from)
                        }
                        DownloadState::Cancelled | DownloadState::Failed => {
                            !same_url && has_part(path)
                        }
                        DownloadState::Queued
                        | DownloadState::Running
                        | DownloadState::Verifying => true,
                    }
            })
        };
        let mut free = None;
        if foreign || taken(&key, file) {
            let path = utils::numbered_path(file, |p| taken(&key_of(p), p) || utils::is_taken(p));
            key = key_of(&path);
            free = Some(path.to_string_lossy().into_owned());
        }
        (key, free)
    }

    /// Running job `id` found out the name of its file, from the server or
    /// because the queue left it to the engine, and wrote nothing yet. Two
    /// jobs must not write to one `.part`: returns the path that is now its
    /// own. `asked`: a file with another name than the one of
    /// [`State::place`] may be replaced.
    fn reserve(
        &mut self,
        id: JobId,
        path: &Path,
        folder: &Path,
        there: Option<&str>,
        asked: bool,
    ) -> PathBuf {
        let Some(entry) = self.jobs.get_mut(&id) else {
            return path.to_path_buf();
        };
        let job = entry.info.job.clone();
        let key = utils::name_key(&folder.join(path.file_name().unwrap_or_default()));
        let renamed = entry.file.as_ref() != Some(&key);
        if there.is_some() {
            if job.overwrite == crate::OverwritePolicy::Skip {
                return path.to_path_buf();
            }
            if asked && renamed {
                entry.info.replaces = there.map(str::to_string);
            }
        }
        let foreign = there.is_some_and(|mark| !is_marked(mark, entry.info.replaces.as_deref()));
        let (key, free) = self.free_name(id, &job, path, folder, foreign);
        let path = free.map_or(path.to_path_buf(), PathBuf::from);
        // A resumed job goes on under the same name.
        let output = (renamed
            || self
                .jobs
                .get(&id)
                .is_some_and(|e| e.file.as_ref() != Some(&key)))
        .then(|| path.to_string_lossy().into_owned());
        self.rename(id, key, output);
        path
    }

    /// The complete file of job `id` may not take the name `path`: returns a
    /// free one, which is now its own. Another job may have reserved a name
    /// and not written yet, or finish at this moment.
    fn reserve_free(&mut self, id: JobId, path: &Path, folder: &Path) -> PathBuf {
        let Some(job) = self.jobs.get(&id).map(|e| e.info.job.clone()) else {
            return path.to_path_buf();
        };
        let (key, free) = self.free_name(id, &job, path, folder, true);
        self.rename(id, key, free.clone());
        free.map_or(path.to_path_buf(), PathBuf::from)
    }

    /// Take `id` out of the run queue and the schedule.
    fn dequeue(&mut self, id: JobId) {
        self.queue.retain(|q| *q != id);
        self.scheduled.retain(|(_, j)| *j != id);
    }
}

struct Entry {
    info: JobInfo,
    /// [`utils::name_key`] of the file it writes to, in its
    /// [`utils::real_folder`], once it started
    file: Option<PathBuf>,
    /// [`State::completed`] when it was submitted
    waited_from: u64,
    /// [`State::completed`] when it completed, itself included
    completed: Option<u64>,
    cancel: Arc<AtomicBool>,
    /// Why the running job was asked to stop
    stop: Option<DownloadState>,
    /// The job wrote data that it did not finish saving: an opaque mark of
    /// its `.part`, up to date once that is complete. It tells a daemon that
    /// was killed which files are the job's. `None`: nothing was written yet,
    /// or the job completed. Empty: not known ([`not_known`]). Not a part of
    /// [`JobInfo`], which code outside builds field by field.
    partial: Option<String>,
}

impl Entry {
    /// No new job for `url` may get the file name of this one, `path`: it is
    /// not finished, or paused, even before it wrote anything, or stopped
    /// with its `.part` still there. Its own URL may, as in [`State::place`].
    fn keeps_name_from(&self, url: &str, path: Option<&Path>) -> bool {
        let same_url = self.info.job.url == url;
        match self.info.state {
            DownloadState::Paused => !same_url,
            DownloadState::Cancelled | DownloadState::Failed => {
                !same_url && self.info.started_at.is_some() && path.is_some_and(has_part)
            }
            DownloadState::Completed => false,
            DownloadState::Queued | DownloadState::Running | DownloadState::Verifying => true,
        }
    }
}

/// The smart rules choose the folder of the job when it starts.
fn is_organized(job: &DownloadJob) -> bool {
    job.output.is_none() && job.base_dir.is_some()
}

/// Tells the file at `path` from any other that is there later: its size, the
/// time it was last written and its number on the disk. A rename
/// keeps them. `None` when there is no file.
pub(crate) fn file_mark(path: &Path) -> Option<String> {
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        // It is there, but nothing proves whose it is: see `is_marked`.
        Err(_) => return Some(String::new()),
    };
    let written = (meta.modified().ok())
        .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |at| at.as_nanos());
    #[cfg(unix)]
    let number = {
        use std::os::unix::fs::MetadataExt;
        format!("{}-{}", meta.dev(), meta.ino())
    };
    #[cfg(windows)]
    let Some(number) = file_number(path) else {
        return Some(String::new());
    };
    #[cfg(not(any(unix, windows)))]
    let number = 0;
    Some(format!("{}-{written}-{number}", meta.len()))
}

/// The volume and the number of a file. Not the creation date: Windows gives a
/// file the date of the one that had its name moments before.
#[cfg(windows)]
fn file_number(path: &Path) -> Option<String> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS, GetFileInformationByHandle,
    };
    // No access asked for: it works while another program has the file open.
    // The flag is for folders.
    let file = std::fs::OpenOptions::new()
        .access_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
        .ok()?;
    // SAFETY: a plain C struct, valid when zeroed.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: the handle is open and `info` is writable.
    let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) };
    (ok != 0).then(|| {
        let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
        format!("{}-{index}", info.dwVolumeSerialNumber)
    })
}

/// Is the file with the mark `there` the one that `expected` marks?
pub(crate) fn is_marked(there: &str, expected: Option<&str>) -> bool {
    !there.is_empty() && expected == Some(there)
}

/// Both marks are known and have another file number: one file grows, but is
/// never the other. Not the disk's number, which may change with a restart.
fn is_another(there: &str, noted: &str) -> bool {
    let number = |mark: &str| mark.rsplit('-').next().map(str::to_string);
    !there.is_empty() && !noted.is_empty() && number(there) != number(noted)
}

/// The partial data of a download to `path` is there.
pub(crate) fn has_part(path: &Path) -> bool {
    crate::download::part_path_for(path).exists()
}

/// A stopped job may continue the `.part` at its output: it wrote there. A
/// job that never got that far would continue the data of another link.
fn continues(info: &JobInfo) -> bool {
    info.job.resume || info.progress.bytes > 0 || runner::target_file(&info.job).is_none()
}

impl JobManager {
    /// A manager running up to [`DEFAULT_MAX_CONCURRENT`] jobs at a time.
    pub fn new(config: Config) -> Self {
        Self::with_concurrency(config, DEFAULT_MAX_CONCURRENT)
    }

    /// A manager running up to `max_concurrent` jobs at a time (at least 1).
    pub fn with_concurrency(config: Config, max_concurrent: usize) -> Self {
        let inner = Arc::new(Inner {
            state: Mutex::new(State {
                config,
                record_history: true,
                max_concurrent: max_concurrent.max(1),
                running: 0,
                queue: VecDeque::new(),
                scheduled: BTreeSet::new(),
                timer_running: false,
                closed: false,
                metered: MeteredState::default(),
                clock: Arc::new(unix_now),
                jobs: BTreeMap::new(),
                files: Index::default(),
                outputs: Index::default(),
                url_names: Index::default(),
                completed: 0,
            }),
            changed: Condvar::new(),
            timer: Condvar::new(),
            limiter: RateLimiter::default(),
            subscribers: Mutex::new(Vec::new()),
            saver: Mutex::new(None),
            next_id: AtomicU64::new(1),
        });
        {
            let mut st = inner.lock();
            inner.apply_bandwidth(&mut st);
            if has_profiles(&st) {
                inner.wake_timer(&mut st);
            }
        }
        Self {
            _handles: Arc::new(Handles(Arc::downgrade(&inner))),
            inner,
        }
    }

    /// `saver` writes a job to the disk. It is called, and waited for, when
    /// the job has its first data and right before its file gets the final
    /// name: events are saved too late for a daemon that is killed.
    pub(crate) fn set_saver(&self, saver: Saver) {
        *crate::guard::lock(&self.inner.saver) = Some(saver);
    }

    /// Record finished jobs in the persistent download history (default
    /// `true`).
    pub fn set_record_history(&self, record: bool) {
        self.inner.lock().record_history = record;
    }

    /// Maximum number of jobs running at the same time.
    pub fn max_concurrent(&self) -> usize {
        self.inner.lock().max_concurrent
    }

    /// Change the concurrency limit (at least 1). Raising it starts queued
    /// jobs immediately; lowering it never stops running jobs.
    pub fn set_max_concurrent(&self, max_concurrent: usize) {
        self.inner.lock().max_concurrent = max_concurrent.max(1);
        self.inner.schedule();
    }

    /// Configuration used for jobs started from now on.
    pub fn config(&self) -> Config {
        self.inner.lock().config.clone()
    }

    /// Replace the configuration for jobs started from now on.
    pub fn set_config(&self, config: Config) {
        let mut st = self.inner.lock();
        st.config = config;
        self.inner.apply_bandwidth(&mut st);
        if has_profiles(&st) {
            self.inner.wake_timer(&mut st);
        }
    }

    /// The limiter every job of this manager shares.
    pub fn limiter(&self) -> RateLimiter {
        self.inner.limiter.clone()
    }

    /// Metered mode as switched at run time.
    pub fn metered(&self) -> MeteredState {
        self.inner.lock().metered
    }

    /// Switch metered mode. In `pause` mode running jobs are paused (marked
    /// [`JobInfo::metered_pause`]) and queued ones wait; leaving it resumes
    /// the jobs it paused. In `limit` mode the whole queue shares
    /// `state.limit`. Off, the time-of-day profiles apply again.
    pub fn set_metered(&self, state: MeteredState) {
        let (to_pause, to_resume) = {
            let mut st = self.inner.lock();
            st.metered = state;
            self.inner.apply_bandwidth(&mut st);
            let pauses = state.pauses();
            let mut to_pause = Vec::new();
            let mut to_resume = Vec::new();
            for e in st.jobs.values() {
                if pauses && e.info.state.is_active() && e.stop.is_none() {
                    to_pause.push(e.info.id);
                } else if !pauses && e.info.metered_pause && e.info.state == DownloadState::Paused {
                    to_resume.push(e.info.id);
                }
            }
            (to_pause, to_resume)
        };
        // `stop` re-checks under the lock: a client that paused the job in
        // between keeps it.
        for id in to_pause {
            let _ = self.stop(id, DownloadState::Paused, "pause", true);
        }
        for id in to_resume {
            let _ = self.resume(id);
        }
        self.inner.schedule();
    }

    /// Global bandwidth state now.
    pub fn bandwidth_status(&self) -> BandwidthStatus {
        let st = self.inner.lock();
        let now = (st.clock)();
        let tod = bandwidth::local_time_of_day(now);
        let profiles = &st.config.bandwidth.profiles;
        let profile = (!st.metered.on)
            .then(|| bandwidth::active_profile(profiles, tod).map(|(_, p)| p.clone()))
            .flatten();
        BandwidthStatus {
            metered: st.metered,
            limit: self.inner.limiter.limit(),
            paused: st.metered.pauses(),
            profile,
            next_change_at: bandwidth::secs_to_next_change(profiles, tod).map(|s| now + s as u64),
        }
    }

    /// Replace the clock that decides when scheduled jobs are due (default:
    /// the system clock). Meant for tests and simulations; call
    /// [`poll_schedule`](Self::poll_schedule) after moving a fake clock.
    pub fn set_clock(&self, clock: impl Fn() -> u64 + Send + Sync + 'static) {
        self.inner.lock().clock = Arc::new(clock);
        self.inner.timer.notify_all();
    }

    /// The current time in Unix seconds, as the scheduler sees it.
    pub fn now(&self) -> u64 {
        (self.inner.lock().clock)()
    }

    /// Start every scheduled job whose time has come (as far as slots
    /// allow). The manager does this by itself; call it after moving a clock
    /// given to [`set_clock`](Self::set_clock).
    pub fn poll_schedule(&self) {
        self.inner.schedule();
    }

    /// Subscribe to events of every job. Each call returns a new channel;
    /// dropping the receiver unsubscribes.
    pub fn subscribe(&self) -> Receiver<JobEvent> {
        let (tx, rx) = mpsc::channel();
        self.inner.subscribers_lock().push(tx);
        rx
    }

    /// Queue a job and return its id. It starts as soon as a slot is free.
    ///
    /// If by then its file belongs to another job of this manager, it gets a
    /// free name, `name (1).ext`: see [`DownloadJob::output`] in [`get`](Self::get).
    pub fn submit(&self, job: DownloadJob) -> JobId {
        self.submit_scheduled(job, None)
    }

    /// Queue a job that starts no earlier than `at` (Unix seconds). Until
    /// then it is `Queued` and takes no slot; a time that is not in the
    /// future starts it like [`submit`](Self::submit). `None` is `submit`.
    ///
    /// Callers decide whether a time in the past is an error; the daemon
    /// rejects one (see [`crate::daemon::protocol::SubmitParams`]).
    pub fn submit_scheduled(&self, job: DownloadJob, at: Option<u64>) -> JobId {
        use crate::OverwritePolicy::Overwrite;
        // With smart rules the folder is known when the job starts.
        let replaces = (!is_organized(&job) && (job.overwrite == Overwrite || job.resume))
            .then(|| runner::target_file(&job).and_then(|file| file_mark(&file)))
            .flatten();
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let info = JobInfo {
            id,
            replaces,
            protocol: job.protocol(),
            job,
            state: DownloadState::Queued,
            created_at: unix_now(),
            started_at: None,
            finished_at: None,
            progress: JobProgress::default(),
            path: None,
            error: None,
            handed_off: false,
            scheduled_at: at,
            metered_pause: false,
            link_secret_removed: false,
            kept_existing: None,
        };
        {
            let mut st = self.inner.lock();
            let waited_from = st.completed;
            st.insert(
                id,
                Entry {
                    info,
                    file: None,
                    waited_from,
                    completed: None,
                    cancel: Arc::new(AtomicBool::new(false)),
                    stop: None,
                    partial: None,
                },
            );
            if st.enqueue(id, at) {
                self.inner.wake_timer(&mut st);
            }
            self.inner
                .broadcast(state_event(id, DownloadState::Queued, None));
        }
        self.inner.schedule();
        id
    }

    /// Re-create a job saved by an earlier process (the daemon's persistent
    /// queue), keeping its id. A `Queued`, `Running` or `Verifying` snapshot
    /// is queued again and continues from its partial data; any other state
    /// is restored as is. Ids handed out later are greater than `info.id`.
    /// A queued job keeps waiting for its `scheduled_at`, and starts at once
    /// when that time passed while no process was running.
    ///
    /// Returns `false` (and changes nothing) when the id is already in use.
    pub fn restore(&self, info: JobInfo) -> bool {
        self.restore_saved((info, not_known()))
    }

    /// [`JobManager::restore`], with the mark of the partial data that the
    /// job had when it was saved.
    pub(crate) fn restore_saved(&self, (mut info, partial): Saved) -> bool {
        let id = info.id;
        // The lock file of a job that was running when KGet was killed: it
        // locks nothing, and a job that will not run again would leave it.
        let locked = runner::target_file(&info.job).or_else(|| runner::video_lock(&info.job));
        if let Some(file) = locked {
            crate::dest_lock::clear_stale(&file);
        }
        let queued = matches!(
            info.state,
            DownloadState::Queued | DownloadState::Running | DownloadState::Verifying
        );
        let was_running = queued && info.state != DownloadState::Queued;
        if queued {
            info.state = DownloadState::Queued;
            // Killed before it wrote anything: a `.part` is of another link.
            info.job.resume = continues(&info) || (was_running && partial.is_some());
            // Nor is one that took the place of the job's own.
            let part = runner::target_file(&info.job)
                .and_then(|f| file_mark(&crate::download::part_path_for(&f)));
            if let (true, Some(there), Some(noted)) = (was_running, part, &partial)
                && is_another(&there, noted)
            {
                info.job.resume = false;
                info.progress = JobProgress::default();
            }
            info.finished_at = None;
            info.error = None;
        }
        // Killed between the final name and the end of the job.
        if was_running
            && let Some(there) = runner::target_file(&info.job).and_then(|f| file_mark(&f))
            && is_marked(&there, partial.as_deref())
        {
            info.replaces = Some(there);
        }
        // It may have partial data there.
        let file = (info.started_at.is_some() && info.job.output.is_some())
            .then(|| runner::target_file(&info.job))
            .flatten()
            .map(|f| {
                let name = f.file_name().unwrap_or_default();
                utils::name_key(&utils::real_folder(&f).join(name))
            });
        {
            let mut st = self.inner.lock();
            if st.jobs.contains_key(&id) {
                return false;
            }
            let waited_from = st.completed;
            self.inner.next_id.fetch_max(id + 1, Ordering::Relaxed);
            st.insert(
                id,
                Entry {
                    info,
                    file,
                    waited_from,
                    completed: None,
                    cancel: Arc::new(AtomicBool::new(false)),
                    stop: None,
                    partial,
                },
            );
            if queued {
                let at = st.jobs[&id].info.scheduled_at;
                if st.enqueue(id, at) {
                    self.inner.wake_timer(&mut st);
                }
                self.inner
                    .broadcast(state_event(id, DownloadState::Queued, None));
            }
        }
        self.inner.schedule();
        true
    }

    /// Cancel a queued or running job. Partial data is kept, so the job can
    /// be [resumed](Self::resume) later.
    pub fn cancel(&self, id: JobId) -> Result<(), JobError> {
        self.stop(id, DownloadState::Cancelled, "cancel", false)
    }

    /// Pause a queued or running job (the transfer stops and its partial
    /// data is kept). [`resume`](Self::resume) continues it.
    pub fn pause(&self, id: JobId) -> Result<(), JobError> {
        self.stop(id, DownloadState::Paused, "pause", false)
    }

    /// Queue a paused, cancelled or failed job again; it continues from its
    /// partial data where the protocol supports it. A job whose
    /// `scheduled_at` is still in the future waits for it again.
    pub fn resume(&self, id: JobId) -> Result<(), JobError> {
        {
            let mut st = self.inner.lock();
            let entry = st.jobs.get_mut(&id).ok_or(JobError::NotFound(id))?;
            match entry.info.state {
                DownloadState::Paused | DownloadState::Cancelled | DownloadState::Failed => {}
                state => {
                    return Err(JobError::InvalidState {
                        id,
                        state,
                        action: "resume",
                    });
                }
            }
            entry.info.state = DownloadState::Queued;
            entry.info.job.resume = continues(&entry.info);
            entry.info.error = None;
            entry.info.finished_at = None;
            entry.info.metered_pause = false;
            entry.cancel = Arc::new(AtomicBool::new(false));
            entry.stop = None;
            let at = entry.info.scheduled_at;
            if st.enqueue(id, at) {
                self.inner.wake_timer(&mut st);
            }
            self.inner
                .broadcast(state_event(id, DownloadState::Queued, None));
        }
        self.inner.changed.notify_all();
        self.inner.schedule();
        Ok(())
    }

    /// Forget a finished job (paused, cancelled, completed or failed).
    pub fn remove(&self, id: JobId) -> Result<JobInfo, JobError> {
        let info = {
            let mut st = self.inner.lock();
            let entry = st.jobs.get(&id).ok_or(JobError::NotFound(id))?;
            if !entry.info.state.is_finished() {
                return Err(JobError::InvalidState {
                    id,
                    state: entry.info.state,
                    action: "remove",
                });
            }
            let info = st.take(id).map(|e| e.info);
            self.inner.broadcast(JobEvent::Removed { id });
            info
        }
        .ok_or(JobError::NotFound(id))?;
        Ok(info)
    }

    /// Cancel every queued and running job.
    pub fn cancel_all(&self) {
        let ids: Vec<JobId> = self
            .inner
            .lock()
            .jobs
            .values()
            .filter(|e| !e.info.state.is_finished())
            .map(|e| e.info.id)
            .collect();
        for id in ids {
            let _ = self.cancel(id);
        }
    }

    /// Snapshot of one job.
    pub fn get(&self, id: JobId) -> Option<JobInfo> {
        self.inner.lock().jobs.get(&id).map(|e| e.info.clone())
    }

    /// Snapshots of every job, oldest first.
    pub fn list(&self) -> Vec<JobInfo> {
        self.inner
            .lock()
            .jobs
            .values()
            .map(|e| e.info.clone())
            .collect()
    }

    /// Job `id` as the daemon saves it.
    pub(crate) fn saved(&self, id: JobId) -> Option<Saved> {
        self.inner.saved(id)
    }

    /// Every job as the daemon saves it.
    pub(crate) fn saved_all(&self) -> Vec<Saved> {
        let st = self.inner.lock();
        let all = st.jobs.values();
        all.map(|e| (e.info.clone(), e.partial.clone())).collect()
    }

    /// Is `path` the output of a job that keeps its name from a new job for
    /// `url`? `same` compares paths that differ at most in case.
    pub(crate) fn is_reserved(&self, path: &Path, url: &str, same: impl Fn(&Path) -> bool) -> bool {
        let st = self.inner.lock();
        st.outputs
            .get(&output_key(&path.to_string_lossy()), &st.jobs)
            .any(|e| {
                e.keeps_name_from(url, Some(path))
                    && e.info.job.output.as_ref().is_some_and(|o| same(o.as_ref()))
            })
    }

    /// Has a job that keeps its name from a new one the file name of `url`?
    pub(crate) fn has_url_name(&self, url: &str) -> bool {
        let st = self.inner.lock();
        st.url_names
            .get(&url_name(url), &st.jobs)
            .any(|e| e.keeps_name_from(url, None))
    }

    /// Is every job in a state that `ok` accepts?
    pub(crate) fn all_states(&self, ok: impl Fn(DownloadState) -> bool) -> bool {
        self.inner.lock().jobs.values().all(|e| ok(e.info.state))
    }

    /// Number of jobs currently running.
    pub fn running(&self) -> usize {
        self.inner.lock().running
    }

    /// Block until the job is finished (or `timeout` elapses) and return its
    /// snapshot. `None` if the job does not exist or the timeout elapsed.
    pub fn wait(&self, id: JobId, timeout: Option<Duration>) -> Option<JobInfo> {
        let deadline = timeout.map(|t| Instant::now() + t);
        let mut st = self.inner.lock();
        loop {
            let info = st.jobs.get(&id)?.info.clone();
            if info.state.is_finished() {
                return Some(info);
            }
            st = match deadline {
                None => self
                    .inner
                    .changed
                    .wait(st)
                    .unwrap_or_else(|e| e.into_inner()),
                Some(d) => {
                    let left = d.checked_duration_since(Instant::now())?;
                    self.inner
                        .changed
                        .wait_timeout(st, left)
                        .unwrap_or_else(|e| e.into_inner())
                        .0
                }
            };
        }
    }

    /// Block until no job is queued or running (or `timeout` elapses).
    /// Jobs waiting for their scheduled time do not count; jobs held by
    /// metered mode do. Returns `false` on timeout.
    pub fn wait_idle(&self, timeout: Option<Duration>) -> bool {
        let deadline = timeout.map(|t| Instant::now() + t);
        let mut st = self.inner.lock();
        loop {
            if st.running == 0 && st.queue.is_empty() {
                return true;
            }
            st = match deadline {
                None => self
                    .inner
                    .changed
                    .wait(st)
                    .unwrap_or_else(|e| e.into_inner()),
                Some(d) => {
                    let Some(left) = d.checked_duration_since(Instant::now()) else {
                        return false;
                    };
                    self.inner
                        .changed
                        .wait_timeout(st, left)
                        .unwrap_or_else(|e| e.into_inner())
                        .0
                }
            };
        }
    }

    /// Stop a queued or running job. `by_metered`: metered mode pauses it,
    /// and resumes it when turned off; it claims a job only when nobody else
    /// is stopping it already. Any other stop (a client's pause or cancel)
    /// takes the job over: metered mode will not resume it.
    fn stop(
        &self,
        id: JobId,
        target: DownloadState,
        action: &'static str,
        by_metered: bool,
    ) -> Result<(), JobError> {
        let mut st = self.inner.lock();
        let entry = st.jobs.get_mut(&id).ok_or(JobError::NotFound(id))?;
        if by_metered && (!entry.info.state.is_active() || entry.stop.is_some()) {
            return Ok(());
        }
        // The mark changes only when the stop happens: a refused pause or
        // cancel leaves the job as it was.
        match entry.info.state {
            DownloadState::Queued => {
                entry.info.metered_pause = false;
                entry.info.state = target;
                entry.info.finished_at = Some(unix_now());
                st.dequeue(id);
                self.inner.broadcast(state_event(id, target, None));
                drop(st);
                self.inner.changed.notify_all();
            }
            DownloadState::Running | DownloadState::Verifying => {
                // The worker reports the final state when it returns.
                entry.info.metered_pause = by_metered;
                entry.stop = Some(target);
                entry.cancel.store(true, Ordering::SeqCst);
            }
            state => return Err(JobError::InvalidState { id, state, action }),
        }
        Ok(())
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn subscribers_lock(&self) -> MutexGuard<'_, Vec<Sender<JobEvent>>> {
        self.subscribers.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Send `event` to every subscriber, dropping the ones that went away.
    ///
    /// Called with the state lock held, so subscribers see events in the same
    /// order as the state changes (lock order: state, then subscribers).
    fn broadcast(&self, event: JobEvent) {
        self.subscribers_lock()
            .retain(|tx| tx.send(event.clone()).is_ok());
    }

    /// Set the global limit from metered mode, else from the profile in
    /// force at the clock's local time, else from `bandwidth.limit`.
    fn apply_bandwidth(&self, st: &mut State) {
        let limit = if st.metered.on {
            // Also in `pause` mode: a transfer that is still stopping (it
            // checks the cancel flag between blocks) must not run faster on
            // a metered network than with the mode off.
            Some(st.metered.limit)
                .filter(|l| *l > 0)
                .or(Some(bandwidth::DEFAULT_METERED_LIMIT))
        } else {
            let tod = bandwidth::local_time_of_day((st.clock)());
            st.config.bandwidth.limit_at(tod)
        };
        self.limiter.set_limit(limit);
    }

    /// Move scheduled jobs whose time has come to the run queue, earliest
    /// first (ties by id).
    fn promote_due(st: &mut State) {
        if st.closed {
            return;
        }
        let now = (st.clock)();
        while let Some(&(at, id)) = st.scheduled.first() {
            if at > now {
                break;
            }
            st.scheduled.pop_first();
            st.queue.push_back(id);
        }
    }

    /// Make sure the scheduler thread runs and sees the current schedule.
    fn wake_timer(self: &Arc<Self>, st: &mut State) {
        if st.timer_running {
            self.timer.notify_all();
            return;
        }
        st.timer_running = true;
        let weak = Arc::downgrade(self);
        let spawned = std::thread::Builder::new()
            .name("kget-scheduler".into())
            .spawn(move || Self::timer_loop(weak));
        if spawned.is_err() {
            // Due jobs still start whenever anything else calls `schedule`.
            st.timer_running = false;
        }
    }

    /// Sleep until the earliest scheduled time or bandwidth profile change
    /// (at most [`SCHEDULER_TICK`]), then start what is due and apply the
    /// profile in force. Exits when there is neither a scheduled job nor a
    /// profile, or the manager is gone.
    fn timer_loop(weak: Weak<Self>) {
        loop {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            {
                let mut st = inner.lock();
                if st.closed || (st.scheduled.is_empty() && !has_profiles(&st)) {
                    st.timer_running = false;
                    return;
                }
                // Apply before sleeping: a clock or config change notified
                // while this thread was outside the lock is not missed.
                inner.apply_bandwidth(&mut st);
                let now = (st.clock)();
                let mut wait = SCHEDULER_TICK;
                if let Some(&(at, _)) = st.scheduled.first() {
                    wait = wait.min(Duration::from_secs(at.saturating_sub(now)));
                }
                let tod = bandwidth::local_time_of_day(now);
                if let Some(s) = bandwidth::secs_to_next_change(&st.config.bandwidth.profiles, tod)
                {
                    wait = wait.min(Duration::from_secs(s.into()));
                }
                if !wait.is_zero() {
                    drop(
                        inner
                            .timer
                            .wait_timeout(st, wait)
                            .unwrap_or_else(|e| e.into_inner()),
                    );
                }
            }
            inner.schedule();
        }
    }

    /// Start queued jobs while slots are free.
    fn schedule(self: &Arc<Self>) {
        {
            let mut st = self.lock();
            Self::promote_due(&mut st);
            if !st.closed {
                self.apply_bandwidth(&mut st);
            }
        }
        loop {
            let (id, job, ctx, first) = {
                let mut st = self.lock();
                if st.running >= st.max_concurrent || st.metered.pauses() {
                    return;
                }
                let Some(id) = st.queue.pop_front() else {
                    return;
                };
                let config = st.config.clone();
                let record_history = st.record_history;
                let Some(entry) = st.jobs.get_mut(&id) else {
                    continue;
                };
                if entry.info.state != DownloadState::Queued {
                    continue;
                }
                entry.info.state = DownloadState::Running;
                let first = entry.info.started_at.replace(unix_now()).is_none();
                entry.info.progress = JobProgress::default();
                // Of an earlier run, if the job was resumed.
                entry.info.path = None;
                entry.info.kept_existing = None;
                let mut ctx = RunContext::new(config).with_cancel(entry.cancel.clone());
                ctx.record_history = record_history;
                ctx.limiter = Some(self.limiter.clone());
                let job = entry.info.job.clone();
                st.running += 1;
                self.broadcast(state_event(id, DownloadState::Running, None));
                (id, job, ctx, first)
            };

            let inner = self.clone();
            let spawned = std::thread::Builder::new()
                .name(format!("kget-job-{id}"))
                .spawn(move || inner.run(id, job, ctx, first));
            if let Err(e) = spawned {
                self.finish(id, Err(format!("Cannot start download thread: {e}").into()));
            }
        }
    }

    /// Worker thread body. `first`: the job never started before.
    fn run(self: Arc<Self>, id: JobId, job: DownloadJob, ctx: RunContext, first: bool) {
        let writes_to: Arc<Mutex<Option<PathBuf>>> = Arc::default();
        let reporter = Reporter {
            quiet: true,
            events: Some({
                let (inner, writes_to) = (self.clone(), writes_to.clone());
                Arc::new(move |ev: &JsonEvent| {
                    inner.on_event(id, ev);
                    // The first data, once. The last is noted with the name.
                    if let JsonEvent::Progress { bytes, total, .. } = ev
                        && *bytes > 0
                        && *total != Some(*bytes)
                        && let Some(file) = crate::guard::lock(&writes_to).take()
                    {
                        inner.note_partial(id, &crate::download::part_path_for(&file));
                    }
                })
            }),
        };
        // A panic anywhere in a download fails that job only: the slot is
        // freed and the queue keeps going (state locks recover from poison).
        let result = crate::guard::catch(|| {
            #[cfg(test)]
            tests::inject_panic(&job);
            let organized = is_organized(&job);
            // The daemon also uses `Overwrite` for a free name it chose, but
            // then the output is a file and not a folder.
            let asked = job.overwrite == crate::OverwritePolicy::Overwrite
                && (organized
                    || job
                        .output
                        .as_deref()
                        .is_none_or(crate::download::is_dir_like));
            let recover = |file: &Path| {
                let own = (self.lock().jobs.get(&id)).and_then(|e| e.info.replaces.clone());
                crate::place::recover(file, own.as_deref());
            };
            let place = |job: &mut DownloadJob| {
                let file = runner::target_file(job)?;
                // Not under the lock: the disk may be slow.
                recover(&file);
                let folder = utils::real_folder(&file);
                let there = file_mark(&file);
                let mut st = self.lock();
                if first
                    && organized
                    && asked
                    && let Some(entry) = st.jobs.get_mut(&id)
                {
                    // Asked to replace what is in the folder of the rule.
                    entry.info.replaces = there.clone();
                }
                st.place(id, job, &folder, there.as_deref());
                let mark = st.jobs.get(&id).and_then(|e| e.info.replaces.clone());
                drop(st);
                let file = runner::target_file(job).unwrap_or(file);
                let inner = self.clone();
                let free = Arc::new(move |path: &Path| {
                    let folder = utils::real_folder(path);
                    inner.lock().reserve_free(id, path, &folder)
                });
                *crate::guard::lock(&writes_to) = Some(file.clone());
                let inner = self.clone();
                let complete = Arc::new(move |part: &Path| inner.note_partial(id, part));
                Some(runner::Placed {
                    file,
                    mark,
                    asked,
                    free,
                    complete,
                })
            };
            let reserve = |path: &Path| {
                recover(path);
                let folder = utils::real_folder(path);
                let there = file_mark(path);
                let mut st = self.lock();
                let path = st.reserve(id, path, &folder, there.as_deref(), asked);
                drop(st);
                *crate::guard::lock(&writes_to) = Some(path.clone());
                path
            };
            let named = |path: &Path| {
                let name = path.file_name().unwrap_or_default();
                let key = utils::name_key(&utils::real_folder(path).join(name));
                let mark = file_mark(path);
                if let Some(entry) = self.lock().jobs.get_mut(&id)
                    && entry.file == Some(key)
                {
                    entry.info.replaces = mark;
                }
            };
            runner::run_job_with(&job, &ctx, &reporter, &place, &reserve, &named)
        })
        .unwrap_or_else(|msg| Err(format!("Download thread panicked: {msg}").into()));
        self.finish(id, result);
    }

    /// `part` has data of job `id`: on the disk before anything else happens.
    fn note_partial(&self, id: JobId, part: &Path) {
        // Some engines have no `.part` of that name: not known.
        let mark = file_mark(part).unwrap_or_default();
        if let Some(entry) = self.lock().jobs.get_mut(&id) {
            entry.partial = Some(mark);
        }
        let saver = crate::guard::lock(&self.saver).clone();
        if let Some(save) = saver {
            save(&|| self.saved(id));
        }
    }

    /// Job `id` as it is saved.
    fn saved(&self, id: JobId) -> Option<Saved> {
        let st = self.lock();
        let entry = st.jobs.get(&id)?;
        Some((entry.info.clone(), entry.partial.clone()))
    }

    fn on_event(&self, id: JobId, ev: &JsonEvent) {
        let mut st = self.lock();
        if let Some(entry) = st.jobs.get_mut(&id) {
            match ev {
                JsonEvent::Progress {
                    bytes,
                    total,
                    percent,
                    speed_bps,
                    eta_secs,
                    ..
                } => {
                    entry.info.progress = JobProgress {
                        bytes: *bytes,
                        total: *total,
                        percent: *percent,
                        speed_bps: *speed_bps,
                        eta_secs: *eta_secs,
                        torrent: entry.info.progress.torrent.take(),
                    };
                }
                JsonEvent::TorrentStats(stats) => {
                    entry.info.progress.torrent = Some((**stats).clone());
                }
                JsonEvent::Saved {
                    path,
                    bytes,
                    kept_existing,
                } => {
                    entry.info.path = Some(path.clone());
                    entry.info.kept_existing = *kept_existing;
                    entry.info.progress.bytes = *bytes;
                }
                _ => {}
            }
        }
        self.broadcast(JobEvent::Download {
            id,
            event: ev.clone(),
        });
        // The runner announces checksum verification with a `phase` event
        // (both its own `--checksum` pass and the engine's `--sha256` hash).
        let verifying = matches!(
            ev,
            JsonEvent::Phase {
                phase: Phase::Verifying,
                ..
            }
        );
        if verifying
            && let Some(entry) = st.jobs.get_mut(&id)
            && entry.info.state == DownloadState::Running
        {
            entry.info.state = DownloadState::Verifying;
            self.broadcast(state_event(id, DownloadState::Verifying, None));
            drop(st);
            self.changed.notify_all();
        }
    }

    /// Record the result of a job, free its slot and start the next one.
    fn finish(
        self: &Arc<Self>,
        id: JobId,
        result: Result<Outcome, Box<dyn std::error::Error + Send + Sync>>,
    ) {
        {
            let mut st = self.lock();
            st.running = st.running.saturating_sub(1);
            let completed = st.completed + u64::from(result.is_ok());
            st.completed = completed;
            if let Some(entry) = st.jobs.get_mut(&id) {
                entry.completed = result.is_ok().then_some(completed);
                let (state, error) = match (&result, entry.stop) {
                    // Finished before the stop request took effect.
                    (Ok(outcome), _) => {
                        match outcome {
                            Outcome::Saved(Some(p)) => {
                                entry.info.path = Some(p.to_string_lossy().into_owned())
                            }
                            Outcome::Saved(None) => {}
                            Outcome::HandedOff => entry.info.handed_off = true,
                        }
                        entry.partial = None;
                        (DownloadState::Completed, None)
                    }
                    (Err(_), Some(stop)) => (stop, None),
                    (Err(e), None)
                        if matches!(
                            e.downcast_ref::<crate::KgetError>(),
                            Some(crate::KgetError::Cancelled)
                        ) =>
                    {
                        (DownloadState::Cancelled, None)
                    }
                    (Err(e), None) => {
                        let message = crate::queue::redact_urls_in_text(&e.to_string());
                        (DownloadState::Failed, Some(message))
                    }
                };
                entry.info.state = state;
                entry.info.error = error.clone();
                entry.info.finished_at = Some(unix_now());
                entry.stop = None;
                self.broadcast(state_event(id, state, error));
                // Metered pause was lifted while this job was still stopping.
                let lifted = state == DownloadState::Paused
                    && entry.info.metered_pause
                    && !st.metered.pauses();
                if lifted && let Some(entry) = st.jobs.get_mut(&id) {
                    entry.info.state = DownloadState::Queued;
                    entry.info.job.resume = continues(&entry.info);
                    entry.info.finished_at = None;
                    entry.info.metered_pause = false;
                    entry.cancel = Arc::new(AtomicBool::new(false));
                    st.queue.push_back(id);
                    self.broadcast(state_event(id, DownloadState::Queued, None));
                }
            }
        }
        self.changed.notify_all();
        self.schedule();
    }
}

/// The configuration has at least one valid time-of-day range.
fn has_profiles(st: &State) -> bool {
    st.config
        .bandwidth
        .profiles
        .iter()
        .any(|p| p.times().is_ok())
}

fn state_event(id: JobId, state: DownloadState, error: Option<String>) -> JobEvent {
    JobEvent::State { id, state, error }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn assert_send_sync<T: Send + Sync>() {}

    /// A file keeps its mark when it is renamed, also to the name of one that
    /// was deleted a moment before, and no other file has it.
    #[test]
    fn a_mark_follows_the_file_and_only_that_file() {
        let dir = tempfile::tempdir().unwrap();
        let [a, b, link] = ["a", "b", "link"].map(|n| dir.path().join(n));
        std::fs::write(&a, "same").unwrap();
        let mark = file_mark(&a).unwrap();
        std::fs::hard_link(&a, &link).unwrap();
        assert_eq!(file_mark(&link).as_ref(), Some(&mark));
        // `a` is replaced by a copy with the same size and date.
        let date = std::fs::metadata(&a).unwrap().modified().unwrap();
        std::fs::write(&b, "same").unwrap();
        let open = std::fs::File::options().write(true).open(&b).unwrap();
        open.set_modified(date).unwrap();
        drop(open);
        std::fs::rename(&b, &a).unwrap();
        assert_ne!(file_mark(&a).as_ref(), Some(&mark));
        // The first file comes back.
        std::fs::remove_file(&a).unwrap();
        assert_eq!(file_mark(&a), None);
        std::fs::rename(&link, &a).unwrap();
        assert_eq!(file_mark(&a).as_ref(), Some(&mark));
    }

    #[test]
    fn manager_is_send_sync() {
        assert_send_sync::<JobManager>();
        assert_send_sync::<JobEvent>();
    }

    #[test]
    fn states_classify() {
        assert!(DownloadState::Verifying.is_active());
        assert!(!DownloadState::Queued.is_finished());
        assert!(DownloadState::Paused.is_finished());
        assert_eq!(
            serde_json::to_string(&DownloadState::Completed).unwrap(),
            "\"completed\""
        );
    }

    #[test]
    fn job_events_round_trip_through_json() {
        // Daemon clients (the TUI's DaemonSource) parse the events back.
        let events = [
            state_event(3, DownloadState::Failed, Some("boom".into())),
            JobEvent::Download {
                id: 3,
                event: JsonEvent::Phase {
                    phase: Phase::Verifying,
                    algorithm: Some("sha256".into()),
                },
            },
            JobEvent::Download {
                id: 3,
                event: JsonEvent::TorrentStats(Box::default()),
            },
            JobEvent::Removed { id: 3 },
        ];
        for ev in events {
            let json = serde_json::to_string(&ev).unwrap();
            let back: JobEvent = serde_json::from_str(&json).unwrap();
            assert_eq!(serde_json::to_string(&back).unwrap(), json);
        }
        // `--jsonl` lines (with "v" and a batch "url") parse too.
        let line = r#"{"v":1,"url":"https://x/y","event":"saved","path":"/a","bytes":2}"#;
        let ev: JsonEvent = serde_json::from_str(line).unwrap();
        assert!(matches!(ev, JsonEvent::Saved { bytes: 2, .. }));
    }

    /// Jobs with this URL panic inside the worker (test builds only).
    const PANIC_URL: &str = "kget-test://panic";

    pub(super) fn inject_panic(job: &DownloadJob) {
        if job.url == PANIC_URL {
            panic!("injected test panic");
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn says_whether_the_job_or_an_earlier_file_is_at_the_path() {
        use crate::OverwritePolicy;
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, Request, ResponseTemplate};

        let body = b"0123456789".to_vec();
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/a.bin"))
            .respond_with(move |r: &Request| {
                let range = r.headers.get("range").and_then(|v| v.to_str().ok());
                let from = range
                    .and_then(|v| v.strip_prefix("bytes="))
                    .and_then(|v| v.split('-').next()?.parse::<usize>().ok());
                match from {
                    Some(n) if n >= body.len() => ResponseTemplate::new(416)
                        .insert_header("content-range", format!("bytes */{}", body.len())),
                    Some(n) => ResponseTemplate::new(206)
                        .insert_header(
                            "content-range",
                            format!("bytes {n}-{}/{}", body.len() - 1, body.len()),
                        )
                        .set_body_bytes(&body[n..]),
                    None => ResponseTemplate::new(200).set_body_bytes(body.clone()),
                }
            })
            .mount(&server)
            .await;
        let url = format!("{}/a.bin", server.uri());
        let dir = tempfile::tempdir().unwrap();
        let m = JobManager::with_concurrency(Config::default(), 1);
        m.set_record_history(false);
        let job = |name: &str| {
            let mut job = DownloadJob::new(&url);
            job.output = Some(dir.path().join(name).to_string_lossy().into_owned());
            job.retries = 1;
            job
        };
        // A complete file from before the job.
        let old = |name: &str| {
            let file = std::fs::File::create(dir.path().join(name)).unwrap();
            std::io::Write::write_all(&mut &file, b"0123456789").unwrap();
            file.set_modified(std::time::SystemTime::now() - Duration::from_secs(3600))
                .unwrap();
        };
        let run = |job: DownloadJob| {
            let (m, name) = (m.clone(), job.output.clone().unwrap());
            tokio::task::spawn_blocking(move || {
                let id = m.submit(job);
                let done = m.wait(id, Some(Duration::from_secs(20))).unwrap();
                assert_eq!(done.state, DownloadState::Completed, "{:?}", done.error);
                assert!(name.ends_with(done.path.as_deref().unwrap().rsplit('/').next().unwrap()));
                done
            })
        };

        let done = run(job("new.bin")).await.unwrap();
        assert_eq!(done.kept_existing, Some(false), "a normal download");

        old("skip.bin");
        let mut skip = job("skip.bin");
        skip.overwrite = OverwritePolicy::Skip;
        let done = run(skip).await.unwrap();
        assert_eq!(done.kept_existing, Some(true), "--no-clobber");

        old("continue.bin");
        let mut resumed = job("continue.bin");
        resumed.resume = true;
        let done = run(resumed).await.unwrap();
        // HTTP continues only a `.part`: this file was downloaded again.
        assert_eq!(done.kept_existing, Some(false), "--continue without .part");

        old("replace.bin");
        let mut replaced = job("replace.bin");
        replaced.overwrite = OverwritePolicy::Overwrite;
        let done = run(replaced).await.unwrap();
        assert_eq!(done.kept_existing, Some(false), "a replaced file");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn panicking_job_fails_and_the_manager_keeps_working() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/ok.bin"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"still alive".to_vec()))
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();

        // One slot: the healthy job only starts if the panic freed it.
        let m = JobManager::with_concurrency(Config::default(), 1);
        m.set_record_history(false);
        let bad = m.submit(DownloadJob::new(PANIC_URL));
        let mut good = DownloadJob::new(format!("{}/ok.bin", server.uri()));
        let out = dir.path().join("ok.bin");
        good.output = Some(out.to_string_lossy().into_owned());
        good.retries = 1;
        let good = m.submit(good);

        let m2 = m.clone();
        let idle = tokio::task::spawn_blocking(move || m2.wait_idle(Some(Duration::from_secs(20))))
            .await
            .unwrap();
        assert!(idle, "the manager stalled after a panicking job");

        let bad = m.get(bad).unwrap();
        assert_eq!(bad.state, DownloadState::Failed);
        let err = bad.error.unwrap();
        assert!(
            err.contains("panicked") && err.contains("injected test panic"),
            "{err}"
        );
        assert_eq!(m.get(good).unwrap().state, DownloadState::Completed);
        assert_eq!(std::fs::read(&out).unwrap(), b"still alive");
        assert_eq!(m.running(), 0);

        // The manager still accepts and runs work afterwards.
        let again = m.submit(DownloadJob::new(PANIC_URL));
        assert!(m.wait_idle(Some(Duration::from_secs(20))));
        assert_eq!(m.get(again).unwrap().state, DownloadState::Failed);
    }

    /// They are from the earlier run: a client could delete a file this run
    /// did not create.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_resumed_job_forgets_the_earlier_path_and_kept_existing() {
        let m = JobManager::with_concurrency(Config::default(), 1);
        m.set_record_history(false);
        let id = m.submit(DownloadJob::new(PANIC_URL));
        assert!(m.wait_idle(Some(Duration::from_secs(20))));

        let mut info = m.get(id).unwrap();
        info.id = id + 1;
        info.path = Some("/tmp/a.bin".into());
        info.kept_existing = Some(false);
        assert!(m.restore(info));
        m.resume(id + 1).unwrap();
        assert!(m.wait_idle(Some(Duration::from_secs(20))));
        let again = m.get(id + 1).unwrap();
        assert_eq!(again.state, DownloadState::Failed);
        assert_eq!((again.path, again.kept_existing), (None, None));
    }

    /// A manager on a fake clock starting at `t0`, and the clock's handle.
    fn fake_clock_manager(t0: u64) -> (JobManager, Arc<AtomicU64>) {
        let m = JobManager::with_concurrency(Config::default(), 2);
        m.set_record_history(false);
        let clock = Arc::new(AtomicU64::new(t0));
        let c = clock.clone();
        m.set_clock(move || c.load(Ordering::SeqCst));
        (m, clock)
    }

    /// Wait (briefly, in real time) until the job has run to its end.
    fn wait_finished(m: &JobManager, id: JobId) -> JobInfo {
        m.wait(id, Some(Duration::from_secs(20)))
            .expect("job did not finish")
    }

    #[test]
    fn scheduled_job_waits_for_its_time() {
        let (m, clock) = fake_clock_manager(1_000);
        let id = m.submit_scheduled(DownloadJob::new(PANIC_URL), Some(1_600));
        let info = m.get(id).unwrap();
        assert_eq!(info.state, DownloadState::Queued);
        assert_eq!(info.scheduled_at, Some(1_600));
        assert!(info.is_waiting_for_schedule(m.now()));
        // Waiting jobs take no slot and do not keep the manager busy.
        assert!(m.wait_idle(Some(Duration::from_secs(5))));
        assert_eq!(m.running(), 0);

        clock.store(1_599, Ordering::SeqCst);
        m.poll_schedule();
        assert!(m.get(id).unwrap().started_at.is_none(), "started early");

        clock.store(1_600, Ordering::SeqCst);
        m.poll_schedule();
        let done = wait_finished(&m, id);
        assert!(done.started_at.is_some());
        assert_eq!(done.state, DownloadState::Failed);
        assert_eq!(done.scheduled_at, Some(1_600));
    }

    #[test]
    fn scheduled_jobs_start_in_time_order() {
        let (m, clock) = fake_clock_manager(0);
        m.set_max_concurrent(1);
        let events = m.subscribe();
        let late = m.submit_scheduled(DownloadJob::new(PANIC_URL), Some(200));
        let early = m.submit_scheduled(DownloadJob::new(PANIC_URL), Some(100));
        clock.store(300, Ordering::SeqCst);
        m.poll_schedule();
        wait_finished(&m, early);
        wait_finished(&m, late);
        let started: Vec<JobId> = events
            .try_iter()
            .filter_map(|ev| match ev {
                JobEvent::State {
                    id,
                    state: DownloadState::Running,
                    ..
                } => Some(id),
                _ => None,
            })
            .collect();
        assert_eq!(started, vec![early, late]);
    }

    #[test]
    fn a_time_that_is_not_in_the_future_starts_now() {
        let (m, _clock) = fake_clock_manager(5_000);
        let id = m.submit_scheduled(DownloadJob::new(PANIC_URL), Some(4_000));
        let done = wait_finished(&m, id);
        assert!(done.started_at.is_some());
        assert_eq!(done.scheduled_at, Some(4_000));
    }

    #[test]
    fn cancel_before_the_time_never_starts_the_job() {
        let (m, clock) = fake_clock_manager(1_000);
        let id = m.submit_scheduled(DownloadJob::new(PANIC_URL), Some(2_000));
        m.cancel(id).unwrap();
        assert_eq!(m.get(id).unwrap().state, DownloadState::Cancelled);
        clock.store(3_000, Ordering::SeqCst);
        m.poll_schedule();
        let info = m.get(id).unwrap();
        assert_eq!(info.state, DownloadState::Cancelled);
        assert!(info.started_at.is_none());
        m.remove(id).unwrap();
    }

    #[test]
    fn resume_keeps_a_future_schedule() {
        let (m, clock) = fake_clock_manager(1_000);
        let id = m.submit_scheduled(DownloadJob::new(PANIC_URL), Some(2_000));
        m.pause(id).unwrap();
        m.resume(id).unwrap();
        assert!(m.get(id).unwrap().is_waiting_for_schedule(m.now()));
        clock.store(2_000, Ordering::SeqCst);
        m.poll_schedule();
        assert!(wait_finished(&m, id).started_at.is_some());
    }

    /// A killed daemon left the lock file of the video it was downloading:
    /// restoring the job deletes it, unless somebody has the lock.
    #[test]
    fn a_restored_video_job_clears_the_lock_file_left_behind() {
        let dir = tempfile::tempdir().unwrap();
        let url = "https://vimeo.com/123";
        let saved = || -> JobInfo {
            serde_json::from_value(json!({
                "id": 1,
                "job": { "url": url, "output": dir.path() },
                "protocol": "video",
                "state": "running",
                "created_at": 1,
                "started_at": 1,
                "progress": JobProgress::default(),
                "handed_off": false,
                "scheduled_at": 4_102_444_800_u64, // it does not start
            }))
            .unwrap()
        };
        let folder = dir.path().to_str().unwrap();
        let key = crate::ytdlp::lock_key(folder, url, &crate::ytdlp::VideoQuality::Best);
        assert_eq!(runner::video_lock(&saved().job), Some(key.clone()));
        // The audio alone has another lock file: the one of its job.
        let mut audio = saved().job;
        audio.quality = crate::ytdlp::VideoQuality::AudioOnly;
        let audio_key = crate::ytdlp::lock_key(folder, url, &audio.quality);
        assert_ne!(audio_key, key);
        assert_eq!(runner::video_lock(&audio), Some(audio_key));
        assert_eq!(
            runner::video_lock(&DownloadJob::new("http://h/a.bin")),
            None
        );
        let lock = crate::dest_lock::lock_path_for(&key).unwrap();

        std::fs::write(&lock, "4242").unwrap();
        assert!(JobManager::new(Config::default()).restore_saved((saved(), not_known())));
        assert!(!lock.exists());

        // Another KGet is downloading it now: its lock is left alone.
        let held = crate::dest_lock::acquire(&key).unwrap();
        assert!(JobManager::new(Config::default()).restore_saved((saved(), not_known())));
        assert!(lock.exists());
        drop(held);
        assert!(!lock.exists());
    }

    /// A killed daemon left the job running. It continues its `.part`, unless
    /// it is known that nothing was written yet, or that the `.part` is
    /// another file.
    #[test]
    fn a_restored_job_continues_only_its_own_part() {
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("f.bin.part");
        std::fs::write(&part, "half").unwrap();
        let mark = file_mark(&part).unwrap();
        // Another disk number, size and date: a restart, and the file grew.
        let number = mark.rsplit('-').next().unwrap();
        let earlier = format!("1-2-3-{number}");
        let saved = || -> JobInfo {
            serde_json::from_value(json!({
                "id": 1,
                "job": { "url": "http://127.0.0.1:9/f.bin", "output": dir.path().join("f.bin") },
                "protocol": "http",
                "state": "running",
                "created_at": 1,
                "started_at": 1,
                "progress": JobProgress::default(),
                "handed_off": false,
                "scheduled_at": 4_102_444_800_u64, // it does not start
            }))
            .unwrap()
        };
        for (partial, resumes) in [
            (not_known(), true), // saved by 1.10.0, or an engine with no such file
            (None, false),
            (Some(earlier), true),
            (Some("4-5-6-7".to_string()), false),
        ] {
            let m = JobManager::new(Config::default());
            assert!(m.restore_saved((saved(), partial.clone())));
            assert_eq!(m.get(1).unwrap().job.resume, resumes, "{partial:?}");
        }
        // Without a mark, as code outside restores: as KGet 1.10.0 did.
        let m = JobManager::new(Config::default());
        assert!(m.restore(saved()));
        assert!(m.get(1).unwrap().job.resume);
    }

    #[test]
    fn restore_keeps_the_schedule_and_runs_missed_ones() {
        let (old, _) = fake_clock_manager(1_000);
        let future = old.submit_scheduled(DownloadJob::new(PANIC_URL), Some(5_000));
        let missed = old.submit_scheduled(DownloadJob::new(PANIC_URL), Some(1_500));
        let saved: Vec<JobInfo> = old.list();
        drop(old);

        // A new process after the second job's time, before the first's.
        let (m, clock) = fake_clock_manager(2_000);
        for info in saved {
            // Round-trip through JSON like the daemon's store does.
            let json = serde_json::to_string(&info).unwrap();
            assert!(m.restore(serde_json::from_str(&json).unwrap()));
        }
        assert!(wait_finished(&m, missed).started_at.is_some());
        let waiting = m.get(future).unwrap();
        assert!(waiting.is_waiting_for_schedule(m.now()));
        assert!(waiting.started_at.is_none());

        clock.store(5_000, Ordering::SeqCst);
        m.poll_schedule();
        assert!(wait_finished(&m, future).started_at.is_some());
    }

    #[test]
    fn the_timer_thread_starts_due_jobs_by_itself() {
        // The real clock, one second ahead: no poll_schedule call.
        let m = JobManager::new(Config::default());
        m.set_record_history(false);
        let at = unix_now() + 1;
        let id = m.submit_scheduled(DownloadJob::new(PANIC_URL), Some(at));
        let done = wait_finished(&m, id);
        assert!(done.started_at.unwrap() >= at);
    }

    #[test]
    fn an_earlier_job_wakes_the_sleeping_timer() {
        // Real clock: the timer sleeps toward A (25 s); B (2 s) must cut that
        // sleep short. Fails if submit does not notify a running timer.
        let m = JobManager::new(Config::default());
        m.set_record_history(false);
        let now = unix_now();
        let a = m.submit_scheduled(DownloadJob::new(PANIC_URL), Some(now + 25));
        std::thread::sleep(Duration::from_millis(200)); // let the timer sleep
        let b = m.submit_scheduled(DownloadJob::new(PANIC_URL), Some(now + 2));
        let done = m
            .wait(b, Some(Duration::from_secs(10)))
            .expect("the timer did not wake up for the earlier job");
        assert!(done.started_at.is_some());
        assert!(m.get(a).unwrap().is_waiting_for_schedule(unix_now()));
        m.cancel(a).unwrap();
    }

    #[test]
    fn a_dropped_manager_never_starts_scheduled_jobs() {
        let (m, clock) = fake_clock_manager(1_000);
        let events = m.subscribe();
        let id = m.submit_scheduled(DownloadJob::new(PANIC_URL), Some(1_010));
        std::thread::sleep(Duration::from_millis(200)); // the timer is asleep
        // Due now, but the last handle goes away before anything polls.
        clock.store(2_000, Ordering::SeqCst);
        drop(m);
        // The channel closes once the scheduler thread lets go of the
        // manager; until then (at most 3 s) no job may start.
        let deadline = Instant::now() + Duration::from_secs(3);
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            match events.recv_timeout(left) {
                Ok(JobEvent::State {
                    id: j,
                    state: DownloadState::Running,
                    ..
                }) if j == id => panic!("a dropped manager started job {id}"),
                Ok(_) => {}
                Err(_) => break,
            }
        }
    }

    #[test]
    fn snapshots_without_scheduled_at_still_parse() {
        // Written by KGet 1.8, before the field existed.
        let job = serde_json::to_value(DownloadJob::new("https://example.com/a")).unwrap();
        let old = json!({
            "id": 7, "job": job, "protocol": "http", "state": "queued",
            "created_at": 1, "started_at": null, "finished_at": null,
            "progress": {"bytes": 0, "total": null, "percent": null, "speed_bps": 0, "eta_secs": null},
            "path": null, "error": null, "handed_off": false
        });
        let info: JobInfo = serde_json::from_value(old).unwrap();
        assert_eq!(info.scheduled_at, None);
        assert!(!info.is_waiting_for_schedule(0));
        // New snapshots always carry the field (null when unset).
        let v = serde_json::to_value(&info).unwrap();
        assert!(v.get("scheduled_at").is_some_and(Value::is_null));
    }

    // ------------------------------------------------------------------
    // Bandwidth profiles and metered mode
    // ------------------------------------------------------------------

    /// Unix seconds of a local clock reading on 2026-12-15 (no DST change
    /// happens near these times in any zone).
    fn local(h: u32, m: u32, sec: u32) -> u64 {
        use chrono::TimeZone;
        chrono::Local
            .with_ymd_and_hms(2026, 12, 15, h, m, sec)
            .earliest()
            .unwrap()
            .timestamp() as u64
    }

    fn profile(name: &str, start: &str, end: &str, limit: Option<u64>) -> BandwidthProfile {
        BandwidthProfile {
            name: Some(name.into()),
            start: start.into(),
            end: end.into(),
            limit,
        }
    }

    /// A manager with `profiles`, on a fake clock at `t0`.
    fn profiled_manager(profiles: Vec<BandwidthProfile>, t0: u64) -> (JobManager, Arc<AtomicU64>) {
        let mut config = Config::default();
        config.bandwidth.profiles = profiles;
        let m = JobManager::with_concurrency(config, 2);
        m.set_record_history(false);
        let clock = Arc::new(AtomicU64::new(t0));
        let c = clock.clone();
        m.set_clock(move || c.load(Ordering::SeqCst));
        m.poll_schedule();
        (m, clock)
    }

    #[test]
    fn the_profile_in_force_follows_the_clock() {
        let work = profile("work", "08:00", "18:00", Some(2 << 20));
        let night = profile("night", "23:00", "06:00", Some(8 << 20));
        let (m, clock) = profiled_manager(vec![work, night], local(7, 59, 0));
        let limit = |m: &JobManager| m.limiter().limit();
        assert_eq!(limit(&m), None);
        let st = m.bandwidth_status();
        assert_eq!(st.profile, None);
        assert_eq!(st.next_change_at, Some(local(8, 0, 0)));

        for (h, mi, want) in [
            (8, 0, Some(2 << 20)),
            (17, 59, Some(2 << 20)),
            (18, 0, None),
            (23, 30, Some(8 << 20)),
        ] {
            clock.store(local(h, mi, 0), Ordering::SeqCst);
            m.poll_schedule();
            assert_eq!(limit(&m), want, "{h}:{mi}");
        }
        // Past midnight (next day) the night range still holds.
        clock.store(local(23, 59, 59) + 3600, Ordering::SeqCst);
        m.poll_schedule();
        assert_eq!(
            m.bandwidth_status().profile.unwrap().name.as_deref(),
            Some("night")
        );
    }

    #[test]
    fn the_fixed_limit_holds_while_no_profile_does() {
        let night = profile("night", "23:00", "06:00", None);
        let (m, clock) = profiled_manager(vec![night], local(12, 0, 0));
        let limit = || m.limiter().limit();
        let set = |value| {
            let mut config = m.config();
            config.bandwidth.limit = value;
            m.set_config(config);
        };
        assert_eq!(limit(), None);
        set(Some(1 << 20));
        assert_eq!(limit(), Some(1 << 20));
        assert_eq!(m.bandwidth_status().limit, Some(1 << 20));
        // A profile replaces it, here with "unlimited".
        clock.store(local(23, 0, 0), Ordering::SeqCst);
        m.poll_schedule();
        assert_eq!(limit(), None);
        clock.store(local(12, 0, 0), Ordering::SeqCst);
        m.poll_schedule();
        assert_eq!(limit(), Some(1 << 20));
        // So does metered mode, and turning it off brings the limit back.
        m.set_metered(MeteredState {
            on: true,
            limit: 1000,
            ..Default::default()
        });
        assert_eq!(limit(), Some(1000));
        m.set_metered(MeteredState::default());
        assert_eq!(limit(), Some(1 << 20));
        set(Some(0));
        assert_eq!(limit(), None);
    }

    #[test]
    fn the_timer_thread_applies_profiles_by_itself() {
        let (m, _) = profiled_manager(
            vec![profile("work", "08:00", "18:00", Some(1 << 20))],
            local(17, 59, 59),
        );
        assert_eq!(m.limiter().limit(), Some(1 << 20));
        // A new clock wakes the timer; no poll_schedule call here.
        let later = local(18, 0, 1);
        m.set_clock(move || later);
        let deadline = Instant::now() + Duration::from_secs(5);
        while m.limiter().limit().is_some() {
            assert!(
                Instant::now() < deadline,
                "the timer did not switch the profile"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn metered_mode_overrides_profiles_and_turns_off_cleanly() {
        let (m, _) = profiled_manager(
            vec![profile("work", "00:00", "00:00", Some(2 << 20))],
            local(12, 0, 0),
        );
        assert_eq!(m.limiter().limit(), Some(2 << 20));
        m.set_metered(MeteredState {
            on: true,
            mode: bandwidth::MeteredMode::Limit,
            limit: 1000,
        });
        assert_eq!(m.limiter().limit(), Some(1000));
        let st = m.bandwidth_status();
        assert!(st.metered.on && !st.paused);
        assert_eq!(st.profile, None);
        m.set_metered(MeteredState::default());
        assert_eq!(m.limiter().limit(), Some(2 << 20));
        assert_eq!(
            m.bandwidth_status().profile.unwrap().name.as_deref(),
            Some("work")
        );
    }

    #[test]
    fn metered_pause_holds_new_jobs_until_it_is_lifted() {
        let (m, _) = fake_clock_manager(1_000);
        let pause = MeteredState {
            on: true,
            mode: bandwidth::MeteredMode::Pause,
            limit: 1,
        };
        m.set_metered(pause);
        // Whatever is still stopping stays at the metered limit.
        assert_eq!(m.limiter().limit(), Some(1));
        m.set_metered(MeteredState { limit: 0, ..pause });
        assert_eq!(m.limiter().limit(), Some(bandwidth::DEFAULT_METERED_LIMIT));
        let id = m.submit(DownloadJob::new(PANIC_URL));
        m.poll_schedule();
        let held = m.get(id).unwrap();
        assert_eq!(held.state, DownloadState::Queued);
        assert!(held.started_at.is_none());
        assert!(m.bandwidth_status().paused);
        // Held jobs keep the manager busy (they are not waiting for a time).
        assert!(!m.wait_idle(Some(Duration::from_millis(50))));
        m.set_metered(MeteredState::default());
        assert!(wait_finished(&m, id).started_at.is_some());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn metered_pause_pauses_running_jobs_and_resumes_only_those() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        const SIZE: usize = 400 * 1024;
        let body: Vec<u8> = (0..SIZE).map(|i| (i % 251) as u8).collect();
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/big.bin"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(body.clone()))
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("a.bin");
        let mut job = DownloadJob::new(format!("{}/big.bin", server.uri()));
        job.output = Some(out.to_string_lossy().into_owned());
        job.retries = 1;

        // Slow (32 KiB/s) until 18:00, so the job is mid-transfer.
        let (m, clock) = profiled_manager(
            vec![profile("work", "08:00", "18:00", Some(32 * 1024))],
            local(12, 0, 0),
        );
        let running = m.submit(job);
        let mine = m.submit_scheduled(DownloadJob::new(PANIC_URL), Some(local(23, 0, 0)));
        m.pause(mine).unwrap(); // paused by the user, not by metered mode

        let m2 = m.clone();
        tokio::task::spawn_blocking(move || {
            let deadline = Instant::now() + Duration::from_secs(10);
            while m2.get(running).unwrap().progress.bytes == 0 {
                assert!(Instant::now() < deadline, "the download did not start");
                std::thread::sleep(Duration::from_millis(10));
            }
            m2.set_metered(MeteredState {
                on: true,
                mode: bandwidth::MeteredMode::Pause,
                limit: 1,
            });
            let paused = m2
                .wait(running, Some(Duration::from_secs(5)))
                .expect("metered pause did not stop the transfer");
            assert_eq!(paused.state, DownloadState::Paused);
            assert!(paused.metered_pause);
            assert!(m2.bandwidth_status().paused);
            // A refused client pause changes nothing: the job stays metered mode's.
            assert!(m2.pause(running).is_err());
            assert!(m2.get(running).unwrap().metered_pause);

            // Off after the slow range ended: only the job it paused resumes.
            clock.store(local(18, 0, 0), Ordering::SeqCst);
            m2.set_metered(MeteredState::default());
            let done = m2
                .wait(running, Some(Duration::from_secs(10)))
                .expect("the paused job was not resumed");
            assert_eq!(done.state, DownloadState::Completed, "{:?}", done.error);
            assert!(!done.metered_pause);
            let untouched = m2.get(mine).unwrap();
            assert_eq!(untouched.state, DownloadState::Paused);
            assert!(!untouched.metered_pause);
        })
        .await
        .unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), body);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_client_pause_wins_over_metered_mode_either_way() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        // Headers arrive after 60 s and the request is not cancel-aware, so
        // both jobs stay Running with their stop request pending: the order
        // of the two stops is under the test's control.
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/hang.bin"))
            .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(60)))
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let (m, _) = fake_clock_manager(1_000);
        let job = |name: &str| {
            let mut j = DownloadJob::new(format!("{}/hang.bin", server.uri()));
            j.output = Some(dir.path().join(name).to_string_lossy().into_owned());
            j.retries = 1;
            j
        };
        let (a, b) = (m.submit(job("a")), m.submit(job("b")));
        let m2 = m.clone();
        tokio::task::spawn_blocking(move || {
            let deadline = Instant::now() + Duration::from_secs(10);
            for id in [a, b] {
                while m2.get(id).unwrap().state != DownloadState::Running {
                    assert!(Instant::now() < deadline);
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            // Client first: metered mode must not claim the job.
            m2.pause(a).unwrap();
            m2.stop(a, DownloadState::Paused, "pause", true).unwrap();
            assert!(!m2.get(a).unwrap().metered_pause);
            // Metered first: the client's pause takes the job over.
            m2.stop(b, DownloadState::Paused, "pause", true).unwrap();
            assert!(m2.get(b).unwrap().metered_pause);
            m2.pause(b).unwrap();
            assert!(!m2.get(b).unwrap().metered_pause);
        })
        .await
        .unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_profile_switch_speeds_up_a_running_download_without_restarting_it() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        const SIZE: usize = 400 * 1024;
        let body: Vec<u8> = (0..SIZE).map(|i| (i % 251) as u8).collect();
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/big.bin"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(body.clone()))
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("big.bin");
        let mut job = DownloadJob::new(format!("{}/big.bin", server.uri()));
        job.output = Some(out.to_string_lossy().into_owned());
        job.retries = 1;

        // 32 KiB/s until 18:00: the whole file would take about 12 s.
        let (m, clock) = profiled_manager(
            vec![profile("work", "08:00", "18:00", Some(32 * 1024))],
            local(17, 59, 0),
        );
        let events = m.subscribe();
        let id = m.submit(job);

        let m2 = m.clone();
        tokio::task::spawn_blocking(move || {
            std::thread::sleep(Duration::from_millis(1000));
            let slow = m2.get(id).unwrap();
            assert_eq!(slow.state, DownloadState::Running, "finished while limited");
            assert!(
                slow.progress.bytes < SIZE as u64 / 2,
                "not limited: {}",
                slow.progress.bytes
            );

            clock.store(local(18, 0, 0), Ordering::SeqCst);
            m2.poll_schedule();
            assert_eq!(m2.limiter().limit(), None);
            let done = m2
                .wait(id, Some(Duration::from_secs(5)))
                .expect("still slow after the profile ended");
            assert_eq!(done.state, DownloadState::Completed, "{:?}", done.error);
        })
        .await
        .unwrap();

        assert_eq!(std::fs::read(&out).unwrap(), body);
        let runs = events
            .try_iter()
            .filter(|e| matches!(e, JobEvent::State { id: j, state: DownloadState::Running, .. } if *j == id))
            .count();
        assert_eq!(runs, 1, "the job was restarted");
        assert_eq!(
            server.received_requests().await.unwrap().len(),
            1,
            "the transfer was restarted"
        );
    }

    #[test]
    fn unknown_ids_are_errors() {
        let m = JobManager::new(Config::default());
        assert_eq!(m.cancel(42), Err(JobError::NotFound(42)));
        assert_eq!(m.resume(42), Err(JobError::NotFound(42)));
        assert!(m.get(42).is_none());
        assert!(m.list().is_empty());
    }
}
