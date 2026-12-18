//! Pure geometry-change gating for the status-bar AppBar.
//!
//! v2.9.0 rebuilt the AppBar on every display/session notification and on every
//! debounced reconfiguration tick. Because the rebuild itself makes Explorer
//! broadcast a work-area/display notification, the next tick saw "a change"
//! again and rebuilt, which produced the one-second `geometry updated →
//! Explorer restart recovery` loop reported in
//! `docs/v2.9.0缺陷单-几何循环闪烁.md`.
//!
//! This module holds the decision rules independent of Win32 so they can be
//! unit-tested on any host:
//!
//! * equal geometry (screen size, DPI, bar height, work-area bottom) is
//!   ignored even when the caller wants to "refresh";
//! * notifications that arrive right after our own AppBar rebuild are
//!   recognised as self-triggered echoes and swallowed (bounded budget plus a
//!   short window), rather than relying on debounce timing alone;
//! * a lost AppBar registration still asks for a rebuild, so Explorer restart
//!   recovery keeps working.

use std::time::{Duration, Instant};

/// Everything the primary-screen layout depends on. Two snapshots with the
/// same values need no re-layout and no AppBar rebuild.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GeometrySnapshot {
    pub screen_width: i32,
    pub screen_height: i32,
    pub dpi: u32,
    pub bar_height: i32,
    pub work_bottom: i32,
}

impl GeometrySnapshot {
    pub fn new(
        screen_width: i32,
        screen_height: i32,
        dpi: u32,
        bar_height: i32,
        work_bottom: i32,
    ) -> Self {
        Self {
            screen_width,
            screen_height,
            dpi,
            bar_height,
            work_bottom,
        }
    }
}

/// What an inbound notification turned out to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GeometryNotice {
    /// The geometry differs from the applied one, or the AppBar must be
    /// re-registered: re-layout and rebuild.
    Apply,
    /// Same numbers, arriving inside the post-rebuild window: an echo of our
    /// own AppBar rebuild. Swallow it without any work or log noise.
    SelfTriggered,
    /// Same numbers, outside the post-rebuild window: nothing to do.
    Duplicate,
}

impl GeometryNotice {
    pub fn needs_work(self) -> bool {
        self == GeometryNotice::Apply
    }

    pub fn is_self_triggered(self) -> bool {
        self == GeometryNotice::SelfTriggered
    }
}

/// Remembers the geometry that is currently applied to the window and layout,
/// and recognises the notifications our own AppBar rebuild provokes.
#[derive(Clone, Debug)]
pub struct GeometryGate {
    applied: Option<GeometrySnapshot>,
    /// How many similar notifications after a rebuild may still be echoes.
    echo_budget: u32,
    suppress_until: Option<Instant>,
    suppressed: u64,
}

impl Default for GeometryGate {
    fn default() -> Self {
        Self::new()
    }
}

impl GeometryGate {
    /// Explorer typically reports one work-area change and one display/setting
    /// change per rebuild; leave room for one extra without masking a real
    /// change (a real change never matches the applied snapshot anyway).
    pub const ECHO_BUDGET: u32 = 4;
    /// After this the gate falls back to plain equality; no notification stays
    /// suppressed for longer than this.
    pub const SUPPRESS_WINDOW: Duration = Duration::from_millis(1500);

    pub fn new() -> Self {
        Self {
            applied: None,
            echo_budget: 0,
            suppress_until: None,
            suppressed: 0,
        }
    }

    /// The geometry currently applied to the AppBar and layout.
    pub fn applied(&self) -> Option<GeometrySnapshot> {
        self.applied
    }

    /// True when `snapshot` differs from what is applied, i.e. a re-layout is
    /// required. Always true before the first snapshot has been applied.
    pub fn needs_apply(&self, snapshot: GeometrySnapshot) -> bool {
        self.applied != Some(snapshot)
    }

    /// Classifies an inbound notification at `now`.
    ///
    /// `appbar_registered` is false when Explorer restarted (or registration
    /// failed): the AppBar must be rebuilt even though the numbers are equal.
    pub fn classify(
        &mut self,
        snapshot: GeometrySnapshot,
        appbar_registered: bool,
        now: Instant,
    ) -> GeometryNotice {
        if self.applied == Some(snapshot) && appbar_registered {
            if self.echo_budget > 0 && self.suppress_until.is_some_and(|until| now < until) {
                self.echo_budget -= 1;
                self.suppressed += 1;
                return GeometryNotice::SelfTriggered;
            }
            return GeometryNotice::Duplicate;
        }
        GeometryNotice::Apply
    }

    /// Records that `snapshot` was applied, and arms the echo window for the
    /// notifications the rebuild itself will produce.
    pub fn note_applied(&mut self, snapshot: GeometrySnapshot, now: Instant) {
        self.applied = Some(snapshot);
        self.echo_budget = Self::ECHO_BUDGET;
        self.suppress_until = Some(now + Self::SUPPRESS_WINDOW);
    }

