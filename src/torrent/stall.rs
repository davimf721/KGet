//! Notice a torrent that receives nothing, say why, and decide when to connect
//! to its peers again (KGE-174).
//!
//! librqbit does not ask again for the blocks that a peer dropped when it took
//! the upload slot back (`choke`): the peer stays connected and nothing comes.
//! It also waits longer and longer (10 s, 1 min, 6 min, up to 1 h) before it
//! returns to a peer that it lost. Pausing and resuming the torrent clears
//! both, but it also gives up the place in the peers' queues, forgets every
//! peer and announces to the trackers again. So it must be rare, and it is only
//! for a torrent whose peers come back without a tracker: one that finds the
//! announce too early names no peers, and the download would be dead.

use std::time::{Duration, Instant};

use crate::events::TorrentStall;

/// How long without a byte until the user is told. Short silences are normal.
pub(super) const TELL_AFTER: Duration = Duration::from_secs(15);

/// How long a connected peer may be silent before librqbit drops it (10 s if
/// not set). Peers give their free slot to somebody else every 30 s, so 10 s
/// lose the place in the queue before its turn. Safe only with [`Watch`]: a
/// peer that dropped our requests is silent too.
pub(super) const PEER_SILENCE: Duration = Duration::from_secs(60);

/// A tracker asks to be left alone for this long between announces: 30 minutes
/// is the usual value. librqbit does not tell the one of each tracker. Only the
/// first restart may come sooner: a client that stops and comes back once is
/// normal.
const TRACKER_INTERVAL: Duration = Duration::from_secs(1800);

/// Shortest silence before a restart of a torrent with trackers. A peer that
/// says nothing at all is dropped by [`PEER_SILENCE`] before that and tried
/// again, which costs no other peer; the restart is for the one that dropped
/// our requests and still says that it is there.
const EARLY_RESTART: Duration = Duration::from_secs(90);

/// When [`Watch`] connects again.
#[derive(Clone, Copy)]
pub(super) struct Limits {
    /// Silence after these connections sent something: the requests were lost.
    pub lost: Duration,
    /// Silence of connections that never sent anything: they may be waiting
    /// for a slot. Doubles every time that connecting again brought nothing.
    pub first: Duration,
    /// Longest wait
    pub max: Duration,
    /// Shortest time between two restarts
    pub apart: Duration,
    /// The same for a torrent with trackers, see [`TRACKER_INTERVAL`]
    pub tracker: Duration,
    /// Shortest silence with trackers, see [`EARLY_RESTART`]
    pub early: Duration,
    /// Silence of one peer, see [`PEER_SILENCE`]
    pub peer: Duration,
    /// Silence after which a torrent that never got a byte gives up
    /// (`None`: it waits forever)
    pub give_up_empty: Option<Duration>,
    /// The same for a torrent that has some of its data
    pub give_up: Option<Duration>,
}

/// A torrent with nothing gives up after this long without a byte: nobody
/// has it, or nobody can be reached.
pub(super) const GIVE_UP_EMPTY: Duration = Duration::from_secs(600);

/// Two readings are a second apart. Longer than this, and the download did
/// not run in between.
const LOOK_GAP: Duration = Duration::from_secs(30);

/// A torrent that has some data waits longer: its peers were there.
pub(super) const GIVE_UP: Duration = Duration::from_secs(3600);

impl Limits {
    /// `secs` without a byte end the download; 0 = it waits forever.
    pub fn give_up_after(&mut self, secs: u64) {
        let limit = (secs > 0).then(|| Duration::from_secs(secs));
        (self.give_up_empty, self.give_up) = (limit, limit);
    }
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            lost: Duration::from_secs(20),
            first: PEER_SILENCE,
            max: Duration::from_secs(600),
            apart: Duration::from_secs(60),
            tracker: TRACKER_INTERVAL,
            early: EARLY_RESTART,
            peer: PEER_SILENCE,
            give_up_empty: Some(GIVE_UP_EMPTY),
            give_up: Some(GIVE_UP),
        }
    }
}

