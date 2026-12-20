//! v2.10.0 full native Shell folder zones.
//!
//! Blocks 2–5 (the four folder partitions) are rendered by real Explorer Shell
//! views (`IShellView` / `IFolderView2`) hosted inside a desktop-attached host
//! window instead of the owner-drawn icon grid. The module is split so every
//! piece of decision logic stays platform neutral and is unit-tested on any
//! host:
//!
//! - [`positions`]: icon position persistence (JSON, sentinel filtering,
//!   restore classification, corrupt-file backup);
//! - [`focus`]: the proto.5 idempotent keyboard focus model plus keyboard
//!   focus diagnostics helpers (key routing, kill-focus classification,
//!   keyboard-target selection and navigation-key focus redirect);
//! - [`diag`]: window-style planning, Win32 error names and the asynchronous
//!   item-count poll schedule;
//! - [`switch`]: sub-partition switch planning (save-before-load, lock block)
//!   and overflow badge arithmetic;
//! - `shell_host` (Windows only): the Win32 COM host that embeds one Shell
//!   view per block into a layered, desktop-attached window.
//!
//! v2.10.7: the v2.10.6 `LVN_BEGINDRAG` drag-out module was removed entirely;
//! the Shell view again owns its native drag (drag image, in-zone reordering
//! and the default move / Ctrl copy / Alt link semantics).
//! v2.10.8: [`drag_drop`] wraps the view's `IDropTarget` for internal drags
//! only (so hovering another icon rearranges instead of dropping onto a `.lnk`)
//! and answers `DI_GETDRAGIMAGE` with an original-size translucent ghost.
//! v2.10.9: [`selection_draw`] paints the light-blue selection box via the
//! list view's `NM_CUSTOMDRAW` so icons keep their 100% native brightness.
//! v2.10.11: drag stop-loss — the `DI_GETDRAGIMAGE` override and the self-drop
//! `LVM_SETITEMPOSITION` takeover are withdrawn (native Shell drag image again,
//! `Drop` forwarded unchanged); [`selection_draw`] now custom-draws **every**
//! item so unselected labels also get the 1 DIP dark drop shadow.

pub mod diag;
pub mod focus;
pub mod positions;
pub mod shell_menu;
pub mod switch;

#[cfg(windows)]
pub mod drag_drop;
#[cfg(windows)]
pub mod icon_fallback;
#[cfg(windows)]
pub mod selection_draw;
#[cfg(windows)]
pub mod shell_host;

/// Blocks that host a folder partition (block 1 is the real desktop and stays
/// untouched).
pub const ZONE_BLOCKS: [u8; 4] = [2, 3, 4, 5];

/// Allowed range of the layered zone background alpha (`zoneAlpha`).
///
/// v2.10.17: the default is **255 (fully opaque)**. The layered window alpha
/// multiplies the whole zone subtree — icons and labels included — so the old
/// default 200 drew every zone icon at 78 % opacity over the wallpaper and
/// made it look darker/greyer than the real desktop (work order §7).
/// Semi-transparency is now strictly opt-in via the settings selector, and the
/// default keeps icons at 100 % native brightness.
pub const ZONE_ALPHA_MIN: u8 = 80;
pub const ZONE_ALPHA_MAX: u8 = 255;
pub const ZONE_ALPHA_DEFAULT: u8 = 255;

/// Clamps a stored/requested zone alpha into the legal range.
pub fn clamp_zone_alpha(alpha: i64) -> u8 {
    alpha.clamp(ZONE_ALPHA_MIN as i64, ZONE_ALPHA_MAX as i64) as u8
}

/// Alpha percentage used by the settings combo labels.
pub fn alpha_percent(alpha: u8) -> i32 {
    ((alpha as i32 * 100) + 127) / 255
}

/// Settings dropdown options for `zoneAlpha`: a compact set of steps that
/// contains the default 200 and both range ends.
pub const ZONE_ALPHA_OPTIONS: [u8; 10] = [80, 100, 120, 140, 160, 180, 200, 220, 240, 255];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alpha_clamps_to_the_legal_range_and_keeps_default() {
        assert_eq!(clamp_zone_alpha(0), ZONE_ALPHA_MIN);
        assert_eq!(clamp_zone_alpha(79), ZONE_ALPHA_MIN);
        assert_eq!(clamp_zone_alpha(80), 80);
        assert_eq!(clamp_zone_alpha(200), 200);
        assert_eq!(clamp_zone_alpha(255), 255);
        assert_eq!(clamp_zone_alpha(999), ZONE_ALPHA_MAX);
        assert_eq!(clamp_zone_alpha(-4), ZONE_ALPHA_MIN);
        assert!((ZONE_ALPHA_MIN..=ZONE_ALPHA_MAX).contains(&ZONE_ALPHA_DEFAULT));
        // v2.10.17: default is opaque 255 so LWA_ALPHA never dims zone icons.
        assert_eq!(ZONE_ALPHA_DEFAULT, 255);
        assert_eq!(ZONE_ALPHA_DEFAULT, ZONE_ALPHA_MAX);
    }

    #[test]
    fn settings_alpha_options_cover_the_default_and_boundaries() {
        let mut sorted = ZONE_ALPHA_OPTIONS.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted, ZONE_ALPHA_OPTIONS.to_vec());
        assert_eq!(ZONE_ALPHA_OPTIONS[0], ZONE_ALPHA_MIN);
        assert_eq!(
            *ZONE_ALPHA_OPTIONS.last().unwrap(),
            ZONE_ALPHA_MAX
        );
        assert!(ZONE_ALPHA_OPTIONS.contains(&ZONE_ALPHA_DEFAULT));
        // Every option maps to a monotonic percentage between 31% and 100%.
        let mut last = 0;
        for alpha in ZONE_ALPHA_OPTIONS {
            let pct = alpha_percent(alpha);
            assert!(pct > last && pct <= 100, "alpha {alpha} -> {pct}%");
            last = pct;
        }
        assert_eq!(alpha_percent(255), 100);
        assert_eq!(alpha_percent(80), 31);
        assert_eq!(alpha_percent(200), 78);
    }
}
