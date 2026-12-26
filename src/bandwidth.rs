//! Global bandwidth: a live rate limiter shared by every job, time-of-day
//! profiles and the metered-network mode.
//!
//! [`RateLimiter`] caps the combined speed of all downloads that share it
//! (every job of one [`JobManager`](crate::jobs::JobManager)). Its limit can
//! change at any time and running transfers follow within about 100 ms,
//! without reconnecting.
//!
//! The job manager picks the limit from the configuration
//! ([`BandwidthConfig`] in `config.json` under `bandwidth`):
//!
//! ```json
//! "bandwidth": {
//!   "limit": 4194304,
//!   "profiles": [
//!     {"name": "work", "start": "08:00", "end": "18:00", "limit": 2097152},
//!     {"name": "night", "start": "23:00", "end": "06:00", "limit": null}
//!   ],
//!   "metered": {"mode": "limit", "limit": 262144}
//! }
//! ```
//!
//! - A profile covers local wall-clock time from `start` (inclusive) to `end`
//!   (exclusive). `end` before `start` crosses midnight; `start == end` is the
//!   whole day. Times are compared as clock readings, so DST changes need no
//!   special handling: `08:00` is `08:00` on every day.
//! - `limit` is in bytes per second; `null` or `0` means unlimited.
//! - When ranges overlap, the most restrictive one wins (unlimited counts as
//!   the least restrictive), whatever their order; on a tie the first wins.
//! - Outside every range the fixed `bandwidth.limit` applies (none by
//!   default). A range replaces it, also with a higher limit. The
//!   per-download `optimization.speed_limit` still applies to each download
//!   on its own.
//! - Metered mode (`kget queue throttle on`, JSON-RPC `throttle.set`)
//!   overrides the profiles: `limit` caps the queue at `metered.limit`,
//!   `pause` pauses running jobs and starts no new ones until it is turned
//!   off; a transfer that is still stopping stays at the metered limit
//!   meanwhile.
//! - The budget is shared: one transfer's wait also covers the bytes the
//!   others just took, so at a low limit each read waits longer the more
//!   transfers run (the combined rate stays at the limit).
//!
//! Covered transfers: HTTP(S) (single and turbo, also `hf://` and
//! `ollama://`), FTP and SFTP. BitTorrent and yt-dlp use their own engines
//! and are not limited.

use chrono::{NaiveTime, Timelike};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Longest single sleep of a throttled transfer, so a changed limit (or a
/// cancel) is noticed quickly.
const MAX_SLICE: Duration = Duration::from_millis(100);

/// Seconds in a day.
const DAY_SECS: u32 = 24 * 3600;

/// Metered limit used when the configuration gives none (256 KiB/s).
pub const DEFAULT_METERED_LIMIT: u64 = 256 * 1024;

// ============================================================================
// Rate limiter
// ============================================================================

/// A token bucket whose rate can change while transfers use it. Cheap to
/// clone (`Arc` inside); clones share the same budget.
///
/// Callers [`take`](Self::take) the bytes they just received and then sleep
/// for each [`wait_hint`](Self::wait_hint) until it returns `None`. A hint is
/// never longer than 100 ms and is computed from the current limit, so
/// raising or removing the limit speeds up waiting transfers at once.
///
/// ```rust
/// use kget::bandwidth::RateLimiter;
///
/// let limiter = RateLimiter::new(Some(1024 * 1024));
/// limiter.take(64 * 1024);
/// while let Some(d) = limiter.wait_hint() {
///     std::thread::sleep(d);
/// }
/// limiter.set_limit(None); // unlimited from now on
/// assert_eq!(limiter.wait_hint(), None);
/// ```
#[derive(Clone)]
pub struct RateLimiter {
    inner: Arc<LimiterInner>,
}

struct LimiterInner {
    /// Bytes per second, 0 = unlimited (read without the lock)
    limit: AtomicU64,
    bucket: Mutex<Bucket>,
}

struct Bucket {
    /// Available bytes; negative = debt to wait off
    tokens: f64,
    last: Instant,
}

impl std::fmt::Debug for RateLimiter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RateLimiter")
            .field("limit", &self.limit())
            .finish()
    }
}

