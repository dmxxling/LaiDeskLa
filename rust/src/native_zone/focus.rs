//! Keyboard / focus model and diagnostics for native Shell zones (v2.10.0).
//!
//! Pure logic (VK names, shortcut filtering, the proto.5 idempotent focus
//! model for multiple zones, kill-focus / foreground-change rules, keyboard
//! target selection and the navigation-key focus redirect used to fix the
//! intermittent arrow-key failure recorded on 2026-12-19). The Windows host
//! (`shell_host.rs`) calls these exact functions, and the tests here cover the
//! decisions it takes.

#![allow(dead_code)]

use std::collections::BTreeMap;

pub const VK_RETURN: u32 = 0x0D;
pub const VK_ESCAPE: u32 = 0x1B;
pub const VK_SHIFT: u32 = 0x10;
pub const VK_CONTROL: u32 = 0x11;
pub const VK_MENU: u32 = 0x12;
pub const VK_LEFT: u32 = 0x25;
pub const VK_UP: u32 = 0x26;
pub const VK_RIGHT: u32 = 0x27;
pub const VK_DOWN: u32 = 0x28;
pub const VK_HOME: u32 = 0x24;
pub const VK_END: u32 = 0x23;
pub const VK_PRIOR: u32 = 0x21;
pub const VK_NEXT: u32 = 0x22;
pub const VK_DELETE: u32 = 0x2E;
pub const VK_A: u32 = 0x41;
pub const VK_C: u32 = 0x43;
pub const VK_V: u32 = 0x56;
pub const VK_X: u32 = 0x58;
pub const VK_F2: u32 = 0x71;

/// `GUITHREADINFO.flags` bits that mean a menu loop owns the input queue.
pub const GUI_INMENUMODE_FLAG: u32 = 0x0000_0004;
pub const GUI_SYSTEMMENUMODE_FLAG: u32 = 0x0000_0008;
pub const GUI_POPUPMENUMODE_FLAG: u32 = 0x0000_0010;

/// Human-readable key name for the `key-accel` log line.
pub fn vk_name(vk: u32) -> String {
    match vk {
        VK_RETURN => "Enter".to_owned(),
        VK_ESCAPE => "Escape".to_owned(),
        VK_F2 => "F2".to_owned(),
        VK_DELETE => "Delete".to_owned(),
        VK_LEFT => "Left".to_owned(),
        VK_UP => "Up".to_owned(),
        VK_RIGHT => "Right".to_owned(),
        VK_DOWN => "Down".to_owned(),
        VK_HOME => "Home".to_owned(),
        VK_END => "End".to_owned(),
        VK_PRIOR => "PageUp".to_owned(),
        VK_NEXT => "PageDown".to_owned(),
        0x08 => "Backspace".to_owned(),
        0x20 => "Space".to_owned(),
        0x09 => "Tab".to_owned(),
        value if (0x30..=0x39).contains(&value) => {
            ((b'0' + (value - 0x30) as u8) as char).to_string()
        }
        value if (0x41..=0x5A).contains(&value) => {
            ((b'A' + (value - 0x41) as u8) as char).to_string()
        }
        other => format!("VK_0x{other:02x}"),
    }
}

/// The shortcuts the focus diagnostics log: arrows, Home/End/PgUp/PgDn,
/// Enter, F2, Delete, Escape and Ctrl+A/X/C/V.
pub fn is_observed_shortcut(vk: u32, ctrl: bool) -> bool {
    match vk {
        VK_F2 | VK_DELETE | VK_RETURN | VK_ESCAPE | VK_LEFT | VK_UP | VK_RIGHT | VK_DOWN
        | VK_HOME | VK_END | VK_PRIOR | VK_NEXT => true,
        VK_A | VK_C | VK_V | VK_X => ctrl,
        _ => false,
    }
}

/// Navigation keys that must move the shell view selection: arrows, Home, End,
/// PageUp and PageDown. Used by the focus redirect that repairs an armed
/// session whose focus drifted out of the active view subtree.
pub fn is_navigation_key(vk: u32) -> bool {
    matches!(
        vk,
        VK_LEFT | VK_UP | VK_RIGHT | VK_DOWN | VK_HOME | VK_END | VK_PRIOR | VK_NEXT
    )
}

pub fn shortcut_label(vk: u32, ctrl: bool, shift: bool, alt: bool) -> String {
    let mut label = String::new();
    if ctrl {
        label.push_str("Ctrl+");
    }
    if shift {
        label.push_str("Shift+");
    }
    if alt {
        label.push_str("Alt+");
    }
    label.push_str(&vk_name(vk));
    label
}

/// Auto-repeat `WM_KEYDOWN` messages (bit 30 of lParam) are skipped in logging
/// so holding an arrow key cannot flood the log; the initial press is logged.
pub fn should_log_key(vk: u32, ctrl: bool, repeat: bool) -> bool {
    is_observed_shortcut(vk, ctrl) && !repeat
}

