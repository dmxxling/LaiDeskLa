//! Pure decision rules and log formatting for Explorer restart recovery.
//!
//! Recovery is supposed to run only after a genuine `TaskbarCreated` (Explorer
//! restarted) and to stay quiet otherwise. `topbar_proc` still receives
//! `TaskbarCreated` echoes from its own AppBar registration, so the decision
//! is kept here, independent of Win32, and covered by unit tests:
//!
//! * an inbound `TaskbarCreated` while the AppBar registration is current,
//!   the geometry matches and the stored `DefView` is still alive is an echo
//!   and is ignored;
//! * while a recovery is already in flight, further broadcasts are coalesced;
//! * a destroyed `DefView` (a real Explorer restart) is never mistaken for an
//!   echo;
//! * deferred retries are bounded, so a shell that is not ready cannot loop.
//!
//! Every recovery pass also logs its trigger source and the old (stored) vs
//! current `DefView` handles with their `IsWindow` state, so a real-machine
//! log immediately shows where a recovery came from.

/// How a recovery pass was reached (printed in the log as `trigger=...`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoveryTrigger {
    /// Registered `TaskbarCreated` shell message.
    TaskbarCreated,
    /// `TIMER_RECONFIGURE` retry of an earlier deferred recovery.
    RetryTimer,
}

impl RecoveryTrigger {
    /// Greppable name used in the recovery log lines.
    pub fn message_name(self) -> &'static str {
        match self {
            Self::TaskbarCreated => "TaskbarCreated",
            Self::RetryTimer => "TIMER_RECONFIGURE(retry)",
        }
    }
}

/// What to do with an inbound `TaskbarCreated` broadcast.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskbarCreatedDisposition {
    /// A recovery is already pending: fold this broadcast into it.
    Coalesce,
    /// Registration, geometry and stored `DefView` are still current: this is
    /// an echo of our own AppBar registration, not an Explorer restart.
    IgnoreEcho,
    /// Treat as a genuine shell restart: reset shell state and recover.
    Recover,
}

/// Classifies an inbound `TaskbarCreated`.
///
/// `geometry_matches` is true when the current primary geometry equals the
/// last applied snapshot; `defview_intact` is true when the stored `DefView`
/// handle is still a live window and is still the desktop view returned by
/// Explorer. A real Explorer restart destroys that window.
pub fn classify_taskbar_created(
    recovery_pending: bool,
    appbar_registered: bool,
    geometry_matches: bool,
    defview_intact: bool,
) -> TaskbarCreatedDisposition {
    if recovery_pending {
        TaskbarCreatedDisposition::Coalesce
    } else if appbar_registered && geometry_matches && defview_intact {
        TaskbarCreatedDisposition::IgnoreEcho
    } else {
        TaskbarCreatedDisposition::Recover
    }
}

/// Maximum recovery passes per `TaskbarCreated` event (initial pass plus up
/// to two deferred retry passes). The next retry tick gives up.
pub const MAX_RECOVERY_ATTEMPTS: u32 = 3;

/// True for the initial pass and its bounded retries (`1..=3`). Later retry
/// ticks are refused so a shell that is not ready cannot loop.
pub fn recovery_attempt_allowed(attempts: u32) -> bool {
    (1..=MAX_RECOVERY_ATTEMPTS).contains(&attempts)
}

/// Formats a handle for the diagnostic log (`0x0` for null).
pub fn format_handle(handle: usize) -> String {
    format!("0x{handle:X}")
}

/// Fields printed on every recovery log line: trigger source plus old
/// (stored) and current `DefView` handles with their `IsWindow` results.
pub fn recovery_log_fields(
    trigger: RecoveryTrigger,
    old_defview: usize,
    old_is_window: bool,
    current_defview: usize,
    current_is_window: bool,
) -> String {
    format!(
        "trigger={} old-defview={} (iswindow={}) current-defview={} (iswindow={})",
        trigger.message_name(),
        format_handle(old_defview),
        u8::from(old_is_window),
        format_handle(current_defview),
        u8::from(current_is_window),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(trigger: RecoveryTrigger) -> String {
        recovery_log_fields(trigger, 0x1234, true, 0x5678, false)
    }

    #[test]
    fn echo_inside_the_current_shell_is_ignored() {
        // Our own AppBar rebuild / registration broadcast: same registration,
        // same geometry, stored DefView still the live desktop view.
        assert_eq!(
            classify_taskbar_created(false, true, true, true),
            TaskbarCreatedDisposition::IgnoreEcho
        );
    }

    #[test]
    fn taskbar_created_while_recovery_is_pending_is_coalesced() {
        assert_eq!(
            classify_taskbar_created(true, true, true, true),
            TaskbarCreatedDisposition::Coalesce
        );
        assert_eq!(
            classify_taskbar_created(true, false, false, false),
            TaskbarCreatedDisposition::Coalesce
        );
    }

    #[test]
    fn destroyed_defview_means_a_real_restart() {
        // Explorer restarted: the stored DefView window is gone even though
        // the registration flag or geometry might still look current.
        assert_eq!(
            classify_taskbar_created(false, true, true, false),
            TaskbarCreatedDisposition::Recover
        );
        assert_eq!(
            classify_taskbar_created(false, false, true, true),
            TaskbarCreatedDisposition::Recover
        );
        assert_eq!(
            classify_taskbar_created(false, true, false, true),
            TaskbarCreatedDisposition::Recover
        );
    }

    #[test]
    fn deferred_retries_are_bounded() {
        assert!(recovery_attempt_allowed(1));
        assert!(recovery_attempt_allowed(2));
        assert!(recovery_attempt_allowed(3));
        assert!(!recovery_attempt_allowed(4));
        assert!(!recovery_attempt_allowed(0));
        assert_eq!(MAX_RECOVERY_ATTEMPTS, 3);
    }

    #[test]
    fn log_fields_name_the_trigger_and_both_defview_handles() {
        let taskbar = fields(RecoveryTrigger::TaskbarCreated);
        assert_eq!(
            taskbar,
            "trigger=TaskbarCreated old-defview=0x1234 (iswindow=1) current-defview=0x5678 (iswindow=0)"
        );
        let retry = fields(RecoveryTrigger::RetryTimer);
        assert!(retry.starts_with("trigger=TIMER_RECONFIGURE(retry) "));
        assert!(retry.contains("old-defview=0x1234"));
        assert!(retry.contains("current-defview=0x5678"));
    }

    #[test]
    fn null_handle_is_printed_as_zero() {
        assert_eq!(format_handle(0), "0x0");
        assert_eq!(format_handle(0xABCD), "0xABCD");
    }
}
