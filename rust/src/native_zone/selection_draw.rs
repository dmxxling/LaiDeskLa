//! Custom draw for the zone list view: desktop-style labels with a **soft
//! feathered drop shadow** plus the light-blue translucent selection box,
//! matching the real Windows 11 desktop — with **zero** use of
//! `LVS_EX_TRANSPARENTBKGND` (which caused the v2.10.4 flashing).
//!
//! History:
//! * v2.10.9 wrote the `NMCUSTOMDRAW` struct in the wrong field order, so every
//!   `CDDS_ITEMPREPAINT` got a garbage `hdc` and fell back to `CDRF_DODEFAULT`.
//! * v2.10.10 fixed the struct layout but **two commctrl constants in this
//!   file were wrong**: `CDRF_NOTIFYITEMDRAW` was `0x10` (that is
//!   `CDRF_NOTIFYPOSTPAINT`; the real value is **`0x20`**) and `CDIS_SELECTED`
//!   was `0x2` (that is `CDIS_GRAYED`; the real value is **`0x1`**). So on the
//!   real machine the list view never sent `CDDS_ITEMPREPAINT` at all and the
//!   selection stayed the theme's native deep-blue solid block.
//! * v2.10.11 painted every item but still carried both wrong constants (and
//!   drew a hard 2 px dead-black `#0d232b` offset ghost).
//!
//! v2.10.12:
//! * uses the verified constants from `diag` (`CDRF_NOTIFYITEMDRAW = 0x20`,
//!   `CDIS_SELECTED = 0x1`) and double-checks the selection with
//!   `LVM_GETITEMSTATE(item) & LVIS_SELECTED`;
//! * **regression**: because `CDRF_NOTIFYITEMDRAW` is now right, this was the
//!   first version whose per-item body actually ran on the real machine — and
//!   it OR-ed the unreliable `NMCUSTOMDRAW.uItemState & CDIS_SELECTED` flag
//!   with the query, with no overall gate. Every icon in every zone ended up
//!   with a selection box (real-machine feedback, rolled back to v2.10.11).
//!
//! v2.10.13:
//! * selection is **strictly single-source**: `LVM_GETITEMSTATE(item) &
//!   LVIS_SELECTED != 0` (`diag::decide_selection_box`), vetoed whenever the
//!   list view's `LVM_GETSELECTEDCOUNT <= 0`; `uItemState & CDIS_SELECTED` is
//!   logged only and never gates a box;
//! * **all-box fuse**: a paint pass may never draw more boxes than
//!   `LVM_GETSELECTEDCOUNT` admits (`total_items >= 4 && selected_count <
//!   total_items`); one box too many skips the box and logs
//!   `lv-select-guard triggered=1` for the rest of that pass;
//! * one `lv-select-audit block=… sel_count=… total_items=… selected_by_state=…
//!   selected_by_query=… final_selected=…` line per zone on its first frame;
//! * `CDDS_PREPAINT` → `CDRF_NOTIFYITEMDRAW (0x20)`;
//! * `CDDS_ITEMPREPAINT` (selected and unselected):
//!   1. erase the item's paint rect with the list view's own background colour
//!      (`LVM_GETBKCOLOR`, `#2d7c9a`) so repeated paints never stack;
//!   2. **selected only**: `AlphaBlend(AC_SRC_ALPHA)` one premultiplied 32bpp
//!      DIB containing the rounded-rect light-blue fill rgba(205, 235, 255,
//!      0.28) and the 1 DIP ice-blue border rgb(195, 230, 255, 0.72) — blended
//!      over `#2d7c9a` the fill ≈ `#5a9cb6` (luma +32, clearly lighter). The
//!      `AlphaBlend` result is checked; if it ever fails the box is filled with
//!      the pre-blended solid light blue (`diag::selection_fallback_fill_over`)
//!      — never a dark solid block;
//!   3. draw the item's own image-list icon at 100% native brightness
//!      (`ImageList_DrawEx`, no dimming) for selected and unselected alike;
//!   4. draw the label centred in `LVIR_LABEL` with `DT_CENTER | DT_WORDBREAK |
//!      DT_NOPREFIX | DT_END_ELLIPSIS`: the glyph coverage is rendered into a
//!      scratch DIB, blurred with a 3×3 binomial kernel, multiplied by
//!      `LABEL_SHADOW_ALPHA_SOFT = 84` (≈0.33) and `AlphaBlend`-ed **1 DIP
//!      straight down** `(0, 1)` as the soft shadow, then the crisp text colour
//!      (white) is drawn on top — no hard offset black copy, no four-sided
//!      outline;
//!   and return `CDRF_SKIPDEFAULT`.
//!
//! v2.10.14:
//! * **no outer border** — `SELECTION_BORDER_ALPHA = 0`, the rounded-rect
//!   selection is pure translucent light-blue fill (the v2.10.13 tint the real
//!   machine accepted); neither the `AlphaBlend` path nor the fallback paints a
//!   border ring;
//! * **icon drawn at its native 1:1 size, never stretched** — `LVIR_ICON` on
//!   `SysListView32` is a wide cell (115×72 at 144 DPI); the old code passed
//!   that `(w, h)` straight to `ImageList_DrawEx`. Now the image-list size
//!   (`ImageList_GetIconSize`, fallback `min(w, h)`) is centred inside the cell
//!   via `diag::center_icon_in_rect` and drawn with `ILD_TRANSPARENT`
//!   (`diag::ILD_TRANSPARENT_STYLE`, never `ILD_NORMAL`), so the icon keeps
//!   100% native brightness and is never dimmed or covered by the selection
//!   layer (erase → box blend → `GdiFlush` → icon → label).
//!
//! Everything here is per-item painting of the zone's own list view window;
//! no manager lock is taken and no window messages are consumed.

#![allow(non_snake_case)]
#![allow(clippy::missing_safety_doc)]

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    AlphaBlend, CreateCompatibleDC, CreateDIBSection, CreateSolidBrush, DeleteDC, DeleteObject,
    DrawTextW, FillRect, GdiFlush, InvalidateRect, RestoreDC, SaveDC, SelectObject, SetBkColor,
    SetBkMode, SetTextColor, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    BLENDFUNCTION, DIB_RGB_COLORS, DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX, DT_WORDBREAK, HDC, HFONT,
    HGDIOBJ, OPAQUE, TRANSPARENT,
};
use windows_sys::Win32::UI::Controls::{ImageList_GetIconSize, HIMAGELIST};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, GetClassNameW, GetParent, IsWindow, SendMessageW,
};

use crate::native_zone::diag;

