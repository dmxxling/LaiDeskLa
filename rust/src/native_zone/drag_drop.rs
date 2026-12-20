//! Drag helpers for the native zone Shell views (v2.10.8 → v2.10.14).
//!
//! **v2.10.14** (real-machine work order): in-zone drag rearranges icons and
//! must never create a `.lnk`; the drag ghost is the original-size icon with
//! no background and the Shell's own soft translucency.
//!
//! * **Internal drag detection — double insurance**: the view subclass arms
//!   the drag on `LVN_BEGINDRAG`; independently the proxy checks the dragged
//!   `IDataObject`'s `CF_HDROP` paths — when their parent directory equals this
//!   zone's normalized `folder_key`, the drag is internal even if the
//!   notification never reached us. Internal drags never reach the original
//!   `CDefView` `DropTarget` (which would drop onto the hovered `.lnk` item
//!   target and create/open a link).
//! * **Drag ghost via `DI_GETDRAGIMAGE` + `crColorKey`**: v2.10.10's hand
//!   premultiplied-alpha DIB came out invisible (`crColorKey = CLR_NONE`). Now
//!   a `target_px × target_px` (48 DIP × dpi/96: **72 px at 144 DPI**, or the
//!   measured `LVM_GETITEMRECT` / `ImageList_GetIconSize` square edge) 32bpp
//!   DIB is filled with pure magenta `DRAG_IMAGE_COLOR_KEY = 0x00FF00FF`,
//!   the native image-list icon is drawn on it with
//!   `ImageList_DrawEx(..., ILD_TRANSPARENT)` at exactly that size, and the
//!   `SHDRAGIMAGE.crColorKey` is that magenta so the Shell keys the background
//!   out itself. Returns **1 (TRUE)**. The alpha bytes are forced to 0xFF so
//!   no alpha-consuming path can ever see an all-transparent bitmap.
//! * **Drop = deterministic in-zone reorder**: only for a confirmed internal
//!   drag and a drop point inside the list view client area (`ScreenToClient`
//!   + `diag::local_point_inside_client`), `diag::plan_internal_drop` computes
//!   pure client-pixel moves — hovering another item **swaps** the two
//!   `LVM_GETITEMPOSITION` slots; empty space centres the cell under the drop
//!   point clamped to the client rect — applied with `LVM_SETITEMPOSITION`.
//!   No DPI arithmetic anywhere (the v2.10.10 flying-icon bug). The proxy
//!   returns `S_OK` with `*effect = DROPEFFECT_NONE`, so the Shell drag source
//!   neither copies/moves/deletes the file nor creates a `.lnk`.
//! * **External drags** (other zone, desktop, Explorer) pass through unchanged.
//!
//! Logging here is diagnostics only; no manager lock is taken from the OLE
//! callbacks.

#![allow(non_snake_case)]
#![allow(clippy::missing_safety_doc)]

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU32, AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};

use windows_sys::core::{BOOL, GUID};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, DrawTextW, GdiFlush,
    InvalidateRect, ScreenToClient, SelectObject, SetBkMode, SetTextColor, UpdateWindow,
    ANTIALIASED_QUALITY, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CLIP_DEFAULT_PRECIS,
    DEFAULT_CHARSET, DIB_RGB_COLORS, DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX, DT_WORDBREAK,
    FW_SEMIBOLD, HBITMAP, HGDIOBJ, OUT_DEFAULT_PRECIS, TRANSPARENT,
};
use windows_sys::Win32::UI::Controls::{ImageList_GetIconSize, HIMAGELIST};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Shell::{
    DefSubclassProc, DragQueryFileW, RemoveWindowSubclass, SetWindowSubclass, HDROP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, EnumChildWindows, GetClassNameW, GetClientRect, GetParent, IsWindow,
    RegisterWindowMessageW, SendMessageW,
};

use crate::native_zone::diag;

type Hr = i32;
const S_OK: i32 = 0;
const E_NOINTERFACE: i32 = 0x8000_4002u32 as i32;
const E_POINTER: i32 = 0x8000_4004u32 as i32;

// Listview / notification message values (commctrl.h).
const WM_NOTIFY_MSG: u32 = 0x004E;
// v2.10.13: `LVM_HITTEST` is LVM_FIRST + 18 = **0x1012 (4114)**. v2.10.10–
// v2.10.12 wrote 0x1011 (= LVM_GETSTRINGWIDTHW), so listview_hit_item never
// hit an item on the real machine and proxy_drag_enter's MOVE branch was dead.
// Locked by `diag::LVM_HITTEST` + unit tests on both hosts.
const LVM_HITTEST: u32 = diag::LVM_HITTEST;
const LVHT_ONITEM: u32 = 0x0000_000E;
const LVM_GETITEMSTATE: u32 = 0x102C;
const LVIS_SELECTED: u32 = 0x0002;
const LVM_GETITEMCOUNT: u32 = 0x1004;
const LVM_GETIMAGELIST: u32 = 0x1002;
const LVSIL_NORMAL: usize = 0;
const LVM_GETNEXTITEM: u32 = 0x100C;
const LVNI_SELECTED: isize = 0x0002;
const LVM_GETITEMRECT: u32 = 0x100E;
const LVIR_ICON: isize = 1;
const LVIR_BOUNDS: isize = 0;
const LVM_SETITEMPOSITION: u32 = 0x100F;
const LVM_GETITEMPOSITION: u32 = 0x1010;
const LVM_GETITEMW: u32 = 0x104B;
const LVM_GETITEMTEXTW: u32 = 0x1073;
const LVM_GETITEMSPACING: u32 = 0x1033;
const LVNI_FOCUSED: isize = 0x0001;
const DROPEFFECT_NONE_U32: u32 = 0;
// OLE transfer values.
const CF_HDROP_U16: u16 = 15;
const DVASPECT_CONTENT_U32: u32 = 1;
const TYMED_HGLOBAL_U32: u32 = 1;

const IID_IDROPTARGET: GUID = GUID {
    data1: 0x0000_0122,
    data2: 0,
    data3: 0,
    data4: [0xc0, 0, 0, 0, 0, 0, 0, 0x46],
};
const IID_IUNKNOWN: GUID = GUID {
    data1: 0,
    data2: 0,
    data3: 0,
    data4: [0xc0, 0, 0, 0, 0, 0, 0, 0x46],
};
// v2.10.15: CLSID_DragDropHelper / IID_IDropTargetHelper (shobjidl_core.h).
// The Shell's drag-image window is owned by this in-proc object; a drop
// target must call its DragEnter/DragOver/DragLeave/Drop or the Shell never
// displays the drag ghost at all (v2.10.14 swallowed those calls and the ghost
// vanished).
const CLSID_DRAG_DROP_HELPER: GUID = GUID {
    data1: 0x4657_278a,
    data2: 0x411b,
    data3: 0x11d2,
    data4: [0x83, 0x9a, 0x00, 0xc0, 0x4f, 0xd9, 0x18, 0xd0],
};
const IID_IDROP_TARGET_HELPER: GUID = GUID {
    data1: 0x4657_278b,
    data2: 0x411b,
    data3: 0x11d2,
    data4: [0x83, 0x9a, 0x00, 0xc0, 0x4f, 0xd9, 0x18, 0xd0],
};
const CLSCTX_INPROC_SERVER_U32: u32 = 1;

#[link(name = "ole32")]
unsafe extern "system" {
    fn RegisterDragDrop(hwnd: HWND, target: *mut c_void) -> i32;
    fn RevokeDragDrop(hwnd: HWND) -> i32;
    fn ReleaseStgMedium(pmedium: *mut StgMedium);
    fn CoCreateInstance(
        rclsid: *const GUID,
        outer: *mut c_void,
        cls_context: u32,
        riid: *const GUID,
        result: *mut *mut c_void,
    ) -> Hr;
}

fn log_line(line: &str) {
    crate::native_zone::shell_host::log(line);
}

/// `POINTL` passed by OLE (screen coordinates).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PointL {
    pub x: i32,
    pub y: i32,
}

/// `SHDRAGIMAGE` (shellapi.h): `sizeDragImage`, `ptOffset`, `hbmpDragImage`,
/// `crColorKey`.
#[repr(C)]
struct ShDragImage {
    size_drag_image: SIZE,
    pt_offset: POINT,
    hbmp_drag_image: HBITMAP,
    color_key: u32,
}

#[repr(C)]
struct LvHitTestInfo {
    pt: POINT,
    flags: u32,
    i_item: i32,
    i_sub_item: i32,
    i_group: i32,
    _pad: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Nmhdr {
    hwnd_from: HWND,
    id_from: usize,
    code: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Nmlistview {
    hdr: Nmhdr,
    i_item: i32,
    i_sub_item: i32,
    u_new_state: u32,
    u_old_state: u32,
    u_changed: u32,
    pt_action: POINT,
    l_param: isize,
}

/// `STGMEDIUM` (x64): `tymed@0`, 4 bytes padding, union pointer `@8`,
/// `pUnkForRelease@16`.
#[repr(C)]
struct StgMedium {
    tymed: u32,
    _pad: u32,
    data: *mut c_void,
    unk: *mut c_void,
}

/// `FORMATETC` (x64): `cfFormat@0`, `ptd@8`, `dwAspect@16`, `lindex@20`,
/// `tymed@24`.
#[repr(C)]
struct FormatEtc {
    cf_format: u16,
    ptd: *mut c_void,
    dw_aspect: u32,
    lindex: i32,
    tymed: u32,
}

#[repr(C)]
struct IDataObjectVtbl {
    qi: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> Hr,
    addref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    get_data: unsafe extern "system" fn(*mut c_void, *const FormatEtc, *mut StgMedium) -> Hr,
    get_data_here: *const c_void,
    query_get_data: *const c_void,
    get_canonical_format_etc: *const c_void,
    set_data: *const c_void,
    enum_format_etc: *const c_void,
    d_advise: *const c_void,
    d_unadvise: *const c_void,
    enum_d_advise: *const c_void,
}

#[repr(C)]
struct IDropTargetVtbl {
    qi: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> Hr,
    addref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    drag_enter: unsafe extern "system" fn(*mut c_void, *mut c_void, u32, PointL, *mut u32) -> Hr,
    drag_over: unsafe extern "system" fn(*mut c_void, u32, PointL, *mut u32) -> Hr,
    drag_leave: unsafe extern "system" fn(*mut c_void) -> Hr,
    drop: unsafe extern "system" fn(*mut c_void, *mut c_void, u32, PointL, *mut u32) -> Hr,
}

/// `IDropTargetHelper` vtable (shobjidl_core.h): IUnknown + DragEnter /
/// DragLeave / DragOver / Drop / Show. Points are screen coordinates.
#[repr(C)]
struct IDropTargetHelperVtbl {
    qi: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> Hr,
    addref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    drag_enter: unsafe extern "system" fn(*mut c_void, HWND, *mut c_void, *mut POINT, u32) -> Hr,
    drag_leave: unsafe extern "system" fn(*mut c_void) -> Hr,
    drag_over: unsafe extern "system" fn(*mut c_void, *mut POINT, u32) -> Hr,
    drop: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut POINT, u32) -> Hr,
    show: unsafe extern "system" fn(*mut c_void, BOOL) -> Hr,
}

#[repr(C)]
struct DropProxy {
    vtbl: *const IDropTargetVtbl,
    refs: i32,
    block: u8,
    original: *mut c_void,
    target_hwnd: HWND,
}

unsafe impl Send for DropProxy {}

unsafe impl Send for ViewDrag {}

struct ViewDrag {
    view_hwnd: HWND,
    listview: HWND,
    proxy: *mut DropProxy,
    target_hwnd: HWND,
    /// v2.10.14: normalized folder key of the zone — recognises an internal
    /// drag from the data object's `CF_HDROP` parents without taking the
    /// manager lock from the OLE callbacks.
    folder_key: String,
    dragged_item: i32,
    start_point: POINT,
    diverted: bool,
    diverted_logged_item: Option<i32>,
    drop_forwarded: bool,
    self_drop: bool,
    image_seen: bool,
    last_effect: u32,
    /// HBITMAP returned to the Shell as `SHDRAGIMAGE.hbmpDragImage`; kept
    /// alive until the drag ends / uninstall.
    drag_bitmap: HBITMAP,
    /// Previous ghost bitmaps retired when a new one is built; freed only
    /// after the drag loop ends so the Shell never holds a dangling HBITMAP.
    retired_bitmaps: Vec<HBITMAP>,
    /// v2.10.12 read-only probe: last logged (keys, effect_in) for DragOver.
    last_over_probe: Option<(u32, u32)>,
    /// v2.10.12 read-only probe: DragEnter already logged for this drag.
    enter_probe_logged: bool,
}

static VIEWS: OnceLock<Mutex<BTreeMap<u8, ViewDrag>>> = OnceLock::new();
/// Block whose view started the current internal drag (0 = none).
static INTERNAL_DRAG_BLOCK: AtomicU8 = AtomicU8::new(0);

fn views() -> &'static Mutex<BTreeMap<u8, ViewDrag>> {
    VIEWS.get_or_init(|| Mutex::new(BTreeMap::new()))
}

