//! Sub-partition switch planning and overflow arithmetic for native zones.
//!
//! Pure decision logic shared by the Windows host and its unit tests:
//! switching a block to another folder always saves the outgoing folder's icon
//! positions *before* the new folder's view is created and its saved positions
//! restored, while a locked block refuses to switch (the lock state lives in
//! `config.json` and is shown on the top-bar button).

use crate::native_zone::positions::normalize_folder_key;

/// Ordered steps executed for a real folder switch.
pub const SWITCH_STEPS: [&str; 2] = ["save-old-positions", "load-new-view-and-restore"];

/// What the host should do when the user asks block `block` to show
/// `next_path` while it currently shows `current_path`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwitchDecision {
    /// The current sub-partition is locked: stay on the current folder.
    BlockedLocked { block: u8 },
    /// Both paths address the same (normalized) folder: nothing to reload.
    SameFolder { block: u8, folder_key: String },
    /// Save the old folder's positions, then create the new view and restore
    /// the new folder's positions.
    SaveThenLoad {
        block: u8,
        from_key: String,
        to_key: String,
    },
}

impl SwitchDecision {
    /// Stages in the order the host must run them (empty when nothing to do).
    pub fn stages(&self) -> &'static [&'static str] {
        match self {
            SwitchDecision::SaveThenLoad { .. } => &SWITCH_STEPS,
            SwitchDecision::BlockedLocked { .. } | SwitchDecision::SameFolder { .. } => &[],
        }
    }
}

/// Plans a sub-partition switch for `block`.
pub fn plan_switch(
    block: u8,
    locked: bool,
    current_path: &str,
    next_path: &str,
) -> SwitchDecision {
    let from_key = normalize_folder_key(current_path);
    let to_key = normalize_folder_key(next_path);
    if locked && from_key != to_key {
        return SwitchDecision::BlockedLocked { block };
    }
    if from_key == to_key {
        return SwitchDecision::SameFolder {
            block,
            folder_key: to_key,
        };
    }
    SwitchDecision::SaveThenLoad {
        block,
        from_key,
        to_key,
    }
}

/// Number of entries that cannot fit in the visible grid (`columns × rows`)
/// of a zone, used for the honest overflow badge computed from
/// `IFolderView2::ItemCount`. Returns 0 when everything fits or inputs are
/// unavailable.
pub fn overflow_count(item_count: i32, columns: usize, rows: usize) -> i32 {
    if item_count <= 0 || columns == 0 || rows == 0 {
        return 0;
    }
    let capacity = (columns as i64).saturating_mul(rows as i64);
    ((item_count as i64) - capacity).max(0) as i32
}

/// Text of the overflow badge (`+N`), `None` when nothing overflows.
pub fn overflow_badge_label(item_count: i32, columns: usize, rows: usize) -> Option<String> {
    let count = overflow_count(item_count, columns, rows);
    (count > 0).then(|| format!("+{count}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unlocked_switch_saves_old_positions_before_loading_new_view() {
        let decision = plan_switch(2, false, r"C:\Root\2.1.游戏", r"C:\Root\2.2.影视");
        match &decision {
            SwitchDecision::SaveThenLoad {
                block,
                from_key,
                to_key,
            } => {
                assert_eq!(*block, 2);
                assert_eq!(from_key, r"c:\root\2.1.游戏");
                assert_eq!(to_key, r"c:\root\2.2.影视");
            }
            other => panic!("expected SaveThenLoad, got {other:?}"),
        }
        // Ordering contract: save first, then load/restore.
        assert_eq!(
            decision.stages(),
            &["save-old-positions", "load-new-view-and-restore"]
        );
    }

    #[test]
    fn path_spelling_variants_address_the_same_folder_without_reload() {
        for (a, b) in [
            (r"C:\Root\2.1.游戏", "c:/root/2.1.游戏/"),
            (r"\\?\C:\Root\Zone", r"C:\Root\Zone"),
            (r"C:\Root\\Zone\", r"C:\root\zone"),
        ] {
            let decision = plan_switch(3, false, a, b);
            match &decision {
                SwitchDecision::SameFolder { block, folder_key } => {
                    assert_eq!(*block, 3);
                    assert_eq!(*folder_key, normalize_folder_key(b));
                }
                other => panic!("expected SameFolder for {a} vs {b}, got {other:?}"),
            }
            assert!(decision.stages().is_empty());
        }
    }

    #[test]
    fn locked_block_refuses_a_different_folder_but_keeps_same_folder_noop() {
        let blocked = plan_switch(5, true, r"C:\Root\5.1.工作", r"C:\Root\5.2.网络");
        assert_eq!(blocked, SwitchDecision::BlockedLocked { block: 5 });
        assert!(blocked.stages().is_empty());

        let same = plan_switch(5, true, r"C:\Root\5.1.工作", r"c:/root/5.1.工作/");
        assert!(matches!(same, SwitchDecision::SameFolder { block: 5, .. }));
    }

    #[test]
    fn overflow_count_reports_items_beyond_the_visible_grid() {
        assert_eq!(overflow_count(0, 7, 3), 0);
        assert_eq!(overflow_count(-1, 7, 3), 0);
        assert_eq!(overflow_count(21, 7, 3), 0);
        assert_eq!(overflow_count(22, 7, 3), 1);
        assert_eq!(overflow_count(15, 7, 3), 0);
        assert_eq!(overflow_count(40, 12, 4), 0, "block 5 fits 48");
        assert_eq!(overflow_count(49, 12, 4), 1);
        // Degenerate geometry never panics or reports overflow.
        assert_eq!(overflow_count(10, 0, 5), 0);
        assert_eq!(overflow_count(10, 5, 0), 0);
        assert_eq!(overflow_badge_label(21, 7, 3), None);
        assert_eq!(overflow_badge_label(24, 7, 3).as_deref(), Some("+3"));
    }
}