const WM_NOTIFY_MSG: u32 = 0x004E;
const NM_CUSTOMDRAW_CODE: i32 = diag::NM_CUSTOMDRAW_CODE;
const CDDS_PREPAINT: u32 = diag::CDDS_PREPAINT;
const CDDS_ITEMPREPAINT: u32 = diag::CDDS_ITEMPREPAINT;
const CDRF_DODEFAULT: LRESULT = diag::CDRF_DODEFAULT as LRESULT;
const CDRF_SKIPDEFAULT: LRESULT = diag::CDRF_SKIPDEFAULT as LRESULT;
/// `CDRF_NOTIFYITEMDRAW` = 0x20 (commctrl.h). v2.10.9–v2.10.11 used 0x10,
/// which is `CDRF_NOTIFYPOSTPAINT` — the list view then never sent
/// `CDDS_ITEMPREPAINT` and ran no custom draw at all.
const CDRF_NOTIFYITEMDRAW: LRESULT = diag::CDRF_NOTIFYITEMDRAW as LRESULT;
/// `CDIS_SELECTED` = 0x1 (commctrl.h). v2.10.9–v2.10.11 used 0x2 (CDIS_GRAYED).
const CDIS_SELECTED: u32 = diag::CDIS_SELECTED;
const LVM_GETIMAGELIST_MSG: u32 = 0x1002;
const LVSIL_NORMAL_INDEX: usize = 0;
const LVM_GETBKCOLOR_MSG: u32 = 0x1000;
const LVM_GETITEMRECT_MSG: u32 = 0x100E;
const LVM_GETITEMW_MSG: u32 = 0x104B;
const LVM_GETITEMTEXTW_MSG: u32 = 0x1073;
const LVM_GETTEXTCOLOR_MSG: u32 = 0x1023;
const LVM_GETITEMSTATE_MSG: u32 = diag::LVM_GETITEMSTATE;
const LVIS_SELECTED: u32 = diag::LVIS_SELECTED;
const LVM_GETSELECTEDCOUNT_MSG: u32 = diag::LVM_GETSELECTEDCOUNT_MSG;
const LVM_GETITEMCOUNT_MSG: u32 = diag::LVM_GETITEMCOUNT;
const WM_GETFONT_MSG: u32 = 49;
const LVIR_ICON_I32: i32 = 1;
const LVIR_LABEL_I32: i32 = 2;
const LVIR_SELECTBOUNDS_I32: i32 = 3;
const LVIR_BOUNDS_I32: i32 = 0;
/// v2.10.14: `ILD_TRANSPARENT` (0x0001) — kept in `diag` for the icon draw
/// path (`icon_fallback::draw_item_icon_real`).
/// v2.10.15: hover (hot) light fill — `CDIS_HOT`, `LVM_GETHOTITEM`, and the
/// mouse-move/leave tracking subclass on every zone `SysListView32`.
const CDIS_HOT: u32 = diag::CDIS_HOT;
const LVM_GETHOTITEM_MSG: u32 = diag::LVM_GETHOTITEM;
const LVM_HITTEST_MSG: u32 = diag::LVM_HITTEST;
const LVHT_ONITEM: u32 = 0x0000_000E;
const WM_MOUSEMOVE_MSG: u32 = diag::WM_MOUSEMOVE;
const WM_MOUSELEAVE_MSG: u32 = diag::WM_MOUSELEAVE;
/// Subclass id for the hover-tracking hook installed directly on each
/// `SysListView32` (distinct from `PARENT_SUBCLASS_UID` on its parent).
const LV_MOUSE_SUBCLASS_UID: usize = 0x5345_4c48;

/// Parent-window subclass id for the `NM_CUSTOMDRAW` hook. Installed on the
/// **direct parent** `GetParent(lv)` of every zone `SysListView32` (even when
/// that parent is `view_hwnd`, which already carries `view_subclass`; our
/// subclass runs first in the chain and passes everything it does not handle
/// straight back through `DefSubclassProc`).
const PARENT_SUBCLASS_UID: usize = 0x5345_4c50;

/// `(block, parent_hwnd)` of windows currently carrying the notify hook.
static PARENT_HOOKS: Mutex<Vec<(u8, usize)>> = Mutex::new(Vec::new());
/// Last logged `lv-hook` state per block (dedupes the 1 s observer log).
static LAST_HOOK_LOG: Mutex<BTreeMap<u8, String>> = Mutex::new(BTreeMap::new());
/// One `lv-select` diagnostic line per zone block (bit `block`).
static CUSTOM_DRAW_LOGGED: AtomicU32 = AtomicU32::new(0);
/// One `lv-label` diagnostic line per zone block (bit `block`).
static PLAIN_DRAW_LOGGED: AtomicU32 = AtomicU32::new(0);
/// One `lv-select-fallback` diagnostic line per zone block (bit `block`).
static FALLBACK_LOGGED: AtomicU32 = AtomicU32::new(0);
/// One `lv-customdraw stage=prepaint` line per zone block (bit `block`).
static PREPAINT_LOGGED: AtomicU32 = AtomicU32::new(0);
/// One `lv-alpha` line per zone block (bit `block`).
static ALPHA_LOGGED: AtomicU32 = AtomicU32::new(0);
/// One `lv-select-audit` line per zone block (bit `block`).
static AUDIT_LOGGED: AtomicU32 = AtomicU32::new(0);
/// One `lv-select-guard triggered=1` line per zone block (bit `block`).
static GUARD_LOGGED: AtomicU32 = AtomicU32::new(0);
/// One `lv-hover` diagnostic line per zone block (bit `block`).
static HOVER_LOGGED: AtomicU32 = AtomicU32::new(0);
/// `(block, listview)` pairs carrying the hover-tracking subclass.
static LV_MOUSE_HOOKS: Mutex<Vec<(u8, usize)>> = Mutex::new(Vec::new());
/// v2.10.15: per-zone hover (hot) item tracked from `WM_MOUSEMOVE` /
/// `WM_MOUSELEAVE` on the `SysListView32` — a safety net beside `CDIS_HOT` and
/// `LVM_GETHOTITEM` (which some `CDefView` hosts do not auto-update).
#[derive(Clone, Copy, Default)]
struct HoverState {
    lv: usize,
    item: i32,
    tracking: bool,
}
static HOVER_STATE: Mutex<BTreeMap<u8, HoverState>> = Mutex::new(BTreeMap::new());

/// `LVM_HITTEST` info block (commctrl.h `LVHITTESTINFO`, x64).
#[repr(C)]
struct LvHitTestInfo {
    pt: POINT,
    flags: u32,
    i_item: i32,
    i_sub_item: i32,
    i_group: i32,
    _pad: i32,
}

/// Per-block state of the current paint pass (reset on every `CDDS_PREPAINT`).
/// `drawn_selected` = boxes this pass has already committed to; `tripped` =
/// the all-box fuse fired, so the rest of this pass draws no boxes at all.
#[derive(Default)]
struct PassState {
    drawn_selected: i32,
    tripped: bool,
}
static PASS_STATE: Mutex<BTreeMap<u8, PassState>> = Mutex::new(BTreeMap::new());

fn log_line(line: &str) {
    crate::native_zone::shell_host::log(line);
}

unsafe fn class_name_of(hwnd: HWND) -> String {
    let mut buffer = [0u16; 128];
    let len = GetClassNameW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32);
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buffer[..len as usize])
}

/// `LVM_GETITEMSTATE(item) & LVIS_SELECTED` — the **only** per-item selection
/// source (independent of `NMCUSTOMDRAW.uItemState`).
unsafe fn lv_item_selected(lv: HWND, item: i32) -> bool {
    if item < 0 {
        return false;
    }
    let state = SendMessageW(
        lv,
        LVM_GETITEMSTATE_MSG,
        item as WPARAM,
        LVIS_SELECTED as isize,
    ) as u32;
    state & LVIS_SELECTED != 0
}

/// `LVM_GETSELECTEDCOUNT` — the list view's own count of selected items. A
/// zone with zero selected items can never draw a selection box.
unsafe fn lv_selected_count(lv: HWND) -> i32 {
    SendMessageW(lv, LVM_GETSELECTEDCOUNT_MSG, 0, 0) as i32
}

/// `LVM_GETITEMCOUNT` — total items in this list view (for the all-box fuse).
unsafe fn lv_total_items(lv: HWND) -> i32 {
    SendMessageW(lv, LVM_GETITEMCOUNT_MSG, 0, 0) as i32
}

// ---------------------------------------------------------------------------
// v2.10.15: hover (hot) tracking for the light hover fill
// ---------------------------------------------------------------------------

fn hover_item_of(block: u8) -> i32 {
    HOVER_STATE
        .lock()
        .ok()
        .and_then(|map| map.get(&block).map(|state| state.item))
        .unwrap_or(-1)
}

/// Invalidates the `LVIR_BOUNDS` rectangle of one list-view item so its item
/// custom-draw layer (hover/selection fill + icon + label) repaints.
unsafe fn invalidate_item_bounds(lv: HWND, item: i32) {
    if lv.is_null() || IsWindow(lv) == 0 || item < 0 {
        return;
    }
    let mut rc = [LVIR_BOUNDS_I32, 0, 0, 0];
    let ok = SendMessageW(
        lv,
        LVM_GETITEMRECT_MSG,
        item as WPARAM,
        rc.as_mut_ptr() as isize,
    );
    if ok != 0 {
        let rect = RECT {
            left: rc[0],
            top: rc[1],
            right: rc[2],
            bottom: rc[3],
        };
        InvalidateRect(lv, &rect, 0);
    }
}