/// `DI_GETDRAGIMAGE`, registered `"ShellGetDragImage"`: the Shell drag helper
/// asks the view for its drag image (`lparam` is `SHDRAGIMAGE*`). v2.10.14
/// answers it with the magenta-keyed native icon bitmap and returns 1.
const PROBE_SUBCLASS_UID: usize = 0x4452_5052;
static DRAG_IMAGE_MSG: OnceLock<u32> = OnceLock::new();
static PROBE_HOOKS: OnceLock<Mutex<BTreeMap<u8, Vec<usize>>>> = OnceLock::new();
static PROBE_LOGGED: AtomicU32 = AtomicU32::new(0);
static NOTIFY_LOGGED: AtomicU32 = AtomicU32::new(0);

fn probe_hooks() -> &'static Mutex<BTreeMap<u8, Vec<usize>>> {
    PROBE_HOOKS.get_or_init(|| Mutex::new(BTreeMap::new()))
}

/// Registered `"ShellGetDragImage"` message id (cached).
pub fn drag_image_message() -> u32 {
    *DRAG_IMAGE_MSG.get_or_init(|| {
        let name: Vec<u16> = "ShellGetDragImage"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        unsafe { RegisterWindowMessageW(name.as_ptr()) }
    })
}

unsafe extern "system" fn drag_image_probe_subclass(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _uid: usize,
    data: usize,
) -> LRESULT {
    if msg == drag_image_message() {
        let block = data as u8;
        if let Some(result) = handle_drag_image_msg(block, hwnd, wparam, lparam, true) {
            return result;
        }
        let result = DefSubclassProc(hwnd, msg, wparam, lparam);
        let bit = 1u32 << block.min(31);
        if PROBE_LOGGED.fetch_or(bit, Ordering::Relaxed) & bit == 0 {
            log_line(&format!(
                "drag-image-probe block={block} hwnd=0x{:x} hwnd_class={} parent_class={} msg=0x{msg:04x} ret=0x{:x} override=0 reason=build-failed",
                hwnd as usize,
                class_name_of(hwnd),
                class_name_of(GetParent(hwnd)),
                result as usize
            ));
        }
        return result;
    }
    DefSubclassProc(hwnd, msg, wparam, lparam)
}

/// Installs the `DI_GETDRAGIMAGE` subclass on the view window and every
/// descendant (the Shell's drag helper sends the registered message to
/// whichever window owns the drag). Idempotent; called from `install` and
/// every polish pass. Also refreshes the cached `SysListView32` handle when a
/// late child appears (sub-partition switch).
pub unsafe fn ensure_probe_hooks(block: u8, view_hwnd: HWND) {
    if view_hwnd.is_null() || IsWindow(view_hwnd) == 0 {
        return;
    }
    let mut targets: Vec<HWND> = vec![view_hwnd];
    targets.extend(child_windows(view_hwnd));
    if let Ok(mut map) = views().lock() {
        if let Some(view) = map.get_mut(&block) {
            if view.listview.is_null() || IsWindow(view.listview) == 0 {
                view.listview = find_list_view(view_hwnd);
            }
        }
    }
    let mut map = probe_hooks().lock().unwrap();
    let installed = map.entry(block).or_default();
    installed.retain(|hwnd| {
        let h = *hwnd as HWND;
        IsWindow(h) != 0
    });
    for hwnd in targets {
        if installed.contains(&(hwnd as usize)) {
            continue;
        }
        if SetWindowSubclass(
            hwnd,
            Some(drag_image_probe_subclass),
            PROBE_SUBCLASS_UID,
            block as usize,
        ) != 0
        {
            installed.push(hwnd as usize);
        }
    }
}

unsafe fn remove_probe_hooks(block: u8) {
    if let Ok(mut map) = probe_hooks().lock() {
        if let Some(list) = map.remove(&block) {
            for hwnd in list {
                let h = hwnd as HWND;
                if IsWindow(h) != 0 {
                    RemoveWindowSubclass(h, Some(drag_image_probe_subclass), PROBE_SUBCLASS_UID);
                }
            }
        }
    }
    let bit = !(1u32 << block.min(31));
    PROBE_LOGGED.fetch_and(bit, Ordering::Relaxed);
    NOTIFY_LOGGED.fetch_and(bit, Ordering::Relaxed);
}

/// Read-only: records a `WM_NOTIFY` arriving at the list view's parent hook
/// when it is `LVN_BEGINDRAG` — tells us whether the notification reaches the
/// parent hook's window (`hwnd`) rather than `view_hwnd`'s `view_subclass`.
/// Never arms, never swallows, never changes a return value.
/// v2.10.16: no longer read-only about the drag-item cache: the exact
/// `nmlv.iItem` is bound here as well (and the previous drag's cached item +
/// bitmaps cleared) because `LVN_BEGINDRAG` is delivered to the list view's
/// direct parent, which may not be `view_hwnd` — without this the drag image
/// kept the previous item (`拖影残留上一个`). Idempotent when
/// `begin_internal_drag` runs on `view_subclass` afterwards.
pub unsafe fn note_parent_notify(block: u8, parent: HWND, lparam: LPARAM) {
    if lparam == 0 {
        return;
    }
    let hdr = *(lparam as *const Nmhdr);
    if hdr.code != diag::LVN_BEGINDRAG_CODE {
        return;
    }
    let nmlv = *(lparam as *const Nmlistview);
    INTERNAL_DRAG_BLOCK.store(block, Ordering::Release);
    crate::native_zone::selection_draw::clear_hover(block);
    let cache_cleared = {
        let mut map = views().lock().unwrap();
        if let Some(view) = map.get_mut(&block) {
            if view.listview.is_null() || IsWindow(view.listview) == 0 {
                view.listview = find_list_view(view.view_hwnd);
            }
            reset_view_drag_cache(view, nmlv.i_item, nmlv.pt_action)
        } else {
            false
        }
    };
    let bit = 1u32 << block.min(31);
    if NOTIFY_LOGGED.fetch_or(bit, Ordering::Relaxed) & bit != 0 {
        return;
    }
    log_line(&format!(
        "lv-notify block={block} hook_hwnd=0x{:x} hook_class={} from_hwnd=0x{:x} from_class={} code={} item={} pt_action=({},{}) cache_cleared={} armed_by_parent=1",
        parent as usize,
        class_name_of(parent),
        hdr.hwnd_from as usize,
        class_name_of(hdr.hwnd_from as HWND),
        hdr.code,
        nmlv.i_item,
        nmlv.pt_action.x,
        nmlv.pt_action.y,
        cache_cleared as u8
    ));
}

/// Extracts the notification code of a `WM_NOTIFY` lParam (0 when null).
pub unsafe fn notify_code(lparam: LPARAM) -> i32 {
    if lparam == 0 {
        return 0;
    }
    let hdr = *(lparam as *const Nmhdr);
    hdr.code
}

unsafe fn class_name_of(hwnd: HWND) -> String {
    let mut buffer = [0u16; 128];
    let len = GetClassNameW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32);
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buffer[..len as usize])
}

/// Every child window under `view` (excluding `view` itself).
unsafe fn child_windows(view: HWND) -> Vec<HWND> {
    unsafe extern "system" fn callback(child: HWND, lparam: LPARAM) -> BOOL {
        let list = &mut *(lparam as *mut Vec<HWND>);
        list.push(child);
        1
    }
    let mut list: Vec<HWND> = Vec::new();
    EnumChildWindows(view, Some(callback), &mut list as *mut Vec<HWND> as LPARAM);
    list
}

unsafe fn find_list_view(view: HWND) -> HWND {
    for child in child_windows(view) {
        if class_name_of(child).eq_ignore_ascii_case("SysListView32") {
            return child;
        }
    }
    null_mut()
}