/// One reading of a torrent that is downloading.
#[derive(Clone, Copy, Default)]
pub(super) struct Reading {
    /// Bytes received since the torrent was started or resumed
    pub fetched: u64,
    /// Connected peers
    pub live: u64,
    /// Peers heard of
    pub known: u64,
}

pub(super) struct Watch {
    limits: Limits,
    fetched: u64,
    /// When the last byte came, or the download began
    last_byte: Instant,
    /// When the current connections began
    connected: Instant,
    /// No restart before this
    not_before: Option<Instant>,
    /// Restarts in a row that brought nothing
    in_vain: u32,
    reason: Option<TorrentStall>,
    /// The last time [`Watch::overdue`] was asked
    looked: Instant,
}

impl Watch {
    /// `trackers`: the torrent has some.
    pub fn new(mut limits: Limits, trackers: bool, now: Instant) -> Self {
        if trackers {
            limits.apart = limits.apart.max(limits.tracker);
            limits.lost = limits.lost.max(limits.early);
            limits.first = limits.first.max(limits.early);
        }
        Self {
            limits,
            fetched: 0,
            last_byte: now,
            connected: now,
            not_before: None,
            in_vain: 0,
            reason: None,
            looked: now,
        }
    }

    /// The files on disk are being checked: nothing can come yet. A restart
    /// made before still counts.
    pub fn checking(&mut self, now: Instant) {
        (self.fetched, self.last_byte, self.connected) = (0, now, now);
        self.reason = None;
    }

    /// Take a reading into account. `true` when it is time to
    /// [connect again](Self::restarted).
    pub fn read(&mut self, r: Reading, now: Instant) -> bool {
        if r.fetched != self.fetched {
            self.fetched = r.fetched;
            self.last_byte = now;
            self.in_vain = 0;
            self.reason = None;
            return false;
        }
        // The counts start from zero after a restart: keep the reason for a while.
        if self.reason.is_none() || now - self.connected >= TELL_AFTER {
            self.reason = Some(match r {
                Reading { live: 1.., .. } => TorrentStall::Waiting,
                Reading { known: 1.., .. } => TorrentStall::Unreachable,
                _ => TorrentStall::NoPeers,
            });
        }
        // With nobody to connect to, the trackers and the DHT keep looking.
        if r.known == 0 || self.not_before.is_some_and(|t| now < t) {
            return false;
        }
        let limit = if self.fetched > 0 {
            self.limits.lost
        } else {
            let doubled = self.limits.first * 2u32.pow(self.in_vain.min(10));
            doubled.min(self.limits.max)
        };
        now - self.last_byte.max(self.connected) >= limit
    }

    /// The connections were made again.
    pub fn restarted(&mut self, now: Instant) {
        if self.fetched == 0 {
            self.in_vain += 1;
        }
        self.fetched = 0;
        self.connected = now;
        self.not_before = Some(now + self.limits.apart);
    }

    /// The peers would not come back now: ask again later.
    pub fn postpone(&mut self, now: Instant) {
        self.not_before = Some(now + Duration::from_secs(60));
    }

    /// Why nothing comes and for how many seconds, once it is worth telling.
    pub fn stall(&self, now: Instant) -> Option<(TorrentStall, u64)> {
        let silence = now - self.last_byte;
        let reason = self.reason.filter(|_| silence >= TELL_AFTER)?;
        Some((reason, silence.as_secs()))
    }

