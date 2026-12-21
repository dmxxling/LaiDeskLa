//! v2.10.18: lightweight UI-thread heartbeat + stage watch (log only).
//!
//! The v2.10.17 on-device hang had a completely silent log: the UI thread was
//! blocked inside a `std::sync::Mutex` deadlock and no stage marker told us
//! where. This module is a diagnostics-only watchdog:
//!
//! * the UI thread calls [`beat`] from its 250 ms timer (and at the start/end
//!   of every important stage);
//! * critical stages call [`stage_enter`] / [`stage_exit`] so the last entered
//!   stage stays visible in atomics with no lock and no allocation;
//! * a background thread (spawned by the Windows UI, see [`spawn_watchdog`])
//!   checks every 2 s whether the heartbeat is stale and logs exactly **one**
//!   line per stall window: `ui-watchdog stalled=1 stalled_ms=… stage=…`.
//!
//! It never kills the process, never shows a dialog and never touches the UI
//! thread, so it cannot itself introduce a block. When the UI hangs again the
//! last log line names the blocked stage and how long it has been stuck.

use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Special stage id meaning "between tracked stages".
pub const STAGE_NONE: u8 = 0;
/// Paint path: icon-fallback cache lookup / request enqueue.
pub const STAGE_ICON_FALLBACK_PAINT: u8 = 1;
/// Background worker: three-stage Shell/COM icon extraction.
pub const STAGE_ICON_FALLBACK_WORKER: u8 = 2;
/// UI thread: taskbar-left placement / probe (`SetWindowPos` & friends).
pub const STAGE_TASKBAR_LEFT_PLACE: u8 = 3;
/// UI thread: partition-view Shell context-menu enumeration + filtering.
pub const STAGE_SHELL_MENU_ENUM: u8 = 4;
/// UI thread: shared tray/top-bar context menu modal loop.
pub const STAGE_TRAY_MENU: u8 = 5;
/// UI thread: toggling the status bar (show/hide + AppBar/layer updates).
pub const STAGE_TOGGLE_BAR: u8 = 6;
/// UI thread: applying a status-bar position change from settings.
pub const STAGE_APPLY_POSITION: u8 = 7;
/// UI thread: painting the taskbar-left status-bar surface.
pub const STAGE_TASKBAR_LEFT_PAINT: u8 = 8;
/// UI thread: `WM_WINDOWPOSCHANGED` handling (AppBar notification).
pub const STAGE_WINDOW_POS_CHANGED: u8 = 9;
/// UI thread: zone white-paper scan (`zone_white_item_paths`).
pub const STAGE_ZONE_WHITE_SCAN: u8 = 10;

/// All stage ids with their stable log names.
pub const STAGES: [(u8, &str); 11] = [
    (STAGE_NONE, "none"),
    (STAGE_ICON_FALLBACK_PAINT, "icon-fallback-paint"),
    (STAGE_ICON_FALLBACK_WORKER, "icon-fallback-worker"),
    (STAGE_TASKBAR_LEFT_PLACE, "taskbar-left-place"),
    (STAGE_SHELL_MENU_ENUM, "shell-menu-enum"),
    (STAGE_TRAY_MENU, "tray-menu"),
    (STAGE_TOGGLE_BAR, "toggle-bar"),
    (STAGE_APPLY_POSITION, "apply-position"),
    (STAGE_TASKBAR_LEFT_PAINT, "taskbar-left-paint"),
    (STAGE_WINDOW_POS_CHANGED, "window-pos-changed"),
    (STAGE_ZONE_WHITE_SCAN, "zone-white-scan"),
];

/// Stable log name of a stage id (unknown ids report `unknown`).
pub fn stage_name(id: u8) -> &'static str {
    STAGES
        .iter()
        .find(|(candidate, _)| *candidate == id)
        .map(|(_, name)| *name)
        .unwrap_or("unknown")
}

/// A UI thread that has not called [`beat`] for this long is reported stalled.
pub const STALL_THRESHOLD_MS: u64 = 4_000;
/// Minimum interval between two identical stall reports for one stall episode.
pub const STALL_REPORT_INTERVAL_MS: u64 = 5_000;

static HEARTBEAT_MS: AtomicU64 = AtomicU64::new(0);
static STAGE_ID: AtomicU8 = AtomicU8::new(STAGE_NONE);
static STAGE_SINCE_MS: AtomicU64 = AtomicU64::new(0);