impl Default for RateLimiter {
    fn default() -> Self {
        Self::new(None)
    }
}

impl RateLimiter {
    /// A limiter at `limit` bytes per second (`None` or `0` = unlimited).
    pub fn new(limit: Option<u64>) -> Self {
        Self {
            inner: Arc::new(LimiterInner {
                limit: AtomicU64::new(limit.unwrap_or(0)),
                bucket: Mutex::new(Bucket {
                    tokens: 0.0,
                    last: Instant::now(),
                }),
            }),
        }
    }

    /// Current limit in bytes per second (`None` = unlimited).
    pub fn limit(&self) -> Option<u64> {
        Some(self.inner.limit.load(Ordering::Relaxed)).filter(|l| *l > 0)
    }

    /// Change the limit; transfers waiting on the old one follow at once.
    pub fn set_limit(&self, limit: Option<u64>) {
        let new = limit.unwrap_or(0);
        let old = self.inner.limit.swap(new, Ordering::Relaxed);
        if old != new {
            let mut b = crate::guard::lock(&self.inner.bucket);
            // Start clean at the new rate: debt run up at the old rate holds
            // back at most one second of the new one, and credit earned at a
            // higher rate is dropped so a lower limit does not burst.
            b.tokens = b.tokens.min(0.0).max(-(new as f64));
            b.last = Instant::now();
        }
    }

    /// Account for `n` bytes just transferred.
    pub fn take(&self, n: u64) {
        if self.limit().is_none() {
            return;
        }
        let mut b = crate::guard::lock(&self.inner.bucket);
        self.refill(&mut b);
        b.tokens -= n as f64;
    }

    /// How long to sleep before transferring more, at most 100 ms; `None`
    /// when the budget allows it now. Call again after each sleep.
    pub fn wait_hint(&self) -> Option<Duration> {
        let limit = self.limit()?;
        let mut b = crate::guard::lock(&self.inner.bucket);
        self.refill(&mut b);
        if b.tokens >= 0.0 {
            return None;
        }
        Some(
            Duration::from_secs_f64(-b.tokens / limit as f64)
                .clamp(Duration::from_millis(1), MAX_SLICE),
        )
    }

    /// Wait (on this thread) until the budget allows more data, or until
    /// `stop` returns `true`.
    pub fn wait(&self, stop: impl Fn() -> bool) {
        while let Some(d) = self.wait_hint() {
            if stop() {
                return;
            }
            std::thread::sleep(d);
        }
    }

    /// Add what the current rate earned since the last call; the bucket
    /// holds at most one second of credit.
    fn refill(&self, b: &mut Bucket) {
        let limit = self.inner.limit.load(Ordering::Relaxed) as f64;
        let now = Instant::now();
        let earned = now.duration_since(b.last).as_secs_f64() * limit;
        b.tokens = (b.tokens + earned).min(limit);
        b.last = now;
    }
}

// ============================================================================
// Configuration
// ============================================================================

/// `bandwidth` section of `config.json`; see the [module documentation](self).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BandwidthConfig {
    /// Limit of the whole queue, in bytes per second, while no profile is in
    /// force; `None` or `0` = unlimited
    pub limit: Option<u64>,
    /// Time ranges with a global limit
    pub profiles: Vec<BandwidthProfile>,
    /// What metered mode does when it is turned on
    pub metered: MeteredConfig,
}

impl BandwidthConfig {
    /// The global limit at local clock time `t` with metered mode off: the
    /// profile in force, else the fixed limit.
    pub fn limit_at(&self, t: NaiveTime) -> Option<u64> {
        match active_profile(&self.profiles, t) {
            Some((_, profile)) => profile.limit_bps(),
            None => self.limit.filter(|l| *l > 0),
        }
    }
}