/// Records the hovered item for `block` and repaints the old/new item rects
/// when it changed (also forgets a stale item from a rebuilt list view).
unsafe fn update_hover_item(block: u8, lv: HWND, new_item: i32) {
    let mut old_lv: HWND = null_mut();
    let mut old_item = -1i32;
    let mut changed = false;
    if let Ok(mut map) = HOVER_STATE.lock() {
        let state = map.entry(block).or_default();
        if state.lv != lv as usize {
            if state.lv != 0 && state.item >= 0 {
                old_lv = state.lv as HWND;
                old_item = state.item;
                changed = old_item != new_item;
            }
            *state = HoverState {
                lv: lv as usize,
                item: new_item,
                tracking: state.tracking,
            };
        } else if state.item != new_item {
            old_item = state.item;
            state.item = new_item;
            changed = true;
        }
    }
    if changed {
        let target_lv = if old_lv.is_null() { lv } else { old_lv };
        invalidate_item_bounds(target_lv, old_item);
        invalidate_item_bounds(lv, new_item);
    }
}

/// Arms `TrackMouseEvent(TME_LEAVE)` once per pointer entry so the list view
/// receives `WM_MOUSELEAVE` when the cursor leaves the zone.
unsafe fn ensure_mouse_leave_tracking(block: u8, lv: HWND) {
    let need = match HOVER_STATE.lock() {
        Ok(mut map) => {
            let state = map.entry(block).or_default();
            if state.lv != lv as usize {
                *state = HoverState {
                    lv: lv as usize,
                    item: state.item,
                    tracking: false,
                };
            }
            if state.tracking {
                false
            } else {
                state.tracking = true;
                true
            }
        }
        Err(_) => false,
    };
    if need {
        let mut tme = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: lv,
            dwHoverTime: 0,
        };
        TrackMouseEvent(&mut tme);
    }
}

unsafe fn hit_test_local(lv: HWND, x: i32, y: i32) -> i32 {
    let mut info = LvHitTestInfo {
        pt: POINT { x, y },
        flags: 0,
        i_item: -1,
        i_sub_item: 0,
        i_group: 0,
        _pad: 0,
    };
    let ret = SendMessageW(
        lv,
        LVM_HITTEST_MSG,
        0,
        &mut info as *mut LvHitTestInfo as isize,
    );
    if ret >= 0 && (info.flags & LVHT_ONITEM) != 0 {
        ret as i32
    } else {
        -1
    }
}

/// v2.10.15: clears the tracked hover item of `block` (sub-partition switch,
/// drag start, uninstall) and repaints the old item so no stale hover fill
/// stays on screen.
pub fn clear_hover(block: u8) {
    unsafe { clear_hover_inner(block, None) };
}

unsafe fn clear_hover_inner(block: u8, only_lv: Option<HWND>) {
    let mut invalidate: Option<(HWND, i32)> = None;
    if let Ok(mut map) = HOVER_STATE.lock() {
        if let Some(state) = map.get_mut(&block) {
            let lv = state.lv as HWND;
            let matches = match only_lv {
                Some(h) => h == lv,
                None => true,
            };
            if matches {
                if !lv.is_null() && state.item >= 0 {
                    invalidate = Some((lv, state.item));
                }
                *state = HoverState {
                    lv: state.lv,
                    item: -1,
                    tracking: false,
                };
            }
        }
    }
    if let Some((lv, item)) = invalidate {
        invalidate_item_bounds(lv, item);
    }
}

unsafe extern "system" fn listview_hover_subclass(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _uid: usize,
    data: usize,
) -> LRESULT {
    let block = data as u8;
    if msg == crate::messages::WM_APP_ICON_READY {
        // v2.10.18: the background icon-fallback worker finished one item;
        // just repaint from the memory cache (no Shell calls in paint).
        InvalidateRect(hwnd, null_mut(), 0);
        return 0;
    }
    match msg {
        WM_MOUSEMOVE_MSG => {
            let raw = lparam as usize;
            let x = (raw & 0xffff) as u16 as i16 as i32;
            let y = ((raw >> 16) & 0xffff) as u16 as i16 as i32;
            let item = hit_test_local(hwnd, x, y);
            update_hover_item(block, hwnd, item);
            ensure_mouse_leave_tracking(block, hwnd);
        }
        WM_MOUSELEAVE_MSG => clear_hover_inner(block, Some(hwnd)),
        _ => {}
    }
    DefSubclassProc(hwnd, msg, wparam, lparam)
}

/// Installs the hover-tracking subclass on one zone `SysListView32` (once).
/// Returns `true` only when the hook was newly installed (a fresh/ rebuilt
/// list view).
unsafe fn ensure_lv_mouse_hook(block: u8, lv: HWND) -> bool {
    if lv.is_null() || IsWindow(lv) == 0 {
        return false;
    }
    let mut hooks = LV_MOUSE_HOOKS.lock().unwrap();
    hooks.retain(|(b, h)| *b != block || IsWindow(*h as HWND) != 0);
    if hooks.iter().any(|(b, h)| *b == block && *h == lv as usize) {
        return false;
    }
    let installed = SetWindowSubclass(
        lv,
        Some(listview_hover_subclass),
        LV_MOUSE_SUBCLASS_UID,
        block as usize,
    ) != 0;
    if installed {
        hooks.push((block, lv as usize));
        log_line(&format!(
            "lv-hover-hook block={block} lv=0x{:x} installed=1",
            lv as usize
        ));
    }
    drop(hooks);
    installed
}

fn reset_paint_pass(block: u8) {
    if let Ok(mut map) = PASS_STATE.lock() {
        map.insert(block, PassState::default());
    }
}

fn pass_snapshot(block: u8) -> (i32, bool) {
    match PASS_STATE.lock() {
        Ok(map) => map
            .get(&block)
            .map(|p| (p.drawn_selected, p.tripped))
            .unwrap_or((0, false)),
        Err(_) => (0, false),
    }
}

fn pass_commit_box(block: u8) {
    if let Ok(mut map) = PASS_STATE.lock() {
        map.entry(block).or_default().drawn_selected += 1;
    }
}

fn pass_trip(block: u8) {
    if let Ok(mut map) = PASS_STATE.lock() {
        map.entry(block).or_default().tripped = true;
    }
}

fn forget_paint_pass(block: u8) {
    if let Ok(mut map) = PASS_STATE.lock() {
        map.remove(&block);
    }
}

/// v2.10.13: one audit line per zone on its first frame — proves the single
/// source decision with real numbers (`sel_count`, `total_items`, the ignored
/// `selected_by_state` flag, the deciding `selected_by_query`, and the final
/// `final_selected`).
#[allow(clippy::too_many_arguments)]
unsafe fn log_select_audit_once(
    block: u8,
    lv: HWND,
    item: i32,
    sel_count: i32,
    total_items: i32,
    selected_by_state: bool,
    selected_by_query: bool,
    final_selected: bool,
) {
    let bit = 1u32 << block.min(31);
    if AUDIT_LOGGED.fetch_or(bit, Ordering::Relaxed) & bit != 0 {
        return;
    }
    log_line(&format!(
        "lv-select-audit block={block} lv=0x{:x} item={item} sel_count={sel_count} total_items={total_items} selected_by_state={} selected_by_query={} final_selected={}",
        lv as usize,
        selected_by_state as u8,
        selected_by_query as u8,
        final_selected as u8
    ));
}