/// Installs the thin `IDropTarget` proxy for one zone view (once, right after
/// `CreateViewWindow`/`SetWindowSubclass`). Logs every candidate window's
/// `RevokeDragDrop` HRESULT so a real-device log shows where the Shell view
/// registered its own target.
pub unsafe fn install(block: u8, view_hwnd: HWND, shell_view: *mut c_void, folder_key: &str) {
    uninstall(block);
    if view_hwnd.is_null() || IsWindow(view_hwnd) == 0 || shell_view.is_null() {
        log_line(&format!(
            "drag-proxy block={block} installed=0 reason=missing-view"
        ));
        return;
    }
    let vtbl = *(shell_view as *const *const IDropTargetVtbl);
    let mut original: *mut c_void = null_mut();
    let qi_hr = ((*vtbl).qi)(shell_view, &IID_IDROPTARGET, &mut original);
    if qi_hr < 0 || original.is_null() {
        log_line(&format!(
            "drag-proxy block={block} installed=0 reason=no-original-target qi_hr=0x{:08x}",
            qi_hr as u32
        ));
        return;
    }
    // CDefView registers its drop target on its view window (`m_hWnd`). If the
    // view frame is not it, try every descendant window.
    let mut candidates: Vec<HWND> = vec![view_hwnd];
    candidates.extend(child_windows(view_hwnd));
    let mut target: HWND = null_mut();
    let mut revoke_hr: i32 = -1;
    let mut probes: Vec<String> = Vec::new();
    for candidate in &candidates {
        let hr = RevokeDragDrop(*candidate);
        probes.push(format!(
            "{}:0x{:x}:0x{:08x}",
            class_name_of(*candidate),
            *candidate as usize,
            hr as u32
        ));
        if hr == S_OK {
            target = *candidate;
            revoke_hr = hr;
            break;
        }
        revoke_hr = hr;
    }
    let probe_text = probes.join(";");
    if target.is_null() {
        ((*vtbl).release)(original);
        log_line(&format!(
            "drag-proxy block={block} installed=0 reason=revoke-failed revoke_hr=0x{:08x} candidates={} probe=[{probe_text}]",
            revoke_hr as u32,
            candidates.len()
        ));
        return;
    }
    let proxy = Box::into_raw(Box::new(DropProxy {
        vtbl: &PROXY_VTBL,
        refs: 1,
        block,
        original,
        target_hwnd: target,
    }));
    let register_hr = RegisterDragDrop(target, proxy as *mut c_void);
    if register_hr < 0 {
        (PROXY_VTBL.release)(proxy as *mut c_void);
        log_line(&format!(
            "drag-proxy block={block} installed=0 reason=register-failed register_hr=0x{:08x} target=0x{:x} target_class={} probe=[{probe_text}]",
            register_hr as u32,
            target as usize,
            class_name_of(target)
        ));
        return;
    }
    let listview = find_list_view(view_hwnd);
    let mut map = views().lock().unwrap();
    map.insert(
        block,
        ViewDrag {
            view_hwnd,
            listview,
            proxy,
            target_hwnd: target,
            folder_key: folder_key.to_owned(),
            dragged_item: -1,
            start_point: POINT { x: 0, y: 0 },
            diverted: false,
            diverted_logged_item: None,
            drop_forwarded: false,
            self_drop: false,
            image_seen: false,
            last_effect: 0,
            drag_bitmap: null_mut(),
            retired_bitmaps: Vec::new(),
            last_over_probe: None,
            enter_probe_logged: false,
        },
    );
    drop(map);
    log_line(&format!(
        "drag-register block={block} hwnd=0x{:x} class={} hr=0x{:08x} target=0x{:x} target_class={} ok=1 origin=create-view",
        target as usize,
        class_name_of(target),
        register_hr as u32,
        target as usize,
        class_name_of(target)
    ));
    log_line(&format!(
        "drag-proxy block={block} installed=1 hwnd=0x{:x} target=0x{:x} target_class={} listview=0x{:x} revoke_hr=0x{:08x} register_hr=0x{:08x} original=0x{:x} candidates={} folder_key=\"{folder_key}\" probe=[{probe_text}]",
        view_hwnd as usize,
        target as usize,
        class_name_of(target),
        listview as usize,
        revoke_hr as u32,
        register_hr as u32,
        original as usize,
        candidates.len(),
    ));
    // v2.10.14: DI_GETDRAGIMAGE subclass on view + descendants.
    ensure_probe_hooks(block, view_hwnd);
}

/// drag-proxy state for the polish log (`hooks=drag:installed:hooks`).
pub fn hook_summary(block: u8) -> (bool, usize) {
    let installed = views()
        .lock()
        .map(|map| map.contains_key(&block))
        .unwrap_or(false);
    let hooks = probe_hooks()
        .lock()
        .map(|probes| probes.get(&block).map(|list| list.len()).unwrap_or(0))
        .unwrap_or(0);
    (installed, hooks)
}

/// Revokes the proxy (if the window still lives) and releases every COM
/// reference plus any drag-image bitmap. Safe to call from
/// `destroy_view`/`cleanup_zone_locked`.
pub unsafe fn uninstall(block: u8) {
    remove_probe_hooks(block);
    if INTERNAL_DRAG_BLOCK.load(Ordering::Relaxed) == block {
        INTERNAL_DRAG_BLOCK.store(0, Ordering::Release);
    }
    let entry = views().lock().unwrap().remove(&block);
    let Some(entry) = entry else {
        return;
    };
    if !entry.target_hwnd.is_null() && IsWindow(entry.target_hwnd) != 0 {
        let _ = RevokeDragDrop(entry.target_hwnd);
    }
    if !entry.drag_bitmap.is_null() {
        DeleteObject(entry.drag_bitmap as HGDIOBJ);
    }
    for old in &entry.retired_bitmaps {
        if !old.is_null() {
            DeleteObject(*old as HGDIOBJ);
        }
    }
    if !entry.proxy.is_null() {
        (PROXY_VTBL.release)(entry.proxy as *mut c_void);
    }
    log_line(&format!("drag-proxy block={block} uninstalled=1"));
}

/// v2.10.16: clears the previous drag's cached item binding and bitmaps and
/// binds `item` / `start` to the current drag round. Returns true when there
/// was a stale cache to clear (`cache_cleared=1`).
unsafe fn reset_view_drag_cache(view: &mut ViewDrag, item: i32, start: POINT) -> bool {
    let had_cache = view.dragged_item >= 0
        || !view.drag_bitmap.is_null()
        || !view.retired_bitmaps.is_empty();
    // The previous OLE drag loop has ended (or this is the first drag), so the
    // Shell no longer needs any old ghost bitmap.
    if !view.drag_bitmap.is_null() {
        DeleteObject(view.drag_bitmap as HGDIOBJ);
        view.drag_bitmap = null_mut();
    }
    for old in view.retired_bitmaps.drain(..) {
        if !old.is_null() {
            DeleteObject(old as HGDIOBJ);
        }
    }
    view.dragged_item = item;
    view.start_point = start;
    view.diverted = false;
    view.diverted_logged_item = None;
    view.drop_forwarded = false;
    view.self_drop = false;
    view.image_seen = false;
    view.last_effect = 0;
    view.last_over_probe = None;
    view.enter_probe_logged = false;
    had_cache
}

/// v2.10.16: after `DragLeave` / `Drop` / drag-loop end: forget the current
/// item binding (`dragged_item = -1`) so the next `DI_GETDRAGIMAGE` can never
/// fall back to a previous item's cached index; the ghost bitmap is retired
/// (kept alive until the next drag begins / uninstall so the Shell fade-out
/// never touches a freed HBITMAP).
unsafe fn clear_drag_item_binding(block: u8, reason: &str) -> bool {
    let cleared = {
        let mut map = views().lock().unwrap();
        match map.get_mut(&block) {
            Some(view) => {
                let had = view.dragged_item >= 0;
                view.dragged_item = -1;
                view.start_point = POINT { x: 0, y: 0 };
                view.diverted_logged_item = None;
                if !view.drag_bitmap.is_null() {
                    view.retired_bitmaps.push(view.drag_bitmap);
                    view.drag_bitmap = null_mut();
                }
                had
            }
            None => false,
        }
    };
    if cleared {
        log_line(&format!(
            "drag-cache-clear block={block} reason={reason} cache_cleared=1 dragged_item=-1"
        ));
    }
    cleared
}

/// Arms the internal-drag flag for a drag that started in `block`'s view.
/// Called from the view subclass on `WM_NOTIFY`/`LVN_BEGINDRAG`; the caller
/// keeps the flag armed across the blocking `DefSubclassProc` (DoDragDrop).
/// v2.10.16: clears the previous drag cache BEFORE binding `nmlv.iItem`.
pub unsafe fn begin_internal_drag(block: u8, hwnd: HWND, lparam: LPARAM) {
    let mut item = -1i32;
    let mut start = POINT { x: 0, y: 0 };
    if lparam != 0 {
        let nmlv = *(lparam as *const Nmlistview);
        item = nmlv.i_item;
        start = nmlv.pt_action;
    }
    INTERNAL_DRAG_BLOCK.store(block, Ordering::Release);
    // v2.10.15: a drag start removes any lingering hover fill on the list view.
    crate::native_zone::selection_draw::clear_hover(block);
    // Reset the one-time probes for this drag.
    let bit = !(1u32 << block.min(31));
    PROBE_LOGGED.fetch_and(bit, Ordering::Relaxed);
    NOTIFY_LOGGED.fetch_and(bit, Ordering::Relaxed);
    let cache_cleared = {
        let mut map = views().lock().unwrap();
        if let Some(view) = map.get_mut(&block) {
            if view.listview.is_null() || IsWindow(view.listview) == 0 {
                view.listview = find_list_view(view.view_hwnd);
            }
            reset_view_drag_cache(view, item, start)
        } else {
            false
        }
    };
    log_line(&format!(
        "drag-arm block={block} hwnd=0x{:x} msg=0x{WM_NOTIFY_MSG:04x} code={} item={item} start=({},{}) cache_cleared={}",
        hwnd as usize,
        diag::LVN_BEGINDRAG_CODE,
        start.x,
        start.y,
        cache_cleared as u8
    ));
}

/// v2.10.16: called from the parent-notify hook right after its
/// `DefSubclassProc` returned for a `LVN_BEGINDRAG` (i.e. after the modal OLE
/// drag loop finished). When `view_subclass` also wraps the same notification
/// this is a no-op (its `end_internal_drag` already cleared the flag and
/// item); when only the parent hook saw the notification it frees the ghost
/// bitmap, clears the item binding and logs `drag-end` — so a cancelled drag
/// never leaves a cached item/bitmap behind.
pub unsafe fn finish_parent_drag_notify(block: u8) {
    let armed = INTERNAL_DRAG_BLOCK.load(Ordering::Acquire) == block;
    let has_binding = views()
        .lock()
        .ok()
        .and_then(|map| map.get(&block).map(|view| view.dragged_item >= 0))
        .unwrap_or(false);
    if armed || has_binding {
        end_internal_drag(block);
    }
}

/// Clears the internal-drag flag after `DefSubclassProc` returned (the OLE
/// drag loop ended) and logs one summary line.
pub unsafe fn end_internal_drag(block: u8) {
    if INTERNAL_DRAG_BLOCK.load(Ordering::Relaxed) == block {
        INTERNAL_DRAG_BLOCK.store(0, Ordering::Release);
    }
    // v2.10.15: hide the drag ghost before its HBITMAP is freed (covers a
    // cancelled drag that never delivered DragLeave).
    helper_drag_leave(block, false);
    let mut map = views().lock().unwrap();
    let summary = map.get_mut(&block).map(|view| {
        let summary = (
            view.diverted,
            view.drop_forwarded,
            view.self_drop,
            view.image_seen,
            view.last_effect,
            view.dragged_item,
        );
        // The drag loop has ended: the Shell no longer needs the ghost bitmap.
        if !view.drag_bitmap.is_null() {
            DeleteObject(view.drag_bitmap as HGDIOBJ);
            view.drag_bitmap = null_mut();
        }
        for old in view.retired_bitmaps.drain(..) {
            if !old.is_null() {
                DeleteObject(old as HGDIOBJ);
            }
        }
        // v2.10.16: forget this drag's item binding so the next drag can never
        // see a stale cached item index.
        view.dragged_item = -1;
        view.start_point = POINT { x: 0, y: 0 };
        summary
    });
    if let Some((diverted, drop_forwarded, self_drop, image_seen, effect, item)) = summary {
        drop(map);
        log_line(&format!(
            "drag-end block={block} dragged_item={item} diverted={} drop_forwarded={} self_drop={} drag_image_seen={} effect=0x{:x}",
            diverted as u8, drop_forwarded as u8, self_drop as u8, image_seen as u8, effect
        ));
    }
}

unsafe fn view_listview(block: u8) -> Option<HWND> {
    let map = views().lock().ok()?;
    let view = map.get(&block)?;
    if view.listview.is_null() || IsWindow(view.listview) == 0 {
        return None;
    }
    Some(view.listview)
}

unsafe fn listview_hit_item(lv: HWND, pt: PointL) -> Option<i32> {
    let mut local = POINT { x: pt.x, y: pt.y };
    if ScreenToClient(lv, &mut local) == 0 {
        return None;
    }
    let mut info = LvHitTestInfo {
        pt: local,
        flags: 0,
        i_item: -1,
        i_sub_item: 0,
        i_group: 0,
        _pad: 0,
    };
    let result = SendMessageW(lv, LVM_HITTEST, 0, &mut info as *mut LvHitTestInfo as isize);
    if result >= 0 && (info.flags & LVHT_ONITEM) != 0 {
        Some(result as i32)
    } else {
        None
    }
}

