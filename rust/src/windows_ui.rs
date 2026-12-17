#![cfg(windows)]

use crate::win32_host;
use crate::win32_shell;
use crate::win32_shortcut_review;
use crate::win32_system;
use crate::VERSION_LABEL;
use laideskla::config::{
    display_entry_name, list_workspace_entries, ConfigDocument, FenceInfo, WorkspaceEntry,
};
use laideskla::file_ops;
use laideskla::layout::DesktopLayout;
use laideskla::partitions::scan_block;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::c_void;
use std::fs;
use std::mem::zeroed;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;
use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, ClientToScreen, CreateFontW, CreatePen, CreateSolidBrush, DeleteObject,
    DrawTextW, Ellipse, EndPaint, FillRect, GetDC, GetSysColor, GetTextExtentPoint32W,
    InvalidateRect, ReleaseDC, SelectObject, SetBkColor, SetBkMode, SetTextColor,
    CLEARTYPE_QUALITY, COLOR_DESKTOP, DEFAULT_CHARSET, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT,
    DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, HBRUSH, HDC, HFONT, PAINTSTRUCT,
    TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForSystem, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    SetFocus, VK_DELETE, VK_DOWN, VK_ESCAPE, VK_F2, VK_LEFT, VK_RETURN, VK_RIGHT, VK_UP,
};
use windows_sys::Win32::UI::Shell::{
    SHGetFileInfoW, ShellExecuteW, ABN_POSCHANGED, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CallWindowProcW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DestroyMenu, DestroyWindow, DispatchMessageW, DrawIconEx, GetClientRect, GetCursorPos,
    GetMessageW, GetSystemMetrics, GetWindowTextLengthW, GetWindowTextW, KillTimer, PostMessageW,
    PostQuitMessage, RegisterClassW, SendMessageW, SetTimer, SetWindowLongPtrW, ShowWindow,
    TrackPopupMenu, TranslateMessage, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, DI_NORMAL,
    ES_AUTOHSCROLL, GWLP_WNDPROC, MF_CHECKED, MF_SEPARATOR, MF_STRING, MSG, SM_CXSCREEN, SW_HIDE,
    SW_SHOW, SW_SHOWNA, SW_SHOWNORMAL, WM_COMMAND, WM_CTLCOLOREDIT, WM_DESTROY, WM_DISPLAYCHANGE,
    WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_NCHITTEST, WM_PAINT, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_TIMER, WM_WINDOWPOSCHANGED,
    WS_CHILD, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

#[link(name = "user32")]
unsafe extern "system" {
    fn SetCapture(hwnd: HWND) -> HWND;
    fn ReleaseCapture() -> i32;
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

const BAR_HEIGHT_DIP: i32 = 28;
const BAR_BG: u32 = 0x0021_241e;
const BAR_BORDER: u32 = 0x003f_453a;
// Opaque COLORREF preblend: #63d0a3 at alpha 0x2e over BUTTON_IDLE (#2b332f).
const BUTTON_ACTIVE: u32 = 0x0044_4f35;
const BUTTON_IDLE: u32 = 0x002f_332b;
const TEXT_MAIN: u32 = 0x00ed_e9e8;
const TEXT_MUTED: u32 = 0x00a0_a89a;
// Font alignment with C# v1.4.3 (TopBarWindow.xaml / FolderBox.cs): WPF
// default family is Segoe UI with Microsoft YaHei UI fallback for CJK,
// 13 DIP bar text (12 DIP version / box labels), SemiBold for "Desktop"
// and the visible fence button. GDI font linking performs the same CJK
// substitution; CLEARTYPE_QUALITY matches WPF's antialiased rendering.
// Before v2.2.2 paint never selected a font, so TextOutW used the stock
// bitmap SYSTEM_FONT: pixelated, unscaled by DPI, no lock glyph.
const FONT_FACE: &str = "Segoe UI";
// WPF falls back to Segoe UI Symbol for the 🔒 lock glyph; GDI font
// linking instead gives it a double-width emoji advance that overflowed
// the fixed button width, so the lock is drawn separately in this face.
const FONT_SYMBOL_FACE: &str = "Segoe UI Symbol";
const FONT_NORMAL: i32 = 400;
const FONT_SEMIBOLD: i32 = 600;
const FONT_BAR_DIP: i32 = 13;
const FONT_SMALL_DIP: i32 = 12;
static FONT_CACHE: OnceLock<Mutex<HashMap<(u32, i32, i32, bool), usize>>> = OnceLock::new();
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
const WM_DIRECTORY_CHANGED: u32 = 0x8000 + 31;
const WM_DEFER_EMBED: u32 = 0x8000 + 32;
const CLASS_BAR: &str = "LaiDeskLaRustTopBarV22";
const CLASS_BOX: &str = "LaiDeskLaRustFenceBoxV22";
// Top-bar layout (DIP), mirroring C# v1.4.3 TopBarWindow.xaml:
// [dot Desktop][2][3][4]   [shortcut review]      version [search] [work] date/time
const BAR_BTN_X: i32 = 95;
const BAR_BTN_W: i32 = 76;
const BAR_BTN_STEP: i32 = 78;
const BAR_REVIEW_X: i32 = 357;
const BAR_REVIEW_W: i32 = 92;
const BAR_SEARCH_W: i32 = 210;
// 82 DIP fit the bitmap font; real 13 DIP text + lock needs ~90.
const BAR_WORK_W: i32 = 90;
const BAR_CLOCK_W: i32 = 138;
fn bar_dip_width(screen_width: i32, dpi: u32) -> i32 { screen_width * 96 / dpi as i32 }
fn bar_clock_x(screen_width: i32, dpi: u32) -> i32 { bar_dip_width(screen_width, dpi) - 12 - BAR_CLOCK_W }
fn bar_work_x(screen_width: i32, dpi: u32) -> i32 { bar_clock_x(screen_width, dpi) - 8 - BAR_WORK_W }
fn bar_search_x(screen_width: i32, dpi: u32) -> i32 { bar_work_x(screen_width, dpi) - 8 - BAR_SEARCH_W }
fn bar_block_at(x: i32, screen_width: i32, dpi: u32) -> u8 {
    if x >= scale(bar_work_x(screen_width, dpi), dpi)
        && x < scale(bar_work_x(screen_width, dpi) + BAR_WORK_W, dpi) { return 5; }
    if x >= scale(BAR_BTN_X, dpi) && x < scale(BAR_BTN_X + 3 * BAR_BTN_STEP, dpi) {
        return (2 + (x - scale(BAR_BTN_X, dpi)) / scale(BAR_BTN_STEP, dpi)) as u8;
    }
    0
}

#[derive(Clone)]
struct BoxState {
    hwnd: HWND,
    fence: FenceInfo,
    entries: Vec<WorkspaceEntry>,
    selected: Option<usize>,
    signature: u64,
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
    icon_cache: HashMap<String, usize>,
    icon_loading: HashSet<String>,
    missing_since: HashMap<u8, Instant>,
    watcher_handle: *mut c_void,
    shutting_down: bool,
    drag: Option<(u8, usize)>,
    drop_target: Option<(u8, usize, usize)>,
    search: String,
    search_hwnd: HWND,
}
// All access occurs on the UI thread (the mutex only makes callback access explicit).
// HWND is a raw Win32 handle and does not carry Rust thread-safety markers.
unsafe impl Send for AppState {}
static STATE: OnceLock<Mutex<AppState>> = OnceLock::new();
static SEARCH_OLD_PROC: OnceLock<isize> = OnceLock::new();
static SEARCH_BRUSH: OnceLock<usize> = OnceLock::new();
fn state() -> &'static Mutex<AppState> {
    STATE.get().expect("window state initialized")
}

pub fn run(mut config: ConfigDocument) -> Result<(), String> {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let dpi = unsafe { GetDpiForSystem() }.max(96);
    let width = unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(800);
    let bottom = work_area_bottom(width);
    let bar_height = scale(BAR_HEIGHT_DIP, dpi);
    let root = config.partition_root_or_default();
    match config.ensure_first_run(&root) {
        Ok(created) if !created.is_empty() => {
            log_error(&format!("first run: created {} default partition(s) under {}", created.len(), root.display()));
        }
        Ok(_) => {}
        Err(error) => log_error(&format!("first run bootstrap failed: {error}")),
    }
    let config_source = config
        .source()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "<unavailable>".to_owned());
    log_error(&format!(
        "startup: config={config_source} root={} dpi={dpi} screen={}x{} bar_height={bar_height}",
        root.display(),
        width,
        bottom
    ));
    let callback = unsafe { win32_host::register_appbar_message()? };
    let mut boxes = HashMap::new();
    for block in 2..=5 {
        let parts = match scan_block(&root, block) {
            Ok(parts) => parts,
            Err(error) => {
                log_error(&format!(
                    "startup scan failed: block {block} root={} error={error}",
                    root.display()
                ));
                continue;
            }
        };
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
            boxes.insert(
                block,
                BoxState {
                    hwnd: null_mut(),
                    entries: list_workspace_entries(&fence.path),
                    selected: None,
                    signature: 0,
                    fence,
                },
            );
        }
    }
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
            icon_cache: HashMap::new(),
            icon_loading: HashSet::new(),
            missing_since: HashMap::new(),
            watcher_handle: null_mut(),
            shutting_down: false,
            drag: None,
            drop_target: None,
            search: String::new(),
            search_hwnd: null_mut(),
        }))
        .map_err(|_| "window state was already initialized".to_owned())?;
    unsafe { message_loop() }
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