/// Last `SVUIA_*` state requested from a zone's `IShellView::UIActivate`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UiActivateState {
    #[default]
    None,
    NoFocus,
    Focus,
}

impl UiActivateState {
    pub fn as_str(self) -> &'static str {
        match self {
            UiActivateState::None => "None",
            UiActivateState::NoFocus => "NoFocus",
            UiActivateState::Focus => "Focus",
        }
    }
}

/// Per-zone `UIActivate` bookkeeping and focus-model switch counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FocusState {
    ui_activate_state: UiActivateState,
    ui_activate_focus_calls: u32,
    ui_activate_nofocus_calls: u32,
}

impl FocusState {
    pub fn ui_activate_state(&self) -> UiActivateState {
        self.ui_activate_state
    }

    pub fn ui_activate_focus_calls(&self) -> u32 {
        self.ui_activate_focus_calls
    }

    pub fn ui_activate_nofocus_calls(&self) -> u32 {
        self.ui_activate_nofocus_calls
    }

    /// Records the view's startup `UIActivate(SVUIA_ACTIVATE_NOFOCUS)` without
    /// counting it as a focus-model switch (the startup call has its own
    /// `view-ui-activate` log line).
    pub fn sync_ui_activate_state(&mut self, state: UiActivateState) {
        self.ui_activate_state = state;
    }

    /// Records an actual `IShellView::UIActivate` call made by the focus model
    /// and counts it per state.
    pub fn record_ui_activate(&mut self, state: UiActivateState) {
        self.ui_activate_state = state;
        match state {
            UiActivateState::Focus => {
                self.ui_activate_focus_calls = self.ui_activate_focus_calls.saturating_add(1);
            }
            UiActivateState::NoFocus => {
                self.ui_activate_nofocus_calls = self.ui_activate_nofocus_calls.saturating_add(1);
            }
            UiActivateState::None => {}
        }
    }
}

/// What the host should do for one left click / double click inside a zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ZoneClickDecision {
    /// The click armed the session (was idle).
    pub newly_armed: bool,
    /// The armed session moved from this block to the clicked block (the host
    /// deactivates the previous block's view with `UIActivate(NOFOCUS)` and
    /// hands the input queue to the new one without a full disarm/re-arm).
    pub handed_over_from: Option<u8>,
    /// Call `UIActivate(SVUIA_ACTIVATE_FOCUS)` on the clicked zone's view.
    pub call_ui_activate_focus: bool,
    /// Call `SetFocus` on the clicked zone's keyboard target window.
    pub call_set_focus: bool,
}

impl ZoneClickDecision {
    /// True when the click needs no Win32 focus action at all (already armed
    /// on this block, already `Focus`, and focus already inside the zone tree).
    pub fn is_keep_armed_noop(&self) -> bool {
        !self.newly_armed
            && self.handed_over_from.is_none()
            && !self.call_ui_activate_focus
            && !self.call_set_focus
    }
}

/// Focus model across the four native zones.
///
/// The zone is "armed" from the first click inside a partition until Escape
/// (when no edit box / menu consumes it), a genuine focus move to another app,
/// or shutdown. While armed the UI thread keeps the input queue attached to
/// whatever thread was foreground at arm time and the active zone's view has
/// been activated with `UIActivate(SVUIA_ACTIVATE_FOCUS)`, so keyboard
/// messages reach the shell view without ever activating our host
/// (`WM_MOUSEACTIVATE` keeps returning `MA_NOACTIVATE`).
///
/// proto.5 rules preserved here:
/// - repeated clicks in the same armed zone are idempotent keep-alive (never
///   disarm/re-arm, never repeat `UIActivate(FOCUS)` while already `Focus`,
///   never `SetFocus` while focus is already in the zone tree);
/// - clicking a *different* zone hands the session over: the previous block is
///   deactivated with `UIActivate(NOFOCUS)` and the new block activated with
///   `UIActivate(FOCUS)`, without incrementing `focus_disarms` and without
///   detaching the input queue (no global flash);
/// - counters (`ui_activate_focus`, `ui_activate_nofocus`, `focus_disarms`,
///   `handovers`) are printed on the periodic sample log.
#[derive(Debug, Clone, Default)]
pub struct FocusModel {
    armed_block: Option<u8>,
    foreground_at_arm: usize,
    attached_thread: u32,
    zones: BTreeMap<u8, FocusState>,
    focus_disarms: u32,
    handovers: u32,
}

impl FocusModel {
    pub fn is_armed(&self) -> bool {
        self.armed_block.is_some()
    }

    pub fn armed_block(&self) -> Option<u8> {
        self.armed_block
    }

    pub fn foreground_at_arm(&self) -> usize {
        self.foreground_at_arm
    }

    pub fn attached_thread(&self) -> u32 {
        self.attached_thread
    }

