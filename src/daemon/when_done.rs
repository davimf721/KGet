//! The daemon's when-done state: the setting, the countdown and the last
//! run. Pure state changes only; [`Service`](super::Service) saves the
//! setting, logs, and starts the command or the shutdown.
//! See [`crate::when_done`] for the behaviour.

use crate::when_done::{LastRun, Pending, WhenDone, WhenDoneAction, WhenDoneStatus};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// Key of the setting in the store (survives a restart).
pub const SETTING: &str = "when_done";

/// What the daemon must do after a state change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Run this `command` setting now
    Run(WhenDone),
    /// A shutdown or sleep countdown started
    Countdown(Pending),
    /// The countdown ended: shut down or sleep now
    Power(WhenDoneAction),
    /// The countdown stopped because a job became active again; the
    /// setting is armed again
    Aborted(WhenDoneAction),
}

#[derive(Debug, Default)]
struct State {
    setting: WhenDone,
    pending: Option<Pending>,
    /// The setting that started the countdown (to re-arm it on abort)
    pending_setting: Option<WhenDone>,
    last: Option<LastRun>,
}

/// The when-done state of one daemon.
#[derive(Debug)]
pub struct WhenDoneCell {
    state: Mutex<State>,
    countdown_secs: AtomicU64,
}

impl Default for WhenDoneCell {
    fn default() -> Self {
        Self::new(crate::when_done::countdown_from_env())
    }
}

