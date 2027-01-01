//! Persistent queue of the daemon (`jobs.db`).
//!
//! Every job the daemon knows about is saved as a JSON snapshot
//! ([`JobInfo`]) in a SQLite table, updated on each state change. On start
//! the daemon [restores](crate::jobs::JobManager::restore) them: queued and
//! running jobs are queued again and continue from their partial data,
//! paused/cancelled/failed/completed ones keep their state until removed.
//!
//! The file is private to the owner (`0600`): snapshots contain the full job,
//! including URL credentials and HTTP headers needed to resume it. Once a job
//! is completed, the credentials and secrets of its links are removed (see
//! [`crate::privacy`]). The schema
//! is versioned with `PRAGMA user_version` like `history.db`.
//!
//! Daemon settings that must survive a restart (metered mode) live in the
//! `settings` table (schema v3, KGet 1.9) as JSON values.
//!
//! The snapshot (`info`) is the source of truth. `state` and `scheduled_at`
//! (schema v2, KGet 1.9) mirror it so other tools can query the queue, e.g.
//! the upcoming scheduled jobs, without parsing JSON.

use crate::jobs::{DownloadState, JobId, JobInfo};
use crate::privacy::{hide_link_secrets, mask_link, may_clean_links};
use crate::queue::strip_userinfo;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// Finished jobs kept across restarts (newest first); older ones are pruned.
pub const MAX_FINISHED: usize = 500;

/// Schema migrations; entry `n` upgrades `user_version` `n` → `n + 1`.
/// Only ever append.
const MIGRATIONS: &[&str] = &[
    // v1: initial schema (KGet 1.8)
    "CREATE TABLE IF NOT EXISTS jobs (
        id          INTEGER PRIMARY KEY,
        state       TEXT NOT NULL,
        info        TEXT NOT NULL,
        updated_at  INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS jobs_state ON jobs(state, updated_at);",
    // v2: start time of scheduled jobs (KGet 1.9); NULL = start when queued.
    // Rows saved before keep NULL: their snapshots have no scheduled_at.
    "ALTER TABLE jobs ADD COLUMN scheduled_at INTEGER;
    CREATE INDEX IF NOT EXISTS jobs_scheduled ON jobs(scheduled_at)
        WHERE scheduled_at IS NOT NULL;",
    // v3: daemon settings kept across restarts (KGet 1.9), JSON values.
    "CREATE TABLE IF NOT EXISTS settings (
        key    TEXT PRIMARY KEY,
        value  TEXT NOT NULL
    );",
    // v4: the mark of a job's partial data (KGet 1.11.0), as JSON with the
    // row's `updated_at`: `[time, mark]`. NULL, or another time (an older
    // KGet wrote the row since, and it leaves this column alone): not known.
    "ALTER TABLE jobs ADD COLUMN partial TEXT;",
];

/// `settings` key of the metered-mode state.
pub const METERED_SETTING: &str = "metered";

/// Handle on `jobs.db`.
pub struct JobStore {
    conn: Connection,
    path: PathBuf,
    /// A row was written over, or deleted, since the file was last put in
    /// order (see [`JobStore::tidy`]).
    untidy: std::sync::atomic::AtomicBool,
    /// Off only in a test that shows what the upkeep is for.
    tidies: bool,
    #[cfg(test)]
    tidied: std::sync::atomic::AtomicUsize,
    #[cfg(test)]
    refuses: std::sync::atomic::AtomicUsize,
}

impl Drop for JobStore {
    fn drop(&mut self) {
        let _ = self.tidy();
    }
}

impl std::fmt::Debug for JobStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JobStore")
            .field("path", &self.path)
            .finish()
    }
}