    pub fn zone_state(&self, block: u8) -> FocusState {
        self.zones.get(&block).copied().unwrap_or_default()
    }

    pub fn ui_activate_state(&self, block: u8) -> UiActivateState {
        self.zone_state(block).ui_activate_state()
    }

    pub fn ui_activate_focus_calls(&self) -> u32 {
        self.zones
            .values()
            .map(|state| state.ui_activate_focus_calls())
            .sum()
    }

    pub fn ui_activate_nofocus_calls(&self) -> u32 {
        self.zones
            .values()
            .map(|state| state.ui_activate_nofocus_calls())
            .sum()
    }

    pub fn focus_disarms(&self) -> u32 {
        self.focus_disarms
    }

    pub fn handovers(&self) -> u32 {
        self.handovers
    }

    pub fn sync_ui_activate_state(&mut self, block: u8, state: UiActivateState) {
        self.zones.entry(block).or_default().sync_ui_activate_state(state);
    }

    pub fn record_ui_activate(&mut self, block: u8, state: UiActivateState) {
        self.zones.entry(block).or_default().record_ui_activate(state);
    }

    /// Decides the idempotent click action for a left click / double click in
    /// `block`. `focus_in_zone_tree` is true when `GetFocus()` already sits on
    /// the clicked zone's view or one of its descendants (the real
    /// `DirectUIHWND` / `SysListView32` keyboard target, a rename `Edit`, ...).
    /// `focus_in_active_view` — whether focus is inside the *active* zone's
    /// view subtree; when an armed session exists on this block but focus
    /// drifted to the host frame, `call_set_focus` is true again so the click
    /// repairs it.
    pub fn on_click(
        &mut self,
        block: u8,
        foreground_hwnd: usize,
        foreground_thread: u32,
        focus_in_view: bool,
    ) -> ZoneClickDecision {
        match self.armed_block {
            None => {
                self.armed_block = Some(block);
                self.foreground_at_arm = foreground_hwnd;
                self.attached_thread = foreground_thread;
                self.zones.entry(block).or_default();
                ZoneClickDecision {
                    newly_armed: true,
                    handed_over_from: None,
                    call_ui_activate_focus: true,
                    call_set_focus: !focus_in_view,
                }
            }
            Some(current) if current == block => {
                let state = self.zones.entry(block).or_default();
                let decision = ZoneClickDecision {
                    newly_armed: false,
                    handed_over_from: None,
                    call_ui_activate_focus: state.ui_activate_state() != UiActivateState::Focus,
                    call_set_focus: !focus_in_view,
                };
                decision
            }
            Some(previous) => {
                // Handover: keep the input queue attachment and foreground
                // reference, move the armed block, deactivate the previous
                // view and activate the clicked one.
                self.armed_block = Some(block);
                self.handovers = self.handovers.saturating_add(1);
                self.zones.entry(block).or_default();
                ZoneClickDecision {
                    newly_armed: false,
                    handed_over_from: Some(previous),
                    call_ui_activate_focus: true,
                    call_set_focus: !focus_in_view,
                }
            }
        }
    }

    /// Disarms the armed session. Returns the previous `(block, attached_thread)`
    /// when the state changed from armed to idle; the caller then detaches the
    /// input queue and calls `UIActivate(SVUIA_ACTIVATE_NOFOCUS)` on that block.
    pub fn disarm(&mut self, _reason: &str) -> Option<(u8, u32)> {
        let block = self.armed_block.take()?;
        let thread = self.attached_thread;
        self.foreground_at_arm = 0;
        self.attached_thread = 0;
        self.focus_disarms = self.focus_disarms.saturating_add(1);
        Some((block, thread))
    }

    /// Counters line shared by sample/exit logs.
    pub fn counters_line(&self) -> String {
        format!(
            "ui_activate_focus={} ui_activate_nofocus={} focus_disarms={} handovers={}",
            self.ui_activate_focus_calls(),
            self.ui_activate_nofocus_calls(),
            self.focus_disarms(),
            self.handovers()
        )
    }
}

/// Picks the real keyboard target inside a shell view's window subtree from
/// `(class_name, visible)` candidates: the visible `DirectUIHWND` or
/// `SysListView32` child (in that order), then any such child, then `None`
/// (caller falls back to the view window itself).
///
/// Why: `IShellView::GetWindow()` returns the outer shell-view window, but the
/// window that receives arrow keys / selection input is its `DirectUIHWND`
/// (or classic `SysListView32`) child. `SetFocus` on the outer frame alone can
/// leave keyboard input lost until a click lands on the child again — the
/// intermittent arrow-key failure recorded on 2026-12-19.
pub fn choose_keyboard_target(candidates: &[(String, bool)]) -> Option<usize> {
    let class_of = |wanted: &str| {
        candidates
            .iter()
            .enumerate()
            .filter(|(_, (class, _))| class == wanted)
            .max_by_key(|(_, (_, visible))| *visible)
            .map(|(index, _)| index)
    };
    for wanted in ["DirectUIHWND", "SysListView32"] {
        if let Some(index) = class_of(wanted) {
            if candidates[index].1 {
                return Some(index);
            }
        }
    }
    for wanted in ["DirectUIHWND", "SysListView32"] {
        if let Some(index) = class_of(wanted) {
            return Some(index);
        }
    }
    None
}

