//! Windows host for the four native Shell folder zones (v2.10.0).
//!
//! Each block (2/3/4/5) gets a `LaiDeskLaNativeZoneHostV210` host window that
//! is embedded in Explorer's desktop `SHELLDLL_DefView` (same contract as the
//! owner-drawn boxes it replaces) and carries a real Shell folder view created
//! through `IShellFolder::CreateViewObject(IID_IShellView)` +
//! `IShellView::CreateViewWindow` with a minimal `IShellBrowser`.
//!
//! Ported from the verified proto.4/proto.5 prototype (`win.rs`,
//! `positions.rs`, `input.rs`, `diag.rs`) and extended to:
//! - multi-zone focus model with handover between blocks (proto.5 idempotent
//!   keep-alive, no disarm/re-arm on repeated clicks);
//! - keyboard target resolution (`DirectUIHWND` / `SysListView32`) and
//!   navigation-key focus redirect fixing the intermittent arrow-key loss;
//! - sub-partition switch with save-before-load and position restore;
//! - layered semi-transparent background (`WS_EX_LAYERED` +
//!   `SetLayeredWindowAttributes`, alpha from `zoneAlpha`, default 200,
//!   fallback to solid on failure);
//! - icon position save/restore keyed by normalized folder path with sentinel
//!   filtering (`%APPDATA%\LaiDeskLa\native-zone-positions.json`).

#![allow(non_snake_case)]
#![allow(clippy::missing_safety_doc)]

use std::collections::{BTreeMap, HashSet};
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows_sys::core::{BOOL, GUID};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, SetLastError, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, ClientToScreen, CreateSolidBrush, DeleteObject, EndPaint, FillRect, GetDC,
    GetPixel, GetSysColor, GetWindowDC, InvalidateRect, RedrawWindow, ReleaseDC, UpdateWindow,
    COLOR_DESKTOP, HGDIOBJ, PAINTSTRUCT, RDW_FRAME, RDW_INVALIDATE, RDW_UPDATENOW,
};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::Diagnostics::Debug::{ReadProcessMemory, WriteProcessMemory};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Memory::{
    VirtualAllocEx, VirtualFreeEx, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE,
};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
};
use windows_sys::Win32::System::Threading::{
    AttachThreadInput, GetCurrentProcessId, GetCurrentThreadId, OpenProcess, PROCESS_VM_OPERATION,
    PROCESS_VM_READ, PROCESS_VM_WRITE,
};
use windows_sys::Win32::UI::Controls::{
    ImageList_GetIcon, ImageList_GetIconSize, SetWindowTheme, HIMAGELIST, LVM_GETIMAGELIST,
    LVM_GETITEMSPACING, LVM_SETICONSPACING, LVSIL_NORMAL, ILD_TRANSPARENT,
};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetFocus, GetKeyState, SetFocus};
use windows_sys::Win32::UI::Shell::{
    DefSubclassProc, RemoveWindowSubclass, SHCreateItemFromParsingName, SetWindowSubclass,
    FOLDERSETTINGS, SHCONTF_FOLDERS, SHCONTF_NONFOLDERS, SHGDN_FORPARSING, SHGDN_INFOLDER,
    SVGIO_ALLVIEW, SVGIO_SELECTION, SVSI_POSITIONITEM, SVUIA_ACTIVATE_FOCUS,
    SVUIA_ACTIVATE_NOFOCUS,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, EnumChildWindows, EnumThreadWindows, EnumWindows,
    FindWindowExW, FindWindowW, GetAncestor, GetClassNameW, GetClientRect, GetForegroundWindow,
    GetGUIThreadInfo, GetMenuItemCount, GetMenuItemInfoW, GetSystemMetrics, GetWindowLongPtrW,
    GetWindowRect, GetWindowThreadProcessId, IsChild, IsWindow, IsWindowVisible, KillTimer,
    LoadCursorW, RegisterClassExW, RemoveMenu, SendMessageW, SetLayeredWindowAttributes, SetTimer,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, SystemParametersInfoW, GA_ROOT, GUITHREADINFO,
    GWL_EXSTYLE, GWL_STYLE, HMENU, IDC_ARROW, LWA_ALPHA, MA_NOACTIVATE, MENUITEMINFOW, MF_BYPOSITION,
    MSG, WM_TIMER,
    SM_CXSCREEN, SM_CYSCREEN, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNA, WM_CONTEXTMENU, WM_DESTROY, WM_DPICHANGED,
    WM_ERASEBKGND, WM_INITMENUPOPUP, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
    WM_MOUSEACTIVATE, WM_PAINT, WM_PARENTNOTIFY, WM_RBUTTONDOWN, WM_SETFOCUS, WM_SHOWWINDOW,
    WM_SIZE, WM_SYSCOLORCHANGE, WM_SYSKEYDOWN, WM_THEMECHANGED, WM_WINDOWPOSCHANGED, WNDCLASSEXW,
};

use crate::native_zone::diag::{self, ItemPoll, PollAction, PollOutcome};
use crate::native_zone::drag_drop;
use crate::native_zone::focus::{self, FocusModel, UiActivateState};
use crate::native_zone::positions::{self, RestoreItemReport, RestoreSummary, SavedPoint};
use crate::native_zone::selection_draw;
use crate::native_zone::shell_menu;
use crate::native_zone::switch::{self, SwitchDecision};

const S_OK: i32 = 0;
const S_FALSE: i32 = 0x0000_0001;
const E_NOTIMPL: i32 = 0x8000_4001u32 as i32;
const E_FAIL: i32 = 0x8000_4005u32 as i32;
const E_NOINTERFACE: i32 = 0x8000_4002u32 as i32;
const E_POINTER: i32 = 0x8000_4004u32 as i32;

const HOST_CLASS: &str = "LaiDeskLaNativeZoneHostV210";
const ITEM_POLL_TIMEOUT_MS: u64 = 30_000;
const SUBCLASS_UID_BASE: usize = 0x4E50;
/// v2.10.5: system popup-menu window class (`TrackPopupMenuEx` / Shell
/// `IContextMenu`) and the DWM attributes used to kill its light frame.
/// v2.10.6: the class check, border colour and frame-style stripping live in
/// `diag` (pure, unit-tested); a thread/procedure-level `SetWinEventHook`
/// catches `#32768` at `EVENT_OBJECT_CREATE`/`SHOW` instead of only when the
/// view already forwards `WM_CONTEXTMENU`/`WM_INITMENUPOPUP`.
const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
const DWMWA_USE_IMMERSIVE_DARK_MODE_LEGACY: u32 = 19;
const DWMWA_BORDER_COLOR: u32 = 34;
const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
const DWMW_CORNER_ROUND: i32 = 2;
const DWMW_CORNER_DO_NOT_ROUND: i32 = 1;
/// `SetWinEventHook` range and flags used to catch the system popup menu.
const EVENT_OBJECT_CREATE_EVENT: u32 = 0x8000;
const EVENT_OBJECT_SHOW_EVENT: u32 = 0x8002;
const WINEVENT_OUTOFCONTEXT: u32 = 0x0000;
/// Object id / child id of a top-level window (OBJID_WINDOW / CHILDID_SELF).
const OBJID_WINDOW: i32 = 0;
/// v2.10.5: how often the 1 s observer re-reads item positions and writes the
/// shared positions file when they changed since the last save. Keeps the
/// layout durable even when the process is killed without a clean exit.
const AUTOSAVE_INTERVAL_MS: u64 = 20_000;
#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmSetWindowAttribute(hwnd: HWND, attribute: u32, value: *const c_void, size: u32) -> i32;
}
#[link(name = "user32")]
unsafe extern "system" {
    fn SetWinEventHook(
        event_min: u32,
        event_max: u32,
        module: *mut c_void,
        proc: Option<unsafe extern "system" fn(*mut c_void, u32, HWND, i32, i32, u32, u32)>,
        process_id: u32,
        thread_id: u32,
        flags: u32,
    ) -> *mut c_void;
}
/// v2.10.2: bg-probe runs about 1.5 s after the zone view is ready, retries
/// every 500 ms while the host is not visible/sized/sampled yet (at most
/// `PROBE_MAX_ATTEMPTS` times) and always logs one `bg-probe` line per attempt.
const PROBE_DELAY_MS: u64 = 1500;
const PROBE_RETRY_MS: u64 = 500;
const PROBE_MAX_ATTEMPTS: u8 = 6;

// ---------------------------------------------------------------------------
// Raw COM declarations (windows-sys exposes Shell functions, not interfaces).
// ---------------------------------------------------------------------------

type Hr = i32;

#[repr(C)]
struct IUnknownVtbl {
    qi: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> Hr,
    addref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}

#[repr(C)]
struct IShellItemVtbl {
    qi: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> Hr,
    addref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    bind_to_handler: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *const GUID,
        *const GUID,
        *mut *mut c_void,
    ) -> Hr,
}

#[repr(C)]
struct IShellFolderVtbl {
    qi: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> Hr,
    addref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    pad_parse_display_name: *const c_void,
    enum_objects: unsafe extern "system" fn(*mut c_void, HWND, u32, *mut *mut c_void) -> Hr,
    pad_bind_to_object: *const c_void,
    pad_bind_to_storage: *const c_void,
    pad_compare_ids: *const c_void,
    create_view_object:
        unsafe extern "system" fn(*mut c_void, HWND, *const GUID, *mut *mut c_void) -> Hr,
    pad_get_attributes_of: *const c_void,
    pad_get_ui_object_of: *const c_void,
    get_display_name_of:
        unsafe extern "system" fn(*mut c_void, *const c_void, u32, *mut Strret) -> Hr,
}

/// `STRRET` (`shobjidl_core.h`, pack 8): 528 bytes on x64 — `uType` (4) +
/// padding (4) + the 520-byte union (`LPWSTR pOleStr` 8 / `UINT uOffset` 4 /
/// `WCHAR cStr[260]` 520). v2.10.5: the buffer was 272 bytes through v2.10.4,
/// 256 bytes too small for `STRRET_CSTR`: a Shell folder returning the inline
/// `cStr` variant overwrote the stack during the save sweep (the process died
/// mid `save_all`, leaving only the first block's entry on disk).
#[repr(C)]
struct Strret {
    u_type: u32,
    _pad: u32,
    data: [usize; 65],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct PropKey {
    fmtid: GUID,
    pid: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SortColumn {
    propkey: PropKey,
    direction: i32,
}

#[repr(C)]
struct IEnumIDListVtbl {
    qi: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> Hr,
    addref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    next: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void, *mut u32) -> Hr,
    pad_skip: *const c_void,
    pad_reset: *const c_void,
    pad_clone: *const c_void,
}

#[repr(C)]
struct IShellViewVtbl {
    qi: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> Hr,
    addref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    get_window: unsafe extern "system" fn(*mut c_void, *mut HWND) -> Hr,
    pad_context_sensitive_help: *const c_void,
    translate_accelerator: unsafe extern "system" fn(*mut c_void, *mut MSG) -> Hr,
    pad_enable_modeless: *const c_void,
    ui_activate: unsafe extern "system" fn(*mut c_void, u32) -> Hr,
    refresh: unsafe extern "system" fn(*mut c_void) -> Hr,
    create_view_window: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *const FOLDERSETTINGS,
        *mut c_void,
        *mut RECT,
        *mut HWND,
    ) -> Hr,
    destroy_view_window: unsafe extern "system" fn(*mut c_void) -> Hr,
    pad_get_current_info: *const c_void,
    pad_add_property_sheet_pages: *const c_void,
    pad_save_view_state: *const c_void,
    pad_select_item: *const c_void,
    pad_get_item_object: *const c_void,
}

#[repr(C)]
struct IFolderView2Vtbl {
    qi: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> Hr,
    addref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    get_current_view_mode: unsafe extern "system" fn(*mut c_void, *mut u32) -> Hr,
    set_current_view_mode: unsafe extern "system" fn(*mut c_void, u32) -> Hr,
    get_folder: *const c_void,
    item: unsafe extern "system" fn(*mut c_void, i32, *mut *mut c_void) -> Hr,
    item_count: unsafe extern "system" fn(*mut c_void, u32, *mut i32) -> Hr,
    items: unsafe extern "system" fn(*mut c_void, u32, *const GUID, *mut *mut c_void) -> Hr,
    get_selection_marked_item: *const c_void,
    get_focused_item: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hr,
    get_item_position: unsafe extern "system" fn(*mut c_void, *const c_void, *mut POINT) -> Hr,
    get_spacing: unsafe extern "system" fn(*mut c_void, *mut POINT) -> Hr,
    get_default_spacing: *const c_void,
    get_auto_arrange: *const c_void,
    select_item: *const c_void,
    select_and_position_items:
        unsafe extern "system" fn(*mut c_void, u32, *const *const c_void, *const POINT, u32) -> Hr,
    set_group_by: *const c_void,
    get_group_by: *const c_void,
    set_view_property: *const c_void,
    get_view_property: *const c_void,
    set_tile_view_properties: *const c_void,
    set_extended_tile_view_properties: *const c_void,
    set_text: *const c_void,
    set_current_folder_flags: unsafe extern "system" fn(*mut c_void, u32, u32) -> Hr,
    get_current_folder_flags: unsafe extern "system" fn(*mut c_void, *mut u32) -> Hr,
    get_sort_column_count: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hr,
    set_sort_columns: *const c_void,
    get_sort_columns: unsafe extern "system" fn(*mut c_void, *mut SortColumn, i32) -> Hr,
    get_item: *const c_void,
    get_visible_item: *const c_void,
    get_selected_item: *const c_void,
    get_selection: *const c_void,
    get_selection_state: *const c_void,
    invoke_verb_on_selection: *const c_void,
    set_view_mode_and_icon_size: unsafe extern "system" fn(*mut c_void, i32, i32) -> Hr,
    get_view_mode_and_icon_size: unsafe extern "system" fn(*mut c_void, *mut i32, *mut i32) -> Hr,
    set_group_subset_count: *const c_void,
    get_group_subset_count: *const c_void,
    set_redraw: unsafe extern "system" fn(*mut c_void, BOOL) -> Hr,
    is_move_in_same_folder: *const c_void,
    do_rename: *const c_void,
}

#[repr(C)]
struct IShellBrowserVtbl {
    qi: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> Hr,
    addref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    get_window: unsafe extern "system" fn(*mut c_void, *mut HWND) -> Hr,
    context_sensitive_help: unsafe extern "system" fn(*mut c_void, BOOL) -> Hr,
    insert_menus_sb: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void) -> Hr,
    set_menu_sb: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void, HWND) -> Hr,
    remove_menus_sb: unsafe extern "system" fn(*mut c_void, *mut c_void) -> Hr,
    set_status_text_sb: unsafe extern "system" fn(*mut c_void, *const u16) -> Hr,
    enable_modeless_sb: unsafe extern "system" fn(*mut c_void, BOOL) -> Hr,
    translate_accelerator_sb: unsafe extern "system" fn(*mut c_void, *mut MSG, u16) -> Hr,
    browse_object: unsafe extern "system" fn(*mut c_void, *const c_void, u32) -> Hr,
    get_view_state_stream: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> Hr,
    get_control_window: unsafe extern "system" fn(*mut c_void, u32, *mut HWND) -> Hr,
    send_control_msg:
        unsafe extern "system" fn(*mut c_void, u32, u32, WPARAM, LPARAM, *mut LRESULT) -> Hr,
    query_active_shell_view: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hr,
    on_view_window_active: unsafe extern "system" fn(*mut c_void, *mut c_void) -> Hr,
    set_toolbar_items: unsafe extern "system" fn(*mut c_void, *mut c_void, u32, u32) -> Hr,
}

#[repr(C)]
struct BrowserObj {
    vtbl: *const IShellBrowserVtbl,
    refcount: i32,
    host_hwnd: HWND,
    active_view: *mut c_void,
}

static BROWSER_VTBL: IShellBrowserVtbl = IShellBrowserVtbl {
    qi: browser_qi,
    addref: browser_addref,
    release: browser_release,
    get_window: browser_get_window,
    context_sensitive_help: browser_context_sensitive_help,
    insert_menus_sb: browser_insert_menus_sb,
    set_menu_sb: browser_set_menu_sb,
    remove_menus_sb: browser_remove_menus_sb,
    set_status_text_sb: browser_set_status_text_sb,
    enable_modeless_sb: browser_enable_modeless_sb,
    translate_accelerator_sb: browser_translate_accelerator_sb,
    browse_object: browser_browse_object,
    get_view_state_stream: browser_get_view_state_stream,
    get_control_window: browser_get_control_window,
    send_control_msg: browser_send_control_msg,
    query_active_shell_view: browser_query_active_shell_view,
    on_view_window_active: browser_on_view_window_active,
    set_toolbar_items: browser_set_toolbar_items,
};

const IID_IOLEWINDOW: GUID = GUID {
    data1: 0x0000_0114,
    data2: 0,
    data3: 0,
    data4: [0xc0, 0, 0, 0, 0, 0, 0, 0x46],
};
const IID_ISHELLVIEW: GUID = GUID {
    data1: 0x0002_14e3,
    data2: 0,
    data3: 0,
    data4: [0xc0, 0, 0, 0, 0, 0, 0, 0x46],
};
const IID_ISHELLBROWSER: GUID = GUID {
    data1: 0x0002_14e2,
    data2: 0,
    data3: 0,
    data4: [0xc0, 0, 0, 0, 0, 0, 0, 0x46],
};
const IID_ISHELLFOLDER: GUID = GUID {
    data1: 0x0002_14e6,
    data2: 0,
    data3: 0,
    data4: [0xc0, 0, 0, 0, 0, 0, 0, 0x46],
};
const IID_ISHELLITEM: GUID = GUID {
    data1: 0x4382_6d1e,
    data2: 0xe718,
    data3: 0x42ee,
    data4: [0xbc, 0x55, 0xa1, 0xe2, 0x61, 0xc3, 0x7b, 0xfe],
};
const IID_IFOLDERVIEW2: GUID = GUID {
    data1: 0x1af3_a467,
    data2: 0x214f,
    data3: 0x4298,
    data4: [0x90, 0x8e, 0x06, 0xb0, 0x3e, 0x0b, 0x39, 0xf9],
};
const BHID_SFOBJECT: GUID = GUID {
    data1: 0x3981_e224,
    data2: 0xf559,
    data3: 0x11d3,
    data4: [0x8e, 0x3a, 0x00, 0xc0, 0x4f, 0x68, 0x37, 0xd5],
};
const IID_IENUMIDLIST: GUID = GUID {
    data1: 0x0002_14f2,
    data2: 0,
    data3: 0,
    data4: [0xc0, 0, 0, 0, 0, 0, 0, 0x46],
};

fn guid_eq(a: &GUID, b: &GUID) -> bool {
    a.data1 == b.data1 && a.data2 == b.data2 && a.data3 == b.data3 && a.data4 == b.data4
}

unsafe extern "system" fn browser_qi(
    this: *mut c_void,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> Hr {
    if riid.is_null() || ppv.is_null() {
        return E_POINTER;
    }
    let iid = &*riid;
    if guid_eq(iid, &IID_IOLEWINDOW)
        || guid_eq(iid, &IID_ISHELLBROWSER)
        || iid.data1 == 0
            && iid.data2 == 0
            && iid.data3 == 0
            && iid.data4 == [0xc0, 0, 0, 0, 0, 0, 0, 0x46]
    {
        *ppv = this;
        browser_addref(this);
        S_OK
    } else {
        *ppv = null_mut();
        E_NOINTERFACE
    }
}

unsafe extern "system" fn browser_addref(this: *mut c_void) -> u32 {
    let obj = &mut *(this as *mut BrowserObj);
    obj.refcount = obj.refcount.saturating_add(1);
    obj.refcount as u32
}

unsafe extern "system" fn browser_release(this: *mut c_void) -> u32 {
    let obj = &mut *(this as *mut BrowserObj);
    obj.refcount = obj.refcount.saturating_sub(1);
    if obj.refcount <= 0 {
        // Release the AddRef this browser holds on the active view before
        // freeing the browser object (IShellBrowser::QueryActiveShellView).
        let active_view = obj.active_view;
        drop(Box::from_raw(this as *mut BrowserObj));
        if !active_view.is_null() {
            com_release(active_view);
        }
        0
    } else {
        obj.refcount as u32
    }
}

unsafe extern "system" fn browser_get_window(this: *mut c_void, phwnd: *mut HWND) -> Hr {
    if phwnd.is_null() {
        return E_POINTER;
    }
    let obj = &*(this as *const BrowserObj);
    *phwnd = obj.host_hwnd;
    S_OK
}

unsafe extern "system" fn browser_context_sensitive_help(_this: *mut c_void, _enter: BOOL) -> Hr {
    E_NOTIMPL
}

unsafe extern "system" fn browser_insert_menus_sb(
    _this: *mut c_void,
    _hmenu: *mut c_void,
    _widths: *mut c_void,
) -> Hr {
    S_OK
}

unsafe extern "system" fn browser_set_menu_sb(
    _this: *mut c_void,
    _hmenu: *mut c_void,
    _holemenu: *mut c_void,
    _active: HWND,
) -> Hr {
    S_OK
}

unsafe extern "system" fn browser_remove_menus_sb(_this: *mut c_void, _hmenu: *mut c_void) -> Hr {
    S_OK
}

unsafe extern "system" fn browser_set_status_text_sb(_this: *mut c_void, _text: *const u16) -> Hr {
    S_OK
}

unsafe extern "system" fn browser_enable_modeless_sb(_this: *mut c_void, _enable: BOOL) -> Hr {
    S_OK
}

unsafe extern "system" fn browser_translate_accelerator_sb(
    _this: *mut c_void,
    _msg: *mut MSG,
    _id: u16,
) -> Hr {
    S_FALSE
}

unsafe extern "system" fn browser_browse_object(
    _this: *mut c_void,
    _pidl: *const c_void,
    _flags: u32,
) -> Hr {
    E_NOTIMPL
}

unsafe extern "system" fn browser_get_view_state_stream(
    _this: *mut c_void,
    _mode: u32,
    ppstrm: *mut *mut c_void,
) -> Hr {
    if !ppstrm.is_null() {
        *ppstrm = null_mut();
    }
    E_NOTIMPL
}

unsafe extern "system" fn browser_get_control_window(
    _this: *mut c_void,
    _id: u32,
    phwnd: *mut HWND,
) -> Hr {
    if !phwnd.is_null() {
        *phwnd = null_mut();
    }
    E_FAIL
}

unsafe extern "system" fn browser_send_control_msg(
    _this: *mut c_void,
    _id: u32,
    _msg: u32,
    _wparam: WPARAM,
    _lparam: LPARAM,
    pret: *mut LRESULT,
) -> Hr {
    if !pret.is_null() {
        *pret = 0;
    }
    S_OK
}

unsafe extern "system" fn browser_query_active_shell_view(
    this: *mut c_void,
    ppshv: *mut *mut c_void,
) -> Hr {
    if ppshv.is_null() {
        return E_POINTER;
    }
    let obj = &*(this as *const BrowserObj);
    if obj.active_view.is_null() {
        *ppshv = null_mut();
        return E_FAIL;
    }
    let vtbl = *(obj.active_view as *const *const IUnknownVtbl);
    ((*vtbl).addref)(obj.active_view);
    *ppshv = obj.active_view;
    S_OK
}

unsafe extern "system" fn browser_on_view_window_active(
    _this: *mut c_void,
    _pshv: *mut c_void,
) -> Hr {
    S_OK
}

unsafe extern "system" fn browser_set_toolbar_items(
    _this: *mut c_void,
    _buttons: *mut c_void,
    _count: u32,
    _flags: u32,
) -> Hr {
    S_OK
}

// ---------------------------------------------------------------------------
// Runtime state and logging.
// ---------------------------------------------------------------------------

static LOGGER: OnceLock<fn(&str)> = OnceLock::new();
static START: OnceLock<Instant> = OnceLock::new();
static MANAGER: OnceLock<Mutex<Manager>> = OnceLock::new();

fn manager() -> &'static Mutex<Manager> {
    MANAGER.get_or_init(|| {
        Mutex::new(Manager {
            zones: BTreeMap::new(),
            focus: FocusModel::default(),
            positions_path: positions::default_positions_path(
                std::env::var("APPDATA").ok().as_deref(),
                std::env::var("USERPROFILE").ok().as_deref(),
                std::env::var("HOME").ok().as_deref(),
            ),
            alpha: crate::native_zone::ZONE_ALPHA_DEFAULT,
            color: 0x0028_2c25,
            theme_color: 0x0028_2c25,
            theme_dark: true,
            desktop_color: None,
            desktop_color_source: "unset",
            preferred_mode_ok: false,
            preferred_mode: 0,
            refresh_policy_ok: false,
            desktop_lv_exstyle: 0,
            desktop_lv_style: 0,
            desktop_shadow_on: false,
            desktop_transparent_bkgnd: false,
            spi_listview_shadow: false,
            reg_listview_shadow: None,
            want_lv_shadow: false,
            class_registered: false,
            last_foreground: null_mut(),
            last_overflow: BTreeMap::new(),
            next_tick_ms: 0,
            next_autosave_ms: 0,
            restore_summary_done: false,
        })
    })
}

pub(crate) fn log(msg: &str) {
    if let Some(logger) = LOGGER.get() {
        logger(&format!("native-zone: {msg}"));
    }
}

fn now_ms() -> u64 {
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

struct Manager {
    zones: BTreeMap<u8, Zone>,
    focus: FocusModel,
    positions_path: PathBuf,
    alpha: u8,
    /// Resolved host fill colour (real desktop base colour when known).
    color: u32,
    /// App palette fallback colour (used when the desktop colour is unknown).
    theme_color: u32,
    theme_dark: bool,
    /// Real desktop base colour (COLORREF) and where it came from.
    desktop_color: Option<u32>,
    desktop_color_source: &'static str,
    /// v2.10.2 process-level uxtheme dark policy: ordinal 135
    /// `SetPreferredAppMode` accepted, the mode passed (2 ForceDark / 1
    /// AllowDark) and ordinal 104 `RefreshImmersiveColorPolicyState` ran.
    preferred_mode_ok: bool,
    preferred_mode: i32,
    refresh_policy_ok: bool,
    /// v2.10.3: real desktop list-view extended style (`LVM_GETEXTENDEDLISTVIEWSTYLE`),
    /// its shadow-text / transparent-background bits, the system shadow queries
    /// and the resulting decision for the zone list views.
    desktop_lv_exstyle: u32,
    /// v2.10.7: real desktop list-view window style (`GWL_STYLE`), used to
    /// compare `LVS_SHOWSELALWAYS` between the desktop and the zone views.
    desktop_lv_style: u32,
    desktop_shadow_on: bool,
    desktop_transparent_bkgnd: bool,
    spi_listview_shadow: bool,
    reg_listview_shadow: Option<bool>,
    want_lv_shadow: bool,
    class_registered: bool,
    last_foreground: HWND,
    last_overflow: BTreeMap<u8, i32>,
    next_tick_ms: u64,
    /// v2.10.5: next due time of the dirty-check position autosave.
    next_autosave_ms: u64,
    /// v2.10.6: set once the `pos-restore-all` verification line was logged.
    restore_summary_done: bool,
}

/// Measurements read from the real desktop (v2.10.1) used to align the
/// native Shell views with it: icon spacing, icon edge and DPI.
#[derive(Clone, Copy, Debug, Default)]
struct DesktopViewMetrics {
    /// Spacing in pixels on the desktop's monitor, plus where it came from.
    spacing_px: Option<(i32, i32)>,
    spacing_source: &'static str,
    /// `IconSpacing` / `IconVerticalSpacing` converted from WindowMetrics
    /// twips (fallback / cross-check).
    window_metrics_px: (Option<i32>, Option<i32>),
    /// Desktop icon edge in pixels (`LVM_GETIMAGELIST` normal image list).
    icon_px: Option<i32>,
    /// Logical (100% DPI) icon size requested from the view: from the image
    /// list, else the Explorer Bags\1\Desktop `IconSize`, else None (the
    /// caller then uses the 48 DIP default). `icon_source` names the origin.
    icon_size_dip: Option<i32>,
    icon_source: &'static str,
    dpi: u32,
    /// Which desktop window tree supplied the list view handle.
    listview_source: &'static str,
    /// v2.10.3: real desktop list-view extended style and shadow decision
    /// inputs (`LVM_GETEXTENDEDLISTVIEWSTYLE`, `SystemParametersInfoW` and
    /// `HKCU\...\Explorer\Advanced\ListviewShadow`).
    lv_exstyle: Option<u32>,
    /// v2.10.7: real desktop list-view window style (`GWL_STYLE`, incl.
    /// `LVS_SHOWSELALWAYS`), read with `GetWindowLongPtrW` cross-process.
    lv_style: Option<u32>,
    shadow_on: bool,
    transparent_bkgnd: bool,
    spi_shadow: bool,
    reg_shadow: Option<bool>,
}

struct Zone {
    block: u8,
    host: HWND,
    view: HWND,
    key_target: HWND,
    shell_view: *mut c_void,
    folder_view2: *mut c_void,
    shell_folder: *mut c_void,
    shell_item: *mut c_void,
    browser: *mut c_void,
    path: PathBuf,
    folder_key: String,
    folder_display: String,
    item_count: i32,
    item_poll: ItemPoll,
    restore_done: bool,
    locked: bool,
    alpha: u8,
    layered_active: bool,
    attached: bool,
    last_selection_count: i32,
    last_view_state: String,
    dpi: u32,
    /// Last logged view chrome state (dedupes the 1 s observer's log line).
    last_chrome_state: String,
    /// Last logged view theme state (dedupes theme change logs).
    last_theme_state: String,
    /// One-shot on-screen background probe time (0 = not scheduled yet /
    /// finished). `probe_done` flips once a real `bg-probe` verdict was logged
    /// (or the retry budget ran out); `probe_attempts` counts every attempt.
    probe_due_ms: u64,
    probe_done: bool,
    probe_attempts: u8,
    /// Last logged list-view colour state (dedupes the 1 s observer's log).
    last_lv_color_state: String,
    /// v2.10.3: last logged list-view shadow state (dedupes the 1 s observer).
    last_lv_shadow_state: String,
    /// v2.10.3: horizontal offset (px) of `view` inside the host client area
    /// that aligns the zone grid columns with the real desktop grid.
    grid_offset_x: i32,
    /// True once the grid origin measured aligned (or cannot/should not move).
    grid_align_stable: bool,
    /// Number of live view moves made for the grid origin (capped at
    /// `diag::GRID_ALIGN_MAX_ATTEMPTS`, never loops).
    grid_align_attempts: u8,
    /// Last logged `grid-align` state (dedupes the 1 s observer).
    last_grid_state: String,
    /// 0 = primary dark theme names (DarkMode_ItemsView for the items view),
    /// 1 = alternate retry (DarkMode_Explorer everywhere, set by a still-light
    /// probe result).
    theme_variant: u8,
    /// v2.10.5: signature of the last positions successfully written for this
    /// zone (folder key + sorted item name→x,y). The 20 s autosave writes the
    /// shared positions file only for zones whose signature differs.
    last_saved_sig: String,
    /// v2.10.6: last logged list-view selection style (`LVS_SHOWSELALWAYS`
    /// cleared / left alone) for this zone.
    last_sel_style_state: String,
    /// v2.10.6: compact `matched/total` result of this zone's position restore,
    /// aggregated into one `pos-restore-all` line once all zones are up.
    restore_report: String,
    /// v2.10.10: last logged `subzone-polish` state (dedupes the 1 s observer).
    last_polish_state: String,
}

impl Zone {
    fn new(block: u8, host: HWND, alpha: u8, layered_active: bool, dpi: u32) -> Self {
        Self {
            block,
            host,
            view: null_mut(),
            key_target: null_mut(),
            shell_view: null_mut(),
            folder_view2: null_mut(),
            shell_folder: null_mut(),
            shell_item: null_mut(),
            browser: null_mut(),
            path: PathBuf::new(),
            folder_key: String::new(),
            folder_display: String::new(),
            item_count: -1,
            item_poll: ItemPoll::new(0, 0, 0),
            restore_done: false,
            locked: false,
            alpha,
            layered_active,
            attached: false,
            last_selection_count: -1,
            last_view_state: String::new(),
            dpi,
            last_chrome_state: String::new(),
            last_theme_state: String::new(),
            probe_due_ms: 0,
            probe_done: false,
            probe_attempts: 0,
            last_lv_color_state: String::new(),
            last_lv_shadow_state: String::new(),
            grid_offset_x: 0,
            grid_align_stable: false,
            grid_align_attempts: 0,
            last_grid_state: String::new(),
            theme_variant: 0,
            last_saved_sig: String::new(),
            last_sel_style_state: String::new(),
            restore_report: String::new(),
            last_polish_state: String::new(),
        }
    }
}

unsafe impl Send for Zone {}
unsafe impl Send for Manager {}

unsafe fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn class_name_of(hwnd: HWND) -> String {
    if hwnd.is_null() {
        return "<null>".to_owned();
    }
    let mut buffer = [0u16; 256];
    let len = GetClassNameW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32);
    if len <= 0 {
        return "<unknown>".to_owned();
    }
    String::from_utf16_lossy(&buffer[..len as usize])
}

unsafe fn com_qi(ptr: *mut c_void, iid: &GUID, out: &mut *mut c_void) -> Hr {
    let vtbl = *(ptr as *const *const IUnknownVtbl);
    ((*vtbl).qi)(ptr, iid, out as *mut *mut c_void)
}

unsafe fn com_release(ptr: *mut c_void) -> u32 {
    if ptr.is_null() {
        return 0;
    }
    let vtbl = *(ptr as *const *const IUnknownVtbl);
    ((*vtbl).release)(ptr)
}

fn last_error_desc() -> String {
    diag::describe_last_error(unsafe { GetLastError() })
}

/// Returns the current (or last) key focus target inside a zone's view
/// subtree: the visible `DirectUIHWND` / `SysListView32` child, else the view
/// window itself.
unsafe fn resolve_key_target(view_hwnd: HWND) -> HWND {
    if view_hwnd.is_null() || IsWindow(view_hwnd) == 0 {
        return null_mut();
    }
    let view_class = class_name_of(view_hwnd);
    if view_class == "DirectUIHWND" || view_class == "SysListView32" {
        return view_hwnd;
    }
    struct Collect {
        items: Vec<(HWND, String, bool)>,
    }
    unsafe extern "system" fn callback(child: HWND, lparam: LPARAM) -> BOOL {
        let collect = &mut *(lparam as *mut Collect);
        collect
            .items
            .push((child, class_name_of(child), IsWindowVisible(child) != 0));
        1
    }
    let mut collect = Collect { items: Vec::new() };
    EnumChildWindows(
        view_hwnd,
        Some(callback),
        &mut collect as *mut Collect as LPARAM,
    );
    let candidates: Vec<(String, bool)> = collect
        .items
        .iter()
        .map(|(_, class, visible)| (class.clone(), *visible))
        .collect();
    match focus::choose_keyboard_target(&candidates) {
        Some(index) => collect.items[index].0,
        None => view_hwnd,
    }
}

/// True when `hwnd` is `view_hwnd` itself or one of its descendants.
unsafe fn hwnd_in_view_subtree(view_hwnd: HWND, hwnd: HWND) -> bool {
    !hwnd.is_null() && !view_hwnd.is_null() && (hwnd == view_hwnd || IsChild(view_hwnd, hwnd) != 0)
}

unsafe fn key_is_down(vk: u32) -> bool {
    (GetKeyState(vk as i32) as u16 & 0x8000) != 0
}