unsafe fn log_select_guard_once(
    block: u8,
    lv: HWND,
    item: i32,
    total_items: i32,
    sel_count: i32,
    drawn_selected_count: i32,
    selected_by_state: bool,
    selected_by_query: bool,
) {
    let bit = 1u32 << block.min(31);
    if GUARD_LOGGED.fetch_or(bit, Ordering::Relaxed) & bit != 0 {
        return;
    }
    log_line(&format!(
        "lv-select-guard block={block} triggered=1 lv=0x{:x} item={item} total_items={total_items} sel_count={sel_count} drawn_selected_count={drawn_selected_count} selected_by_state={} selected_by_query={} action=skip-box-rest-of-pass",
        lv as usize,
        selected_by_state as u8,
        selected_by_query as u8
    ));
}

unsafe fn log_prepaint_once(block: u8, lv: HWND) {
    let bit = 1u32 << block.min(31);
    if PREPAINT_LOGGED.fetch_or(bit, Ordering::Relaxed) & bit != 0 {
        return;
    }
    log_line(&format!(
        "lv-customdraw block={block} stage=prepaint lv=0x{:x} parent=0x{:x} parent_class={} return=0x{:x}",
        lv as usize,
        GetParent(lv) as usize,
        class_name_of(GetParent(lv)),
        CDRF_NOTIFYITEMDRAW as u32
    ));
}

/// Handles a `WM_NOTIFY` lParam when it is a zone list view's `NM_CUSTOMDRAW`.
/// Returns `Some(result)` for the notification, `None` for every other
/// notification (caller keeps its normal handling).
pub unsafe fn handle_custom_draw(block: u8, lparam: LPARAM) -> Option<LRESULT> {
    if lparam == 0 {
        return None;
    }
    let ncd = &*(lparam as *const diag::NmCustomDrawInfo);
    if ncd.code != NM_CUSTOMDRAW_CODE {
        return None;
    }
    let lv = ncd.hwnd_from as HWND;
    if lv.is_null() || !class_name_of(lv).eq_ignore_ascii_case("SysListView32") {
        return None;
    }
    match ncd.draw_stage {
        CDDS_PREPAINT => {
            // v2.10.13: every new paint pass starts with a clean all-box fuse
            // counter (the list view sends one PREPAINT per pass).
            reset_paint_pass(block);
            log_prepaint_once(block, lv);
            // CDRF_NOTIFYITEMDRAW (0x20): ask the list view to send
            // CDDS_ITEMPREPAINT for every item.
            Some(CDRF_NOTIFYITEMDRAW)
        }
        CDDS_ITEMPREPAINT => {
            let hdc = ncd.hdc as HDC;
            let paint_rc = RECT {
                left: ncd.rc_left,
                top: ncd.rc_top,
                right: ncd.rc_right,
                bottom: ncd.rc_bottom,
            };
            if !hdc.is_null() && ncd.item_spec <= i32::MAX as usize {
                let item = ncd.item_spec as i32;
                // v2.10.13 strict single-source selection:
                // * sel_count is the list view's own LVM_GETSELECTEDCOUNT;
                // * uItemState & CDIS_SELECTED is logged only, never gating;
                // * the per-item query is skipped entirely when sel_count<=0.
                let sel_count = lv_selected_count(lv);
                let total_items = lv_total_items(lv);
                let selected_by_state = ncd.item_state & CDIS_SELECTED != 0;
                let selected_by_query = sel_count > 0 && lv_item_selected(lv, item);
                let (drawn_before, pass_tripped) = pass_snapshot(block);
                let mut decision = diag::decide_selection_box(
                    total_items,
                    sel_count,
                    selected_by_state,
                    selected_by_query,
                    drawn_before,
                );
                if pass_tripped {
                    // The all-box fuse already fired earlier in this pass.
                    decision = diag::SelectionDecision {
                        draw_box: false,
                        guard_tripped: false,
                    };
                }
                if decision.guard_tripped {
                    pass_trip(block);
                    log_select_guard_once(
                        block,
                        lv,
                        item,
                        total_items,
                        sel_count,
                        drawn_before.saturating_add(1),
                        selected_by_state,
                        selected_by_query,
                    );
                }
                if decision.draw_box {
                    pass_commit_box(block);
                }
                let selected = decision.draw_box;
                // v2.10.15: hover (hot) light fill — never on the selected item.
                // Three sources: NMCUSTOMDRAW CDIS_HOT, LVM_GETHOTITEM, and the
                // WM_MOUSEMOVE-tracked index from our subclass.
                let hot_item = SendMessageW(lv, LVM_GETHOTITEM_MSG, 0, 0) as i32;
                let hot_state = ncd.item_state & CDIS_HOT != 0;
                let hot_query = hot_item >= 0 && hot_item == item;
                let tracked_hover = hover_item_of(block) == item;
                let hovered = diag::decide_hover_fill(selected, hot_state, hot_query, tracked_hover);
                log_select_audit_once(
                    block,
                    lv,
                    item,
                    sel_count,
                    total_items,
                    selected_by_state,
                    selected_by_query,
                    selected,
                );
                if draw_item(
                    block,
                    lv,
                    hdc,
                    item,
                    &paint_rc,
                    selected,
                    hovered,
                    hot_state,
                    hot_query,
                    tracked_hover,
                    selected_by_state,
                    selected_by_query,
                    sel_count,
                    total_items,
                ) {
                    Some(CDRF_SKIPDEFAULT)
                } else {
                    log_fallback_once(block, lv, ncd);
                    Some(CDRF_DODEFAULT)
                }
            } else {
                log_fallback_once(block, lv, ncd);
                Some(CDRF_DODEFAULT)
            }
        }
        _ => Some(CDRF_DODEFAULT),
    }
}

fn log_fallback_once(block: u8, lv: HWND, ncd: &diag::NmCustomDrawInfo) {
    let bit = 1u32 << block.min(31);
    if FALLBACK_LOGGED.fetch_or(bit, Ordering::Relaxed) & bit != 0 {
        return;
    }
    log_line(&format!(
        "lv-select-fallback block={block} source=default-paint lv=0x{:x} draw_stage=0x{:x} hdc=0x{:x} item_spec={} item_state=0x{:x} rc=({},{},{},{})",
        lv as usize,
        ncd.draw_stage,
        ncd.hdc,
        ncd.item_spec,
        ncd.item_state,
        ncd.rc_left,
        ncd.rc_top,
        ncd.rc_right,
        ncd.rc_bottom
    ));
}

unsafe fn item_rect(lv: HWND, item: i32, part: i32) -> Option<(i32, i32, i32, i32)> {
    let mut rc = [part, 0, 0, 0];
    let ok = SendMessageW(
        lv,
        LVM_GETITEMRECT_MSG,
        item as WPARAM,
        rc.as_mut_ptr() as isize,
    );
    if ok == 0 {
        return None;
    }
    Some((rc[0], rc[1], rc[2], rc[3]))
}