unsafe fn listview_item_selected(lv: HWND, item: i32) -> bool {
    let state = SendMessageW(lv, LVM_GETITEMSTATE, item as WPARAM, LVIS_SELECTED as isize) as u32;
    state & LVIS_SELECTED != 0
}

unsafe fn item_position(lv: HWND, item: i32) -> Option<(i32, i32)> {
    let mut pt = POINT { x: 0, y: 0 };
    let ok = SendMessageW(
        lv,
        LVM_GETITEMPOSITION,
        item as WPARAM,
        &mut pt as *mut POINT as isize,
    );
    if ok == 0 {
        None
    } else {
        Some((pt.x, pt.y))
    }
}

/// Bounding cell size of an item in list-view client pixels:
/// `LVM_GETITEMRECT(LVIR_BOUNDS)` first, `LVM_GETITEMSPACING` second.
unsafe fn item_cell_size(lv: HWND, item: i32) -> (i32, i32) {
    let mut rc = [LVIR_BOUNDS as i32, 0, 0, 0];
    let ok = SendMessageW(lv, LVM_GETITEMRECT, item as WPARAM, rc.as_mut_ptr() as isize);
    if ok != 0 && rc[2] > rc[0] && rc[3] > rc[1] {
        return (rc[2] - rc[0], rc[3] - rc[1]);
    }
    let spacing = SendMessageW(lv, LVM_GETITEMSPACING, 1, 0) as u32;
    let cx = (spacing & 0xffff) as i32;
    let cy = ((spacing >> 16) & 0xffff) as i32;
    if cx > 0 && cy > 0 {
        (cx, cy)
    } else {
        (0, 0)
    }
}

/// v2.10.14: true when the dragged `CF_HDROP` files belong to this zone's
/// folder (internal drag). Returns the first matched path for the log.
/// Releases the `STGMEDIUM` before returning.
unsafe fn zone_owns_drop(block: u8, data: *mut c_void) -> Option<String> {
    if data.is_null() {
        return None;
    }
    let folder_key = {
        let map = views().lock().ok()?;
        let view = map.get(&block)?;
        if view.folder_key.is_empty() {
            return None;
        }
        view.folder_key.clone()
    };
    let vtbl = *(data as *const *const IDataObjectVtbl);
    let fmt = FormatEtc {
        cf_format: CF_HDROP_U16,
        ptd: null_mut(),
        dw_aspect: DVASPECT_CONTENT_U32,
        lindex: -1,
        tymed: TYMED_HGLOBAL_U32,
    };
    let mut medium: StgMedium = zeroed();
    let hr = ((*vtbl).get_data)(data, &fmt, &mut medium);
    if hr < 0 || medium.data.is_null() {
        if hr >= 0 {
            ReleaseStgMedium(&mut medium);
        }
        return None;
    }
    let hdrop = medium.data as HDROP;
    let count = DragQueryFileW(hdrop, 0xffff_ffff, null_mut(), 0).min(64);
    let mut matched = None;
    for index in 0..count {
        let len = DragQueryFileW(hdrop, index, null_mut(), 0) as usize;
        if len == 0 {
            continue;
        }
        let mut buffer = vec![0u16; len + 1];
        let got = DragQueryFileW(hdrop, index, buffer.as_mut_ptr(), buffer.len() as u32) as usize;
        if got == 0 {
            continue;
        }
        let path = String::from_utf16_lossy(&buffer[..got]);
        let parent = std::path::Path::new(&path)
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        if crate::native_zone::positions::normalize_folder_key(&parent) == folder_key {
            matched = Some(path);
            break;
        }
    }
    ReleaseStgMedium(&mut medium);
    matched
}

unsafe fn mark_diverted(block: u8, at: &str, item: i32, effect: u32) {
    let mut map = views().lock().unwrap();
    let Some(view) = map.get_mut(&block) else {
        return;
    };
    view.diverted = true;
    view.last_effect = effect;
    let should_log = match at {
        "over" => view.diverted_logged_item != Some(item),
        _ => true,
    };
    if at == "over" {
        view.diverted_logged_item = Some(item);
    } else {
        view.diverted_logged_item = None;
    }
    drop(map);
    if should_log {
        log_line(&format!(
            "drag-divert block={block} at={at} item={item} effect=0x{effect:x} action=proxy-swallowed"
        ));
    }
}

unsafe fn forward_enter(
    proxy: *const DropProxy,
    data: *mut c_void,
    keys: u32,
    pt: PointL,
    effect: *mut u32,
) -> Hr {
    let original_vtbl = *((*proxy).original as *const *const IDropTargetVtbl);
    ((*original_vtbl).drag_enter)((*proxy).original, data, keys, pt, effect)
}

unsafe extern "system" fn proxy_qi(
    this: *mut c_void,
    riid: *const GUID,
    out: *mut *mut c_void,
) -> Hr {
    if riid.is_null() || out.is_null() {
        return E_POINTER;
    }
    let iid = &*riid;
    let is_unknown = iid.data1 == IID_IUNKNOWN.data1
        && iid.data2 == 0
        && iid.data3 == 0
        && iid.data4 == IID_IUNKNOWN.data4;
    let is_target = iid.data1 == IID_IDROPTARGET.data1
        && iid.data2 == 0
        && iid.data3 == 0
        && iid.data4 == IID_IDROPTARGET.data4;
    if !is_unknown && !is_target {
        *out = null_mut();
        return E_NOINTERFACE;
    }
    *out = this;
    proxy_addref(this);
    S_OK
}

unsafe extern "system" fn proxy_addref(this: *mut c_void) -> u32 {
    let proxy = &mut *(this as *mut DropProxy);
    proxy.refs = proxy.refs.saturating_add(1);
    proxy.refs as u32
}

// ---------------------------------------------------------------------------
// v2.10.15: IDropTargetHelper bridge (CLSID_DragDropHelper)
// ---------------------------------------------------------------------------

/// In-proc Shell DragDropHelper pointer (0 = not created yet). Created once
/// on the first internal DragEnter and kept for the process lifetime: the
/// helper is a shell32 singleton shared with every other drop target.
static DROP_HELPER: OnceLock<Mutex<usize>> = OnceLock::new();

fn drop_helper_slot() -> &'static Mutex<usize> {
    DROP_HELPER.get_or_init(|| Mutex::new(0))
}

unsafe fn drop_helper() -> Option<*mut c_void> {
    let slot = drop_helper_slot();
    let mut guard = match slot.lock() {
        Ok(guard) => guard,
        Err(_) => return None,
    };
    if *guard != 0 {
        return Some(*guard as *mut c_void);
    }
    let mut helper: *mut c_void = null_mut();
    let hr = CoCreateInstance(
        &CLSID_DRAG_DROP_HELPER,
        null_mut(),
        CLSCTX_INPROC_SERVER_U32,
        &IID_IDROP_TARGET_HELPER,
        &mut helper,
    );
    if hr < 0 || helper.is_null() {
        log_line(&format!(
            "drag-helper block=0 created=0 hr=0x{:08x}",
            hr as u32
        ));
        return None;
    }
    *guard = helper as usize;
    log_line(&format!(
        "drag-helper block=0 created=1 hr=0x0 helper=0x{:x} clsid=DragDropHelper iid=IDropTargetHelper",
        helper as usize
    ));
    Some(helper)
}

unsafe fn existing_drop_helper() -> Option<*mut c_void> {
    let handle = match drop_helper_slot().lock() {
        Ok(guard) => *guard,
        Err(_) => 0,
    };
    if handle == 0 {
        None
    } else {
        Some(handle as *mut c_void)
    }
}

/// Tells the Shell drag-image helper that a drag entered our window — this is
/// what actually shows the `SHDRAGIMAGE` ghost during an internal drag.
unsafe fn helper_drag_enter(block: u8, hwnd: HWND, data: *mut c_void, pt: PointL, effect: u32) {
    let Some(helper) = drop_helper() else {
        return;
    };
    let vtbl = *(helper as *const *const IDropTargetHelperVtbl);
    let mut point = POINT { x: pt.x, y: pt.y };
    let hr = ((*vtbl).drag_enter)(helper, hwnd, data, &mut point, effect);
    log_line(&format!(
        "drag-helper block={block} call=DragEnter hwnd=0x{:x} pt=({},{}) effect=0x{effect:x} hr=0x{:08x}",
        hwnd as usize, point.x, point.y, hr as u32
    ));
}

unsafe fn helper_drag_over(block: u8, pt: PointL, effect: u32, log: bool) {
    let Some(helper) = existing_drop_helper() else {
        return;
    };
    let vtbl = *(helper as *const *const IDropTargetHelperVtbl);
    let mut point = POINT { x: pt.x, y: pt.y };
    let hr = ((*vtbl).drag_over)(helper, &mut point, effect);
    if log {
        log_line(&format!(
            "drag-helper block={block} call=DragOver pt=({},{}) effect=0x{effect:x} hr=0x{:08x}",
            point.x, point.y, hr as u32
        ));
    }
}

unsafe fn helper_drag_leave(block: u8, log: bool) {
    let Some(helper) = existing_drop_helper() else {
        return;
    };
    let vtbl = *(helper as *const *const IDropTargetHelperVtbl);
    let hr = ((*vtbl).drag_leave)(helper);
    if log {
        log_line(&format!(
            "drag-helper block={block} call=DragLeave hr=0x{:08x}",
            hr as u32
        ));
    }
}

unsafe fn helper_drop(block: u8, data: *mut c_void, pt: PointL, effect: u32) {
    let Some(helper) = existing_drop_helper() else {
        return;
    };
    let vtbl = *(helper as *const *const IDropTargetHelperVtbl);
    let mut point = POINT { x: pt.x, y: pt.y };
    let hr = ((*vtbl).drop)(helper, data, &mut point, effect);
    log_line(&format!(
        "drag-helper block={block} call=Drop pt=({},{}) effect=0x{effect:x} hr=0x{:08x}",
        point.x, point.y, hr as u32
    ));
}

unsafe extern "system" fn proxy_release(this: *mut c_void) -> u32 {
    let proxy = &mut *(this as *mut DropProxy);
    proxy.refs = proxy.refs.saturating_sub(1);
    if proxy.refs == 0 {
        if !proxy.original.is_null() {
            let vtbl = *(proxy.original as *const *const IDropTargetVtbl);
            ((*vtbl).release)(proxy.original);
        }
        drop(Box::from_raw(this as *mut DropProxy));
        0
    } else {
        proxy.refs as u32
    }
}

const HIT_TEST_MSG_SENT: u32 = LVM_HITTEST;
const HIT_TEST_MSG_EXPECTED: u32 = 0x1012;

/// Read-only DragEnter probe (once per drag).
#[allow(clippy::too_many_arguments)]
unsafe fn log_probe_enter(
    block: u8,
    internal: bool,
    keys: u32,
    effect_in: u32,
    hit_item: i32,
    effect_out: u32,
    action: &str,
) {
    let should_log = {
        match views().lock() {
            Ok(mut map) => match map.get_mut(&block) {
                Some(view) if !view.enter_probe_logged => {
                    view.enter_probe_logged = true;
                    true
                }
                _ => false,
            },
            Err(_) => false,
        }
    };
    if should_log {
        log_line(&format!(
            "drag-enter block={block} keys=0x{keys:x} effect_in=0x{effect_in:x} internal={} hit_item={hit_item} hit_msg=0x{HIT_TEST_MSG_SENT:x} expected_hit_msg=0x{HIT_TEST_MSG_EXPECTED:x} action={action} effect_out=0x{effect_out:x}",
            internal as u8
        ));
    }
}