unsafe fn focus_snapshot_fields() -> String {
    let my_focus = GetFocus();
    let fg = GetForegroundWindow();
    let fg_thread = if fg.is_null() {
        0
    } else {
        GetWindowThreadProcessId(fg, null_mut())
    };
    let mut gui_focus: HWND = null_mut();
    let mut gui_flags: u32 = 0;
    if fg_thread != 0 {
        let mut info: GUITHREADINFO = zeroed();
        info.cbSize = size_of::<GUITHREADINFO>() as u32;
        if GetGUIThreadInfo(fg_thread, &mut info) != 0 {
            gui_focus = info.hwndFocus;
            gui_flags = info.flags;
        }
    }
    format!(
        "fg=0x{:x} fg_class={} fg_thread={fg_thread} focused_hwnd=0x{:x} focused_class={} gui_focus=0x{:x} gui_focus_class={} gui_flags=0x{gui_flags:x}",
        fg as usize,
        class_name_of(fg),
        my_focus as usize,
        class_name_of(my_focus),
        gui_focus as usize,
        class_name_of(gui_focus)
    )
}

/// True when `hwnd` is a zone frame window (any zone host, outer view frame,
/// or a descendant of a zone host that is not the active view's keyboard
/// target subtree) — i.e. it belongs to our process but is not another
/// own-process UI surface that should keep the keyboard.
unsafe fn is_zone_frame_window(hwnd: HWND) -> bool {
    if hwnd.is_null() {
        return false;
    }
    let frames: Vec<(HWND, HWND)> = {
        let m = manager().lock().unwrap();
        m.zones
            .values()
            .map(|zone| (zone.host, zone.view))
            .collect()
    };
    frames.iter().any(|(host, view)| {
        !host.is_null() && (hwnd == *host || hwnd == *view || IsChild(*host, hwnd) != 0)
    })
}

unsafe fn menu_in_mode_for_threads(threads: &[u32]) -> bool {
    for tid in threads.iter().copied().filter(|tid| *tid != 0) {
        let mut info: GUITHREADINFO = zeroed();
        info.cbSize = size_of::<GUITHREADINFO>() as u32;
        if GetGUIThreadInfo(tid, &mut info) != 0 && focus::gui_flags_in_menu(info.flags) {
            return true;
        }
    }
    false
}

// ---------------------------------------------------------------------------
// Shell view helpers.
// ---------------------------------------------------------------------------

unsafe fn query_item_count(fv: *mut c_void) -> (Hr, i32) {
    if fv.is_null() {
        return (E_FAIL, -1);
    }
    let vtbl = *(fv as *const *const IFolderView2Vtbl);
    let mut count: i32 = -1;
    let hr = ((*vtbl).item_count)(fv, SVGIO_ALLVIEW as u32, &mut count);
    if hr < 0 {
        (hr, -1)
    } else {
        (hr, count)
    }
}

unsafe fn query_folder_flags(fv: *mut c_void) -> (Hr, u32) {
    if fv.is_null() {
        return (E_FAIL, 0);
    }
    let vtbl = *(fv as *const *const IFolderView2Vtbl);
    let mut flags: u32 = 0;
    let hr = ((*vtbl).get_current_folder_flags)(fv, &mut flags);
    (hr, flags)
}

/// Re-asserts the zone folder flags on a live view: `FWF_AUTOARRANGE` clear,
/// `FWF_NOHEADERINALLVIEWS` + `FWF_NOCOLUMNHEADER` set (v2.10.1). Every other
/// folder flag is left untouched.
unsafe fn ensure_zone_folder_flags(fv: *mut c_void) -> Hr {
    if fv.is_null() {
        return E_FAIL;
    }
    let vtbl = *(fv as *const *const IFolderView2Vtbl);
    let (mask, value) = diag::folder_flags_enforcement();
    ((*vtbl).set_current_folder_flags)(fv, mask, value)
}

unsafe fn view_state_fields(fv: *mut c_void) -> String {
    if fv.is_null() {
        return "view=null".to_owned();
    }
    let vtbl = *(fv as *const *const IFolderView2Vtbl);
    let mut mode: u32 = 0;
    let hr_mode = ((*vtbl).get_current_view_mode)(fv, &mut mode);
    let mut vm_mode: i32 = 0;
    let mut icon_size: i32 = 0;
    let hr_vm = ((*vtbl).get_view_mode_and_icon_size)(fv, &mut vm_mode, &mut icon_size);
    let mut spacing = POINT { x: 0, y: 0 };
    let hr_sp = ((*vtbl).get_spacing)(fv, &mut spacing);
    let (hr_flags, flags) = query_folder_flags(fv);
    format!(
        "mode={}({}) hr_mode=0x{:08x} icon_size={} view_mode_icon_hr=0x{:08x} spacing=({},{}) spacing_hr=0x{:08x} folder_flags=0x{:08x} folder_flags_hr=0x{:08x} auto-arrange={} snap-to-grid={} no-header={} no-column-header={}",
        diag::view_mode_name(mode as i32),
        mode,
        hr_mode as u32,
        icon_size,
        hr_vm as u32,
        spacing.x,
        spacing.y,
        hr_sp as u32,
        flags,
        hr_flags as u32,
        diag::has_auto_arrange(flags) as u8,
        diag::has_snap_to_grid(flags) as u8,
        diag::has_no_header(flags) as u8,
        diag::has_no_column_header(flags) as u8
    )
}

// ---------------------------------------------------------------------------
// v2.10.1 desktop alignment: real-desktop colour/spacing/icon metrics, dark
// view theme, hidden headers and stripped scroll bars / client edges.
// ---------------------------------------------------------------------------

/// `view` and every descendant window with its class name (root first).
unsafe fn view_window_tree(view: HWND) -> Vec<(HWND, String)> {
    let mut targets: Vec<(HWND, String)> = vec![(view, class_name_of(view))];
    if view.is_null() || IsWindow(view) == 0 {
        return targets;
    }
    unsafe extern "system" fn callback(child: HWND, lparam: LPARAM) -> BOOL {
        let targets = &mut *(lparam as *mut Vec<(HWND, String)>);
        targets.push((child, class_name_of(child)));
        1
    }
    EnumChildWindows(
        view,
        Some(callback),
        &mut targets as *mut Vec<(HWND, String)> as LPARAM,
    );
    targets
}

/// Desktop list view under `parent` (`SHELLDLL_DefView` → `SysListView32`).
unsafe fn desktop_list_view_under(parent: HWND) -> HWND {
    let def_view_name = wide("SHELLDLL_DefView");
    let list_view_name = wide("SysListView32");
    let def_view = FindWindowExW(parent, null_mut(), def_view_name.as_ptr(), null());
    if def_view.is_null() {
        return null_mut();
    }
    FindWindowExW(def_view, null_mut(), list_view_name.as_ptr(), null())
}

/// Locates the real desktop icon list view: `Progman → SHELLDLL_DefView →
/// SysListView32`, else any top-level `WorkerW` holding that pair.
unsafe fn find_desktop_list_view() -> (HWND, &'static str) {
    let progman_name = wide("Progman");
    let progman = FindWindowW(progman_name.as_ptr(), null());
    if !progman.is_null() {
        let lv = desktop_list_view_under(progman);
        if !lv.is_null() {
            return (lv, "progman");
        }
    }
    struct Search {
        found: HWND,
    }
    unsafe extern "system" fn callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let search = &mut *(lparam as *mut Search);
        if search.found.is_null() && class_name_of(hwnd).eq_ignore_ascii_case("WorkerW") {
            let lv = desktop_list_view_under(hwnd);
            if !lv.is_null() {
                search.found = lv;
                return 0;
            }
        }
        1
    }
    let mut search = Search { found: null_mut() };
    EnumWindows(Some(callback), &mut search as *mut Search as LPARAM);
    (
        search.found,
        if search.found.is_null() {
            "none"
        } else {
            "workerw"
        },
    )
}

/// Reads `IconSpacing` / `IconVerticalSpacing` (twips) from
/// `HKCU\Control Panel\Desktop\WindowMetrics`.
unsafe fn read_window_metrics_twips() -> (Option<i32>, Option<i32>) {
    let subkey = wide(r"Control Panel\Desktop\WindowMetrics");
    let mut key: HKEY = null_mut();
    if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut key) != 0 {
        return (None, None);
    }
    let read = |value_name: &str| -> Option<i32> {
        let name = wide(value_name);
        let mut kind: u32 = 0;
        let mut buffer = [0u16; 64];
        let mut bytes = (buffer.len() * 2) as u32;
        let status = RegQueryValueExW(
            key,
            name.as_ptr(),
            null_mut(),
            &mut kind,
            buffer.as_mut_ptr() as *mut u8,
            &mut bytes,
        );
        if status != 0 {
            return None;
        }
        let len = ((bytes as usize) / 2).min(buffer.len());
        let text = String::from_utf16_lossy(&buffer[..len]);
        text.trim_matches(char::from(0)).trim().parse::<i32>().ok()
    };
    let horizontal = read("IconSpacing");
    let vertical = read("IconVerticalSpacing");
    RegCloseKey(key);
    (horizontal, vertical)
}

/// Median screen pixel colour over a coarse 15×9 grid of the primary screen.
/// Read before any zone host exists (startup), so the desktop dominates the
/// samples; the median ignores a minority of icons or open windows.
unsafe fn sample_desktop_color_median() -> Option<u32> {
    let hdc = GetDC(null_mut());
    if hdc.is_null() {
        return None;
    }
    let width = GetSystemMetrics(SM_CXSCREEN);
    let height = GetSystemMetrics(SM_CYSCREEN);
    let mut samples: Vec<u32> = Vec::new();
    const GRID_X: i64 = 15;
    const GRID_Y: i64 = 9;
    if width > 0 && height > 0 {
        for gy in 0..GRID_Y {
            for gx in 0..GRID_X {
                let x = (i64::from(width) * (2 * gx + 1) / (2 * GRID_X)) as i32;
                let y = (i64::from(height) * (2 * gy + 1) / (2 * GRID_Y)) as i32;
                let colour = GetPixel(hdc, x, y) as u32;
                if colour != 0xffff_ffff && (colour & 0xff00_0000) == 0 {
                    samples.push(colour);
                }
            }
        }
    }
    ReleaseDC(null_mut(), hdc);
    diag::median_color(&samples)
}

/// Reads a list view's extended style (`LVM_GETEXTENDEDLISTVIEWSTYLE`).
/// `None` when the window is invalid.
unsafe fn listview_ex_style(lv: HWND) -> Option<u32> {
    if lv.is_null() || IsWindow(lv) == 0 {
        return None;
    }
    Some(SendMessageW(lv, diag::LVM_GETEXTENDEDLISTVIEWSTYLE as u32, 0, 0) as u32)
}

/// Reads the system-wide list-view shadow query through
/// `SystemParametersInfoW(diag::SPI_GETLISTVIEWSHADOW = 0x1024, …)`.
unsafe fn read_spi_listview_shadow() -> bool {
    let mut value: BOOL = 0;
    let ok = SystemParametersInfoW(
        diag::SPI_GETLISTVIEWSHADOW,
        0,
        &mut value as *mut BOOL as *mut c_void,
        0,
    );
    ok != 0 && value != 0
}

/// Reads `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\
/// Advanced\ListviewShadow` ("Use drop shadows for icon labels on the
/// desktop", REG_DWORD or REG_SZ "0"/"1"). `None` when absent/unreadable.
unsafe fn read_reg_listview_shadow() -> Option<bool> {
    let subkey = wide(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced");
    let mut key: HKEY = null_mut();
    if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut key) != 0 {
        return None;
    }
    let value_name = wide("ListviewShadow");
    let mut kind: u32 = 0;
    let mut data = [0u8; 32];
    let mut bytes = data.len() as u32;
    let status = RegQueryValueExW(
        key,
        value_name.as_ptr(),
        null_mut(),
        &mut kind,
        data.as_mut_ptr(),
        &mut bytes,
    );
    RegCloseKey(key);
    if status != 0 {
        return None;
    }
    // REG_DWORD = 4.
    if kind == 4 && bytes >= 4 {
        let value = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
        return Some(value != 0);
    }
    // REG_SZ = 1.
    if kind == 1 && bytes >= 2 {
        let units: Vec<u16> = data[..bytes as usize]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|c| *c != 0)
            .collect();
        let text = String::from_utf16_lossy(&units);
        match text.trim() {
            "1" => return Some(true),
            "0" => return Some(false),
            _ => {}
        }
    }
    None
}

/// Reads the normal image list's icon edge in pixels of a list view.
unsafe fn listview_icon_edge_px(lv: HWND) -> Option<i32> {
    if lv.is_null() || IsWindow(lv) == 0 {
        return None;
    }
    let himl = SendMessageW(lv, LVM_GETIMAGELIST, LVSIL_NORMAL as WPARAM, 0) as HIMAGELIST;
    if himl == 0 {
        return None;
    }
    let mut cx: i32 = 0;
    let mut cy: i32 = 0;
    if ImageList_GetIconSize(himl, &mut cx, &mut cy) != 0 && cx > 0 && cy > 0 {
        Some(cx.max(cy))
    } else {
        None
    }
}

/// Reads item positions (`LVM_GETITEMPOSITION`) and item rectangles
/// (`LVM_GETITEMRECT`) from a `SysListView32` across a process boundary.
///
/// Both messages write their result through the lParam pointer in the
/// **receiving** process. The zone's list views live in this process, so a
/// local pointer is fine; the real desktop list view belongs to explorer.exe,
/// where a pointer from our address space would be invalid and can crash
/// Explorer. For a foreign owner a `RECT`-sized scratch buffer (also large
/// enough for `POINT`) is allocated in that process with `VirtualAllocEx`
/// (`OpenProcess(PROCESS_VM_OPERATION | PROCESS_VM_READ | PROCESS_VM_WRITE)`,
/// same user — no elevation needed), the `LVIR_*` part selector is written
/// into `RECT.left` with `WriteProcessMemory` for `LVM_GETITEMRECT`, passed to
/// `SendMessageW`, and read back with `ReadProcessMemory`; the buffer and
/// handle are released on drop. If the remote buffer cannot be set up no
/// message is sent at all (never writes into explorer without its own buffer).
struct ItemPositionReader {
    lv: HWND,
    same_process: bool,
    process: HANDLE,
    remote: *mut c_void,
    /// True when the process handle allows `WriteProcessMemory` (needed to
    /// preset `RECT.left = LVIR_*` for `LVM_GETITEMRECT` across processes).
    can_write: bool,
}

impl ItemPositionReader {
    unsafe fn new(lv: HWND) -> Option<Self> {
        if lv.is_null() || IsWindow(lv) == 0 {
            return None;
        }
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(lv, &mut pid);
        if pid == 0 {
            return None;
        }
        if pid == GetCurrentProcessId() {
            return Some(Self {
                lv,
                same_process: true,
                process: null_mut(),
                remote: null_mut(),
                can_write: true,
            });
        }
        // Prefer read+write so LVM_GETITEMRECT can preset the LVIR_* part;
        // fall back to read-only so LVM_GETITEMPOSITION always stays usable.
        let mut can_write = true;
        let mut process = OpenProcess(
            PROCESS_VM_OPERATION | PROCESS_VM_READ | PROCESS_VM_WRITE,
            0,
            pid,
        );
        if process.is_null() {
            can_write = false;
            process = OpenProcess(PROCESS_VM_OPERATION | PROCESS_VM_READ, 0, pid);
        }
        if process.is_null() {
            return None;
        }
        let remote = VirtualAllocEx(
            process,
            null(),
            size_of::<RECT>(),
            MEM_COMMIT | MEM_RESERVE,
            PAGE_READWRITE,
        );
        if remote.is_null() {
            CloseHandle(process);
            return None;
        }
        Some(Self {
            lv,
            same_process: false,
            process,
            remote,
            can_write,
        })
    }

    unsafe fn position(&self, index: i32) -> Option<POINT> {
        if self.same_process {
            let mut pt = POINT { x: 0, y: 0 };
            let ok = SendMessageW(
                self.lv,
                diag::LVM_GETITEMPOSITION as u32,
                index as WPARAM,
                &mut pt as *mut POINT as isize,
            );
            if ok == 0 {
                None
            } else {
                Some(pt)
            }
        } else {
            let ok = SendMessageW(
                self.lv,
                diag::LVM_GETITEMPOSITION as u32,
                index as WPARAM,
                self.remote as isize,
            );
            if ok == 0 {
                return None;
            }
            let mut pt = POINT { x: 0, y: 0 };
            let mut read: usize = 0;
            let read_ok = ReadProcessMemory(
                self.process,
                self.remote as *const c_void,
                &mut pt as *mut POINT as *mut c_void,
                size_of::<POINT>(),
                &mut read,
            );
            if read_ok == 0 || read < size_of::<POINT>() {
                None
            } else {
                Some(pt)
            }
        }
    }

    /// `LVM_GETITEMRECT(index, part)`: `part` is the `LVIR_*` selector, written
    /// into `RECT.left` before the message as Win32 requires. Returns the
    /// rectangle in the list view's client coordinates.
    unsafe fn rect(&self, index: i32, part: i32) -> Option<RECT> {
        if self.same_process {
            let mut rc = RECT {
                left: part,
                top: 0,
                right: 0,
                bottom: 0,
            };
            let ok = SendMessageW(
                self.lv,
                diag::LVM_GETITEMRECT as u32,
                index as WPARAM,
                &mut rc as *mut RECT as isize,
            );
            if ok == 0 {
                None
            } else {
                Some(rc)
            }
        } else {
            if !self.can_write {
                return None;
            }
            let preset = RECT {
                left: part,
                top: 0,
                right: 0,
                bottom: 0,
            };
            let mut written: usize = 0;
            let write_ok = WriteProcessMemory(
                self.process,
                self.remote as *const c_void,
                &preset as *const RECT as *const c_void,
                size_of::<RECT>(),
                &mut written,
            );
            if write_ok == 0 || written < size_of::<RECT>() {
                return None;
            }
            let ok = SendMessageW(
                self.lv,
                diag::LVM_GETITEMRECT as u32,
                index as WPARAM,
                self.remote as isize,
            );
            if ok == 0 {
                return None;
            }
            let mut rc = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            let mut read: usize = 0;
            let read_ok = ReadProcessMemory(
                self.process,
                self.remote as *const c_void,
                &mut rc as *mut RECT as *mut c_void,
                size_of::<RECT>(),
                &mut read,
            );
            if read_ok == 0 || read < size_of::<RECT>() {
                None
            } else {
                Some(rc)
            }
        }
    }
}

impl Drop for ItemPositionReader {
    fn drop(&mut self) {
        unsafe {
            if !self.remote.is_null() && !self.process.is_null() {
                VirtualFreeEx(self.process, self.remote, 0, MEM_RELEASE);
            }
            if !self.process.is_null() {
                CloseHandle(self.process);
            }
        }
    }
}

/// Position `(x, y)` of one list-view item in view client coordinates.
unsafe fn listview_item_position(lv: HWND, index: i32) -> Option<(i32, i32)> {
    let reader = ItemPositionReader::new(lv)?;
    let pt = reader.position(index)?;
    Some((pt.x, pt.y))
}

/// Rectangle `(part = LVIR_BOUNDS / LVIR_ICON / LVIR_LABEL / LVIR_SELECTBOUNDS)`
/// of one list-view item in view client coordinates (`LVM_GETITEMRECT`),
/// cross-process safe for the real desktop list view.
unsafe fn read_item_rect(hwnd: HWND, index: i32, part: i32) -> Option<RECT> {
    let reader = ItemPositionReader::new(hwnd)?;
    reader.rect(index, part)
}

/// Leftmost grid column of a `SysListView32` in view client coordinates
/// (`LVM_GETITEMCOUNT` + `LVM_GETITEMPOSITION` over every item, because item
/// 0 can sit anywhere after a saved-position restore). Returns
/// `(index, x, y)` of the topmost item in the leftmost column, or `None` when
/// there are no items / no position readback. The index lets the caller read
/// that item's real icon rectangle with `LVM_GETITEMRECT`.
unsafe fn listview_leftmost_item(lv: HWND) -> Option<(i32, i32, i32)> {
    if lv.is_null() || IsWindow(lv) == 0 {
        return None;
    }
    let count = SendMessageW(lv, diag::LVM_GETITEMCOUNT as u32, 0, 0) as i32;
    if count <= 0 {
        return None;
    }
    let reader = ItemPositionReader::new(lv)?;
    let mut best: Option<(i32, i32, i32)> = None;
    for index in 0..count.min(4096) {
        let Some(pt) = reader.position(index) else {
            continue;
        };
        match best {
            Some((_, bx, by)) if bx < pt.x || (bx == pt.x && by <= pt.y) => {}
            _ => best = Some((index, pt.x, pt.y)),
        }
    }
    best
}

/// Screen coordinate of a window's client point `(local_x, 0)`.
unsafe fn screen_x_of(hwnd: HWND, local_x: i32) -> Option<i32> {
    let mut pt = POINT { x: local_x, y: 0 };
    if ClientToScreen(hwnd, &mut pt) == 0 {
        None
    } else {
        Some(pt.x)
    }
}

/// Screen X of the horizontal centre of a client rectangle (`LVM_GETITEMRECT`).
unsafe fn rect_center_screen_x(hwnd: HWND, rc: &RECT) -> Option<i32> {
    screen_x_of(hwnd, diag::rect_center_x(rc.left, rc.right))
}

/// Fills a window's whole client area with the resolved real-desktop base
/// colour (`Manager.color`) into `hdc`. Used by the host window's
/// `WM_ERASEBKGND` (v2.10.2 zero-flash path) so no light slab can flash before
/// the view paints; v2.10.5 removed the parent-chain `WM_PRINTCLIENT` subclasses
/// that v2.10.4 added.
unsafe fn fill_client_desktop_color(hwnd: HWND, hdc: *mut c_void) -> bool {
    if hdc.is_null() {
        return false;
    }
    let mut rc: RECT = zeroed();
    if GetClientRect(hwnd, &mut rc) == 0 {
        return false;
    }
    let color = manager().lock().unwrap().color;
    let brush = CreateSolidBrush(color);
    if brush.is_null() {
        return false;
    }
    FillRect(hdc, &rc, brush);
    DeleteObject(brush as HGDIOBJ);
    true
}

/// Formats an optional rectangle for `grid-align` logs as `(left,right,width)`.
fn fmt_rect(rc: Option<RECT>) -> String {
    match rc {
        Some(r) => format!("({},{},{})", r.left, r.right, r.right - r.left),
        None => "none".to_owned(),
    }
}

/// Reads the real desktop's icon spacing, icon edge and DPI.
unsafe fn read_desktop_view_metrics() -> DesktopViewMetrics {
    let (lv, listview_source) = find_desktop_list_view();
    let dpi = if !lv.is_null() {
        GetDpiForWindow(lv).max(96)
    } else {
        96
    };
    let mut spacing_px = None;
    let mut spacing_source = "none";
    if !lv.is_null() {
        let raw = SendMessageW(lv, LVM_GETITEMSPACING, 0, 0) as u32;
        let (cx, cy) = diag::unpack_item_spacing(raw);
        if diag::is_plausible_spacing(cx, cy) {
            spacing_px = Some((cx, cy));
            spacing_source = "lvm_get_item_spacing";
        }
    }
    let (tw_h, tw_v) = read_window_metrics_twips();
    let window_metrics_px = (
        tw_h.and_then(|tw| diag::parse_twips_spacing(&tw.to_string(), dpi)),
        tw_v.and_then(|tw| diag::parse_twips_spacing(&tw.to_string(), dpi)),
    );
    if spacing_px.is_none() {
        if let (Some(cx), Some(cy)) = window_metrics_px {
            if diag::is_plausible_spacing(cx, cy) {
                spacing_px = Some((cx, cy));
                spacing_source = "window_metrics_twips";
            }
        }
    }
    let icon_px = if lv.is_null() {
        None
    } else {
        let himl = SendMessageW(lv, LVM_GETIMAGELIST, LVSIL_NORMAL as WPARAM, 0) as HIMAGELIST;
        if himl == 0 {
            None
        } else {
            let mut cx: i32 = 0;
            let mut cy: i32 = 0;
            if ImageList_GetIconSize(himl, &mut cx, &mut cy) != 0 && cx > 0 && cy > 0 {
                Some(cx.max(cy))
            } else {
                None
            }
        }
    };
    // v2.10.2: the real device log had icon_px=None (the desktop image list
    // could not be measured), so fall back to the Explorer desktop icon size
    // stored in Bags\1\Desktop\IconSize (logical px at 100% DPI). The view's
    // SetViewModeAndIconSize takes that 100% size and Windows scales it once
    // to the zone DPI, so a 48 DIP icon is 72 px at 144 DPI (never doubled).
    let (icon_size_dip, icon_source) =
        if let Some(dip) = icon_px.and_then(|px| diag::desktop_icon_size_dip(px, dpi)) {
            (Some(dip), "lvm_imagelist")
        } else if let Some(dip) = read_desktop_bags_icon_size() {
            (Some(dip), "bags_iconsize")
        } else {
            (None, "default_48dip")
        };
    // v2.10.3: real desktop list-view extended style (shadow text) and the
    // system shadow queries that decide whether zone list views mirror it.
    let lv_exstyle = if lv.is_null() {
        None
    } else {
        listview_ex_style(lv)
    };
    let lv_style = if lv.is_null() {
        None
    } else {
        Some(GetWindowLongPtrW(lv, GWL_STYLE) as u32)
    };
    let shadow_on = lv_exstyle.map(diag::has_shadow_text).unwrap_or(false);
    let transparent_bkgnd = lv_exstyle.map(diag::has_transparent_bkgnd).unwrap_or(false);
    let spi_shadow = read_spi_listview_shadow();
    let reg_shadow = read_reg_listview_shadow();
    DesktopViewMetrics {
        spacing_px,
        spacing_source,
        window_metrics_px,
        icon_px,
        icon_size_dip,
        icon_source,
        dpi,
        listview_source,
        lv_exstyle,
        lv_style,
        shadow_on,
        transparent_bkgnd,
        spi_shadow,
        reg_shadow,
    }
}

/// Reads the Explorer desktop icon size
/// (`HKCU\Software\Microsoft\Windows\Shell\Bags\1\Desktop\IconSize`,
/// REG_DWORD, the 100% logical size such as 32 / 48 / 64 / 96 / 256). Used
/// only when the desktop list view's image list cannot be measured.
unsafe fn read_desktop_bags_icon_size() -> Option<i32> {
    let subkey = wide(r"Software\Microsoft\Windows\Shell\Bags\1\Desktop");
    let mut key: HKEY = null_mut();
    if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut key) != 0 {
        return None;
    }
    let value_name = wide("IconSize");
    let mut kind: u32 = 0;
    let mut data: u32 = 0;
    let mut bytes: u32 = std::mem::size_of::<u32>() as u32;
    let status = RegQueryValueExW(
        key,
        value_name.as_ptr(),
        null_mut(),
        &mut kind,
        &mut data as *mut u32 as *mut u8,
        &mut bytes,
    );
    RegCloseKey(key);
    // REG_DWORD = 4.
    if status != 0 || kind != 4 || bytes < 4 {
        return None;
    }
    let size = data as i32;
    (16..=256).contains(&size).then_some(size)
}

/// Reads and logs the real desktop base colour + metrics once at startup.
unsafe fn collect_desktop_metrics() -> (u32, &'static str, DesktopViewMetrics) {
    let sys_color = (GetSysColor(COLOR_DESKTOP) & 0x00ff_ffff) as u32;
    let sampled = sample_desktop_color_median();
    let (desktop_color, source) = diag::choose_desktop_color(sys_color, sampled);
    let metrics = read_desktop_view_metrics();
    let luma = diag::color_luminance(desktop_color);
    let exstyle_text = match metrics.lv_exstyle {
        Some(ex) => format!("0x{ex:08x}"),
        None => "none".to_owned(),
    };
    let style_text = match metrics.lv_style {
        Some(style) => format!("0x{style:08x}"),
        None => "none".to_owned(),
    };
    let desktop_showselalways = metrics
        .lv_style
        .map(diag::has_show_sel_always)
        .unwrap_or(false);
    let reg_text = match metrics.reg_shadow {
        Some(v) => (v as u8).to_string(),
        None => "none".to_owned(),
    };
    let want_shadow =
        diag::should_enable_shadow_text(metrics.shadow_on, metrics.spi_shadow, metrics.reg_shadow);
    log(&format!(
        "bg-desktop color=0x{:06x} source={source} sys_color=0x{:06x} sampled={} luma={luma:.1} dark={} desktop_dpi={} desktop_lv_source={} spacing={:?} spacing_source={} window_metrics_twips_px={:?} icon_px={:?} icon_dip={:?} icon_source={} desktop_exstyle={exstyle_text} shadow_on={} transparent_bkgnd={} spi_shadow={} reg_listview_shadow={reg_text}",
        desktop_color,
        sys_color,
        match sampled {
            Some(c) => format!("0x{c:06x}"),
            None => "none".to_owned(),
        },
        diag::is_dark_color(desktop_color) as u8,
        metrics.dpi,
        metrics.listview_source,
        metrics.spacing_px,
        metrics.spacing_source,
        metrics.window_metrics_px,
        metrics.icon_px,
        metrics.icon_size_dip,
        metrics.icon_source,
        metrics.shadow_on as u8,
        metrics.transparent_bkgnd as u8,
        metrics.spi_shadow as u8
    ));
    // v2.10.3: dedicated real-desktop list-view style evidence line.
    log(&format!(
        "desktop-lv-style stage=startup desktop_lv_source={} desktop_exstyle={exstyle_text} desktop_style={style_text} desktop_showselalways={} shadow_on={} transparent_bkgnd={} spi_shadow={} reg_listview_shadow={reg_text} want_shadow={}",
        metrics.listview_source,
        desktop_showselalways as u8,
        metrics.shadow_on as u8,
        metrics.transparent_bkgnd as u8,
        metrics.spi_shadow as u8,
        want_shadow as u8
    ));
    (desktop_color, source, metrics)
}

unsafe fn allow_dark_mode_for_window(hwnd: HWND, allow: bool) -> Option<bool> {
    static ALLOW_DARK_PROC: OnceLock<usize> = OnceLock::new();
    let address = *ALLOW_DARK_PROC.get_or_init(|| {
        let name = wide("uxtheme.dll");
        let module = LoadLibraryW(name.as_ptr());
        if module.is_null() {
            return 0;
        }
        match GetProcAddress(module, 133usize as *const u8) {
            Some(proc) => proc as usize,
            None => 0,
        }
    });
    if address == 0 {
        return None;
    }
    let allow_dark: unsafe extern "system" fn(HWND, BOOL) -> BOOL = std::mem::transmute(address);
    Some(allow_dark(hwnd, allow as BOOL) != 0)
}

/// Resolves a uxtheme.dll export by ordinal (the dark-mode ordinals are
/// undocumented and have no names). Returns 0 when the module or ordinal is
/// unavailable on this Windows build.
unsafe fn uxtheme_ordinal(ordinal: usize) -> usize {
    let name = wide("uxtheme.dll");
    let module = LoadLibraryW(name.as_ptr());
    if module.is_null() {
        return 0;
    }
    match GetProcAddress(module, ordinal as *const u8) {
        Some(proc) => proc as usize,
        None => 0,
    }
}

/// Ordinal 135 `SetPreferredAppMode(mode)`: 2 = ForceDark, 1 = AllowDark.
/// Returns true when the ordinal exists and was called.
unsafe fn set_preferred_app_mode(mode: i32) -> bool {
    static PROC: OnceLock<usize> = OnceLock::new();
    let address = *PROC.get_or_init(|| uxtheme_ordinal(135));
    if address == 0 {
        return false;
    }
    let set_mode: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(address);
    let _ = set_mode(mode);
    true
}

/// Ordinal 104 `RefreshImmersiveColorPolicyState()`: makes the preferred app
/// mode take effect for the process. Returns true when the ordinal exists and
/// was called.
unsafe fn refresh_immersive_color_policy_state() -> bool {
    static PROC: OnceLock<usize> = OnceLock::new();
    let address = *PROC.get_or_init(|| uxtheme_ordinal(104));
    if address == 0 {
        return false;
    }
    let refresh: unsafe extern "system" fn() = std::mem::transmute(address);
    refresh();
    true
}

/// Ordinal 136 `FlushMenuThemes()`: makes the current preferred app mode
/// apply to system popup menus (including the Shell `IContextMenu` shown
/// inside a zone). Returns true when the ordinal exists and was called.
unsafe fn flush_menu_themes() -> bool {
    static PROC: OnceLock<usize> = OnceLock::new();
    let address = *PROC.get_or_init(|| uxtheme_ordinal(136));
    if address == 0 {
        return false;
    }
    let flush: unsafe extern "system" fn() = std::mem::transmute(address);
    flush();
    true
}

/// Process-level dark-mode policy for the native Shell views (v2.10.2):
/// ordinal 135 `SetPreferredAppMode` (`ForceDark = 2` when
/// `view_should_use_dark`, else `AllowDark = 1`) followed by ordinal 104
/// `RefreshImmersiveColorPolicyState`, both before any host/view window is
/// created. With the policy active, ordinal 133 `AllowDarkModeForWindow`
/// accepts the dark request on the host and view children instead of
/// rejecting it (`host_allow=Some(false)` in the v2.10.1 log).
/// v2.10.5: ordinal 136 `FlushMenuThemes` also runs on every call (configure /
/// theme change / re-assert) so the dark/light menu theme really reaches the
/// system popup menus, not only newly created windows.
/// Returns `(preferred_mode_ok, mode, refresh_ok, flush_ok)`.
unsafe fn init_process_view_mode(view_dark: bool) -> (bool, i32, bool, bool) {
    let mode = diag::preferred_app_mode(view_dark);
    let ok = set_preferred_app_mode(mode);
    let refresh_ok = refresh_immersive_color_policy_state();
    let flush_ok = flush_menu_themes();
    (ok, mode, refresh_ok, flush_ok)
}

/// Re-asserts the process-level view policy right before a host or view
/// window is created. `theme::apply_preferred_app_mode` at message-loop entry
/// follows the app theme, which can differ from the desktop darkness (a light
/// app theme on a dark desktop would otherwise switch the policy back to
/// ForceLight before the zone views exist).
unsafe fn reassert_process_view_mode() {
    let view_dark = {
        let m = manager().lock().unwrap();
        diag::view_should_use_dark(m.desktop_color, m.theme_dark)
    };
    let (ok, mode, refresh_ok, _flush_ok) = init_process_view_mode(view_dark);
    let mut m = manager().lock().unwrap();
    m.preferred_mode_ok = ok;
    m.preferred_mode = mode;
    m.refresh_policy_ok = refresh_ok;
}

/// All top-level `#32768` popup-menu windows owned by the UI thread.
unsafe fn thread_menu_windows() -> Vec<HWND> {
    struct Collect {
        menus: Vec<HWND>,
    }
    unsafe extern "system" fn callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let collect = &mut *(lparam as *mut Collect);
        if diag::is_menu_window_class(&class_name_of(hwnd)) {
            collect.menus.push(hwnd);
        }
        1
    }
    let mut collect = Collect { menus: Vec::new() };
    EnumThreadWindows(
        GetCurrentThreadId(),
        Some(callback),
        &mut collect as *mut Collect as LPARAM,
    );
    collect.menus
}

