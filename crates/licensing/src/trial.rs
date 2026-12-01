//! The 14-day trial. Recording and editing never lock; after the trial, exports carry a small
//! watermark until a license is activated.

use serde::{Deserialize, Serialize};

use crate::License;

pub const TRIAL_DAYS: i64 = 14;
const DAY: i64 = 86_400;

/// When the app first ran, and the latest time it has seen (so turning the clock back doesn't
/// rewind the trial). Kept in two places (a settings file and the OS credential store) and
/// merged, so deleting one doesn't reset it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrialState {
    pub first_run: i64,
    pub last_seen: i64,
}

impl TrialState {
    pub fn start(now: i64) -> Self {
        Self { first_run: now, last_seen: now }
    }

    /// Combines two copies: the earliest start and the latest sighting win.
    pub fn merge(a: Option<TrialState>, b: Option<TrialState>) -> Option<TrialState> {
        match (a, b) {
            (Some(a), Some(b)) => Some(TrialState { first_run: a.first_run.min(b.first_run), last_seen: a.last_seen.max(b.last_seen) }),
            (x, None) | (None, x) => x,
        }
    }

    /// Records that the app ran at `now`.
    pub fn touch(&mut self, now: i64) {
        self.last_seen = self.last_seen.max(now);
    }

    /// Seconds of trial used: wall-clock time since the first run, never less than what was
    /// already seen (a clock set backwards doesn't give time back).
    pub fn used(&self, now: i64) -> i64 {
        (now.max(self.last_seen) - self.first_run).max(0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entitlement {
    Licensed(License),
    /// Whole days left, rounded up (14 on day one, 1 on the last day).
    Trial {
        days_left: i64,
    },
    TrialExpired,
}

impl Entitlement {
    pub fn watermark(&self) -> bool {
        matches!(self, Entitlement::TrialExpired)
    }
    pub fn is_licensed(&self) -> bool {
        matches!(self, Entitlement::Licensed(_))
    }
}

pub fn entitlement(now: i64, trial: &TrialState, license: Option<&License>) -> Entitlement {
    if let Some(l) = license {
        return Entitlement::Licensed(l.clone());
    }
    let left = TRIAL_DAYS * DAY - trial.used(now);
    if left <= 0 { Entitlement::TrialExpired } else { Entitlement::Trial { days_left: (left + DAY - 1) / DAY } }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: i64 = 1_764_547_200;

    #[test]
    fn counts_down_fourteen_days() {
        let t = TrialState::start(T0);
        assert_eq!(entitlement(T0, &t, None), Entitlement::Trial { days_left: 14 });
        assert_eq!(entitlement(T0 + DAY, &t, None), Entitlement::Trial { days_left: 13 });
        assert_eq!(entitlement(T0 + 13 * DAY + 1, &t, None), Entitlement::Trial { days_left: 1 });
        assert_eq!(entitlement(T0 + 14 * DAY, &t, None), Entitlement::TrialExpired);
        assert!(entitlement(T0 + 30 * DAY, &t, None).watermark());
    }

    #[test]
    fn turning_the_clock_back_does_not_extend_it() {
        let mut t = TrialState::start(T0);
        t.touch(T0 + 15 * DAY);
        assert_eq!(entitlement(T0 + DAY, &t, None), Entitlement::TrialExpired);
    }

    #[test]
    fn merging_keeps_the_earliest_start() {
        let a = TrialState { first_run: T0, last_seen: T0 + 5 };
        let b = TrialState { first_run: T0 + 9 * DAY, last_seen: T0 + 10 * DAY };
        let m = TrialState::merge(Some(a), Some(b)).unwrap();
        assert_eq!(m, TrialState { first_run: T0, last_seen: T0 + 10 * DAY });
        assert_eq!(TrialState::merge(None, Some(b)), Some(b));
    }

    #[test]
    fn a_license_wins() {
        let lic = License { id: "l".into(), email: "e@x".into(), name: String::new(), major: 1, issued_at: 0, kind: "standard".into(), key: String::new() };
        let t = TrialState::start(T0);
        assert!(entitlement(T0 + 99 * DAY, &t, Some(&lic)).is_licensed());
        assert!(!entitlement(T0 + 99 * DAY, &t, Some(&lic)).watermark());
    }
}