/// Read-only DragOver probe (first call and whenever keys/effect change).
/// v2.10.15: returns true when this call produced a log line (used to throttle
/// the `drag-helper call=DragOver` line to the same cadence).
unsafe fn log_probe_over(
    block: u8,
    internal: bool,
    keys: u32,
    effect_in: u32,
    hit_item: i32,
    effect_out: u32,
    action: &str,
) -> bool {
    let should_log = {
        match views().lock() {
            Ok(mut map) => match map.get_mut(&block) {
                Some(view) if view.last_over_probe != Some((keys, effect_in)) => {
                    view.last_over_probe = Some((keys, effect_in));
                    true
                }
                _ => false,
            },
            Err(_) => false,
        }
    };
    if should_log {
        log_line(&format!(
            "drag-over block={block} keys=0x{keys:x} effect_in=0x{effect_in:x} internal={} hit_item={hit_item} hit_msg=0x{HIT_TEST_MSG_SENT:x} expected_hit_msg=0x{HIT_TEST_MSG_EXPECTED:x} action={action} effect_out=0x{effect_out:x}",
            internal as u8
        ));
    }
    should_log
}

/// Arms the drag from the `CF_HDROP` double-insurance when `LVN_BEGINDRAG`
/// never reached the view subclass.
/// v2.10.16: clears the previous drag cache first and reads the CURRENT
/// focused item (`LVNI_FOCUSED`) first, then the selected item — never a
/// stale cached index from an earlier drag.
unsafe fn arm_from_hdrop(block: u8) {
    INTERNAL_DRAG_BLOCK.store(block, Ordering::Release);
    let bit = !(1u32 << block.min(31));
    PROBE_LOGGED.fetch_and(bit, Ordering::Relaxed);
    NOTIFY_LOGGED.fetch_and(bit, Ordering::Relaxed);
    let cache_cleared = {
        let mut map = views().lock().unwrap();
        if let Some(view) = map.get_mut(&block) {
            if view.listview.is_null() || IsWindow(view.listview) == 0 {
                view.listview = find_list_view(view.view_hwnd);
            }
            let item = if !view.listview.is_null() {
                let focused = SendMessageW(
                    view.listview,
                    LVM_GETNEXTITEM,
                    usize::MAX,
                    LVNI_FOCUSED,
                ) as i32;
                if focused >= 0 {
                    focused
                } else {
                    SendMessageW(
                        view.listview,
                        LVM_GETNEXTITEM,
                        usize::MAX,
                        LVNI_SELECTED,
                    ) as i32
                }
            } else {
                -1
            };
            // Keep the freshly sampled item (even -1) so build_drag_ghost
            // falls back to the live focused/selected query itself. No begin
            // point here: the ghost hotspot defaults to the icon centre.
            let start = POINT { x: 0, y: 0 };
            let had = view.dragged_item >= 0
                || !view.drag_bitmap.is_null()
                || !view.retired_bitmaps.is_empty();
            reset_view_drag_cache(view, item, start);
            had
        } else {
            false
        }
    };
    log_line(&format!(
        "drag-arm block={block} source=hdrop-folder cache_cleared={}",
        cache_cleared as u8
    ));
}

unsafe extern "system" fn proxy_drag_enter(
    this: *mut c_void,
    data: *mut c_void,
    keys: u32,
    pt: PointL,
    effect: *mut u32,
) -> Hr {
    let proxy = &*(this as *const DropProxy);
    let block = proxy.block;
    let armed = INTERNAL_DRAG_BLOCK.load(Ordering::Acquire) == block;
    let effect_in = if effect.is_null() { 0 } else { *effect };
    // v2.10.14 double insurance: LVN_BEGINDRAG OR CF_HDROP parent == folder_key.
    let matched_path = if armed { None } else { zone_owns_drop(block, data) };
    let internal = armed || matched_path.is_some();
    if internal {
        if !armed {
            arm_from_hdrop(block);
        }
        let eff = if effect.is_null() {
            0
        } else {
            let eff = diag::internal_drag_effect(*effect);
            *effect = eff;
            eff
        };
        let item = view_listview(block)
            .and_then(|lv| listview_hit_item(lv, pt))
            .unwrap_or(-1);
        mark_diverted(block, "enter", item, eff);
        let action = if armed {
            "divert-lv-begin-drag"
        } else {
            "divert-hdrop-folder"
        };
        // v2.10.15: show the drag ghost through the Shell DragDropHelper (the
        // native CDefView target is still NOT forwarded — no .lnk is created).
        let helper_hwnd = if !proxy.target_hwnd.is_null() {
            proxy.target_hwnd
        } else {
            view_listview(block).unwrap_or(null_mut())
        };
        helper_drag_enter(block, helper_hwnd, data, pt, eff);
        log_line(&format!(
            "drag-internal block={block} source={} data_path=\"{}\" folder_key=\"{}\"",
            if armed { "lv-begin-drag" } else { "hdrop-folder" },
            matched_path.unwrap_or_default(),
            {
                let map = views().lock().unwrap();
                map.get(&block).map(|v| v.folder_key.clone()).unwrap_or_default()
            }
        ));
        log_probe_enter(block, internal, keys, effect_in, item, eff, action);
        return S_OK;
    }
    let hr = forward_enter(proxy, data, keys, pt, effect);
    let effect_out = if effect.is_null() { 0 } else { *effect };
    log_probe_enter(block, internal, keys, effect_in, -1, effect_out, "forward");
    hr
}

unsafe extern "system" fn proxy_drag_over(
    this: *mut c_void,
    keys: u32,
    pt: PointL,
    effect: *mut u32,
) -> Hr {
    let proxy = &*(this as *const DropProxy);
    let block = proxy.block;
    let internal = INTERNAL_DRAG_BLOCK.load(Ordering::Acquire) == block;
    let effect_in = if effect.is_null() { 0 } else { *effect };
    if internal {
        let eff = if effect.is_null() {
            0
        } else {
            let eff = diag::internal_drag_effect(*effect);
            *effect = eff;
            eff
        };
        let item = view_listview(block)
            .and_then(|lv| listview_hit_item(lv, pt))
            .unwrap_or(-1);
        mark_diverted(block, "over", item, eff);
        let logged = log_probe_over(block, internal, keys, effect_in, item, eff, "divert");
        helper_drag_over(block, pt, eff, logged);
        return S_OK;
    }
    let original_vtbl = *(proxy.original as *const *const IDropTargetVtbl);
    let hr = ((*original_vtbl).drag_over)(proxy.original, keys, pt, effect);
    let effect_out = if effect.is_null() { 0 } else { *effect };
    let _ = log_probe_over(block, internal, keys, effect_in, -1, effect_out, "forward");
    hr
}

unsafe extern "system" fn proxy_drag_leave(this: *mut c_void) -> Hr {
    let proxy = &*(this as *const DropProxy);
    let block = proxy.block;
    if INTERNAL_DRAG_BLOCK.load(Ordering::Acquire) == block {
        // We swallowed DragEnter/DragOver, so nothing is forwarded here. Clear
        // the armed flag; re-entering the view re-detects via CF_HDROP.
        // v2.10.15: tell the drag-image helper to hide the ghost.
        helper_drag_leave(block, true);
        INTERNAL_DRAG_BLOCK.store(0, Ordering::Release);
        // v2.10.16: forget this drag's cached item binding.
        clear_drag_item_binding(block, "drag-leave");
        log_line(&format!("drag-leave block={block} internal=1 forwarded=0 helper=1 cache_cleared=1"));
        return S_OK;
    }
    let original_vtbl = *(proxy.original as *const *const IDropTargetVtbl);
    ((*original_vtbl).drag_leave)(proxy.original)
}

/// v2.10.14: in-zone reorder on a confirmed internal drop. All coordinates are
/// list-view client pixels after `ScreenToClient(lv, &mut pt)`; the actual
/// move plan is the pure `diag::plan_internal_drop` (swap / centred placement,
/// clamped to the client rect). Returns true when the drop was handled (never
/// forwarded to the native `.lnk` drop target → no `.lnk` is created).
unsafe fn perform_internal_drop(block: u8, pt: PointL, source: &str) -> bool {
    let Some(lv) = view_listview(block) else {
        log_line(&format!(
            "drag-drop-self block={block} ok=0 reason=no-listview source={source}"
        ));
        return false;
    };
    let (mut dragged, start) = {
        let Ok(map) = views().lock() else {
            return false;
        };
        match map.get(&block) {
            Some(view) => (view.dragged_item, view.start_point),
            None => return false,
        }
    };
    let count = SendMessageW(lv, LVM_GETITEMCOUNT, 0, 0) as i32;
    if dragged < 0 || dragged >= count {
        dragged = SendMessageW(lv, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED) as i32;
    }
    if dragged < 0 || dragged >= count {
        log_line(&format!(
            "drag-drop-self block={block} ok=0 reason=no-dragged-item dragged={dragged} count={count} source={source}"
        ));
        return false;
    }
    let mut local = POINT { x: pt.x, y: pt.y };
    if ScreenToClient(lv, &mut local) == 0 {
        log_line(&format!(
            "drag-drop-self block={block} ok=0 reason=screen-to-client source={source}"
        ));
        return false;
    }
    let mut client_rc: RECT = zeroed();
    if GetClientRect(lv, &mut client_rc) == 0 {
        log_line(&format!(
            "drag-drop-self block={block} ok=0 reason=get-client-rect source={source}"
        ));
        return false;
    }
    let client = (
        (client_rc.right - client_rc.left).max(0),
        (client_rc.bottom - client_rc.top).max(0),
    );
    let local_pt = (local.x, local.y);
    if !diag::local_point_inside_client(local_pt, client) {
        log_line(&format!(
            "drag-drop-self block={block} ok=0 reason=outside-client local=({},{}) client=({},{}) source={source}",
            local.x, local.y, client.0, client.1
        ));
        return false;
    }
    let dragged_pos = item_position(lv, dragged);
    let mut hit = LvHitTestInfo {
        pt: local,
        flags: 0,
        i_item: -1,
        i_sub_item: 0,
        i_group: 0,
        _pad: 0,
    };
    let hit_ret = SendMessageW(lv, LVM_HITTEST, 0, &mut hit as *mut LvHitTestInfo as isize);
    let hit_item = if hit_ret >= 0 && (hit.flags & LVHT_ONITEM) != 0 {
        hit_ret as i32
    } else {
        -1
    };
    let hovered = if hit_item >= 0 {
        if hit_item == dragged {
            Some((dragged, dragged_pos.unwrap_or((0, 0))))
        } else {
            item_position(lv, hit_item).map(|pos| (hit_item, pos))
        }
    } else {
        None
    };
    let cell = item_cell_size(lv, dragged);
    let plan = diag::plan_internal_drop(dragged, dragged_pos, hovered, local_pt, cell, client);
    let mode = if plan.is_empty() {
        "noop"
    } else if plan.len() == 2 {
        "swap"
    } else {
        "place"
    };
    let mut moved = 0i32;
    let mut first_ret = 0isize;
    for (index, mv) in plan.iter().enumerate() {
        let packed = diag::pack_item_position(mv.x, mv.y);
        let ret = SendMessageW(lv, LVM_SETITEMPOSITION, mv.item as WPARAM, packed);
        if index == 0 {
            first_ret = ret;
        }
        if ret != 0 {
            moved += 1;
        }
    }
    if moved > 0 {
        InvalidateRect(lv, null(), 0);
        UpdateWindow(lv);
    }
    {
        let mut map = views().lock().unwrap();
        if let Some(view) = map.get_mut(&block) {
            view.self_drop = true;
            view.drop_forwarded = false;
            view.last_effect = DROPEFFECT_NONE_U32;
        }
    }
    let plan_text = plan
        .iter()
        .map(|mv| format!("{}:({},{})", mv.item, mv.x, mv.y))
        .collect::<Vec<_>>()
        .join("|");
    log_line(&format!(
        "drag-drop-self block={block} ok=1 source={source} dragged_item={dragged} selected={} hit_item={hit_item} hovered={} mode={mode} local=({},{}) client=({},{}) cell=({},{}) dragged_pos=({},{}) start=({},{}) plan=[{plan_text}] moved={moved} lvm_setitemposition_ret=0x{:x} return_effect=0x0 performed=none",
        listview_item_selected(lv, dragged) as u8,
        hovered.map(|(i, _)| i).unwrap_or(-1),
        local.x,
        local.y,
        client.0,
        client.1,
        cell.0,
        cell.1,
        dragged_pos.map(|p| p.0).unwrap_or(-1),
        dragged_pos.map(|p| p.1).unwrap_or(-1),
        start.x,
        start.y,
        first_ret as u32
    ));
    moved > 0 || plan.is_empty()
}