/// Draws one item — selected or unselected — with the native-brightness icon
/// and the white label with the soft feathered shadow. Selected items also get
/// the light-blue translucent rounded selection box. Returns false when the
/// item geometry is unusable so the caller falls back to the default painting
/// instead of leaving the item blank.
#[allow(clippy::too_many_arguments)]
unsafe fn draw_item(
    block: u8,
    lv: HWND,
    hdc: HDC,
    item: i32,
    paint_rc: &RECT,
    selected: bool,
    hovered: bool,
    hot_state: bool,
    hot_query: bool,
    tracked_hover: bool,
    selected_by_state: bool,
    selected_by_query: bool,
    sel_count: i32,
    total_items: i32,
) -> bool {
    let dpi = GetDpiForWindow(lv).max(96) as u32;
    let icon_rc = item_rect(lv, item, LVIR_ICON_I32).unwrap_or((0, 0, 0, 0));
    let label_rc = item_rect(lv, item, LVIR_LABEL_I32).unwrap_or((0, 0, 0, 0));
    let icon_ok = icon_rc.2 > icon_rc.0 && icon_rc.3 > icon_rc.1;
    let label_ok = label_rc.2 > label_rc.0 && label_rc.3 > label_rc.1;
    if !icon_ok && !label_ok {
        return false;
    }
    let saved = SaveDC(hdc);
    // 1) Erase the item's paint rect with the list view's own background
    //    colour (`#2d7c9a`) so repeated paints never stack the translucent
    //    selection fill darker and no old selection residue survives.
    let bg = (SendMessageW(lv, LVM_GETBKCOLOR_MSG, 0, 0) as u32) & 0x00ff_ffff;
    let erase = if paint_rc.right > paint_rc.left && paint_rc.bottom > paint_rc.top {
        *paint_rc
    } else {
        let mut r = RECT {
            left: i32::MAX,
            top: i32::MAX,
            right: i32::MIN,
            bottom: i32::MIN,
        };
        if icon_ok {
            r.left = r.left.min(icon_rc.0);
            r.top = r.top.min(icon_rc.1);
            r.right = r.right.max(icon_rc.2);
            r.bottom = r.bottom.max(icon_rc.3);
        }
        if label_ok {
            r.left = r.left.min(label_rc.0);
            r.top = r.top.min(label_rc.1);
            r.right = r.right.max(label_rc.2);
            r.bottom = r.bottom.max(label_rc.3);
        }
        r
    };
    let brush = CreateSolidBrush(bg);
    if !brush.is_null() {
        FillRect(hdc, &erase, brush);
        DeleteObject(brush as HGDIOBJ);
    }
    // 2) Selected item: translucent light-blue rounded fill ONLY (v2.10.14:
    //    no outer border), one premultiplied BGRA DIB blended with
    //    AlphaBlend(AC_SRC_ALPHA). SaveDC/RestoreDC + GdiFlush keep the alpha
    //    blend state from touching the icon drawn afterwards.
    let mut sel_box = (0, 0, 0, 0);
    let mut alpha_blend_ok = 1u8;
    if selected {
        let select_rc = item_rect(lv, item, LVIR_SELECTBOUNDS_I32).unwrap_or((0, 0, 0, 0));
        let pad = diag::selection_padding_px(dpi);
        let (l, t, r, b) = diag::selection_box(select_rc, icon_rc, label_rc, pad);
        if r > l && b > t {
            let corner = diag::selection_corner_px(dpi);
            let border_px = if diag::SELECTION_BORDER_ALPHA == 0 {
                0
            } else {
                diag::selection_border_px(dpi)
            };
            let box_dc = SaveDC(hdc);
            let (drawn, blend_ok) =
                selection_box_blend(block, lv, hdc, l, t, r - l, b - t, corner, border_px, bg);
            if box_dc != 0 {
                RestoreDC(hdc, box_dc);
            }
            GdiFlush();
            if drawn {
                sel_box = (l, t, r, b);
            }
            alpha_blend_ok = blend_ok as u8;
        }
    }
    // 2b) v2.10.15: hovered (not selected) item: faint rounded light fill,
    //     no border, same corner radius — drawn under the icon exactly like
    //     the selection fill so the icon keeps its native brightness.
    let mut hover_box = (0, 0, 0, 0);
    let mut hover_alpha_ok = 1u8;
    if hovered {
        let select_rc = item_rect(lv, item, LVIR_SELECTBOUNDS_I32).unwrap_or((0, 0, 0, 0));
        let pad = diag::selection_padding_px(dpi);
        let (l, t, r, b) = diag::selection_box(select_rc, icon_rc, label_rc, pad);
        if r > l && b > t {
            let corner = diag::selection_corner_px(dpi);
            let box_dc = SaveDC(hdc);
            let (drawn, blend_ok) =
                hover_box_blend(block, lv, hdc, l, t, r - l, b - t, corner, bg);
            if box_dc != 0 {
                RestoreDC(hdc, box_dc);
            }
            GdiFlush();
            if drawn {
                hover_box = (l, t, r, b);
            }
            hover_alpha_ok = blend_ok as u8;
        }
        log_first_hover_draw(
            block,
            lv,
            item,
            dpi,
            hover_box,
            hot_state,
            hot_query,
            tracked_hover,
            hover_alpha_ok,
            sel_count,
            total_items,
        );
    }
    // 3) Icon on the very top layer: native image-list pixels at 100% native
    //    brightness, drawn at the icon's own 1:1 size centred in LVIR_ICON.
    let mut icon_draw_size = (0, 0);
    if icon_ok {
        icon_draw_size = draw_item_icon(block, lv, hdc, item, icon_rc);
    }
    // 4) Label: white text with the soft feathered 1 DIP downward shadow.
    if label_ok {
        draw_item_label(lv, hdc, item, label_rc, dpi, bg);
    }
    RestoreDC(hdc, saved);
    if selected {
        log_first_custom_draw(
            block,
            lv,
            item,
            dpi,
            sel_box,
            icon_rc,
            icon_draw_size,
            selected_by_state,
            selected_by_query,
            sel_count,
            total_items,
            alpha_blend_ok,
            bg,
        );
    } else {
        log_first_plain_draw(block, lv, item, dpi, label_rc, icon_rc, icon_draw_size, bg);
    }
    true
}

fn log_alpha_once(block: u8, ok: bool, mode: &str) {
    let bit = 1u32 << block.min(31);
    if ALPHA_LOGGED.fetch_or(bit, Ordering::Relaxed) & bit != 0 {
        return;
    }
    log_line(&format!(
        "lv-alpha block={block} api=AlphaBlend ok={} fallback={mode}",
        ok as u8
    ));
}