    /// Records the geometry without arming the echo window (startup, or a
    /// layout change that did not re-register the AppBar such as hiding it).
    pub fn note_layout(&mut self, snapshot: GeometrySnapshot) {
        self.applied = Some(snapshot);
        self.echo_budget = 0;
        self.suppress_until = None;
    }

    /// True while notifications matching the applied snapshot are likely
    /// echoes of our own AppBar rebuild.
    pub fn in_echo_window(&self, now: Instant) -> bool {
        self.suppress_until.is_some_and(|until| now < until)
    }

    /// Count of notifications swallowed as self-triggered echoes; used once in
    /// the diagnostic log instead of one line per echo.
    pub fn self_triggered_count(&self) -> u64 {
        self.suppressed
    }
}

#[cfg(test)]
mod tests {
    use super::{GeometryGate, GeometryNotice, GeometrySnapshot};
    use std::time::{Duration, Instant};

    fn base() -> GeometrySnapshot {
        GeometrySnapshot::new(2560, 1440, 144, 42, 1368)
    }

    #[test]
    fn first_snapshot_always_applies() {
        let gate = GeometryGate::new();
        assert!(gate.needs_apply(base()));
        assert!(gate.applied().is_none());
    }

    #[test]
    fn equal_snapshot_is_ignored_after_the_echo_window() {
        let mut gate = GeometryGate::new();
        let start = Instant::now();
        gate.note_applied(base(), start);
        let later = start + GeometryGate::SUPPRESS_WINDOW + Duration::from_millis(1);
        assert!(!gate.needs_apply(base()));
        assert_eq!(
            gate.classify(base(), true, later),
            GeometryNotice::Duplicate
        );
        assert_eq!(gate.self_triggered_count(), 0);
    }

    #[test]
    fn rebuild_echoes_are_swallowed_until_the_budget_runs_out() {
        let mut gate = GeometryGate::new();
        let start = Instant::now();
        gate.note_applied(base(), start);
        let echo_time = start + Duration::from_millis(400);
        for _ in 0..GeometryGate::ECHO_BUDGET {
            assert_eq!(
                gate.classify(base(), true, echo_time),
                GeometryNotice::SelfTriggered
            );
        }
        // Budget exhausted well inside the window: still no work.
        assert_eq!(
            gate.classify(base(), true, echo_time),
            GeometryNotice::Duplicate
        );
        assert_eq!(
            gate.self_triggered_count(),
            GeometryGate::ECHO_BUDGET as u64
        );
    }

    #[test]
    fn a_real_change_inside_the_echo_window_still_applies() {
        let mut gate = GeometryGate::new();
        let start = Instant::now();
        gate.note_applied(base(), start);
        let resized = GeometrySnapshot::new(2560, 1440, 144, 42, 1440);
        assert!(gate.needs_apply(resized));
        assert_eq!(
            gate.classify(resized, true, start + Duration::from_millis(50)),
            GeometryNotice::Apply
        );
    }

    #[test]
    fn dpi_change_inside_the_echo_window_still_applies() {
        let mut gate = GeometryGate::new();
        let start = Instant::now();
        gate.note_applied(base(), start);
        let scaled = GeometrySnapshot::new(2560, 1440, 96, 28, 1368);
        assert_eq!(
            gate.classify(scaled, true, start + Duration::from_millis(10)),
            GeometryNotice::Apply
        );
    }

    #[test]
    fn lost_appbar_registration_applies_even_with_equal_geometry() {
        let mut gate = GeometryGate::new();
        let start = Instant::now();
        gate.note_applied(base(), start);
        let echo_time = start + Duration::from_millis(100);
        assert_eq!(
            gate.classify(base(), false, echo_time),
            GeometryNotice::Apply
        );
    }

    #[test]
    fn re_applying_rearms_the_echo_budget() {
        let mut gate = GeometryGate::new();
        let start = Instant::now();
        gate.note_applied(base(), start);
        for _ in 0..GeometryGate::ECHO_BUDGET {
            let _ = gate.classify(base(), true, start);
        }
        let again = start + Duration::from_secs(30);
        gate.note_applied(base(), again);
        assert_eq!(
            gate.classify(base(), true, again + Duration::from_millis(5)),
            GeometryNotice::SelfTriggered
        );
    }

    #[test]
    fn echo_window_expires() {
        let mut gate = GeometryGate::new();
        let start = Instant::now();
        gate.note_applied(base(), start);
        assert!(gate.in_echo_window(start));
        assert!(
            gate.in_echo_window(start + GeometryGate::SUPPRESS_WINDOW - Duration::from_millis(1))
        );
        assert!(!gate.in_echo_window(start + GeometryGate::SUPPRESS_WINDOW));
    }

    #[test]
    fn hiding_the_bar_records_layout_without_an_echo_window() {
        let mut gate = GeometryGate::new();
        let start = Instant::now();
        gate.note_applied(base(), start);
        let hidden = GeometrySnapshot::new(2560, 1440, 144, 42, 1368);
        gate.note_layout(hidden);
        assert_eq!(
            gate.classify(hidden, false, start + Duration::from_millis(1)),
            GeometryNotice::Apply
        );
        assert!(!gate.needs_apply(hidden));
    }
}