unsafe extern "system" fn proxy_drop(
    this: *mut c_void,
    data: *mut c_void,
    keys: u32,
    pt: PointL,
    effect: *mut u32,
) -> Hr {
    let proxy = &*(this as *const DropProxy);
    let block = proxy.block;
    let armed = INTERNAL_DRAG_BLOCK.load(Ordering::Acquire) == block;
    let effect_in = if effect.is_null() { 0 } else { *effect };
    let hdrop_match = if armed { None } else { zone_owns_drop(block, data) };
    let internal = armed || hdrop_match.is_some();
    if internal {
        let source = if armed { "lv-begin-drag" } else { "hdrop-folder" };
        let handled = perform_internal_drop(block, pt, source);
        // v2.10.14: ALWAYS answer DROPEFFECT_NONE for an internal drop — the
        // Shell drag source then neither copies/moves/deletes the file nor
        // creates a `.lnk`; the icon positions were rearranged by us above.
        if !effect.is_null() {
            *effect = DROPEFFECT_NONE_U32;
        }
        // v2.10.15: end the drag ghost through the Shell drag-image helper.
        helper_drop(block, data, pt, DROPEFFECT_NONE_U32);
        INTERNAL_DRAG_BLOCK.store(0, Ordering::Release);
        // v2.10.16: clear this drag's cached item binding right after the drop.
        clear_drag_item_binding(block, "drag-drop");
        if let Ok(mut map) = views().lock() {
            if let Some(view) = map.get_mut(&block) {
                view.drop_forwarded = false;
                view.last_effect = DROPEFFECT_NONE_U32;
            }
        }
        log_line(&format!(
            "drag-drop block={block} keys=0x{keys:x} effect_in=0x{effect_in:x} effect_out=0x0 internal=1 source={source} hdrop_match={} handled={} hit_msg=0x{HIT_TEST_MSG_SENT:x} expected_hit_msg=0x{HIT_TEST_MSG_EXPECTED:x} hr=0x0 forwarded=0 drop_point=({},{}) return_none=1",
            hdrop_match.is_some() as u8,
            handled as u8,
            pt.x,
            pt.y
        ));
        return S_OK;
    }
    // External drag: untouched native behaviour.
    let original_vtbl = *(proxy.original as *const *const IDropTargetVtbl);
    let hr = ((*original_vtbl).drop)(proxy.original, data, keys, pt, effect);
    let effect_out = if effect.is_null() { 0 } else { *effect };
    if let Ok(mut map) = views().lock() {
        if let Some(view) = map.get_mut(&block) {
            view.drop_forwarded = true;
            if !effect.is_null() {
                view.last_effect = *effect;
            }
        }
    }
    log_line(&format!(
        "drag-drop block={block} keys=0x{keys:x} effect_in=0x{effect_in:x} effect_out=0x{effect_out:x} internal=0 hit_item=-1 hit_msg=0x{HIT_TEST_MSG_SENT:x} expected_hit_msg=0x{HIT_TEST_MSG_EXPECTED:x} hr=0x{:08x} forwarded=1 drop_point=({},{})",
        hr as u32, pt.x, pt.y
    ));
    hr
}

static PROXY_VTBL: IDropTargetVtbl = IDropTargetVtbl {
    qi: proxy_qi,
    addref: proxy_addref,
    release: proxy_release,
    drag_enter: proxy_drag_enter,
    drag_over: proxy_drag_over,
    drag_leave: proxy_drag_leave,
    drop: proxy_drop,
};

// ---------------------------------------------------------------------------
// v2.10.15/v2.10.16: DI_GETDRAGIMAGE → fresh per-drag icon + label ghost
// ---------------------------------------------------------------------------

struct GhostInfo {
    width: i32,
    height: i32,
    icon_px: i32,
    bitmap: HBITMAP,
    offset: POINT,
    item: i32,
    item_source: &'static str,
    label: String,
    label_source: &'static str,
    label_px: usize,
    image_index: i32,
    icon_size: (i32, i32),
    rect_wh: (i32, i32),
    dpi: u32,
    offset_source: &'static str,
    bi_height: i32,
    visible_px: usize,
    center_argb: u32,
    magenta_px: usize,
    icon_source: &'static str,
    alpha_mode: &'static str,
}