impl WhenDoneCell {
    /// Off, with `countdown` before shutdown or sleep.
    pub fn new(countdown: Duration) -> Self {
        Self {
            state: Mutex::new(State::default()),
            countdown_secs: AtomicU64::new(countdown.as_secs()),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        crate::guard::lock(&self.state)
    }

    /// Change the countdown (tests).
    pub fn set_countdown(&self, countdown: Duration) {
        self.countdown_secs
            .store(countdown.as_secs(), Ordering::Relaxed);
    }

    /// The current setting.
    pub fn setting(&self) -> WhenDone {
        self.lock().setting.clone()
    }

    /// Everything a client shows.
    pub fn status(&self) -> WhenDoneStatus {
        let s = self.lock();
        WhenDoneStatus {
            setting: s.setting.clone(),
            countdown_secs: self.countdown_secs.load(Ordering::Relaxed),
            pending: s.pending,
            last: s.last.clone(),
            cancelled: None,
        }
    }

    /// Replace the setting (validated first). A countdown in progress
    /// stops: the new choice wins.
    pub fn set(&self, setting: WhenDone) -> Result<(), String> {
        setting.validate()?;
        let mut s = self.lock();
        s.setting = setting;
        s.pending = None;
        s.pending_setting = None;
        Ok(())
    }

    /// Stop the countdown. `true` if one was running. The setting stays as
    /// it is: `off` after a one-time action, armed with `always`.
    pub fn cancel(&self) -> bool {
        let mut s = self.lock();
        s.pending_setting = None;
        s.pending.take().is_some()
    }

    /// A countdown is running.
    pub fn has_pending(&self) -> bool {
        self.lock().pending.is_some()
    }

    /// A job reached `completed`, `failed` or `cancelled`; `idle` says
    /// whether the queue has finished. Fires the setting (and turns it off
    /// unless `always`) or does nothing.
    pub fn on_finished(&self, idle: bool, now: u64) -> Option<Step> {
        let mut s = self.lock();
        if !idle || s.pending.is_some() || s.setting.action == WhenDoneAction::Off {
            return None;
        }
        let fired = s.setting.clone();
        if !fired.always {
            s.setting = WhenDone::default();
        }
        if fired.action.is_power() {
            let pending = Pending {
                action: fired.action,
                at: now + self.countdown_secs.load(Ordering::Relaxed),
            };
            s.pending = Some(pending);
            s.pending_setting = Some(fired);
            Some(Step::Countdown(pending))
        } else {
            Some(Step::Run(fired))
        }
    }

    /// Called often while a countdown runs: a job that became active stops
    /// it (and re-arms the setting); at the deadline, shut down or sleep.
    pub fn on_tick(&self, idle: bool, now: u64) -> Option<Step> {
        let mut s = self.lock();
        let pending = s.pending?;
        if !idle {
            s.pending = None;
            if let Some(setting) = s.pending_setting.take()
                && s.setting.action == WhenDoneAction::Off
            {
                s.setting = setting;
            }
            return Some(Step::Aborted(pending.action));
        }
        if now < pending.at {
            return None;
        }
        s.pending = None;
        s.pending_setting = None;
        Some(Step::Power(pending.action))
    }

    /// Remember how the last action went.
    pub fn record(&self, last: LastRun) {
        self.lock().last = Some(last);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell() -> WhenDoneCell {
        WhenDoneCell::new(Duration::from_secs(60))
    }

    fn power(action: WhenDoneAction, always: bool) -> WhenDone {
        WhenDone {
            action,
            command: Vec::new(),
            always,
        }
    }

    #[test]
    fn off_or_busy_does_nothing() {
        let c = cell();
        assert_eq!(c.on_finished(true, 0), None);
        c.set(power(WhenDoneAction::Shutdown, false)).unwrap();
        assert_eq!(c.on_finished(false, 0), None);
        assert_eq!(c.setting().action, WhenDoneAction::Shutdown);
        assert_eq!(c.on_tick(true, 1000), None);
    }

    #[test]
    fn once_command_fires_one_time() {
        let c = cell();
        let s = WhenDone {
            action: WhenDoneAction::Command,
            command: vec!["true".into()],
            always: false,
        };
        c.set(s.clone()).unwrap();
        assert_eq!(c.on_finished(true, 5), Some(Step::Run(s)));
        assert_eq!(c.setting(), WhenDone::default());
        assert_eq!(c.on_finished(true, 6), None);
    }

    #[test]
    fn always_stays_armed() {
        let c = cell();
        let s = WhenDone {
            action: WhenDoneAction::Command,
            command: vec!["true".into()],
            always: true,
        };
        c.set(s.clone()).unwrap();
        assert_eq!(c.on_finished(true, 5), Some(Step::Run(s.clone())));
        assert_eq!(c.on_finished(true, 6), Some(Step::Run(s)));
    }

    #[test]
    fn shutdown_counts_down_and_can_be_cancelled() {
        let c = cell();
        c.set(power(WhenDoneAction::Shutdown, false)).unwrap();
        let step = c.on_finished(true, 100);
        assert_eq!(
            step,
            Some(Step::Countdown(Pending {
                action: WhenDoneAction::Shutdown,
                at: 160
            }))
        );
        assert_eq!(c.status().pending.unwrap().at, 160);
        // Another job finishing does not start a second countdown.
        assert_eq!(c.on_finished(true, 110), None);
        assert_eq!(c.on_tick(true, 159), None);
        assert!(c.cancel());
        assert!(!c.cancel());
        assert_eq!(c.on_tick(true, 200), None);
        // Once: cancelled means off.
        assert_eq!(c.setting().action, WhenDoneAction::Off);
    }

    #[test]
    fn the_deadline_powers_off() {
        let c = cell();
        c.set(power(WhenDoneAction::Sleep, true)).unwrap();
        c.on_finished(true, 0).unwrap();
        assert_eq!(
            c.on_tick(true, 60),
            Some(Step::Power(WhenDoneAction::Sleep))
        );
        assert!(!c.has_pending());
        assert_eq!(c.setting().action, WhenDoneAction::Sleep);
    }

    #[test]
    fn a_new_job_aborts_the_countdown_and_rearms() {
        let c = cell();
        c.set(power(WhenDoneAction::Shutdown, false)).unwrap();
        c.on_finished(true, 0).unwrap();
        assert_eq!(c.setting().action, WhenDoneAction::Off);
        assert_eq!(
            c.on_tick(false, 10),
            Some(Step::Aborted(WhenDoneAction::Shutdown))
        );
        assert!(!c.has_pending());
        assert_eq!(c.setting().action, WhenDoneAction::Shutdown);
    }

    #[test]
    fn a_new_setting_replaces_the_countdown() {
        let c = cell();
        c.set(power(WhenDoneAction::Shutdown, false)).unwrap();
        c.on_finished(true, 0).unwrap();
        c.set(WhenDone::default()).unwrap();
        assert!(!c.has_pending());
        assert_eq!(c.on_tick(true, 100), None);
        assert!(
            c.set(WhenDone {
                action: WhenDoneAction::Command,
                command: Vec::new(),
                always: false,
            })
            .is_err()
        );
    }
}
