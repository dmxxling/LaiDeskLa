//! Private window-message ids shared by the top bar, the tray/watchdog helper
//! and the monitor sampler.
//!
//! Every id lives in the `WM_APP` (`0x8000..=0xBFFF`) private range and must
//! stay distinct. `topbar_proc` routes several of them with plain
//! `if msg == ...` checks before its `match msg`, so a duplicated id silently
//! reroutes a high-frequency message into an unrelated handler. That is what
//! produced the v2.9.1 "Explorer restart recovery every second" loop:
//! `WM_DEFER_SHELL_RECOVERY` and `WM_MONITOR_UPDATE` were both `0x8000 + 33`,
//! so every 1 Hz monitor post from the sampling thread ran
//! `recover_after_shell_restart` (re-embed, tray icon re-add, recovery log)
//! and the real `WM_MONITOR_UPDATE` arm was never reached.
//!
//! Keep all private message ids here, never as bare literals in a window proc.

/// Base of the `WM_APP` private window-message range.
pub const WM_APP_BASE: u32 = 0x8000;
/// Exclusive end of the `WM_APP` private range; `RegisterWindowMessage` ids
/// start at `0xC000`.
pub const WM_APP_END: u32 = 0xC000;

/// Posted by the directory watcher when a partition folder changed.
pub const WM_DIRECTORY_CHANGED: u32 = WM_APP_BASE + 31;
/// Posted from the AppBar callback (`ABN_POSCHANGED`) to defer re-embedding.
pub const WM_DEFER_EMBED: u32 = WM_APP_BASE + 32;
/// Posted by the monitor sampling thread when a fresh snapshot is ready.
pub const WM_MONITOR_UPDATE: u32 = WM_APP_BASE + 33;
/// Posted after a genuine `TaskbarCreated` to run Explorer restart recovery.
pub const WM_DEFER_SHELL_RECOVERY: u32 = WM_APP_BASE + 34;
/// v2.10.18: posted by the background icon-fallback worker to the zone list
/// view when a cached HICON became ready (or failed); the list view subclass
/// only invalidates its client area so `WM_PAINT` redraws from memory cache.
pub const WM_APP_ICON_READY: u32 = WM_APP_BASE + 35;
/// Tray icon callback (`NOTIFYICONDATAW.uCallbackMessage`).
pub const TRAY_MESSAGE: u32 = WM_APP_BASE + 41;
/// Posted by a second instance to ask the running one to refresh.
pub const WAKE_MESSAGE: u32 = WM_APP_BASE + 42;

/// Every private message id; keep in sync with the constants above.
pub const ALL_PRIVATE_MESSAGES: [u32; 7] = [
    WM_DIRECTORY_CHANGED,
    WM_DEFER_EMBED,
    WM_MONITOR_UPDATE,
    WM_DEFER_SHELL_RECOVERY,
    WM_APP_ICON_READY,
    TRAY_MESSAGE,
    WAKE_MESSAGE,
];

// Compile-time guard against the v2.9.1 regression: the recovery request must
// never alias the 1 Hz monitor update again.
const _: () = assert!(WM_DEFER_SHELL_RECOVERY != WM_MONITOR_UPDATE);
const _: () = assert!(WM_DEFER_SHELL_RECOVERY != WM_DEFER_EMBED);
const _: () = assert!(WM_DEFER_EMBED != WM_MONITOR_UPDATE);
const _: () = assert!(WM_APP_ICON_READY != WM_MONITOR_UPDATE);
const _: () = assert!(WM_APP_ICON_READY != WM_DEFER_SHELL_RECOVERY);
const _: () = assert!(WM_APP_ICON_READY != TRAY_MESSAGE);

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn private_messages_are_unique() {
        let mut seen = HashSet::new();
        for &id in &ALL_PRIVATE_MESSAGES {
            assert!(
                seen.insert(id),
                "duplicate private window message 0x{id:04X}"
            );
        }
        assert_eq!(seen.len(), ALL_PRIVATE_MESSAGES.len());
    }

    #[test]
    fn private_messages_stay_inside_the_wm_app_range() {
        for &id in &ALL_PRIVATE_MESSAGES {
            assert!(
                (WM_APP_BASE..WM_APP_END).contains(&id),
                "0x{id:04X} is outside WM_APP (0x8000..0xC000)"
            );
        }
    }

    #[test]
    fn recovery_request_does_not_alias_the_monitor_update() {
        // Regression: v2.9.0/v2.9.1 both used 0x8000 + 33, so every monitor
        // tick (default 1000 ms) entered `recover_after_shell_restart`.
        assert_ne!(WM_DEFER_SHELL_RECOVERY, WM_MONITOR_UPDATE);
        assert_eq!(WM_MONITOR_UPDATE, WM_APP_BASE + 33);
        assert_eq!(WM_DEFER_SHELL_RECOVERY, WM_APP_BASE + 34);
        assert_ne!(WM_DEFER_SHELL_RECOVERY, WM_DEFER_EMBED);
        assert_ne!(WM_DEFER_SHELL_RECOVERY, WM_DIRECTORY_CHANGED);
        assert_ne!(WM_DEFER_SHELL_RECOVERY, TRAY_MESSAGE);
        assert_ne!(WM_DEFER_SHELL_RECOVERY, WAKE_MESSAGE);
    }
}