    /// The seconds without a byte, once they are too many. `has_data`: the
    /// torrent has some of its data, from now or from an earlier run.
    ///
    /// Called at every reading. After a long time without one the count
    /// starts again: the computer slept (the clock of Windows counts that
    /// time), and the peers need a moment to be back.
    pub fn overdue(&mut self, has_data: bool, now: Instant) -> Option<u64> {
        if now - self.looked > LOOK_GAP {
            self.last_byte = now;
        }
        self.looked = now;
        let limit = if has_data {
            self.limits.give_up
        } else {
            self.limits.give_up_empty
        }?;
        let silence = now - self.last_byte;
        (silence >= limit).then_some(silence.as_secs())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ask once per second from `from` to `to`; the first second with an
    /// answer, and the answer.
    fn overdue_at(
        watch: &mut Watch,
        start: Instant,
        has_data: bool,
        (from, to): (u64, u64),
    ) -> Option<(u64, u64)> {
        (from..=to).find_map(|s| {
            let secs = watch.overdue(has_data, start + Duration::from_secs(s))?;
            Some((s, secs))
        })
    }

    #[test]
    fn a_torrent_gives_up_sooner_with_nothing_than_with_some_data() {
        let start = Instant::now();
        let mut watch = Watch::new(Limits::default(), false, start);
        assert_eq!(
            overdue_at(&mut watch, start, false, (0, 700)),
            Some((600, 600))
        );
        let mut watch = Watch::new(Limits::default(), false, start);
        assert_eq!(
            overdue_at(&mut watch, start, true, (0, 3700)),
            Some((3600, 3600))
        );

        // A byte, or a check of the files, starts the count again.
        let mut watch = Watch::new(Limits::default(), false, start);
        assert_eq!(overdue_at(&mut watch, start, false, (0, 500)), None);
        let reading = Reading {
            fetched: 1,
            live: 1,
            known: 1,
        };
        watch.read(reading, start + Duration::from_secs(500));
        assert_eq!(overdue_at(&mut watch, start, false, (501, 1000)), None);
        watch.checking(start + Duration::from_secs(1000));
        assert_eq!(
            overdue_at(&mut watch, start, false, (1001, 1700)),
            Some((1600, 600))
        );

        let mut limits = Limits::default();
        limits.give_up_after(30);
        let mut watch = Watch::new(limits, false, start);
        assert_eq!(overdue_at(&mut watch, start, true, (0, 60)), Some((30, 30)));
        limits.give_up_after(0);
        let mut watch = Watch::new(limits, false, start);
        assert_eq!(overdue_at(&mut watch, start, false, (0, 5000)), None);
    }

    /// The clock of Windows counts the time that the computer slept. The
    /// torrent that wakes up does not give up before it tried again.
    #[test]
    fn the_time_that_the_computer_slept_does_not_count() {
        let start = Instant::now();
        let mut watch = Watch::new(Limits::default(), false, start);
        assert_eq!(overdue_at(&mut watch, start, true, (0, 100)), None);
        // Two hours later, the next reading; then the whole limit again.
        let woke = 100 + 7200;
        assert_eq!(
            overdue_at(&mut watch, start, true, (woke, woke + 3599)),
            None
        );
        let then = overdue_at(&mut watch, start, true, (woke + 3600, woke + 3700));
        assert_eq!(then, Some((woke + 3600, 3600)));
    }

    /// Read once per second, from second `from` to `to`, and restart when told
    /// to. Returns the seconds of the restarts.
    fn run(
        watch: &mut Watch,
        start: Instant,
        (from, to): (u64, u64),
        reading: impl Fn(u64) -> Reading,
    ) -> Vec<u64> {
        let mut restarts = Vec::new();
        for s in from..to {
            let now = start + Duration::from_secs(s);
            if watch.read(reading(s), now) {
                watch.restarted(now);
                restarts.push(s);
            }
        }
        restarts
    }

    fn peers(fetched: u64, live: u64, known: u64) -> Reading {
        Reading {
            fetched,
            live,
            known,
        }
    }

    #[test]
    fn a_torrent_without_peers_is_never_restarted() {
        let start = Instant::now();
        let mut watch = Watch::new(Limits::default(), false, start);
        assert!(run(&mut watch, start, (0, 86_400), |_| peers(0, 0, 0)).is_empty());
        let end = start + Duration::from_secs(86_400);
        assert_eq!(watch.stall(end), Some((TorrentStall::NoPeers, 86_400)));
    }

    #[test]
    fn restarts_that_bring_nothing_become_rare() {
        for live in [0, 3] {
            let start = Instant::now();
            let mut watch = Watch::new(Limits::default(), false, start);
            let restarts = run(&mut watch, start, (0, 7_200), |_| peers(0, live, 9));
            assert_eq!(restarts[..5], [60, 180, 420, 900, 1500]);
            // Then every ten minutes.
            assert_eq!(restarts.len(), 14, "{restarts:?}");
        }
    }

    #[test]
    fn lost_requests_are_noticed_sooner_but_not_all_the_time() {
        let start = Instant::now();
        let mut watch = Watch::new(Limits::default(), false, start);
        // The connection sends for 5 s and stops.
        let first = run(&mut watch, start, (0, 40), |s| peers(1 + s.min(5), 1, 1));
        assert_eq!(first, [25]);
        // The new one too: a minute after the restart, not 20 s.
        let next = run(&mut watch, start, (40, 200), |s| peers(1 + s.min(45), 1, 1));
        assert_eq!(next[0], 85);
    }

    /// After the first restart, even when every one brings a little.
    #[test]
    fn a_tracker_is_not_asked_more_often_than_it_wants() {
        let start = Instant::now();
        let mut watch = Watch::new(Limits::default(), true, start);
        let (mut restarts, mut since) = (Vec::new(), 0);
        for s in 0..7_200 {
            let now = start + Duration::from_secs(s);
            // Every connection sends for 5 s and stops.
            if watch.read(peers(1 + (s - since).min(5), 1, 1), now) {
                watch.restarted(now);
                restarts.push(s);
                since = s;
            }
        }
        assert_eq!(restarts, [95, 1895, 3695, 5495]);
    }

    #[test]
    fn checking_the_files_does_not_allow_another_early_restart() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut watch = Watch::new(Limits::default(), true, start);
        assert!(!watch.read(peers(0, 1, 1), at(89)));
        assert!(watch.read(peers(0, 1, 1), at(90)));
        watch.restarted(at(90));
        watch.checking(at(100));
        assert!(!watch.read(peers(0, 1, 1), at(1889)));
        assert!(watch.read(peers(0, 1, 1), at(1890)));
    }