/// Whether a navigation key arriving while `armed` must first redirect focus
/// back to the active zone's keyboard target before `TranslateAccelerator`.
///
/// Only redirect when it is safe:
/// - the session is armed and the key is a navigation key (arrows/Home/End/
///   PgUp/PgDn);
/// - focus is NOT already inside the active view subtree;
/// - focus is not an edit-like control (rename box / search box / combo);
/// - focus does not belong to another own-process UI surface outside any zone
///   frame (top bar search box, settings page, popup) — those legitimately own
///   the keyboard;
/// - no menu loop (`GUI_INMENUMODE` etc.) is active.
pub fn should_redirect_nav_key(
    armed: bool,
    navigation_key: bool,
    focus_in_active_view: bool,
    focus_is_edit_like: bool,
    focus_same_process: bool,
    focus_is_zone_frame: bool,
    menu_in_mode: bool,
) -> bool {
    if !armed || !navigation_key || focus_in_active_view {
        return false;
    }
    if focus_is_edit_like || menu_in_mode {
        return false;
    }
    // Another own-process UI surface (settings, top bar, search popup) keeps
    // the keyboard; zone frames (host / outer view / other zone's frame) and
    // null / desktop focus are repaired.
    let own_ui_outside_zones = focus_same_process && !focus_is_zone_frame;
    !own_ui_outside_zones
}

pub fn is_desktop_window_class(class_name: &str) -> bool {
    matches!(
        class_name,
        "Progman" | "WorkerW" | "SHELLDLL_DefView" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
    )
}

/// Menu window class used by USER32 popup menus (`#32768`).
pub fn is_shell_menu_class(class_name: &str) -> bool {
    class_name == "#32768"
}

/// Why a `WM_KILLFOCUS` on a zone view must keep the session armed. Returns
/// `None` only when focus genuinely moved to another independent application
/// window.
///
/// Ignored targets (stay armed + `SVUIA_ACTIVATE_FOCUS`):
/// - `wparam == NULL`: transient focus loss during clicks / menus / Shell
///   internal switches — left to the 1 s `GetForegroundWindow()` check;
/// - the zone host/view window itself or any descendant (`DirectUIHWND`,
///   `SysListView32`, `Edit` rename box, `ComboBox`, ...);
/// - desktop shell windows (`Progman` / `WorkerW` / `SHELLDLL_DefView` /
///   `Shell_TrayWnd` / `Shell_SecondaryTrayWnd`) by class or root ancestor;
/// - shell menus (`#32768`) by class or root ancestor;
/// - same process / same UI thread popups and menus (including our own top
///   bar, search box, settings window and other zone hosts).
pub fn kill_focus_keep_reason(
    new_focus_is_null: bool,
    self_or_descendant: bool,
    same_process_or_thread: bool,
    class_name: &str,
    root_class_name: &str,
) -> Option<&'static str> {
    if new_focus_is_null {
        return Some("null");
    }
    if self_or_descendant {
        return Some("self-or-descendant");
    }
    if is_desktop_window_class(class_name) || is_desktop_window_class(root_class_name) {
        return Some("desktop-shell");
    }
    if is_shell_menu_class(class_name) || is_shell_menu_class(root_class_name) {
        return Some("shell-menu");
    }
    if same_process_or_thread {
        return Some("same-process");
    }
    None
}

/// Whether a `WM_KILLFOCUS` target releases the armed session. Only a real
/// switch to another application window does.
pub fn kill_focus_disarms(
    armed: bool,
    new_focus_is_null: bool,
    self_or_descendant: bool,
    same_process_or_thread: bool,
    class_name: &str,
    root_class_name: &str,
) -> bool {
    armed
        && kill_focus_keep_reason(
            new_focus_is_null,
            self_or_descendant,
            same_process_or_thread,
            class_name,
            root_class_name,
        )
        .is_none()
}

/// Rule used by the 1 s tick: a foreground change disarms the keyboard session
/// only when the new foreground window belongs to some other app. Switching to
/// the desktop itself (Progman / WorkerW / SHELLDLL_DefView / taskbar), a
/// shell menu (`#32768`), this process/thread's own window or the same window
/// must not cancel the session, because clicking a DefView child zone while the
/// desktop owns the foreground is the normal case on a real machine.
pub fn foreground_change_disarms(
    foreground_at_arm: usize,
    new_foreground: usize,
    new_class: &str,
    new_root_class: &str,
    new_same_process_or_thread: bool,
) -> bool {
    if new_foreground == 0 || new_foreground == foreground_at_arm {
        return false;
    }
    if is_desktop_window_class(new_class) || is_desktop_window_class(new_root_class) {
        return false;
    }
    if is_shell_menu_class(new_class) || is_shell_menu_class(new_root_class) {
        return false;
    }
    if new_same_process_or_thread {
        return false;
    }
    true
}