/// One time range of a [`BandwidthConfig`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BandwidthProfile {
    /// Name shown by `kget queue list` and `--doctor`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Local start time, `HH:MM` (inclusive)
    pub start: String,
    /// Local end time, `HH:MM` (exclusive); before `start` = crosses midnight
    pub end: String,
    /// Bytes per second; `None` or `0` = unlimited
    pub limit: Option<u64>,
}

impl BandwidthProfile {
    /// Start and end as clock times, or why they are invalid.
    pub fn times(&self) -> Result<(NaiveTime, NaiveTime), String> {
        let parse = |s: &str| {
            NaiveTime::parse_from_str(s.trim(), "%H:%M")
                .map_err(|_| format!("invalid time '{s}' (expected HH:MM)"))
        };
        Ok((parse(&self.start)?, parse(&self.end)?))
    }

    /// The limit, with `0` read as unlimited.
    pub fn limit_bps(&self) -> Option<u64> {
        self.limit.filter(|l| *l > 0)
    }

    /// `name` or `start-end`.
    pub fn label(&self) -> String {
        self.name
            .clone()
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| format!("{}-{}", self.start.trim(), self.end.trim()))
    }

    /// Whether `t` (local clock time) falls inside the range.
    pub fn covers(&self, t: NaiveTime) -> bool {
        let Ok((start, end)) = self.times() else {
            return false;
        };
        match start.cmp(&end) {
            std::cmp::Ordering::Less => start <= t && t < end,
            std::cmp::Ordering::Greater => t >= start || t < end,
            std::cmp::Ordering::Equal => true,
        }
    }
}

/// What metered mode does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeteredMode {
    /// Cap the whole queue at the metered limit
    #[default]
    Limit,
    /// Pause running jobs and start no new ones
    Pause,
}

impl MeteredMode {
    /// `"limit"` or `"pause"`.
    pub fn as_str(&self) -> &'static str {
        match self {
            MeteredMode::Limit => "limit",
            MeteredMode::Pause => "pause",
        }
    }
}

/// `bandwidth.metered` in `config.json`: the defaults of
/// `kget queue throttle on`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MeteredConfig {
    /// `limit` (default) or `pause`
    pub mode: MeteredMode,
    /// Bytes per second in `limit` mode (default 256 KiB/s)
    pub limit: Option<u64>,
}

/// Metered mode as it is switched at run time.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MeteredState {
    /// Metered mode is on
    pub on: bool,
    /// What it does while on
    pub mode: MeteredMode,
    /// Bytes per second in `limit` mode
    pub limit: u64,
}

impl MeteredState {
    /// Metered mode on, with the configured mode and limit.
    pub fn on(config: &MeteredConfig) -> Self {
        Self {
            on: true,
            mode: config.mode,
            limit: config
                .limit
                .filter(|l| *l > 0)
                .unwrap_or(DEFAULT_METERED_LIMIT),
        }
    }

    /// The queue is paused by metered mode.
    pub fn pauses(&self) -> bool {
        self.on && self.mode == MeteredMode::Pause
    }
}

// ============================================================================
// Range computation
// ============================================================================

/// The profile in force at local clock time `t`: among the ranges covering
/// `t`, the most restrictive (lowest limit; unlimited is the highest), the
/// first on a tie. `None` outside every range. Ranges with invalid times are
/// ignored ([`BandwidthProfile::times`] says why).
pub fn active_profile(
    profiles: &[BandwidthProfile],
    t: NaiveTime,
) -> Option<(usize, &BandwidthProfile)> {
    profiles
        .iter()
        .enumerate()
        .filter(|(_, p)| p.covers(t))
        .min_by_key(|(i, p)| (p.limit_bps().unwrap_or(u64::MAX), *i))
}