/// v2.10.6: dark/light decision cached for the WinEvent callback. The callback
/// can fire while the manager lock is held (creating a window from inside a
/// locked section), so it must never take that lock itself.
static MENU_DARK: AtomicBool = AtomicBool::new(true);
/// Re-entrancy guard: styling a menu window can itself raise window events.
/// v2.10.16: nested events are queued (`MENU_PENDING`) and drained by the outer
/// call instead of being dropped, so a submenu `#32768` created while another
/// menu is being styled is never lost.
static MENU_EVENT_BUSY: AtomicBool = AtomicBool::new(false);
/// Hook handle (kept alive for the process lifetime).
static MENU_HOOK: Mutex<Option<usize>> = Mutex::new(None);
/// v2.10.16: every `#32768` hwnd that currently has the dark-frame subclass.
/// A single slot (v2.10.7–v2.10.15) only remembered the last menu, so a
/// submenu overwrote the main menu's entry and tracking broke. Every menu
/// window (main + every submenu) is kept here until `WM_NCDESTROY`.
static MENU_SUBCLASSED: Mutex<Vec<usize>> = Mutex::new(Vec::new());
/// v2.10.16: one `menu-ncpaint` diagnostic line per menu hwnd.
static MENU_NCPAINT_LOGGED: Mutex<Vec<usize>> = Mutex::new(Vec::new());
/// v2.10.16: `(hwnd, event)` pairs already logged by the WinEvent hook.
static MENU_LOGGED_EVENTS: Mutex<Vec<(usize, u32)>> = Mutex::new(Vec::new());
/// v2.10.16: nested WinEvent notifications deferred while `MENU_EVENT_BUSY`.
static MENU_PENDING: Mutex<Vec<(usize, u32)>> = Mutex::new(Vec::new());
/// v2.10.16: menu hwnds that already own the 60 ms restyle timer.
static MENU_TIMERS: Mutex<Vec<usize>> = Mutex::new(Vec::new());
/// v2.10.16: per-hwnd DWM/theme results of the last styling pass, for the
/// `menu-ncpaint` line (`dwm_hr` / `dwm_dark_hr` / `theme_hr`).
static MENU_INFO: Mutex<Vec<(usize, MenuLogInfo)>> = Mutex::new(Vec::new());
/// Subclass id for the `#32768` menu dark-frame subclass (v2.10.7).
const MENU_SUBCLASS_UID: usize = 0x3276_8001;
/// v2.10.16: timer id on every styled `#32768` window that re-scans the
/// thread's menu windows so submenus which appeared after `WM_INITMENUPOPUP`
/// are styled + repainted within ~60 ms.
const MENU_RESTYLE_TIMER_ID: usize = 0x3277;
const MENU_RESTYLE_TIMER_MS: u32 = 60;
const WM_NCPAINT_MSG: u32 = 0x0085;
const WM_NCDESTROY_MSG: u32 = 0x0082;
/// `WM_NOTIFY` (listview `LVN_BEGINDRAG` arrives through it).
const WM_NOTIFY: u32 = 0x004E;
/// v2.10.8: `WM_PRINT` and its `PRF_NONCLIENT` flag — fade/composited menu
/// rendering can go through `WM_PRINT` and bypass `WM_NCPAINT`/`WM_PAINT`.
const WM_PRINT_MSG: u32 = 0x0317;
const PRF_NONCLIENT_FLAG: isize = 0x0000_0002;

/// v2.10.16: per-hwnd styling results kept for the `menu-ncpaint` log line.
#[derive(Clone, Copy)]
struct MenuLogInfo {
    dwm_dark_hr: i32,
    dwm_border_hr: i32,
    theme_hr: i32,
    is_submenu: bool,
}

impl Default for MenuLogInfo {
    fn default() -> Self {
        Self {
            dwm_dark_hr: -1,
            dwm_border_hr: -1,
            theme_hr: -1,
            is_submenu: false,
        }
    }
}

fn menu_vec_contains(list: &Mutex<Vec<usize>>, hwnd: usize) -> bool {
    list.lock().map(|items| items.contains(&hwnd)).unwrap_or(false)
}

fn menu_vec_insert(list: &Mutex<Vec<usize>>, hwnd: usize) {
    if let Ok(mut items) = list.lock() {
        if !items.contains(&hwnd) {
            items.push(hwnd);
        }
    }
}

fn menu_vec_remove(list: &Mutex<Vec<usize>>, hwnd: usize) {
    if let Ok(mut items) = list.lock() {
        items.retain(|item| *item != hwnd);
    }
}

/// v2.10.16: true when `hwnd` is a submenu `#32768` (another menu window of
/// this thread is already tracked live beside it). Pure so the unit tests can
/// lock the main/submenu classification.
fn menu_is_submenu_hwnd(hwnd: usize) -> bool {
    MENU_SUBCLASSED
        .lock()
        .map(|items| diag::menu_window_is_submenu(hwnd, &items))
        .unwrap_or(false)
}

/// What one `#32768` styling pass did, for the log line.
struct MenuStyleReport {
    class: String,
    allow: Option<bool>,
    dwm_dark_hr: i32,
    dwm_border_hr: i32,
    dwm_corner_hr: i32,
    border: u32,
    style_before: u32,
    style_after: u32,
    ex_before: u32,
    ex_after: u32,
    frame_stripped: bool,
    subclass_ok: bool,
    is_submenu: bool,
    border_px: i32,
}

/// v2.10.7: paints the outer ring of a `#32768` window in the dark frame
/// colour. v2.10.8: the ring thickness is computed from the window DPI and
/// `rect − client` (`diag::menu_frame_thickness_px`) and the DC may be the
/// one supplied by `WM_PRINT` (window coordinates) instead of `GetWindowDC`.
/// v2.10.16: works for every menu hwnd (main + all submenus), logs one
/// `menu-ncpaint` line per hwnd with `is_submenu=… border_px=… dwm_hr=…`.
unsafe fn paint_menu_dark_frame(hwnd: HWND, source: &str, hdc_override: *mut c_void) {
    if !MENU_DARK.load(Ordering::Relaxed) {
        return;
    }
    if IsWindow(hwnd) == 0 || IsWindowVisible(hwnd) == 0 {
        return;
    }
    let mut wr: RECT = zeroed();
    let mut cr: RECT = zeroed();
    GetWindowRect(hwnd, &mut wr);
    GetClientRect(hwnd, &mut cr);
    let w = (wr.right - wr.left).max(0);
    let h = (wr.bottom - wr.top).max(0);
    let cw = (cr.right - cr.left).max(0);
    let ch = (cr.bottom - cr.top).max(0);
    let diff_x = w.saturating_sub(cw);
    let diff_y = h.saturating_sub(ch);
    let dpi = GetDpiForWindow(hwnd).max(96);
    let thickness = diag::menu_frame_thickness_px(diff_x, diff_y, dpi);
    let own_dc = hdc_override.is_null();
    let hdc = if own_dc {
        GetWindowDC(hwnd)
    } else {
        hdc_override
    };
    if hdc.is_null() {
        return;
    }
    let bands = diag::menu_frame_bands(w, h, thickness);
    let brush = CreateSolidBrush(diag::menu_frame_paint_color(true));
    if !brush.is_null() {
        for (left, top, right, bottom) in bands {
            if right > left && bottom > top {
                let strip = RECT {
                    left,
                    top,
                    right,
                    bottom,
                };
                FillRect(hdc, &strip, brush);
            }
        }
        DeleteObject(brush as HGDIOBJ);
    }
    if own_dc {
        ReleaseDC(hwnd, hdc);
    }
    let first = {
        match MENU_NCPAINT_LOGGED.lock() {
            Ok(mut logged) => {
                if logged.contains(&(hwnd as usize)) {
                    false
                } else {
                    logged.push(hwnd as usize);
                    true
                }
            }
            Err(_) => false,
        }
    };
    if first {
        let subclass_ok = menu_vec_contains(&MENU_SUBCLASSED, hwnd as usize);
        let tracked_live = MENU_SUBCLASSED.lock().map(|items| items.len()).unwrap_or(0);
        let info = MENU_INFO
            .lock()
            .ok()
            .and_then(|items| {
                items
                    .iter()
                    .find(|(hwnd_key, _)| *hwnd_key == hwnd as usize)
                    .map(|(_, info)| *info)
            })
            .unwrap_or_default();
        let is_submenu = info.is_submenu || menu_is_submenu_hwnd(hwnd as usize);
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        let exstyle = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        log(&format!(
            "menu-ncpaint hwnd=0x{:x} source={source} is_submenu={} border_px={} thickness={} dwm_hr=0x{:08x} rect=({w},{h}) client=({cw},{ch}) border_diff=({diff_x},{diff_y}) dpi={dpi} style=0x{style:08x} exstyle=0x{exstyle:08x} theme_hr=0x{:08x} dwm_dark_hr=0x{:08x} dwm_border_hr=0x{:08x} dark=1 fill=0x{:06x} frame=0x{:06x} subclass_ok={} tracked_live={tracked_live}",
            hwnd as usize,
            is_submenu as u8,
            thickness,
            thickness,
            info.dwm_border_hr as u32,
            info.theme_hr as u32,
            info.dwm_dark_hr as u32,
            info.dwm_border_hr as u32,
            diag::menu_dark_fill_color(),
            diag::menu_frame_paint_color(true),
            subclass_ok as u8,
        ));
    }
}

/// v2.10.7: subclass of this process's `#32768` menu window. `WM_NCPAINT` and
/// `WM_PAINT` let the normal painting run first and then overpaint the outer
/// ring dark; v2.10.8 also handles `WM_PRINT` (with `PRF_NONCLIENT`), so the
/// composited/fade path is covered as well; `WM_ERASEBKGND` fills the client
/// dark so no light erase shows; `WM_NCDESTROY` removes the subclass so
/// nothing leaks. Never takes the manager lock and never consumes clicks, keys
/// or close.
/// v2.10.16: a 60 ms timer re-scans every open `#32768` window so submenus
/// created after `WM_INITMENUPOPUP` get the same dark frame + strip + DWM
/// border within one frame.
unsafe extern "system" fn menu_frame_subclass(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    uid: usize,
    _data: usize,
) -> LRESULT {
    match msg {
        WM_NCPAINT_MSG => {
            let result = DefSubclassProc(hwnd, msg, wparam, lparam);
            paint_menu_dark_frame(hwnd, "ncpaint", null_mut());
            result
        }
        WM_PAINT => {
            let result = DefSubclassProc(hwnd, msg, wparam, lparam);
            paint_menu_dark_frame(hwnd, "paint", null_mut());
            result
        }
        WM_PRINT_MSG => {
            let result = DefSubclassProc(hwnd, msg, wparam, lparam);
            if (lparam as isize) & PRF_NONCLIENT_FLAG != 0 {
                paint_menu_dark_frame(hwnd, "print", wparam as *mut c_void);
            }
            result
        }
        WM_ERASEBKGND => {
            if MENU_DARK.load(Ordering::Relaxed) {
                let hdc = wparam as *mut c_void;
                let mut rc: RECT = zeroed();
                if GetClientRect(hwnd, &mut rc) != 0 {
                    let brush = CreateSolidBrush(diag::menu_dark_fill_color());
                    if !brush.is_null() {
                        FillRect(hdc, &rc, brush);
                        DeleteObject(brush as HGDIOBJ);
                    }
                }
                return 1;
            }
            DefSubclassProc(hwnd, msg, wparam, lparam)
        }
        WM_TIMER if wparam == MENU_RESTYLE_TIMER_ID => {
            // v2.10.16: any new #32768 window (e.g. a submenu just popped up)
            // gets styled + repainted; the timer keeps re-checking while this
            // menu is alive and dies with WM_NCDESTROY.
            restyle_open_menus("timer");
            0
        }
        WM_NCDESTROY_MSG => {
            KillTimer(hwnd, MENU_RESTYLE_TIMER_ID);
            RemoveWindowSubclass(hwnd, Some(menu_frame_subclass), uid);
            let key = hwnd as usize;
            menu_vec_remove(&MENU_SUBCLASSED, key);
            menu_vec_remove(&MENU_NCPAINT_LOGGED, key);
            menu_vec_remove(&MENU_TIMERS, key);
            if let Ok(mut logged) = MENU_LOGGED_EVENTS.lock() {
                logged.retain(|(logged_hwnd, _)| *logged_hwnd != key);
            }
            if let Ok(mut info) = MENU_INFO.lock() {
                info.retain(|(info_hwnd, _)| *info_hwnd != key);
            }
            DefSubclassProc(hwnd, msg, wparam, lparam)
        }
        _ => DefSubclassProc(hwnd, msg, wparam, lparam),
    }
}

/// Applies the dark/light system-menu look to one `#32768` popup-menu window:
/// `AllowDarkModeForWindow`, `SetWindowTheme`, the DWM immersive-dark + border
/// colour + rounded-corner attributes, removes the
/// `WS_BORDER`/`WS_DLGFRAME`/`WS_THICKFRAME` frame styles, subclasses the
/// window so its outer ring is physically painted dark
/// (`menu_frame_subclass`), arms the 60 ms submenu-restyle timer and forces
/// an immediate non-client + client repaint (`RedrawWindow(RDW_FRAME |
/// RDW_INVALIDATE | RDW_UPDATENOW)`).
unsafe fn style_menu_window(hwnd: HWND, dark: bool) -> MenuStyleReport {
    // v2.10.7: install the frame subclass first so even the first paint raised
    // by SetWindowPos below is covered. v2.10.16: keep every menu hwnd in
    // `MENU_SUBCLASSED` (never a single slot) and do not re-install the
    // subclass when this hwnd already carries it.
    let already_subclassed = menu_vec_contains(&MENU_SUBCLASSED, hwnd as usize);
    let subclass_ok = if already_subclassed {
        true
    } else {
        let ok = SetWindowSubclass(hwnd, Some(menu_frame_subclass), MENU_SUBCLASS_UID, 0) != 0;
        if ok {
            menu_vec_insert(&MENU_SUBCLASSED, hwnd as usize);
        }
        ok
    };
    if subclass_ok && !menu_vec_contains(&MENU_TIMERS, hwnd as usize) {
        if SetTimer(hwnd, MENU_RESTYLE_TIMER_ID, MENU_RESTYLE_TIMER_MS, None) != 0 {
            menu_vec_insert(&MENU_TIMERS, hwnd as usize);
        }
    }
    let is_submenu = menu_is_submenu_hwnd(hwnd as usize);
    // v2.10.17: DWM rounded-corner preference can make the submenu draw a
    // bright 1 px DWM border on Win11 even with DWMWA_BORDER_COLOR; for dark
    // menus disable rounding on submenus so no light DWM ring survives.
    let corner = if dark && is_submenu {
        DWMW_CORNER_DO_NOT_ROUND
    } else {
        DWMW_CORNER_ROUND
    };
    let allow = allow_dark_mode_for_window(hwnd, dark);
    let theme_name = wide(if dark {
        "DarkMode_Explorer"
    } else {
        "Explorer"
    });
    let theme_hr = SetWindowTheme(hwnd, theme_name.as_ptr(), null());
    let enabled: i32 = if dark { 1 } else { 0 };
    let mut dwm_dark_hr = -1;
    for attribute in [
        DWMWA_USE_IMMERSIVE_DARK_MODE,
        DWMWA_USE_IMMERSIVE_DARK_MODE_LEGACY,
    ] {
        dwm_dark_hr = DwmSetWindowAttribute(
            hwnd,
            attribute,
            &enabled as *const i32 as *const c_void,
            size_of::<i32>() as u32,
        );
        if dwm_dark_hr >= 0 {
            break;
        }
    }
    let border = diag::menu_border_color(dark);
    let dwm_border_hr = DwmSetWindowAttribute(
        hwnd,
        DWMWA_BORDER_COLOR,
        &border as *const u32 as *const c_void,
        size_of::<u32>() as u32,
    );
    let dwm_corner_hr = DwmSetWindowAttribute(
        hwnd,
        DWMWA_WINDOW_CORNER_PREFERENCE,
        &corner as *const i32 as *const c_void,
        size_of::<i32>() as u32,
    );
    let style_before = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
    let ex_before = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
    let style_after = diag::strip_menu_frame_styles(style_before);
    let ex_after = if dark {
        diag::strip_menu_ex_edge_styles(ex_before)
    } else {
        ex_before
    };
    let frame_stripped = style_after != style_before || ex_after != ex_before;
    if style_after != style_before {
        SetWindowLongPtrW(hwnd, GWL_STYLE, style_after as isize);
    }
    if ex_after != ex_before {
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex_after as isize);
    }
    // v2.10.17: always push a frame-changed SetWindowPos for dark menus so
    // the stripped style/ex-style and the painted dark ring take effect on
    // submenus that were already shown when styled.
    let frame_flags = if frame_stripped || dark {
        SWP_FRAMECHANGED
    } else {
        0
    };
    if frame_flags != 0 {
        SetWindowPos(
            hwnd,
            null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | frame_flags,
        );
    }
    let mut wr: RECT = zeroed();
    let mut cr: RECT = zeroed();
    GetWindowRect(hwnd, &mut wr);
    GetClientRect(hwnd, &mut cr);
    let thickness = diag::menu_frame_thickness_px(
        (wr.right - wr.left).saturating_sub(cr.right - cr.left),
        (wr.bottom - wr.top).saturating_sub(cr.bottom - cr.top),
        GetDpiForWindow(hwnd).max(96),
    );
    if let Ok(mut info) = MENU_INFO.lock() {
        if let Some(entry) = info.iter_mut().find(|(key, _)| *key == hwnd as usize) {
            entry.1 = MenuLogInfo {
                dwm_dark_hr,
                dwm_border_hr,
                theme_hr,
                is_submenu,
            };
        } else {
            info.push((
                hwnd as usize,
                MenuLogInfo {
                    dwm_dark_hr,
                    dwm_border_hr,
                    theme_hr,
                    is_submenu,
                },
            ));
        }
    }
    // v2.10.16: repaint the frame and client NOW — the submenu window was
    // already shown when its style/DWM attributes changed, so without an
    // immediate frame redraw the old light ring stays on screen.
    RedrawWindow(
        hwnd,
        null(),
        null_mut(),
        RDW_FRAME | RDW_INVALIDATE | RDW_UPDATENOW,
    );
    MenuStyleReport {
        class: class_name_of(hwnd),
        allow,
        dwm_dark_hr,
        dwm_border_hr,
        dwm_corner_hr,
        border,
        style_before,
        style_after,
        ex_before,
        ex_after,
        frame_stripped,
        subclass_ok,
        is_submenu,
        border_px: thickness,
    }
}

fn log_menu_style(prefix: &str, stage: &str, hwnd: HWND, report: &MenuStyleReport) {
    log(&format!(
        "{prefix} stage={stage} hwnd=0x{:x} is_submenu={} border_px={} cls={} style=0x{:08x} style_after=0x{:08x} exstyle=0x{:08x} exstyle_after=0x{:08x} frame_stripped={} subclass_ok={} allow_dark={:?} theme_hr=0x{:08x} dwm_dark_hr=0x{:08x} dwm_border_hr=0x{:08x} dwm_corner_hr=0x{:08x} border=0x{:06x} subclassed_live={}",
        hwnd as usize,
        report.is_submenu as u8,
        report.border_px,
        if report.class.is_empty() { "<none>" } else { report.class.as_str() },
        report.style_before,
        report.style_after,
        report.ex_before,
        report.ex_after,
        report.frame_stripped as u8,
        report.subclass_ok as u8,
        report.allow,
        MENU_INFO
            .lock()
            .ok()
            .and_then(|items| items
                .iter()
                .find(|(key, _)| *key == hwnd as usize)
                .map(|(_, info)| info.theme_hr))
            .unwrap_or(-1) as u32,
        report.dwm_dark_hr as u32,
        report.dwm_border_hr as u32,
        report.dwm_corner_hr as u32,
        report.border,
        MENU_SUBCLASSED.lock().map(|items| items.len()).unwrap_or(0),
    ));
}

/// v2.10.16: styles any `#32768` window of this thread that is not tracked yet
/// (e.g. a submenu created after `WM_INITMENUPOPUP`) and logs it once per
/// (hwnd, event).
unsafe fn restyle_open_menus(stage: &str) {
    let dark = MENU_DARK.load(Ordering::Relaxed);
    for menu in thread_menu_windows() {
        let key = menu as usize;
        if IsWindow(menu) == 0 {
            continue;
        }
        if !menu_vec_contains(&MENU_SUBCLASSED, key) {
            let report = style_menu_window(menu, dark);
            log_menu_style("menu-win-event", stage, menu, &report);
        } else {
            // Already styled: repaint the ring on the existing DC so a timer
            // tick closes any gap left by a late child popup paint.
            paint_menu_dark_frame(menu, "timer", null_mut());
        }
    }
}

/// v2.10.17: enumerates a Shell context menu in `WM_INITMENUPOPUP` (read-only
/// `GetMenuItemCount` + `GetMenuItemInfoW`, logged as `shell-menu-enum …`),
/// stores the real top-level item labels for the settings page, and removes
/// hidden items with `RemoveMenu(MF_BYPOSITION)` — never destroying submenu
/// handles and never touching `wID`s of the items that stay. 「打开」「属性」
/// are locked visible so the menu can never lock the user out.
unsafe fn handle_shell_context_menu(block: u8, msg: u32, wparam: WPARAM, lparam: LPARAM) {
    crate::ui_watchdog::stage_enter(crate::ui_watchdog::STAGE_SHELL_MENU_ENUM);
    let entered = Instant::now();
    handle_shell_context_menu_inner(block, msg, wparam, lparam);
    let elapsed = crate::ui_watchdog::stage_exit(crate::ui_watchdog::STAGE_SHELL_MENU_ENUM);
    if msg == WM_INITMENUPOPUP && wparam != 0 {
        log(&format!(
            "ui-stage stage=shell-menu-enum phase=exit ms={} total_ms={} block={block} menu=0x{:x}",
            elapsed,
            entered.elapsed().as_millis(),
            wparam as usize
        ));
    }
}

unsafe fn handle_shell_context_menu_inner(block: u8, msg: u32, wparam: WPARAM, _lparam: LPARAM) {
    if msg != WM_INITMENUPOPUP || wparam == 0 {
        return;
    }
    let menu = wparam as HMENU;
    let count = GetMenuItemCount(menu);
    if count <= 0 {
        return;
    }
    const MIIM_ID_U32: u32 = 0x0000_0002;
    const MIIM_SUBMENU_U32: u32 = 0x0000_0004;
    const MIIM_STRING_U32: u32 = 0x0000_0040;
    const MIIM_FTYPE_U32: u32 = 0x0000_0100;
    const MFT_SEPARATOR_U32: u32 = 0x0000_0800;
    let mut labels: Vec<(usize, String)> = Vec::new();
    let mut log_items: Vec<String> = Vec::new();
    let mut has_locked = false;
    let mut buf = vec![0u16; 512];
    for position in 0..count {
        for unit in buf.iter_mut() {
            *unit = 0;
        }
        let mut info: MENUITEMINFOW = zeroed();
        info.cbSize = size_of::<MENUITEMINFOW>() as u32;
        info.fMask = MIIM_STRING_U32 | MIIM_ID_U32 | MIIM_SUBMENU_U32 | MIIM_FTYPE_U32;
        info.dwTypeData = buf.as_mut_ptr();
        info.cch = buf.len() as u32;
        let ok = GetMenuItemInfoW(menu, position as u32, MF_BYPOSITION as i32, &mut info);
        if ok == 0 {
            continue;
        }
        let separator = info.fType & MFT_SEPARATOR_U32 != 0;
        let raw_len = buf.iter().position(|unit| *unit == 0).unwrap_or(0);
        let raw = String::from_utf16_lossy(&buf[..raw_len]);
        let label = if separator {
            String::new()
        } else {
            shell_menu::normalize_menu_label(&raw)
        };
        if !separator && shell_menu::is_locked_item(&label) {
            has_locked = true;
        }
        log_items.push(format!(
            "{position}:{}:{}:sub={}:{}",
            info.wID,
            info.fType & MFT_SEPARATOR_U32 != 0,
            if !info.hSubMenu.is_null() { 1 } else { 0 },
            if label.is_empty() { "<sep>" } else { label.as_str() }
        ));
        if !separator && !label.is_empty() {
            labels.push((position as usize, label));
        }
    }
    if !has_locked {
        // A submenu (发送到 / 打开方式 / …) or a menu without the locked core
        // items: never enumerate into the top-level list and never filter it.
        return;
    }
    let folder = zone_folder_display(block).unwrap_or_default();
    log(&format!(
        "shell-menu-enum block={block} folder=\"{}\" menu=0x{:x} count={count} top_level=1 items=[{}]",
        folder.replace('"', "'"),
        menu as usize,
        log_items.join(" | ")
    ));
    let raw_labels: Vec<String> = labels.iter().map(|(_, label)| label.clone()).collect();
    let known = shell_menu::record_enumerated(&raw_labels);
    let hidden = shell_menu::hidden_positions(&labels);
    let mut removed = 0usize;
    let mut hidden_names: Vec<String> = Vec::new();
    for position in hidden.iter().rev() {
        let position = *position as u32;
        if RemoveMenu(menu, position, MF_BYPOSITION as u32) != 0 {
            removed += 1;
        }
    }
    for position in &hidden {
        if let Some((_, label)) = labels.iter().find(|(p, _)| p == position) {
            hidden_names.push(label.clone());
        }
    }
    log(&format!(
        "shell-menu-filter block={block} folder=\"{}\" menu=0x{:x} total={} hidden_planned={} removed={removed} kept={} known_total={} hidden=[{}] locked_kept=1",
        folder.replace('"', "'"),
        menu as usize,
        count,
        hidden.len(),
        (labels.len() as i64 - hidden.len() as i64).max(0),
        known.len(),
        hidden_names.join(", ")
    ));
}

/// Styles one menu event and logs it once per `(hwnd, event)`.
unsafe fn process_menu_event(hwnd: HWND, event: u32) {
    if hwnd.is_null() || IsWindow(hwnd) == 0 {
        return;
    }
    if !diag::is_menu_window_class(&class_name_of(hwnd)) {
        return;
    }
    let dark = MENU_DARK.load(Ordering::Relaxed);
    let report = style_menu_window(hwnd, dark);
    let already_logged = {
        match MENU_LOGGED_EVENTS.lock() {
            Ok(mut logged) => {
                let key = (hwnd as usize, event);
                if logged.contains(&key) {
                    true
                } else {
                    logged.push(key);
                    false
                }
            }
            Err(_) => false,
        }
    };
    if !already_logged {
        log_menu_style("menu-win-event", &format!("0x{event:04x}"), hwnd, &report);
    }
}

/// Thread/procedure-level menu hook (v2.10.6): a `#32768` window is caught the
/// moment it is created *and* when it is shown, which is before Windows paints
/// the menu — the `WM_INITMENUPOPUP` path alone runs too late for the first
/// paint (the v2.10.5 retest still showed the light frame).
/// v2.10.16: every `#32768` (main menu and every submenu) is handled; nested
/// events raised while another menu is being styled are queued and drained
/// instead of being dropped by the re-entrancy guard.
unsafe extern "system" fn menu_win_event_proc(
    _hook: *mut c_void,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if hwnd.is_null() || id_object != OBJID_WINDOW || id_child != 0 {
        return;
    }
    if !diag::is_menu_window_class(&class_name_of(hwnd)) {
        return;
    }
    if MENU_EVENT_BUSY.swap(true, Ordering::AcqRel) {
        if let Ok(mut pending) = MENU_PENDING.lock() {
            pending.push((hwnd as usize, event));
        }
        return;
    }
    process_menu_event(hwnd, event);
    loop {
        let next = MENU_PENDING.lock().ok().and_then(|mut pending| pending.pop());
        match next {
            Some((queued_hwnd, queued_event)) => {
                process_menu_event(queued_hwnd as HWND, queued_event);
            }
            None => break,
        }
    }
    MENU_EVENT_BUSY.store(false, Ordering::Release);
}

/// Installs the menu hook once (called from `configure`). `view_dark` seeds the
/// cached dark decision so the very first menu is styled correctly.
pub unsafe fn install_menu_hook(view_dark: bool) {
    MENU_DARK.store(view_dark, Ordering::Relaxed);
    let mut hook = MENU_HOOK.lock().unwrap();
    if hook.is_some() {
        return;
    }
    let installed = SetWinEventHook(
        EVENT_OBJECT_CREATE_EVENT,
        EVENT_OBJECT_SHOW_EVENT,
        null_mut(),
        Some(menu_win_event_proc),
        GetCurrentProcessId(),
        0,
        WINEVENT_OUTOFCONTEXT,
    );
    *hook = Some(installed as usize);
    log(&format!(
        "menu-hook installed={} hook=0x{:x} events=0x{EVENT_OBJECT_CREATE_EVENT:04x}..0x{EVENT_OBJECT_SHOW_EVENT:04x} pid={} dark={} covers_submenus=1",
        (!installed.is_null()) as u8,
        installed as usize,
        GetCurrentProcessId(),
        view_dark as u8
    ));
}

/// Updates the cached dark decision and re-asserts the process policy whenever
/// the app theme or the desktop colour changes.
unsafe fn set_menu_dark(view_dark: bool) {
    MENU_DARK.store(view_dark, Ordering::Relaxed);
}

/// v2.10.5/v2.10.6: run right before a zone's Shell context menu is shown
/// (`WM_CONTEXTMENU`, `WM_INITMENUPOPUP`): re-asserts the process dark policy,
/// flushes the menu themes (ordinal 136) and applies the dark/light DWM frame to
/// every `#32768` window of this thread that already exists. The WinEvent hook
/// covers the ones created later. Logs `menu-theme dark=… flush_ok=…
/// menus=… menu_hwnd=… dwm_dark_hr=… dwm_border_hr=…` plus the full
/// `menu-win-event`-style fields (`style`, `exstyle`, `frame_stripped`,
/// `is_submenu`, `border_px`).
pub unsafe fn prepare_menu_theme(stage: &str) {
    let view_dark = {
        let m = manager().lock().unwrap();
        diag::view_should_use_dark(m.desktop_color, m.theme_dark)
    };
    set_menu_dark(view_dark);
    reassert_process_view_mode();
    let flush_ok = flush_menu_themes();
    let mut menus = thread_menu_windows();
    // v2.10.16: include every tracked menu hwnd still alive (a popup submenu
    // may not be returned by EnumThreadWindows while it is owned by another
    // popup).
    if let Ok(tracked) = MENU_SUBCLASSED.lock() {
        for key in tracked.iter() {
            let hwnd = *key as HWND;
            if IsWindow(hwnd) != 0 && !menus.iter().any(|menu| *menu == hwnd) {
                menus.push(hwnd);
            }
        }
    }
    let border = diag::menu_border_color(view_dark);
    if menus.is_empty() {
        log(&format!(
            "menu-theme stage={stage} dark={} flush_ok={} menus=0 menu_hwnd=none allow_dark=None dwm_dark_hr=none dwm_border_hr=none frame_stripped=0 border=0x{border:06x}",
            view_dark as u8,
            flush_ok as u8
        ));
        return;
    }
    for menu in &menus {
        let report = style_menu_window(*menu, view_dark);
        log(&format!(
            "menu-theme stage={stage} dark={} flush_ok={} menus={} menu_hwnd=0x{:x} is_submenu={} border_px={} allow_dark={:?} dwm_dark_hr=0x{:08x} dwm_border_hr=0x{:08x} frame_stripped={} style=0x{:08x} style_after=0x{:08x} exstyle=0x{:08x} border=0x{border:06x}",
            view_dark as u8,
            flush_ok as u8,
            menus.len(),
            *menu as usize,
            report.is_submenu as u8,
            report.border_px,
            report.allow,
            report.dwm_dark_hr as u32,
            report.dwm_border_hr as u32,
            report.frame_stripped as u8,
            report.style_before,
            report.style_after,
            report.ex_before,
        ));
        if report.frame_stripped || report.dwm_border_hr < 0 {
            log_menu_style("menu-win-event", "prepare", *menu, &report);
        }
    }
}

/// Theme name applied to a Shell-view window class (dark vs light).
/// v2.10.8: the pure mapping (including the SysListView32 →
/// `DarkMode_ItemsView`/`ItemsView` fix) lives in `diag::view_theme_name` so
/// host tests cover it.
fn view_theme_name(class_name: &str, dark: bool, variant: u8) -> &'static str {
    diag::view_theme_name(class_name, dark, variant)
}

/// v2.10.10: per-window memory of the last `SetWindowTheme` we applied
/// (`(block, hwnd) -> (class, theme name)`). Makes [`apply_view_theme`]
/// idempotent and cheap enough to call from every polish pass: already-themed
/// windows are skipped (no `WM_THEMECHANGED` repaint spam), while any window
/// that appeared late — e.g. the rebuilt view's `SysListView32` after a
/// sub-partition switch — gets the same theme on the next pass.
static THEMED_WINDOWS: Mutex<BTreeMap<(u8, usize), (String, String)>> = Mutex::new(BTreeMap::new());

unsafe fn forget_themed_windows(block: u8) {
    if let Ok(mut map) = THEMED_WINDOWS.lock() {
        map.retain(|(b, _), _| *b != block);
    }
}

/// Applies the dark or light uxtheme to the host, view frame and every
/// child window (DirectUIHWND / DUIViewWndClassName / SysListView32 /
/// SysHeader32 / ScrollBar), then forces a `WM_THEMECHANGED` repaint on the
/// windows whose theme actually changed. Logs `bg-theme` with the
/// `SetWindowTheme` HRESULTs and `applied` / `skipped_cached` counts.
unsafe fn apply_view_theme(block: u8, stage: &str, force_log: bool) {
    let (host, view, dark, desktop_color, desktop_source, variant) = {
        let m = manager().lock().unwrap();
        let Some(zone) = m.zones.get(&block) else {
            return;
        };
        (
            zone.host,
            zone.view,
            diag::view_should_use_dark(m.desktop_color, m.theme_dark),
            m.desktop_color,
            m.desktop_color_source,
            zone.theme_variant,
        )
    };
    if host.is_null() || IsWindow(host) == 0 || view.is_null() || IsWindow(view) == 0 {
        return;
    }
    let mut targets = view_window_tree(view);
    targets.push((host, class_name_of(host)));
    let view_class = class_name_of(view);
    let host_allow = allow_dark_mode_for_window(host, dark);
    let mut allow_hits = 0u32;
    let mut themed = 0u32;
    let mut applied = 0u32;
    let mut skipped_cached = 0u32;
    let mut failed = 0u32;
    let mut view_hr: i32 = S_OK;
    let mut first_fail = String::from("none");
    {
        let live: Vec<usize> = targets.iter().map(|(h, _)| *h as usize).collect();
        let mut cache = THEMED_WINDOWS.lock().unwrap();
        // Drop cached entries for this block's dead windows so a reused HWND
        // value can never be mistaken for an already-themed window.
        cache.retain(|(b, hwnd), _| *b != block || live.contains(hwnd));
        for (index, (hwnd, class)) in targets.iter().enumerate() {
            if allow_dark_mode_for_window(*hwnd, dark) == Some(true) {
                allow_hits = allow_hits.saturating_add(1);
            }
            let theme_name = view_theme_name(class, dark, variant);
            let key = (block, *hwnd as usize);
            if let Some((cached_class, cached_theme)) = cache.get(&key) {
                if cached_class == class && cached_theme == theme_name {
                    skipped_cached = skipped_cached.saturating_add(1);
                    themed = themed.saturating_add(1);
                    continue;
                }
            }
            let name_w = wide(theme_name);
            let hr = SetWindowTheme(*hwnd, name_w.as_ptr(), null());
            if index == 0 {
                view_hr = hr;
            }
            if hr >= 0 {
                themed = themed.saturating_add(1);
                applied = applied.saturating_add(1);
                cache.insert(key, (class.clone(), theme_name.to_owned()));
            } else {
                failed = failed.saturating_add(1);
                if first_fail == "none" {
                    first_fail = format!("class={} hr=0x{:08x}", class, hr as u32);
                }
            }
            SendMessageW(*hwnd, WM_THEMECHANGED, 0, 0);
        }
    }
    let state = format!(
        "dark={} variant={variant} targets={} themed={themed} applied={applied} failed={failed}",
        dark as u8,
        targets.len()
    );
    let preferred_mode_ok = {
        let m = manager().lock().unwrap();
        m.preferred_mode_ok
    };
    let changed = {
        let mut m = manager().lock().unwrap();
        match m.zones.get_mut(&block) {
            Some(zone) if zone.last_theme_state != state => {
                zone.last_theme_state = state.clone();
                true
            }
            _ => false,
        }
    };
    if force_log || changed {
        log(&format!(
            "bg-theme block={block} stage={stage} dark={} variant={variant} view_class={view_class} listview_theme={} targets={} themed={themed} applied={applied} skipped_cached={skipped_cached} failed={failed} set_window_theme_hr=0x{:08x} first_fail={first_fail} allow_dark={} allow_dark_hits={allow_hits} preferred_mode_ok={} host_allow={:?} desktop_color={} source={desktop_source}",
            dark as u8,
            diag::view_theme_name("SysListView32", dark, variant),
            targets.len(),
            view_hr as u32,
            allow_hits,
            preferred_mode_ok as u8,
            host_allow,
            match desktop_color {
                Some(c) => format!("0x{c:06x}"),
                None => "none".to_owned(),
            }
        ));
    }
    // v2.10.2: paint every SysListView32 in the view with the real desktop
    // base colour (item text transparent, white/near-black text).
    apply_listview_colors(block, stage, force_log);
    // v2.10.3: mirror the real desktop's icon-label shadow text.
    apply_listview_shadow(block, stage, force_log);
}