/// Blends the rounded-rect selection box into `hdc` at `(x, y, w, h)` via a
/// 32bpp premultiplied DIB and `AlphaBlend(AC_SRC_ALPHA)`. Returns
/// `(drawn, alpha_blend_ok)`. When `AlphaBlend` fails (or the DIB cannot be
/// created) the box is painted with the **pre-blended light-blue** solid
/// colours instead (`diag::selection_fallback_fill_over`), so the selection is
/// never left as a dark block.
#[allow(clippy::too_many_arguments)]
unsafe fn selection_box_blend(
    block: u8,
    lv: HWND,
    hdc: HDC,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    corner: i32,
    border_px: i32,
    bg: u32,
) -> (bool, bool) {
    let _ = lv;
    if w <= 0 || h <= 0 {
        return (false, false);
    }
    let fill = diag::premultiplied_bgra(diag::SELECTION_FILL_COLOR, diag::SELECTION_FILL_ALPHA);
    let border =
        diag::premultiplied_bgra(diag::SELECTION_BORDER_COLOR, diag::SELECTION_BORDER_ALPHA);
    // v2.10.14: SELECTION_BORDER_ALPHA = 0 — no outer border ring at all.
    let border_px = if diag::SELECTION_BORDER_ALPHA == 0 {
        0
    } else {
        border_px.max(0)
    };
    let pixels =
        diag::selection_box_pixels(w as usize, h as usize, corner, border_px, fill, border);
    let mem = CreateCompatibleDC(hdc);
    let mut head: BITMAPINFO = zeroed();
    head.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    head.bmiHeader.biWidth = w;
    head.bmiHeader.biHeight = -h;
    head.bmiHeader.biPlanes = 1;
    head.bmiHeader.biBitCount = 32;
    head.bmiHeader.biCompression = BI_RGB;
    let mut bits: *mut c_void = null_mut();
    let mut dib = null_mut();
    if !mem.is_null() {
        dib = CreateDIBSection(mem, &head, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    }
    let mut blended = false;
    if !mem.is_null() && !dib.is_null() && !bits.is_null() {
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u8, pixels.len());
        GdiFlush();
        let old = SelectObject(mem, dib as HGDIOBJ);
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let ok = AlphaBlend(hdc, x, y, w, h, mem, 0, 0, w, h, blend);
        GdiFlush();
        blended = ok != 0;
        SelectObject(mem, old);
        DeleteObject(dib as HGDIOBJ);
    }
    if !mem.is_null() {
        DeleteDC(mem);
    }
    if blended {
        log_alpha_once(block, true, "none");
        return (true, true);
    }
    // Fallback: solid pre-blended light blue fill ONLY (no border in v2.10.14).
    log_alpha_once(block, false, "preblend-solid-lightblue");
    let fill_brush = CreateSolidBrush(diag::selection_fallback_fill_over(bg));
    if !fill_brush.is_null() {
        let rc = RECT {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        FillRect(hdc, &rc, fill_brush);
        DeleteObject(fill_brush as HGDIOBJ);
    }
    GdiFlush();
    (true, false)
}

/// v2.10.15: blends the hover (hot) rounded fill into `hdc` at `(x, y, w, h)`
/// with the same corner radius as the selection box, **no border**. Uses a
/// premultiplied 32bpp DIB + `AlphaBlend(AC_SRC_ALPHA)`; if that ever fails
/// the box is filled with the pre-blended solid hover colour over `bg`.
#[allow(clippy::too_many_arguments)]
unsafe fn hover_box_blend(
    block: u8,
    lv: HWND,
    hdc: HDC,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    corner: i32,
    bg: u32,
) -> (bool, bool) {
    let _ = lv;
    if w <= 0 || h <= 0 {
        return (false, false);
    }
    let pixels = diag::hover_box_pixels(w as usize, h as usize, corner);
    let mem = CreateCompatibleDC(hdc);
    let mut head: BITMAPINFO = zeroed();
    head.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    head.bmiHeader.biWidth = w;
    head.bmiHeader.biHeight = -h;
    head.bmiHeader.biPlanes = 1;
    head.bmiHeader.biBitCount = 32;
    head.bmiHeader.biCompression = BI_RGB;
    let mut bits: *mut c_void = null_mut();
    let mut dib = null_mut();
    if !mem.is_null() {
        dib = CreateDIBSection(mem, &head, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    }
    let mut blended = false;
    if !mem.is_null() && !dib.is_null() && !bits.is_null() {
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u8, pixels.len());
        GdiFlush();
        let old = SelectObject(mem, dib as HGDIOBJ);
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let ok = AlphaBlend(hdc, x, y, w, h, mem, 0, 0, w, h, blend);
        GdiFlush();
        blended = ok != 0;
        SelectObject(mem, old);
        DeleteObject(dib as HGDIOBJ);
    }
    if !mem.is_null() {
        DeleteDC(mem);
    }
    if blended {
        return (true, true);
    }
    log_line(&format!(
        "lv-hover-fallback block={block} api=AlphaBlend ok=0 fallback=preblend-solid"
    ));
    let base = diag::colorref_to_rgb(bg);
    let (mr, mg, mb) = diag::blend_over(
        diag::colorref_to_rgb(diag::HOVER_FILL_COLOR),
        diag::HOVER_FILL_ALPHA,
        base,
    );
    let mixed = (u32::from(mb) << 16) | (u32::from(mg) << 8) | u32::from(mr);
    let fill_brush = CreateSolidBrush(mixed);
    if !fill_brush.is_null() {
        let rc = RECT {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        FillRect(hdc, &rc, fill_brush);
        DeleteObject(fill_brush as HGDIOBJ);
    }
    GdiFlush();
    (true, false)
}

/// Draws the item's icon from the list view's normal image list at its own
/// native 1:1 pixel size, centred inside `icon_rc` (`LVIR_ICON`), with
/// `ILD_TRANSPARENT` so the icon keeps 100% native brightness (no wash-out).
/// v2.10.17: detects the generic white-paper entry and routes through the
/// three-stage fallback (`icon_fallback::draw_item_icon_real`), so a white
/// paper is never silently kept when a real icon can be extracted.
/// Returns the `(cx, cy)` image-list icon size that was drawn.
unsafe fn draw_item_icon(
    block: u8,
    lv: HWND,
    hdc: HDC,
    item: i32,
    icon_rc: (i32, i32, i32, i32),
) -> (i32, i32) {
    let himl = SendMessageW(lv, LVM_GETIMAGELIST_MSG, LVSIL_NORMAL_INDEX, 0) as HIMAGELIST;
    if himl == 0 {
        return (0, 0);
    }
    let mut query = diag::LvItemW::image_query(item);
    let got = SendMessageW(
        lv,
        LVM_GETITEMW_MSG,
        0,
        &mut query as *mut diag::LvItemW as isize,
    );
    let mut image_index = if got != 0 { query.image } else { item };
    if image_index < 0 {
        image_index = item;
    }
    let (l, t, r, b) = icon_rc;
    let cell_w = (r - l).max(0);
    let cell_h = (b - t).max(0);
    if cell_w <= 0 || cell_h <= 0 {
        return (0, 0);
    }
    // v2.10.14: read the image list's own icon size (e.g. 72×72 at 150% DPI)
    // instead of the wide LVIR_ICON cell (115×72), which stretched the icon.
    let mut cx: i32 = 0;
    let mut cy: i32 = 0;
    let size_ok = ImageList_GetIconSize(himl, &mut cx, &mut cy) != 0 && cx > 0 && cy > 0;
    if !size_ok {
        let edge = cell_w.min(cell_h);
        cx = edge;
        cy = edge;
    }
    let (x, y, draw_w, draw_h) = diag::center_icon_in_rect(icon_rc, cx, cy);
    if draw_w <= 0 || draw_h <= 0 {
        return (cx, cy);
    }
    let _ = crate::native_zone::icon_fallback::draw_item_icon_real(
        block,
        lv,
        himl,
        item,
        image_index,
        hdc,
        x,
        y,
        draw_w,
        draw_h,
        cx.min(cy),
    );
    (cx, cy)
}

/// Draws the item's label centred in its native `LVIR_LABEL` rect:
/// 1. render the glyph coverage (white on black) into a scratch 32bpp top-down
///    DIB with the list view's own font / flags;
/// 2. 3×3 binomial blur + `LABEL_SHADOW_ALPHA_SOFT` → premultiplied black
///    shadow DIB;
/// 3. `AlphaBlend` it **1 DIP straight down** (`dx = 0`, `dy = selection_shadow_offset_px`);
/// 4. draw the crisp text (white on the dark zone) on top.
unsafe fn draw_item_label(
    lv: HWND,
    hdc: HDC,
    item: i32,
    label_rc: (i32, i32, i32, i32),
    dpi: u32,
    _bg: u32,
) {
    let (l, t, r, b) = label_rc;
    let w = r - l;
    let h = b - t;
    if w <= 0 || h <= 0 {
        return;
    }
    let mut buf = [0u16; 260];
    let mut query = diag::LvItemW::text_query(item, buf.as_mut_ptr(), buf.len() as i32);
    let len = SendMessageW(
        lv,
        LVM_GETITEMTEXTW_MSG,
        item as WPARAM,
        &mut query as *mut diag::LvItemW as isize,
    ) as i32;
    if len <= 0 {
        return;
    }
    let text = &buf[..(len as usize).min(buf.len())];
    let font = SendMessageW(lv, WM_GETFONT_MSG, 0, 0) as HFONT;
    let text_color = SendMessageW(lv, LVM_GETTEXTCOLOR_MSG, 0, 0) as u32;
    let flags = DT_CENTER | DT_WORDBREAK | DT_NOPREFIX | DT_END_ELLIPSIS;
    let off_y = diag::selection_shadow_offset_px(dpi) * diag::LABEL_SHADOW_DY_DIP;
    let off_x = diag::selection_shadow_offset_px(dpi) * diag::LABEL_SHADOW_DX_DIP;

    // 1) scratch DIB with the glyph coverage mask
    let mem = CreateCompatibleDC(hdc);
    if !mem.is_null() {
        let mut head: BITMAPINFO = zeroed();
        head.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        head.bmiHeader.biWidth = w;
        head.bmiHeader.biHeight = -h;
        head.bmiHeader.biPlanes = 1;
        head.bmiHeader.biBitCount = 32;
        head.bmiHeader.biCompression = BI_RGB;
        let mut bits: *mut c_void = null_mut();
        let dib = CreateDIBSection(mem, &head, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if !dib.is_null() && !bits.is_null() {
            let byte_len = (w as usize) * (h as usize) * 4;
            std::ptr::write_bytes(bits as *mut u8, 0, byte_len);
            let old_bmp = SelectObject(mem, dib as HGDIOBJ);
            let old_font = if !font.is_null() {
                Some(SelectObject(mem, font as HGDIOBJ))
            } else {
                None
            };
            let old_mode = SetBkMode(mem, OPAQUE as i32);
            let old_bk = SetBkColor(mem, 0x0000_0000);
            let old_color = SetTextColor(mem, 0x00ff_ffff);
            let mut rc_mask = RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            };
            DrawTextW(mem, text.as_ptr(), text.len() as i32, &mut rc_mask, flags);
            SetTextColor(mem, old_color);
            SetBkColor(mem, old_bk);
            SetBkMode(mem, old_mode);
            if let Some(old) = old_font {
                SelectObject(mem, old);
            }
            GdiFlush();
            // 2) coverage → blur → soft premultiplied shadow pixels
            let src = std::slice::from_raw_parts(bits as *const u8, byte_len);
            let mut coverage = vec![0u8; (w as usize) * (h as usize)];
            for (i, px) in src.chunks_exact(4).enumerate() {
                coverage[i] = px[0].max(px[1]).max(px[2]) as u8;
            }
            let blurred = diag::blur_coverage_3x3(&coverage, w as usize, h as usize);
            let shadow = diag::soft_shadow_bgra(&blurred, diag::LABEL_SHADOW_ALPHA_SOFT);
            if shadow.len() == byte_len {
                std::ptr::copy_nonoverlapping(shadow.as_ptr(), bits as *mut u8, byte_len);
                GdiFlush();
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                // 3) soft shadow, shifted straight down by 1 DIP
                AlphaBlend(hdc, l + off_x, t + off_y, w, h, mem, 0, 0, w, h, blend);
            }
            SelectObject(mem, old_bmp);
            DeleteObject(dib as HGDIOBJ);
        }
        DeleteDC(mem);
    }

    // 4) crisp text on top
    let old_font = if !font.is_null() {
        Some(SelectObject(hdc, font as HGDIOBJ))
    } else {
        None
    };
    let old_mode = SetBkMode(hdc, TRANSPARENT as i32);
    let old_color = SetTextColor(hdc, text_color);
    let mut rc_text = RECT {
        left: l,
        top: t,
        right: r,
        bottom: b,
    };
    DrawTextW(hdc, text.as_ptr(), text.len() as i32, &mut rc_text, flags);
    SetTextColor(hdc, old_color);
    SetBkMode(hdc, old_mode);
    if let Some(old) = old_font {
        SelectObject(hdc, old);
    }
}

#[allow(clippy::too_many_arguments)]
fn log_first_custom_draw(
    block: u8,
    lv: HWND,
    item: i32,
    dpi: u32,
    sel_box: (i32, i32, i32, i32),
    icon_rc: (i32, i32, i32, i32),
    icon_size: (i32, i32),
    selected_by_state: bool,
    selected_by_query: bool,
    sel_count: i32,
    total_items: i32,
    alpha_blend_ok: u8,
    bg: u32,
) {
    let bit = 1u32 << block.min(31);
    if CUSTOM_DRAW_LOGGED.fetch_or(bit, Ordering::Relaxed) & bit != 0 {
        return;
    }
    log_line(&format!(
        "lv-select block={block} source=customdraw lv=0x{:x} item={item} dpi={dpi} selected_state={} selected_query={} sel_count={sel_count} total_items={total_items} fill=0x{:06x} alpha={} border=0x{:06x} border_alpha={} bw={} corner={} pad={} box=({},{},{},{}) icon=({},{},{},{}) icon_draw_style=ILD_TRANSPARENT icon_size=({},{}) alpha_blend_ok={alpha_blend_ok} bg=0x{bg:06x}",
        lv as usize,
        selected_by_state as u8,
        selected_by_query as u8,
        diag::SELECTION_FILL_COLOR,
        diag::SELECTION_FILL_ALPHA,
        diag::SELECTION_BORDER_COLOR,
        diag::SELECTION_BORDER_ALPHA,
        if diag::SELECTION_BORDER_ALPHA == 0 {
            0
        } else {
            diag::selection_border_px(dpi)
        },
        diag::selection_corner_px(dpi),
        diag::selection_padding_px(dpi),
        sel_box.0,
        sel_box.1,
        sel_box.2,
        sel_box.3,
        icon_rc.0,
        icon_rc.1,
        icon_rc.2,
        icon_rc.3,
        icon_size.0,
        icon_size.1,
    ));
}

unsafe fn log_first_plain_draw(
    block: u8,
    lv: HWND,
    item: i32,
    dpi: u32,
    label_rc: (i32, i32, i32, i32),
    icon_rc: (i32, i32, i32, i32),
    icon_size: (i32, i32),
    bg: u32,
) {
    let bit = 1u32 << block.min(31);
    if PLAIN_DRAW_LOGGED.fetch_or(bit, Ordering::Relaxed) & bit != 0 {
        return;
    }
    let shadow_over = diag::text_shadow_color_over(bg, diag::LABEL_SHADOW_ALPHA_SOFT);
    log_line(&format!(
        "lv-label block={block} source=customdraw lv=0x{:x} item={item} dpi={dpi} shadow=soft shadow_color=0x000000 shadow_alpha={} shadow_feather=3x3 shadow_offset_px=({},{}) shadow_over=0x{:06x} text_bk=transparent lv_label_bk=0x{:08x} label=({},{},{},{}) icon=({},{},{},{}) icon_draw_style=ILD_TRANSPARENT icon_size=({},{})",
        lv as usize,
        diag::LABEL_SHADOW_ALPHA_SOFT,
        diag::selection_shadow_offset_px(dpi) * diag::LABEL_SHADOW_DX_DIP,
        diag::selection_shadow_offset_px(dpi) * diag::LABEL_SHADOW_DY_DIP,
        shadow_over,
        SendMessageW(lv, diag::LVM_GETTEXTBKCOLOR as u32, 0, 0) as u32,
        label_rc.0,
        label_rc.1,
        label_rc.2,
        label_rc.3,
        icon_rc.0,
        icon_rc.1,
        icon_rc.2,
        icon_rc.3,
        icon_size.0,
        icon_size.1,
    ));
}

#[allow(clippy::too_many_arguments)]
fn log_first_hover_draw(
    block: u8,
    lv: HWND,
    item: i32,
    dpi: u32,
    hover_box: (i32, i32, i32, i32),
    hot_state: bool,
    hot_query: bool,
    tracked: bool,
    alpha_blend_ok: u8,
    sel_count: i32,
    total_items: i32,
) {
    let bit = 1u32 << block.min(31);
    if HOVER_LOGGED.fetch_or(bit, Ordering::Relaxed) & bit != 0 {
        return;
    }
    log_line(&format!(
        "lv-hover block={block} source=customdraw lv=0x{:x} item={item} dpi={dpi} fill=0x{:06x} alpha={} border_alpha=0 corner={} pad={} box=({},{},{},{}) hot_state={} hot_query={} tracked={} sel_count={sel_count} total_items={total_items} alpha_blend_ok={alpha_blend_ok}",
        lv as usize,
        diag::HOVER_FILL_COLOR,
        diag::HOVER_FILL_ALPHA,
        diag::selection_corner_px(dpi),
        diag::selection_padding_px(dpi),
        hover_box.0,
        hover_box.1,
        hover_box.2,
        hover_box.3,
        hot_state as u8,
        hot_query as u8,
        tracked as u8,
    ));
}

/// Every `SysListView32` below `view` (excluding `view` itself).
unsafe fn list_views_in(view: HWND) -> Vec<HWND> {
    if view.is_null() || IsWindow(view) == 0 {
        return Vec::new();
    }
    unsafe extern "system" fn callback(child: HWND, lparam: LPARAM) -> i32 {
        let list = &mut *(lparam as *mut Vec<HWND>);
        if class_name_of(child).eq_ignore_ascii_case("SysListView32") {
            list.push(child);
        }
        1
    }
    let mut list: Vec<HWND> = Vec::new();
    EnumChildWindows(view, Some(callback), &mut list as *mut Vec<HWND> as LPARAM);
    list
}

unsafe extern "system" fn parent_notify_subclass(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _uid: usize,
    data: usize,
) -> LRESULT {
    let block = data as u8;
    if msg == WM_NOTIFY_MSG {
        if let Some(result) = handle_custom_draw(block, lparam) {
            return result;
        }
        // Read-only probe: record a LVN_BEGINDRAG arriving at the parent hook
        // (tells us whether the list view notifies this window or view_hwnd).
        // v2.10.16: the hook also binds the exact dragged item (clears the
        // previous drag cache) and finishes the drag state once the parent's
        // DefSubclassProc returns.
        crate::native_zone::drag_drop::note_parent_notify(block, hwnd, lparam);
        if crate::native_zone::drag_drop::notify_code(lparam) == diag::LVN_BEGINDRAG_CODE {
            let result = DefSubclassProc(hwnd, msg, wparam, lparam);
            crate::native_zone::drag_drop::finish_parent_drag_notify(block);
            return result;
        }
    }
    DefSubclassProc(hwnd, msg, wparam, lparam)
}

/// Hooks the **direct parent** `GetParent(lv)` of every zone `SysListView32`
/// with a `WM_NOTIFY` subclass that runs `handle_custom_draw` first. This is
/// done even when that parent is `view_hwnd` (which also carries
/// `view_subclass`): the notify hook runs first in the subclass chain and
/// passes every other message straight through `DefSubclassProc`.
/// Idempotent; called after the view is created/refreshed/polished.
pub unsafe fn install_parent_hooks(block: u8, view_hwnd: HWND) {
    let listviews = list_views_in(view_hwnd);
    let view_class = class_name_of(view_hwnd);
    // v2.10.15: a rebuilt SysListView32 (sub-partition switch) gets the hover
    // tracking subclass too; a stale hovered item from the old view is cleared.
    if let Some(first) = listviews.first() {
        let stale = match HOVER_STATE.lock() {
            Ok(map) => map
                .get(&block)
                .map(|state| state.lv != 0 && state.lv != *first as usize)
                .unwrap_or(false),
            Err(_) => false,
        };
        if stale {
            clear_hover_inner(block, None);
        }
    }
    for lv in &listviews {
        let fresh_hook = ensure_lv_mouse_hook(block, *lv);
        if fresh_hook {
            // v2.10.18: a rebuilt list view starts with fresh image-list
            // entries; drop stale white/request decisions while keeping the
            // path-keyed fallback cache used by the background workers.
            crate::native_zone::icon_fallback::forget_listview(*lv);
        }
    }
    let mut state_parts: Vec<String> = Vec::new();
    for lv in &listviews {
        let lv = *lv;
        let parent = GetParent(lv);
        if parent.is_null() {
            state_parts.push(format!("lv=0x{:x}:no-parent:installed=0", lv as usize));
            continue;
        }
        let parent_class = class_name_of(parent);
        let parent_is_view = parent == view_hwnd;
        let mut hooks = PARENT_HOOKS.lock().unwrap();
        let already = hooks
            .iter()
            .any(|(b, hwnd)| *b == block && *hwnd == parent as usize);
        if already {
            state_parts.push(format!(
                "lv=0x{:x}:parent=0x{:x}:{}:installed=1",
                lv as usize, parent as usize, parent_class
            ));
            continue;
        }
        let installed = SetWindowSubclass(
            parent,
            Some(parent_notify_subclass),
            PARENT_SUBCLASS_UID,
            block as usize,
        );
        if installed != 0 {
            hooks.push((block, parent as usize));
        }
        drop(hooks);
        log_line(&format!(
            "lv-hook block={block} lv=0x{:x} lv_class={} parent=0x{:x} parent_class={parent_class} parent_is_view={} view=0x{:x} view_class={view_class} installed={}",
            lv as usize,
            class_name_of(lv),
            parent as usize,
            parent_is_view as u8,
            view_hwnd as usize,
            (installed != 0) as u8
        ));
        state_parts.push(format!(
            "lv=0x{:x}:parent=0x{:x}:{}:installed={}",
            lv as usize,
            parent as usize,
            parent_class,
            (installed != 0) as u8
        ));
    }
    let state = format!(
        "listviews={} hooks=[{}]",
        listviews.len(),
        state_parts.join(",")
    );
    let changed = {
        match LAST_HOOK_LOG.lock() {
            Ok(mut map) => match map.get(&block) {
                Some(prev) if *prev == state => false,
                _ => {
                    map.insert(block, state.clone());
                    true
                }
            },
            Err(_) => false,
        }
    };
    if changed {
        log_line(&format!(
            "lv-hook-state block={block} view=0x{:x} view_class={view_class} {state}",
            view_hwnd as usize
        ));
    }
}

/// Number of live parent-hook windows installed for `block` (v2.10.10 polish
/// log `hooks=…`).
pub fn parent_hook_count(block: u8) -> usize {
    PARENT_HOOKS
        .lock()
        .map(|hooks| hooks.iter().filter(|(b, _)| *b == block).count())
        .unwrap_or(0)
}

/// Removes every parent hook of `block` and clears its one-time log bits.
pub unsafe fn uninstall_parent_hooks(block: u8) {
    let mut hooks = PARENT_HOOKS.lock().unwrap();
    hooks.retain(|(b, hwnd)| {
        if *b == block {
            let h = *hwnd as HWND;
            if IsWindow(h) != 0 {
                RemoveWindowSubclass(h, Some(parent_notify_subclass), PARENT_SUBCLASS_UID);
            }
            log_line(&format!(
                "lv-select block={block} parent_hook=0 hwnd=0x{hwnd:x}"
            ));
            false
        } else {
            true
        }
    });
    drop(hooks);
    // v2.10.15: remove the hover-tracking subclass and forget the hovered item.
    let mut lv_hooks = LV_MOUSE_HOOKS.lock().unwrap();
    lv_hooks.retain(|(b, hwnd)| {
        if *b == block {
            let h = *hwnd as HWND;
            if IsWindow(h) != 0 {
                RemoveWindowSubclass(h, Some(listview_hover_subclass), LV_MOUSE_SUBCLASS_UID);
            }
            false
        } else {
            true
        }
    });
    drop(lv_hooks);
    if let Ok(mut map) = HOVER_STATE.lock() {
        map.remove(&block);
    }
    if let Ok(mut map) = LAST_HOOK_LOG.lock() {
        map.remove(&block);
    }
    let mask = !(1u32 << block.min(31));
    CUSTOM_DRAW_LOGGED.fetch_and(mask, Ordering::Relaxed);
    PLAIN_DRAW_LOGGED.fetch_and(mask, Ordering::Relaxed);
    FALLBACK_LOGGED.fetch_and(mask, Ordering::Relaxed);
    PREPAINT_LOGGED.fetch_and(mask, Ordering::Relaxed);
    ALPHA_LOGGED.fetch_and(mask, Ordering::Relaxed);
    AUDIT_LOGGED.fetch_and(mask, Ordering::Relaxed);
    GUARD_LOGGED.fetch_and(mask, Ordering::Relaxed);
    HOVER_LOGGED.fetch_and(mask, Ordering::Relaxed);
    forget_paint_pass(block);
}
