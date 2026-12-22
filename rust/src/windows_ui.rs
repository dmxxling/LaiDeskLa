#![cfg(windows)]

use crate::bounded_cache::BoundedCache;
use crate::theme;
use crate::win32_host;
use crate::win32_icon_repair;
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
use laideskla::monitor::chart as monitor_chart;
use laideskla::monitor::repaint::{monitor_update_plan, BackBufferState};
use laideskla::native_zone::{self as nz, shell_host};
use laideskla::partitions::{scan_block, scan_blocks};
use laideskla::pill_board;
use laideskla::recovery::{
    classify_taskbar_created, recovery_attempt_allowed, recovery_log_fields, RecoveryTrigger,
    TaskbarCreatedDisposition, MAX_RECOVERY_ATTEMPTS,
};
use laideskla::settings_layout;
use laideskla::ui_watchdog;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::ffi::c_void;
use std::fs;
use std::mem::zeroed;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::atomic::{
    AtomicBool, AtomicI32, AtomicIsize, AtomicU32, AtomicU64, AtomicUsize, Ordering,
};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, ClientToScreen, CreateCompatibleBitmap, CreateCompatibleDC,
    CreateDIBSection, CreateFontW, CreatePen, CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW,
    Ellipse, EndPaint, FillRect, GdiFlush, GetDC,
    GetGlyphOutlineW, GetSysColor, GetTextExtentPoint32W, GetTextMetricsW, InvalidateRect, Polygon,
    ReleaseDC, RoundRect, ScreenToClient, SelectObject, SetBkColor, SetBkMode, SetTextColor,
    AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    BLENDFUNCTION, CLEARTYPE_QUALITY, COLOR_DESKTOP, DEFAULT_CHARSET, DIB_RGB_COLORS, DT_CENTER,
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER,
    GGO_METRICS, GLYPHMETRICS, HBITMAP, HBRUSH, HDC, HFONT, HGDIOBJ, PAINTSTRUCT, SRCCOPY,
    TEXTMETRICW, TRANSPARENT,
};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, GetGuiResources, GetProcessHandleCount, ResetEvent,
    WaitForSingleObject,
};
use windows_sys::Win32::System::IO::{GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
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
    SHBrowseForFolderW, SHGetFileInfoW, SHGetFolderPathW, SHGetPathFromIDListW, ShellExecuteW,
    ABN_POSCHANGED, BFFM_INITIALIZED, BFFM_SETSELECTIONW, BIF_EDITBOX, BIF_NEWDIALOGSTYLE,
    BIF_RETURNONLYFSDIRS, BROWSEINFOW, CSIDL_DESKTOPDIRECTORY, SHFILEINFOW, SHGFI_ICON,
    SHGFI_LARGEICON, SHGFP_TYPE_CURRENT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow, DispatchMessageW,
    DrawIconEx, EnumChildWindows, FindWindowW, GetClassNameW, GetClientRect,
    GetCursorPos, GetDlgCtrlID, GetDlgItem, GetForegroundWindow, GetMessageW, GetParent,
    GetSystemMetrics, GetWindow, GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW,
    GetWindowTextW, IsChild, IsWindow, IsWindowVisible, KillTimer, MessageBoxW, MoveWindow,
    PostMessageW, PostQuitMessage, RegisterClassW, SendMessageW, SetForegroundWindow,
    SetLayeredWindowAttributes, SetParent, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    TranslateMessage, UpdateLayeredWindow, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, DI_NORMAL,
    ES_AUTOHSCROLL, EVENT_OBJECT_REORDER, EVENT_SYSTEM_FOREGROUND, GWLP_WNDPROC, GWL_EXSTYLE,
    GWL_STYLE, GW_CHILD, GW_HWNDNEXT, GW_HWNDPREV, HTCLIENT, HWND_TOP, HWND_TOPMOST,
    LBS_HASSTRINGS,
    LBS_NOINTEGRALHEIGHT, LBS_NOTIFY, LWA_ALPHA, MB_ICONERROR, MB_ICONWARNING, MB_OK, MB_YESNO,
    MINMAXINFO, MSG, SM_CXSCREEN, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOREDRAW,
    SWP_NOSENDCHANGING, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE, SW_SHOW, SW_SHOWNA,
    SW_SHOWNORMAL, ULW_ALPHA, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_ACTIVATE,
    WM_CLOSE, WM_COMMAND, WM_CREATE, WM_CTLCOLORBTN, WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX,
    WM_CTLCOLORSTATIC, WM_DESTROY, WM_DISPLAYCHANGE, WM_DRAWITEM, WM_ENDSESSION, WM_ERASEBKGND,
    WM_HOTKEY, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_NCHITTEST, WM_NOTIFY, WM_PAINT, WM_QUERYENDSESSION, WM_RBUTTONUP,
    WM_SETTINGCHANGE, WM_SIZE, WM_TIMER, WM_WINDOWPOSCHANGED, WS_CAPTION, WS_CHILD,
    WS_EX_CLIENTEDGE, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_MAXIMIZEBOX,
    WS_MINIMIZEBOX, WS_OVERLAPPED, WS_POPUP, WS_SYSMENU, WS_TABSTOP, WS_THICKFRAME, WS_VISIBLE,
    WS_VSCROLL,
};

#[link(name = "user32")]
unsafe extern "system" {
    fn SetCapture(hwnd: HWND) -> HWND;
    fn GetCapture() -> HWND;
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
/// Set once the top bar's first frame is on screen; only then are the native
/// Shell views attached inside their host windows, so the cold start never
/// blocks the status bar's first paint (v2.10.0).
static NATIVE_VIEWS_READY: AtomicBool = AtomicBool::new(false);
/// Solid/fallback background colour of the native zone hosts; follows the
/// active dark/light palette (dark keeps the accepted #252c28 tint).
fn zone_color() -> u32 {
    pal().box_bg.unwrap_or(0x0028_2c25)
}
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
/// v2.10.19: grayscale-antialiased font cache keyed by physical pixel height
/// (the taskbar-left layered canvas fills the real taskbar rows). ClearType is
/// never used: glyph masks are composited into the premultiplied ARGB canvas.
type FontAaKey = (i32, i32);
static FONT_AA_CACHE: OnceLock<Mutex<HashMap<FontAaKey, usize>>> = OnceLock::new();
unsafe fn ui_font_aa_px(font_px: i32, weight: i32) -> HFONT {
    let font_px = font_px.max(1);
    let cache = FONT_AA_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut cache = cache.lock().unwrap();
    if let Some(font) = cache.get(&(font_px, weight)) {
        return *font as HFONT;
    }
    let font = CreateFontW(
        -font_px,
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        0,
        0,
        ANTIALIASED_QUALITY as u32,
        0,
        wide(FONT_FACE).as_ptr(),
    );
    cache.insert((font_px, weight), font as usize);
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
const WM_CAPTURECHANGED: u32 = 0x0215;
/// v2.10.18: activation / z-order re-assert trigger for the taskbar-left bar.
const WM_ACTIVATEAPP: u32 = 0x001c;
/// `WM_INITMENUPOPUP` (0x0117): sent to the owner window right before a popup
/// menu is shown; v2.10.5 themes the `#32768` menu window on this message.
const WM_INITMENUPOPUP: u32 = 0x0117;
const MK_SHIFT: usize = 0x0004;
const MK_CONTROL: usize = 0x0008;
const CLASS_BAR: &str = "LaiDeskLaRustTopBarV22";
/// v2.10.35: disposable taskbar-left status-bar surface embedded as a
/// `WS_CHILD` of Explorer's `Shell_TrayWnd` (same window proc as the bar).
const CLASS_TASKBAR_PANEL: &str = "LaiDeskLaRustTaskbarPanelV21035";
const CLASS_BOX: &str = "LaiDeskLaRustFenceBoxV22";
const CLASS_SETTINGS: &str = "LaiDeskLaRustSettingsV25";
const CLASS_SEARCH: &str = "LaiDeskLaRustSearchV26";
const CLASS_OVERFLOW: &str = "LaiDeskLaRustOverflowV27";
const CLASS_TRAFFIC: &str = "LaiDeskLaRustTrafficV294";
const CLASS_GPU: &str = "LaiDeskLaRustGpuV294";
const CLASS_DISK: &str = "LaiDeskLaRustDiskV296";
const CLASS_CPU: &str = "LaiDeskLaRustCpuV21025";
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
    bar_clock_x(
        screen_width,
        dpi,
        font_base,
        twelve_hour,
        date_format,
        show_seconds,
    ) - 8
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
    bar_work_x(
        screen_width,
        dpi,
        font_base,
        twelve_hour,
        date_format,
        show_seconds,
    ) - 8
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
        bar_search_x(
            screen_width,
            dpi,
            font_base,
            twelve_hour,
            date_format,
            show_seconds,
        )
    } else {
        bar_work_x(
            screen_width,
            dpi,
            font_base,
            twelve_hour,
            date_format,
            show_seconds,
        )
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
        bar_work_x(
            screen_width,
            dpi,
            font_base,
            twelve_hour,
            date_format,
            show_seconds,
        ),
        dpi,
    ) && x < scale(
        bar_work_x(
            screen_width,
            dpi,
            font_base,
            twelve_hour,
            date_format,
            show_seconds,
        ) + BAR_WORK_W,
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
    /// v2.10.25: CPU details popup (CPU usage, temperature and curve).
    cpu_popup_hwnd: HWND,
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

/// v2.10.33: greppable restart-comparison stamp for the real-device check
/// (`startup-ts: stage=process-start|first-frame|zones-ready …`). The line is
/// prefixed with the local wall-clock timestamp by the log writer and also
/// carries `elapsed_ms` since `main()`'s first line.
pub fn log_startup_ts(stage: &str, origin: Instant, detail: &str) {
    let detail = if detail.is_empty() {
        String::new()
    } else {
        format!(" {detail}")
    };
    log_error(&format!(
        "startup-ts: stage={stage} elapsed_ms={:.1}{detail}",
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
    let work_bottom_raw = work_area_bottom(width);
    let taskbar_top_raw = unsafe { probe_taskbar().map(|probe| probe.rect.1) };
    let bottom = monitor_bar::resolve_layout_bottom(work_bottom_raw, taskbar_top_raw);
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
    log_error(&format!(
        "startup: layout bottom={bottom} work_area_bottom={work_bottom_raw} taskbar_top={taskbar_top_raw:?} gap_guard_px={}",
        bottom - work_bottom_raw
    ));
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
    // v2.10.0 native Shell zones: the UI thread needs OLE initialized before
    // any IShellView is created (the owner-drawn boxes used to do this through
    // their drop target; native views skip that path).
    let _ = win32_shell::initialize_probe_com();
    shell_host::configure(
        config.zone_alpha(),
        zone_color(),
        theme::is_dark(),
        log_error,
        startup_origin,
    );
    laideskla::native_zone::shell_menu::load_overrides(config.shell_context_menu_overrides());
    log_error(&format!(
        "native zones: configured alpha={} color=0x{:08x} positions=\"{}\"",
        config.zone_alpha(),
        zone_color(),
        unsafe { shell_host::positions_path() }.display()
    ));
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
                    short_title: String::new(),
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
    let initial_top_reserve = if config.show_topbar() && !config.top_bar_on_taskbar_left() {
        bar_height
    } else {
        0
    };
    let layout = DesktopLayout::primary(width, initial_top_reserve, bottom, dpi);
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
            cpu_popup_hwnd: null_mut(),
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
/// v2.10.18: shared tray/top-bar context menu for the taskbar-left bar
/// (used by `WM_RBUTTONUP` and `WM_CONTEXTMENU`). The state mutex is NOT held
/// while the modal menu loop runs; stage + slow timing are logged.
unsafe fn show_taskbar_left_menu(
    hwnd: HWND,
    screen_x: i32,
    screen_y: i32,
    dividers_shown: bool,
    monitor_shown: bool,
    watchdog_enabled: bool,
) {
    ui_watchdog::stage_enter(ui_watchdog::STAGE_TRAY_MENU);
    let started = Instant::now();
    let anchor = POINT {
        x: screen_x,
        y: screen_y,
    };
    log_error(&format!(
        "tray-menu source=taskbar-left anchor=({},{}) enter=1",
        anchor.x, anchor.y
    ));
    let action = win32_system::show_tray_menu_below(
        hwnd,
        anchor.x,
        anchor.y,
        dividers_shown,
        monitor_shown,
        watchdog_enabled,
    );
    ui_stage_log_exit(
        ui_watchdog::STAGE_TRAY_MENU,
        &format!("ms={}", started.elapsed().as_millis()),
    );
    log_error(&format!(
        "tray-menu source=taskbar-left exit=1 ms={} action={:?}",
        started.elapsed().as_millis(),
        action
    ));
    dispatch_tray_action(hwnd, action);
}

/// v2.10.23 / v2.10.24: right-click on a taskbar-left zone chip / full-height
/// zone button opens the exact same partition menu as the top-bar partition
/// buttons (sub-partitions, 锁定/解锁, 选择文件夹…, zone-name toggle) — one
/// shared implementation, so wording and behaviour can never drift apart.
unsafe fn show_taskbar_left_zone_menu(hwnd: HWND, screen_x: i32, screen_y: i32, block: u8) {
    ui_watchdog::stage_enter(ui_watchdog::STAGE_TRAY_MENU);
    let started = Instant::now();
    log_error(&format!(
        "tray-menu source=taskbar-left-zone block={block} anchor=({screen_x},{screen_y}) enter=1"
    ));
    show_partition_menu(
        hwnd,
        block,
        POINT {
            x: screen_x,
            y: screen_y,
        },
    );
    ui_stage_log_exit(
        ui_watchdog::STAGE_TRAY_MENU,
        &format!(
            "ms={} source=taskbar-left-zone block={block}",
            started.elapsed().as_millis()
        ),
    );
}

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
        win32_system::TrayAction::RepairBrokenIcons => {
            let root = state().lock().unwrap().root.clone();
            match win32_icon_repair::repair_broken_icons(hwnd, &root, log_error) {
                Ok(outcome) => log_error(&format!(
                    "icon-repair outcome scanned={} fixed={} ambiguous={} not_found={} skipped={}",
                    outcome.scanned,
                    outcome.fixed.len(),
                    outcome.ambiguous.len(),
                    outcome.not_found.len(),
                    outcome.skipped.len()
                )),
                Err(error) => log_error(&format!("icon repair: {error}")),
            }
        }
        win32_system::TrayAction::OpenSettings => show_settings(hwnd),
        win32_system::TrayAction::OpenAbout => open_settings_page(hwnd, SETTINGS_PAGE_ABOUT),
        win32_system::TrayAction::ToggleZoneName => toggle_zone_name_mode(),
        win32_system::TrayAction::Exit => {
            // v2.10.5: persist all four zones right before the top bar (and
            // with it WM_DESTROY -> shell_host::shutdown) is destroyed; the
            // shutdown save remains as the final safety net.
            shell_host::save_all("tray-exit");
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

/// v2.10.33: long-run resource audit heartbeat (10 min, one log line): working
/// set MB, peak MB, handle count and GDI/USER object counts. Zero work on the
/// 1 s tick unless due (one atomic load).
static RESOURCE_HEARTBEAT_LAST_MS: AtomicU64 = AtomicU64::new(0);

unsafe fn log_resource_heartbeat() {
    let process = GetCurrentProcess();
    let mut counters: PROCESS_MEMORY_COUNTERS = zeroed();
    counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    let mem_ok = GetProcessMemoryInfo(process, &mut counters, counters.cb) != 0;
    let (mem_mb, peak_mb) = if mem_ok {
        (
            counters.WorkingSetSize as u64 / (1024 * 1024),
            counters.PeakWorkingSetSize as u64 / (1024 * 1024),
        )
    } else {
        (0, 0)
    };
    let mut handles = 0u32;
    let _ = GetProcessHandleCount(process, &mut handles);
    // GR_GDIOBJECTS = 0, GR_USEROBJECTS = 1.
    let gdi_objects = GetGuiResources(process, 0);
    let user_objects = GetGuiResources(process, 1);
    log_error(&ui_watchdog::resource_heartbeat_line(
        mem_mb,
        peak_mb,
        handles,
        gdi_objects,
        user_objects,
    ));
}

unsafe fn maybe_log_resource_heartbeat() {
    let now = ui_watchdog::now_ms();
    let last = RESOURCE_HEARTBEAT_LAST_MS.load(Ordering::Relaxed);
    if ui_watchdog::resource_heartbeat_due(now, last) {
        RESOURCE_HEARTBEAT_LAST_MS.store(now, Ordering::Relaxed);
        log_resource_heartbeat();
    }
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
    register_class(instance, CLASS_CPU, Some(cpu_popup_proc))?;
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
            if show_bar && !s.config.top_bar_on_taskbar_left() {
                height
            } else {
                0
            },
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
    // v2.10.18: start the background icon-fallback worker pool and cache the
    // generic white-paper reference BEFORE any zone is painted, so
    // NM_CUSTOMDRAW never calls Shell/COM extraction (v2.10.17 hang risk).
    nz::icon_fallback::warm_icon_fallback();
    startup_log(startup_origin, "icon-fallback workers started");
    // hidden blocks are deferred until after the first frame is painted.
    create_boxes(instance, false)?;
    startup_log(startup_origin, "visible partition boxes created");
    let (taskbar_left, _) = {
        let s = state().lock().unwrap();
        (s.config.top_bar_on_taskbar_left(), s.config.show_search())
    };
    log_error("stage: before appbar");
    if show_bar && !taskbar_left {
        win32_host::register_appbar(bar, width, height, callback)?;
        state().lock().unwrap().appbar_registered = true;
        let snapshot = current_geometry(bar);
        state()
            .lock()
            .unwrap()
            .geometry
            .note_applied(snapshot, Instant::now());
    } else if show_bar && taskbar_left {
        // v2.10.17 §8: embed in the taskbar's left blank area, no top AppBar.
        let placed = place_bar_taskbar_left(bar, dpi);
        if !placed {
            // Graceful fallback: classic top AppBar so the bar is never lost.
            win32_host::register_appbar(bar, width, height, callback)?;
            state().lock().unwrap().appbar_registered = true;
            let work_bottom = state().lock().unwrap().work_bottom;
            state().lock().unwrap().layout =
                DesktopLayout::primary(width, height, work_bottom, dpi);
        }
        let snapshot = current_geometry(bar);
        state().lock().unwrap().geometry.note_layout(snapshot);
    } else {
        let snapshot = current_geometry(bar);
        state().lock().unwrap().geometry.note_layout(snapshot);
    }
    log_error("stage: after appbar");
    if let Ok(mut last) = BAR_POSITION_LAST.lock() {
        *last = Some(if taskbar_left { "taskbar-left" } else { "top" });
    }
    startup_log(startup_origin, "appbar registered");
    let embedded = ensure_embedded(true)?;
    log_error(&format!(
        "startup: Explorer desktop view embedded={embedded}"
    ));
    startup_log(startup_origin, "partition boxes embedded in desktop view");
    // v2.10.35: in embedded taskbar-left mode the visible surface is the child
    // panel under Shell_TrayWnd; the top-level anchor bar stays hidden.
    let startup_surface = if taskbar_left && taskbar_embed_active() {
        if IsWindowVisible(bar) != 0 {
            ShowWindow(bar, SW_HIDE);
        }
        taskbar_surface_hwnd(bar)
    } else {
        bar
    };
    if (IsWindowVisible(startup_surface) != 0) != show_bar {
        ShowWindow(startup_surface, if show_bar { SW_SHOWNA } else { SW_HIDE });
    }
    InvalidateRect(startup_surface, null(), 1);
    if !edit.is_null() {
        let (show_search, taskbar_left_now) = {
            let s = state().lock().unwrap();
            (
                s.config.show_search(),
                s.config.top_bar_on_taskbar_left() && !s.appbar_registered,
            )
        };
        ShowWindow(
            edit,
            if show_search && !taskbar_left_now {
                SW_SHOW
            } else {
                SW_HIDE
            },
        );
        InvalidateRect(edit, null(), 1);
    }
    // Force the first paint now so the bar (and visible boxes) appear before
    // any deferred work runs; icons load asynchronously on their own worker.
    UpdateWindow(startup_surface);
    let visible_boxes = {
        let s = state().lock().unwrap();
        s.boxes
            .values()
            .filter_map(|b| (!b.hwnd.is_null()).then_some(b.hwnd))
            .collect::<Vec<_>>()
    };
    let visible_box_count = visible_boxes.len();
    for box_hwnd in visible_boxes {
        UpdateWindow(box_hwnd);
    }
    startup_log(
        startup_origin,
        "first frame visible (bar + visible boxes painted)",
    );
    log_startup_ts(
        "first-frame",
        startup_origin,
        &format!("visible_boxes={visible_box_count}"),
    );
    // v2.10.33: one-time legacy HKCU\...\Run -> scheduled task migration on a
    // short-lived background thread so it never delays the first frame.
    {
        let auto_start_config = state().lock().unwrap().config.auto_start();
        if let Err(error) = std::thread::Builder::new()
            .name("laideskla-autostart-migrate".to_owned())
            .spawn(move || crate::autostart::migrate_legacy_run_on_startup(auto_start_config))
        {
            log_error(&format!("autostart: migration thread spawn failed: {error}"));
        }
    }
    // v2.10.0: now that the status bar has its first frame on screen, attach
    // the native Shell views inside the visible hosts (cold start stays fast;
    // item enumeration itself is asynchronous and polled from the 1 s tick).
    NATIVE_VIEWS_READY.store(true, Ordering::Relaxed);
    let visible_blocks = {
        let s = state().lock().unwrap();
        s.boxes
            .iter()
            .filter_map(|(&block, b)| (!b.hwnd.is_null() && !b.fence.hidden).then_some(block))
            .collect::<Vec<_>>()
    };
    let visible_block_count = visible_blocks.len();
    for block in visible_blocks {
        attach_native_view(block);
    }
    startup_log(
        startup_origin,
        &format!("native zone views attached for {visible_block_count} visible block(s)"),
    );
    log_startup_ts(
        "zones-ready",
        startup_origin,
        &format!("visible_blocks={visible_block_count}"),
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
    // v2.10.18: diagnostics-only UI heartbeat watchdog (logs only; never kills,
    // never shows a dialog). A hang now leaves `ui-watchdog stalled=1 ...`
    // naming the blocked stage right after the last normal log line.
    ui_watchdog::beat();
    ui_watchdog::spawn_watchdog(log_error);
    log_error(&format!(
        "ui-watchdog started=1 stall_threshold_ms={} report_interval_ms={} stages={}",
        ui_watchdog::STALL_THRESHOLD_MS,
        ui_watchdog::STALL_REPORT_INTERVAL_MS,
        ui_watchdog::STAGES.len()
    ));
    let mut msg: MSG = zeroed();
    while GetMessageW(&mut msg, null_mut_hwnd(), 0, 0) > 0 {
        // v2.10.0: route keyboard input through the armed zone's Shell view
        // (IShellView::TranslateAccelerator) before normal dispatch; a
        // consumed key never reaches TranslateMessage/DispatchMessage.
        if shell_host::handle_key_message(&mut msg) {
            continue;
        }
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

unsafe fn attach_native_view(block: u8) {
    let info = {
        let s = state().lock().unwrap();
        s.boxes
            .get(&block)
            .map(|b| (b.hwnd, b.fence.path.clone(), b.fence.locked))
    };
    let Some((hwnd, path, locked)) = info else {
        return;
    };
    if hwnd.is_null() || IsWindow(hwnd) == 0 {
        return;
    }
    if let Err(error) = shell_host::attach_view(block, &path, locked) {
        log_error(&format!("native zone attach block {block}: {error}"));
    }
}

unsafe fn create_box_for_block(instance: HINSTANCE, block: u8) -> Result<(), String> {
    let _ = instance;
    if state()
        .lock()
        .unwrap()
        .boxes
        .get(&block)
        .is_none_or(|b| !b.hwnd.is_null())
    {
        return Ok(());
    }
    let alpha = state().lock().unwrap().config.zone_alpha();
    // v2.10.0: blocks 2–5 are real Shell views hosted in a layered host
    // window. Only the (cheap) host window is created here; the Shell view
    // itself is attached after the first bar frame (or immediately for hosts
    // created after startup / on Explorer recovery).
    let hwnd = shell_host::create_host(block, alpha)
        .map_err(|error| format!("block {block} native host creation failed: {error}"))?;
    let (visible, path, locked) = {
        let mut s = state().lock().unwrap();
        let Some(b) = s.boxes.get_mut(&block) else {
            drop(s);
            return Err(format!("block {block} has no state"));
        };
        b.hwnd = hwnd;
        b.tooltip_hwnd = null_mut();
        b.tooltip_tool_ids.clear();
        (!b.fence.hidden, b.fence.path.clone(), b.fence.locked)
    };
    shell_host::set_host_visible(hwnd, visible, false);
    log_error(&format!(
        "native zone host: block {block} hwnd={hwnd:p} visible={visible}"
    ));
    if NATIVE_VIEWS_READY.load(Ordering::Relaxed) {
        if visible {
            shell_host::set_host_visible(hwnd, true, false);
        }
        if let Err(error) = shell_host::attach_view(block, &path, locked) {
            log_error(&format!("native zone attach block {block}: {error}"));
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
        // v2.10.0: native zone hosts embed a real Shell view whose own
        // OLE drop handling (move/copy into the folder) must not be
        // shadowed by the legacy owner-drawn box drop target.
        if shell_host::is_zone_host(hwnd) {
            continue;
        }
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
    // Native Shell views render their own item tooltips/infotips.
    if shell_host::is_zone_host(hwnd) {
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
                shell_host::forget_if_dead(block);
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
    // Host window size/position may have changed (geometry, DPI,
    // re-embed): refit every native Shell view to its host client rect.
    shell_host::relayout_all();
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

// ---------------------------------------------------------------------------
// v2.10.17 §8: taskbar-left status bar placement
// ---------------------------------------------------------------------------

const WS_EX_NOACTIVATE_U32: u32 = 0x0800_0000;

struct TaskbarProbe {
    hwnd: HWND,
    rect: (i32, i32, i32, i32),
    icon_left: Option<i32>,
}

struct IconAreaCollect {
    taskbar_left: i32,
    taskbar_w: i32,
    min_left: Option<i32>,
}

unsafe extern "system" fn taskbar_icon_area_cb(
    hwnd: HWND,
    lparam: LPARAM,
) -> windows_sys::core::BOOL {
    let collect = &mut *(lparam as *mut IconAreaCollect);
    if IsWindowVisible(hwnd) == 0 {
        return 1;
    }
    let mut buf = [0u16; 128];
    let len = GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    if len <= 0 {
        return 1;
    }
    let class = String::from_utf16_lossy(&buf[..len as usize]);
    let is_band = class.eq_ignore_ascii_case("Windows.UI.Composition.DesktopWindowContentBridge")
        || class.eq_ignore_ascii_case("MSTaskSwWClass")
        || class.eq_ignore_ascii_case("Start")
        || class.eq_ignore_ascii_case("TaskListButton")
        || class.eq_ignore_ascii_case("SearchBox");
    if !is_band {
        return 1;
    }
    let mut rc: RECT = zeroed();
    if GetWindowRect(hwnd, &mut rc) == 0 {
        return 1;
    }
    let w = rc.right - rc.left;
    let h = rc.bottom - rc.top;
    if w <= 0 || h <= 0 {
        return 1;
    }
    // Ignore wrappers that span the whole taskbar; only the centered band /
    // start button gives the real left edge of the icon cluster.
    if w >= collect.taskbar_w * 9 / 10 {
        return 1;
    }
    if rc.left > collect.taskbar_left + 1 && rc.left < collect.taskbar_left + collect.taskbar_w {
        collect.min_left = Some(match collect.min_left {
            Some(current) => current.min(rc.left),
            None => rc.left,
        });
    }
    1
}

/// v2.10.18: cache of the last cross-process `EnumChildWindows(Shell_TrayWnd)`
/// icon-band discovery. `EnumChildWindows` is synchronous into Explorer's UI
/// thread; v2.10.17 repeated it every 250 ms. The taskbar handle/rect are
/// still checked on every tick (cheap), but the child enumeration only re-runs
/// when the taskbar rect changed, the cached result is missing, or the cache
/// is older than 2 s — cutting cross-process round-trips 8× while still
/// following icon-growth / taskbar changes quickly.
static TASKBAR_PROBE_CACHE: Mutex<Option<(usize, (i32, i32, i32, i32), Option<i32>, Instant)>> =
    Mutex::new(None);
const TASKBAR_ICON_BAND_CACHE_TTL: Duration = Duration::from_secs(2);

/// Probes the primary Win11 taskbar: bottom-docked only, returns its rect and
/// the left edge of the centered icon band (if discoverable).
unsafe fn probe_taskbar() -> Option<TaskbarProbe> {
    let class = wide("Shell_TrayWnd");
    let hwnd = FindWindowW(class.as_ptr(), null());
    if hwnd.is_null() || IsWindow(hwnd) == 0 {
        return None;
    }
    let mut rc: RECT = zeroed();
    if GetWindowRect(hwnd, &mut rc) == 0 {
        return None;
    }
    let screen_h = GetSystemMetrics(windows_sys::Win32::UI::WindowsAndMessaging::SM_CYSCREEN);
    if (rc.bottom - screen_h).abs() > 4 {
        return None;
    }
    let taskbar_w = (rc.right - rc.left).max(1);
    let rect = (rc.left, rc.top, rc.right, rc.bottom);
    let now = Instant::now();
    let cached = TASKBAR_PROBE_CACHE.lock().ok().and_then(|cache| {
        cache
            .as_ref()
            .and_then(|(key_hwnd, key_rect, icon_left, at)| {
                (*key_hwnd == hwnd as usize
                    && *key_rect == rect
                    && icon_left.is_some()
                    && now.duration_since(*at) < TASKBAR_ICON_BAND_CACHE_TTL)
                    .then_some(*icon_left)
            })
    });
    let icon_left = if let Some(cached_left) = cached {
        cached_left
    } else {
        let mut collect = IconAreaCollect {
            taskbar_left: rc.left,
            taskbar_w,
            min_left: None,
        };
        EnumChildWindows(
            hwnd,
            Some(taskbar_icon_area_cb),
            &mut collect as *mut IconAreaCollect as LPARAM,
        );
        if let Ok(mut cache) = TASKBAR_PROBE_CACHE.lock() {
            *cache = Some((hwnd as usize, rect, collect.min_left, Instant::now()));
        }
        collect.min_left
    };
    Some(TaskbarProbe {
        hwnd,
        rect,
        icon_left,
    })
}

/// v2.10.20: window width computed from the real content (monitor rows /
/// full monitor line + full zone names at the current font) plus modest
/// padding — no hard-coded 430/540 DIP cap any more. `taskbar_left_geometry`
/// still clamps it to the blank taskbar area left of the centered icon band,
/// so the bar can never cover taskbar icons.
unsafe fn taskbar_left_geometry_now(
    hwnd: HWND,
    dpi: u32,
) -> Option<(TaskbarProbe, monitor_bar::TaskbarLeftGeometry, i32)> {
    let probe = probe_taskbar()?;
    let min_px = monitor_bar::taskbar_dip_px(140, dpi).max(120);
    let available = monitor_bar::taskbar_left_available_width(probe.rect, probe.icon_left, dpi);
    let desired = taskbar_left_desired_width(hwnd, &probe, dpi).max(min_px);
    let geo =
        monitor_bar::taskbar_left_geometry(probe.rect, probe.icon_left, desired, min_px, dpi)?;
    Some((probe, geo, available))
}

/// Moves the status-bar window into the taskbar's left blank area, same height
/// as the taskbar, topmost, no-activate. Returns false when the taskbar is not
/// usable (not bottom-docked / blank area too narrow).
/// v2.10.18: detected taskbar light/dark mode (`SystemUsesLightTheme`), read
/// when the taskbar-left bar is placed and on `WM_SETTINGCHANGE`. Win11's
/// default dark taskbar is `0`/unset.
static TASKBAR_LIGHT: AtomicBool = AtomicBool::new(false);

unsafe fn taskbar_uses_light_theme_now() -> bool {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ, REG_DWORD,
    };
    let subkey = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    let mut key: HKEY = null_mut();
    if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut key) != 0 {
        return false;
    }
    let value_name = wide("SystemUsesLightTheme");
    let mut value: u32 = 0;
    let mut kind = 0u32;
    let mut bytes = size_of::<u32>() as u32;
    let status = RegQueryValueExW(
        key,
        value_name.as_ptr(),
        null_mut(),
        &mut kind,
        &mut value as *mut u32 as *mut u8,
        &mut bytes,
    );
    RegCloseKey(key);
    let read = if status == 0 && kind == REG_DWORD {
        Some(value)
    } else {
        None
    };
    monitor_bar::taskbar_left_is_light(read)
}

/// Re-reads the taskbar light/dark mode; returns `true` when it changed.
unsafe fn refresh_taskbar_left_theme() -> bool {
    let light = taskbar_uses_light_theme_now();
    TASKBAR_LIGHT.swap(light, Ordering::Relaxed) != light
}

/// v2.10.19: applies or removes the layered style of the taskbar-left bar.
/// `enabled`: `WS_EX_LAYERED` + `WS_EX_NOACTIVATE` (plus tool window and
/// topmost); content is presented with `UpdateLayeredWindow` (32bpp
/// premultiplied ARGB, `alpha = 1` background) — `SetLayeredWindowAttributes`
/// is **never** used here, because `LWA_COLORKEY` pixels are 100 % click-
/// through on Windows (v2.10.18 kept losing zone clicks and right-clicks fell
/// through to the system taskbar menu). `disabled` (switch back to「顶部」):
/// removes `WS_EX_LAYERED` and `WS_EX_NOACTIVATE` so the classic opaque bar
/// paints normally again.
/// Returns `true` when the extended style actually changed. v2.10.28: a
/// visible window takes WS_EX_LAYERED on/off only once the style change is
/// committed with `SetWindowPos(SWP_FRAMECHANGED)`; callers that do not
/// position the window right after this call (the 顶部 fallback path) rely on
/// this flag to refresh the frame, so switching 任务栏左侧 ↔ 顶部 never leaves
/// a stale layered/non-layered frame (which could hide the bar on the way
/// back to taskbar-left).
unsafe fn apply_taskbar_left_layer(hwnd: HWND, enabled: bool) -> bool {
    if !enabled {
        // v2.10.35: leaving taskbar-left / hiding the bar also removes the
        // embedded child panel under Shell_TrayWnd.
        cleanup_taskbar_panel("layer-off");
    }
    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
    let mut changed = false;
    if enabled {
        let new_ex = ex | WS_EX_NOACTIVATE_U32 | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED;
        if new_ex != ex {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new_ex as isize);
            TASKBAR_PRESENT_DIRTY.store(true, Ordering::Release);
            changed = true;
        }
        TASKBAR_LEFT_ACTIVE.store(true, Ordering::Release);
    } else {
        let new_ex = ex & !(WS_EX_NOACTIVATE_U32 | WS_EX_LAYERED);
        if new_ex != ex {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new_ex as isize);
            changed = true;
        }
        TASKBAR_LEFT_ACTIVE.store(false, Ordering::Release);
        TASKBAR_PRESENT_DIRTY.store(true, Ordering::Release);
        // Leaving taskbar-left mode: drop the WinEvent hooks cleanly.
        if TASKBAR_HOOK_FG.load(Ordering::Acquire) != 0 {
            uninstall_taskbar_winevent_hook();
        }
    }
    if changed {
        // Commit the style change to the cached window frame (no move/size/
        // z-order change, so no flicker and no position notification).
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
    changed
}

/// v2.10.18 Z-order guard (steering fix #2): in taskbar-left mode the Win11
/// taskbar (`Shell_TrayWnd`) is itself topmost; clicking the taskbar raises it
/// to the top of the topmost band, which pushes our `WS_EX_TOPMOST` bar
/// underneath the translucent taskbar (the bar appears to vanish / only its
/// dark area shows through). Walk up the Z-order from our bar (`GW_HWNDPREV`)
/// and, when `Shell_TrayWnd` is anywhere above us, raise the bar back to the
/// top of the topmost band with `SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE|
/// SWP_SHOWWINDOW`, then force a full `InvalidateRect(TRUE) + UpdateWindow`
/// repaint so the content is never left blank/black.
static TASKBAR_ZORDER_LOG_MS: AtomicU64 = AtomicU64::new(0);
/// Re-entrancy guard: our own `SetWindowPos` re-enters
/// `WM_WINDOWPOSCHANGED` → `ensure_taskbar_left_on_top`.
static TASKBAR_ZORDER_REASSERTING: AtomicBool = AtomicBool::new(false);
/// v2.10.21: zero-latency Z-order guard state. `SetWinEventHook`
/// (`WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS`) watches
/// `EVENT_SYSTEM_FOREGROUND` and `EVENT_OBJECT_REORDER` while the bar lives in
/// taskbar-left mode; when the taskbar raises itself above us the callback
/// immediately calls `ensure_taskbar_left_on_top` (no 0–250 ms timer wait).
/// No cross-process owner is set on `Shell_TrayWnd`. Hooks are removed on
/// leaving taskbar-left mode / WM_DESTROY.
static TASKBAR_HOOK_FG: AtomicIsize = AtomicIsize::new(0);
static TASKBAR_HOOK_REORDER: AtomicIsize = AtomicIsize::new(0);
static TASKBAR_WINEVENT_BAR: AtomicIsize = AtomicIsize::new(0);
static TASKBAR_LEFT_ACTIVE: AtomicBool = AtomicBool::new(false);
static TASKBAR_TRAY_HWND: AtomicIsize = AtomicIsize::new(0);
/// v2.10.35: embedded taskbar-left surface (child of `Shell_TrayWnd`) and the
/// Explorer taskbar handle it was attached to. The top-level `bar` window stays
/// alive as the hidden message anchor (timers / tray / TaskbarCreated).
static TASKBAR_PANEL_HWND: AtomicIsize = AtomicIsize::new(0);
static TASKBAR_PANEL_TRAY: AtomicIsize = AtomicIsize::new(0);
/// Consecutive 250 ms ticks where a visible sibling still covered the embedded
/// panel even after re-raising it (fallback-to-floating safety switch).
static TASKBAR_PANEL_OCCLUDED_STREAK: AtomicU32 = AtomicU32::new(0);
const TASKBAR_PANEL_OCCLUDED_FALLBACK_TICKS: u32 = 3;
/// Set when persistent occlusion forces the floating fallback; cleared on the
/// next explicit mode/position apply so a later retry can embed again.
static TASKBAR_EMBED_FORCE_FLOATING: AtomicBool = AtomicBool::new(false);
/// v2.10.35 safe switch: `LAIDESKLA_TASKBAR_EMBED=0` keeps the v2.10.33
/// floating-topmost taskbar-left bar (no SetParent) for real-device rescue.
unsafe fn taskbar_embed_enabled() -> bool {
    match std::env::var("LAIDESKLA_TASKBAR_EMBED") {
        Ok(value) => !matches!(value.trim().to_ascii_lowercase().as_str(), "0" | "false" | "off" | "no"),
        Err(_) => true,
    }
}

/// v2.10.35: live embedded panel handle, or null when the surface is not
/// embedded (top mode / floating fallback / Explorer restart destroyed it).
unsafe fn taskbar_panel_alive() -> HWND {
    let panel = TASKBAR_PANEL_HWND.load(Ordering::Acquire) as HWND;
    if !panel.is_null() && IsWindow(panel) != 0 {
        panel
    } else {
        null_mut()
    }
}

/// v2.10.35: true when the visible taskbar-left surface is the embedded child
/// of `Shell_TrayWnd` (so no topmost z-order fighting is needed).
unsafe fn taskbar_embed_active() -> bool {
    let panel = taskbar_panel_alive();
    if panel.is_null() {
        return false;
    }
    let tray = TASKBAR_PANEL_TRAY.load(Ordering::Acquire) as HWND;
    !tray.is_null() && IsWindow(tray) != 0 && GetParent(panel) == tray
}

/// v2.10.35: the window that actually shows the taskbar-left status bar —
/// embedded panel while alive, otherwise the anchor/bar (floating fallback).
unsafe fn taskbar_surface_hwnd(anchor: HWND) -> HWND {
    let panel = taskbar_panel_alive();
    if !panel.is_null() {
        panel
    } else {
        anchor
    }
}

/// v2.10.35: top-level owner used for menus / settings / toggle actions even
/// when the input came from the embedded child panel.
unsafe fn taskbar_anchor_hwnd(fallback: HWND) -> HWND {
    let bar = state().lock().unwrap().bar_hwnd;
    if !bar.is_null() && IsWindow(bar) != 0 {
        bar
    } else {
        fallback
    }
}

/// v2.10.35: shows/hides the current taskbar-left visible surface (embedded
/// child panel when alive; otherwise the anchor/bar).
unsafe fn set_taskbar_surface_visible(anchor: HWND, visible: bool) {
    if taskbar_embed_active() {
        let panel = taskbar_surface_hwnd(anchor);
        if visible && IsWindowVisible(anchor) != 0 {
            ShowWindow(anchor, SW_HIDE);
        }
        if (IsWindowVisible(panel) != 0) != visible {
            ShowWindow(panel, if visible { SW_SHOWNA } else { SW_HIDE });
        }
    } else if (IsWindowVisible(anchor) != 0) != visible {
        ShowWindow(anchor, if visible { SW_SHOWNA } else { SW_HIDE });
    }
}

unsafe fn invalidate_taskbar_surface(anchor: HWND) {
    let taskbar_left = {
        let s = state().lock().unwrap();
        s.config.top_bar_on_taskbar_left()
    };
    let surface = if taskbar_left {
        taskbar_surface_hwnd(anchor)
    } else {
        anchor
    };
    if !surface.is_null() && IsWindow(surface) != 0 {
        InvalidateRect(surface, null(), 0);
    }
}

unsafe fn shell_tray_window() -> HWND {
    let cached = TASKBAR_TRAY_HWND.load(Ordering::Relaxed) as HWND;
    if !cached.is_null() && IsWindow(cached) != 0 {
        return cached;
    }
    let class = wide("Shell_TrayWnd");
    let tray = FindWindowW(class.as_ptr(), null());
    if tray.is_null() || IsWindow(tray) == 0 {
        TASKBAR_TRAY_HWND.store(0, Ordering::Relaxed);
        null_mut()
    } else {
        TASKBAR_TRAY_HWND.store(tray as isize, Ordering::Relaxed);
        tray
    }
}

/// v2.10.21: WinEvent callback. Runs on the UI thread's message loop
/// (WINEVENT_OUTOFCONTEXT). Every event is filtered to the taskbar / desktop
/// hierarchy, then a cheap Z-order check either returns at once (bar already
/// above) or raises it with `SWP_NOREDRAW|SWP_NOSENDCHANGING`.
unsafe extern "system" fn taskbar_winevent_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    let bar = TASKBAR_WINEVENT_BAR.load(Ordering::Acquire) as HWND;
    let bar_active = TASKBAR_LEFT_ACTIVE.load(Ordering::Acquire)
        && !bar.is_null()
        && IsWindow(bar) != 0
        && IsWindowVisible(bar) != 0;
    if !bar_active {
        return;
    }
    if event == EVENT_SYSTEM_FOREGROUND {
        // Any foreground change can coincide with the taskbar raising itself;
        // ensure() decides with a read-only Z-order walk.
    } else if event == EVENT_OBJECT_REORDER {
        if !hwnd.is_null() {
            let tray = TASKBAR_TRAY_HWND.load(Ordering::Relaxed) as HWND;
            let mut relevant = !tray.is_null() && hwnd == tray;
            if !relevant {
                let mut name = [0u16; 64];
                let len = GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32);
                if len > 0 {
                    let class = String::from_utf16_lossy(&name[..len as usize]);
                    relevant = matches!(
                        class.as_str(),
                        "Shell_TrayWnd"
                            | "Shell_SecondaryTrayWnd"
                            | "Progman"
                            | "WorkerW"
                            | "SHELLDLL_DefView"
                            | "#32769"
                    );
                }
            }
            if !relevant {
                return;
            }
        }
    } else {
        return;
    }
    if bar_active {
        let _ = ensure_taskbar_left_on_top(bar, "winevent");
    }
}

/// Creates the two taskbar Z-order WinEvent hooks once (idempotent) for the
/// taskbar-left bar.
unsafe fn install_taskbar_winevent_hooks() {
    let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
    if TASKBAR_HOOK_FG.load(Ordering::Acquire) == 0 {
        let hook = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            null_mut(),
            Some(taskbar_winevent_proc),
            0,
            0,
            flags,
        );
        TASKBAR_HOOK_FG.store(hook as isize, Ordering::Release);
        log_error(&format!(
            "topbar-zorder winevent-installed event=foreground hook=0x{:x}",
            hook as usize
        ));
    }
    if TASKBAR_HOOK_REORDER.load(Ordering::Acquire) == 0 {
        let hook = SetWinEventHook(
            EVENT_OBJECT_REORDER,
            EVENT_OBJECT_REORDER,
            null_mut(),
            Some(taskbar_winevent_proc),
            0,
            0,
            flags,
        );
        TASKBAR_HOOK_REORDER.store(hook as isize, Ordering::Release);
        log_error(&format!(
            "topbar-zorder winevent-installed event=reorder hook=0x{:x}",
            hook as usize
        ));
    }
}

unsafe fn install_taskbar_winevent_hook(hwnd: HWND) {
    TASKBAR_WINEVENT_BAR.store(hwnd as isize, Ordering::Release);
    TASKBAR_LEFT_ACTIVE.store(true, Ordering::Release);
    install_taskbar_winevent_hooks();
}

unsafe fn remove_taskbar_winevent_hooks() {
    for slot in [&TASKBAR_HOOK_FG, &TASKBAR_HOOK_REORDER] {
        let raw = slot.swap(0, Ordering::AcqRel) as HWINEVENTHOOK;
        if !raw.is_null() {
            UnhookWinEvent(raw);
            log_error(&format!(
                "topbar-zorder winevent-removed hook=0x{:x}",
                raw as usize
            ));
        }
    }
}

unsafe fn uninstall_taskbar_winevent_hook() {
    TASKBAR_LEFT_ACTIVE.store(false, Ordering::Release);
    remove_taskbar_winevent_hooks();
    TASKBAR_WINEVENT_BAR.store(0, Ordering::Release);
}

/// True when `tray` is above `hwnd` in the topmost Z-order.
unsafe fn tray_is_above_bar(hwnd: HWND, tray: HWND) -> bool {
    let mut cursor = hwnd;
    for _ in 0..128 {
        let prev = GetWindow(cursor, GW_HWNDPREV);
        if prev.is_null() {
            return false;
        }
        if prev == tray {
            return true;
        }
        cursor = prev;
    }
    false
}

/// Raises the taskbar-left bar above `Shell_TrayWnd` when the taskbar moved in
/// front and forces a complete repaint. Returns `true` when it re-raised.
/// Cheap enough for the 250 ms timer (a short Z-order walk, no messages sent
/// while any state lock is held — callers never hold one).
unsafe fn ensure_taskbar_left_on_top(hwnd: HWND, reason: &str) -> bool {
    // v2.10.35: embedded in Shell_TrayWnd -> same z-order/composition layer as
    // the taskbar; never fight for topmost (this was the v2.10.18–33 workaround).
    if taskbar_embed_active() {
        return false;
    }
    if hwnd.is_null() || IsWindow(hwnd) == 0 {
        return false;
    }
    if TASKBAR_ZORDER_REASSERTING.swap(true, Ordering::AcqRel) {
        return false;
    }
    let tray = shell_tray_window();
    if tray.is_null() || !tray_is_above_bar(hwnd, tray) {
        TASKBAR_ZORDER_REASSERTING.store(false, Ordering::Release);
        return false;
    }
    // v2.10.20 anti-flicker: raise the layered window with SWP_NOREDRAW and
    // SWP_NOSENDCHANGING and do NOT invalidate/repaint it. The layered surface
    // (UpdateLayeredWindow) is retained by DWM, so bringing it back above the
    // taskbar needs no erase/repaint — the old InvalidateRect(bErase=TRUE) +
    // SWP_SHOWWINDOW path was what made clicking the taskbar flash. No
    // cross-process owner is set on Shell_TrayWnd (an owned window is
    // destroyed together with its owner — an Explorer restart would kill our
    // bar or corrupt the taskbar); SWP_NOSENDCHANGING also stops a
    // WM_WINDOWPOSCHANGED feedback loop from re-entering this function.
    SetWindowPos(
        hwnd,
        HWND_TOPMOST,
        0,
        0,
        0,
        0,
        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOREDRAW | SWP_NOSENDCHANGING,
    );
    let now = ui_watchdog::now_ms();
    let last = TASKBAR_ZORDER_LOG_MS.load(Ordering::Relaxed);
    if last == 0 || now.saturating_sub(last) >= 100 {
        TASKBAR_ZORDER_LOG_MS.store(now, Ordering::Relaxed);
        log_error(&format!(
            "topbar-zorder taskbar-left raised=1 source={reason} bar=0x{:x} tray=0x{:x} noredraw=1 repaint=0",
            hwnd as usize, tray as usize
        ));
    }
    TASKBAR_ZORDER_REASSERTING.store(false, Ordering::Release);
    true
}

/// Forces a full repaint of the taskbar-left bar (after show/raise/mode
/// switch) so it can never be left as an empty dark surface.
unsafe fn repaint_taskbar_left(hwnd: HWND) {
    if hwnd.is_null() || IsWindow(hwnd) == 0 {
        return;
    }
    // v2.10.20 anti-flicker: bErase = FALSE (WM_ERASEBKGND returns 1 anyway);
    // the layered surface is rebuilt atomically by UpdateLayeredWindow.
    TASKBAR_PRESENT_DIRTY.store(true, Ordering::Release);
    InvalidateRect(hwnd, null(), 0);
    UpdateWindow(hwnd);
}

fn ui_stage_log_exit(stage: u8, extra: &str) {
    let ms = ui_watchdog::stage_exit(stage);
    if ms >= 100 {
        log_error(&format!(
            "ui-stage stage={} phase=exit ms={ms} slow=1 {extra}",
            ui_watchdog::stage_name(stage)
        ));
    }
}

/// v2.10.28: last applied status-bar position for `bar-pos-switch from=.. to=..`
/// diagnostics (initialized lazily from the first apply).
static BAR_POSITION_LAST: Mutex<Option<&'static str>> = Mutex::new(None);
/// v2.10.29: counters for the position-pill click entry (`bar-pos-click`) and
/// the full switch (`bar-pos-switch`). Read by the Windows settings-window
/// tests to prove a real pill click reaches `apply_top_bar_position` and logs
/// both lines (the 12:46 real-device log had zero `bar-pos-switch` rows).
static BAR_POS_CLICK_COUNT: AtomicU64 = AtomicU64::new(0);
static BAR_POS_SWITCH_COUNT: AtomicU64 = AtomicU64::new(0);
/// v2.10.28: available blank taskbar width (px) and fallback reason of the
/// last `place_bar_taskbar_left` attempt, read by the `bar-pos-switch` log.
static LAST_BAR_PLACE_AVAIL: AtomicI32 = AtomicI32::new(0);
static LAST_BAR_PLACE_FALLBACK: Mutex<&'static str> = Mutex::new("none");

// ---------------------------------------------------------------------------
// v2.10.35: embed the taskbar-left status bar as a real child of
// Shell_TrayWnd (no topmost popup fighting the taskbar).
// ---------------------------------------------------------------------------

unsafe fn window_class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let len = GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    if len <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..len as usize])
    }
}

unsafe fn taskbar_panel_rect_screen(panel: HWND) -> (i32, i32, i32, i32) {
    let mut rc: RECT = zeroed();
    if GetWindowRect(panel, &mut rc) == 0 {
        return (0, 0, 0, 0);
    }
    (rc.left, rc.top, rc.right, rc.bottom)
}

/// Direct children of `tray` ABOVE `panel` in sibling z-order that are visible
/// and overlap `panel_rect` (screen coords). `GW_CHILD` is the topmost child,
/// walking `GW_HWNDNEXT` goes downward, so the first match is the top occluder.
unsafe fn taskbar_siblings_above(
    tray: HWND,
    panel: HWND,
    panel_rect: (i32, i32, i32, i32),
) -> Vec<(String, (i32, i32, i32, i32))> {
    let mut above = Vec::new();
    let mut cur = GetWindow(tray, GW_CHILD);
    let mut guard = 0;
    let (pl, pt, pr, pb) = panel_rect;
    while !cur.is_null() && cur != panel && guard < 256 {
        if IsWindowVisible(cur) != 0 {
            let mut rc: RECT = zeroed();
            if GetWindowRect(cur, &mut rc) != 0 {
                let rect = (rc.left, rc.top, rc.right, rc.bottom);
                if rect.2 > rect.0
                    && rect.3 > rect.1
                    && rect.0 < pr
                    && rect.2 > pl
                    && rect.1 < pb
                    && rect.3 > pt
                {
                    above.push((window_class_name(cur), rect));
                }
            }
        }
        cur = GetWindow(cur, GW_HWNDNEXT);
        guard += 1;
    }
    above
}

unsafe fn log_taskbar_panel_zorder(tray: HWND, panel: HWND, tag: &str) {
    let mut cur = GetWindow(tray, GW_CHILD);
    let mut list = Vec::new();
    let mut panel_index: i32 = -1;
    let mut index = 0;
    let mut guard = 0;
    while !cur.is_null() && guard < 256 {
        if cur == panel {
            panel_index = index;
        }
        let mut rc: RECT = zeroed();
        GetWindowRect(cur, &mut rc);
        list.push(format!(
            "{}{}({},{},{},{})",
            if IsWindowVisible(cur) != 0 { "V:" } else { "h:" },
            window_class_name(cur),
            rc.left,
            rc.top,
            rc.right,
            rc.bottom
        ));
        cur = GetWindow(cur, GW_HWNDNEXT);
        index += 1;
        guard += 1;
    }
    log_error(&format!(
        "taskbar-embed zorder tag={tag} tray=0x{:x} panel=0x{:x} panel_index={} children={}",
        tray as usize,
        panel as usize,
        panel_index,
        list.join(" | ")
    ));
}

/// Destroys the embedded taskbar-left child panel (if any). Safe to call in
/// top mode / startup / on exit. The top-level anchor `bar` is never touched.
unsafe fn cleanup_taskbar_panel(reason: &str) {
    let panel = TASKBAR_PANEL_HWND.load(Ordering::Acquire) as HWND;
    TASKBAR_PANEL_OCCLUDED_STREAK.store(0, Ordering::Release);
    LAST_PRESENT.lock().unwrap().take();
    if let Ok(mut cache) = LAST_TASKBAR_PLAN.lock() {
        *cache = None;
    }
    TASKBAR_PRESENT_DIRTY.store(true, Ordering::Release);
    if !panel.is_null() && IsWindow(panel) != 0 {
        // Keep TASKBAR_PANEL_HWND pointing at the panel across DestroyWindow so
        // the panel branch of topbar_proc recognises WM_DESTROY and does NOT
        // run the app-wide cleanup; that branch clears the handle itself.
        DestroyWindow(panel);
        log_error(&format!(
            "taskbar-embed panel-destroyed panel=0x{:x} reason={reason}",
            panel as usize
        ));
    }
    if TASKBAR_PANEL_HWND.load(Ordering::Acquire) == panel as isize {
        TASKBAR_PANEL_HWND.store(0, Ordering::Release);
    }
    TASKBAR_PANEL_TRAY.store(0, Ordering::Release);
}

/// Creates (or returns the live) embedded child panel under `tray`.
/// Style contract: top-level popup is converted to `WS_CHILD | WS_CLIPSIBLINGS`
/// BEFORE `SetParent`; extended style is `WS_EX_LAYERED | WS_EX_NOACTIVATE |
/// WS_EX_TOOLWINDOW` with **no** `WS_EX_TOPMOST` (a topmost bit is meaningless
/// for a child and was the source of the z-order fight).
unsafe fn ensure_taskbar_panel_created(tray: HWND) -> Option<HWND> {
    let existing = taskbar_panel_alive();
    if !existing.is_null() {
        if GetParent(existing) == tray {
            return Some(existing);
        }
        cleanup_taskbar_panel("parent-changed");
    }
    let instance = GetModuleHandleW(null());
    if instance.is_null() {
        return None;
    }
    // Lazy registration: unit/settings harnesses may not run message_loop.
    let _ = register_class(instance, CLASS_TASKBAR_PANEL, Some(topbar_proc));
    let ex = WS_EX_LAYERED | WS_EX_NOACTIVATE_U32 | WS_EX_TOOLWINDOW;
    let class = wide(CLASS_TASKBAR_PANEL);
    let title = wide("");
    let panel = CreateWindowExW(
        ex,
        class.as_ptr(),
        title.as_ptr(),
        WS_POPUP | 0x0200_0000, // WS_CLIPCHILDREN
        0,
        0,
        1,
        1,
        null_mut_hwnd(),
        null_mut(),
        instance,
        null(),
    );
    if panel.is_null() {
        let error = std::io::Error::last_os_error();
        log_error(&format!(
            "taskbar-embed create-failed exstyle=0x{ex:08x} error={error}"
        ));
        return None;
    }
    let style = GetWindowLongPtrW(panel, GWL_STYLE) as u32;
    let child_style = (style & !WS_POPUP) | WS_CHILD | 0x0400_0000; // WS_CLIPSIBLINGS
    SetWindowLongPtrW(panel, GWL_STYLE, child_style as isize);
    let previous = SetParent(panel, tray);
    if GetParent(panel) != tray {
        let error = std::io::Error::last_os_error();
        log_error(&format!(
            "taskbar-embed setparent-failed panel=0x{:x} tray=0x{:x} prev=0x{:x} child_style=0x{child_style:08x} error={error}",
            panel as usize, tray as usize, previous as usize
        ));
        let _ = DestroyWindow(panel);
        return None;
    }
    TASKBAR_PANEL_HWND.store(panel as isize, Ordering::Release);
    TASKBAR_PANEL_TRAY.store(tray as isize, Ordering::Release);
    let ex_now = GetWindowLongPtrW(panel, GWL_EXSTYLE) as u32;
    log_error(&format!(
        "taskbar-embed panel-created panel=0x{:x} tray=0x{:x} style_before=0x{style:08x} style_after=0x{child_style:08x} exstyle=0x{ex_now:08x} child={} layered={} topmost={} noactivate={}",
        panel as usize, tray as usize,
        (child_style & WS_CHILD != 0) as u8,
        (ex_now & WS_EX_LAYERED != 0) as u8,
        (ex_now & WS_EX_TOPMOST != 0) as u8,
        (ex_now & WS_EX_NOACTIVATE_U32 != 0) as u8
    ));
    Some(panel)
}

/// Re-raises the embedded panel above any overlapping visible sibling (the
/// Win11 XAML content bridge) and reports whether it is clear. Throttled logs;
/// after `TASKBAR_PANEL_OCCLUDED_FALLBACK_TICKS` consecutive occluded checks
/// the caller falls back to the floating topmost surface.
unsafe fn ensure_taskbar_panel_order(anchor: HWND, reason: &str) -> bool {
    let panel = taskbar_panel_alive();
    if panel.is_null() {
        return false;
    }
    let tray = GetParent(panel);
    if tray.is_null() || IsWindow(tray) == 0 {
        return false;
    }
    let pr = taskbar_panel_rect_screen(panel);
    let occluders = taskbar_siblings_above(tray, panel, pr);
    if occluders.is_empty() {
        if TASKBAR_PANEL_OCCLUDED_STREAK.swap(0, Ordering::AcqRel) > 0 {
            log_error(&format!(
                "taskbar-embed occluded=0 source={reason} panel=0x{:x}",
                panel as usize
            ));
        }
        return true;
    }
    SetWindowPos(
        panel,
        HWND_TOP,
        0,
        0,
        0,
        0,
        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOSENDCHANGING,
    );
    let after = taskbar_siblings_above(tray, panel, pr);
    if after.is_empty() {
        TASKBAR_PANEL_OCCLUDED_STREAK.store(0, Ordering::Release);
        log_error(&format!(
            "taskbar-embed raised=1 source={reason} panel=0x{:x} anchor=0x{:x} occluders={}",
            panel as usize,
            anchor as usize,
            occluders
                .iter()
                .map(|(c, _)| c.as_str())
                .collect::<Vec<_>>()
                .join(",")
        ));
        return true;
    }
    let streak = TASKBAR_PANEL_OCCLUDED_STREAK.fetch_add(1, Ordering::AcqRel) + 1;
    log_error(&format!(
        "taskbar-embed occluded=1 source={reason} streak={streak} panel=0x{:x} above={}",
        panel as usize,
        after
            .iter()
            .map(|(c, r)| format!("{c}({},{},{},{})", r.0, r.1, r.2, r.3))
            .collect::<Vec<_>>()
            .join(" | ")
    ));
    false
}

/// Tries to attach/position the layered child panel inside a taskbar-shaped
/// parent (`tray`, normally `Shell_TrayWnd` at `taskbar_rect`). Returns false on
/// any failure; the caller then uses the legacy floating bar.
unsafe fn embed_bar_in_taskbar_into(
    anchor: HWND,
    tray: HWND,
    taskbar_rect: (i32, i32, i32, i32),
    geo: &monitor_bar::TaskbarLeftGeometry,
    dpi: u32,
) -> bool {
    let Some(panel) = ensure_taskbar_panel_created(tray) else {
        return false;
    };
    let mut origin: POINT = POINT { x: 0, y: 0 };
    if ClientToScreen(tray, &mut origin) == 0 {
        log_error("taskbar-embed client-origin-failed");
        cleanup_taskbar_panel("client-origin-failed");
        return false;
    }
    let (cx, cy, cw, ch) = monitor_bar::taskbar_embed_child_rect((origin.x, origin.y), geo);
    let mut tray_client: RECT = zeroed();
    GetClientRect(tray, &mut tray_client);
    let positioned = SetWindowPos(
        panel,
        HWND_TOP,
        cx,
        cy,
        cw,
        ch,
        SWP_NOACTIVATE | SWP_FRAMECHANGED | SWP_SHOWWINDOW,
    ) != 0;
    if !positioned {
        let error = std::io::Error::last_os_error();
        log_error(&format!(
            "taskbar-embed setwindowpos-failed panel=0x{:x} child=({cx},{cy},{cw},{ch}) error={error}",
            panel as usize
        ));
        cleanup_taskbar_panel("setwindowpos-failed");
        return false;
    }
    let mut wr: RECT = zeroed();
    GetWindowRect(panel, &mut wr);
    let mut cr: RECT = zeroed();
    GetClientRect(panel, &mut cr);
    let rect_ok = (wr.left, wr.top, wr.right, wr.bottom)
        == (geo.x, geo.y, geo.x + geo.width, geo.y + geo.height);
    let work_bottom = state().lock().unwrap().work_bottom;
    log_error(&format!(
        "topbar-geo mode=taskbar-left embed=child dpi={dpi} taskbar=({},{},{},{}) tray_client=({},{}) tray_origin=({},{}) child_rect=({cx},{cy},{cw},{ch}) child_screen=({},{},{},{}) child_client=({},{}) rect_ok={} gap_bottom_px={} work_bottom={work_bottom} workarea_gap_px={} panel=0x{:x} tray=0x{:x} style=0x{:08x} exstyle=0x{:08x}",
        taskbar_rect.0, taskbar_rect.1, taskbar_rect.2, taskbar_rect.3,
        tray_client.right - tray_client.left,
        tray_client.bottom - tray_client.top,
        origin.x, origin.y,
        wr.left, wr.top, wr.right, wr.bottom,
        cr.right - cr.left, cr.bottom - cr.top,
        rect_ok as u8,
        taskbar_rect.3 - wr.bottom,
        taskbar_rect.1 - work_bottom,
        panel as usize, tray as usize,
        GetWindowLongPtrW(panel, GWL_STYLE) as u32,
        GetWindowLongPtrW(panel, GWL_EXSTYLE) as u32
    ));
    if !rect_ok && ((wr.top - geo.y).abs() > 2 || (wr.left - geo.x).abs() > 2) {
        log_error(&format!(
            "taskbar-embed rect-mismatch want=({},{},{},{}) got=({},{},{},{}) fallback=floating",
            geo.x, geo.y, geo.x + geo.width, geo.y + geo.height,
            wr.left, wr.top, wr.right, wr.bottom
        ));
        cleanup_taskbar_panel("rect-mismatch");
        return false;
    }
    let pr = taskbar_panel_rect_screen(panel);
    let occluders = taskbar_siblings_above(tray, panel, pr);
    if !occluders.is_empty() {
        SetWindowPos(
            panel,
            HWND_TOP,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOSENDCHANGING,
        );
    }
    log_taskbar_panel_zorder(tray, panel, "place");
    let after = taskbar_siblings_above(tray, panel, pr);
    if !after.is_empty() {
        TASKBAR_PANEL_OCCLUDED_STREAK.store(1, Ordering::Release);
        log_error(&format!(
            "taskbar-embed occluded=1 source=place panel=0x{:x} above={} fallback=floating",
            panel as usize,
            after
                .iter()
                .map(|(c, r)| format!("{c}({},{},{},{})", r.0, r.1, r.2, r.3))
                .collect::<Vec<_>>()
                .join(" | ")
        ));
        cleanup_taskbar_panel("occluded-by-sibling");
        return false;
    }
    if IsWindowVisible(anchor) != 0 {
        ShowWindow(anchor, SW_HIDE);
    }
    // Embedded: no topmost z-order fighting, no WinEvent hooks.
    uninstall_taskbar_winevent_hook();
    LAST_PRESENT.lock().unwrap().take();
    TASKBAR_PRESENT_DIRTY.store(true, Ordering::Release);
    InvalidateRect(panel, null(), 0);
    UpdateWindow(panel);
    true
}

unsafe fn embed_bar_in_taskbar(
    anchor: HWND,
    probe: &TaskbarProbe,
    geo: &monitor_bar::TaskbarLeftGeometry,
    dpi: u32,
) -> bool {
    embed_bar_in_taskbar_into(anchor, probe.hwnd, probe.rect, geo, dpi)
}

/// v2.10.33 legacy placement: floating `WS_EX_TOPMOST` popup above the
/// taskbar. Kept as the automatic fallback when embedding is unavailable
/// (`LAIDESKLA_TASKBAR_EMBED=0`, SetParent failure, or persistent occlusion).
unsafe fn place_bar_taskbar_left_floating(
    hwnd: HWND,
    probe: &TaskbarProbe,
    geo: &monitor_bar::TaskbarLeftGeometry,
    available: i32,
    dpi: u32,
) -> bool {
    let style_changed = apply_taskbar_left_layer(hwnd, true);
    let positioned = SetWindowPos(
        hwnd,
        HWND_TOPMOST,
        geo.x,
        geo.y,
        geo.width,
        geo.height,
        SWP_NOACTIVATE | SWP_FRAMECHANGED,
    ) != 0;
    if !positioned || style_changed || IsWindowVisible(hwnd) == 0 {
        ShowWindow(hwnd, SW_SHOWNA);
    }
    *LAST_PRESENT.lock().unwrap() = None;
    TASKBAR_PRESENT_DIRTY.store(true, Ordering::Release);
    install_taskbar_winevent_hook(hwnd);
    log_error(&format!(
        "topbar-position mode=taskbar-left embed=floating hwnd=0x{:x} rect=({},{},{},{}) taskbar=({},{},{},{}) icon_left={:?} avail_w={} row1_h={} row2_h={} dpi={dpi} light={} layered=alpha1 style_changed={} positioned={} layout={}",
        hwnd as usize,
        geo.x, geo.y, geo.width, geo.height,
        probe.rect.0, probe.rect.1, probe.rect.2, probe.rect.3,
        probe.icon_left, available, geo.row1_h, geo.row2_h,
        TASKBAR_LIGHT.load(Ordering::Relaxed) as u8,
        style_changed as u8, positioned as u8,
        state().lock().unwrap().config.taskbar_left_layout()
    ));
    let _ = ensure_taskbar_left_on_top(hwnd, "place");
    repaint_taskbar_left(hwnd);
    true
}

unsafe fn place_bar_taskbar_left(hwnd: HWND, dpi: u32) -> bool {
    ui_watchdog::stage_enter(ui_watchdog::STAGE_TASKBAR_LEFT_PLACE);
    log_error(&format!(
        "ui-stage stage=taskbar-left-place phase=enter dpi={dpi} hwnd=0x{:x}",
        hwnd as usize
    ));
    refresh_taskbar_left_theme();
    let Some((probe, geo, available)) = taskbar_left_geometry_now(hwnd, dpi) else {
        LAST_BAR_PLACE_AVAIL.store(0, Ordering::Release);
        if let Ok(mut reason) = LAST_BAR_PLACE_FALLBACK.lock() {
            *reason = "taskbar-unsupported";
        }
        cleanup_taskbar_panel("taskbar-unsupported");
        log_error(&format!(
            "topbar-position mode=taskbar-left fallback=top reason=taskbar-unsupported dpi={dpi}"
        ));
        ui_stage_log_exit(ui_watchdog::STAGE_TASKBAR_LEFT_PLACE, "result=fallback-top");
        log_error("ui-stage stage=taskbar-left-place phase=exit ms=0 result=fallback-top");
        return false;
    };
    LAST_BAR_PLACE_AVAIL.store(available, Ordering::Release);
    if let Ok(mut reason) = LAST_BAR_PLACE_FALLBACK.lock() {
        *reason = "none";
    }
    let embed_enabled = taskbar_embed_enabled()
        && !TASKBAR_EMBED_FORCE_FLOATING.load(Ordering::Acquire);
    if embed_enabled && embed_bar_in_taskbar(hwnd, &probe, &geo, dpi) {
        TASKBAR_EMBED_FORCE_FLOATING.store(false, Ordering::Release);
        // Defensive: taskbar-left must never leave a top AppBar reservation
        // behind (e.g. after an early recovery fallback registered one).
        let (was_registered, old_w, old_h, callback) = {
            let s = state().lock().unwrap();
            (
                s.appbar_registered,
                s.screen_width,
                s.bar_height,
                s.appbar_callback,
            )
        };
        if was_registered {
            win32_host::remove_appbar(hwnd, old_w, old_h, callback);
            {
                let mut s = state().lock().unwrap();
                s.appbar_registered = false;
                s.layout = DesktopLayout::primary(old_w, 0, s.work_bottom, s.dpi);
            }
            log_error("taskbar-embed removed-stale-appbar=1");
        }
        // Snapshot under one short lock: two state().lock() temporaries inside
        // one format! argument list would both live to the end of the statement
        // and the second lock would self-deadlock the UI thread.
        let (work_bottom, appbar_registered, layout) = {
            let s = state().lock().unwrap();
            (
                s.work_bottom,
                s.appbar_registered,
                s.config.taskbar_left_layout().to_owned(),
            )
        };
        log_error(&format!(
            "topbar-position mode=taskbar-left embed=child hwnd=0x{:x} panel=0x{:x} rect=({},{},{},{}) taskbar=({},{},{},{}) icon_left={:?} avail_w={} row1_h={} row2_h={} dpi={dpi} light={} layered=alpha1 appbar_registered={} work_bottom={work_bottom} workarea_gap_px={} layout={}",
            hwnd as usize,
            taskbar_panel_alive() as usize,
            geo.x, geo.y, geo.width, geo.height,
            probe.rect.0, probe.rect.1, probe.rect.2, probe.rect.3,
            probe.icon_left, available, geo.row1_h, geo.row2_h,
            TASKBAR_LIGHT.load(Ordering::Relaxed) as u8,
            appbar_registered as u8,
            probe.rect.1 - work_bottom,
            layout
        ));
        ui_stage_log_exit(ui_watchdog::STAGE_TASKBAR_LEFT_PLACE, "result=placed-embedded");
        log_error("ui-stage stage=taskbar-left-place phase=exit result=placed-embedded");
        return true;
    }
    let reason = if embed_enabled { "embed-failed" } else { "embed-disabled" };
    log_error(&format!(
        "taskbar-embed fallback=floating reason={reason} dpi={dpi} hwnd=0x{:x}",
        hwnd as usize
    ));
    let placed = place_bar_taskbar_left_floating(hwnd, &probe, &geo, available, dpi);
    ui_stage_log_exit(ui_watchdog::STAGE_TASKBAR_LEFT_PLACE, "result=placed-floating");
    log_error("ui-stage stage=taskbar-left-place phase=exit result=placed-floating");
    placed
}

/// Applies the configured status-bar position immediately (settings combo):
/// `taskbar-left` removes the top AppBar reservation and embeds the bar in the
/// taskbar's left blank area; `top` restores the classic top AppBar, clock and
/// search box.
///
/// v2.10.28 fixes for the 「换成顶部显示后切换不回来」 report:
/// * the extended style (WS_EX_LAYERED / WS_EX_NOACTIVATE) is switched BEFORE
///   the AppBar is (re)positioned and committed with SWP_FRAMECHANGED, so the
///   window frame cache never keeps a stale layered state;
/// * `appbar_registered` is written to the live state right when ABM_REMOVE /
///   ABM_NEW is sent, so the synchronous WM_WINDOWPOSCHANGED / ABN_POSCHANGED
///   handlers never see the previous mode's registration (they used to call
///   ABM_WINDOWPOSCHANGED on a removed AppBar mid-switch);
/// * a failed taskbar-left placement is retried once after 40 ms before the
///   fallback, and the whole switch logs
///   `bar-pos-switch from=.. to=.. applied=.. avail_w=.. fallback=..`.
unsafe fn apply_top_bar_position(hwnd: HWND) -> Result<(), String> {
    if hwnd.is_null() || IsWindow(hwnd) == 0 {
        return Err("status-bar window is not available".to_owned());
    }
    let (
        width,
        height,
        dpi,
        bottom,
        show_bar,
        registered,
        callback,
        old_width,
        old_height,
        taskbar_left,
    ) = {
        let s = state().lock().unwrap();
        (
            s.screen_width,
            s.bar_height,
            s.dpi,
            s.work_bottom,
            s.config.show_topbar(),
            s.appbar_registered,
            s.appbar_callback,
            s.screen_width,
            s.bar_height,
            s.config.top_bar_on_taskbar_left(),
        )
    };
    let to = if taskbar_left { "taskbar-left" } else { "top" };
    let from = {
        let mut last = BAR_POSITION_LAST.lock().unwrap();
        match *last {
            Some(mode) => mode,
            None => {
                let derived = if taskbar_left { "top" } else { "taskbar-left" };
                *last = Some(derived);
                derived
            }
        }
    };
    let mut appbar_registered = registered;
    let mut layout_top = 0i32;
    let mut placed_taskbar = false;
    let mut fallback: &'static str = "none";
    LAST_BAR_PLACE_AVAIL.store(0, Ordering::Release);
    if let Ok(mut reason) = LAST_BAR_PLACE_FALLBACK.lock() {
        *reason = "none";
    }
    ui_watchdog::stage_enter(ui_watchdog::STAGE_APPLY_POSITION);
    if taskbar_left {
        // Explicit position apply: allow the embedded path to retry after an
        // earlier occlusion fallback.
        TASKBAR_EMBED_FORCE_FLOATING.store(false, Ordering::Release);
        if registered {
            win32_host::remove_appbar(hwnd, old_width, old_height, callback);
            appbar_registered = false;
            // Persist immediately: the SetWindowPos inside placement fires
            // WM_WINDOWPOSCHANGED synchronously and must not report to a
            // removed AppBar.
            state().lock().unwrap().appbar_registered = false;
        }
        if show_bar {
            placed_taskbar = place_bar_taskbar_left(hwnd, dpi);
            if !placed_taskbar {
                // One short retry: the shell may need a moment after ABM_REMOVE.
                std::thread::sleep(Duration::from_millis(40));
                placed_taskbar = place_bar_taskbar_left(hwnd, dpi);
            }
            if !placed_taskbar {
                // Graceful fallback to the classic top bar (never squeeze icons).
                // Fallback is opaque again: drop the layered colour-key style.
                fallback = LAST_BAR_PLACE_FALLBACK
                    .lock()
                    .map(|reason| *reason)
                    .unwrap_or("taskbar-unsupported");
                apply_taskbar_left_layer(hwnd, false);
                match win32_host::register_appbar(hwnd, width, height, callback) {
                    Ok(()) => {
                        appbar_registered = true;
                        layout_top = height;
                        state().lock().unwrap().appbar_registered = true;
                        log_error(&format!(
                            "topbar-position taskbar-left fallback=top reason={fallback} avail_w={} applied=0",
                            LAST_BAR_PLACE_AVAIL.load(Ordering::Relaxed)
                        ));
                    }
                    Err(error) => {
                        fallback = "appbar-register-failed";
                        log_error(&format!("topbar fallback top: {error}"));
                    }
                }
            }
        } else {
            // Bar hidden: still drop the AppBar reservation and the layered style.
            apply_taskbar_left_layer(hwnd, false);
            fallback = "show_bar=0";
        }
    } else {
        // v2.10.28: leave the layered taskbar-left style BEFORE repositioning
        // so position_appbar's SetWindowPos(SWP_FRAMECHANGED) commits the
        // non-layered frame of the classic opaque top bar.
        apply_taskbar_left_layer(hwnd, false);
        if show_bar {
            let result = if registered {
                win32_host::position_appbar(hwnd, width, height, callback)
            } else {
                win32_host::register_appbar(hwnd, width, height, callback)
            };
            match result {
                Ok(()) => {
                    appbar_registered = true;
                    layout_top = height;
                }
                Err(error) => {
                    fallback = "appbar-register-failed";
                    log_error(&format!("AppBar reposition: {error}"));
                }
            }
        } else if registered {
            win32_host::remove_appbar(hwnd, old_width, old_height, callback);
            appbar_registered = false;
            fallback = "show_bar=0";
        } else {
            fallback = "show_bar=0";
        }
    }
    {
        let mut s = state().lock().unwrap();
        s.appbar_registered = appbar_registered;
        s.layout = DesktopLayout::primary(width, layout_top, bottom, dpi);
    }
    let hidden = state().lock().unwrap().fullscreen_hidden;
    // v2.10.21 anti-flicker: only call ShowWindow when visibility actually
    // changes; a mode switch that re-applied the layered style or placement
    // already showed the window explicitly above.
    let want_visible = show_bar && !hidden;
    // v2.10.35: in embedded taskbar-left mode the visible surface is the child
    // panel under Shell_TrayWnd; the top-level anchor stays hidden (messages,
    // timers, tray icon only).
    let surface = if taskbar_left && taskbar_embed_active() {
        if IsWindowVisible(hwnd) != 0 {
            ShowWindow(hwnd, SW_HIDE);
        }
        taskbar_surface_hwnd(hwnd)
    } else {
        hwnd
    };
    if (IsWindowVisible(surface) != 0) != want_visible {
        ShowWindow(surface, if want_visible { SW_SHOWNA } else { SW_HIDE });
    }
    let (edit, show_search) = {
        let s = state().lock().unwrap();
        (s.search_hwnd, s.config.show_search())
    };
    if !edit.is_null() {
        ShowWindow(
            edit,
            if show_search && !(taskbar_left && placed_taskbar) {
                SW_SHOW
            } else {
                SW_HIDE
            },
        );
    }
    let _ = ensure_embedded(true);
    InvalidateRect(surface, null(), 0);
    if want_visible {
        UpdateWindow(surface);
    }
    let snapshot = current_geometry(hwnd);
    {
        let mut s = state().lock().unwrap();
        if s.appbar_registered {
            s.geometry.note_applied(snapshot, Instant::now());
        } else {
            s.geometry.note_layout(snapshot);
        }
    }
    if let Ok(mut last) = BAR_POSITION_LAST.lock() {
        *last = Some(to);
    }
    log_error(&format!(
        "topbar-position applied mode={} show_bar={show_bar} appbar_registered={appbar_registered} layout_top={layout_top} taskbar_left={placed_taskbar} dpi={dpi}",
        if taskbar_left { "taskbar-left" } else { "top" }
    ));
    let applied = match to {
        "taskbar-left" => placed_taskbar,
        _ => appbar_registered,
    };
    let avail_w = LAST_BAR_PLACE_AVAIL.load(Ordering::Relaxed);
    BAR_POS_SWITCH_COUNT.fetch_add(1, Ordering::Relaxed);
    log_error(&format!(
        "bar-pos-switch from={from} to={to} applied={} avail_w={avail_w} fallback={fallback} taskbar_left_placed={} appbar_registered={} visible={} embed={} panel=0x{:x}",
        applied as u8,
        placed_taskbar as u8,
        appbar_registered as u8,
        (IsWindowVisible(surface) != 0) as u8,
        if taskbar_embed_active() { "child" } else { "floating-or-top" },
        taskbar_panel_alive() as usize
    ));
    ui_stage_log_exit(ui_watchdog::STAGE_APPLY_POSITION, "result=ok");
    Ok(())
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
    let (old_width, old_height, registered, show_bar, hidden, callback, taskbar_left) = {
        let s = state().lock().unwrap();
        (
            s.screen_width,
            s.bar_height,
            s.appbar_registered,
            s.config.show_topbar(),
            s.fullscreen_hidden,
            s.appbar_callback,
            s.config.top_bar_on_taskbar_left(),
        )
    };
    let rebuild = trigger == GeometryTrigger::ShellRecovery;
    if trigger == GeometryTrigger::Changed {
        let s = state().lock().unwrap();
        // In taskbar-left mode the bar must NOT be registered as a top AppBar
        // (the top of the screen stays free for the partitions).
        let registration_current = if taskbar_left {
            !registered
        } else {
            registered == show_bar
        };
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
        let top_reserve = if show_bar && !taskbar_left { height } else { 0 };
        s.layout = DesktopLayout::primary(width, top_reserve, bottom, dpi);
        // AppBar positioning can synchronously send WM_WINDOWPOSCHANGED; keep
        // the callback from notifying a registration while it is being rebuilt.
        s.appbar_registered = false;
    }

    if rebuild && registered && !hwnd.is_null() {
        win32_host::remove_appbar(hwnd, old_width, old_height, callback);
    }
    let mut appbar_registered = false;
    if hwnd.is_null() {
        log_error("AppBar reconfiguration: status-bar window is not available");
    } else if taskbar_left {
        if registered {
            win32_host::remove_appbar(hwnd, old_width, old_height, callback);
        }
        if show_bar {
            if !place_bar_taskbar_left(hwnd, dpi) {
                // Taskbar unusable → graceful fallback to the classic top bar.
                apply_taskbar_left_layer(hwnd, false);
                match win32_host::register_appbar(hwnd, width, height, callback) {
                    Ok(()) => {
                        appbar_registered = true;
                        let mut s = state().lock().unwrap();
                        s.layout = DesktopLayout::primary(width, height, bottom, dpi);
                    }
                    Err(error) => log_error(&format!("AppBar reconfiguration (fallback): {error}")),
                }
            }
        }
    } else if show_bar {
        let appbar_result = if rebuild || !registered {
            win32_host::register_appbar(hwnd, width, height, callback)
        } else {
            win32_host::position_appbar(hwnd, width, height, callback)
        };
        appbar_registered = appbar_result.is_ok();
        if let Err(error) = &appbar_result {
            log_error(&format!("AppBar reconfiguration: {error}"));
        }
        if rebuild {
            appbar_result?;
        }
        // Back in「顶部」mode: make sure the taskbar-left layered colour key is off.
        apply_taskbar_left_layer(hwnd, false);
    } else if registered {
        win32_host::remove_appbar(hwnd, old_width, old_height, callback);
        apply_taskbar_left_layer(hwnd, false);
    } else if !taskbar_left {
        apply_taskbar_left_layer(hwnd, false);
    }
    state().lock().unwrap().appbar_registered = appbar_registered;

    if !hwnd.is_null() {
        let surface = if taskbar_left && taskbar_embed_active() {
            if IsWindowVisible(hwnd) != 0 {
                ShowWindow(hwnd, SW_HIDE);
            }
            taskbar_surface_hwnd(hwnd)
        } else {
            hwnd
        };
        ShowWindow(
            surface,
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
        // lets the monitor line use its width. v2.10.17: taskbar-left mode has
        // no search box either (the bar is only 2 compact rows).
        ShowWindow(
            edit,
            if show_search && !taskbar_left {
                SW_SHOW
            } else {
                SW_HIDE
            },
        );
        InvalidateRect(edit, null(), 0);
    }
    refresh_all();
    for block in 2..=5 {
        sync_box_tooltips(block);
    }
    let _ = ensure_embedded(true)?;
    if !hwnd.is_null() {
        let surface = if taskbar_left && taskbar_embed_active() {
            taskbar_surface_hwnd(hwnd)
        } else {
            hwnd
        };
        InvalidateRect(surface, null(), 0);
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
        set_taskbar_surface_visible(hwnd, !fullscreen);
    }
    if foreground_changed || transition {
        if (transition && !fullscreen) || (foreground_changed && is_shell_desktop) {
            if let Err(error) = ensure_embedded(true) {
                log_error(&format!("foreground-change embed refresh: {error}"));
            }
        }
        invalidate_taskbar_surface(hwnd);
    }
    // v2.10.17 §8: keep the taskbar-left bar glued to the taskbar's left blank
    // area (taskbar resize / DPI / icon growth) and follow taskbar visibility.
    let (taskbar_left, show_bar_now, dpi, hidden_now) = {
        let s = state().lock().unwrap();
        (
            s.config.top_bar_on_taskbar_left(),
            s.config.show_topbar(),
            s.dpi,
            s.fullscreen_hidden,
        )
    };
    if taskbar_left && show_bar_now && !hidden_now && !hwnd.is_null() {
        // v2.10.18: stage-trace the 250 ms probe so a Shell_TrayWnd stall shows
        // up in the watchdog line; slow probes are logged (> 50 ms).
        ui_watchdog::stage_enter(ui_watchdog::STAGE_TASKBAR_LEFT_PLACE);
        let probe_started = Instant::now();
        if let Some((probe, geo, _available)) = taskbar_left_geometry_now(hwnd, dpi) {
            let surface = taskbar_surface_hwnd(hwnd);
            let surface_valid = !surface.is_null() && IsWindow(surface) != 0;
            let mut cur: RECT = zeroed();
            if surface_valid {
                GetWindowRect(surface, &mut cur);
            }
            let rect_mismatch = !surface_valid
                || cur.left != geo.x
                || cur.top != geo.y
                || (cur.right - cur.left) != geo.width
                || (cur.bottom - cur.top) != geo.height;
            let parent_mismatch = taskbar_embed_active()
                && TASKBAR_PANEL_TRAY.load(Ordering::Acquire) as HWND != probe.hwnd;
            if rect_mismatch
                || parent_mismatch
                || (IsWindowVisible(probe.hwnd) == 0
                    && surface_valid
                    && IsWindowVisible(surface) != 0)
            {
                let _ = place_bar_taskbar_left(hwnd, dpi);
                let fresh = taskbar_surface_hwnd(hwnd);
                InvalidateRect(fresh, null(), 0);
            }
            let surface = taskbar_surface_hwnd(hwnd);
            if IsWindowVisible(probe.hwnd) == 0 {
                if IsWindowVisible(surface) != 0 {
                    let _ = ShowWindow(surface, SW_HIDE);
                }
            } else if IsWindowVisible(surface) == 0 {
                let _ = ShowWindow(surface, SW_SHOWNA);
                repaint_taskbar_left(surface);
            }
            if taskbar_embed_active() {
                // v2.10.35: embedded child in Shell_TrayWnd's own window tree.
                // Only verify sibling z-order above it (Win11 XAML content
                // bridge); never fight the taskbar for topmost.
                if !ensure_taskbar_panel_order(hwnd, "timer")
                    && TASKBAR_PANEL_OCCLUDED_STREAK.load(Ordering::Acquire)
                        >= TASKBAR_PANEL_OCCLUDED_FALLBACK_TICKS
                {
                    log_error("taskbar-embed fallback=floating reason=occluded-by-sibling");
                    TASKBAR_EMBED_FORCE_FLOATING.store(true, Ordering::Release);
                    cleanup_taskbar_panel("occluded-fallback");
                    let _ = place_bar_taskbar_left(hwnd, dpi);
                }
            } else {
                // Legacy floating surface: clicking the taskbar raises
                // Shell_TrayWnd above our topmost bar; put it back on top.
                let _ = ensure_taskbar_left_on_top(hwnd, "timer");
            }
        }
        let probe_ms = probe_started.elapsed().as_millis();
        if probe_ms >= 50 {
            log_error(&format!(
                "ui-stage stage=taskbar-left-place phase=probe-exit ms={probe_ms} slow=1"
            ));
        }
        let _ = ui_watchdog::stage_exit(ui_watchdog::STAGE_TASKBAR_LEFT_PLACE);
        ui_watchdog::beat();
    }
    ui_watchdog::beat();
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
        for (&block, box_state) in s.boxes.iter_mut() {
            if !box_state.hwnd.is_null() && IsWindow(box_state.hwnd) == 0 {
                shell_host::forget_if_dead(block);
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
    let work_bottom_raw = work_area_bottom(width);
    // v2.10.35: keep the native zones flush with the bottom-docked taskbar top
    // (close any stale work-area gap; never shrink for auto-hide).
    let taskbar_top_raw = probe_taskbar().map(|probe| probe.rect.1);
    let bottom = monitor_bar::resolve_layout_bottom(work_bottom_raw, taskbar_top_raw);
    if bottom != work_bottom_raw {
        static WORKAREA_GAP_LOG_MS: AtomicU64 = AtomicU64::new(0);
        let now = ui_watchdog::now_ms();
        let last = WORKAREA_GAP_LOG_MS.load(Ordering::Relaxed);
        if last == 0 || now.saturating_sub(last) >= 5_000 {
            WORKAREA_GAP_LOG_MS.store(now, Ordering::Relaxed);
            log_error(&format!(
                "layout-bottom gap-guard work_area_bottom={work_bottom_raw} taskbar_top={bottom} delta_px={} source=refresh_all",
                bottom - work_bottom_raw
            ));
        }
    }
    let layout_changed = bottom != old_bottom;
    if layout_changed {
        let mut s = state().lock().unwrap();
        s.work_bottom = bottom;
        let bar_offset = if s.config.show_topbar() && !s.config.top_bar_on_taskbar_left() {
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
                        short_title: String::new(),
                        hidden: block != 5,
                        locked: false,
                        item_positions: BTreeMap::new(),
                    })
                })
        };
        let Some(current) = current else {
            continue;
        };
        // v2.10.22: a folder chosen via 「选择文件夹…」 stays bound even when
        // the partition root scan has no matching numbered directory.
        let custom_folder = {
            let s = state().lock().unwrap();
            s.config.fence_custom_folder(block, current.sub) && current.path.is_dir()
        };
        let part = if custom_folder {
            Some(laideskla::partitions::Partition {
                id: laideskla::partitions::PartitionId {
                    block,
                    sub: current.sub,
                },
                title: current.title.clone(),
                path: current.path.clone(),
            })
        } else if let Some(part) = parts.iter().find(|part| part.id.sub == current.sub) {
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
        let (create_window, config_changed, tooltips_changed, native_path_change) = {
            let mut s = state().lock().unwrap();
            s.missing_since.remove(&block);
            let columns = s.layout.columns(block);
            let positions = config_positions_for_sub(&s.config, block, part.id.sub);
            let mut changed_fence = None;
            let result = if let Some(b) = s.boxes.get_mut(&block) {
                let path_changed = b.fence.path != part.path;
                let binding_changed =
                    b.fence.sub != part.id.sub || path_changed || b.fence.title != part.title;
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
                let native_change = path_changed.then(|| (part.path.clone(), b.fence.locked));
                (
                    b.hwnd.is_null(),
                    binding_changed,
                    tooltips_changed,
                    native_change,
                )
            } else {
                let fence = FenceInfo {
                    block,
                    sub: part.id.sub,
                    path: part.path.clone(),
                    title: part.title.clone(),
                    short_title: s.config.fence_short_title_for(block, part.id.sub),
                    hidden: block != 5,
                    locked: false,
                    item_positions: positions,
                };
                let mut entries = list_workspace_entries(&part.path);
                sort_entries_by_positions(&mut entries, &fence.item_positions, columns);
                let signature = entry_signature(&entries);
                changed_fence = Some(fence.clone());
                let new_locked = fence.locked;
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
                (true, true, true, Some((part.path.clone(), new_locked)))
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
        if let Some((new_path, locked)) = native_path_change {
            if let Err(error) = shell_host::switch_folder(block, &new_path, locked) {
                log_error(&format!(
                    "native zone binding change block {block}: {error}"
                ));
            }
            attach_native_view(block);
        }
    }
    let (bar, edit) = {
        let s = state().lock().unwrap();
        (s.bar_hwnd, s.search_hwnd)
    };
    let _ = ensure_embedded(false);
    // 1 s native-zone observer: async item-count poll, steady item/selection/
    // view-state logs and the foreground-change focus check.
    shell_host::tick();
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
    // v2.10.35: embedded taskbar-left panel (child of Shell_TrayWnd) shares this
    // window proc for paint / mouse input, but is disposable: Explorer restart
    // destroys it with its parent and MUST NOT run the app-wide WM_DESTROY
    // cleanup below (the top-level anchor `bar` keeps the process alive).
    if TASKBAR_PANEL_HWND.load(Ordering::Acquire) == hwnd as isize {
        match msg {
            WM_DESTROY => {
                let _ = TASKBAR_PANEL_HWND.compare_exchange(
                    hwnd as isize,
                    0,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                );
                TASKBAR_PANEL_TRAY.store(0, Ordering::Release);
                TASKBAR_PANEL_OCCLUDED_STREAK.store(0, Ordering::Release);
                LAST_PRESENT.lock().unwrap().take();
                if let Ok(mut cache) = LAST_TASKBAR_PLAN.lock() {
                    *cache = None;
                }
                TASKBAR_PRESENT_DIRTY.store(true, Ordering::Release);
                log_error(&format!(
                    "taskbar-embed panel-destroyed panel=0x{:x} reason=window-destroyed (anchor kept)",
                    hwnd as usize
                ));
                return 0;
            }
            WM_WINDOWPOSCHANGED
            | WM_ACTIVATEAPP
            | WM_DPICHANGED_MESSAGE
            | WM_DISPLAYCHANGE
            | WM_SETTINGCHANGE
            | WM_POWERBROADCAST_MESSAGE
            | WM_WTSSESSION_CHANGE_MESSAGE
            | WM_DEVICECHANGE_MESSAGE
            | WM_TIMER
            | WM_MONITOR_UPDATE => {
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            _ => {}
        }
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
        // v2.10.35: the old Shell_TrayWnd (and our embedded child panel with
        // it) is gone; forget stale handles/caches and let the recovery pass
        // re-create the panel under the new taskbar.
        TASKBAR_TRAY_HWND.store(0, Ordering::Release);
        TASKBAR_EMBED_FORCE_FLOATING.store(false, Ordering::Release);
        cleanup_taskbar_panel("taskbarcreated");
        log_error(&format!(
            "taskbar-embed taskbarcreated panel_reset=1 anchor=0x{:x} shell_recovery_pending=1",
            hwnd as usize
        ));
        PostMessageW(hwnd, WM_DEFER_SHELL_RECOVERY, 0, 0);
        return 0;
    }
    if msg == win32_system::WAKE_MESSAGE {
        let show_bar = {
            let s = state().lock().unwrap();
            s.config.show_topbar() && !s.fullscreen_hidden
        };
        if show_bar {
            set_taskbar_surface_visible(hwnd, true);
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
        WM_ERASEBKGND => 1,
        WM_CONTEXTMENU => {
            // v2.10.18: keyboard / synthetic context-menu requests on the
            // taskbar-left bar open the same shared tray menu as right-click.
            let (taskbar_left, dividers_shown, monitor_shown, watchdog_enabled, dpi) = {
                let s = state().lock().unwrap();
                (
                    s.config.top_bar_on_taskbar_left(),
                    s.config.show_dividers(),
                    s.config.show_monitor(),
                    s.config.watchdog_enabled(),
                    s.dpi,
                )
            };
            if taskbar_left {
                let mut pt = POINT { x: 0, y: 0 };
                if lp == -1 {
                    let _ = GetCursorPos(&mut pt);
                } else {
                    pt.x = (lp as u32 & 0xffff) as i16 as i32;
                    pt.y = ((lp as u32 >> 16) & 0xffff) as i16 as i32;
                    let _ = ClientToScreen(hwnd, &mut pt);
                }
                let mut client = pt;
                let _ = ScreenToClient(hwnd, &mut client);
                let zone = taskbar_left_snapshot(hwnd).plan.hit(client.x, client.y);
                let owner = taskbar_anchor_hwnd(hwnd);
                match zone {
                    Some(monitor_bar::TaskbarLeftHit::Zone(block)) => {
                        show_taskbar_left_zone_menu(owner, pt.x, pt.y, block)
                    }
                    _ => show_taskbar_left_menu(
                        owner,
                        pt.x,
                        (pt.y - scale(30, dpi)).max(0),
                        dividers_shown,
                        monitor_shown,
                        watchdog_enabled,
                    ),
                }
            }
            0
        }
        WM_PAINT => {
            paint_topbar(hwnd);
            0
        }
        WM_NCHITTEST => {
            // v2.10.19: in taskbar-left mode every pixel (including the alpha=1
            // background) must belong to our client area — never HTTRANSPARENT /
            // HTCAPTION — so clicks and right-clicks stay on our bar and never
            // reach the system taskbar beneath.
            let taskbar_left_now = state().lock().unwrap().config.top_bar_on_taskbar_left();
            if taskbar_left_now {
                HTCLIENT as LRESULT
            } else {
                DefWindowProcW(hwnd, msg, wp, lp)
            }
        }
        WM_LBUTTONUP => {
            let x = (lp as u32 & 0xffff) as i16 as i32;
            let y = ((lp as u32 >> 16) & 0xffff) as i16 as i32;
            // v2.10.17 §8 / v2.10.18 / v2.10.19: taskbar-left mode — zone
            // chips (layout A) and full-height big buttons (layout B) switch
            // partitions. Hit-testing reads the exact same pure `TaskbarLeftPlan`
            // rects the layered paint uses.
            let taskbar_left = {
                let s = state().lock().unwrap();
                s.config.top_bar_on_taskbar_left()
            };
            if taskbar_left {
                let switch_started = Instant::now();
                // v2.10.26 fast zone response: reuse the plan the last paint
                // already built (no state lock, no GDI measuring on click);
                // fall back to a fresh snapshot only when no plan is cached.
                let cached = LAST_TASKBAR_PLAN
                    .lock()
                    .ok()
                    .and_then(|guard| guard.clone())
                    .filter(|(bar, _)| *bar == hwnd as isize)
                    .map(|(_, plan)| plan);
                let plan = match cached {
                    Some(plan) => plan,
                    None => taskbar_left_snapshot(hwnd).plan,
                };
                match plan.hit(x, y) {
                    Some(monitor_bar::TaskbarLeftHit::Zone(block)) => {
                        toggle_block_visibility(hwnd, block);
                        log_error(&format!(
                            "zone-switch source=taskbar-left block={block} zone-switch-ms={:.2}",
                            switch_started.elapsed().as_secs_f64() * 1000.0
                        ));
                    }
                    _ => {
                        // v2.10.24: clicking a bordered monitor cell (CPU / GPU /
                        // 内存 / 硬盘 / 网速) opens the same detail popup the top
                        // bar uses, anchored above the taskbar.
                        if let Some(cell) = plan.monitor_cell_at(x, y) {
                            let key = cell.key.clone();
                            let mut pt = POINT {
                                x: cell.rect.x + cell.rect.w / 2,
                                y: cell.rect.y + cell.rect.h / 2,
                            };
                            let _ = ClientToScreen(hwnd, &mut pt);
                            open_taskbar_monitor_detail(pt.x, &key);
                        }
                    }
                }
                return 0;
            }
            // v2.9.4: a left click on the traffic readout opens the detailed
            // traffic popup, a left click on the GPU field opens the GPU details
            // popup; v2.9.6 adds the disk details popup on the DISK/硬盘 field.
            // Every other click goes to the partition buttons.
            // v2.10.25: a left click on the CPU field opens the CPU details
            // popup (usage + temperature curve) — same popup the taskbar-left
            // CPU monitor cell opens.
            if open_cpu_from_bar(hwnd, x) {
                return 0;
            }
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
            // v2.10.17 §8: taskbar-left mode right-click shows the shared tray
            // menu anchored at the bar's screen top-left.
            // v2.10.18 hang fix: v2.10.17 evaluated `state().lock().unwrap().dpi`
            // inline inside the `show_tray_menu_below(...)` call; that temporary
            // MutexGuard lives until the end of the statement, i.e. it stayed
            // held across the modal menu loop — the 250 ms WM_TIMER then
            // deadlocked on `state().lock()` (same thread). Read `dpi` inside
            // the tuple scope and drop the guard before calling the menu.
            {
                let (taskbar_left, dividers_shown, monitor_shown, watchdog_enabled, dpi) = {
                    let s = state().lock().unwrap();
                    (
                        s.config.top_bar_on_taskbar_left(),
                        s.config.show_dividers(),
                        s.config.show_monitor(),
                        s.config.watchdog_enabled(),
                        s.dpi,
                    )
                };
                if taskbar_left {
                    let mut anchor = POINT { x: x.max(0), y: 0 };
                    let _ = ClientToScreen(hwnd, &mut anchor);
                    // v2.10.24: right-click on a zone chip / big button opens
                    // the exact same partition menu as the top bar.
                    // v2.10.35: menus/actions are owned by the top-level anchor
                    // even when the click arrived on the embedded child panel.
                    let owner = taskbar_anchor_hwnd(hwnd);
                    match taskbar_left_snapshot(hwnd).plan.hit(x, y) {
                        Some(monitor_bar::TaskbarLeftHit::Zone(block)) => {
                            show_taskbar_left_zone_menu(
                                owner,
                                anchor.x,
                                (anchor.y - scale(30, dpi)).max(0),
                                block,
                            );
                        }
                        _ => {
                            show_taskbar_left_menu(
                                owner,
                                anchor.x,
                                (anchor.y - scale(30, dpi)).max(0),
                                dividers_shown,
                                monitor_shown,
                                watchdog_enabled,
                            );
                        }
                    }
                    return 0;
                }
            }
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
                // v2.10.18: all `state()` guards above were dropped before
                // this call; the custom modal menu loop (GetMessage /
                // DispatchMessage on this thread) can dispatch WM_TIMER /
                // WM_PAINT freely without any lock held.
                let mut anchor = POINT {
                    x: x.max(scale(8, dpi)),
                    y: bar_height,
                };
                let _ = ClientToScreen(hwnd, &mut anchor);
                ui_watchdog::stage_enter(ui_watchdog::STAGE_TRAY_MENU);
                let started = Instant::now();
                log_error(&format!(
                    "tray-menu source=topbar-left anchor=({},{}) enter=1",
                    anchor.x, anchor.y
                ));
                let action = win32_system::show_tray_menu_below(
                    hwnd,
                    anchor.x,
                    anchor.y,
                    dividers_shown,
                    monitor_shown,
                    watchdog_enabled,
                );
                ui_stage_log_exit(
                    ui_watchdog::STAGE_TRAY_MENU,
                    &format!("ms={}", started.elapsed().as_millis()),
                );
                log_error(&format!(
                    "tray-menu source=topbar-left exit=1 ms={} action={:?}",
                    started.elapsed().as_millis(),
                    action
                ));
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
                ui_watchdog::stage_enter(ui_watchdog::STAGE_TRAY_MENU);
                let started = Instant::now();
                let chosen =
                    win32_menu::show_menu(hwnd, &entries, MenuPlacement::BelowPoint(anchor));
                ui_stage_log_exit(
                    ui_watchdog::STAGE_TRAY_MENU,
                    &format!("ms={} source=topbar-monitor", started.elapsed().as_millis()),
                );
                if let Some(chosen) = chosen {
                    handle_monitor_menu_choice(hwnd, chosen);
                }
            } else {
                ui_watchdog::stage_enter(ui_watchdog::STAGE_TRAY_MENU);
                let started = Instant::now();
                let _ = bar_menu(hwnd, x, y);
                ui_stage_log_exit(
                    ui_watchdog::STAGE_TRAY_MENU,
                    &format!(
                        "ms={} source=topbar-partition",
                        started.elapsed().as_millis()
                    ),
                );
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
            maybe_log_resource_heartbeat();
            0
        }
        WM_TIMER if wp == TIMER_FULLSCREEN => {
            let tick_started = Instant::now();
            check_fullscreen_and_shell_layer(hwnd);
            ui_watchdog::beat();
            let tick_ms = tick_started.elapsed().as_millis();
            if tick_ms >= 250 {
                log_error(&format!(
                    "ui-slow timer=fullscreen elapsed_ms={tick_ms} threshold_ms=250"
                ));
            }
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
            let (popup, gpu_popup, disk_popup, cpu_popup, taskbar_left) = {
                let s = state().lock().unwrap();
                if s.shutting_down {
                    return 0;
                }
                (
                    s.traffic_popup_hwnd,
                    s.gpu_popup_hwnd,
                    s.disk_popup_hwnd,
                    s.cpu_popup_hwnd,
                    s.config.top_bar_on_taskbar_left(),
                )
            };
            // v2.10.17 §8: taskbar-left bar is a compact 2-row surface — repaint
            // the whole small window instead of the top-bar plan rectangle.
            if taskbar_left {
                // v2.10.35: repaint the embedded child panel when it is the
                // visible surface; fall back to the anchor when floating.
                let surface = taskbar_surface_hwnd(hwnd);
                if !surface.is_null() && IsWindow(surface) != 0 {
                    InvalidateRect(surface, null(), 0);
                }
            } else {
                // v2.10.0: flicker fix — invalidate only the monitor readout
                // rectangle with bErase = FALSE (the bar paints in a GDI memory
                // back buffer and never lets Windows erase its background).
                let plan = monitor_invalidate_plan(hwnd);
                if !plan.rect.is_empty() {
                    let rect = RECT {
                        left: plan.rect.left,
                        top: plan.rect.top,
                        right: plan.rect.right,
                        bottom: plan.rect.bottom,
                    };
                    InvalidateRect(hwnd, &rect, plan.erase as i32);
                }
            }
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
            if !cpu_popup.is_null() && IsWindow(cpu_popup) != 0 {
                InvalidateRect(cpu_popup, null(), 0);
            }
            0
        }
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
            // "Follow system" theme reacts to Windows personalisation changes.
            refresh_system_theme_if_needed();
            // v2.10.18: the taskbar light/dark mode may have changed too.
            let taskbar_left_now = state().lock().unwrap().config.top_bar_on_taskbar_left();
            if taskbar_left_now {
                let changed = refresh_taskbar_left_theme();
                if changed {
                    log_error(&format!(
                        "topbar-position taskbar-left theme-refresh light={}",
                        TASKBAR_LIGHT.load(Ordering::Relaxed) as u8
                    ));
                    InvalidateRect(hwnd, null(), 0);
                }
            }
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
            let (notify, taskbar_left_now, visible_now, hidden_now) = {
                let s = state().lock().unwrap();
                (
                    s.appbar_registered.then_some((
                        s.screen_width,
                        s.bar_height,
                        s.appbar_callback,
                    )),
                    s.config.top_bar_on_taskbar_left(),
                    s.config.show_topbar(),
                    s.fullscreen_hidden,
                )
            };
            if let Some((width, height, callback)) = notify {
                // Guard dropped first: SHAppBarMessage can synchronously
                // re-enter this proc (ABN_POSCHANGED) which locks state.
                win32_host::notify_appbar_window_pos_changed(hwnd, width, height, callback);
            }
            let result = DefWindowProcW(hwnd, msg, wp, lp);
            // v2.10.18: any Z-order change while in taskbar-left mode (taskbar
            // activation, show-desktop, tray click) re-checks we stay above
            // Shell_TrayWnd; a re-raise repaints fully (no black/blank bar).
            if taskbar_left_now && visible_now && !hidden_now {
                let _ = ensure_taskbar_left_on_top(hwnd, "windowposchanged");
            }
            result
        }
        WM_ACTIVATEAPP => {
            let (taskbar_left_now, show_bar_now, hidden_now) = {
                let s = state().lock().unwrap();
                (
                    s.config.top_bar_on_taskbar_left(),
                    s.config.show_topbar(),
                    s.fullscreen_hidden,
                )
            };
            let result = DefWindowProcW(hwnd, msg, wp, lp);
            if taskbar_left_now && show_bar_now && !hidden_now {
                // v2.10.20 anti-flicker: only re-assert Z-order (no forced
                // repaint); the retained layered surface stays as-is.
                let _ = ensure_taskbar_left_on_top(hwnd, "activateapp");
            }
            result
        }
        WM_KEYDOWN if wp as u16 == VK_ESCAPE => 0,
        WM_QUERYENDSESSION => {
            // v2.10.5: Windows is logging off / shutting down — persist every
            // zone's icon layout before the session ends.
            shell_host::save_all("query-endsession");
            1
        }
        WM_ENDSESSION => {
            if wp != 0 {
                shell_host::save_all("session-end");
            }
            0
        }
        WM_DESTROY => {
            KillTimer(hwnd, TIMER_REFRESH);
            KillTimer(hwnd, TIMER_DEBOUNCE);
            KillTimer(hwnd, TIMER_RECONFIGURE);
            KillTimer(hwnd, TIMER_FULLSCREEN);
            uninstall_taskbar_winevent_hook();
            *LAST_PRESENT.lock().unwrap() = None;
            if let Ok(mut cache) = LAST_TASKBAR_PLAN.lock() {
                *cache = None;
            }
            TASKBAR_PRESENT_DIRTY.store(true, Ordering::Release);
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
                cpu_popup,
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
                let cpu_popup = s.cpu_popup_hwnd;
                s.cpu_popup_hwnd = null_mut();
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
                    cpu_popup,
                )
            };
            // v2.10.0: save native zone positions and release every Shell view
            // while IFolderView2/IShellFolder are still valid, before the
            // host windows are destroyed below.
            shell_host::shutdown();
            // v2.10.35: remove the embedded taskbar child panel (if still alive)
            // before the anchor/top-level bar is destroyed.
            cleanup_taskbar_panel("exit");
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
            if !cpu_popup.is_null() {
                DestroyWindow(cpu_popup);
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
    // v2.10.5: theme the system popup menu (#32768) dark/light before the
    // Shell item context menu is shown (WM_INITMENUPOPUP precedes the
    // IContextMenu2/3 forwarding below).
    if msg == WM_INITMENUPOPUP || msg == WM_CONTEXTMENU {
        shell_host::prepare_menu_theme(&format!("box msg=0x{msg:04x}"));
    }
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
    let (directory, zone_label) = {
        let s = state().lock().unwrap();
        let Some(b) = s.boxes.get(&block) else {
            return;
        };
        let label =
            if s.config.taskbar_zone_name_mode() == laideskla::config::TASKBAR_ZONE_NAME_SHORT {
                "分区名：切换为全称"
            } else {
                "分区名：切换为 2 字"
            };
        (b.fence.path.clone(), label)
    };
    let has_files_to_paste = win32_shell::read_file_clipboard().ok().flatten().is_some();
    let mut entries = Vec::new();
    if has_files_to_paste {
        entries.push(MenuEntry::item(3, "粘贴"));
        entries.push(MenuEntry::separator());
    }
    entries.push(MenuEntry::item(1, "打开此分区文件夹"));
    entries.push(MenuEntry::item(2, "隐藏此分区"));
    entries.push(MenuEntry::item(4, "选择文件夹…"));
    entries.push(MenuEntry::item(5, zone_label));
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
        4 => choose_folder_for_block(block, hwnd),
        5 => toggle_zone_name_mode(),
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

/// Cached GDI memory back buffer for the top bar (v2.10.0 flicker fix).
/// Lives on the UI thread only; `BackBufferState` decides when the bitmap must
/// be recreated (first paint or bar size change).
struct TopBarBuffer {
    state: BackBufferState,
    mem_dc: HDC,
    bitmap: HBITMAP,
    old_bitmap: HGDIOBJ,
}

thread_local! {
    static TOPBAR_BACKBUFFER: std::cell::RefCell<Option<TopBarBuffer>> =
        const { std::cell::RefCell::new(None) };
}

impl TopBarBuffer {
    fn new() -> Self {
        Self {
            state: BackBufferState::default(),
            mem_dc: null_mut(),
            bitmap: null_mut(),
            old_bitmap: null_mut(),
        }
    }

    unsafe fn drop_objects(&mut self) {
        if !self.mem_dc.is_null() {
            if !self.old_bitmap.is_null() {
                SelectObject(self.mem_dc, self.old_bitmap);
                self.old_bitmap = null_mut();
            }
            DeleteDC(self.mem_dc);
            self.mem_dc = null_mut();
        }
        if !self.bitmap.is_null() {
            DeleteObject(self.bitmap as HGDIOBJ);
            self.bitmap = null_mut();
        }
    }

    unsafe fn ensure(&mut self, reference: HDC, width: i32, height: i32) -> bool {
        if self.state.needs_recreate(width, height) {
            self.drop_objects();
            let mem = CreateCompatibleDC(reference);
            if mem.is_null() {
                self.state.invalidate();
                return false;
            }
            let bmp = CreateCompatibleBitmap(reference, width, height);
            if bmp.is_null() {
                DeleteDC(mem);
                self.state.invalidate();
                return false;
            }
            let old = SelectObject(mem, bmp as HGDIOBJ);
            self.mem_dc = mem;
            self.bitmap = bmp;
            self.old_bitmap = old;
        }
        !self.mem_dc.is_null()
    }
}

/// Plans the `WM_MONITOR_UPDATE` invalidation: only the monitor readout line
/// rectangle, `bErase = FALSE` (see `monitor::repaint`). Falls back to the
/// monitor band when no snapshot exists yet.
unsafe fn monitor_invalidate_plan(hwnd: HWND) -> laideskla::monitor::repaint::InvalidatePlan {
    let (
        dpi,
        screen_width,
        bar_height,
        enabled,
        items,
        font_base,
        twelve_hour,
        date_format,
        show_seconds,
        langs,
        show_search,
    ) = {
        let s = state().lock().unwrap();
        (
            s.dpi,
            s.screen_width,
            s.bar_height,
            s.config.show_monitor(),
            s.config.monitor_items(),
            s.config.topbar_font_size(),
            s.config.clock_format() == "12h",
            monitor_bar::DateFormat::parse(&s.config.date_format()),
            s.config.show_seconds(),
            s.config.monitor_label_langs(),
            s.config.show_search(),
        )
    };
    let fonts = monitor_bar::topbar_fonts(font_base);
    let band_left = scale(bar_monitor_left(screen_width, dpi, fonts.bar), dpi);
    let band_right = scale(
        bar_monitor_right(
            screen_width,
            dpi,
            fonts.bar,
            twelve_hour,
            date_format,
            show_seconds,
            show_search,
        ),
        dpi,
    );
    let line = if enabled {
        let dc = GetDC(hwnd);
        if dc.is_null() {
            None
        } else {
            let line = layout_monitor_line(
                dc,
                dpi,
                screen_width,
                enabled,
                &items,
                fonts,
                twelve_hour,
                date_format,
                show_seconds,
                langs,
                show_search,
            );
            ReleaseDC(hwnd, dc);
            line.map(|line| (line.start_px, line.total_px))
        }
    } else {
        None
    };
    monitor_update_plan(line, (band_left, band_right), screen_width, bar_height)
}

unsafe fn paint_topbar(hwnd: HWND) {
    static PAINT_LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !PAINT_LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        let s = state().lock().unwrap();
        log_error(&format!(
            "paint_topbar: screen_width={} bar_height={} dpi={} b5x={} mode={}",
            s.screen_width,
            s.bar_height,
            s.dpi,
            s.screen_width - scale(230, s.dpi),
            if s.config.top_bar_on_taskbar_left() {
                "taskbar-left"
            } else {
                "top"
            }
        ));
    }
    let mut p: PAINTSTRUCT = zeroed();
    let hdc = BeginPaint(hwnd, &mut p);
    let (screen_width, bar_height, taskbar_left) = {
        let s = state().lock().unwrap();
        (
            s.screen_width,
            s.bar_height,
            s.config.top_bar_on_taskbar_left(),
        )
    };
    if taskbar_left {
        // v2.10.19: the taskbar-left surface is a layered window presented with
        // UpdateLayeredWindow (AC_SRC_ALPHA); WM_PAINT only validates the
        // update region and re-presents the 32bpp premultiplied canvas.
        EndPaint(hwnd, &p);
        present_taskbar_left(hwnd);
        return;
    }
    let mut buffered = false;
    if screen_width > 0 && bar_height > 0 {
        TOPBAR_BACKBUFFER.with(|cell| {
            let mut slot = cell.borrow_mut();
            let buffer = slot.get_or_insert_with(TopBarBuffer::new);
            if buffer.ensure(hdc, screen_width, bar_height) {
                // Draw the complete bar (background, buttons, monitor line,
                // version, clock, bottom divider) into the memory DC, then
                // present it with a single BitBlt (clipped to the update
                // region by BeginPaint, so a partial monitor invalidation only
                // blits that part of the bar).
                paint_topbar_content(buffer.mem_dc);
                BitBlt(
                    hdc,
                    0,
                    0,
                    screen_width,
                    bar_height,
                    buffer.mem_dc,
                    0,
                    0,
                    SRCCOPY,
                );
                buffered = true;
            }
        });
    }
    if !buffered {
        paint_topbar_content(hdc);
    }
    EndPaint(hwnd, &p);
}

// ---------------------------------------------------------------------------
// v2.10.19: taskbar-left layered presentation (UpdateLayeredWindow, 32bpp
// premultiplied ARGB with alpha = 1 background pixels — fully transparent yet
// 100 % hit-testable so clicks never fall through to Shell_TrayWnd).
// ---------------------------------------------------------------------------

/// Reusable 32bpp top-down DIB section + memory DC for the UI thread.
struct Dib32 {
    dc: HDC,
    bitmap: HBITMAP,
    old_bitmap: HGDIOBJ,
    bits: *mut u8,
    width: i32,
    height: i32,
    size: usize,
}

impl Dib32 {
    fn new() -> Self {
        Self {
            dc: null_mut(),
            bitmap: null_mut(),
            old_bitmap: null_mut(),
            bits: null_mut(),
            width: 0,
            height: 0,
            size: 0,
        }
    }

    unsafe fn drop_objects(&mut self) {
        if !self.dc.is_null() {
            if !self.old_bitmap.is_null() {
                SelectObject(self.dc, self.old_bitmap);
                self.old_bitmap = null_mut();
            }
            DeleteDC(self.dc);
            self.dc = null_mut();
        }
        if !self.bitmap.is_null() {
            DeleteObject(self.bitmap as HGDIOBJ);
            self.bitmap = null_mut();
        }
        self.bits = null_mut();
        self.width = 0;
        self.height = 0;
        self.size = 0;
    }

    unsafe fn ensure(&mut self, width: i32, height: i32) -> bool {
        if width <= 0 || height <= 0 {
            return false;
        }
        if self.width == width && self.height == height && !self.dc.is_null() {
            return true;
        }
        self.drop_objects();
        let screen = GetDC(null_mut());
        if screen.is_null() {
            return false;
        }
        let mut bmi: BITMAPINFO = zeroed();
        bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = width;
        bmi.bmiHeader.biHeight = -height; // top-down
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;
        let mut bits: *mut c_void = null_mut();
        let bitmap = CreateDIBSection(screen, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        let mem = CreateCompatibleDC(screen);
        ReleaseDC(null_mut(), screen);
        if bitmap.is_null() || mem.is_null() || bits.is_null() {
            if !bitmap.is_null() {
                DeleteObject(bitmap as HGDIOBJ);
            }
            if !mem.is_null() {
                DeleteDC(mem);
            }
            return false;
        }
        let old = SelectObject(mem, bitmap as HGDIOBJ);
        self.dc = mem;
        self.bitmap = bitmap;
        self.old_bitmap = old;
        self.bits = bits as *mut u8;
        self.width = width;
        self.height = height;
        self.size = (width as usize) * (height as usize) * 4;
        true
    }

    unsafe fn clear(&mut self) {
        if !self.bits.is_null() && self.size > 0 {
            std::ptr::write_bytes(self.bits, 0, self.size);
        }
    }
}

thread_local! {
    static LAYERED_DIB: std::cell::RefCell<Option<Dib32>> =
        const { std::cell::RefCell::new(None) };
    static MASK_DIB: std::cell::RefCell<Option<Dib32>> =
        const { std::cell::RefCell::new(None) };
    /// v2.10.25: reusable DIB for blitting a popup chart canvas onto the popup DC.
    static CHART_DIB: std::cell::RefCell<Option<Dib32>> =
        const { std::cell::RefCell::new(None) };
}

static LAYERED_FAIL_LOG_MS: AtomicU64 = AtomicU64::new(0);
/// v2.10.21: short-circuit guard for `present_taskbar_left`: the last presented
/// (hwnd, window rect, width, height, canvas hash). When neither the window
/// rect nor a single canvas byte changed, `UpdateLayeredWindow` is skipped
/// entirely (zero window/GDI API calls) so duplicate `WM_PAINT` /
/// `WM_WINDOWPOSCHANGED` traffic around a mode switch can never re-present the
/// layered surface and flash. `TASKBAR_PRESENT_DIRTY` forces the next present
/// after a place/show/layer-style change.
static LAST_PRESENT: Mutex<Option<(isize, i32, i32, i32, i32, i32, i32, u64)>> = Mutex::new(None);
/// v2.10.26: last taskbar-left plan built for painting — reused for click
/// hit-testing so a zone click costs no state lock and no GDI measuring.
static LAST_TASKBAR_PLAN: Mutex<Option<(isize, monitor_bar::TaskbarLeftPlan)>> = Mutex::new(None);
static TASKBAR_PRESENT_DIRTY: AtomicBool = AtomicBool::new(true);

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Renders white-on-black GDI coverage into `w × h` and reads the grayscale
/// mask back (R/G/B channel max). Used for crisp anti-aliased text/digits:
/// `ANTIALIASED_QUALITY` on a 32bpp DIB gives pure grayscale coverage with no
/// ClearType colour fringes.
unsafe fn render_mask(w: i32, h: i32, draw: impl FnOnce(HDC)) -> Vec<u8> {
    let w = w.max(1);
    let h = h.max(1);
    MASK_DIB.with(|cell| {
        let mut slot = cell.borrow_mut();
        let dib = slot.get_or_insert_with(Dib32::new);
        if !dib.ensure(w, h) {
            return Vec::new();
        }
        dib.clear();
        draw(dib.dc);
        GdiFlush();
        let total = (w as usize) * (h as usize);
        let mut mask = vec![0u8; total];
        if dib.bits.is_null() || dib.size < total * 4 {
            return mask;
        }
        let bytes = std::slice::from_raw_parts(dib.bits, total * 4);
        for (index, out) in mask.iter_mut().enumerate() {
            let base = index * 4;
            *out = bytes[base].max(bytes[base + 1]).max(bytes[base + 2]);
        }
        mask
    })
}

/// Grayscale coverage mask of one single-line anti-aliased text run in a
/// `box_w × box_h` box (aligned by `align`, e.g. `DT_CENTER` / `DT_LEFT` /
/// `DT_RIGHT`). Vertical centering matches `DrawTextW(DT_VCENTER)`.
unsafe fn text_mask_px(
    text: &str,
    font_px: i32,
    weight: i32,
    box_w: i32,
    box_h: i32,
    align: u32,
) -> Vec<u8> {
    if text.is_empty() || box_w <= 0 || box_h <= 0 {
        return Vec::new();
    }
    let wide_text: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    let len = (wide_text.len() - 1) as i32;
    render_mask(box_w, box_h, |dc| {
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, 0x00FF_FFFF);
        let old_font = SelectObject(dc, ui_font_aa_px(font_px, weight) as _);
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: box_w,
            bottom: box_h,
        };
        DrawTextW(
            dc,
            wide_text.as_ptr(),
            len,
            &mut rect,
            DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS | align,
        );
        SelectObject(dc, old_font);
    })
}

/// v2.10.23: GDI ink metrics of the antialiased taskbar font for exact
/// vertical centering: `(tm_ascent, tm_height, ink_above, ink_below)`.
/// `ink_above` / `ink_below` are the real glyph extents above and below the
/// baseline, measured with `GetGlyphOutlineW(GGO_METRICS)` on the exact HFONT
/// used to paint (`'0'` for Latin/digit runs, `'系'` for CJK runs).
type InkMetrics = (i32, i32, i32, i32);
static INK_METRICS_CACHE: OnceLock<Mutex<HashMap<(i32, i32, bool), InkMetrics>>> =
    OnceLock::new();

unsafe fn text_ink_metrics(font_px: i32, weight: i32, cjk: bool) -> InkMetrics {
    let key = (font_px.max(1), weight, cjk);
    let cache = INK_METRICS_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(found) = cache.lock().unwrap().get(&key).copied() {
        return found;
    }
    let font_px = key.0;
    let mut result = (font_px * 8 / 10, font_px, 0, 0);
    let dc = GetDC(null_mut_hwnd());
    if !dc.is_null() {
        let font = ui_font_aa_px(font_px, weight);
        let previous = SelectObject(dc, font as _);
        let mut metrics: TEXTMETRICW = zeroed();
        if GetTextMetricsW(dc, &mut metrics) != 0 {
            let mut glyph: GLYPHMETRICS = zeroed();
            let sample = if cjk { '系' } else { '0' };
            let got = GetGlyphOutlineW(
                dc,
                sample as u32,
                GGO_METRICS,
                &mut glyph,
                0,
                null_mut(),
                null_mut(),
            );
            let (above, below) = if got != u32::MAX && glyph.gmBlackBoxY > 0 {
                let black_box = glyph.gmBlackBoxY as i32;
                let origin_y = glyph.gmptGlyphOrigin.y;
                if origin_y > 0 && origin_y <= black_box {
                    (origin_y, black_box - origin_y)
                } else {
                    (black_box, 0)
                }
            } else {
                (0, 0)
            };
            result = (metrics.tmAscent, metrics.tmHeight.max(1), above, below);
        }
        SelectObject(dc, previous);
        ReleaseDC(null_mut_hwnd(), dc);
    }
    cache.lock().unwrap().insert(key, result);
    result
}

/// Grayscale coverage mask of one single-line anti-aliased text run in a
/// `box_w × (box_h + 2·pad)` mask; the text is vertically centred inside the
/// `[pad, pad + box_h]` band, so shifting the composite position lets a glyph
/// extend slightly above/below its row box without being clipped.
#[allow(clippy::too_many_arguments)]
unsafe fn text_mask_px_padded(
    text: &str,
    font_px: i32,
    weight: i32,
    box_w: i32,
    box_h: i32,
    align: u32,
    pad: i32,
) -> Vec<u8> {
    if text.is_empty() || box_w <= 0 || box_h <= 0 || pad < 0 {
        return Vec::new();
    }
    let wide_text: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    let len = (wide_text.len() - 1) as i32;
    render_mask(box_w, box_h + 2 * pad, |dc| {
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, 0x00FF_FFFF);
        let font = ui_font_aa_px(font_px, weight);
        let old_font = SelectObject(dc, font as _);
        let mut rect = RECT {
            left: 0,
            top: pad,
            right: box_w,
            bottom: pad + box_h,
        };
        DrawTextW(
            dc,
            wide_text.as_ptr(),
            len,
            &mut rect,
            DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS | align,
        );
        SelectObject(dc, old_font);
    })
}

/// Composites one anti-aliased text run onto the premultiplied canvas,
/// v2.10.23: vertically centred on its real ink box (cap height for digits,
/// the CJK glyph box for Chinese labels) so text truly fills the row height.
#[allow(clippy::too_many_arguments)]
unsafe fn canvas_text(
    canvas: &mut monitor_bar::TaskbarCanvas,
    text: &str,
    rect: monitor_bar::TaskbarLeftRect,
    font_px: i32,
    weight: i32,
    rgb: (u8, u8, u8),
    align: u32,
) {
    if text.is_empty() || rect.w <= 0 || rect.h <= 0 {
        return;
    }
    let cjk = text.chars().any(|ch| !ch.is_ascii());
    let (tm_ascent, tm_height, ink_above, ink_below) = text_ink_metrics(font_px, weight, cjk);
    let dy = monitor_bar::ink_center_offset(rect.h, tm_ascent, tm_height, ink_above, ink_below);
    let pad = (font_px / 2).max(4);
    let mask = text_mask_px_padded(text, font_px, weight, rect.w, rect.h, align, pad);
    if mask.len() == (rect.w as usize) * ((rect.h + 2 * pad) as usize) {
        canvas.blend_mask(
            rect.x,
            rect.y - pad + dy,
            rect.w,
            rect.h + 2 * pad,
            &mask,
            rgb,
            255,
        );
    }
}

/// Anti-aliased upload/download arrow drawn straight onto the canvas (vector
/// triangle head + stem, scaled to the monitor row height).
fn canvas_net_arrow(
    canvas: &mut monitor_bar::TaskbarCanvas,
    slot: monitor_bar::TaskbarLeftRect,
    up: bool,
    rgb: (u8, u8, u8),
    alpha: u8,
) {
    if slot.w <= 0 || slot.h <= 0 {
        return;
    }
    let height = (slot.h * 86 / 100).max(6).min(slot.h);
    let width = (height * 86 / 100).max(6).min((slot.w - 2).max(4));
    let cx = slot.x + slot.w / 2;
    let top = slot.y + (slot.h - height) / 2;
    let bottom = top + height;
    let left = cx - width / 2;
    let right = left + width;
    let head_h = (height * 42 / 100).max(3);
    let thickness = (width * 30 / 100).max(2);
    if up {
        canvas.fill_triangle(
            (cx, top),
            (left, top + head_h),
            (right, top + head_h),
            rgb,
            alpha,
        );
        canvas.fill_rounded_rect(
            cx - thickness / 2,
            top + head_h - 1,
            thickness,
            bottom - (top + head_h) + 1,
            0.0,
            rgb,
            alpha,
        );
    } else {
        canvas.fill_triangle(
            (cx, bottom),
            (left, bottom - head_h),
            (right, bottom - head_h),
            rgb,
            alpha,
        );
        canvas.fill_rounded_rect(
            cx - thickness / 2,
            top,
            thickness,
            bottom - head_h - top + 1,
            0.0,
            rgb,
            alpha,
        );
    }
}

/// v2.10.21: GDI text measurement for every taskbar-left text (zone names,
/// version, monitor rows). It uses the exact same physical-pixel antialiased
/// `HFONT` (`ui_font_aa_px`, `ANTIALIASED_QUALITY`) and
/// `GetTextExtentPoint32W` that `text_mask_px` paints with, so measured width
/// and painted advance agree. `label_width` returns the wider of normal and
/// semibold (active zones paint semibold), while monitor rows paint normal.
struct TaskbarMeasure {
    hwnd: HWND,
    dc: HDC,
}

impl TaskbarMeasure {
    unsafe fn new(hwnd: HWND) -> Self {
        let dc = if hwnd.is_null() {
            null_mut()
        } else {
            GetDC(hwnd)
        };
        Self { hwnd, dc }
    }

    unsafe fn width_weight(&self, text: &str, font_px: i32, weight: i32) -> i32 {
        if text.is_empty() {
            return 0;
        }
        if self.dc.is_null() {
            return monitor_bar::taskbar_left_text_width_px(text, font_px);
        }
        let font_px = font_px.max(1);
        let previous = SelectObject(self.dc, ui_font_aa_px(font_px, weight) as _);
        let width = text_width(self.dc, text);
        SelectObject(self.dc, previous);
        width.max(0)
    }

    /// Width of a zone/version label: the wider of normal and semibold so an
    /// active (semibold) zone can never overflow a box sized while inactive.
    unsafe fn label_width(&self, text: &str, font_px: i32) -> i32 {
        self.width_weight(text, font_px, FONT_NORMAL)
            .max(self.width_weight(text, font_px, FONT_SEMIBOLD))
    }

    /// Width of one monitor-row text run at `font_px`; arrows keep their fixed
    /// vector slot width.
    unsafe fn piece_width(&self, text: &str, font_px: i32, dpi: u32) -> i32 {
        if matches!(text, "↑" | "↓") {
            return (font_px * 95 / 100).max(monitor_bar::taskbar_dip_px(10, dpi));
        }
        self.width_weight(text, font_px, FONT_NORMAL)
    }

    unsafe fn finish(self) {
        if !self.dc.is_null() {
            ReleaseDC(self.hwnd, self.dc);
        }
    }
}

/// v2.10.20 / v2.10.21: content inputs shared by the taskbar-left paint /
/// hit-test snapshot and the content-based window width calculation.
struct TaskbarLeftContent {
    kind: monitor_bar::TaskbarLeftLayoutKind,
    fonts: monitor_bar::TaskbarLeftFonts,
    zones: Vec<(u8, String)>,
    version_label: Option<&'static str>,
    parts: Vec<monitor_bar::Part>,
    /// v2.10.23: layout-B monitor rows as per-column groups (aligned grid).
    row1_columns: Vec<Vec<monitor_bar::Piece>>,
    row2_columns: Vec<Vec<monitor_bar::Piece>>,
    /// v2.10.24: token key of every non-empty column (parallel to the lists).
    row1_keys: Vec<String>,
    row2_keys: Vec<String>,
    show_monitor: bool,
}

unsafe fn taskbar_left_content(
    _hwnd: HWND,
    dpi: u32,
    geo: &monitor_bar::TaskbarLeftGeometry,
) -> TaskbarLeftContent {
    let (
        kind,
        fonts,
        taskbar_items,
        show_monitor,
        zones,
        version_enabled,
        version_inline,
        row1_cfg,
        row2_cfg,
        langs,
        time_twelve_hour,
        time_show_seconds,
        taskbar_order,
    ) = {
        let s = state().lock().unwrap();
        let kind = monitor_bar::TaskbarLeftLayoutKind::parse(&s.config.taskbar_left_layout());
        let fonts = monitor_bar::taskbar_left_fonts_with_options(
            geo,
            dpi,
            s.config.taskbar_version_font_size(),
            s.config.taskbar_monitor_font_size(),
            s.config.taskbar_zone_font_size(),
            kind,
            s.config.taskbar_badge_scale_percent(),
            s.config.taskbar_zone_rows(),
        );
        let taskbar_items = s.config.taskbar_left_items();
        let show_monitor = s.config.show_monitor();
        let name_mode = s.config.taskbar_zone_name_mode();
        let zones: Vec<(u8, String)> = if s.config.taskbar_left_item("zones") {
            let fences = s.config.fences();
            (2u8..=5)
                .map(|block| {
                    let box_state = s.boxes.get(&block);
                    let title = box_state.map(|b| b.fence.title.clone()).unwrap_or_default();
                    let sub = box_state.map(|b| b.fence.sub).unwrap_or(1);
                    let short_title = fences
                        .iter()
                        .find(|f| f.block == block && f.sub == sub)
                        .or_else(|| fences.iter().find(|f| f.block == block))
                        .map(|f| f.short_title.clone())
                        .unwrap_or_default();
                    let label = if name_mode == laideskla::config::TASKBAR_ZONE_NAME_SHORT {
                        laideskla::config::zone_short_label(&short_title, &title)
                    } else {
                        laideskla::config::zone_full_label(&title)
                    };
                    (block, label)
                })
                .collect()
        } else {
            Vec::new()
        };
        (
            kind,
            fonts,
            taskbar_items,
            show_monitor,
            zones,
            s.config.taskbar_left_item("version"),
            s.config.taskbar_version_pos() == laideskla::config::TASKBAR_VERSION_POS_INLINE,
            s.config.taskbar_split_row1(),
            s.config.taskbar_split_row2(),
            s.config.monitor_label_langs(),
            s.config.taskbar_time_twelve_hour(),
            s.config.taskbar_time_shows_seconds(),
            s.config.taskbar_item_order(),
        )
    };
    let clock = local_clock_input();
    let time_text = if show_monitor && taskbar_items.get("time").copied().unwrap_or(false) {
        Some(monitor_bar::taskbar_left_time_text_full(
            clock.hour,
            clock.minute,
            clock.second,
            time_twelve_hour,
            time_show_seconds,
        ))
    } else {
        None
    };
    let mut parts: Vec<monitor_bar::Part> = if show_monitor {
        laideskla::monitor::latest()
            .map(|snapshot| {
                monitor_bar::taskbar_left_parts_ordered(
                    &snapshot,
                    &taskbar_items,
                    langs,
                    &taskbar_order,
                )
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    if show_monitor {
        if let Some(text) = &time_text {
            parts.push(monitor_bar::Part {
                tier: monitor_bar::TIER_NARROW,
                pieces: vec![monitor_bar::Piece::label(
                    text.clone(),
                    monitor_bar::Tone::Value,
                )],
                metric: "time",
            });
        }
    }
    let mut version_label: Option<&'static str> = None;
    let mut row1_columns: Vec<Vec<monitor_bar::Piece>> = Vec::new();
    let mut row2_columns: Vec<Vec<monitor_bar::Piece>> = Vec::new();
    let mut row1_keys: Vec<String> = Vec::new();
    let mut row2_keys: Vec<String> = Vec::new();
    let mut render_monitor = show_monitor;
    // v2.10.25: monitor prefix badges use the same side rule as the 2/3/4/5
    // zone number badges, taken from the monitor row's own height.
    let badge_side1 = monitor_bar::taskbar_badge_side_pct(geo.row1_h.max(1), fonts.badge_pct);
    let badge_side2 = monitor_bar::taskbar_badge_side_pct(geo.row2_h.max(1), fonts.badge_pct);
    match kind {
        monitor_bar::TaskbarLeftLayoutKind::Split => {
            // v2.10.22: row tokens are resolved in taskbarItemOrder, so each
            // row's inner order follows the user's global monitor order.
            let (row1_tokens, row2_tokens) = monitor_bar::resolve_taskbar_split_rows(
                &row1_cfg,
                &row2_cfg,
                &taskbar_items,
                &taskbar_order,
            );
            let version_in_rows = row1_tokens
                .iter()
                .chain(row2_tokens.iter())
                .any(|token| token == "version");
            if version_enabled && !version_inline && !version_in_rows {
                version_label = Some(VERSION_LABEL);
            }
            if show_monitor {
                let keyed1 = monitor_bar::split_row_columns_keyed(
                    &row1_tokens,
                    &parts,
                    Some(VERSION_LABEL),
                    time_text.as_deref(),
                );
                let keyed2 = monitor_bar::split_row_columns_keyed(
                    &row2_tokens,
                    &parts,
                    Some(VERSION_LABEL),
                    time_text.as_deref(),
                );
                for (key, mut group) in keyed1 {
                    if is_monitor_metric_key(&key) {
                        monitor_bar::tag_prefix_badge(&mut group, badge_side1);
                    }
                    row1_keys.push(key);
                    row1_columns.push(group);
                }
                for (key, mut group) in keyed2 {
                    if is_monitor_metric_key(&key) {
                        monitor_bar::tag_prefix_badge(&mut group, badge_side2);
                    }
                    row2_keys.push(key);
                    row2_columns.push(group);
                }
            }
        }
        monitor_bar::TaskbarLeftLayoutKind::Stacked => {
            if version_enabled && !version_inline {
                version_label = Some(VERSION_LABEL);
            } else if version_enabled && version_inline {
                // Layout A inline: version is an ordinary item on the lower
                // (monitor) row, ordered by taskbarItemOrder and measured and
                // painted with the row-2 font.
                parts.push(monitor_bar::Part {
                    tier: monitor_bar::TIER_NARROW,
                    pieces: vec![monitor_bar::Piece::label(
                        VERSION_LABEL,
                        monitor_bar::Tone::Muted,
                    )],
                    metric: "version",
                });
                render_monitor = true;
            }
        }
    }
    if kind == monitor_bar::TaskbarLeftLayoutKind::Stacked {
        monitor_bar::apply_monitor_prefix_badges(&mut parts, badge_side2);
    }
    // v2.10.22: layout-A lower row (and the split-row source list) strictly
    // follow taskbarItemOrder; version/time parts participate like any other.
    parts = monitor_bar::order_taskbar_parts(parts, &taskbar_order);
    TaskbarLeftContent {
        kind,
        fonts,
        zones,
        version_label,
        parts,
        row1_columns,
        row2_columns,
        row1_keys,
        row2_keys,
        show_monitor: render_monitor,
    }
}

/// v2.10.24: true for the six bordered / clickable monitor items.
fn is_monitor_metric_key(key: &str) -> bool {
    matches!(key, "cpu" | "gpu" | "mem" | "disk" | "netUp" | "netDown")
}

/// v2.10.24: 版本号与时间等宽 —— measure both labels at their own row font and
/// give both the larger width via `Slot::Fixed`, so they align strictly in
/// layout A's line and on layout B's column grid.
unsafe fn equalize_version_time_width(
    content: &mut TaskbarLeftContent,
    measure: &TaskbarMeasure,
    dpi: u32,
) {
    let list_width = |pieces: &[monitor_bar::Piece], font: i32| -> i32 {
        pieces
            .iter()
            .map(|piece| {
                monitor_bar::piece_width(piece, &|text| measure.piece_width(text, font, dpi))
            })
            .sum()
    };
    let set_slot = |pieces: &mut Vec<monitor_bar::Piece>, shared: i32| {
        if let Some(piece) = pieces.first_mut() {
            if piece.run.is_some() {
                piece.slot = monitor_bar::Slot::Fixed(shared);
            }
        }
    };
    match content.kind {
        monitor_bar::TaskbarLeftLayoutKind::Stacked => {
            let version = content
                .parts
                .iter()
                .position(|part| part.metric == "version");
            let time = content.parts.iter().position(|part| part.metric == "time");
            if let (Some(version), Some(time)) = (version, time) {
                let font = content.fonts.row2_px.max(1);
                let shared = list_width(&content.parts[version].pieces, font)
                    .max(list_width(&content.parts[time].pieces, font));
                set_slot(&mut content.parts[version].pieces, shared);
                set_slot(&mut content.parts[time].pieces, shared);
            }
        }
        monitor_bar::TaskbarLeftLayoutKind::Split => {
            let f1 = content.fonts.row1_px.max(1);
            let f2 = content.fonts.row2_px.max(1);
            let mut version: Option<(usize, usize)> = None;
            let mut time: Option<(usize, usize)> = None;
            for (col, key) in content.row1_keys.iter().enumerate() {
                if key == "version" {
                    version = Some((0, col));
                } else if key == "time" {
                    time = Some((0, col));
                }
            }
            for (col, key) in content.row2_keys.iter().enumerate() {
                if key == "version" {
                    version = Some((1, col));
                } else if key == "time" {
                    time = Some((1, col));
                }
            }
            if let (Some(version), Some(time)) = (version, time) {
                let shared = {
                    let width_of = |(row, col): (usize, usize)| -> i32 {
                        if row == 0 {
                            list_width(&content.row1_columns[col], f1)
                        } else {
                            list_width(&content.row2_columns[col], f2)
                        }
                    };
                    width_of(version).max(width_of(time))
                };
                for (row, col) in [version, time] {
                    let pieces = if row == 0 {
                        &mut content.row1_columns[col]
                    } else {
                        &mut content.row2_columns[col]
                    };
                    set_slot(pieces, shared);
                }
            }
        }
    }
}

/// v2.10.21: window width that shows every configured control complete. Uses
/// the pure formula in `monitor::bar::taskbar_left_desired_width_px` with the
/// same GDI measurements (same HFONT) the layout and paint use — strictly the
/// sum of every control's real measured width + safety margins + padding.
unsafe fn taskbar_left_desired_width(hwnd: HWND, probe: &TaskbarProbe, dpi: u32) -> i32 {
    let height = (probe.rect.3 - probe.rect.1).max(1);
    let temp = monitor_bar::TaskbarLeftGeometry {
        x: 0,
        y: 0,
        width: scale(1440, dpi).max(1),
        height,
        row1_y: 0,
        row1_h: height / 2,
        row2_y: height / 2,
        row2_h: height - height / 2,
    };
    let mut content = taskbar_left_content(hwnd, dpi, &temp);
    let measure = TaskbarMeasure::new(hwnd);
    let label_measure = |text: &str, font_px: i32| -> i32 { measure.label_width(text, font_px) };
    let piece_measure = |text: &str, font: i32| -> i32 { measure.piece_width(text, font, dpi) };
    equalize_version_time_width(&mut content, &measure, dpi);
    // v2.10.23: column-aligned grid width of both layout-B monitor rows at
    // the given fonts (column i of both rows shares one left edge).
    let grid_at = |f1: i32, f2: i32| -> i32 {
        if content.kind == monitor_bar::TaskbarLeftLayoutKind::Split {
            let gap = monitor_bar::monitor_column_gap_px(f1.max(f2));
            monitor_bar::aligned_monitor_columns(
                &content.row1_columns,
                &content.row2_columns,
                f1,
                f2,
                gap,
                &piece_measure,
            )
            .total_width
        } else {
            let line = monitor_bar::full_line_pieces(&content.parts);
            monitor_bar::pieces_width(&line, &|text| piece_measure(text, f2))
        }
    };
    let width = monitor_bar::taskbar_left_desired_width_px(
        content.kind,
        height,
        temp.row1_h,
        dpi,
        content.fonts,
        content.version_label,
        &content.zones,
        content.show_monitor,
        &grid_at,
        &label_measure,
    );
    measure.finish();
    width
}

/// Snapshot of everything the taskbar-left paint / hit-test needs, read under
/// one short state lock; the guard is dropped before any GDI work.
struct TaskbarLeftSnapshot {
    width: i32,
    height: i32,
    light: bool,
    dpi: u32,
    plan: monitor_bar::TaskbarLeftPlan,
    zone_visible: HashMap<u8, bool>,
    show_monitor: bool,
    parts: Vec<monitor_bar::Part>,
    split_columns: Option<(Vec<Vec<monitor_bar::Piece>>, Vec<Vec<monitor_bar::Piece>>)>,
}

unsafe fn taskbar_left_snapshot(hwnd: HWND) -> TaskbarLeftSnapshot {
    let mut rc: RECT = zeroed();
    GetClientRect(hwnd, &mut rc);
    let width = (rc.right - rc.left).max(1);
    let height = (rc.bottom - rc.top).max(1);
    let dpi = state().lock().unwrap().dpi;
    let geo = monitor_bar::TaskbarLeftGeometry {
        x: 0,
        y: 0,
        width,
        height,
        row1_y: 0,
        row1_h: height / 2,
        row2_y: height / 2,
        row2_h: height - height / 2,
    };
    let mut content = taskbar_left_content(hwnd, dpi, &geo);
    let measure = TaskbarMeasure::new(hwnd);
    let label_measure = |text: &str, font_px: i32| -> i32 { measure.label_width(text, font_px) };
    let piece_measure = |text: &str, font: i32| -> i32 { measure.piece_width(text, font, dpi) };
    equalize_version_time_width(&mut content, &measure, dpi);
    let grid_at = |f1: i32, f2: i32| -> i32 {
        if content.kind == monitor_bar::TaskbarLeftLayoutKind::Split {
            let gap = monitor_bar::monitor_column_gap_px(f1.max(f2));
            monitor_bar::aligned_monitor_columns(
                &content.row1_columns,
                &content.row2_columns,
                f1,
                f2,
                gap,
                &piece_measure,
            )
            .total_width
        } else {
            let line = monitor_bar::full_line_pieces(&content.parts);
            monitor_bar::pieces_width(&line, &|text| piece_measure(text, f2))
        }
    };
    let mut plan = monitor_bar::taskbar_left_plan(
        &geo,
        dpi,
        content.fonts,
        content.kind,
        content.version_label,
        &content.zones,
        content.show_monitor,
        &grid_at,
        &label_measure,
    );
    // v2.10.24: monitor cells (soft rounded frame + click-to-detail rect) are
    // derived from the exact same groups / column offsets used for painting.
    if content.show_monitor && plan.monitor.w > 0 {
        let pad_y = scale(3, dpi).max(2);
        match content.kind {
            monitor_bar::TaskbarLeftLayoutKind::Stacked if !content.parts.is_empty() => {
                let f2 = plan.monitor_row2_font_px.max(1);
                let groups = monitor_bar::fit_groups(&content.parts, plan.monitor.w, &|text| {
                    piece_measure(text, f2)
                });
                if !groups.is_empty() {
                    let group_widths: Vec<i32> = groups
                        .iter()
                        .map(|(_, group)| {
                            group
                                .iter()
                                .map(|piece| {
                                    monitor_bar::piece_width(piece, &|text| piece_measure(text, f2))
                                })
                                .sum::<i32>()
                        })
                        .collect();
                    let separator_width = monitor_bar::piece_width(
                        &monitor_bar::Piece::label("  ", monitor_bar::Tone::Muted),
                        &|text| piece_measure(text, f2),
                    );
                    let total: i32 = group_widths.iter().sum::<i32>()
                        + separator_width * (groups.len() as i32 - 1).max(0);
                    let row_y = height / 2;
                    let row_h = height - row_y;
                    let pad_x = scale(4, dpi).max(2);
                    let mut x = plan.monitor.x + ((plan.monitor.w - total) / 2).max(0);
                    for ((key, _), group_w) in groups.iter().zip(group_widths.iter().copied()) {
                        if is_monitor_metric_key(key) {
                            let cell_x = (x - pad_x).max(0);
                            let cell_right = x + group_w + pad_x;
                            plan.monitor_cells
                                .push(monitor_bar::TaskbarLeftMonitorCell {
                                    key: key.clone(),
                                    rect: monitor_bar::TaskbarLeftRect::new(
                                        cell_x,
                                        row_y + pad_y,
                                        (cell_right - cell_x).max(1),
                                        (row_h - 2 * pad_y).max(1),
                                    ),
                                    row: 0,
                                });
                        }
                        x += group_w + separator_width;
                    }
                }
            }
            monitor_bar::TaskbarLeftLayoutKind::Split if plan.monitor_rows == 2 => {
                let f1 = plan.monitor_row1_font_px.max(1);
                let f2 = plan.monitor_row2_font_px.max(1);
                let gap = monitor_bar::monitor_column_gap_px(f1.max(f2));
                let columns = monitor_bar::aligned_monitor_columns(
                    &content.row1_columns,
                    &content.row2_columns,
                    f1,
                    f2,
                    gap,
                    &piece_measure,
                );
                let monitor_pad = monitor_bar::taskbar_dip_px(4, dpi).max(2);
                let origin_x = plan.monitor.x + monitor_pad;
                let right_limit = plan.monitor.x + plan.monitor.w;
                let top_h = height / 2;
                let bottom_h = height - top_h;
                let pad_x = ((gap - scale(3, dpi)) / 2).max(2);
                for (row, keys, offsets, row_y, row_h) in [
                    (0u8, &content.row1_keys, &columns.row1_x, 0, top_h),
                    (1u8, &content.row2_keys, &columns.row2_x, top_h, bottom_h),
                ] {
                    for (col, key) in keys.iter().enumerate() {
                        if !is_monitor_metric_key(key) {
                            continue;
                        }
                        let col_w = columns.column_widths.get(col).copied().unwrap_or(0);
                        if col_w <= 0 {
                            continue;
                        }
                        let col_x = origin_x + offsets.get(col).copied().unwrap_or(0);
                        let cell_x = (col_x - pad_x).max(plan.monitor.x);
                        let cell_right = (col_x + col_w + pad_x).min(right_limit);
                        plan.monitor_cells
                            .push(monitor_bar::TaskbarLeftMonitorCell {
                                key: key.clone(),
                                rect: monitor_bar::TaskbarLeftRect::new(
                                    cell_x,
                                    row_y + pad_y,
                                    (cell_right - cell_x).max(1),
                                    (row_h - 2 * pad_y).max(1),
                                ),
                                row,
                            });
                    }
                }
            }
            _ => {}
        }
    }
    measure.finish();
    let zone_visible = {
        let s = state().lock().unwrap();
        s.boxes
            .iter()
            .map(|(block, box_state)| (*block, !box_state.fence.hidden))
            .collect()
    };
    let split_columns = if content.kind == monitor_bar::TaskbarLeftLayoutKind::Split {
        Some((content.row1_columns, content.row2_columns))
    } else {
        None
    };
    TaskbarLeftSnapshot {
        width,
        height,
        light: TASKBAR_LIGHT.load(Ordering::Relaxed),
        dpi,
        plan,
        zone_visible,
        show_monitor: content.show_monitor,
        parts: content.parts,
        split_columns,
    }
}

/// v2.10.25: paints one monitor-row piece. A `Slot::PrefixBadge(side)` piece
/// draws the item's prefix label / arrow centred inside a rounded badge that
/// matches the `2 3 4 5` zone number badges (same height, radius, ring and
/// muted palette); the percentage / temperature pieces after it stay plain
/// text — only the prefix is boxed, never the whole monitor item.
#[allow(clippy::too_many_arguments)]
unsafe fn paint_taskbar_monitor_piece(
    canvas: &mut monitor_bar::TaskbarCanvas,
    piece: &monitor_bar::Piece,
    piece_w: i32,
    clipped_w: i32,
    x: i32,
    row_y: i32,
    row_h: i32,
    font_px: i32,
    dpi: u32,
    measure: &TaskbarMeasure,
    text_rgb: (u8, u8, u8),
    muted_rgb: (u8, u8, u8),
    alert_rgb: (u8, u8, u8),
    palette: &monitor_bar::TaskbarLeftPalette,
) {
    let Some(run) = &piece.run else {
        return;
    };
    let rgb = match run.tone {
        monitor_bar::Tone::Muted => muted_rgb,
        monitor_bar::Tone::Value => text_rgb,
        monitor_bar::Tone::Alert => alert_rgb,
    };
    match piece.slot {
        monitor_bar::Slot::PrefixBadge(side) => {
            let trimmed = run.text.trim();
            let measure_fn = |text: &str| measure.piece_width(text, font_px, dpi);
            let (box_w, _gap) = monitor_bar::prefix_badge_geometry(trimmed, side, &measure_fn);
            let box_w = box_w.min(clipped_w).max(1);
            let box_h = side.min(row_h).max(4);
            let by = row_y + (row_h - box_h).max(0) / 2;
            let badge_rect = monitor_bar::TaskbarLeftRect::new(x, by, box_w, box_h);
            let is_arrow = matches!(trimmed, "↑" | "↓");
            let mask = if is_arrow || trimmed.is_empty() {
                Vec::new()
            } else {
                text_mask_px(
                    trimmed,
                    monitor_bar::prefix_badge_font_px(box_h),
                    FONT_SEMIBOLD,
                    box_w,
                    box_h,
                    DT_CENTER,
                )
            };
            monitor_bar::paint_taskbar_prefix_badge(canvas, badge_rect, palette, &mask);
            if is_arrow {
                let inset = ((box_w.min(box_h) * 22) / 100).max(2);
                let arrow_rect = monitor_bar::TaskbarLeftRect::new(
                    badge_rect.x + inset,
                    badge_rect.y + inset,
                    (badge_rect.w - 2 * inset).max(2),
                    (badge_rect.h - 2 * inset).max(2),
                );
                let (_, _, badge_text) = monitor_bar::taskbar_prefix_badge_colors(palette);
                canvas_net_arrow(canvas, arrow_rect, trimmed == "↑", badge_text, 255);
            }
        }
        monitor_bar::Slot::Arrow => {
            let slot = monitor_bar::TaskbarLeftRect::new(x, row_y, clipped_w, row_h);
            canvas_net_arrow(canvas, slot, run.text == "↑", rgb, 255);
        }
        _ => {
            let align = match piece.slot {
                monitor_bar::Slot::Digits2 | monitor_bar::Slot::Rate => DT_RIGHT,
                _ => DT_LEFT,
            };
            let rect = monitor_bar::TaskbarLeftRect::new(x, row_y, clipped_w, row_h);
            canvas_text(canvas, &run.text, rect, font_px, FONT_NORMAL, rgb, align);
        }
    }
    let _ = piece_w;
}

/// v2.10.20 / v2.10.21: draws one monitor row's pieces centred inside
/// `monitor` at `row_y` / `row_h`, clipping to the monitor band so a row can
/// never paint over the zone buttons. Widths are measured with the same
/// `TaskbarMeasure` and `font_px` that the text is painted with.
#[allow(clippy::too_many_arguments)]
unsafe fn paint_taskbar_monitor_row(
    canvas: &mut monitor_bar::TaskbarCanvas,
    row_pieces: &[monitor_bar::Piece],
    monitor: monitor_bar::TaskbarLeftRect,
    row_y: i32,
    row_h: i32,
    font_px: i32,
    dpi: u32,
    measure: &TaskbarMeasure,
    palette: &monitor_bar::TaskbarLeftPalette,
    text_rgb: (u8, u8, u8),
    muted_rgb: (u8, u8, u8),
    alert_rgb: (u8, u8, u8),
) {
    if row_pieces.is_empty() || row_h <= 0 {
        return;
    }
    let widths: Vec<i32> = row_pieces
        .iter()
        .map(|piece| {
            monitor_bar::piece_width(piece, &|text| measure.piece_width(text, font_px, dpi))
        })
        .collect();
    let total: i32 = widths.iter().sum();
    let available = monitor.w.max(1);
    let right_limit = monitor.x + monitor.w;
    let mut x = monitor.x + ((available - total) / 2).max(0);
    for (piece, piece_w) in row_pieces.iter().zip(widths.iter().copied()) {
        if x >= right_limit {
            break;
        }
        let clipped_w = piece_w.min(right_limit - x).max(0);
        if clipped_w <= 0 {
            break;
        }
        paint_taskbar_monitor_piece(
            canvas, piece, piece_w, clipped_w, x, row_y, row_h, font_px, dpi, measure, text_rgb,
            muted_rgb, alert_rgb, palette,
        );
        x += piece_w;
    }
}

/// v2.10.23: paints one layout-B monitor row on the column grid. `offsets`
/// come from `monitor_bar::aligned_monitor_columns`, so column `i` of the
/// upper and lower rows starts at the exact same pixel x.
#[allow(clippy::too_many_arguments)]
unsafe fn paint_taskbar_monitor_columns(
    canvas: &mut monitor_bar::TaskbarCanvas,
    columns: &[Vec<monitor_bar::Piece>],
    offsets: &[i32],
    origin_x: i32,
    right_limit: i32,
    row_y: i32,
    row_h: i32,
    font_px: i32,
    dpi: u32,
    measure: &TaskbarMeasure,
    palette: &monitor_bar::TaskbarLeftPalette,
    text_rgb: (u8, u8, u8),
    muted_rgb: (u8, u8, u8),
    alert_rgb: (u8, u8, u8),
) {
    if columns.is_empty() || row_h <= 0 {
        return;
    }
    for (column_index, column) in columns.iter().enumerate() {
        let mut x = origin_x + offsets.get(column_index).copied().unwrap_or(0);
        if x >= right_limit {
            break;
        }
        for piece in column {
            let piece_w =
                monitor_bar::piece_width(piece, &|text| measure.piece_width(text, font_px, dpi));
            if x >= right_limit {
                break;
            }
            let clipped_w = piece_w.min(right_limit - x).max(0);
            if clipped_w <= 0 {
                break;
            }
            paint_taskbar_monitor_piece(
                canvas, piece, piece_w, clipped_w, x, row_y, row_h, font_px, dpi, measure,
                text_rgb, muted_rgb, alert_rgb, palette,
            );
            x += piece_w;
        }
    }
}

/// v2.10.19: paints the taskbar-left bar into a 32bpp premultiplied canvas and
/// presents it with `UpdateLayeredWindow` (`AC_SRC_OVER | AC_SRC_ALPHA`).
/// v2.10.21: row 1 and row 2 use their own planned fonts end-to-end, and a
/// present whose window rect + canvas hash are unchanged skips
/// `UpdateLayeredWindow` completely.
unsafe fn present_taskbar_left(hwnd: HWND) {
    ui_watchdog::stage_enter(ui_watchdog::STAGE_TASKBAR_LEFT_PAINT);
    let snap = taskbar_left_snapshot(hwnd);
    if let Ok(mut cache) = LAST_TASKBAR_PLAN.lock() {
        *cache = Some((hwnd as isize, snap.plan.clone()));
    }
    let mut canvas = monitor_bar::TaskbarCanvas::new(snap.width, snap.height);
    let palette = monitor_bar::taskbar_left_palette(snap.light);
    let text_rgb = monitor_bar::taskbar_colorref_rgb(palette.text);
    let muted_rgb = monitor_bar::taskbar_colorref_rgb(palette.muted);
    let alert_rgb = monitor_bar::taskbar_colorref_rgb(palette.alert);

    // Version label (leftmost in layout A; left strip in layout B).
    if let Some(version) = &snap.plan.version {
        canvas_text(
            &mut canvas,
            &version.text,
            version.rect,
            version.font_px,
            FONT_NORMAL,
            muted_rgb,
            DT_LEFT,
        );
    }
    // Zone buttons: every rect comes from the shared pure plan.
    for button in &snap.plan.buttons {
        let active = snap
            .zone_visible
            .get(&button.block)
            .copied()
            .unwrap_or(false);
        if button.big {
            monitor_bar::paint_taskbar_button_pill(&mut canvas, button.rect, &palette, active);
        }
        if !button.badge.is_empty() && button.badge_rect.w > 0 {
            let mask = text_mask_px(
                &button.badge,
                button.badge_font_px,
                FONT_SEMIBOLD,
                button.badge_rect.w,
                button.badge_rect.h,
                DT_CENTER,
            );
            monitor_bar::paint_taskbar_badge(
                &mut canvas,
                button.badge_rect,
                &palette,
                active,
                &mask,
            );
        }
        if !button.label.is_empty() && button.text_rect.w > 0 {
            let rgb = if active { text_rgb } else { muted_rgb };
            let weight = if active { FONT_SEMIBOLD } else { FONT_NORMAL };
            let align = if button.big { DT_CENTER } else { DT_LEFT };
            canvas_text(
                &mut canvas,
                &button.label,
                button.text_rect,
                button.font_px,
                weight,
                rgb,
                align,
            );
        }
    }
    // v2.10.25: the whole-cell monitor frames of v2.10.24 are gone. Each
    // monitor item now draws only a small prefix badge around its leading
    // label / arrow (same geometry as the 2/3/4/5 zone number badges);
    // untouched background keeps alpha = 1.
    // Monitor rows: layout A = one fitted bottom row; layout B = the two
    // configured, complete rows (snapshot already applied switches).
    if snap.show_monitor {
        let monitor = snap.plan.monitor;
        if snap.plan.monitor_rows == 2 {
            if let Some((row1_cols, row2_cols)) = &snap.split_columns {
                if monitor.w > 0 {
                    let measure = TaskbarMeasure::new(hwnd);
                    let top_h = snap.height / 2;
                    let bottom_h = snap.height - top_h;
                    let f1 = snap.plan.monitor_row1_font_px.max(1);
                    let f2 = snap.plan.monitor_row2_font_px.max(1);
                    let gap = monitor_bar::monitor_column_gap_px(f1.max(f2));
                    let columns = monitor_bar::aligned_monitor_columns(
                        row1_cols,
                        row2_cols,
                        f1,
                        f2,
                        gap,
                        &|text, font| measure.piece_width(text, font, snap.dpi),
                    );
                    let monitor_pad = monitor_bar::taskbar_dip_px(4, snap.dpi).max(2);
                    let origin_x = monitor.x + monitor_pad;
                    let right_limit = monitor.x + monitor.w;
                    paint_taskbar_monitor_columns(
                        &mut canvas,
                        row1_cols,
                        &columns.row1_x,
                        origin_x,
                        right_limit,
                        0,
                        top_h,
                        f1,
                        snap.dpi,
                        &measure,
                        &palette,
                        text_rgb,
                        muted_rgb,
                        alert_rgb,
                    );
                    paint_taskbar_monitor_columns(
                        &mut canvas,
                        row2_cols,
                        &columns.row2_x,
                        origin_x,
                        right_limit,
                        top_h,
                        bottom_h,
                        f2,
                        snap.dpi,
                        &measure,
                        &palette,
                        text_rgb,
                        muted_rgb,
                        alert_rgb,
                    );
                    measure.finish();
                }
            }
        } else if monitor.w > 0 && !snap.parts.is_empty() {
            let font_px = snap.plan.monitor_row2_font_px.max(1);
            let measure = TaskbarMeasure::new(hwnd);
            let pieces = monitor_bar::fit(&snap.parts, monitor.w.max(1), &|text| {
                measure.piece_width(text, font_px, snap.dpi)
            });
            let row_y = snap.height / 2;
            let row_h = snap.height - row_y;
            paint_taskbar_monitor_row(
                &mut canvas,
                &pieces,
                monitor,
                row_y,
                row_h,
                font_px,
                snap.dpi,
                &measure,
                &palette,
                text_rgb,
                muted_rgb,
                alert_rgb,
            );
            measure.finish();
        }
    }

    let mut wr: RECT = zeroed();
    GetWindowRect(hwnd, &mut wr);
    let prev = *LAST_PRESENT.lock().unwrap();
    let key = (
        hwnd as isize,
        wr.left,
        wr.top,
        wr.right,
        wr.bottom,
        snap.width,
        snap.height,
    );
    let hash = fnv1a64(&canvas.pixels);
    if !TASKBAR_PRESENT_DIRTY.load(Ordering::Acquire) {
        if let Some((last_hwnd, l, t, r, b, w, h, last_hash)) = prev {
            if (last_hwnd, l, t, r, b, w, h) == key && last_hash == hash {
                let _ = ui_watchdog::stage_exit(ui_watchdog::STAGE_TASKBAR_LEFT_PAINT);
                return;
            }
        }
    }

    // Copy the premultiplied BGRA canvas into the layered DIB and present it.
    let ok = LAYERED_DIB.with(|cell| {
        let mut slot = cell.borrow_mut();
        let dib = slot.get_or_insert_with(Dib32::new);
        if !dib.ensure(snap.width, snap.height) || dib.bits.is_null() {
            return false;
        }
        let len = dib.size.min(canvas.pixels.len());
        if len == 0 {
            return false;
        }
        std::ptr::copy_nonoverlapping(canvas.pixels.as_ptr(), dib.bits, len);
        GdiFlush();
        let size = SIZE {
            cx: snap.width,
            cy: snap.height,
        };
        let pt_src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        // v2.10.35: keep the current window position (pptDst = NULL). For an
        // embedded child of Shell_TrayWnd, a screen-coordinate pptDst would be
        // misinterpreted as parent-client coordinates and shift the panel by
        // the taskbar's screen offset; SetWindowPos positions the panel.
        UpdateLayeredWindow(
            hwnd,
            null_mut(),
            null(),
            &size,
            dib.dc,
            &pt_src,
            0,
            &blend,
            ULW_ALPHA,
        ) != 0
    });
    if ok {
        *LAST_PRESENT.lock().unwrap() =
            Some((key.0, key.1, key.2, key.3, key.4, key.5, key.6, hash));
        TASKBAR_PRESENT_DIRTY.store(false, Ordering::Release);
    } else {
        let now = ui_watchdog::now_ms();
        let last = LAYERED_FAIL_LOG_MS.load(Ordering::Relaxed);
        if last == 0 || now.saturating_sub(last) >= 2_000 {
            LAYERED_FAIL_LOG_MS.store(now, Ordering::Relaxed);
            log_error(&format!(
                "topbar-position taskbar-left layered-present failed hwnd=0x{:x} w={} h={}",
                hwnd as usize, snap.width, snap.height
            ));
        }
    }
    let _ = ui_watchdog::stage_exit(ui_watchdog::STAGE_TASKBAR_LEFT_PAINT);
}

/// Draws the whole top bar into `dc` (memory DC for the double-buffered path,
/// window DC for the fallback).
unsafe fn paint_topbar_content(dc: HDC) {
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
            .map(|b| topbar_partition_label(&b.fence.title, b.fence.locked))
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
        let slot_px = scale(monitor_bar::topbar_version_slot(fonts.bar), s.dpi);
        let gap_px = scale(8, s.dpi);
        let right = scale(cluster_x, s.dpi) - gap_px;
        let mut left = scale(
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
        );
        // v2.10.11: measure the label with the real font (`GetTextExtentPoint32W`)
        // and widen the draw rect leftwards if the reserved DIP slot were ever
        // tighter than the real pixels, so `DT_END_ELLIPSIS` can never turn
        // `v2.10.11` into `v2.10....` at any DPI / font size.
        let measured_px = {
            let old_font = SelectObject(dc, ui_font(s.dpi, fonts.small, FONT_NORMAL) as _);
            let w = text_width(dc, VERSION_LABEL);
            SelectObject(dc, old_font);
            w
        };
        let reserved_px = right - left;
        let needed_px = measured_px + scale(2, s.dpi);
        if reserved_px < needed_px {
            left = right - needed_px;
        }
        static VERSION_FIT_LOGGED: std::sync::atomic::AtomicBool =
            std::sync::atomic::AtomicBool::new(false);
        if !VERSION_FIT_LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) {
            log_error(&format!(
                "topbar-version label={} measured_px={} reserved_px={} slot_px={} gap_px={} dpi={} fits={}",
                VERSION_LABEL,
                measured_px,
                reserved_px.max(needed_px),
                slot_px,
                gap_px,
                s.dpi,
                (reserved_px >= needed_px) as u8
            ));
        }
        text(
            dc,
            RECT {
                left,
                top: 0,
                right,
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
    // v2.10.11: the work-partition button shows only its sub-partition title
    // (plus 🔒 when locked). v2.10.0–v2.10.10 appended the overflow count
    // `+N` after the title, which is what showed as stray text after「工作分区」.
    let label = b5
        .map(|b| topbar_partition_label(&b.fence.title, b.fence.locked))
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
                monitor_bar::topbar_clock_width(fonts.bar, twelve_hour, date_format, show_seconds),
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
    /// v2.10.25: hit span of the `CPU …% …°C` / `C …%` field relative to
    /// `start_px`; opens the CPU details popup (usage + temperature curve).
    cpu_px: Option<(i32, i32)>,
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
        bar_monitor_right(
            screen_width,
            dpi,
            fonts.bar,
            twelve_hour,
            date_format,
            show_seconds,
            show_search,
        ),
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
    let gpu_px = monitor_bar::metric_span_any(&pieces, &["GPU ", "显卡 ", "G "], &measure)
        .map(|(offset, width)| (offset, offset + width));
    let disk_px = monitor_bar::metric_span_any(&pieces, &["DISK ", "硬盘 ", "D "], &measure)
        .map(|(offset, width)| (offset, offset + width));
    // v2.10.25: CPU field (English/Chinese `CPU `, single-letter `C `).
    let cpu_px = monitor_bar::metric_span_any(&pieces, &["CPU ", "C "], &measure)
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
        cpu_px,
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
        bar_monitor_right(
            screen_width,
            dpi,
            fonts.bar,
            twelve_hour,
            date_format,
            show_seconds,
            show_search,
        ),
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
    Some((line.start_px + gpu_offset_px, line.start_px + gpu_end_px))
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
    Some((line.start_px + disk_offset_px, line.start_px + disk_end_px))
}

/// v2.10.25: Left-click hit span of the `CPU …% …°C` / `C …%` field,
/// `cpu_px = cpu_offset_px..cpu_offset_px + cpu_width_px` shifted by the
/// centred line start. Opens the CPU details popup.
#[allow(clippy::too_many_arguments)]
unsafe fn cpu_hit_bounds(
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
    let (cpu_offset_px, cpu_end_px) = line.cpu_px?;
    Some((line.start_px + cpu_offset_px, line.start_px + cpu_end_px))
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
                draw_net_arrow(dc, x, width, bar_height, 0, run.text == "↑", color, dpi);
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
    top_offset: i32,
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
    let top = top_offset + (bar_height - arrow_h) / 2;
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

/// v2.10.24: where a monitor detail popup is anchored. The top bar opens
/// popups below itself; the taskbar-left bar opens the same popups above the
/// taskbar so they never cover the bar or fall off screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PopupPlacement {
    BelowTopBar,
    AboveTaskbar,
}

/// Vertical y (physical px) for a popup of `height` anchored at `placement`.
unsafe fn popup_anchor_y(
    kind: &str,
    placement: PopupPlacement,
    height: i32,
    dpi: u32,
    bar_height: i32,
) -> i32 {
    let margin = scale(8, dpi);
    match placement {
        PopupPlacement::BelowTopBar => bar_height + scale(4, dpi),
        PopupPlacement::AboveTaskbar => {
            let gap = scale(6, dpi);
            let anchor = state().lock().unwrap().bar_hwnd;
            let embedded = taskbar_embed_active();
            let rect_top = |hwnd: HWND| -> Option<i32> {
                if hwnd.is_null() || IsWindow(hwnd) == 0 {
                    return None;
                }
                let mut wr: RECT = zeroed();
                (GetWindowRect(hwnd, &mut wr) != 0).then_some(wr.top)
            };
            // v2.10.36: in embedded mode `bar_hwnd` is the hidden top-level
            // anchor (rect top ≈ 0), so read the visible child panel instead.
            let panel_top = if embedded {
                let surface = taskbar_surface_hwnd(anchor);
                if !surface.is_null() && surface != anchor {
                    rect_top(surface)
                } else {
                    None
                }
            } else {
                None
            };
            let anchor_top = if embedded { None } else { rect_top(anchor) };
            let preferred_ok = if embedded {
                matches!(panel_top, Some(top) if top > 0)
            } else {
                matches!(anchor_top, Some(top) if top > 0)
            };
            let probe_top = if preferred_ok {
                None
            } else {
                probe_taskbar().map(|probe| probe.rect.1)
            };
            let (surface_top, y) = monitor_bar::resolve_above_taskbar_popup_y(
                embedded,
                panel_top,
                anchor_top,
                probe_top,
                bar_height,
                height,
                gap,
                margin,
            );
            log_error(&format!(
                "popup-anchor kind={kind} placement=above-taskbar surface_top={surface_top} y={y} height={height}"
            ));
            y
        }
    }
}

/// v2.10.25: blits an opaque chart canvas (`#1e1e1e` background, BGRA pixels)
/// onto a popup DC at `(x, y)`. GDI `BitBlt` ignores the alpha byte of a
/// 32bpp BI_RGB DIB, so the chart shows its true colours.
unsafe fn blit_chart_canvas(dc: HDC, x: i32, y: i32, canvas: &monitor_bar::TaskbarCanvas) -> bool {
    if canvas.width <= 0 || canvas.height <= 0 {
        return false;
    }
    CHART_DIB.with(|cell| {
        let mut slot = cell.borrow_mut();
        let dib = slot.get_or_insert_with(Dib32::new);
        if !dib.ensure(canvas.width, canvas.height) || dib.bits.is_null() {
            return false;
        }
        let len = dib.size.min(canvas.pixels.len());
        if len == 0 {
            return false;
        }
        std::ptr::copy_nonoverlapping(canvas.pixels.as_ptr(), dib.bits, len);
        GdiFlush();
        BitBlt(dc, x, y, canvas.width, canvas.height, dib.dc, 0, 0, SRCCOPY) != 0
    })
}

/// v2.10.25: paints one popup real-time line chart at `(x, y, w, h)` physical
/// px and returns its statistics. A series without any valid reading paints
/// only the dark background + grid and a centered `empty_text` placeholder —
/// never a fake line or invented numbers.
#[allow(clippy::too_many_arguments)]
unsafe fn paint_popup_chart(
    dc: HDC,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    dpi: u32,
    values: &[Option<f32>],
    line_rgb: (u8, u8, u8),
    fixed_range: Option<monitor_chart::ChartRange>,
    empty_text: &str,
) -> monitor_chart::ChartSummary {
    if w <= 0 || h <= 0 {
        return monitor_chart::ChartSummary::default();
    }
    let mut canvas = monitor_bar::TaskbarCanvas::new(w, h);
    let summary = monitor_chart::paint_line_chart(
        &mut canvas,
        monitor_bar::TaskbarLeftRect::new(0, 0, w, h),
        values,
        line_rgb,
        fixed_range,
    );
    blit_chart_canvas(dc, x, y, &canvas);
    if summary.stats.valid == 0 {
        let rect = RECT {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        text(
            dc,
            rect,
            empty_text,
            pal().menu_muted,
            dpi,
            13,
            FONT_NORMAL,
            DT_CENTER,
        );
    }
    summary
}

/// v2.10.24: toggles the detailed-traffic popup at screen `anchor_x`; shared
/// by top-bar clicks and taskbar-left monitor cell clicks.
unsafe fn toggle_traffic_popup(anchor_x: i32, placement: PopupPlacement) {
    let (existing, gpu_existing, disk_existing, cpu_existing) = {
        let s = state().lock().unwrap();
        (
            s.traffic_popup_hwnd,
            s.gpu_popup_hwnd,
            s.disk_popup_hwnd,
            s.cpu_popup_hwnd,
        )
    };
    if !existing.is_null() && IsWindow(existing) != 0 {
        destroy_traffic_popup(existing);
        return;
    }
    // Only one monitor popup at a time: opening traffic closes GPU/disk/CPU details.
    destroy_gpu_popup(gpu_existing);
    destroy_disk_popup(disk_existing);
    destroy_cpu_popup(cpu_existing);
    show_traffic_popup(anchor_x, placement);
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
    let (
        dpi,
        screen_width,
        monitor_shown,
        font_base,
        twelve_hour,
        date_format,
        show_seconds,
        items,
        langs,
        show_search,
    ) = {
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
    toggle_traffic_popup((left + right) / 2, PopupPlacement::BelowTopBar);
    true
}

/// Open (or refresh) the detailed-traffic popup just below the top bar (or
/// above the taskbar), horizontally centred on `anchor_x` and clamped to the
/// screen.
unsafe fn show_traffic_popup(anchor_x: i32, placement: PopupPlacement) {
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
    let y = popup_anchor_y("traffic", placement, height, dpi, bar_height);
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

/// Height in DIP of the GPU details popup for `gpu_count` detected adapters
/// (v2.10.25: + 136 DIP for the real-time temperature curve block).
fn gpu_popup_height_dip(gpu_count: usize) -> i32 {
    272 + gpu_count.max(1) as i32 * 46
}

/// v2.10.25: height of the temperature-curve block inside a detail popup (DIP).
const POPUP_CHART_HEIGHT_DIP: i32 = 78;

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
    let (
        dpi,
        screen_width,
        monitor_shown,
        font_base,
        twelve_hour,
        date_format,
        show_seconds,
        items,
        langs,
        show_search,
    ) = {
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
    toggle_gpu_popup((left + right) / 2, PopupPlacement::BelowTopBar);
    true
}

/// v2.10.24: toggles the GPU details popup at screen `anchor_x`; shared by
/// top-bar clicks and taskbar-left monitor cell clicks.
unsafe fn toggle_gpu_popup(anchor_x: i32, placement: PopupPlacement) {
    let (existing, traffic_existing, disk_existing, cpu_existing) = {
        let s = state().lock().unwrap();
        (
            s.gpu_popup_hwnd,
            s.traffic_popup_hwnd,
            s.disk_popup_hwnd,
            s.cpu_popup_hwnd,
        )
    };
    if !existing.is_null() && IsWindow(existing) != 0 {
        destroy_gpu_popup(existing);
        return;
    }
    // Only one monitor popup at a time: opening GPU details closes traffic/disk/CPU.
    destroy_traffic_popup(traffic_existing);
    destroy_disk_popup(disk_existing);
    destroy_cpu_popup(cpu_existing);
    show_gpu_popup(anchor_x, placement);
}

/// Open (or refresh) the GPU details popup just below the top bar (or above
/// the taskbar), horizontally centred on `anchor_x` and clamped to the screen.
unsafe fn show_gpu_popup(anchor_x: i32, placement: PopupPlacement) {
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
    let y = popup_anchor_y("gpu", placement, height, dpi, bar_height);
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

unsafe extern "system" fn gpu_popup_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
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
    let sep_top = top + scale(204, dpi);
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
        line_rect(212, 20),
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
            line_rect(236, 20),
            "（未检测到物理显卡）",
            palette.menu_muted,
            dpi,
            12,
            FONT_NORMAL,
            DT_LEFT,
        );
    }
    for (row, detail) in details.iter().enumerate() {
        let y = 236 + row as i32 * stride;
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
    let footer_y = 240 + details.len().max(1) as i32 * stride;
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
    paint_popup_temperature_block(
        dc,
        left,
        right,
        top,
        dpi,
        72,
        &laideskla::monitor::history().gpu_temps(),
        "显卡温度曲线（最近 60 秒）",
    );
    EndPaint(hwnd, &paint);
}

/// Height in DIP of the disk details popup for `disk_count` detected volumes
/// (v2.10.25: + 124 DIP for the real-time temperature curve block).
fn disk_popup_height_dip(disk_count: usize) -> i32 {
    290 + disk_count.max(1) as i32 * 46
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
    let (
        dpi,
        screen_width,
        monitor_shown,
        font_base,
        twelve_hour,
        date_format,
        show_seconds,
        items,
        langs,
        show_search,
    ) = {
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
    toggle_disk_popup((left + right) / 2, PopupPlacement::BelowTopBar);
    true
}

/// v2.10.24: toggles the disk details popup at screen `anchor_x`; shared by
/// top-bar clicks and taskbar-left monitor cell clicks.
unsafe fn toggle_disk_popup(anchor_x: i32, placement: PopupPlacement) {
    let (existing, traffic_existing, gpu_existing, cpu_existing) = {
        let s = state().lock().unwrap();
        (
            s.disk_popup_hwnd,
            s.traffic_popup_hwnd,
            s.gpu_popup_hwnd,
            s.cpu_popup_hwnd,
        )
    };
    if !existing.is_null() && IsWindow(existing) != 0 {
        destroy_disk_popup(existing);
        return;
    }
    // Only one monitor popup at a time: opening disk details closes traffic/GPU/CPU.
    destroy_traffic_popup(traffic_existing);
    destroy_gpu_popup(gpu_existing);
    destroy_cpu_popup(cpu_existing);
    show_disk_popup(anchor_x, placement);
}

/// v2.10.25: opens the matching monitor detail popup for a taskbar-left cell
/// click. Every monitor cell now has a detail popup (CPU included); they open
/// above the taskbar, close when clicked again and are mutually exclusive.
unsafe fn open_taskbar_monitor_detail(anchor_x: i32, key: &str) {
    match key {
        "netUp" | "netDown" | "network" => {
            toggle_traffic_popup(anchor_x, PopupPlacement::AboveTaskbar)
        }
        "cpu" => toggle_cpu_popup(anchor_x, PopupPlacement::AboveTaskbar),
        "gpu" => toggle_gpu_popup(anchor_x, PopupPlacement::AboveTaskbar),
        "disk" => toggle_disk_popup(anchor_x, PopupPlacement::AboveTaskbar),
        _ => {}
    }
}

/// Open (or refresh) the disk details popup just below the top bar (or above
/// the taskbar), horizontally centred on `anchor_x` and clamped to the screen.
unsafe fn show_disk_popup(anchor_x: i32, placement: PopupPlacement) {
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
    let y = popup_anchor_y("disk", placement, height, dpi, bar_height);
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

unsafe extern "system" fn disk_popup_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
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
    let sep_top = top + scale(222, dpi);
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
        line_rect(230, 20),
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
            line_rect(254, 20),
            "（未检测到硬盘/卷）",
            palette.menu_muted,
            dpi,
            12,
            FONT_NORMAL,
            DT_LEFT,
        );
    }
    for (row, disk) in disks.iter().enumerate() {
        let y = 254 + row as i32 * stride;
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
    let footer_y = 258 + disks.len().max(1) as i32 * stride;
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
    paint_popup_temperature_block(
        dc,
        left,
        right,
        top,
        dpi,
        90,
        &laideskla::monitor::history().disk_temps(),
        "硬盘温度曲线（最近 60 秒）",
    );
    EndPaint(hwnd, &paint);
}

/// v2.10.25: paints one temperature-curve block inside a detail popup: heading
/// at `y_dip`, chart box `y_dip+20 .. y_dip+20+78`, stats line below. A series
/// with no valid sample draws only the dark chart box + centered
/// “暂无温度读数” and the stats line reads “暂无温度读数” too (no fake data).
#[allow(clippy::too_many_arguments)]
unsafe fn paint_popup_temperature_block(
    dc: HDC,
    left: i32,
    right: i32,
    top: i32,
    dpi: u32,
    y_dip: i32,
    values: &[Option<f32>],
    heading: &str,
) {
    let palette = pal();
    let line_rect = |y: i32, h: i32| RECT {
        left,
        top: top + scale(y, dpi),
        right,
        bottom: top + scale(y + h, dpi),
    };
    text(
        dc,
        line_rect(y_dip, 18),
        heading,
        palette.menu_muted,
        dpi,
        12,
        FONT_SEMIBOLD,
        DT_LEFT,
    );
    let chart_y = top + scale(y_dip + 20, dpi);
    let chart_h = scale(POPUP_CHART_HEIGHT_DIP, dpi);
    let summary = paint_popup_chart(
        dc,
        left,
        chart_y,
        (right - left).max(1),
        chart_h,
        dpi,
        values,
        monitor_chart::CHART_TEMP_LINE,
        None,
        "暂无温度读数",
    );
    let stats = monitor_chart::temperature_stats_text(&summary.stats);
    text(
        dc,
        line_rect(y_dip + 20 + POPUP_CHART_HEIGHT_DIP + 4, 18),
        &stats,
        if summary.stats.valid == 0 {
            palette.menu_muted
        } else {
            palette.menu_text
        },
        dpi,
        12,
        FONT_NORMAL,
        DT_LEFT,
    );
}

/// v2.10.25: CPU details popup (usage, current temperature and real-time
/// temperature curve; when no CPU temperature sensor exists it shows the CPU
/// utilisation curve instead and says so).
const CPU_POPUP_WIDTH_DIP: i32 = 420;
fn cpu_popup_height_dip() -> i32 {
    232
}

unsafe fn destroy_cpu_popup(hwnd: HWND) {
    if !hwnd.is_null() && IsWindow(hwnd) != 0 {
        DestroyWindow(hwnd);
    }
}

/// Toggle the CPU details popup when a top-bar left click landed on the CPU
/// field (`x` in physical pixels). Returns true when it handled the click.
unsafe fn open_cpu_from_bar(hwnd: HWND, x: i32) -> bool {
    let (
        dpi,
        screen_width,
        monitor_shown,
        font_base,
        twelve_hour,
        date_format,
        show_seconds,
        items,
        langs,
        show_search,
    ) = {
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
    let Some((left, right)) = cpu_hit_bounds(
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
    toggle_cpu_popup((left + right) / 2, PopupPlacement::BelowTopBar);
    true
}

/// v2.10.25: toggles the CPU details popup at screen `anchor_x`; shared by
/// top-bar clicks and taskbar-left monitor cell clicks. Mutually exclusive
/// with the traffic / GPU / disk popups.
unsafe fn toggle_cpu_popup(anchor_x: i32, placement: PopupPlacement) {
    let (existing, traffic_existing, gpu_existing, disk_existing) = {
        let s = state().lock().unwrap();
        (
            s.cpu_popup_hwnd,
            s.traffic_popup_hwnd,
            s.gpu_popup_hwnd,
            s.disk_popup_hwnd,
        )
    };
    if !existing.is_null() && IsWindow(existing) != 0 {
        destroy_cpu_popup(existing);
        return;
    }
    destroy_traffic_popup(traffic_existing);
    destroy_gpu_popup(gpu_existing);
    destroy_disk_popup(disk_existing);
    show_cpu_popup(anchor_x, placement);
}

/// Open (or refresh) the CPU details popup just below the top bar (or above
/// the taskbar), horizontally centred on `anchor_x` and clamped to the screen.
unsafe fn show_cpu_popup(anchor_x: i32, placement: PopupPlacement) {
    let (dpi, bar_height, screen_width) = {
        let s = state().lock().unwrap();
        (s.dpi, s.bar_height, s.screen_width)
    };
    let width = scale(CPU_POPUP_WIDTH_DIP, dpi);
    let height = scale(cpu_popup_height_dip(), dpi);
    let margin = scale(8, dpi);
    let max_x = (screen_width - width - margin).max(margin);
    let x = (anchor_x - width / 2).clamp(margin, max_x);
    let y = popup_anchor_y("cpu", placement, height, dpi, bar_height);
    let existing = state().lock().unwrap().cpu_popup_hwnd;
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
        wide(CLASS_CPU).as_ptr(),
        wide("LaiDeskLa CPU 详情").as_ptr(),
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
        log_error("cpu popup: CreateWindowExW failed");
        return;
    }
    state().lock().unwrap().cpu_popup_hwnd = popup;
    ShowWindow(popup, SW_SHOWNORMAL);
    SetForegroundWindow(popup);
    SetFocus(popup);
}

unsafe extern "system" fn cpu_popup_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint_cpu_popup(hwnd);
            0
        }
        WM_KEYDOWN if wp as u16 == VK_ESCAPE => {
            destroy_cpu_popup(hwnd);
            0
        }
        WM_ACTIVATE if (wp as u32 & 0xffff) == 0 => {
            destroy_cpu_popup(hwnd);
            0
        }
        WM_CLOSE => {
            destroy_cpu_popup(hwnd);
            0
        }
        WM_DESTROY => {
            let mut s = state().lock().unwrap();
            if s.cpu_popup_hwnd == hwnd {
                s.cpu_popup_hwnd = null_mut();
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Draw the CPU details surface: live utilisation, current CPU temperature and
/// the real-time temperature curve from the history ring buffer (or the CPU
/// utilisation curve when no temperature sensor is available).
unsafe fn paint_cpu_popup(hwnd: HWND) {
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
        "CPU 详情",
        palette.menu_text,
        dpi,
        15,
        FONT_SEMIBOLD,
        DT_LEFT,
    );
    let snapshot = laideskla::monitor::latest();
    let history = laideskla::monitor::history();
    let temps = history.cpu_temps();
    let usage = history.cpu_usage();
    let latest_temp = snapshot
        .as_ref()
        .and_then(|frame| frame.cpu_temp_c)
        .or_else(|| {
            temps
                .iter()
                .rev()
                .flatten()
                .next()
                .map(|value| value.round() as i32)
        });
    let has_temp = latest_temp.is_some() || temps.iter().any(|value| value.is_some());
    let usage_text = snapshot
        .as_ref()
        .and_then(|frame| frame.cpu_percent)
        .filter(|value| value.is_finite())
        .map(|value| format!("{}%", value.round().clamp(0.0, 100.0) as i32))
        .unwrap_or_else(|| "--".to_owned());
    let temp_text = latest_temp
        .map(|value| format!("{value}°C"))
        .unwrap_or_else(|| "--".to_owned());
    text(
        dc,
        line_rect(40, 22),
        &format!("CPU 占用率 {usage_text}    当前温度 {temp_text}"),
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
    let (heading, series, line_rgb, fixed_range) = if has_temp {
        (
            "CPU 温度曲线（最近 60 秒）",
            temps,
            monitor_chart::CHART_TEMP_LINE,
            None,
        )
    } else {
        (
            "CPU 占用率曲线（最近 60 秒）",
            usage,
            monitor_chart::CHART_USAGE_LINE,
            Some(monitor_chart::ChartRange {
                min: 0.0,
                max: 100.0,
            }),
        )
    };
    text(
        dc,
        line_rect(78, 18),
        heading,
        palette.menu_muted,
        dpi,
        12,
        FONT_SEMIBOLD,
        DT_LEFT,
    );
    let chart_y = top + scale(98, dpi);
    let chart_h = scale(POPUP_CHART_HEIGHT_DIP, dpi);
    let summary = paint_popup_chart(
        dc,
        left,
        chart_y,
        (right - left).max(1),
        chart_h,
        dpi,
        &series,
        line_rgb,
        fixed_range,
        if has_temp {
            "暂无温度读数"
        } else {
            "暂无占用率读数"
        },
    );
    let stats = if has_temp {
        monitor_chart::temperature_stats_text(&summary.stats)
    } else {
        monitor_chart::percent_stats_text(&summary.stats)
    };
    text(
        dc,
        line_rect(180, 18),
        &stats,
        if summary.stats.valid == 0 {
            palette.menu_muted
        } else {
            palette.menu_text
        },
        dpi,
        12,
        FONT_NORMAL,
        DT_LEFT,
    );
    text(
        dc,
        line_rect(204, 18),
        if has_temp {
            "曲线为最近 60 个采样点；每次监控刷新记录一次。"
        } else {
            "未检测到 CPU 温度传感器，已改为显示占用率曲线。"
        },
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
    if shell_host::is_zone_host(hwnd) {
        let fade = visible && state().lock().unwrap().config.partition_fade_enabled();
        shell_host::set_host_visible(hwnd, visible, fade);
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
    let (registered, width, height, callback, fullscreen_hidden, taskbar_left) = {
        let s = state().lock().unwrap();
        (
            s.appbar_registered,
            s.screen_width,
            s.bar_height,
            s.appbar_callback,
            s.fullscreen_hidden,
            s.config.top_bar_on_taskbar_left(),
        )
    };
    // v2.10.17 §8: in taskbar-left mode there is no top AppBar reservation at
    // all; toggling only shows/hides the embedded bar window.
    // v2.10.18 hang fix: v2.10.17 called `place_bar_taskbar_left` (which does
    // `SetWindowPos(..., SWP_FRAMECHANGED)` → synchronous WM_WINDOWPOSCHANGED
    // → topbar_proc → `state().lock()`) and `register_appbar` **while holding
    // the state mutex** — the same-thread self-deadlock that froze v2.10.17
    // (the comment below documents the identical 2026-12-17 hide-bar hang).
    // Update state under a short lock, drop the guard, then touch windows.
    if taskbar_left {
        ui_watchdog::stage_enter(ui_watchdog::STAGE_TOGGLE_BAR);
        let (show, dpi, screen_width, bar_height, work_bottom, callback_now, document) = {
            let mut s = state().lock().unwrap();
            let show = !s.config.show_topbar();
            s.config.set_show_topbar(show);
            (
                show,
                s.dpi,
                s.screen_width,
                s.bar_height,
                s.work_bottom,
                s.appbar_callback,
                s.config.clone(),
            )
        };
        let mut appbar_registered = false;
        if show {
            if !place_bar_taskbar_left(hwnd, dpi) {
                // fallback to top AppBar when taskbar unavailable
                appbar_registered =
                    win32_host::register_appbar(hwnd, screen_width, bar_height, callback_now)
                        .is_ok();
                if appbar_registered {
                    apply_taskbar_left_layer(hwnd, false);
                }
            }
        }
        {
            let mut s = state().lock().unwrap();
            s.appbar_registered = appbar_registered;
            s.layout = DesktopLayout::primary(
                screen_width,
                if appbar_registered { bar_height } else { 0 },
                work_bottom,
                dpi,
            );
        }
        if let Err(error) = document.save() {
            log_error(&format!(
                "config save after toggling taskbar-left bar: {error}"
            ));
        }
        let visible_now = show && !fullscreen_hidden;
        if appbar_registered {
            ShowWindow(hwnd, if visible_now { SW_SHOWNA } else { SW_HIDE });
        } else {
            // v2.10.35: show/hide the actual surface (embedded child panel or bar).
            set_taskbar_surface_visible(hwnd, visible_now);
        }
        if visible_now && !appbar_registered {
            if taskbar_embed_active() {
                let _ = ensure_taskbar_panel_order(hwnd, "toggle-bar");
            } else {
                let _ = ensure_taskbar_left_on_top(hwnd, "toggle-bar");
            }
            repaint_taskbar_left(taskbar_surface_hwnd(hwnd));
        }
        let _ = ensure_embedded(true);
        invalidate_taskbar_surface(hwnd);
        let snapshot = current_geometry(hwnd);
        {
            let mut s = state().lock().unwrap();
            if s.appbar_registered {
                s.geometry.note_applied(snapshot, Instant::now());
            } else {
                s.geometry.note_layout(snapshot);
            }
        }
        ui_stage_log_exit(
            ui_watchdog::STAGE_TOGGLE_BAR,
            &format!("taskbar_left=1 show={show}"),
        );
        return;
    }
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
    let block = bar_block_at(
        x,
        width,
        dpi,
        font_base,
        twelve_hour,
        date_format,
        show_seconds,
    );
    if (2..=5).contains(&block) {
        let switch_started = Instant::now();
        toggle_block_visibility(hwnd, block);
        log_error(&format!(
            "zone-switch source=topbar block={block} zone-switch-ms={:.2}",
            switch_started.elapsed().as_secs_f64() * 1000.0
        ));
    }
}

/// v2.10.17: shows/hides one partition block (shared by the top-bar buttons and
/// the taskbar-left row-1 buttons).
unsafe fn toggle_block_visibility(hwnd: HWND, block: u8) {
    if !(2..=5).contains(&block) {
        return;
    }
    // v2.10.26 fast zone response: short state lock only — clone the document
    // and persist it OUTSIDE the lock so the paint/timer threads never wait
    // on disk I/O, then show/hide the partition window and repaint the bar
    // immediately (UpdateWindow) so the active badge flips without waiting
    // for the next message-loop turn.
    let toggled = {
        let mut s = state().lock().unwrap();
        let Some(b) = s.boxes.get_mut(&block) else {
            return;
        };
        b.fence.hidden = !b.fence.hidden;
        let hwnd_out = b.hwnd;
        let visible = !b.fence.hidden;
        let fence = b.fence.clone();
        s.config.update_fence(
            block,
            fence.sub,
            &fence.title,
            &fence.path,
            fence.hidden,
            fence.locked,
        );
        (hwnd_out, visible, s.config.clone())
    };
    let (box_hwnd, visible, document) = toggled;
    if let Err(error) = document.save() {
        log_error(&format!("config save after zone toggle: {error}"));
    }
    if visible {
        // Deferred hidden blocks may not have their native view yet.
        attach_native_view(block);
    }
    show_box_window(box_hwnd, visible);
    if !hwnd.is_null() {
        InvalidateRect(hwnd, null(), 0);
        UpdateWindow(hwnd);
    }
}
/// v2.10.22: flips `taskbarZoneNameMode` between `full` and `short`, saves
/// and relayouts/repaints the taskbar-left bar. Used by the one-click menu
/// entries in the shared tray menu and both partition context menus.
fn toggle_zone_name_mode() {
    let next = {
        let mut s = state().lock().unwrap();
        let next =
            if s.config.taskbar_zone_name_mode() == laideskla::config::TASKBAR_ZONE_NAME_SHORT {
                laideskla::config::TASKBAR_ZONE_NAME_FULL
            } else {
                laideskla::config::TASKBAR_ZONE_NAME_SHORT
            };
        s.config.set_taskbar_zone_name_mode(next);
        if let Err(error) = s.config.save() {
            log_error(&format!("config save after zone name toggle: {error}"));
        }
        next
    };
    unsafe {
        refresh_taskbar_left_layout();
        invalidate_topbar();
    }
    log_error(&format!("taskbarZoneNameMode -> {next}"));
}

fn zone_name_toggle_label() -> &'static str {
    let short = state().lock().unwrap().config.taskbar_zone_name_mode()
        == laideskla::config::TASKBAR_ZONE_NAME_SHORT;
    if short {
        "分区名：切换为全称"
    } else {
        "分区名：切换为 2 字"
    }
}

/// v2.10.22: native Windows folder picker (`SHBrowseForFolderW`) with an
/// initial selection. Must NEVER be called while holding `state()` — it runs
/// a modal message loop that dispatches timers/`WM_PAINT` which re-lock state.
unsafe extern "system" fn browse_folder_init_callback(
    hwnd: HWND,
    umsg: u32,
    _lparam: LPARAM,
    lpdata: LPARAM,
) -> i32 {
    if umsg == BFFM_INITIALIZED && lpdata != 0 {
        SendMessageW(hwnd, BFFM_SETSELECTIONW, 1, lpdata);
    }
    0
}

unsafe fn pick_folder_dialog(owner: HWND, initial: &Path) -> Option<PathBuf> {
    let initial_wide: Vec<u16> = initial
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let title = wide("选择此分区要显示的文件夹");
    let mut display = [0u16; 260];
    let info = BROWSEINFOW {
        hwndOwner: owner,
        pidlRoot: null_mut(),
        pszDisplayName: display.as_mut_ptr(),
        lpszTitle: title.as_ptr(),
        ulFlags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE | BIF_EDITBOX,
        lpfn: Some(browse_folder_init_callback),
        lParam: initial_wide.as_ptr() as LPARAM,
        iImage: 0,
    };
    let pidl = SHBrowseForFolderW(&info as *const BROWSEINFOW);
    if pidl.is_null() {
        return None;
    }
    let mut buffer = [0u16; 260];
    let ok = SHGetPathFromIDListW(pidl as *const _, buffer.as_mut_ptr());
    CoTaskMemFree(pidl as *const c_void);
    if ok == 0 {
        return None;
    }
    let length = buffer
        .iter()
        .position(|ch| *ch == 0)
        .unwrap_or(buffer.len());
    if length == 0 {
        return None;
    }
    Some(PathBuf::from(String::from_utf16_lossy(&buffer[..length])))
}

/// v2.10.22: 「选择文件夹…」 for one folder zone (blocks 2–5). Opens the modal
/// picker with NO state lock held, then persists the chosen path (marked as a
/// custom folder so the rescan keeps it), switches the native Shell view
/// (saving the outgoing folder's icon positions first) and refreshes entries.
unsafe fn choose_folder_for_block(block: u8, owner: HWND) {
    let Some((current, locked)) = ({
        let s = state().lock().unwrap();
        s.boxes
            .get(&block)
            .map(|box_state| (box_state.fence.clone(), box_state.fence.locked))
    }) else {
        return;
    };
    if locked {
        let title = wide("选择文件夹");
        let message = wide("当前子分区已锁定，请先取消锁定再选择文件夹。");
        MessageBoxW(
            owner,
            message.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONWARNING,
        );
        return;
    }
    let Some(target) = pick_folder_dialog(owner, &current.path) else {
        return;
    };
    if !target.is_dir() {
        let title = wide("选择文件夹");
        let message = wide("所选文件夹不存在或无法访问。");
        MessageBoxW(
            owner,
            message.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONWARNING,
        );
        return;
    }
    if target == current.path
        || target
            .to_string_lossy()
            .eq_ignore_ascii_case(&current.path.to_string_lossy())
    {
        return;
    }
    let mut document = state().lock().unwrap().config.clone();
    document.update_fence(
        block,
        current.sub,
        &current.title,
        &target,
        current.hidden,
        current.locked,
    );
    document.set_fence_custom_folder(block, current.sub, true);
    if let Err(error) = document.save() {
        let title = wide("选择文件夹");
        let message = wide(&format!("保存分区文件夹失败：{error}"));
        MessageBoxW(
            owner,
            message.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
        return;
    }
    if let Err(error) = shell_host::switch_folder(block, &target, current.locked) {
        log_error(&format!("choose folder block {block}: {error}"));
        let title = wide("选择文件夹");
        let message = wide(&format!("切换分区文件夹失败：{error}"));
        MessageBoxW(
            owner,
            message.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
        return;
    }
    let entries = list_workspace_entries(&target);
    let (box_hwnd, bar) = {
        let mut s = state().lock().unwrap();
        s.config = document;
        let columns = s.layout.columns(block);
        let positions = config_positions_for_sub(&s.config, block, current.sub);
        let Some(box_state) = s.boxes.get_mut(&block) else {
            return;
        };
        box_state.fence.sub = current.sub;
        box_state.fence.path = target.clone();
        box_state.fence.title = current.title.clone();
        box_state.fence.hidden = current.hidden;
        box_state.fence.locked = current.locked;
        box_state.fence.item_positions = positions;
        box_state.entries = entries;
        sort_entries_by_positions(
            &mut box_state.entries,
            &box_state.fence.item_positions,
            columns,
        );
        box_state.selected = None;
        box_state.selection.clear();
        box_state.selection_anchor = None;
        (box_state.hwnd, s.bar_hwnd)
    };
    log_error(&format!(
        "zone-folder block={block} sub={} path=\"{}\" custom=1",
        current.sub,
        target.display()
    ));
    attach_native_view(block);
    if !box_hwnd.is_null() {
        show_box_window(box_hwnd, !current.hidden);
        sync_box_tooltips(block);
        InvalidateRect(box_hwnd, null(), 0);
    }
    if !bar.is_null() {
        InvalidateRect(bar, null(), 0);
    }
}

unsafe fn bar_menu(hwnd: HWND, x: i32, y: i32) {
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
    let block = bar_block_at(
        x,
        width,
        dpi,
        font_base,
        twelve_hour,
        date_format,
        show_seconds,
    );
    if block == 0 {
        return;
    }
    let mut pt = POINT { x, y };
    if ClientToScreen(hwnd, &mut pt) == 0 {
        return;
    }
    show_partition_menu(hwnd, block, pt);
}

/// v2.10.24: shared partition right-click menu (sub-partition switch with
/// saved icon positions, 锁定/解锁, 选择文件夹… with lock prompt, zone-name
/// toggle). Used by the top-bar partition buttons and by the taskbar-left
/// zone chips / big buttons so both entry points behave identically.
unsafe fn show_partition_menu(hwnd: HWND, block: u8, pt: POINT) {
    let root = state().lock().unwrap().root.clone();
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
    entries.push(MenuEntry::item(2002, "选择文件夹…"));
    entries.push(MenuEntry::item(2001, zone_name_toggle_label()));
    // Themed (dark/light) popup anchored below the clicked button/chip.
    let chosen = win32_menu::show_menu(hwnd, &entries, MenuPlacement::BelowPoint(pt))
        .map(|id| id as i32)
        .unwrap_or(0);
    if chosen == 0 {
        return;
    }
    if chosen == 2001 {
        toggle_zone_name_mode();
        return;
    }
    if chosen == 2002 {
        // v2.10.22: modal folder picker with no state lock held.
        choose_folder_for_block(block, hwnd);
        return;
    }
    if chosen == 2000 {
        let (fence, box_hwnd) = {
            let mut s = state().lock().unwrap();
            let Some(b) = s.boxes.get_mut(&block) else {
                return;
            };
            b.fence.locked = !b.fence.locked;
            let fence = b.fence.clone();
            let hwnd = b.hwnd;
            s.config.update_fence(
                block,
                fence.sub,
                &fence.title,
                &fence.path,
                fence.hidden,
                fence.locked,
            );
            if let Err(e) = s.config.save() {
                log_error(&format!("config save: {e}"));
            }
            (fence, hwnd)
        };
        // v2.10.0: the lock flag is enforced by the native host (blocks sub
        // switches and swallows view left-button input) and shown on the bar.
        shell_host::set_locked(block, fence.locked);
        if !box_hwnd.is_null() {
            InvalidateRect(box_hwnd, null(), 0);
        }
        InvalidateRect(hwnd, null(), 0);
        return;
    }
    let index = (chosen - 1000) as usize;
    let Some(part) = parts.get(index) else {
        return;
    };
    // v2.10.0: switching a sub-partition goes through select_partition, which
    // saves the outgoing folder's icon positions, rebuilds the native Shell
    // view for the new folder and restores its saved positions.
    if let Err(error) = select_partition(block, part.id.sub) {
        log_error(&format!("switch partition block {block}: {error}"));
        return;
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
pub(crate) fn log_error(s: &str) {
    let _ = laideskla::logging::append_timestamped(&ui_log_path(), &log_timestamp(), s);
}
/// v2.10.11: label of a top-bar partition button — the sub-partition title and,
/// when locked, the lock glyph. v2.10.0–v2.10.10 appended the overflow count
/// (` +N`) after the title; that trailing text is not part of the status-bar
/// design (C# v1.4.3 / v2.2.1–v2.9.9 showed only title [+ 🔒]) and is removed,
/// so「工作分区」no longer shows stray text after it.
fn topbar_partition_label(title: &str, locked: bool) -> String {
    format!("{}{}", title, if locked { " 🔒" } else { "" })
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
/// v2.10.19: 「任务栏显示」 — taskbar-left layout A/B + display items.
const SETTINGS_PAGE_TASKBAR: usize = 4;
const SETTINGS_PAGE_SEARCH: usize = 5;
const SETTINGS_PAGE_BACKUP: usize = 6;
const SETTINGS_PAGE_MENU: usize = 7;
const SETTINGS_PAGE_ABOUT: usize = 8;
const SETTINGS_PAGE_COUNT: usize = laideskla::settings_layout::PAGE_COUNT;
const SETTINGS_CONTROL_LIMIT: usize = 2200;
/// v2.10.20: settings window maximize support.
const WM_GETMINMAXINFO_MESSAGE: u32 = 0x0024;
/// Posted to self after a size/maximize change that moved the centered
/// content column, so the child controls are rebuilt at the new offset.
const SETTINGS_RELAYOUT_MESSAGE: u32 = 0x8000 + 43;
/// Horizontal offset (physical px) applied to page controls when the settings
/// window is wider than its 900 DIP design width (centered content column).
static SETTINGS_CONTENT_OFFSET_X: AtomicI32 = AtomicI32::new(0);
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
    shell_host::set_color(zone_color(), dark);
    let settings_hwnd = settings_state().settings_hwnd;
    if !settings_hwnd.is_null() && IsWindow(settings_hwnd) != 0 {
        apply_settings_dark_frame(settings_hwnd);
        // Update existing controls in place instead of destroying/rebuilding
        // them: this runs inside the theme combo's own CBN_SELCHANGE handler,
        // where destroying the notifying control would be unsafe.
        retheme_settings_controls(settings_hwnd);
        InvalidateRect(settings_hwnd, null(), 1);
    }
    let (bar, edit, popup, traffic, gpu, disk, cpu) = {
        let s = state().lock().unwrap();
        (
            s.bar_hwnd,
            s.search_hwnd,
            s.search_popup_hwnd,
            s.traffic_popup_hwnd,
            s.gpu_popup_hwnd,
            s.disk_popup_hwnd,
            s.cpu_popup_hwnd,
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
    if !cpu.is_null() && IsWindow(cpu) != 0 {
        InvalidateRect(cpu, null(), 1);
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

/// v2.10.20: horizontal offset that centers the 710 DIP content column in
/// the space right of the fixed 190 DIP navigation column. At the default
/// 900 × 640 DIP window size this is 0 (existing layout tests unchanged).
unsafe fn settings_content_offset_x(hwnd: HWND) -> i32 {
    if hwnd.is_null() {
        return 0;
    }
    let mut client: RECT = zeroed();
    if GetClientRect(hwnd, &mut client) == 0 {
        return 0;
    }
    let dpi = settings_dpi(hwnd);
    let nav_right = scale(laideskla::settings_layout::NAV_WIDTH, dpi);
    let design_remaining = scale(
        laideskla::settings_layout::WINDOW_WIDTH - laideskla::settings_layout::NAV_WIDTH,
        dpi,
    );
    let remaining = client.right - nav_right;
    ((remaining - design_remaining) / 2).max(0)
}

/// Recomputes and stores the content offset; returns `true` when it changed.
unsafe fn refresh_settings_content_offset(hwnd: HWND) -> bool {
    let new_offset = settings_content_offset_x(hwnd);
    let old = SETTINGS_CONTENT_OFFSET_X.swap(new_offset, Ordering::Relaxed);
    new_offset != old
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
        WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_THICKFRAME,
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
            let _ = refresh_settings_content_offset(hwnd);
            settings_log("WM_CREATE dark frame applied");
            build_settings_nav(hwnd);
            settings_log("WM_CREATE nav built");
            rebuild_settings_page(hwnd, SETTINGS_PAGE_GENERAL);
            settings_log("WM_CREATE general page built");
            // v2.10.17: watch for newly discovered shell-menu items while the
            // 右键菜单 page is open (first right-click in a zone syncs them).
            SetTimer(hwnd, SETTINGS_MENU_TIMER, 800, None);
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
        WM_GETMINMAXINFO_MESSAGE => {
            // v2.10.20: the settings window can be maximized/resized, but never
            // shrunk below its 900 × 640 DIP design size.
            if lp != 0 {
                let info = &mut *(lp as *mut MINMAXINFO);
                let dpi = settings_dpi(hwnd);
                // Never smaller than the 900 × 640 DIP design outer size.
                info.ptMinTrackSize.x = scale(laideskla::settings_layout::WINDOW_WIDTH, dpi);
                info.ptMinTrackSize.y = scale(laideskla::settings_layout::WINDOW_HEIGHT, dpi);
            }
            0
        }
        WM_SIZE => {
            // v2.10.20: keep the 190 DIP nav column fixed and center the
            // content column in the extra width; defer the control rebuild to
            // a posted message so no control is destroyed inside WM_SIZE.
            if refresh_settings_content_offset(hwnd)
                && !GetDlgItem(hwnd, SETTINGS_NAV_BASE as i32).is_null()
            {
                PostMessageW(hwnd, SETTINGS_RELAYOUT_MESSAGE, 0, 0);
            }
            InvalidateRect(hwnd, null(), 1);
            0
        }
        SETTINGS_RELAYOUT_MESSAGE => {
            settings_log(&format!(
                "settings relayout offset={} page={}",
                SETTINGS_CONTENT_OFFSET_X.load(Ordering::Relaxed),
                SETTINGS_PAGE.load(Ordering::Relaxed)
            ));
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
        WM_DPICHANGED_MESSAGE => {
            let _ = refresh_settings_content_offset(hwnd);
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
        WM_TIMER if wp == SETTINGS_MENU_TIMER => {
            if SETTINGS_PAGE.load(Ordering::Relaxed) == SETTINGS_PAGE_MENU {
                let items = laideskla::native_zone::shell_menu::settings_items();
                let now = items
                    .iter()
                    .map(|(label, _, _)| label.clone())
                    .collect::<Vec<_>>()
                    .join("\u{1}");
                let changed = MENU_PAGE_SIGNATURE
                    .lock()
                    .map(|sig| *sig != now)
                    .unwrap_or(false);
                if changed {
                    rebuild_settings_page(hwnd, SETTINGS_PAGE_MENU);
                }
            }
            0
        }
        WM_CLOSE => {
            settings_log("WM_CLOSE");
            ShowWindow(hwnd, SW_HIDE);
            0
        }
        WM_DESTROY => {
            settings_log("WM_DESTROY");
            KillTimer(hwnd, SETTINGS_MENU_TIMER);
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
    // Header rule under the page title/subtitle (follows the centered
    // content column offset when the window is wider than 900 DIP).
    let offset_x = SETTINGS_CONTENT_OFFSET_X.load(Ordering::Relaxed);
    let rule_y = scale(laideskla::settings_layout::HEADER_RULE_Y, dpi);
    fill(
        dc,
        RECT {
            left: scale(laideskla::settings_layout::CONTENT_LEFT, dpi) + offset_x,
            top: rule_y,
            right: scale(laideskla::settings_layout::CONTENT_RIGHT, dpi) + offset_x,
            bottom: rule_y + scale(1, dpi).max(1),
        },
        pal().bar_border,
    );
    EndPaint(hwnd, &paint);
}

unsafe fn build_settings_nav(hwnd: HWND) {
    settings_log("build_settings_nav begin");
    let body = settings_body_font();
    for (index, label) in [
        "通用",
        "界面",
        "分区",
        "顶部显示",
        "任务栏显示",
        "搜索",
        "备份",
        "右键菜单",
        "关于",
    ]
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
        SETTINGS_PAGE_TASKBAR => build_taskbar_page(hwnd),
        SETTINGS_PAGE_SEARCH => build_search_page(hwnd),
        SETTINGS_PAGE_BACKUP => build_backup_page(hwnd),
        SETTINGS_PAGE_MENU => build_menu_page(hwnd),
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
    let offset_x = if id >= SETTINGS_PAGE_BASE {
        SETTINGS_CONTENT_OFFSET_X.load(Ordering::Relaxed)
    } else {
        0
    };
    let instance = GetModuleHandleW(null());
    let control = CreateWindowExW(
        0,
        wide(class).as_ptr(),
        wide(label).as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | style,
        scale(x, dpi) + offset_x,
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
            scale(x, dpi) + offset_x,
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

/// v2.10.25: capsule pill groups (`settings_layout::SEGMENT_PILLS`) — the
/// selected segment index of the pill control `id` belongs to, read from the
/// live config. `None` when `id` is not a segment or its pill has no state.
fn settings_segment_pill_index(id: usize) -> Option<usize> {
    let group = settings_layout::segment_pill_of(id)?;
    let _own = group.iter().position(|control| *control == id)?;
    let config = &settings_state().config;
    let first = group[0];
    let current = if first == settings_layout::ZONE_POSITION_SEGMENT {
        usize::from(config.top_bar_position() == laideskla::config::TOPBAR_POSITION_TASKBAR_LEFT)
    } else if first == settings_layout::THEME_SEG_IDS[0] {
        match config.theme_mode().as_str() {
            laideskla::config::THEME_MODE_LIGHT => 1,
            laideskla::config::THEME_MODE_SYSTEM => 2,
            _ => 0,
        }
    } else if first == settings_layout::CLOCK_FORMAT_SEG_IDS[0] {
        if config.clock_format() == "12h" {
            0
        } else {
            1
        }
    } else if first == settings_layout::MONITOR_LABEL_STYLE_SEG_IDS[0] {
        let style = config.monitor_label_style();
        laideskla::config::MONITOR_LABEL_STYLE_OPTIONS
            .iter()
            .position(|(code, _)| *code == style)
            .unwrap_or(0)
    } else if first == settings_layout::TASKBAR_LAYOUT_SEG_IDS[0] {
        let layout = config.taskbar_left_layout();
        laideskla::config::TASKBAR_LEFT_LAYOUT_OPTIONS
            .iter()
            .position(|(code, _)| *code == layout)
            .unwrap_or(0)
    } else if first == settings_layout::TASKBAR_NAME_SEG_IDS[0] {
        let mode = config.taskbar_zone_name_mode();
        laideskla::config::TASKBAR_ZONE_NAME_OPTIONS
            .iter()
            .position(|(code, _)| *code == mode)
            .unwrap_or(0)
    } else if first == settings_layout::TASKBAR_TIME_FORMAT_SEG_IDS[0] {
        let format = config.taskbar_time_format();
        laideskla::config::TASKBAR_TIME_FORMAT_OPTIONS
            .iter()
            .position(|(code, _)| *code == format)
            .unwrap_or(0)
    } else if first == settings_layout::TASKBAR_ZONE_ROWS_SEG_IDS[0] {
        usize::from(config.taskbar_zone_rows() >= 2)
    } else if first == settings_layout::TASKBAR_BADGE_SCALE_SEG_IDS[0] {
        let scale = config.taskbar_badge_scale();
        laideskla::config::TASKBAR_BADGE_SCALE_OPTIONS
            .iter()
            .position(|(code, _)| *code == scale)
            .unwrap_or(1)
    } else {
        return None;
    };
    Some(current.min(group.len().saturating_sub(1)))
}

/// True for every capsule segment control id.
fn settings_is_segment(id: usize) -> bool {
    settings_layout::is_segment_pill_id(id)
}

/// Whether the capsule segment control `id` is the selected option.
fn settings_segment_selected(id: usize) -> bool {
    let Some(group) = settings_layout::segment_pill_of(id) else {
        return false;
    };
    let Some(index) = group.iter().position(|control| *control == id) else {
        return false;
    };
    settings_segment_pill_index(id) == Some(index)
}

/// v2.10.25: creates every segment button of one capsule pill group on `page`.
/// All segments are owner-drawn BUTTONs whose rects come from the layout
/// table (legacy zone-position right half 2106 derives from slot 2105).
unsafe fn setting_segment_pill(hwnd: HWND, page: usize, ids: &[usize], labels: &[&str]) {
    let body = settings_body_font();
    for (id, label) in ids.iter().zip(labels.iter()) {
        let Some((x, y, w, h)) = settings_layout::segment_control_rect(page, *id) else {
            log_error(&format!(
                "settings: segment rect {id} missing on page {page}; segment skipped"
            ));
            continue;
        };
        create_setting_control(
            hwnd,
            "BUTTON",
            label,
            *id,
            (x, y, w, h),
            BS_OWNERDRAW_STYLE,
            body,
            FONT_NORMAL,
        );
    }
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
    if settings_layout::is_segment_pill_id(id) {
        let page = SETTINGS_PAGE.load(Ordering::Relaxed);
        let selected = settings_segment_selected(id);
        let w = rect.right - rect.left;
        let h = rect.bottom - rect.top;
        // Every segment paints the full pill track clipped to its own child
        // window, so the outer ends stay semicircular and the seams straight.
        let full = match (
            settings_layout::segment_control_rect(page, id),
            settings_layout::segment_pill_bounds(page, id),
        ) {
            (Some((x, _, w_dip, _)), Some((gx, _, gw, _))) => RECT {
                left: rect.left - scale((x - gx).max(0), dpi),
                top: rect.top,
                right: rect.right + scale((gx + gw - x - w_dip).max(0), dpi),
                bottom: rect.bottom,
            },
            _ => RECT {
                left: rect.left,
                top: rect.top,
                right: rect.right + w,
                bottom: rect.bottom,
            },
        };
        let thick = scale(1, dpi).max(1);
        let track = if theme::is_dark() {
            0x002A_2A2A
        } else {
            0x00E4_E4E4
        };
        draw_settings_pill(dc, full, track, pal().field_border, h, thick);
        if selected {
            let inset = scale(2, dpi).max(1);
            let thumb = RECT {
                left: rect.left + inset,
                top: rect.top + inset,
                right: rect.right - inset,
                bottom: rect.bottom - inset,
            };
            let thumb_h = (thumb.bottom - thumb.top).max(1);
            // #3A7AFE accent thumb, white label.
            draw_settings_pill(dc, thumb, 0x00FE_7A3A, 0x00FE_7A3A, thumb_h, 1);
        }
        text(
            dc,
            rect,
            &label,
            if selected {
                0x00FF_FFFF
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
    build_page_header(
        hwnd,
        page,
        "界面",
        "设置页字体与外观修改后立即应用并写入配置。",
    );
    let config = settings_state().config.clone();
    setting_section(hwnd, page, 2080, "设置页");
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
    setting_section(hwnd, page, 2081, "外观");
    setting_label(hwnd, page, 2096, "主题模式");
    // v2.10.25: 主题模式 is now a 3-segment capsule (深色 | 浅色 | 跟随系统).
    setting_segment_pill(
        hwnd,
        page,
        &settings_layout::THEME_SEG_IDS,
        &["深色", "浅色", "跟随系统"],
    );
    setting_label(
        hwnd,
        page,
        2098,
        "切换后顶栏、分区框、设置窗口和右键菜单立即生效。",
    );
    setting_section(hwnd, page, 2082, "分区背景");
    setting_label(
        hwnd,
        page,
        settings_layout::ZONE_ALPHA_LABEL,
        "分区背景透明度（80–255）",
    );
    if let Some(combo) = setting_combo(hwnd, page, settings_layout::ZONE_ALPHA_COMBO) {
        for alpha in nz::ZONE_ALPHA_OPTIONS {
            let label = if alpha == nz::ZONE_ALPHA_DEFAULT {
                format!("{alpha}（默认）")
            } else {
                format!("{alpha}（{}%）", nz::alpha_percent(alpha))
            };
            let index =
                SendMessageW(combo, CB_ADDSTRING, 0, wide(&label).as_ptr() as LPARAM) as usize;
            SendMessageW(combo, CB_SETITEMDATA, index, alpha as isize);
        }
        let current = config.zone_alpha();
        let selected = nz::ZONE_ALPHA_OPTIONS
            .iter()
            .position(|alpha| *alpha == current)
            .unwrap_or_else(|| nz::ZONE_ALPHA_OPTIONS.len() - 1);
        SendMessageW(combo, CB_SETCURSEL, selected, 0);
    }
    setting_label(
        hwnd,
        page,
        settings_layout::ZONE_ALPHA_HINT,
        "默认 255（不透明，图标原亮度）；调低会整体淡化分区及图标。",
    );
    // v2.10.20: 状态栏位置 lives here as a rounded segmented pill.
    setting_section(
        hwnd,
        page,
        settings_layout::ZONE_POSITION_SECTION,
        "状态栏位置",
    );
    setting_label(
        hwnd,
        page,
        settings_layout::ZONE_POSITION_LABEL,
        "状态栏位置",
    );
    setting_segment_pill(
        hwnd,
        page,
        &[
            settings_layout::ZONE_POSITION_SEGMENT,
            settings_layout::ZONE_POSITION_SEG_RIGHT,
        ],
        &["顶部", "任务栏左侧"],
    );
    setting_label(
        hwnd,
        page,
        settings_layout::ZONE_POSITION_HINT,
        "「顶部」为经典 AppBar；「任务栏左侧」嵌入任务栏左端空白区。",
    );
    // v2.10.19: the top-bar / taskbar-left display pages are independent.
    setting_label(
        hwnd,
        page,
        settings_layout::UI_TIP_HINT,
        "状态栏字体与显示项请到「顶部显示」「任务栏显示」页设置。",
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
    // v2.10.19: 2-character short name shown by the taskbar-left bar.
    let short_title = settings_state()
        .config
        .fence_short_title_for(block, current_sub);
    setting_label(
        hwnd,
        page,
        settings_layout::SHORT_TITLE_SECTION,
        "任务栏短名",
    );
    setting_label(
        hwnd,
        page,
        settings_layout::SHORT_TITLE_LABEL,
        "短名（2字，任务栏大按键显示）",
    );
    setting_edit(hwnd, page, settings_layout::SHORT_TITLE_EDIT, &short_title);
    setting_button(hwnd, page, settings_layout::SHORT_TITLE_SAVE, "保存短名");
    setting_label(
        hwnd,
        page,
        settings_layout::SHORT_TITLE_HINT,
        "留空则自动取分区名称前 2 个字；保存后任务栏立即生效。",
    );
}

const CLASS_PILL_BOARD: &str = "LaiDeskLaPillBoardV21023";
/// #3A7AFE accent (COLORREF `0x00BBGGRR`) used for enabled pills / insertion line.
const BOARD_ACCENT_COLORREF: u32 = 0x00FE_7A3A;
const BOARD_WHITE: u32 = 0x00FF_FFFF;
/// Darker blue behind an off `[°C]` chip on an enabled pill.
const BOARD_CHIP_OFF_BLUE: u32 = 0x00C8_581C;
const BOARD_TRACK_DARK: u32 = 0x002A_2A2A;
const BOARD_TRACK_LIGHT: u32 = 0x00E4_E4E4;

struct PillPress {
    key: String,
    on_temp: bool,
    start_x: i32,
    start_y: i32,
    dragging: bool,
}

#[derive(Default)]
struct PillBoardUiState {
    press: Option<PillPress>,
    drop_preview: Option<(usize, usize)>,
    /// v2.10.24: pointer position (DIP) while dragging — paints the ghost capsule.
    pointer: Option<(i32, i32)>,
}

static PILL_BOARD_UI: OnceLock<Mutex<PillBoardUiState>> = OnceLock::new();

fn pill_board_ui() -> &'static Mutex<PillBoardUiState> {
    PILL_BOARD_UI.get_or_init(|| Mutex::new(PillBoardUiState::default()))
}

fn board_px_to_dip(px: i32, dpi: u32) -> i32 {
    ((px as i64) * 96 / dpi.max(1) as i64) as i32
}

/// v2.10.23: reads the live config into the pure pill-board model. Paint and
/// hit-testing call this same function, so capsules and hit rectangles match.
unsafe fn pill_board_layout_for(hwnd: HWND) -> (laideskla::pill_board::PillBoardLayout, u32) {
    let dpi = settings_dpi(hwnd);
    let mut rc: RECT = zeroed();
    GetClientRect(hwnd, &mut rc);
    let width_dip = board_px_to_dip(rc.right - rc.left, dpi).max(120);
    let config = settings_state().config.clone();
    let split = config.taskbar_left_split();
    let specs = laideskla::pill_board::build_board_specs(&config, split);
    let body = settings_body_font();
    let layout = laideskla::pill_board::layout_pill_board_at(&specs, split, width_dip, body);
    (layout, dpi)
}

/// v2.10.23: paints the settings monitor pill board: rounded capsules (blue =
/// enabled, grey = disabled), inner `[°C]` chips for CPU/GPU/disk, the 上行 /
/// 下行 lanes in layout B, and the insertion line while dragging.
unsafe fn paint_pill_board(hwnd: HWND) {
    let mut paint: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(hwnd, &mut paint);
    let mut rc: RECT = zeroed();
    GetClientRect(hwnd, &mut rc);
    fill(dc, rc, pal().bar_bg);
    SetBkMode(dc, TRANSPARENT as i32);
    let (layout, dpi) = pill_board_layout_for(hwnd);
    let body = settings_body_font();
    let (pressed_key, dragging_key, drop_preview, pointer) = {
        let ui = settings_lock(pill_board_ui());
        (
            ui.press.as_ref().map(|press| press.key.clone()),
            ui.press
                .as_ref()
                .filter(|press| press.dragging)
                .map(|press| press.key.clone()),
            ui.drop_preview,
            ui.pointer,
        )
    };
    let thick = scale(1, dpi).max(1);
    let track = if theme::is_dark() {
        BOARD_TRACK_DARK
    } else {
        BOARD_TRACK_LIGHT
    };
    for lane in &layout.lanes {
        let lane_rect = dip_rect(lane.rect.x, lane.rect.y, lane.rect.w, lane.rect.h, dpi);
        draw_settings_pill(
            dc,
            lane_rect,
            track,
            pal().field_border,
            scale(12, dpi),
            thick,
        );
        if !lane.label.is_empty() {
            let label_rect = dip_rect(
                lane.rect.x + pill_board::LANE_PAD_DIP,
                lane.rect.y,
                pill_board::LANE_LABEL_W_DIP - 4,
                lane.rect.h,
                dpi,
            );
            text(
                dc,
                label_rect,
                &lane.label,
                pal().text_muted,
                dpi,
                body,
                FONT_SEMIBOLD,
                DT_LEFT,
            );
        }
    }
    let radius = scale(pill_board::PILL_HEIGHT_DIP / 2, dpi);
    for pill in &layout.pills {
        let pill_rect = dip_rect(pill.rect.x, pill.rect.y, pill.rect.w, pill.rect.h, dpi);
        let dragging = dragging_key.as_deref() == Some(pill.key.as_str());
        let pressed = pressed_key.as_deref() == Some(pill.key.as_str());
        let (fill_color, border_color, label_color) = if pill.enabled {
            (
                BOARD_ACCENT_COLORREF,
                if dragging {
                    BOARD_WHITE
                } else {
                    BOARD_ACCENT_COLORREF
                },
                BOARD_WHITE,
            )
        } else {
            (
                pal().field_bg,
                if dragging {
                    BOARD_ACCENT_COLORREF
                } else {
                    pal().field_border
                },
                pal().text_muted,
            )
        };
        let fill_color = if pressed && !dragging && pill.enabled {
            0x00E0_6E30
        } else {
            fill_color
        };
        draw_settings_pill(dc, pill_rect, fill_color, border_color, radius, thick);
        if let Some(temp) = pill.temp_rect {
            let temp_rect = dip_rect(temp.x, temp.y, temp.w, temp.h, dpi);
            let (chip_fill, chip_border, chip_text) = if pill.enabled {
                if pill.temp_enabled {
                    (BOARD_WHITE, BOARD_WHITE, BOARD_ACCENT_COLORREF)
                } else {
                    (BOARD_CHIP_OFF_BLUE, BOARD_CHIP_OFF_BLUE, 0x00D0_D8E8)
                }
            } else if pill.temp_enabled {
                (BOARD_ACCENT_COLORREF, BOARD_ACCENT_COLORREF, BOARD_WHITE)
            } else {
                (pal().field_bg, pal().field_border, pal().text_muted)
            };
            draw_settings_pill(dc, temp_rect, chip_fill, chip_border, scale(11, dpi), thick);
            text(
                dc,
                temp_rect,
                "°C",
                chip_text,
                dpi,
                (body - 1).max(10),
                FONT_SEMIBOLD,
                DT_CENTER,
            );
        }
        let text_left = pill.rect.x + pill_board::PILL_PAD_X_DIP;
        let text_right = pill
            .temp_rect
            .map(|temp| temp.x - 2)
            .unwrap_or(pill.rect.right() - 4);
        let label_rect = dip_rect(
            text_left,
            pill.rect.y,
            (text_right - text_left).max(1),
            pill.rect.h,
            dpi,
        );
        text(
            dc,
            label_rect,
            &pill.label,
            label_color,
            dpi,
            body,
            FONT_SEMIBOLD,
            DT_LEFT,
        );
    }
    if let Some((lane, index)) = drop_preview {
        // Highlight the target lane so crossing between 独立 / 上行 / 下行 is obvious.
        if let Some(lane_box) = layout.lanes.iter().find(|item| item.index == lane) {
            draw_settings_outline(
                dc,
                dip_rect(
                    lane_box.rect.x,
                    lane_box.rect.y,
                    lane_box.rect.w,
                    lane_box.rect.h,
                    dpi,
                ),
                BOARD_ACCENT_COLORREF,
                (thick + 1).max(2),
            );
        }
        // v2.10.24: the dragged pill itself is excluded from the insertion line.
        let lane_pills: Vec<&laideskla::pill_board::PillBox> = layout
            .pills
            .iter()
            .filter(|pill| pill.lane == lane && Some(pill.key.as_str()) != dragging_key.as_deref())
            .collect();
        let x = if index < lane_pills.len() {
            lane_pills[index].rect.x - pill_board::PILL_GAP_DIP / 2
        } else if let Some(last) = lane_pills.last() {
            last.rect.right() + pill_board::PILL_GAP_DIP / 2
        } else {
            pill_board::LANE_PAD_DIP + pill_board::LANE_LABEL_W_DIP
        };
        let lane_rect = layout
            .lanes
            .iter()
            .find(|item| item.index == lane)
            .map(|item| item.rect)
            .unwrap_or(laideskla::pill_board::PillRect::new(
                0,
                0,
                layout.width,
                layout.height,
            ));
        let line_rect = dip_rect(x - 1, lane_rect.y + 4, 3, (lane_rect.h - 8).max(4), dpi);
        fill(dc, line_rect, BOARD_ACCENT_COLORREF);
    }
    // v2.10.24: ghost capsule following the pointer while dragging.
    if let (Some(key), Some((px, py))) = (dragging_key.as_deref(), pointer) {
        if let Some(pill) = layout.pills.iter().find(|pill| pill.key == key) {
            let ghost_w = pill.rect.w;
            let ghost_h = pill.rect.h;
            let gx = (px - ghost_w / 2).clamp(0, (layout.width - ghost_w).max(0));
            let gy = (py - ghost_h / 2).clamp(0, (layout.height - ghost_h).max(0));
            let ghost_rect = dip_rect(gx, gy, ghost_w, ghost_h, dpi);
            draw_settings_pill(
                dc,
                ghost_rect,
                pal().bar_bg,
                BOARD_ACCENT_COLORREF,
                radius,
                (thick + 1).max(2),
            );
            let label_rect = dip_rect(
                gx + pill_board::PILL_PAD_X_DIP,
                gy,
                ghost_w - 2 * pill_board::PILL_PAD_X_DIP,
                ghost_h,
                dpi,
            );
            text(
                dc,
                label_rect,
                &pill.label,
                pal().text_main,
                dpi,
                body,
                FONT_SEMIBOLD,
                DT_CENTER,
            );
        }
    }
    EndPaint(hwnd, &paint);
}

/// v2.10.23: persists a pill-board edit (toggle / temp toggle / drop), applies
/// it to the live taskbar-left bar immediately and repaints the board.
unsafe fn commit_pill_board_document(hwnd: HWND, updated: ConfigDocument, log_message: &str) {
    let saved = updated.save();
    if let Err(error) = &saved {
        log_error(&format!("pill-board save failed: {error}"));
    }
    settings_state().config = updated;
    log_error(log_message);
    refresh_taskbar_left_layout();
    invalidate_topbar();
    if !hwnd.is_null() {
        InvalidateRect(hwnd, null(), 1);
    }
}

unsafe fn pill_board_handle_release(hwnd: HWND, x_px: i32, y_px: i32) {
    let (layout, dpi) = pill_board_layout_for(hwnd);
    let dip_x = board_px_to_dip(x_px, dpi);
    let dip_y = board_px_to_dip(y_px, dpi);
    let press = settings_lock(pill_board_ui()).press.take();
    {
        let mut ui = settings_lock(pill_board_ui());
        ui.drop_preview = None;
        ui.pointer = None;
    }
    let Some(press) = press else {
        return;
    };
    let config = settings_state().config.clone();
    if press.on_temp {
        // Temp chip click: only toggle when released on a `[°C]` chip of the same pill.
        let same_chip = match layout.hit(dip_x, dip_y) {
            Some(laideskla::pill_board::PillHit::Temp(index)) => {
                layout.pills[index].key == press.key
            }
            _ => false,
        };
        if same_chip {
            if let Some(pill) = layout.pills.iter().find(|pill| pill.key == press.key) {
                if let Some(temp_key) = pill.temp_key {
                    let updated = laideskla::pill_board::apply_temp_toggle(&config, temp_key);
                    let on = updated.taskbar_left_item(temp_key);
                    commit_pill_board_document(
                        hwnd,
                        updated,
                        &format!("pill-board temp {temp_key} -> {on}"),
                    );
                }
            }
        }
        return;
    }
    if press.dragging {
        let dragged = layout.pills.iter().position(|pill| pill.key == press.key);
        let Some(dragged) = dragged else {
            return;
        };
        let (lane, index) = layout.drop_target(dragged, dip_x, dip_y);
        let split = config.taskbar_left_split();
        let updated =
            laideskla::pill_board::apply_pill_drop(&config, split, &press.key, lane, index);
        if updated.as_value() != config.as_value() {
            commit_pill_board_document(
                hwnd,
                updated,
                &format!(
                    "pill-board drop key={} lane={lane} index={index}",
                    press.key
                ),
            );
        }
        return;
    }
    // Plain click on the capsule body toggles the item on/off.
    let updated = laideskla::pill_board::apply_pill_toggle(&config, &press.key);
    let on = updated.taskbar_left_item(&press.key);
    commit_pill_board_document(
        hwnd,
        updated,
        &format!("pill-board toggle {} -> {on}", press.key),
    );
}

unsafe fn pill_board_proc_inner(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let x_px = (lp as u32 & 0xffff) as i16 as i32;
    let y_px = ((lp as u32 >> 16) & 0xffff) as i16 as i32;
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint_pill_board(hwnd);
            0
        }
        WM_LBUTTONDOWN => {
            let _ = wp;
            SetFocus(hwnd);
            let (layout, dpi) = pill_board_layout_for(hwnd);
            let dip_x = board_px_to_dip(x_px, dpi);
            let dip_y = board_px_to_dip(y_px, dpi);
            let hit = layout.hit(dip_x, dip_y);
            let mut ui = settings_lock(pill_board_ui());
            ui.drop_preview = None;
            ui.pointer = None;
            ui.press = match hit {
                Some(laideskla::pill_board::PillHit::Body(index)) => Some(PillPress {
                    key: layout.pills[index].key.clone(),
                    on_temp: false,
                    start_x: dip_x,
                    start_y: dip_y,
                    dragging: false,
                }),
                Some(laideskla::pill_board::PillHit::Temp(index)) => Some(PillPress {
                    key: layout.pills[index].key.clone(),
                    on_temp: true,
                    start_x: dip_x,
                    start_y: dip_y,
                    dragging: false,
                }),
                None => None,
            };
            if ui.press.is_some() {
                SetCapture(hwnd);
            }
            drop(ui);
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_MOUSEMOVE => {
            let (layout, dpi) = pill_board_layout_for(hwnd);
            let dip_x = board_px_to_dip(x_px, dpi);
            let dip_y = board_px_to_dip(y_px, dpi);
            let mut changed = false;
            let mut ui = settings_lock(pill_board_ui());
            let (dragging_now, press_key) = {
                if let Some(press) = ui.press.as_mut() {
                    if !press.on_temp
                        && !press.dragging
                        && ((dip_x - press.start_x).abs() >= 4
                            || (dip_y - press.start_y).abs() >= 4)
                    {
                        press.dragging = true;
                        changed = true;
                    }
                    (press.dragging, Some(press.key.clone()))
                } else {
                    (false, None)
                }
            };
            if dragging_now {
                if ui.pointer != Some((dip_x, dip_y)) {
                    ui.pointer = Some((dip_x, dip_y));
                    changed = true;
                }
                if let Some(key) = press_key {
                    if let Some(dragged) = layout.pills.iter().position(|p| p.key == key) {
                        let target = layout.drop_target(dragged, dip_x, dip_y);
                        if ui.drop_preview != Some(target) {
                            ui.drop_preview = Some(target);
                            changed = true;
                        }
                    }
                }
            }
            drop(ui);
            if changed {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_LBUTTONUP => {
            // Read the press state first: ReleaseCapture sends WM_CAPTURECHANGED
            // synchronously, which clears a still-pending press.
            pill_board_handle_release(hwnd, x_px, y_px);
            if GetCapture() == hwnd {
                ReleaseCapture();
            }
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_CAPTURECHANGED => {
            let mut ui = settings_lock(pill_board_ui());
            if ui.press.is_some() || ui.drop_preview.is_some() || ui.pointer.is_some() {
                ui.press = None;
                ui.drop_preview = None;
                ui.pointer = None;
                drop(ui);
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_DESTROY => {
            let mut ui = settings_lock(pill_board_ui());
            ui.press = None;
            ui.drop_preview = None;
            ui.pointer = None;
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe extern "system" fn pill_board_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        pill_board_proc_inner(hwnd, msg, wp, lp)
    })) {
        Ok(result) => result,
        Err(payload) => {
            log_error(&format!(
                "pill-board: panic while handling message 0x{msg:04x}: {}",
                panic_payload_text(payload.as_ref())
            ));
            0
        }
    }
}

/// v2.10.23: creates the native pill board child window on the 「任务栏显示」 page.
unsafe fn setting_pill_board(hwnd: HWND, page: usize) {
    let Some(rect) = setting_slot_rect(page, settings_layout::TASKBAR_PILL_BOARD) else {
        return;
    };
    let instance = GetModuleHandleW(null());
    let _ = register_class(instance, CLASS_PILL_BOARD, Some(pill_board_proc));
    let body = settings_body_font();
    create_setting_control(
        hwnd,
        CLASS_PILL_BOARD,
        "",
        settings_layout::TASKBAR_PILL_BOARD,
        rect,
        0,
        body,
        FONT_NORMAL,
    );
}

unsafe fn build_taskbar_page(hwnd: HWND) {
    let page = SETTINGS_PAGE_TASKBAR;
    build_page_header(
        hwnd,
        page,
        "任务栏显示",
        "仅影响嵌入任务栏左侧的状态栏；布局与监控项修改立即生效并写入配置。",
    );
    let config = settings_state().config.clone();
    // ── ① 布局与分区名 ────────────────────────────────────────────────────
    setting_section(
        hwnd,
        page,
        settings_layout::TASKBAR_SECTION_LAYOUT,
        "布局与分区名",
    );
    setting_label(
        hwnd,
        page,
        settings_layout::TASKBAR_LAYOUT_LABEL,
        "任务栏布局",
    );
    // v2.10.25: 任务栏布局 2-segment capsule (上下两行 | 左右分区).
    setting_segment_pill(
        hwnd,
        page,
        &settings_layout::TASKBAR_LAYOUT_SEG_IDS,
        &["上下两行", "左右分区"],
    );
    setting_label(
        hwnd,
        page,
        settings_layout::TASKBAR_NAME_LABEL,
        "分区名显示",
    );
    // v2.10.25: 分区名 2-segment capsule (全称 | 2字).
    setting_segment_pill(
        hwnd,
        page,
        &settings_layout::TASKBAR_NAME_SEG_IDS,
        &["全称", "2字"],
    );
    setting_check(
        hwnd,
        page,
        settings_layout::TASKBAR_ZONES_CHECK,
        "显示分区名",
        config.taskbar_left_item("zones"),
    );
    // v2.10.24 / v2.10.25: 时间格式 got its own row for a 4-segment capsule
    // (24 小时制 | +秒 | 12 小时制 | +秒).
    setting_label(
        hwnd,
        page,
        settings_layout::TASKBAR_TIME_FORMAT_LABEL,
        "时间格式",
    );
    setting_segment_pill(
        hwnd,
        page,
        &settings_layout::TASKBAR_TIME_FORMAT_SEG_IDS,
        &["24 小时制", "24 小时制+秒", "12 小时制", "12 小时制+秒"],
    );
    // v2.10.26: 分区行数 (单行 | 两行). v2.10.33: the 自制时钟 switch and its
    // layout board were removed together with the self-drawn taskbar clock.
    setting_label(
        hwnd,
        page,
        settings_layout::TASKBAR_ZONE_ROWS_LABEL,
        "分区行数",
    );
    setting_segment_pill(
        hwnd,
        page,
        &settings_layout::TASKBAR_ZONE_ROWS_SEG_IDS,
        &["单行", "两行"],
    );
    // v2.10.26: 徽章大小 (紧凑 | 标准 | 偏大 | 超大).
    setting_label(
        hwnd,
        page,
        settings_layout::TASKBAR_BADGE_SCALE_LABEL,
        "徽章大小",
    );
    setting_segment_pill(
        hwnd,
        page,
        &settings_layout::TASKBAR_BADGE_SCALE_SEG_IDS,
        &["紧凑", "标准", "偏大", "超大"],
    );
    setting_label(
        hwnd,
        page,
        settings_layout::TASKBAR_LAYOUT_HINT,
        "默认左监控 + 右分区（旧配置保留原值）；两行＝上 2/3、下 4/5。",
    );
    // ── ② 监控项排序与开关（胶囊拖放区） ──────────────────────────────────
    setting_section(
        hwnd,
        page,
        settings_layout::TASKBAR_SECTION_BOARD,
        "监控项排序与开关",
    );
    setting_label(
        hwnd,
        page,
        settings_layout::TASKBAR_PILL_HINT,
        "点击切换显示，拖动排序；布局 B 把版本号拖入上行/下行即内嵌；[°C] 切温度。",
    );
    setting_pill_board(hwnd, page);
    // ── ③ 三段字体大小 ────────────────────────────────────────────────────
    setting_section(
        hwnd,
        page,
        settings_layout::TASKBAR_SECTION_FONTS,
        "三段字体大小",
    );
    setting_label(
        hwnd,
        page,
        settings_layout::TASKBAR_VERSION_FONT_LABEL,
        "版本号字号",
    );
    if let Some(combo) = setting_combo(hwnd, page, settings_layout::TASKBAR_VERSION_FONT_COMBO) {
        for (_, label) in laideskla::config::TASKBAR_SEGMENT_FONT_OPTIONS {
            SendMessageW(combo, CB_ADDSTRING, 0, wide(label).as_ptr() as LPARAM);
        }
        let current = config.taskbar_version_font_size();
        let selected = laideskla::config::TASKBAR_SEGMENT_FONT_OPTIONS
            .iter()
            .position(|(value, _)| *value == current)
            .unwrap_or(0);
        SendMessageW(combo, CB_SETCURSEL, selected as usize, 0);
    }
    setting_label(
        hwnd,
        page,
        settings_layout::TASKBAR_MONITOR_FONT_LABEL,
        "监控字号",
    );
    if let Some(combo) = setting_combo(hwnd, page, settings_layout::TASKBAR_MONITOR_FONT_COMBO) {
        for (_, label) in laideskla::config::TASKBAR_SEGMENT_FONT_OPTIONS {
            SendMessageW(combo, CB_ADDSTRING, 0, wide(label).as_ptr() as LPARAM);
        }
        let current = config.taskbar_monitor_font_size();
        let selected = laideskla::config::TASKBAR_SEGMENT_FONT_OPTIONS
            .iter()
            .position(|(value, _)| *value == current)
            .unwrap_or(0);
        SendMessageW(combo, CB_SETCURSEL, selected as usize, 0);
    }
    setting_label(
        hwnd,
        page,
        settings_layout::TASKBAR_ZONE_FONT_LABEL,
        "分区字号",
    );
    if let Some(combo) = setting_combo(hwnd, page, settings_layout::TASKBAR_ZONE_FONT_COMBO) {
        for (_, label) in laideskla::config::TASKBAR_SEGMENT_FONT_OPTIONS {
            SendMessageW(combo, CB_ADDSTRING, 0, wide(label).as_ptr() as LPARAM);
        }
        let current = config.taskbar_zone_font_size();
        let selected = laideskla::config::TASKBAR_SEGMENT_FONT_OPTIONS
            .iter()
            .position(|(value, _)| *value == current)
            .unwrap_or(0);
        SendMessageW(combo, CB_SETCURSEL, selected as usize, 0);
    }
    setting_label(
        hwnd,
        page,
        settings_layout::TASKBAR_FONT_HINT,
        "自动填满按字形实际高度贴合行高；其余档位按 DIP 显示，改动立即生效。",
    );
}

unsafe fn build_topbar_page(hwnd: HWND) {
    let page = SETTINGS_PAGE_TOPBAR;
    build_page_header(
        hwnd,
        page,
        "顶部显示",
        "顶部状态栏的文字大小、时钟与监控项目；采样周期会安全重启监控线程。",
    );
    let value = settings_state().config.clone();
    setting_section(hwnd, page, 2080, "状态栏字体");
    setting_label(hwnd, page, 2090, "状态栏字体大小（10–16 DIP）");
    if let Some(combo) = setting_combo(hwnd, page, 2091) {
        for size in TOPBAR_FONT_MIN..=TOPBAR_FONT_MAX {
            let label = format!("{size} DIP");
            SendMessageW(combo, CB_ADDSTRING, 0, wide(&label).as_ptr() as LPARAM);
        }
        let selected = (value.topbar_font_size() - TOPBAR_FONT_MIN)
            .clamp(0, TOPBAR_FONT_MAX - TOPBAR_FONT_MIN);
        SendMessageW(combo, CB_SETCURSEL, selected as usize, 0);
    }
    setting_label(
        hwnd,
        page,
        2094,
        "控制顶部状态栏标题、分区按钮、监控、版本号与时钟的文字大小。",
    );
    // v2.10.20: 状态栏位置 moved to the 「界面」 page (segmented pill).
    setting_section(hwnd, page, 2081, "时钟");
    setting_check(hwnd, page, 2030, "显示时钟", value.clock_visible());
    // v2.10.25: 12/24 小时制 is a 2-segment capsule (12 小时制 | 24 小时制).
    setting_segment_pill(
        hwnd,
        page,
        &settings_layout::CLOCK_FORMAT_SEG_IDS,
        &["12 小时制", "24 小时制"],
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
    setting_section(hwnd, page, 2082, "监控项目");
    // v2.10.22: one unified label style selector (英文 / 中文 / 单字极简) shared
    // by the top bar and the taskbar-left monitor line; replaces the four
    // per-item EN|ZH capsules so the two pages can never disagree.
    setting_label(
        hwnd,
        page,
        settings_layout::MONITOR_LABEL_STYLE_LABEL,
        "监控标签风格",
    );
    // v2.10.25: 监控标签风格 3-segment capsule (英文 | 中文 | 单字).
    setting_segment_pill(
        hwnd,
        page,
        &settings_layout::MONITOR_LABEL_STYLE_SEG_IDS,
        &["英文", "中文", "单字"],
    );
    setting_label(
        hwnd,
        page,
        settings_layout::MONITOR_LABEL_STYLE_HINT,
        "顶部与任务栏共用",
    );
    let items = value.monitor_items();
    let checked = |key: &str| items.get(key).copied().unwrap_or(true);
    // Network row: master switch plus independent upload/download aligned
    // with the shared check columns x=404 / x=504 (v2.10.21).
    setting_check(hwnd, page, 2036, "网速总开关", checked("network"));
    setting_check(hwnd, page, 2044, "上行", checked("networkUpload"));
    setting_check(hwnd, page, 2045, "下行", checked("networkDownload"));
    // Unified rows in top-bar order: CPU → 内存 → 硬盘 → GPU.
    // Each row: 224 label | 404 占用 | 504 温度 | 604 设备选择.
    setting_label(hwnd, page, 2048, "CPU");
    setting_check(hwnd, page, 2037, "占用", checked("cpu"));
    setting_check(hwnd, page, 2041, "温度", checked("cpuTemperature"));
    setting_label(hwnd, page, settings_layout::MEM_LABEL, "内存");
    setting_check(hwnd, page, 2038, "占用", checked("memory"));
    setting_label(hwnd, page, 2049, "硬盘");
    setting_check(hwnd, page, 2039, "占用", checked("disk"));
    setting_check(hwnd, page, 2046, "温度", checked("diskTemperature"));
    setting_label(hwnd, page, 2083, "GPU");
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

/// v2.10.16: 右键菜单 page — checkboxes for every configurable item of the
/// shared right-click menu (tray icon + top-bar「来桌面啦」label). Changes are
/// persisted immediately and the next right-click uses the new layout;
/// 「设置」 and 「退出」 are locked on so the user can never be locked out.
unsafe fn build_menu_page(hwnd: HWND) {
    let page = SETTINGS_PAGE_MENU;
    build_page_header(
        hwnd,
        page,
        "右键菜单",
        "勾选托盘图标与顶栏「来桌面啦」右键菜单中要显示的项；修改立即保存，下次右键生效。",
    );
    setting_section(hwnd, page, 2080, "托盘 / 顶栏菜单");
    setting_label(
        hwnd,
        page,
        settings_layout::MENU_HINT_TOP,
        "默认精简常用项；设置、退出始终显示，防止锁死。",
    );
    let visible = settings_state().config.context_menu_items();
    for (key, id) in settings_layout::MENU_CHECK_IDS {
        let Some(item) = laideskla::config::context_menu_item(key) else {
            continue;
        };
        let checked = visible.get(key).copied().unwrap_or(item.default_visible);
        let label = if item.always_visible {
            format!("{}（始终显示）", item.label)
        } else {
            format!("{}（{}）", item.label, item.group)
        };
        setting_check(hwnd, page, id, &label, checked);
    }
    setting_label(
        hwnd,
        page,
        settings_layout::MENU_HINT_BOTTOM,
        "工具类项默认隐藏（崩溃后恢复、复查、修复图标、关于），可在此勾选开启。",
    );
    // v2.10.17 §5: second group — partition-file right-click menu, completely
    // separate from the tray/top-bar group above.
    setting_section(
        hwnd,
        page,
        settings_layout::SHELL_MENU_SECTION,
        "分区文件右键菜单（与托盘菜单分开）",
    );
    setting_label(
        hwnd,
        page,
        settings_layout::SHELL_MENU_HINT,
        "「打开」「属性」始终显示；首次在分区内右键后同步真机完整项清单。",
    );
    let config = settings_state().config.clone();
    let shell_items = laideskla::native_zone::shell_menu::settings_items();
    {
        let mut sig = MENU_PAGE_SIGNATURE.lock().unwrap();
        *sig = shell_items
            .iter()
            .map(|(label, _, _)| label.clone())
            .collect::<Vec<_>>()
            .join("\u{1}");
    }
    for (index, id) in settings_layout::SHELL_MENU_CHECK_IDS.iter().enumerate() {
        let Some((label, default_checked, locked)) = shell_items.get(index) else {
            // Keep the slot populated (hidden) so the page always owns all 24
            // controls; items appear once the first right-click syncs them.
            setting_check(hwnd, page, *id, "", false);
            let control = GetDlgItem(hwnd, *id as i32);
            if !control.is_null() {
                ShowWindow(control, SW_HIDE);
            }
            continue;
        };
        let checked = config.shell_context_menu_visible(label) || *locked;
        let text = if *locked {
            format!("{label}（始终显示）")
        } else {
            label.clone()
        };
        let _ = default_checked;
        setting_check(hwnd, page, *id, &text, checked);
    }
}

/// v2.10.17: cache of the shell-menu item labels shown on the 右键菜单 page;
/// the settings timer rebuilds the page when a first right-click in a zone
/// discovers new real-machine menu items.
static MENU_PAGE_SIGNATURE: Mutex<String> = Mutex::new(String::new());
const SETTINGS_MENU_TIMER: usize = 0x5101;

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
    // v2.10.17 §5: keep the live Shell-menu filter in sync with the config.
    laideskla::native_zone::shell_menu::load_overrides(
        settings_state().config.shell_context_menu_overrides(),
    );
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

/// v2.10.25: applies a click on one segment of a rounded capsule pill group:
/// saves the chosen option immediately (same effect as the old dropdown) and
/// repaints every segment of that pill. Errors are shown in the usual settings
/// message box.
unsafe fn apply_settings_segment_pill(hwnd: HWND, id: usize) {
    let Some(group) = settings_layout::segment_pill_of(id) else {
        return;
    };
    let index = group.iter().position(|control| *control == id).unwrap_or(0);
    let first = group[0];
    if first == settings_layout::ZONE_POSITION_SEGMENT {
        let code = if index == 1 {
            laideskla::config::TOPBAR_POSITION_TASKBAR_LEFT
        } else {
            laideskla::config::TOPBAR_POSITION_TOP
        };
        let (config_before, show_before, registered_before, bar) = {
            let s = settings_state();
            (
                s.config.top_bar_position(),
                s.config.show_topbar(),
                s.appbar_registered,
                s.bar_hwnd,
            )
        };
        let already_saved = config_before == code;
        // v2.10.29: click-entry log — the 12:46 real-device log had ZERO
        // `bar-pos-switch` rows because the click never got past the old
        // same-value guard; this line proves which half was clicked.
        BAR_POS_CLICK_COUNT.fetch_add(1, Ordering::Relaxed);
        log_error(&format!(
            "bar-pos-click id={id} side={} code={code} saved_before={config_before} show_bar_before={} appbar_registered={} bar=0x{:x}",
            if index == 1 { "right" } else { "left" },
            u8::from(show_before),
            u8::from(registered_before),
            bar as usize
        ));
        // v2.10.29: picking a status-bar position always makes the bar visible
        // there. With `showTopBar=false` (the real-device state: bar hidden)
        // a position click used to persist nothing visible: `apply_top_bar_
        // position` saw show_bar=0 and only wrote fallback=show_bar=0. Now the
        // click also sets showTopBar=true so the chosen position takes effect
        // immediately (通用 → 显示状态栏 stays in sync via the config).
        let show_was_hidden = !show_before;
        if !already_saved || show_was_hidden {
            let result = update_config(|document| {
                document.set_top_bar_position(code);
                if show_was_hidden {
                    document.set_show_topbar(true);
                }
            });
            if let Err(error) = result {
                settings_error(hwnd, "设置状态栏位置", &error);
                return;
            }
            if !already_saved {
                log_error(&format!("settings: topBarPosition -> {code}"));
            }
            if show_was_hidden {
                log_error("settings: showTopBar -> true (shown by position click)");
            }
        }
        // v2.10.29: always apply, even when the saved value already equals the
        // clicked segment. The v2.10.28 guard (`config != code`) made the click
        // a silent no-op whenever the persisted config and the bar's actual
        // mode had drifted apart (startup/fallback/failed apply), so clicking
        // the target segment logged nothing and moved nothing.
        if bar.is_null() || IsWindow(bar) == 0 {
            log_error("settings: status-bar window not available; position saved only");
        } else if let Err(error) = apply_top_bar_position(bar) {
            settings_error(hwnd, "应用状态栏位置", &error);
            return;
        } else {
            log_error(&format!(
                "settings: topBarPosition applied code={code} reapply={} shown_from_hidden={}",
                u8::from(already_saved),
                u8::from(show_was_hidden)
            ));
        }
    } else if first == settings_layout::THEME_SEG_IDS[0] {
        let mode = match index {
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
        log_error(&format!("settings: themeMode -> {mode}"));
    } else if first == settings_layout::CLOCK_FORMAT_SEG_IDS[0] {
        let format = if index == 0 { "12h" } else { "24h" };
        if let Err(error) =
            update_config(|document| document.set_option_string("clockFormat", format))
        {
            settings_error(hwnd, "设置时钟格式", &error);
            return;
        }
        // 12h AM/PM widens the clock slot, so the whole right cluster and the
        // monitor band must re-layout.
        refresh_topbar_fonts();
        log_error(&format!("settings: clockFormat -> {format}"));
    } else if first == settings_layout::MONITOR_LABEL_STYLE_SEG_IDS[0] {
        let code = laideskla::config::MONITOR_LABEL_STYLE_OPTIONS
            .get(index)
            .map(|(code, _)| *code)
            .unwrap_or("en");
        if let Err(error) = update_config(|document| document.set_monitor_label_style(code)) {
            settings_error(hwnd, "设置监控标签风格", &error);
            return;
        }
        invalidate_topbar();
        refresh_taskbar_left_layout();
        log_error(&format!("settings: monitorLabelStyle -> {code}"));
    } else if first == settings_layout::TASKBAR_LAYOUT_SEG_IDS[0] {
        let code = laideskla::config::TASKBAR_LEFT_LAYOUT_OPTIONS
            .get(index)
            .map(|(code, _)| *code)
            .unwrap_or("stacked");
        if let Err(error) = update_config(|document| document.set_taskbar_left_layout(code)) {
            settings_error(hwnd, "设置任务栏布局", &error);
            return;
        }
        refresh_taskbar_left_layout();
        rebuild_settings_page(hwnd, SETTINGS_PAGE_TASKBAR);
        log_error(&format!("settings: taskbarLeftLayout -> {code}"));
    } else if first == settings_layout::TASKBAR_NAME_SEG_IDS[0] {
        let code = laideskla::config::TASKBAR_ZONE_NAME_OPTIONS
            .get(index)
            .map(|(code, _)| *code)
            .unwrap_or(laideskla::config::TASKBAR_ZONE_NAME_FULL);
        if let Err(error) = update_config(|document| document.set_taskbar_zone_name_mode(code)) {
            settings_error(hwnd, "设置分区名显示", &error);
            return;
        }
        refresh_taskbar_left_layout();
        log_error(&format!("settings: taskbarZoneNameMode -> {code}"));
    } else if first == settings_layout::TASKBAR_TIME_FORMAT_SEG_IDS[0] {
        let code = laideskla::config::TASKBAR_TIME_FORMAT_OPTIONS
            .get(index)
            .map(|(code, _)| *code)
            .unwrap_or(laideskla::config::TASKBAR_TIME_FORMAT_24H);
        // Always persist the clicked format explicitly, even when it equals
        // the current effective value derived from the top-bar clock fallback.
        if let Err(error) = update_config(|document| document.set_taskbar_time_format(code)) {
            settings_error(hwnd, "设置时间格式", &error);
            return;
        }
        refresh_taskbar_left_layout();
        log_error(&format!("settings: taskbarTimeFormat -> {code}"));
    } else if first == settings_layout::TASKBAR_ZONE_ROWS_SEG_IDS[0] {
        let rows = if index == 1 { 2 } else { 1 };
        if let Err(error) = update_config(|document| document.set_taskbar_zone_rows(rows)) {
            settings_error(hwnd, "设置分区行数", &error);
            return;
        }
        refresh_taskbar_left_layout();
        log_error(&format!("settings: taskbarZoneRows -> {rows}"));
    } else if first == settings_layout::TASKBAR_BADGE_SCALE_SEG_IDS[0] {
        let code = laideskla::config::TASKBAR_BADGE_SCALE_OPTIONS
            .get(index)
            .map(|(code, _)| *code)
            .unwrap_or(laideskla::config::TASKBAR_BADGE_SCALE_NORMAL);
        if let Err(error) = update_config(|document| document.set_taskbar_badge_scale(code)) {
            settings_error(hwnd, "设置徽章大小", &error);
            return;
        }
        refresh_taskbar_left_layout();
        log_error(&format!("settings: taskbarBadgeScale -> {code}"));
    } else {
        return;
    }
    for control_id in group {
        let control = GetDlgItem(hwnd, *control_id as i32);
        if !control.is_null() {
            InvalidateRect(control, null(), 1);
        }
    }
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
    if id == settings_layout::ZONE_ALPHA_COMBO && notify == CBN_SELCHANGE {
        let combo = GetDlgItem(hwnd, settings_layout::ZONE_ALPHA_COMBO as i32);
        let selected = SendMessageW(combo, CB_GETCURSEL, 0, 0);
        if selected >= 0 {
            let alpha = SendMessageW(combo, CB_GETITEMDATA, selected as usize, 0) as i64;
            if let Err(error) = update_config(|document| document.set_zone_alpha(alpha)) {
                settings_error(hwnd, "设置分区背景透明度", &error);
                return;
            }
            let clamped = nz::clamp_zone_alpha(alpha);
            shell_host::set_alpha(clamped);
            log_error(&format!("settings: zoneAlpha -> {clamped}"));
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
                    Some(disk) => laideskla::monitor::model::normalize_disk_drive(&disk.mount),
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
    if settings_is_segment(id) && notify == BN_CLICKED {
        // v2.10.20 / v2.10.25: every rounded capsule pill group (状态栏位置、
        // 主题模式、时钟 12/24 小时制、监控标签风格、任务栏布局、分区名、时间格式)
        // — clicking a segment saves immediately and repaints the whole pill.
        apply_settings_segment_pill(hwnd, id);
        return;
    }
    if id == settings_layout::TASKBAR_ZONES_CHECK && notify == BN_CLICKED {
        // v2.10.23: 显示分区名 switch moved into section ① 布局与分区名.
        let checked = setting_is_checked(hwnd, id);
        if let Err(error) = update_config(|document| {
            document.set_taskbar_left_item("zones", checked);
        }) {
            settings_error(hwnd, "设置分区名显示开关", &error);
            return;
        }
        refresh_taskbar_left_layout();
        log_error(&format!("settings: taskbarLeftItems.zones -> {checked}"));
        return;
    }
    // v2.10.23: three taskbar font segments (0 = automatic cap-height row fill).
    if let Some((key, setter_label)) = match id {
        settings_layout::TASKBAR_VERSION_FONT_COMBO => {
            Some(("taskbarVersionFontSize", "版本号字号"))
        }
        settings_layout::TASKBAR_MONITOR_FONT_COMBO => Some(("taskbarMonitorFontSize", "监控字号")),
        settings_layout::TASKBAR_ZONE_FONT_COMBO => Some(("taskbarZoneFontSize", "分区字号")),
        _ => None,
    } {
        if notify == CBN_SELCHANGE {
            let combo = GetDlgItem(hwnd, id as i32);
            let selected = SendMessageW(combo, CB_GETCURSEL, 0, 0);
            if selected >= 0 {
                let size = laideskla::config::TASKBAR_SEGMENT_FONT_OPTIONS
                    .get(selected as usize)
                    .map(|(value, _)| *value)
                    .unwrap_or(0);
                if let Err(error) = update_config(|document| match key {
                    "taskbarVersionFontSize" => document.set_taskbar_version_font_size(size),
                    "taskbarMonitorFontSize" => document.set_taskbar_monitor_font_size(size),
                    _ => document.set_taskbar_zone_font_size(size),
                }) {
                    settings_error(hwnd, &format!("设置{setter_label}"), &error);
                    return;
                }
                refresh_taskbar_left_layout();
                log_error(&format!("settings: {key} -> {size}"));
            }
        }
        return;
    }
    if let Some(index) = settings_layout::SHELL_MENU_CHECK_IDS
        .iter()
        .position(|control| *control == id)
    {
        if notify == BN_CLICKED {
            // v2.10.17 §5: partition-file menu item visibility (second group).
            let items = laideskla::native_zone::shell_menu::settings_items();
            let Some((label, _, locked)) = items.get(index).cloned() else {
                return;
            };
            let checked = setting_is_checked(hwnd, id);
            if locked && !checked {
                settings_set_check_state(id, true);
                let control = GetDlgItem(hwnd, id as i32);
                if !control.is_null() {
                    InvalidateRect(control, null(), 1);
                }
                log_error(&format!(
                    "settings: shellContextMenu {label} locked-always-visible"
                ));
                return;
            }
            if let Err(error) = update_config(|document| {
                document.set_shell_context_menu_visible(&label, checked);
            }) {
                settings_error(hwnd, "设置分区文件右键菜单项", &error);
                return;
            }
            log_error(&format!("settings: shellContextMenu.{label} -> {checked}"));
        }
        return;
    }
    if let Some(key) = settings_layout::menu_check_key(id) {
        if notify == BN_CLICKED {
            // v2.10.16: shared right-click-menu item visibility saved at once.
            let checked = setting_is_checked(hwnd, id);
            let item = laideskla::config::context_menu_item(key);
            let locked = item.is_some_and(|item| item.always_visible);
            if locked {
                // Locked items stay checked; tell the user why nothing changed.
                settings_set_check_state(id, true);
                let control = GetDlgItem(hwnd, id as i32);
                if !control.is_null() {
                    InvalidateRect(control, null(), 1);
                }
                log_error(&format!(
                    "settings: contextMenu {key} locked-always-visible"
                ));
                return;
            }
            if let Err(error) = update_config(|document| {
                document.set_context_menu_visible(key, checked);
            }) {
                settings_error(hwnd, "设置右键菜单项", &error);
                return;
            }
            log_error(&format!("settings: contextMenu.{key} -> {checked}"));
        }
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
        settings_layout::SHOW_SECONDS_CHECK => {
            if let Err(error) =
                update_config(|document| document.set_show_seconds(setting_is_checked(hwnd, id)))
            {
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
    if !bar.is_null() && IsWindow(bar) != 0 {
        InvalidateRect(bar, null(), 0);
    }
    // v2.10.35: taskbar-left embedded surface is the child panel.
    let panel = taskbar_panel_alive();
    if !panel.is_null() {
        InvalidateRect(panel, null(), 0);
    }
}

/// v2.10.20: re-applies the taskbar-left layout/geometry after a taskbar
/// display setting changed (width depends on the configured content). In
/// classic top-bar mode it only repaints.
unsafe fn refresh_taskbar_left_layout() {
    if let Ok(mut cache) = LAST_TASKBAR_PLAN.lock() {
        *cache = None;
    }
    let bar = settings_state().bar_hwnd;
    if bar.is_null() || IsWindow(bar) == 0 {
        return;
    }
    let taskbar_left = settings_state().config.top_bar_on_taskbar_left();
    if taskbar_left {
        if let Err(error) = apply_top_bar_position(bar) {
            log_error(&format!("settings: taskbar-left relayout failed: {error}"));
        }
    } else {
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
        laideskla::native_zone::shell_menu::load_overrides(s.config.shell_context_menu_overrides());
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
    let native_sync = replacements.clone();
    unsafe {
        for (block, old, fence) in &native_sync {
            if old.path != fence.path || old.sub != fence.sub {
                if let Err(error) = shell_host::switch_folder_migrating(
                    *block,
                    &fence.path,
                    fence.locked,
                    &old.path,
                ) {
                    log_error(&format!("native zone config reload block {block}: {error}"));
                }
            } else {
                shell_host::set_locked(*block, fence.locked);
            }
            attach_native_view(*block);
        }
        // v2.10.0: an imported/restored config may change zoneAlpha.
        shell_host::set_alpha(settings_state().config.zone_alpha());
    }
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
        if !bar.is_null() {
            let _ = apply_top_bar_position(bar);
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
                if !hidden {
                    attach_native_view(block);
                }
                show_box_window(window, !hidden);
                sync_box_tooltips(block);
                InvalidateRect(window, null(), 0);
            }
        }
        if !bar.is_null() {
            let mut s = settings_state();
            s.layout = DesktopLayout::primary(
                width,
                if show_topbar && !s.config.top_bar_on_taskbar_left() {
                    height
                } else {
                    0
                },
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
    document.set_fence_custom_folder(block, sub, false);
    document.save().map_err(|error| error.to_string())?;
    // v2.10.0: save the old folder's positions, rebuild the native Shell view
    // for the new folder and restore its saved positions (locked blocks were
    // already refused above).
    if let Err(error) = unsafe { shell_host::switch_folder(block, &part.path, locked) } {
        return Err(error);
    }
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
    unsafe { shell_host::set_locked(block, locked) };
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
    if !hidden {
        unsafe { attach_native_view(block) };
    }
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
    let old_path_for_switch = old.path.clone();
    let locked_for_switch = old.locked;
    let target_for_switch = target.clone();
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
        // v2.10.0: the folder was renamed — rebuild the native view on the
        // new path, migrating its saved icon positions to the new folder key.
        if let Err(error) = shell_host::switch_folder_migrating(
            block,
            &target_for_switch,
            locked_for_switch,
            &old_path_for_switch,
        ) {
            log_error(&format!("native zone rename block {block}: {error}"));
        }
        attach_native_view(block);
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
    let native_sync = replacements.clone();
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
        document.set_fence_custom_folder(*block, part.id.sub, false);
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
        for (block, old, part) in &native_sync {
            if old.path != part.path {
                if let Err(error) =
                    shell_host::switch_folder_migrating(*block, &part.path, old.locked, &old.path)
                {
                    log_error(&format!("native zone root change block {block}: {error}"));
                }
            }
            attach_native_view(*block);
        }
        for (block, window, hidden) in windows {
            if !window.is_null() {
                show_box_window(window, !hidden);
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
                cpu_popup_hwnd: null_mut(),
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

    /// v2.10.11: the status-bar work-partition button must show only the
    /// sub-partition title (plus 🔒 when locked) — never a trailing `+N`
    /// overflow suffix (v2.10.0 appended it; it showed as stray text after
    /// 「工作分区」).
    #[test]
    fn topbar_partition_label_has_no_trailing_overflow_text() {
        assert_eq!(topbar_partition_label("工作分区", false), "工作分区");
        assert_eq!(topbar_partition_label("工作分区", true), "工作分区 🔒");
        assert_eq!(topbar_partition_label("游戏", false), "游戏");
        let label = topbar_partition_label("工作分区", false);
        assert!(!label.contains('+'), "label={label}");
        assert_eq!(label.chars().count(), 4);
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
            // UI page combos expose the documented presets (v2.10.19: the
            // top-bar font combo 2091 moved to the 「顶部显示」 page).
            rebuild_settings_page(hwnd, laideskla::settings_layout::PAGE_UI);
            UpdateWindow(hwnd);
            pump_messages(80);
            const CB_GETCOUNT: u32 = 0x0146;
            let settings_combo = GetDlgItem(hwnd, 2093);
            assert_eq!(
                SendMessageW(settings_combo, CB_GETCOUNT, 0, 0),
                (SETTINGS_FONT_MAX - SETTINGS_FONT_MIN + 1) as isize
            );
            // v2.10.25: 主题模式 is a 3-segment capsule (深色 | 浅色 | 跟随系统)
            // replacing the old combo 2097.
            assert!(GetDlgItem(hwnd, 2097).is_null(), "theme combo must be gone");
            for (id, label) in
                settings_layout::THEME_SEG_IDS
                    .iter()
                    .zip(["深色", "浅色", "跟随系统"])
            {
                let segment = GetDlgItem(hwnd, *id as i32);
                assert!(!segment.is_null(), "theme segment {id} missing");
                assert_eq!(settings_control_text(segment), label);
            }
            // v2.10.19 / v2.10.25: the 「任务栏显示」 page offers the two layout
            // options as a 2-segment capsule (上下两行 | 左右分区).
            rebuild_settings_page(hwnd, laideskla::settings_layout::PAGE_TASKBAR);
            UpdateWindow(hwnd);
            pump_messages(40);
            assert!(
                GetDlgItem(hwnd, 2148).is_null(),
                "old layout combo must be gone"
            );
            for (id, label) in settings_layout::TASKBAR_LAYOUT_SEG_IDS
                .iter()
                .zip(["上下两行", "左右分区"])
            {
                let segment = GetDlgItem(hwnd, *id as i32);
                assert!(!segment.is_null(), "layout segment {id} missing");
                assert_eq!(settings_control_text(segment), label);
            }
            for (id, label) in settings_layout::TASKBAR_TIME_FORMAT_SEG_IDS.iter().zip([
                "24 小时制",
                "24 小时制+秒",
                "12 小时制",
                "12 小时制+秒",
            ]) {
                let segment = GetDlgItem(hwnd, *id as i32);
                assert!(!segment.is_null(), "time format segment {id} missing");
                assert_eq!(settings_control_text(segment), label);
            }
            // v2.10.26: 分区行数 (单行 | 两行), 徽章大小 (4 档), 自制时钟 switch.
            for (id, label) in settings_layout::TASKBAR_ZONE_ROWS_SEG_IDS
                .iter()
                .zip(["单行", "两行"])
            {
                let segment = GetDlgItem(hwnd, *id as i32);
                assert!(!segment.is_null(), "zone rows segment {id} missing");
                assert_eq!(settings_control_text(segment), label);
            }
            for (id, label) in settings_layout::TASKBAR_BADGE_SCALE_SEG_IDS
                .iter()
                .zip(["紧凑", "标准", "偏大", "超大"])
            {
                let segment = GetDlgItem(hwnd, *id as i32);
                assert!(!segment.is_null(), "badge scale segment {id} missing");
                assert_eq!(settings_control_text(segment), label);
            }
            // v2.10.33: the self-drawn taskbar clock is gone — its switch, font
            // dropdown and 2-row layout board must leave no orphan controls.
            for retired in [2035usize, 2136, 2187, 2188, 2189, 2191] {
                assert!(
                    GetDlgItem(hwnd, retired as i32).is_null(),
                    "retired clock control {retired} still exists on 任务栏显示"
                );
            }
            // The 顶部显示 page always offers the top-bar font presets and at
            // least the automatic GPU adapter choice, even without DXGI results.
            rebuild_settings_page(hwnd, laideskla::settings_layout::PAGE_TOPBAR);
            UpdateWindow(hwnd);
            pump_messages(40);
            let topbar_combo = GetDlgItem(hwnd, 2091);
            assert_eq!(
                SendMessageW(topbar_combo, CB_GETCOUNT, 0, 0),
                (TOPBAR_FONT_MAX - TOPBAR_FONT_MIN + 1) as isize
            );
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
            // v2.10.22 / v2.10.25: a single unified monitor label style
            // selector (英文 / 中文 / 单字) replaces the four per-item capsules
            // and is now a 3-segment capsule instead of a combo.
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
            let style_label = GetDlgItem(hwnd, settings_layout::MONITOR_LABEL_STYLE_LABEL as i32);
            let style_hint = GetDlgItem(hwnd, settings_layout::MONITOR_LABEL_STYLE_HINT as i32);
            assert!(!style_label.is_null() && !style_hint.is_null());
            assert!(
                GetDlgItem(hwnd, 2182).is_null(),
                "old label style combo must be gone"
            );
            assert!(
                GetDlgItem(hwnd, 2031).is_null(),
                "old 12h checkbox must be gone"
            );
            assert_eq!(settings_control_text(style_label), "监控标签风格");
            assert_eq!(settings_control_text(style_hint), "顶部与任务栏共用");
            let style_segments: Vec<HWND> = settings_layout::MONITOR_LABEL_STYLE_SEG_IDS
                .iter()
                .map(|id| GetDlgItem(hwnd, *id as i32))
                .collect();
            for (segment, label) in style_segments.iter().zip(["英文", "中文", "单字"]) {
                assert!(!segment.is_null(), "label style segment missing");
                assert_eq!(class_of(*segment), "Button");
                assert_eq!(settings_control_text(*segment), label);
            }
            // v2.10.25: clock format 12/24 小时制 is a 2-segment capsule too.
            for (id, label) in settings_layout::CLOCK_FORMAT_SEG_IDS
                .iter()
                .zip(["12 小时制", "24 小时制"])
            {
                let segment = GetDlgItem(hwnd, *id as i32);
                assert!(!segment.is_null(), "clock segment {id} missing");
                assert_eq!(settings_control_text(segment), label);
            }
            for capsule_id in [2087i32, 2088, 2089, 2084] {
                assert!(
                    GetDlgItem(hwnd, capsule_id).is_null(),
                    "old per-item capsule {capsule_id} must be gone"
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
            // v2.10.22 topbar rows: 224 label | 404 占用 | 504 温度 | 604 picker.
            let content_left = rect_of(cpu_label).left;
            let content_top = rect_of(cpu_label).top - scale(390, 96);
            let style_label_rect = rect_of(style_label);
            let style_first_rect = rect_of(style_segments[0]);
            let style_last_rect = rect_of(style_segments[2]);
            let style_hint_rect = rect_of(style_hint);
            assert_eq!(style_label_rect.left - content_left, 0);
            assert_eq!(style_label_rect.top, style_first_rect.top);
            assert_eq!(style_first_rect.left - content_left, scale(136, 96));
            assert_eq!(
                style_last_rect.right - style_first_rect.left,
                scale(200, 96)
            );
            assert_eq!(style_first_rect.top, style_last_rect.top);
            assert!(style_last_rect.right < style_hint_rect.left);
            assert!(style_hint_rect.right - content_left <= scale(652, 96));
            for (label, usage, temp) in [
                (cpu_label, cpu_usage, Some(cpu_temp)),
                (mem_label, mem_usage, None),
                (disk_label, disk_usage, Some(disk_temp)),
                (gpu_label, gpu_usage, Some(gpu_temp)),
            ] {
                let label_rect = rect_of(label);
                let usage_rect = rect_of(usage);
                assert_eq!(label_rect.left - content_left, 0);
                assert_eq!(label_rect.right - label_rect.left, scale(44, 96));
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
            // Pickers sit on the same row as 硬盘 / GPU at x=604..876 (272 DIP).
            let disk_combo_rect = rect_of(disk_combo);
            let gpu_combo_rect = rect_of(gpu_combo);
            assert_eq!(disk_combo_rect.top, rect_of(disk_temp).top);
            assert_eq!(disk_combo_rect.left - content_left, scale(380, 96));
            assert_eq!(disk_combo_rect.right - content_left, scale(652, 96));
            assert_eq!(disk_combo_rect.right - disk_combo_rect.left, scale(272, 96));
            assert_eq!(gpu_combo_rect.top, rect_of(gpu_temp).top);
            assert_eq!(gpu_combo_rect.left - content_left, scale(380, 96));
            assert_eq!(gpu_combo_rect.right - content_left, scale(652, 96));
            assert_eq!(gpu_combo_rect.right - gpu_combo_rect.left, scale(272, 96));
            assert_eq!(disk_combo_rect.left, gpu_combo_rect.left);
            assert_eq!(disk_combo_rect.right, gpu_combo_rect.right);
            // Vertical order: CPU → 内存 → 硬盘(+picker) → GPU(+picker) → 刷新.
            let order = [
                rect_of(cpu_usage).top,
                rect_of(mem_usage).top,
                rect_of(disk_usage).top,
                rect_of(gpu_usage).top,
                rect_of(refresh_edit).top,
            ];
            assert!(
                order.windows(2).all(|pair| pair[0] < pair[1]),
                "order {order:?}"
            );
            assert_eq!(disk_combo_rect.top, rect_of(disk_usage).top);
            assert_eq!(gpu_combo_rect.top, rect_of(gpu_usage).top);
            assert_eq!(rect_of(refresh_edit).left - content_left, scale(180, 96));
            assert!(rect_of(refresh_edit).bottom - content_top <= scale(740, 96));
            // Unified label style, date format, 显示秒, taskbar display items,
            // order controls and status-bar position all save immediately.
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
                let saved_value = |key: &str| -> serde_json::Value {
                    fs::read_to_string(&config_file)
                        .ok()
                        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
                        .and_then(|value| value.get(key).cloned())
                        .unwrap_or(serde_json::Value::Null)
                };
                let saved = |key: &str| -> String {
                    match saved_value(key) {
                        serde_json::Value::String(text) => text,
                        other => other.to_string(),
                    }
                };
                assert_eq!(settings_state().config.monitor_label_style(), "en");
                // Select 单字极简 (index 2) in the unified style combo.
                // v2.10.25: click the 单字 segment (index 2) of the label-style
                // capsule → saves immediately and persists.
                let click_segment = |hwnd: HWND, id: usize| {
                    let control = GetDlgItem(hwnd, id as i32);
                    SendMessageW(hwnd, WM_COMMAND, (BN_CLICKED << 16) | id, control as LPARAM);
                };
                click_segment(hwnd, settings_layout::MONITOR_LABEL_STYLE_SEG_IDS[2]);
                pump_messages(40);
                assert_eq!(settings_state().config.monitor_label_style(), "short");
                assert_eq!(saved("monitorLabelStyle"), "short");
                for item in ["cpu", "mem", "disk", "gpu"] {
                    assert_eq!(
                        settings_state().config.monitor_item_label_lang(item),
                        "short"
                    );
                }
                // 中文 (index 1), then back to 英文 (index 0).
                for (index, code) in [(1usize, "zh"), (0usize, "en")] {
                    click_segment(hwnd, settings_layout::MONITOR_LABEL_STYLE_SEG_IDS[index]);
                    pump_messages(40);
                    assert_eq!(settings_state().config.monitor_label_style(), code);
                    assert_eq!(saved("monitorLabelStyle"), code);
                }
                // v2.10.25: 12 小时制 / 24 小时制 capsule saves immediately.
                click_segment(hwnd, settings_layout::CLOCK_FORMAT_SEG_IDS[0]);
                pump_messages(40);
                assert_eq!(settings_state().config.clock_format(), "12h");
                assert_eq!(saved("clockFormat"), "12h");
                assert!(settings_segment_selected(
                    settings_layout::CLOCK_FORMAT_SEG_IDS[0]
                ));
                assert!(!settings_segment_selected(
                    settings_layout::CLOCK_FORMAT_SEG_IDS[1]
                ));
                click_segment(hwnd, settings_layout::CLOCK_FORMAT_SEG_IDS[1]);
                pump_messages(40);
                assert_eq!(settings_state().config.clock_format(), "24h");
                assert_eq!(saved("clockFormat"), "24h");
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
                // v2.10.23: 任务栏显示页 — pill drag-and-drop board replaces the
                // old display-item checkboxes, order combo/buttons and row checks.
                // v2.10.26: the default layout is now split (version sits in
                // the 独立 lane); pin layout A here so this board sequence
                // keeps exercising the single-flow pill order.
                update_config(|document| document.set_taskbar_left_layout("stacked")).unwrap();
                rebuild_settings_page(hwnd, laideskla::settings_layout::PAGE_TASKBAR);
                pump_messages(40);
                assert!(!settings_state().config.taskbar_left_item("time"));
                assert!(settings_state().config.taskbar_left_item("version"));
                assert!(settings_state().config.taskbar_left_item("disk"));
                let board = GetDlgItem(hwnd, settings_layout::TASKBAR_PILL_BOARD as i32);
                assert!(!board.is_null(), "pill board control missing");
                assert_eq!(class_of(board), CLASS_PILL_BOARD);
                let (board_layout, board_dpi) = pill_board_layout_for(board);
                let pill_keys: Vec<&str> = board_layout
                    .pills
                    .iter()
                    .map(|pill| pill.key.as_str())
                    .collect();
                assert_eq!(
                    pill_keys,
                    vec!["version", "cpu", "gpu", "mem", "disk", "netUp", "netDown", "time"]
                );
                assert!(
                    board_layout.pills[1].temp_rect.is_some(),
                    "CPU pill has [°C]"
                );
                assert!(
                    board_layout.pills[2].temp_rect.is_some(),
                    "GPU pill has [°C]"
                );
                assert!(
                    board_layout.pills[4].temp_rect.is_some(),
                    "DISK pill has [°C]"
                );
                assert!(board_layout.pills[0].temp_rect.is_none());
                let press_rect = |rect: pill_board::PillRect| -> LPARAM {
                    let x = scale(rect.x + rect.w / 2, board_dpi);
                    let y = scale(rect.y + rect.h / 2, board_dpi);
                    ((x as u32 & 0xffff) | ((y as u32 & 0xffff) << 16)) as LPARAM
                };
                // Click the 时间 capsule body → toggles shown + persists.
                let time_rect = board_layout
                    .pills
                    .iter()
                    .find(|pill| pill.key == "time")
                    .map(|pill| pill.rect)
                    .unwrap();
                let lp = press_rect(time_rect);
                SendMessageW(board, WM_LBUTTONDOWN, 0, lp);
                SendMessageW(board, WM_LBUTTONUP, 0, lp);
                pump_messages(40);
                assert!(settings_state().config.taskbar_left_item("time"));
                assert_eq!(
                    saved_value("taskbarLeftItems")["time"],
                    serde_json::json!(true)
                );
                // Click again → hidden again.
                SendMessageW(board, WM_LBUTTONDOWN, 0, lp);
                SendMessageW(board, WM_LBUTTONUP, 0, lp);
                pump_messages(40);
                assert!(!settings_state().config.taskbar_left_item("time"));
                assert_eq!(
                    saved_value("taskbarLeftItems")["time"],
                    serde_json::json!(false)
                );
                // Click the disk pill's inner [°C] chip → diskTemp off + persisted
                // while the disk usage switch stays on.
                let (board_layout, _) = pill_board_layout_for(board);
                let disk_chip = board_layout
                    .pills
                    .iter()
                    .find(|pill| pill.key == "disk")
                    .and_then(|pill| pill.temp_rect)
                    .unwrap();
                let lp = press_rect(disk_chip);
                SendMessageW(board, WM_LBUTTONDOWN, 0, lp);
                SendMessageW(board, WM_LBUTTONUP, 0, lp);
                pump_messages(40);
                assert!(settings_state().config.taskbar_left_item("disk"));
                assert!(!settings_state().config.taskbar_left_item("diskTemp"));
                assert_eq!(
                    saved_value("taskbarLeftItems")["diskTemp"],
                    serde_json::json!(false)
                );
                SendMessageW(board, WM_LBUTTONDOWN, 0, lp);
                SendMessageW(board, WM_LBUTTONUP, 0, lp);
                pump_messages(40);
                assert!(settings_state().config.taskbar_left_item("diskTemp"));
                // Drag the 版本号 pill to the far right (past 时间) → order persists.
                let (board_layout, board_dpi) = pill_board_layout_for(board);
                let version_rect = board_layout
                    .pills
                    .iter()
                    .find(|pill| pill.key == "version")
                    .map(|pill| pill.rect)
                    .unwrap();
                let time_rect = board_layout
                    .pills
                    .iter()
                    .find(|pill| pill.key == "time")
                    .map(|pill| pill.rect)
                    .unwrap();
                let from = press_rect(version_rect);
                let to_x = scale(time_rect.right() + 4, board_dpi);
                let to_y = scale(time_rect.y + time_rect.h / 2, board_dpi);
                let to = ((to_x as u32 & 0xffff) | ((to_y as u32 & 0xffff) << 16)) as LPARAM;
                SendMessageW(board, WM_LBUTTONDOWN, 0, from);
                SendMessageW(board, WM_MOUSEMOVE, 0, to);
                SendMessageW(board, WM_LBUTTONUP, 0, to);
                pump_messages(40);
                let moved_pills = settings_state().config.taskbar_pill_order();
                assert_eq!(moved_pills.last().map(String::as_str), Some("version"));
                assert_eq!(
                    saved_value("taskbarItemOrder")
                        .as_array()
                        .and_then(|items| items.last()),
                    Some(&serde_json::json!("version"))
                );
                // Restore the default order for the remaining checks.
                update_config(|document| {
                    let defaults: Vec<String> = laideskla::config::TASKBAR_PILL_ORDER_DEFAULT
                        .iter()
                        .map(|key| (*key).to_owned())
                        .collect();
                    document.set_taskbar_pill_order(&defaults);
                })
                .unwrap();
                // 显示分区名 switch in section ①.
                let zones_check = GetDlgItem(hwnd, settings_layout::TASKBAR_ZONES_CHECK as i32);
                assert!(!zones_check.is_null(), "显示分区名 checkbox missing");
                SendMessageW(
                    hwnd,
                    WM_COMMAND,
                    (BN_CLICKED << 16) | settings_layout::TASKBAR_ZONES_CHECK,
                    zones_check as LPARAM,
                );
                pump_messages(40);
                assert!(!settings_state().config.taskbar_left_item("zones"));
                assert_eq!(
                    saved_value("taskbarLeftItems")["zones"],
                    serde_json::json!(false)
                );
                SendMessageW(
                    hwnd,
                    WM_COMMAND,
                    (BN_CLICKED << 16) | settings_layout::TASKBAR_ZONES_CHECK,
                    zones_check as LPARAM,
                );
                pump_messages(40);
                assert!(settings_state().config.taskbar_left_item("zones"));
                // v2.10.25: taskbar layout / zone name / time format capsules
                // save immediately (they replaced the three dropdowns).
                click_segment(hwnd, settings_layout::TASKBAR_NAME_SEG_IDS[1]);
                pump_messages(40);
                assert_eq!(settings_state().config.taskbar_zone_name_mode(), "short");
                assert_eq!(saved("taskbarZoneNameMode"), "short");
                click_segment(hwnd, settings_layout::TASKBAR_NAME_SEG_IDS[0]);
                pump_messages(40);
                assert_eq!(settings_state().config.taskbar_zone_name_mode(), "full");
                click_segment(hwnd, settings_layout::TASKBAR_TIME_FORMAT_SEG_IDS[1]);
                pump_messages(40);
                assert_eq!(settings_state().config.taskbar_time_format(), "24h_s");
                assert_eq!(saved("taskbarTimeFormat"), "24h_s");
                click_segment(hwnd, settings_layout::TASKBAR_TIME_FORMAT_SEG_IDS[3]);
                pump_messages(40);
                assert_eq!(settings_state().config.taskbar_time_format(), "12h_s");
                click_segment(hwnd, settings_layout::TASKBAR_TIME_FORMAT_SEG_IDS[0]);
                pump_messages(40);
                assert_eq!(settings_state().config.taskbar_time_format(), "24h");
                // v2.10.26: 分区行数 + 徽章大小 capsules save immediately.
                click_segment(hwnd, settings_layout::TASKBAR_ZONE_ROWS_SEG_IDS[1]);
                pump_messages(40);
                assert_eq!(settings_state().config.taskbar_zone_rows(), 2);
                assert_eq!(saved_value("taskbarZoneRows"), serde_json::json!(2));
                click_segment(hwnd, settings_layout::TASKBAR_ZONE_ROWS_SEG_IDS[0]);
                pump_messages(40);
                assert_eq!(settings_state().config.taskbar_zone_rows(), 1);
                click_segment(hwnd, settings_layout::TASKBAR_BADGE_SCALE_SEG_IDS[2]);
                pump_messages(40);
                assert_eq!(settings_state().config.taskbar_badge_scale(), "large");
                assert_eq!(saved("taskbarBadgeScale"), "large");
                click_segment(hwnd, settings_layout::TASKBAR_BADGE_SCALE_SEG_IDS[1]);
                pump_messages(40);
                assert_eq!(settings_state().config.taskbar_badge_scale(), "normal");
                click_segment(hwnd, settings_layout::TASKBAR_LAYOUT_SEG_IDS[1]);
                pump_messages(40);
                assert_eq!(settings_state().config.taskbar_left_layout(), "split");
                assert_eq!(saved("taskbarLeftLayout"), "split");
                // The layout click rebuilt the page: re-fetch and switch back.
                click_segment(hwnd, settings_layout::TASKBAR_LAYOUT_SEG_IDS[0]);
                pump_messages(40);
                assert_eq!(settings_state().config.taskbar_left_layout(), "stacked");
                // Three font segment combos offer the 7 presets and save at once.
                for (combo_id, key, pick, expected) in [
                    (
                        settings_layout::TASKBAR_VERSION_FONT_COMBO,
                        "taskbarVersionFontSize",
                        3usize,
                        16i32,
                    ),
                    (
                        settings_layout::TASKBAR_MONITOR_FONT_COMBO,
                        "taskbarMonitorFontSize",
                        4usize,
                        18i32,
                    ),
                    (
                        settings_layout::TASKBAR_ZONE_FONT_COMBO,
                        "taskbarZoneFontSize",
                        5usize,
                        22i32,
                    ),
                ] {
                    let combo = GetDlgItem(hwnd, combo_id as i32);
                    assert!(!combo.is_null(), "font segment combo {combo_id} missing");
                    assert_eq!(
                        SendMessageW(combo, 0x0146, 0, 0),
                        laideskla::config::TASKBAR_SEGMENT_FONT_OPTIONS.len() as isize
                    );
                    SendMessageW(combo, CB_SETCURSEL, pick, 0);
                    SendMessageW(
                        hwnd,
                        WM_COMMAND,
                        (CBN_SELCHANGE << 16) | combo_id,
                        combo as LPARAM,
                    );
                    pump_messages(40);
                    assert_eq!(saved_value(key), serde_json::json!(expected));
                }
                assert_eq!(settings_state().config.taskbar_version_font_size(), 16);
                assert_eq!(settings_state().config.taskbar_monitor_font_size(), 18);
                assert_eq!(settings_state().config.taskbar_zone_font_size(), 22);
                // Back to 自动填满 (index 0 → 0) for the max-font walk.
                for combo_id in [
                    settings_layout::TASKBAR_VERSION_FONT_COMBO,
                    settings_layout::TASKBAR_MONITOR_FONT_COMBO,
                    settings_layout::TASKBAR_ZONE_FONT_COMBO,
                ] {
                    let combo = GetDlgItem(hwnd, combo_id as i32);
                    SendMessageW(combo, CB_SETCURSEL, 0, 0);
                    SendMessageW(
                        hwnd,
                        WM_COMMAND,
                        (CBN_SELCHANGE << 16) | combo_id,
                        combo as LPARAM,
                    );
                }
                pump_messages(40);
                assert_eq!(settings_state().config.taskbar_monitor_font_size(), 0);
                // 状态栏位置 segmented pill lives on the 界面 page.
                rebuild_settings_page(hwnd, laideskla::settings_layout::PAGE_UI);
                pump_messages(40);
                let seg_top = GetDlgItem(hwnd, settings_layout::ZONE_POSITION_SEGMENT as i32);
                let seg_taskbar = GetDlgItem(hwnd, settings_layout::ZONE_POSITION_SEG_RIGHT as i32);
                assert!(!seg_top.is_null() && !seg_taskbar.is_null());
                assert_eq!(settings_control_text(seg_top), "顶部");
                assert_eq!(settings_control_text(seg_taskbar), "任务栏左侧");
                // v2.10.29: the two halves of the 状态栏位置 pill must be
                // non-overlapping siblings (v2.10.25–28 created the 顶部 button
                // at the full 260 DIP slot width, overlapping 任务栏左侧 by
                // 130 DIP) and a real mouse hit in each half must resolve to
                // that half's control — the CI test used to send WM_COMMAND
                // directly and never exercised hit-testing.
                {
                    let mut top_rc: RECT = zeroed();
                    let mut tb_rc: RECT = zeroed();
                    assert!(GetWindowRect(seg_top, &mut top_rc) != 0);
                    assert!(GetWindowRect(seg_taskbar, &mut tb_rc) != 0);
                    assert!(
                        top_rc.right <= tb_rc.left,
                        "状态栏位置胶囊两半重叠: 顶部=({},{}) 任务栏左侧=({},{})",
                        top_rc.left,
                        top_rc.right,
                        tb_rc.left,
                        tb_rc.right
                    );
                    assert_eq!(top_rc.left, tb_rc.left - (tb_rc.right - tb_rc.left));
                    let hit = |rc: &RECT| -> usize {
                        let mut pt = POINT {
                            x: (rc.left + rc.right) / 2,
                            y: (rc.top + rc.bottom) / 2,
                        };
                        let _ = ScreenToClient(hwnd, &mut pt);
                        let child =
                            windows_sys::Win32::UI::WindowsAndMessaging::ChildWindowFromPointEx(
                                hwnd, pt, 0,
                            );
                        if child.is_null() {
                            0
                        } else {
                            GetDlgCtrlID(child) as usize
                        }
                    };
                    assert_eq!(
                        hit(&top_rc),
                        settings_layout::ZONE_POSITION_SEGMENT,
                        "left half mouse hit"
                    );
                    assert_eq!(
                        hit(&tb_rc),
                        settings_layout::ZONE_POSITION_SEG_RIGHT,
                        "right half mouse hit"
                    );
                }
                assert!(settings_segment_selected(
                    settings_layout::ZONE_POSITION_SEGMENT
                ));
                assert!(!settings_segment_selected(
                    settings_layout::ZONE_POSITION_SEG_RIGHT
                ));
                SendMessageW(
                    hwnd,
                    WM_COMMAND,
                    (BN_CLICKED << 16) | settings_layout::ZONE_POSITION_SEG_RIGHT as usize,
                    seg_taskbar as LPARAM,
                );
                pump_messages(40);
                assert_eq!(settings_state().config.top_bar_position(), "taskbar-left");
                assert_eq!(saved("topBarPosition"), "taskbar-left");
                SendMessageW(
                    hwnd,
                    WM_COMMAND,
                    (BN_CLICKED << 16) | settings_layout::ZONE_POSITION_SEGMENT as usize,
                    GetDlgItem(hwnd, settings_layout::ZONE_POSITION_SEGMENT as i32) as LPARAM,
                );
                pump_messages(40);
                assert_eq!(settings_state().config.top_bar_position(), "top");
                // v2.10.25: theme capsule (深色 | 浅色 | 跟随系统) saves immediately.
                assert!(settings_segment_selected(settings_layout::THEME_SEG_IDS[0]));
                click_segment(hwnd, settings_layout::THEME_SEG_IDS[1]);
                pump_messages(40);
                assert_eq!(settings_state().config.theme_mode(), "light");
                assert_eq!(saved("themeMode"), "light");
                assert!(settings_segment_selected(settings_layout::THEME_SEG_IDS[1]));
                click_segment(hwnd, settings_layout::THEME_SEG_IDS[2]);
                pump_messages(40);
                assert_eq!(settings_state().config.theme_mode(), "system");
                click_segment(hwnd, settings_layout::THEME_SEG_IDS[0]);
                pump_messages(40);
                assert_eq!(settings_state().config.theme_mode(), "dark");
                assert_eq!(saved("themeMode"), "dark");
                // v2.10.28: real status-bar position round trip on a live
                // window — taskbar-left → top → taskbar-left → top. Regression
                // guard for「换成顶部显示后，切换不回来」.
                {
                    let test_bar = CreateWindowExW(
                        0,
                        wide("STATIC").as_ptr(),
                        wide("").as_ptr(),
                        WS_POPUP | WS_VISIBLE,
                        40,
                        40,
                        320,
                        42,
                        null_mut_hwnd(),
                        null_mut(),
                        instance,
                        null(),
                    );
                    assert!(!test_bar.is_null(), "test status-bar window not created");
                    settings_state().bar_hwnd = test_bar;
                    update_config(|document| document.set_show_topbar(true)).unwrap();
                    let layer_bit = 0x0008_0000u32; // WS_EX_LAYERED
                    let click_pos = |id: usize| {
                        SendMessageW(
                            hwnd,
                            WM_COMMAND,
                            (BN_CLICKED << 16) | id,
                            GetDlgItem(hwnd, id as i32) as LPARAM,
                        );
                        pump_messages(80);
                    };
                    let probe_ok = probe_taskbar().is_some_and(|probe| {
                        monitor_bar::taskbar_left_available_width(probe.rect, probe.icon_left, 96)
                            >= monitor_bar::taskbar_dip_px(140, 96).max(120)
                    });
                    // v2.10.35: the visible taskbar-left surface is the embedded
                    // child panel when available, else the floating test_bar.
                    let surface_visible = || -> bool {
                        let s = taskbar_surface_hwnd(test_bar);
                        !s.is_null() && IsWindow(s) != 0 && IsWindowVisible(s) != 0
                    };
                    let surface_layered = || -> bool {
                        let s = taskbar_surface_hwnd(test_bar);
                        !s.is_null()
                            && IsWindow(s) != 0
                            && (GetWindowLongPtrW(s, GWL_EXSTYLE) as u32 & layer_bit) != 0
                    };
                    let surface_rect = || -> RECT {
                        let s = taskbar_surface_hwnd(test_bar);
                        let mut rc: RECT = zeroed();
                        if !s.is_null() && IsWindow(s) != 0 {
                            GetWindowRect(s, &mut rc);
                        }
                        rc
                    };
                    assert_eq!(settings_state().config.top_bar_position(), "top");
                    // 1) top → taskbar-left
                    click_pos(settings_layout::ZONE_POSITION_SEG_RIGHT);
                    assert_eq!(settings_state().config.top_bar_position(), "taskbar-left");
                    assert_eq!(saved("topBarPosition"), "taskbar-left");
                    assert!(settings_segment_selected(
                        settings_layout::ZONE_POSITION_SEG_RIGHT
                    ));
                    assert_eq!(*BAR_POSITION_LAST.lock().unwrap(), Some("taskbar-left"));
                    assert!(
                        IsWindow(test_bar) != 0 && surface_visible(),
                        "taskbar-left must show its surface (embedded panel or floating bar)"
                    );
                    if probe_ok {
                        assert!(
                            !settings_state().appbar_registered,
                            "taskbar-left must drop the top AppBar"
                        );
                        assert!(
                            surface_layered(),
                            "taskbar-left surface must carry WS_EX_LAYERED"
                        );
                        if let Some(panel) = Some(taskbar_panel_alive()).filter(|p| !p.is_null()) {
                            // v2.10.35: embedded as WS_CHILD of Shell_TrayWnd, no topmost.
                            let tray = probe_taskbar().map(|p| p.hwnd).unwrap_or(null_mut());
                            assert!(
                                GetParent(panel) == tray,
                                "embedded taskbar panel must be a child of Shell_TrayWnd"
                            );
                            let style = GetWindowLongPtrW(panel, GWL_STYLE) as u32;
                            let ex = GetWindowLongPtrW(panel, GWL_EXSTYLE) as u32;
                            assert!((style & WS_CHILD) != 0, "panel must be WS_CHILD");
                            assert!((style & WS_POPUP) == 0, "panel must not be WS_POPUP");
                            assert!((ex & WS_EX_LAYERED) != 0, "panel must be layered");
                            assert!((ex & WS_EX_TOPMOST) == 0, "panel must not be topmost");
                            assert!(
                                IsWindowVisible(test_bar) == 0,
                                "top-level anchor bar must be hidden while embedded"
                            );
                            let prc = surface_rect();
                            let trc = probe_taskbar().unwrap().rect;
                            assert!(
                                prc.bottom <= trc.3 + 2 && prc.top >= trc.1 - 2,
                                "embedded panel outside taskbar band: ({},{},{},{}) taskbar=({},{},{},{})",
                                prc.left, prc.top, prc.right, prc.bottom,
                                trc.0, trc.1, trc.2, trc.3
                            );
                        }
                    }
                    // 2) taskbar-left → top
                    click_pos(settings_layout::ZONE_POSITION_SEGMENT);
                    assert_eq!(settings_state().config.top_bar_position(), "top");
                    assert_eq!(saved("topBarPosition"), "top");
                    assert!(settings_segment_selected(
                        settings_layout::ZONE_POSITION_SEGMENT
                    ));
                    assert_eq!(*BAR_POSITION_LAST.lock().unwrap(), Some("top"));
                    assert!(
                        taskbar_panel_alive().is_null(),
                        "leaving taskbar-left must destroy the embedded panel"
                    );
                    assert!(
                        (GetWindowLongPtrW(test_bar, GWL_EXSTYLE) as u32 & layer_bit) == 0,
                        "top must clear WS_EX_LAYERED"
                    );
                    // 3) top → taskbar-left again (the reported regression)
                    click_pos(settings_layout::ZONE_POSITION_SEG_RIGHT);
                    assert_eq!(settings_state().config.top_bar_position(), "taskbar-left");
                    assert_eq!(saved("topBarPosition"), "taskbar-left");
                    assert!(settings_segment_selected(
                        settings_layout::ZONE_POSITION_SEG_RIGHT
                    ));
                    assert_eq!(*BAR_POSITION_LAST.lock().unwrap(), Some("taskbar-left"));
                    assert!(IsWindow(test_bar) != 0 && surface_visible());
                    let rc: RECT = surface_rect();
                    assert!(
                        rc.right > rc.left && rc.bottom > rc.top,
                        "taskbar-left surface pushed off-screen: ({},{},{},{})",
                        rc.left, rc.top, rc.right, rc.bottom
                    );
                    if probe_ok {
                        assert!(!settings_state().appbar_registered);
                        assert!(
                            surface_layered(),
                            "second switch back must keep the surface WS_EX_LAYERED"
                        );
                        let probe = probe_taskbar().unwrap();
                        assert!(
                            rc.bottom <= probe.rect.3 + 2 && rc.top >= probe.rect.1 - 2,
                            "taskbar-left surface not inside the taskbar band: ({},{},{},{}) taskbar=({},{},{},{})",
                            rc.left, rc.top, rc.right, rc.bottom,
                            probe.rect.0, probe.rect.1, probe.rect.2, probe.rect.3
                        );
                    }
                    // 4) taskbar-left → top again
                    click_pos(settings_layout::ZONE_POSITION_SEGMENT);
                    assert_eq!(settings_state().config.top_bar_position(), "top");
                    assert!(settings_segment_selected(
                        settings_layout::ZONE_POSITION_SEGMENT
                    ));
                    // 5) v2.10.29: the real-device initial state from the 12:46
                    // log — `showTopBar=false`, `topBarPosition="top"`,
                    // `taskbarLeftLayout="split"` (status bar hidden). A click
                    // on the 任务栏左侧 capsule half must reach the switch, log
                    // `bar-pos-click` + `bar-pos-switch`, persist topBarPosition
                    // AND show the bar again in the chosen position.
                    {
                        update_config(|document| {
                            document.set_top_bar_position("top");
                            document.set_taskbar_left_layout("split");
                            document.set_show_topbar(false);
                        })
                        .unwrap();
                        ShowWindow(test_bar, SW_HIDE);
                        pump_messages(40);
                        assert!(!settings_state().config.show_topbar());
                        assert_eq!(saved("showTopBar"), "false");
                        assert_eq!(settings_state().config.taskbar_left_layout(), "split");
                        let clicks_before = BAR_POS_CLICK_COUNT.load(Ordering::Relaxed);
                        let switches_before = BAR_POS_SWITCH_COUNT.load(Ordering::Relaxed);
                        click_pos(settings_layout::ZONE_POSITION_SEG_RIGHT);
                        assert_eq!(
                            BAR_POS_CLICK_COUNT.load(Ordering::Relaxed),
                            clicks_before + 1,
                            "pill click must log bar-pos-click"
                        );
                        assert_eq!(
                            BAR_POS_SWITCH_COUNT.load(Ordering::Relaxed),
                            switches_before + 1,
                            "pill click must run apply_top_bar_position and log bar-pos-switch"
                        );
                        assert_eq!(settings_state().config.top_bar_position(), "taskbar-left");
                        assert_eq!(saved("topBarPosition"), "taskbar-left");
                        assert!(
                            settings_state().config.show_topbar(),
                            "position click must show a hidden status bar"
                        );
                        assert_eq!(saved("showTopBar"), "true");
                        assert!(settings_segment_selected(
                            settings_layout::ZONE_POSITION_SEG_RIGHT
                        ));
                        assert_eq!(*BAR_POSITION_LAST.lock().unwrap(), Some("taskbar-left"));
                        assert!(
                            surface_visible(),
                            "hidden bar must become visible after choosing a position"
                        );
                        // Back to 顶部 while already visible (normal toggle).
                        let switches_before_top = BAR_POS_SWITCH_COUNT.load(Ordering::Relaxed);
                        click_pos(settings_layout::ZONE_POSITION_SEGMENT);
                        assert_eq!(
                            BAR_POS_SWITCH_COUNT.load(Ordering::Relaxed),
                            switches_before_top + 1
                        );
                        assert_eq!(settings_state().config.top_bar_position(), "top");
                        assert_eq!(saved("topBarPosition"), "top");
                        assert!(settings_state().config.show_topbar());
                        // Clicking the already-selected 顶部 half (the real-
                        // device failure: click swallowed by the same-value
                        // guard) must still run the switch and log.
                        let switches_before_reapply =
                            BAR_POS_SWITCH_COUNT.load(Ordering::Relaxed);
                        click_pos(settings_layout::ZONE_POSITION_SEGMENT);
                        assert_eq!(
                            BAR_POS_SWITCH_COUNT.load(Ordering::Relaxed),
                            switches_before_reapply + 1,
                            "same-value click must re-apply and log bar-pos-switch"
                        );
                        assert_eq!(settings_state().config.top_bar_position(), "top");
                    }
                    // 6) v2.10.35: deterministic embedding check against a
                    // taskbar-shaped parent window (independent of whether the
                    // CI session exposes the real Shell_TrayWnd). Proves the
                    // layer/child/parent/geometry contract and the taskbar-left
                    // paint path on the embedded panel.
                    {
                        let fake_tray = CreateWindowExW(
                            0,
                            wide("STATIC").as_ptr(),
                            wide("fake-tray").as_ptr(),
                            WS_POPUP | WS_VISIBLE,
                            60,
                            80,
                            800,
                            72,
                            null_mut_hwnd(),
                            null_mut(),
                            instance,
                            null(),
                        );
                        assert!(!fake_tray.is_null(), "fake tray not created");
                        let mut trc: RECT = zeroed();
                        GetWindowRect(fake_tray, &mut trc);
                        let geo = monitor_bar::TaskbarLeftGeometry {
                            x: trc.left + 9,
                            y: trc.top,
                            width: 300,
                            height: trc.bottom - trc.top,
                            row1_y: trc.top,
                            row1_h: (trc.bottom - trc.top) / 2,
                            row2_y: trc.top + (trc.bottom - trc.top) / 2,
                            row2_h: trc.bottom - trc.top - (trc.bottom - trc.top) / 2,
                        };
                        update_config(|document| {
                            document.set_top_bar_position("taskbar-left");
                            document.set_show_topbar(true);
                        })
                        .unwrap();
                        let ok = embed_bar_in_taskbar_into(
                            test_bar,
                            fake_tray,
                            (trc.left, trc.top, trc.right, trc.bottom),
                            &geo,
                            96,
                        );
                        assert!(ok, "embed into taskbar-shaped parent failed");
                        let panel = taskbar_panel_alive();
                        assert!(!panel.is_null(), "embedded panel handle missing");
                        assert_eq!(GetParent(panel), fake_tray, "panel parent mismatch");
                        let pstyle = GetWindowLongPtrW(panel, GWL_STYLE) as u32;
                        let pex = GetWindowLongPtrW(panel, GWL_EXSTYLE) as u32;
                        assert!((pstyle & WS_CHILD) != 0, "panel must be WS_CHILD");
                        assert!((pstyle & WS_POPUP) == 0, "panel must not be WS_POPUP");
                        assert!((pex & layer_bit) != 0, "panel must be WS_EX_LAYERED");
                        assert!((pex & WS_EX_TOPMOST) == 0, "panel must not be WS_EX_TOPMOST");
                        let mut prc: RECT = zeroed();
                        GetWindowRect(panel, &mut prc);
                        assert_eq!(
                            (prc.left, prc.top, prc.right, prc.bottom),
                            (geo.x, geo.y, geo.x + geo.width, geo.y + geo.height),
                            "embedded panel screen rect must equal the taskbar-left geometry"
                        );
                        assert!(IsWindowVisible(panel) != 0, "embedded panel not visible");
                        assert_eq!(
                            IsWindowVisible(test_bar),
                            0,
                            "anchor must be hidden while embedded"
                        );
                        assert!(taskbar_embed_active(), "taskbar_embed_active must be true");
                        // Repaint the embedded panel through the shared taskbar-left
                        // paint path (present_taskbar_left on the child window).
                        InvalidateRect(panel, null(), 0);
                        UpdateWindow(panel);
                        cleanup_taskbar_panel("test-fake-tray");
                        assert!(taskbar_panel_alive().is_null());
                        assert!(!taskbar_embed_active());
                        update_config(|document| {
                            document.set_top_bar_position("top");
                            document.set_show_topbar(true);
                        })
                        .unwrap();
                        DestroyWindow(fake_tray);
                        pump_messages(20);
                    }
                    // Cleanup: drop any AppBar registration + test window.
                    let (registered, screen_width, bar_height, appbar_callback) = {
                        let s = settings_state();
                        (
                            s.appbar_registered,
                            s.screen_width,
                            s.bar_height,
                            s.appbar_callback,
                        )
                    };
                    if registered {
                        win32_host::remove_appbar(
                            test_bar,
                            screen_width,
                            bar_height,
                            appbar_callback,
                        );
                        settings_state().appbar_registered = false;
                    }
                    settings_state().bar_hwnd = null_mut();
                    cleanup_taskbar_panel("test-cleanup");
                    DestroyWindow(test_bar);
                    pump_messages(40);
                    assert_eq!(settings_state().config.top_bar_position(), "top");
                }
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
                        laideskla::settings_layout::SlotKind::Segment => 6,
                        laideskla::settings_layout::SlotKind::Button => 12,
                        laideskla::settings_layout::SlotKind::Combo => 10,
                        laideskla::settings_layout::SlotKind::Edit => 8,
                        laideskla::settings_layout::SlotKind::Label => 0,
                        laideskla::settings_layout::SlotKind::Board => 0,
                    };
                    // A capsule slot spans both 60 DIP halves; its text is drawn
                    // inside one half, so measure against the half width. v2.10.25
                    // capsule segments (except the legacy 2105 zone-position
                    // slot) are already one segment wide.
                    let slot_w = if slot.kind == laideskla::settings_layout::SlotKind::Capsule
                        || (slot.kind == laideskla::settings_layout::SlotKind::Segment
                            && slot.id == settings_layout::ZONE_POSITION_SEGMENT)
                    {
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
                    if slot.id == settings_layout::ZONE_POSITION_SEGMENT {
                        let right =
                            GetDlgItem(hwnd, settings_layout::ZONE_POSITION_SEG_RIGHT as i32);
                        assert!(!right.is_null(), "zone-position right half missing");
                        let right_label = settings_control_text(right);
                        let used_right = measure_text_px(144, size, weight, &right_label);
                        assert!(
                            used_right <= available_px,
                            "150% dpi max font: page {page} zone-position right text {right_label:?} needs {used_right}px > {available_px}px"
                        );
                    }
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
            show_disk_popup(scale(400, 96), PopupPlacement::BelowTopBar);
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
            // v2.10.25 CPU details popup: opens, paints (summary + chart +
            // stats/note), toggles and closes cleanly.
            let _ = register_class(instance, CLASS_CPU, Some(cpu_popup_proc));
            show_cpu_popup(scale(400, 96), PopupPlacement::BelowTopBar);
            pump_messages(80);
            let cpu_popup = state().lock().unwrap().cpu_popup_hwnd;
            assert!(!cpu_popup.is_null(), "cpu popup handle was not stored");
            UpdateWindow(cpu_popup);
            pump_messages(40);
            // A second toggle from the taskbar anchor closes the same popup.
            toggle_cpu_popup(scale(400, 96), PopupPlacement::AboveTaskbar);
            pump_messages(80);
            assert!(
                state().lock().unwrap().cpu_popup_hwnd.is_null(),
                "toggling the CPU cell again must close the popup"
            );
            // Opening CPU details then GPU details keeps only one popup open.
            let _ = register_class(instance, CLASS_GPU, Some(gpu_popup_proc));
            toggle_cpu_popup(scale(400, 96), PopupPlacement::AboveTaskbar);
            pump_messages(60);
            toggle_gpu_popup(scale(400, 96), PopupPlacement::AboveTaskbar);
            pump_messages(60);
            assert!(state().lock().unwrap().cpu_popup_hwnd.is_null());
            let gpu_popup = state().lock().unwrap().gpu_popup_hwnd;
            assert!(!gpu_popup.is_null());
            UpdateWindow(gpu_popup);
            pump_messages(40);
            destroy_gpu_popup(gpu_popup);
            pump_messages(80);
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
        // v2.10.25: + 136 DIP for the real-time temperature curve block.
        assert_eq!(gpu_popup_height_dip(0), 318);
        assert_eq!(gpu_popup_height_dip(1), 318);
        assert_eq!(gpu_popup_height_dip(2), 364);
        assert_eq!(gpu_popup_height_dip(3), 410);
        assert!(gpu_popup_height_dip(3) > gpu_popup_height_dip(1));
        // Same 46 DIP row stride as the detailed-traffic popup.
        assert_eq!(
            traffic_popup_height_dip(2) - traffic_popup_height_dip(1),
            46
        );
        assert_eq!(gpu_popup_height_dip(2) - gpu_popup_height_dip(1), 46);
        // The curve block sits above the adapter list (title 12 + summary 40
        // + chart block 72..192 + separator 204 + list heading 212 + one row
        // 236..282 + footer 286..306 + 12 margin) so it never overlaps the rows.
        assert_eq!(gpu_popup_height_dip(1), 272 + 46);
        assert_eq!(
            gpu_popup_height_dip(1),
            72 + (20 + POPUP_CHART_HEIGHT_DIP + 4 + 18) + 12 + 8 + 20 + 4 + 46 + 4 + 20 + 12
        );
        assert_eq!(POPUP_CHART_HEIGHT_DIP, 78);
    }

    #[test]
    fn disk_popup_height_covers_header_rates_and_every_volume() {
        // v2.10.25: + 124 DIP for the real-time temperature curve block.
        assert_eq!(disk_popup_height_dip(0), 336);
        assert_eq!(disk_popup_height_dip(1), 336);
        assert_eq!(disk_popup_height_dip(2), 382);
        assert_eq!(disk_popup_height_dip(3), 428);
        assert!(disk_popup_height_dip(3) > disk_popup_height_dip(1));
        // Same 46 DIP row stride as the detailed-traffic and GPU popups.
        assert_eq!(disk_popup_height_dip(2) - disk_popup_height_dip(1), 46);
        assert_eq!(disk_popup_height_dip(1), 290 + 46);
        assert_eq!(
            disk_popup_height_dip(1),
            90 + (20 + POPUP_CHART_HEIGHT_DIP + 4 + 18) + 12 + 8 + 20 + 4 + 46 + 4 + 20 + 12
        );
    }

    #[test]
    fn cpu_popup_height_covers_summary_curve_stats_and_note() {
        // Title 12..34, summary 40..62, chart heading 78..96, chart 98..176,
        // stats 180..198, note 204..222, bottom margin 10 → 232 DIP.
        assert_eq!(cpu_popup_height_dip(), 232);
        assert_eq!(CPU_POPUP_WIDTH_DIP, 420);
        assert!(cpu_popup_height_dip() > 98 + POPUP_CHART_HEIGHT_DIP);
        assert!(cpu_popup_height_dip() >= 204 + 18 + 10);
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
            let dot =
                monitor_bar::topbar_clock_width(base, false, monitor_bar::DateFormat::Dot, false);
            let ymd =
                monitor_bar::topbar_clock_width(base, false, monitor_bar::DateFormat::YmdZh, false);
            let secs =
                monitor_bar::topbar_clock_width(base, false, monitor_bar::DateFormat::Dot, true);
            let all =
                monitor_bar::topbar_clock_width(base, true, monitor_bar::DateFormat::YmdZh, true);
            assert_eq!(
                ymd - dot,
                (48 * base + 6) / 13,
                "year format width at base {base}"
            );
            assert_eq!(
                secs - dot,
                (28 * base + 6) / 13,
                "seconds width at base {base}"
            );
            assert!(ymd > dot && secs > dot);
            if base == 13 {
                assert!(ymd - dot >= 40 && secs - dot >= 28);
            }
            assert!(all > ymd && all > secs);
            let right_dot = bar_monitor_right(
                1920,
                96,
                base,
                false,
                monitor_bar::DateFormat::Dot,
                false,
                true,
            );
            let right_all = bar_monitor_right(
                1920,
                96,
                base,
                true,
                monitor_bar::DateFormat::YmdZh,
                true,
                true,
            );
            assert_eq!(right_dot - right_all, all - dot);
            let left = bar_monitor_left(1920, 96, base);
            assert!(
                right_all > left,
                "clock must never overlap the monitor band"
            );
        }
        // 100% and 150% DPI: the monitor band fits between partition buttons
        // and version slot for every clock style, with the search box shown or
        // hidden, and the fixed-width line is centred in it.
        let formats = [monitor_bar::DateFormat::Dot, monitor_bar::DateFormat::YmdZh];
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