unsafe fn message_loop() -> Result<(), String> {
    log_error("stage: message_loop entry");
    let instance = GetModuleHandleW(null());
    if instance.is_null() {
        return Err("GetModuleHandleW failed".into());
    }
    register_class(instance, CLASS_BAR, Some(topbar_proc))?;
    register_class(instance, CLASS_BOX, Some(box_proc))?;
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
    {
        state().lock().unwrap().bar_hwnd = bar;
    }
    let root = state().lock().unwrap().root.clone();
    match start_directory_watcher(&root, bar) {
        Ok(handle) => state().lock().unwrap().watcher_handle = handle,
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
    let (dpi, screen_width) = { let s = state().lock().unwrap(); (s.dpi, s.screen_width) };
    let edit = CreateWindowExW(
        0,
        wide("EDIT").as_ptr(),
        wide("").as_ptr(),
        WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL as u32,
        scale(bar_search_x(screen_width, dpi), dpi),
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
        // WM_SETFONT with the same 13 DIP UI font as the bar text (C#
        // SearchBox FontSize 13); DEFAULT_GUI_FONT was smaller and a
        // different face from everything around it.
        SendMessageW(
            edit,
            0x0030,
            ui_font(dpi, FONT_BAR_DIP, FONT_NORMAL) as usize,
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
    log_error("stage: create_boxes");
    create_boxes(instance)?;
    log_error("stage: before appbar");
    if show_bar {
        win32_host::register_appbar(bar, width, height, callback)?;
        state().lock().unwrap().appbar_registered = true;
    }
    log_error("stage: after appbar");
    let embedded = ensure_embedded(true)?;
    log_error(&format!(
        "startup: Explorer desktop view embedded={embedded}"
    ));
    ShowWindow(bar, if show_bar { SW_SHOW } else { SW_HIDE });
    InvalidateRect(bar, null(), 1);
    if !edit.is_null() {
        ShowWindow(edit, SW_SHOW);
        InvalidateRect(edit, null(), 1);
    }
    log_error("stage: tray");
    win32_system::add_tray_icon(bar)?;
    SetTimer(bar, TIMER_REFRESH, 1000, None);
    log_error("stage: message loop");
    let mut msg: MSG = zeroed();
    while GetMessageW(&mut msg, null_mut_hwnd(), 0, 0) > 0 {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    Ok(())
}

unsafe fn create_boxes(instance: HINSTANCE) -> Result<(), String> {
    let blocks: Vec<u8> = (2..=5).collect();
    for block in blocks {
        if let Err(error) = create_box_for_block(instance, block) {
            log_error(&error);
        }
    }
    Ok(())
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
    ShowWindow(hwnd, if visible { SW_SHOWNA } else { SW_HIDE });
    log_error(&format!(
        "box window: block {block} hwnd={hwnd:p} visible={visible}"
    ));
    if let Err(error) = win32_shell::register_drop_target(hwnd, drop_callback) {
        log_error(&format!("register drop target for block {block}: {error}"));
    }
    Ok(())
}

unsafe fn ensure_embedded(force: bool) -> Result<bool, String> {
    let def = win32_host::find_def_view();
    if def.is_null() {
        return Ok(false);
    }
    let old = {
        let s = state().lock().unwrap();
        s.defview_hwnd
    };
    let _ = force;
    let _ = old;
    // Always re-embed: Explorer raises SysListView32 above the boxes after
    // startup/refresh, so HWND_TOP must be reasserted every refresh tick
    // (C# ZoneOverlay does the same topmost check).
    for block in 2..=5 {
        let Some((hwnd, rect)) = ({
            let s = state().lock().unwrap();
            s.boxes
                .get(&block)
                .filter(|b| !b.hwnd.is_null())
                .map(|b| (b.hwnd, s.layout.rect(block).unwrap()))
        }) else {
            continue;
        };
        win32_host::embed_in_def_view(hwnd, def, rect.left, rect.top, rect.width(), rect.height())?;
    }
    state().lock().unwrap().defview_hwnd = def;
    Ok(true)
}

unsafe fn refresh_all() {
    let (root, old_bottom, dpi, width) = {
        let s = state().lock().unwrap();
        (s.root.clone(), s.work_bottom, s.dpi, s.screen_width)
    };
    let bottom = work_area_bottom(width);
    if bottom != old_bottom {
        let mut s = state().lock().unwrap();
        s.work_bottom = bottom;
        s.layout = DesktopLayout::primary(width, s.bar_height, bottom, dpi);
    }
    for block in 2..=5 {
        let mut parts = match scan_block(&root, block) {
            Ok(parts) => parts,
            Err(error) => {
                log_error(&format!("partition scan block {block}: {error}"));
                continue;
            }
        };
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
        let (create_window, config_changed) = {
            let mut s = state().lock().unwrap();
            s.missing_since.remove(&block);
            let columns = s.layout.columns(block);
            let positions = config_positions_for_sub(&s.config, block, part.id.sub);
            let mut changed_fence = None;
            let result = if let Some(b) = s.boxes.get_mut(&block) {
                let binding_changed = b.fence.sub != part.id.sub
                    || b.fence.path != part.path
                    || b.fence.title != part.title;
                if b.fence.sub != part.id.sub {
                    b.fence.item_positions = positions;
                }
                b.fence.sub = part.id.sub;
                b.fence.path = part.path.clone();
                b.fence.title = part.title.clone();
                let mut entries = list_workspace_entries(&part.path);
                sort_entries_by_positions(&mut entries, &b.fence.item_positions, columns);
                let signature = entry_signature(&entries);
                if signature != b.signature || entries != b.entries {
                    let selected_name = b
                        .selected
                        .and_then(|i| b.entries.get(i))
                        .map(|entry| entry.name.clone());
                    b.entries = entries;
                    b.selected = selected_name.and_then(|name| {
                        b.entries.iter().position(|entry| entry.name == name)
                    });
                    b.signature = signature;
                    if !b.hwnd.is_null() {
                        InvalidateRect(b.hwnd, null(), 0);
                    }
                }
                if binding_changed {
                    changed_fence = Some(b.fence.clone());
                }
                (b.hwnd.is_null(), binding_changed)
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
                        fence,
                        entries,
                        selected: None,
                        signature,
                    },
                );
                (true, true)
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
) -> Result<*mut c_void, String> {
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
        3,           // OPEN_EXISTING
        0x0200_0000, // FILE_FLAG_BACKUP_SEMANTICS
        null_mut(),
    );
    if handle.is_null() || handle as isize == -1 {
        return Err(format!(
            "could not open {} for notifications",
            root.display()
        ));
    }
    let handle_value = handle as usize;
    let owner_value = owner as usize;
    std::thread::spawn(move || {
        let directory = handle_value as *mut c_void;
        let window = owner_value as HWND;
        let mut buffer = [0u8; 16 * 1024];
        loop {
            let mut bytes = 0u32;
            let result = ReadDirectoryChangesW(
                directory,
                buffer.as_mut_ptr() as *mut c_void,
                buffer.len() as u32,
                1,
                0x0001 | 0x0002 | 0x0004 | 0x0008 | 0x0010 | 0x0100,
                &mut bytes,
                null_mut(),
                None,
            );
            if result == 0 {
                break;
            }
            if bytes > 0 {
                PostMessageW(window, WM_DIRECTORY_CHANGED, 0, 0);
            }
        }
    });
    Ok(handle)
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
    let callback = state().lock().unwrap().appbar_callback;
    if msg == win32_system::TRAY_MESSAGE {
        let dividers_shown = state().lock().unwrap().config.show_dividers();
        match win32_system::tray_action(hwnd, lp as u32, dividers_shown) {
            win32_system::TrayAction::ToggleBar => toggle_bar(hwnd),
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
            win32_system::TrayAction::Exit => {
                DestroyWindow(hwnd);
            }
            win32_system::TrayAction::None => {}
        }
        return 0;
    }
    if msg == callback && lp as u32 == ABN_POSCHANGED {
        // Explorer delivers this via SendMessage, possibly reentrantly from
        // inside SHAppBarMessage/SetWindowPos. Embedding inline re-enters
        // window creation/positioning and the state mutex; defer to the loop.
        PostMessageW(hwnd, WM_DEFER_EMBED, 0, 0);
        return 0;
    }
    if msg == WM_DEFER_EMBED {
        let _ = ensure_embedded(true);
        return 0;
    }
    match msg {
        WM_CTLCOLOREDIT => {
            let dc = wp as HDC;
            SetTextColor(dc, TEXT_MAIN);
            SetBkColor(dc, BUTTON_IDLE);
            let brush = *SEARCH_BRUSH.get_or_init(|| CreateSolidBrush(BUTTON_IDLE) as usize);
            brush as HBRUSH as LRESULT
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
            let (dpi, root) = {
                let s = state().lock().unwrap();
                (s.dpi, s.root.clone())
            };
            if x >= scale(BAR_REVIEW_X, dpi) && x < scale(BAR_REVIEW_X + BAR_REVIEW_W, dpi) {
                if let Err(e) = win32_shortcut_review::review_shortcuts(hwnd, &root) {
                    log_error(&format!("shortcut review: {e}"));
                }
            } else {
                toggle_from_bar(hwnd, x);
            }
            0
        }
        WM_RBUTTONUP => {
            bar_menu(
                hwnd,
                (lp as u32 & 0xffff) as i16 as i32,
                ((lp as u32 >> 16) & 0xffff) as i16 as i32,
            );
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
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
            refresh_all();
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
            win32_system::remove_tray_icon(hwnd);
            let (registered, width, height, callback, children, icons, watcher) = {
                let mut s = state().lock().unwrap();
                s.shutting_down = true;
                let children = s.boxes.values().map(|b| b.hwnd).collect::<Vec<_>>();
                let icons = s.icon_cache.values().copied().collect::<Vec<_>>();
                s.icon_cache.clear();
                let watcher = s.watcher_handle;
                s.watcher_handle = null_mut();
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
                )
            };
            if !watcher.is_null() {
                CancelIoEx(watcher, null_mut());
                CloseHandle(watcher);
            }
            if registered {
                win32_host::remove_appbar(hwnd, width, height, callback);
            }
            for child in children {
                if !child.is_null() {
                    DestroyWindow(child);
                }
            }
            for icon in icons {
                DestroyIcon(icon as _);
            }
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
        show_search_results(owner);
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
            let dpi = state().lock().unwrap().dpi;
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
                    TEXT_MUTED,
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
                    TEXT_MUTED,
                    dpi,
                    FONT_SMALL_DIP,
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
        WM_PAINT => {
            paint_box(hwnd, block);
            0
        }
        WM_LBUTTONDOWN => {
            select_at(block, hwnd, lp);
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
            let drag = {
                let mut s = state().lock().unwrap();
                s.drop_target = None;
                s.drag.take()
            };
            if let Some((b, i)) = drag {
                if b == block {
                    reorder_to_cell(block, hwnd, i, lp);
                }
            }
            0
        }
        WM_MOUSEMOVE => {
            if wp & 1 != 0 {
                let x = (lp as u32 & 0xffff) as i16 as i32;
                let y = ((lp as u32 >> 16) & 0xffff) as i16 as i32;
                update_drop_target(block, hwnd, x, y);
                start_drag_if_needed(block, hwnd, x, y);
            }
            0
        }
        WM_RBUTTONUP => {
            context_at(block, hwnd, lp);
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
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe fn select_at(block: u8, hwnd: HWND, lp: LPARAM) {
    let x = (lp as u32 & 0xffff) as i16 as i32;
    let y = ((lp as u32 >> 16) & 0xffff) as i16 as i32;
    let Some(i) = hit_index(block, hwnd, x, y) else {
        if let Some(b) = state().lock().unwrap().boxes.get_mut(&block) {
            b.selected = None;
            InvalidateRect(hwnd, null(), 0);
        }
        return;
    };
    {
        let mut s = state().lock().unwrap();
        let cols = s.layout.columns(block);
        let cell = s.boxes.get(&block).and_then(|b| {
            assigned_cells(&b.entries, &b.fence.item_positions, cols)
                .get(i)
                .copied()
        });
        if let Some(b) = s.boxes.get_mut(&block) {
            b.selected = Some(i);
        }
        s.drag = Some((block, i));
        s.drop_target = cell.map(|(c, r)| (block, c, r));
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
    if key == VK_ESCAPE {
        if let Some(b) = state().lock().unwrap().boxes.get_mut(&block) {
            b.selected = None;
            InvalidateRect(hwnd, null(), 0);
        }
        return;
    }
    let sel = state()
        .lock()
        .unwrap()
        .boxes
        .get(&block)
        .and_then(|b| b.selected);
    let Some(i) = sel else { return };
    if key == VK_RETURN {
        let e = state().lock().unwrap().boxes.get(&block).unwrap().entries[i].clone();
        let p = state()
            .lock()
            .unwrap()
            .boxes
            .get(&block)
            .unwrap()
            .fence
            .path
            .join(e.name);
        let w = wide(&p.to_string_lossy());
        ShellExecuteW(
            hwnd,
            wide("open").as_ptr(),
            w.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        );
    } else if key == VK_DELETE {
        let (p, _) = selected_path(block);
        if let Err(e) = win32_shell::delete_to_recycle_bin(&p) {
            log_error(&format!("delete: {e}"));
        }
        refresh_all();
    } else if key == VK_F2 {
        rename_selected(block, hwnd);
    } else if key == VK_LEFT || key == VK_RIGHT || key == VK_UP || key == VK_DOWN {
        move_selection(block, key);
    }
}
unsafe fn context_at(block: u8, hwnd: HWND, lp: LPARAM) {
    let x = (lp as u32 & 0xffff) as i16 as i32;
    let y = ((lp as u32 >> 16) & 0xffff) as i16 as i32;
    let Some(i) = hit_index(block, hwnd, x, y) else {
        blank_context_menu(block, hwnd, x, y);
        return;
    };
    let (p, sx, sy) = {
        let s = state().lock().unwrap();
        let b = s.boxes.get(&block).unwrap();
        (b.fence.path.join(&b.entries[i].name), x, y)
    };
    let mut screen = windows_sys::Win32::Foundation::POINT { x: sx, y: sy };
    if ClientToScreen(hwnd, &mut screen) == 0 {
        log_error("ClientToScreen failed for context menu");
        return;
    }
    let a = win32_shell::show_item_context_menu(hwnd, &p, screen.x, screen.y);
    match a {
        Ok(win32_shell::ShellMenuAction::MoveBack) => {
            if let Err(e) = file_ops::move_into(&p, desktop_fallback()) {
                log_error(&format!("move back: {e}"));
            }
            refresh_all();
        }
        Ok(win32_shell::ShellMenuAction::Reveal) => {
            let _ = win32_shell::reveal_in_explorer(&p);
        }
        Err(e) => log_error(&e),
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
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    AppendMenuW(menu, MF_STRING, 1, wide("打开此分区文件夹").as_ptr());
    AppendMenuW(menu, MF_STRING, 2, wide("隐藏此分区").as_ptr());
    let mut point = windows_sys::Win32::Foundation::POINT { x, y };
    if ClientToScreen(hwnd, &mut point) == 0 {
        DestroyMenu(menu);
        return;
    }
    let selected = TrackPopupMenu(menu, 0x0100 | 0x0002, point.x, point.y, 0, hwnd, null());
    DestroyMenu(menu);
    match selected {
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
    let Some(cell) = hit_cell(block, x, y) else {
        return;
    };
    let dir = match state().lock().unwrap().boxes.get(&block) {
        Some(b) => b.fence.path.clone(),
        None => return,
    };
    for src in paths {
        let r = if copy {
            file_ops::copy_into(&src, &dir)
        } else {
            file_ops::move_into(&src, &dir)
        };
        match r {
            Ok(result) => {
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
                    let mut cells =
                        assigned_cells(&b.entries, &b.fence.item_positions, cols);
                    let target = (cell.column, cell.row);
                    let mut positions: BTreeMap<String, String> = b
                        .entries
                        .iter()
                        .zip(cells.iter())
                        .map(|(entry, &(c, r))| {
                            (entry.name.clone(), format!("{c},{r}"))
                        })
                        .collect();
                    if let Some(occupant) =
                        cells.iter().position(|&c| c == target)
                    {
                        if b.entries[occupant].name != key {
                            let mut occupied: HashSet<(usize, usize)> =
                                cells.iter().copied().collect();
                            occupied.insert(target);
                            let mut row = 0usize;
                            let free = loop {
                                match (0..cols)
                                    .find(|&c| !occupied.contains(&(c, row)))
                                {
                                    Some(c) => break (c, row),
                                    None => row += 1,
                                }
                            };
                            cells[occupant] = free;
                            positions.insert(
                                b.entries[occupant].name.clone(),
                                format!("{},{}", free.0, free.1),
                            );
                        }
                    }
                    positions.insert(key, format!("{},{}", cell.column, cell.row));
                    b.fence.item_positions = positions.clone();
                    (b.fence.sub, positions)
                } else {
                    continue;
                };
                s.config.set_item_positions(block, sub, &pos);
                let _ = s.config.save();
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
    let path = {
        let mut s = state().lock().unwrap();
        let Some((drag_block, index)) = s.drag else {
            return;
        };
        if drag_block != block {
            return;
        }
        let Some(b) = s.boxes.get(&block) else {
            return;
        };
        let Some(entry) = b.entries.get(index) else {
            return;
        };
        let path = b.fence.path.join(&entry.name);
        s.drag = None;
        s.drop_target = None;
        path
    };
    ReleaseCapture();
    if let Err(e) = win32_shell::start_drag_files(hwnd, &[path]) {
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
    let Some(b) = s.boxes.get_mut(&block) else {
        return;
    };
    if index >= b.entries.len() {
        return;
    }
    // C# IconLayout.MoveToCell: empty target cell is a valid drop (the
    // old Rust code rejected target >= entries.len(), so dragging an
    // icon to any empty cell silently did nothing); an occupied target
    // swaps cells with the occupant. All other cells keep their saved
    // sparse positions instead of being compacted to index order.
    let mut cells = assigned_cells(&b.entries, &b.fence.item_positions, cols);
    let from = cells[index];
    let target = (cell.column, cell.row);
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

unsafe fn move_selection(block: u8, key: u16) {
    let mut s = state().lock().unwrap();
    let cols = s.layout.columns(block);
    let rows = s.layout.visible_rows(block, s.dpi);
    let Some(b) = s.boxes.get_mut(&block) else {
        return;
    };
    let Some(i) = b.selected else { return };
    if i >= b.entries.len() {
        return;
    }
    let mut cells = assigned_cells(&b.entries, &b.fence.item_positions, cols);
    let (col, row) = cells[i];
    let target = if key == VK_LEFT {
        col.checked_sub(1).map(|c| (c, row))
    } else if key == VK_RIGHT {
        (col + 1 < cols).then_some((col + 1, row))
    } else if key == VK_UP {
        row.checked_sub(1).map(|r| (col, r))
    } else {
        (row + 1 < rows).then_some((col, row + 1))
    };
    let Some(target) = target else { return };
    if let Some(occupant) = cells.iter().position(|&c| c == target).filter(|&j| j != i) {
        cells[occupant] = (col, row);
    }
    cells[i] = target;
    let map: BTreeMap<String, String> = b
        .entries
        .iter()
        .zip(cells.iter())
        .map(|(entry, &(c, r))| (entry.name.clone(), format!("{c},{r}")))
        .collect();
    b.fence.item_positions = map.clone();
    let sub = b.fence.sub;
    let hwnd = b.hwnd;
    s.config.set_item_positions(block, sub, &map);
    let _ = s.config.save();
    drop(s);
    if !hwnd.is_null() {
        InvalidateRect(hwnd, null(), 0);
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
    fill(
        dc,
        RECT {
            left: 0,
            top: 0,
            right: s.screen_width,
            bottom: s.bar_height,
        },
        BAR_BG,
    );
    SetBkMode(dc, TRANSPARENT as i32);
    // green dot + Desktop (C# left cluster)
    {
        let brush = CreateSolidBrush(0x00a3_d063);
        let pen = CreatePen(0, 1, 0x00a3_d063);
        let old_brush = SelectObject(dc, brush as _);
        let old_pen = SelectObject(dc, pen as _);
        Ellipse(dc, scale(10, s.dpi), scale(9, s.dpi), scale(20, s.dpi), scale(19, s.dpi));
        SelectObject(dc, old_brush);
        SelectObject(dc, old_pen);
        DeleteObject(brush);
        DeleteObject(pen);
    }
    text(
        dc,
        RECT {
            left: scale(27, s.dpi),
            top: 0,
            right: scale(BAR_BTN_X - 8, s.dpi),
            bottom: s.bar_height,
        },
        "来桌面啦",
        TEXT_MAIN,
        s.dpi,
        FONT_BAR_DIP,
        FONT_SEMIBOLD,
        DT_LEFT,
    );
    for (idx, block) in [2u8, 3, 4].iter().enumerate() {
        let x = BAR_BTN_X + idx as i32 * BAR_BTN_STEP;
        let label = s.boxes.get(block).map(|b| {
            format!("{}{}", b.fence.title, if b.fence.locked { " 🔒" } else { "" })
        }).unwrap_or_else(|| format!("分区{block}"));
        draw_button(dc, scale(x, s.dpi), scale(3, s.dpi), scale(BAR_BTN_W, s.dpi),
            scale(22, s.dpi), &label,
            s.boxes.get(block).map(|b| !b.fence.hidden).unwrap_or(false), s.dpi);
    }
    draw_button(dc, scale(BAR_REVIEW_X, s.dpi), scale(3, s.dpi), scale(BAR_REVIEW_W, s.dpi),
        scale(22, s.dpi), "快捷方式复查", false, s.dpi);
    // right cluster: version, search (EDIT child), work, date/time
    // Version: 12 DIP muted, right-aligned 8 DIP before the search box
    // (C# Margin 0,0,8,0); real-font width ~32 DIP fits the 48 DIP slot.
    text(
        dc,
        RECT {
            left: scale(bar_search_x(s.screen_width, s.dpi) - 48, s.dpi),
            top: 0,
            right: scale(bar_search_x(s.screen_width, s.dpi) - 8, s.dpi),
            bottom: s.bar_height,
        },
        VERSION_LABEL,
        TEXT_MUTED,
        s.dpi,
        FONT_SMALL_DIP,
        FONT_NORMAL,
        DT_RIGHT,
    );
    let b5 = s.boxes.get(&5);
    let label = b5.map(|b| format!("{}{}", b.fence.title,
        if b.fence.locked { " 🔒" } else { "" })).unwrap_or_else(|| "工作分区".into());
    draw_button(dc, scale(bar_work_x(s.screen_width, s.dpi), s.dpi), scale(3, s.dpi),
        scale(BAR_WORK_W, s.dpi), scale(22, s.dpi), &label,
        b5.map(|b| !b.fence.hidden).unwrap_or(false), s.dpi);
    // Clock: 13 DIP, right-aligned to the 12 DIP right margin; real-font
    // width ~122 DIP fits the 138 DIP slot (bitmap font measured ~105).
    text(
        dc,
        RECT {
            left: scale(bar_clock_x(s.screen_width, s.dpi), s.dpi),
            top: 0,
            right: s.screen_width - scale(12, s.dpi),
            bottom: s.bar_height,
        },
        &chrono_like_clock(),
        TEXT_MAIN,
        s.dpi,
        FONT_BAR_DIP,
        FONT_NORMAL,
        DT_RIGHT,
    );
    fill(
        dc,
        RECT {
            left: 0,
            top: s.bar_height - 1,
            right: s.screen_width,
            bottom: s.bar_height,
        },
        BAR_BORDER,
    );
    EndPaint(hwnd, &p);
}
fn request_icon_load(block: u8, key: String, path: PathBuf, dpi: u32) {
    std::thread::spawn(move || {
        // Serialize shell icon extraction (C# used a 4-wide gate):
        // parallel SHGetFileInfo calls right after startup returned
        // generic icons for some shortcuts.
        static ICON_GATE: Mutex<()> = Mutex::new(());
        let _gate = ICON_GATE.lock().unwrap();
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
        let (window, discard) = {
            let Some(state) = STATE.get() else {
                if let Some(icon) = icon {
                    unsafe { DestroyIcon(icon as _) };
                }
                return;
            };
            let mut state = state.lock().unwrap();
            state.icon_loading.remove(&key);
            if state.shutting_down {
                (null_mut(), icon)
            } else if let Some(icon) = icon {
                state.icon_cache.insert(key, icon);
                (
                    state
                        .boxes
                        .get(&block)
                        .map(|fence| fence.hwnd)
                        .unwrap_or(null_mut()),
                    None,
                )
            } else {
                (null_mut(), None)
            }
        };
        if let Some(icon) = discard {
            unsafe { DestroyIcon(icon as _) };
        }
        if !window.is_null() {
            unsafe { InvalidateRect(window, null(), 0) };
        }
    });
}

unsafe fn paint_box(hwnd: HWND, block: u8) {
    let mut p: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(hwnd, &mut p);
    let (entries, fence, layout, dpi, sel, drop_target, cache, show_dividers) = {
        let s = state().lock().unwrap();
        (
            s.boxes
                .get(&block)
                .map(|b| b.entries.clone())
                .unwrap_or_default(),
            s.boxes.get(&block).map(|b| b.fence.clone()),
            s.layout,
            s.dpi,
            s.boxes.get(&block).and_then(|b| b.selected),
            s.drop_target
                .filter(|(target_block, _, _)| *target_block == block)
                .map(|(_, c, r)| (c, r)),
            s.icon_cache.clone(),
            s.config.show_dividers(),
        )
    };
    let mut cr: RECT = zeroed();
    GetClientRect(hwnd, &mut cr);
    fill(dc, cr, GetSysColor(COLOR_DESKTOP));
    SetBkMode(dc, TRANSPARENT as i32);
    let Some(fence) = fence else {
        EndPaint(hwnd, &p);
        return;
    };
    let cols = layout.columns(block);
    let rows = layout.visible_rows(block, dpi);
    // Saved sparse cells (C# IconLayout.Assign), not compacted index
    // order: an icon saved at (5,3) must paint there, and empty cells
    // stay empty so they can be drop targets.
    let cells = assigned_cells(&entries, &fence.item_positions, cols);
    if let Some((c, r)) = drop_target {
        if r < rows {
            fill(
                dc,
                RECT {
                    left: c as i32 * layout.cell_width_px,
                    top: r as i32 * layout.cell_height_px,
                    right: (c as i32 + 1) * layout.cell_width_px,
                    bottom: (r as i32 + 1) * layout.cell_height_px,
                },
                0x003f_735f,
            );
        }
    }
    for (i, e) in entries.iter().enumerate() {
        let (col, row) = cells[i];
        if row >= rows {
            continue;
        }
        let x = col as i32 * layout.cell_width_px;
        let y = row as i32 * layout.cell_height_px;
        if Some(i) == sel && Some((col, row)) != drop_target {
            fill(
                dc,
                RECT {
                    left: x,
                    top: y,
                    right: x + layout.cell_width_px,
                    bottom: y + layout.cell_height_px,
                },
                0x0050_6c5e,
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
        let icon = cache.get(&key).copied();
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
                h as *mut c_void,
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
                left: x + 2,
                top: y + scale(53, dpi),
                right: x + layout.cell_width_px - 2,
                bottom: y + layout.cell_height_px - scale(2, dpi),
            },
            &display_entry_name(&e.name),
            dpi,
        );
    }
    if show_dividers {
        // C# FolderBox border: 1 DIP, white at alpha 0x66 over the desktop
        // colour. GDI has no alpha brush here, so blend against
        // COLOR_DESKTOP (the box background) and frame the client rect;
        // adjacent visible boxes share an edge, giving the zone dividers.
        let bg = GetSysColor(COLOR_DESKTOP);
        let blend = |c: u32| (0x66 * 255 + 0x99 * c) / 255;
        let color = blend(bg & 0xff)
            | (blend((bg >> 8) & 0xff) << 8)
            | (blend((bg >> 16) & 0xff) << 16);
        let t = scale(1, dpi).max(1);
        fill(dc, RECT { left: cr.left, top: cr.top, right: cr.right, bottom: cr.top + t }, color);
        fill(dc, RECT { left: cr.left, top: cr.bottom - t, right: cr.right, bottom: cr.bottom }, color);
        fill(dc, RECT { left: cr.left, top: cr.top, right: cr.left + t, bottom: cr.bottom }, color);
        fill(dc, RECT { left: cr.right - t, top: cr.top, right: cr.right, bottom: cr.bottom }, color);
    }
    EndPaint(hwnd, &p);
}

unsafe fn toggle_bar(hwnd: HWND) {
    if hwnd.is_null() {
        return;
    }
    let (registered, width, height, callback) = {
        let s = state().lock().unwrap();
        (
            s.appbar_registered,
            s.screen_width,
            s.bar_height,
            s.appbar_callback,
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
        ShowWindow(hwnd, SW_SHOW);
    }
    let _ = ensure_embedded(true);
}

unsafe fn toggle_from_bar(hwnd: HWND, x: i32) {
    let (dpi, width) = { let s = state().lock().unwrap(); (s.dpi, s.screen_width) };
    let block = bar_block_at(x, width, dpi);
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
        if !h.is_null() {
            ShowWindow(h, if visible { SW_SHOWNA } else { SW_HIDE });
        }
        if !hwnd.is_null() {
            InvalidateRect(hwnd, null(), 0);
        }
    }
}
unsafe fn bar_menu(hwnd: HWND, x: i32, y: i32) {
    let (dpi, width, root) = {
        let s = state().lock().unwrap();
        (s.dpi, s.screen_width, s.root.clone())
    };
    let block = bar_block_at(x, width, dpi);
    if block == 0 { return; }
    let parts = scan_block(&root, block).unwrap_or_default();
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    for (i, part) in parts.iter().enumerate() {
        let selected = state()
            .lock()
            .unwrap()
            .boxes
            .get(&block)
            .map(|b| b.fence.sub == part.id.sub)
            .unwrap_or(false);
        let flags = MF_STRING | if selected { MF_CHECKED } else { 0 };
        let label = format!("{}.{} {}", block, part.id.sub, part.title);
        AppendMenuW(menu, flags, 1000 + i, wide(&label).as_ptr());
    }
    AppendMenuW(menu, MF_SEPARATOR, 0, wide("").as_ptr());
    AppendMenuW(menu, MF_STRING, 2000, wide("锁定/解锁").as_ptr());
    let mut pt = windows_sys::Win32::Foundation::POINT { x, y };
    if ClientToScreen(hwnd, &mut pt) == 0 {
        DestroyMenu(menu);
        return;
    }
    let chosen = TrackPopupMenu(menu, 0x0100 | 0x0002, pt.x, pt.y, 0, hwnd, null());
    DestroyMenu(menu);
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
    let (f, box_hwnd) = {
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
        (b.fence.clone(), b.hwnd)
    };
    s.config
        .update_fence(block, f.sub, &f.title, &f.path, f.hidden, f.locked);
    if let Err(e) = s.config.save() {
        log_error(&format!("config save: {e}"));
    }
    drop(s);
    if !box_hwnd.is_null() {
        ShowWindow(box_hwnd, if !f.hidden { SW_SHOWNA } else { SW_HIDE });
        InvalidateRect(box_hwnd, null(), 0);
    }
    InvalidateRect(hwnd, null(), 0);
}

unsafe fn show_search_results(owner: HWND) {
    let (query, root, desktop) = {
        let s = state().lock().unwrap();
        (
            s.search.trim().to_lowercase(),
            s.root.clone(),
            desktop_fallback(),
        )
    };
    if query.is_empty() {
        return;
    }
    let mut records = Vec::<(PathBuf, String)>::new();
    let mut dirs = vec![desktop];
    if let Some(public) = std::env::var_os("PUBLIC") {
        dirs.push(PathBuf::from(public).join("Desktop"));
    }
    for block in 2..=5 {
        for part in scan_block(&root, block).unwrap_or_default() {
            dirs.push(part.path);
        }
    }
    for dir in dirs {
        for entry in list_workspace_entries(&dir) {
            let path = dir.join(&entry.name);
            let hay = format!(
                "{} {}",
                display_entry_name(&entry.name),
                path.to_string_lossy()
            )
            .to_lowercase();
            if hay.contains(&query) {
                records.push((path, display_entry_name(&entry.name)));
            }
        }
    }
    if records.is_empty() {
        return;
    }
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    for (i, (_, name)) in records.iter().take(64).enumerate() {
        AppendMenuW(menu, MF_STRING, 3000 + i, wide(name).as_ptr());
    }
    let mut pt = windows_sys::Win32::Foundation::POINT {
        x: 0,
        y: scale(30, state().lock().unwrap().dpi),
    };
    ClientToScreen(owner, &mut pt);
    let picked = TrackPopupMenu(menu, 0x0100 | 0x0002, pt.x, pt.y, 0, owner, null());
    DestroyMenu(menu);
    if picked >= 3000 {
        if let Some((path, _)) = records.get((picked - 3000) as usize) {
            let w = wide(&path.to_string_lossy());
            if ShellExecuteW(
                owner,
                wide("open").as_ptr(),
                w.as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL,
            ) as isize
                <= 32
            {
                log_error(&format!("search open failed: {}", path.display()));
            }
        }
    }
}

fn hit_cell(block: u8, x: i32, y: i32) -> Option<laideskla::layout::GridCell> {
    let s = state().lock().unwrap();
    s.layout.hit_test(block, x, y, s.dpi)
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
unsafe fn selected_path(block: u8) -> (PathBuf, usize) {
    selected_path_opt(block).unwrap_or((PathBuf::new(), 0))
}
unsafe fn selected_path_opt(block: u8) -> Option<(PathBuf, usize)> {
    let s = state().lock().unwrap();
    let b = s.boxes.get(&block)?;
    let i = b.selected?;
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
fn chrono_like_clock() -> String {
    let mut local: WinSystemTime = unsafe { zeroed() };
    unsafe { GetLocalTime(&mut local) };
    let week = ["周日","周一","周二","周三","周四","周五","周六"][(local.day_of_week % 7) as usize];
    format!("{}月{}日 {} {:02}:{:02}", local.month, local.day, week, local.hour, local.minute)
}
fn log_error(s: &str) {
    let p = std::env::var_os("TEMP")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("LaiDeskLa-rust-ui.log");
    let _ = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(p)
        .and_then(|mut f| {
            use std::io::Write;
            writeln!(f, "{s}")
        });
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
) {
    if active {
        fill(dc, RECT { left: x, top: y, right: x + w, bottom: y + h }, BUTTON_ACTIVE);
    }
    // C# BarButton: Padding 9,3, FontSize 13, SemiBold while visible.
    let weight = if active { FONT_SEMIBOLD } else { FONT_NORMAL };
    let (title, locked) = match label.strip_suffix(" 🔒") {
        Some(title) => (title, true),
        None => (label, false),
    };
    text(
        dc,
        RECT {
            left: x + scale(9, dpi),
            top: y,
            right: x + w,
            bottom: y + h,
        },
        title,
        TEXT_MAIN,
        dpi,
        FONT_BAR_DIP,
        weight,
        DT_LEFT,
    );
    if locked {
        // Measure the title, then draw the lock in Segoe UI Symbol
        // (WPF's fallback) instead of the double-width emoji advance.
        let old_font = SelectObject(dc, ui_font(dpi, FONT_BAR_DIP, weight) as _);
        let wide_title: Vec<u16> = title.encode_utf16().collect();
        let mut extent: SIZE = zeroed();
        GetTextExtentPoint32W(
            dc,
            wide_title.as_ptr(),
            wide_title.len() as i32,
            &mut extent,
        );
        SelectObject(dc, old_font);
        let lock_x = x + scale(9, dpi) + extent.cx + scale(4, dpi);
        text_face(
            dc,
            RECT {
                left: lock_x,
                top: y,
                right: lock_x + scale(18, dpi),
                bottom: y + h,
            },
            "🔒",
            TEXT_MAIN,
            dpi,
            FONT_BAR_DIP,
            FONT_NORMAL,
            DT_LEFT,
            true,
        );
    }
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
    SetTextColor(dc, c);
    let old_font = SelectObject(dc, ui_font_face(dpi, size_dip, weight, symbol) as _);
    let w: Vec<u16> = s.encode_utf16().collect();
    DrawTextW(
        dc,
        w.as_ptr(),
        w.len() as i32,
        &mut rect,
        DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS | align,
    );
    SelectObject(dc, old_font);
}
/// Width of `s` in the UI font; caller must have selected the font.
unsafe fn text_width(dc: HDC, s: &str) -> i32 {
    let w: Vec<u16> = s.encode_utf16().collect();
    let mut extent: SIZE = zeroed();
    GetTextExtentPoint32W(dc, w.as_ptr(), w.len() as i32, &mut extent);
    extent.cx
}
/// Icon label under a fence-box icon: 12 DIP white, centered, wrapped
/// to at most two lines by measured width (CJK breaks anywhere, like
/// the desktop), second line ellipsized when the name still overflows.
/// DrawText's DT_END_ELLIPSIS does not combine with DT_WORDBREAK, so
/// the break is computed here.
unsafe fn draw_icon_label(dc: HDC, rect: RECT, name: &str, dpi: u32) {
    SetTextColor(dc, 0x00ff_ffff);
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
    let line_height = scale(17, dpi);
    for (i, line) in lines.iter().enumerate() {
        let mut line_rect = RECT {
            left: rect.left,
            top: rect.top + i as i32 * line_height,
            right: rect.right,
            bottom: rect.top + (i as i32 + 1) * line_height,
        };
        let w: Vec<u16> = line.encode_utf16().collect();
        DrawTextW(
            dc,
            w.as_ptr(),
            w.len() as i32,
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
    ((v as i64 * dpi as i64 + 48) / 96) as i32
}
unsafe fn null_mut_hwnd() -> HWND {
    null_mut::<c_void>() as HWND
}
use windows_sys::Win32::Foundation::POINT;