/// Seconds from local clock time `t` to the next range start or end (at
/// least 1, at most a day); `None` without valid ranges. Measured on the
/// clock face, so across a DST change it is off by the shift; callers wake
/// up at least every 30 seconds anyway and look again.
pub fn secs_to_next_change(profiles: &[BandwidthProfile], t: NaiveTime) -> Option<u32> {
    let now = t.num_seconds_from_midnight();
    profiles
        .iter()
        .filter_map(|p| p.times().ok())
        .flat_map(|(s, e)| [s, e])
        .map(|b| {
            let d = (b.num_seconds_from_midnight() + DAY_SECS - now) % DAY_SECS;
            if d == 0 { DAY_SECS } else { d }
        })
        .min()
}

/// Local clock time of a Unix timestamp (seconds).
pub fn local_time_of_day(unix: u64) -> NaiveTime {
    use chrono::TimeZone;
    i64::try_from(unix)
        .ok()
        .and_then(|t| chrono::Local.timestamp_opt(t, 0).single())
        .map(|t| t.time())
        .unwrap_or(NaiveTime::MIN)
}

/// Problems in the profiles, for `--doctor`.
pub fn profile_problems(config: &BandwidthConfig) -> Vec<String> {
    config
        .profiles
        .iter()
        .filter_map(|p| {
            p.times()
                .err()
                .map(|e| format!("profile '{}': {e}", p.label()))
        })
        .collect()
}