/// Classes of child edit controls whose Escape belongs to them (rename box /
/// combo box), not to the focus-session release.
pub fn is_edit_like_class(class_name: &str) -> bool {
    matches!(
        class_name,
        "Edit"
            | "ComboBox"
            | "ComboBoxEx32"
            | "RichEdit"
            | "RichEdit20A"
            | "RichEdit20W"
            | "RichEdit50W"
            | "RICHEDIT50W"
    )
}

pub fn gui_flags_in_menu(gui_flags: u32) -> bool {
    (gui_flags & (GUI_INMENUMODE_FLAG | GUI_SYSTEMMENUMODE_FLAG | GUI_POPUPMENUMODE_FLAG)) != 0
}

/// Escape releases the armed session only when no child edit box has focus
/// and no menu loop is active (so Escape can cancel a rename / close a menu).
pub fn escape_disarms(armed: bool, edit_like_focus: bool, menu_in_mode: bool) -> bool {
    armed && !edit_like_focus && !menu_in_mode
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vk_names_cover_checklist_keys_and_fallbacks() {
        assert_eq!(vk_name(VK_RETURN), "Enter");
        assert_eq!(vk_name(VK_ESCAPE), "Escape");
        assert_eq!(vk_name(VK_F2), "F2");
        assert_eq!(vk_name(VK_DELETE), "Delete");
        assert_eq!(vk_name(VK_LEFT), "Left");
        assert_eq!(vk_name(VK_UP), "Up");
        assert_eq!(vk_name(VK_RIGHT), "Right");
        assert_eq!(vk_name(VK_DOWN), "Down");
        assert_eq!(vk_name(VK_HOME), "Home");
        assert_eq!(vk_name(VK_END), "End");
        assert_eq!(vk_name(VK_PRIOR), "PageUp");
        assert_eq!(vk_name(VK_NEXT), "PageDown");
        assert_eq!(vk_name(VK_A), "A");
        assert_eq!(vk_name(0x30), "0");
        assert_eq!(vk_name(0x7B), "VK_0x7b");
    }

    #[test]
    fn shortcut_filter_covers_all_checklist_shortcuts() {
        for vk in [
            VK_F2, VK_DELETE, VK_RETURN, VK_ESCAPE, VK_LEFT, VK_UP, VK_RIGHT, VK_DOWN, VK_HOME,
            VK_END, VK_PRIOR, VK_NEXT,
        ] {
            assert!(is_observed_shortcut(vk, false), "vk=0x{vk:02x}");
        }
        for vk in [VK_A, VK_C, VK_V, VK_X] {
            assert!(is_observed_shortcut(vk, true), "Ctrl+0x{vk:02x}");
            assert!(!is_observed_shortcut(vk, false), "plain 0x{vk:02x}");
        }
        assert!(!is_observed_shortcut(0x7B, true), "F12 is not observed");
        assert_eq!(shortcut_label(VK_A, true, false, false), "Ctrl+A");
        assert_eq!(shortcut_label(VK_F2, false, false, false), "F2");
        assert_eq!(
            shortcut_label(VK_DELETE, true, true, false),
            "Ctrl+Shift+Delete"
        );
    }

    #[test]
    fn navigation_keys_are_exactly_arrows_home_end_pgup_pgdn() {
        for vk in [VK_LEFT, VK_UP, VK_RIGHT, VK_DOWN, VK_HOME, VK_END, VK_PRIOR, VK_NEXT] {
            assert!(is_navigation_key(vk), "vk=0x{vk:02x}");
        }
        for vk in [VK_RETURN, VK_ESCAPE, VK_F2, VK_DELETE, VK_A, 0x42, 0x7B] {
            assert!(!is_navigation_key(vk), "vk=0x{vk:02x}");
        }
    }

    #[test]
    fn auto_repeat_is_skipped_but_first_press_is_logged() {
        assert!(should_log_key(VK_DOWN, false, false));
        assert!(!should_log_key(VK_DOWN, false, true));
        assert!(should_log_key(VK_C, true, false));
        assert!(!should_log_key(VK_C, true, true));
        assert!(!should_log_key(0x42, false, false), "plain B is not logged");
    }

    #[test]
    fn focus_state_records_ui_activate_calls_per_state() {
        let mut state = FocusState::default();
        assert_eq!(state.ui_activate_state(), UiActivateState::None);
        state.sync_ui_activate_state(UiActivateState::NoFocus);
        assert_eq!(state.ui_activate_state(), UiActivateState::NoFocus);
        assert_eq!(state.ui_activate_focus_calls(), 0);
        assert_eq!(state.ui_activate_nofocus_calls(), 0);
        state.record_ui_activate(UiActivateState::Focus);
        assert_eq!(state.ui_activate_state(), UiActivateState::Focus);
        assert_eq!(state.ui_activate_focus_calls(), 1);
        state.record_ui_activate(UiActivateState::NoFocus);
        assert_eq!(state.ui_activate_nofocus_calls(), 1);
        assert_eq!(state.ui_activate_state(), UiActivateState::NoFocus);
    }

    #[test]
    fn repeated_clicks_in_one_zone_arm_once_and_call_ui_activate_focus_once() {
        let mut model = FocusModel::default();
        model.sync_ui_activate_state(2, UiActivateState::NoFocus);
        let mut attach_count = 0;
        let mut focus_calls = 0;
        let mut set_focus_calls = 0;
        for click in 0..10 {
            let focus_in_view = click > 0;
            let decision = model.on_click(2, 0x10, 7, focus_in_view);
            if decision.newly_armed {
                attach_count += 1;
            }
            if decision.call_ui_activate_focus {
                model.record_ui_activate(2, UiActivateState::Focus);
                focus_calls += 1;
            }
            if decision.call_set_focus {
                set_focus_calls += 1;
            }
            if click > 0 {
                assert!(
                    decision.is_keep_armed_noop(),
                    "click {click} must be an idempotent keep-armed no-op: {decision:?}"
                );
            }
            assert!(model.is_armed());
            assert_eq!(model.armed_block(), Some(2));
        }
        assert_eq!(attach_count, 1, "arm/attach only once");
        assert_eq!(focus_calls, 1, "UIActivate(FOCUS) only once");
        assert_eq!(set_focus_calls, 1, "SetFocus only on the first click");
        assert_eq!(model.ui_activate_state(2), UiActivateState::Focus);
        assert_eq!(model.ui_activate_focus_calls(), 1);
        assert_eq!(model.ui_activate_nofocus_calls(), 0);
        assert_eq!(model.focus_disarms(), 0);
        assert_eq!(model.handovers(), 0);
    }

    #[test]
    fn armed_click_repairs_focus_when_focus_drifted_out_of_view() {
        let mut model = FocusModel::default();
        model.sync_ui_activate_state(2, UiActivateState::NoFocus);
        let first = model.on_click(2, 0x20, 9, false);
        assert!(first.newly_armed && first.call_ui_activate_focus && first.call_set_focus);
        model.record_ui_activate(2, UiActivateState::Focus);
        // Focus sits on the DirectUIHWND child: no-op.
        assert!(model.on_click(2, 0x20, 9, true).is_keep_armed_noop());
        // Focus drifted to the host frame (not inside view subtree): the next
        // click re-SetFocus's the keyboard target but does NOT repeat
        // UIActivate(FOCUS).
        let repair = model.on_click(2, 0x20, 9, false);
        assert!(!repair.newly_armed);
        assert!(!repair.call_ui_activate_focus);
        assert!(repair.call_set_focus);
        assert_eq!(model.ui_activate_focus_calls(), 1);
        assert_eq!(model.focus_disarms(), 0);
    }

    #[test]
    fn clicking_another_zone_hands_over_without_disarming() {
        let mut model = FocusModel::default();
        model.sync_ui_activate_state(2, UiActivateState::NoFocus);
        model.sync_ui_activate_state(3, UiActivateState::NoFocus);
        let first = model.on_click(2, 0x100, 12, false);
        assert!(first.newly_armed);
        model.record_ui_activate(2, UiActivateState::Focus);

        // Click block 3: handover from 2, no disarm, no detach, no new attach.
        let handover = model.on_click(3, 0x100, 12, false);
        assert!(!handover.newly_armed);
        assert_eq!(handover.handed_over_from, Some(2));
        assert!(handover.call_ui_activate_focus);
        assert!(handover.call_set_focus);
        assert_eq!(model.foreground_at_arm(), 0x100);
        assert_eq!(model.attached_thread(), 12);
        // Caller deactivates the previous view and activates the new one.
        model.record_ui_activate(2, UiActivateState::NoFocus);
        model.record_ui_activate(3, UiActivateState::Focus);
        assert_eq!(model.armed_block(), Some(3));
        assert_eq!(model.ui_activate_state(2), UiActivateState::NoFocus);
        assert_eq!(model.ui_activate_state(3), UiActivateState::Focus);
        assert_eq!(model.ui_activate_focus_calls(), 2);
        assert_eq!(model.ui_activate_nofocus_calls(), 1);
        assert_eq!(model.focus_disarms(), 0);
        assert_eq!(model.handovers(), 1);
        // Clicking block 3 again while its DirectUIHWND owns focus is a no-op.
        assert!(model.on_click(3, 0x100, 12, true).is_keep_armed_noop());
        // Handing back to block 2 deactivates 3.
        let back = model.on_click(2, 0x100, 12, false);
        assert_eq!(back.handed_over_from, Some(3));
        model.record_ui_activate(3, UiActivateState::NoFocus);
        model.record_ui_activate(2, UiActivateState::Focus);
        assert_eq!(model.handovers(), 2);
        assert_eq!(model.focus_disarms(), 0);
    }

    #[test]
    fn disarm_releases_only_an_armed_session_and_counts_once() {
        let mut model = FocusModel::default();
        assert_eq!(model.disarm("escape"), None);
        assert_eq!(model.focus_disarms(), 0);
        model.on_click(4, 0x30, 11, false);
        model.record_ui_activate(4, UiActivateState::Focus);
        assert_eq!(model.disarm("escape"), Some((4, 11)));
        assert!(!model.is_armed());
        assert_eq!(model.foreground_at_arm(), 0);
        assert_eq!(model.attached_thread(), 0);
        assert_eq!(model.focus_disarms(), 1);
        assert_eq!(model.disarm("escape"), None);
        assert_eq!(model.focus_disarms(), 1);
        // Re-arming captures the new foreground and activates once again.
        let again = model.on_click(3, 0x31, 12, false);
        assert!(again.newly_armed && again.call_ui_activate_focus && again.call_set_focus);
        model.record_ui_activate(3, UiActivateState::Focus);
        assert_eq!(model.ui_activate_focus_calls(), 2);
        assert_eq!(model.foreground_at_arm(), 0x31);
        assert_eq!(model.attached_thread(), 12);
    }

    #[test]
    fn counters_line_formats_all_focus_counters() {
        let mut model = FocusModel::default();
        model.on_click(2, 1, 2, false);
        model.record_ui_activate(2, UiActivateState::Focus);
        model.on_click(5, 1, 2, false);
        model.record_ui_activate(2, UiActivateState::NoFocus);
        model.record_ui_activate(5, UiActivateState::Focus);
        model.disarm("cleanup");
        assert_eq!(
            model.counters_line(),
            "ui_activate_focus=2 ui_activate_nofocus=1 focus_disarms=1 handovers=1"
        );
    }

    #[test]
    fn keyboard_target_prefers_visible_directui_then_listview_over_outer_frame() {
        // Outer view frame alone (no DirectUI/SysList child): None -> caller
        // uses the view window itself.
        assert_eq!(
            choose_keyboard_target(&[("ShellViewFrame".into(), true)]),
            None
        );
        let candidates = vec![
            ("DirectUIHWND".to_string(), false),
            ("SysListView32".to_string(), true),
        ];
        // Visible SysListView32 wins over a hidden DirectUIHWND.
        assert_eq!(choose_keyboard_target(&candidates), Some(1));
        let candidates = vec![
            ("SysListView32".to_string(), true),
            ("DirectUIHWND".to_string(), true),
        ];
        // Visible DirectUIHWND wins over SysListView32.
        assert_eq!(choose_keyboard_target(&candidates), Some(1));
        let hidden_only = vec![
            ("Other".to_string(), true),
            ("SysListView32".to_string(), false),
        ];
        assert_eq!(choose_keyboard_target(&hidden_only), Some(1));
    }

    #[test]
    fn nav_key_redirect_only_when_safe_and_armed() {
        // Armed, arrow key, focus drifted onto host/outer frame (zone frame):
        // redirect to the view keyboard target.
        assert!(should_redirect_nav_key(true, true, false, false, true, true, false));
        // Armed, arrow key, focus lost to NULL / desktop (not own process).
        assert!(should_redirect_nav_key(true, true, false, false, false, false, false));
        // Focus already inside active view: nothing to repair.
        assert!(!should_redirect_nav_key(true, true, true, false, true, true, false));
        // Not armed / not a navigation key.
        assert!(!should_redirect_nav_key(false, true, false, false, true, true, false));
        assert!(!should_redirect_nav_key(true, false, false, false, true, true, false));
        // Rename box (Edit) inside the view subtree owns the key.
        assert!(!should_redirect_nav_key(true, true, false, true, true, true, false));
        // Menu loop owns the key.
        assert!(!should_redirect_nav_key(true, true, false, false, true, true, true));
        // Another own-process UI surface (top bar search edit, settings page)
        // outside all zone frames keeps the keyboard.
        assert!(!should_redirect_nav_key(true, true, false, false, true, false, false));
    }

    #[test]
    fn killfocus_to_child_null_desktop_shell_menu_or_same_process_keeps_armed() {
        assert!(!kill_focus_disarms(
            true,
            false,
            true,
            true,
            "DirectUIHWND",
            "LaiDeskLaNativeZoneHostV210"
        ));
        assert!(!kill_focus_disarms(true, true, false, false, "", ""));
        for class in [
            "Progman",
            "WorkerW",
            "SHELLDLL_DefView",
            "Shell_TrayWnd",
            "Shell_SecondaryTrayWnd",
        ] {
            assert!(
                !kill_focus_disarms(true, false, false, false, class, class),
                "{class} must keep armed"
            );
        }
        assert!(!kill_focus_disarms(
            true,
            false,
            false,
            false,
            "DirectUIHWND",
            "WorkerW"
        ));
        assert!(!kill_focus_disarms(
            true, false, false, false, "#32768", "#32768"
        ));
        assert!(!kill_focus_disarms(
            true,
            false,
            false,
            true,
            "LaiDeskLaNativeZoneHostV210",
            "LaiDeskLaNativeZoneHostV210"
        ));
        assert_eq!(
            kill_focus_keep_reason(true, false, false, "", ""),
            Some("null")
        );
        assert_eq!(
            kill_focus_keep_reason(false, true, false, "Edit", ""),
            Some("self-or-descendant")
        );
        assert_eq!(
            kill_focus_keep_reason(false, false, false, "Progman", "Progman"),
            Some("desktop-shell")
        );
        assert_eq!(
            kill_focus_keep_reason(false, false, false, "#32768", "#32768"),
            Some("shell-menu")
        );
        assert_eq!(
            kill_focus_keep_reason(false, false, true, "SomePopup", "SomePopup"),
            Some("same-process")
        );
    }

    #[test]
    fn killfocus_to_real_other_app_disarms() {
        assert!(kill_focus_disarms(
            true, false, false, false, "Notepad", "Notepad"
        ));
        assert!(kill_focus_disarms(
            true,
            false,
            false,
            false,
            "Chrome_WidgetWin_1",
            "Chrome_WidgetWin_1"
        ));
        assert_eq!(
            kill_focus_keep_reason(false, false, false, "Notepad", "Notepad"),
            None
        );
        assert!(!kill_focus_disarms(
            false, false, false, false, "Notepad", "Notepad"
        ));
    }

    #[test]
    fn kind_labels_and_menu_flags_cover_edit_and_menu_cases() {
        assert!(is_edit_like_class("Edit"));
        assert!(is_edit_like_class("ComboBox"));
        assert!(is_edit_like_class("ComboBoxEx32"));
        assert!(!is_edit_like_class("DirectUIHWND"));
        assert!(!is_edit_like_class(""));
        assert!(gui_flags_in_menu(GUI_INMENUMODE_FLAG));
        assert!(gui_flags_in_menu(GUI_SYSTEMMENUMODE_FLAG));
        assert!(gui_flags_in_menu(GUI_POPUPMENUMODE_FLAG));
        assert!(!gui_flags_in_menu(0));
        assert!(!gui_flags_in_menu(0x1));
    }

    #[test]
    fn escape_releases_only_when_no_edit_or_menu_consumes_it() {
        assert!(escape_disarms(true, false, false));
        assert!(!escape_disarms(true, true, false), "rename Edit owns Esc");
        assert!(!escape_disarms(true, false, true), "menu loop owns Esc");
        assert!(!escape_disarms(false, false, false), "idle is a no-op");
    }

    #[test]
    fn foreground_change_rule_ignores_same_window_desktop_menu_and_self() {
        assert!(!foreground_change_disarms(
            0x10,
            0x10,
            "Chrome_WidgetWin_1",
            "Chrome_WidgetWin_1",
            false
        ));
        assert!(!foreground_change_disarms(
            0x10, 0x20, "Progman", "Progman", false
        ));
        assert!(!foreground_change_disarms(
            0x10, 0x20, "WorkerW", "WorkerW", false
        ));
        assert!(!foreground_change_disarms(
            0x10,
            0x20,
            "SHELLDLL_DefView",
            "SHELLDLL_DefView",
            false
        ));
        assert!(!foreground_change_disarms(
            0x10,
            0x20,
            "Shell_TrayWnd",
            "Shell_TrayWnd",
            false
        ));
        assert!(!foreground_change_disarms(
            0x10, 0x20, "#32768", "#32768", false
        ));
        assert!(!foreground_change_disarms(
            0x10,
            0x20,
            "LaiDeskLaNativeZoneHostV210",
            "LaiDeskLaNativeZoneHostV210",
            true
        ));
        assert!(!foreground_change_disarms(0x10, 0, "", "", false));
        assert!(foreground_change_disarms(
            0x10,
            0x20,
            "Chrome_WidgetWin_1",
            "Chrome_WidgetWin_1",
            false
        ));
        assert!(foreground_change_disarms(
            0x10, 0x20, "Notepad", "Notepad", false
        ));
        assert!(is_desktop_window_class("Progman"));
        assert!(!is_desktop_window_class("CabinetWClass"));
        assert!(is_shell_menu_class("#32768"));
        assert!(!is_shell_menu_class("Notepad"));
    }
}
