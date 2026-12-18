#![cfg(windows)]

use crate::bounded_cache::BoundedCache;
use crate::theme;
use crate::win32_host;
use crate::win32_menu::{self, MenuEntry, MenuPlacement};
use crate::win32_shell;
use crate::win32_shortcut_review;
use crate::win32_system;
use crate::VERSION_LABEL;
use laideskla::config::{
    display_entry_name, list_workspace_entries, ConfigDocument, FenceDraft, FenceInfo,
    WorkspaceEntry, SETTINGS_FONT_MAX, SETTINGS_FONT_MIN, TOPBAR_FONT_MAX, TOPBAR_FONT_MIN,
};
use laideskla::file_ops;
use laideskla::geometry::{GeometryGate, GeometryNotice, GeometrySnapshot};
use laideskla::layout::{overflow_indices, DesktopLayout};
use laideskla::messages::{
    WM_DEFER_EMBED, WM_DEFER_SHELL_RECOVERY, WM_DIRECTORY_CHANGED, WM_MONITOR_UPDATE,
};
use laideskla::monitor::bar as monitor_bar;
use laideskla::partitions::{scan_block, scan_blocks};
use laideskla::recovery::{
    classify_taskbar_created, recovery_attempt_allowed, recovery_log_fields, RecoveryTrigger,
    TaskbarCreatedDisposition, MAX_RECOVERY_ATTEMPTS,
};
use laideskla::settings_layout;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::ffi::c_void;
use std::fs;
use std::mem::zeroed;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, ClientToScreen, CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW,
    Ellipse, EndPaint, FillRect, GetDC, GetSysColor, GetTextExtentPoint32W, InvalidateRect,
    Polygon, ReleaseDC, RoundRect, ScreenToClient, SelectObject, SetBkColor, SetBkMode, SetTextColor,
    CLEARTYPE_QUALITY, COLOR_DESKTOP, DEFAULT_CHARSET, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT,
    DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, HBRUSH, HDC, HFONT, PAINTSTRUCT, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{CreateEventW, ResetEvent, WaitForSingleObject};
use windows_sys::Win32::System::IO::{GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::UI::Controls::{
    InitCommonControlsEx, ICC_WIN95_CLASSES, INITCOMMONCONTROLSEX, NMTTDISPINFOW, TOOLTIPS_CLASSW,
    TTF_SUBCLASS, TTM_ADDTOOLW, TTM_DELTOOLW, TTM_SETMAXTIPWIDTH, TTN_GETDISPINFOW, TTS_ALWAYSTIP,
    TTS_NOPREFIX, TTTOOLINFOW,
};
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForSystem, GetDpiForWindow, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    SetFocus, VK_APPS, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F10, VK_F2, VK_HOME,
    VK_LEFT, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_UP,
};
use windows_sys::Win32::UI::Shell::{
    SHGetFileInfoW, SHGetFolderPathW, ShellExecuteW, ABN_POSCHANGED, CSIDL_DESKTOPDIRECTORY,
    SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFP_TYPE_CURRENT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow, DispatchMessageW,
    DrawIconEx, GetClassNameW, GetClientRect, GetCursorPos, GetDlgCtrlID, GetDlgItem,
    GetForegroundWindow, GetMessageW, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect,
    GetWindowTextLengthW, GetWindowTextW, IsChild, IsWindow, IsWindowVisible, KillTimer,
    MessageBoxW, MoveWindow, PostMessageW, PostQuitMessage, RegisterClassW, SendMessageW,
    SetForegroundWindow, SetLayeredWindowAttributes, SetTimer, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, TranslateMessage, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, DI_NORMAL, ES_AUTOHSCROLL,
    GWLP_WNDPROC, GWL_EXSTYLE, LBS_HASSTRINGS, LBS_NOINTEGRALHEIGHT, LBS_NOTIFY, LWA_ALPHA,
    MB_ICONERROR, MB_ICONWARNING, MB_OK, MB_YESNO, MSG, SM_CXSCREEN, SWP_NOACTIVATE, SWP_NOZORDER,
    SW_HIDE, SW_SHOW, SW_SHOWNA, SW_SHOWNORMAL, WM_ACTIVATE, WM_CLOSE, WM_COMMAND, WM_CREATE,
    WM_CTLCOLORBTN, WM_CTLCOLOREDIT,
    WM_CTLCOLORLISTBOX, WM_CTLCOLORSTATIC, WM_DESTROY, WM_DISPLAYCHANGE, WM_DRAWITEM,
    WM_ERASEBKGND, WM_HOTKEY, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCHITTEST, WM_NOTIFY, WM_PAINT, WM_RBUTTONUP, WM_SETTINGCHANGE,
    WM_SIZE, WM_TIMER, WM_WINDOWPOSCHANGED, WS_CAPTION, WS_CHILD, WS_EX_CLIENTEDGE, WS_EX_LAYERED,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_POPUP, WS_SYSMENU,
    WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};

#[link(name = "user32")]
unsafe extern "system" {
    fn SetCapture(hwnd: HWND) -> HWND;
    fn ReleaseCapture() -> i32;
    fn GetKeyState(key: i32) -> i16;
    fn RegisterHotKey(hwnd: HWND, id: i32, modifiers: u32, key: u32) -> i32;
    fn UnregisterHotKey(hwnd: HWND, id: i32) -> i32;
    fn OpenClipboard(hwnd: HWND) -> i32;
    fn EmptyClipboard() -> i32;
    fn SetClipboardData(format: u32, data: *mut c_void) -> *mut c_void;
    fn CloseClipboard() -> i32;
    fn UpdateWindow(hwnd: HWND) -> i32;
}

#[repr(C)]
struct WinSystemTime {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milliseconds: u16,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetLocalTime(time: *mut WinSystemTime);
    fn GlobalAlloc(flags: u32, bytes: usize) -> *mut c_void;
    fn GlobalLock(memory: *mut c_void) -> *mut c_void;
    fn GlobalUnlock(memory: *mut c_void) -> i32;
    fn GlobalFree(memory: *mut c_void) -> *mut c_void;
    fn CreateFileW(
        path: *const u16,
        access: u32,
        share: u32,
        security: *mut c_void,
        creation: u32,
        flags: u32,
        template: *mut c_void,
    ) -> *mut c_void;
    fn ReadDirectoryChangesW(
        directory: *mut c_void,
        buffer: *mut c_void,
        buffer_length: u32,
        watch_subtree: i32,
        filter: u32,
        bytes_returned: *mut u32,
        overlapped: *mut c_void,
        completion: Option<unsafe extern "system" fn(u32, u32, *mut c_void)>,
    ) -> i32;
    fn CancelIoEx(handle: *mut c_void, overlapped: *mut c_void) -> i32;
    fn CloseHandle(handle: *mut c_void) -> i32;
}

#[link(name = "wtsapi32")]
unsafe extern "system" {
    fn WTSRegisterSessionNotification(hwnd: HWND, flags: u32) -> i32;
    fn WTSUnRegisterSessionNotification(hwnd: HWND) -> i32;
}

const BAR_HEIGHT_DIP: i32 = 28;
/// While true (until the first frame is painted), box window creation skips
/// OLE drop-target registration; OLE initialization is deferred so it never
/// blocks the first frame (v2.9.3 startup audit).
static DEFER_DROP_REGISTRATION: AtomicBool = AtomicBool::new(true);
/// Active dark/light palette (v2.9.3 themeMode). Colour roles live in
/// `theme::DARK` / `theme::LIGHT`; every paint path reads them through `pal()`.
fn pal() -> &'static theme::Palette {
    theme::palette()
}
// Font alignment with C# v1.4.3 (TopBarWindow.xaml / FolderBox.cs): WPF
// default family is Segoe UI with Microsoft YaHei UI fallback for CJK,
// 13 DIP bar text (12 DIP version / box labels), SemiBold for "Desktop"
// and the visible fence button. GDI font linking performs the same CJK
// substitution; CLEARTYPE_QUALITY matches WPF's antialiased rendering.
// Before v2.2.2 paint never selected a font, so TextOutW used the stock
// bitmap SYSTEM_FONT: pixelated, unscaled by DPI, no lock glyph.
const FONT_FACE: &str = theme::FONT_FACE;
// WPF falls back to Segoe UI Symbol for the 🔒 lock glyph; GDI font
// linking instead gives it a double-width emoji advance that overflowed
// the fixed button width, so the lock is drawn separately in this face.
const FONT_SYMBOL_FACE: &str = theme::FONT_SYMBOL_FACE;
const FONT_NORMAL: i32 = theme::FONT_NORMAL;
const FONT_SEMIBOLD: i32 = theme::FONT_SEMIBOLD;
const FONT_BOLD: i32 = theme::FONT_BOLD;
const FONT_BAR_DIP: i32 = 13;
const FONT_SMALL_DIP: i32 = 12;
// Top-bar monitor/arrow sizes derive from `topbarFontSize` through
// `monitor_bar::topbar_fonts` (14 DIP / 18 DIP at the default 13 DIP base).
/// `(dpi, size DIP, weight, symbol face)` → cached `HFONT`.
type FontKey = (u32, i32, i32, bool);
static FONT_CACHE: OnceLock<Mutex<HashMap<FontKey, usize>>> = OnceLock::new();
unsafe fn ui_font(dpi: u32, size_dip: i32, weight: i32) -> HFONT {
    ui_font_face(dpi, size_dip, weight, false)
}
unsafe fn ui_font_face(dpi: u32, size_dip: i32, weight: i32, symbol: bool) -> HFONT {
    let cache = FONT_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut cache = cache.lock().unwrap();
    if let Some(font) = cache.get(&(dpi, size_dip, weight, symbol)) {
        return *font as HFONT;
    }
    // Negative height = character (em) height in pixels, i.e. DIP size
    // scaled by DPI exactly like WPF FontSize.
    let font = CreateFontW(
        -scale(size_dip, dpi),
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        0, // OUT_DEFAULT_PRECIS
        0, // CLIP_DEFAULT_PRECIS
        CLEARTYPE_QUALITY as u32,
        0, // DEFAULT_PITCH | FF_DONTCARE
        wide(if symbol { FONT_SYMBOL_FACE } else { FONT_FACE }).as_ptr(),
    );
    cache.insert((dpi, size_dip, weight, symbol), font as usize);
    font
}
const TIMER_REFRESH: usize = 1;
const TIMER_DEBOUNCE: usize = 2;
const TIMER_RECONFIGURE: usize = 4;
const TIMER_FULLSCREEN: usize = 5;
const WM_DEVICECHANGE_MESSAGE: u32 = 0x0219;
const WM_POWERBROADCAST_MESSAGE: u32 = 0x0218;
const WM_WTSSESSION_CHANGE_MESSAGE: u32 = 0x02b1;
const WM_DPICHANGED_MESSAGE: u32 = 0x02e0;
const PBT_APMRESUMESUSPEND: usize = 0x0007;
const PBT_APMRESUMEAUTOMATIC: usize = 0x0012;
const PBT_APMRESUMECRITICAL: usize = 0x0006;
const WTS_SESSION_LOCK: usize = 0x0007;
const WTS_SESSION_UNLOCK: usize = 0x0008;
const DBT_DEVICEARRIVAL: usize = 0x8000;
const DBT_DEVICEREMOVECOMPLETE: usize = 0x8004;
const WM_CONTEXTMENU: u32 = 0x007b;
const MK_SHIFT: usize = 0x0004;
const MK_CONTROL: usize = 0x0008;
const CLASS_BAR: &str = "LaiDeskLaRustTopBarV22";
const CLASS_BOX: &str = "LaiDeskLaRustFenceBoxV22";
const CLASS_SETTINGS: &str = "LaiDeskLaRustSettingsV25";
const CLASS_SEARCH: &str = "LaiDeskLaRustSearchV26";
const CLASS_OVERFLOW: &str = "LaiDeskLaRustOverflowV27";
const CLASS_TRAFFIC: &str = "LaiDeskLaRustTrafficV294";
const CLASS_GPU: &str = "LaiDeskLaRustGpuV294";
const CLASS_DISK: &str = "LaiDeskLaRustDiskV296";
const GLOBAL_SEARCH_HOTKEY_ID: i32 = 0x7f26;
const SEARCH_EDIT_ID: usize = 3001;
const SEARCH_LIST_ID: usize = 3002;
const OVERFLOW_LIST_ID: usize = 3101;
const SEARCH_REFRESH_TIMER: usize = 3;
const EN_CHANGE: usize = 0x0300;
const LBN_DBLCLK: usize = 2;
const LB_RESETCONTENT: u32 = 0x0184;
const LB_ADDSTRING: u32 = 0x0180;
const LB_SETCURSEL: u32 = 0x0186;
const LB_GETCURSEL: u32 = 0x0188;
const EM_SETSEL: u32 = 0x00b1;
// Top-bar layout (DIP):
// [dot 来桌面啦][2][3][4]   monitor line ... version [search] [work] date/time
// v2.9.3: the separate shortcut-review button was removed from the top bar;
// its action now lives in the shared tray/left-label right-click menu.
const BAR_BTN_X: i32 = 95;
// v2.9.9 (#5240/#5249/#5257): each partition button now carries a 15 DIP
// vector number badge (2/3/4/5) before its title, so the button is wide enough
// for the badge + 4 CJK glyphs at the 16 DIP maximum top-bar font.
const BAR_BTN_W: i32 = 94;
const BAR_BTN_STEP: i32 = 96;
const BAR_SEARCH_W: i32 = 210;
// Work-partition button (block 5) carries the same 15 DIP badge; 112 DIP
// fits badge + 4 CJK glyphs + the lock glyph at the 16 DIP maximum font.
const BAR_WORK_W: i32 = 112;
/// Left padding, badge size and badge-to-title gap (DIP) inside a top-bar button.
const BAR_BADGE_LEFT_DIP: i32 = 5;
const BAR_BADGE_SIZE_DIP: i32 = 15;
const BAR_BADGE_GAP_DIP: i32 = 4; 
// Monitor line: fixed slots centred horizontally inside the empty middle band,
// which starts 8 DIP right of the last partition button (block 4) and ends 8
// DIP before the version slot (which sits left of the search box). The band
// bounds are used to fit the widest tier and to centre the whole line; every
// slot has a constant width, so the centred origin never moves between frames.
// The right-cluster widths (clock, version) scale with the configurable
// top-bar font size.
const BAR_MONITOR_GAP_DIP: i32 = 8;
/// Right edge (DIP) of the leftmost cluster: title + partition buttons 2/3/4.
const BAR_PARTITIONS_RIGHT_DIP: i32 = BAR_BTN_X + 2 * BAR_BTN_STEP + BAR_BTN_W;
fn bar_dip_width(screen_width: i32, dpi: u32) -> i32 {
    screen_width * 96 / dpi as i32
}
fn bar_clock_x(
    screen_width: i32,
    dpi: u32,
    font_base: i32,
    twelve_hour: bool,
    date_format: monitor_bar::DateFormat,
    show_seconds: bool,
) -> i32 {
    bar_dip_width(screen_width, dpi)
        - 12
        - monitor_bar::topbar_clock_width(font_base, twelve_hour, date_format, show_seconds)
}
fn bar_work_x(
    screen_width: i32,
    dpi: u32,
    font_base: i32,
    twelve_hour: bool,
    date_format: monitor_bar::DateFormat,
    show_seconds: bool,
) -> i32 {
    bar_clock_x(screen_width, dpi, font_base, twelve_hour, date_format, show_seconds) - 8
        - BAR_WORK_W
}
fn bar_search_x(
    screen_width: i32,
    dpi: u32,
    font_base: i32,
    twelve_hour: bool,
    date_format: monitor_bar::DateFormat,
    show_seconds: bool,
) -> i32 {
    bar_work_x(screen_width, dpi, font_base, twelve_hour, date_format, show_seconds) - 8
        - BAR_SEARCH_W
}
/// Right edge (DIP) of the right-cluster slot that sits left of the version
/// label: the search box when it is shown, otherwise the work-partition button
/// (v2.9.7 `showSearch = false` hides the search box and shifts the version
/// label, so its 218 DIP band joins the monitor line).
fn bar_cluster_anchor(
    screen_width: i32,
    dpi: u32,
    font_base: i32,
    twelve_hour: bool,
    date_format: monitor_bar::DateFormat,
    show_seconds: bool,
    show_search: bool,
) -> i32 {
    if show_search {
        bar_search_x(screen_width, dpi, font_base, twelve_hour, date_format, show_seconds)
    } else {
        bar_work_x(screen_width, dpi, font_base, twelve_hour, date_format, show_seconds)
    }
}
/// Left edge (DIP) of the font-scaled version label slot.
fn bar_version_x(
    screen_width: i32,
    dpi: u32,
    font_base: i32,
    twelve_hour: bool,
    date_format: monitor_bar::DateFormat,
    show_seconds: bool,
    show_search: bool,
) -> i32 {
    bar_cluster_anchor(
        screen_width,
        dpi,
        font_base,
        twelve_hour,
        date_format,
        show_seconds,
        show_search,
    ) - monitor_bar::topbar_version_slot(font_base)
}
/// Right edge of the monitor line: the version label keeps its font-scaled slot.
/// With the search box hidden the monitor band extends right up to the version
/// slot (which itself slides next to the work button), freeing `BAR_SEARCH_W`.
fn bar_monitor_right(
    screen_width: i32,
    dpi: u32,
    font_base: i32,
    twelve_hour: bool,
    date_format: monitor_bar::DateFormat,
    show_seconds: bool,
    show_search: bool,
) -> i32 {
    bar_cluster_anchor(
        screen_width,
        dpi,
        font_base,
        twelve_hour,
        date_format,
        show_seconds,
        show_search,
    ) - monitor_bar::topbar_version_slot(font_base)
        - BAR_MONITOR_GAP_DIP
}
/// Left limit of the monitor line: 8 DIP right of the last partition button
/// (block 4), i.e. immediately after the leftmost partition switch cluster.
fn bar_monitor_left(_screen_width: i32, _dpi: u32, _font_base: i32) -> i32 {
    BAR_PARTITIONS_RIGHT_DIP + BAR_MONITOR_GAP_DIP
}
fn bar_block_at(
    x: i32,
    screen_width: i32,
    dpi: u32,
    font_base: i32,
    twelve_hour: bool,
    date_format: monitor_bar::DateFormat,
    show_seconds: bool,
) -> u8 {
    if x >= scale(
        bar_work_x(screen_width, dpi, font_base, twelve_hour, date_format, show_seconds),
        dpi,
    ) && x < scale(
        bar_work_x(screen_width, dpi, font_base, twelve_hour, date_format, show_seconds)
            + BAR_WORK_W,
        dpi,
    ) {
        return 5;
    }
    if x >= scale(BAR_BTN_X, dpi) && x < scale(BAR_BTN_X + 3 * BAR_BTN_STEP, dpi) {
        return (2 + (x - scale(BAR_BTN_X, dpi)) / scale(BAR_BTN_STEP, dpi)) as u8;
    }
    0
}

#[derive(Clone)]
struct BoxState {
    hwnd: HWND,
    tooltip_hwnd: HWND,
    tooltip_tool_ids: Vec<usize>,
    tooltip_text: Vec<u16>,
    fence: FenceInfo,
    entries: Vec<WorkspaceEntry>,
    /// Keyboard focus item; it remains separate from the multi-selection set.
    selected: Option<usize>,
    selection: HashSet<usize>,
    selection_anchor: Option<usize>,
    signature: u64,
}
struct CachedIcon(usize);

impl Drop for CachedIcon {
    fn drop(&mut self) {
        unsafe { DestroyIcon(self.0 as _) };
    }
}

struct DirectoryWatcher {
    handle: *mut c_void,
    thread: Option<JoinHandle<()>>,
    stopping: Arc<AtomicBool>,
}

unsafe impl Send for DirectoryWatcher {}

impl Drop for DirectoryWatcher {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::SeqCst);
        unsafe {
            if !self.handle.is_null() {
                CancelIoEx(self.handle, null_mut());
            }
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        unsafe {
            if !self.handle.is_null() {
                CloseHandle(self.handle);
                self.handle = null_mut();
            }
        }
    }
}

struct AppState {
    config: ConfigDocument,
    root: PathBuf,
    boxes: HashMap<u8, BoxState>,
    bar_hwnd: HWND,
    defview_hwnd: HWND,
    appbar_registered: bool,
    appbar_callback: u32,
    screen_width: i32,
    work_bottom: i32,
    bar_height: i32,
    dpi: u32,
    layout: DesktopLayout,
    icon_cache: BoundedCache<Arc<CachedIcon>>,
    icon_loading: HashSet<String>,
    missing_since: HashMap<u8, Instant>,
    watcher: Option<DirectoryWatcher>,
    shutting_down: bool,
    drag: Option<(u8, usize)>,
    drop_target: Option<(u8, usize, usize)>,
    search: String,
    search_hwnd: HWND,
    search_popup_hwnd: HWND,
    search_popup_edit: HWND,
    search_popup_list: HWND,
    search_results: Vec<SearchResult>,
    search_previous_foreground: HWND,
    search_hotkey_registered: bool,
    overflow_popup_hwnd: HWND,
    overflow_list_hwnd: HWND,
    overflow_items: Vec<PathBuf>,
    /// Detailed-traffic popup (left click on the top-bar traffic readout, v2.9.4).
    traffic_popup_hwnd: HWND,
    /// GPU details popup (left click on the top-bar GPU field, v2.9.4).
    gpu_popup_hwnd: HWND,
    /// Disk details popup (left click on the top-bar DISK/硬盘 field, v2.9.6).
    disk_popup_hwnd: HWND,
    settings_hwnd: HWND,
    /// Background sampling thread; `None` when the monitor line is switched off.
    monitor: Option<laideskla::monitor::MonitorThread>,
    tray_registered: bool,
    shell_recovery_pending: bool,
    /// Bounded retries for a deferred Explorer recovery, so a shell that
    /// refuses the tray/AppBar cannot turn into a once-per-second log loop.
    shell_recovery_attempts: u32,
    /// The `DefView` the boxes were attached to when the recovery trigger
    /// arrived; logged as `old-defview` on every recovery pass.
    shell_recovery_old_defview: HWND,
    /// Last applied primary-screen geometry; gates duplicate notifications and
    /// recognises the echoes our own AppBar rebuild produces.
    geometry: GeometryGate,
    session_notifications: bool,
    fullscreen_hidden: bool,
    foreground_hwnd: HWND,
}
#[derive(Clone)]
struct SearchResult {
    path: PathBuf,
    display: String,
    rank: u8,
    label: String,
}
// All access occurs on the UI thread (the mutex only makes callback access explicit).
// HWND is a raw Win32 handle and does not carry Rust thread-safety markers.
unsafe impl Send for AppState {}
static STATE: OnceLock<Mutex<AppState>> = OnceLock::new();
static SEARCH_OLD_PROC: OnceLock<isize> = OnceLock::new();
static SEARCH_POPUP_EDIT_OLD_PROC: OnceLock<isize> = OnceLock::new();
static SEARCH_POPUP_LIST_OLD_PROC: OnceLock<isize> = OnceLock::new();
static OVERFLOW_LIST_OLD_PROC: OnceLock<isize> = OnceLock::new();
static TASKBAR_CREATED_MESSAGE: OnceLock<u32> = OnceLock::new();
static SETTINGS_PAGE: AtomicUsize = AtomicUsize::new(0);
static SETTINGS_BLOCK: AtomicUsize = AtomicUsize::new(2);
fn state() -> &'static Mutex<AppState> {
    STATE.get().expect("window state initialized")
}

/// Milliseconds-since-process-start phase log (startup audit #4609). Every
/// line lands in `%TEMP%\LaiDeskLa-rust-ui.log` prefixed `startup +Nms:`.
fn startup_log(origin: Instant, message: &str) {
    log_error(&format!(
        "startup +{:.1}ms: {message}",
        origin.elapsed().as_secs_f64() * 1000.0
    ));
}

pub fn run(
    mut config: ConfigDocument,
    startup_origin: Instant,
    config_load_ms: f64,
) -> Result<(), String> {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let dpi = unsafe { GetDpiForSystem() }.max(96);
    let width = unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(800);
    let screen_height =
        unsafe { GetSystemMetrics(windows_sys::Win32::UI::WindowsAndMessaging::SM_CYSCREEN) }
            .max(600);
    let bottom = work_area_bottom(width);
    let bar_height = scale(BAR_HEIGHT_DIP, dpi);
    let root = config.partition_root_or_default();
    if let Some(issue) = config.load_issue() {
        log_error(&format!("config load failed: {issue}"));
    }
    let config_path = config
        .load_path()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "<unavailable>".to_owned());
    log_error(&format!("startup: config path={config_path}"));
    startup_log(
        startup_origin,
        &format!("config loaded in {config_load_ms:.1}ms path={config_path}"),
    );
    log_error(&format!("startup: primary DPI={dpi}"));
    log_error(&format!("startup: primary screen={width}x{screen_height}"));
    let first_run_started = Instant::now();
    match config.ensure_first_run(&root) {
        Ok(created) if !created.is_empty() => {
            log_error(&format!(
                "first run: created {} default partition(s) under {}",
                created.len(),
                root.display()
            ));
        }
        Ok(_) => {}
        Err(error) => log_error(&format!("first run bootstrap failed: {error}")),
    }
    startup_log(
        startup_origin,
        &format!(
            "first-run check in {:.1}ms",
            first_run_started.elapsed().as_secs_f64() * 1000.0
        ),
    );
    log_error(&format!(
        "startup: root={} work-area-bottom={bottom} bar-height={bar_height}",
        root.display()
    ));
    // Resolve the configured theme before any window is created/painted.
    theme::set_dark(laideskla::config::resolved_dark_theme(
        &config.theme_mode(),
        win32_system::system_prefers_dark(),
    ));
    let callback = unsafe { win32_host::register_appbar_message()? };
    // One directory pass for all four blocks instead of four full root scans.
    let scan_started = Instant::now();
    let scans = scan_blocks(&root, &[2, 3, 4, 5]).unwrap_or_else(|error| {
        log_error(&format!(
            "startup scan failed: root={} error={error}",
            root.display()
        ));
        vec![Vec::new(), Vec::new(), Vec::new(), Vec::new()]
    });
    let scan_ms = scan_started.elapsed().as_secs_f64() * 1000.0;
    let mut boxes = HashMap::new();
    for (index, block) in [2u8, 3, 4, 5].into_iter().enumerate() {
        let parts = &scans[index];
        log_error(&format!(
            "startup scan: block {block} found {} numbered partition(s)",
            parts.len()
        ));
        let desired_sub = config.fence(block).map(|fence| fence.sub);
        let part = desired_sub
            .and_then(|sub| parts.iter().find(|part| part.id.sub == sub))
            .or_else(|| parts.first());
        if let Some(part) = part {
            let fence = config
                .fences()
                .into_iter()
                .find(|f| f.block == block && f.sub == part.id.sub)
                .unwrap_or(FenceInfo {
                    block,
                    sub: part.id.sub,
                    path: part.path.clone(),
                    title: part.title.clone(),
                    hidden: block != 5,
                    locked: false,
                    item_positions: BTreeMap::new(),
                });
            // Hidden boxes are not painted on the first frame: defer their
            // folder listing until right after the first frame is on screen.
            let entries = if fence.hidden {
                Vec::new()
            } else {
                list_workspace_entries(&fence.path)
            };
            log_error(&format!(
                "startup: block {block} hidden={} entries_listed={}",
                fence.hidden,
                entries.len()
            ));
            boxes.insert(
                block,
                BoxState {
                    hwnd: null_mut(),
                    tooltip_hwnd: null_mut(),
                    tooltip_tool_ids: Vec::new(),
                    tooltip_text: vec![0; 4096],
                    entries,
                    selected: None,
                    selection: HashSet::new(),
                    selection_anchor: None,
                    signature: 0,
                    fence,
                },
            );
        }
    }
    startup_log(
        startup_origin,
        &format!("desktop scan (1 read_dir + visible listings) in {scan_ms:.1}ms"),
    );
    log_error(&format!(
        "startup: initialized {} box state(s)",
        boxes.len()
    ));
    let layout = DesktopLayout::primary(width, bar_height, bottom, dpi);
    for (block, box_state) in &mut boxes {
        sort_entries_by_positions(
            &mut box_state.entries,
            &box_state.fence.item_positions,
            layout.columns(*block),
        );
    }
    STATE
        .set(Mutex::new(AppState {
            config,
            root,
            boxes,
            bar_hwnd: null_mut(),
            defview_hwnd: null_mut(),
            appbar_registered: false,
            appbar_callback: callback,
            screen_width: width,
            work_bottom: bottom,
            bar_height,
            dpi,
            layout,
            icon_cache: BoundedCache::new(),
            icon_loading: HashSet::new(),
            missing_since: HashMap::new(),
            watcher: None,
            shutting_down: false,
            drag: None,
            drop_target: None,
            search: String::new(),
            search_hwnd: null_mut(),
            search_popup_hwnd: null_mut(),
            search_popup_edit: null_mut(),
            search_popup_list: null_mut(),
            search_results: Vec::new(),
            search_previous_foreground: null_mut(),
            search_hotkey_registered: false,
            overflow_popup_hwnd: null_mut(),
            overflow_list_hwnd: null_mut(),
            overflow_items: Vec::new(),
            traffic_popup_hwnd: null_mut(),
            gpu_popup_hwnd: null_mut(),
            disk_popup_hwnd: null_mut(),
            settings_hwnd: null_mut(),
            monitor: None,
            tray_registered: false,
            shell_recovery_pending: false,
            shell_recovery_attempts: 0,
            shell_recovery_old_defview: null_mut(),
            geometry: GeometryGate::new(),
            session_notifications: false,
            fullscreen_hidden: false,
            foreground_hwnd: null_mut(),
        }))
        .map_err(|_| "window state was already initialized".to_owned())?;
    startup_log(startup_origin, "state initialized; entering message_loop");
    unsafe { message_loop(startup_origin) }
}

pub fn run_shellmenu_probe(path: &std::path::Path) -> Result<win32_shell::ShellMenuAction, String> {
    unsafe {
        let instance = GetModuleHandleW(null());
        if instance.is_null() {
            return Err("GetModuleHandleW failed".into());
        }
        let class_name = "LaiDeskLaRustShellMenuProbeV22";
        register_class(instance, class_name, Some(shellmenu_probe_proc))?;
        let owner = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            wide(class_name).as_ptr(),
            wide("").as_ptr(),
            WS_POPUP,
            0,
            0,
            1,
            1,
            null_mut_hwnd(),
            null_mut(),
            instance,
            null(),
        );
        if owner.is_null() {
            return Err("Shell-menu probe owner window creation failed".into());
        }
        if let Err(error) = win32_shell::initialize_probe_com() {
            DestroyWindow(owner);
            return Err(error);
        }
        let result = (|| {
            let mut point: POINT = zeroed();
            if GetCursorPos(&mut point) == 0 {
                return Err("GetCursorPos failed".into());
            }
            win32_shell::show_item_context_menu(owner, path, point.x, point.y)
        })();
        win32_shell::uninitialize_probe_com();
        DestroyWindow(owner);
        result
    }
}

unsafe extern "system" fn shellmenu_probe_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    if let Some(result) = win32_shell::handle_menu_message(msg, wp, lp) {
        return result as LRESULT;
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

/// Runs a menu action chosen from either the tray icon's right-click menu or
/// the top bar's「来桌面啦」right-click menu. Both entry points share the same
/// menu definition (`win32_system::tray_menu_entries`) and land here.
unsafe fn dispatch_tray_action(hwnd: HWND, action: win32_system::TrayAction) {
    match action {
        win32_system::TrayAction::ToggleBar => toggle_bar(hwnd),
        win32_system::TrayAction::ToggleMonitor => {
            let enabled = { state().lock().unwrap().config.show_monitor() };
            set_monitor_enabled(!enabled);
        }
        win32_system::TrayAction::ToggleDividers => {
            let boxes = {
                let mut s = state().lock().unwrap();
                let shown = !s.config.show_dividers();
                s.config.set_show_dividers(shown);
                if let Err(e) = s.config.save() {
                    log_error(&format!("config save after toggling dividers: {e}"));
                }
                s.boxes.values().map(|b| b.hwnd).collect::<Vec<_>>()
            };
            // Invalidate after dropping the lock: WM_PAINT re-locks state.
            for h in boxes {
                if !h.is_null() {
                    InvalidateRect(h, null(), 0);
                }
            }
        }
        win32_system::TrayAction::ToggleAutoStart => {
            let enabled = !win32_system::auto_start_enabled();
            if let Err(e) = win32_system::set_auto_start(enabled) {
                log_error(&e);
            }
        }
        win32_system::TrayAction::ToggleWatchdog => {
            let enabled = {
                let mut s = state().lock().unwrap();
                let enabled = !s.config.watchdog_enabled();
                s.config.set_watchdog_enabled(enabled);
                if let Err(error) = s.config.save() {
                    log_error(&format!("config save after toggling watchdog: {error}"));
                }
                enabled
            };
            if enabled {
                if let Err(error) = win32_system::spawn_watchdog_guardian(std::process::id()) {
                    log_error(&format!("watchdog guardian startup failed: {error}"));
                }
            }
        }
        win32_system::TrayAction::ShortcutReview => {
            let root = state().lock().unwrap().root.clone();
            if let Err(e) = win32_shortcut_review::review_shortcuts(hwnd, &root) {
                log_error(&format!("shortcut review: {e}"));
            }
        }
        win32_system::TrayAction::OpenSettings => show_settings(hwnd),
        win32_system::TrayAction::OpenAbout => open_settings_page(hwnd, SETTINGS_PAGE_ABOUT),
        win32_system::TrayAction::Exit => {
            DestroyWindow(hwnd);
        }
        win32_system::TrayAction::None => {}
    }
}

// Monitor status-area right-click menu ids (v2.9.3 #4687). These live in a
// separate range from the tray menu and the partition menus.
const MONITOR_MENU_NETWORK: u32 = 0x6001;
const MONITOR_MENU_CPU: u32 = 0x6002;
const MONITOR_MENU_CPU_TEMP: u32 = 0x6003;
const MONITOR_MENU_MEMORY: u32 = 0x6004;
const MONITOR_MENU_DISK: u32 = 0x6005;
const MONITOR_MENU_DISK_TEMP: u32 = 0x6006;
const MONITOR_MENU_GPU: u32 = 0x6007;
const MONITOR_MENU_GPU_TEMP: u32 = 0x6008;
const MONITOR_MENU_TOGGLE_MONITOR: u32 = 0x6101;
const MONITOR_MENU_OPEN_SETTINGS: u32 = 0x6102;

/// Shared checkable menu for the status-bar monitor area: each monitor item
/// and each per-device temperature switch is listed with its current check.
fn monitor_menu_entries(items: &BTreeMap<String, bool>, monitor_shown: bool) -> Vec<MenuEntry> {
    let checked = |key: &str| items.get(key).copied().unwrap_or(true);
    vec![
        MenuEntry::check(MONITOR_MENU_NETWORK, "网速/流量", checked("network")),
        MenuEntry::check(MONITOR_MENU_CPU, "CPU 占用", checked("cpu")),
        MenuEntry::check(MONITOR_MENU_CPU_TEMP, "CPU 温度", checked("cpuTemperature")),
        MenuEntry::check(MONITOR_MENU_MEMORY, "内存占用", checked("memory")),
        MenuEntry::check(MONITOR_MENU_DISK, "硬盘占用", checked("disk")),
        MenuEntry::check(
            MONITOR_MENU_DISK_TEMP,
            "硬盘温度",
            checked("diskTemperature"),
        ),
        MenuEntry::check(MONITOR_MENU_GPU, "GPU 占用", checked("gpu")),
        MenuEntry::check(MONITOR_MENU_GPU_TEMP, "GPU 温度", checked("gpuTemperature")),
        MenuEntry::separator(),
        MenuEntry::item(
            MONITOR_MENU_TOGGLE_MONITOR,
            if monitor_shown {
                "关闭系统监控"
            } else {
                "打开系统监控"
            },
        ),
        MenuEntry::item(MONITOR_MENU_OPEN_SETTINGS, "打开状态栏设置"),
    ]
}

unsafe fn open_settings_page(owner: HWND, page: usize) {
    show_settings(owner);
    let settings_hwnd = settings_state().settings_hwnd;
    if !settings_hwnd.is_null() && IsWindow(settings_hwnd) != 0 {
        rebuild_settings_page(settings_hwnd, page);
        ShowWindow(settings_hwnd, SW_SHOWNORMAL);
        SetForegroundWindow(settings_hwnd);
    }
}

unsafe fn refresh_open_topbar_settings() {
    let settings_hwnd = settings_state().settings_hwnd;
    if !settings_hwnd.is_null()
        && IsWindow(settings_hwnd) != 0
        && SETTINGS_PAGE.load(Ordering::Relaxed) == SETTINGS_PAGE_TOPBAR
    {
        rebuild_settings_page(settings_hwnd, SETTINGS_PAGE_TOPBAR);
    }
}

unsafe fn handle_monitor_menu_choice(hwnd: HWND, chosen: u32) {
    let key = match chosen {
        MONITOR_MENU_NETWORK => "network",
        MONITOR_MENU_CPU => "cpu",
        MONITOR_MENU_CPU_TEMP => "cpuTemperature",
        MONITOR_MENU_MEMORY => "memory",
        MONITOR_MENU_DISK => "disk",
        MONITOR_MENU_DISK_TEMP => "diskTemperature",
        MONITOR_MENU_GPU => "gpu",
        MONITOR_MENU_GPU_TEMP => "gpuTemperature",
        MONITOR_MENU_TOGGLE_MONITOR => {
            let shown = state().lock().unwrap().config.show_monitor();
            set_monitor_enabled(!shown);
            refresh_open_topbar_settings();
            return;
        }
        MONITOR_MENU_OPEN_SETTINGS => {
            open_settings_page(hwnd, SETTINGS_PAGE_TOPBAR);
            return;
        }
        _ => return,
    };
    let current = state()
        .lock()
        .unwrap()
        .config
        .monitor_items()
        .get(key)
        .copied()
        .unwrap_or(true);
    if let Err(error) = update_config(|document| document.set_monitor_item(key, !current)) {
        log_error(&format!("monitor menu save {key}: {error}"));
        return;
    }
    invalidate_topbar();
    refresh_open_topbar_settings();
    log_error(&format!("monitor menu: {key} -> {}", !current));
}

unsafe fn message_loop(startup_origin: Instant) -> Result<(), String> {
    log_error("stage: message_loop entry");
    // Best-effort dark/light mode for system-drawn pieces (Shell item menu,
    // combo arrow, scroll bars) must be set before windows are created.
    theme::apply_preferred_app_mode(theme::is_dark());
    let taskbar_message = match win32_host::register_taskbar_created_message() {
        Ok(message) => message,
        Err(error) => {
            log_error(&error);
            0
        }
    };
    let _ = TASKBAR_CREATED_MESSAGE.set(taskbar_message);
    let instance = GetModuleHandleW(null());
    if instance.is_null() {
        return Err("GetModuleHandleW failed".into());
    }
    register_class(instance, CLASS_BAR, Some(topbar_proc))?;
    register_class(instance, CLASS_BOX, Some(box_proc))?;
    register_class(instance, CLASS_SETTINGS, Some(settings_proc))?;
    register_class(instance, CLASS_SEARCH, Some(search_popup_proc))?;
    register_class(instance, CLASS_OVERFLOW, Some(overflow_popup_proc))?;
    register_class(instance, CLASS_TRAFFIC, Some(traffic_popup_proc))?;
    register_class(instance, CLASS_GPU, Some(gpu_popup_proc))?;
    register_class(instance, CLASS_DISK, Some(disk_popup_proc))?;
    let bar = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
        wide(CLASS_BAR).as_ptr(),
        wide("").as_ptr(),
        WS_POPUP | 0x0200_0000, // WS_CLIPCHILDREN: bar paint must not overpaint search EDIT
        0,
        0,
        1,
        1,
        null_mut_hwnd(),
        null_mut(),
        instance,
        null(),
    );
    if bar.is_null() {
        return Err("top bar creation failed".into());
    }
    log_error("stage: bar created");
    startup_log(startup_origin, "top bar window created");
    {
        state().lock().unwrap().bar_hwnd = bar;
    }
    let session_notifications = WTSRegisterSessionNotification(bar, 0) != 0;
    state().lock().unwrap().session_notifications = session_notifications;
    if !session_notifications {
        log_error("WTSRegisterSessionNotification failed; lock/unlock notifications unavailable");
    }
    let root = state().lock().unwrap().root.clone();
    match start_directory_watcher(&root, bar) {
        Ok(watcher) => state().lock().unwrap().watcher = Some(watcher),
        Err(error) => log_error(&format!("directory watcher: {error}")),
    }
    let (width, height, callback, show_bar) = {
        let s = state().lock().unwrap();
        (
            s.screen_width,
            s.bar_height,
            s.appbar_callback,
            s.config.show_topbar(),
        )
    };
    {
        let mut s = state().lock().unwrap();
        s.layout = DesktopLayout::primary(
            width,
            if show_bar { height } else { 0 },
            s.work_bottom,
            s.dpi,
        );
    }
    log_error("stage: watcher done");
    startup_log(startup_origin, "directory watcher started");
    let (dpi, screen_width, font_base, twelve_hour, date_format, show_seconds, show_search) = {
        let s = state().lock().unwrap();
        (
            s.dpi,
            s.screen_width,
            s.config.topbar_font_size(),
            s.config.clock_format() == "12h",
            monitor_bar::DateFormat::parse(&s.config.date_format()),
            s.config.show_seconds(),
            s.config.show_search(),
        )
    };
    let bar_fonts = monitor_bar::topbar_fonts(font_base);
    let edit = CreateWindowExW(
        0,
        wide("EDIT").as_ptr(),
        wide("").as_ptr(),
        WS_CHILD | if show_search { WS_VISIBLE } else { 0 } | ES_AUTOHSCROLL as u32,
        scale(
            bar_search_x(
                screen_width,
                dpi,
                font_base,
                twelve_hour,
                date_format,
                show_seconds,
            ),
            dpi,
        ),
        scale(2, dpi),
        scale(BAR_SEARCH_W, dpi),
        scale(22, dpi),
        bar,
        100usize as *mut c_void,
        instance,
        null(),
    );
    state().lock().unwrap().search_hwnd = edit;
    if !edit.is_null() {
        let old_proc = SetWindowLongPtrW(
            edit,
            GWLP_WNDPROC,
            search_edit_proc as *const () as usize as isize,
        );
        if old_proc != 0 {
            let _ = SEARCH_OLD_PROC.set(old_proc);
        }
        let placeholder = wide("搜索桌面文件");
        SendMessageW(edit, 0x1501, 1, placeholder.as_ptr() as LPARAM);
        // WM_SETFONT with the same UI font as the bar text; DEFAULT_GUI_FONT was
        // smaller and a different face from everything around it.
        SendMessageW(
            edit,
            0x0030,
            ui_font(dpi, bar_fonts.bar, FONT_NORMAL) as usize,
            1,
        );
        // EM_SETMARGINS: C# SearchBox Padding 24,2,6,2 (magnifier + hint
        // overlay on the left, drawn in search_edit_proc WM_PAINT because
        // the EDIT cue banner does not render without a comctl32 v6
        // manifest).
        let left = scale(24, dpi) as isize;
        let right = scale(6, dpi) as isize;
        SendMessageW(edit, 0x00d3, 0x0001 | 0x0002, left | (right << 16));
    }
    log_error("stage: edit done");
    startup_log(startup_origin, "search edit created");
    log_error("stage: create_boxes");
    // Only boxes visible on the first frame are created before ShowWindow;
    // hidden blocks are deferred until after the first frame is painted.
    create_boxes(instance, false)?;
    startup_log(startup_origin, "visible partition boxes created");
    log_error("stage: before appbar");
    if show_bar {
        win32_host::register_appbar(bar, width, height, callback)?;
        state().lock().unwrap().appbar_registered = true;
        let snapshot = current_geometry(bar);
        state()
            .lock()
            .unwrap()
            .geometry
            .note_applied(snapshot, Instant::now());
    } else {
        let snapshot = current_geometry(bar);
        state().lock().unwrap().geometry.note_layout(snapshot);
    }
    log_error("stage: after appbar");
    startup_log(startup_origin, "appbar registered");
    let embedded = ensure_embedded(true)?;
    log_error(&format!(
        "startup: Explorer desktop view embedded={embedded}"
    ));
    startup_log(startup_origin, "partition boxes embedded in desktop view");
    ShowWindow(bar, if show_bar { SW_SHOW } else { SW_HIDE });
    InvalidateRect(bar, null(), 1);
    if !edit.is_null() {
        let show_search = state().lock().unwrap().config.show_search();
        ShowWindow(edit, if show_search { SW_SHOW } else { SW_HIDE });
        InvalidateRect(edit, null(), 1);
    }
    // Force the first paint now so the bar (and visible boxes) appear before
    // any deferred work runs; icons load asynchronously on their own worker.
    UpdateWindow(bar);
    let visible_boxes = {
        let s = state().lock().unwrap();
        s.boxes
            .values()
            .filter_map(|b| (!b.hwnd.is_null()).then_some(b.hwnd))
            .collect::<Vec<_>>()
    };
    for box_hwnd in visible_boxes {
        UpdateWindow(box_hwnd);
    }
    startup_log(
        startup_origin,
        "first frame visible (bar + visible boxes painted)",
    );
    // Deferred: list entries and create windows/tooltips/drop targets for the
    // hidden boxes after the first frame is already on screen.
    let deferred_started = Instant::now();
    register_all_drop_targets();
    let drop_ms = deferred_started.elapsed().as_secs_f64() * 1000.0;
    startup_log(
        startup_origin,
        &format!("OLE drop targets registered in {drop_ms:.1}ms"),
    );
    let boxes_started = Instant::now();
    create_deferred_boxes(instance);
    startup_log(
        startup_origin,
        &format!(
            "deferred hidden boxes ready in {:.1}ms",
            boxes_started.elapsed().as_secs_f64() * 1000.0
        ),
    );
    log_error("stage: tray");
    win32_system::add_tray_icon(bar)?;
    state().lock().unwrap().tray_registered = true;
    if let Err(error) = reconfigure_search_hotkey() {
        log_error(&format!("global search hotkey unavailable: {error}"));
        if let Err(balloon_error) = win32_system::show_tray_error(bar, "全局搜索热键不可用", &error)
        {
            log_error(&format!(
                "search hotkey conflict balloon failed: {balloon_error}"
            ));
        }
    }
    let (config_load_issue, corrupt_backup) = {
        let s = state().lock().unwrap();
        (
            s.config.load_issue().map(str::to_owned),
            s.config
                .corrupt_backup()
                .map(|path| path.display().to_string()),
        )
    };
    if let Some(issue) = config_load_issue {
        let (title, message) = match corrupt_backup {
            Some(backup) => (
                "配置已备份并重建",
                format!(
                    "旧配置文件损坏，已备份为：\n{backup}\n并以默认配置重建，设置现在可以正常保存。\n{issue}"
                ),
            ),
            None => (
                "配置加载失败",
                format!("配置文件加载失败，原文件未覆盖。\n{issue}"),
            ),
        };
        if let Err(error) = win32_system::show_tray_error(bar, title, &message) {
            log_error(&format!("tray config-error balloon failed: {error}"));
        }
    }
    start_monitor();
    startup_log(startup_origin, "monitor thread started");
    SetTimer(bar, TIMER_REFRESH, 1000, None);
    SetTimer(bar, TIMER_FULLSCREEN, 250, None);
    log_error("stage: message loop");
    startup_log(startup_origin, "entering message loop");
    let mut msg: MSG = zeroed();
    while GetMessageW(&mut msg, null_mut_hwnd(), 0, 0) > 0 {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    Ok(())
}

/// Create partition box windows. Startup passes `include_hidden = false` so
/// only boxes shown on the first frame are built before `ShowWindow(bar)`;
/// hidden blocks are created by [`create_deferred_boxes`] right after the
/// first frame is painted. Other callers (config/partition changes) keep
/// `include_hidden = true`.
unsafe fn create_boxes(instance: HINSTANCE, include_hidden: bool) -> Result<(), String> {
    for block in 2..=5 {
        let hidden = state()
            .lock()
            .unwrap()
            .boxes
            .get(&block)
            .is_some_and(|b| b.fence.hidden);
        if hidden && !include_hidden {
            continue;
        }
        if let Err(error) = create_box_for_block(instance, block) {
            log_error(&error);
        }
    }
    Ok(())
}

/// Deferred startup step (after first paint): list folder entries for hidden
/// boxes and create their windows/tooltips/drop targets. Hidden boxes are not
/// visible, so their entries are only needed when the user toggles them on.
unsafe fn create_deferred_boxes(instance: HINSTANCE) {
    for block in 2..=5 {
        let pending = {
            let s = state().lock().unwrap();
            s.boxes.get(&block).and_then(|b| {
                (b.hwnd.is_null() && b.fence.hidden).then(|| {
                    (
                        b.fence.path.clone(),
                        b.fence.item_positions.clone(),
                        s.layout.columns(block),
                    )
                })
            })
        };
        let Some((path, positions, columns)) = pending else {
            continue;
        };
        let mut entries = list_workspace_entries(&path);
        sort_entries_by_positions(&mut entries, &positions, columns);
        let signature = entry_signature(&entries);
        {
            let mut s = state().lock().unwrap();
            if let Some(b) = s.boxes.get_mut(&block) {
                if b.entries.is_empty() {
                    b.entries = entries;
                    b.signature = signature;
                }
            }
        }
        if let Err(error) = create_box_for_block(instance, block) {
            log_error(&error);
        }
    }
}

unsafe fn create_box_for_block(instance: HINSTANCE, block: u8) -> Result<(), String> {
    if state()
        .lock()
        .unwrap()
        .boxes
        .get(&block)
        .is_none_or(|b| !b.hwnd.is_null())
    {
        return Ok(());
    }
    let hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW,
        wide(CLASS_BOX).as_ptr(),
        wide("").as_ptr(),
        WS_POPUP,
        0,
        0,
        1,
        1,
        null_mut_hwnd(),
        null_mut(),
        instance,
        null(),
    );
    if hwnd.is_null() {
        return Err(format!("block {block} window creation failed"));
    }
    let visible = {
        let mut s = state().lock().unwrap();
        let Some(b) = s.boxes.get_mut(&block) else {
            drop(s);
            DestroyWindow(hwnd);
            return Err(format!("block {block} has no state"));
        };
        b.hwnd = hwnd;
        !b.fence.hidden
    };
    if visible {
        // Hidden boxes skip tooltip creation until they are first shown.
        match create_box_tooltip(hwnd, instance) {
            Ok(tooltip_hwnd) => {
                if let Some(b) = state().lock().unwrap().boxes.get_mut(&block) {
                    b.tooltip_hwnd = tooltip_hwnd;
                }
                sync_box_tooltips(block);
            }
            Err(error) => log_error(&format!("block {block} tooltip: {error}")),
        }
    }
    ShowWindow(hwnd, if visible { SW_SHOWNA } else { SW_HIDE });
    log_error(&format!(
        "box window: block {block} hwnd={hwnd:p} visible={visible}"
    ));
    if !DEFER_DROP_REGISTRATION.load(Ordering::Relaxed) {
        if let Err(error) = win32_shell::register_drop_target(hwnd, drop_callback) {
            log_error(&format!("register drop target for block {block}: {error}"));
        }
    }
    Ok(())
}

/// Deferred after first paint: initialize OLE once and register every existing
/// box window as a drop target.
unsafe fn register_all_drop_targets() {
    DEFER_DROP_REGISTRATION.store(false, Ordering::Relaxed);
    let windows = {
        let s = state().lock().unwrap();
        s.boxes
            .iter()
            .filter_map(|(block, b)| (!b.hwnd.is_null()).then_some((*block, b.hwnd)))
            .collect::<Vec<_>>()
    };
    for (block, hwnd) in windows {
        if let Err(error) = win32_shell::register_drop_target(hwnd, drop_callback) {
            log_error(&format!("register drop target for block {block}: {error}"));
        }
    }
}

unsafe fn create_box_tooltip(hwnd: HWND, instance: HINSTANCE) -> Result<HWND, String> {
    static CONTROLS_READY: OnceLock<bool> = OnceLock::new();
    let initialized = CONTROLS_READY.get_or_init(|| {
        let controls = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_WIN95_CLASSES,
        };
        unsafe { InitCommonControlsEx(&controls) != 0 }
    });
    if !initialized {
        return Err("InitCommonControlsEx failed".into());
    }
    let tooltip = CreateWindowExW(
        WS_EX_TOPMOST,
        TOOLTIPS_CLASSW,
        wide("").as_ptr(),
        WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX,
        0,
        0,
        0,
        0,
        hwnd,
        null_mut(),
        instance,
        null(),
    );
    if tooltip.is_null() {
        return Err("tooltip control creation failed".into());
    }
    let dpi = state().lock().unwrap().dpi;
    SendMessageW(tooltip, TTM_SETMAXTIPWIDTH, 0, scale(520, dpi) as LPARAM);
    Ok(tooltip)
}

/// Register callback-backed tools only for occupied visible icon cells.
unsafe fn sync_box_tooltips(block: u8) {
    let (hwnd, current_tooltip) = {
        let s = state().lock().unwrap();
        let Some(b) = s.boxes.get(&block) else {
            return;
        };
        (b.hwnd, b.tooltip_hwnd)
    };
    if hwnd.is_null() || IsWindow(hwnd) == 0 {
        return;
    }
    let tooltip = if current_tooltip.is_null() || IsWindow(current_tooltip) == 0 {
        if let Some(b) = state().lock().unwrap().boxes.get_mut(&block) {
            b.tooltip_hwnd = null_mut();
            b.tooltip_tool_ids.clear();
        }
        match create_box_tooltip(hwnd, GetModuleHandleW(null())) {
            Ok(tooltip) => {
                if let Some(b) = state().lock().unwrap().boxes.get_mut(&block) {
                    if b.hwnd == hwnd {
                        b.tooltip_hwnd = tooltip;
                    }
                }
                tooltip
            }
            Err(error) => {
                log_error(&format!("block {block} tooltip recreation: {error}"));
                return;
            }
        }
    } else {
        current_tooltip
    };
    let (old_ids, entries, positions, layout, dpi) = {
        let s = state().lock().unwrap();
        let Some(b) = s.boxes.get(&block) else {
            return;
        };
        (
            b.tooltip_tool_ids.clone(),
            b.entries.clone(),
            b.fence.item_positions.clone(),
            s.layout,
            s.dpi,
        )
    };
    if tooltip.is_null() {
        return;
    }
    for id in old_ids {
        let tool = TTTOOLINFOW {
            cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
            hwnd,
            uId: id,
            ..Default::default()
        };
        SendMessageW(
            tooltip,
            TTM_DELTOOLW,
            0,
            &tool as *const TTTOOLINFOW as LPARAM,
        );
    }

    let columns = layout.columns(block);
    let rows = layout.visible_rows(block, dpi);
    let cells = assigned_cells(&entries, &positions, columns);
    let mut ids = Vec::new();
    for (index, &(column, row)) in cells.iter().enumerate() {
        if row >= rows {
            continue;
        }
        let top = layout.grid_top_padding_px(dpi) + row as i32 * layout.cell_height_px;
        let tool = TTTOOLINFOW {
            cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
            uFlags: TTF_SUBCLASS,
            hwnd,
            uId: index + 1,
            rect: RECT {
                left: column as i32 * layout.cell_width_px,
                top,
                right: (column as i32 + 1) * layout.cell_width_px,
                bottom: top + layout.cell_height_px,
            },
            lpszText: (-1isize) as *mut u16,
            ..Default::default()
        };
        if SendMessageW(
            tooltip,
            TTM_ADDTOOLW,
            0,
            &tool as *const TTTOOLINFOW as LPARAM,
        ) != 0
        {
            ids.push(index + 1);
        }
    }
    if let Some(b) = state().lock().unwrap().boxes.get_mut(&block) {
        if b.hwnd == hwnd && b.tooltip_hwnd == tooltip {
            b.tooltip_tool_ids = ids;
        }
    }
}

unsafe fn box_tooltip_notification(hwnd: HWND, block: u8, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if lp == 0 {
        return DefWindowProcW(hwnd, WM_NOTIFY, wp, lp);
    }
    let notification = lp as *mut NMTTDISPINFOW;
    if (*notification).hdr.code != TTN_GETDISPINFOW {
        return DefWindowProcW(hwnd, WM_NOTIFY, wp, lp);
    }
    let text_pointer = {
        let mut s = state().lock().unwrap();
        let Some(b) = s.boxes.get_mut(&block) else {
            return 0;
        };
        if (*notification).hdr.hwndFrom != b.tooltip_hwnd {
            return DefWindowProcW(hwnd, WM_NOTIFY, wp, lp);
        }
        let Some(entry) = (*notification)
            .hdr
            .idFrom
            .checked_sub(1)
            .and_then(|index| b.entries.get(index))
        else {
            return 0;
        };
        let name = display_entry_name(&entry.name);
        let item_path = b.fence.path.join(&entry.name);
        let location = win32_shell::tooltip_location(&item_path);
        let text: Vec<u16> = format!("位置: {name} ({})", location.display())
            .encode_utf16()
            .collect();
        let length = text.len().min(b.tooltip_text.len().saturating_sub(1));
        b.tooltip_text.fill(0);
        b.tooltip_text[..length].copy_from_slice(&text[..length]);
        b.tooltip_text.as_mut_ptr()
    };
    (*notification).lpszText = text_pointer;
    0
}

unsafe fn ensure_embedded(force: bool) -> Result<bool, String> {
    let def = win32_host::find_def_view();
    if def.is_null() || IsWindow(def) == 0 {
        state().lock().unwrap().defview_hwnd = null_mut();
        return Ok(false);
    }
    let (old, windows) = {
        let mut s = state().lock().unwrap();
        let old = s.defview_hwnd;
        let layout = s.layout;
        let mut windows = Vec::new();
        for (&block, box_state) in &mut s.boxes {
            if !box_state.hwnd.is_null() && IsWindow(box_state.hwnd) == 0 {
                box_state.hwnd = null_mut();
                box_state.tooltip_hwnd = null_mut();
                box_state.tooltip_tool_ids.clear();
            }
            if !box_state.hwnd.is_null() {
                windows.push((block, box_state.hwnd, layout.rect(block).unwrap()));
            }
        }
        (old, windows)
    };
    let def_changed = old != def;
    for (block, hwnd, rect) in windows {
        let needs_embed = force || def_changed || !win32_host::is_child_of_def_view(hwnd, def);
        if needs_embed {
            win32_host::embed_in_def_view(
                hwnd,
                def,
                rect.left,
                rect.top,
                rect.width(),
                rect.height(),
            )
            .map_err(|error| format!("embed block {block}: {error}"))?;
        }
    }
    state().lock().unwrap().defview_hwnd = def;
    Ok(true)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GeometryTrigger {
    /// Recompute and re-layout only when the geometry actually changed (or the
    /// AppBar should be registered but is not).
    Changed,
    /// Explorer restarted: its AppBar registration is gone even when the
    /// numbers are identical, so rebuild unconditionally once.
    ShellRecovery,
}

/// Reads the primary-screen geometry the layout depends on. Pure read: no
/// window, AppBar or state is touched.
fn current_geometry(hwnd: HWND) -> GeometrySnapshot {
    let width = unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(800);
    let screen_height =
        unsafe { GetSystemMetrics(windows_sys::Win32::UI::WindowsAndMessaging::SM_CYSCREEN) }
            .max(600);
    let dpi = unsafe {
        if hwnd.is_null() {
            GetDpiForSystem()
        } else {
            GetDpiForWindow(hwnd)
        }
    }
    .max(96);
    GeometrySnapshot::new(
        width,
        screen_height,
        dpi,
        scale(BAR_HEIGHT_DIP, dpi),
        work_area_bottom(width),
    )
}

unsafe fn reconfigure_primary_geometry(
    hwnd: HWND,
    trigger: GeometryTrigger,
) -> Result<bool, String> {
    let snapshot = current_geometry(hwnd);
    let width = snapshot.screen_width;
    let screen_height = snapshot.screen_height;
    let dpi = snapshot.dpi;
    let height = snapshot.bar_height;
    let bottom = snapshot.work_bottom;
    let (old_width, old_height, registered, show_bar, hidden, callback) = {
        let s = state().lock().unwrap();
        (
            s.screen_width,
            s.bar_height,
            s.appbar_registered,
            s.config.show_topbar(),
            s.fullscreen_hidden,
            s.appbar_callback,
        )
    };
    let rebuild = trigger == GeometryTrigger::ShellRecovery;
    if trigger == GeometryTrigger::Changed {
        let s = state().lock().unwrap();
        let registration_current = registered == show_bar;
        if !s.geometry.needs_apply(snapshot) && registration_current {
            // Equal geometry and the AppBar already matches the config: do not
            // rebuild it, do not recover, do not even log. This equality gate
            // is what stops the v2.9.0 self-trigger loop.
            return Ok(false);
        }
    }
    {
        let mut s = state().lock().unwrap();
        s.screen_width = width;
        s.work_bottom = bottom;
        s.dpi = dpi;
        s.bar_height = height;
        s.layout = DesktopLayout::primary(width, if show_bar { height } else { 0 }, bottom, dpi);
        // AppBar positioning can synchronously send WM_WINDOWPOSCHANGED; keep
        // the callback from notifying a registration while it is being rebuilt.
        s.appbar_registered = false;
    }

    if rebuild && registered && !hwnd.is_null() {
        win32_host::remove_appbar(hwnd, old_width, old_height, callback);
    }
    let appbar_result = if hwnd.is_null() {
        Err("status-bar window is not available for AppBar recovery".to_owned())
    } else if show_bar {
        if rebuild || !registered {
            win32_host::register_appbar(hwnd, width, height, callback)
        } else {
            win32_host::position_appbar(hwnd, width, height, callback)
        }
    } else {
        if registered {
            win32_host::remove_appbar(hwnd, old_width, old_height, callback);
        }
        Ok(())
    };
    let appbar_registered = show_bar && appbar_result.is_ok();
    if let Err(error) = &appbar_result {
        log_error(&format!("AppBar reconfiguration: {error}"));
    }
    state().lock().unwrap().appbar_registered = appbar_registered;
    if rebuild && show_bar {
        appbar_result?;
    }

    if !hwnd.is_null() {
        ShowWindow(
            hwnd,
            if show_bar && !hidden {
                SW_SHOWNA
            } else {
                SW_HIDE
            },
        );
    }
    let edit = state().lock().unwrap().search_hwnd;
    let (font_base, twelve_hour, date_format, show_seconds, show_search) = {
        let s = state().lock().unwrap();
        (
            s.config.topbar_font_size(),
            s.config.clock_format() == "12h",
            monitor_bar::DateFormat::parse(&s.config.date_format()),
            s.config.show_seconds(),
            s.config.show_search(),
        )
    };
    let bar_fonts = monitor_bar::topbar_fonts(font_base);
    if !edit.is_null() {
        SetWindowPos(
            edit,
            null_mut(),
            scale(
                bar_search_x(
                    width,
                    dpi,
                    font_base,
                    twelve_hour,
                    date_format,
                    show_seconds,
                ),
                dpi,
            ),
            scale(2, dpi),
            scale(BAR_SEARCH_W, dpi),
            scale(22, dpi),
            0x0014, // SWP_NOZORDER | SWP_NOACTIVATE
        );
        SendMessageW(
            edit,
            0x0030,
            ui_font(dpi, bar_fonts.bar, FONT_NORMAL) as usize,
            1,
        );
        let left = scale(24, dpi) as isize;
        let right = scale(6, dpi) as isize;
        SendMessageW(edit, 0x00d3, 0x0001 | 0x0002, left | (right << 16));
        // v2.9.7: `showSearch = false` hides the search box; the bar paint then
        // lets the monitor line use its width.
        ShowWindow(edit, if show_search { SW_SHOW } else { SW_HIDE });
        InvalidateRect(edit, null(), 0);
    }
    refresh_all();
    for block in 2..=5 {
        sync_box_tooltips(block);
    }
    let _ = ensure_embedded(true)?;
    if !hwnd.is_null() {
        InvalidateRect(hwnd, null(), 0);
    }
    // Arm the echo window *after* the rebuild, so the display/work-area
    // notifications it produced are recognised as self-triggered.
    let (echoes, snapshot_changed) = {
        let mut s = state().lock().unwrap();
        let before = s.geometry.applied();
        s.geometry.note_applied(snapshot, Instant::now());
        (s.geometry.self_triggered_count(), before != Some(snapshot))
    };
    log_error(&format!(
        "primary geometry updated: {width}x{screen_height}, dpi={dpi}, work-area-bottom={bottom}, trigger={trigger:?}, appbar-recreated={rebuild}, numbers-changed={snapshot_changed}, self-triggered-echoes={echoes}"
    ));
    Ok(true)
}

/// Returns a window handle as an unsigned value plus its current `IsWindow`
/// state, for the recovery diagnostic log.
unsafe fn defview_log_state(hwnd: HWND) -> (usize, bool) {
    (hwnd as usize, !hwnd.is_null() && IsWindow(hwnd) != 0)
}

unsafe fn schedule_reconfiguration(hwnd: HWND) {
    KillTimer(hwnd, TIMER_RECONFIGURE);
    SetTimer(hwnd, TIMER_RECONFIGURE, 350, None);
}

/// Retries a deferred Explorer recovery more slowly than a display change, so
/// a shell that is not ready yet does not produce a 350 ms log storm.
unsafe fn schedule_recovery_retry(hwnd: HWND) {
    KillTimer(hwnd, TIMER_RECONFIGURE);
    SetTimer(hwnd, TIMER_RECONFIGURE, 1000, None);
}

unsafe fn recover_after_shell_restart(hwnd: HWND, source: RecoveryTrigger) {
    let (stored_defview, attempts) = {
        let mut s = state().lock().unwrap();
        s.shell_recovery_pending = true;
        s.shell_recovery_attempts = s.shell_recovery_attempts.saturating_add(1);
        (s.shell_recovery_old_defview, s.shell_recovery_attempts)
    };
    let current_defview = win32_host::find_def_view();
    let (old_handle, old_alive) = defview_log_state(stored_defview);
    let (current_handle, current_alive) = defview_log_state(current_defview);
    let fields = recovery_log_fields(source, old_handle, old_alive, current_handle, current_alive);
    log_error(&format!(
        "Explorer restart recovery pass {attempts}: {fields}"
    ));
    if !recovery_attempt_allowed(attempts) {
        let mut s = state().lock().unwrap();
        s.shell_recovery_pending = false;
        s.shell_recovery_attempts = 0;
        s.shell_recovery_old_defview = null_mut();
        log_error(&format!(
            "Explorer restart recovery gave up after {MAX_RECOVERY_ATTEMPTS} attempts: {fields}; the shell will refresh on the next TaskbarCreated or display event"
        ));
        return;
    }
    if current_defview.is_null() {
        schedule_recovery_retry(hwnd);
        return;
    }
    // The first pass after `TaskbarCreated` has to re-register the AppBar;
    // a retry caused by a deferred re-embed must not keep tearing the AppBar
    // down again (that would rebuild once per retry tick).
    let geometry_trigger = {
        let s = state().lock().unwrap();
        if s.appbar_registered {
            GeometryTrigger::Changed
        } else {
            GeometryTrigger::ShellRecovery
        }
    };
    if let Err(error) = reconfigure_primary_geometry(hwnd, geometry_trigger) {
        log_error(&format!(
            "Explorer restart recovery deferred: {error}; {fields}"
        ));
        schedule_recovery_retry(hwnd);
        return;
    }
    if let Err(error) = ensure_embedded(true) {
        log_error(&format!(
            "Explorer desktop-view re-embed deferred: {error}; {fields}"
        ));
        schedule_recovery_retry(hwnd);
        return;
    }
    win32_system::remove_tray_icon(hwnd);
    match win32_system::add_tray_icon(hwnd) {
        Ok(()) => state().lock().unwrap().tray_registered = true,
        Err(error) => {
            state().lock().unwrap().tray_registered = false;
            log_error(&format!(
                "Explorer tray-icon recovery deferred: {error}; {fields}"
            ));
            schedule_recovery_retry(hwnd);
            return;
        }
    }
    {
        let mut s = state().lock().unwrap();
        s.shell_recovery_pending = false;
        s.shell_recovery_attempts = 0;
        s.shell_recovery_old_defview = null_mut();
    }
    log_error(&format!(
        "Explorer restart recovery completed: {fields}; partitions, AppBar and tray icon refreshed"
    ));
}

unsafe fn check_fullscreen_and_shell_layer(hwnd: HWND) {
    let foreground = GetForegroundWindow();
    let (last_foreground, width, height, show_bar, current_fullscreen, own_windows) = {
        let s = state().lock().unwrap();
        let own_windows = std::iter::once(s.bar_hwnd)
            .chain(s.boxes.values().map(|box_state| box_state.hwnd))
            .chain([s.search_hwnd, s.search_popup_hwnd, s.settings_hwnd])
            .collect::<Vec<_>>();
        (
            s.foreground_hwnd,
            s.screen_width,
            GetSystemMetrics(windows_sys::Win32::UI::WindowsAndMessaging::SM_CYSCREEN),
            s.config.show_topbar(),
            s.fullscreen_hidden,
            own_windows,
        )
    };
    let foreground_changed = foreground != last_foreground;
    let is_own_window = own_windows.iter().any(|&window| {
        !window.is_null() && (foreground == window || IsChild(window, foreground) != 0)
    });
    let is_shell_desktop = is_shell_desktop_window(foreground);
    let mut fullscreen = false;
    if !foreground.is_null() && !is_own_window && !is_shell_desktop {
        let mut rect: RECT = zeroed();
        if GetWindowRect(foreground, &mut rect) != 0 {
            fullscreen =
                rect.left <= 0 && rect.top <= 0 && rect.right >= width && rect.bottom >= height;
        }
    }
    let transition = fullscreen != current_fullscreen;
    {
        let mut s = state().lock().unwrap();
        s.foreground_hwnd = foreground;
        s.fullscreen_hidden = fullscreen;
    }
    if transition && show_bar {
        ShowWindow(hwnd, if fullscreen { SW_HIDE } else { SW_SHOWNA });
    }
    if foreground_changed || transition {
        if (transition && !fullscreen) || (foreground_changed && is_shell_desktop) {
            if let Err(error) = ensure_embedded(true) {
                log_error(&format!("foreground-change embed refresh: {error}"));
            }
        }
        InvalidateRect(hwnd, null(), 0);
    }
}

unsafe fn is_shell_desktop_window(hwnd: HWND) -> bool {
    let mut class_name = [0u16; 256];
    let length = GetClassNameW(hwnd, class_name.as_mut_ptr(), class_name.len() as i32);
    if length <= 0 {
        return false;
    }
    matches!(
        String::from_utf16_lossy(&class_name[..length as usize]).as_str(),
        "Progman"
            | "WorkerW"
            | "SHELLDLL_DefView"
            | "SysListView32"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "MultitaskingViewFrame"
            | "TaskView"
    )
}

unsafe fn refresh_all() {
    {
        let mut s = state().lock().unwrap();
        for box_state in s.boxes.values_mut() {
            if !box_state.hwnd.is_null() && IsWindow(box_state.hwnd) == 0 {
                box_state.hwnd = null_mut();
                box_state.tooltip_hwnd = null_mut();
                box_state.tooltip_tool_ids.clear();
            }
        }
    }
    let (root, old_bottom, dpi, width) = {
        let s = state().lock().unwrap();
        (s.root.clone(), s.work_bottom, s.dpi, s.screen_width)
    };
    let bottom = work_area_bottom(width);
    let layout_changed = bottom != old_bottom;
    if layout_changed {
        let mut s = state().lock().unwrap();
        s.work_bottom = bottom;
        let bar_offset = if s.config.show_topbar() {
            s.bar_height
        } else {
            0
        };
        s.layout = DesktopLayout::primary(width, bar_offset, bottom, dpi);
    }
    // One root directory pass for all four blocks (was four full read_dirs
    // every refresh tick and at startup).
    let scans = match scan_blocks(&root, &[2, 3, 4, 5]) {
        Ok(scans) => scans,
        Err(error) => {
            log_error(&format!("partition scan: {error}"));
            vec![Vec::new(), Vec::new(), Vec::new(), Vec::new()]
        }
    };
    for (block_index, block) in [2u8, 3, 4, 5].into_iter().enumerate() {
        let mut parts = scans[block_index].clone();
        let current = {
            let s = state().lock().unwrap();
            s.boxes
                .get(&block)
                .map(|b| b.fence.clone())
                .or_else(|| s.config.fence(block))
                .or_else(|| {
                    parts.first().map(|part| FenceInfo {
                        block,
                        sub: part.id.sub,
                        path: part.path.clone(),
                        title: part.title.clone(),
                        hidden: block != 5,
                        locked: false,
                        item_positions: BTreeMap::new(),
                    })
                })
        };
        let Some(current) = current else {
            continue;
        };
        let part = if let Some(part) = parts.iter().find(|part| part.id.sub == current.sub) {
            Some(part.clone())
        } else {
            let expired = {
                let mut s = state().lock().unwrap();
                let since = *s.missing_since.entry(block).or_insert_with(Instant::now);
                since.elapsed() >= std::time::Duration::from_secs(3)
            };
            if !expired {
                continue;
            }
            if let Some(part) = parts.first() {
                Some(part.clone())
            } else {
                let target = root.join(format!("{block}.{}.{}", current.sub, current.title));
                if let Err(error) = fs::create_dir_all(&target) {
                    log_error(&format!("recreate partition {}: {error}", target.display()));
                    continue;
                }
                parts = match scan_block(&root, block) {
                    Ok(parts) => parts,
                    Err(error) => {
                        log_error(&format!("partition rescan block {block}: {error}"));
                        continue;
                    }
                };
                parts
                    .iter()
                    .find(|part| part.id.sub == current.sub)
                    .or_else(|| parts.first())
                    .cloned()
            }
        };
        let Some(part) = part else {
            continue;
        };
        let (create_window, config_changed, tooltips_changed) = {
            let mut s = state().lock().unwrap();
            s.missing_since.remove(&block);
            let columns = s.layout.columns(block);
            let positions = config_positions_for_sub(&s.config, block, part.id.sub);
            let mut changed_fence = None;
            let result = if let Some(b) = s.boxes.get_mut(&block) {
                let binding_changed = b.fence.sub != part.id.sub
                    || b.fence.path != part.path
                    || b.fence.title != part.title;
                let mut tooltips_changed = binding_changed || layout_changed;
                if b.fence.sub != part.id.sub {
                    b.fence.item_positions = positions;
                    b.selected = None;
                    b.selection.clear();
                    b.selection_anchor = None;
                }
                b.fence.sub = part.id.sub;
                b.fence.path = part.path.clone();
                b.fence.title = part.title.clone();
                let mut entries = list_workspace_entries(&part.path);
                sort_entries_by_positions(&mut entries, &b.fence.item_positions, columns);
                let signature = entry_signature(&entries);
                if signature != b.signature || entries != b.entries {
                    tooltips_changed = true;
                    let selected_names: HashSet<String> = b
                        .selection
                        .iter()
                        .filter_map(|&i| b.entries.get(i).map(|entry| entry.name.clone()))
                        .collect();
                    let selected_name = b
                        .selected
                        .and_then(|i| b.entries.get(i))
                        .map(|entry| entry.name.clone());
                    let anchor_name = b
                        .selection_anchor
                        .and_then(|i| b.entries.get(i))
                        .map(|entry| entry.name.clone());
                    b.entries = entries;
                    b.selected = selected_name
                        .and_then(|name| b.entries.iter().position(|entry| entry.name == name));
                    b.selection = b
                        .entries
                        .iter()
                        .enumerate()
                        .filter_map(|(i, entry)| selected_names.contains(&entry.name).then_some(i))
                        .collect();
                    b.selection_anchor = anchor_name
                        .and_then(|name| b.entries.iter().position(|entry| entry.name == name));
                    b.signature = signature;
                    if !b.hwnd.is_null() {
                        InvalidateRect(b.hwnd, null(), 0);
                    }
                }
                if binding_changed {
                    changed_fence = Some(b.fence.clone());
                }
                (b.hwnd.is_null(), binding_changed, tooltips_changed)
            } else {
                let fence = FenceInfo {
                    block,
                    sub: part.id.sub,
                    path: part.path.clone(),
                    title: part.title.clone(),
                    hidden: block != 5,
                    locked: false,
                    item_positions: positions,
                };
                let mut entries = list_workspace_entries(&part.path);
                sort_entries_by_positions(&mut entries, &fence.item_positions, columns);
                let signature = entry_signature(&entries);
                changed_fence = Some(fence.clone());
                s.boxes.insert(
                    block,
                    BoxState {
                        hwnd: null_mut(),
                        tooltip_hwnd: null_mut(),
                        tooltip_tool_ids: Vec::new(),
                        tooltip_text: vec![0; 4096],
                        fence,
                        entries,
                        selected: None,
                        selection: HashSet::new(),
                        selection_anchor: None,
                        signature,
                    },
                );
                (true, true, true)
            };
            if let Some(fence) = changed_fence {
                s.config.update_fence(
                    block,
                    fence.sub,
                    &fence.title,
                    &fence.path,
                    fence.hidden,
                    fence.locked,
                );
            }
            result
        };
        if config_changed {
            if let Err(error) = state().lock().unwrap().config.save() {
                log_error(&format!("config save after partition change: {error}"));
            }
        }
        if create_window {
            let instance = GetModuleHandleW(null());
            if let Err(error) = create_box_for_block(instance, block) {
                log_error(&error);
            }
        } else if tooltips_changed {
            sync_box_tooltips(block);
        }
    }
    let (bar, edit) = {
        let s = state().lock().unwrap();
        (s.bar_hwnd, s.search_hwnd)
    };
    let _ = ensure_embedded(false);
    if !bar.is_null() {
        InvalidateRect(bar, null(), 0);
    }
    if !edit.is_null() {
        InvalidateRect(edit, null(), 0);
    }
}

unsafe fn start_directory_watcher(
    root: &std::path::Path,
    owner: HWND,
) -> Result<DirectoryWatcher, String> {
    let path = root
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    let handle = CreateFileW(
        path.as_ptr(),
        0x0001,                   // FILE_LIST_DIRECTORY
        0x0001 | 0x0002 | 0x0004, // share read/write/delete
        null_mut(),
        3,                         // OPEN_EXISTING
        0x0200_0000 | 0x4000_0000, // FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED
        null_mut(),
    );
    if handle.is_null() || handle as isize == -1 {
        return Err(format!(
            "could not open {} for notifications",
            root.display()
        ));
    }
    let event = CreateEventW(null(), 1, 0, null());
    if event.is_null() {
        CloseHandle(handle);
        return Err("could not create the directory watcher event".into());
    }
    let handle_value = handle as usize;
    let owner_value = owner as usize;
    let event_value = event as usize;
    let stopping = Arc::new(AtomicBool::new(false));
    let worker_stopping = Arc::clone(&stopping);
    let thread = std::thread::Builder::new()
        .name("LaiDeskLa directory watcher".into())
        .spawn(move || {
            let directory = handle_value as *mut c_void;
            let window = owner_value as HWND;
            let event = event_value as *mut c_void;
            let mut buffer = [0u8; 16 * 1024];
            loop {
                if worker_stopping.load(Ordering::SeqCst) {
                    break;
                }
                let _ = ResetEvent(event);
                let mut overlapped: OVERLAPPED = zeroed();
                overlapped.hEvent = event;
                let started = ReadDirectoryChangesW(
                    directory,
                    buffer.as_mut_ptr() as *mut c_void,
                    buffer.len() as u32,
                    1,
                    0x0001 | 0x0002 | 0x0004 | 0x0008 | 0x0010 | 0x0100,
                    null_mut(),
                    &mut overlapped as *mut OVERLAPPED as *mut c_void,
                    None,
                );
                if started == 0 && GetLastError() != 997 {
                    let error = std::io::Error::last_os_error();
                    if !worker_stopping.load(Ordering::SeqCst) {
                        log_error(&format!("directory watcher stopped: {error}"));
                    }
                    break;
                }
                if WaitForSingleObject(event, u32::MAX) != 0 {
                    if !worker_stopping.load(Ordering::SeqCst) {
                        log_error("directory watcher event wait failed");
                    }
                    break;
                }
                let mut bytes = 0u32;
                if GetOverlappedResult(directory, &overlapped, &mut bytes, 0) == 0 {
                    let error = std::io::Error::last_os_error();
                    if worker_stopping.load(Ordering::SeqCst) || error.raw_os_error() == Some(995) {
                        break;
                    }
                    log_error(&format!("directory watcher completion failed: {error}"));
                    break;
                }
                if bytes > 0 {
                    PostMessageW(window, WM_DIRECTORY_CHANGED, 0, 0);
                }
            }
            CloseHandle(event);
        })
        .map_err(|error| {
            CloseHandle(event);
            CloseHandle(handle);
            format!("could not start directory watcher thread: {error}")
        })?;
    Ok(DirectoryWatcher {
        handle,
        thread: Some(thread),
        stopping,
    })
}

unsafe fn register_class(
    instance: HINSTANCE,
    name: &str,
    proc: windows_sys::Win32::UI::WindowsAndMessaging::WNDPROC,
) -> Result<(), String> {
    let n = wide(name);
    let c = windows_sys::Win32::UI::WindowsAndMessaging::WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
        lpfnWndProc: proc,
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: instance,
        hIcon: null_mut(),
        hCursor: null_mut(),
        hbrBackground: null_mut(),
        lpszMenuName: null(),
        lpszClassName: n.as_ptr(),
    };
    if RegisterClassW(&c) == 0 {
        let _ = windows_sys::Win32::Foundation::GetLastError();
    }
    Ok(())
}

unsafe extern "system" fn topbar_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if let Some(result) = win32_shell::handle_menu_message(msg, wp, lp) {
        return result as LRESULT;
    }
    if TASKBAR_CREATED_MESSAGE.get().copied() == Some(msg) && msg != 0 {
        // `TaskbarCreated` can also arrive while our own AppBar registration
        // settles. A genuine Explorer restart destroys the desktop view the
        // boxes are embedded in, so the stored DefView handle tells the two
        // apart. Anything arriving during an in-flight recovery is coalesced.
        let snapshot = current_geometry(hwnd);
        let current_defview = win32_host::find_def_view();
        let (pending, registered, stored_defview, geometry_matches) = {
            let s = state().lock().unwrap();
            (
                s.shell_recovery_pending,
                s.appbar_registered,
                s.defview_hwnd,
                s.geometry.applied() == Some(snapshot),
            )
        };
        let (old_handle, old_alive) = defview_log_state(stored_defview);
        let (current_handle, current_alive) = defview_log_state(current_defview);
        let defview_intact = old_alive && current_defview == stored_defview;
        let fields = recovery_log_fields(
            RecoveryTrigger::TaskbarCreated,
            old_handle,
            old_alive,
            current_handle,
            current_alive,
        );
        match classify_taskbar_created(pending, registered, geometry_matches, defview_intact) {
            TaskbarCreatedDisposition::Coalesce => {
                log_error(&format!(
                    "TaskbarCreated during an in-flight shell recovery: coalesced; {fields}"
                ));
                return 0;
            }
            TaskbarCreatedDisposition::IgnoreEcho => {
                log_error(&format!(
                    "ignored TaskbarCreated echo produced by our own AppBar rebuild: {fields}"
                ));
                return 0;
            }
            TaskbarCreatedDisposition::Recover => {}
        }
        log_error(&format!(
            "TaskbarCreated accepted as Explorer restart: {fields}; appbar-registered={registered}; geometry-matches={geometry_matches}"
        ));
        {
            let mut s = state().lock().unwrap();
            s.appbar_registered = false;
            s.tray_registered = false;
            s.defview_hwnd = null_mut();
            s.shell_recovery_old_defview = stored_defview;
            s.shell_recovery_pending = true;
            s.shell_recovery_attempts = 0;
        }
        PostMessageW(hwnd, WM_DEFER_SHELL_RECOVERY, 0, 0);
        return 0;
    }
    if msg == win32_system::WAKE_MESSAGE {
        let show_bar = {
            let s = state().lock().unwrap();
            s.config.show_topbar() && !s.fullscreen_hidden
        };
        if show_bar {
            ShowWindow(hwnd, SW_SHOWNA);
        }
        refresh_all();
        if let Err(error) = ensure_embedded(true) {
            log_error(&format!("duplicate-start wake refresh: {error}"));
        }
        return 0;
    }
    let callback = state().lock().unwrap().appbar_callback;
    if msg == win32_system::TRAY_MESSAGE {
        let (dividers_shown, monitor_shown, watchdog_enabled) = {
            let s = state().lock().unwrap();
            (
                s.config.show_dividers(),
                s.config.show_monitor(),
                s.config.watchdog_enabled(),
            )
        };
        let action = win32_system::tray_action(
            hwnd,
            lp as u32,
            dividers_shown,
            monitor_shown,
            watchdog_enabled,
        );
        dispatch_tray_action(hwnd, action);
        return 0;
    }
    if msg == callback && lp as u32 == ABN_POSCHANGED {
        // Explorer delivers this via SendMessage, possibly reentrantly from
        // inside SHAppBarMessage/SetWindowPos. Embedding inline re-enters
        // window creation/positioning and the state mutex; defer to the loop.
        let snapshot = current_geometry(hwnd);
        let (registered, notice) = {
            let mut s = state().lock().unwrap();
            let registered = s.appbar_registered;
            (
                registered,
                s.geometry.classify(snapshot, registered, Instant::now()),
            )
        };
        if !registered {
            // Mid-rebuild (or bar hidden): our own AppBar code already
            // repositions everything; re-entering here caused the loop.
            return 0;
        }
        if notice.needs_work() {
            schedule_reconfiguration(hwnd);
        } else if !notice.is_self_triggered() {
            PostMessageW(hwnd, WM_DEFER_EMBED, 0, 0);
        }
        return 0;
    }
    if msg == WM_DEFER_EMBED {
        let _ = ensure_embedded(true);
        return 0;
    }
    if msg == WM_DEFER_SHELL_RECOVERY {
        recover_after_shell_restart(hwnd, RecoveryTrigger::TaskbarCreated);
        return 0;
    }
    match msg {
        WM_HOTKEY if wp as i32 == GLOBAL_SEARCH_HOTKEY_ID => {
            show_search_popup(hwnd, "");
            0
        }
        WM_CTLCOLOREDIT => {
            let dc = wp as HDC;
            SetTextColor(dc, pal().text_main);
            SetBkColor(dc, pal().button_idle);
            settings_brush(pal().button_idle) as HBRUSH as LRESULT
        }
        WM_COMMAND if (wp & 0xffff) == 100 => {
            let edit = state().lock().unwrap().search_hwnd;
            if !edit.is_null() {
                let len = GetWindowTextLengthW(edit);
                let mut buf = vec![0u16; len as usize + 1];
                GetWindowTextW(edit, buf.as_mut_ptr(), buf.len() as i32);
                state().lock().unwrap().search = String::from_utf16_lossy(&buf[..len as usize]);
            }
            0
        }
        WM_PAINT => {
            paint_topbar(hwnd);
            0
        }
        WM_LBUTTONUP => {
            let x = (lp as u32 & 0xffff) as i16 as i32;
            // v2.9.4: a left click on the traffic readout opens the detailed
            // traffic popup, a left click on the GPU field opens the GPU details
            // popup; v2.9.6 adds the disk details popup on the DISK/硬盘 field.
            // Every other click goes to the partition buttons.
            if open_traffic_from_bar(hwnd, x) {
                return 0;
            }
            if open_gpu_from_bar(hwnd, x) {
                return 0;
            }
            if open_disk_from_bar(hwnd, x) {
                return 0;
            }
            // v2.9.3: no separate shortcut-review button on the bar; every
            // other left click goes to the partition-button hit test.
            toggle_from_bar(hwnd, x);
            0
        }
        WM_RBUTTONUP => {
            let x = (lp as u32 & 0xffff) as i16 as i32;
            let y = ((lp as u32 >> 16) & 0xffff) as i16 as i32;
            let (dpi, screen_width, bar_height, dividers_shown, monitor_shown, watchdog_enabled) = {
                let s = state().lock().unwrap();
                (
                    s.dpi,
                    s.screen_width,
                    s.bar_height,
                    s.config.show_dividers(),
                    s.config.show_monitor(),
                    s.config.watchdog_enabled(),
                )
            };
            let (font_base, twelve_hour, date_format, show_seconds, langs, show_search) = {
                let s = state().lock().unwrap();
                (
                    s.config.topbar_font_size(),
                    s.config.clock_format() == "12h",
                    monitor_bar::DateFormat::parse(&s.config.date_format()),
                    s.config.show_seconds(),
                    s.config.monitor_label_langs(),
                    s.config.show_search(),
                )
            };
            // Monitor right-click hit span follows the centred readout, not
            // the whole empty band (band fallback before the first snapshot).
            let monitor_hit = if monitor_shown {
                let items = state().lock().unwrap().config.monitor_items();
                monitor_hit_bounds(
                    hwnd,
                    dpi,
                    screen_width,
                    &items,
                    monitor_bar::topbar_fonts(font_base),
                    twelve_hour,
                    date_format,
                    show_seconds,
                    langs,
                    show_search,
                )
            } else {
                None
            };
            let in_monitor = monitor_hit.is_some_and(|(left, right)| x >= left && x < right);
            if x >= 0 && x < scale(BAR_BTN_X - 8, dpi) {
                // Leftmost「来桌面啦」right-click: same shared tray menu,
                // anchored just below the bar so it never covers the label.
                let mut anchor = POINT {
                    x: x.max(scale(8, dpi)),
                    y: bar_height,
                };
                let _ = ClientToScreen(hwnd, &mut anchor);
                let action = win32_system::show_tray_menu_below(
                    hwnd,
                    anchor.x,
                    anchor.y,
                    dividers_shown,
                    monitor_shown,
                    watchdog_enabled,
                );
                dispatch_tray_action(hwnd, action);
            } else if monitor_shown && in_monitor {
                // Status-monitor area right-click: checkable per-item menu
                // (independent from the left-label shared tray menu).
                let items = state().lock().unwrap().config.monitor_items();
                let entries = monitor_menu_entries(&items, monitor_shown);
                let mut anchor = POINT {
                    x: x.max(scale(8, dpi)),
                    y: bar_height,
                };
                let _ = ClientToScreen(hwnd, &mut anchor);
                if let Some(chosen) =
                    win32_menu::show_menu(hwnd, &entries, MenuPlacement::BelowPoint(anchor))
                {
                    handle_monitor_menu_choice(hwnd, chosen);
                }
            } else {
                bar_menu(hwnd, x, y);
            }
            0
        }
        WM_DIRECTORY_CHANGED => {
            KillTimer(hwnd, TIMER_DEBOUNCE);
            SetTimer(hwnd, TIMER_DEBOUNCE, 100, None);
            0
        }
        WM_TIMER if wp == TIMER_DEBOUNCE => {
            KillTimer(hwnd, TIMER_DEBOUNCE);
            refresh_all();
            0
        }
        WM_TIMER if wp == TIMER_REFRESH => {
            refresh_all();
            0
        }
        WM_TIMER if wp == TIMER_FULLSCREEN => {
            check_fullscreen_and_shell_layer(hwnd);
            0
        }
        WM_TIMER if wp == TIMER_RECONFIGURE => {
            KillTimer(hwnd, TIMER_RECONFIGURE);
            let shell_pending = state().lock().unwrap().shell_recovery_pending;
            if shell_pending {
                // Only a real TaskbarCreated sets this flag; the timer merely
                // retries an already-deferred recovery.
                recover_after_shell_restart(hwnd, RecoveryTrigger::RetryTimer);
            } else if let Err(error) = reconfigure_primary_geometry(hwnd, GeometryTrigger::Changed)
            {
                log_error(&format!("display/session reconfiguration: {error}"));
            }
            0
        }
        // The sampler only says "a new snapshot is ready"; the paint reads it.
        WM_MONITOR_UPDATE => {
            let (popup, gpu_popup, disk_popup) = {
                let s = state().lock().unwrap();
                if s.shutting_down {
                    return 0;
                }
                (
                    s.traffic_popup_hwnd,
                    s.gpu_popup_hwnd,
                    s.disk_popup_hwnd,
                )
            };
            InvalidateRect(hwnd, null(), 0);
            // Open detailed-traffic / GPU / disk details popups repaint live every second.
            if !popup.is_null() && IsWindow(popup) != 0 {
                InvalidateRect(popup, null(), 0);
            }
            if !gpu_popup.is_null() && IsWindow(gpu_popup) != 0 {
                InvalidateRect(gpu_popup, null(), 0);
            }
            if !disk_popup.is_null() && IsWindow(disk_popup) != 0 {
                InvalidateRect(disk_popup, null(), 0);
            }
            0
        }
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
            // "Follow system" theme reacts to Windows personalisation changes.
            refresh_system_theme_if_needed();
            // Same numbers inside the post-rebuild window are our own AppBar
            // echo: swallow them instead of scheduling another rebuild.
            let snapshot = current_geometry(hwnd);
            let notice = {
                let mut s = state().lock().unwrap();
                let registered = s.appbar_registered;
                s.geometry.classify(snapshot, registered, Instant::now())
            };
            if notice == GeometryNotice::Apply {
                schedule_reconfiguration(hwnd);
            }
            0
        }
        WM_POWERBROADCAST_MESSAGE
            if matches!(
                wp,
                PBT_APMRESUMESUSPEND | PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMECRITICAL
            ) =>
        {
            schedule_reconfiguration(hwnd);
            1
        }
        WM_WTSSESSION_CHANGE_MESSAGE if matches!(wp, WTS_SESSION_LOCK | WTS_SESSION_UNLOCK) => {
            schedule_reconfiguration(hwnd);
            0
        }
        WM_DEVICECHANGE_MESSAGE if matches!(wp, DBT_DEVICEARRIVAL | DBT_DEVICEREMOVECOMPLETE) => {
            schedule_reconfiguration(hwnd);
            1
        }
        WM_DPICHANGED_MESSAGE => {
            schedule_reconfiguration(hwnd);
            0
        }
        WM_WINDOWPOSCHANGED => {
            let notify = {
                let s = state().lock().unwrap();
                s.appbar_registered
                    .then_some((s.screen_width, s.bar_height, s.appbar_callback))
            };
            if let Some((width, height, callback)) = notify {
                // Guard dropped first: SHAppBarMessage can synchronously
                // re-enter this proc (ABN_POSCHANGED) which locks state.
                win32_host::notify_appbar_window_pos_changed(hwnd, width, height, callback);
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_KEYDOWN if wp as u16 == VK_ESCAPE => 0,
        WM_DESTROY => {
            KillTimer(hwnd, TIMER_REFRESH);
            KillTimer(hwnd, TIMER_DEBOUNCE);
            KillTimer(hwnd, TIMER_RECONFIGURE);
            KillTimer(hwnd, TIMER_FULLSCREEN);
            let _ = UnregisterHotKey(hwnd, GLOBAL_SEARCH_HOTKEY_ID);
            win32_system::remove_tray_icon(hwnd);
            let (
                registered,
                width,
                height,
                callback,
                children,
                icons,
                watcher,
                session_notifications,
                monitor,
                settings,
                search_popup,
                traffic_popup,
                gpu_popup,
                disk_popup,
            ) = {
                let mut s = state().lock().unwrap();
                s.shutting_down = true;
                let children = s.boxes.values().map(|b| b.hwnd).collect::<Vec<_>>();
                let icons = s.icon_cache.clear();
                let monitor = s.monitor.take();
                let settings = s.settings_hwnd;
                s.settings_hwnd = null_mut();
                let search_popup = s.search_popup_hwnd;
                s.search_popup_hwnd = null_mut();
                let traffic_popup = s.traffic_popup_hwnd;
                s.traffic_popup_hwnd = null_mut();
                let gpu_popup = s.gpu_popup_hwnd;
                s.gpu_popup_hwnd = null_mut();
                let disk_popup = s.disk_popup_hwnd;
                s.disk_popup_hwnd = null_mut();
                let watcher = s.watcher.take();
                let session_notifications = s.session_notifications;
                s.session_notifications = false;
                let registered = s.appbar_registered;
                s.appbar_registered = false;
                (
                    registered,
                    s.screen_width,
                    s.bar_height,
                    s.appbar_callback,
                    children,
                    icons,
                    watcher,
                    session_notifications,
                    monitor,
                    settings,
                    search_popup,
                    traffic_popup,
                    gpu_popup,
                    disk_popup,
                )
            };
            // Joins the sampling thread: PDH query and nvmlShutdown before process exit.
            drop(monitor);
            if session_notifications {
                WTSUnRegisterSessionNotification(hwnd);
            }
            // DirectoryWatcher::drop cancels the pending read and joins its worker.
            drop(watcher);
            if registered {
                win32_host::remove_appbar(hwnd, width, height, callback);
            }
            if !settings.is_null() {
                DestroyWindow(settings);
            }
            if !search_popup.is_null() {
                DestroyWindow(search_popup);
            }
            if !traffic_popup.is_null() {
                DestroyWindow(traffic_popup);
            }
            if !gpu_popup.is_null() {
                DestroyWindow(gpu_popup);
            }
            if !disk_popup.is_null() {
                DestroyWindow(disk_popup);
            }
            for child in children {
                if !child.is_null() {
                    DestroyWindow(child);
                }
            }
            drop(icons);
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe extern "system" fn search_edit_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    if msg == WM_KEYDOWN && wp as u16 == VK_RETURN {
        let len = GetWindowTextLengthW(hwnd);
        let mut buf = vec![0u16; len as usize + 1];
        GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        let owner = {
            let mut s = state().lock().unwrap();
            s.search = String::from_utf16_lossy(&buf[..len as usize]);
            s.bar_hwnd
        };
        let query = {
            let s = state().lock().unwrap();
            s.search.clone()
        };
        show_search_popup(owner, &query);
        return 0;
    }
    if msg == WM_PAINT {
        // Let the EDIT paint itself, then overlay magnifier + hint when
        // empty, mirroring the C# TextBlock overlay (⌕ 15 DIP at x=7,
        // hint 12 DIP muted at x=25).
        let result = if let Some(old) = SEARCH_OLD_PROC.get().copied() {
            let procedure: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT =
                std::mem::transmute(old);
            CallWindowProcW(Some(procedure), hwnd, msg, wp, lp)
        } else {
            DefWindowProcW(hwnd, msg, wp, lp)
        };
        if GetWindowTextLengthW(hwnd) == 0 {
            let (dpi, font_base) = {
                let s = state().lock().unwrap();
                (s.dpi, s.config.topbar_font_size())
            };
            let fonts = monitor_bar::topbar_fonts(font_base);
            let dc = GetDC(hwnd);
            if !dc.is_null() {
                let mut cr: RECT = zeroed();
                GetClientRect(hwnd, &mut cr);
                SetBkMode(dc, TRANSPARENT as i32);
                text_face(
                    dc,
                    RECT {
                        left: scale(7, dpi),
                        top: 0,
                        right: scale(25, dpi),
                        bottom: cr.bottom,
                    },
                    "⌕",
                    pal().text_muted,
                    dpi,
                    15,
                    FONT_NORMAL,
                    DT_LEFT,
                    true,
                );
                text(
                    dc,
                    RECT {
                        left: scale(25, dpi),
                        top: 0,
                        right: cr.right,
                        bottom: cr.bottom,
                    },
                    "搜索桌面文件",
                    pal().text_muted,
                    dpi,
                    fonts.small,
                    FONT_NORMAL,
                    DT_LEFT,
                );
                ReleaseDC(hwnd, dc);
            }
        }
        return result;
    }
    if let Some(old) = SEARCH_OLD_PROC.get().copied() {
        let procedure: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT =
            std::mem::transmute(old);
        return CallWindowProcW(Some(procedure), hwnd, msg, wp, lp);
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

unsafe extern "system" fn search_popup_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => {
            let dpi = state().lock().unwrap().dpi;
            let edit = CreateWindowExW(
                WS_EX_CLIENTEDGE,
                wide("EDIT").as_ptr(),
                wide("").as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32,
                scale(18, dpi),
                scale(16, dpi),
                scale(584, dpi),
                scale(32, dpi),
                hwnd,
                SEARCH_EDIT_ID as *mut c_void,
                GetModuleHandleW(null()),
                null(),
            );
            let list = CreateWindowExW(
                WS_EX_CLIENTEDGE,
                wide("LISTBOX").as_ptr(),
                wide("").as_ptr(),
                WS_CHILD
                    | WS_VISIBLE
                    | WS_TABSTOP
                    | WS_VSCROLL
                    | LBS_NOTIFY as u32
                    | LBS_HASSTRINGS as u32
                    | LBS_NOINTEGRALHEIGHT as u32,
                scale(18, dpi),
                scale(58, dpi),
                scale(584, dpi),
                scale(350, dpi),
                hwnd,
                SEARCH_LIST_ID as *mut c_void,
                GetModuleHandleW(null()),
                null(),
            );
            if !edit.is_null() {
                let old = SetWindowLongPtrW(
                    edit,
                    GWLP_WNDPROC,
                    search_popup_edit_proc as *const () as usize as isize,
                );
                if old != 0 {
                    let _ = SEARCH_POPUP_EDIT_OLD_PROC.set(old);
                }
                SendMessageW(
                    edit,
                    0x1501,
                    1,
                    wide("输入名称、拼音或路径").as_ptr() as LPARAM,
                );
                SendMessageW(
                    edit,
                    0x0030,
                    ui_font(dpi, FONT_BAR_DIP, FONT_NORMAL) as usize,
                    1,
                );
            }
            if !list.is_null() {
                let old = SetWindowLongPtrW(
                    list,
                    GWLP_WNDPROC,
                    search_popup_list_proc as *const () as usize as isize,
                );
                if old != 0 {
                    let _ = SEARCH_POPUP_LIST_OLD_PROC.set(old);
                }
                SendMessageW(
                    list,
                    0x0030,
                    ui_font(dpi, FONT_BAR_DIP, FONT_NORMAL) as usize,
                    1,
                );
            }
            let mut s = state().lock().unwrap();
            s.search_popup_edit = edit;
            s.search_popup_list = list;
            0
        }
        WM_SIZE => {
            let (edit, list, dpi) = {
                let s = state().lock().unwrap();
                (s.search_popup_edit, s.search_popup_list, s.dpi)
            };
            let mut client: RECT = zeroed();
            GetClientRect(hwnd, &mut client);
            if !edit.is_null() {
                MoveWindow(
                    edit,
                    scale(18, dpi),
                    scale(16, dpi),
                    (client.right - scale(36, dpi)).max(scale(100, dpi)),
                    scale(32, dpi),
                    1,
                );
            }
            if !list.is_null() {
                MoveWindow(
                    list,
                    scale(18, dpi),
                    scale(58, dpi),
                    (client.right - scale(36, dpi)).max(scale(100, dpi)),
                    (client.bottom - scale(74, dpi)).max(scale(80, dpi)),
                    1,
                );
            }
            0
        }
        WM_COMMAND => {
            let id = wp & 0xffff;
            let notify = (wp >> 16) & 0xffff;
            if id == SEARCH_EDIT_ID && notify == EN_CHANGE {
                SetTimer(hwnd, SEARCH_REFRESH_TIMER, 120, None);
                return 0;
            }
            if id == SEARCH_LIST_ID && notify == LBN_DBLCLK {
                open_selected_search_result(hwnd);
                return 0;
            }
            0
        }
        WM_TIMER if wp == SEARCH_REFRESH_TIMER => {
            KillTimer(hwnd, SEARCH_REFRESH_TIMER);
            refresh_search_popup(hwnd);
            0
        }
        WM_CTLCOLORBTN | WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            let dc = wp as HDC;
            SetTextColor(dc, pal().text_main);
            SetBkColor(dc, pal().bar_bg);
            settings_brush(pal().bar_bg) as HBRUSH as LRESULT
        }
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut paint: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(hwnd, &mut paint);
            let mut client: RECT = zeroed();
            GetClientRect(hwnd, &mut client);
            let brush = settings_brush(pal().bar_bg);
            FillRect(dc, &client, brush);
            EndPaint(hwnd, &paint);
            0
        }
        WM_CLOSE => {
            hide_search_popup(hwnd, true);
            0
        }
        WM_DESTROY => {
            KillTimer(hwnd, SEARCH_REFRESH_TIMER);
            let mut s = state().lock().unwrap();
            if s.search_popup_hwnd == hwnd {
                s.search_popup_hwnd = null_mut();
            }
            s.search_popup_edit = null_mut();
            s.search_popup_list = null_mut();
            s.search_results.clear();
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe extern "system" fn search_popup_edit_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    if msg == WM_KEYDOWN {
        match wp as u16 {
            VK_ESCAPE => {
                let popup = state().lock().unwrap().search_popup_hwnd;
                hide_search_popup(popup, true);
                return 0;
            }
            VK_DOWN | VK_UP => {
                let (popup, list) = {
                    let s = state().lock().unwrap();
                    (s.search_popup_hwnd, s.search_popup_list)
                };
                refresh_search_popup(popup);
                let result_count = state().lock().unwrap().search_results.len();
                if !list.is_null() && result_count > 0 {
                    let index = if wp as u16 == VK_UP {
                        result_count - 1
                    } else {
                        0
                    };
                    SendMessageW(list, LB_SETCURSEL, index, 0);
                    SetFocus(list);
                }
                return 0;
            }
            VK_RETURN => {
                let popup = state().lock().unwrap().search_popup_hwnd;
                open_selected_search_result(popup);
                return 0;
            }
            _ => {}
        }
    }
    if let Some(old) = SEARCH_POPUP_EDIT_OLD_PROC.get().copied() {
        let procedure: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT =
            std::mem::transmute(old);
        return CallWindowProcW(Some(procedure), hwnd, msg, wp, lp);
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

unsafe extern "system" fn search_popup_list_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    if msg == WM_KEYDOWN {
        match wp as u16 {
            VK_ESCAPE => {
                let popup = state().lock().unwrap().search_popup_hwnd;
                hide_search_popup(popup, true);
                return 0;
            }
            VK_RETURN => {
                let popup = state().lock().unwrap().search_popup_hwnd;
                open_selected_search_result(popup);
                return 0;
            }
            _ => {}
        }
    }
    if let Some(old) = SEARCH_POPUP_LIST_OLD_PROC.get().copied() {
        let procedure: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT =
            std::mem::transmute(old);
        return CallWindowProcW(Some(procedure), hwnd, msg, wp, lp);
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

unsafe fn show_search_popup(owner: HWND, initial_query: &str) {
    let (mut popup, dpi, width, height) = {
        let s = state().lock().unwrap();
        (
            s.search_popup_hwnd,
            s.dpi,
            s.screen_width,
            GetSystemMetrics(windows_sys::Win32::UI::WindowsAndMessaging::SM_CYSCREEN),
        )
    };
    let already_visible = !popup.is_null() && IsWindowVisible(popup) != 0;
    if !already_visible {
        let mut previous = GetForegroundWindow();
        if previous.is_null() || previous == popup {
            previous = owner;
        }
        state().lock().unwrap().search_previous_foreground = previous;
    }
    if popup.is_null() {
        let instance = GetModuleHandleW(null());
        let popup_width = scale(620, dpi);
        let popup_height = scale(430, dpi);
        popup = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            wide(CLASS_SEARCH).as_ptr(),
            wide("LaiDeskLa 搜索").as_ptr(),
            WS_POPUP | WS_CAPTION | WS_SYSMENU | 0x0200_0000,
            ((width - popup_width) / 2).max(0),
            ((height - popup_height) / 3).max(0),
            popup_width,
            popup_height,
            null_mut_hwnd(),
            null_mut(),
            instance,
            null(),
        );
        if popup.is_null() {
            log_error("search popup: CreateWindowExW failed");
            return;
        }
        state().lock().unwrap().search_popup_hwnd = popup;
    }
    let edit = state().lock().unwrap().search_popup_edit;
    if !edit.is_null() && (!already_visible || !initial_query.is_empty()) {
        SendMessageW(edit, 0x000c, 0, wide(initial_query).as_ptr() as LPARAM);
        SendMessageW(
            edit,
            EM_SETSEL,
            initial_query.encode_utf16().count(),
            initial_query.encode_utf16().count() as LPARAM,
        );
    }
    ShowWindow(popup, SW_SHOWNORMAL);
    SetForegroundWindow(popup);
    if !edit.is_null() {
        SetFocus(edit);
    }
    refresh_search_popup(popup);
}

unsafe fn hide_search_popup(popup: HWND, restore_focus: bool) {
    let (window, previous) = {
        let mut s = state().lock().unwrap();
        let window = if popup.is_null() {
            s.search_popup_hwnd
        } else {
            popup
        };
        let previous = s.search_previous_foreground;
        s.search_previous_foreground = null_mut();
        (window, previous)
    };
    if !window.is_null() {
        ShowWindow(window, SW_HIDE);
    }
    if restore_focus && !previous.is_null() && previous != window {
        SetForegroundWindow(previous);
    }
}

unsafe fn refresh_search_popup(popup: HWND) {
    if popup.is_null() {
        return;
    }
    KillTimer(popup, SEARCH_REFRESH_TIMER);
    let edit = state().lock().unwrap().search_popup_edit;
    if edit.is_null() {
        return;
    }
    let length = GetWindowTextLengthW(edit).max(0) as usize;
    let mut buffer = vec![0u16; length + 1];
    let copied = GetWindowTextW(edit, buffer.as_mut_ptr(), buffer.len() as i32).max(0) as usize;
    let query = String::from_utf16_lossy(&buffer[..copied]);
    let (root, scope, pinyin) = {
        let mut s = state().lock().unwrap();
        s.search = query.clone();
        (
            s.root.clone(),
            s.config.search_scope(),
            s.config.pinyin_initials(),
        )
    };
    let results = build_search_results(&root, &scope, &query, pinyin);
    let list = {
        let mut s = state().lock().unwrap();
        s.search_results = results;
        s.search_popup_list
    };
    if list.is_null() {
        return;
    }
    SendMessageW(list, LB_RESETCONTENT, 0, 0);
    let labels = state()
        .lock()
        .unwrap()
        .search_results
        .iter()
        .map(|result| result.label.clone())
        .collect::<Vec<_>>();
    for label in labels {
        let text = wide(&label);
        SendMessageW(list, LB_ADDSTRING, 0, text.as_ptr() as LPARAM);
    }
    if !state().lock().unwrap().search_results.is_empty() {
        SendMessageW(list, LB_SETCURSEL, 0, 0);
    }
}

unsafe fn open_selected_search_result(popup: HWND) {
    let (edit, list, cached_query) = {
        let s = state().lock().unwrap();
        (s.search_popup_edit, s.search_popup_list, s.search.clone())
    };
    let length = if edit.is_null() {
        0
    } else {
        GetWindowTextLengthW(edit).max(0) as usize
    };
    let mut buffer = vec![0u16; length + 1];
    if !edit.is_null() {
        GetWindowTextW(edit, buffer.as_mut_ptr(), buffer.len() as i32);
    }
    if String::from_utf16_lossy(&buffer[..length]) != cached_query {
        refresh_search_popup(popup);
    }
    let results = state().lock().unwrap().search_results.clone();
    if list.is_null() || results.is_empty() {
        return;
    }
    let selected = SendMessageW(list, LB_GETCURSEL, 0, 0);
    let Some(result) = results.get(if selected < 0 { 0 } else { selected as usize }) else {
        return;
    };
    let path = wide(&result.path.to_string_lossy());
    hide_search_popup(popup, false);
    if ShellExecuteW(
        popup,
        wide("open").as_ptr(),
        path.as_ptr(),
        null(),
        null(),
        SW_SHOWNORMAL,
    ) as isize
        <= 32
    {
        log_error(&format!("search open failed: {}", result.path.display()));
    }
}

unsafe extern "system" fn box_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if let Some(result) = win32_shell::handle_menu_message(msg, wp, lp) {
        return result as LRESULT;
    }
    let block = state()
        .lock()
        .unwrap()
        .boxes
        .iter()
        .find(|(_, b)| b.hwnd == hwnd)
        .map(|(n, _)| *n)
        .unwrap_or(0);
    match msg {
        WM_NOTIFY => box_tooltip_notification(hwnd, block, wp, lp),
        WM_PAINT => {
            paint_box(hwnd, block);
            0
        }
        WM_LBUTTONDOWN => {
            select_at(block, hwnd, lp, wp);
            SetCapture(hwnd);
            SetFocus(hwnd);
            0
        }
        WM_LBUTTONDBLCLK => {
            open_at(block, lp);
            0
        }
        WM_LBUTTONUP => {
            ReleaseCapture();
            let badge_clicked = overflow_badge_hit(block, hwnd, lp);
            let drag = {
                let mut s = state().lock().unwrap();
                s.drop_target = None;
                s.drag.take()
            };
            if !badge_clicked {
                if let Some((b, i)) = drag {
                    if b == block {
                        reorder_to_cell(block, hwnd, i, lp);
                    }
                }
            } else {
                show_overflow_popup(block, hwnd);
            }
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_MOUSEMOVE => {
            let dragging = state()
                .lock()
                .unwrap()
                .drag
                .is_some_and(|(drag_block, _)| drag_block == block);
            if wp & 1 != 0 && dragging {
                let x = (lp as u32 & 0xffff) as i16 as i32;
                let y = ((lp as u32 >> 16) & 0xffff) as i16 as i32;
                update_drop_target(block, hwnd, x, y);
                start_drag_if_needed(block, hwnd, x, y);
            }
            0
        }
        WM_RBUTTONUP => {
            context_at(block, hwnd, lp, wp);
            0
        }
        WM_CONTEXTMENU => {
            context_menu_message(block, hwnd, lp);
            0
        }
        WM_KEYDOWN => {
            key_at(block, hwnd, wp as u16);
            0
        }
        WM_KILLFOCUS => 0,
        WM_NCHITTEST => 1,
        WM_DESTROY => {
            win32_shell::unregister_drop_target(hwnd);
            let tooltip = state()
                .lock()
                .unwrap()
                .boxes
                .get(&block)
                .map(|b| b.tooltip_hwnd)
                .unwrap_or(null_mut());
            if !tooltip.is_null() {
                DestroyWindow(tooltip);
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe fn select_at(block: u8, hwnd: HWND, lp: LPARAM, modifiers: WPARAM) {
    let x = (lp as u32 & 0xffff) as i16 as i32;
    let y = ((lp as u32 >> 16) & 0xffff) as i16 as i32;
    let Some(i) = hit_index(block, hwnd, x, y) else {
        let mut s = state().lock().unwrap();
        if let Some(b) = s.boxes.get_mut(&block) {
            b.selected = None;
            b.selection.clear();
            b.selection_anchor = None;
        }
        s.drag = None;
        s.drop_target = None;
        drop(s);
        InvalidateRect(hwnd, null(), 0);
        return;
    };
    {
        let mut s = state().lock().unwrap();
        let cols = s.layout.columns(block);
        let rows = s.layout.visible_rows(block, s.dpi);
        let cell = s.boxes.get(&block).and_then(|b| {
            assigned_cells(&b.entries, &b.fence.item_positions, cols)
                .get(i)
                .copied()
        });
        let can_drag = if let Some(b) = s.boxes.get_mut(&block) {
            let control = modifiers & MK_CONTROL != 0;
            let shift = modifiers & MK_SHIFT != 0;
            if shift {
                let cells = assigned_cells(&b.entries, &b.fence.item_positions, cols);
                let anchor = b
                    .selection_anchor
                    .or(b.selected)
                    .filter(|&anchor| cells.get(anchor).is_some_and(|(_, row)| *row < rows))
                    .unwrap_or(i);
                if !control {
                    b.selection.clear();
                }
                b.selection
                    .retain(|&index| cells.get(index).is_some_and(|(_, row)| *row < rows));
                for index in
                    laideskla::layout::indices_between_visible_cells(&cells, anchor, i, rows)
                {
                    b.selection.insert(index);
                }
                b.selected = Some(i);
                b.selection_anchor = Some(anchor);
            } else if control {
                if !b.selection.insert(i) {
                    b.selection.remove(&i);
                }
                b.selected = Some(i);
                b.selection_anchor.get_or_insert(i);
            } else {
                if !b.selection.contains(&i) {
                    b.selection.clear();
                    b.selection.insert(i);
                    b.selection_anchor = Some(i);
                }
                b.selected = Some(i);
            }
            b.selection.contains(&i)
        } else {
            false
        };
        if can_drag {
            s.drag = Some((block, i));
            s.drop_target = cell.map(|(c, r)| (block, c, r));
        } else {
            s.drag = None;
            s.drop_target = None;
        }
        InvalidateRect(hwnd, null(), 0);
    }
}
unsafe fn open_at(block: u8, lp: LPARAM) {
    let x = (lp as u32 & 0xffff) as i16 as i32;
    let y = ((lp as u32 >> 16) & 0xffff) as i16 as i32;
    let Some(h) = state().lock().unwrap().boxes.get(&block).map(|b| b.hwnd) else {
        return;
    };
    let Some(i) = hit_index(block, h, x, y) else {
        return;
    };
    let target = {
        let s = state().lock().unwrap();
        let b = s.boxes.get(&block).unwrap();
        b.fence.path.join(&b.entries[i].name)
    };
    let p = wide(&target.to_string_lossy());
    ShellExecuteW(
        h,
        wide("open").as_ptr(),
        p.as_ptr(),
        null(),
        null(),
        SW_SHOWNORMAL,
    );
}
unsafe fn key_at(block: u8, hwnd: HWND, key: u16) {
    let control = key_is_down(VK_CONTROL);
    let shift = key_is_down(VK_SHIFT);
    if key == VK_ESCAPE {
        clear_selection(block, hwnd);
        return;
    }
    if control && key == b'A' as u16 {
        select_all(block, hwnd);
        return;
    }
    if control && (key == b'C' as u16 || key == b'X' as u16) {
        let paths = selected_paths(block);
        if let Err(error) = win32_shell::write_file_clipboard(&paths, key == b'C' as u16) {
            log_error(&format!("clipboard copy/cut: {error}"));
        }
        return;
    }
    if control && key == b'V' as u16 {
        paste_clipboard_into(block, hwnd);
        return;
    }
    if key == VK_APPS || (key == VK_F10 && shift) {
        context_keyboard(block, hwnd);
        return;
    }
    if control && key == VK_SPACE {
        toggle_focus_selection(block, hwnd);
        return;
    }
    if matches!(
        key,
        VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END | VK_PRIOR | VK_NEXT
    ) {
        navigate_selection(block, key, control, shift);
        return;
    }
    if key == VK_RETURN {
        let mut paths = selected_paths(block);
        if paths.is_empty() {
            if let Some((path, _)) = selected_path_opt(block) {
                paths.push(path);
            }
        }
        for path in paths {
            let target = wide(&path.to_string_lossy());
            ShellExecuteW(
                hwnd,
                wide("open").as_ptr(),
                target.as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL,
            );
        }
    } else if key == VK_DELETE {
        let paths = selected_paths(block);
        if let Err(error) = win32_shell::delete_items_to_recycle_bin(&paths) {
            log_error(&format!("delete: {error}"));
        }
        refresh_all();
    } else if key == VK_F2 {
        rename_selected(block, hwnd);
    }
}

unsafe fn key_is_down(key: u16) -> bool {
    GetKeyState(key as i32) < 0
}

fn selected_paths(block: u8) -> Vec<PathBuf> {
    let s = state().lock().unwrap();
    let Some(b) = s.boxes.get(&block) else {
        return vec![];
    };
    let rows = s.layout.visible_rows(block, s.dpi);
    let cells = assigned_cells(&b.entries, &b.fence.item_positions, s.layout.columns(block));
    let mut selected: Vec<usize> = b.selection.iter().copied().collect();
    selected.retain(|&index| cells.get(index).is_some_and(|(_, row)| *row < rows));
    selected.sort_unstable();
    selected
        .into_iter()
        .filter_map(|index| b.entries.get(index))
        .map(|entry| b.fence.path.join(&entry.name))
        .collect()
}

unsafe fn clear_selection(block: u8, hwnd: HWND) {
    let mut s = state().lock().unwrap();
    if let Some(b) = s.boxes.get_mut(&block) {
        b.selected = None;
        b.selection.clear();
        b.selection_anchor = None;
    }
    s.drag = None;
    s.drop_target = None;
    drop(s);
    ReleaseCapture();
    InvalidateRect(hwnd, null(), 0);
}

unsafe fn select_all(block: u8, hwnd: HWND) {
    let mut s = state().lock().unwrap();
    let cols = s.layout.columns(block);
    let rows = s.layout.visible_rows(block, s.dpi);
    if let Some(b) = s.boxes.get_mut(&block) {
        let cells = assigned_cells(&b.entries, &b.fence.item_positions, cols);
        let mut visible: Vec<usize> = cells
            .iter()
            .enumerate()
            .filter_map(|(index, (_, row))| (*row < rows).then_some(index))
            .collect();
        visible.sort_by_key(|&index| (cells[index].1, cells[index].0));
        b.selection = visible.iter().copied().collect();
        b.selected = visible.first().copied();
        b.selection_anchor = b.selected;
    }
    drop(s);
    InvalidateRect(hwnd, null(), 0);
}

unsafe fn toggle_focus_selection(block: u8, hwnd: HWND) {
    let mut s = state().lock().unwrap();
    let columns = s.layout.columns(block);
    let rows = s.layout.visible_rows(block, s.dpi);
    if let Some(b) = s.boxes.get_mut(&block) {
        let Some(index) = b.selected.filter(|&i| i < b.entries.len()) else {
            return;
        };
        if !assigned_cells(&b.entries, &b.fence.item_positions, columns)
            .get(index)
            .is_some_and(|(_, row)| *row < rows)
        {
            return;
        }
        if !b.selection.insert(index) {
            b.selection.remove(&index);
        }
        b.selection_anchor.get_or_insert(index);
    }
    drop(s);
    InvalidateRect(hwnd, null(), 0);
}

unsafe fn navigate_selection(block: u8, key: u16, control: bool, shift: bool) {
    let mut s = state().lock().unwrap();
    let layout = s.layout;
    let dpi = s.dpi;
    let cols = layout.columns(block);
    let rows = layout.visible_rows(block, dpi);
    let Some(b) = s.boxes.get_mut(&block) else {
        return;
    };
    if b.entries.is_empty() {
        return;
    }
    let all_cells = assigned_cells(&b.entries, &b.fence.item_positions, cols);
    let visible_indices: Vec<usize> = all_cells
        .iter()
        .enumerate()
        .filter_map(|(index, (_, row))| (*row < rows).then_some(index))
        .collect();
    if visible_indices.is_empty() {
        return;
    }
    let cells: Vec<(usize, usize)> = visible_indices
        .iter()
        .map(|&index| all_cells[index])
        .collect();
    b.selection.retain(|index| visible_indices.contains(index));
    let current_slot = b
        .selected
        .and_then(|index| visible_indices.iter().position(|&visible| visible == index))
        .or_else(|| {
            visible_indices
                .iter()
                .position(|index| b.selection.contains(index))
        })
        .unwrap_or_else(|| {
            cells
                .iter()
                .enumerate()
                .min_by_key(|(_, (column, row))| (row, column))
                .map(|(index, _)| index)
                .unwrap_or(0)
        });
    let target = if key == VK_HOME || key == VK_END {
        let item = cells
            .iter()
            .enumerate()
            .min_by_key(|(_, (column, row))| (row, column));
        let last = cells
            .iter()
            .enumerate()
            .max_by_key(|(_, (column, row))| (row, column));
        if key == VK_HOME { item } else { last }.map(|(index, _)| index)
    } else if key == VK_PRIOR || key == VK_NEXT {
        let (column, row) = cells[current_slot];
        let page_rows = rows.max(1);
        let target_row = if key == VK_PRIOR {
            row.saturating_sub(page_rows.saturating_sub(1))
        } else {
            row.saturating_add(page_rows.saturating_sub(1))
        };
        cells
            .iter()
            .enumerate()
            .min_by_key(|(_, (candidate_column, candidate_row))| {
                (
                    candidate_row.abs_diff(target_row),
                    candidate_column.abs_diff(column),
                )
            })
            .map(|(index, _)| index)
    } else {
        let direction = match key {
            VK_LEFT => laideskla::layout::GridDirection::Left,
            VK_RIGHT => laideskla::layout::GridDirection::Right,
            VK_UP => laideskla::layout::GridDirection::Up,
            _ => laideskla::layout::GridDirection::Down,
        };
        laideskla::layout::directional_neighbor(&cells, current_slot, direction)
            .or(Some(current_slot))
    };
    let Some(target_slot) = target else {
        return;
    };
    let target = visible_indices[target_slot];
    if shift {
        let anchor = b
            .selection_anchor
            .filter(|anchor| visible_indices.contains(anchor))
            .unwrap_or(visible_indices[current_slot]);
        let anchor_slot = visible_indices
            .iter()
            .position(|&index| index == anchor)
            .unwrap_or(current_slot);
        if !control {
            b.selection.clear();
        }
        for slot in laideskla::layout::indices_between_cells(&cells, anchor_slot, target_slot) {
            b.selection.insert(visible_indices[slot]);
        }
        b.selected = Some(target);
        b.selection_anchor = Some(anchor);
    } else if control {
        b.selected = Some(target);
    } else {
        b.selection.clear();
        b.selection.insert(target);
        b.selected = Some(target);
        b.selection_anchor = Some(target);
    }
    let hwnd = b.hwnd;
    drop(s);
    if !hwnd.is_null() {
        InvalidateRect(hwnd, null(), 0);
    }
}

unsafe fn paste_clipboard_into(block: u8, hwnd: HWND) {
    let (paths, copy) = match win32_shell::read_file_clipboard() {
        Ok(Some((paths, copy))) => (paths, copy),
        Ok(None) => return,
        Err(error) => {
            log_error(&format!("clipboard paste: {error}"));
            return;
        }
    };
    let mut point = {
        let s = state().lock().unwrap();
        if !s.boxes.contains_key(&block) {
            return;
        }
        windows_sys::Win32::Foundation::POINT {
            x: 2,
            y: s.layout.grid_top_padding_px(s.dpi),
        }
    };
    if ClientToScreen(hwnd, &mut point) == 0 {
        log_error("ClientToScreen failed for clipboard paste");
        return;
    }
    drop_callback(hwnd, paths, copy, point.x, point.y);
}

unsafe fn context_menu_message(block: u8, hwnd: HWND, lp: LPARAM) {
    let screen_x = (lp as u32 & 0xffff) as i16 as i32;
    let screen_y = ((lp as u32 >> 16) & 0xffff) as i16 as i32;
    if screen_x == -1 && screen_y == -1 {
        context_keyboard(block, hwnd);
        return;
    }
    let mut point = windows_sys::Win32::Foundation::POINT {
        x: screen_x,
        y: screen_y,
    };
    if ScreenToClient(hwnd, &mut point) != 0 {
        let packed = ((point.x as u16 as u32) | ((point.y as u16 as u32) << 16)) as LPARAM;
        context_at(block, hwnd, packed, 0);
    }
}

unsafe fn context_keyboard(block: u8, hwnd: HWND) {
    let selected_point = {
        let s = state().lock().unwrap();
        let Some(b) = s.boxes.get(&block) else {
            return;
        };
        let rows = s.layout.visible_rows(block, s.dpi);
        b.selected
            .filter(|&index| index < b.entries.len())
            .and_then(|index| {
                assigned_cells(&b.entries, &b.fence.item_positions, s.layout.columns(block))
                    .get(index)
                    .copied()
            })
            .filter(|(_, row)| *row < rows)
            .map(|cell| {
                (
                    cell.0 as i32 * s.layout.cell_width_px + s.layout.cell_width_px / 2,
                    s.layout.grid_top_padding_px(s.dpi)
                        + cell.1 as i32 * s.layout.cell_height_px
                        + s.layout.cell_height_px / 2,
                )
            })
    };
    if let Some((x, y)) = selected_point {
        let packed = ((x as u16 as u32) | ((y as u16 as u32) << 16)) as LPARAM;
        context_at(block, hwnd, packed, 0);
    } else {
        let padding = {
            let s = state().lock().unwrap();
            s.layout.grid_top_padding_px(s.dpi)
        };
        blank_context_menu(block, hwnd, 8, padding + 8);
    }
}

unsafe fn context_at(block: u8, hwnd: HWND, lp: LPARAM, _modifiers: WPARAM) {
    let x = (lp as u32 & 0xffff) as i16 as i32;
    let y = ((lp as u32 >> 16) & 0xffff) as i16 as i32;
    let Some(i) = hit_index(block, hwnd, x, y) else {
        clear_selection(block, hwnd);
        blank_context_menu(block, hwnd, x, y);
        return;
    };
    {
        let mut s = state().lock().unwrap();
        if let Some(b) = s.boxes.get_mut(&block) {
            if !b.selection.contains(&i) {
                b.selection.clear();
                b.selection.insert(i);
                b.selection_anchor = Some(i);
            }
            b.selected = Some(i);
        }
    }
    InvalidateRect(hwnd, null(), 0);
    let paths = selected_paths(block);
    if paths.is_empty() {
        return;
    }
    let mut screen = windows_sys::Win32::Foundation::POINT { x, y };
    if ClientToScreen(hwnd, &mut screen) == 0 {
        log_error("ClientToScreen failed for context menu");
        return;
    }
    let action = win32_shell::show_items_context_menu(hwnd, &paths, screen.x, screen.y);
    match action {
        Ok(win32_shell::ShellMenuAction::MoveBack) => {
            for path in &paths {
                if let Err(error) = file_ops::move_into(path, desktop_fallback()) {
                    log_error(&format!("move back {}: {error}", path.display()));
                }
            }
            refresh_all();
        }
        Ok(win32_shell::ShellMenuAction::DeleteToRecycleBin) => {
            if let Err(error) = win32_shell::delete_items_to_recycle_bin(&paths) {
                log_error(&format!("context menu delete: {error}"));
            }
            refresh_all();
        }
        Ok(win32_shell::ShellMenuAction::Reveal) => {
            if let Some(path) = paths.first() {
                let _ = win32_shell::reveal_in_explorer(path);
            }
        }
        Err(error) => log_error(&error),
        _ => {}
    }
}

unsafe fn blank_context_menu(block: u8, hwnd: HWND, x: i32, y: i32) {
    let directory = {
        let s = state().lock().unwrap();
        let Some(b) = s.boxes.get(&block) else {
            return;
        };
        b.fence.path.clone()
    };
    let has_files_to_paste = win32_shell::read_file_clipboard().ok().flatten().is_some();
    let mut entries = Vec::new();
    if has_files_to_paste {
        entries.push(MenuEntry::item(3, "粘贴"));
        entries.push(MenuEntry::separator());
    }
    entries.push(MenuEntry::item(1, "打开此分区文件夹"));
    entries.push(MenuEntry::item(2, "隐藏此分区"));
    let mut point = POINT { x, y };
    if ClientToScreen(hwnd, &mut point) == 0 {
        return;
    }
    // Themed (dark/light) popup at the partition's empty area.
    let selected = win32_menu::show_menu(hwnd, &entries, MenuPlacement::BelowPoint(point))
        .map(|id| id as i32)
        .unwrap_or(0);
    match selected {
        3 => paste_clipboard_into(block, hwnd),
        1 => {
            let operation = wide("open");
            let target = wide(&directory.to_string_lossy());
            ShellExecuteW(
                hwnd,
                operation.as_ptr(),
                target.as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL,
            );
        }
        2 => {
            let (bar, box_hwnd, fence) = {
                let mut s = state().lock().unwrap();
                let bar = s.bar_hwnd;
                let Some(b) = s.boxes.get_mut(&block) else {
                    return;
                };
                b.fence.hidden = true;
                (bar, b.hwnd, b.fence.clone())
            };
            {
                let mut s = state().lock().unwrap();
                s.config.update_fence(
                    block,
                    fence.sub,
                    &fence.title,
                    &fence.path,
                    fence.hidden,
                    fence.locked,
                );
                if let Err(error) = s.config.save() {
                    log_error(&format!("config save after hide: {error}"));
                }
            }
            if !box_hwnd.is_null() {
                ShowWindow(box_hwnd, SW_HIDE);
            }
            if !bar.is_null() {
                InvalidateRect(bar, null(), 0);
            }
        }
        _ => {}
    }
}

unsafe fn drop_callback(hwnd: HWND, paths: Vec<PathBuf>, copy: bool, x: i32, y: i32) {
    let mut point = windows_sys::Win32::Foundation::POINT { x, y };
    if windows_sys::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut point) == 0 {
        return;
    }
    let (x, y) = (point.x, point.y);
    let block = state()
        .lock()
        .unwrap()
        .boxes
        .iter()
        .find(|(_, b)| b.hwnd == hwnd)
        .map(|(n, _)| *n)
        .unwrap_or(0);
    let Some(cell) = clamp_drop_cell(block, x, y) else {
        return;
    };
    let dir = match state().lock().unwrap().boxes.get(&block) {
        Some(b) => b.fence.path.clone(),
        None => return,
    };
    let mut dropped_cells = Vec::new();
    let mut dropped_positions: Vec<(String, (usize, usize))> = Vec::new();
    for src in paths {
        let target_cell = if dropped_cells.is_empty() {
            cell
        } else {
            let s = state().lock().unwrap();
            let Some(b) = s.boxes.get(&block) else {
                continue;
            };
            let mut occupied: HashSet<(usize, usize)> =
                assigned_cells(&b.entries, &b.fence.item_positions, s.layout.columns(block))
                    .into_iter()
                    .collect();
            occupied.extend(dropped_cells.iter().copied());
            laideskla::layout::first_free_cell(&occupied, s.layout.columns(block))
        };
        let r = if copy {
            file_ops::copy_into(&src, &dir)
        } else {
            file_ops::move_into(&src, &dir)
        };
        match r {
            Ok(result) => {
                if result.source == result.destination {
                    continue;
                }
                let Some(key) = result.destination.file_name() else {
                    continue;
                };
                let key = key.to_string_lossy().into_owned();
                let mut s = state().lock().unwrap();
                let cols = s.layout.columns(block);
                let (sub, pos) = if let Some(b) = s.boxes.get_mut(&block) {
                    // C# IconLayout.PlaceAt: occupant of the target
                    // cell moves to the first free cell instead of
                    // sharing the cell (duplicate saved positions).
                    let mut cells = assigned_cells(&b.entries, &b.fence.item_positions, cols);
                    let mut positions: BTreeMap<String, String> = b
                        .entries
                        .iter()
                        .zip(cells.iter())
                        .map(|(entry, &(c, r))| (entry.name.clone(), format!("{c},{r}")))
                        .collect();
                    for (name, (column, row)) in &dropped_positions {
                        positions.insert(name.clone(), format!("{column},{row}"));
                    }
                    let target = (target_cell.column, target_cell.row);
                    if let Some(occupant) = cells.iter().position(|&c| c == target) {
                        if b.entries[occupant].name != key {
                            let mut occupied: HashSet<(usize, usize)> =
                                cells.iter().copied().collect();
                            occupied.extend(dropped_cells.iter().copied());
                            occupied.insert(target);
                            let free = laideskla::layout::first_free_cell(&occupied, cols);
                            let free = (free.column, free.row);
                            cells[occupant] = free;
                            positions.insert(
                                b.entries[occupant].name.clone(),
                                format!("{},{}", free.0, free.1),
                            );
                        }
                    }
                    positions.insert(
                        key.clone(),
                        format!("{},{}", target_cell.column, target_cell.row),
                    );
                    b.fence.item_positions = positions.clone();
                    (b.fence.sub, positions)
                } else {
                    continue;
                };
                s.config.set_item_positions(block, sub, &pos);
                let _ = s.config.save();
                dropped_cells.push((target_cell.column, target_cell.row));
                dropped_positions.push((key, (target_cell.column, target_cell.row)));
            }
            Err(e) => log_error(&format!("drop {}: {e}", src.display())),
        }
    }
    refresh_all();
}

unsafe fn update_drop_target(block: u8, hwnd: HWND, x: i32, y: i32) {
    let target = hit_cell(block, x, y).map(|cell| (block, cell.column, cell.row));
    let mut s = state().lock().unwrap();
    if s.drop_target != target {
        s.drop_target = target;
        InvalidateRect(hwnd, null(), 0);
    }
}

unsafe fn start_drag_if_needed(block: u8, hwnd: HWND, x: i32, y: i32) {
    let mut client: RECT = zeroed();
    GetClientRect(hwnd, &mut client);
    if x >= 0 && y >= 0 && x < client.right && y < client.bottom {
        return;
    }
    let paths = {
        let mut s = state().lock().unwrap();
        let Some((drag_block, index)) = s.drag else {
            return;
        };
        if drag_block != block {
            return;
        }
        let columns = s.layout.columns(block);
        let rows = s.layout.visible_rows(block, s.dpi);
        let paths = {
            let Some(b) = s.boxes.get(&block) else {
                return;
            };
            if index >= b.entries.len() {
                return;
            }
            let cells = assigned_cells(&b.entries, &b.fence.item_positions, columns);
            let mut selected: Vec<usize> = b
                .selection
                .iter()
                .copied()
                .filter(|&i| cells.get(i).is_some_and(|(_, row)| *row < rows))
                .collect();
            if selected.is_empty() || !selected.contains(&index) {
                selected.push(index);
            }
            selected.sort_unstable();
            selected
                .into_iter()
                .filter_map(|i| b.entries.get(i))
                .map(|entry| b.fence.path.join(&entry.name))
                .collect::<Vec<_>>()
        };
        s.drag = None;
        s.drop_target = None;
        paths
    };
    ReleaseCapture();
    if let Err(e) = win32_shell::start_drag_files(hwnd, &paths) {
        log_error(&e);
    }
}
unsafe fn reorder_to_cell(block: u8, hwnd: HWND, index: usize, lp: LPARAM) {
    let x = (lp as u32 & 0xffff) as i16 as i32;
    let y = ((lp as u32 >> 16) & 0xffff) as i16 as i32;
    let Some(cell) = hit_cell(block, x, y) else {
        return;
    };
    let mut s = state().lock().unwrap();
    let cols = s.layout.columns(block);
    let rows = s.layout.visible_rows(block, s.dpi);
    let Some(b) = s.boxes.get_mut(&block) else {
        return;
    };
    if index >= b.entries.len() {
        return;
    }
    let mut cells = assigned_cells(&b.entries, &b.fence.item_positions, cols);
    let target = (cell.column, cell.row);
    let mut moving: Vec<usize> = b
        .selection
        .iter()
        .copied()
        .filter(|&i| i < b.entries.len() && cells[i].1 < rows)
        .collect();
    if !moving.contains(&index) || moving.is_empty() {
        moving.clear();
        moving.push(index);
    }
    if moving.len() == 1 {
        let from = cells[index];
        if from == target {
            return;
        }
        if let Some(occupant) = cells
            .iter()
            .position(|&c| c == target)
            .filter(|&j| j != index)
        {
            cells[occupant] = from;
        }
        cells[index] = target;
    } else {
        moving.sort_by_key(|&i| (cells[i].1, cells[i].0));
        let moving_cells: Vec<(usize, usize)> = moving
            .iter()
            .map(|&moving_index| cells[moving_index])
            .collect();
        let Some(anchor_slot) = moving
            .iter()
            .position(|&moving_index| moving_index == index)
        else {
            return;
        };
        let Some((dx, dy)) = laideskla::layout::clamp_group_translation(
            &moving_cells,
            anchor_slot,
            target,
            cols,
            rows,
        ) else {
            return;
        };
        let desired: Vec<(usize, (usize, usize))> = moving
            .iter()
            .map(|&i| {
                (
                    i,
                    (
                        (cells[i].0 as isize + dx) as usize,
                        (cells[i].1 as isize + dy) as usize,
                    ),
                )
            })
            .collect();
        let moving_set: HashSet<usize> = moving.iter().copied().collect();
        let reserved: HashSet<(usize, usize)> = desired.iter().map(|(_, cell)| *cell).collect();
        let mut occupied: HashSet<(usize, usize)> = cells
            .iter()
            .enumerate()
            .filter_map(|(i, &cell)| (!moving_set.contains(&i)).then_some(cell))
            .collect();
        let collisions: Vec<usize> = desired
            .iter()
            .filter_map(|(_, target)| {
                cells
                    .iter()
                    .position(|&current| current == *target)
                    .filter(|i| !moving_set.contains(i))
            })
            .collect();
        for occupant in collisions {
            occupied.remove(&cells[occupant]);
            let mut row = 0usize;
            let free = loop {
                if let Some(column) = (0..cols).find(|&column| {
                    !occupied.contains(&(column, row)) && !reserved.contains(&(column, row))
                }) {
                    break (column, row);
                }
                row += 1;
            };
            cells[occupant] = free;
            occupied.insert(free);
        }
        for (i, target) in desired {
            cells[i] = target;
        }
    }
    b.selected = Some(index);
    let positions: BTreeMap<String, String> = b
        .entries
        .iter()
        .zip(cells.iter())
        .map(|(entry, &(c, r))| (entry.name.clone(), format!("{c},{r}")))
        .collect();
    b.fence.item_positions = positions.clone();
    let sub = b.fence.sub;
    s.config.set_item_positions(block, sub, &positions);
    if let Err(e) = s.config.save() {
        log_error(&format!("config save: {e}"));
    }
    drop(s);
    sync_box_tooltips(block);
    InvalidateRect(hwnd, null(), 0);
}
unsafe fn rename_selected(block: u8, hwnd: HWND) {
    let Some((old, _)) = selected_path_opt(block) else {
        return;
    };
    // Explorer's rename verb supplies real user input, extension preservation and
    // collision checks. Never silently derive a new name or overwrite a file.
    let p = wide(&old.to_string_lossy());
    let verb = wide("rename");
    if ShellExecuteW(
        hwnd,
        verb.as_ptr(),
        p.as_ptr(),
        null(),
        null(),
        SW_SHOWNORMAL,
    ) as isize
        <= 32
    {
        log_error("Shell rename verb unavailable; rename was not performed");
    }
}

unsafe fn paint_topbar(hwnd: HWND) {
    static PAINT_LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !PAINT_LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        let s = state().lock().unwrap();
        log_error(&format!(
            "paint_topbar: screen_width={} bar_height={} dpi={} b5x={}",
            s.screen_width,
            s.bar_height,
            s.dpi,
            s.screen_width - scale(230, s.dpi)
        ));
    }
    let mut p: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(hwnd, &mut p);
    let s = state().lock().unwrap();
    let fonts = monitor_bar::topbar_fonts(s.config.topbar_font_size());
    fill(
        dc,
        RECT {
            left: 0,
            top: 0,
            right: s.screen_width,
            bottom: s.bar_height,
        },
        pal().bar_bg,
    );
    SetBkMode(dc, TRANSPARENT as i32);
    // green dot + Desktop (C# left cluster)
    {
        let brush = CreateSolidBrush(pal().accent);
        let pen = CreatePen(0, 1, pal().accent);
        let old_brush = SelectObject(dc, brush as _);
        let old_pen = SelectObject(dc, pen as _);
        Ellipse(
            dc,
            scale(10, s.dpi),
            scale(9, s.dpi),
            scale(20, s.dpi),
            scale(19, s.dpi),
        );
        SelectObject(dc, old_brush);
        SelectObject(dc, old_pen);
        DeleteObject(brush);
        DeleteObject(pen);
    }
    text(
        dc,
        RECT {
            left: scale(24, s.dpi),
            top: 0,
            right: scale(BAR_BTN_X - 4, s.dpi),
            bottom: s.bar_height,
        },
        "来桌面啦",
        pal().text_main,
        s.dpi,
        fonts.bar,
        FONT_SEMIBOLD,
        DT_LEFT,
    );
    for (idx, block) in [2u8, 3, 4].iter().enumerate() {
        let x = BAR_BTN_X + idx as i32 * BAR_BTN_STEP;
        let label = s
            .boxes
            .get(block)
            .map(|b| {
                format!(
                    "{}{}",
                    b.fence.title,
                    if b.fence.locked { " 🔒" } else { "" }
                )
            })
            .unwrap_or_else(|| format!("分区{block}"));
        draw_button(
            dc,
            scale(x, s.dpi),
            scale(3, s.dpi),
            scale(BAR_BTN_W, s.dpi),
            scale(22, s.dpi),
            &label,
            s.boxes.get(block).map(|b| !b.fence.hidden).unwrap_or(false),
            s.dpi,
            fonts.bar,
            Some(*block),
        );
    }
    // Monitor line: fixed slots anchored right of the partition buttons, same 28 DIP row.
    let monitor_items = s.config.monitor_items();
    paint_monitor(
        dc,
        s.dpi,
        s.screen_width,
        s.bar_height,
        s.config.show_monitor(),
        &monitor_items,
        fonts,
        s.config.clock_format() == "12h",
        monitor_bar::DateFormat::parse(&s.config.date_format()),
        s.config.show_seconds(),
        s.config.monitor_label_langs(),
        s.config.show_search(),
    );
    // right cluster: version, search (EDIT child), work, date/time
    // Version: muted small font, right-aligned 8 DIP before the search box
    // (C# Margin 0,0,8,0); with the search box hidden (v2.9.7) it slides right
    // next to the work button and the monitor line reclaims the free width.
    let twelve_hour = s.config.clock_format() == "12h";
    let date_format = monitor_bar::DateFormat::parse(&s.config.date_format());
    let show_seconds = s.config.show_seconds();
    let show_search = s.config.show_search();
    let cluster_x = bar_cluster_anchor(
        s.screen_width,
        s.dpi,
        fonts.bar,
        twelve_hour,
        date_format,
        show_seconds,
        show_search,
    );
    if s.config.show_version() {
        text(
            dc,
            RECT {
                left: scale(
                    bar_version_x(
                        s.screen_width,
                        s.dpi,
                        fonts.bar,
                        twelve_hour,
                        date_format,
                        show_seconds,
                        show_search,
                    ),
                    s.dpi,
                ),
                top: 0,
                right: scale(cluster_x - 8, s.dpi),
                bottom: s.bar_height,
            },
            VERSION_LABEL,
            pal().text_muted,
            s.dpi,
            fonts.small,
            FONT_NORMAL,
            DT_RIGHT,
        );
    }
    let b5 = s.boxes.get(&5);
    let label = b5
        .map(|b| {
            format!(
                "{}{}",
                b.fence.title,
                if b.fence.locked { " 🔒" } else { "" }
            )
        })
        .unwrap_or_else(|| "工作分区".into());
    draw_button(
        dc,
        scale(
            bar_work_x(
                s.screen_width,
                s.dpi,
                fonts.bar,
                twelve_hour,
                date_format,
                show_seconds,
            ),
            s.dpi,
        ),
        scale(3, s.dpi),
        scale(BAR_WORK_W, s.dpi),
        scale(22, s.dpi),
        &label,
        b5.map(|b| !b.fence.hidden).unwrap_or(false),
        s.dpi,
        fonts.bar,
        Some(5),
    );
    // Clock/date: fixed sub-slots (2-digit right-aligned numbers, fixed units)
    // right-aligned to the 12 DIP right margin inside a font-scaled slot.
    let clock_pieces = monitor_bar::clock_pieces(&local_clock_input(), &clock_display(&s.config));
    if !clock_pieces.is_empty() {
        let clock_measure = |text: &str| {
            let previous = SelectObject(dc, ui_font(s.dpi, fonts.bar, FONT_NORMAL) as _);
            let width = text_width(dc, text);
            SelectObject(dc, previous);
            width
        };
        let clock_right = s.screen_width - scale(12, s.dpi);
        let clock_slot_left = clock_right
            - scale(
                monitor_bar::topbar_clock_width(
                    fonts.bar,
                    twelve_hour,
                    date_format,
                    show_seconds,
                ),
                s.dpi,
            );
        let total = monitor_bar::pieces_width(&clock_pieces, &clock_measure);
        let mut x = (clock_right - total).max(clock_slot_left);
        for piece in &clock_pieces {
            let width = monitor_bar::piece_width(piece, &clock_measure);
            if let Some(run) = &piece.run {
                let align = match piece.slot {
                    monitor_bar::Slot::Digits2 | monitor_bar::Slot::Rate => DT_RIGHT,
                    _ => DT_LEFT,
                };
                text(
                    dc,
                    RECT {
                        left: x,
                        top: 0,
                        right: x + width,
                        bottom: s.bar_height,
                    },
                    &run.text,
                    monitor_tone_color(run.tone),
                    s.dpi,
                    fonts.bar,
                    FONT_NORMAL,
                    align,
                );
            }
            x += width;
        }
    }
    fill(
        dc,
        RECT {
            left: 0,
            top: s.bar_height - 1,
            right: s.screen_width,
            bottom: s.bar_height,
        },
        pal().bar_border,
    );
    EndPaint(hwnd, &p);
}
fn monitor_tone_color(tone: monitor_bar::Tone) -> u32 {
    match tone {
        monitor_bar::Tone::Muted => pal().text_muted,
        monitor_bar::Tone::Value => pal().text_main,
        monitor_bar::Tone::Alert => pal().accent,
    }
}

/// The monitor readout laid out in physical pixels.
struct MonitorLine {
    pieces: Vec<monitor_bar::Piece>,
    widths: Vec<i32>,
    /// Centred left edge of the whole line.
    start_px: i32,
    /// Total width of the chosen tier (constant for its fixed slots).
    total_px: i32,
    /// Width of the leading traffic pieces (↑/↓ rates); 0 when hidden.
    traffic_px: i32,
    /// Hit span of the `GPU …% …°C` / `显卡 …% …°C` field relative to
    /// `start_px`: `gpu_px = gpu_offset_px..gpu_offset_px + gpu_width_px`;
    /// `None` when the GPU field is switched off or dropped by the width tier.
    gpu_px: Option<(i32, i32)>,
    /// Hit span of the `DISK …% …°C` / `硬盘 …% …°C` field relative to
    /// `start_px` (v2.9.6); `None` when the disk field is switched off or
    /// dropped by the width tier.
    disk_px: Option<(i32, i32)>,
}

/// Lay out the monitor readout: fit the widest tier into the band between the
/// partition buttons and the version slot, measure each fixed-width slot, then
/// centre the line horizontally in that band ([`monitor_bar::centered_offset`]).
/// Every field occupies a fixed-width slot (percentages/temperatures
/// right-aligned in a two-digit slot, network rates in a `"888.8"` slot, units
/// in their own fixed slots), so `total_px` and `start_px` never depend on the
/// values: changing values only repaints digits and labels/neighbouring fields
/// never move. All widths are measured with their actual fonts so the level of
/// detail drops exactly where space runs out.
#[allow(clippy::too_many_arguments)]
unsafe fn layout_monitor_line(
    dc: HDC,
    dpi: u32,
    screen_width: i32,
    enabled: bool,
    items: &BTreeMap<String, bool>,
    fonts: monitor_bar::TopbarFonts,
    twelve_hour: bool,
    date_format: monitor_bar::DateFormat,
    show_seconds: bool,
    langs: monitor_bar::LabelLangs,
    show_search: bool,
) -> Option<MonitorLine> {
    if !enabled {
        return None;
    }
    let snapshot = laideskla::monitor::latest()?;
    let band_left = scale(bar_monitor_left(screen_width, dpi, fonts.bar), dpi);
    let band_right = scale(
        bar_monitor_right(screen_width, dpi, fonts.bar, twelve_hour, date_format, show_seconds, show_search),
        dpi,
    );
    let available = band_right - band_left;
    if available <= 0 {
        return None;
    }
    let parts = monitor_bar::parts_with_label_langs(
        &snapshot,
        items.get("network").copied().unwrap_or(true),
        items.get("networkUpload").copied().unwrap_or(true),
        items.get("networkDownload").copied().unwrap_or(true),
        langs,
    );
    // Per-device switches (v2.9.3): CPU / disk / GPU usage and temperature are
    // independent; the pure filter lives in monitor::bar for host tests.
    let parts = monitor_bar::apply_item_switches(parts, items);
    // The leading part is the traffic readout when it is switched on; its
    // pieces are the first pieces of the flattened line, so the popup hit span
    // is exactly the ↑/↓ rates the user sees.
    let traffic_pieces = parts
        .first()
        .and_then(|part| {
            let first = part.pieces.first()?.run.as_ref()?;
            (first.text == "↑" || first.text == "↓").then_some(part.pieces.len())
        })
        .unwrap_or(0);
    let arrow_slot = scale(monitor_bar::topbar_arrow_slot(fonts.arrow), dpi);
    let measure = |text: &str| {
        if matches!(text, "↑" | "↓") {
            // Fixed wide slot drawn as thick GDI strokes, not a thin text glyph.
            return arrow_slot;
        }
        let previous = SelectObject(dc, ui_font(dpi, fonts.monitor, FONT_NORMAL) as _);
        let width = text_width(dc, text);
        SelectObject(dc, previous);
        width
    };
    let pieces = monitor_bar::fit(&parts, available, &measure);
    if pieces.is_empty() {
        return None;
    }
    let widths: Vec<i32> = pieces
        .iter()
        .map(|piece| monitor_bar::piece_width(piece, &measure))
        .collect();
    let total_px: i32 = widths.iter().sum();
    let traffic_px: i32 = widths.iter().take(traffic_pieces).sum();
    // Bilingual hit spans: English (`GPU `/`DISK `) and Chinese (`显卡 `/`硬盘 `)
    // labels both resolve to the same clickable field (v2.9.6).
    let gpu_px = monitor_bar::metric_span_any(&pieces, &["GPU ", "显卡 "], &measure)
        .map(|(offset, width)| (offset, offset + width));
    let disk_px = monitor_bar::metric_span_any(&pieces, &["DISK ", "硬盘 "], &measure)
        .map(|(offset, width)| (offset, offset + width));
    let start_px = monitor_bar::centered_offset(band_left, band_right, total_px);
    Some(MonitorLine {
        pieces,
        widths,
        start_px,
        total_px,
        traffic_px,
        gpu_px,
        disk_px,
    })
}

/// Right-click hit span (physical pixels) of the monitor readout: the centred
/// extent actually drawn on the bar. Falls back to the whole available band
/// before the first snapshot arrives so the monitor menu stays reachable.
#[allow(clippy::too_many_arguments)]
unsafe fn monitor_hit_bounds(
    hwnd: HWND,
    dpi: u32,
    screen_width: i32,
    items: &BTreeMap<String, bool>,
    fonts: monitor_bar::TopbarFonts,
    twelve_hour: bool,
    date_format: monitor_bar::DateFormat,
    show_seconds: bool,
    langs: monitor_bar::LabelLangs,
    show_search: bool,
) -> Option<(i32, i32)> {
    let dc = GetDC(hwnd);
    if !dc.is_null() {
        let line = layout_monitor_line(
            dc,
            dpi,
            screen_width,
            true,
            items,
            fonts,
            twelve_hour,
            date_format,
            show_seconds,
            langs,
            show_search,
        );
        ReleaseDC(hwnd, dc);
        if let Some(line) = line {
            return Some((line.start_px, line.start_px + line.total_px));
        }
    }
    let band_left = scale(bar_monitor_left(screen_width, dpi, fonts.bar), dpi);
    let band_right = scale(
        bar_monitor_right(screen_width, dpi, fonts.bar, twelve_hour, date_format, show_seconds, show_search),
        dpi,
    );
    (band_right > band_left).then_some((band_left, band_right))
}

/// Left-click hit span (physical pixels) of the leading traffic readout (↑/↓).
/// `None` when the traffic field is switched off or the monitor line is not
/// drawn; the right-click monitor area keeps its wider [`monitor_hit_bounds`].
#[allow(clippy::too_many_arguments)]
unsafe fn traffic_hit_bounds(
    hwnd: HWND,
    dpi: u32,
    screen_width: i32,
    items: &BTreeMap<String, bool>,
    fonts: monitor_bar::TopbarFonts,
    twelve_hour: bool,
    date_format: monitor_bar::DateFormat,
    show_seconds: bool,
    langs: monitor_bar::LabelLangs,
    show_search: bool,
) -> Option<(i32, i32)> {
    let dc = GetDC(hwnd);
    if dc.is_null() {
        return None;
    }
    let line = layout_monitor_line(
        dc,
        dpi,
        screen_width,
        true,
        items,
        fonts,
        twelve_hour,
        date_format,
        show_seconds,
        langs,
        show_search,
    );
    ReleaseDC(hwnd, dc);
    let line = line?;
    (line.traffic_px > 0).then_some((line.start_px, line.start_px + line.traffic_px))
}

/// Left-click hit span (physical pixels) of the `GPU …% …°C` / `显卡 …% …°C`
/// field, `gpu_px = gpu_offset_px..gpu_offset_px + gpu_width_px` shifted by the
/// centred line start. `None` when the GPU field is switched off, dropped by
/// the width tier, or the monitor line is not drawn.
#[allow(clippy::too_many_arguments)]
unsafe fn gpu_hit_bounds(
    hwnd: HWND,
    dpi: u32,
    screen_width: i32,
    items: &BTreeMap<String, bool>,
    fonts: monitor_bar::TopbarFonts,
    twelve_hour: bool,
    date_format: monitor_bar::DateFormat,
    show_seconds: bool,
    langs: monitor_bar::LabelLangs,
    show_search: bool,
) -> Option<(i32, i32)> {
    let dc = GetDC(hwnd);
    if dc.is_null() {
        return None;
    }
    let line = layout_monitor_line(
        dc,
        dpi,
        screen_width,
        true,
        items,
        fonts,
        twelve_hour,
        date_format,
        show_seconds,
        langs,
        show_search,
    );
    ReleaseDC(hwnd, dc);
    let line = line?;
    let (gpu_offset_px, gpu_end_px) = line.gpu_px?;
    Some((
        line.start_px + gpu_offset_px,
        line.start_px + gpu_end_px,
    ))
}

/// Left-click hit span (physical pixels) of the `DISK …% …°C` / `硬盘 …% …°C`
/// field, `disk_px = disk_offset_px..disk_offset_px + disk_width_px` shifted by
/// the centred line start (v2.9.6). `None` when the disk field is switched off,
/// dropped by the width tier, or the monitor line is not drawn.
#[allow(clippy::too_many_arguments)]
unsafe fn disk_hit_bounds(
    hwnd: HWND,
    dpi: u32,
    screen_width: i32,
    items: &BTreeMap<String, bool>,
    fonts: monitor_bar::TopbarFonts,
    twelve_hour: bool,
    date_format: monitor_bar::DateFormat,
    show_seconds: bool,
    langs: monitor_bar::LabelLangs,
    show_search: bool,
) -> Option<(i32, i32)> {
    let dc = GetDC(hwnd);
    if dc.is_null() {
        return None;
    }
    let line = layout_monitor_line(
        dc,
        dpi,
        screen_width,
        true,
        items,
        fonts,
        twelve_hour,
        date_format,
        show_seconds,
        langs,
        show_search,
    );
    ReleaseDC(hwnd, dc);
    let line = line?;
    let (disk_offset_px, disk_end_px) = line.disk_px?;
    Some((
        line.start_px + disk_offset_px,
        line.start_px + disk_end_px,
    ))
}

/// Draw the single monitor line centred in the middle band between the
/// partition buttons and the version slot.
///
/// Called while `paint_topbar` holds the state lock, so it takes no lock of its own.
#[allow(clippy::too_many_arguments)]
unsafe fn paint_monitor(
    dc: HDC,
    dpi: u32,
    screen_width: i32,
    bar_height: i32,
    enabled: bool,
    items: &BTreeMap<String, bool>,
    fonts: monitor_bar::TopbarFonts,
    twelve_hour: bool,
    date_format: monitor_bar::DateFormat,
    show_seconds: bool,
    langs: monitor_bar::LabelLangs,
    show_search: bool,
) {
    let Some(line) = layout_monitor_line(
        dc,
        dpi,
        screen_width,
        enabled,
        items,
        fonts,
        twelve_hour,
        date_format,
        show_seconds,
        langs,
        show_search,
    ) else {
        return;
    };
    // Centred start: the line is symmetric inside the band, and because the
    // fixed slots keep `total_px` constant the traffic field and every field
    // to its right stay on the same pixel on every frame.
    let mut x = line.start_px;
    for (piece, width) in line.pieces.iter().zip(line.widths.iter().copied()) {
        if let Some(run) = &piece.run {
            let color = monitor_tone_color(run.tone);
            if piece.slot == monitor_bar::Slot::Arrow {
                draw_net_arrow(dc, x, width, bar_height, run.text == "↑", color, dpi);
            } else {
                let align = match piece.slot {
                    monitor_bar::Slot::Digits2 | monitor_bar::Slot::Rate => DT_RIGHT,
                    _ => DT_LEFT,
                };
                text(
                    dc,
                    RECT {
                        left: x,
                        top: 0,
                        right: x + width,
                        bottom: bar_height,
                    },
                    &run.text,
                    color,
                    dpi,
                    fonts.monitor,
                    FONT_NORMAL,
                    align,
                );
            }
        }
        x += width;
    }
}

/// Draw a thick upload/download arrow with GDI primitives (filled triangle
/// head + rectangular stem) centred in its fixed slot. The arrow is 12×14 DIP
/// with a 4 DIP stem (at 150% DPI: 18×21 px, 6 px stem), so it stays crisp and
/// prominent in both dark and light palettes without relying on font glyphs.
#[allow(clippy::too_many_arguments)]
unsafe fn draw_net_arrow(
    dc: HDC,
    x: i32,
    slot_width: i32,
    bar_height: i32,
    up: bool,
    color: u32,
    dpi: u32,
) {
    let arrow_w = scale(12, dpi)
        .min(slot_width - scale(2, dpi))
        .max(scale(6, dpi));
    let arrow_h = scale(14, dpi)
        .min(bar_height - scale(4, dpi))
        .max(scale(8, dpi));
    // Thick tail: 4 DIP (3 px minimum), centred under the triangle head.
    let thickness = scale(4, dpi).max(3);
    let head_h = (arrow_h * 2 / 5).max(thickness + scale(2, dpi));
    let left = x + (slot_width - arrow_w) / 2;
    let right = left + arrow_w;
    let center_x = left + arrow_w / 2;
    let top = (bar_height - arrow_h) / 2;
    let bottom = top + arrow_h;
    let brush = CreateSolidBrush(color);
    let pen = CreatePen(0, 1, color);
    if brush.is_null() || pen.is_null() {
        if !brush.is_null() {
            DeleteObject(brush);
        }
        if !pen.is_null() {
            DeleteObject(pen);
        }
        return;
    }
    let old_brush = SelectObject(dc, brush as _);
    let old_pen = SelectObject(dc, pen as _);
    if up {
        let points = [
            POINT {
                x: center_x,
                y: top,
            },
            POINT {
                x: left,
                y: top + head_h,
            },
            POINT {
                x: right,
                y: top + head_h,
            },
        ];
        Polygon(dc, points.as_ptr(), points.len() as i32);
        let stem = RECT {
            left: center_x - thickness / 2,
            top: top + head_h - scale(1, dpi).max(1),
            right: center_x - thickness / 2 + thickness,
            bottom,
        };
        FillRect(dc, &stem, brush);
    } else {
        let points = [
            POINT {
                x: center_x,
                y: bottom,
            },
            POINT {
                x: left,
                y: bottom - head_h,
            },
            POINT {
                x: right,
                y: bottom - head_h,
            },
        ];
        Polygon(dc, points.as_ptr(), points.len() as i32);
        let stem = RECT {
            left: center_x - thickness / 2,
            top,
            right: center_x - thickness / 2 + thickness,
            bottom: bottom - head_h + scale(1, dpi).max(1),
        };
        FillRect(dc, &stem, brush);
    }
    SelectObject(dc, old_brush);
    SelectObject(dc, old_pen);
    DeleteObject(brush);
    DeleteObject(pen);
}

/// Height in DIP of the detailed-traffic popup for `nic_count` active NICs.
fn traffic_popup_height_dip(nic_count: usize) -> i32 {
    166 + nic_count.max(1) as i32 * 46
}

const TRAFFIC_POPUP_WIDTH_DIP: i32 = 420;

unsafe fn destroy_traffic_popup(hwnd: HWND) {
    if !hwnd.is_null() && IsWindow(hwnd) != 0 {
        DestroyWindow(hwnd);
    }
}

/// Toggle the detailed-traffic popup when a top-bar left click landed on the
/// traffic readout (`x` in physical pixels). Returns true when it handled the click.
unsafe fn open_traffic_from_bar(hwnd: HWND, x: i32) -> bool {
    let (dpi, screen_width, monitor_shown, font_base, twelve_hour, date_format, show_seconds, items, langs, show_search) = {
        let s = state().lock().unwrap();
        (
            s.dpi,
            s.screen_width,
            s.config.show_monitor(),
            s.config.topbar_font_size(),
            s.config.clock_format() == "12h",
            monitor_bar::DateFormat::parse(&s.config.date_format()),
            s.config.show_seconds(),
            s.config.monitor_items(),
            s.config.monitor_label_langs(),
            s.config.show_search(),
        )
    };
    if !monitor_shown {
        return false;
    }
    let Some((left, right)) = traffic_hit_bounds(
        hwnd,
        dpi,
        screen_width,
        &items,
        monitor_bar::topbar_fonts(font_base),
        twelve_hour,
        date_format,
        show_seconds,
        langs,
        show_search,
    ) else {
        return false;
    };
    if x < left || x >= right {
        return false;
    }
    let (existing, gpu_existing, disk_existing) = {
        let s = state().lock().unwrap();
        (
            s.traffic_popup_hwnd,
            s.gpu_popup_hwnd,
            s.disk_popup_hwnd,
        )
    };
    if !existing.is_null() && IsWindow(existing) != 0 {
        destroy_traffic_popup(existing);
        return true;
    }
    // Only one monitor popup at a time: opening traffic closes GPU/disk details.
    destroy_gpu_popup(gpu_existing);
    destroy_disk_popup(disk_existing);
    show_traffic_popup((left + right) / 2);
    true
}

/// Open (or refresh) the detailed-traffic popup just below the top bar,
/// horizontally centred on `anchor_x` and clamped to the screen.
unsafe fn show_traffic_popup(anchor_x: i32) {
    let (dpi, bar_height, screen_width) = {
        let s = state().lock().unwrap();
        (s.dpi, s.bar_height, s.screen_width)
    };
    let nic_count = laideskla::monitor::latest()
        .and_then(|snapshot| snapshot.net)
        .map(|net| net.interfaces.len())
        .unwrap_or(0);
    let width = scale(TRAFFIC_POPUP_WIDTH_DIP, dpi);
    let height = scale(traffic_popup_height_dip(nic_count), dpi);
    let margin = scale(8, dpi);
    let max_x = (screen_width - width - margin).max(margin);
    let x = (anchor_x - width / 2).clamp(margin, max_x);
    let y = bar_height + scale(4, dpi);
    let existing = state().lock().unwrap().traffic_popup_hwnd;
    if !existing.is_null() && IsWindow(existing) != 0 {
        SetWindowPos(
            existing,
            null_mut(),
            x,
            y,
            width,
            height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
        InvalidateRect(existing, null(), 1);
        return;
    }
    let instance = GetModuleHandleW(null());
    let popup = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
        wide(CLASS_TRAFFIC).as_ptr(),
        wide("LaiDeskLa 详细流量").as_ptr(),
        WS_POPUP,
        x,
        y,
        width,
        height,
        null_mut_hwnd(),
        null_mut(),
        instance,
        null(),
    );
    if popup.is_null() {
        log_error("traffic popup: CreateWindowExW failed");
        return;
    }
    state().lock().unwrap().traffic_popup_hwnd = popup;
    ShowWindow(popup, SW_SHOWNORMAL);
    SetForegroundWindow(popup);
    SetFocus(popup);
}

unsafe extern "system" fn traffic_popup_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint_traffic_popup(hwnd);
            0
        }
        WM_KEYDOWN if wp as u16 == VK_ESCAPE => {
            destroy_traffic_popup(hwnd);
            0
        }
        // Clicking anywhere outside activates another window and dismisses it.
        WM_ACTIVATE if (wp as u32 & 0xffff) == 0 => {
            destroy_traffic_popup(hwnd);
            0
        }
        WM_CLOSE => {
            destroy_traffic_popup(hwnd);
            0
        }
        WM_DESTROY => {
            let mut s = state().lock().unwrap();
            if s.traffic_popup_hwnd == hwnd {
                s.traffic_popup_hwnd = null_mut();
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Draw the detailed-traffic surface with the active theme palette: current
/// total rates, session cumulative bytes, every counted physical NIC (name,
/// live rate, session totals) and the filtered interface count.
unsafe fn paint_traffic_popup(hwnd: HWND) {
    let mut paint: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(hwnd, &mut paint);
    let mut client: RECT = zeroed();
    GetClientRect(hwnd, &mut client);
    let dpi = GetDpiForWindow(hwnd).max(96);
    let palette = pal();
    fill(dc, client, palette.menu_border);
    let border = scale(1, dpi).max(1);
    let inner = RECT {
        left: client.left + border,
        top: client.top + border,
        right: client.right - border,
        bottom: client.bottom - border,
    };
    fill(dc, inner, palette.menu_bg);
    let left = inner.left + scale(14, dpi);
    let right = inner.right - scale(14, dpi);
    let top = inner.top;
    let line_rect = |y_dip: i32, h_dip: i32| RECT {
        left,
        top: top + scale(y_dip, dpi),
        right,
        bottom: top + scale(y_dip + h_dip, dpi),
    };
    text(
        dc,
        line_rect(12, 22),
        "详细流量",
        palette.menu_text,
        dpi,
        15,
        FONT_SEMIBOLD,
        DT_LEFT,
    );
    let snapshot = laideskla::monitor::latest();
    let net = snapshot.as_ref().and_then(|frame| frame.net.as_ref());
    let (tx_bps, rx_bps, session_tx, session_rx, counted, filtered) = match net {
        Some(net) => (
            net.tx_bps,
            net.rx_bps,
            net.session_tx_bytes,
            net.session_rx_bytes,
            net.counted,
            net.filtered,
        ),
        None => (0.0, 0.0, 0, 0, 0, 0),
    };
    text(
        dc,
        line_rect(40, 22),
        &format!(
            "当前总速率   上传 {}   下载 {}",
            monitor_bar::fmt_rate_detail(tx_bps),
            monitor_bar::fmt_rate_detail(rx_bps)
        ),
        palette.menu_text,
        dpi,
        13,
        FONT_NORMAL,
        DT_LEFT,
    );
    text(
        dc,
        line_rect(66, 22),
        &format!(
            "本次启动累计   上传 {}   下载 {}",
            monitor_bar::fmt_bytes(session_tx),
            monitor_bar::fmt_bytes(session_rx)
        ),
        palette.menu_text,
        dpi,
        13,
        FONT_NORMAL,
        DT_LEFT,
    );
    let sep_top = top + scale(94, dpi);
    fill(
        dc,
        RECT {
            left,
            top: sep_top,
            right,
            bottom: sep_top + scale(1, dpi).max(1),
        },
        palette.menu_separator,
    );
    text(
        dc,
        line_rect(102, 20),
        &format!("活动物理网卡（{counted}）"),
        palette.menu_muted,
        dpi,
        12,
        FONT_SEMIBOLD,
        DT_LEFT,
    );
    let interfaces = net.map(|net| net.interfaces.as_slice()).unwrap_or(&[]);
    let stride = 46;
    if interfaces.is_empty() {
        text(
            dc,
            line_rect(126, 20),
            "（暂无活动的物理网卡）",
            palette.menu_muted,
            dpi,
            12,
            FONT_NORMAL,
            DT_LEFT,
        );
    }
    for (index, interface) in interfaces.iter().enumerate() {
        let y = 126 + index as i32 * stride;
        text(
            dc,
            line_rect(y, 20),
            &interface.name,
            palette.menu_text,
            dpi,
            13,
            FONT_NORMAL,
            DT_LEFT,
        );
        text(
            dc,
            line_rect(y + 20, 18),
            &format!(
                "实时 ↑ {}   ↓ {}    本次 ↑ {}   ↓ {}",
                monitor_bar::fmt_rate_detail(interface.tx_bps),
                monitor_bar::fmt_rate_detail(interface.rx_bps),
                monitor_bar::fmt_bytes(interface.tx_bytes),
                monitor_bar::fmt_bytes(interface.rx_bytes)
            ),
            palette.menu_muted,
            dpi,
            12,
            FONT_NORMAL,
            DT_LEFT,
        );
    }
    let footer_y = 126 + interfaces.len().max(1) as i32 * stride + 6;
    text(
        dc,
        line_rect(footer_y, 20),
        &format!("已过滤虚拟/过滤接口：{filtered} 个"),
        palette.menu_muted,
        dpi,
        12,
        FONT_NORMAL,
        DT_LEFT,
    );
    EndPaint(hwnd, &paint);
}

/// Height in DIP of the GPU details popup for `gpu_count` detected adapters.
fn gpu_popup_height_dip(gpu_count: usize) -> i32 {
    136 + gpu_count.max(1) as i32 * 46
}

const GPU_POPUP_WIDTH_DIP: i32 = 420;

unsafe fn destroy_gpu_popup(hwnd: HWND) {
    if !hwnd.is_null() && IsWindow(hwnd) != 0 {
        DestroyWindow(hwnd);
    }
}

/// Toggle the GPU details popup when a top-bar left click landed on the GPU
/// field `gpu_px` (`x` in physical pixels). Returns true when it handled the
/// click.
unsafe fn open_gpu_from_bar(hwnd: HWND, x: i32) -> bool {
    let (dpi, screen_width, monitor_shown, font_base, twelve_hour, date_format, show_seconds, items, langs, show_search) = {
        let s = state().lock().unwrap();
        (
            s.dpi,
            s.screen_width,
            s.config.show_monitor(),
            s.config.topbar_font_size(),
            s.config.clock_format() == "12h",
            monitor_bar::DateFormat::parse(&s.config.date_format()),
            s.config.show_seconds(),
            s.config.monitor_items(),
            s.config.monitor_label_langs(),
            s.config.show_search(),
        )
    };
    if !monitor_shown {
        return false;
    }
    let Some((left, right)) = gpu_hit_bounds(
        hwnd,
        dpi,
        screen_width,
        &items,
        monitor_bar::topbar_fonts(font_base),
        twelve_hour,
        date_format,
        show_seconds,
        langs,
        show_search,
    ) else {
        return false;
    };
    if x < left || x >= right {
        return false;
    }
    let (existing, traffic_existing, disk_existing) = {
        let s = state().lock().unwrap();
        (
            s.gpu_popup_hwnd,
            s.traffic_popup_hwnd,
            s.disk_popup_hwnd,
        )
    };
    if !existing.is_null() && IsWindow(existing) != 0 {
        destroy_gpu_popup(existing);
        return true;
    }
    // Only one monitor popup at a time: opening GPU details closes traffic/disk.
    destroy_traffic_popup(traffic_existing);
    destroy_disk_popup(disk_existing);
    show_gpu_popup((left + right) / 2);
    true
}

/// Open (or refresh) the GPU details popup just below the top bar, horizontally
/// centred on `anchor_x` and clamped to the screen.
unsafe fn show_gpu_popup(anchor_x: i32) {
    let (dpi, bar_height, screen_width) = {
        let s = state().lock().unwrap();
        (s.dpi, s.bar_height, s.screen_width)
    };
    let gpu_count = laideskla::monitor::latest()
        .map(|snapshot| snapshot.gpu_details.len())
        .unwrap_or(0);
    let width = scale(GPU_POPUP_WIDTH_DIP, dpi);
    let height = scale(gpu_popup_height_dip(gpu_count), dpi);
    let margin = scale(8, dpi);
    let max_x = (screen_width - width - margin).max(margin);
    let x = (anchor_x - width / 2).clamp(margin, max_x);
    let y = bar_height + scale(4, dpi);
    let existing = state().lock().unwrap().gpu_popup_hwnd;
    if !existing.is_null() && IsWindow(existing) != 0 {
        SetWindowPos(
            existing,
            null_mut(),
            x,
            y,
            width,
            height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
        InvalidateRect(existing, null(), 1);
        return;
    }
    let instance = GetModuleHandleW(null());
    let popup = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
        wide(CLASS_GPU).as_ptr(),
        wide("LaiDeskLa 显卡详情").as_ptr(),
        WS_POPUP,
        x,
        y,
        width,
        height,
        null_mut_hwnd(),
        null_mut(),
        instance,
        null(),
    );
    if popup.is_null() {
        log_error("gpu popup: CreateWindowExW failed");
        return;
    }
    state().lock().unwrap().gpu_popup_hwnd = popup;
    ShowWindow(popup, SW_SHOWNORMAL);
    SetForegroundWindow(popup);
    SetFocus(popup);
}

unsafe extern "system" fn gpu_popup_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint_gpu_popup(hwnd);
            0
        }
        WM_KEYDOWN if wp as u16 == VK_ESCAPE => {
            destroy_gpu_popup(hwnd);
            0
        }
        // Clicking anywhere outside activates another window and dismisses it.
        WM_ACTIVATE if (wp as u32 & 0xffff) == 0 => {
            destroy_gpu_popup(hwnd);
            0
        }
        WM_CLOSE => {
            destroy_gpu_popup(hwnd);
            0
        }
        WM_DESTROY => {
            let mut s = state().lock().unwrap();
            if s.gpu_popup_hwnd == hwnd {
                s.gpu_popup_hwnd = null_mut();
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Draw the GPU details surface with the active theme palette: every detected
/// physical adapter (`GPU 1: <name>` …), `[顶栏显示]` on the card the top-bar
/// field follows, and its live utilisation and temperature (`--` when
/// unsupported).
unsafe fn paint_gpu_popup(hwnd: HWND) {
    let mut paint: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(hwnd, &mut paint);
    let mut client: RECT = zeroed();
    GetClientRect(hwnd, &mut client);
    let dpi = GetDpiForWindow(hwnd).max(96);
    let palette = pal();
    fill(dc, client, palette.menu_border);
    let border = scale(1, dpi).max(1);
    let inner = RECT {
        left: client.left + border,
        top: client.top + border,
        right: client.right - border,
        bottom: client.bottom - border,
    };
    fill(dc, inner, palette.menu_bg);
    let left = inner.left + scale(14, dpi);
    let right = inner.right - scale(14, dpi);
    let top = inner.top;
    let line_rect = |y_dip: i32, h_dip: i32| RECT {
        left,
        top: top + scale(y_dip, dpi),
        right,
        bottom: top + scale(y_dip + h_dip, dpi),
    };
    text(
        dc,
        line_rect(12, 22),
        "显卡详情",
        palette.menu_text,
        dpi,
        15,
        FONT_SEMIBOLD,
        DT_LEFT,
    );
    let snapshot = laideskla::monitor::latest();
    let details: &[laideskla::monitor::model::GpuDetail] = snapshot
        .as_ref()
        .map(|frame| frame.gpu_details.as_slice())
        .unwrap_or(&[]);
    let selected = details.iter().find(|detail| detail.is_selected);
    let summary = match (details.len(), selected) {
        (0, _) => "未检测到物理显卡".to_owned(),
        (count, Some(detail)) => format!(
            "共检测到 {count} 张物理显卡 · 顶栏显示 GPU {}",
            detail.index + 1
        ),
        (count, None) => format!("共检测到 {count} 张物理显卡"),
    };
    text(
        dc,
        line_rect(40, 22),
        &summary,
        palette.menu_text,
        dpi,
        13,
        FONT_NORMAL,
        DT_LEFT,
    );
    let sep_top = top + scale(70, dpi);
    fill(
        dc,
        RECT {
            left,
            top: sep_top,
            right,
            bottom: sep_top + scale(1, dpi).max(1),
        },
        palette.menu_separator,
    );
    text(
        dc,
        line_rect(78, 20),
        &format!("物理显卡（{}）", details.len()),
        palette.menu_muted,
        dpi,
        12,
        FONT_SEMIBOLD,
        DT_LEFT,
    );
    let stride = 46;
    if details.is_empty() {
        text(
            dc,
            line_rect(102, 20),
            "（未检测到物理显卡）",
            palette.menu_muted,
            dpi,
            12,
            FONT_NORMAL,
            DT_LEFT,
        );
    }
    for (row, detail) in details.iter().enumerate() {
        let y = 102 + row as i32 * stride;
        let (title, values) = monitor_bar::gpu_detail_text(detail);
        text(
            dc,
            line_rect(y, 20),
            &title,
            if detail.is_selected {
                palette.accent
            } else {
                palette.menu_text
            },
            dpi,
            13,
            if detail.is_selected {
                FONT_SEMIBOLD
            } else {
                FONT_NORMAL
            },
            DT_LEFT,
        );
        text(
            dc,
            line_rect(y + 20, 18),
            &values,
            palette.menu_muted,
            dpi,
            12,
            FONT_NORMAL,
            DT_LEFT,
        );
    }
    let footer_y = 104 + details.len().max(1) as i32 * stride;
    text(
        dc,
        line_rect(footer_y, 20),
        "占用为该卡最忙引擎实时读数；温度不支持时显示 --",
        palette.menu_muted,
        dpi,
        12,
        FONT_NORMAL,
        DT_LEFT,
    );
    EndPaint(hwnd, &paint);
}


/// Height in DIP of the disk details popup for `disk_count` detected volumes.
fn disk_popup_height_dip(disk_count: usize) -> i32 {
    166 + disk_count.max(1) as i32 * 46
}

const DISK_POPUP_WIDTH_DIP: i32 = 420;

unsafe fn destroy_disk_popup(hwnd: HWND) {
    if !hwnd.is_null() && IsWindow(hwnd) != 0 {
        DestroyWindow(hwnd);
    }
}

/// Toggle the disk details popup when a top-bar left click landed on the
/// `DISK …% …°C` / `硬盘 …% …°C` field (`x` in physical pixels). Returns true
/// when it handled the click.
unsafe fn open_disk_from_bar(hwnd: HWND, x: i32) -> bool {
    let (dpi, screen_width, monitor_shown, font_base, twelve_hour, date_format, show_seconds, items, langs, show_search) = {
        let s = state().lock().unwrap();
        (
            s.dpi,
            s.screen_width,
            s.config.show_monitor(),
            s.config.topbar_font_size(),
            s.config.clock_format() == "12h",
            monitor_bar::DateFormat::parse(&s.config.date_format()),
            s.config.show_seconds(),
            s.config.monitor_items(),
            s.config.monitor_label_langs(),
            s.config.show_search(),
        )
    };
    if !monitor_shown {
        return false;
    }
    let Some((left, right)) = disk_hit_bounds(
        hwnd,
        dpi,
        screen_width,
        &items,
        monitor_bar::topbar_fonts(font_base),
        twelve_hour,
        date_format,
        show_seconds,
        langs,
        show_search,
    ) else {
        return false;
    };
    if x < left || x >= right {
        return false;
    }
    let (existing, traffic_existing, gpu_existing) = {
        let s = state().lock().unwrap();
        (
            s.disk_popup_hwnd,
            s.traffic_popup_hwnd,
            s.gpu_popup_hwnd,
        )
    };
    if !existing.is_null() && IsWindow(existing) != 0 {
        destroy_disk_popup(existing);
        return true;
    }
    // Only one monitor popup at a time: opening disk details closes traffic/GPU.
    destroy_traffic_popup(traffic_existing);
    destroy_gpu_popup(gpu_existing);
    show_disk_popup((left + right) / 2);
    true
}

/// Open (or refresh) the disk details popup just below the top bar, horizontally
/// centred on `anchor_x` and clamped to the screen.
unsafe fn show_disk_popup(anchor_x: i32) {
    let (dpi, bar_height, screen_width) = {
        let s = state().lock().unwrap();
        (s.dpi, s.bar_height, s.screen_width)
    };
    let disk_count = laideskla::monitor::latest()
        .map(|snapshot| snapshot.disks.len())
        .unwrap_or(0);
    let width = scale(DISK_POPUP_WIDTH_DIP, dpi);
    let height = scale(disk_popup_height_dip(disk_count), dpi);
    let margin = scale(8, dpi);
    let max_x = (screen_width - width - margin).max(margin);
    let x = (anchor_x - width / 2).clamp(margin, max_x);
    let y = bar_height + scale(4, dpi);
    let existing = state().lock().unwrap().disk_popup_hwnd;
    if !existing.is_null() && IsWindow(existing) != 0 {
        SetWindowPos(
            existing,
            null_mut(),
            x,
            y,
            width,
            height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
        InvalidateRect(existing, null(), 1);
        return;
    }
    let instance = GetModuleHandleW(null());
    let popup = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
        wide(CLASS_DISK).as_ptr(),
        wide("LaiDeskLa 硬盘详情").as_ptr(),
        WS_POPUP,
        x,
        y,
        width,
        height,
        null_mut_hwnd(),
        null_mut(),
        instance,
        null(),
    );
    if popup.is_null() {
        log_error("disk popup: CreateWindowExW failed");
        return;
    }
    state().lock().unwrap().disk_popup_hwnd = popup;
    ShowWindow(popup, SW_SHOWNORMAL);
    SetForegroundWindow(popup);
    SetFocus(popup);
}

unsafe extern "system" fn disk_popup_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint_disk_popup(hwnd);
            0
        }
        WM_KEYDOWN if wp as u16 == VK_ESCAPE => {
            destroy_disk_popup(hwnd);
            0
        }
        // Clicking anywhere outside activates another window and dismisses it.
        WM_ACTIVATE if (wp as u32 & 0xffff) == 0 => {
            destroy_disk_popup(hwnd);
            0
        }
        WM_CLOSE => {
            destroy_disk_popup(hwnd);
            0
        }
        WM_DESTROY => {
            let mut s = state().lock().unwrap();
            if s.disk_popup_hwnd == hwnd {
                s.disk_popup_hwnd = null_mut();
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Draw the disk details surface with the active theme palette: total disk
/// read/write rates, every detected volume (`C: <型号/名称>` …, `[顶栏显示]`
/// on the volume the top-bar field follows, used/total GB, usage % and °C
/// temperature with `--` when unsupported).
unsafe fn paint_disk_popup(hwnd: HWND) {
    let mut paint: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(hwnd, &mut paint);
    let mut client: RECT = zeroed();
    GetClientRect(hwnd, &mut client);
    let dpi = GetDpiForWindow(hwnd).max(96);
    let palette = pal();
    fill(dc, client, palette.menu_border);
    let border = scale(1, dpi).max(1);
    let inner = RECT {
        left: client.left + border,
        top: client.top + border,
        right: client.right - border,
        bottom: client.bottom - border,
    };
    fill(dc, inner, palette.menu_bg);
    let left = inner.left + scale(14, dpi);
    let right = inner.right - scale(14, dpi);
    let top = inner.top;
    let line_rect = |y_dip: i32, h_dip: i32| RECT {
        left,
        top: top + scale(y_dip, dpi),
        right,
        bottom: top + scale(y_dip + h_dip, dpi),
    };
    text(
        dc,
        line_rect(12, 22),
        "硬盘详情",
        palette.menu_text,
        dpi,
        15,
        FONT_SEMIBOLD,
        DT_LEFT,
    );
    let snapshot = laideskla::monitor::latest();
    let disks: &[laideskla::monitor::model::Volume] = snapshot
        .as_ref()
        .map(|frame| frame.disks.as_slice())
        .unwrap_or(&[]);
    let selected_mount = snapshot
        .as_ref()
        .and_then(|frame| frame.primary_disk())
        .map(|disk| disk.mount.clone());
    let summary = match (disks.len(), selected_mount.as_deref()) {
        (0, _) => "未检测到硬盘/卷".to_owned(),
        (count, Some(mount)) => format!(
            "共检测到 {count} 块硬盘/卷 · 顶栏显示 {}",
            monitor_bar::drive_label(mount)
        ),
        (count, None) => format!("共检测到 {count} 块硬盘/卷"),
    };
    text(
        dc,
        line_rect(40, 22),
        &summary,
        palette.menu_text,
        dpi,
        13,
        FONT_NORMAL,
        DT_LEFT,
    );
    let (read_bps, write_bps) = snapshot
        .as_ref()
        .map(|frame| (frame.io.read_bps, frame.io.write_bps))
        .unwrap_or((None, None));
    let rate_text = |value: Option<f64>| match value {
        Some(value) if value.is_finite() => monitor_bar::fmt_rate_detail(value),
        _ => "--".to_owned(),
    };
    text(
        dc,
        line_rect(66, 22),
        &format!(
            "当前磁盘总读写   读取 {} · 写入 {}",
            rate_text(read_bps),
            rate_text(write_bps)
        ),
        palette.menu_text,
        dpi,
        13,
        FONT_NORMAL,
        DT_LEFT,
    );
    let sep_top = top + scale(94, dpi);
    fill(
        dc,
        RECT {
            left,
            top: sep_top,
            right,
            bottom: sep_top + scale(1, dpi).max(1),
        },
        palette.menu_separator,
    );
    text(
        dc,
        line_rect(102, 20),
        &format!("硬盘/卷（{}）", disks.len()),
        palette.menu_muted,
        dpi,
        12,
        FONT_SEMIBOLD,
        DT_LEFT,
    );
    let stride = 46;
    if disks.is_empty() {
        text(
            dc,
            line_rect(126, 20),
            "（未检测到硬盘/卷）",
            palette.menu_muted,
            dpi,
            12,
            FONT_NORMAL,
            DT_LEFT,
        );
    }
    for (row, disk) in disks.iter().enumerate() {
        let y = 126 + row as i32 * stride;
        let is_selected = selected_mount.as_deref() == Some(disk.mount.as_str());
        let (title, values) = monitor_bar::disk_detail_text(disk, is_selected);
        text(
            dc,
            line_rect(y, 20),
            &title,
            if is_selected {
                palette.accent
            } else {
                palette.menu_text
            },
            dpi,
            13,
            if is_selected {
                FONT_SEMIBOLD
            } else {
                FONT_NORMAL
            },
            DT_LEFT,
        );
        text(
            dc,
            line_rect(y + 20, 18),
            &values,
            palette.menu_muted,
            dpi,
            12,
            FONT_NORMAL,
            DT_LEFT,
        );
    }
    let footer_y = 126 + disks.len().max(1) as i32 * stride + 6;
    text(
        dc,
        line_rect(footer_y, 20),
        "温度为物理硬盘传感器读数；不支持时显示 --",
        palette.menu_muted,
        dpi,
        12,
        FONT_NORMAL,
        DT_LEFT,
    );
    EndPaint(hwnd, &paint);
}

/// Start the background sampler when the config allows it and none is running.
///
/// The thread does all collection itself, so this only costs a `CreateThread`.
unsafe fn start_monitor() {
    let (enabled, interval, owner, running) = {
        let s = state().lock().unwrap();
        (
            s.config.show_monitor(),
            s.config.monitor_interval_ms(),
            s.bar_hwnd,
            s.monitor.is_some(),
        )
    };
    if !enabled || running || owner.is_null() {
        return;
    }
    let (gpu_adapter, disk_drive) = {
        let s = state().lock().unwrap();
        (s.config.gpu_adapter(), s.config.disk_drive())
    };
    laideskla::monitor::set_gpu_adapter_preference(&gpu_adapter);
    laideskla::monitor::set_disk_drive_preference(&disk_drive);
    let thread = laideskla::monitor::spawn(owner as usize, interval, log_error);
    log_error(&format!(
        "monitor: sampling every {} ms",
        thread.interval_ms()
    ));
    state().lock().unwrap().monitor = Some(thread);
}

/// Switch the monitor line on or off and persist the choice. Stopping joins the thread
/// outside the state lock so PDH/NVML are released before the window goes away.
unsafe fn set_monitor_enabled(enabled: bool) {
    let stopped = {
        let mut s = state().lock().unwrap();
        s.config.set_show_monitor(enabled);
        if let Err(error) = s.config.save() {
            log_error(&format!("config save after toggling monitor: {error}"));
        }
        s.monitor.take()
    };
    drop(stopped);
    if enabled {
        start_monitor();
    }
    let bar = state().lock().unwrap().bar_hwnd;
    if !bar.is_null() {
        InvalidateRect(bar, null(), 0);
    }
}

struct IconJob {
    block: u8,
    key: String,
    path: PathBuf,
    dpi: u32,
}

static ICON_SENDER: OnceLock<Mutex<Option<std::sync::mpsc::Sender<IconJob>>>> = OnceLock::new();

/// Queue an icon load on one long-lived worker thread. v2.9.2 spawned a new
/// OS thread per icon on every first paint (dozens of threads at startup,
/// serialised by a global mutex anyway); one FIFO worker keeps the same
/// serialisation guarantee with no thread-spawn burst on the first frame.
fn request_icon_load(block: u8, key: String, path: PathBuf, dpi: u32) {
    let sender = ICON_SENDER.get_or_init(|| Mutex::new(None));
    let mut guard = sender
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if guard.is_none() {
        let (tx, rx) = std::sync::mpsc::channel::<IconJob>();
        let started = std::thread::Builder::new()
            .name("LaiDeskLa icon loader".into())
            .spawn(move || {
                for job in rx {
                    run_icon_job(job);
                }
            });
        if started.is_ok() {
            *guard = Some(tx);
        }
    }
    if let Some(tx) = guard.as_ref() {
        if tx
            .send(IconJob {
                block,
                key,
                path,
                dpi,
            })
            .is_err()
        {
            log_error("icon loader worker stopped; restarting on next request");
            *guard = None;
        }
    }
}

fn run_icon_job(job: IconJob) {
    let IconJob {
        block,
        key,
        path,
        dpi,
    } = job;
    // Serialized shell icon extraction (C# used a 4-wide gate): parallel
    // SHGetFileInfo calls right after startup returned generic icons for some
    // shortcuts. The single FIFO worker gives the same strict serialisation.
    let target_icon = path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("lnk"))
        .then(|| win32_shortcut_review::shortcut_icon(&path, scale(48, dpi)))
        .flatten();
    let icon = target_icon.or_else(|| unsafe {
        let mut info = SHFILEINFOW::default();
        let path_wide = wide(&path.to_string_lossy());
        let result = SHGetFileInfoW(
            path_wide.as_ptr(),
            0,
            &mut info,
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        );
        (result != 0 && !info.hIcon.is_null()).then_some(info.hIcon as usize)
    });
    let mut discard = Vec::new();
    let window = {
        let Some(state) = STATE.get() else {
            if let Some(icon) = icon {
                unsafe { DestroyIcon(icon as _) };
            }
            return;
        };
        let mut state = state.lock().unwrap();
        state.icon_loading.remove(&key);
        if state.shutting_down {
            if let Some(icon) = icon {
                discard.push(Arc::new(CachedIcon(icon)));
            }
            null_mut()
        } else if let Some(icon) = icon {
            discard.extend(state.icon_cache.insert(key, Arc::new(CachedIcon(icon))));
            state
                .boxes
                .get(&block)
                .map(|fence| fence.hwnd)
                .unwrap_or(null_mut())
        } else {
            null_mut()
        }
    };
    drop(discard);
    if !window.is_null() {
        unsafe { InvalidateRect(window, null(), 0) };
    }
}

unsafe fn paint_box(hwnd: HWND, block: u8) {
    let mut p: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(hwnd, &mut p);
    let (entries, fence, layout, dpi, selection, drop_target, show_dividers, show_overflow) = {
        let s = state().lock().unwrap();
        (
            s.boxes
                .get(&block)
                .map(|b| b.entries.clone())
                .unwrap_or_default(),
            s.boxes.get(&block).map(|b| b.fence.clone()),
            s.layout,
            s.dpi,
            s.boxes
                .get(&block)
                .map(|b| b.selection.clone())
                .unwrap_or_default(),
            s.drop_target
                .filter(|(target_block, _, _)| *target_block == block)
                .map(|(_, c, r)| (c, r)),
            s.config.show_dividers(),
            s.config.overflow_badge(),
        )
    };
    let mut cr: RECT = zeroed();
    GetClientRect(hwnd, &mut cr);
    // Dark keeps the accepted system desktop colour; light paints a light panel.
    let box_bg = pal().box_bg.unwrap_or_else(|| GetSysColor(COLOR_DESKTOP));
    fill(dc, cr, box_bg);
    SetBkMode(dc, TRANSPARENT as i32);
    let Some(fence) = fence else {
        EndPaint(hwnd, &p);
        return;
    };
    let cols = layout.columns(block);
    let rows = layout.visible_rows(block, dpi);
    let top_padding = layout.grid_top_padding_px(dpi);
    // Saved sparse cells (C# IconLayout.Assign), not compacted index
    // order: an icon saved at (5,3) must paint there, and empty cells
    // stay empty so they can be drop targets.
    let cells = assigned_cells(&entries, &fence.item_positions, cols);
    if entries.is_empty() {
        let message = wide("把文件拖到这里");
        let mut placeholder = RECT {
            left: scale(8, dpi),
            top: scale(8, dpi),
            right: (cr.right - scale(8, dpi)).max(scale(8, dpi)),
            bottom: (cr.bottom - scale(8, dpi)).max(scale(8, dpi)),
        };
        SetTextColor(dc, pal().text_muted);
        let old_font = SelectObject(dc, ui_font(dpi, FONT_SMALL_DIP, FONT_NORMAL) as _);
        DrawTextW(
            dc,
            message.as_ptr(),
            (message.len() - 1) as i32,
            &mut placeholder,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        SelectObject(dc, old_font);
    }
    if let Some((c, r)) = drop_target {
        if r < rows {
            fill(
                dc,
                RECT {
                    left: c as i32 * layout.cell_width_px,
                    top: top_padding + r as i32 * layout.cell_height_px,
                    right: (c as i32 + 1) * layout.cell_width_px,
                    bottom: top_padding + (r as i32 + 1) * layout.cell_height_px,
                },
                pal().box_drop,
            );
        }
    }
    for (i, e) in entries.iter().enumerate() {
        let (col, row) = cells[i];
        if row >= rows {
            continue;
        }
        let x = col as i32 * layout.cell_width_px;
        let y = top_padding + row as i32 * layout.cell_height_px;
        if selection.contains(&i) && Some((col, row)) != drop_target {
            fill(
                dc,
                RECT {
                    left: x,
                    top: y,
                    right: x + layout.cell_width_px,
                    bottom: y + layout.cell_height_px,
                },
                pal().box_selection,
            );
        }
        let path = fence.path.join(&e.name);
        // Cache key includes length + mtime like C# IconExtractor, so a
        // replaced shortcut/icon file does not keep serving the stale
        // cached icon for the whole session.
        let key = match fs::metadata(&path) {
            Ok(meta) => {
                let mtime = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| format!("{}.{}", d.as_secs(), d.subsec_nanos()))
                    .unwrap_or_default();
                format!("{}|{}|{}", path.to_string_lossy(), meta.len(), mtime)
            }
            Err(_) => path.to_string_lossy().into_owned(),
        };
        let icon = {
            let s = state().lock().unwrap();
            s.icon_cache.get(&key).cloned()
        };
        if icon.is_none() {
            let should_load = {
                let mut s = state().lock().unwrap();
                !s.shutting_down && s.icon_loading.insert(key.clone())
            };
            if should_load {
                request_icon_load(block, key, path, dpi);
            }
        }
        if let Some(h) = icon {
            DrawIconEx(
                dc,
                x + ((layout.cell_width_px - scale(48, dpi)) / 2),
                y,
                h.0 as *mut c_void,
                scale(48, dpi),
                scale(48, dpi),
                0,
                null_mut(),
                DI_NORMAL,
            );
        }
        // C# FolderBox label: FontSize 12, white, centered, wrapping to
        // two lines with ellipsis (TextWrapping=Wrap,
        // TextTrimming=CharacterEllipsis, MaxHeight cell-48-8).
        draw_icon_label(
            dc,
            RECT {
                left: x + scale(8, dpi),
                top: y + scale(53, dpi),
                right: x + layout.cell_width_px - scale(8, dpi),
                bottom: y + layout.cell_height_px - scale(8, dpi),
            },
            &display_entry_name(&e.name),
            dpi,
        );
    }
    let hidden = overflow_indices(&cells, cols, rows);
    if show_overflow && !hidden.is_empty() {
        let badge_text = format!("+{}", hidden.len());
        let badge = overflow_badge_rect(cr, dpi, &badge_text);
        fill(dc, badge, pal().bar_bg);
        SetTextColor(dc, pal().accent);
        let old_font = SelectObject(dc, ui_font(dpi, FONT_SMALL_DIP, FONT_SEMIBOLD) as _);
        let text = wide(&badge_text);
        let mut text_rect = badge;
        DrawTextW(
            dc,
            text.as_ptr(),
            (text.len() - 1) as i32,
            &mut text_rect,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        SelectObject(dc, old_font);
    }
    if show_dividers {
        // C# FolderBox border: 1 DIP, white at alpha 0x66 over the desktop
        // colour in dark mode; light mode blends the dark ink at alpha 0x55
        // over the light panel. GDI has no alpha brush here, so blend against
        // the box background and frame the client rect; adjacent visible
        // boxes share an edge, giving the zone dividers.
        let bg = box_bg;
        let (overlay, alpha) = if pal().dark {
            (0x00ff_ffffu32, 0x66u32)
        } else {
            (0x001c_2118u32, 0x55u32)
        };
        let blend = |c: u32, o: u32| (alpha * o + (255 - alpha) * c) / 255;
        let color = blend(bg & 0xff, overlay & 0xff)
            | (blend((bg >> 8) & 0xff, (overlay >> 8) & 0xff) << 8)
            | (blend((bg >> 16) & 0xff, (overlay >> 16) & 0xff) << 16);
        let t = scale(1, dpi).max(1);
        fill(
            dc,
            RECT {
                left: cr.left,
                top: cr.top,
                right: cr.right,
                bottom: cr.top + t,
            },
            color,
        );
        fill(
            dc,
            RECT {
                left: cr.left,
                top: cr.bottom - t,
                right: cr.right,
                bottom: cr.bottom,
            },
            color,
        );
        fill(
            dc,
            RECT {
                left: cr.left,
                top: cr.top,
                right: cr.left + t,
                bottom: cr.bottom,
            },
            color,
        );
        fill(
            dc,
            RECT {
                left: cr.right - t,
                top: cr.top,
                right: cr.right,
                bottom: cr.bottom,
            },
            color,
        );
    }
    EndPaint(hwnd, &p);
}

fn overflow_badge_rect(client: RECT, dpi: u32, label: &str) -> RECT {
    let width_dip = ((label.chars().count() as i32) * 8 + 16).max(40);
    let width = scale(width_dip, dpi).min(client.right.max(1));
    let height = scale(20, dpi).min(client.bottom.max(1));
    let right = (client.right - scale(4, dpi)).max(width);
    let left = (right - width).max(0);
    let top = scale(4, dpi).min(client.bottom.saturating_sub(height).max(0));
    RECT {
        left,
        top,
        right: right.min(client.right),
        bottom: (top + height).min(client.bottom),
    }
}

unsafe fn overflow_badge_hit(block: u8, hwnd: HWND, lp: LPARAM) -> bool {
    let (enabled, entries, positions, columns, rows, dpi) = {
        let s = state().lock().unwrap();
        let Some(box_state) = s.boxes.get(&block) else {
            return false;
        };
        (
            s.config.overflow_badge(),
            box_state.entries.clone(),
            box_state.fence.item_positions.clone(),
            s.layout.columns(block),
            s.layout.visible_rows(block, s.dpi),
            s.dpi,
        )
    };
    if !enabled {
        return false;
    }
    let cells = assigned_cells(&entries, &positions, columns);
    let count = overflow_indices(&cells, columns, rows).len();
    if count == 0 {
        return false;
    }
    let label = format!("+{count}");
    let mut client: RECT = zeroed();
    GetClientRect(hwnd, &mut client);
    let badge = overflow_badge_rect(client, dpi, &label);
    let x = (lp as u32 & 0xffff) as i16 as i32;
    let y = ((lp as u32 >> 16) & 0xffff) as i16 as i32;
    x >= badge.left && x < badge.right && y >= badge.top && y < badge.bottom
}

fn overflow_paths(block: u8) -> Vec<PathBuf> {
    let s = state().lock().unwrap();
    let Some(box_state) = s.boxes.get(&block) else {
        return Vec::new();
    };
    let columns = s.layout.columns(block);
    let rows = s.layout.visible_rows(block, s.dpi);
    let cells = assigned_cells(&box_state.entries, &box_state.fence.item_positions, columns);
    overflow_indices(&cells, columns, rows)
        .into_iter()
        .filter_map(|index| box_state.entries.get(index))
        .map(|entry| box_state.fence.path.join(&entry.name))
        .collect()
}

unsafe fn show_overflow_popup(block: u8, owner: HWND) {
    let paths = overflow_paths(block);
    if paths.is_empty() {
        return;
    }
    let (mut popup, dpi, instance) = {
        let s = state().lock().unwrap();
        (s.overflow_popup_hwnd, s.dpi, GetModuleHandleW(null()))
    };
    if popup.is_null() {
        let mut owner_rect: RECT = zeroed();
        GetWindowRect(owner, &mut owner_rect);
        let screen_width = GetSystemMetrics(SM_CXSCREEN).max(800);
        let screen_height =
            GetSystemMetrics(windows_sys::Win32::UI::WindowsAndMessaging::SM_CYSCREEN).max(600);
        let width = scale(360, dpi)
            .min(screen_width - scale(24, dpi))
            .max(scale(240, dpi));
        let height = scale(440, dpi)
            .min(screen_height - scale(80, dpi))
            .max(scale(240, dpi));
        let x = (owner_rect.right - width).clamp(scale(12, dpi), screen_width - width);
        let y = (owner_rect.bottom - height).clamp(scale(12, dpi), screen_height - height);
        popup = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            wide(CLASS_OVERFLOW).as_ptr(),
            wide("溢出项目（临时查看，不改变布局）").as_ptr(),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU,
            x,
            y,
            width,
            height,
            owner,
            null_mut(),
            instance,
            null(),
        );
        if popup.is_null() {
            log_error("overflow popup: CreateWindowExW failed");
            return;
        }
        let list = GetDlgItem(popup, OVERFLOW_LIST_ID as i32);
        let mut s = state().lock().unwrap();
        s.overflow_popup_hwnd = popup;
        s.overflow_list_hwnd = list;
    }
    let list = GetDlgItem(popup, OVERFLOW_LIST_ID as i32);
    {
        let mut s = state().lock().unwrap();
        s.overflow_items = paths.clone();
        s.overflow_list_hwnd = list;
    }
    if !list.is_null() {
        SendMessageW(list, LB_RESETCONTENT, 0, 0);
        for path in &paths {
            let label = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string_lossy().into_owned());
            let text = wide(&label);
            SendMessageW(list, LB_ADDSTRING, 0, text.as_ptr() as LPARAM);
        }
        SendMessageW(list, LB_SETCURSEL, 0, 0);
    }
    ShowWindow(popup, SW_SHOWNORMAL);
    SetForegroundWindow(popup);
    if !list.is_null() {
        SetFocus(list);
    }
}

unsafe fn open_selected_overflow(popup: HWND) {
    let list = GetDlgItem(popup, OVERFLOW_LIST_ID as i32);
    if list.is_null() {
        return;
    }
    let selected = SendMessageW(list, LB_GETCURSEL, 0, 0);
    if selected < 0 {
        return;
    }
    let target = state()
        .lock()
        .unwrap()
        .overflow_items
        .get(selected as usize)
        .cloned();
    let Some(target) = target else {
        return;
    };
    let path = wide(&target.to_string_lossy());
    if ShellExecuteW(
        popup,
        wide("open").as_ptr(),
        path.as_ptr(),
        null(),
        null(),
        SW_SHOWNORMAL,
    ) as isize
        <= 32
    {
        log_error(&format!("overflow open failed: {}", target.display()));
    }
    ShowWindow(popup, SW_HIDE);
}

unsafe extern "system" fn overflow_popup_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => {
            let dpi = state().lock().unwrap().dpi;
            let list = CreateWindowExW(
                WS_EX_CLIENTEDGE,
                wide("LISTBOX").as_ptr(),
                wide("").as_ptr(),
                WS_CHILD
                    | WS_VISIBLE
                    | WS_VSCROLL
                    | LBS_NOTIFY as u32
                    | LBS_HASSTRINGS as u32
                    | LBS_NOINTEGRALHEIGHT as u32,
                6,
                6,
                280,
                360,
                hwnd,
                OVERFLOW_LIST_ID as *mut c_void,
                GetModuleHandleW(null()),
                null(),
            );
            if !list.is_null() {
                SendMessageW(
                    list,
                    0x0030,
                    ui_font(dpi, FONT_SMALL_DIP, FONT_NORMAL) as usize,
                    1,
                );
                let old_proc = SetWindowLongPtrW(
                    list,
                    GWLP_WNDPROC,
                    overflow_list_proc as *const () as usize as isize,
                );
                if old_proc != 0 {
                    let _ = OVERFLOW_LIST_OLD_PROC.set(old_proc);
                }
            }
            0
        }
        WM_SIZE => {
            let list = GetDlgItem(hwnd, OVERFLOW_LIST_ID as i32);
            let mut client: RECT = zeroed();
            GetClientRect(hwnd, &mut client);
            if !list.is_null() {
                MoveWindow(
                    list,
                    6,
                    6,
                    (client.right - 12).max(1),
                    (client.bottom - 12).max(1),
                    1,
                );
            }
            0
        }
        WM_COMMAND if (wp & 0xffff) == OVERFLOW_LIST_ID && ((wp >> 16) & 0xffff) == LBN_DBLCLK => {
            open_selected_overflow(hwnd);
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            let mut s = state().lock().unwrap();
            if s.overflow_popup_hwnd == hwnd {
                s.overflow_popup_hwnd = null_mut();
                s.overflow_list_hwnd = null_mut();
                s.overflow_items.clear();
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe extern "system" fn overflow_list_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    if msg == WM_KEYDOWN {
        let popup = state().lock().unwrap().overflow_popup_hwnd;
        if wp as u16 == VK_ESCAPE {
            if !popup.is_null() {
                ShowWindow(popup, SW_HIDE);
            }
            return 0;
        }
        if wp as u16 == VK_RETURN {
            if !popup.is_null() {
                open_selected_overflow(popup);
            }
            return 0;
        }
    }
    if let Some(old) = OVERFLOW_LIST_OLD_PROC.get().copied() {
        let procedure: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT =
            std::mem::transmute(old);
        CallWindowProcW(Some(procedure), hwnd, msg, wp, lp)
    } else {
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

unsafe fn show_box_window(hwnd: HWND, visible: bool) {
    if hwnd.is_null() {
        return;
    }
    if !visible {
        ShowWindow(hwnd, SW_HIDE);
        return;
    }
    let fade = state().lock().unwrap().config.partition_fade_enabled();
    if !fade {
        ShowWindow(hwnd, SW_SHOWNA);
        return;
    }
    fade_in_box(hwnd);
}

unsafe fn fade_in_box(hwnd: HWND) {
    const STEPS: u8 = 6;
    const STEP_DELAY: Duration = Duration::from_millis(15);
    let old_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, old_style | WS_EX_LAYERED as isize);
    if SetLayeredWindowAttributes(hwnd, 0, 0, LWA_ALPHA) == 0 {
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, old_style);
        ShowWindow(hwnd, SW_SHOWNA);
        return;
    }
    ShowWindow(hwnd, SW_SHOWNA);
    InvalidateRect(hwnd, null(), 0);
    UpdateWindow(hwnd);
    for step in 1..=STEPS {
        let alpha = (u16::from(step) * 255 / u16::from(STEPS)) as u8;
        SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA);
        std::thread::sleep(STEP_DELAY);
    }
    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, old_style);
    InvalidateRect(hwnd, null(), 0);
}

unsafe fn toggle_bar(hwnd: HWND) {
    if hwnd.is_null() {
        return;
    }
    let (registered, width, height, callback, fullscreen_hidden) = {
        let s = state().lock().unwrap();
        (
            s.appbar_registered,
            s.screen_width,
            s.bar_height,
            s.appbar_callback,
            s.fullscreen_hidden,
        )
    };
    // ShowWindow synchronously sends WM_SHOWWINDOW/WM_WINDOWPOSCHANGED
    // into topbar_proc, which locks state first thing; holding the lock
    // across it deadlocks the UI thread (2026-12-17 hide-bar hang).
    // Update state in a scope, drop the guard, then show/hide.
    if registered {
        win32_host::remove_appbar(hwnd, width, height, callback);
        {
            let mut s = state().lock().unwrap();
            s.appbar_registered = false;
            s.layout = DesktopLayout::primary(width, 0, s.work_bottom, s.dpi);
            s.config.set_show_topbar(false);
            if let Err(error) = s.config.save() {
                log_error(&format!("config save after hiding top bar: {error}"));
            }
        }
        ShowWindow(hwnd, SW_HIDE);
    } else if win32_host::register_appbar(hwnd, width, height, callback).is_ok() {
        {
            let mut s = state().lock().unwrap();
            s.appbar_registered = true;
            s.layout = DesktopLayout::primary(width, height, s.work_bottom, s.dpi);
            s.config.set_show_topbar(true);
            if let Err(error) = s.config.save() {
                log_error(&format!("config save after showing top bar: {error}"));
            }
        }
        ShowWindow(
            hwnd,
            if fullscreen_hidden {
                SW_HIDE
            } else {
                SW_SHOWNA
            },
        );
    }
    let _ = ensure_embedded(true);
    {
        let snapshot = current_geometry(hwnd);
        let mut s = state().lock().unwrap();
        if s.appbar_registered {
            s.geometry.note_applied(snapshot, Instant::now());
        } else {
            s.geometry.note_layout(snapshot);
        }
    }
}

unsafe fn toggle_from_bar(hwnd: HWND, x: i32) {
    let (dpi, width, font_base, twelve_hour, date_format, show_seconds) = {
        let s = state().lock().unwrap();
        (
            s.dpi,
            s.screen_width,
            s.config.topbar_font_size(),
            s.config.clock_format() == "12h",
            monitor_bar::DateFormat::parse(&s.config.date_format()),
            s.config.show_seconds(),
        )
    };
    let block = bar_block_at(x, width, dpi, font_base, twelve_hour, date_format, show_seconds);
    if !(2..=5).contains(&block) {
        return;
    }
    let shown = {
        let mut s = state().lock().unwrap();
        let shown = s.boxes.get_mut(&block).map(|b| {
            b.fence.hidden = !b.fence.hidden;
            (b.hwnd, !b.fence.hidden, b.fence.clone())
        });
        shown.map(|(h, visible, f)| {
            s.config
                .update_fence(block, f.sub, &f.title, &f.path, f.hidden, f.locked);
            let _ = s.config.save();
            (h, visible)
        })
    };
    if let Some((h, visible)) = shown {
        if visible {
            // Hidden-at-startup boxes defer their tooltip until first shown.
            sync_box_tooltips(block);
        }
        show_box_window(h, visible);
        if !hwnd.is_null() {
            InvalidateRect(hwnd, null(), 0);
        }
    }
}
unsafe fn bar_menu(hwnd: HWND, x: i32, y: i32) {
    let (dpi, width, root, font_base, twelve_hour, date_format, show_seconds) = {
        let s = state().lock().unwrap();
        (
            s.dpi,
            s.screen_width,
            s.root.clone(),
            s.config.topbar_font_size(),
            s.config.clock_format() == "12h",
            monitor_bar::DateFormat::parse(&s.config.date_format()),
            s.config.show_seconds(),
        )
    };
    let block = bar_block_at(x, width, dpi, font_base, twelve_hour, date_format, show_seconds);
    if block == 0 {
        return;
    }
    let parts = scan_block(&root, block).unwrap_or_default();
    let mut entries = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        let selected = state()
            .lock()
            .unwrap()
            .boxes
            .get(&block)
            .map(|b| b.fence.sub == part.id.sub)
            .unwrap_or(false);
        let label = format!("{}.{} {}", block, part.id.sub, part.title);
        entries.push(MenuEntry::check(1000 + i as u32, label, selected));
    }
    entries.push(MenuEntry::separator());
    entries.push(MenuEntry::item(2000, "锁定/解锁"));
    let mut pt = POINT { x, y };
    if ClientToScreen(hwnd, &mut pt) == 0 {
        return;
    }
    // Themed (dark/light) popup below the partition button.
    let chosen = win32_menu::show_menu(hwnd, &entries, MenuPlacement::BelowPoint(pt))
        .map(|id| id as i32)
        .unwrap_or(0);
    if chosen == 0 {
        return;
    }
    let mut s = state().lock().unwrap();
    let columns = s.layout.columns(block);
    let selected_part = if chosen == 2000 {
        None
    } else {
        parts.get((chosen - 1000) as usize)
    };
    let selected_positions =
        selected_part.map(|part| config_positions_for_sub(&s.config, block, part.id.sub));
    let (f, box_hwnd, switched) = {
        let Some(b) = s.boxes.get_mut(&block) else {
            return;
        };
        if chosen == 2000 {
            b.fence.locked = !b.fence.locked;
        } else if !b.fence.locked {
            let index = (chosen - 1000) as usize;
            let Some(part) = parts.get(index) else {
                return;
            };
            b.fence.sub = part.id.sub;
            b.fence.path = part.path.clone();
            b.fence.title = part.title.clone();
            b.fence.item_positions = selected_positions.unwrap_or_default();
            b.entries = list_workspace_entries(&part.path);
            sort_entries_by_positions(&mut b.entries, &b.fence.item_positions, columns);
        } else {
            return;
        }
        (b.fence.clone(), b.hwnd, chosen != 2000)
    };
    s.config
        .update_fence(block, f.sub, &f.title, &f.path, f.hidden, f.locked);
    if let Err(e) = s.config.save() {
        log_error(&format!("config save: {e}"));
    }
    drop(s);
    if switched && !box_hwnd.is_null() {
        show_box_window(box_hwnd, !f.hidden);
        sync_box_tooltips(block);
        InvalidateRect(box_hwnd, null(), 0);
    }
    InvalidateRect(hwnd, null(), 0);
}

fn build_search_results(
    root: &Path,
    scope: &BTreeMap<String, bool>,
    query: &str,
    use_pinyin: bool,
) -> Vec<SearchResult> {
    if query.trim().is_empty() {
        return Vec::new();
    }
    let mut roots = Vec::<(PathBuf, String, bool)>::new();
    if scope.get("desktop").copied().unwrap_or(true) {
        roots.push((search_desktop_path(), "桌面".into(), false));
        if let Some(public) = std::env::var_os("PUBLIC") {
            roots.push((
                PathBuf::from(public).join("Desktop"),
                "公共桌面".into(),
                false,
            ));
        }
    }
    if scope.get("partitions").copied().unwrap_or(true) {
        for block in 2..=5 {
            for part in scan_block(root, block).unwrap_or_default() {
                roots.push((part.path, format!("分区 {}", part.title), false));
            }
        }
    }
    if scope.get("startMenu").copied().unwrap_or(false) {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            roots.push((
                PathBuf::from(appdata).join(r"Microsoft\Windows\Start Menu\Programs"),
                "用户开始菜单".into(),
                true,
            ));
        }
        if let Some(program_data) = std::env::var_os("PROGRAMDATA") {
            roots.push((
                PathBuf::from(program_data).join(r"Microsoft\Windows\Start Menu\Programs"),
                "公共开始菜单".into(),
                true,
            ));
        }
    }
    let mut results = Vec::new();
    let mut seen = HashSet::new();
    append_search_directory_matches(&roots, query, use_pinyin, &mut seen, &mut results);
    results.sort_by(|left, right| {
        left.rank
            .cmp(&right.rank)
            .then_with(|| {
                left.display
                    .to_lowercase()
                    .cmp(&right.display.to_lowercase())
            })
            .then_with(|| {
                left.path
                    .to_string_lossy()
                    .to_lowercase()
                    .cmp(&right.path.to_string_lossy().to_lowercase())
            })
    });
    results.truncate(256);
    results
}

fn search_path_tail(path: &Path) -> String {
    let Some(parent) = path.parent() else {
        return String::new();
    };
    let current = parent.file_name().unwrap_or_default().to_string_lossy();
    let previous = parent
        .parent()
        .and_then(Path::file_name)
        .unwrap_or_default()
        .to_string_lossy();
    if previous.is_empty() {
        current.into_owned()
    } else {
        format!("{previous}\\{current}")
    }
}

fn search_desktop_path() -> PathBuf {
    let mut path = [0u16; 260];
    let result = unsafe {
        SHGetFolderPathW(
            null_mut(),
            CSIDL_DESKTOPDIRECTORY as i32,
            null_mut(),
            SHGFP_TYPE_CURRENT as u32,
            path.as_mut_ptr(),
        )
    };
    if result >= 0 {
        let length = path
            .iter()
            .position(|character| *character == 0)
            .unwrap_or(path.len());
        if length > 0 {
            return PathBuf::from(String::from_utf16_lossy(&path[..length]));
        }
    }
    desktop_fallback()
}

fn hit_cell(block: u8, x: i32, y: i32) -> Option<laideskla::layout::GridCell> {
    let s = state().lock().unwrap();
    s.layout.hit_test(block, x, y, s.dpi)
}
fn clamp_drop_cell(block: u8, x: i32, y: i32) -> Option<laideskla::layout::GridCell> {
    let s = state().lock().unwrap();
    let columns = s.layout.columns(block);
    let rows = s.layout.visible_rows(block, s.dpi);
    if columns == 0 || rows == 0 {
        return None;
    }
    let column = (x.max(0) / s.layout.cell_width_px).min(columns as i32 - 1) as usize;
    let content_y = (y - s.layout.grid_top_padding_px(s.dpi)).max(0);
    let row = (content_y / s.layout.cell_height_px).min(rows as i32 - 1) as usize;
    Some(laideskla::layout::GridCell { column, row })
}
unsafe fn hit_index(block: u8, _hwnd: HWND, x: i32, y: i32) -> Option<usize> {
    let s = state().lock().unwrap();
    let c = s.layout.hit_test(block, x, y, s.dpi)?;
    let cols = s.layout.columns(block);
    let b = s.boxes.get(&block)?;
    assigned_cells(&b.entries, &b.fence.item_positions, cols)
        .iter()
        .position(|&cell| cell == (c.column, c.row))
}

/// C# IconLayout.Assign: saved valid unique cells first (column in
/// range), remaining entries take the first free cell in order.
fn assigned_cells(
    entries: &[WorkspaceEntry],
    positions: &BTreeMap<String, String>,
    columns: usize,
) -> Vec<(usize, usize)> {
    let columns = columns.max(1);
    let mut cells: Vec<Option<(usize, usize)>> = vec![None; entries.len()];
    let mut occupied: HashSet<(usize, usize)> = HashSet::new();
    for (i, entry) in entries.iter().enumerate() {
        let saved = positions.get(&entry.name).and_then(|raw| {
            let (column, row) = raw.split_once(',')?;
            let column = column.trim().parse::<usize>().ok()?;
            let row = row.trim().parse::<usize>().ok()?;
            (column < columns).then_some((column, row))
        });
        if let Some(cell) = saved {
            if occupied.insert(cell) {
                cells[i] = Some(cell);
            }
        }
    }
    for cell in cells.iter_mut() {
        if cell.is_none() {
            let mut row = 0usize;
            let free = loop {
                match (0..columns).find(|&c| !occupied.contains(&(c, row))) {
                    Some(c) => break (c, row),
                    None => row += 1,
                }
            };
            occupied.insert(free);
            *cell = Some(free);
        }
    }
    cells.into_iter().map(|c| c.unwrap()).collect()
}
unsafe fn selected_path_opt(block: u8) -> Option<(PathBuf, usize)> {
    let s = state().lock().unwrap();
    let b = s.boxes.get(&block)?;
    let i = b.selected?;
    if i >= b.entries.len()
        || !assigned_cells(&b.entries, &b.fence.item_positions, s.layout.columns(block))
            .get(i)
            .is_some_and(|(_, row)| *row < s.layout.visible_rows(block, s.dpi))
    {
        return None;
    }
    Some((b.fence.path.join(&b.entries[i].name), i))
}
fn entry_signature(v: &[WorkspaceEntry]) -> u64 {
    v.iter().fold(1469598103934665603u64, |h, e| {
        h ^ e
            .name
            .bytes()
            .fold(0u64, |x, c| x.wrapping_mul(16777619) ^ c as u64)
    })
}
fn sort_entries_by_positions(
    entries: &mut [WorkspaceEntry],
    positions: &BTreeMap<String, String>,
    columns: usize,
) {
    let position_index = |entry: &WorkspaceEntry| {
        positions.get(&entry.name).and_then(|raw| {
            let (column, row) = raw.split_once(',')?;
            let column = column.trim().parse::<usize>().ok()?;
            let row = row.trim().parse::<usize>().ok()?;
            (column < columns).then(|| row.saturating_mul(columns).saturating_add(column))
        })
    };
    entries.sort_by(
        |left, right| match (position_index(left), position_index(right)) {
            (Some(left), Some(right)) => left.cmp(&right),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        },
    );
}
fn config_positions_for_sub(
    config: &ConfigDocument,
    block: u8,
    sub: u32,
) -> BTreeMap<String, String> {
    let Some(fences) = config
        .as_value()
        .get("fences")
        .and_then(|value| value.as_array())
    else {
        return BTreeMap::new();
    };
    let block_fences = fences
        .iter()
        .filter(|fence| fence.get("block").and_then(|value| value.as_u64()) == Some(block as u64))
        .collect::<Vec<_>>();
    let fence = block_fences
        .iter()
        .copied()
        .find(|fence| fence.get("sub").and_then(|value| value.as_u64()) == Some(sub as u64))
        .or_else(|| (block_fences.len() == 1).then(|| block_fences[0]));
    let Some(fence) = fence else {
        return BTreeMap::new();
    };
    let positions = fence
        .get("subPositions")
        .and_then(|value| value.get(sub.to_string()))
        .and_then(|value| value.as_object())
        .or_else(|| {
            (fence.get("sub").and_then(|value| value.as_u64()) == Some(sub as u64))
                .then(|| {
                    fence
                        .get("itemPositions")
                        .and_then(|value| value.as_object())
                })
                .flatten()
        });
    positions
        .into_iter()
        .flatten()
        .filter_map(|(name, value)| value.as_str().map(|value| (name.clone(), value.to_owned())))
        .collect()
}
fn desktop_fallback() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Desktop")
}
fn work_area_bottom(_width: i32) -> i32 {
    unsafe {
        let mut r: RECT = zeroed();
        let ok = windows_sys::Win32::UI::WindowsAndMessaging::SystemParametersInfoW(
            0x0030,
            0,
            &mut r as *mut _ as *mut c_void,
            0,
        );
        if ok != 0 {
            r.bottom
        } else {
            GetSystemMetrics(windows_sys::Win32::UI::WindowsAndMessaging::SM_CYSCREEN)
        }
    }
}
fn local_clock_input() -> monitor_bar::ClockInput {
    let mut local: WinSystemTime = unsafe { zeroed() };
    unsafe { GetLocalTime(&mut local) };
    monitor_bar::ClockInput {
        year: local.year as u32,
        month: local.month as u32,
        day: local.day as u32,
        weekday: (local.day_of_week % 7) as u8,
        hour: local.hour as u32,
        minute: local.minute as u32,
        second: local.second as u32,
    }
}

fn clock_display(config: &ConfigDocument) -> monitor_bar::ClockDisplay {
    monitor_bar::ClockDisplay {
        visible: config.clock_visible(),
        show_date: config.show_date(),
        show_weekday: config.show_weekday(),
        twelve_hour: config.clock_format() == "12h",
        date_format: monitor_bar::DateFormat::parse(&config.date_format()),
        show_seconds: config.show_seconds(),
    }
}
fn log_timestamp() -> String {
    let mut local: WinSystemTime = unsafe { zeroed() };
    unsafe { GetLocalTime(&mut local) };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        local.year,
        local.month,
        local.day,
        local.hour,
        local.minute,
        local.second,
        local.milliseconds
    )
}
fn log_error(s: &str) {
    let _ = laideskla::logging::append_timestamped(&ui_log_path(), &log_timestamp(), s);
}
#[allow(clippy::too_many_arguments)]
unsafe fn draw_button(
    dc: windows_sys::Win32::Graphics::Gdi::HDC,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    label: &str,
    active: bool,
    dpi: u32,
    size_dip: i32,
    badge: Option<u8>,
) {
    if active {
        fill(
            dc,
            RECT {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            },
            pal().button_active,
        );
    }
    // C# BarButton: Padding 9,3, FontSize 13, SemiBold while visible.
    let weight = if active { FONT_SEMIBOLD } else { FONT_NORMAL };
    let (title, locked) = match label.strip_suffix(" 🔒") {
        Some(title) => (title, true),
        None => (label, false),
    };
    // v2.9.9 (#5240/#5249/#5257): rounded square number badge before the title.
    let text_left = if let Some(number) = badge {
        let badge_size = scale(BAR_BADGE_SIZE_DIP, dpi);
        let badge_left = x + scale(BAR_BADGE_LEFT_DIP, dpi);
        let badge_top = y + (h - badge_size) / 2;
        let badge_rect = RECT {
            left: badge_left,
            top: badge_top,
            right: badge_left + badge_size,
            bottom: badge_top + badge_size,
        };
        draw_bar_badge(dc, badge_rect, number, active, dpi);
        badge_rect.right + scale(BAR_BADGE_GAP_DIP, dpi)
    } else {
        x + scale(9, dpi)
    };
    text(
        dc,
        RECT {
            left: text_left,
            top: y,
            right: x + w,
            bottom: y + h,
        },
        title,
        pal().text_main,
        dpi,
        size_dip,
        weight,
        DT_LEFT,
    );
    if locked {
        // Measure the title, then draw the lock in Segoe UI Symbol
        // (WPF's fallback) instead of the double-width emoji advance.
        let old_font = SelectObject(dc, ui_font(dpi, size_dip, weight) as _);
        let wide_title: Vec<u16> = title.encode_utf16().collect();
        let mut extent: SIZE = zeroed();
        GetTextExtentPoint32W(
            dc,
            wide_title.as_ptr(),
            wide_title.len() as i32,
            &mut extent,
        );
        SelectObject(dc, old_font);
        let lock_x = text_left + extent.cx + scale(4, dpi);
        text_face(
            dc,
            RECT {
                left: lock_x,
                top: y,
                right: lock_x + scale(18, dpi),
                bottom: y + h,
            },
            "🔒",
            pal().text_main,
            dpi,
            size_dip,
            FONT_NORMAL,
            DT_LEFT,
            true,
        );
    }
}

/// Rounded square number badge (`2`/`3`/`4`/`5`) inside a top-bar partition
/// button (v2.9.9, #5257): 15 DIP square with 4 DIP corners, soft accent fill +
/// accent border + accent digit while the partition is shown, low-contrast
/// idle fill + field border + muted digit while hidden. Pure GDI, transparent
/// text background, so both dark and light themes stay clean.
unsafe fn draw_bar_badge(dc: HDC, rect: RECT, number: u8, active: bool, dpi: u32) {
    let (fill_color, border_color, text_color) = if active {
        let soft_fill = if theme::is_dark() {
            0x003C_4E24_u32 // RGB(36, 78, 60) soft green on dark
        } else {
            0x00DB_E9CF_u32 // RGB(207, 233, 219) pale green on light
        };
        (soft_fill, pal().accent, pal().accent)
    } else {
        (pal().button_idle, pal().field_border, pal().text_muted)
    };
    let brush = CreateSolidBrush(fill_color);
    let pen = CreatePen(0, scale(1, dpi).max(1), border_color);
    if !brush.is_null() && !pen.is_null() {
        let old_brush = SelectObject(dc, brush as _);
        let old_pen = SelectObject(dc, pen as _);
        let corner = scale(8, dpi);
        RoundRect(
            dc,
            rect.left,
            rect.top,
            rect.right,
            rect.bottom,
            corner,
            corner,
        );
        SelectObject(dc, old_brush);
        SelectObject(dc, old_pen);
    }
    if !brush.is_null() {
        DeleteObject(brush);
    }
    if !pen.is_null() {
        DeleteObject(pen);
    }
    SetBkMode(dc, TRANSPARENT as i32);
    let digit = number.to_string();
    text(
        dc,
        rect,
        &digit,
        text_color,
        dpi,
        10,
        FONT_SEMIBOLD,
        DT_CENTER,
    );
}
unsafe fn fill(dc: windows_sys::Win32::Graphics::Gdi::HDC, r: RECT, c: u32) {
    let b = CreateSolidBrush(c);
    if !b.is_null() {
        FillRect(dc, &r, b);
        DeleteObject(b);
    }
}
/// Draw single-line text vertically centered in `rect` (WPF
/// VerticalAlignment="Center") with the C#-aligned UI font.
#[allow(clippy::too_many_arguments)]
unsafe fn text(
    dc: HDC,
    rect: RECT,
    s: &str,
    c: u32,
    dpi: u32,
    size_dip: i32,
    weight: i32,
    align: u32,
) {
    text_face(dc, rect, s, c, dpi, size_dip, weight, align, false)
}
#[allow(clippy::too_many_arguments)]
unsafe fn text_face(
    dc: HDC,
    mut rect: RECT,
    s: &str,
    c: u32,
    dpi: u32,
    size_dip: i32,
    weight: i32,
    align: u32,
    symbol: bool,
) {
    // DrawTextW dereferences the string pointer even when the character count
    // is 0, and an empty Rust Vec's `as_ptr()` is a dangling non-null pointer.
    // That crashed inside USER32.dll (0xc000041d) when an owner-drawn combo
    // box without a selection asked for its empty label to be drawn. There is
    // nothing to paint for an empty string; the caller already filled the
    // background.
    if s.is_empty() {
        return;
    }
    // Every self-drawn surface already filled its background; without this the
    // DC defaults to OPAQUE and DrawTextW paints a white block behind the
    // glyphs (the settings nav title/version showed exactly that). Setting it
    // here covers every `text` / `text_face` caller on any paint DC.
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, c);
    let old_font = SelectObject(dc, ui_font_face(dpi, size_dip, weight, symbol) as _);
    // Null-terminated buffer: some USER32 paths still look at the terminator.
    let w: Vec<u16> = s.encode_utf16().chain(Some(0)).collect();
    DrawTextW(
        dc,
        w.as_ptr(),
        (w.len() - 1) as i32,
        &mut rect,
        DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS | align,
    );
    SelectObject(dc, old_font);
}

/// Width of `s` in the UI font; caller must have selected the font.
unsafe fn text_width(dc: HDC, s: &str) -> i32 {
    if s.is_empty() {
        return 0;
    }
    let w: Vec<u16> = s.encode_utf16().chain(Some(0)).collect();
    let mut extent: SIZE = zeroed();
    GetTextExtentPoint32W(dc, w.as_ptr(), (w.len() - 1) as i32, &mut extent);
    extent.cx
}
/// Icon label under a fence-box icon: 12 DIP white, centered, wrapped
/// to at most two lines by measured width (CJK breaks anywhere, like
/// the desktop), second line ellipsized when the name still overflows.
/// DrawText's DT_END_ELLIPSIS does not combine with DT_WORDBREAK, so
/// the break is computed here.
unsafe fn draw_icon_label(dc: HDC, rect: RECT, name: &str, dpi: u32) {
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, pal().box_label);
    let old_font = SelectObject(dc, ui_font(dpi, FONT_SMALL_DIP, FONT_NORMAL) as _);
    let max_width = (rect.right - rect.left).max(1);
    // Word-aware wrap like WPF/desktop: break at spaces first
    // ("VLC media" / "player", not "VLC media pl" / "ayer"); a single
    // word longer than the cell (typical CJK name) breaks by character.
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut overflow = false;
    'words: for word in name.split([' ', '\n']) {
        if word.is_empty() {
            continue;
        }
        let mut rest = word;
        loop {
            let trial = if current.is_empty() {
                rest.to_owned()
            } else {
                format!("{current} {rest}")
            };
            if text_width(dc, &trial) <= max_width {
                current = trial;
                break;
            }
            if !current.is_empty() {
                lines.push(std::mem::take(&mut current));
                if lines.len() == 2 {
                    overflow = true;
                    break 'words;
                }
                continue;
            }
            // Single word wider than the cell: take as many chars as fit.
            let mut taken = String::new();
            for ch in rest.chars() {
                let mut t = taken.clone();
                t.push(ch);
                if !taken.is_empty() && text_width(dc, &t) > max_width {
                    break;
                }
                taken = t;
            }
            let taken_len = taken.len();
            lines.push(taken);
            if lines.len() == 2 {
                overflow = taken_len < rest.len();
                break 'words;
            }
            rest = &rest[taken_len..];
            if rest.is_empty() {
                break;
            }
        }
    }
    if lines.len() < 2 {
        if !current.is_empty() || lines.is_empty() {
            lines.push(current);
        }
    } else if overflow {
        // Overflow beyond two lines: ellipsize the second line.
        let mut second = lines.pop().unwrap_or_default();
        while !second.is_empty() && text_width(dc, &format!("{second}…")) > max_width {
            second.pop();
        }
        lines.push(format!("{second}…"));
    }
    // Keep wrapped icon labels compact like Explorer; 17 DIP left an obvious
    // blank band between the two 12-DIP text lines.
    let line_height = scale(14, dpi);
    for (i, line) in lines.iter().enumerate() {
        let mut line_rect = RECT {
            left: rect.left,
            top: rect.top + i as i32 * line_height,
            right: rect.right,
            bottom: rect.top + (i as i32 + 1) * line_height,
        };
        if line.is_empty() {
            continue;
        }
        let w: Vec<u16> = line.encode_utf16().chain(Some(0)).collect();
        DrawTextW(
            dc,
            w.as_ptr(),
            (w.len() - 1) as i32,
            &mut line_rect,
            DT_SINGLELINE | DT_CENTER | DT_NOPREFIX,
        );
    }
    SelectObject(dc, old_font);
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn scale(v: i32, dpi: u32) -> i32 {
    laideskla::settings_layout::scale_dip(v, dpi)
}
unsafe fn null_mut_hwnd() -> HWND {
    null_mut::<c_void>() as HWND
}

const SETTINGS_NAV_BASE: usize = 1000;
const SETTINGS_PAGE_BASE: usize = 2000;
const SETTINGS_PAGE_GENERAL: usize = 0;
const SETTINGS_PAGE_UI: usize = 1;
const SETTINGS_PAGE_PARTITIONS: usize = 2;
const SETTINGS_PAGE_TOPBAR: usize = 3;
const SETTINGS_PAGE_SEARCH: usize = 4;
const SETTINGS_PAGE_BACKUP: usize = 5;
const SETTINGS_PAGE_ABOUT: usize = 6;
const SETTINGS_PAGE_COUNT: usize = laideskla::settings_layout::PAGE_COUNT;
const SETTINGS_CONTROL_LIMIT: usize = 2200;
const BS_OWNERDRAW_STYLE: u32 = 0x000b;
const CBS_DROPDOWNLIST_STYLE: u32 = 0x0003;
const CB_ADDSTRING: u32 = 0x0143;
const CB_GETCURSEL: u32 = 0x0147;
const CB_GETITEMDATA: u32 = 0x0150;
const CB_SETITEMDATA: u32 = 0x0151;
const CB_SETCURSEL: u32 = 0x014e;
const MB_DEFBUTTON2: u32 = 0x0100;
const IDYES: i32 = 6;
const BN_CLICKED: usize = 0;
const CBN_SELCHANGE: usize = 1;
const EN_KILLFOCUS: usize = 0x0200;
const ODS_SELECTED: u32 = 0x0001;
const ODS_COMBOBOXEDIT: u32 = 0x1000;
const ODT_BUTTON: u32 = 4;
const ODT_COMBOBOX: u32 = 3;
const CB_GETLBTEXT: u32 = 0x0148;
const CB_SETITEMHEIGHT: u32 = 0x0153;
const CBS_OWNERDRAWFIXED_STYLE: u32 = 0x0010;
const CBS_HASSTRINGS_STYLE: u32 = 0x0200;
// Settings palette comes from the same active palette as the bar/boxes; the
// field background is slightly darker (dark) / white (light) so inputs read
// as fields rather than labels.
// Settings font sizes now follow the configurable `settingsFontSize` (12–16
// DIP, default 13) via `settings_layout::font_size_for`; the title/subtitle/
// section/hint sizes are derived from it there.

fn settings_body_font() -> i32 {
    settings_state().config.settings_font_size()
}

#[link(name = "uxtheme")]
unsafe extern "system" {
    fn SetWindowTheme(hwnd: HWND, sub_app_name: *const u16, sub_id_list: *const u16) -> i32;
}

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmSetWindowAttribute(hwnd: HWND, attribute: u32, value: *const c_void, size: u32) -> i32;
}

/// Dark/light title bar and caption for the settings window, matching the
/// active theme (v2.9.3). Both attributes are best-effort: older Windows
/// versions simply ignore them.
unsafe fn apply_settings_dark_frame(hwnd: HWND) {
    let enabled: i32 = if theme::is_dark() { 1 } else { 0 };
    for attribute in [20u32, 19u32] {
        let _ = DwmSetWindowAttribute(
            hwnd,
            attribute,
            &enabled as *const i32 as *const c_void,
            std::mem::size_of::<i32>() as u32,
        );
    }
    let caption: u32 = pal().bar_bg;
    let _ = DwmSetWindowAttribute(
        hwnd,
        35, // DWMWA_CAPTION_COLOR (Windows 11)
        &caption as *const u32 as *const c_void,
        std::mem::size_of::<u32>() as u32,
    );
}

/// Switch the active palette and repaint everything immediately: top bar,
/// desktop boxes, settings window (title bar + rebuilt controls) and any open
/// popup. Called from the theme combo and from WM_SETTINGCHANGE in system mode.
unsafe fn apply_theme_runtime(dark: bool) {
    theme::set_dark(dark);
    theme::apply_preferred_app_mode(dark);
    let settings_hwnd = settings_state().settings_hwnd;
    if !settings_hwnd.is_null() && IsWindow(settings_hwnd) != 0 {
        apply_settings_dark_frame(settings_hwnd);
        // Update existing controls in place instead of destroying/rebuilding
        // them: this runs inside the theme combo's own CBN_SELCHANGE handler,
        // where destroying the notifying control would be unsafe.
        retheme_settings_controls(settings_hwnd);
        InvalidateRect(settings_hwnd, null(), 1);
    }
    let (bar, edit, popup, traffic, gpu, disk) = {
        let s = state().lock().unwrap();
        (
            s.bar_hwnd,
            s.search_hwnd,
            s.search_popup_hwnd,
            s.traffic_popup_hwnd,
            s.gpu_popup_hwnd,
            s.disk_popup_hwnd,
        )
    };
    if !bar.is_null() {
        InvalidateRect(bar, null(), 1);
    }
    if !edit.is_null() {
        let theme_name = if theme::is_dark() {
            "DarkMode_Explorer"
        } else {
            "Explorer"
        };
        SetWindowTheme(edit, wide(theme_name).as_ptr(), null());
        InvalidateRect(edit, null(), 1);
    }
    if !popup.is_null() {
        InvalidateRect(popup, null(), 1);
    }
    if !traffic.is_null() && IsWindow(traffic) != 0 {
        InvalidateRect(traffic, null(), 1);
    }
    if !gpu.is_null() && IsWindow(gpu) != 0 {
        InvalidateRect(gpu, null(), 1);
    }
    if !disk.is_null() && IsWindow(disk) != 0 {
        InvalidateRect(disk, null(), 1);
    }
    invalidate_boxes();
    log_error(&format!(
        "theme: applied {}",
        if dark { "dark" } else { "light" }
    ));
}

/// Re-apply the dark/light window theme to existing settings child controls
/// and repaint them so owner-drawn buttons, edits and combo boxes follow a
/// live theme change without being recreated.
unsafe fn retheme_settings_controls(hwnd: HWND) {
    let dark = theme::is_dark();
    for id in SETTINGS_NAV_BASE..SETTINGS_CONTROL_LIMIT {
        let control = GetDlgItem(hwnd, id as i32);
        if control.is_null() {
            continue;
        }
        let mut class_name = [0u16; 32];
        let length = GetClassNameW(control, class_name.as_mut_ptr(), class_name.len() as i32).max(0)
            as usize;
        let class = String::from_utf16_lossy(&class_name[..length]);
        let theme_name = match class.as_str() {
            "Edit" => Some(if dark {
                "DarkMode_Explorer"
            } else {
                "Explorer"
            }),
            "ComboBox" => Some(if dark { "DarkMode_CFD" } else { "Explorer" }),
            _ => None,
        };
        if let Some(theme_name) = theme_name {
            SetWindowTheme(control, wide(theme_name).as_ptr(), null());
        }
        InvalidateRect(control, null(), 1);
    }
}

/// In `system` mode, follow a Windows personalisation change broadcast via
/// WM_SETTINGCHANGE. Other modes ignore the broadcast.
unsafe fn refresh_system_theme_if_needed() {
    let mode = state().lock().unwrap().config.theme_mode();
    if mode != laideskla::config::THEME_MODE_SYSTEM {
        return;
    }
    let dark = laideskla::config::resolved_dark_theme(&mode, win32_system::system_prefers_dark());
    if dark != theme::is_dark() {
        apply_theme_runtime(dark);
    }
}

/// Diagnostics prefix for every settings-window log line, so the UI log can
/// be filtered for the settings open / rebuild / draw path.
fn settings_log(message: &str) {
    log_error(&format!("settings: {message}"));
    // Test builds also write straight to the inherited stderr so a crash in a
    // window callback still leaves the last handled message in CI output.
    #[cfg(test)]
    {
        use std::io::Write;
        let _ = writeln!(std::io::stderr(), "[settings-log] {message}");
    }
}

/// Locks a UI-helper mutex without panicking on poisoning: these mutexes only
/// guard a brush cache and checkbox bits, and a window procedure must never
/// abort the process because a cached map was poisoned.
fn settings_lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Locks `state()` from the settings window procedure path without panicking.
fn settings_state() -> std::sync::MutexGuard<'static, AppState> {
    state()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn panic_payload_text(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(text) = payload.downcast_ref::<&'static str>() {
        (*text).to_owned()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "non-string panic payload".to_owned()
    }
}

static SETTINGS_BRUSHES: OnceLock<Mutex<HashMap<u32, usize>>> = OnceLock::new();
// Owner-drawn buttons have no check state of their own (BS_OWNERDRAW cannot be
// combined with BS_AUTOCHECKBOX), so the setting's checkbox state lives here,
// keyed by control id, and is reseeded whenever a page is rebuilt.
static SETTINGS_CHECKS: OnceLock<Mutex<HashMap<usize, bool>>> = OnceLock::new();

fn settings_check_state(id: usize) -> bool {
    settings_lock(SETTINGS_CHECKS.get_or_init(|| Mutex::new(HashMap::new())))
        .get(&id)
        .copied()
        .unwrap_or(false)
}

fn settings_set_check_state(id: usize, checked: bool) {
    settings_lock(SETTINGS_CHECKS.get_or_init(|| Mutex::new(HashMap::new()))).insert(id, checked);
}

unsafe fn settings_brush(color: u32) -> HBRUSH {
    let brushes = SETTINGS_BRUSHES.get_or_init(|| Mutex::new(HashMap::new()));
    let mut brushes = settings_lock(brushes);
    let brush = brushes
        .entry(color)
        .or_insert_with(|| CreateSolidBrush(color) as usize);
    *brush as HBRUSH
}

unsafe fn clear_child_controls(hwnd: HWND, first: usize, limit: usize) {
    for id in first..limit {
        let control = GetDlgItem(hwnd, id as i32);
        if !control.is_null() {
            DestroyWindow(control);
        }
    }
}

fn dip_rect(x: i32, y: i32, w: i32, h: i32, dpi: u32) -> RECT {
    RECT {
        left: scale(x, dpi),
        top: scale(y, dpi),
        right: scale(x + w, dpi),
        bottom: scale(y + h, dpi),
    }
}

/// Layout rectangle for one control. A missing slot is logged and skipped
/// instead of panicking: a panic inside a window callback aborts the whole
/// process (STATUS_FATAL_USER_CALLBACK_EXCEPTION / 0xc000041d).
fn setting_slot_rect(page: usize, id: usize) -> Option<(i32, i32, i32, i32)> {
    let slot = laideskla::settings_layout::slot(page, id);
    if slot.is_none() {
        log_error(&format!(
            "settings: layout slot {id} missing on page {page}; control skipped"
        ));
    }
    slot.map(|slot| slot.rect())
}

/// Checkbox ids on any page; with owner-drawn checkboxes the button no longer
/// flips its own state, so `WM_COMMAND` toggles it before the handler reads it.
fn settings_is_check(id: usize) -> bool {
    (0..laideskla::settings_layout::PAGE_COUNT).any(|page| {
        laideskla::settings_layout::slot(page, id)
            .is_some_and(|slot| slot.kind == laideskla::settings_layout::SlotKind::Check)
    })
}

/// v2.9.9 (#5196): one two-segment language capsule per monitored item.
/// `(config item, English label, Chinese label)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CapsuleSpec {
    item: &'static str,
    en: &'static str,
    zh: &'static str,
}

fn settings_capsule_spec(id: usize) -> Option<CapsuleSpec> {
    let spec = |item, en, zh| { Some(CapsuleSpec { item, en, zh }) };
    match id {
        settings_layout::CAPSULE_CPU => spec("cpu", "CPU", "CPU"),
        settings_layout::CAPSULE_DISK => spec("disk", "DISK", "硬盘"),
        settings_layout::CAPSULE_GPU => spec("gpu", "GPU", "显卡"),
        settings_layout::CAPSULE_MEM => spec("mem", "MEM", "内存"),
        _ => None,
    }
}

/// Resolve a capsule half control id: the slot id is the left (English) half,
/// `id + CAPSULE_RIGHT_OFFSET` is the right (Chinese) half. Returns the spec,
/// the language code and whether this is the right half.
fn settings_capsule_half(id: usize) -> Option<(CapsuleSpec, &'static str, bool)> {
    if let Some(spec) = settings_capsule_spec(id) {
        return Some((spec, "en", false));
    }
    if id > settings_layout::CAPSULE_RIGHT_OFFSET {
        let base = id - settings_layout::CAPSULE_RIGHT_OFFSET;
        if let Some(spec) = settings_capsule_spec(base) {
            return Some((spec, "zh", true));
        }
    }
    None
}

fn settings_is_capsule(id: usize) -> bool {
    settings_capsule_half(id).is_some()
}

/// True when the capsule half `id` matches the item's saved label language.
fn settings_capsule_selected(id: usize) -> bool {
    let Some((spec, lang, _)) = settings_capsule_half(id) else {
        return false;
    };
    settings_state().config.monitor_item_label_lang(spec.item) == lang
}

/// Text role by control id: title, subtitle, section, hint or body.
/// Sizes derive from the user's `settingsFontSize` setting.
fn settings_text_style(id: usize) -> (u32, i32, i32) {
    let body = settings_body_font();
    let size = settings_layout::font_size_for(id, body);
    if id == 2000 {
        (pal().text_main, size, FONT_SEMIBOLD)
    } else if id == 2001 || settings_layout::HINT_IDS.contains(&id) {
        (pal().text_muted, size, FONT_NORMAL)
    } else if settings_layout::is_section_id(id) {
        (pal().accent, size, FONT_SEMIBOLD)
    } else {
        (pal().text_main, size, FONT_NORMAL)
    }
}

unsafe fn settings_dpi(hwnd: HWND) -> u32 {
    let dpi = if hwnd.is_null() {
        settings_state().dpi
    } else {
        GetDpiForWindow(hwnd)
    };
    dpi.max(96)
}

unsafe fn show_settings(_owner: HWND) {
    let existing = settings_state().settings_hwnd;
    if !existing.is_null() {
        settings_log(&format!(
            "show_settings reuse hwnd=0x{:x}",
            existing as usize
        ));
        ShowWindow(existing, SW_SHOWNORMAL);
        SetForegroundWindow(existing);
        return;
    }
    let instance = GetModuleHandleW(null());
    let dpi = settings_state().dpi;
    let width = scale(laideskla::settings_layout::WINDOW_WIDTH, dpi);
    let height = scale(laideskla::settings_layout::WINDOW_HEIGHT, dpi);
    settings_log(&format!(
        "show_settings create dpi={dpi} size={width}x{height}"
    ));
    let hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW,
        wide(CLASS_SETTINGS).as_ptr(),
        wide("LaiDeskLa 设置").as_ptr(),
        WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
        100,
        100,
        width,
        height,
        null_mut_hwnd(),
        null_mut(),
        instance,
        null(),
    );
    if hwnd.is_null() {
        log_error(&format!(
            "settings: CreateWindowExW failed: {}",
            std::io::Error::last_os_error()
        ));
        return;
    }
    settings_log(&format!("show_settings created hwnd=0x{:x}", hwnd as usize));
    settings_state().settings_hwnd = hwnd;
    ShowWindow(hwnd, SW_SHOWNORMAL);
    settings_log("show_settings ShowWindow returned");
    SetForegroundWindow(hwnd);
    settings_log("show_settings done");
}

/// Runs one settings message, logging the message that was being handled when
/// anything goes wrong. Called through `settings_proc`'s `catch_unwind` guard.
unsafe fn settings_proc_dispatch(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            settings_log(&format!("WM_CREATE enter hwnd=0x{:x}", hwnd as usize));
            apply_settings_dark_frame(hwnd);
            settings_log("WM_CREATE dark frame applied");
            build_settings_nav(hwnd);
            settings_log("WM_CREATE nav built");
            rebuild_settings_page(hwnd, SETTINGS_PAGE_GENERAL);
            settings_log("WM_CREATE general page built");
            0
        }
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            settings_log("WM_PAINT begin");
            paint_settings_window(hwnd);
            settings_log("WM_PAINT end");
            0
        }
        WM_CTLCOLORSTATIC => {
            let dc = wp as HDC;
            let id = GetDlgCtrlID(lp as HWND) as usize;
            settings_log(&format!("WM_CTLCOLORSTATIC ctl id={id}"));
            let (color, _, _) = settings_text_style(id);
            SetTextColor(dc, color);
            SetBkColor(dc, pal().bar_bg);
            settings_brush(pal().bar_bg) as LRESULT
        }
        WM_CTLCOLORBTN => {
            let dc = wp as HDC;
            settings_log(&format!(
                "WM_CTLCOLORBTN ctl id={}",
                GetDlgCtrlID(lp as HWND)
            ));
            SetTextColor(dc, pal().text_main);
            SetBkColor(dc, pal().bar_bg);
            settings_brush(pal().bar_bg) as LRESULT
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            let dc = wp as HDC;
            settings_log(&format!(
                "WM_CTLCOLOREDIT/LISTBOX msg=0x{msg:04x} id={}",
                GetDlgCtrlID(lp as HWND)
            ));
            SetTextColor(dc, pal().text_main);
            SetBkColor(dc, pal().field_bg);
            settings_brush(pal().field_bg) as LRESULT
        }
        WM_DRAWITEM => {
            if lp == 0 {
                log_error("settings: WM_DRAWITEM with null DRAWITEMSTRUCT pointer");
                return 0;
            }
            let item = &*(lp as *const windows_sys::Win32::UI::Controls::DRAWITEMSTRUCT);
            settings_log(&format!(
                "WM_DRAWITEM ctltype={} ctlid={} itemid={} state=0x{:x} hwndItem=0x{:x}",
                item.CtlType, item.CtlID, item.itemID, item.itemState, item.hwndItem as usize
            ));
            // Only our owner-drawn buttons/checks; leave anything else
            // (a themed combo's items, for example) to the default handling.
            if item.CtlType == ODT_BUTTON {
                draw_settings_item(hwnd, item);
                1
            } else if item.CtlType == ODT_COMBOBOX {
                draw_settings_combo_item(hwnd, item);
                1
            } else {
                0
            }
        }
        WM_COMMAND => {
            let id = wp & 0xffff;
            let notify = (wp >> 16) & 0xffff;
            settings_log(&format!("WM_COMMAND id={id} notify=0x{notify:04x}"));
            if (SETTINGS_NAV_BASE..SETTINGS_NAV_BASE + SETTINGS_PAGE_COUNT).contains(&id) {
                let page = id - SETTINGS_NAV_BASE;
                rebuild_settings_page(hwnd, page);
                return 0;
            }
            if notify == BN_CLICKED && settings_is_check(id) {
                // BS_OWNERDRAW cannot be combined with BS_AUTOCHECKBOX, so
                // the click toggles the visual state here and the page
                // handler below reads the new value.
                settings_toggle_check(hwnd, id);
            }
            settings_command(hwnd, id, notify, lp);
            0
        }
        WM_DPICHANGED_MESSAGE => {
            settings_log(&format!("WM_DPICHANGED new-dpi={}", wp & 0xffff));
            let suggested = lp as *const RECT;
            if !suggested.is_null() {
                let rect = *suggested;
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    0x0004 | 0x0010, // SWP_NOZORDER | SWP_NOACTIVATE
                );
            }
            // Rebuild at the new DPI so the 150 % layout is recomputed rather
            // than stretched.
            clear_child_controls(
                hwnd,
                SETTINGS_NAV_BASE,
                SETTINGS_NAV_BASE + SETTINGS_PAGE_COUNT,
            );
            build_settings_nav(hwnd);
            rebuild_settings_page(hwnd, SETTINGS_PAGE.load(Ordering::Relaxed));
            InvalidateRect(hwnd, null(), 1);
            0
        }
        WM_CLOSE => {
            settings_log("WM_CLOSE");
            ShowWindow(hwnd, SW_HIDE);
            0
        }
        WM_DESTROY => {
            settings_log("WM_DESTROY");
            let mut s = settings_state();
            if s.settings_hwnd == hwnd {
                s.settings_hwnd = null_mut();
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe extern "system" fn settings_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // A panic must never unwind through the USER32 window-procedure callback:
    // Windows turns that into STATUS_FATAL_USER_CALLBACK_EXCEPTION
    // (0xc000041d) and kills the process. Catch it, log the message/control it
    // happened in, and let the window live on.
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        settings_proc_dispatch(hwnd, msg, wp, lp)
    })) {
        Ok(result) => result,
        Err(payload) => {
            log_error(&format!(
                "settings: panic while handling message 0x{msg:04x} wp=0x{wp:x} lp=0x{lp:x}: {}",
                panic_payload_text(payload.as_ref())
            ));
            0
        }
    }
}

unsafe fn paint_settings_window(hwnd: HWND) {
    let mut paint: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(hwnd, &mut paint);
    let mut client: RECT = zeroed();
    GetClientRect(hwnd, &mut client);
    let dpi = settings_dpi(hwnd);
    let body = settings_body_font();
    fill(dc, client, pal().bar_bg);
    // Transparent text background on the paint DC (default is OPAQUE white),
    // so the nav title and version footer sit directly on the nav fill.
    SetBkMode(dc, TRANSPARENT as i32);
    let nav_right = scale(laideskla::settings_layout::NAV_WIDTH, dpi);
    fill(
        dc,
        RECT {
            left: 0,
            top: 0,
            right: nav_right,
            bottom: client.bottom,
        },
        pal().nav_bg,
    );
    fill(
        dc,
        RECT {
            left: nav_right,
            top: 0,
            right: nav_right + scale(1, dpi).max(1),
            bottom: client.bottom,
        },
        pal().bar_border,
    );
    // Nav title and the version footer.
    let title_rect = dip_rect(24, 22, 150, 34, dpi);
    text(
        dc,
        title_rect,
        "设置",
        pal().text_main,
        dpi,
        (body + 4).min(22),
        FONT_SEMIBOLD,
        DT_LEFT,
    );
    let version_rect = dip_rect(
        24,
        laideskla::settings_layout::CONTENT_BOTTOM_LIMIT - 30,
        150,
        22,
        dpi,
    );
    text(
        dc,
        version_rect,
        VERSION_LABEL,
        pal().text_muted,
        dpi,
        (body - 2).max(9),
        FONT_NORMAL,
        DT_LEFT,
    );
    // Header rule under the page title/subtitle.
    let rule_y = scale(laideskla::settings_layout::HEADER_RULE_Y, dpi);
    fill(
        dc,
        RECT {
            left: scale(laideskla::settings_layout::CONTENT_LEFT, dpi),
            top: rule_y,
            right: client.right - scale(20, dpi),
            bottom: rule_y + scale(1, dpi).max(1),
        },
        pal().bar_border,
    );
    EndPaint(hwnd, &paint);
}

unsafe fn build_settings_nav(hwnd: HWND) {
    settings_log("build_settings_nav begin");
    let body = settings_body_font();
    for (index, label) in ["通用", "界面", "分区", "状态栏", "搜索", "备份", "关于"]
        .iter()
        .enumerate()
    {
        let (x, y, w, h) = laideskla::settings_layout::nav_button_rect(index);
        create_setting_control(
            hwnd,
            "BUTTON",
            label,
            SETTINGS_NAV_BASE + index,
            (x, y, w, h),
            BS_OWNERDRAW_STYLE,
            body,
            FONT_NORMAL,
        );
    }
    settings_log("build_settings_nav end");
}

unsafe fn rebuild_settings_page(hwnd: HWND, page: usize) {
    let page = page.min(SETTINGS_PAGE_ABOUT);
    settings_log(&format!("rebuild_settings_page page={page} begin"));
    clear_child_controls(hwnd, SETTINGS_PAGE_BASE, SETTINGS_CONTROL_LIMIT);
    SETTINGS_PAGE.store(page, Ordering::Relaxed);
    match page {
        SETTINGS_PAGE_GENERAL => build_general_page(hwnd),
        SETTINGS_PAGE_UI => build_ui_page(hwnd),
        SETTINGS_PAGE_PARTITIONS => build_partitions_page(hwnd),
        SETTINGS_PAGE_TOPBAR => build_topbar_page(hwnd),
        SETTINGS_PAGE_SEARCH => build_search_page(hwnd),
        SETTINGS_PAGE_BACKUP => build_backup_page(hwnd),
        _ => build_about_page(hwnd),
    }
    // The navigation highlights the current page.
    for index in 0..SETTINGS_PAGE_COUNT {
        let button = GetDlgItem(hwnd, (SETTINGS_NAV_BASE + index) as i32);
        if !button.is_null() {
            InvalidateRect(button, null(), 1);
        }
    }
    InvalidateRect(hwnd, null(), 1);
    settings_log(&format!("rebuild_settings_page page={page} end"));
}

#[allow(clippy::too_many_arguments)]
unsafe fn create_setting_control(
    parent: HWND,
    class: &str,
    label: &str,
    id: usize,
    rect: (i32, i32, i32, i32),
    style: u32,
    size_dip: i32,
    weight: i32,
) -> HWND {
    let (x, y, width, height) = rect;
    let dpi = settings_dpi(parent);
    let instance = GetModuleHandleW(null());
    let control = CreateWindowExW(
        0,
        wide(class).as_ptr(),
        wide(label).as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | style,
        scale(x, dpi),
        scale(y, dpi),
        scale(width, dpi),
        scale(height, dpi),
        parent,
        id as *mut c_void,
        instance,
        null(),
    );
    if control.is_null() {
        log_error(&format!(
            "settings: create control class={class} id={id} rect=({x},{y},{width},{height}) FAILED: {}",
            std::io::Error::last_os_error()
        ));
    } else {
        settings_log(&format!(
            "create control class={class} id={id} hwnd=0x{:x} dpi={dpi} rect=({},{},{},{})",
            control as usize,
            scale(x, dpi),
            scale(y, dpi),
            scale(width, dpi),
            scale(height, dpi)
        ));
        SendMessageW(control, 0x0030, ui_font(dpi, size_dip, weight) as usize, 1);
    }
    control
}

unsafe fn setting_label(hwnd: HWND, page: usize, id: usize, label: &str) {
    let Some(rect) = setting_slot_rect(page, id) else {
        return;
    };
    let (_, size, weight) = settings_text_style(id);
    create_setting_control(hwnd, "STATIC", label, id, rect, 0, size, weight);
}

unsafe fn setting_section(hwnd: HWND, page: usize, id: usize, label: &str) {
    setting_label(hwnd, page, id, label);
}

unsafe fn setting_button(hwnd: HWND, page: usize, id: usize, label: &str) {
    let Some(rect) = setting_slot_rect(page, id) else {
        return;
    };
    let body = settings_body_font();
    create_setting_control(
        hwnd,
        "BUTTON",
        label,
        id,
        rect,
        BS_OWNERDRAW_STYLE,
        body,
        FONT_NORMAL,
    );
}

unsafe fn setting_check(hwnd: HWND, page: usize, id: usize, label: &str, checked: bool) {
    let Some(rect) = setting_slot_rect(page, id) else {
        return;
    };
    settings_set_check_state(id, checked);
    let body = settings_body_font();
    create_setting_control(
        hwnd,
        "BUTTON",
        label,
        id,
        rect,
        BS_OWNERDRAW_STYLE,
        body,
        FONT_NORMAL,
    );
}

/// Owner-drawn two-segment language capsule (v2.9.9, #5196): the layout slot
/// spans both 60 DIP halves; the left button (slot id) shows the English label
/// and the right button (`id + CAPSULE_RIGHT_OFFSET`) shows the Chinese label.
unsafe fn setting_capsule(hwnd: HWND, page: usize, id: usize) {
    let Some(slot) = laideskla::settings_layout::slot(page, id) else {
        log_error(&format!(
            "settings: layout slot {id} missing on page {page}; capsule skipped"
        ));
        return;
    };
    let Some(spec) = settings_capsule_spec(id) else {
        return;
    };
    let body = settings_body_font();
    let half_w = slot.w / 2;
    create_setting_control(
        hwnd,
        "BUTTON",
        spec.en,
        id,
        (slot.x, slot.y, half_w, slot.h),
        BS_OWNERDRAW_STYLE,
        body,
        FONT_NORMAL,
    );
    create_setting_control(
        hwnd,
        "BUTTON",
        spec.zh,
        id + settings_layout::CAPSULE_RIGHT_OFFSET,
        (slot.x + half_w, slot.y, slot.w - half_w, slot.h),
        BS_OWNERDRAW_STYLE,
        body,
        FONT_NORMAL,
    );
}

unsafe fn setting_edit(hwnd: HWND, page: usize, id: usize, value: &str) {
    let Some(rect) = setting_slot_rect(page, id) else {
        return;
    };
    let body = settings_body_font();
    let control = create_setting_control(
        hwnd,
        "EDIT",
        value,
        id,
        rect,
        ES_AUTOHSCROLL as u32 | 0x0080_0000, // WS_BORDER
        body,
        FONT_NORMAL,
    );
    if !control.is_null() {
        let theme_name = if theme::is_dark() {
            "DarkMode_Explorer"
        } else {
            "Explorer"
        };
        SetWindowTheme(control, wide(theme_name).as_ptr(), null());
    }
}

unsafe fn setting_combo(hwnd: HWND, page: usize, id: usize) -> Option<HWND> {
    let slot = laideskla::settings_layout::slot(page, id);
    if slot.is_none() {
        log_error(&format!(
            "settings: layout slot {id} missing on page {page}; combo skipped"
        ));
    }
    let slot = slot?;
    let body = settings_body_font();
    let control = create_setting_control(
        hwnd,
        "COMBOBOX",
        "",
        id,
        (slot.x, slot.y, slot.w, slot.list_h),
        CBS_DROPDOWNLIST_STYLE | CBS_OWNERDRAWFIXED_STYLE | CBS_HASSTRINGS_STYLE | 0x0020_0000, // WS_VSCROLL
        body,
        FONT_NORMAL,
    );
    if !control.is_null() {
        // Owner-drawn items keep the closed box and the list dark even
        // without a visual-styles manifest; the item height follows the
        // configured body font (26 DIP at 13 DIP, up to 29 DIP at 16 DIP) so
        // the closed box stays inside the 30 DIP field row at every DPI.
        let dpi = settings_dpi(hwnd);
        let item_height = scale((body + 13).clamp(24, 30), dpi) as isize;
        SendMessageW(control, CB_SETITEMHEIGHT, 0, item_height);
        SendMessageW(control, CB_SETITEMHEIGHT, usize::MAX, item_height);
        let theme_name = if theme::is_dark() {
            "DarkMode_CFD"
        } else {
            "Explorer"
        };
        SetWindowTheme(control, wide(theme_name).as_ptr(), null());
    }
    Some(control)
}

unsafe fn settings_toggle_check(hwnd: HWND, id: usize) {
    let control = GetDlgItem(hwnd, id as i32);
    if control.is_null() {
        return;
    }
    settings_set_check_state(id, !settings_check_state(id));
    InvalidateRect(control, null(), 1);
}

/// Owner-drawn combo: the closed selection area and every list row are painted
/// with the settings palette. The system still draws the drop-down arrow.
unsafe fn draw_settings_combo_item(
    hwnd: HWND,
    item: &windows_sys::Win32::UI::Controls::DRAWITEMSTRUCT,
) {
    let dpi = settings_dpi(hwnd);
    let dc = item.hDC;
    let rect = item.rcItem;
    if rect.right <= rect.left || rect.bottom <= rect.top {
        return;
    }
    let control = item.hwndItem;
    if control.is_null() {
        return;
    }
    // For a CBS_DROPDOWNLIST owner-drawn combo the system sends itemID = -1
    // (u32::MAX) while drawing the closed selection field. CB_GETLBTEXT only
    // takes a real zero-based index, so map -1 to the current selection; an
    // empty or missing selection simply draws no label.
    let mut index = item.itemID;
    if index == u32::MAX {
        let current = SendMessageW(control, CB_GETCURSEL, 0, 0);
        index = if current < 0 {
            u32::MAX
        } else {
            current as u32
        };
    }
    let mut buffer = vec![0u16; 512];
    let length = if index == u32::MAX {
        0isize
    } else {
        SendMessageW(
            control,
            CB_GETLBTEXT,
            index as usize,
            buffer.as_mut_ptr() as LPARAM,
        )
    };
    // CB_GETLBTEXT returns the number of characters copied (no terminator) or
    // CB_ERR (-1); clamp defensively so no return value can index past the
    // buffer.
    let max_chars = buffer.len().saturating_sub(1);
    let length = length.clamp(0, max_chars as isize) as usize;
    let label = String::from_utf16_lossy(&buffer[..length]);
    let selected = item.itemState & ODS_SELECTED != 0;
    let editing = item.itemState & ODS_COMBOBOXEDIT != 0;
    fill(
        dc,
        rect,
        if selected && !editing {
            pal().button_active
        } else {
            pal().field_bg
        },
    );
    let mut text_rect = rect;
    text_rect.left += scale(6, dpi);
    text_rect.right -= scale(4, dpi);
    SetBkMode(dc, TRANSPARENT as i32);
    // `text` returns early for an empty label: DrawTextW must not see the
    // dangling pointer of an empty buffer (that crashed in USER32.dll).
    text(
        dc,
        text_rect,
        &label,
        if selected && !editing {
            pal().accent
        } else {
            pal().text_main
        },
        dpi,
        settings_body_font(),
        FONT_NORMAL,
        DT_LEFT,
    );
}

unsafe fn settings_control_text(control: HWND) -> String {
    let length = GetWindowTextLengthW(control).max(0) as usize;
    if length == 0 {
        return String::new();
    }
    let mut buffer = vec![0u16; length + 1];
    let copied = GetWindowTextW(control, buffer.as_mut_ptr(), buffer.len() as i32).max(0) as usize;
    String::from_utf16_lossy(&buffer[..copied])
}

unsafe fn draw_settings_item(hwnd: HWND, item: &windows_sys::Win32::UI::Controls::DRAWITEMSTRUCT) {
    let dpi = settings_dpi(hwnd);
    let dc = item.hDC;
    let control = item.hwndItem;
    let id = GetDlgCtrlID(control) as usize;
    let rect = item.rcItem;
    let pressed = item.itemState & ODS_SELECTED != 0;
    if rect.right <= rect.left || rect.bottom <= rect.top {
        return;
    }
    SetBkMode(dc, TRANSPARENT as i32);
    let body = settings_body_font();
    let label = settings_control_text(control);
    if (SETTINGS_NAV_BASE..SETTINGS_NAV_BASE + SETTINGS_PAGE_COUNT).contains(&id) {
        let page = SETTINGS_PAGE.load(Ordering::Relaxed);
        let selected = page == id - SETTINGS_NAV_BASE;
        let background = if selected {
            pal().button_active
        } else if pressed {
            pal().field_bg
        } else {
            pal().nav_bg
        };
        fill(dc, rect, background);
        if selected {
            fill(
                dc,
                RECT {
                    left: rect.left,
                    top: rect.top,
                    right: rect.left + scale(3, dpi).max(2),
                    bottom: rect.bottom,
                },
                pal().accent,
            );
        }
        let mut text_rect = rect;
        text_rect.left += scale(18, dpi);
        text(
            dc,
            text_rect,
            &label,
            if selected {
                pal().accent
            } else {
                pal().text_muted
            },
            dpi,
            body,
            if selected { FONT_SEMIBOLD } else { FONT_NORMAL },
            DT_LEFT,
        );
        return;
    }
    if let Some((spec, _lang, is_zh)) = settings_capsule_half(id) {
        let selected = settings_capsule_selected(id);
        let label = if is_zh { spec.zh } else { spec.en };
        let w = rect.right - rect.left;
        let h = rect.bottom - rect.top;
        // The full pill spans both halves; each half control paints the whole
        // pill clipped to its own window so the outer ends stay semicircular
        // and the middle seam is a straight vertical divider.
        let full = if is_zh {
            RECT {
                left: rect.left - w,
                top: rect.top,
                right: rect.right,
                bottom: rect.bottom,
            }
        } else {
            RECT {
                left: rect.left,
                top: rect.top,
                right: rect.right + w,
                bottom: rect.bottom,
            }
        };
        let thick = scale(1, dpi).max(1);
        draw_settings_pill(
            dc,
            full,
            if selected {
                pal().accent
            } else {
                pal().field_bg
            },
            pal().field_border,
            h,
            thick,
        );
        if is_zh {
            fill(
                dc,
                RECT {
                    left: rect.left,
                    top: rect.top + scale(2, dpi),
                    right: rect.left + thick,
                    bottom: rect.bottom - scale(2, dpi),
                },
                pal().field_border,
            );
        } else {
            fill(
                dc,
                RECT {
                    left: rect.right - thick,
                    top: rect.top + scale(2, dpi),
                    right: rect.right,
                    bottom: rect.bottom - scale(2, dpi),
                },
                pal().field_border,
            );
        }
        text(
            dc,
            rect,
            label,
            if selected {
                pal().bar_bg
            } else {
                pal().text_muted
            },
            dpi,
            body,
            if selected { FONT_SEMIBOLD } else { FONT_NORMAL },
            DT_CENTER,
        );
        return;
    }
    if settings_is_check(id) {
        let checked = settings_check_state(id);
        let box_size = scale(17, dpi);
        let box_top = rect.top + (rect.bottom - rect.top - box_size) / 2;
        let box_rect = RECT {
            left: rect.left + scale(2, dpi),
            top: box_top,
            right: rect.left + scale(2, dpi) + box_size,
            bottom: box_top + box_size,
        };
        if checked {
            fill(dc, box_rect, pal().accent);
            let glyph = RECT {
                left: box_rect.left,
                top: box_rect.top - scale(1, dpi),
                right: box_rect.right,
                bottom: box_rect.bottom,
            };
            text(dc, glyph, "✓", pal().bar_bg, dpi, 11, FONT_BOLD, DT_CENTER);
        } else {
            fill(dc, box_rect, pal().field_bg);
            draw_settings_outline(dc, box_rect, pal().field_border, scale(1, dpi).max(1));
        }
        let mut label_rect = rect;
        label_rect.left = box_rect.right + scale(10, dpi);
        text(
            dc,
            label_rect,
            &label,
            if pressed {
                pal().accent
            } else {
                pal().text_main
            },
            dpi,
            body,
            FONT_NORMAL,
            DT_LEFT,
        );
        return;
    }
    // Regular push button.
    fill(
        dc,
        rect,
        if pressed {
            pal().button_active
        } else {
            pal().field_bg
        },
    );
    draw_settings_outline(dc, rect, pal().field_border, scale(1, dpi).max(1));
    let mut text_rect = rect;
    text_rect.left += scale(6, dpi);
    text_rect.right -= scale(6, dpi);
    text(
        dc,
        text_rect,
        &label,
        pal().text_main,
        dpi,
        body,
        FONT_NORMAL,
        DT_CENTER,
    );
}

/// Rounded pill background + border used by the two-segment language capsule
/// (v2.9.9, #5196). `corner` is the ellipse diameter; passing the pill height
/// gives semicircular ends.
unsafe fn draw_settings_pill(
    dc: HDC,
    rect: RECT,
    fill_color: u32,
    border_color: u32,
    corner: i32,
    thickness: i32,
) {
    if rect.right <= rect.left || rect.bottom <= rect.top {
        return;
    }
    let brush = CreateSolidBrush(fill_color);
    let pen = CreatePen(0, thickness, border_color);
    if !brush.is_null() && !pen.is_null() {
        let old_brush = SelectObject(dc, brush as _);
        let old_pen = SelectObject(dc, pen as _);
        RoundRect(dc, rect.left, rect.top, rect.right, rect.bottom, corner, corner);
        SelectObject(dc, old_brush);
        SelectObject(dc, old_pen);
    }
    if !brush.is_null() {
        DeleteObject(brush);
    }
    if !pen.is_null() {
        DeleteObject(pen);
    }
}

unsafe fn draw_settings_outline(dc: HDC, rect: RECT, color: u32, thickness: i32) {
    fill(
        dc,
        RECT {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.top + thickness,
        },
        color,
    );
    fill(
        dc,
        RECT {
            left: rect.left,
            top: rect.bottom - thickness,
            right: rect.right,
            bottom: rect.bottom,
        },
        color,
    );
    fill(
        dc,
        RECT {
            left: rect.left,
            top: rect.top,
            right: rect.left + thickness,
            bottom: rect.bottom,
        },
        color,
    );
    fill(
        dc,
        RECT {
            left: rect.right - thickness,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        },
        color,
    );
}

unsafe fn build_page_header(hwnd: HWND, page: usize, title: &str, subtitle: &str) {
    setting_label(hwnd, page, 2000, title);
    setting_label(hwnd, page, 2001, subtitle);
}

unsafe fn build_general_page(hwnd: HWND) {
    let page = SETTINGS_PAGE_GENERAL;
    build_page_header(
        hwnd,
        page,
        "通用",
        "常用行为会立即应用并写入配置，无需额外保存。",
    );
    let (topbar, dividers, monitor, interval, overflow, fade, auto_start) = {
        let s = settings_state();
        (
            s.config.show_topbar(),
            s.config.show_dividers(),
            s.config.show_monitor(),
            s.config.monitor_interval_ms(),
            s.config.overflow_badge(),
            s.config.partition_fade_enabled(),
            win32_system::auto_start_enabled(),
        )
    };
    setting_section(hwnd, page, 2080, "启动");
    setting_check(hwnd, page, 2002, "开机时启动 LaiDeskLa", auto_start);
    setting_check(hwnd, page, 2003, "显示状态栏", topbar);
    setting_check(hwnd, page, 2004, "显示分区分割线", dividers);
    setting_section(hwnd, page, 2081, "分区桌面");
    setting_check(
        hwnd,
        page,
        2005,
        "显示溢出徽章（+N，可临时查看隐藏项目）",
        overflow,
    );
    setting_check(hwnd, page, 2009, "子分区切换淡入（≤120 毫秒）", fade);
    setting_section(hwnd, page, 2082, "系统监控");
    setting_check(hwnd, page, 2006, "启用系统监控", monitor);
    setting_label(hwnd, page, 2007, "监控采样间隔（250–10000 毫秒）");
    setting_edit(hwnd, page, 2008, &interval.to_string());
}

unsafe fn build_ui_page(hwnd: HWND) {
    let page = SETTINGS_PAGE_UI;
    build_page_header(hwnd, page, "界面", "字号与主题修改后立即应用并写入配置。");
    let config = settings_state().config.clone();
    setting_section(hwnd, page, 2080, "状态栏");
    setting_label(hwnd, page, 2090, "状态栏字体大小（10–16 DIP）");
    if let Some(combo) = setting_combo(hwnd, page, 2091) {
        for size in TOPBAR_FONT_MIN..=TOPBAR_FONT_MAX {
            let label = format!("{size} DIP");
            SendMessageW(combo, CB_ADDSTRING, 0, wide(&label).as_ptr() as LPARAM);
        }
        let selected = (config.topbar_font_size() - TOPBAR_FONT_MIN)
            .clamp(0, TOPBAR_FONT_MAX - TOPBAR_FONT_MIN);
        SendMessageW(combo, CB_SETCURSEL, selected as usize, 0);
    }
    setting_label(
        hwnd,
        page,
        2094,
        "控制顶栏标题、分区按钮、监控、版本号与时钟的文字大小。",
    );
    setting_section(hwnd, page, 2081, "设置页");
    setting_label(hwnd, page, 2092, "设置页字体大小（12–16 DIP）");
    if let Some(combo) = setting_combo(hwnd, page, 2093) {
        for size in SETTINGS_FONT_MIN..=SETTINGS_FONT_MAX {
            let label = format!("{size} DIP");
            SendMessageW(combo, CB_ADDSTRING, 0, wide(&label).as_ptr() as LPARAM);
        }
        let selected = (config.settings_font_size() - SETTINGS_FONT_MIN)
            .clamp(0, SETTINGS_FONT_MAX - SETTINGS_FONT_MIN);
        SendMessageW(combo, CB_SETCURSEL, selected as usize, 0);
    }
    setting_label(
        hwnd,
        page,
        2095,
        "控制设置页正文与控件文字；改动后设置页立即按新字号重绘。",
    );
    setting_section(hwnd, page, 2082, "外观");
    setting_label(hwnd, page, 2096, "主题模式");
    if let Some(combo) = setting_combo(hwnd, page, 2097) {
        for label in ["深色（默认）", "浅色", "跟随系统"] {
            SendMessageW(combo, CB_ADDSTRING, 0, wide(label).as_ptr() as LPARAM);
        }
        let selected = match config.theme_mode().as_str() {
            laideskla::config::THEME_MODE_LIGHT => 1usize,
            laideskla::config::THEME_MODE_SYSTEM => 2usize,
            _ => 0usize,
        };
        SendMessageW(combo, CB_SETCURSEL, selected, 0);
    }
    setting_label(
        hwnd,
        page,
        2098,
        "切换后顶栏、分区框、设置窗口和右键菜单立即生效。",
    );
}

unsafe fn build_partitions_page(hwnd: HWND) {
    let page = SETTINGS_PAGE_PARTITIONS;
    build_page_header(
        hwnd,
        page,
        "分区",
        "只管理区块 2–5 的编号子分区目录；文件夹冲突时拒绝覆盖。",
    );
    let block = SETTINGS_BLOCK.load(Ordering::Relaxed).clamp(2, 5) as u8;
    let root = settings_state().root.clone();
    setting_section(hwnd, page, 2080, "当前分区");
    setting_label(hwnd, page, 2010, "区块");
    if let Some(blocks) = setting_combo(hwnd, page, 2011) {
        for value in ["2", "3", "4", "5"] {
            SendMessageW(blocks, CB_ADDSTRING, 0, wide(value).as_ptr() as LPARAM);
        }
        SendMessageW(blocks, CB_SETCURSEL, (block - 2) as usize, 0);
    }
    setting_label(hwnd, page, 2012, "当前子分区");
    let subs = setting_combo(hwnd, page, 2013);
    let (parts, current_sub, locked, hidden) = {
        let s = settings_state();
        let parts = scan_block(&s.root, block).unwrap_or_default();
        let current = s.boxes.get(&block);
        (
            parts,
            current.map(|b| b.fence.sub).unwrap_or(1),
            current.map(|b| b.fence.locked).unwrap_or(false),
            current.map(|b| b.fence.hidden).unwrap_or(block != 5),
        )
    };
    if let Some(subs) = subs {
        for (index, part) in parts.iter().enumerate() {
            let label = format!("{}.{}  {}", part.id.block, part.id.sub, part.title);
            SendMessageW(subs, CB_ADDSTRING, 0, wide(&label).as_ptr() as LPARAM);
            SendMessageW(subs, CB_SETITEMDATA, index, part.id.sub as LPARAM);
            if part.id.sub == current_sub {
                SendMessageW(subs, CB_SETCURSEL, index, 0);
            }
        }
    }
    setting_check(hwnd, page, 2014, "锁定当前子分区", locked);
    setting_check(hwnd, page, 2015, "当前分区隐藏", hidden);
    let default_hidden = settings_state().config.fence_default_hidden(block);
    setting_check(hwnd, page, 2016, "新建分区默认隐藏", default_hidden);
    setting_section(hwnd, page, 2081, "分区根目录");
    setting_label(hwnd, page, 2017, "分区根目录路径");
    setting_edit(hwnd, page, 2018, &root.to_string_lossy());
    setting_button(hwnd, page, 2019, "打开根目录");
    setting_button(hwnd, page, 2020, "切换根目录");
    setting_section(hwnd, page, 2082, "子分区");
    setting_label(hwnd, page, 2021, "子分区名称（新建或重命名当前）");
    setting_edit(hwnd, page, 2022, "");
    setting_button(hwnd, page, 2023, "新建子分区");
    setting_button(hwnd, page, 2024, "重命名当前");
}

unsafe fn build_topbar_page(hwnd: HWND) {
    let page = SETTINGS_PAGE_TOPBAR;
    build_page_header(
        hwnd,
        page,
        "状态栏",
        "时钟和指标只影响状态栏显示；采样周期会安全重启监控线程。",
    );
    let value = settings_state().config.clone();
    setting_section(hwnd, page, 2080, "时钟");
    setting_check(hwnd, page, 2030, "显示时钟", value.clock_visible());
    setting_check(
        hwnd,
        page,
        2031,
        "使用 12 小时制",
        value.clock_format() == "12h",
    );
    setting_check(hwnd, page, 2032, "显示日期", value.show_date());
    setting_check(hwnd, page, 2033, "显示星期", value.show_weekday());
    setting_check(hwnd, page, 2034, "显示版本号", value.show_version());
    // v2.9.7 (#5142): optional top-bar search box; hiding it releases its width
    // to the monitor line (the version label slides next to 工作分区).
    setting_check(hwnd, page, 2025, "显示搜索框", value.show_search());
    // v2.9.9 (#5273/#5276): date format dropdown (6 options, default 12.18).
    setting_label(hwnd, page, settings_layout::DATE_FORMAT_LABEL, "日期格式");
    if let Some(combo) = setting_combo(hwnd, page, settings_layout::DATE_FORMAT_COMBO) {
        for (_, label) in ConfigDocument::DATE_FORMAT_OPTIONS {
            SendMessageW(combo, CB_ADDSTRING, 0, wide(label).as_ptr() as LPARAM);
        }
        let current = value.date_format();
        let selected = ConfigDocument::DATE_FORMAT_OPTIONS
            .iter()
            .position(|(code, _)| *code == current)
            .unwrap_or(0);
        SendMessageW(combo, CB_SETCURSEL, selected, 0);
    }
    // v2.9.9 (#5284): optional seconds in the top-bar clock.
    setting_check(
        hwnd,
        page,
        settings_layout::SHOW_SECONDS_CHECK,
        "显示秒",
        value.show_seconds(),
    );
    setting_section(hwnd, page, 2081, "监控项目");
    let items = value.monitor_items();
    let checked = |key: &str| items.get(key).copied().unwrap_or(true);
    // Network row: master switch plus independent upload/download aligned
    // with the shared check columns x=404 / x=504 (v2.9.9, #5214).
    setting_check(hwnd, page, 2036, "网速总开关", checked("network"));
    setting_check(hwnd, page, 2044, "上行", checked("networkUpload"));
    setting_check(hwnd, page, 2045, "下行", checked("networkDownload"));
    // Unified rows in top-bar order: CPU → 内存 → 硬盘 → GPU (v2.9.9 #5227).
    // Each row: 224 label | 272 two-segment language capsule | 404 占用 | 504 温度.
    setting_label(hwnd, page, 2048, "CPU");
    setting_capsule(hwnd, page, settings_layout::CAPSULE_CPU);
    setting_check(hwnd, page, 2037, "占用", checked("cpu"));
    setting_check(hwnd, page, 2041, "温度", checked("cpuTemperature"));
    setting_label(hwnd, page, settings_layout::MEM_LABEL, "内存");
    setting_capsule(hwnd, page, settings_layout::CAPSULE_MEM);
    setting_check(hwnd, page, 2038, "占用", checked("memory"));
    setting_label(hwnd, page, 2049, "硬盘");
    setting_capsule(hwnd, page, settings_layout::CAPSULE_DISK);
    setting_check(hwnd, page, 2039, "占用", checked("disk"));
    setting_check(hwnd, page, 2046, "温度", checked("diskTemperature"));
    setting_label(hwnd, page, 2083, "GPU");
    setting_capsule(hwnd, page, settings_layout::CAPSULE_GPU);
    setting_check(hwnd, page, 2040, "占用", checked("gpu"));
    setting_check(hwnd, page, 2047, "温度", checked("gpuTemperature"));
    setting_label(hwnd, page, 2042, "刷新间隔（毫秒）");
    setting_edit(hwnd, page, 2043, &value.monitor_interval_ms().to_string());
    // v2.9.7: the GPU picker (2099) is folded into the GPU device row next to
    // 占用/温度; its former standalone 「显示显卡」 label (2084) is gone.
    if let Some(combo) = setting_combo(hwnd, page, 2099) {
        SendMessageW(
            combo,
            CB_ADDSTRING,
            0,
            wide("自动（优先独显/最忙卡）").as_ptr() as LPARAM,
        );
        SendMessageW(combo, CB_SETITEMDATA, 0, 0);
        let adapters = laideskla::monitor::latest()
            .map(|snapshot| snapshot.gpu_adapters)
            .unwrap_or_default();
        let current = value.gpu_adapter();
        let mut selected = 0usize;
        for (index, adapter) in adapters.iter().enumerate() {
            let label = format!("GPU {}: {}", index + 1, adapter.name);
            let position =
                SendMessageW(combo, CB_ADDSTRING, 0, wide(&label).as_ptr() as LPARAM) as usize;
            SendMessageW(combo, CB_SETITEMDATA, position, index as LPARAM);
            let luid_value = laideskla::monitor::aggregate::normalize_gpu_adapter(&format!(
                "luid:{}",
                adapter.luid
            ));
            if current == luid_value || current == format!("index:{index}") {
                selected = position;
            }
        }
        SendMessageW(combo, CB_SETCURSEL, selected, 0);
    }
    // v2.9.7: the disk picker (2086) is folded into the 硬盘 device row next to
    // 占用/温度; its former standalone 「显示硬盘」 label (2085) is gone.
    if let Some(combo) = setting_combo(hwnd, page, 2086) {
        SendMessageW(
            combo,
            CB_ADDSTRING,
            0,
            wide("自动（系统盘优先）").as_ptr() as LPARAM,
        );
        SendMessageW(combo, CB_SETITEMDATA, 0, 0);
        let disks = laideskla::monitor::latest()
            .map(|snapshot| snapshot.disks)
            .unwrap_or_default();
        let current = value.disk_drive();
        let mut selected = 0usize;
        for (index, disk) in disks.iter().enumerate() {
            let drive = monitor_bar::drive_label(&disk.mount);
            let name = disk.name.trim();
            let label = if name.is_empty() {
                format!("{drive} 本地磁盘")
            } else {
                format!("{drive} {name}")
            };
            let position =
                SendMessageW(combo, CB_ADDSTRING, 0, wide(&label).as_ptr() as LPARAM) as usize;
            SendMessageW(combo, CB_SETITEMDATA, position, index as LPARAM);
            if current.eq_ignore_ascii_case(&drive) {
                selected = position;
            }
        }
        SendMessageW(combo, CB_SETCURSEL, selected, 0);
    }
}

unsafe fn build_search_page(hwnd: HWND) {
    let page = SETTINGS_PAGE_SEARCH;
    build_page_header(
        hwnd,
        page,
        "搜索",
        "搜索范围仅限所选分区、桌面和开始菜单快捷方式。",
    );
    let config = settings_state().config.clone();
    let scope = config.search_scope();
    let has_scope = |name: &str| scope.get(name).copied().unwrap_or(true);
    setting_section(hwnd, page, 2080, "搜索范围");
    setting_check(hwnd, page, 2050, "分区文件夹", has_scope("partitions"));
    setting_check(
        hwnd,
        page,
        2051,
        "真桌面（含公共桌面）",
        has_scope("desktop"),
    );
    setting_check(hwnd, page, 2052, "开始菜单快捷方式", has_scope("startMenu"));
    setting_section(hwnd, page, 2081, "匹配与热键");
    setting_check(hwnd, page, 2053, "拼音首字母匹配", config.pinyin_initials());
    setting_check(
        hwnd,
        page,
        2054,
        "启用全局搜索热键",
        config.global_hotkey_enabled(),
    );
    setting_label(hwnd, page, 2055, "热键（默认 Ctrl+Alt+Space）");
    setting_edit(hwnd, page, 2056, &config.global_hotkey());
    setting_button(hwnd, page, 2057, "检测冲突");
}

unsafe fn build_backup_page(hwnd: HWND) {
    let page = SETTINGS_PAGE_BACKUP;
    build_page_header(
        hwnd,
        page,
        "备份",
        "导入前先完整校验；恢复、导入和重置都会先轮转备份当前配置。",
    );
    let config = settings_state().config.clone();
    setting_section(hwnd, page, 2080, "自动备份");
    setting_label(hwnd, page, 2060, "自动备份份数（1–20）");
    setting_edit(hwnd, page, 2061, &config.backup_count().to_string());
    setting_section(hwnd, page, 2081, "导入与导出");
    setting_label(hwnd, page, 2062, "导出到文件路径");
    setting_edit(hwnd, page, 2063, "");
    setting_button(hwnd, page, 2064, "导出配置");
    setting_label(hwnd, page, 2065, "导入配置文件路径");
    setting_edit(hwnd, page, 2066, "");
    setting_button(hwnd, page, 2067, "校验并导入");
    setting_section(hwnd, page, 2082, "恢复与重置");
    setting_label(hwnd, page, 2068, "恢复备份版本");
    if let Some(backups) = setting_combo(hwnd, page, 2069) {
        let mut available = 0usize;
        for index in 1..=config.backup_count() {
            if !config
                .config_backup_path(index)
                .is_some_and(|path| path.is_file())
            {
                continue;
            }
            let label = format!("config.json.bak{index}");
            SendMessageW(backups, CB_ADDSTRING, 0, wide(&label).as_ptr() as LPARAM);
            SendMessageW(backups, CB_SETITEMDATA, available, index as LPARAM);
            available += 1;
        }
        if available == 0 {
            SendMessageW(
                backups,
                CB_ADDSTRING,
                0,
                wide("（暂无备份）").as_ptr() as LPARAM,
            );
            SendMessageW(backups, CB_SETITEMDATA, 0, 0);
        }
        SendMessageW(backups, CB_SETCURSEL, 0, 0);
    }
    setting_button(hwnd, page, 2070, "恢复所选备份");
    setting_button(hwnd, page, 2071, "打开配置目录");
    setting_button(hwnd, page, 2072, "打开日志目录");
    setting_button(hwnd, page, 2073, "重置布局…");
}

unsafe fn build_about_page(hwnd: HWND) {
    let page = SETTINGS_PAGE_ABOUT;
    build_page_header(
        hwnd,
        page,
        "关于",
        "LaiDeskLa 来桌面啦 — 原生 Win32 桌面分区工具。",
    );
    setting_section(hwnd, page, 2080, "版本");
    setting_label(hwnd, page, 2075, &format!("当前版本：{VERSION_LABEL}"));
    setting_section(hwnd, page, 2081, "诊断");
    setting_button(hwnd, page, 2076, "运行自检（--selftest）");
    setting_button(hwnd, page, 2077, "复制诊断信息");
    setting_label(
        hwnd,
        page,
        2078,
        "诊断信息包含版本、DPI、屏幕尺寸和脱敏后的日志尾部；设置改动会立即写入配置。",
    );
}
fn update_config<F>(update: F) -> Result<(), String>
where
    F: FnOnce(&mut ConfigDocument),
{
    let mut document = settings_state().config.clone();
    update(&mut document);
    document.save().map_err(|error| error.to_string())?;
    settings_state().config = document;
    Ok(())
}

unsafe fn setting_is_checked(hwnd: HWND, id: usize) -> bool {
    if GetDlgItem(hwnd, id as i32).is_null() {
        return false;
    }
    settings_check_state(id)
}

unsafe fn setting_text(hwnd: HWND, id: usize) -> String {
    let control = GetDlgItem(hwnd, id as i32);
    if control.is_null() {
        return String::new();
    }
    let length = GetWindowTextLengthW(control).max(0) as usize;
    let mut buffer = vec![0u16; length + 1];
    let copied = GetWindowTextW(control, buffer.as_mut_ptr(), buffer.len() as i32).max(0) as usize;
    String::from_utf16_lossy(&buffer[..copied])
        .trim()
        .to_owned()
}

unsafe fn settings_message(hwnd: HWND, title: &str, message: &str, flags: u32) -> i32 {
    MessageBoxW(hwnd, wide(message).as_ptr(), wide(title).as_ptr(), flags)
}

unsafe fn settings_error(hwnd: HWND, operation: &str, error: &str) {
    log_error(&format!("settings {operation}: {error}"));
    settings_message(
        hwnd,
        "设置未应用",
        &format!("{operation}失败：\n{error}"),
        MB_OK | MB_ICONERROR,
    );
    rebuild_settings_page(hwnd, SETTINGS_PAGE.load(Ordering::Relaxed));
}

unsafe fn settings_notice(hwnd: HWND, title: &str, message: &str) {
    settings_message(hwnd, title, message, MB_OK);
}

unsafe fn settings_open_path(hwnd: HWND, path: &std::path::Path) -> Result<(), String> {
    if !path.exists() {
        return Err(format!("路径不存在：{}", path.display()));
    }
    let wide_path = wide(&path.to_string_lossy());
    if ShellExecuteW(
        hwnd,
        wide("open").as_ptr(),
        wide_path.as_ptr(),
        null(),
        null(),
        SW_SHOWNORMAL,
    ) as isize
        <= 32
    {
        return Err(format!("无法打开路径：{}", path.display()));
    }
    Ok(())
}

unsafe fn settings_command(hwnd: HWND, id: usize, notify: usize, _lp: LPARAM) {
    if id == 2091 && notify == CBN_SELCHANGE {
        let combo = GetDlgItem(hwnd, 2091);
        let selected = SendMessageW(combo, CB_GETCURSEL, 0, 0);
        if selected >= 0 {
            let size = (TOPBAR_FONT_MIN + selected as i32).clamp(TOPBAR_FONT_MIN, TOPBAR_FONT_MAX);
            if let Err(error) = update_config(|document| document.set_topbar_font_size(size)) {
                settings_error(hwnd, "设置状态栏字体大小", &error);
                return;
            }
            refresh_topbar_fonts();
        }
        return;
    }
    if id == 2097 && notify == CBN_SELCHANGE {
        let combo = GetDlgItem(hwnd, 2097);
        let selected = SendMessageW(combo, CB_GETCURSEL, 0, 0);
        if selected >= 0 {
            let mode = match selected as usize {
                1 => laideskla::config::THEME_MODE_LIGHT,
                2 => laideskla::config::THEME_MODE_SYSTEM,
                _ => laideskla::config::THEME_MODE_DARK,
            };
            if let Err(error) = update_config(|document| document.set_theme_mode(mode)) {
                settings_error(hwnd, "设置主题模式", &error);
                return;
            }
            let dark =
                laideskla::config::resolved_dark_theme(mode, win32_system::system_prefers_dark());
            if dark != theme::is_dark() {
                apply_theme_runtime(dark);
            }
        }
        return;
    }
    if id == 2099 && notify == CBN_SELCHANGE {
        let combo = GetDlgItem(hwnd, 2099);
        let selected = SendMessageW(combo, CB_GETCURSEL, 0, 0);
        if selected >= 0 {
            let value = if selected == 0 {
                "auto".to_owned()
            } else {
                let adapters = laideskla::monitor::latest()
                    .map(|snapshot| snapshot.gpu_adapters)
                    .unwrap_or_default();
                match adapters.get(selected as usize - 1) {
                    Some(adapter) => format!("luid:{}", adapter.luid),
                    None => "auto".to_owned(),
                }
            };
            if let Err(error) = update_config(|document| document.set_gpu_adapter(&value)) {
                settings_error(hwnd, "设置显示显卡", &error);
                return;
            }
            let normalized = laideskla::monitor::aggregate::normalize_gpu_adapter(&value);
            laideskla::monitor::set_gpu_adapter_preference(&normalized);
            log_error(&format!("settings: gpuAdapter -> {normalized}"));
        }
        return;
    }
    if id == 2086 && notify == CBN_SELCHANGE {
        let combo = GetDlgItem(hwnd, 2086);
        let selected = SendMessageW(combo, CB_GETCURSEL, 0, 0);
        if selected >= 0 {
            let value = if selected == 0 {
                "auto".to_owned()
            } else {
                let disks = laideskla::monitor::latest()
                    .map(|snapshot| snapshot.disks)
                    .unwrap_or_default();
                match disks.get(selected as usize - 1) {
                    Some(disk) => {
                        laideskla::monitor::model::normalize_disk_drive(&disk.mount)
                    }
                    None => "auto".to_owned(),
                }
            };
            if let Err(error) = update_config(|document| document.set_disk_drive(&value)) {
                settings_error(hwnd, "设置显示硬盘", &error);
                return;
            }
            let normalized = laideskla::monitor::model::normalize_disk_drive(&value);
            laideskla::monitor::set_disk_drive_preference(&normalized);
            invalidate_topbar();
            log_error(&format!("settings: diskDrive -> {normalized}"));
        }
        return;
    }
    if id == settings_layout::DATE_FORMAT_COMBO && notify == CBN_SELCHANGE {
        // v2.9.9 (#5273/#5276): save the selected date format immediately and
        // re-layout the right cluster (year formats widen the clock slot).
        let combo = GetDlgItem(hwnd, settings_layout::DATE_FORMAT_COMBO as i32);
        let selected = SendMessageW(combo, CB_GETCURSEL, 0, 0);
        if selected >= 0 {
            let code = ConfigDocument::DATE_FORMAT_OPTIONS
                .get(selected as usize)
                .map(|(code, _)| *code)
                .unwrap_or("dot");
            if let Err(error) = update_config(|document| document.set_date_format(code)) {
                settings_error(hwnd, "设置日期格式", &error);
                return;
            }
            refresh_topbar_fonts();
            log_error(&format!("settings: dateFormat -> {code}"));
        }
        return;
    }
    if settings_is_capsule(id) && notify == BN_CLICKED {
        // v2.9.9 (#5196): each capsule half saves that item's own label
        // language (cpuLabel/memLabel/diskLabel/gpuLabel) at once, repaints
        // both halves and the top bar so the new label shows immediately.
        let Some((spec, lang, _)) = settings_capsule_half(id) else {
            return;
        };
        if let Err(error) =
            update_config(|document| document.set_monitor_item_label_lang(spec.item, lang))
        {
            settings_error(hwnd, "设置标签语言", &error);
            return;
        }
        invalidate_topbar();
        let base = if id >= 2000 + settings_layout::CAPSULE_RIGHT_OFFSET {
            id - settings_layout::CAPSULE_RIGHT_OFFSET
        } else {
            id
        };
        for control_id in [base, base + settings_layout::CAPSULE_RIGHT_OFFSET] {
            let control = GetDlgItem(hwnd, control_id as i32);
            if !control.is_null() {
                InvalidateRect(control, null(), 1);
            }
        }
        log_error(&format!("settings: {}Label -> {lang}", spec.item));
        return;
    }
    if id == 2093 && notify == CBN_SELCHANGE {
        let combo = GetDlgItem(hwnd, 2093);
        let selected = SendMessageW(combo, CB_GETCURSEL, 0, 0);
        if selected >= 0 {
            let size =
                (SETTINGS_FONT_MIN + selected as i32).clamp(SETTINGS_FONT_MIN, SETTINGS_FONT_MAX);
            if let Err(error) = update_config(|document| document.set_settings_font_size(size)) {
                settings_error(hwnd, "设置设置页字体大小", &error);
                return;
            }
            // Apply immediately: rebuild the navigation buttons and the current
            // (UI) page at the new font size so every control is recreated with
            // the new font rather than merely invalidated.
            clear_child_controls(
                hwnd,
                SETTINGS_NAV_BASE,
                SETTINGS_NAV_BASE + SETTINGS_PAGE_COUNT,
            );
            build_settings_nav(hwnd);
            rebuild_settings_page(hwnd, SETTINGS_PAGE_UI);
            InvalidateRect(hwnd, null(), 1);
        }
        return;
    }
    if id == 2011 && notify == CBN_SELCHANGE {
        let selected = SendMessageW(GetDlgItem(hwnd, 2011), CB_GETCURSEL, 0, 0);
        if selected >= 0 {
            SETTINGS_BLOCK.store((selected as usize + 2).min(5), Ordering::Relaxed);
            rebuild_settings_page(hwnd, SETTINGS_PAGE_PARTITIONS);
        }
        return;
    }
    if id == 2013 && notify == CBN_SELCHANGE {
        let combo = GetDlgItem(hwnd, 2013);
        let selected = SendMessageW(combo, CB_GETCURSEL, 0, 0);
        if selected >= 0 {
            let sub = SendMessageW(combo, CB_GETITEMDATA, selected as usize, 0) as u32;
            let block = SETTINGS_BLOCK.load(Ordering::Relaxed) as u8;
            if let Err(error) = select_partition(block, sub) {
                settings_error(hwnd, "切换子分区", &error);
            } else {
                rebuild_settings_page(hwnd, SETTINGS_PAGE_PARTITIONS);
            }
        }
        return;
    }
    if notify == EN_KILLFOCUS && matches!(id, 2008 | 2043) {
        let raw = setting_text(hwnd, id);
        let interval = match raw.parse::<u64>() {
            Ok(value) => value.clamp(250, 10_000),
            Err(_) => {
                settings_error(hwnd, "设置监控间隔", "请输入 250–10000 范围内的整数毫秒数");
                return;
            }
        };
        if let Err(error) = set_monitor_interval(interval) {
            settings_error(hwnd, "设置监控间隔", &error);
        } else {
            rebuild_settings_page(hwnd, SETTINGS_PAGE.load(Ordering::Relaxed));
        }
        return;
    }
    if notify == EN_KILLFOCUS && id == 2061 {
        let count = match setting_text(hwnd, id).parse::<usize>() {
            Ok(value) => value.clamp(1, 20),
            Err(_) => {
                settings_error(hwnd, "设置自动备份份数", "请输入 1–20 的整数");
                return;
            }
        };
        if let Err(error) = update_config(|document| document.set_backup_count(count)) {
            settings_error(hwnd, "设置自动备份份数", &error);
        } else {
            rebuild_settings_page(hwnd, SETTINGS_PAGE_BACKUP);
        }
        return;
    }

    match id {
        2002 => {
            let enabled = setting_is_checked(hwnd, id);
            let old = win32_system::auto_start_enabled();
            if let Err(error) = win32_system::set_auto_start(enabled) {
                settings_error(hwnd, "设置开机自启", &error);
                return;
            }
            if let Err(error) =
                update_config(|document| document.set_option_bool("autoStart", enabled))
            {
                let _ = win32_system::set_auto_start(old);
                settings_error(hwnd, "保存开机自启设置", &error);
            }
        }
        2003 => {
            let enabled = setting_is_checked(hwnd, id);
            let current = settings_state().config.show_topbar();
            if enabled != current {
                let bar = settings_state().bar_hwnd;
                toggle_bar(bar);
                rebuild_settings_page(hwnd, SETTINGS_PAGE_GENERAL);
            }
        }
        2004 => set_dividers_from_settings(hwnd, setting_is_checked(hwnd, id)),
        2005 => {
            if let Err(error) = update_config(|document| {
                document.set_option_bool("overflowBadge", setting_is_checked(hwnd, 2005))
            }) {
                settings_error(hwnd, "设置溢出徽章", &error);
            } else {
                invalidate_boxes();
            }
        }
        2006 => set_monitor_enabled_from_settings(hwnd, setting_is_checked(hwnd, id)),
        2009 => {
            if let Err(error) = update_config(|document| {
                document.set_partition_fade_enabled(setting_is_checked(hwnd, 2009))
            }) {
                settings_error(hwnd, "设置分区切换淡入", &error);
            }
        }
        2014 => set_partition_locked(hwnd, setting_is_checked(hwnd, id)),
        2015 => set_partition_hidden(hwnd, setting_is_checked(hwnd, id)),
        2016 => {
            let block = SETTINGS_BLOCK.load(Ordering::Relaxed) as u8;
            if let Err(error) = update_config(|document| {
                document.set_fence_default_hidden(block, setting_is_checked(hwnd, 2016))
            }) {
                settings_error(hwnd, "设置默认显隐", &error);
            }
        }
        2019 => {
            let root = settings_state().root.clone();
            if let Err(error) = settings_open_path(hwnd, &root) {
                settings_error(hwnd, "打开分区根目录", &error);
            }
        }
        2020 => {
            let root = PathBuf::from(setting_text(hwnd, 2018));
            if let Err(error) = change_partition_root(&root) {
                settings_error(hwnd, "切换分区根目录", &error);
            } else {
                rebuild_settings_page(hwnd, SETTINGS_PAGE_PARTITIONS);
            }
        }
        2023 => {
            let title = setting_text(hwnd, 2022);
            if let Err(error) = create_partition(hwnd, title.trim()) {
                settings_error(hwnd, "新建子分区", &error);
            } else {
                settings_notice(
                    hwnd,
                    "新建完成",
                    "已创建子分区目录。\n分区文件夹内文件未改动。",
                );
                rebuild_settings_page(hwnd, SETTINGS_PAGE_PARTITIONS);
            }
        }
        2024 => {
            let title = setting_text(hwnd, 2022);
            if let Err(error) = rename_current_partition(title.trim()) {
                settings_error(hwnd, "重命名子分区", &error);
            } else {
                rebuild_settings_page(hwnd, SETTINGS_PAGE_PARTITIONS);
            }
        }
        2030 => set_topbar_option(hwnd, "clockVisible", setting_is_checked(hwnd, id)),
        2031 => {
            let format = if setting_is_checked(hwnd, id) {
                "12h"
            } else {
                "24h"
            };
            if let Err(error) =
                update_config(|document| document.set_option_string("clockFormat", format))
            {
                settings_error(hwnd, "设置时钟格式", &error);
            } else {
                // v2.9.9: the 12h AM/PM suffix widens the clock slot, so the
                // search box and monitor band must be re-laid out as well.
                refresh_topbar_fonts();
            }
        }
        settings_layout::SHOW_SECONDS_CHECK => {
            if let Err(error) = update_config(|document| {
                document.set_show_seconds(setting_is_checked(hwnd, id))
            }) {
                settings_error(hwnd, "设置显示秒", &error);
            } else {
                refresh_topbar_fonts();
            }
        }
        2032 => set_topbar_option(hwnd, "showDate", setting_is_checked(hwnd, id)),
        2033 => set_topbar_option(hwnd, "showWeekday", setting_is_checked(hwnd, id)),
        2034 => set_topbar_option(hwnd, "showVersion", setting_is_checked(hwnd, id)),
        2025 => {
            // v2.9.7 (#5142): show/hide the top-bar search box immediately;
            // hiding it also re-centres the monitor line in the freed width.
            if let Err(error) =
                update_config(|document| document.set_show_search(setting_is_checked(hwnd, id)))
            {
                settings_error(hwnd, "设置显示搜索框", &error);
            } else {
                refresh_topbar_fonts();
            }
        }
        2036..=2041 => {
            // 2036 network, 2037 cpu, 2038 memory, 2039 disk, 2040 gpu,
            // 2041 cpuTemperature (v2.9.3 split from the old temperature master).
            const ITEMS: [&str; 6] = ["network", "cpu", "memory", "disk", "gpu", "cpuTemperature"];
            let key = ITEMS[id - 2036];
            if let Err(error) = update_config(|document| {
                document.set_monitor_item(key, setting_is_checked(hwnd, id))
            }) {
                settings_error(hwnd, "设置监控项目", &error);
            } else {
                invalidate_topbar();
            }
        }
        2046..=2047 => {
            const ITEMS: [&str; 2] = ["diskTemperature", "gpuTemperature"];
            let key = ITEMS[id - 2046];
            if let Err(error) = update_config(|document| {
                document.set_monitor_item(key, setting_is_checked(hwnd, id))
            }) {
                settings_error(hwnd, "设置温度开关", &error);
            } else {
                invalidate_topbar();
            }
        }
        2044..=2045 => {
            const ITEMS: [&str; 2] = ["networkUpload", "networkDownload"];
            let key = ITEMS[id - 2044];
            if let Err(error) = update_config(|document| {
                document.set_monitor_item(key, setting_is_checked(hwnd, id))
            }) {
                settings_error(hwnd, "设置网速方向", &error);
            } else {
                invalidate_topbar();
            }
        }
        2050..=2052 => {
            let names = ["partitions", "desktop", "startMenu"];
            let values = (0..3)
                .map(|index| setting_is_checked(hwnd, 2050 + index))
                .collect::<Vec<_>>();
            if values.iter().all(|enabled| !enabled) {
                settings_error(hwnd, "设置搜索范围", "至少选择一个搜索范围");
                return;
            }
            if let Err(error) = update_config(|document| {
                for (index, name) in names.iter().enumerate() {
                    document.set_search_scope(name, values[index]);
                }
            }) {
                settings_error(hwnd, "设置搜索范围", &error);
            }
        }
        2053 => set_topbar_option(hwnd, "pinyinInitials", setting_is_checked(hwnd, id)),
        2054 => set_global_hotkey_enabled_from_settings(hwnd, setting_is_checked(hwnd, id)),
        2057 => check_hotkey_conflict(hwnd),
        2064 => {
            let path = PathBuf::from(setting_text(hwnd, 2063));
            let result = settings_state().config.clone().export_to(&path);
            match result {
                Ok(()) => settings_notice(hwnd, "配置已导出", &path.display().to_string()),
                Err(error) => settings_error(hwnd, "导出配置", &error.to_string()),
            }
        }
        2067 => {
            let path = PathBuf::from(setting_text(hwnd, 2066));
            if let Err(error) = import_settings_config(&path) {
                settings_error(hwnd, "导入配置", &error);
            } else {
                settings_notice(
                    hwnd,
                    "配置已导入",
                    "配置已校验并保存；当前窗口和桌面框已重新载入。",
                );
                rebuild_settings_page(hwnd, SETTINGS_PAGE_BACKUP);
            }
        }
        2070 => {
            let combo = GetDlgItem(hwnd, 2069);
            let index = SendMessageW(combo, CB_GETCURSEL, 0, 0);
            let backup = if index < 0 {
                0
            } else {
                SendMessageW(combo, CB_GETITEMDATA, index as usize, 0) as usize
            };
            if backup == 0 {
                settings_notice(
                    hwnd,
                    "暂无可恢复备份",
                    "当前没有可用的 config.json 备份版本。",
                );
                return;
            }
            if let Err(error) = restore_settings_backup(backup) {
                settings_error(hwnd, "恢复配置备份", &error);
            } else {
                settings_notice(hwnd, "恢复完成", "备份已恢复并保存，当前设置已重新载入。");
                rebuild_settings_page(hwnd, SETTINGS_PAGE_BACKUP);
            }
        }
        2071 => {
            let path = laideskla::config::config_path();
            let directory = path.parent().unwrap_or_else(|| std::path::Path::new("."));
            if let Err(error) = settings_open_path(hwnd, directory) {
                settings_error(hwnd, "打开配置目录", &error);
            }
        }
        2072 => {
            let path = ui_log_path();
            if let Some(directory) = path.parent() {
                if let Err(error) = settings_open_path(hwnd, directory) {
                    settings_error(hwnd, "打开日志目录", &error);
                }
            }
        }
        2073 => reset_settings_layout(hwnd),
        2076 => run_settings_selftest(hwnd),
        2077 => copy_settings_diagnostics(hwnd),
        2056 if notify == EN_KILLFOCUS => {
            let value = setting_text(hwnd, 2056);
            let enabled = settings_state().config.global_hotkey_enabled();
            if let Err(error) = hotkey_parts(&value) {
                settings_error(hwnd, "设置全局热键", &error);
            } else if enabled {
                if let Err(error) = test_hotkey_available(hwnd, &value) {
                    settings_error(hwnd, "设置全局热键", &error);
                    return;
                }
                if let Err(error) = update_config(|document| document.set_global_hotkey(&value)) {
                    settings_error(hwnd, "设置全局热键", &error);
                } else if let Err(error) = reconfigure_search_hotkey() {
                    settings_notice(hwnd, "全局搜索热键未注册", &error);
                }
            } else if let Err(error) = update_config(|document| document.set_global_hotkey(&value))
            {
                settings_error(hwnd, "设置全局热键", &error);
            }
        }
        _ => {}
    }
}

unsafe fn set_topbar_option(hwnd: HWND, key: &str, enabled: bool) {
    if let Err(error) = update_config(|document| document.set_option_bool(key, enabled)) {
        settings_error(hwnd, "保存状态栏选项", &error);
    } else {
        invalidate_topbar();
    }
}

unsafe fn invalidate_topbar() {
    let bar = settings_state().bar_hwnd;
    if !bar.is_null() {
        InvalidateRect(bar, null(), 0);
    }
}

/// Re-applies the status-bar font to the search EDIT child (and its font-scaled
/// position), honours `showSearch`, and repaints the bar, so a
/// `topbarFontSize` / `showSearch` change is visible at once.
unsafe fn refresh_topbar_fonts() {
    let (bar, edit, dpi, width, font_base, twelve_hour, date_format, show_seconds, show_search) = {
        let s = settings_state();
        (
            s.bar_hwnd,
            s.search_hwnd,
            s.dpi,
            s.screen_width,
            s.config.topbar_font_size(),
            s.config.clock_format() == "12h",
            monitor_bar::DateFormat::parse(&s.config.date_format()),
            s.config.show_seconds(),
            s.config.show_search(),
        )
    };
    let fonts = monitor_bar::topbar_fonts(font_base);
    if !edit.is_null() {
        SetWindowPos(
            edit,
            null_mut(),
            scale(
                bar_search_x(
                    width,
                    dpi,
                    font_base,
                    twelve_hour,
                    date_format,
                    show_seconds,
                ),
                dpi,
            ),
            scale(2, dpi),
            scale(BAR_SEARCH_W, dpi),
            scale(22, dpi),
            0x0014, // SWP_NOZORDER | SWP_NOACTIVATE
        );
        SendMessageW(
            edit,
            0x0030,
            ui_font(dpi, fonts.bar, FONT_NORMAL) as usize,
            1,
        );
        ShowWindow(edit, if show_search { SW_SHOW } else { SW_HIDE });
        InvalidateRect(edit, null(), 1);
    }
    if !bar.is_null() {
        InvalidateRect(bar, null(), 0);
    }
}

unsafe fn invalidate_boxes() {
    let boxes = state()
        .lock()
        .unwrap()
        .boxes
        .values()
        .map(|item| item.hwnd)
        .collect::<Vec<_>>();
    for box_hwnd in boxes.into_iter().filter(|handle| !handle.is_null()) {
        InvalidateRect(box_hwnd, null(), 0);
    }
}

unsafe fn set_dividers_from_settings(hwnd: HWND, enabled: bool) {
    if let Err(error) = update_config(|document| document.set_show_dividers(enabled)) {
        settings_error(hwnd, "设置分割线", &error);
        return;
    }
    invalidate_boxes();
}

unsafe fn set_monitor_enabled_from_settings(hwnd: HWND, enabled: bool) {
    let current = settings_state().config.show_monitor();
    if enabled == current {
        return;
    }
    if let Err(error) = update_config(|document| document.set_show_monitor(enabled)) {
        settings_error(hwnd, "设置系统监控", &error);
        return;
    }
    let stopped = settings_state().monitor.take();
    drop(stopped);
    if enabled {
        start_monitor();
    }
    invalidate_topbar();
}

unsafe fn set_monitor_interval(interval: u64) -> Result<(), String> {
    update_config(|document| document.set_monitor_interval_ms(interval))?;
    let stopped = settings_state().monitor.take();
    drop(stopped);
    start_monitor();
    invalidate_topbar();
    Ok(())
}

fn ui_log_path() -> PathBuf {
    std::env::var_os("TEMP")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("LaiDeskLa-rust-ui.log")
}

fn hotkey_parts(value: &str) -> Result<(u32, u32), String> {
    laideskla::search::parse_hotkey(value)
}

unsafe fn test_hotkey_available(hwnd: HWND, value: &str) -> Result<(), String> {
    let candidate = hotkey_parts(value)?;
    let (enabled, current, registered) = {
        let s = settings_state();
        (
            s.config.global_hotkey_enabled(),
            s.config.global_hotkey(),
            s.search_hotkey_registered,
        )
    };
    if enabled && registered && hotkey_parts(&current).ok() == Some(candidate) {
        return Ok(());
    }
    let test_id = 0x7f25;
    if RegisterHotKey(hwnd, test_id, candidate.0 | 0x4000, candidate.1) == 0 {
        return Err(format!(
            "{value} 当前不可用：{}。请换一个组合后重新检测。",
            std::io::Error::last_os_error()
        ));
    }
    let _ = UnregisterHotKey(hwnd, test_id);
    Ok(())
}

unsafe fn reconfigure_search_hotkey() -> Result<(), String> {
    let (bar, enabled, value) = {
        let s = settings_state();
        (
            s.bar_hwnd,
            s.config.global_hotkey_enabled(),
            s.config.global_hotkey(),
        )
    };
    if bar.is_null() {
        return Err("顶栏窗口尚未就绪，无法注册全局搜索热键。".into());
    }
    let _ = UnregisterHotKey(bar, GLOBAL_SEARCH_HOTKEY_ID);
    settings_state().search_hotkey_registered = false;
    if !enabled {
        return Ok(());
    }
    let (modifiers, key) = hotkey_parts(&value)?;
    if RegisterHotKey(bar, GLOBAL_SEARCH_HOTKEY_ID, modifiers | 0x4000, key) == 0 {
        return Err(format!(
            "{value} 当前被其他程序占用或不可注册：{}。请在设置中更换热键。",
            std::io::Error::last_os_error()
        ));
    }
    settings_state().search_hotkey_registered = true;
    Ok(())
}

unsafe fn set_global_hotkey_enabled_from_settings(hwnd: HWND, enabled: bool) {
    let value = settings_state().config.global_hotkey();
    if enabled {
        if let Err(error) = test_hotkey_available(hwnd, &value) {
            settings_error(hwnd, "启用全局搜索热键", &error);
            return;
        }
    }
    if let Err(error) = update_config(|document| document.set_global_hotkey_enabled(enabled)) {
        settings_error(hwnd, "保存全局搜索热键设置", &error);
        return;
    }
    if let Err(error) = reconfigure_search_hotkey() {
        settings_notice(hwnd, "全局搜索热键未注册", &error);
    }
}

unsafe fn check_hotkey_conflict(hwnd: HWND) {
    let value = setting_text(hwnd, 2056);
    match test_hotkey_available(hwnd, &value) {
        Ok(()) => settings_notice(
            hwnd,
            "热键可用",
            &format!("{value} 当前可注册，没有检测到冲突。"),
        ),
        Err(error) => settings_notice(hwnd, "热键冲突", &error),
    }
}

fn validate_config_paths(value: &serde_json::Value, root: &std::path::Path) -> Result<(), String> {
    let root = root.canonicalize().map_err(|error| error.to_string())?;
    let Some(fences) = value.get("fences") else {
        return Ok(());
    };
    let fences = fences
        .as_array()
        .ok_or_else(|| "配置中的 fences 必须是数组".to_owned())?;
    for fence in fences {
        let Some(block) = fence.get("block").and_then(serde_json::Value::as_u64) else {
            continue;
        };
        if !(2..=5).contains(&(block as u8)) {
            continue;
        }
        let sub = fence
            .get("sub")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(1) as u32;
        let raw = fence
            .get("folderPath")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| format!("区块 {block} 子分区 {sub} 缺少 folderPath"))?;
        let path = PathBuf::from(raw)
            .canonicalize()
            .map_err(|error| format!("分区路径无效：{raw}（{error}）"))?;
        if path.parent() != Some(root.as_path()) || !path.is_dir() {
            return Err(format!(
                "拒绝导入越界或不存在的分区路径：{}（允许根目录：{}）",
                path.display(),
                root.display()
            ));
        }
        let parts = scan_block(&root, block as u8).map_err(|error| error.to_string())?;
        if !parts.iter().any(|part| {
            part.id.sub == sub && part.path.canonicalize().ok().as_deref() == Some(path.as_path())
        }) {
            return Err(format!(
                "配置中的分区路径与区块/编号不匹配：{}",
                path.display()
            ));
        }
    }
    Ok(())
}

fn apply_loaded_document(document: ConfigDocument) -> Result<(), String> {
    let (root, current, old_topbar, old_monitor, dpi, width, height) = {
        let s = settings_state();
        (
            s.root.clone(),
            s.boxes
                .iter()
                .map(|(block, box_state)| (*block, box_state.fence.clone()))
                .collect::<Vec<_>>(),
            s.config.show_topbar(),
            s.config.show_monitor(),
            s.dpi,
            s.screen_width,
            s.bar_height,
        )
    };
    validate_config_paths(document.as_value(), &root)?;
    let fences = document.fences();
    let mut replacements = Vec::new();
    for (block, old) in current {
        let selected = fences
            .iter()
            .find(|fence| fence.block == block && fence.sub == old.sub)
            .or_else(|| fences.iter().find(|fence| fence.block == block));
        let Some(fence) = selected else {
            replacements.push((block, old.clone(), old));
            continue;
        };
        replacements.push((block, old, fence.clone()));
    }
    let (bar, registered) = {
        let mut s = settings_state();
        s.config = document;
        for (block, _old, fence) in &replacements {
            let positions = config_positions_for_sub(&s.config, *block, fence.sub);
            let entries = list_workspace_entries(&fence.path);
            let columns = s.layout.columns(*block);
            if let Some(box_state) = s.boxes.get_mut(block) {
                box_state.fence.sub = fence.sub;
                box_state.fence.title = fence.title.clone();
                box_state.fence.path = fence.path.clone();
                box_state.fence.hidden = fence.hidden;
                box_state.fence.locked = fence.locked;
                box_state.fence.item_positions = positions.clone();
                box_state.entries = entries;
                sort_entries_by_positions(&mut box_state.entries, &positions, columns);
                box_state.selected = None;
                box_state.selection.clear();
                box_state.selection_anchor = None;
            }
        }
        (s.bar_hwnd, s.appbar_registered)
    };
    let show_topbar = settings_state().config.show_topbar();
    unsafe {
        if show_topbar != registered {
            toggle_bar(bar);
        } else if old_topbar != show_topbar && !bar.is_null() {
            let fullscreen_hidden = settings_state().fullscreen_hidden;
            ShowWindow(
                bar,
                if show_topbar && !fullscreen_hidden {
                    SW_SHOWNA
                } else {
                    SW_HIDE
                },
            );
        }
    }
    let monitor_enabled = settings_state().config.show_monitor();
    if monitor_enabled != old_monitor {
        let stopped = settings_state().monitor.take();
        drop(stopped);
        if monitor_enabled {
            unsafe { start_monitor() };
        }
    }
    let box_windows = state()
        .lock()
        .unwrap()
        .boxes
        .iter()
        .map(|(block, box_state)| (*block, box_state.hwnd, box_state.fence.hidden))
        .collect::<Vec<_>>();
    unsafe {
        for (block, window, hidden) in box_windows {
            if !window.is_null() {
                ShowWindow(window, if hidden { SW_HIDE } else { SW_SHOWNA });
                sync_box_tooltips(block);
                InvalidateRect(window, null(), 0);
            }
        }
        if !bar.is_null() {
            let mut s = settings_state();
            s.layout = DesktopLayout::primary(
                width,
                if show_topbar { height } else { 0 },
                s.work_bottom,
                dpi,
            );
            drop(s);
            InvalidateRect(bar, null(), 0);
        }
    }
    if let Err(error) = unsafe { reconfigure_search_hotkey() } {
        log_error(&format!(
            "global search hotkey after config reload: {error}"
        ));
        if !bar.is_null() {
            let _ = win32_system::show_tray_error(bar, "全局搜索热键未注册", &error);
        }
    }
    Ok(())
}

fn import_settings_config(path: &std::path::Path) -> Result<(), String> {
    let bytes = fs::read(path).map_err(|error| error.to_string())?;
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    let value: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    if !value.is_object() {
        return Err("配置 JSON 根节点必须是对象；当前配置未改动".into());
    }
    let root = settings_state().root.clone();
    validate_config_paths(&value, &root)?;
    let mut document = settings_state().config.clone();
    document
        .import_from(path)
        .map_err(|error| error.to_string())?;
    apply_loaded_document(document)
}

fn restore_settings_backup(index: usize) -> Result<(), String> {
    let mut document = settings_state().config.clone();
    let backup = document
        .config_backup_path(index)
        .ok_or_else(|| "当前配置来源不可用".to_owned())?;
    let bytes = fs::read(&backup).map_err(|error| error.to_string())?;
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    let value: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    if !value.is_object() {
        return Err("备份 JSON 根节点不是对象；当前配置未改动".into());
    }
    let root = settings_state().root.clone();
    validate_config_paths(&value, &root)?;
    document
        .restore_backup(index)
        .map_err(|error| error.to_string())?;
    apply_loaded_document(document)
}

unsafe fn reset_settings_layout(hwnd: HWND) {
    if settings_message(
        hwnd,
        "重置布局",
        "将清除所有分区图标位置，并恢复默认显隐和锁定状态。当前配置会先自动备份。\n\n是否继续？",
        MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
    ) != IDYES
    {
        return;
    }
    if settings_message(
        hwnd,
        "再次确认",
        "这是第二次确认。布局位置将被清除，但分区文件夹和其中的文件不会删除。继续重置？",
        MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
    ) != IDYES
    {
        return;
    }
    let mut document = settings_state().config.clone();
    document.reset_layout();
    if let Err(error) = document.save() {
        settings_error(hwnd, "重置布局", &error.to_string());
        return;
    }
    if let Err(error) = apply_loaded_document(document) {
        settings_error(hwnd, "应用重置布局", &error);
        return;
    }
    settings_notice(
        hwnd,
        "布局已重置",
        "默认显隐与解锁状态已应用；分区文件未改动。\n当前配置已自动备份。",
    );
    rebuild_settings_page(hwnd, SETTINGS_PAGE_BACKUP);
}

unsafe fn run_settings_selftest(hwnd: HWND) {
    let result = std::env::current_exe()
        .map_err(|error| error.to_string())
        .and_then(|executable| {
            std::process::Command::new(executable)
                .arg("--selftest")
                .creation_flags(0x0800_0000) // CREATE_NO_WINDOW: no console flash
                .output()
                .map_err(|error| error.to_string())
        });
    match result {
        Ok(output) => {
            let mut text = format!("退出码：{}\n", output.status);
            text.push_str(&String::from_utf8_lossy(&output.stdout));
            if !output.stderr.is_empty() {
                text.push_str("\n标准错误：\n");
                text.push_str(&String::from_utf8_lossy(&output.stderr));
            }
            if text.len() > 7000 {
                let mut start = text.len() - 7000;
                while !text.is_char_boundary(start) {
                    start += 1;
                }
                text = text[start..].to_owned();
            }
            settings_message(
                hwnd,
                "LaiDeskLa 自检",
                &text,
                MB_OK
                    | if output.status.success() {
                        0
                    } else {
                        MB_ICONERROR
                    },
            );
        }
        Err(error) => settings_error(hwnd, "运行自检", &error),
    }
}

fn diagnostic_report() -> String {
    let (dpi, version) = {
        let s = settings_state();
        (s.dpi, VERSION_LABEL)
    };
    let (width, height) = unsafe {
        (
            GetSystemMetrics(SM_CXSCREEN),
            GetSystemMetrics(windows_sys::Win32::UI::WindowsAndMessaging::SM_CYSCREEN),
        )
    };
    let mut report =
        format!("LaiDeskLa {version}\nDPI: {dpi}\n屏幕分辨率: {width}x{height}\n日志尾部:\n");
    if let Ok(log) = fs::read_to_string(ui_log_path()) {
        let home = std::env::var("USERPROFILE").unwrap_or_default();
        let appdata = std::env::var("APPDATA").unwrap_or_default();
        let lines = log
            .lines()
            .rev()
            .take(60)
            .collect::<Vec<_>>()
            .into_iter()
            .rev();
        for line in lines {
            let lower = line.to_ascii_lowercase();
            if [
                "password",
                "token=",
                "secret",
                "authorization",
                "api_key",
                "api key",
                "credential",
                "cvc",
            ]
            .iter()
            .any(|needle| lower.contains(needle))
            {
                report.push_str("[已省略敏感日志行]\n");
                continue;
            }
            let mut safe = line.to_owned();
            if !home.is_empty() {
                safe = safe.replace(&home, "%USERPROFILE%");
            }
            if !appdata.is_empty() {
                safe = safe.replace(&appdata, "%APPDATA%");
            }
            report.push_str(&safe);
            report.push('\n');
        }
    } else {
        report.push_str("（尚无 UI 日志）\n");
    }
    report
}

unsafe fn copy_settings_diagnostics(hwnd: HWND) {
    let text = diagnostic_report();
    let wide_text = wide(&text);
    let bytes = wide_text.len() * std::mem::size_of::<u16>();
    if OpenClipboard(hwnd) == 0 {
        settings_error(
            hwnd,
            "复制诊断信息",
            &std::io::Error::last_os_error().to_string(),
        );
        return;
    }
    EmptyClipboard();
    let memory = GlobalAlloc(0x0002, bytes);
    if memory.is_null() {
        CloseClipboard();
        settings_error(hwnd, "复制诊断信息", "无法分配剪贴板内存");
        return;
    }
    let destination = GlobalLock(memory) as *mut u16;
    if destination.is_null() {
        CloseClipboard();
        GlobalFree(memory);
        settings_error(hwnd, "复制诊断信息", "无法锁定剪贴板内存");
        return;
    }
    std::ptr::copy_nonoverlapping(wide_text.as_ptr(), destination, wide_text.len());
    GlobalUnlock(memory);
    if SetClipboardData(13, memory).is_null() {
        CloseClipboard();
        GlobalFree(memory);
        settings_error(
            hwnd,
            "复制诊断信息",
            &std::io::Error::last_os_error().to_string(),
        );
        return;
    }
    CloseClipboard();
    settings_notice(
        hwnd,
        "诊断信息已复制",
        "已复制版本、DPI、屏幕工作区和脱敏后的日志尾部。\n粘贴前可自行检查内容。",
    );
}

fn select_partition(block: u8, sub: u32) -> Result<(), String> {
    let (root, columns) = {
        let s = state().lock().unwrap();
        let box_state = s
            .boxes
            .get(&block)
            .ok_or_else(|| format!("区块 {block} 当前没有可用分区窗口"))?;
        if box_state.fence.locked && box_state.fence.sub != sub {
            return Err("当前子分区已锁定，请先取消锁定".into());
        }
        (s.root.clone(), s.layout.columns(block))
    };
    let part = scan_block(&root, block)
        .map_err(|error| error.to_string())?
        .into_iter()
        .find(|part| part.id.sub == sub)
        .ok_or_else(|| format!("区块 {block} 中不存在子分区 {sub}"))?;
    let mut document = state().lock().unwrap().config.clone();
    let previous = document
        .fences()
        .into_iter()
        .find(|fence| fence.block == block && fence.sub == sub);
    let hidden = previous
        .as_ref()
        .map(|fence| fence.hidden)
        .unwrap_or(block != 5);
    let locked = previous.as_ref().map(|fence| fence.locked).unwrap_or(false);
    document.update_fence(block, sub, &part.title, &part.path, hidden, locked);
    document.save().map_err(|error| error.to_string())?;
    let positions = config_positions_for_sub(&document, block, sub);
    let entries = list_workspace_entries(&part.path);
    let (box_hwnd, bar) = {
        let mut s = state().lock().unwrap();
        s.config = document;
        let box_state = s.boxes.get_mut(&block).expect("box checked above");
        box_state.fence.sub = sub;
        box_state.fence.path = part.path;
        box_state.fence.title = part.title;
        box_state.fence.hidden = hidden;
        box_state.fence.locked = locked;
        box_state.fence.item_positions = positions.clone();
        box_state.entries = entries;
        sort_entries_by_positions(&mut box_state.entries, &positions, columns);
        box_state.selected = None;
        box_state.selection.clear();
        box_state.selection_anchor = None;
        (box_state.hwnd, s.bar_hwnd)
    };
    unsafe {
        if !box_hwnd.is_null() {
            show_box_window(box_hwnd, !hidden);
            sync_box_tooltips(block);
            InvalidateRect(box_hwnd, null(), 0);
        }
        if !bar.is_null() {
            InvalidateRect(bar, null(), 0);
        }
    }
    Ok(())
}

unsafe fn set_partition_locked(hwnd: HWND, locked: bool) {
    let block = SETTINGS_BLOCK.load(Ordering::Relaxed) as u8;
    let Some(mut fence) = state()
        .lock()
        .unwrap()
        .boxes
        .get(&block)
        .map(|box_state| box_state.fence.clone())
    else {
        return;
    };
    fence.locked = locked;
    if let Err(error) = update_config(|document| {
        document.update_fence(
            block,
            fence.sub,
            &fence.title,
            &fence.path,
            fence.hidden,
            fence.locked,
        );
    }) {
        settings_error(hwnd, "设置分区锁定", &error);
        return;
    }
    if let Some(box_state) = state().lock().unwrap().boxes.get_mut(&block) {
        box_state.fence.locked = locked;
    }
    invalidate_topbar();
}

unsafe fn set_partition_hidden(hwnd: HWND, hidden: bool) {
    let block = SETTINGS_BLOCK.load(Ordering::Relaxed) as u8;
    let Some(mut fence) = state()
        .lock()
        .unwrap()
        .boxes
        .get(&block)
        .map(|box_state| box_state.fence.clone())
    else {
        return;
    };
    fence.hidden = hidden;
    if let Err(error) = update_config(|document| {
        document.update_fence(
            block,
            fence.sub,
            &fence.title,
            &fence.path,
            fence.hidden,
            fence.locked,
        );
    }) {
        settings_error(hwnd, "设置分区显隐", &error);
        return;
    }
    let (box_hwnd, bar) = {
        let mut s = state().lock().unwrap();
        let box_state = s.boxes.get_mut(&block).expect("box checked above");
        box_state.fence.hidden = hidden;
        (box_state.hwnd, s.bar_hwnd)
    };
    if !box_hwnd.is_null() {
        show_box_window(box_hwnd, !hidden);
    }
    if !bar.is_null() {
        InvalidateRect(bar, null(), 0);
    }
}

fn valid_partition_title(title: &str) -> Result<(), String> {
    let title = title.trim();
    if title.is_empty() || title == "." || title == ".." {
        return Err("名称不能为空，也不能是 . 或 ..".into());
    }
    if title.ends_with([' ', '.'])
        || title
            .chars()
            .any(|character| character < ' ' || "<>:\"/\\|?*".contains(character))
    {
        return Err("名称包含 Windows 不允许的字符或尾随空格/句点".into());
    }
    let stem = title
        .split('.')
        .next()
        .unwrap_or(title)
        .to_ascii_uppercase();
    let reserved = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    if reserved.contains(&stem.as_str()) {
        return Err("名称不能使用 Windows 保留设备名".into());
    }
    Ok(())
}

fn create_partition(_hwnd: HWND, title: &str) -> Result<(), String> {
    valid_partition_title(title)?;
    let block = SETTINGS_BLOCK.load(Ordering::Relaxed) as u8;
    let (root, hidden) = {
        let s = state().lock().unwrap();
        (s.root.clone(), s.config.fence_default_hidden(block))
    };
    let parts = scan_block(&root, block).map_err(|error| error.to_string())?;
    let used = parts.iter().map(|part| part.id.sub).collect::<HashSet<_>>();
    let sub = (1..=u32::MAX)
        .find(|candidate| !used.contains(candidate))
        .ok_or_else(|| "没有可用的子分区编号".to_owned())?;
    let path = root.join(format!("{block}.{sub}.{}", title.trim()));
    if path.exists() {
        return Err(format!("目标目录已存在，不会覆盖：{}", path.display()));
    }
    fs::create_dir(&path).map_err(|error| error.to_string())?;
    let mut document = state().lock().unwrap().config.clone();
    document.add_fence(FenceDraft {
        block,
        sub,
        title: title.trim(),
        path: &path,
        hidden,
        locked: false,
        default_hidden: hidden,
    });
    if let Err(error) = document.save() {
        let _ = fs::remove_dir(&path);
        return Err(error.to_string());
    }
    state().lock().unwrap().config = document;
    Ok(())
}

fn rename_current_partition(title: &str) -> Result<(), String> {
    valid_partition_title(title)?;
    let block = SETTINGS_BLOCK.load(Ordering::Relaxed) as u8;
    let (root, old) = {
        let s = state().lock().unwrap();
        let fence = s
            .boxes
            .get(&block)
            .ok_or_else(|| format!("区块 {block} 当前没有可用分区窗口"))?
            .fence
            .clone();
        (s.root.clone(), fence)
    };
    let target = old
        .path
        .parent()
        .ok_or_else(|| "当前分区目录没有父目录".to_owned())?
        .join(format!("{block}.{}.{}", old.sub, title.trim()));
    if target == old.path {
        return Ok(());
    }
    if scan_block(&root, block)
        .map_err(|error| error.to_string())?
        .iter()
        .any(|part| part.path != old.path && part.path.file_name() == target.file_name())
        || target.exists()
    {
        return Err(format!("目标名称已存在，不会覆盖：{}", target.display()));
    }
    fs::rename(&old.path, &target).map_err(|error| error.to_string())?;
    let mut document = state().lock().unwrap().config.clone();
    document.update_fence(
        block,
        old.sub,
        title.trim(),
        &target,
        old.hidden,
        old.locked,
    );
    if let Err(error) = document.save() {
        let rollback = fs::rename(&target, &old.path);
        return Err(match rollback {
            Ok(()) => format!("配置保存失败，目录已恢复原名：{error}"),
            Err(rollback) => format!(
                "配置保存失败：{error}；目录回滚也失败：{rollback}，新目录为 {}",
                target.display()
            ),
        });
    }
    let entries = list_workspace_entries(&target);
    let (box_hwnd, bar) = {
        let mut s = state().lock().unwrap();
        s.config = document;
        let box_state = s.boxes.get_mut(&block).expect("box checked above");
        box_state.fence.title = title.trim().to_owned();
        box_state.fence.path = target;
        box_state.entries = entries;
        (box_state.hwnd, s.bar_hwnd)
    };
    unsafe {
        if !box_hwnd.is_null() {
            sync_box_tooltips(block);
            InvalidateRect(box_hwnd, null(), 0);
        }
        if !bar.is_null() {
            InvalidateRect(bar, null(), 0);
        }
    }
    Ok(())
}

fn change_partition_root(new_root: &std::path::Path) -> Result<(), String> {
    if !new_root.is_dir() {
        return Err("新根目录必须是已存在的文件夹；本操作不会创建或移动目录".into());
    }
    let new_root = new_root.canonicalize().map_err(|error| error.to_string())?;
    let current = {
        let s = state().lock().unwrap();
        s.boxes
            .iter()
            .map(|(block, box_state)| (*block, box_state.fence.clone()))
            .collect::<Vec<_>>()
    };
    let mut replacements = Vec::new();
    for (block, old) in current {
        let parts = scan_block(&new_root, block).map_err(|error| error.to_string())?;
        let part = parts
            .iter()
            .find(|part| part.id.sub == old.sub)
            .or_else(|| (!old.locked).then(|| parts.first()).flatten())
            .ok_or_else(|| format!("新根目录缺少区块 {block} 的子分区 {}", old.sub))?;
        replacements.push((block, old, part.clone()));
    }
    if replacements.is_empty() {
        return Err("当前没有可切换的分区窗口".into());
    }
    let bar = state().lock().unwrap().bar_hwnd;
    let watcher = if bar.is_null() {
        None
    } else {
        Some(
            unsafe { start_directory_watcher(&new_root, bar) }
                .map_err(|error| error.to_string())?,
        )
    };
    let mut document = state().lock().unwrap().config.clone();
    for (block, old, part) in &replacements {
        document.update_fence(
            *block,
            part.id.sub,
            &part.title,
            &part.path,
            old.hidden,
            old.locked,
        );
    }
    document.set_option_string("partitionRoot", &new_root.to_string_lossy());
    if let Err(error) = document.save() {
        drop(watcher);
        return Err(error.to_string());
    }
    let old_watcher;
    let mut windows = Vec::new();
    {
        let mut s = state().lock().unwrap();
        old_watcher = s.watcher.take();
        s.watcher = watcher;
        s.root = new_root;
        s.config = document;
        for (block, old, part) in replacements {
            let positions = config_positions_for_sub(&s.config, block, part.id.sub);
            let columns = s.layout.columns(block);
            if let Some(box_state) = s.boxes.get_mut(&block) {
                box_state.fence.sub = part.id.sub;
                box_state.fence.title = part.title;
                box_state.fence.path = part.path.clone();
                box_state.fence.item_positions = positions.clone();
                box_state.entries = list_workspace_entries(&part.path);
                sort_entries_by_positions(&mut box_state.entries, &positions, columns);
                box_state.fence.hidden = old.hidden;
                box_state.fence.locked = old.locked;
                windows.push((block, box_state.hwnd, old.hidden));
            }
        }
    }
    unsafe {
        drop(old_watcher);
        for (block, window, hidden) in windows {
            if !window.is_null() {
                ShowWindow(window, if hidden { SW_HIDE } else { SW_SHOWNA });
                sync_box_tooltips(block);
                InvalidateRect(window, null(), 0);
            }
        }
        invalidate_topbar();
    }
    Ok(())
}
fn append_search_directory_matches(
    roots: &[(PathBuf, String, bool)],
    query: &str,
    use_pinyin: bool,
    seen: &mut HashSet<String>,
    records: &mut Vec<SearchResult>,
) {
    const MAX_SEARCH_DIRECTORIES: usize = 512;
    const MAX_SEARCH_ENTRIES: usize = 15_000;
    const MAX_DIRECTORY_DEPTH: usize = 16;
    const MAX_SHORTCUT_DEPTH: usize = 5;

    let mut pending = roots
        .iter()
        .cloned()
        .map(|(path, source, shortcuts_only)| (path, 0usize, source, shortcuts_only))
        .collect::<VecDeque<_>>();
    let mut visited = HashSet::new();
    let mut scanned_entries = 0usize;
    let mut scanned_directories = 0usize;
    while let Some((directory, depth, source, shortcuts_only)) = pending.pop_front() {
        if scanned_entries >= MAX_SEARCH_ENTRIES {
            break;
        }
        let directory_key = directory.to_string_lossy().to_lowercase();
        if !visited.insert(directory_key) {
            continue;
        }
        scanned_directories += 1;
        if scanned_directories > MAX_SEARCH_DIRECTORIES {
            break;
        }
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => {
                let mut entries = entries
                    .flatten()
                    .take(MAX_SEARCH_ENTRIES - scanned_entries)
                    .collect::<Vec<_>>();
                entries.sort_by_key(|entry| entry.file_name().to_string_lossy().to_lowercase());
                entries
            }
            Err(_) => continue,
        };
        for entry in entries {
            scanned_entries += 1;
            let path = entry.path();
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_symlink() {
                continue;
            }
            let is_directory = file_type.is_dir();
            if is_directory {
                let depth_limit = if shortcuts_only {
                    MAX_SHORTCUT_DEPTH
                } else {
                    MAX_DIRECTORY_DEPTH
                };
                if depth < depth_limit
                    && scanned_directories + pending.len() < MAX_SEARCH_DIRECTORIES
                {
                    pending.push_back((path.clone(), depth + 1, source.clone(), shortcuts_only));
                }
                if shortcuts_only {
                    continue;
                }
            } else if shortcuts_only
                && !matches!(
                    path.extension()
                        .and_then(std::ffi::OsStr::to_str)
                        .unwrap_or("")
                        .to_ascii_lowercase()
                        .as_str(),
                    "lnk" | "url" | "appref-ms"
                )
            {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let display = display_entry_name(&name);
            let path_text = path.to_string_lossy().into_owned();
            let Some(rank) = laideskla::search::match_rank(&display, &path_text, query, use_pinyin)
            else {
                continue;
            };
            if !seen.insert(path_text.to_lowercase()) {
                continue;
            }
            let tail = search_path_tail(&path);
            let label = format!("{display}    [{source}]    {tail}");
            records.push(SearchResult {
                path,
                display,
                rank,
                label,
            });
        }
    }
}

#[cfg(test)]
mod settings_window_tests {
    use super::*;

    fn install_settings_test_state(dpi: u32) {
        let width = 1920;
        let height = 1080;
        let root = std::env::temp_dir().join("laideskla-settings-window-test");
        let _ = fs::create_dir_all(&root);
        let _ = fs::create_dir_all(root.join("2.1.测试"));
        let config = ConfigDocument::from_value(serde_json::json!({
            "fences": [{
                "id": "zone-2",
                "title": "测试",
                "folderPath": root.join("2.1.测试").to_string_lossy(),
                "block": 2,
                "sub": 1,
                "locked": false,
                "hidden": false
            }]
        }));
        STATE
            .set(Mutex::new(AppState {
                config,
                root,
                boxes: HashMap::new(),
                bar_hwnd: null_mut(),
                defview_hwnd: null_mut(),
                appbar_registered: false,
                appbar_callback: 0,
                screen_width: width,
                work_bottom: height,
                bar_height: scale(28, dpi),
                dpi,
                layout: DesktopLayout::primary(width, scale(28, dpi), height, dpi),
                icon_cache: BoundedCache::new(),
                icon_loading: HashSet::new(),
                missing_since: HashMap::new(),
                watcher: None,
                shutting_down: false,
                drag: None,
                drop_target: None,
                search: String::new(),
                search_hwnd: null_mut(),
                search_popup_hwnd: null_mut(),
                search_popup_edit: null_mut(),
                search_popup_list: null_mut(),
                search_results: Vec::new(),
                search_previous_foreground: null_mut(),
                search_hotkey_registered: false,
                overflow_popup_hwnd: null_mut(),
                overflow_list_hwnd: null_mut(),
                overflow_items: Vec::new(),
                traffic_popup_hwnd: null_mut(),
                gpu_popup_hwnd: null_mut(),
                disk_popup_hwnd: null_mut(),
                settings_hwnd: null_mut(),
                monitor: None,
                tray_registered: false,
                shell_recovery_pending: false,
                shell_recovery_attempts: 0,
                shell_recovery_old_defview: null_mut(),
                geometry: GeometryGate::new(),
                session_notifications: false,
                fullscreen_hidden: false,
                foreground_hwnd: null_mut(),
            }))
            .ok()
            .expect("window state must initialize once for the settings test");
    }

    unsafe fn pump_messages(ms: u64) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{PeekMessageW, PM_REMOVE};
        let mut msg: MSG = zeroed();
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(ms) {
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Opens the real settings window on Windows, forces WM_PAINT / WM_DRAWITEM
    /// for the first page and walks all seven pages, checking that every layout
    /// slot produced its control. Regression guard for the v2.9.1
    /// "settings page crashes on open" (0xc000041d in USER32.dll), extended in
    /// v2.9.2 with the UI page combos and a 150% DPI fit check at the largest
    /// settings font size (16 DIP).
    #[test]
    fn settings_window_opens_paints_and_builds_every_page_control() {
        unsafe {
            let instance = GetModuleHandleW(null());
            let _ = register_class(instance, CLASS_SETTINGS, Some(settings_proc));
            install_settings_test_state(96);
            show_settings(null_mut_hwnd());
            let hwnd = settings_state().settings_hwnd;
            assert!(!hwnd.is_null(), "settings window handle was not stored");
            UpdateWindow(hwnd);
            pump_messages(200);
            for page in 0..laideskla::settings_layout::PAGE_COUNT {
                rebuild_settings_page(hwnd, page);
                UpdateWindow(hwnd);
                pump_messages(80);
                for slot in laideskla::settings_layout::page_slots(page) {
                    let control = GetDlgItem(hwnd, slot.id as i32);
                    assert!(
                        !control.is_null(),
                        "page {page} slot {} missing after rebuild",
                        slot.id
                    );
                }
            }
            for index in 0..SETTINGS_PAGE_COUNT {
                let nav = GetDlgItem(hwnd, (SETTINGS_NAV_BASE + index) as i32);
                assert!(!nav.is_null(), "nav button {index} missing");
            }
            // UI page combos expose the documented font size presets.
            rebuild_settings_page(hwnd, laideskla::settings_layout::PAGE_UI);
            UpdateWindow(hwnd);
            pump_messages(80);
            const CB_GETCOUNT: u32 = 0x0146;
            let topbar_combo = GetDlgItem(hwnd, 2091);
            let settings_combo = GetDlgItem(hwnd, 2093);
            assert_eq!(
                SendMessageW(topbar_combo, CB_GETCOUNT, 0, 0),
                (TOPBAR_FONT_MAX - TOPBAR_FONT_MIN + 1) as isize
            );
            assert_eq!(
                SendMessageW(settings_combo, CB_GETCOUNT, 0, 0),
                (SETTINGS_FONT_MAX - SETTINGS_FONT_MIN + 1) as isize
            );
            let theme_combo = GetDlgItem(hwnd, 2097);
            assert_eq!(
                SendMessageW(theme_combo, CB_GETCOUNT, 0, 0),
                laideskla::config::THEME_MODES.len() as isize
            );
            // The status-bar page always offers at least the automatic GPU
            // adapter choice, even without DXGI enumeration results.
            rebuild_settings_page(hwnd, laideskla::settings_layout::PAGE_TOPBAR);
            UpdateWindow(hwnd);
            pump_messages(40);
            let gpu_combo = GetDlgItem(hwnd, 2099);
            assert!(
                SendMessageW(gpu_combo, 0x0146, 0, 0) >= 1,
                "GPU adapter combo must at least offer 自动"
            );
            // v2.9.6: the disk combo always offers 自动.
            let disk_combo = GetDlgItem(hwnd, 2086);
            assert!(
                SendMessageW(disk_combo, 0x0146, 0, 0) >= 1,
                "disk combo must at least offer 自动"
            );
            // v2.9.9 (#5196): each monitored item has an owner-drawn two-segment
            // capsule: left English half (slot id) + right Chinese half (id+100).
            let class_of = |control: HWND| -> String {
                let mut buffer = [0u16; 32];
                let length = GetClassNameW(control, buffer.as_mut_ptr(), buffer.len() as i32).max(0)
                    as usize;
                String::from_utf16_lossy(&buffer[..length])
            };
            let rect_of = |control: HWND| -> RECT {
                let mut rect: RECT = zeroed();
                GetWindowRect(control, &mut rect);
                rect
            };
            let cpu_cap_en = GetDlgItem(hwnd, 2087);
            let cpu_cap_zh = GetDlgItem(hwnd, 2187);
            let mem_cap_en = GetDlgItem(hwnd, 2084);
            let mem_cap_zh = GetDlgItem(hwnd, 2184);
            let disk_cap_en = GetDlgItem(hwnd, 2088);
            let disk_cap_zh = GetDlgItem(hwnd, 2188);
            let gpu_cap_en = GetDlgItem(hwnd, 2089);
            let gpu_cap_zh = GetDlgItem(hwnd, 2189);
            for (control, text) in [
                (cpu_cap_en, "CPU"),
                (cpu_cap_zh, "CPU"),
                (mem_cap_en, "MEM"),
                (mem_cap_zh, "内存"),
                (disk_cap_en, "DISK"),
                (disk_cap_zh, "硬盘"),
                (gpu_cap_en, "GPU"),
                (gpu_cap_zh, "显卡"),
            ] {
                assert!(!control.is_null(), "capsule half {text} missing");
                assert_eq!(class_of(control), "Button");
                assert_eq!(settings_control_text(control), text);
                assert_eq!(
                    SendMessageW(control, 0x0146, 0, 0),
                    0,
                    "capsules must not be combos"
                );
            }
            // v2.9.9 (#5273/#5276/#5284): clock date format dropdown + 显示秒.
            let date_label = GetDlgItem(hwnd, settings_layout::DATE_FORMAT_LABEL as i32);
            let date_combo = GetDlgItem(hwnd, settings_layout::DATE_FORMAT_COMBO as i32);
            let seconds_check = GetDlgItem(hwnd, settings_layout::SHOW_SECONDS_CHECK as i32);
            assert!(!date_label.is_null() && !date_combo.is_null() && !seconds_check.is_null());
            assert_eq!(settings_control_text(date_label), "日期格式");
            assert_eq!(settings_control_text(seconds_check), "显示秒");
            assert_eq!(class_of(date_combo), "ComboBox");
            assert_eq!(
                SendMessageW(date_combo, 0x0146, 0, 0),
                ConfigDocument::DATE_FORMAT_OPTIONS.len() as isize,
                "date format combo must offer all six formats"
            );
            // v2.9.7 (#5130/#5142): 显示搜索框 exists on the 显示版本号 row.
            let search_check = GetDlgItem(hwnd, 2025);
            assert!(!search_check.is_null(), "显示搜索框 checkbox missing");
            assert_eq!(settings_control_text(search_check), "显示搜索框");
            let version_check = GetDlgItem(hwnd, 2034);
            let cpu_label = GetDlgItem(hwnd, 2048);
            let mem_label = GetDlgItem(hwnd, 2085);
            let disk_label = GetDlgItem(hwnd, 2049);
            let gpu_label = GetDlgItem(hwnd, 2083);
            let cpu_usage = GetDlgItem(hwnd, 2037);
            let cpu_temp = GetDlgItem(hwnd, 2041);
            let mem_usage = GetDlgItem(hwnd, 2038);
            let disk_usage = GetDlgItem(hwnd, 2039);
            let disk_temp = GetDlgItem(hwnd, 2046);
            let gpu_usage = GetDlgItem(hwnd, 2040);
            let gpu_temp = GetDlgItem(hwnd, 2047);
            let net_check = GetDlgItem(hwnd, 2036);
            let net_up = GetDlgItem(hwnd, 2044);
            let net_down = GetDlgItem(hwnd, 2045);
            let refresh_edit = GetDlgItem(hwnd, 2043);
            let search_rect = rect_of(search_check);
            let version_rect = rect_of(version_check);
            assert_eq!(search_rect.top, version_rect.top, "2025 与 2034 同一行");
            assert!(search_rect.left >= version_rect.right);
            // Date format controls share one row in the clock section.
            let date_label_rect = rect_of(date_label);
            let date_combo_rect = rect_of(date_combo);
            let seconds_rect = rect_of(seconds_check);
            assert_eq!(date_label_rect.top, date_combo_rect.top);
            assert_eq!(date_combo_rect.top, seconds_rect.top);
            assert!(date_label_rect.right < date_combo_rect.left);
            assert!(date_combo_rect.right < seconds_rect.left);
            // Unified monitor columns v2.9.9 (#5196/#5214/#5227):
            // label x=224 w=44 | capsule x=272 w=120 | 占用 x=404 | 温度 x=504.
            let content_left = rect_of(cpu_label).left;
            let content_top = rect_of(cpu_label).top - scale(344, 96);
            for (label, cap_en, cap_zh, usage, temp) in [
                (cpu_label, cpu_cap_en, cpu_cap_zh, cpu_usage, Some(cpu_temp)),
                (mem_label, mem_cap_en, mem_cap_zh, mem_usage, None),
                (disk_label, disk_cap_en, disk_cap_zh, disk_usage, Some(disk_temp)),
                (gpu_label, gpu_cap_en, gpu_cap_zh, gpu_usage, Some(gpu_temp)),
            ] {
                let label_rect = rect_of(label);
                let en_rect = rect_of(cap_en);
                let zh_rect = rect_of(cap_zh);
                let usage_rect = rect_of(usage);
                assert_eq!(label_rect.left - content_left, 0);
                assert_eq!(label_rect.right - label_rect.left, scale(44, 96));
                assert_eq!(en_rect.left - content_left, scale(48, 96));
                assert_eq!(en_rect.right - en_rect.left, scale(60, 96));
                assert_eq!(zh_rect.left, en_rect.right, "capsule halves touch");
                assert_eq!(zh_rect.right - zh_rect.left, scale(60, 96));
                assert_eq!(en_rect.top, usage_rect.top);
                assert_eq!(zh_rect.top, usage_rect.top);
                assert_eq!(usage_rect.left - content_left, scale(180, 96));
                assert_eq!(usage_rect.right - usage_rect.left, scale(92, 96));
                assert_eq!(settings_control_text(usage), "占用");
                if let Some(temp) = temp {
                    let temp_rect = rect_of(temp);
                    assert_eq!(temp_rect.top, usage_rect.top);
                    assert_eq!(temp_rect.left - content_left, scale(280, 96));
                    assert_eq!(temp_rect.right - temp_rect.left, scale(92, 96));
                    assert_eq!(settings_control_text(temp), "温度");
                }
            }
            assert_eq!(settings_control_text(mem_label), "内存");
            // Network row checkboxes align with the two shared check columns.
            let net_rect = rect_of(net_check);
            let up_rect = rect_of(net_up);
            let down_rect = rect_of(net_down);
            assert_eq!(up_rect.top, net_rect.top);
            assert_eq!(down_rect.top, net_rect.top);
            assert_eq!(up_rect.left - content_left, scale(180, 96));
            assert_eq!(down_rect.left - content_left, scale(280, 96));
            assert_eq!(up_rect.right - up_rect.left, scale(92, 96));
            assert_eq!(down_rect.right - down_rect.left, scale(92, 96));
            assert!(net_rect.right < up_rect.left);
            // Pickers: both x=272..876 on their own rows directly below 硬盘/GPU.
            let disk_combo_rect = rect_of(disk_combo);
            let gpu_combo_rect = rect_of(gpu_combo);
            assert!(disk_combo_rect.top > rect_of(disk_temp).bottom);
            assert_eq!(disk_combo_rect.left - content_left, scale(48, 96));
            assert_eq!(disk_combo_rect.right - content_left, scale(652, 96));
            assert_eq!(disk_combo_rect.right - disk_combo_rect.left, scale(604, 96));
            assert!(gpu_combo_rect.top > rect_of(gpu_temp).bottom);
            assert_eq!(gpu_combo_rect.left - content_left, scale(48, 96));
            assert_eq!(gpu_combo_rect.right - content_left, scale(652, 96));
            assert_eq!(gpu_combo_rect.right - gpu_combo_rect.left, scale(604, 96));
            assert_eq!(disk_combo_rect.left, gpu_combo_rect.left);
            assert_eq!(disk_combo_rect.right, gpu_combo_rect.right);
            // Vertical order: CPU -> 内存 -> 硬盘 -> 显示硬盘 -> GPU -> 显示显卡 -> 刷新.
            let order = [
                rect_of(cpu_usage).top,
                rect_of(mem_usage).top,
                rect_of(disk_usage).top,
                disk_combo_rect.top,
                rect_of(gpu_usage).top,
                gpu_combo_rect.top,
                rect_of(refresh_edit).top,
            ];
            assert!(order.windows(2).all(|pair| pair[0] < pair[1]), "order {order:?}");
            assert_eq!(rect_of(refresh_edit).left - content_left, scale(180, 96));
            assert!(rect_of(refresh_edit).bottom - content_top <= scale(600, 96));
            // Clicking a capsule half saves that item's own label language
            // immediately; the two halves derive their selected state from the
            // saved config. Also verify the date format combo and 显示秒.
            {
                let capsule_dir = std::env::temp_dir().join(format!(
                    "laideskla-settings-capsule-test-{}",
                    std::process::id()
                ));
                let _ = fs::remove_dir_all(&capsule_dir);
                let _ = fs::create_dir_all(&capsule_dir);
                let previous_dir = std::env::var_os("LAIDESKLA_CONFIG_DIR");
                std::env::set_var("LAIDESKLA_CONFIG_DIR", &capsule_dir);
                let document = ConfigDocument::load_default();
                match previous_dir {
                    Some(value) => std::env::set_var("LAIDESKLA_CONFIG_DIR", value),
                    None => std::env::remove_var("LAIDESKLA_CONFIG_DIR"),
                }
                settings_state().config = document;
                let config_file = settings_state()
                    .config
                    .source()
                    .expect("temp config document must have a source")
                    .to_path_buf();
                let saved = |key: &str| -> String {
                    fs::read_to_string(&config_file)
                        .ok()
                        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
                        .and_then(|value| value.get(key).cloned())
                        .and_then(|value| match value {
                            serde_json::Value::String(text) => Some(text),
                            other => Some(other.to_string()),
                        })
                        .unwrap_or_default()
                };
                assert_eq!(settings_state().config.monitor_item_label_lang("cpu"), "en");
                assert!(settings_capsule_selected(2087) && !settings_capsule_selected(2187));
                assert!(settings_capsule_selected(2084) && !settings_capsule_selected(2184));
                assert!(settings_capsule_selected(2088) && !settings_capsule_selected(2188));
                assert!(settings_capsule_selected(2089) && !settings_capsule_selected(2189));
                // Click MEM -> 内存 (right half 2184).
                SendMessageW(
                    hwnd,
                    WM_COMMAND,
                    (BN_CLICKED << 16) | 2184,
                    mem_cap_zh as LPARAM,
                );
                pump_messages(40);
                assert_eq!(settings_state().config.monitor_item_label_lang("mem"), "zh");
                assert_eq!(settings_state().config.monitor_item_label_lang("cpu"), "en");
                assert_eq!(settings_state().config.monitor_item_label_lang("gpu"), "en");
                assert!(settings_capsule_selected(2184) && !settings_capsule_selected(2084));
                assert_eq!(saved("memLabel"), "zh");
                // Click GPU -> 显卡 (right half 2189), DISK -> 硬盘 (2188), CPU -> CPU zh (2187).
                for (half_id, control, item, key) in [
                    (2189, gpu_cap_zh, "gpu", "gpuLabel"),
                    (2188, disk_cap_zh, "disk", "diskLabel"),
                    (2187, cpu_cap_zh, "cpu", "cpuLabel"),
                ] {
                    SendMessageW(
                        hwnd,
                        WM_COMMAND,
                        (BN_CLICKED << 16) | half_id,
                        control as LPARAM,
                    );
                    pump_messages(40);
                    assert_eq!(settings_state().config.monitor_item_label_lang(item), "zh");
                    assert_eq!(saved(key), "zh");
                }
                // Independent switch back: CPU -> left half 2087 => en only for CPU.
                SendMessageW(
                    hwnd,
                    WM_COMMAND,
                    (BN_CLICKED << 16) | 2087,
                    cpu_cap_en as LPARAM,
                );
                pump_messages(40);
                assert_eq!(settings_state().config.monitor_item_label_lang("cpu"), "en");
                assert_eq!(settings_state().config.monitor_item_label_lang("mem"), "zh");
                assert_eq!(settings_state().config.monitor_item_label_lang("gpu"), "zh");
                assert_eq!(settings_state().config.monitor_item_label_lang("disk"), "zh");
                assert_eq!(saved("cpuLabel"), "en");
                // Date format combo: select ymd_zh (index 3) and save immediately.
                SendMessageW(date_combo, CB_SETCURSEL, 3, 0);
                SendMessageW(
                    hwnd,
                    WM_COMMAND,
                    (CBN_SELCHANGE << 16) | settings_layout::DATE_FORMAT_COMBO,
                    date_combo as LPARAM,
                );
                pump_messages(40);
                assert_eq!(settings_state().config.date_format(), "ymd_zh");
                assert_eq!(saved("dateFormat"), "ymd_zh");
                SendMessageW(date_combo, CB_SETCURSEL, 0, 0);
                SendMessageW(
                    hwnd,
                    WM_COMMAND,
                    (CBN_SELCHANGE << 16) | settings_layout::DATE_FORMAT_COMBO,
                    date_combo as LPARAM,
                );
                pump_messages(40);
                assert_eq!(settings_state().config.date_format(), "dot");
                // 显示秒 checkbox (2028) toggles and saves immediately.
                assert!(!settings_state().config.show_seconds());
                SendMessageW(
                    hwnd,
                    WM_COMMAND,
                    (BN_CLICKED << 16) | settings_layout::SHOW_SECONDS_CHECK,
                    seconds_check as LPARAM,
                );
                pump_messages(40);
                assert!(settings_state().config.show_seconds());
                assert_eq!(saved("showSeconds"), "true");
                let _ = fs::remove_dir_all(&capsule_dir);
            }
            // Apply the largest sizes in memory, rebuild the navigation and every
            // page, and verify each control's text still fits its slot when
            // measured at 150% DPI (the layout itself stays in DIPs and scales
            // linearly).
            {
                let mut s = settings_state();
                s.config.set_settings_font_size(SETTINGS_FONT_MAX);
                s.config.set_topbar_font_size(TOPBAR_FONT_MAX);
            }
            clear_child_controls(
                hwnd,
                SETTINGS_NAV_BASE,
                SETTINGS_NAV_BASE + SETTINGS_PAGE_COUNT,
            );
            build_settings_nav(hwnd);
            for index in 0..SETTINGS_PAGE_COUNT {
                let nav = GetDlgItem(hwnd, (SETTINGS_NAV_BASE + index) as i32);
                assert!(!nav.is_null(), "max-font nav button {index} missing");
                let label = settings_control_text(nav);
                let used = measure_text_px(144, SETTINGS_FONT_MAX, FONT_NORMAL, &label);
                let available = scale(162 - 18, 144);
                assert!(
                    used <= available,
                    "150% dpi nav button {index} text {label:?} needs {used}px > {available}px"
                );
            }
            for page in 0..laideskla::settings_layout::PAGE_COUNT {
                rebuild_settings_page(hwnd, page);
                UpdateWindow(hwnd);
                pump_messages(40);
                for slot in laideskla::settings_layout::page_slots(page) {
                    let control = GetDlgItem(hwnd, slot.id as i32);
                    assert!(
                        !control.is_null(),
                        "max font page {page} slot {} missing after rebuild",
                        slot.id
                    );
                    let label = settings_control_text(control);
                    if label.is_empty() {
                        continue;
                    }
                    // Edit fields hold user data (paths, intervals) and scroll
                    // horizontally (ES_AUTOHSCROLL); their content is not a
                    // layout label, so width overflow there is expected.
                    if slot.kind == laideskla::settings_layout::SlotKind::Edit {
                        continue;
                    }
                    let (_, size, weight) = settings_text_style(slot.id);
                    let inset_dip = match slot.kind {
                        laideskla::settings_layout::SlotKind::Check => 29,
                        laideskla::settings_layout::SlotKind::Capsule => 8,
                        laideskla::settings_layout::SlotKind::Button => 12,
                        laideskla::settings_layout::SlotKind::Combo => 10,
                        laideskla::settings_layout::SlotKind::Edit => 8,
                        laideskla::settings_layout::SlotKind::Label => 0,
                    };
                    // A capsule slot spans both 60 DIP halves; its text is drawn
                    // inside one half, so measure against the half width.
                    let slot_w = if slot.kind == laideskla::settings_layout::SlotKind::Capsule {
                        slot.w / 2
                    } else {
                        slot.w
                    };
                    let available_px = scale((slot_w - inset_dip).max(1), 144);
                    let used_px = measure_text_px(144, size, weight, &label);
                    assert!(
                        used_px <= available_px,
                        "150% dpi max font: page {page} slot {} text {label:?} needs {used_px}px > {available_px}px",
                        slot.id
                    );
                    if slot.kind == laideskla::settings_layout::SlotKind::Capsule {
                        let right_id = slot.id + laideskla::settings_layout::CAPSULE_RIGHT_OFFSET;
                        let right = GetDlgItem(hwnd, right_id as i32);
                        assert!(!right.is_null(), "capsule right half {right_id} missing");
                        let right_label = settings_control_text(right);
                        let used_right = measure_text_px(144, size, weight, &right_label);
                        assert!(
                            used_right <= available_px,
                            "150% dpi max font: page {page} capsule {right_id} text {right_label:?} needs {used_right}px > {available_px}px"
                        );
                    }
                }
            }
            // v2.9.7 (#5142): toggling showSearch calls refresh_topbar_fonts, which
            // must show/hide the real search EDIT child window. Use a real child
            // EDIT as the search box and the settings window as the bar handle.
            let search_edit = CreateWindowExW(
                0,
                wide("EDIT").as_ptr(),
                wide("").as_ptr(),
                WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL as u32,
                0,
                0,
                scale(BAR_SEARCH_W, 96),
                scale(22, 96),
                hwnd,
                0usize as *mut c_void,
                instance,
                null(),
            );
            assert!(!search_edit.is_null(), "test search edit not created");
            {
                let mut s = state().lock().unwrap();
                s.bar_hwnd = hwnd;
                s.search_hwnd = search_edit;
                s.config.set_show_search(true);
            }
            refresh_topbar_fonts();
            pump_messages(40);
            assert!(
                IsWindowVisible(search_edit) != 0,
                "showSearch=true must show the search edit"
            );
            state().lock().unwrap().config.set_show_search(false);
            refresh_topbar_fonts();
            pump_messages(40);
            assert!(
                IsWindowVisible(search_edit) == 0,
                "showSearch=false must hide the search edit"
            );
            {
                let mut s = state().lock().unwrap();
                s.config.set_show_search(true);
            }
            refresh_topbar_fonts();
            pump_messages(40);
            assert!(
                IsWindowVisible(search_edit) != 0,
                "showSearch=true again must show the search edit"
            );
            DestroyWindow(search_edit);
            {
                let mut s = state().lock().unwrap();
                s.search_hwnd = null_mut();
                s.bar_hwnd = null_mut();
            }
            DestroyWindow(hwnd);
            pump_messages(100);
            assert!(settings_state().settings_hwnd.is_null());
            // v2.9.6 disk details popup: opens below the bar, paints its empty
            // state (no snapshot yet) and closes through destroy_disk_popup.
            let _ = register_class(instance, CLASS_DISK, Some(disk_popup_proc));
            show_disk_popup(scale(400, 96));
            pump_messages(80);
            let disk_popup = state().lock().unwrap().disk_popup_hwnd;
            assert!(!disk_popup.is_null(), "disk popup handle was not stored");
            UpdateWindow(disk_popup);
            pump_messages(40);
            destroy_disk_popup(disk_popup);
            pump_messages(80);
            assert!(
                state().lock().unwrap().disk_popup_hwnd.is_null(),
                "disk popup handle must clear on destroy"
            );
        }
    }

    #[test]
    fn traffic_popup_height_covers_title_totals_and_every_nic() {
        assert_eq!(traffic_popup_height_dip(0), 212);
        assert_eq!(traffic_popup_height_dip(1), 212);
        assert_eq!(traffic_popup_height_dip(3), 304);
        assert!(traffic_popup_height_dip(3) > traffic_popup_height_dip(1));
    }

    #[test]
    fn gpu_popup_height_covers_header_and_every_adapter() {
        assert_eq!(gpu_popup_height_dip(0), 182);
        assert_eq!(gpu_popup_height_dip(1), 182);
        assert_eq!(gpu_popup_height_dip(2), 228);
        assert_eq!(gpu_popup_height_dip(3), 274);
        assert!(gpu_popup_height_dip(3) > gpu_popup_height_dip(1));
        // Same 46 DIP row stride as the detailed-traffic popup.
        assert_eq!(traffic_popup_height_dip(2) - traffic_popup_height_dip(1), 46);
        assert_eq!(gpu_popup_height_dip(2) - gpu_popup_height_dip(1), 46);
    }

    #[test]
    fn disk_popup_height_covers_header_rates_and_every_volume() {
        assert_eq!(disk_popup_height_dip(0), 212);
        assert_eq!(disk_popup_height_dip(1), 212);
        assert_eq!(disk_popup_height_dip(2), 258);
        assert_eq!(disk_popup_height_dip(3), 304);
        assert!(disk_popup_height_dip(3) > disk_popup_height_dip(1));
        // Same 46 DIP row stride as the detailed-traffic and GPU popups.
        assert_eq!(disk_popup_height_dip(2) - disk_popup_height_dip(1), 46);
    }

    #[test]
    fn topbar_review_button_removed_and_monitor_band_follows_partitions() {
        // The monitor band starts 8 DIP right of the last partition button and
        // ends 8 DIP before the font-scaled version slot.
        let expected = BAR_BTN_X + 2 * BAR_BTN_STEP + BAR_BTN_W + BAR_MONITOR_GAP_DIP;
        assert_eq!(
            BAR_PARTITIONS_RIGHT_DIP,
            BAR_BTN_X + 2 * BAR_BTN_STEP + BAR_BTN_W
        );
        for base in TOPBAR_FONT_MIN..=TOPBAR_FONT_MAX {
            assert_eq!(bar_monitor_left(1920, 96, base), expected);
            assert!(bar_monitor_left(1920, 96, base) > BAR_PARTITIONS_RIGHT_DIP);
        }
        // v2.9.9 (#5273/#5276/#5284): year formats and seconds widen the clock
        // slot and push the whole right cluster / monitor band left together.
        for base in TOPBAR_FONT_MIN..=TOPBAR_FONT_MAX {
            let dot = monitor_bar::topbar_clock_width(base, false, monitor_bar::DateFormat::Dot, false);
            let ymd = monitor_bar::topbar_clock_width(base, false, monitor_bar::DateFormat::YmdZh, false);
            let secs = monitor_bar::topbar_clock_width(base, false, monitor_bar::DateFormat::Dot, true);
            let all = monitor_bar::topbar_clock_width(base, true, monitor_bar::DateFormat::YmdZh, true);
            assert_eq!(ymd - dot, (48 * base + 6) / 13, "year format width at base {base}");
            assert_eq!(secs - dot, (28 * base + 6) / 13, "seconds width at base {base}");
            assert!(ymd > dot && secs > dot);
            if base == 13 {
                assert!(ymd - dot >= 40 && secs - dot >= 28);
            }
            assert!(all > ymd && all > secs);
            let right_dot = bar_monitor_right(1920, 96, base, false, monitor_bar::DateFormat::Dot, false, true);
            let right_all = bar_monitor_right(1920, 96, base, true, monitor_bar::DateFormat::YmdZh, true, true);
            assert_eq!(right_dot - right_all, all - dot);
            let left = bar_monitor_left(1920, 96, base);
            assert!(right_all > left, "clock must never overlap the monitor band");
        }
        // 100% and 150% DPI: the monitor band fits between partition buttons
        // and version slot for every clock style, with the search box shown or
        // hidden, and the fixed-width line is centred in it.
        let formats = [
            monitor_bar::DateFormat::Dot,
            monitor_bar::DateFormat::YmdZh,
        ];
        for (width, dpi) in [(1920, 96), (2560, 144)] {
            for base in [TOPBAR_FONT_MIN, 13, TOPBAR_FONT_MAX] {
                for date_format in formats {
                    for show_seconds in [false, true] {
                        for twelve_hour in [false, true] {
                            let left = bar_monitor_left(width, dpi, base);
                            for show_search in [true, false] {
                                let right = bar_monitor_right(
                                    width,
                                    dpi,
                                    base,
                                    twelve_hour,
                                    date_format,
                                    show_seconds,
                                    show_search,
                                );
                                assert!(
                                    right > left + 200,
                                    "width={width} dpi={dpi} base={base} twelve_hour={twelve_hour} date={date_format:?} seconds={show_seconds} show_search={show_search}: right={right} left={left}"
                                );
                                let band_left_px = scale(left, dpi);
                                let band_right_px = scale(right, dpi);
                                let total_px = scale(360, dpi);
                                let start = monitor_bar::centered_offset(
                                    band_left_px,
                                    band_right_px,
                                    total_px,
                                );
                                let left_gap = start - band_left_px;
                                let right_gap = band_right_px - (start + total_px);
                                assert!(start >= band_left_px);
                                assert!(start + total_px <= band_right_px);
                                assert!(
                                    (left_gap - right_gap).abs() <= 1,
                                    "not centred: width={width} dpi={dpi} base={base} twelve_hour={twelve_hour} date={date_format:?} seconds={show_seconds} show_search={show_search} left_gap={left_gap} right_gap={right_gap}"
                                );
                            }
                            // Hiding the search box releases its BAR_SEARCH_W band
                            // plus the 8 DIP gap before 工作分区 to the monitor line.
                            let with_search = bar_monitor_right(
                                width,
                                dpi,
                                base,
                                twelve_hour,
                                date_format,
                                show_seconds,
                                true,
                            );
                            let without_search = bar_monitor_right(
                                width,
                                dpi,
                                base,
                                twelve_hour,
                                date_format,
                                show_seconds,
                                false,
                            );
                            assert_eq!(without_search - with_search, BAR_SEARCH_W + 8);
                            let work_x = bar_work_x(
                                width,
                                dpi,
                                base,
                                twelve_hour,
                                date_format,
                                show_seconds,
                            );
                            assert_eq!(
                                without_search,
                                bar_version_x(
                                    width,
                                    dpi,
                                    base,
                                    twelve_hour,
                                    date_format,
                                    show_seconds,
                                    false,
                                ) - BAR_MONITOR_GAP_DIP
                            );
                            assert!(without_search < work_x - BAR_MONITOR_GAP_DIP);
                            assert_eq!(
                                bar_version_x(
                                    width,
                                    dpi,
                                    base,
                                    twelve_hour,
                                    date_format,
                                    show_seconds,
                                    false,
                                ),
                                work_x - monitor_bar::topbar_version_slot(base)
                            );
                            assert_eq!(
                                bar_version_x(
                                    width,
                                    dpi,
                                    base,
                                    twelve_hour,
                                    date_format,
                                    show_seconds,
                                    true,
                                ),
                                bar_search_x(
                                    width,
                                    dpi,
                                    base,
                                    twelve_hour,
                                    date_format,
                                    show_seconds,
                                ) - monitor_bar::topbar_version_slot(base)
                            );
                        }
                    }
                }
            }
        }
        // The left-label hit area ends before the partition buttons and never
        // overlaps the monitor band (no separate review-button region).
        let label_limit = BAR_BTN_X - 8;
        assert!(label_limit < BAR_BTN_X);
        assert!(expected > label_limit);
    }

    #[test]
    fn partition_buttons_fit_number_badge_and_four_cjk_glyphs_at_max_font() {
        // v2.9.9 (#5240/#5249/#5257): badge 15 DIP at 5 DIP from the left edge,
        // 4 DIP gap, then the title. Both the 2/3/4 buttons and 工作分区 (5) must
        // fit four CJK glyphs at the 16 DIP maximum top-bar font.
        assert_eq!(BAR_BADGE_SIZE_DIP, 15);
        assert_eq!(BAR_BADGE_LEFT_DIP, 5);
        assert_eq!(BAR_BADGE_GAP_DIP, 4);
        let text_left = BAR_BADGE_LEFT_DIP + BAR_BADGE_SIZE_DIP + BAR_BADGE_GAP_DIP;
        let cjk_worst = 4 * TOPBAR_FONT_MAX;
        for (name, width) in [("partition", BAR_BTN_W), ("work", BAR_WORK_W)] {
            let available = width - text_left;
            assert!(
                available >= cjk_worst,
                "{name} button leaves {available} DIP after the badge but 4 CJK glyphs need {cjk_worst}"
            );
        }
        // 2 DIP gap between neighbouring partition buttons, like before.
        assert!(BAR_BTN_STEP > BAR_BTN_W);
        assert!(BAR_BTN_STEP - BAR_BTN_W >= 2);
        // Work button also fits the lock glyph at the 16 DIP maximum font.
        assert!(BAR_WORK_W - text_left >= cjk_worst + 4 + 18);
    }

    #[test]
    fn monitor_menu_lists_independent_switches_with_checkmarks() {
        let mut config = ConfigDocument::from_value(serde_json::json!({}));
        config.set_monitor_item("cpuTemperature", false);
        config.set_monitor_item("gpuTemperature", false);
        let items = config.monitor_items();
        let entries = monitor_menu_entries(&items, true);
        let labels: Vec<&str> = entries.iter().filter_map(MenuEntry::label).collect();
        assert_eq!(
            labels,
            vec![
                "网速/流量",
                "CPU 占用",
                "CPU 温度",
                "内存占用",
                "硬盘占用",
                "硬盘温度",
                "GPU 占用",
                "GPU 温度",
                "关闭系统监控",
                "打开状态栏设置",
            ]
        );
        let checked = |id: u32| -> Option<bool> {
            entries.iter().find_map(|entry| match entry {
                MenuEntry::Item {
                    id: item_id,
                    checked,
                    ..
                } if *item_id == id => *checked,
                _ => None,
            })
        };
        assert_eq!(checked(MONITOR_MENU_CPU), Some(true));
        assert_eq!(checked(MONITOR_MENU_CPU_TEMP), Some(false));
        assert_eq!(checked(MONITOR_MENU_DISK_TEMP), Some(true));
        assert_eq!(checked(MONITOR_MENU_GPU_TEMP), Some(false));
        assert_eq!(checked(MONITOR_MENU_TOGGLE_MONITOR), None);
        // Monitor menu ids never collide with the shared tray menu ids.
        for id in entries.iter().filter_map(MenuEntry::id) {
            assert!(!(0x5001..=0x5009).contains(&id), "id collision {id:#x}");
        }
        let hidden = monitor_menu_entries(&items, false);
        assert!(hidden
            .iter()
            .filter_map(MenuEntry::label)
            .any(|label| label == "打开系统监控"));
    }

    /// Width in physical pixels of `label` drawn with Segoe UI at `dpi`.
    unsafe fn measure_text_px(dpi: u32, size_dip: i32, weight: i32, label: &str) -> i32 {
        let dc = GetDC(null_mut_hwnd());
        assert!(!dc.is_null(), "screen DC unavailable");
        let old = SelectObject(dc, ui_font(dpi, size_dip, weight) as _);
        let width = text_width(dc, label);
        SelectObject(dc, old);
        ReleaseDC(null_mut_hwnd(), dc);
        width
    }
}
