//! Notice a torrent that receives nothing, say why, and decide when to connect
//! to its peers again (KGE-174).
//!
//! librqbit does not ask again for the blocks that a peer dropped when it took
//! the upload slot back (`choke`): the peer stays connected and nothing comes.
//! It also waits longer and longer (10 s, 1 min, 6 min, up to 1 h) before it
//! returns to a peer that it lost. Pausing and resuming the torrent clears
//! both, but it also gives up the place in the peers' queues and announces to
//! the trackers again, so it must be rare.

use std::time::{Duration, Instant};

use crate::events::TorrentStall;

/// How long without a byte until the user is told. Short silences are normal.
pub(super) const TELL_AFTER: Duration = Duration::from_secs(15);

/// How long a connected peer may be silent before librqbit drops it (10 s if
/// not set). Peers give their free slot to somebody else every 30 s, so 10 s
/// lose the place in the queue before its turn. Safe only with [`Watch`]: a
/// peer that dropped our requests is silent too.
pub(super) const PEER_SILENCE: Duration = Duration::from_secs(60);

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
    /// Shortest time between two restarts, for the sake of the trackers.
    pub apart: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            lost: Duration::from_secs(20),
            first: PEER_SILENCE,
            max: Duration::from_secs(600),
            apart: Duration::from_secs(60),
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
    restarted: bool,
    /// Restarts in a row that brought nothing
    in_vain: u32,
    reason: Option<TorrentStall>,
}

impl Watch {
    pub fn new(limits: Limits, now: Instant) -> Self {
        Self {
            limits,
            fetched: 0,
            last_byte: now,
            connected: now,
            restarted: false,
            in_vain: 0,
            reason: None,
        }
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
        if r.known == 0 || (self.restarted && now - self.connected < self.limits.apart) {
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
        self.restarted = true;
    }

    /// Why nothing comes and for how many seconds, once it is worth telling.
    pub fn stall(&self, now: Instant) -> Option<(TorrentStall, u64)> {
        let silence = now - self.last_byte;
        let reason = self.reason.filter(|_| silence >= TELL_AFTER)?;
        Some((reason, silence.as_secs()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let mut watch = Watch::new(Limits::default(), start);
        assert!(run(&mut watch, start, (0, 86_400), |_| peers(0, 0, 0)).is_empty());
        let end = start + Duration::from_secs(86_400);
        assert_eq!(watch.stall(end), Some((TorrentStall::NoPeers, 86_400)));
    }

    #[test]
    fn restarts_that_bring_nothing_become_rare() {
        for live in [0, 3] {
            let start = Instant::now();
            let mut watch = Watch::new(Limits::default(), start);
            let restarts = run(&mut watch, start, (0, 7_200), |_| peers(0, live, 9));
            assert_eq!(restarts[..5], [60, 180, 420, 900, 1500]);
            // Then every ten minutes.
            assert_eq!(restarts.len(), 14, "{restarts:?}");
        }
    }

    #[test]
    fn lost_requests_are_noticed_sooner_but_not_all_the_time() {
        let start = Instant::now();
        let mut watch = Watch::new(Limits::default(), start);
        // The connection sends for 5 s and stops.
        let first = run(&mut watch, start, (0, 40), |s| peers(1 + s.min(5), 1, 1));
        assert_eq!(first, [25]);
        // The new one too: a minute after the restart, not 20 s.
        let next = run(&mut watch, start, (40, 200), |s| peers(1 + s.min(45), 1, 1));
        assert_eq!(next[0], 85);
    }

    #[test]
    fn a_slow_torrent_is_not_a_stalled_one() {
        let start = Instant::now();
        let mut watch = Watch::new(Limits::default(), start);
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
        let mut watch = Watch::new(Limits::default(), start);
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