thread_local! {
    /// Re-entrancy gate: the probe subclass calls `DefSubclassProc` for the
    /// native baseline, which lands in `view_subclass`/`host_wndproc` — those
    /// must fall straight through instead of handling the message again.
    static DRAG_IMAGE_HANDLING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// v2.10.17: the real item label of `item` from the list view itself.
///
/// Three extraction strategies are tried in order so no shortcut type loses
/// its label (the real-machine Cheat Engine ghost had no text while the
/// Microsoft mouse & keyboard centre one did):
/// 1. `LVM_GETITEMTEXTW` with `wParam = item`;
/// 2. `LVM_GETITEMW` with `LVIF_TEXT` (the list view writes into `pszText`);
/// 3. `LVM_GETITEMTEXTW` with `wParam = 0` (`LVITEM.iItem` carries the index).
unsafe fn listview_item_text(lv: HWND, item: i32) -> (String, &'static str) {
    let mut buffer = vec![0u16; 260];
    let mut query = diag::LvItemW::text_query(item, buffer.as_mut_ptr(), buffer.len() as i32);
    let copied = SendMessageW(
        lv,
        LVM_GETITEMTEXTW,
        item as WPARAM,
        &mut query as *mut diag::LvItemW as isize,
    );
    if copied > 0 {
        let len = (copied as usize).min(buffer.len());
        return (String::from_utf16_lossy(&buffer[..len]), "itemtext");
    }
    // Strategy 2: LVM_GETITEMW with LVIF_TEXT writes the text itself.
    buffer.fill(0);
    let mut query2 = diag::LvItemW::image_query(item);
    query2.mask = diag::LVIF_TEXT_U32;
    query2.text = buffer.as_ptr();
    query2.text_len = buffer.len() as i32;
    let got = SendMessageW(
        lv,
        LVM_GETITEMW,
        0,
        &mut query2 as *mut diag::LvItemW as isize,
    );
    if got != 0 {
        let len = buffer.iter().position(|unit| *unit == 0).unwrap_or(0);
        if len > 0 {
            return (String::from_utf16_lossy(&buffer[..len]), "getitem-text");
        }
    }
    // Strategy 3: LVM_GETITEMTEXTW with wParam = 0 (index in LVITEM.iItem).
    buffer.fill(0);
    let mut query3 = diag::LvItemW::text_query(item, buffer.as_mut_ptr(), buffer.len() as i32);
    let copied = SendMessageW(
        lv,
        LVM_GETITEMTEXTW,
        0,
        &mut query3 as *mut diag::LvItemW as isize,
    );
    if copied > 0 {
        let len = (copied as usize).min(buffer.len());
        return (String::from_utf16_lossy(&buffer[..len]), "itemtext-wparam0");
    }
    (String::new(), "empty")
}

/// v2.10.15/v2.10.16: handles the Shell's `DI_GETDRAGIMAGE` (registered
/// `"ShellGetDragImage"`).
///
/// `native_first` is true for the probe subclass (the outermost hook): it
/// first lets the native Shell view fill `SHDRAGIMAGE` via `DefSubclassProc`
/// (read-only baseline + guaranteed fallback), then answers with our own
/// magenta-keyed, **icon + label** 32bpp DIB (positive `biHeight`, bottom-up,
/// key pixels alpha 0 / icon+text pixels alpha 0xFF, `GdiFlush` + bitmap
/// selected out). The bitmap is rebuilt from the CURRENT dragged item on every
/// call (fresh `LVM_GETITEMW` image index + fresh `LVM_GETITEMTEXTW` label) —
/// no drag image cache survives a drag round. If our bitmap is empty
/// (`non_key_px == 0`) or the icon draw failed, the native `SHDRAGIMAGE`
/// fields and native return value are kept — an empty bitmap is NEVER handed
/// to the Shell. Returns `Some(1)` when ours was installed, `Some(native_ret)`
/// on native fallback, `None` when nothing could be produced.
pub unsafe fn handle_drag_image_msg(
    block: u8,
    hwnd: HWND,
    wparam: WPARAM,
    lparam: LPARAM,
    native_first: bool,
) -> Option<LRESULT> {
    if lparam == 0 {
        return None;
    }
    if DRAG_IMAGE_HANDLING.with(|flag| flag.get()) {
        return None;
    }
    DRAG_IMAGE_HANDLING.with(|flag| flag.set(true));
    let result = handle_drag_image_msg_inner(block, hwnd, wparam, lparam, native_first);
    DRAG_IMAGE_HANDLING.with(|flag| flag.set(false));
    result
}

unsafe fn handle_drag_image_msg_inner(
    block: u8,
    hwnd: HWND,
    wparam: WPARAM,
    lparam: LPARAM,
    native_first: bool,
) -> Option<LRESULT> {
    let target = lparam as *mut ShDragImage;
    let mut native_ret: LRESULT = 0;
    let mut native_size = (0, 0);
    let mut native_offset = (0, 0);
    let mut native_hbmp: HBITMAP = null_mut();
    let mut native_key: u32 = 0;
    if native_first {
        // 1) Native Shell drag image first: read-only baseline/fallback.
        native_ret = DefSubclassProc(hwnd, drag_image_message(), wparam, lparam);
        native_size = ((*target).size_drag_image.cx, (*target).size_drag_image.cy);
        native_offset = ((*target).pt_offset.x, (*target).pt_offset.y);
        native_hbmp = (*target).hbmp_drag_image;
        native_key = (*target).color_key;
        log_line(&format!(
            "drag-image-native block={block} hwnd=0x{:x} hwnd_class={} ret=0x{:x} size=({},{}) pt_offset=({},{}) hbmp=0x{:x} crColorKey=0x{:08x} readonly=1",
            hwnd as usize,
            class_name_of(hwnd),
            native_ret as usize,
            native_size.0,
            native_size.1,
            native_offset.0,
            native_offset.1,
            native_hbmp as usize,
            native_key
        ));
    }
    let lv = match view_listview(block) {
        Some(lv) => lv,
        None => find_list_view(hwnd),
    };
    let ghost = if lv.is_null() || IsWindow(lv) == 0 {
        None
    } else {
        build_drag_ghost(block, lv)
    };
    let Some(ghost) = ghost else {
        if native_first {
            log_line(&format!(
                "drag-image block={block} source=native-fallback reason=build-failed cache_cleared=1 handled={} ret=0x{:x} hwnd=0x{:x} lv=0x{:x} native_hbmp=0x{:x}",
                (native_ret != 0) as u8,
                native_ret as usize,
                hwnd as usize,
                lv as usize,
                native_hbmp as usize
            ));
            return Some(native_ret);
        }
        return None;
    };
    if ghost.visible_px == 0 {
        // Never return an empty bitmap: keep the native fields untouched.
        log_line(&format!(
            "drag-image block={block} source=native-fallback reason=empty-bitmap cache_cleared=1 visible_px=0 center_argb=0x{:08x} item={} item_source={} label=\"{}\" label_source={} target_px={} size=({},{}) pt_offset=({},{}) bi_height={} hbmp=0x{:x} native_hbmp=0x{:x} native_ret=0x{:x}",
            ghost.center_argb,
            ghost.item,
            ghost.item_source,
            log_escape(&ghost.label),
            ghost.label_source,
            ghost.icon_px,
            ghost.width,
            ghost.height,
            ghost.offset.x,
            ghost.offset.y,
            ghost.bi_height,
            ghost.bitmap as usize,
            native_hbmp as usize,
            native_ret as usize
        ));
        DeleteObject(ghost.bitmap as HGDIOBJ);
        if native_first {
            return Some(native_ret);
        }
        return None;
    }
    (*target).size_drag_image = SIZE {
        cx: ghost.width,
        cy: ghost.height,
    };
    (*target).pt_offset = ghost.offset;
    (*target).hbmp_drag_image = ghost.bitmap;
    (*target).color_key = diag::DRAG_IMAGE_COLOR_KEY;
    {
        let mut map = views().lock().unwrap();
        if let Some(view) = map.get_mut(&block) {
            view.image_seen = true;
            if !view.drag_bitmap.is_null() && view.drag_bitmap != ghost.bitmap {
                view.retired_bitmaps.push(view.drag_bitmap);
            }
            view.drag_bitmap = ghost.bitmap;
        }
    }
    log_line(&format!(
        "drag-image block={block} source=self-premul-alpha cache_cleared=1 handled=1 ret=1 hwnd=0x{:x} hwnd_class={} lv=0x{:x} lv_class={} item={} item_source={} label=\"{}\" label_source={} label_px={} img_index={} icon_size=({},{}) lv_icon_rect_wh=({},{}) dpi={} target_px={} ghost_w={} ghost_h={} size=({},{}) pt_offset=({},{}) offset_source={} visible_px={} magenta_px={} center_argb=0x{:08x} bi_height={} hbmp=0x{:x} crColorKey=0x{:08x} color_key=0x{:08x} alpha_mode={} icon_source={} draw_style=premult-alpha text_flags=DT_CENTER|DT_WORDBREAK|DT_END_ELLIPSIS font_px={} line_h={} native_ret=0x{:x} native_size=({},{}) native_pt_offset=({},{}) native_hbmp=0x{:x} native_crColorKey=0x{:08x}",
        hwnd as usize,
        class_name_of(hwnd),
        lv as usize,
        class_name_of(lv),
        ghost.item,
        ghost.item_source,
        log_escape(&ghost.label),
        ghost.label_source,
        ghost.label_px,
        ghost.image_index,
        ghost.icon_size.0,
        ghost.icon_size.1,
        ghost.rect_wh.0,
        ghost.rect_wh.1,
        ghost.dpi,
        ghost.icon_px,
        ghost.width,
        ghost.height,
        ghost.width,
        ghost.height,
        ghost.offset.x,
        ghost.offset.y,
        ghost.offset_source,
        ghost.visible_px,
        ghost.magenta_px,
        ghost.center_argb,
        ghost.bi_height,
        ghost.bitmap as usize,
        diag::DRAG_IMAGE_COLOR_KEY,
        (*target).color_key,
        ghost.alpha_mode,
        ghost.icon_source,
        ghost.dpi * 12 / 96,
        ghost.dpi * 16 / 96,
        native_ret as usize,
        native_size.0,
        native_size.1,
        native_offset.0,
        native_offset.1,
        native_hbmp as usize,
        native_key
    ));
    Some(1)
}

/// Log-safe single-line text: quotes/backslashes/control characters replaced.
fn log_escape(text: &str) -> String {
    text.chars()
        .map(|ch| match ch {
            '"' => '\'',
            '\\' => '/',
            '\r' | '\n' | '\t' => ' ',
            other => other,
        })
        .collect()
}

/// v2.10.17: builds a **premultiplied-alpha** 32bpp DIB ghost (no colour key)
/// for the CURRENT dragged item: icon at `icon_px × icon_px` + centred
/// two-line real label, both on an all-zero transparent canvas.
///
/// * Icon: an HICON (image-list icon, or the three-stage fallback when the
///   image-list entry is the generic white paper — see `icon_fallback`) is
///   rendered onto solid black and solid white buffers; the black/white
///   difference yields exact premultiplied BGRA with true antialiased edge
///   coverage. No magenta colour key exists anywhere, so no red/异色 fringe.
/// * Text: glyph coverage is rendered white on black with a grayscale
///   antialiased font, blurred into a soft dark shadow and composited as
///   premultiplied white text over black shadow onto the transparent canvas.
/// * The canvas is stored into a positive-`biHeight` (bottom-up) DIB, alpha
///   bytes intact, and handed to the Shell with `crColorKey = CLR_NONE`.
/// * `visible_px == 0` (nothing drawn) returns `None` → native fallback.
unsafe fn build_drag_ghost(block: u8, lv: HWND) -> Option<GhostInfo> {
    let count = SendMessageW(lv, LVM_GETITEMCOUNT, 0, 0) as i32;
    if count <= 0 {
        return None;
    }
    // v2.10.16/17: only the current drag round's bound item is trusted; when
    // unbound, fall through focused → selected → hot item of the live view.
    let (mut item, _start, bound_item) = {
        let map = views().lock().ok()?;
        match map.get(&block) {
            Some(view) => (view.dragged_item, view.start_point, view.dragged_item),
            None => (-1, POINT { x: 0, y: 0 }, -1),
        }
    };
    let mut item_source = if bound_item >= 0 {
        "lv-begin-drag"
    } else {
        "unbound"
    };
    if item < 0 || item >= count {
        item = SendMessageW(lv, LVM_GETNEXTITEM, usize::MAX, LVNI_FOCUSED) as i32;
        item_source = "focused-fallback";
    }
    if item < 0 || item >= count {
        item = SendMessageW(lv, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED) as i32;
        item_source = "selected-fallback";
    }
    if item < 0 || item >= count {
        // Last live source: the list view's hot (hovered) item.
        item = SendMessageW(lv, 0x103D /* LVM_GETHOTITEM */, 0, 0) as i32;
        item_source = "hot-fallback";
    }
    if item < 0 || item >= count {
        return None;
    }
    let himl = SendMessageW(lv, LVM_GETIMAGELIST, LVSIL_NORMAL, 0) as HIMAGELIST;
    if himl == 0 {
        return None;
    }
    let mut cx: i32 = 0;
    let mut cy: i32 = 0;
    if ImageList_GetIconSize(himl, &mut cx, &mut cy) == 0 || cx <= 0 || cy <= 0 {
        return None;
    }
    // Fresh image index + fresh label for THIS item on every call.
    let mut query = diag::LvItemW::image_query(item);
    let got = SendMessageW(
        lv,
        LVM_GETITEMW,
        0,
        &mut query as *mut diag::LvItemW as isize,
    );
    let mut image_index = if got != 0 { query.image } else { item };
    if image_index < 0 {
        image_index = item;
    }
    let (mut label, mut label_source) = listview_item_text(lv, item);
    if label.trim().is_empty() {
        // Path-stem fallback: a label must never be silently lost (Cheat
        // Engine ghost had icon only while the text stayed in place).
        if let Some(path) = crate::native_zone::icon_fallback::zone_item_full_path(block, item) {
            if let Some(stem) = std::path::Path::new(&path).file_stem() {
                let text = stem.to_string_lossy().into_owned();
                if !text.trim().is_empty() {
                    label = text;
                    label_source = "path-stem";
                }
            }
        }
    }
    let mut rc = [LVIR_ICON as i32, 0, 0, 0];
    let rect_ok = SendMessageW(lv, LVM_GETITEMRECT, item as WPARAM, rc.as_mut_ptr() as isize) != 0;
    let rect_wh = if rect_ok {
        ((rc[2] - rc[0]).max(0), (rc[3] - rc[1]).max(0))
    } else {
        (0, 0)
    };
    let dpi = GetDpiForWindow(lv).max(96) as u32;
    let icon_px = if rect_ok && rect_wh.0 > 0 && rect_wh.1 > 0 {
        diag::drag_ghost_target_px(Some(rect_wh), Some(cx.min(cy)), dpi)
    } else {
        diag::drag_ghost_target_px(None, Some(cx.min(cy)), dpi)
    };
    let layout = diag::drag_ghost_layout(icon_px, dpi, &label);
    let width = layout.width;
    let height = layout.height;
    // 1) Clean premultiplied icon from the black/white two-background method.
    let (black_px, white_px, icon_source) =
        render_ghost_icon_layers(block, lv, himl, item, image_index, icon_px)?;
    let icon_premult = diag::icon_premultiplied_from_black_white(&black_px, &white_px);
    // 2) All-zero transparent top-down canvas.
    let mut canvas = vec![0u8; (width as usize) * (height as usize) * 4];
    diag::clear_premultiplied_bgra(&mut canvas);
    let icon_px_u = icon_px as usize;
    let canvas_w = width as usize;
    for y in 0..icon_px_u {
        let src_row = y * icon_px_u * 4;
        let dst_y = (layout.icon_y + y as i32).clamp(0, height - 1) as usize;
        let dst_x = layout.icon_x.max(0) as usize;
        for x in 0..icon_px_u {
            let dx = dst_x + x;
            if dx >= canvas_w {
                break;
            }
            let s = src_row + x * 4;
            let d = (dst_y * canvas_w + dx) * 4;
            canvas[d..d + 4].copy_from_slice(&icon_premult[s..s + 4]);
        }
    }
    // 3) Label text: grayscale antialiased coverage on black → soft shadow +
    //    premultiplied white text onto the transparent canvas.
    if !label.trim().is_empty() {
        let text_w = (layout.text_right - layout.text_left).max(0) as usize;
        let text_h = (layout.text_bottom - layout.text_top).max(0) as usize;
        if let Some(coverage) = render_text_coverage(&label, layout.font_px, text_w, text_h) {
            let blurred = diag::blur_coverage_3x3(&coverage, text_w, text_h);
            let _ = diag::composite_text_and_shadow_premultiplied(
                &mut canvas,
                canvas_w,
                height as usize,
                layout.text_left,
                layout.text_top,
                text_w,
                text_h,
                &coverage,
                &blurred,
                layout.shadow_px,
                layout.shadow_px,
                DRAG_GHOST_SHADOW_ALPHA,
            );
        }
    }
    let (visible_px, center_argb) =
        diag::premultiplied_ghost_stats(&canvas, width, height, false);
    let magenta_px = diag::premultiplied_magenta_edge_pixels(&canvas);
    if visible_px == 0 {
        return None;
    }
    // 4) Store the top-down canvas into a positive-biHeight (bottom-up) DIB.
    let mem_dc = CreateCompatibleDC(null_mut());
    if mem_dc.is_null() {
        return None;
    }
    let mut head: BITMAPINFO = zeroed();
    head.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    head.bmiHeader.biWidth = width;
    let bi_height = height;
    head.bmiHeader.biHeight = bi_height;
    head.bmiHeader.biPlanes = 1;
    head.bmiHeader.biBitCount = 32;
    head.bmiHeader.biCompression = BI_RGB;
    let mut bits: *mut c_void = null_mut();
    let dib = CreateDIBSection(mem_dc, &head, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    if dib.is_null() || bits.is_null() {
        DeleteDC(mem_dc);
        return None;
    }
    let bottom_up = diag::topdown_to_bottomup_bgra(&canvas, width as usize, height as usize);
    std::ptr::copy_nonoverlapping(bottom_up.as_ptr(), bits as *mut u8, bottom_up.len());
    GdiFlush();
    DeleteDC(mem_dc);
    let offset = POINT {
        x: (width / 2).clamp(0, width - 1),
        y: (icon_px / 2).clamp(0, height - 1),
    };
    Some(GhostInfo {
        width,
        height,
        icon_px,
        bitmap: dib,
        offset,
        item,
        item_source,
        label_px: label.chars().count(),
        label,
        label_source,
        image_index,
        icon_size: (cx, cy),
        rect_wh,
        dpi,
        offset_source: "icon-center",
        bi_height,
        visible_px,
        center_argb,
        magenta_px,
        icon_source,
        alpha_mode: "premul",
    })
}

/// v2.10.17: shadow opacity (0–255) of the ghost label used by the
/// premultiplied text compositing.
const DRAG_GHOST_SHADOW_ALPHA: u8 = 140;

/// Renders the dragged icon onto solid black and solid white buffers at
/// `icon_px × icon_px`, preferring the list-view image-list icon and falling
/// back to the three-stage extraction when that entry is white paper.
unsafe fn render_ghost_icon_layers(
    block: u8,
    lv: HWND,
    himl: HIMAGELIST,
    item: i32,
    image_index: i32,
    icon_px: i32,
) -> Option<(Vec<u8>, Vec<u8>, &'static str)> {
    let (icon, source) = crate::native_zone::icon_fallback::item_hicon_with_fallback(
        block,
        lv,
        himl,
        item,
        image_index,
        icon_px,
    )?;
    let black = crate::native_zone::icon_fallback::render_icon_on_solid(
        icon,
        icon_px,
        diag::DRAG_GHOST_BG_BLACK_BGRA,
    );
    let white = crate::native_zone::icon_fallback::render_icon_on_solid(
        icon,
        icon_px,
        diag::DRAG_GHOST_BG_WHITE_BGRA,
    );
    if source == "image-list" {
        DestroyIcon(icon);
    }
    match (black, white) {
        (Some(black), Some(white)) => Some((black, white, source)),
        _ => None,
    }
}

/// v2.10.17: renders the white label text on a black top-down DIB with a
/// grayscale antialiased font and returns the per-pixel coverage (0–255).
unsafe fn render_text_coverage(
    label: &str,
    font_px: i32,
    text_w: usize,
    text_h: usize,
) -> Option<Vec<u8>> {
    if text_w == 0 || text_h == 0 {
        return None;
    }
    let face: Vec<u16> = "Microsoft YaHei UI"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let font = CreateFontW(
        -font_px,
        0,
        0,
        0,
        FW_SEMIBOLD as i32,
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        OUT_DEFAULT_PRECIS as u32,
        CLIP_DEFAULT_PRECIS as u32,
        ANTIALIASED_QUALITY as u32,
        0,
        face.as_ptr(),
    );
    if font.is_null() {
        return None;
    }
    let mem_dc = CreateCompatibleDC(null_mut());
    if mem_dc.is_null() {
        DeleteObject(font as HGDIOBJ);
        return None;
    }
    let mut head: BITMAPINFO = zeroed();
    head.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    head.bmiHeader.biWidth = text_w as i32;
    head.bmiHeader.biHeight = -(text_h as i32);
    head.bmiHeader.biPlanes = 1;
    head.bmiHeader.biBitCount = 32;
    head.bmiHeader.biCompression = BI_RGB;
    let mut bits: *mut c_void = null_mut();
    let dib = CreateDIBSection(mem_dc, &head, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    let coverage = if dib.is_null() || bits.is_null() {
        None
    } else {
        let byte_len = text_w * text_h * 4;
        std::ptr::write_bytes(bits as *mut u8, 0, byte_len);
        let old_bmp = SelectObject(mem_dc, dib as HGDIOBJ);
        let old_font = SelectObject(mem_dc, font as HGDIOBJ);
        let old_mode = SetBkMode(mem_dc, TRANSPARENT as i32);
        SetTextColor(mem_dc, 0x00ff_ffff);
        let mut wide_text: Vec<u16> = label.encode_utf16().collect();
        let flags = DT_CENTER | DT_WORDBREAK | DT_END_ELLIPSIS | DT_NOPREFIX;
        let mut rc = RECT {
            left: 0,
            top: 0,
            right: text_w as i32,
            bottom: text_h as i32,
        };
        DrawTextW(
            mem_dc,
            wide_text.as_mut_ptr(),
            wide_text.len() as i32,
            &mut rc,
            flags,
        );
        SetBkMode(mem_dc, old_mode);
        SelectObject(mem_dc, old_font);
        SelectObject(mem_dc, old_bmp);
        GdiFlush();
        let src = std::slice::from_raw_parts(bits as *const u8, byte_len);
        let cov: Vec<u8> = src
            .chunks_exact(4)
            .map(|px| px[0].max(px[1]).max(px[2]))
            .collect();
        Some(cov)
    };
    if !dib.is_null() {
        DeleteObject(dib as HGDIOBJ);
    }
    DeleteDC(mem_dc);
    DeleteObject(font as HGDIOBJ);
    coverage
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v21013_lvm_hittest_is_0x1012_not_getstringwidth() {
        // commctrl.h: LVM_HITTEST = LVM_FIRST (0x1000) + 18 = 0x1012 (4114);
        // 0x1011 is LVM_GETSTRINGWIDTHW, which always returned 0 → no hit.
        assert_eq!(LVM_HITTEST, 0x1012);
        assert_eq!(LVM_HITTEST, 4114);
        assert_ne!(LVM_HITTEST, 0x1011);
        assert_eq!(HIT_TEST_MSG_SENT, LVM_HITTEST);
        assert_eq!(HIT_TEST_MSG_EXPECTED, LVM_HITTEST);
        // The sibling selection/hit constants stay verified values.
        assert_eq!(LVM_GETITEMSTATE, 0x102C);
        assert_eq!(LVIS_SELECTED, 0x0002);
        assert_eq!(LVHT_ONITEM, 0x0000_000E);
        assert_eq!(diag::LVN_BEGINDRAG_CODE, -187);
    }

    #[test]
    fn v21014_drag_ghost_uses_dpi_square_magenta_key_and_drop_constants() {
        // 48 DIP × 150% = 72 px (real-machine measurement) — ghost edge.
        assert_eq!(diag::drag_ghost_target_px(Some((115, 72)), Some(72), 144), 72);
        assert_eq!(diag::drag_ghost_dpi_px(144), 72);
        // v2.10.17: crColorKey = CLR_NONE (0xFFFFFFFF) — 32bpp premultiplied
        // alpha, no magenta colour key.
        assert_eq!(diag::DRAG_IMAGE_COLOR_KEY, 0xffff_ffff);
        assert_eq!(diag::DRAG_IMAGE_COLOR_KEY & 0x00ff_ffff, 0x00ff_ffff);
        assert_eq!(DROPEFFECT_NONE_U32, 0);
        assert_eq!(LVM_SETITEMPOSITION, 0x100F);
        assert_eq!(LVM_GETITEMPOSITION, 0x1010);
        assert_eq!(LVM_GETITEMRECT, 0x100E);
        assert_eq!(LVM_GETNEXTITEM, 0x100C);
        assert_eq!(LVM_GETITEMCOUNT, 0x1004);
        assert_eq!(LVM_GETIMAGELIST, 0x1002);
        assert_eq!(LVM_GETITEMW, 0x104B);
        assert_eq!(CF_HDROP_U16, 15);
        // ShDragImage x64 layout: SIZE(8) + POINT(8) + HBITMAP(8) + DWORD(4)
        // + 4 padding = 32 bytes.
        assert_eq!(size_of::<ShDragImage>(), 32);
        assert_eq!(size_of::<StgMedium>(), 24);
        // ILD_TRANSPARENT is 0x0001 (not ILD_NORMAL 0).
        assert_eq!(diag::ILD_TRANSPARENT_STYLE, 0x0001);
    }

    #[test]
    fn v21016_drag_ghost_refresh_constants_and_log_escape() {
        // LVM_GETITEMTEXTW = LVM_FIRST (0x1000) + 115 = 0x1073 (4211).
        assert_eq!(LVM_GETITEMTEXTW, 0x1073);
        assert_eq!(LVM_GETITEMTEXTW, 4211);
        // LVNI_FOCUSED = 0x0001 (first fallback when no drag item is bound).
        assert_eq!(LVNI_FOCUSED, 0x0001);
        assert_eq!(LVM_GETNEXTITEM, 0x100C);
        // Log escaping keeps the single-line label readable: quotes → ', \ → /.
        assert_eq!(log_escape("A\"B\\C\r\nD"), "A'B/C  D");
        assert_eq!(log_escape("Aida64"), "Aida64");
    }

    #[test]
    fn v21015_drop_helper_clsid_iid_and_vtable_layout() {
        // CLSID_DragDropHelper 4657278A-411B-11D2-839A-00C04FD918D0,
        // IID_IDropTargetHelper 4657278B-411B-11D2-839A-00C04FD918D0.
        assert_eq!(CLSID_DRAG_DROP_HELPER.data1, 0x4657_278a);
        assert_eq!(IID_IDROP_TARGET_HELPER.data1, 0x4657_278b);
        assert_ne!(CLSID_DRAG_DROP_HELPER.data1, IID_IDROP_TARGET_HELPER.data1);
        for guid in [CLSID_DRAG_DROP_HELPER, IID_IDROP_TARGET_HELPER] {
            assert_eq!(guid.data2, 0x411b);
            assert_eq!(guid.data3, 0x11d2);
            assert_eq!(guid.data4, [0x83, 0x9a, 0x00, 0xc0, 0x4f, 0xd9, 0x18, 0xd0]);
        }
        // IUnknown (3) + DragEnter/DragLeave/DragOver/Drop/Show (5) = 8 slots.
        assert_eq!(
            size_of::<IDropTargetHelperVtbl>(),
            size_of::<usize>() * 8
        );
        // DragEnter slot is the 4th function pointer (after QI/AddRef/Release).
        assert_eq!(CLSCTX_INPROC_SERVER_U32, 1);
    }
}