/// Paints every `SysListView32` inside the zone view with the real desktop
/// base colour so the native list view melts into the desktop (v2.10.2):
/// - `LVM_SETBKCOLOR` = desktop base colour (the v2.10.1 log read
///   `color=0x9a7d2d` from `COLOR_DESKTOP`, the exact solid desktop colour);
/// - `LVM_SETTEXTBKCOLOR` = `CLR_NONE` (no rectangle behind item labels);
/// - `LVM_SETTEXTCOLOR` = white on a dark desktop, near-black on a light one.
/// Reads back `LVM_GETBKCOLOR` / `LVM_GETTEXTCOLOR` / `LVM_GETTEXTBKCOLOR`,
/// invalidates the list view so the colour shows immediately, and logs
/// `lv-color block=… bk_set=0x… bk_after=0x… text_bk_after=0x… text_after=0x…`
/// whenever the state changes (or when `force_log` is set).
unsafe fn apply_listview_colors(block: u8, stage: &str, force_log: bool) {
    let (view, background) = {
        let m = manager().lock().unwrap();
        let Some(zone) = m.zones.get(&block) else {
            return;
        };
        (zone.view, m.desktop_color.unwrap_or(m.color))
    };
    if view.is_null() || IsWindow(view) == 0 {
        return;
    }
    let list_views: Vec<HWND> = view_window_tree(view)
        .into_iter()
        .filter(|(_, class)| class.eq_ignore_ascii_case("SysListView32"))
        .map(|(hwnd, _)| hwnd)
        .collect();
    let background = background & 0x00ff_ffff;
    let text = diag::lv_text_color_for(background);
    let mut set_ok = 0u32;
    let mut bk_after = 0u32;
    let mut text_after = 0u32;
    let mut text_bk_after = 0u32;
    for lv in &list_views {
        let hr_bk = SendMessageW(*lv, diag::LVM_SETBKCOLOR as u32, 0, background as isize);
        let hr_text_bk = SendMessageW(
            *lv,
            diag::LVM_SETTEXTBKCOLOR as u32,
            0,
            diag::CLR_NONE as isize,
        );
        let hr_text = SendMessageW(*lv, diag::LVM_SETTEXTCOLOR as u32, 0, text as isize);
        if hr_bk != 0 && hr_text_bk != 0 && hr_text != 0 {
            set_ok = set_ok.saturating_add(1);
        }
        bk_after = SendMessageW(*lv, diag::LVM_GETBKCOLOR as u32, 0, 0) as u32;
        text_after = SendMessageW(*lv, diag::LVM_GETTEXTCOLOR as u32, 0, 0) as u32;
        text_bk_after = SendMessageW(*lv, diag::LVM_GETTEXTBKCOLOR as u32, 0, 0) as u32;
        InvalidateRect(*lv, null(), 1);
        UpdateWindow(*lv);
    }
    let state = format!(
        "listviews={} bk_set=0x{background:06x} bk_after=0x{bk_after:06x} text_after=0x{text_after:06x} text_bk_after=0x{text_bk_after:06x}",
        list_views.len()
    );
    let changed = {
        let mut m = manager().lock().unwrap();
        match m.zones.get_mut(&block) {
            Some(zone) if zone.last_lv_color_state != state => {
                zone.last_lv_color_state = state.clone();
                true
            }
            _ => false,
        }
    };
    if force_log || changed {
        log(&format!(
            "lv-color block={block} stage={stage} listviews={} bk_set=0x{background:06x} text_set=0x{text:06x} text_bk_set=0xffffffff bk_after=0x{bk_after:06x} text_bk_after=0x{text_bk_after:06x} text_after=0x{text_after:06x} set_ok={set_ok}",
            list_views.len()
        ));
    }
}

/// Applies the native icon-label shadow style to every `SysListView32` in the
/// zone view so icon labels get the same shadow as the real desktop (v2.10.3
/// semantics, restored in v2.10.5).
///
/// - `LVM_SETEXTENDEDLISTVIEWSTYLE` sets **only** `LVS_EX_TRANSPARENTSHADOWTEXT`
///   and explicitly clears `LVS_EX_TRANSPARENTBKGND`: v2.10.4 also set
///   `LVS_EX_TRANSPARENTBKGND`, which handed every frame's background to the
///   parent chain (`WM_PRINTCLIENT`) and made the real machine flicker. The
///   mask keeps `LVS_EX_DOUBLEBUFFER` and every other bit untouched.
/// - `LVM_SETBKCOLOR(desktop_color)` + `LVM_SETTEXTBKCOLOR(CLR_NONE)` from
///   `apply_listview_colors` paint the solid zero-diff `#2d7c9a` background
///   itself, so no parent repaint is ever requested and the desktop stays
///   still.
/// - Repaints/logs only when a bit actually changed or the state differs from
///   the last logged one, so the 1 s `steady_observe` neither flickers nor
///   spams the log; `initial`/`after-refresh`/`theme-change`/`probe-retry`
///   force a line.
///
/// Log: `lv-shadow block=… stage=… listviews=… desktop_exstyle=0x… spi_shadow=…
/// before_ex=0x… after_ex=0x… shadow_bit=1|0 transparent_bkgnd_bit=0
/// double_buffer=… ex_diff_vs_desktop=0x… …`.
unsafe fn apply_listview_shadow(block: u8, stage: &str, force_log: bool) {
    let (
        view,
        desktop_exstyle,
        desktop_shadow_on,
        desktop_bkgnd,
        spi_shadow,
        reg_shadow,
        want_shadow,
    ) = {
        let m = manager().lock().unwrap();
        let Some(zone) = m.zones.get(&block) else {
            return;
        };
        (
            zone.view,
            m.desktop_lv_exstyle,
            m.desktop_shadow_on,
            m.desktop_transparent_bkgnd,
            m.spi_listview_shadow,
            m.reg_listview_shadow,
            m.want_lv_shadow,
        )
    };
    if view.is_null() || IsWindow(view) == 0 {
        return;
    }
    let list_views: Vec<HWND> = view_window_tree(view)
        .into_iter()
        .filter(|(_, class)| class.eq_ignore_ascii_case("SysListView32"))
        .map(|(hwnd, _)| hwnd)
        .collect();
    let mut before_ex = 0u32;
    let mut after_ex = 0u32;
    let mut shadow_bit = 0u8;
    let mut transparent_bkgnd_bit = 0u8;
    let mut text_bk_after = 0u32;
    let mut applied = 0u32;
    // v2.10.5: enable -> shadow text ON, TRANSPARENTBKGND explicitly OFF.
    let (mask, flags) = diag::shadow_style_mask(want_shadow);
    for (index, lv) in list_views.iter().enumerate() {
        let before = SendMessageW(*lv, diag::LVM_GETEXTENDEDLISTVIEWSTYLE as u32, 0, 0) as u32;
        if index == 0 {
            before_ex = before;
        }
        // Touch the style only when the shadow bit differs from the wanted
        // state or a stale TRANSPARENTBKGND bit (from v2.10.4) is still set.
        let need_style = if want_shadow {
            !diag::has_shadow_text(before) || diag::has_transparent_bkgnd(before)
        } else {
            diag::has_shadow_text(before) || diag::has_transparent_bkgnd(before)
        };
        let mut touched = false;
        if need_style {
            SendMessageW(
                *lv,
                diag::LVM_SETEXTENDEDLISTVIEWSTYLE as u32,
                mask as WPARAM,
                flags as isize,
            );
            touched = true;
        }
        let text_bk = SendMessageW(*lv, diag::LVM_GETTEXTBKCOLOR as u32, 0, 0) as u32;
        if text_bk != diag::CLR_NONE {
            SendMessageW(
                *lv,
                diag::LVM_SETTEXTBKCOLOR as u32,
                0,
                diag::CLR_NONE as isize,
            );
            touched = true;
        }
        if touched {
            applied = applied.saturating_add(1);
            InvalidateRect(*lv, null(), 1);
            UpdateWindow(*lv);
        }
        let after = SendMessageW(*lv, diag::LVM_GETEXTENDEDLISTVIEWSTYLE as u32, 0, 0) as u32;
        after_ex = after;
        shadow_bit = diag::has_shadow_text(after) as u8;
        transparent_bkgnd_bit = diag::has_transparent_bkgnd(after) as u8;
        text_bk_after = SendMessageW(*lv, diag::LVM_GETTEXTBKCOLOR as u32, 0, 0) as u32;
    }
    let state = format!(
        "listviews={} desktop_exstyle=0x{desktop_exstyle:08x} spi_shadow={} want_shadow={} before_ex=0x{before_ex:08x} after_ex=0x{after_ex:08x} shadow_bit={shadow_bit} transparent_bkgnd_bit={transparent_bkgnd_bit} text_bk_after=0x{text_bk_after:08x}",
        list_views.len(),
        spi_shadow as u8,
        want_shadow as u8
    );
    let changed = {
        let mut m = manager().lock().unwrap();
        match m.zones.get_mut(&block) {
            Some(zone) if zone.last_lv_shadow_state != state => {
                zone.last_lv_shadow_state = state;
                true
            }
            _ => false,
        }
    };
    if force_log || changed {
        let diff = desktop_exstyle ^ after_ex;
        log(&format!(
            "lv-shadow block={block} stage={stage} listviews={} desktop_exstyle=0x{desktop_exstyle:08x} spi_shadow={} desktop_shadow_on={} reg_listview_shadow={} transparent_bkgnd={} want_shadow={} before_ex=0x{before_ex:08x} after_ex=0x{after_ex:08x} shadow_bit={shadow_bit} transparent_bkgnd_bit={transparent_bkgnd_bit} double_buffer={} ex_diff_vs_desktop=0x{diff:08x} diff_border_select_0x2000={}/{} border_select={}/{} text_bk_after=0x{text_bk_after:08x} set_ok={applied}",
            list_views.len(),
            spi_shadow as u8,
            desktop_shadow_on as u8,
            match reg_shadow {
                Some(v) => (v as u8).to_string(),
                None => "none".to_owned(),
            },
            desktop_bkgnd as u8,
            want_shadow as u8,
            (after_ex & diag::LVS_EX_DOUBLEBUFFER != 0) as u8,
            ((desktop_exstyle & diag::LVS_EX_DIFF_BIT_0X2000) != 0) as u8,
            ((after_ex & diag::LVS_EX_DIFF_BIT_0X2000) != 0) as u8,
            ((desktop_exstyle & diag::LVS_EX_BORDERSELECT) != 0) as u8,
            ((after_ex & diag::LVS_EX_BORDERSELECT) != 0) as u8,
        ));
    }
}

/// v2.10.10: the single idempotent "polish" pass for one zone view. Called
/// after a view is first created, after every sub-partition switch / recovery
/// rebuild, and from the 1 s observer. Re-asserts everything that makes the
/// view match the first load and the real desktop:
///
/// * process view mode (only when `force_log`, i.e. on creation/switch);
/// * uxtheme per window class — with the per-HWND cache in `apply_view_theme`
///   any list view that appeared late (after a rebuild) still gets
///   `DarkMode_Explorer` / `Explorer` (native icon brightness);
/// * list view colours (`#2d7c9a`, transparent label bg, white text) and the
///   label shadow bit (`LVS_EX_TRANSPARENTSHADOWTEXT`, never TRANSPARENTBKGND);
/// * selection style (`LVS_SHOWSELALWAYS`), chrome (no header / scroll bars /
///   client edge) and the custom-draw parent hook;
/// * the layered host alpha (`SetLayeredWindowAttributes(alpha)`);
/// * a redraw of every list view so the result is visible immediately.
///
/// Logs `subzone-polish block=… stage=… subzone="…" listview_theme=… bg=0x…
/// alpha=… layered=… hooks=drag:…,select:… listviews=… view=0x…` whenever the
/// state changes or `force_log` is set.
unsafe fn polish_zone_view(block: u8, stage: &str, force_log: bool) {
    let (view, host, folder_display, alpha, layered, desktop_color, view_dark, variant) = {
        let m = manager().lock().unwrap();
        let Some(zone) = m.zones.get(&block) else {
            return;
        };
        (
            zone.view,
            zone.host,
            zone.folder_display.clone(),
            zone.alpha,
            zone.layered_active,
            m.desktop_color.unwrap_or(m.color) & 0x00ff_ffff,
            diag::view_should_use_dark(m.desktop_color, m.theme_dark),
            zone.theme_variant,
        )
    };
    if view.is_null() || IsWindow(view) == 0 {
        return;
    }
    if force_log {
        reassert_process_view_mode();
    }
    apply_view_theme(block, stage, force_log);
    enforce_view_chrome(block, stage, force_log);
    enforce_selection_style(block, stage, force_log);
    if layered && !host.is_null() && IsWindow(host) != 0 {
        let _ = SetLayeredWindowAttributes(host, 0, alpha, LWA_ALPHA);
    }
    let list_views: Vec<HWND> = view_window_tree(view)
        .into_iter()
        .filter(|(_, class)| class.eq_ignore_ascii_case("SysListView32"))
        .map(|(hwnd, _)| hwnd)
        .collect();
    for lv in &list_views {
        InvalidateRect(*lv, null(), 0);
        // v2.10.13: repaint each list view right away too (UpdateWindow on the
        // view frame alone does not force child WM_PAINT), so a sub-partition
        // switch shows the polished brightness immediately instead of one tick
        // later.
        UpdateWindow(*lv);
    }
    UpdateWindow(view);
    if stage == "switch" && list_views.is_empty() {
        // v2.10.12: the rebuilt view's SysListView32 is created late — ask the
        // tick loop for a prompt re-polish instead of waiting for the 900 ms
        // observer (which would otherwise leave a dimmer default view).
        request_polish(block);
    }
    // v2.10.12: keep the read-only DI_GETDRAGIMAGE probe on view + children.
    drag_drop::ensure_probe_hooks(block, view);
    let (drag_installed, drag_hooks) = drag_drop::hook_summary(block);
    let select_hooks = selection_draw::parent_hook_count(block);
    let listview_theme = diag::view_theme_name("SysListView32", view_dark, variant);
    let state = format!(
        "subzone=\"{folder_display}\" listview_theme={listview_theme} bg=0x{desktop_color:06x} alpha={alpha} layered={} hooks=drag:{}:{drag_hooks},select:{select_hooks} listviews={}",
        layered as u8,
        drag_installed as u8,
        list_views.len()
    );
    let changed = {
        let mut m = manager().lock().unwrap();
        match m.zones.get_mut(&block) {
            Some(zone) if zone.last_polish_state != state => {
                zone.last_polish_state = state.clone();
                true
            }
            _ => false,
        }
    };
    if force_log || changed {
        log(&format!(
            "subzone-polish block={block} stage={stage} {state} view=0x{:x}",
            view as usize
        ));
    }
}