/// Milliseconds since the Unix epoch (monotonic enough for stall detection and
/// the same clock the log timestamps use).
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

/// Marks the UI thread alive right now.
pub fn beat() {
    HEARTBEAT_MS.store(now_ms().max(1), Ordering::Relaxed);
}

/// Enters a critical stage: remembers the stage id and the entry time.
pub fn stage_enter(stage: u8) {
    let now = now_ms().max(1);
    STAGE_ID.store(stage, Ordering::Relaxed);
    STAGE_SINCE_MS.store(now, Ordering::Relaxed);
    HEARTBEAT_MS.store(now, Ordering::Relaxed);
}

/// Leaves the current stage; returns how many milliseconds it took (0 when
/// the exiting id did not own the current stage).
pub fn stage_exit(stage: u8) -> u64 {
    let now = now_ms().max(1);
    HEARTBEAT_MS.store(now, Ordering::Relaxed);
    let active = STAGE_ID.load(Ordering::Relaxed);
    let since = STAGE_SINCE_MS.load(Ordering::Relaxed);
    if active == stage {
        STAGE_ID.store(STAGE_NONE, Ordering::Relaxed);
        STAGE_SINCE_MS.store(0, Ordering::Relaxed);
        if since == 0 {
            return 0;
        }
        return now.saturating_sub(since);
    }
    if active == STAGE_NONE {
        return 0;
    }
    0
}

/// Time already spent in the current stage (0 when no stage is active).
pub fn stage_elapsed_ms() -> u64 {
    let stage = STAGE_ID.load(Ordering::Relaxed);
    if stage == STAGE_NONE {
        return 0;
    }
    let since = STAGE_SINCE_MS.load(Ordering::Relaxed);
    if since == 0 {
        return 0;
    }
    now_ms().saturating_sub(since)
}

/// Current heartbeat age in milliseconds; `u64::MAX` before the first beat.
pub fn heartbeat_age_ms() -> u64 {
    let beat_at = HEARTBEAT_MS.load(Ordering::Relaxed);
    if beat_at == 0 {
        return u64::MAX;
    }
    now_ms().saturating_sub(beat_at)
}

/// Current `(stage_id, ms_in_stage)` snapshot (stage 0 when between stages).
pub fn current_stage() -> (u8, u64) {
    (STAGE_ID.load(Ordering::Relaxed), stage_elapsed_ms())
}

/// Formats the single stall report line (pure, unit-tested).
pub fn stall_report_line(age_ms: u64, stage: u8, stage_ms: u64) -> String {
    format!(
        "ui-watchdog stalled=1 stalled_ms={age_ms} stage={} stage_ms={stage_ms} action=log-only",
        stage_name(stage)
    )
}

/// Waits `interval` then returns `true` when the UI thread looks stalled and
/// this stall episode has not been reported within the report interval.
/// `last_report_ms` is updated when the report is due. Pure timer logic kept
/// outside the thread loop so it can be unit-tested.
pub fn stall_report_due(
    now: u64,
    heartbeat_at: u64,
    last_report_ms: &mut u64,
) -> Option<u64> {
    if heartbeat_at == 0 {
        return None;
    }
    let age = now.saturating_sub(heartbeat_at);
    if age < STALL_THRESHOLD_MS {
        *last_report_ms = 0;
        return None;
    }
    if *last_report_ms != 0 && now.saturating_sub(*last_report_ms) < STALL_REPORT_INTERVAL_MS {
        return None;
    }
    *last_report_ms = now;
    Some(age)
}

/// v2.10.33: interval of the long-run resource heartbeat log line (10 min).
pub const RESOURCE_HEARTBEAT_INTERVAL_MS: u64 = 600_000;

/// v2.10.33: true when the long-run resource heartbeat is due. The first tick
/// (`last == 0`) always logs a startup baseline; afterwards at most one line
/// per 10 minutes.
pub fn resource_heartbeat_due(now: u64, last: u64) -> bool {
    last == 0 || now.saturating_sub(last) >= RESOURCE_HEARTBEAT_INTERVAL_MS
}