impl JobStore {
    /// Open (creating and migrating if needed) the database at `path`.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, BoxError> {
        let path = path.as_ref().to_path_buf();
        if let Some(p) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(p)?;
        }
        let conn = Connection::open(&path)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        super::restrict_to_owner(&path)?;
        // Overwrite what an update or a delete removes from the file.
        conn.pragma_update(None, "secure_delete", "ON")?;
        let mut store = Self {
            conn,
            path,
            untidy: std::sync::atomic::AtomicBool::new(false),
            tidies: true,
            #[cfg(test)]
            tidied: std::sync::atomic::AtomicUsize::new(0),
            #[cfg(test)]
            refuses: std::sync::atomic::AtomicUsize::new(0),
        };
        store.migrate()?;
        // Completed jobs saved by KGet 1.9 or older (or with the setting off),
        // and what is left in the file of jobs it deleted. Only a starting
        // daemon opens the queue.
        let hide = may_clean_links();
        for (info, partial) in store.load_marked()? {
            if let Some(clean) = without_credentials(&info, hide) {
                store.write(&clean, &partial)?;
            }
        }
        if let Err(e) = store.conn.execute_batch("VACUUM") {
            eprintln!("Warning: could not compact {}: {e}", store.path.display());
        }
        store.empty_log();
        Ok(store)
    }

    fn migrate(&mut self) -> rusqlite::Result<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: i32 = tx.pragma_query_value(None, "user_version", |r| r.get(0))?;
        for sql in MIGRATIONS.iter().skip(version.max(0) as usize) {
            tx.execute_batch(sql)?;
        }
        if (version as usize) < MIGRATIONS.len() {
            tx.pragma_update(None, "user_version", MIGRATIONS.len() as i32)?;
        }
        tx.commit()
    }

    /// Path of the database file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Insert or replace the snapshot of a job. The credentials in the URLs
    /// of a completed one are not saved, nor the secrets in their query while
    /// [`hide_link_secrets`] is on.
    pub fn save(&self, info: &JobInfo) -> Result<(), BoxError> {
        self.save_marked(info, &crate::jobs::not_known())
    }

    /// [`JobStore::save`], with the mark of the job's partial data.
    pub(crate) fn save_marked(
        &self,
        info: &JobInfo,
        partial: &Option<String>,
    ) -> Result<(), BoxError> {
        let clean = without_credentials(info, hide_link_secrets());
        self.write(clean.as_ref().unwrap_or(info), partial)?;
        if clean.is_some() {
            self.empty_log();
            self.untidy.store(true, Ordering::Relaxed);
        }
        Ok(())
    }

    fn write(&self, info: &JobInfo, partial: &Option<String>) -> Result<(), BoxError> {
        let now = super::unix_now() as i64;
        self.conn.execute(
            "INSERT INTO jobs (id, state, info, updated_at, scheduled_at, partial)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(id) DO UPDATE
             SET state = ?2, info = ?3, updated_at = ?4, scheduled_at = ?5, partial = ?6",
            params![
                info.id as i64,
                info.state.as_str(),
                serde_json::to_string(info)?,
                now,
                info.scheduled_at.map(|t| t as i64),
                serde_json::to_string(&(now, partial))?
            ],
        )?;
        Ok(())
    }

    /// Forget a job.
    pub fn delete(&self, id: JobId) -> Result<(), BoxError> {
        let had_credentials = self.get(id)?.is_some_and(|mut info| {
            info.state = DownloadState::Completed;
            without_credentials(&info, true).is_some()
        });
        self.conn
            .execute("DELETE FROM jobs WHERE id = ?1", params![id as i64])?;
        if had_credentials {
            self.empty_log();
            self.untidy.store(true, Ordering::Relaxed);
        }
        Ok(())
    }

    /// Put the file in order: rewrite it without its free pages and the free
    /// space inside its pages, and empty the write-ahead log. Until now that
    /// was done only when the daemon started. Done when the queue has nothing
    /// left to do and when the daemon stops, and only after a row of a
    /// completed job was written over or deleted.
    ///
    /// False when it could not be done (the file is busy, the disk is full):
    /// it is still to do, and the caller decides when to try again.
    pub(crate) fn tidy(&self) -> bool {
        if !self.tidies || !self.untidy.swap(false, Ordering::Relaxed) {
            return true;
        }
        #[cfg(test)]
        let refused =
            self.tidied.fetch_add(1, Ordering::Relaxed) < self.refuses.load(Ordering::Relaxed);
        #[cfg(not(test))]
        let refused = false;
        let done = !refused && self.conn.execute_batch("VACUUM").is_ok();
        if !done {
            self.untidy.store(true, Ordering::Relaxed);
        }
        self.empty_log();
        done
    }

    /// The first `n` upkeeps fail, as with a full disk.
    #[cfg(test)]
    pub(crate) fn refuse_upkeeps(&self, n: usize) {
        self.refuses.store(n, Ordering::Relaxed);
    }

    /// Whether the file waits for its upkeep, and how many it had.
    #[cfg(test)]
    pub(crate) fn upkeep(&self) -> (bool, usize) {
        let waits = self.untidy.load(Ordering::Relaxed);
        (waits, self.tidied.load(Ordering::Relaxed))
    }

    /// The write-ahead log still has the job as it was before.
    fn empty_log(&self) {
        let _ = self
            .conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
    }

    /// The snapshot of one job.
    pub fn get(&self, id: JobId) -> Result<Option<JobInfo>, BoxError> {
        let text: Option<String> = self
            .conn
            .query_row(
                "SELECT info FROM jobs WHERE id = ?1",
                params![id as i64],
                |r| r.get(0),
            )
            .optional()?;
        Ok(text.and_then(|t| serde_json::from_str(&t).ok()))
    }

    /// Every saved job, oldest id first. Rows that cannot be parsed (written
    /// by a newer, incompatible KGet) are skipped.
    pub fn load_all(&self) -> Result<Vec<JobInfo>, BoxError> {
        Ok(self.load_marked()?.into_iter().map(|job| job.0).collect())
    }

    /// [`JobStore::load_all`], each job with the mark of its partial data.
    pub(crate) fn load_marked(&self) -> Result<Vec<crate::jobs::Saved>, BoxError> {
        let mut stmt = self
            .conn
            .prepare("SELECT info, updated_at, partial FROM jobs ORDER BY id")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, Option<String>>(2)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (text, written, partial) = row?;
            if let Ok(info) = serde_json::from_str::<JobInfo>(&text) {
                let partial = partial
                    .and_then(|p| serde_json::from_str::<(i64, Option<String>)>(&p).ok())
                    .filter(|(noted, _)| *noted == written)
                    .map_or_else(crate::jobs::not_known, |(_, mark)| mark);
                out.push((info, partial));
            }
        }
        Ok(out)
    }

    /// A saved setting (JSON text).
    pub fn setting(&self, key: &str) -> Result<Option<String>, BoxError> {
        Ok(self
            .conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Save a setting (JSON text).
    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), BoxError> {
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = ?2",
            params![key, value],
        )?;
        Ok(())
    }

    /// Schema version of the open database.
    pub fn schema_version(&self) -> Result<i32, BoxError> {
        Ok(self
            .conn
            .pragma_query_value(None, "user_version", |r| r.get(0))?)
    }

    /// Delete completed/failed/cancelled jobs beyond the newest `keep`.
    pub fn prune_finished(&self, keep: usize) -> Result<usize, BoxError> {
        Ok(self.conn.execute(
            "DELETE FROM jobs WHERE state IN ('completed', 'failed', 'cancelled')
             AND id NOT IN (SELECT id FROM jobs
                            WHERE state IN ('completed', 'failed', 'cancelled')
                            ORDER BY updated_at DESC, id DESC LIMIT ?1)",
            params![keep as i64],
        )?)
    }
}