    #[test]
    fn a_postponed_restart_comes_a_minute_later() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut watch = Watch::new(Limits::default(), false, start);
        assert!(watch.read(peers(0, 1, 1), at(60)));
        watch.postpone(at(60));
        assert!(!watch.read(peers(0, 1, 1), at(119)));
        assert!(watch.read(peers(0, 1, 1), at(120)));
    }

    #[test]
    fn a_slow_torrent_is_not_a_stalled_one() {
        let start = Instant::now();
        let mut watch = Watch::new(Limits::default(), false, start);
        // One block every 14 seconds.
        for s in 0..3_600 {
            let now = start + Duration::from_secs(s);
            assert!(!watch.read(peers(1 + s / 14, 1, 1), now));
            assert_eq!(watch.stall(now), None);
        }
    }

    #[test]
    fn the_silence_is_counted_from_the_last_byte_across_restarts() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut watch = Watch::new(Limits::default(), false, start);
        run(&mut watch, start, (0, 11), |s| peers(1 + s, 2, 5));
        assert!(run(&mut watch, start, (11, 25), |_| peers(11, 2, 5)).is_empty());
        assert_eq!(watch.stall(at(24)), None);
        assert_eq!(watch.stall(at(25)), Some((TorrentStall::Waiting, 15)));
        assert_eq!(run(&mut watch, start, (25, 31), |_| peers(11, 2, 5)), [30]);
        // Just after it nobody is connected yet: that is no news.
        run(&mut watch, start, (31, 35), |_| peers(0, 0, 0));
        assert_eq!(watch.stall(at(34)), Some((TorrentStall::Waiting, 24)));
        run(&mut watch, start, (35, 50), |_| peers(0, 0, 5));
        assert_eq!(watch.stall(at(50)), Some((TorrentStall::Unreachable, 40)));
        // The first byte ends it.
        run(&mut watch, start, (50, 51), |_| peers(1, 1, 5));
        assert_eq!(watch.stall(at(51)), None);
    }
}