/// v2.10.33: one lightweight long-run resource line for real-device 10 min /
/// 1 h sampling (`mem_mb / handles / gdi_objects`). Pure and unit-tested.
pub fn resource_heartbeat_line(
    mem_mb: u64,
    peak_mb: u64,
    handles: u32,
    gdi_objects: u32,
    user_objects: u32,
) -> String {
    format!(
        "resource-heartbeat mem_mb={mem_mb} peak_mb={peak_mb} handles={handles} gdi_objects={gdi_objects} user_objects={user_objects}"
    )
}

/// Spawns the diagnostics-only watchdog thread. `logger` writes one line to
/// the regular UI log. The thread lives for the process lifetime.
pub fn spawn_watchdog(logger: fn(&str)) {
    let _ = std::thread::Builder::new()
        .name("laideskla-ui-watchdog".to_owned())
        .spawn(move || {
            let mut last_report_ms = 0u64;
            loop {
                std::thread::sleep(Duration::from_millis(2_000));
                let heartbeat_at = HEARTBEAT_MS.load(Ordering::Relaxed);
                let now = now_ms();
                if let Some(age) = stall_report_due(now, heartbeat_at, &mut last_report_ms) {
                    let (stage, stage_ms) = current_stage();
                    logger(&stall_report_line(age, stage, stage_ms));
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_names_are_unique_and_cover_every_id() {
        let mut seen = std::collections::HashSet::new();
        for (id, name) in STAGES {
            assert!(seen.insert(id), "duplicate stage id {id}");
            assert!(!name.is_empty());
            assert_eq!(stage_name(id), name);
        }
        assert_eq!(stage_name(STAGE_NONE), "none");
        assert_eq!(stage_name(250), "unknown");
    }

    #[test]
    fn stall_report_waits_for_the_threshold_and_rate_limits() {
        let mut last = 0u64;
        assert_eq!(stall_report_due(10_000, 0, &mut last), None);
        assert_eq!(stall_report_due(10_000, 9_500, &mut last), None);
        assert_eq!(last, 0);
        // 4 s stale → due.
        let age = stall_report_due(14_000, 9_500, &mut last).unwrap();
        assert_eq!(age, 4_500);
        assert_eq!(last, 14_000);
        // 1 s later → suppressed by the 5 s report interval.
        assert_eq!(stall_report_due(15_000, 9_500, &mut last), None);
        // 5 s later → next report.
        assert!(stall_report_due(19_000, 9_500, &mut last).is_some());
        // Recovery resets the episode.
        assert_eq!(stall_report_due(20_000, 19_800, &mut last), None);
        assert_eq!(last, 0);
    }

    #[test]
    fn stall_line_carries_stage_and_duration() {
        let line = stall_report_line(5_200, STAGE_TASKBAR_LEFT_PLACE, 5_100);
        assert!(line.contains("stalled=1"));
        assert!(line.contains("stalled_ms=5200"));
        assert!(line.contains("stage=taskbar-left-place"));
        assert!(line.contains("stage_ms=5100"));
        assert!(line.contains("action=log-only"));
    }

    #[test]
    fn v21033_resource_heartbeat_is_low_frequency_and_names_all_fields() {
        // First tick logs a baseline; then only once per 10 minutes.
        assert!(resource_heartbeat_due(1_000, 0));
        let start = 1_000u64;
        assert!(!resource_heartbeat_due(start + 599_999, start));
        assert!(resource_heartbeat_due(start + 600_000, start));
        assert!(!resource_heartbeat_due(start + 1_199_999, start + 600_000));
        assert!(resource_heartbeat_due(start + 1_200_000, start + 600_000));
        let line = resource_heartbeat_line(48, 72, 512, 118, 91);
        assert!(line.starts_with("resource-heartbeat "));
        assert!(line.contains("mem_mb=48"));
        assert!(line.contains("peak_mb=72"));
        assert!(line.contains("handles=512"));
        assert!(line.contains("gdi_objects=118"));
        assert!(line.contains("user_objects=91"));
    }

    #[test]
    fn stage_enter_and_exit_track_the_current_stage() {
        stage_enter(STAGE_ICON_FALLBACK_WORKER);
        assert_eq!(current_stage().0, STAGE_ICON_FALLBACK_WORKER);
        let _ = stage_exit(STAGE_ICON_FALLBACK_WORKER);
        assert_eq!(current_stage().0, STAGE_NONE);
        beat();
        assert!(heartbeat_age_ms() < 2_000);
    }
}