/// `info` without the credentials in its URLs, if it is completed and has
/// any; with `hide`, without the secrets in their query too. The other jobs
/// may start again and need them.
fn without_credentials(info: &JobInfo, hide: bool) -> Option<JobInfo> {
    if info.state != DownloadState::Completed {
        return None;
    }
    let mut clean = info.clone();
    for url in std::iter::once(&mut clean.job.url).chain(&mut clean.job.checksum_url) {
        *url = strip_userinfo(url);
        if hide {
            *url = mask_link(url);
        }
    }
    clean.link_secret_removed = clean.job.lost_link_secret();
    (clean.job.url != info.job.url || clean.job.checksum_url != info.job.checksum_url)
        .then_some(clean)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::DownloadJob;

    fn info(id: JobId, state: DownloadState) -> JobInfo {
        let job = DownloadJob::new(format!("https://example.com/{id}"));
        JobInfo {
            id,
            protocol: job.protocol(),
            job,
            state,
            created_at: 1,
            started_at: None,
            finished_at: None,
            progress: Default::default(),
            path: None,
            error: None,
            handed_off: false,
            scheduled_at: None,
            metered_pause: false,
            link_secret_removed: false,
            kept_existing: None,
            replaces: None,
        }
    }

    /// The mark of a job's partial data is in a column of its own, not in the
    /// job that clients see. A queue that KGet 1.10.0 wrote gets the column,
    /// and a row that 1.10.0 writes later (someone went back to it) is "not
    /// known" again, as every job was for that version.
    #[test]
    fn the_mark_of_partial_data_survives_only_what_this_version_wrote() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("jobs.db");
        let not_known = crate::jobs::not_known();
        // What 1.10.0 runs to save a job: it names its columns.
        let old_save = |conn: &Connection, id: i64, at: i64| {
            let text = serde_json::to_string(&info(id as u64, DownloadState::Running)).unwrap();
            conn.execute(
                "INSERT INTO jobs (id, state, info, updated_at, scheduled_at)
                 VALUES (?1, 'running', ?2, ?3, NULL)
                 ON CONFLICT(id) DO UPDATE
                 SET state = 'running', info = ?2, updated_at = ?3, scheduled_at = NULL",
                params![id, text, at],
            )
            .unwrap();
        };
        {
            let conn = Connection::open(&path).unwrap();
            for sql in &MIGRATIONS[..3] {
                conn.execute_batch(sql).unwrap();
            }
            conn.pragma_update(None, "user_version", 3).unwrap();
            old_save(&conn, 1, 5);
        }
        {
            let s = JobStore::open(&path).unwrap();
            assert_eq!(s.schema_version().unwrap(), MIGRATIONS.len() as i32);
            assert_eq!(s.load_marked().unwrap()[0].1, not_known);

            let running = |id| info(id, DownloadState::Running);
            s.save_marked(&running(1), &Some("9-8-7-6".into())).unwrap();
            s.save_marked(&running(2), &None).unwrap();
            s.save(&running(3)).unwrap();
            let marks: Vec<_> = s.load_marked().unwrap().into_iter().map(|j| j.1).collect();
            assert_eq!(marks, [Some("9-8-7-6".into()), None, not_known.clone()]);
            // Nothing of it is in the job that clients get.
            let text: String = s
                .conn
                .query_row("SELECT info FROM jobs WHERE id = 1", [], |r| r.get(0))
                .unwrap();
            assert!(
                !text.contains("9-8-7-6") && !text.contains("partial"),
                "{text}"
            );
        }
        // Back to 1.10.0: it opens the newer database and saves as it always did.
        {
            let conn = Connection::open(&path).unwrap();
            let version: i32 = conn
                .pragma_query_value(None, "user_version", |r| r.get(0))
                .unwrap();
            assert!(version as usize > 3);
            let later = super::super::unix_now() as i64 + 60;
            old_save(&conn, 1, later);
            old_save(&conn, 2, later);
            old_save(&conn, 4, later);
        }
        let s = JobStore::open(&path).unwrap();
        let marks: Vec<_> = s.load_marked().unwrap().into_iter().map(|j| j.1).collect();
        assert_eq!(marks, vec![not_known; 4]);
    }

    #[test]
    fn migrates_a_1_8_database_and_stores_the_schedule() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("jobs.db");
        // A queue written by KGet 1.8: schema v1, snapshot without scheduled_at.
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(MIGRATIONS[0]).unwrap();
            conn.pragma_update(None, "user_version", 1).unwrap();
            let mut old = serde_json::to_value(info(4, DownloadState::Queued)).unwrap();
            old.as_object_mut().unwrap().remove("scheduled_at");
            old.as_object_mut().unwrap().remove("kept_existing");
            conn.execute(
                "INSERT INTO jobs (id, state, info, updated_at) VALUES (4, 'queued', ?1, 1)",
                params![old.to_string()],
            )
            .unwrap();
        }
        let s = JobStore::open(&path).unwrap();
        assert_eq!(s.schema_version().unwrap(), MIGRATIONS.len() as i32);
        let all = s.load_all().unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].id, 4);
        assert_eq!(all[0].scheduled_at, None);
        // Not known, which is not "the job created the file".
        assert_eq!(all[0].kept_existing, None);

        let mut job = info(5, DownloadState::Queued);
        job.scheduled_at = Some(1_900_000_000);
        job.kept_existing = Some(false);
        s.save(&job).unwrap();
        let column = |id: i64| -> Option<i64> {
            s.conn
                .query_row(
                    "SELECT scheduled_at FROM jobs WHERE id = ?1",
                    params![id],
                    |r| r.get(0),
                )
                .unwrap()
        };
        assert_eq!(column(4), None);
        assert_eq!(column(5), Some(1_900_000_000));
        assert_eq!(s.get(5).unwrap().unwrap().scheduled_at, Some(1_900_000_000));
        assert_eq!(s.get(5).unwrap().unwrap().kept_existing, Some(false));
        drop(s);
        // Opening again does not run the migration twice.
        let s = JobStore::open(&path).unwrap();
        assert_eq!(s.load_all().unwrap().len(), 2);
        // v3: settings.
        assert_eq!(s.setting(METERED_SETTING).unwrap(), None);
        s.set_setting(METERED_SETTING, r#"{"on":true}"#).unwrap();
        s.set_setting(METERED_SETTING, r#"{"on":false}"#).unwrap();
        drop(s);
        let s = JobStore::open(&path).unwrap();
        assert_eq!(
            s.setting(METERED_SETTING).unwrap().as_deref(),
            Some(r#"{"on":false}"#)
        );
    }

    #[test]
    fn a_completed_job_keeps_no_password() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("jobs.db");
        let with_password = |id, state| {
            let mut info = info(id, state);
            info.job.url = "http://me:marked-pw@h/f".into();
            info.job.checksum_url = Some("http://me:marked-pw@h/f.sha256".into());
            info
        };
        let on_disk = || {
            std::fs::read_dir(dir.path()).unwrap().any(|file| {
                let bytes = std::fs::read(file.unwrap().path()).unwrap();
                String::from_utf8_lossy(&bytes).contains("marked-pw")
            })
        };
        {
            let s = JobStore::open(&path).unwrap();
            s.save(&with_password(1, DownloadState::Queued)).unwrap();
            // As KGet 1.9.2 left it.
            let old = serde_json::to_string(&with_password(2, DownloadState::Completed)).unwrap();
            s.conn
                .execute(
                    "INSERT INTO jobs (id, state, info, updated_at) VALUES (2, 'completed', ?1, 0)",
                    params![old],
                )
                .unwrap();
        }
        {
            let s = JobStore::open(&path).unwrap();
            let jobs = s.load_all().unwrap();
            assert_eq!(
                jobs[0].job.url, "http://me:marked-pw@h/f",
                "not started yet"
            );
            assert_eq!(jobs[1].job.url, "http://h/f");
            assert_eq!(
                jobs[1].job.checksum_url.as_deref(),
                Some("http://h/f.sha256")
            );
            // While the daemon runs, not only once it stopped.
            s.save(&with_password(1, DownloadState::Completed)).unwrap();
            assert!(!on_disk(), "after a job completed");
            s.save(&with_password(3, DownloadState::Paused)).unwrap();
            assert!(on_disk());
            s.delete(3).unwrap();
            assert!(!on_disk(), "after a job was removed");
        }
        assert!(!on_disk());
        {
            // A long queue of an older version, some of it removed.
            let conn = Connection::open(&path).unwrap();
            conn.pragma_update(None, "secure_delete", "OFF").unwrap();
            for id in 10..60 {
                for state in [DownloadState::Queued, DownloadState::Completed] {
                    let info = serde_json::to_string(&with_password(id, state)).unwrap();
                    conn.execute(
                        "INSERT OR REPLACE INTO jobs (id, state, info, updated_at)
                         VALUES (?1, ?2, ?3, 0)",
                        params![id as i64, state.as_str(), info],
                    )
                    .unwrap();
                }
            }
            conn.execute("DELETE FROM jobs WHERE id % 3 = 0", [])
                .unwrap();
        }
        assert!(on_disk());
        let s = JobStore::open(&path).unwrap();
        assert!(!on_disk(), "an old queue");
        assert!(s.load_all().unwrap().len() > 30);
    }

    /// One queue, all from `seed`: jobs saved as queued, then up to six at
    /// a time go, a step each, to completed. Their rows grow on the way, so
    /// that a page that had four of them has room for three. Returns how many
    /// rows are in the files, once the store is closed, besides the current
    /// ones: what the free space of the pages still holds.
    fn rows_in_free_space(seed: u64, tidy: bool) -> usize {
        const MARK: &[u8] = b"?token=SEG";
        let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut rnd = move |n: u64| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x % n
        };
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("jobs.db");
        let n = 20 + rnd(40);
        let folder = "p".repeat(60 + rnd(50) as usize);
        let token = "s".repeat(rnd(60) as usize);
        let mut jobs: Vec<JobInfo> = (1..=n)
            .map(|id| {
                let mut job = info(id, DownloadState::Queued);
                job.job.url = format!("http://127.0.0.1:9/fast{id}.bin?token=SEG{id}x{token}");
                job.job.output = Some(format!("/private/tmp/{folder}/dl/fast{id}.bin"));
                job
            })
            .collect();
        let mut store = JobStore::open(&db).unwrap();
        store.tidies = tidy;
        for job in &jobs {
            store.save(job).unwrap();
        }
        let mut step = vec![0u8; n as usize];
        loop {
            let going: Vec<usize> = (0..n as usize).filter(|k| step[*k] < 4).take(6).collect();
            if going.is_empty() {
                break;
            }
            let k = going[rnd(going.len() as u64) as usize];
            let job = &mut jobs[k];
            step[k] += 1;
            match step[k] {
                1 => {
                    job.state = DownloadState::Running;
                    job.started_at = Some(1_798_735_628);
                }
                2 => {} // `started`: the same row again
                3 => {
                    job.progress.bytes = 20;
                    job.progress.total = Some(20);
                    job.progress.percent = Some(100.0);
                    job.path = job.job.output.clone();
                    job.kept_existing = Some(false);
                }
                _ => {
                    job.state = DownloadState::Completed;
                    job.finished_at = Some(1_798_735_629);
                }
            }
            store.save(job).unwrap();
        }
        drop(store);
        let mut found = 0;
        for end in ["", "-wal", "-shm"] {
            let mut file = db.clone().into_os_string();
            file.push(end);
            let bytes = std::fs::read(&file).unwrap_or_default();
            found += bytes.windows(MARK.len()).filter(|w| *w == MARK).count();
        }
        found
    }

    /// The database is put in order when its last job completes and when it
    /// is closed: its pages have no free space with older rows then.
    #[test]
    fn a_closed_database_holds_only_its_rows() {
        assert!(hide_link_secrets(), "the test needs the default setting");
        let left: usize = (1..=100).map(|seed| rows_in_free_space(seed, true)).sum();
        assert_eq!(left, 0);
        // The test can tell: without the upkeep, some of the queues leave it.
        let without: usize = (1..=100).map(|seed| rows_in_free_space(seed, false)).sum();
        assert!(
            without > 0,
            "these queues no longer show what the upkeep is for"
        );
    }

    /// `cargo test --lib -- --ignored --nocapture the_cost_of_the_upkeep`
    #[test]
    #[ignore = "a measurement"]
    fn the_cost_of_the_upkeep() {
        for n in [100u64, 1_000, 10_000, 50_000] {
            let dir = tempfile::tempdir().unwrap();
            let store = JobStore::open(dir.path().join("jobs.db")).unwrap();
            store.conn.execute_batch("BEGIN").unwrap();
            for id in 1..=n {
                let mut job = info(id, DownloadState::Completed);
                job.job.url = format!("http://127.0.0.1:9/f{id}.bin?token=SEG{id}");
                job.job.output = Some(format!("/private/tmp/{}/f{id}.bin", "p".repeat(80)));
                store.save(&job).unwrap();
            }
            store.conn.execute_batch("COMMIT").unwrap();
            let size = std::fs::metadata(store.path()).unwrap().len();
            let mut times = Vec::new();
            for _ in 0..5 {
                store
                    .untidy
                    .store(true, std::sync::atomic::Ordering::Relaxed);
                let start = std::time::Instant::now();
                store.tidy();
                times.push(start.elapsed().as_secs_f64() * 1000.0);
            }
            times.sort_by(f64::total_cmp);
            println!(
                "UPKEEP {n} jobs, {size} bytes: median {:.1} ms, worst {:.1} ms",
                times[2], times[4]
            );
        }
    }

    #[test]
    fn save_load_delete_prune() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("jobs.db");
        {
            let s = JobStore::open(&path).unwrap();
            s.save(&info(1, DownloadState::Queued)).unwrap();
            s.save(&info(2, DownloadState::Completed)).unwrap();
            s.save(&info(3, DownloadState::Failed)).unwrap();
            s.save(&info(1, DownloadState::Paused)).unwrap();
        }
        let s = JobStore::open(&path).unwrap();
        let all = s.load_all().unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].state, DownloadState::Paused);
        assert_eq!(s.prune_finished(1).unwrap(), 1);
        s.delete(1).unwrap();
        assert!(s.get(1).unwrap().is_none());
        assert_eq!(s.load_all().unwrap().len(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }
}