/// Double-insurance column header hiding + scroll bar / client edge strip.
/// Enumerates the view subtree; any `SysHeader32` (or `*Header*`) window is
/// hidden with `ShowWindow(SW_HIDE)`, and `WS_VSCROLL`/`WS_HSCROLL` plus
/// `WS_EX_CLIENTEDGE`/`WS_EX_STATICEDGE` are removed from the view frame and
/// its DirectUI/ListView/ScrollBar children. Logs once per state change with
/// `header_hidden=1` when a header was actually hidden.
unsafe fn enforce_view_chrome(block: u8, stage: &str, force_log: bool) {
    let view = {
        let m = manager().lock().unwrap();
        m.zones
            .get(&block)
            .map(|zone| zone.view)
            .unwrap_or(null_mut())
    };
    if view.is_null() || IsWindow(view) == 0 {
        return;
    }
    // v2.10.6: keep the zone list views' selection style equal to the real
    // desktop's (LVS_SHOWSELALWAYS off) on every chrome pass.
    enforce_selection_style(block, stage, false);
    // v2.10.9: re-assert the NM_CUSTOMDRAW parent fallback on any list view
    // child that appeared late (after refresh).
    selection_draw::install_parent_hooks(block, view);
    let targets = view_window_tree(view);
    let mut headers_found = 0u32;
    let mut headers_visible = 0u32;
    let mut scroll_style_windows = 0u32;
    let mut edge_windows = 0u32;
    for (hwnd, class) in targets.iter().skip(1) {
        if diag::is_header_class(class) {
            headers_found = headers_found.saturating_add(1);
            if IsWindowVisible(*hwnd) != 0 {
                headers_visible = headers_visible.saturating_add(1);
            }
        }
        if diag::is_chrome_stripped_class(class) || diag::is_header_class(class) {
            let style = GetWindowLongPtrW(*hwnd, GWL_STYLE) as u32;
            if diag::strip_scroll_styles(style) != style {
                scroll_style_windows = scroll_style_windows.saturating_add(1);
            }
            let ex = GetWindowLongPtrW(*hwnd, GWL_EXSTYLE) as u32;
            if diag::strip_view_client_edge(ex) != ex {
                edge_windows = edge_windows.saturating_add(1);
            }
        }
    }
    // The view frame itself is also a chrome target (scroll bars/edges).
    let view_style = GetWindowLongPtrW(view, GWL_STYLE) as u32;
    if diag::strip_scroll_styles(view_style) != view_style {
        scroll_style_windows = scroll_style_windows.saturating_add(1);
    }
    let view_ex = GetWindowLongPtrW(view, GWL_EXSTYLE) as u32;
    if diag::strip_view_client_edge(view_ex) != view_ex {
        edge_windows = edge_windows.saturating_add(1);
    }
    let state = format!(
        "children={} headers={} headers_visible={} scroll_style_windows={} edge_windows={}",
        targets.len().saturating_sub(1),
        headers_found,
        headers_visible,
        scroll_style_windows,
        edge_windows
    );
    let changed = {
        let mut m = manager().lock().unwrap();
        match m.zones.get_mut(&block) {
            Some(zone) if zone.last_chrome_state != state => {
                zone.last_chrome_state = state.clone();
                true
            }
            _ => false,
        }
    };
    if !(force_log || changed) {
        return;
    }
    let mut hidden_headers = 0u32;
    let mut scroll_fixed = 0u32;
    let mut edge_fixed = 0u32;
    for (hwnd, class) in targets.iter().skip(1) {
        if diag::is_header_class(class) && IsWindowVisible(*hwnd) != 0 {
            ShowWindow(*hwnd, SW_HIDE);
            hidden_headers = hidden_headers.saturating_add(1);
        }
        if diag::is_chrome_stripped_class(class) || diag::is_header_class(class) {
            let style = GetWindowLongPtrW(*hwnd, GWL_STYLE) as u32;
            let new_style = diag::strip_scroll_styles(style);
            if new_style != style {
                SetWindowLongPtrW(*hwnd, GWL_STYLE, new_style as isize);
                SetWindowPos(
                    *hwnd,
                    null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
                scroll_fixed = scroll_fixed.saturating_add(1);
            }
            let ex = GetWindowLongPtrW(*hwnd, GWL_EXSTYLE) as u32;
            let new_ex = diag::strip_view_client_edge(ex);
            if new_ex != ex {
                SetWindowLongPtrW(*hwnd, GWL_EXSTYLE, new_ex as isize);
                SetWindowPos(
                    *hwnd,
                    null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
                edge_fixed = edge_fixed.saturating_add(1);
            }
        }
    }
    if diag::strip_scroll_styles(view_style) != view_style {
        SetWindowLongPtrW(
            view,
            GWL_STYLE,
            diag::strip_scroll_styles(view_style) as isize,
        );
        SetWindowPos(
            view,
            null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
        scroll_fixed = scroll_fixed.saturating_add(1);
    }
    if diag::strip_view_client_edge(view_ex) != view_ex {
        SetWindowLongPtrW(
            view,
            GWL_EXSTYLE,
            diag::strip_view_client_edge(view_ex) as isize,
        );
        SetWindowPos(
            view,
            null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
        edge_fixed = edge_fixed.saturating_add(1);
    }
    log(&format!(
        "view-chrome block={block} stage={stage} view_class={} children={} header_hidden={} headers_found={headers_found} headers_visible_before={headers_visible} scroll_styles_stripped={scroll_fixed} client_edge_stripped={edge_fixed} style=0x{view_style:08x} exstyle=0x{view_ex:08x}",
        class_name_of(view),
        targets.len().saturating_sub(1),
        (hidden_headers > 0) as u8
    ));
}

// ---------------------------------------------------------------------------
// v2.10.6/v2.10.7: selection highlight and blur clearing.
// ---------------------------------------------------------------------------

/// Every `SysListView32` inside a zone's view subtree (empty for a DirectUI
/// view, which has no list view to restyle).
unsafe fn zone_list_views(block: u8) -> Vec<HWND> {
    let view = {
        let m = manager().lock().unwrap();
        m.zones
            .get(&block)
            .map(|zone| zone.view)
            .unwrap_or(null_mut())
    };
    if view.is_null() || IsWindow(view) == 0 {
        return Vec::new();
    }
    view_window_tree(view)
        .into_iter()
        .filter(|(_, class)| class.eq_ignore_ascii_case("SysListView32"))
        .map(|(hwnd, _)| hwnd)
        .collect()
}

/// v2.10.7: keeps `LVS_SHOWSELALWAYS` **set** on every zone list view so the
/// selection highlight is always painted at the real desktop's visibility.
///
/// v2.10.6 cleared this bit: on the real machine the zone then showed an
/// almost invisible selection because the custom focus model arms a zone
/// without guaranteeing the list view holds the OS keyboard focus. Residual
/// highlights are now removed explicitly (`clear_zone_selection` on zone
/// switch / real blur / disarm / focus-left tick), not by suppressing the
/// paint. Logs `lv-sel-style block=… stage=… listviews=N
/// showselalways_before=… showselalways_after=1 set=N style=… style_after=…
/// desktop_style=0x… desktop_showselalways=…`.
unsafe fn enforce_selection_style(block: u8, stage: &str, force_log: bool) {
    let list_views = zone_list_views(block);
    if list_views.is_empty() {
        return;
    }
    let mut before_bit = 0u8;
    let mut set_count = 0u32;
    let mut style_first = 0u32;
    let mut style_first_after = 0u32;
    for (index, lv) in list_views.iter().enumerate() {
        let style = GetWindowLongPtrW(*lv, GWL_STYLE) as u32;
        let fixed = diag::ensure_show_sel_always(style);
        if index == 0 {
            style_first = style;
            style_first_after = fixed;
            before_bit = diag::has_show_sel_always(style) as u8;
        }
        if fixed != style {
            SetWindowLongPtrW(*lv, GWL_STYLE, fixed as isize);
            set_count = set_count.saturating_add(1);
        }
    }
    let state = format!(
        "listviews={} showselalways_before={before_bit} set={set_count} style=0x{style_first:08x} style_after=0x{style_first_after:08x}",
        list_views.len()
    );
    let changed = {
        let mut m = manager().lock().unwrap();
        match m.zones.get_mut(&block) {
            Some(zone) if zone.last_sel_style_state != state => {
                zone.last_sel_style_state = state.clone();
                true
            }
            _ => false,
        }
    };
    if force_log || changed {
        let (desktop_style, desktop_exstyle) = {
            let m = manager().lock().unwrap();
            (m.desktop_lv_style, m.desktop_lv_exstyle)
        };
        log(&format!(
            "lv-sel-style block={block} stage={stage} listviews={} showselalways_before={before_bit} showselalways_after=1 set={set_count} style=0x{style_first:08x} style_after=0x{style_first_after:08x} desktop_style=0x{desktop_style:08x} desktop_showselalways={} desktop_exstyle=0x{desktop_exstyle:08x}",
            list_views.len(),
            diag::has_show_sel_always(desktop_style) as u8,
        ));
    }
}

/// Grace period after a click inside a zone during which a transient blur
/// (`reason=blur` / `stale-focus`) must not clear that zone's selection: focus
/// has not settled yet right after the click.
const SELECTION_CLICK_GRACE_MS: u64 = 500;
/// `now_ms()` at the last `engage_keyboard_focus` (a click inside a zone).
static LAST_ZONE_CLICK_MS: AtomicU64 = AtomicU64::new(0);

/// v2.10.12: blocks whose view noticed a late/rebuilt child window
/// (`WM_PARENTNOTIFY`/`WM_WINDOWPOSCHANGED`/`WM_SHOWWINDOW`) or whose switch
/// polish found no `SysListView32` yet. `tick()` consumes these bits before
/// its 900 ms throttle and immediately runs `polish_zone_view(block, "child-created", true)`
/// so a rebuilt sub-partition view gets its theme / colours / shadow / hooks
/// back within the same second instead of showing a dimmer default view.
static PENDING_POLISH: AtomicU32 = AtomicU32::new(0);

fn request_polish(block: u8) {
    PENDING_POLISH.fetch_or(1u32 << block.min(31), Ordering::Relaxed);
}

fn take_pending_polish() -> Vec<u8> {
    let bits = PENDING_POLISH.swap(0, Ordering::Relaxed);
    let mut blocks = Vec::new();
    let mut b = 0u8;
    while b < 32 {
        if bits & (1u32 << b) != 0 {
            blocks.push(b);
        }
        b += 1;
    }
    blocks
}
const VK_LBUTTON_KEY: u32 = 0x01;
const VK_RBUTTON_KEY: u32 = 0x02;

/// Clears a zone's residual selection/focus highlight so only the focused zone
/// shows selected icons, matching the real desktop.
///
/// Skipped while a popup menu is open (the right-click selection must survive
/// the menu that was opened on it) and during the short post-click grace
/// period for transient `blur` clears. Logs `sel-clear block=… count=…
/// reason=…`.
unsafe fn clear_zone_selection(block: u8, reason: &str) {
    let attached_thread = manager().lock().unwrap().focus.attached_thread();
    let my_thread = GetCurrentThreadId();
    if menu_in_mode_for_threads(&[my_thread, attached_thread]) {
        log(&format!(
            "sel-clear block={block} skipped=menu-in-mode reason={reason}"
        ));
        return;
    }
    let transient_reason = reason == "blur" || reason == "stale-focus";
    if transient_reason
        && now_ms().saturating_sub(LAST_ZONE_CLICK_MS.load(Ordering::Relaxed))
            < SELECTION_CLICK_GRACE_MS
    {
        log(&format!(
            "sel-clear block={block} skipped=recent-click reason={reason} grace_ms={SELECTION_CLICK_GRACE_MS}"
        ));
        return;
    }
    let list_views = zone_list_views(block);
    if list_views.is_empty() {
        log(&format!(
            "sel-clear block={block} count=0 listviews=0 reason={reason} method=none skipped=no-listview"
        ));
        return;
    }
    let mut count = 0i64;
    let mut cleared = 0u32;
    for lv in list_views.iter() {
        let selected = SendMessageW(*lv, diag::LVM_GETSELECTEDCOUNT_MSG, 0, 0);
        count = count.saturating_add(selected as i64);
        let mut item = diag::LvItemW::clear_all_selection();
        let _ = SendMessageW(
            *lv,
            diag::LVM_SETITEMSTATE_MSG,
            usize::MAX,
            &mut item as *mut diag::LvItemW as isize,
        );
        cleared = cleared.saturating_add(1);
    }
    if count > 0 {
        log(&format!(
            "sel-clear block={block} count={count} listviews={} reason={reason} cleared={cleared} method=lvm-setitemstate state_mask=0x{:x}",
            list_views.len(),
            diag::LVIS_SELECTED_BIT | diag::LVIS_FOCUSED_BIT
        ));
    }
}

/// v2.10.7: the window that currently owns keyboard focus, preferring this
/// thread's `GetFocus()` and falling back to the foreground thread's
/// `GUIThreadInfo.hwndFocus` (the input queues are attached while armed).
unsafe fn current_focus_window() -> HWND {
    let focused = GetFocus();
    if !focused.is_null() {
        return focused;
    }
    let fg = GetForegroundWindow();
    if fg.is_null() {
        return null_mut();
    }
    let tid = GetWindowThreadProcessId(fg, null_mut());
    if tid == 0 {
        return null_mut();
    }
    let mut info: GUITHREADINFO = zeroed();
    info.cbSize = size_of::<GUITHREADINFO>() as u32;
    if GetGUIThreadInfo(tid, &mut info) != 0 {
        info.hwndFocus
    } else {
        null_mut()
    }
}

/// True when `hwnd` is this zone's host or inside its host/view subtree.
unsafe fn hwnd_in_own_zone_frame(block: u8, hwnd: HWND) -> bool {
    if hwnd.is_null() {
        return false;
    }
    let (host, view) = {
        let m = manager().lock().unwrap();
        match m.zones.get(&block) {
            Some(zone) => (zone.host, zone.view),
            None => return false,
        }
    };
    (!host.is_null() && (hwnd == host || IsChild(host, hwnd) != 0))
        || (!view.is_null() && (hwnd == view || IsChild(view, hwnd) != 0))
}

/// v2.10.7: drops a zone's selection when focus has genuinely left its tree
/// (clicked the real desktop, another zone, the top bar or another app).
/// Called from the 900 ms steady tick: never while a mouse button is held
/// (selection drag / OLE drag in progress) and never during the post-click
/// grace period; `clear_zone_selection` itself skips open menus.
unsafe fn clear_stale_zone_selection(block: u8) {
    if key_is_down(VK_LBUTTON_KEY) || key_is_down(VK_RBUTTON_KEY) {
        return;
    }
    let list_views = zone_list_views(block);
    if list_views.is_empty() {
        return;
    }
    let any_selected = list_views
        .iter()
        .any(|lv| SendMessageW(*lv, diag::LVM_GETSELECTEDCOUNT_MSG, 0, 0) > 0);
    if !any_selected {
        return;
    }
    let focus = current_focus_window();
    if hwnd_in_own_zone_frame(block, focus) {
        return;
    }
    clear_zone_selection(block, "stale-focus");
}

/// Current grid spacing of a live view in pixels, when the view reports it.
unsafe fn view_spacing_px(fv: *mut c_void) -> Option<(i32, i32)> {
    if fv.is_null() {
        return None;
    }
    let vtbl = *(fv as *const *const IFolderView2Vtbl);
    let mut spacing = POINT { x: 0, y: 0 };
    let hr = ((*vtbl).get_spacing)(fv, &mut spacing);
    if hr >= 0 && diag::is_plausible_spacing(spacing.x, spacing.y) {
        Some((spacing.x, spacing.y))
    } else {
        None
    }
}

/// Current grid spacing of a live view: `IFolderView2::GetSpacing` first,
/// else `LVM_GETITEMSPACING` on the zone's `SysListView32` children.
unsafe fn live_view_spacing(fv: *mut c_void, list_views: &[HWND]) -> Option<(i32, i32)> {
    if let Some(spacing) = view_spacing_px(fv) {
        return Some(spacing);
    }
    for lv in list_views {
        let raw = SendMessageW(*lv, LVM_GETITEMSPACING, 0, 0) as u32;
        let (cx, cy) = diag::unpack_item_spacing(raw);
        if diag::is_plausible_spacing(cx, cy) {
            return Some((cx, cy));
        }
    }
    None
}

/// Aligns the zone's native view with the real desktop: sets the view mode to
/// icon view with the desktop's logical icon size (`SetViewModeAndIconSize`,
/// which takes the 100% size) and applies the desktop icon spacing where the
/// view supports it (`LVM_SETICONSPACING` on a classic `SysListView32`; the
/// Windows 11 `DirectUIHWND` items view has no list view message setter, which
/// is logged honestly).
///
/// v2.10.2: `LVM_SETICONSPACING` is scaled a second time inside the Shell view
/// (`after = req × view_dpi / 96`), so the request is pre-divided by the DPI
/// scale (`diag::spacing_for_lvm_setter`: (115,147) at 144 DPI → (77,98)), the
/// spacing is read back immediately and, if either axis is still more than
/// 2 px off target, one closed-loop correction (`req × target / after`) is
/// sent (at most one retry). `req_initial`, `req_final`, `scale_detected`,
/// `after_spacing`, `match_x` and `match_y` are all logged.
unsafe fn apply_desktop_alignment(
    block: u8,
    fv: *mut c_void,
    view: HWND,
    zone_dpi: u32,
    stage: &str,
) -> String {
    if fv.is_null() {
        return format!("desktop-align block={block} stage={stage} skipped=no-fv");
    }
    let vtbl = *(fv as *const *const IFolderView2Vtbl);
    let mut before_mode: i32 = 0;
    let mut before_icon: i32 = 0;
    let hr_before_vm =
        ((*vtbl).get_view_mode_and_icon_size)(fv, &mut before_mode, &mut before_icon);
    let before_spacing = view_spacing_px(fv);
    let dm = read_desktop_view_metrics();
    // Icon size: desktop conversion when measurable, else the Bags registry
    // value, else the 48 DIP Shell default. Always sent as the 100% logical
    // size — Windows scales it once to the zone DPI (48 DIP → 72 px at 144
    // DPI), so the icon itself is never doubled.
    let target_icon_dip = dm.icon_size_dip.unwrap_or(diag::DEFAULT_DESKTOP_ICON_DIP);
    let icon_source = dm.icon_source;
    let set_hr: Hr;
    let mut mode_request = "set_view_mode_and_icon_size";
    let vm_hr = ((*vtbl).set_view_mode_and_icon_size)(fv, diag::FVM_ICON, target_icon_dip);
    if vm_hr >= 0 {
        set_hr = vm_hr;
    } else {
        set_hr = ((*vtbl).set_current_view_mode)(fv, diag::FVM_ICON as u32);
        mode_request = "set_current_view_mode_fallback";
    }
    let target_spacing = dm.spacing_px.map(|(sx, sy)| {
        (
            diag::scale_spacing_between_dpis(sx, dm.dpi, zone_dpi),
            diag::scale_spacing_between_dpis(sy, dm.dpi, zone_dpi),
        )
    });
    let mut spacing_apply = "skipped_no_target".to_owned();
    let mut spacing_ret: isize = 0;
    let mut spacing_retry_ret: isize = 0;
    let mut retried = 0u8;
    let mut req_initial: Option<(i32, i32)> = None;
    let mut req_final: Option<(i32, i32)> = None;
    let mut scale_detected = (0.0f64, 0.0f64);
    let mut list_views: Vec<HWND> = Vec::new();
    for (hwnd, class) in view_window_tree(view) {
        if class.eq_ignore_ascii_case("SysListView32") {
            list_views.push(hwnd);
        }
    }
    let mut after_spacing = live_view_spacing(fv, &list_views);
    if let Some((cx, cy)) = target_spacing {
        if !list_views.is_empty() {
            // Pre-divide by view_dpi/96: the Shell list view multiplies the
            // setter argument by that scale again internally.
            let req0 = diag::spacing_for_lvm_setter((cx, cy), zone_dpi);
            req_initial = Some(req0);
            req_final = Some(req0);
            let packed = diag::pack_icon_spacing(req0.0, req0.1) as isize;
            for lv in &list_views {
                spacing_ret = SendMessageW(*lv, LVM_SETICONSPACING, 0, packed);
            }
            spacing_apply = "lvm_set_icon_spacing_syslistview32".to_owned();
            after_spacing = live_view_spacing(fv, &list_views);
            // Closed-loop check: at most one correction from the measured
            // ratio `req × target / after`; never loops.
            match diag::closed_loop_spacing_correction((cx, cy), req0, after_spacing) {
                Some(retry) => {
                    retried = 1;
                    req_final = Some(retry.req);
                    scale_detected = retry.scale;
                    let packed2 = diag::pack_icon_spacing(retry.req.0, retry.req.1) as isize;
                    for lv in &list_views {
                        spacing_retry_ret = SendMessageW(*lv, LVM_SETICONSPACING, 0, packed2);
                    }
                    spacing_apply = "lvm_set_icon_spacing_syslistview32_closed_loop".to_owned();
                    after_spacing = live_view_spacing(fv, &list_views);
                }
                None => {
                    if let Some(after) = after_spacing {
                        scale_detected = diag::spacing_scale(req0, after);
                    }
                }
            }
        } else {
            // DirectUI items view has no LVM_SETICONSPACING handler and its
            // spacing follows SetViewModeAndIconSize. Send once so the log
            // records the honest return value.
            if let Some((dui, _)) = view_window_tree(view)
                .into_iter()
                .find(|(_, class)| class.eq_ignore_ascii_case("DirectUIHWND"))
            {
                let packed = diag::pack_icon_spacing(cx, cy) as isize;
                spacing_ret = SendMessageW(dui, LVM_SETICONSPACING, 0, packed);
                spacing_apply = "unsupported_directui_no_lvm_setter".to_owned();
            } else {
                spacing_apply = "skipped_no_listview_or_directui".to_owned();
            }
        }
    }
    let mut after_mode: i32 = 0;
    let mut after_icon: i32 = 0;
    let hr_after_vm = ((*vtbl).get_view_mode_and_icon_size)(fv, &mut after_mode, &mut after_icon);
    if list_views.is_empty() {
        after_spacing = view_spacing_px(fv);
    }
    let (match_x, match_y) = target_spacing
        .map(|target| diag::spacing_matches(target, after_spacing))
        .unwrap_or((false, false));
    format!(
        "desktop-align block={block} stage={stage} desktop_lv_source={} desktop_dpi={} desktop_spacing={:?} spacing_source={} window_metrics_twips_px={:?} desktop_icon_px={:?} target_icon_dip={:?} target_icon_source={icon_source} zone_dpi={zone_dpi} target_spacing_px={:?} mode_request={mode_request} set_hr=0x{:08x} spacing_apply={spacing_apply} spacing_ret=0x{:x} spacing_retry_ret=0x{:x} retried={retried} req_initial={:?} req_final={:?} scale_detected=({:.2},{:.2}) before_spacing={:?} after_spacing={:?} before_view=(mode={before_mode},icon={before_icon},hr=0x{:08x}) after_view=(mode={after_mode},icon={after_icon},hr=0x{:08x}) match_x={} match_y={}",
        dm.listview_source,
        dm.dpi,
        dm.spacing_px,
        dm.spacing_source,
        dm.window_metrics_px,
        dm.icon_px,
        target_icon_dip,
        target_spacing,
        set_hr as u32,
        spacing_ret,
        spacing_retry_ret,
        req_initial,
        req_final,
        scale_detected.0,
        scale_detected.1,
        before_spacing,
        after_spacing,
        hr_before_vm as u32,
        hr_after_vm as u32,
        match_x as u8,
        match_y as u8
    )
}

/// Logs a `grid-align` line for a measurement that could not be made
/// (no list view / no items yet), deduped by state and forced when asked.
unsafe fn log_grid_align_skipped(block: u8, stage: &str, reason: &str, force_log: bool) {
    let state = format!("skipped={reason}");
    let changed = {
        let mut m = manager().lock().unwrap();
        match m.zones.get_mut(&block) {
            Some(zone) if zone.last_grid_state != state => {
                zone.last_grid_state = state;
                true
            }
            _ => false,
        }
    };
    if force_log || changed {
        log(&format!(
            "grid-align block={block} stage={stage} apply=skipped reason={reason}"
        ));
    }
}

/// One list-view item's grid-column measurement (v2.10.4).
#[derive(Clone, Copy)]
struct ItemGridMeasure {
    icon_rect: Option<RECT>,
    bounds_rect: Option<RECT>,
    label_rect: Option<RECT>,
    center_scr_x: i32,
    center_source: &'static str,
}

/// Measures one list-view item's real column centre: `LVM_GETITEMRECT(LVIR_ICON)`
/// → `(left + right) / 2` (`diag::rect_center_x`) → `ClientToScreen`, falling
/// back to `LVM_GETITEMPOSITION` + icon edge when the icon rectangle is not
/// available. Also reads `LVIR_BOUNDS` / `LVIR_LABEL` for the log.
unsafe fn measure_item_grid_column(
    lv: HWND,
    index: i32,
    pos_x: i32,
    _pos_y: i32,
    fallback_icon_px: i32,
) -> ItemGridMeasure {
    let icon_rect = read_item_rect(lv, index, diag::LVIR_ICON);
    let bounds_rect = read_item_rect(lv, index, diag::LVIR_BOUNDS);
    let label_rect = read_item_rect(lv, index, diag::LVIR_LABEL);
    let item_scr_x = screen_x_of(lv, pos_x).unwrap_or(pos_x);
    let (center_scr_x, center_source) = match icon_rect.and_then(|rc| rect_center_screen_x(lv, &rc))
    {
        Some(center) => (center, "icon_rect"),
        None => (
            diag::column_center_x(item_scr_x, fallback_icon_px),
            "position_fallback",
        ),
    };
    ItemGridMeasure {
        icon_rect,
        bounds_rect,
        label_rect,
        center_scr_x,
        center_source,
    }
}

/// Aligns the zone view's grid origin with the real desktop grid (v2.10.4).
///
/// v2.10.3 used `LVM_GETITEMPOSITION + icon_px/2`, which reported only
/// `dx=-1` while the screenshot showed the zone icons still 5–6 px right of
/// the real desktop. v2.10.4 measures the **real icon rectangle**
/// `LVM_GETITEMRECT(LVIR_ICON)` of desktop item 0 and of the zone's leftmost
/// item, takes its horizontal centre `(left + right) / 2` in screen
/// coordinates (cross-process safe for explorer.exe via `ItemPositionReader`:
/// remote `RECT` preset with `left = LVIR_ICON` through `WriteProcessMemory`),
/// and feeds the two centres to `diag::grid_origin_offset_px` with the
/// desktop pitch. `LVIR_BOUNDS` / `LVIR_LABEL` / `LVM_GETITEMPOSITION` are
/// logged side by side so any left/width mismatch is pinned down directly;
/// if `LVM_GETITEMRECT` fails on either side the old position-based centre is
/// used as fallback.
///
/// A correction within 1..=24 px is applied by moving the whole `view_hwnd`
/// inside the host client area (`diag::grid_shifted_view_geometry`, negative X
/// allowed, host clips), so icons, labels and hit-testing all shift together.
/// v2.10.5: left safety (`diag::grid_shift_left_safe`) is judged on the real
/// icon image left edge (`LVIR_ICON`) minus the host left edge
/// (`left_room_icon`); the bounds/label-based room is kept only for the log
/// as `left_room_bounds` (the v2.10.4 `left_room=4` that blocked `dx=-5` by
/// 1 px was the transparent `LVIR_BOUNDS` padding). After the move the
/// leftmost item's `LVIR_ICON` centre is re-read (`after_center_x`,
/// `after_dx`) and at most `diag::GRID_ALIGN_MAX_ATTEMPTS` live moves are
/// made per view.
///
/// Log: `grid-align block=… stage=… desktop_pos_x=… desktop_icon_rect=…
/// desktop_bounds_rect=… desktop_label_rect=… desktop_center_x=…
/// zone_pos_x=… zone_icon_rect=… zone_bounds_rect=… zone_label_rect=…
/// zone_center_x=… dx=… offset_before=… offset_after=… after_center_x=…
/// after_dx=… apply=…`.
unsafe fn apply_grid_origin_alignment(block: u8, stage: &str, force_log: bool) {
    let (host, view, fv, offset_before, attempts) = {
        let m = manager().lock().unwrap();
        let Some(zone) = m.zones.get(&block) else {
            return;
        };
        (
            zone.host,
            zone.view,
            zone.folder_view2,
            zone.grid_offset_x,
            zone.grid_align_attempts,
        )
    };
    if host.is_null() || IsWindow(host) == 0 || view.is_null() || IsWindow(view) == 0 {
        return;
    }
    let zone_list_views: Vec<HWND> = view_window_tree(view)
        .into_iter()
        .filter(|(_, class)| class.eq_ignore_ascii_case("SysListView32"))
        .map(|(hwnd, _)| hwnd)
        .collect();
    let Some(&zone_lv) = zone_list_views.first() else {
        log_grid_align_skipped(block, stage, "no-zone-listview", force_log);
        return;
    };
    let (desktop_lv, _desktop_src) = find_desktop_list_view();
    if desktop_lv.is_null() || IsWindow(desktop_lv) == 0 {
        log_grid_align_skipped(block, stage, "no-desktop-listview", force_log);
        return;
    }
    // Column pitch from the real desktop list view (already physical px at
    // the desktop DPI); fall back to the zone view's live spacing.
    let raw_spacing = SendMessageW(desktop_lv, LVM_GETITEMSPACING, 0, 0) as u32;
    let (desktop_spacing_x, desktop_spacing_y) = diag::unpack_item_spacing(raw_spacing);
    let spacing_x = if diag::is_plausible_spacing(desktop_spacing_x, desktop_spacing_y) {
        desktop_spacing_x
    } else {
        match live_view_spacing(fv, &zone_list_views) {
            Some((cx, _)) if cx > 0 => cx,
            _ => {
                log_grid_align_skipped(block, stage, "no-spacing", force_log);
                return;
            }
        }
    };
    let Some((zone_index, zone_item_x, zone_item_y)) = listview_leftmost_item(zone_lv) else {
        log_grid_align_skipped(block, stage, "no-zone-items", force_log);
        return;
    };
    // Real desktop: item 0 through the cross-process-safe reader. Any item
    // sits on a desktop grid column, so item 0 is a valid grid reference; the
    // zone side uses its leftmost column for robustness.
    let desktop_count = SendMessageW(desktop_lv, diag::LVM_GETITEMCOUNT as u32, 0, 0) as i32;
    if desktop_count <= 0 {
        log_grid_align_skipped(block, stage, "no-desktop-items", force_log);
        return;
    }
    let desktop_pos = listview_item_position(desktop_lv, 0);
    let desktop_icon_probe = read_item_rect(desktop_lv, 0, diag::LVIR_ICON);
    if desktop_pos.is_none() && desktop_icon_probe.is_none() {
        log_grid_align_skipped(block, stage, "no-desktop-item0-position", force_log);
        return;
    }
    let zone_lv_scr_x = screen_x_of(zone_lv, 0).unwrap_or(0);
    let zone_item_scr_x = screen_x_of(zone_lv, zone_item_x).unwrap_or(zone_lv_scr_x + zone_item_x);
    let host_left_scr_x = screen_x_of(host, 0).unwrap_or(0);
    let desktop_item_scr_x = desktop_pos
        .and_then(|(x, _)| screen_x_of(desktop_lv, x))
        .unwrap_or(0);
    let desktop_dpi = GetDpiForWindow(desktop_lv).max(96);
    let zone_dpi = GetDpiForWindow(zone_lv).max(96);
    // Icon edge for the fallback column-centre conversion: real image list
    // first, else the Explorer Bags icon size, else the 48 DIP Shell default.
    let icon_dip = read_desktop_bags_icon_size().unwrap_or(diag::DEFAULT_DESKTOP_ICON_DIP);
    let desktop_icon_px =
        listview_icon_edge_px(desktop_lv).unwrap_or_else(|| diag::dip_to_px(icon_dip, desktop_dpi));
    let zone_icon_px =
        listview_icon_edge_px(zone_lv).unwrap_or_else(|| diag::dip_to_px(icon_dip, zone_dpi));
    let (desktop_item_x, desktop_item_y) = desktop_pos.unwrap_or((-1, -1));
    let desktop_measure = measure_item_grid_column(
        desktop_lv,
        0,
        desktop_item_x,
        desktop_item_y,
        desktop_icon_px,
    );
    let zone_measure =
        measure_item_grid_column(zone_lv, zone_index, zone_item_x, zone_item_y, zone_icon_px);
    let desktop_center_scr_x = desktop_measure.center_scr_x;
    let zone_center_scr_x = zone_measure.center_scr_x;
    let dx = diag::grid_origin_offset_px(desktop_center_scr_x, zone_center_scr_x, spacing_x);
    // v2.10.5: left safety is decided by the real ICON image left edge
    // (`LVIR_ICON`) relative to the host left edge, never by the transparent
    // LVIR_BOUNDS/LVIR_LABEL padding. Real machine v2.10.4 measured dx=-5
    // with a bounds-based left_room=4 (4 + (-5) = -1), so the correction was
    // rejected by 1 px; the icon edge leaves room for the shift (with up to
    // GRID_LEFT_SOFT_MARGIN_PX=2 px of padding overhang allowed).
    let icon_left_scr_x = zone_measure
        .icon_rect
        .and_then(|rc| screen_x_of(zone_lv, rc.left))
        .unwrap_or(zone_item_scr_x);
    let left_room_icon = icon_left_scr_x - host_left_scr_x;
    let mut zone_left_edge_scr_x = zone_item_scr_x;
    for rc in [zone_measure.icon_rect, zone_measure.label_rect]
        .into_iter()
        .flatten()
    {
        if let Some(x) = screen_x_of(zone_lv, rc.left) {
            zone_left_edge_scr_x = zone_left_edge_scr_x.min(x);
        }
    }
    let left_room_bounds = zone_left_edge_scr_x - host_left_scr_x;
    let left_safe = diag::grid_shift_left_safe(dx, left_room_icon);
    let mut offset_after = offset_before;
    let mut after_center_scr_x: Option<i32> = None;
    let mut after_dx: Option<i32> = None;
    let mut after_icon_rect: Option<RECT> = None;
    let apply: &str;
    let mut stable = true;
    if dx == 0 {
        apply = "aligned";
    } else if !left_safe {
        apply = "skipped_left_safe";
    } else if attempts >= diag::GRID_ALIGN_MAX_ATTEMPTS {
        apply = "skipped_max_attempts";
    } else {
        let mut rc: RECT = zeroed();
        if GetClientRect(host, &mut rc) != 0 {
            let host_w = (rc.right - rc.left).max(1);
            let host_h = (rc.bottom - rc.top).max(1);
            offset_after = offset_before + dx;
            let (x, w) = diag::grid_shifted_view_geometry(host_w, offset_after);
            SetWindowPos(
                view,
                null_mut(),
                x,
                0,
                w,
                host_h,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            {
                let mut m = manager().lock().unwrap();
                if let Some(zone) = m.zones.get_mut(&block) {
                    zone.grid_offset_x = offset_after;
                    zone.grid_align_attempts = attempts.saturating_add(1);
                }
            }
            // Verify the move by re-reading the leftmost zone item's real
            // icon rectangle (LVIR_ICON) through LVM_GETITEMRECT.
            if let Some((after_index, after_item_x, after_item_y)) = listview_leftmost_item(zone_lv)
            {
                let after_measure = measure_item_grid_column(
                    zone_lv,
                    after_index,
                    after_item_x,
                    after_item_y,
                    zone_icon_px,
                );
                let adx = diag::grid_origin_offset_px(
                    desktop_center_scr_x,
                    after_measure.center_scr_x,
                    spacing_x,
                );
                after_center_scr_x = Some(after_measure.center_scr_x);
                after_dx = Some(adx);
                after_icon_rect = after_measure.icon_rect;
                stable = adx == 0;
            } else {
                stable = false;
            }
            apply = if stable { "moved" } else { "moved_unverified" };
            InvalidateRect(view, null(), 0);
            UpdateWindow(view);
        } else {
            apply = "skipped_no-client-rect";
        }
    }
    let center_source = match (desktop_measure.center_source, zone_measure.center_source) {
        ("icon_rect", "icon_rect") => "icon_rect_both",
        ("icon_rect", _) => "icon_rect_desktop_only",
        (_, "icon_rect") => "icon_rect_zone_only",
        _ => "position_fallback_both",
    };
    let state = format!(
        "desktop_center_x={desktop_center_scr_x} zone_center_x={zone_center_scr_x} center_source={center_source} spacing_x={spacing_x} dx={dx} apply={apply} offset_after={offset_after} after_center_x={after_center_scr_x:?} after_dx={after_dx:?} left_room_icon={left_room_icon} left_room_bounds={left_room_bounds} left_safe={}",
        left_safe as u8
    );
    let changed = {
        let mut m = manager().lock().unwrap();
        match m.zones.get_mut(&block) {
            Some(zone) if zone.last_grid_state != state => {
                zone.last_grid_state = state;
                zone.grid_align_stable = stable;
                true
            }
            Some(zone) => {
                zone.grid_align_stable = stable;
                false
            }
            None => false,
        }
    };
    if force_log || changed {
        log(&format!(
            "grid-align block={block} stage={stage} center_source={center_source} desktop_pos_x={desktop_item_x} desktop_pos_y={desktop_item_y} desktop_icon_rect={} desktop_bounds_rect={} desktop_label_rect={} desktop_center_x={desktop_center_scr_x} desktop_col0_scr_x={desktop_center_scr_x} desktop_col0_left_scr_x={desktop_item_scr_x} desktop_icon_px={desktop_icon_px} desktop_spacing_x={desktop_spacing_x} zone_index={zone_index} zone_pos_x={zone_item_x} zone_pos_y={zone_item_y} zone_icon_rect={} zone_bounds_rect={} zone_label_rect={} zone_center_x={zone_center_scr_x} zone_lv_scr_x={zone_lv_scr_x} zone_col0_scr_x={zone_center_scr_x} zone_col0_left_scr_x={zone_item_scr_x} zone_host_left_scr_x={host_left_scr_x} spacing_x={spacing_x} icon_px=({desktop_icon_px},{zone_icon_px}) dx={dx} left_room_icon={left_room_icon} left_room_bounds={left_room_bounds} left_room={left_room_bounds} left_safe={} offset_before={offset_before} offset_after={offset_after} after_center_x={} after_icon_rect={} after_col0_scr_x={} after_dx={} attempts={attempts} apply={apply}",
            fmt_rect(desktop_measure.icon_rect),
            fmt_rect(desktop_measure.bounds_rect),
            fmt_rect(desktop_measure.label_rect),
            fmt_rect(zone_measure.icon_rect),
            fmt_rect(zone_measure.bounds_rect),
            fmt_rect(zone_measure.label_rect),
            left_safe as u8,
            match after_center_scr_x {
                Some(v) => v.to_string(),
                None => "none".to_owned(),
            },
            fmt_rect(after_icon_rect),
            match after_center_scr_x {
                Some(v) => v.to_string(),
                None => "none".to_owned(),
            },
            match after_dx {
                Some(v) => v.to_string(),
                None => "none".to_owned(),
            },
        ));
    }
}

/// Schedules the next probe attempt (or marks the probe finished once the
/// retry budget is spent). Caller must not hold the manager lock.
unsafe fn schedule_probe_retry(block: u8, attempts: u8) {
    let mut m = manager().lock().unwrap();
    if let Some(zone) = m.zones.get_mut(&block) {
        zone.probe_attempts = attempts;
        if attempts >= PROBE_MAX_ATTEMPTS {
            zone.probe_done = true;
            zone.probe_due_ms = 0;
        } else {
            zone.probe_due_ms = now_ms().saturating_add(PROBE_RETRY_MS);
        }
    }
}

/// One-shot on-screen brightness probe inside a zone host once its view has
/// painted: samples a 5×3 grid inside the host client area and logs the
/// median colour / luminance next to the desktop luminance. This is the
/// evidence line for whether the dark view theme and list-view colours
/// actually removed the light slab.
///
/// v2.10.2: the probe never returns silently. It is scheduled about 1.5 s
/// after the zone view is ready; when the host is not visible, has no usable
/// client rect or cannot be sampled yet, it retries every 500 ms (at most
/// `PROBE_MAX_ATTEMPTS` times) and every attempt logs one `bg-probe` line
/// with either a verdict (`dark-ok|still-light|light-ok|still-dark`) or
/// `verdict=skipped reason=…`.
unsafe fn probe_zone_background(block: u8) {
    let (host, view, view_dark, variant, attempts) = {
        let m = manager().lock().unwrap();
        let Some(zone) = m.zones.get(&block) else {
            return;
        };
        (
            zone.host,
            zone.view,
            diag::view_should_use_dark(m.desktop_color, m.theme_dark),
            zone.theme_variant,
            zone.probe_attempts,
        )
    };
    let attempt = attempts.saturating_add(1);
    let skip = |reason: &str, detail: &str| -> String {
        format!(
            "bg-probe block={block} view=0x{:x} variant={variant} attempt={attempt} samples=0 median=none luma=none desktop_luma=none view_dark_wanted={} verdict=skipped reason={reason}{detail}",
            view as usize, view_dark as u8
        )
    };
    let mut rect: RECT = zeroed();
    let mut skip_line: Option<String> = None;
    if host.is_null() || IsWindow(host) == 0 {
        skip_line = Some(skip("no-host", ""));
    } else if IsWindowVisible(host) == 0 {
        skip_line = Some(skip("hidden", ""));
    } else if GetClientRect(host, &mut rect) == 0
        || rect.right - rect.left <= 4
        || rect.bottom - rect.top <= 4
    {
        skip_line = Some(skip(
            "tiny-client",
            &format!(
                " client={}x{}",
                rect.right - rect.left,
                rect.bottom - rect.top
            ),
        ));
    } else {
        // Client rect → screen coordinates: the painted area is the host
        // client area, and ClientToScreen on our own window is unaffected
        // by the cross-process DefView parent.
        let mut origin = POINT { x: 0, y: 0 };
        if ClientToScreen(host, &mut origin) == 0 {
            skip_line = Some(skip("no-client-origin", &format!(" {}", last_error_desc())));
        } else {
            let width = rect.right - rect.left;
            let height = rect.bottom - rect.top;
            rect = RECT {
                left: origin.x,
                top: origin.y,
                right: origin.x + width,
                bottom: origin.y + height,
            };
        }
    }
    if let Some(line) = skip_line {
        log(&line);
        schedule_probe_retry(block, attempt);
        return;
    }
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    let hdc = GetDC(null_mut());
    if hdc.is_null() {
        log(&skip("no-dc", &format!(" {}", last_error_desc())));
        schedule_probe_retry(block, attempt);
        return;
    }
    let mut samples: Vec<u32> = Vec::new();
    for gy in 1..=3 {
        for gx in 1..=5 {
            let x = rect.left + width * gx / 6;
            let y = rect.top + height * gy / 4;
            let colour = GetPixel(hdc, x, y) as u32;
            if colour != 0xffff_ffff && (colour & 0xff00_0000) == 0 {
                samples.push(colour);
            }
        }
    }
    ReleaseDC(null_mut(), hdc);
    let Some(median) = diag::median_color(&samples) else {
        log(&skip(
            "no-samples",
            &format!(" rect={},{} {}x{}", rect.left, rect.top, width, height),
        ));
        schedule_probe_retry(block, attempt);
        return;
    };
    let luma = diag::color_luminance(median);
    let desktop_luma = {
        let m = manager().lock().unwrap();
        m.desktop_color.map(diag::color_luminance)
    };
    let desktop_luma_text = match desktop_luma {
        Some(v) => format!("{v:.1}"),
        None => "none".to_owned(),
    };
    let verdict = if view_dark {
        if luma <= 150.0 {
            "dark-ok"
        } else {
            "still-light"
        }
    } else if luma >= 120.0 {
        "light-ok"
    } else {
        "still-dark"
    };
    log(&format!(
        "bg-probe block={block} view=0x{:x} variant={variant} attempt={attempt} samples={} median=0x{:06x} luma={luma:.1} desktop_luma={desktop_luma_text} view_dark_wanted={} verdict={verdict}",
        view as usize,
        samples.len(),
        median,
        view_dark as u8
    ));
    {
        let mut m = manager().lock().unwrap();
        if let Some(zone) = m.zones.get_mut(&block) {
            zone.probe_attempts = attempt;
            zone.probe_done = true;
            zone.probe_due_ms = 0;
        }
    }
    // If the dark theme was requested but the zone still shows a light slab,
    // retry once with the alternate theme naming and probe again. (v2.10.5:
    // `LVS_EX_TRANSPARENTBKGND` is never set, so the v2.10.4 shadow fallback
    // branch is gone; the solid desktop colour is painted by the list view.)
    if view_dark && verdict == "still-light" && variant == 0 {
        if let Some(zone) = manager().lock().unwrap().zones.get_mut(&block) {
            zone.theme_variant = 1;
            zone.last_theme_state.clear();
            zone.probe_done = false;
            zone.probe_attempts = 0;
            zone.probe_due_ms = now_ms().saturating_add(1800);
        }
        apply_view_theme(block, "probe-retry", true);
        log(&format!(
            "bg-probe-retry block={block} variant=1 next_probe_ms=1800 reason=still-light"
        ));
    }
}

unsafe fn query_item_position(fv: *mut c_void, pidl: *const c_void) -> (Hr, Option<SavedPoint>) {
    if fv.is_null() || pidl.is_null() {
        return (E_FAIL, None);
    }
    let vtbl = *(fv as *const *const IFolderView2Vtbl);
    let mut point = POINT { x: 0, y: 0 };
    let hr = ((*vtbl).get_item_position)(fv, pidl, &mut point);
    if hr < 0 {
        (hr, None)
    } else {
        (hr, Some(SavedPoint::new(point.x, point.y)))
    }
}

unsafe fn query_selection_count(fv: *mut c_void) -> (Hr, i32) {
    if fv.is_null() {
        return (E_FAIL, -1);
    }
    let vtbl = *(fv as *const *const IFolderView2Vtbl);
    let mut enumerator: *mut c_void = null_mut();
    let hr = ((*vtbl).items)(
        fv,
        SVGIO_SELECTION as u32,
        &IID_IENUMIDLIST,
        &mut enumerator,
    );
    if hr < 0 {
        return (hr, -1);
    }
    if enumerator.is_null() {
        return (hr, 0);
    }
    let evtbl = *(enumerator as *const *const IEnumIDListVtbl);
    let mut count = 0i32;
    loop {
        let mut pidl: *mut c_void = null_mut();
        let mut fetched: u32 = 0;
        let next_hr = ((*evtbl).next)(enumerator, 1, &mut pidl, &mut fetched);
        if next_hr != S_OK || fetched == 0 {
            break;
        }
        if !pidl.is_null() {
            CoTaskMemFree(pidl as *const c_void);
        }
        count = count.saturating_add(1);
        if count >= 100_000 {
            break;
        }
    }
    ((*evtbl).release)(enumerator);
    (hr, count)
}

unsafe fn strret_to_string(pidl: *const c_void, strret: &Strret) -> String {
    match strret.u_type {
        0 => {
            let ptr = *(strret.data.as_ptr() as *const *const u16);
            if ptr.is_null() {
                return String::new();
            }
            let mut len = 0usize;
            while *ptr.add(len) != 0 {
                len += 1;
            }
            let text = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
            CoTaskMemFree(ptr as *const c_void);
            text
        }
        1 => {
            let offset = *(strret.data.as_ptr() as *const u32) as usize;
            if pidl.is_null() {
                return String::new();
            }
            let ptr = (pidl as *const u8).add(offset) as *const u16;
            let mut len = 0usize;
            while *ptr.add(len) != 0 {
                len += 1;
            }
            String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
        }
        2 => {
            let ptr = strret.data.as_ptr() as *const u8;
            let mut len = 0usize;
            while len < 260 && *ptr.add(len) != 0 {
                len += 1;
            }
            String::from_utf8_lossy(std::slice::from_raw_parts(ptr, len)).into_owned()
        }
        _ => String::new(),
    }
}

unsafe fn get_item_name(shell_folder: *mut c_void, pidl: *const c_void) -> (Hr, String) {
    if shell_folder.is_null() || pidl.is_null() {
        return (E_FAIL, String::new());
    }
    let vtbl = *(shell_folder as *const *const IShellFolderVtbl);
    let mut strret: Strret = zeroed();
    let flags = (SHGDN_FORPARSING | SHGDN_INFOLDER) as u32;
    let hr = ((*vtbl).get_display_name_of)(shell_folder, pidl, flags, &mut strret);
    if hr < 0 {
        return (hr, String::new());
    }
    (hr, strret_to_string(pidl, &strret))
}

/// v2.10.17: full filesystem path of one item index in a zone's Shell view,
/// for the icon-fallback extraction chain.
/// v2.10.18: snapshots the COM pointers and folder path under `try_lock`, then
/// **drops the manager lock before any COM call**. Holding the global manager
/// mutex across Shell COM (`IFolderView2::GetItem` /
/// `IShellFolder::GetDisplayNameOf`) can deadlock the UI thread if the Shell
/// synchronously re-enters our window procedure (which takes the same lock).
/// `try_lock` still keeps the paint path from blocking when the lock is held.
pub(crate) unsafe fn zone_item_path(block: u8, index: i32) -> Option<String> {
    if index < 0 {
        return None;
    }
    let (folder_view2, shell_folder, zone_path) = {
        let m = manager().try_lock().ok()?;
        let zone = m.zones.get(&block)?;
        (
            zone.folder_view2,
            zone.shell_folder,
            zone.path.clone(),
        )
    };
    if folder_view2.is_null() || shell_folder.is_null() {
        return None;
    }
    let vtbl = *(folder_view2 as *const *const IFolderView2Vtbl);
    let mut pidl: *mut c_void = null_mut();
    let hr = ((*vtbl).item)(folder_view2, index, &mut pidl);
    if hr < 0 || pidl.is_null() {
        return None;
    }
    let (hr_name, name) = get_item_name(shell_folder, pidl);
    CoTaskMemFree(pidl as *const c_void);
    if hr_name < 0 || name.is_empty() {
        return None;
    }
    let full = if name.contains('\\') || name.contains(':') {
        name
    } else {
        zone_path.join(name).to_string_lossy().into_owned()
    };
    Some(full)
}

/// v2.10.17 §5: current zone Shell view window handle (for shell-menu/log needs).
pub(crate) unsafe fn zone_folder_display(block: u8) -> Option<String> {
    let m = manager().try_lock().ok()?;
    m.zones.get(&block).map(|zone| zone.folder_display.clone())
}

/// v2.10.17 §3: walks every live zone list view and returns the full paths of
/// items whose **actual view image-list entry** is the generic white paper or
/// could not be extracted at all. This is the real-machine criterion the work
/// order asks for (Aida64 / VirtualBox / Sandboxie render white inside the
/// partition even though their .lnk and targets are intact).
pub unsafe fn zone_white_item_paths() -> Vec<String> {
    crate::ui_watchdog::stage_enter(crate::ui_watchdog::STAGE_ZONE_WHITE_SCAN);
    let result = zone_white_item_paths_inner();
    let elapsed = crate::ui_watchdog::stage_exit(crate::ui_watchdog::STAGE_ZONE_WHITE_SCAN);
    if elapsed >= 200 {
        log(&format!(
            "ui-stage stage=zone-white-scan phase=exit ms={elapsed} slow=1 entries={}",
            result.len()
        ));
    }
    result
}

unsafe fn zone_white_item_paths_inner() -> Vec<String> {
    let zones: Vec<(u8, HWND, PathBuf)> = match manager().lock() {
        Ok(m) => m
            .zones
            .values()
            .map(|zone| (zone.block, zone.host, zone.path.clone()))
            .collect(),
        Err(_) => return Vec::new(),
    };
    let mut out = Vec::new();
    for (block, host, zone_path) in zones {
        if host.is_null() || IsWindow(host) == 0 {
            continue;
        }
        let mut lv: HWND = null_mut();
        let lv_ptr = &mut lv as *mut HWND as LPARAM;
        unsafe extern "system" fn find_lv_cb(child: HWND, data: LPARAM) -> windows_sys::core::BOOL {
            if !class_name_of(child).eq_ignore_ascii_case("SysListView32") {
                return 1;
            }
            let slot = &mut *(data as *mut HWND);
            *slot = child;
            0
        }
        EnumChildWindows(host, Some(find_lv_cb), lv_ptr);
        if lv.is_null() {
            continue;
        }
        let himl = SendMessageW(lv, LVM_GETIMAGELIST, LVSIL_NORMAL as usize, 0) as HIMAGELIST;
        if himl == 0 {
            continue;
        }
        let mut cx = 0i32;
        let mut cy = 0i32;
        if ImageList_GetIconSize(himl, &mut cx, &mut cy) == 0 || cx <= 0 || cy <= 0 {
            continue;
        }
        let px = cx.min(cy);
        let count = SendMessageW(lv, 0x1004 /* LVM_GETITEMCOUNT */, 0, 0) as i32;
        for index in 0..count {
            let mut query = diag::LvItemW::image_query(index);
            let got = SendMessageW(
                lv,
                0x104B, // LVM_GETITEMW
                0,
                &mut query as *mut diag::LvItemW as isize,
            );
            let image_index = if got != 0 && query.image >= 0 {
                query.image
            } else {
                index
            };
            let icon = ImageList_GetIcon(himl, image_index, ILD_TRANSPARENT as u32);
            let white = if icon.is_null() {
                true
            } else {
                let verdict = crate::native_zone::icon_fallback::is_white_or_empty_icon(icon, px);
                windows_sys::Win32::UI::WindowsAndMessaging::DestroyIcon(icon);
                verdict
            };
            if white {
                if let Some(path) = zone_item_path(block, index) {
                    out.push(path);
                } else {
                    out.push(zone_path.join(format!("item-{index}")).to_string_lossy().into_owned());
                }
            }
        }
    }
    out
}

unsafe fn count_shell_folder_objects(folder: *mut c_void) -> (Hr, i32) {
    let vtbl = *(folder as *const *const IShellFolderVtbl);
    let flags = (SHCONTF_FOLDERS | SHCONTF_NONFOLDERS) as u32;
    let mut enumerator: *mut c_void = null_mut();
    let hr = ((*vtbl).enum_objects)(folder, null_mut(), flags, &mut enumerator);
    if hr < 0 || enumerator.is_null() {
        return (hr, -1);
    }
    let evtbl = *(enumerator as *const *const IEnumIDListVtbl);
    let mut count: i32 = 0;
    loop {
        let mut pidl: *mut c_void = null_mut();
        let mut fetched: u32 = 0;
        let next_hr = ((*evtbl).next)(enumerator, 1, &mut pidl, &mut fetched);
        if next_hr != S_OK || fetched == 0 {
            break;
        }
        if !pidl.is_null() {
            CoTaskMemFree(pidl as *const c_void);
        }
        count = count.saturating_add(1);
        if count >= 100_000 {
            break;
        }
    }
    ((*evtbl).release)(enumerator);
    (hr, count)
}

fn display_folder_path(path: &Path) -> String {
    let raw = std::fs::canonicalize(path)
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| path.display().to_string());
    if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        raw
    }
}

// ---------------------------------------------------------------------------
// Positions save / restore.
// ---------------------------------------------------------------------------

unsafe fn log_pos_load(path: &Path, loaded: &positions::LoadedPositions) {
    match &loaded.status {
        positions::LoadStatus::Loaded => log(&format!(
            "pos-load path=\"{}\" status=loaded folders={}",
            path.display(),
            loaded.folders.len()
        )),
        positions::LoadStatus::Missing => log(&format!(
            "pos-load path=\"{}\" status=missing folders=0",
            path.display()
        )),
        positions::LoadStatus::CorruptBackedUp { backup, error } => log(&format!(
            "pos-load path=\"{}\" status=corrupt action=backup-renamed backup=\"{}\" error=\"{}\" folders=0",
            path.display(),
            backup,
            error.replace('"', "'")
        )),
        positions::LoadStatus::CorruptSkipped { error } => log(&format!(
            "pos-load path=\"{}\" status=corrupt action=skipped backup=failed error=\"{}\" folders=0",
            path.display(),
            error.replace('"', "'")
        )),
    }
}

/// One zone's freshly read positions (name → x,y) plus its save counters and
/// the layout signature used by the dirty-checked autosave (v2.10.5).
struct ZoneSaveSnapshot {
    block: u8,
    folder_key: String,
    folder_display: String,
    count: i32,
    saved: u32,
    failed: u32,
    duplicates: u32,
    skipped_sentinel: u32,
    view_mode: Option<u32>,
    icon_size: Option<i32>,
    items: BTreeMap<String, SavedPoint>,
    skipped_names: Vec<String>,
    /// `ok` (items read), `no-view` or `no-items` (skip lines already logged).
    status: &'static str,
    signature: String,
}

/// Reads every view item's position (name → x,y) for `block` while
/// `IFolderView2` and `IShellFolder` are still valid. Sentinel coordinates
/// (`INT_MAX`/`INT_MIN`/huge) are skipped and recorded in `skipped_names` so
/// the merge step carries a previously saved valid coordinate over.
unsafe fn collect_zone_snapshot(
    block: u8,
    reason: &str,
    log_items: bool,
) -> Option<ZoneSaveSnapshot> {
    let (fv, folder, folder_key, folder_display, path) = {
        let m = manager().lock().unwrap();
        let zone = m.zones.get(&block)?;
        (
            zone.folder_view2,
            zone.shell_folder,
            zone.folder_key.clone(),
            zone.folder_display.clone(),
            m.positions_path.clone(),
        )
    };
    let mut snap = ZoneSaveSnapshot {
        block,
        folder_key: folder_key.clone(),
        folder_display: folder_display.clone(),
        count: 0,
        saved: 0,
        failed: 0,
        duplicates: 0,
        skipped_sentinel: 0,
        view_mode: None,
        icon_size: None,
        items: BTreeMap::new(),
        skipped_names: Vec::new(),
        status: "ok",
        signature: String::new(),
    };
    if fv.is_null() || folder.is_null() {
        snap.status = "no-view";
        if log_items {
            log(&format!(
                "pos-save path=\"{}\" folder=\"{}\" block={block} trigger={reason} skipped=no-view count=0 saved=0 failed=0 skipped_sentinel=0",
                path.display(),
                folder_display
            ));
        }
        return Some(snap);
    }
    let (hr_count, count) = query_item_count(fv);
    if hr_count < 0 || count <= 0 {
        snap.status = "no-items";
        snap.count = count;
        if log_items {
            log(&format!(
                "pos-save path=\"{}\" folder=\"{}\" block={block} count={count} saved=0 failed=0 skipped_sentinel=0 trigger={reason} folder_key=\"{folder_key}\" skipped=no-items hr_count=0x{:08x}",
                path.display(),
                folder_display,
                hr_count as u32
            ));
        }
        return Some(snap);
    }
    snap.count = count;
    let vtbl = *(fv as *const *const IFolderView2Vtbl);
    for index in 0..count {
        let mut pidl: *mut c_void = null_mut();
        let hr_item = ((*vtbl).item)(fv, index, &mut pidl);
        if hr_item < 0 || pidl.is_null() {
            snap.failed = snap.failed.saturating_add(1);
            if log_items {
                log(&format!(
                    "pos-save-item-failed block={block} index={index} stage=item hr=0x{:08x}",
                    hr_item as u32
                ));
            }
            continue;
        }
        let (hr_name, name) = get_item_name(folder, pidl);
        let (hr_pos, point) = query_item_position(fv, pidl);
        if !pidl.is_null() {
            CoTaskMemFree(pidl as *const c_void);
        }
        if hr_name >= 0 && !name.is_empty() && hr_pos >= 0 && point.is_some() {
            let point = point.unwrap_or(SavedPoint::new(0, 0));
            if positions::is_sentinel_coord(point.x, point.y) {
                snap.skipped_sentinel = snap.skipped_sentinel.saturating_add(1);
                if log_items {
                    log(&format!(
                        "pos-save-item-skipped block={block} name=\"{}\" pos=({},{}) reason=sentinel index={index}",
                        name.replace('"', "'"),
                        point.x,
                        point.y
                    ));
                }
                snap.skipped_names.push(name);
                continue;
            }
            if snap.items.insert(name, point).is_some() {
                snap.duplicates = snap.duplicates.saturating_add(1);
            }
            snap.saved = snap.saved.saturating_add(1);
        } else {
            snap.failed = snap.failed.saturating_add(1);
            if log_items {
                log(&format!(
                    "pos-save-item-failed block={block} index={index} name=\"{}\" hr_name=0x{:08x} hr_pos=0x{:08x}",
                    name.replace('"', "'"),
                    hr_name as u32,
                    hr_pos as u32
                ));
            }
        }
    }
    let mut actual_mode: i32 = 0;
    let mut actual_size: i32 = 0;
    let hr_vm = ((*vtbl).get_view_mode_and_icon_size)(fv, &mut actual_mode, &mut actual_size);
    if hr_vm >= 0 {
        snap.view_mode = Some(actual_mode as u32);
        snap.icon_size = Some(actual_size);
    }
    snap.signature = positions::positions_signature(&folder_key, &snap.items);
    Some(snap)
}

/// Atomically merges every snapshot's valid items into the shared
/// `native-zone-positions.json` — one load of the existing map, every zone's
/// entry merged in memory (other folders are never dropped), one temp-file +
/// rename write — then logs one `pos-save` line per zone and the
/// `pos-save-all total_zones=… saved_zones=… block2=N … path=…` summary.
unsafe fn write_zone_snapshots(
    snapshots: &[ZoneSaveSnapshot],
    reason: &str,
    total_zones: usize,
) -> bool {
    let path = manager().lock().unwrap().positions_path.clone();
    let updates: Vec<positions::ZonePositionsUpdate> = snapshots
        .iter()
        .filter(|snap| snap.status == "ok")
        .map(|snap| positions::ZonePositionsUpdate {
            folder_key: snap.folder_key.clone(),
            display_path: snap.folder_display.clone(),
            icon_size: snap.icon_size,
            view_mode: snap.view_mode,
            items: snap.items.clone(),
            skipped_names: snap.skipped_names.clone(),
        })
        .collect();
    let saved_at = positions::unix_now();
    let wrote = !updates.is_empty();
    let (loaded, reports, write) = if wrote {
        positions::merge_updates_and_save(&path, &updates, saved_at)
    } else {
        (positions::load_positions_file(&path), Vec::new(), Ok(()))
    };
    log_pos_load(&path, &loaded);
    let write_desc = if !wrote {
        "skipped".to_owned()
    } else {
        match &write {
            Ok(()) => "ok".to_owned(),
            Err(error) => format!("failed error=\"{}\"", error.replace('"', "'")),
        }
    };
    let write_ok = write.is_ok();
    for snap in snapshots {
        if snap.status != "ok" {
            continue;
        }
        let key = positions::normalize_folder_key(&snap.folder_key);
        let report = reports.iter().find(|report| report.folder_key == key);
        let kept_previous = report.map(|report| report.kept_previous).unwrap_or(0);
        let cleaned_sentinel = report.map(|report| report.cleaned_sentinel).unwrap_or(0);
        log(&format!(
            "pos-save path=\"{}\" folder=\"{}\" block={} count={} saved={} failed={} skipped_sentinel={} kept_previous={kept_previous} cleaned_sentinel={cleaned_sentinel} folder_key=\"{}\" trigger={reason} duplicates={} view_mode={:?} icon_size={:?} saved_at={saved_at} write={write_desc} folders={}",
            path.display(),
            snap.folder_display,
            snap.block,
            snap.count,
            snap.saved,
            snap.failed,
            snap.skipped_sentinel,
            snap.folder_key,
            snap.duplicates,
            snap.view_mode,
            snap.icon_size,
            loaded.folders.len()
        ));
    }
    if write_ok && wrote {
        let mut m = manager().lock().unwrap();
        for snap in snapshots {
            if snap.status == "ok" {
                if let Some(zone) = m.zones.get_mut(&snap.block) {
                    zone.last_saved_sig = snap.signature.clone();
                }
            }
        }
    }
    let mut saved_zones = 0u32;
    let mut counts = [0u32; 6];
    for snap in snapshots {
        if snap.status == "ok" {
            saved_zones = saved_zones.saturating_add(1);
            if (snap.block as usize) < counts.len() {
                counts[snap.block as usize] = snap.saved;
            }
        }
    }
    log(&format!(
        "pos-save-all total_zones={total_zones} saved_zones={saved_zones} block2={} block3={} block4={} block5={} path=\"{}\" trigger={reason} saved_at={saved_at} folders={} write={write_desc}",
        counts[2],
        counts[3],
        counts[4],
        counts[5],
        path.display(),
        loaded.folders.len()
    ));
    write_ok && wrote
}

/// Saves one zone's positions (before a sub-partition switch / hide).
unsafe fn save_zone_positions(block: u8, reason: &str) -> bool {
    let total_zones = manager().lock().unwrap().zones.len();
    let Some(snap) = collect_zone_snapshot(block, reason, true) else {
        return false;
    };
    write_zone_snapshots(&[snap], reason, total_zones)
}

/// Applies the saved layout once the shell view has enumerated its items.
unsafe fn maybe_restore_positions(block: u8, stage: &str) {
    let (fv, folder, view, path, folder_key, folder_display) = {
        let mut m = manager().lock().unwrap();
        let positions_path = m.positions_path.clone();
        let Some(zone) = m.zones.get_mut(&block) else {
            return;
        };
        if zone.restore_done {
            return;
        }
        if zone.item_count <= 0 {
            return;
        }
        zone.restore_done = true;
        (
            zone.folder_view2,
            zone.shell_folder,
            zone.view,
            positions_path,
            zone.folder_key.clone(),
            zone.folder_display.clone(),
        )
    };
    if fv.is_null() || folder.is_null() {
        log(&format!(
            "pos-restore block={block} total=0 matched=0 drifted=0 missing=0 failed=0 skipped_sentinel=0 orphaned=0 skipped=no-view-or-folder stage={stage} folder_key=\"{folder_key}\""
        ));
        return;
    }
    let (hr_flags, flags) = query_folder_flags(fv);
    log(&format!(
        "folder-flags block={block} stage=restore trigger={stage} flags=0x{flags:08x} auto-arrange={} snap-to-grid={} no-header={} no-column-header={} get_hr=0x{:08x}",
        diag::has_auto_arrange(flags) as u8,
        diag::has_snap_to_grid(flags) as u8,
        diag::has_no_header(flags) as u8,
        diag::has_no_column_header(flags) as u8,
        hr_flags as u32
    ));
    if !diag::folder_flags_satisfy_zone_contract(flags) {
        let hr_fix = ensure_zone_folder_flags(fv);
        let (hr2, flags2) = query_folder_flags(fv);
        log(&format!(
            "folder-flags block={block} stage=restore-ensure set_hr=0x{:08x} get_hr=0x{:08x} flags=0x{flags2:08x} auto-arrange={} snap-to-grid={} no-header={} no-column-header={} contract_satisfied={}",
            hr_fix as u32,
            hr2 as u32,
            diag::has_auto_arrange(flags2) as u8,
            diag::has_snap_to_grid(flags2) as u8,
            diag::has_no_header(flags2) as u8,
            diag::has_no_column_header(flags2) as u8,
            diag::folder_flags_satisfy_zone_contract(flags2) as u8
        ));
    }
    let loaded = positions::load_positions_file(&path);
    log_pos_load(&path, &loaded);
    let Some(saved) = loaded.folders.get(&folder_key).cloned() else {
        log(&format!(
            "pos-restore block={block} total=0 matched=0 drifted=0 missing=0 failed=0 skipped_sentinel=0 orphaned=0 skipped=no-saved-positions stage={stage} folder_key=\"{folder_key}\" folder=\"{folder_display}\""
        ));
        if let Some(zone) = manager().lock().unwrap().zones.get_mut(&block) {
            zone.restore_report = "none".to_owned();
        }
        return;
    };
    log(&format!(
        "pos-restore-start block={block} stage={stage} folder_key=\"{folder_key}\" folder=\"{folder_display}\" saved_entries={} saved_at={} saved_view_mode={:?} saved_icon_size={:?}",
        saved.items.len(),
        saved
            .saved_at
            .map(|v| v.to_string())
            .unwrap_or_else(|| "-".to_owned()),
        saved.view_mode,
        saved.icon_size
    ));
    let (hr_count, count) = query_item_count(fv);
    if hr_count < 0 || count <= 0 {
        log(&format!(
            "pos-restore block={block} total=0 matched=0 drifted=0 missing=0 failed=0 skipped_sentinel=0 orphaned=0 skipped=no-items stage={stage} folder_key=\"{folder_key}\" hr_count=0x{:08x}",
            hr_count as u32
        ));
        return;
    }
    let vtbl = *(fv as *const *const IFolderView2Vtbl);
    let hr_redraw_off = ((*vtbl).set_redraw)(fv, 0);
    let mut summary = RestoreSummary::default();
    let mut seen: HashSet<String> = HashSet::new();
    for index in 0..count {
        let mut pidl: *mut c_void = null_mut();
        let hr_item = ((*vtbl).item)(fv, index, &mut pidl);
        if hr_item < 0 || pidl.is_null() {
            let mut report = RestoreItemReport::classify(
                format!("<item-{index}>"),
                None,
                None,
                hr_item,
                positions::RESTORE_TOLERANCE_PX,
            );
            report.status = positions::RestoreStatus::Failed;
            summary.record(positions::RestoreStatus::Failed);
            log(&format!(
                "pos-restore-item block={block} {} hr_item=0x{:08x}",
                report.log_fields(),
                hr_item as u32
            ));
            continue;
        }
        let (hr_name, name) = get_item_name(folder, pidl);
        let name_key = if hr_name >= 0 && !name.is_empty() {
            name.clone()
        } else {
            format!("<unnamed-{index}>")
        };
        let (hr_actual, actual_pos) = query_item_position(fv, pidl);
        let target = saved.items.get(&name_key).copied();
        if let Some(target_point) = target {
            if positions::is_sentinel_coord(target_point.x, target_point.y) {
                summary.record_skipped_sentinel();
                log(&format!(
                    "pos-restore-item-skipped block={block} name=\"{}\" target=({},{}) reason=sentinel",
                    name_key.replace('"', "'"),
                    target_point.x,
                    target_point.y
                ));
                seen.insert(name_key);
                if !pidl.is_null() {
                    CoTaskMemFree(pidl as *const c_void);
                }
                continue;
            }
        }
        let report = match target {
            Some(target_point) => {
                let points = [POINT {
                    x: target_point.x,
                    y: target_point.y,
                }];
                let pidls = [pidl as *const c_void];
                let hr_pos = ((*vtbl).select_and_position_items)(
                    fv,
                    1,
                    pidls.as_ptr(),
                    points.as_ptr(),
                    SVSI_POSITIONITEM as u32,
                );
                let (hr_after, actual_after) = query_item_position(fv, pidl);
                let actual_for_report = if hr_after >= 0 { actual_after } else { None };
                RestoreItemReport::classify(
                    name_key.clone(),
                    Some(target_point),
                    actual_for_report,
                    hr_pos,
                    positions::RESTORE_TOLERANCE_PX,
                )
            }
            None => {
                let actual_for_report = if hr_actual >= 0 { actual_pos } else { None };
                RestoreItemReport::classify(
                    name_key.clone(),
                    None,
                    actual_for_report,
                    0,
                    positions::RESTORE_TOLERANCE_PX,
                )
            }
        };
        log(&format!(
            "pos-restore-item block={block} {}",
            report.log_fields()
        ));
        summary.record(report.status);
        seen.insert(name_key);
        if !pidl.is_null() {
            CoTaskMemFree(pidl as *const c_void);
        }
    }
    for (saved_name, saved_point) in &saved.items {
        if !seen.contains(saved_name) {
            if positions::is_sentinel_coord(saved_point.x, saved_point.y) {
                summary.record_skipped_sentinel();
                log(&format!(
                    "pos-restore-item-skipped block={block} name=\"{}\" target=({},{}) reason=sentinel orphan=1",
                    saved_name.replace('"', "'"),
                    saved_point.x,
                    saved_point.y
                ));
                continue;
            }
            summary.record_orphan();
            log(&format!(
                "pos-restore-orphan block={block} name=\"{}\" saved=({},{}) folder_key=\"{folder_key}\"",
                saved_name.replace('"', "'"),
                saved_point.x,
                saved_point.y
            ));
        }
    }
    let hr_redraw_on = ((*vtbl).set_redraw)(fv, 1);
    let auto_after = diag::has_auto_arrange(query_folder_flags(fv).1);
    // The view may have rebuilt its internal window tree while restoring:
    // refresh the keyboard target so navigation keys land on the right child,
    // and re-assert header hiding / scroll bar removal.
    refresh_key_target(block);
    polish_zone_view(block, "restore", false);
    // v2.10.3: restored positions are in view-client coordinates; the view
    // offset persists, so re-verify the grid origin against the desktop on
    // the next observer pass.
    if let Some(zone) = manager().lock().unwrap().zones.get_mut(&block) {
        zone.grid_align_stable = false;
    }
    let _ = view;
    log(&format!(
        "pos-restore block={block} {} stage={stage} saved_entries={} redraw_hr=0x{:08x}/0x{:08x} auto_arrange_during={}",
        summary.log_fields(&folder_key),
        saved.items.len(),
        hr_redraw_off as u32,
        hr_redraw_on as u32,
        auto_after as u8
    ));
    // v2.10.6: keep a compact per-zone result for the one-shot verification line.
    if let Some(zone) = manager().lock().unwrap().zones.get_mut(&block) {
        zone.restore_report = format!("{}/{}", summary.matched, summary.total);
    }
}

/// Re-resolves and stores the keyboard target for `block`.
unsafe fn refresh_key_target(block: u8) -> HWND {
    let view = {
        let m = manager().lock().unwrap();
        m.zones
            .get(&block)
            .map(|zone| zone.view)
            .unwrap_or(null_mut())
    };
    let target = if view.is_null() {
        null_mut()
    } else {
        resolve_key_target(view)
    };
    if let Some(zone) = manager().lock().unwrap().zones.get_mut(&block) {
        let changed = zone.key_target != target;
        zone.key_target = target;
        if changed {
            log(&format!(
                "key-target block={block} view=0x{:x} class={} target=0x{:x} target_class={}",
                zone.view as usize,
                class_name_of(zone.view),
                target as usize,
                class_name_of(target)
            ));
        }
    }
    target
}

// ---------------------------------------------------------------------------
// Focus model (proto.5 idempotent keep-alive + handover + key diagnostics).
// ---------------------------------------------------------------------------

unsafe fn zone_handles(block: u8) -> (HWND, HWND, HWND, *mut c_void) {
    let m = manager().lock().unwrap();
    match m.zones.get(&block) {
        Some(zone) => (zone.host, zone.view, zone.key_target, zone.shell_view),
        None => (null_mut(), null_mut(), null_mut(), null_mut()),
    }
}

unsafe fn engage_keyboard_focus(block: u8, reason: &str) {
    let (host_hwnd, view_hwnd, _initial_target, psv) = zone_handles(block);
    if host_hwnd.is_null() || view_hwnd.is_null() || psv.is_null() {
        return;
    }
    // v2.10.7: remember the click time so a transient blur right after the
    // click does not clear the freshly selected item's highlight.
    LAST_ZONE_CLICK_MS.store(now_ms(), Ordering::Relaxed);
    // Refresh the keyboard target before deciding: after a folder switch or
    // position restore the real DirectUIHWND child may be a new window.
    let mut key_target = refresh_key_target(block);
    if key_target.is_null() {
        key_target = view_hwnd;
    }
    let fg = GetForegroundWindow();
    let fg_thread = if fg.is_null() {
        0
    } else {
        GetWindowThreadProcessId(fg, null_mut())
    };
    let focused = GetFocus();
    let focus_in_view = {
        let in_subtree = hwnd_in_view_subtree(view_hwnd, focused);
        if key_target != view_hwnd {
            // The real keyboard consumer is the DirectUIHWND/SysListView32
            // child: focus on the outer view frame alone counts as "not in
            // view" so the click repairs it.
            !key_target.is_null() && (focused == key_target || IsChild(key_target, focused) != 0)
        } else {
            in_subtree
        }
    };
    let (decision, ui_state_before, attached_thread) = {
        let mut m = manager().lock().unwrap();
        let decision = m
            .focus
            .on_click(block, fg as usize, fg_thread, focus_in_view);
        let ui_state_before = m.focus.ui_activate_state(block);
        (decision, ui_state_before, m.focus.attached_thread())
    };
    let my_thread = GetCurrentThreadId();
    let vtbl = *(psv as *const *const IShellViewVtbl);
    let mut attach_ok: BOOL = 1;
    let mut attach_desc = "last_error=0 (not-needed)".to_owned();
    if decision.newly_armed && fg_thread != 0 && fg_thread != my_thread {
        SetLastError(0);
        attach_ok = AttachThreadInput(my_thread, fg_thread, 1);
        attach_desc = if attach_ok != 0 {
            "last_error=0 (ok)".to_owned()
        } else {
            last_error_desc()
        };
    }
    // Handover from another zone: deactivate the previous view without
    // touching the input-queue attachment or the disarm counter.
    if let Some(previous) = decision.handed_over_from {
        let (_, _, _, prev_psv) = zone_handles(previous);
        let mut hr_prev = S_OK;
        if !prev_psv.is_null() {
            let prev_vtbl = *(prev_psv as *const *const IShellViewVtbl);
            hr_prev = ((*prev_vtbl).ui_activate)(prev_psv, SVUIA_ACTIVATE_NOFOCUS as u32);
            manager()
                .lock()
                .unwrap()
                .focus
                .record_ui_activate(previous, UiActivateState::NoFocus);
        }
        // v2.10.6: only the newly focused zone keeps a highlighted selection.
        clear_zone_selection(previous, "switch-zone");
        log(&format!(
            "focus-event wm=handover-handoff from={previous} to={block} reason={reason} prev_ui_hr=0x{:08x} attached_thread={attached_thread}",
            hr_prev as u32
        ));
    }
    let mut hr_ui: Hr = S_OK;
    let mut ui_called = 0u8;
    if decision.call_ui_activate_focus {
        hr_ui = ((*vtbl).ui_activate)(psv, SVUIA_ACTIVATE_FOCUS as u32);
        ui_called = 1;
        manager()
            .lock()
            .unwrap()
            .focus
            .record_ui_activate(block, UiActivateState::Focus);
        // v2.10.11: no forced drop-target re-registration here (v2.10.10's
        // reassert_target is withdrawn with the drag stop-loss).
    }
    let focused_before = GetFocus();
    let mut set_focus_prev: HWND = null_mut();
    let mut set_focus_called = 0u8;
    let mut set_focus_done = 1u8;
    if decision.call_set_focus {
        set_focus_called = 1;
        SetLastError(0);
        set_focus_prev = SetFocus(key_target);
        let after = GetFocus();
        set_focus_done = (after == key_target || IsChild(key_target, after) != 0) as u8;
    }
    let snap = focus_snapshot_fields();
    let (ui_state_after, counters) = {
        let m = manager().lock().unwrap();
        (m.focus.ui_activate_state(block), m.focus.counters_line())
    };
    let wm = if decision.newly_armed {
        "click-arm"
    } else if decision.handed_over_from.is_some() {
        "click-handover"
    } else {
        "click-keep-armed"
    };
    log(&format!(
        "focus-event wm={wm} block={block} reason={reason} armed=1 attach_ok={attach_ok} attach_thread={fg_thread} my_thread={my_thread} {attach_desc} ui_called={ui_called} ui_hr=0x{:08x} ui_state_before={} ui_state_after={} focused_before=0x{:x} focused_before_in_view={} set_focus_called={set_focus_called} set_focus_target=0x{:x} set_focus_target_class={} set_focus_prev=0x{:x} set_focus_done={set_focus_done} noop={} {counters} {snap}",
        hr_ui as u32,
        ui_state_before.as_str(),
        ui_state_after.as_str(),
        focused_before as usize,
        focus_in_view as u8,
        key_target as usize,
        class_name_of(key_target),
        set_focus_prev as usize,
        decision.is_keep_armed_noop() as u8
    ));
    if decision.newly_armed && fg_thread != 0 && fg_thread != my_thread && attach_ok == 0 {
        disarm_keyboard("attach-failed");
    }
}

unsafe fn disarm_keyboard(reason: &str) {
    let previous = manager().lock().unwrap().focus.disarm(reason);
    let Some((block, attached_thread)) = previous else {
        return;
    };
    let my_thread = GetCurrentThreadId();
    let mut detach_ok: BOOL = 1;
    let mut detach_desc = "last_error=0 (not-needed)".to_owned();
    if attached_thread != 0 && attached_thread != my_thread {
        SetLastError(0);
        detach_ok = AttachThreadInput(my_thread, attached_thread, 0);
        detach_desc = if detach_ok != 0 {
            "last_error=0 (ok)".to_owned()
        } else {
            last_error_desc()
        };
    }
    let (_, _, _, psv) = zone_handles(block);
    let mut hr_ui = S_OK;
    let mut ui_called = 0u8;
    if !psv.is_null() {
        let vtbl = *(psv as *const *const IShellViewVtbl);
        hr_ui = ((*vtbl).ui_activate)(psv, SVUIA_ACTIVATE_NOFOCUS as u32);
        ui_called = 1;
        manager()
            .lock()
            .unwrap()
            .focus
            .record_ui_activate(block, UiActivateState::NoFocus);
    }
    // v2.10.6: a blurred zone must not keep a highlighted selection (the
    // user's screenshot showed one light, borderless highlight left behind).
    clear_zone_selection(block, "disarm");
    let snap = focus_snapshot_fields();
    let counters = manager().lock().unwrap().focus.counters_line();
    log(&format!(
        "focus-event wm=disarm block={block} reason={reason} armed=0 ui_called={ui_called} ui_hr=0x{:08x} detach_ok={detach_ok} detach_thread={attached_thread} my_thread={my_thread} {detach_desc} {counters} {snap}",
        hr_ui as u32
    ));
}

unsafe fn classify_kill_focus(block: u8, wparam: WPARAM) -> (bool, &'static str) {
    let (armed, host_hwnd, view_hwnd) = {
        let m = manager().lock().unwrap();
        if !m.focus.is_armed() || m.focus.armed_block() != Some(block) {
            return (false, "not-armed");
        }
        let Some(zone) = m.zones.get(&block) else {
            return (false, "not-armed");
        };
        (m.focus.is_armed(), zone.host, zone.view)
    };
    if !armed {
        return (false, "not-armed");
    }
    let new_focus = wparam as HWND;
    let is_null = new_focus.is_null();
    let mut self_or_descendant = false;
    let mut class_name = String::new();
    let mut root_class = String::new();
    let mut same_process = false;
    if !is_null {
        self_or_descendant = new_focus == host_hwnd
            || new_focus == view_hwnd
            || (!host_hwnd.is_null() && IsChild(host_hwnd, new_focus) != 0)
            || (!view_hwnd.is_null() && IsChild(view_hwnd, new_focus) != 0);
        class_name = class_name_of(new_focus);
        let root = GetAncestor(new_focus, GA_ROOT);
        root_class = class_name_of(if root.is_null() { new_focus } else { root });
        let mut pid: u32 = 0;
        let tid = GetWindowThreadProcessId(new_focus, &mut pid);
        same_process = pid == GetCurrentProcessId() || tid == GetCurrentThreadId();
    }
    match focus::kill_focus_keep_reason(
        is_null,
        self_or_descendant,
        same_process,
        &class_name,
        &root_class,
    ) {
        Some(reason) => (false, reason),
        None => (true, "external-app"),
    }
}

unsafe fn maybe_disarm_on_escape(site: &str) {
    let (armed, attached_thread) = {
        let m = manager().lock().unwrap();
        (m.focus.is_armed(), m.focus.attached_thread())
    };
    if !armed {
        return;
    }
    let focused = GetFocus();
    let focus_class = class_name_of(focused);
    let edit_like = focus::is_edit_like_class(&focus_class);
    let my_thread = GetCurrentThreadId();
    let menu_in_mode = menu_in_mode_for_threads(&[my_thread, attached_thread]);
    if focus::escape_disarms(armed, edit_like, menu_in_mode) {
        disarm_keyboard("escape");
    } else {
        log(&format!(
            "focus-event wm=escape-keep-armed site={site} reason={} armed=1 focused_hwnd=0x{:x} focused_class={focus_class} menu_in_mode={}",
            if edit_like { "edit-focus" } else { "menu-mode" },
            focused as usize,
            menu_in_mode as u8
        ));
    }
}

// ---------------------------------------------------------------------------
// Key routing called from the main message loop.
// ---------------------------------------------------------------------------

/// Handles a `WM_KEYDOWN` / `WM_SYSKEYDOWN` message for the armed zone.
/// Returns `true` when the shell view consumed the key through
/// `IShellView::TranslateAccelerator` (the caller must not dispatch it).
///
/// Navigation keys that arrive while armed but with focus outside the active
/// view's real keyboard target (host frame, outer view frame, other zone
/// frame, NULL/desktop focus) first redirect focus to that target — the fix
/// for the intermittent arrow-key failure — and log `key-focus-redirect`.
pub unsafe fn handle_key_message(msg: &mut MSG) -> bool {
    if msg.message != WM_KEYDOWN && msg.message != WM_SYSKEYDOWN {
        return false;
    }
    let focused_for_block = GetFocus();
    let armed_block = {
        let m = manager().lock().unwrap();
        if m.focus.is_armed() {
            m.focus.armed_block()
        } else {
            None
        }
    };
    // Pick the view whose shell accelerator should see the key: the armed
    // zone, or (if focus somehow got into a zone view without arming) the
    // zone whose view subtree owns focus.
    let block = match armed_block {
        Some(block) => Some(block),
        None => {
            let m = manager().lock().unwrap();
            m.zones.values().find_map(|zone| {
                hwnd_in_view_subtree(zone.view, focused_for_block).then_some(zone.block)
            })
        }
    };
    let Some(block) = block else {
        return false;
    };
    let (_host_hwnd, view_hwnd, mut key_target, psv) = zone_handles(block);
    if psv.is_null() || view_hwnd.is_null() {
        return false;
    }
    if key_target.is_null() {
        key_target = refresh_key_target(block);
    }
    if key_target.is_null() {
        key_target = view_hwnd;
    }
    let armed = armed_block == Some(block);
    let vk = msg.wParam as u32;
    let focused = GetFocus();
    let focused_class = class_name_of(focused);
    let view_subtree = hwnd_in_view_subtree(view_hwnd, focused);
    let focus_in_active_view = if key_target != view_hwnd {
        !focused.is_null() && (focused == key_target || IsChild(key_target, focused) != 0)
    } else {
        view_subtree
    };
    let mut pid: u32 = 0;
    let tid = if focused.is_null() {
        0
    } else {
        GetWindowThreadProcessId(focused, &mut pid)
    };
    let same_process =
        !focused.is_null() && (pid == GetCurrentProcessId() || tid == GetCurrentThreadId());
    let zone_frame = is_zone_frame_window(focused);
    let edit_like = focus::is_edit_like_class(&focused_class);
    let attached_thread = manager().lock().unwrap().focus.attached_thread();
    let my_thread = GetCurrentThreadId();
    let menu_in_mode = menu_in_mode_for_threads(&[my_thread, attached_thread]);
    let navigation = focus::is_navigation_key(vk);
    let redirect = focus::should_redirect_nav_key(
        armed,
        navigation,
        focus_in_active_view,
        edit_like,
        same_process,
        zone_frame,
        menu_in_mode,
    );
    // Own UI controls (top bar search box, settings page) own the keyboard
    // when the zone is not armed; do not hand their keys to the shell view.
    if armed && same_process && !zone_frame && !view_subtree {
        let observed = focus::is_observed_shortcut(vk, key_is_down(focus::VK_CONTROL));
        if observed {
            log(&format!(
                "key-accel skipped=own-ui block={block} vk=0x{vk:02x} key={} focused_class={focused_class}",
                focus::vk_name(vk)
            ));
        }
        return false;
    }
    if redirect {
        let target = key_target;
        SetLastError(0);
        let previous = SetFocus(target);
        let after = GetFocus();
        let done = (after == target || IsChild(target, after) != 0) as u8;
        let err = if done == 1 {
            "last_error=0 (ok)".to_owned()
        } else {
            last_error_desc()
        };
        log(&format!(
            "key-focus-redirect block={block} vk=0x{vk:02x} key={} focused_before=0x{:x} class={} in_view_subtree={} zone_frame={} same_process={} target=0x{:x} target_class={} set_focus_prev=0x{:x} set_focus_done={done} {err}",
            focus::vk_name(vk),
            focused as usize,
            focused_class,
            view_subtree as u8,
            zone_frame as u8,
            same_process as u8,
            target as usize,
            class_name_of(target),
            previous as usize
        ));
    }
    let vtbl = *(psv as *const *const IShellViewVtbl);
    let translate_hr = ((*vtbl).translate_accelerator)(psv, msg);
    let consumed = translate_hr == S_OK;
    let ctrl = key_is_down(focus::VK_CONTROL);
    let shift = key_is_down(focus::VK_SHIFT);
    let alt = key_is_down(focus::VK_MENU);
    let repeat = (msg.lParam as usize & 0x4000_0000) != 0;
    if focus::should_log_key(vk, ctrl, repeat) {
        let now_focus = GetFocus();
        log(&format!(
            "key-accel block={block} vk=0x{vk:02x} key={} shortcut={} ctrl={} shift={} alt={} repeat={} msg=0x{:04x} hwnd=0x{:x} hwnd_class={} focused_hwnd=0x{:x} focused_class={} armed={} translate_accel_hr=0x{:08x} consumed_by_view={}",
            focus::vk_name(vk),
            focus::shortcut_label(vk, ctrl, shift, alt),
            ctrl as u8,
            shift as u8,
            alt as u8,
            repeat as u8,
            msg.message,
            msg.hwnd as usize,
            class_name_of(msg.hwnd),
            now_focus as usize,
            class_name_of(now_focus),
            armed as u8,
            translate_hr as u32,
            consumed as u8
        ));
    }
    if msg.message == WM_KEYDOWN && vk == focus::VK_ESCAPE {
        maybe_disarm_on_escape("loop");
    }
    consumed
}

// ---------------------------------------------------------------------------
// Timer tick: item poll, steady observation, foreground check.
// ---------------------------------------------------------------------------

pub unsafe fn tick() {
    let now = now_ms();
    // v2.10.12: consume child-created / switch-gap polish requests before the
    // 900 ms throttle so a rebuilt sub-partition view (late SysListView32)
    // gets its theme / colours / shadow / hooks immediately.
    for block in take_pending_polish() {
        let attached = manager()
            .lock()
            .unwrap()
            .zones
            .get(&block)
            .map(|zone| zone.attached)
            .unwrap_or(false);
        if attached {
            polish_zone_view(block, "child-created", true);
        }
    }
    {
        let mut m = manager().lock().unwrap();
        if now < m.next_tick_ms {
            return;
        }
        m.next_tick_ms = now.saturating_add(900);
    }
    let blocks: Vec<(u8, *mut c_void)> = {
        let m = manager().lock().unwrap();
        m.zones
            .values()
            .filter(|zone| zone.attached)
            .map(|zone| (zone.block, zone.folder_view2))
            .collect()
    };
    for (block, fv) in blocks {
        // 1. Item-count poll after view creation.
        let action = {
            let mut m = manager().lock().unwrap();
            match m.zones.get_mut(&block) {
                Some(zone) => zone.item_poll.due(now),
                None => PollAction::Idle,
            }
        };
        match action {
            PollAction::Idle => {}
            PollAction::TimedOut => {
                let (count, checks, timeout_ms) = {
                    let m = manager().lock().unwrap();
                    match m.zones.get(&block) {
                        Some(zone) => (
                            zone.item_poll.count(),
                            zone.item_poll.checks(),
                            zone.item_poll.timeout_ms(),
                        ),
                        None => (0, 0, 0),
                    }
                };
                log(&format!(
                    "itemcount-timeout block={block} count={count} checks={checks} timeout_ms={timeout_ms}"
                ));
            }
            PollAction::Recheck => {
                let (hr, count) = query_item_count(fv);
                let (outcome, stored, checks) = {
                    let mut m = manager().lock().unwrap();
                    match m.zones.get_mut(&block) {
                        Some(zone) => {
                            let outcome = zone.item_poll.record(now, count);
                            let stored = zone.item_poll.count();
                            if count >= 0 {
                                zone.item_count = stored;
                            }
                            (outcome, stored, zone.item_poll.checks())
                        }
                        None => (PollOutcome::Unchanged, 0, 0),
                    }
                };
                match outcome {
                    PollOutcome::Resolved { from, to } => log(&format!(
                        "folder-view-itemcount block={block} stage=timer-recheck flags=SVGIO_ALLVIEW hr=0x{:08x} from={from} to={to} count={stored} checks={checks}",
                        hr as u32
                    )),
                    PollOutcome::Changed { from, to } => log(&format!(
                        "folder-view-itemcount block={block} stage=timer-recheck flags=SVGIO_ALLVIEW hr=0x{:08x} from={from} to={to} count={stored} checks={checks}",
                        hr as u32
                    )),
                    PollOutcome::Unchanged => log(&format!(
                        "folder-view-itemcount-recheck block={block} flags=SVGIO_ALLVIEW hr=0x{:08x} count={stored} checks={checks}",
                        hr as u32
                    )),
                }
                let resolved_positive =
                    matches!(outcome, PollOutcome::Resolved { to, .. } if to > 0);
                if resolved_positive {
                    maybe_restore_positions(block, "timer-recheck");
                }
            }
        }
        steady_observe(block, fv);
        log_overflow_if_changed(block);
    }
    // One-shot on-screen brightness probe after the view has painted.
    let due_probes: Vec<u8> = {
        let mut m = manager().lock().unwrap();
        let mut due = Vec::new();
        for zone in m.zones.values_mut() {
            if zone.attached
                && !zone.probe_done
                && zone.probe_due_ms != 0
                && now >= zone.probe_due_ms
            {
                zone.probe_due_ms = 0;
                due.push(zone.block);
            }
        }
        due
    };
    for block in due_probes {
        probe_zone_background(block);
    }
    // v2.10.5: dirty-checked autosave every 20 s (safe against a hard kill
    // that never reaches WM_DESTROY).
    let autosave_due = {
        let mut m = manager().lock().unwrap();
        if now >= m.next_autosave_ms {
            m.next_autosave_ms = now.saturating_add(AUTOSAVE_INTERVAL_MS);
            true
        } else {
            false
        }
    };
    if autosave_due {
        autosave_positions_if_changed();
    }
    check_foreground();
    // v2.10.6: one verification line once every attached zone restored (or
    // reported why it had nothing to restore), so "all four zones came back"
    // is checkable from a single log line.
    log_restore_summary_once();
}

/// Logs `pos-restore-all zones=4 block2=23/23 block3=… verified=1|0` exactly
/// once, when all attached zones have produced a restore result.
unsafe fn log_restore_summary_once() {
    let (reports, attached, done) = {
        let m = manager().lock().unwrap();
        let mut reports: Vec<(u8, String)> = m
            .zones
            .values()
            .filter(|zone| zone.attached)
            .map(|zone| {
                // An empty zone legitimately has nothing to restore; it must
                // not keep the verification line waiting forever.
                let report = if zone.restore_report.is_empty() && zone.item_count <= 0 {
                    "empty".to_owned()
                } else {
                    zone.restore_report.clone()
                };
                (zone.block, report)
            })
            .collect();
        reports.sort_unstable();
        (
            reports,
            m.zones.values().filter(|zone| zone.attached).count(),
            m.restore_summary_done,
        )
    };
    if done || attached == 0 || reports.iter().any(|(_, report)| report.is_empty()) {
        return;
    }
    let mut fields = String::new();
    let mut verified = 0usize;
    for (block, report) in &reports {
        let matched = report
            .split('/')
            .next()
            .and_then(|value| value.parse::<u32>().ok())
            .unwrap_or(0);
        if matched > 0 {
            verified += 1;
        }
        fields.push_str(&format!("block{block}={report} "));
    }
    let path = manager().lock().unwrap().positions_path.clone();
    log(&format!(
        "pos-restore-all zones={attached} {fields}verified={verified} path=\"{}\"",
        path.display()
    ));
    manager().lock().unwrap().restore_summary_done = true;
}

unsafe fn steady_observe(block: u8, fv: *mut c_void) {
    if fv.is_null() {
        return;
    }
    let poll_active = {
        let m = manager().lock().unwrap();
        match m.zones.get(&block) {
            Some(zone) => !zone.item_poll.is_resolved() && !zone.item_poll.timed_out(),
            None => true,
        }
    };
    if poll_active {
        return;
    }
    let (hr_count, count) = query_item_count(fv);
    if hr_count >= 0 && count >= 0 {
        let changed_from = {
            let mut m = manager().lock().unwrap();
            match m.zones.get_mut(&block) {
                Some(zone) if zone.item_count != count => {
                    let from = zone.item_count;
                    zone.item_count = count;
                    Some(from)
                }
                _ => None,
            }
        };
        if let Some(from) = changed_from {
            log(&format!(
                "itemcount-changed block={block} from={from} to={count}"
            ));
            // v2.10.3: re-verify the grid origin after the item set changes.
            if let Some(zone) = manager().lock().unwrap().zones.get_mut(&block) {
                zone.grid_align_stable = false;
            }
        }
    }
    maybe_restore_positions(block, "steady");
    let (hr_sel, sel) = query_selection_count(fv);
    if hr_sel >= 0 && sel >= 0 {
        let changed_from = {
            let mut m = manager().lock().unwrap();
            match m.zones.get_mut(&block) {
                Some(zone) if zone.last_selection_count != sel => {
                    let from = zone.last_selection_count;
                    zone.last_selection_count = sel;
                    Some(from)
                }
                _ => None,
            }
        };
        if let Some(from) = changed_from {
            log(&format!(
                "selection-count block={block} count={sel} from={from} hr=0x{:08x}",
                hr_sel as u32
            ));
        }
    }
    let fields = view_state_fields(fv);
    let changed = {
        let mut m = manager().lock().unwrap();
        match m.zones.get_mut(&block) {
            Some(zone) if zone.last_view_state != fields => {
                zone.last_view_state = fields.clone();
                true
            }
            _ => false,
        }
    };
    if changed {
        log(&format!("view-state block={block} changed=1 {fields}"));
    }
    // Keep the no-header / no-scroll-bar chrome in place if the view rebuilt
    // its window tree (refresh, navigation, first enumeration), re-assert the
    // desktop colour and theme on any SysListView32 that appeared late, and
    // re-check both subclass hooks (v2.10.10 single idempotent polish pass).
    polish_zone_view(block, "steady", false);
    // v2.10.7: drop a stale selection when focus really left this zone's tree
    // (clicked the real desktop / another zone / another app).
    clear_stale_zone_selection(block);
    // v2.10.3: align the grid origin once the view has positioned its items.
    let grid_stable = manager()
        .lock()
        .unwrap()
        .zones
        .get(&block)
        .map(|zone| zone.grid_align_stable)
        .unwrap_or(true);
    if !grid_stable {
        apply_grid_origin_alignment(block, "steady", false);
    }
}

/// Overflow badge arithmetic hook: the host logs the honest overflow count
/// (`ItemCount` minus the visible cell capacity) whenever it changes. v2.10.11:
/// the count is diagnostic only — the status-bar buttons no longer append `+N`
/// after their title.
unsafe fn log_overflow_if_changed(block: u8) {
    let Some(count) = overflow_badge(block) else {
        return;
    };
    let changed = {
        let mut m = manager().lock().unwrap();
        m.last_overflow.insert(block, count) != Some(count)
    };
    if changed {
        log(&format!("overflow block={block} count={count}"));
    }
}

unsafe fn check_foreground() {
    let fg = GetForegroundWindow();
    let changed = {
        let mut m = manager().lock().unwrap();
        if m.last_foreground != fg {
            m.last_foreground = fg;
            true
        } else {
            false
        }
    };
    if !changed {
        return;
    }
    let cls = class_name_of(fg);
    let root = if fg.is_null() {
        null_mut()
    } else {
        GetAncestor(fg, GA_ROOT)
    };
    let root_cls = class_name_of(if root.is_null() { fg } else { root });
    let mut pid: u32 = 0;
    let tid = if fg.is_null() {
        0
    } else {
        GetWindowThreadProcessId(fg, &mut pid)
    };
    let same_process =
        !fg.is_null() && (pid == GetCurrentProcessId() || tid == GetCurrentThreadId());
    log(&format!(
        "foreground-changed hwnd=0x{:x} class={cls} root_class={root_cls} same_process={}",
        fg as usize, same_process as u8
    ));
    let should_disarm = {
        let m = manager().lock().unwrap();
        m.focus.is_armed()
            && focus::foreground_change_disarms(
                m.focus.foreground_at_arm(),
                fg as usize,
                &cls,
                &root_cls,
                same_process,
            )
    };
    if should_disarm {
        disarm_keyboard("foreground-changed");
    }
}

// ---------------------------------------------------------------------------
// Window procedures.
// ---------------------------------------------------------------------------

unsafe fn layout_view(block: u8) {
    let (host, view, offset_x) = {
        let m = manager().lock().unwrap();
        match m.zones.get(&block) {
            Some(zone) => (zone.host, zone.view, zone.grid_offset_x),
            None => return,
        }
    };
    if host.is_null() || view.is_null() || IsWindow(view) == 0 {
        return;
    }
    let mut rc: RECT = zeroed();
    if GetClientRect(host, &mut rc) == 0 {
        return;
    }
    let (width, height) = diag::fit_view_size(rc.right - rc.left, rc.bottom - rc.top);
    // v2.10.3: keep the grid-origin offset when the host is resized / DPI
    // changes; offset 0 yields the exact v2.10.1 full-client fit.
    let (x, w) = diag::grid_shifted_view_geometry(width, offset_x);
    SetWindowPos(
        view,
        null_mut(),
        x,
        0,
        w,
        height,
        SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_FRAMECHANGED,
    );
    // v2.10.1: the view fills the host client area exactly (no scroll bar or
    // client-edge strip carved out of the width) and keeps chrome stripped.
    enforce_view_chrome(block, "layout", false);
}

unsafe fn paint_host(hwnd: HWND) {
    let color = manager().lock().unwrap().color;
    let mut ps: PAINTSTRUCT = zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut rc: RECT = zeroed();
    GetClientRect(hwnd, &mut rc);
    let brush = CreateSolidBrush(color);
    if !brush.is_null() {
        FillRect(hdc, &rc, brush);
        DeleteObject(brush as HGDIOBJ);
    }
    EndPaint(hwnd, &ps);
}

unsafe fn on_host_size(hwnd: HWND) {
    let block = {
        let m = manager().lock().unwrap();
        m.zones
            .values()
            .find(|zone| zone.host == hwnd)
            .map(|zone| zone.block)
    };
    if let Some(block) = block {
        layout_view(block);
    }
}

unsafe fn on_host_dpichanged(hwnd: HWND, wparam: WPARAM) {
    let new_dpi = (wparam & 0xffff) as u32;
    if new_dpi < 96 {
        return;
    }
    let block = {
        let mut m = manager().lock().unwrap();
        let Some(zone) = m.zones.values_mut().find(|zone| zone.host == hwnd) else {
            return;
        };
        zone.dpi = new_dpi;
        zone.block
    };
    layout_view(block);
    // v2.10.3: grid origin depends on the DPI-scaled pitch; re-check it on the
    // next steady tick instead of assuming the old offset still holds.
    if let Some(zone) = manager().lock().unwrap().zones.get_mut(&block) {
        zone.grid_align_stable = false;
    }
    log(&format!(
        "dpi-changed block={block} dpi={new_dpi} host=0x{:x}",
        hwnd as usize
    ));
}

unsafe extern "system" fn host_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let block = {
        let m = manager().lock().unwrap();
        m.zones
            .values()
            .find(|zone| zone.host == hwnd)
            .map(|zone| zone.block)
            .unwrap_or(0)
    };
    // v2.10.15: fallback `DI_GETDRAGIMAGE` handler on the host (the probe
    // subclass normally answers it first with the native baseline + our
    // magenta-keyed original-size bitmap).
    if block != 0 && msg == drag_drop::drag_image_message() {
        if let Some(result) = drag_drop::handle_drag_image_msg(block, hwnd, wparam, lparam, false) {
            return result;
        }
    }
    match msg {
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_PARENTNOTIFY => {
            let event = (wparam & 0xffff) as u32;
            if block != 0 && (event == WM_LBUTTONDOWN || event == WM_LBUTTONDBLCLK) {
                engage_keyboard_focus(block, "parent-notify");
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_ERASEBKGND => {
            // v2.10.2 zero-flash path: erase the host with the real desktop
            // base colour (same colour the class brush uses) instead of
            // leaving whatever was underneath, so no light slab can flash
            // before the view paints.
            let _ = fill_client_desktop_color(hwnd, wparam as *mut c_void);
            1
        }
        WM_CONTEXTMENU | WM_INITMENUPOPUP => {
            // v2.10.5: make sure the zone's Shell context menu follows the
            // dark/light theme (menu frame, not just the item background).
            // v2.10.17: enumerate/filter the partition-file context menu here
            // and restyle any submenu window right after it appears.
            if block != 0 {
                handle_shell_context_menu(block, msg, wparam, lparam);
                prepare_menu_theme(&format!("host msg=0x{msg:04x} block={block}"));
            }
            let result = DefWindowProcW(hwnd, msg, wparam, lparam);
            if block != 0 && msg == WM_INITMENUPOPUP {
                restyle_open_menus("initmenupopup-host");
            }
            result
        }
        WM_SIZE => {
            on_host_size(hwnd);
            0
        }
        WM_SYSCOLORCHANGE => {
            // v2.10.3: system colour change can reset list-view extended style
            // / colours; re-assert the shadow text bit (deduped, no spam).
            if block != 0 {
                apply_listview_colors(block, "syscolor-change", false);
                apply_listview_shadow(block, "syscolor-change", false);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_PAINT => {
            paint_host(hwnd);
            0
        }
        WM_DPICHANGED => {
            on_host_dpichanged(hwnd, wparam);
            0
        }
        WM_DESTROY => {
            if block != 0 {
                cleanup_zone(block, "host-destroy");
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe extern "system" fn view_subclass(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _uid: usize,
    data: usize,
) -> LRESULT {
    let block = data as u8;
    // v2.10.15: `DI_GETDRAGIMAGE` fallback (the probe subclass normally handles
    // it first with the native baseline); answer with the magenta-keyed
    // original-size icon bitmap.
    if msg == drag_drop::drag_image_message() {
        if let Some(result) = drag_drop::handle_drag_image_msg(block, hwnd, wparam, lparam, false) {
            return result;
        }
    }
    if msg == crate::messages::WM_APP_ICON_READY {
        // v2.10.18: the background icon-fallback worker stored a fresh HICON;
        // repaint so the next WM_PAINT reads the cached icon in O(1).
        InvalidateRect(hwnd, null(), 0);
        return 0;
    }
    match msg {
        WM_NOTIFY => {
            // v2.10.9: the zone list view's NM_CUSTOMDRAW — paint the
            // light-blue selection box ourselves and let the icon draw at
            // 100% native brightness (see selection_draw.rs).
            if let Some(result) = selection_draw::handle_custom_draw(block, lparam) {
                return result;
            }
            // v2.10.8: observe only. A left-button drag start arms the
            // IDropTarget proxy for this zone and disarms right after the
            // blocking DefSubclassProc (DoDragDrop) returns. The drag source
            // and its native image stay with the Shell view.
            if drag_drop::notify_code(lparam) == diag::LVN_BEGINDRAG_CODE {
                drag_drop::begin_internal_drag(block, hwnd, lparam);
                let result = DefSubclassProc(hwnd, msg, wparam, lparam);
                drag_drop::end_internal_drag(block);
                result
            } else {
                DefSubclassProc(hwnd, msg, wparam, lparam)
            }
        }
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_PARENTNOTIFY => {
            // v2.10.12: a child of the view was created (e.g. the rebuilt
            // SysListView32 of a sub-partition switch) — arm a prompt polish.
            let event = (wparam & 0xffff) as u32;
            if event == 1 {
                request_polish(block);
                log(&format!(
                    "view-child-created block={block} view=0x{:x} class={} pending_polish=1",
                    hwnd as usize,
                    class_name_of(hwnd)
                ));
            }
            DefSubclassProc(hwnd, msg, wparam, lparam)
        }
        WM_WINDOWPOSCHANGED => {
            let result = DefSubclassProc(hwnd, msg, wparam, lparam);
            request_polish(block);
            result
        }
        WM_SHOWWINDOW => {
            request_polish(block);
            DefSubclassProc(hwnd, msg, wparam, lparam)
        }
        WM_SETFOCUS | WM_KILLFOCUS => {
            let result = DefSubclassProc(hwnd, msg, wparam, lparam);
            let armed_for_block = {
                let m = manager().lock().unwrap();
                m.focus.is_armed() && m.focus.armed_block() == Some(block)
            };
            if msg == WM_KILLFOCUS && armed_for_block {
                let (should_disarm, reason) = classify_kill_focus(block, wparam);
                if should_disarm {
                    disarm_keyboard("view-killfocus-external");
                } else {
                    // v2.10.7: only a genuine focus move out of this zone's
                    // tree clears the selection highlight. A transient
                    // `wparam == NULL` focus loss (click focus not settled
                    // yet) or focus on this zone's own host/view frame keeps
                    // it, so the just-clicked selection stays clearly visible.
                    // Focus moving to a child of this same view (rename box,
                    // combo) and an open popup menu also keep the selection.
                    let new_focus = wparam as HWND;
                    let stays_inside = hwnd_in_view_subtree(hwnd, new_focus);
                    let own_frame = hwnd_in_own_zone_frame(block, new_focus);
                    let clear = diag::should_clear_selection_on_blur(
                        new_focus.is_null(),
                        stays_inside,
                        own_frame,
                    );
                    if clear {
                        clear_zone_selection(block, "blur");
                    }
                    log(&format!(
                        "focus-event wm=killfocus-keep-armed block={block} reason={reason} wparam=0x{:x} wparam_class={} armed=1 focus_inside_view={} own_zone_frame={} sel_clear={}",
                        wparam as usize,
                        class_name_of(new_focus),
                        stays_inside as u8,
                        own_frame as u8,
                        clear as u8
                    ));
                }
            }
            result
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            // Locked zone: block accidental drag/move/reposition inside the
            // native view (see set_locked). Right-click menu stays available.
            let locked = {
                let m = manager().lock().unwrap();
                m.zones.get(&block).map(|zone| zone.locked).unwrap_or(false)
            };
            if locked {
                log(&format!(
                    "view-input block={block} msg={} locked=1 blocked=1",
                    if msg == WM_LBUTTONDOWN {
                        "WM_LBUTTONDOWN"
                    } else {
                        "WM_LBUTTONDBLCLK"
                    }
                ));
                return 0;
            }
            let result = DefSubclassProc(hwnd, msg, wparam, lparam);
            engage_keyboard_focus(block, "click");
            result
        }
        WM_RBUTTONDOWN => DefSubclassProc(hwnd, msg, wparam, lparam),
        // v2.10.7: the v2.10.6 `WM_NOTIFY`/`LVN_BEGINDRAG` interception was
        // removed entirely. The Shell view now starts its native drag again:
        // native half-transparent icon-sized drag image, free reordering
        // inside the zone (dragging onto an icon is a swap, never an OLE drop
        // that shows "Open with X"), and the native effect semantics (same
        // drive = move by default, Ctrl = copy, Alt = create link).
        // v2.10.8: the `WM_NOTIFY` arm above only arms the drag_drop proxy and
        // never consumes the notification; `Drop` still goes to CDefView.
        WM_CONTEXTMENU | WM_INITMENUPOPUP => {
            // v2.10.5: the Shell view's context menu is a system #32768 popup in
            // this thread; theme it dark/light (incl. the DWM frame border)
            // right before it is shown.
            // v2.10.17: enumerate/filter the partition-file context menu and
            // restyle submenu windows that appeared during this popup.
            handle_shell_context_menu(block, msg, wparam, lparam);
            prepare_menu_theme(&format!("view msg=0x{msg:04x} block={block}"));
            let result = DefSubclassProc(hwnd, msg, wparam, lparam);
            if msg == WM_INITMENUPOPUP {
                restyle_open_menus("initmenupopup");
            }
            result
        }
        WM_SYSCOLORCHANGE => {
            apply_listview_colors(block, "syscolor-change", false);
            apply_listview_shadow(block, "syscolor-change", false);
            DefSubclassProc(hwnd, msg, wparam, lparam)
        }
        WM_KEYDOWN => {
            let result = DefSubclassProc(hwnd, msg, wparam, lparam);
            if wparam as u32 == focus::VK_ESCAPE {
                maybe_disarm_after_view_key(hwnd, block);
            }
            result
        }
        _ => DefSubclassProc(hwnd, msg, wparam, lparam),
    }
}

unsafe fn maybe_disarm_after_view_key(_hwnd: HWND, block: u8) {
    let armed_for_block = {
        let m = manager().lock().unwrap();
        m.focus.is_armed() && m.focus.armed_block() == Some(block)
    };
    if armed_for_block {
        maybe_disarm_on_escape("view");
    }
}

// ---------------------------------------------------------------------------
// Zone lifecycle.
// ---------------------------------------------------------------------------

unsafe fn ensure_class_registered(instance: windows_sys::Win32::Foundation::HINSTANCE) -> bool {
    if manager().lock().unwrap().class_registered {
        return true;
    }
    let class_name = wide(HOST_CLASS);
    let cursor = LoadCursorW(null_mut(), IDC_ARROW);
    // v2.10.2: the class background brush is the real desktop base colour
    // resolved in configure() (desktop colour when known, palette otherwise).
    let class_brush = CreateSolidBrush(manager().lock().unwrap().color);
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        style: 0,
        lpfnWndProc: Some(host_wndproc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: instance,
        hIcon: null_mut(),
        hCursor: cursor,
        hbrBackground: class_brush,
        lpszMenuName: null(),
        lpszClassName: class_name.as_ptr(),
        hIconSm: null_mut(),
    };
    let atom = RegisterClassExW(&wc);
    if atom == 0 {
        let err = GetLastError();
        // ERROR_CLASS_ALREADY_EXISTS (1411) is fine.
        if err != 1411 {
            log(&format!(
                "class-register failed {}",
                diag::describe_last_error(err)
            ));
            return false;
        }
    }
    manager().lock().unwrap().class_registered = true;
    true
}

/// Applies the layered alpha to a host window. Falls back to solid (alpha 255,
/// WS_EX_LAYERED removed) and logs `GetLastError()` when anything fails.
unsafe fn apply_layered_alpha(block: u8, hwnd: HWND, alpha: u8, layered_added_later: bool) {
    let mut layered_ok = true;
    if layered_added_later {
        let old_ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let new_ex = old_ex | diag::WS_EX_LAYERED;
        SetLastError(0);
        let prev = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new_ex as isize) as u32;
        let err = last_error_desc();
        layered_ok = prev != 0;
        log(&format!(
            "bg-layered-exstyle block={block} stage=after-create old_ex=0x{old_ex:x} new_ex=0x{new_ex:x} ok={} {err}",
            layered_ok as u8
        ));
        if layered_ok {
            SetWindowPos(
                hwnd,
                null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }
    if layered_ok {
        SetLastError(0);
        let ok = SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA);
        if ok != 0 {
            log(&format!(
                "bg block={block} mode=layered alpha={alpha} layered_at_create={} set_layered_window_attributes=1 last_error=0 (ok)",
                (!layered_added_later) as u8
            ));
            if let Some(zone) = manager().lock().unwrap().zones.get_mut(&block) {
                zone.layered_active = true;
                zone.alpha = alpha;
            }
            return;
        }
        let err = last_error_desc();
        log(&format!(
            "bg block={block} mode=layered alpha={alpha} set_layered_window_attributes=0 {err} fallback=solid reason=set_layered_window_attributes_failed"
        ));
    } else {
        log(&format!(
            "bg block={block} mode=layered set_layered_window_attributes=0 fallback=solid reason=ws_ex_layered_not_applied"
        ));
    }
    // Solid fallback: remove WS_EX_LAYERED so the window is visible opaque.
    let old_ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, (old_ex & !diag::WS_EX_LAYERED) as isize);
    SetWindowPos(
        hwnd,
        null_mut(),
        0,
        0,
        0,
        0,
        SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
    );
    if let Some(zone) = manager().lock().unwrap().zones.get_mut(&block) {
        zone.layered_active = false;
        zone.alpha = alpha;
    }
}

/// Initializes the logger, default positions path and zone alpha/color.
/// `color` is the app palette fallback; the real desktop base colour is read
/// here (before any zone host exists) and used as the host fill so the zone
/// background matches the desktop (v2.10.1). `theme_dark` is the resolved
/// app theme; `startup_origin` should be the process startup `Instant` (used
/// for the async item poll timing).
pub fn configure(
    alpha: u8,
    color: u32,
    theme_dark: bool,
    logger: fn(&str),
    startup_origin: Instant,
) {
    let _ = LOGGER.set(logger);
    let _ = START.set(startup_origin);
    let (desktop_color, desktop_source) = unsafe {
        let (desktop_color, source, metrics) = collect_desktop_metrics();
        let mut m = manager().lock().unwrap();
        m.desktop_color = Some(desktop_color);
        m.desktop_color_source = source;
        m.positions_path = positions::default_positions_path(
            std::env::var("APPDATA").ok().as_deref(),
            std::env::var("USERPROFILE").ok().as_deref(),
            std::env::var("HOME").ok().as_deref(),
        );
        (desktop_color, (source, metrics))
    };
    let mut m = manager().lock().unwrap();
    m.alpha = alpha;
    m.theme_color = color;
    m.theme_dark = theme_dark;
    m.color = diag::resolve_zone_color(color, Some(desktop_color));
    let view_dark = diag::view_should_use_dark(m.desktop_color, m.theme_dark);
    // v2.10.2: process-level uxtheme policy (ordinal 135 SetPreferredAppMode +
    // ordinal 104 RefreshImmersiveColorPolicyState) must be in place before
    // any host/view window is created, otherwise AllowDarkModeForWindow
    // returns host_allow=Some(false) and the Win11 view keeps painting light.
    let (preferred_ok, preferred_mode, refresh_ok, flush_ok) =
        unsafe { init_process_view_mode(view_dark) };
    m.preferred_mode_ok = preferred_ok;
    m.preferred_mode = preferred_mode;
    m.refresh_policy_ok = refresh_ok;
    let (source, metrics) = desktop_source;
    // v2.10.3: real desktop list-view shadow style decisions, read once before
    // any zone view exists.
    m.desktop_lv_exstyle = metrics.lv_exstyle.unwrap_or(0);
    m.desktop_lv_style = metrics.lv_style.unwrap_or(0);
    m.desktop_shadow_on = metrics.shadow_on;
    m.desktop_transparent_bkgnd = metrics.transparent_bkgnd;
    m.spi_listview_shadow = metrics.spi_shadow;
    m.reg_listview_shadow = metrics.reg_shadow;
    m.want_lv_shadow =
        diag::should_enable_shadow_text(metrics.shadow_on, metrics.spi_shadow, metrics.reg_shadow);
    log(&format!(
        "native-zone-bg color=0x{:06x} palette=0x{:06x} desktop=0x{:06x} source={source} alpha={alpha} theme_dark={} view_dark={} desktop_dpi={} spacing={:?} icon_px={:?} icon_dip={:?}",
        m.color,
        color,
        desktop_color,
        theme_dark as u8,
        view_dark as u8,
        metrics.dpi,
        metrics.spacing_px,
        metrics.icon_px,
        metrics.icon_size_dip
    ));
    log(&format!(
        "bg-mode stage=configure view_dark={} preferred_mode_ok={} preferred_mode={preferred_mode} refresh_ok={} flush_menu_themes_ok={}",
        view_dark as u8, preferred_ok as u8, refresh_ok as u8, flush_ok as u8
    ));
    // v2.10.6: catch the system popup menu the moment it is created, before its
    // first paint (the WM_INITMENUPOPUP pass alone could not kill the frame).
    unsafe { install_menu_hook(view_dark) };
}

pub unsafe fn positions_path() -> PathBuf {
    manager().lock().unwrap().positions_path.clone()
}

/// Creates the host window for `block` (not shown yet) and applies the layered
/// background before any `ShowWindow`.
pub unsafe fn create_host(block: u8, alpha: u8) -> Result<HWND, String> {
    let instance = GetModuleHandleW(null());
    if instance.is_null() {
        return Err("GetModuleHandleW failed".into());
    }
    ensure_class_registered(instance);
    // Drop a stale zone entry for this block (dead host after Explorer restart).
    {
        let mut m = manager().lock().unwrap();
        if let Some(zone) = m.zones.get(&block) {
            if !zone.host.is_null() && IsWindow(zone.host) != 0 {
                return Ok(zone.host);
            }
        }
        if m.zones.contains_key(&block) {
            cleanup_zone_locked(&mut m, block);
        }
    }
    let alpha = alpha.clamp(
        crate::native_zone::ZONE_ALPHA_MIN,
        crate::native_zone::ZONE_ALPHA_MAX,
    );
    let class_name = wide(HOST_CLASS);
    let title = wide("");
    let style = diag::host_window_style();
    let mut ex_style = diag::host_ex_style(true);
    // v2.10.2: make sure the process-wide dark policy is active before the
    // host window exists (ordinal 133 AllowDarkModeForWindow depends on it).
    reassert_process_view_mode();
    SetLastError(0);
    let mut hwnd = CreateWindowExW(
        ex_style,
        class_name.as_ptr(),
        title.as_ptr(),
        style,
        0,
        0,
        1,
        1,
        null_mut(),
        null_mut(),
        instance,
        null(),
    );
    let mut layered_added_later = false;
    if hwnd.is_null() {
        let first_error = last_error_desc();
        log(&format!(
            "create-window-failed block={block} attempt=with-layered style=0x{style:x} exstyle=0x{ex_style:x} {first_error}"
        ));
        SetLastError(0);
        ex_style = diag::host_ex_style(false);
        hwnd = CreateWindowExW(
            ex_style,
            class_name.as_ptr(),
            title.as_ptr(),
            style,
            0,
            0,
            1,
            1,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            let error = last_error_desc();
            log(&format!(
                "create-window-failed block={block} attempt=plain-retry style=0x{style:x} exstyle=0x{ex_style:x} {error}"
            ));
            return Err(format!("CreateWindowExW failed: {error}"));
        }
        layered_added_later = true;
        log(&format!(
            "host-window-retry block={block} ok=1 bg=layered style=0x{style:x} exstyle=0x{ex_style:x}"
        ));
    }
    let dpi = GetDpiForWindow(hwnd).max(96);
    {
        let mut m = manager().lock().unwrap();
        m.zones
            .insert(block, Zone::new(block, hwnd, alpha, true, dpi));
    }
    // Background attributes must be in place before the host first becomes
    // visible (layered windows stay invisible until
    // SetLayeredWindowAttributes has been called).
    apply_layered_alpha(block, hwnd, alpha, layered_added_later);
    log(&format!(
        "host-window block={block} hwnd=0x{:x} dpi={dpi} style=0x{style:x} exstyle=0x{ex_style:x} layered_add_later={}",
        hwnd as usize,
        layered_added_later as u8
    ));
    Ok(hwnd)
}

/// Re-attaches an existing host as a desktop-view child style requirement:
/// `win32_host::embed_in_def_view` converts the popup; layered children need
/// the embedded application manifest (app.manifest) — already present.
pub unsafe fn is_zone_host(hwnd: HWND) -> bool {
    if hwnd.is_null() {
        return false;
    }
    let m = manager().lock().unwrap();
    m.zones.values().any(|zone| zone.host == hwnd)
}

/// Shows/hides a native zone host. `fade` performs the short ≤120 ms alpha
/// fade-in (config `partitionFadeEnabled`) while keeping `WS_EX_LAYERED` and
/// ending at the configured alpha.
pub unsafe fn set_host_visible(hwnd: HWND, visible: bool, fade: bool) -> bool {
    let info = {
        let m = manager().lock().unwrap();
        m.zones
            .values()
            .find(|zone| zone.host == hwnd)
            .map(|zone| (zone.block, zone.alpha, zone.layered_active, zone.host))
    };
    let Some((block, alpha, layered, host)) = info else {
        return false;
    };
    if !visible {
        // v2.10.5: persist the zone's positions before it is hidden (the host
        // may stay hidden for a long time and the process can be killed).
        let attached = manager()
            .lock()
            .unwrap()
            .zones
            .get(&block)
            .is_some_and(|zone| zone.attached);
        if attached {
            save_zone_positions(block, "hide");
        }
        ShowWindow(host, SW_HIDE);
        log(&format!("host-visible block={block} visible=0"));
        return true;
    }
    ShowWindow(host, SW_SHOWNA);
    if layered {
        if fade {
            const STEPS: u8 = 6;
            for step in 1..=STEPS {
                let value = ((u16::from(step) * u16::from(alpha)) / u16::from(STEPS)).max(1) as u8;
                SetLayeredWindowAttributes(host, 0, value, LWA_ALPHA);
                std::thread::sleep(Duration::from_millis(12));
            }
        }
        SetLayeredWindowAttributes(host, 0, alpha, LWA_ALPHA);
    }
    log(&format!(
        "host-visible block={block} visible=1 fade={} alpha={alpha}",
        fade as u8
    ));
    true
}

/// Applies a new `zoneAlpha` to every live host immediately (settings combo).
pub unsafe fn set_alpha(alpha: u8) {
    let alpha = alpha.clamp(
        crate::native_zone::ZONE_ALPHA_MIN,
        crate::native_zone::ZONE_ALPHA_MAX,
    );
    let hosts: Vec<(u8, HWND, bool)> = {
        let mut m = manager().lock().unwrap();
        m.alpha = alpha;
        m.zones
            .values_mut()
            .map(|zone| {
                zone.alpha = alpha;
                (zone.block, zone.host, zone.layered_active)
            })
            .collect()
    };
    for (block, host, layered) in hosts {
        if host.is_null() || IsWindow(host) == 0 {
            continue;
        }
        if layered {
            let ok = SetLayeredWindowAttributes(host, 0, alpha, LWA_ALPHA);
            log(&format!(
                "bg-alpha block={block} alpha={alpha} ok={} {}",
                (ok != 0) as u8,
                if ok != 0 {
                    "last_error=0 (ok)".to_owned()
                } else {
                    last_error_desc()
                }
            ));
        }
    }
}

/// Updates the host background colour and view theme (theme switch dark/light).
pub unsafe fn set_color(color: u32, theme_dark: bool) {
    let (blocks, hosts, view_dark, flush_ok): (Vec<u8>, Vec<HWND>, bool, bool) = {
        let mut m = manager().lock().unwrap();
        m.theme_color = color;
        m.theme_dark = theme_dark;
        m.color = diag::resolve_zone_color(color, m.desktop_color);
        let view_dark = diag::view_should_use_dark(m.desktop_color, m.theme_dark);
        let preferred = init_process_view_mode(view_dark);
        m.preferred_mode_ok = preferred.0;
        m.preferred_mode = preferred.1;
        m.refresh_policy_ok = preferred.2;
        (
            m.zones.values().map(|zone| zone.block).collect(),
            m.zones.values().map(|zone| zone.host).collect(),
            view_dark,
            preferred.3,
        )
    };
    set_menu_dark(view_dark);
    log(&format!(
        "bg-mode stage=theme-change view_dark={} flush_menu_themes_ok={}",
        view_dark as u8, flush_ok as u8
    ));
    for host in hosts {
        if !host.is_null() && IsWindow(host) != 0 {
            InvalidateRect(host, null(), 0);
        }
    }
    for block in blocks {
        apply_view_theme(block, "theme-change", true);
    }
}

pub unsafe fn current_alpha() -> u8 {
    manager().lock().unwrap().alpha
}

/// Marks a block locked/unlocked. A locked native zone refuses sub-partition
/// switches and swallows left-button input on its view (no accidental drag,
/// move or icon re-arrangement); right-click menu and top-bar lock state stay.
pub unsafe fn set_locked(block: u8, locked: bool) {
    let mut m = manager().lock().unwrap();
    if let Some(zone) = m.zones.get_mut(&block) {
        zone.locked = locked;
    }
    log(&format!("lock block={block} locked={}", locked as u8));
}

/// Creates the Shell view for `path` inside the block's host window (no-op if
/// already attached to the same folder). Called after the first bar frame so
/// the cold start never blocks the status bar.
pub unsafe fn attach_view(block: u8, path: &Path, locked: bool) -> Result<(), String> {
    let (host, already_attached, current_key) = {
        let m = manager().lock().unwrap();
        let Some(zone) = m.zones.get(&block) else {
            return Err(format!("block {block} host not created"));
        };
        if !zone.host.is_null() && IsWindow(zone.host) == 0 {
            return Err(format!("block {block} host is no longer valid"));
        }
        (zone.host, zone.attached, zone.folder_key.clone())
    };
    if host.is_null() {
        return Err(format!("block {block} host missing"));
    }
    let key = positions::normalize_folder_key(&display_folder_path(path));
    if already_attached && current_key == key {
        set_locked(block, locked);
        return Ok(());
    }
    if already_attached {
        return switch_folder(block, path, locked);
    }
    if let Some(zone) = manager().lock().unwrap().zones.get_mut(&block) {
        zone.locked = locked;
    }
    create_shell_view(block, host, path)
}

/// v2.10.8: logs the real `FOLDERSETTINGS.fFlags`, DPI, icon size in DIP and
/// listview icon edge in px, next to the desktop list-view facts readable
/// cross-process (`desktop_style`, `desktop_exstyle`, `desktop_dpi`). The
/// desktop's own `FOLDERFLAGS` have no public cross-process getter, logged
/// honestly as `unavailable`.
unsafe fn log_view_flags(block: u8, fflags: u32, zone_dpi: u32, view: HWND, fv: *mut c_void) {
    let (dlv, desktop_src) = find_desktop_list_view();
    let (d_style, d_ex, d_dpi, d_showsel) = if !dlv.is_null() && IsWindow(dlv) != 0 {
        let style = GetWindowLongPtrW(dlv, GWL_STYLE) as u32;
        let ex = SendMessageW(dlv, diag::LVM_GETEXTENDEDLISTVIEWSTYLE as u32, 0, 0) as u32;
        (
            style,
            ex,
            GetDpiForWindow(dlv).max(96),
            diag::has_show_sel_always(style) as u8,
        )
    } else {
        (0, 0, 0, 0)
    };
    let mut icon_dip: i32 = -1;
    if !fv.is_null() {
        let vtbl = *(fv as *const *const IFolderView2Vtbl);
        let mut mode: i32 = 0;
        let mut size: i32 = 0;
        if ((*vtbl).get_view_mode_and_icon_size)(fv, &mut mode, &mut size) >= 0 {
            icon_dip = size;
        }
    }
    let list_views: Vec<HWND> = if !view.is_null() && IsWindow(view) != 0 {
        view_window_tree(view)
            .into_iter()
            .filter(|(_, class)| class.eq_ignore_ascii_case("SysListView32"))
            .map(|(hwnd, _)| hwnd)
            .collect()
    } else {
        Vec::new()
    };
    let mut zone_icon_px: i32 = -1;
    if let Some(lv) = list_views.first() {
        if let Some(px) = listview_icon_edge_px(*lv) {
            zone_icon_px = px;
        }
    }
    log(&format!(
        "view-flags block={block} fFlags=0x{fflags:08x} auto_arrange={} snap_to_grid={} no_header_all={} no_column_header={} desktop_fFlags=unavailable reason=cross-process desktop_lv_source={desktop_src} desktop_style=0x{d_style:08x} desktop_showselalways={d_showsel} desktop_exstyle=0x{d_ex:08x} desktop_dpi={d_dpi} zone_dpi={zone_dpi} icon_size={icon_dip} zone_icon_px={zone_icon_px} view_class={} listviews={}",
        diag::has_auto_arrange(fflags) as u8,
        diag::has_snap_to_grid(fflags) as u8,
        diag::has_no_header(fflags) as u8,
        diag::has_no_column_header(fflags) as u8,
        class_name_of(view),
        list_views.len()
    ));
}

unsafe fn create_shell_view(block: u8, host: HWND, path: &Path) -> Result<(), String> {
    let started = Instant::now();
    let abs_path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let display = display_folder_path(&abs_path);
    let folder_key = positions::normalize_folder_key(&display);
    let path_w = wide(&abs_path.to_string_lossy());
    log(&format!(
        "create-view-start block={block} path=\"{}\" folder_key=\"{folder_key}\"",
        abs_path.display()
    ));

    let mut item: *mut c_void = null_mut();
    let hr = SHCreateItemFromParsingName(path_w.as_ptr(), null_mut(), &IID_ISHELLITEM, &mut item);
    log(&format!(
        "sh-create-item block={block} hr=0x{:08x} path=\"{}\" item=0x{:x}",
        hr as u32,
        abs_path.display(),
        item as usize
    ));
    if hr < 0 || item.is_null() {
        log("error sh-create-item failed");
        return Err("SHCreateItemFromParsingName failed".into());
    }
    let mut folder: *mut c_void = null_mut();
    let item_vtbl = *(item as *const *const IShellItemVtbl);
    let hr = ((*item_vtbl).bind_to_handler)(
        item,
        null_mut(),
        &BHID_SFOBJECT,
        &IID_ISHELLFOLDER,
        &mut folder,
    );
    log(&format!(
        "bind-to-handler block={block} hr=0x{:08x} folder=0x{:x}",
        hr as u32, folder as usize
    ));
    if hr < 0 || folder.is_null() {
        com_release(item);
        return Err("BindToHandler(IShellFolder) failed".into());
    }
    let (enum_hr, enum_count) = count_shell_folder_objects(folder);
    log(&format!(
        "shell-folder-enum block={block} hr=0x{:08x} count={enum_count}",
        enum_hr as u32
    ));

    let mut psv: *mut c_void = null_mut();
    let folder_vtbl = *(folder as *const *const IShellFolderVtbl);
    // v2.10.2: the Shell view is created with the process dark policy already
    // active (ForceDark on a dark desktop), so its SysListView32 / items view
    // does not paint the light slab.
    reassert_process_view_mode();
    let hr = ((*folder_vtbl).create_view_object)(folder, host, &IID_ISHELLVIEW, &mut psv);
    log(&format!(
        "create-view-object block={block} hr=0x{:08x} psv=0x{:x}",
        hr as u32, psv as usize
    ));
    if hr < 0 || psv.is_null() {
        com_release(folder);
        com_release(item);
        return Err("CreateViewObject(IShellView) failed".into());
    }
    let browser = Box::into_raw(Box::new(BrowserObj {
        vtbl: &BROWSER_VTBL,
        refcount: 1,
        host_hwnd: host,
        active_view: psv,
    }));
    {
        // The browser holds one AddRef on the active view.
        let psv_unknown = *(psv as *const *const IUnknownVtbl);
        ((*psv_unknown).addref)(psv);
    }
    let fs = FOLDERSETTINGS {
        ViewMode: diag::FVM_ICON as u32,
        fFlags: diag::zone_folder_flags(),
    };
    let mut rc: RECT = zeroed();
    GetClientRect(host, &mut rc);
    let mut view_rect = RECT {
        left: 0,
        top: 0,
        right: (rc.right - rc.left).max(1),
        bottom: (rc.bottom - rc.top).max(1),
    };
    let mut view_hwnd: HWND = null_mut();
    let psv_vtbl = *(psv as *const *const IShellViewVtbl);
    let hr = ((*psv_vtbl).create_view_window)(
        psv,
        null_mut(),
        &fs,
        browser as *mut c_void,
        &mut view_rect,
        &mut view_hwnd,
    );
    log(&format!(
        "create-view-window block={block} hr=0x{:08x} view_hwnd=0x{:x} view_class={} rect={},{},{},{}",
        hr as u32,
        view_hwnd as usize,
        class_name_of(view_hwnd),
        view_rect.left,
        view_rect.top,
        view_rect.right,
        view_rect.bottom
    ));
    if hr < 0 || view_hwnd.is_null() {
        com_release(psv);
        com_release(folder);
        com_release(item);
        com_release(browser as *mut c_void);
        return Err("CreateViewWindow failed".into());
    }
    {
        let mut m = manager().lock().unwrap();
        let Some(zone) = m.zones.get_mut(&block) else {
            com_release(psv);
            com_release(folder);
            com_release(item);
            com_release(browser as *mut c_void);
            return Err("zone vanished".into());
        };
        zone.browser = browser as *mut c_void;
        zone.shell_view = psv;
        zone.shell_folder = folder;
        zone.shell_item = item;
        zone.view = view_hwnd;
        zone.path = abs_path.clone();
        zone.folder_key = folder_key.clone();
        zone.folder_display = display.clone();
        zone.item_count = -1;
        zone.restore_done = false;
        zone.attached = true;
        zone.last_selection_count = -1;
        zone.last_view_state.clear();
        zone.last_chrome_state.clear();
        zone.last_theme_state.clear();
        zone.last_lv_color_state.clear();
        zone.last_lv_shadow_state.clear();
        zone.grid_offset_x = 0;
        zone.grid_align_stable = false;
        zone.grid_align_attempts = 0;
        zone.last_grid_state.clear();
        zone.probe_due_ms = 0;
        zone.probe_done = false;
        zone.probe_attempts = 0;
        zone.theme_variant = 0;
        zone.last_saved_sig.clear();
        zone.last_sel_style_state.clear();
        zone.restore_report.clear();
        zone.dpi = GetDpiForWindow(host).max(96);
    }
    // v2.10.1: dark/light uxtheme on the view subtree before it paints:
    // stops the DirectUI items view from painting a light #F3F3F3 slab.
    apply_view_theme(block, "initial", true);
    let mut reported_hwnd: HWND = null_mut();
    let hr_get = ((*psv_vtbl).get_window)(psv, &mut reported_hwnd);
    log(&format!(
        "view-get-window block={block} hr=0x{:08x} hwnd=0x{:x} class={} matches_create={}",
        hr_get as u32,
        reported_hwnd as usize,
        class_name_of(reported_hwnd),
        (reported_hwnd == view_hwnd) as u8
    ));
    let ui_hr = ((*psv_vtbl).ui_activate)(psv, SVUIA_ACTIVATE_NOFOCUS as u32);
    manager()
        .lock()
        .unwrap()
        .focus
        .sync_ui_activate_state(block, UiActivateState::NoFocus);
    log(&format!(
        "view-ui-activate block={block} state=SVUIA_ACTIVATE_NOFOCUS hr=0x{:08x}",
        ui_hr as u32
    ));
    let mut fv: *mut c_void = null_mut();
    let hr = com_qi(psv, &IID_IFOLDERVIEW2, &mut fv);
    log(&format!(
        "folder-view2-query block={block} hr=0x{:08x} pfv=0x{:x}",
        hr as u32, fv as usize
    ));
    if let Some(zone) = manager().lock().unwrap().zones.get_mut(&block) {
        zone.folder_view2 = fv;
    }
    let zone_dpi = GetDpiForWindow(host).max(96);
    let mut count: i32 = -1;
    if !fv.is_null() {
        let vtbl = *(fv as *const *const IFolderView2Vtbl);
        let hr_flags = ensure_zone_folder_flags(fv);
        let (hr_get_flags, flags) = query_folder_flags(fv);
        log(&format!(
            "folder-flags block={block} stage=initial set_hr=0x{:08x} get_hr=0x{:08x} flags=0x{flags:08x} auto-arrange={} snap-to-grid={} no-header={} no-column-header={} contract_satisfied={}",
            hr_flags as u32,
            hr_get_flags as u32,
            diag::has_auto_arrange(flags) as u8,
            diag::has_snap_to_grid(flags) as u8,
            diag::has_no_header(flags) as u8,
            diag::has_no_column_header(flags) as u8,
            diag::folder_flags_satisfy_zone_contract(flags) as u8
        ));
        let align_line = apply_desktop_alignment(block, fv, view_hwnd, zone_dpi, "initial");
        log(&align_line);
        let mut actual_mode: i32 = 0;
        let mut actual_size: i32 = 0;
        let hr_get_vm =
            ((*vtbl).get_view_mode_and_icon_size)(fv, &mut actual_mode, &mut actual_size);
        log(&format!(
            "view-mode block={block} requested=FVM_ICON applied_via=desktop-align get_hr=0x{:08x} actual_mode={}({}) actual_icon_size={actual_size}",
            hr_get_vm as u32,
            diag::view_mode_name(actual_mode),
            actual_mode
        ));
        let fields = view_state_fields(fv);
        log(&format!("view-state block={block} stage=initial {fields}"));
        if let Some(zone) = manager().lock().unwrap().zones.get_mut(&block) {
            zone.last_view_state = fields;
        }
        let (hr_count, n) = query_item_count(fv);
        count = n;
        log(&format!(
            "folder-view-itemcount block={block} stage=after-uiactivate flags=SVGIO_ALLVIEW hr=0x{:08x} count={count}",
            hr_count as u32
        ));
        enforce_view_chrome(block, "initial", true);
    } else {
        log(&format!(
            "folder-view-itemcount block={block} skipped=no-IFolderView2"
        ));
        enforce_view_chrome(block, "initial", true);
    }
    let refresh_hr = ((*psv_vtbl).refresh)(psv);
    log(&format!(
        "view-refresh block={block} hr=0x{:08x}",
        refresh_hr as u32
    ));
    // Re-apply after Refresh in case the view built its DirectUI child late.
    apply_view_theme(block, "after-refresh", false);
    enforce_view_chrome(block, "after-refresh", false);
    if !fv.is_null() {
        let (hr_count, n) = query_item_count(fv);
        if n >= 0 {
            count = n;
        }
        log(&format!(
            "folder-view-itemcount block={block} stage=after-refresh flags=SVGIO_ALLVIEW hr=0x{:08x} count={count}",
            hr_count as u32
        ));
    }
    let now = now_ms();
    {
        let mut m = manager().lock().unwrap();
        if let Some(zone) = m.zones.get_mut(&block) {
            zone.item_count = count;
            zone.item_poll = ItemPoll::new(count, now, ITEM_POLL_TIMEOUT_MS);
        }
    }
    if count <= 0 {
        log(&format!(
            "itemcount-poll block={block} started_ms={now} timeout_ms={ITEM_POLL_TIMEOUT_MS} interval_ms=1000"
        ));
    }
    let uid = SUBCLASS_UID_BASE + block as usize;
    SetWindowSubclass(view_hwnd, Some(view_subclass), uid, block as usize);
    // v2.10.8: wrap CDefView's own IDropTarget with a thin proxy so hovering
    // an icon during an in-zone drag never drops onto the `.lnk` target
    // (see drag_drop.rs; v2.10.11 keeps the v2.10.9-level proxy only).
    drag_drop::install(block, view_hwnd, psv, &folder_key);
    // v2.10.9: the light-blue selection custom draw can live on a parent
    // other than view_hwnd; install the fallback hook as well.
    selection_draw::install_parent_hooks(block, view_hwnd);
    log_view_flags(block, diag::zone_folder_flags(), zone_dpi, view_hwnd, fv);
    refresh_key_target(block);
    let mut rc2: RECT = zeroed();
    GetClientRect(host, &mut rc2);
    let (fit_w, fit_h) = diag::fit_view_size(rc2.right - rc2.left, rc2.bottom - rc2.top);
    SetWindowPos(
        view_hwnd,
        null_mut(),
        0,
        0,
        fit_w,
        fit_h,
        SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_FRAMECHANGED,
    );
    enforce_view_chrome(block, "layout", false);
    UpdateWindow(view_hwnd);
    if let Some(zone) = manager().lock().unwrap().zones.get_mut(&block) {
        zone.probe_done = false;
        zone.probe_attempts = 0;
        zone.probe_due_ms = now_ms().saturating_add(PROBE_DELAY_MS);
    }
    maybe_restore_positions(block, "initial");
    // v2.10.3: align the zone grid origin with the real desktop grid (no-op
    // when there are no items yet; the 1 s observer retries once they appear).
    apply_grid_origin_alignment(block, "initial", true);
    // v2.10.10: one idempotent polish pass after the view is fully built
    // (theme on every current window incl. a late SysListView32, colours,
    // shadow, selection style, chrome, both hooks, layered alpha, redraw).
    polish_zone_view(block, "initial", true);
    log(&format!(
        "zone-ready block={block} elapsed_ms={:.1} items={count} view_class={} key_target_class={}",
        started.elapsed().as_secs_f64() * 1000.0,
        class_name_of(view_hwnd),
        class_name_of(refresh_key_target(block))
    ));
    Ok(())
}

/// Tears down the current view of `block` (saving positions first), leaving
/// the host window in place, then creates a view for `path` if it differs.
pub unsafe fn switch_folder(block: u8, path: &Path, locked: bool) -> Result<(), String> {
    switch_folder_inner(block, path, locked, None)
}

/// Like [`switch_folder`] but migrates the saved positions entry from
/// `migrate_from` to the new folder path (folder rename / partition root
/// change) between saving the outgoing view and creating the new view.
pub unsafe fn switch_folder_migrating(
    block: u8,
    path: &Path,
    locked: bool,
    migrate_from: &Path,
) -> Result<(), String> {
    switch_folder_inner(block, path, locked, Some(migrate_from))
}

/// Moves one folder entry inside `native-zone-positions.json` from the
/// normalized key of `from` to the key of `to`.
pub unsafe fn migrate_positions_key(from: &Path, to: &Path) {
    let path = manager().lock().unwrap().positions_path.clone();
    let from_display = display_folder_path(from);
    let to_display = display_folder_path(to);
    let from_key = positions::normalize_folder_key(&from_display);
    let to_key = positions::normalize_folder_key(&to_display);
    if from_key == to_key || from_key.is_empty() || to_key.is_empty() {
        return;
    }
    let mut loaded = positions::load_positions_file(&path);
    let Some(mut folder) = loaded.folders.remove(&from_key) else {
        return;
    };
    folder.display_path = Some(to_display);
    loaded.folders.insert(to_key.clone(), folder);
    let saved_at = positions::unix_now();
    let result = positions::save_positions_file(&path, &loaded.folders, saved_at);
    log(&format!(
        "pos-migrate from=\"{from_key}\" to=\"{to_key}\" write={}",
        match result {
            Ok(()) => "ok".to_owned(),
            Err(error) => format!("failed error=\"{}\"", error.replace('"', "'")),
        }
    ));
}

unsafe fn switch_folder_inner(
    block: u8,
    path: &Path,
    locked: bool,
    migrate_from: Option<&Path>,
) -> Result<(), String> {
    let (current_display, attached, host, locked_now) = {
        let m = manager().lock().unwrap();
        let Some(zone) = m.zones.get(&block) else {
            return Err(format!("block {block} host not created"));
        };
        (
            zone.folder_display.clone(),
            zone.attached,
            zone.host,
            zone.locked,
        )
    };
    let next_display = display_folder_path(path);
    let _ = locked_now;
    let decision = switch::plan_switch(block, locked, &current_display, &next_display);
    match &decision {
        SwitchDecision::BlockedLocked { .. } => {
            log(&format!(
                "switch-folder block={block} blocked=locked current=\"{current_display}\" next=\"{next_display}\""
            ));
            set_locked(block, true);
            return Err("当前子分区已锁定，请先取消锁定".into());
        }
        SwitchDecision::SameFolder { folder_key, .. } => {
            set_locked(block, locked);
            log(&format!(
                "switch-folder block={block} skipped=same-folder folder_key=\"{folder_key}\""
            ));
            return Ok(());
        }
        SwitchDecision::SaveThenLoad {
            from_key, to_key, ..
        } => {
            log(&format!(
                "switch-folder block={block} start from=\"{from_key}\" to=\"{to_key}\" stages={:?}",
                decision.stages()
            ));
        }
    }
    if attached {
        // Save the outgoing folder's positions before its view is destroyed.
        save_zone_positions(block, "switch");
        destroy_view(block, "switch");
    }
    if let Some(from) = migrate_from {
        migrate_positions_key(from, path);
    }
    set_locked(block, locked);
    if host.is_null() || IsWindow(host) == 0 {
        return Err(format!("block {block} host is no longer valid"));
    }
    let result = create_shell_view(block, host, path);
    if result.is_ok() {
        // v2.10.10: the switched sub-partition view gets the exact same
        // idempotent polish pass as the first load (theme / colours / shadow /
        // selection / chrome / hooks / layered alpha / redraw) and its own
        // `subzone-polish … subzone=…` log line.
        polish_zone_view(block, "switch", true);
    }
    result
}

/// Destroys the block's Shell view and releases its COM interfaces (positions
/// must already be saved by the caller if wanted).
unsafe fn destroy_view(block: u8, reason: &str) {
    let taken = {
        let mut m = manager().lock().unwrap();
        let Some(zone) = m.zones.get_mut(&block) else {
            return;
        };
        let values = (
            zone.shell_view,
            zone.folder_view2,
            zone.shell_folder,
            zone.shell_item,
            zone.browser,
            zone.view,
        );
        zone.shell_view = null_mut();
        zone.folder_view2 = null_mut();
        zone.shell_folder = null_mut();
        zone.shell_item = null_mut();
        zone.browser = null_mut();
        zone.view = null_mut();
        zone.key_target = null_mut();
        zone.attached = false;
        values
    };
    let (psv, fv, folder, item, browser, view) = taken;
    drag_drop::uninstall(block);
    selection_draw::uninstall_parent_hooks(block);
    forget_themed_windows(block);
    if !psv.is_null() {
        let vtbl = *(psv as *const *const IShellViewVtbl);
        let hr = ((*vtbl).destroy_view_window)(psv);
        log(&format!(
            "destroy-view-window block={block} reason={reason} hr=0x{:08x}",
            hr as u32
        ));
    }
    log(&format!(
        "destroy-view block={block} reason={reason} view=0x{:x}",
        view as usize
    ));
    if !fv.is_null() {
        com_release(fv);
    }
    if !psv.is_null() {
        com_release(psv);
    }
    if !folder.is_null() {
        com_release(folder);
    }
    if !item.is_null() {
        com_release(item);
    }
    if !browser.is_null() {
        com_release(browser);
    }
}

/// Removes a zone from the manager without touching its window (used when the
/// host window died with Explorer's DefView). Positions cannot be saved once
/// the window is gone; callers save earlier.
unsafe fn cleanup_zone_locked(m: &mut Manager, block: u8) {
    drag_drop::uninstall(block);
    selection_draw::uninstall_parent_hooks(block);
    forget_themed_windows(block);
    if let Some(zone) = m.zones.remove(&block) {
        if !zone.folder_view2.is_null() {
            com_release(zone.folder_view2);
        }
        if !zone.shell_view.is_null() {
            com_release(zone.shell_view);
        }
        if !zone.shell_folder.is_null() {
            com_release(zone.shell_folder);
        }
        if !zone.shell_item.is_null() {
            com_release(zone.shell_item);
        }
        if !zone.browser.is_null() {
            com_release(zone.browser);
        }
    }
    m.last_overflow.remove(&block);
}

unsafe fn cleanup_zone(block: u8, reason: &str) {
    let armed_here = {
        let m = manager().lock().unwrap();
        m.focus.is_armed() && m.focus.armed_block() == Some(block)
    };
    if armed_here {
        disarm_keyboard(reason);
    }
    save_zone_positions(block, reason);
    destroy_view(block, reason);
    manager().lock().unwrap().zones.remove(&block);
    log(&format!("zone-cleanup block={block} reason={reason}"));
}

/// Saves every attached zone's positions in one atomic batch (called before
/// shutdown cleanup, on Windows session end and on tray exit). Logs one
/// `pos-save-all total_zones=… saved_zones=… block2=N block3=N block4=N
/// block5=N path=…` summary after the per-zone lines.
pub unsafe fn save_all(reason: &str) {
    let (blocks, total_zones) = {
        let m = manager().lock().unwrap();
        let mut blocks: Vec<u8> = m
            .zones
            .values()
            .filter(|zone| zone.attached)
            .map(|zone| zone.block)
            .collect();
        blocks.sort_unstable();
        (blocks, m.zones.len())
    };
    let mut snapshots = Vec::with_capacity(blocks.len());
    for block in blocks {
        if let Some(snap) = collect_zone_snapshot(block, reason, true) {
            snapshots.push(snap);
        }
    }
    if snapshots.is_empty() {
        let path = manager().lock().unwrap().positions_path.clone();
        log(&format!(
            "pos-save-all total_zones={total_zones} saved_zones=0 block2=0 block3=0 block4=0 block5=0 path=\"{}\" trigger={reason} saved_at={} folders=0 write=skipped reason=no-attached-zones",
            path.display(),
            positions::unix_now()
        ));
        return;
    }
    write_zone_snapshots(&snapshots, reason, total_zones);
}

/// v2.10.5: dirty-checked autosave called by the 1 s observer every
/// `AUTOSAVE_INTERVAL_MS`. Reads the live positions of attached zones and
/// writes the shared JSON only for zones whose layout signature changed since
/// the last successful save, so a hard-killed process (taskkill / crash /
/// forced deploy) still has the latest icon layout on disk.
unsafe fn autosave_positions_if_changed() {
    let (blocks, total_zones) = {
        let m = manager().lock().unwrap();
        let mut blocks: Vec<u8> = m
            .zones
            .values()
            .filter(|zone| zone.attached)
            .map(|zone| zone.block)
            .collect();
        blocks.sort_unstable();
        (blocks, m.zones.len())
    };
    if blocks.is_empty() {
        return;
    }
    let mut snapshots = Vec::new();
    for block in blocks {
        let Some(snap) = collect_zone_snapshot(block, "autosave", false) else {
            continue;
        };
        if snap.status != "ok" {
            continue;
        }
        let unchanged = manager()
            .lock()
            .unwrap()
            .zones
            .get(&block)
            .is_some_and(|zone| {
                !zone.last_saved_sig.is_empty() && zone.last_saved_sig == snap.signature
            });
        if !unchanged {
            snapshots.push(snap);
        }
    }
    if snapshots.is_empty() {
        return;
    }
    write_zone_snapshots(&snapshots, "autosave", total_zones);
}

/// Shutdown: save positions, disarm focus, destroy views (hosts are destroyed
/// afterwards by the caller).
pub unsafe fn shutdown() {
    let armed = manager().lock().unwrap().focus.is_armed();
    if armed {
        disarm_keyboard("shutdown");
    }
    save_all("shutdown");
    let blocks: Vec<u8> = manager().lock().unwrap().zones.keys().copied().collect();
    for block in blocks {
        destroy_view(block, "shutdown");
    }
    let counters = {
        let mut m = manager().lock().unwrap();
        let counters = m.focus.counters_line();
        // Host windows are destroyed by the caller afterwards; their window
        // procs must no longer find a zone to clean up.
        m.zones.clear();
        counters
    };
    log(&format!("shutdown {counters}"));
}

/// v2.10.10: refreshes every attached zone's Shell view after the Shell icon
/// cache was flushed by 「修复失效图标」: `IShellView::Refresh()`, then
/// `LVM_REDRAWITEMS(0, count-1)` + `InvalidateRect` + `UpdateWindow` on every
/// `SysListView32` (and the view frame). Logs one `icon-refresh` line per zone.
pub unsafe fn refresh_all_views(reason: &str) {
    let blocks: Vec<(u8, *mut c_void, HWND)> = {
        let m = manager().lock().unwrap();
        m.zones
            .values()
            .filter(|zone| zone.attached)
            .map(|zone| (zone.block, zone.shell_view, zone.view))
            .collect()
    };
    for (block, psv, view) in blocks {
        if view.is_null() || IsWindow(view) == 0 {
            continue;
        }
        let mut refresh_hr: i32 = S_OK;
        if !psv.is_null() {
            let vtbl = *(psv as *const *const IShellViewVtbl);
            refresh_hr = ((*vtbl).refresh)(psv);
        }
        let list_views: Vec<HWND> = view_window_tree(view)
            .into_iter()
            .filter(|(_, class)| class.eq_ignore_ascii_case("SysListView32"))
            .map(|(hwnd, _)| hwnd)
            .collect();
        let mut redrawn = 0u32;
        let mut last_count = 0i32;
        for lv in &list_views {
            let count = SendMessageW(*lv, 0x1004 /* LVM_GETITEMCOUNT */, 0, 0) as i32;
            last_count = count;
            if count > 0 {
                SendMessageW(
                    *lv,
                    0x1015, /* LVM_REDRAWITEMS */
                    0,
                    (count - 1) as isize,
                );
            }
            InvalidateRect(*lv, null(), 1);
            UpdateWindow(*lv);
            redrawn = redrawn.saturating_add(1);
        }
        InvalidateRect(view, null(), 1);
        UpdateWindow(view);
        log(&format!(
            "icon-refresh block={block} reason={reason} psv_refresh_hr=0x{:08x} listviews={} redrawn={redrawn} count={last_count} view=0x{:x}",
            refresh_hr as u32,
            list_views.len(),
            view as usize
        ));
        // v2.10.14: re-assert theme (`DarkMode_Explorer`), zone base colour and
        // zone alpha right after every refresh so an Explorer recovery / icon
        // repair keeps the exact real-desktop brightness.
        polish_zone_view(block, "refresh-all", false);
    }
}

/// Drops manager state for a block whose host handle is no longer a window
/// (e.g. Explorer restarted and DefView destroyed its children).
pub unsafe fn forget_if_dead(block: u8) {
    let mut m = manager().lock().unwrap();
    let dead = m
        .zones
        .get(&block)
        .is_some_and(|zone| zone.host.is_null() || IsWindow(zone.host) == 0);
    if dead {
        log(&format!("prune-dead-host block={block}"));
        cleanup_zone_locked(&mut m, block);
    }
}

/// Re-fits every view to its host client rect (called after geometry / DPI
/// reconfiguration and after `ensure_embedded`).
pub unsafe fn relayout_all() {
    let blocks: Vec<u8> = manager().lock().unwrap().zones.keys().copied().collect();
    for block in blocks {
        layout_view(block);
    }
}

/// Honest overflow count for the top bar badge: current `ItemCount` minus the
/// visible grid capacity (`columns × rows`), or `None` when nothing overflows
/// or the zone has no view yet.
pub unsafe fn overflow_badge(block: u8) -> Option<i32> {
    let (fv, host) = {
        let m = manager().lock().unwrap();
        let zone = m.zones.get(&block)?;
        (zone.folder_view2, zone.host)
    };
    if fv.is_null() {
        return None;
    }
    let (hr, count) = query_item_count(fv);
    if hr < 0 || count <= 0 {
        return None;
    }
    let dpi = GetDpiForWindow(host).max(96);
    let mut rc: RECT = zeroed();
    if GetClientRect(host, &mut rc) == 0 {
        return None;
    }
    let width = (rc.right - rc.left).max(1);
    let height = (rc.bottom - rc.top).max(1);
    // v2.10.1: prefer the live view's own grid spacing so the visible capacity
    // matches the native icon grid (desktop-aligned). Fall back to the old
    // owner-drawn cell metrics (76.7 × 98.7 DIP, 8 DIP top padding, one extra
    // row) when the view reports no usable spacing.
    let (columns, rows) = if let Some((spacing_x, spacing_y)) = view_spacing_px(fv) {
        (
            (width / spacing_x.max(1)).max(1) as usize,
            (height / spacing_y.max(1)).max(1) as usize,
        )
    } else {
        let dpi_f = dpi as f64;
        let cell_w = (76.7 * dpi_f / 96.0).round().max(1.0) as i32;
        let columns = (width / cell_w).max(1) as usize;
        let height_dip = (height as f64 * 96.0 / dpi_f - 8.0).max(0.0);
        let rows = ((height_dip + 14.0) / 98.7).floor().max(0.0) as usize;
        (columns, rows)
    };
    let overflow = switch::overflow_count(count, columns, rows);
    (overflow > 0).then_some(overflow)
}

/// Cached overflow badge count from the 1 s observer (safe to read from the
/// top-bar paint path without touching COM). v2.10.11: no longer painted in
/// the status bar (the trailing `+N` after「工作分区」was removed).
pub fn overflow_badge_cached(block: u8) -> Option<i32> {
    let m = manager().lock().unwrap();
    m.last_overflow
        .get(&block)
        .copied()
        .filter(|count| *count > 0)
}

/// Position of the armed zone (for diagnostics / focus tests).
pub unsafe fn armed_block() -> Option<u8> {
    let m = manager().lock().unwrap();
    if m.focus.is_armed() {
        m.focus.armed_block()
    } else {
        None
    }
}

/// Counters line for the periodic sample log (ui_activate_focus / nofocus /
/// focus_disarms / handovers).
pub unsafe fn focus_counters() -> String {
    manager().lock().unwrap().focus.counters_line()
}