/// `2.0 MiB/s`, or `unlimited`.
pub fn format_rate(limit: Option<u64>) -> String {
    match limit.filter(|l| *l > 0) {
        Some(l) => format!("{}/s", humansize::format_size(l, humansize::BINARY)),
        None => "unlimited".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(h: u32, m: u32) -> NaiveTime {
        NaiveTime::from_hms_opt(h, m, 0).unwrap()
    }

    fn p(name: &str, start: &str, end: &str, limit: Option<u64>) -> BandwidthProfile {
        BandwidthProfile {
            name: Some(name.into()),
            start: start.into(),
            end: end.into(),
            limit,
        }
    }

    fn active(profiles: &[BandwidthProfile], at: NaiveTime) -> Option<String> {
        active_profile(profiles, at).and_then(|(_, p)| p.name.clone())
    }

    #[test]
    fn plain_range_is_start_inclusive_end_exclusive() {
        let ps = [p("work", "08:00", "18:00", Some(2 << 20))];
        assert_eq!(active(&ps, t(7, 59)), None);
        assert_eq!(active(&ps, t(8, 0)).as_deref(), Some("work"));
        assert_eq!(active(&ps, t(17, 59)).as_deref(), Some("work"));
        assert_eq!(active(&ps, t(18, 0)), None);
    }

    #[test]
    fn ranges_can_cross_midnight() {
        let ps = [p("night", "23:00", "06:00", None)];
        for (h, m) in [(23, 0), (23, 59), (0, 0), (3, 30), (5, 59)] {
            assert_eq!(active(&ps, t(h, m)).as_deref(), Some("night"), "{h}:{m}");
        }
        for (h, m) in [(6, 0), (12, 0), (22, 59)] {
            assert_eq!(active(&ps, t(h, m)), None, "{h}:{m}");
        }
        // start == end is the whole day.
        let all = [p("always", "00:00", "00:00", Some(1))];
        assert_eq!(active(&all, t(13, 37)).as_deref(), Some("always"));
    }

    #[test]
    fn overlaps_pick_the_most_restrictive() {
        let ps = [
            p("open", "00:00", "00:00", None),
            p("work", "08:00", "18:00", Some(2 << 20)),
            p("meeting", "14:00", "15:00", Some(256 << 10)),
            p("tie", "14:00", "16:00", Some(256 << 10)),
        ];
        assert_eq!(active(&ps, t(7, 0)).as_deref(), Some("open"));
        assert_eq!(active(&ps, t(9, 0)).as_deref(), Some("work"));
        // Order does not matter; on a tie the first wins.
        assert_eq!(active(&ps, t(14, 30)).as_deref(), Some("meeting"));
        assert_eq!(active(&ps, t(15, 30)).as_deref(), Some("tie"));
        let mut reversed = ps.to_vec();
        reversed.reverse();
        assert_eq!(active(&reversed, t(9, 0)).as_deref(), Some("work"));
        // 0 means unlimited, not "blocked".
        let zero = [
            p("zero", "00:00", "00:00", Some(0)),
            p("cap", "00:00", "00:00", Some(5)),
        ];
        assert_eq!(active(&zero, t(1, 0)).as_deref(), Some("cap"));
    }

    #[test]
    fn invalid_ranges_are_ignored_and_reported() {
        let ps = [
            p("bad", "8am", "18:00", Some(1)),
            p("ok", "08:00", "18:00", Some(2)),
        ];
        assert_eq!(active(&ps, t(9, 0)).as_deref(), Some("ok"));
        let problems = profile_problems(&BandwidthConfig {
            profiles: ps.to_vec(),
            ..Default::default()
        });
        assert_eq!(problems.len(), 1);
        assert!(
            problems[0].contains("'bad'") && problems[0].contains("8am"),
            "{problems:?}"
        );
    }

    #[test]
    fn next_change_wraps_around_midnight() {
        let ps = [
            p("work", "08:00", "18:00", Some(1)),
            p("night", "23:00", "06:00", None),
        ];
        assert_eq!(secs_to_next_change(&ps, t(7, 0)), Some(3600));
        assert_eq!(secs_to_next_change(&ps, t(8, 0)), Some(10 * 3600));
        assert_eq!(
            secs_to_next_change(&ps, t(23, 30)),
            Some(6 * 3600 + 30 * 60)
        );
        assert_eq!(secs_to_next_change(&[], t(1, 0)), None);
    }

    #[test]
    fn config_round_trips_and_defaults() {
        let json = r#"{"profiles":[{"name":"work","start":"08:00","end":"18:00","limit":2097152}],
                       "metered":{"mode":"pause"}}"#;
        let c: BandwidthConfig = serde_json::from_str(json).unwrap();
        assert_eq!(c.profiles[0].limit_bps(), Some(2097152));
        assert_eq!(c.metered.mode, MeteredMode::Pause);
        let on = MeteredState::on(&c.metered);
        assert!(on.pauses());
        assert_eq!(on.limit, DEFAULT_METERED_LIMIT);
        let empty: BandwidthConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(empty, BandwidthConfig::default());
    }

    #[test]
    fn limiter_paces_and_follows_a_new_limit_at_once() {
        let l = RateLimiter::new(Some(1000));
        l.take(500);
        let hint = l.wait_hint().unwrap();
        assert!(hint <= MAX_SLICE, "{hint:?}");
        // Removing the limit releases the waiter immediately.
        l.set_limit(None);
        assert_eq!(l.wait_hint(), None);
        assert_eq!(l.limit(), None);
        // A huge debt at a low rate is forgiven by a higher one.
        l.set_limit(Some(10));
        l.take(1_000_000);
        assert!(l.wait_hint().is_some());
        l.set_limit(Some(100_000_000));
        let start = Instant::now();
        l.wait(|| false);
        assert!(
            start.elapsed() < Duration::from_millis(500),
            "{:?}",
            start.elapsed()
        );
    }

    #[test]
    fn limiter_holds_the_average_rate() {
        // 200 KiB at 400 KiB/s: about half a second, never much less.
        let l = RateLimiter::new(Some(400 * 1024));
        let start = Instant::now();
        for _ in 0..50 {
            l.take(4 * 1024);
            l.wait(|| false);
        }
        let took = start.elapsed();
        assert!(took >= Duration::from_millis(400), "{took:?}");
        assert!(took < Duration::from_secs(3), "{took:?}");
    }

    #[test]
    fn stop_ends_the_wait() {
        let l = RateLimiter::new(Some(1));
        l.take(1_000_000);
        let start = Instant::now();
        l.wait(|| true);
        assert!(start.elapsed() < Duration::from_millis(50));
    }
}
