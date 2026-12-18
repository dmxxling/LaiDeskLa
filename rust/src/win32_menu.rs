#![cfg(windows)]

//! Dark/light popup command menu drawn by the app itself (v2.9.3).
//!
//! TrackPopupMenu draws a system-themed frame and background which cannot be
//! guaranteed to follow the app's palette without a visual-styles manifest, and
//! it cannot be switched to a light palette while the rest of the app is dark.
//! This module implements the small flat menus the app needs (tray / top-bar
//! left-label shared menu, partition-button menu, partition background menu)
//! as a custom top-level popup window:
//!
//! * pure GDI painting with the active [`theme::palette`] (dark or light),
//! * fixed DIP metrics scaled by the owner's DPI (100% and 150%),
//! * text measured up front and drawn with `DT_END_ELLIPSIS`, so a long label
//!   is never clipped mid-glyph,
//! * mouse capture + foreground activation + `WM_NULL` after closing, so a
//!   click outside always dismisses the menu,
//! * keyboard navigation (Up/Down/Home/End/Enter/Space/Escape).
//!
//! The modal loop mirrors `TrackPopupMenu`: it runs on the UI thread until an
//! item is chosen or the menu is dismissed, then returns the chosen item id.

use std::collections::HashMap;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::{Mutex, OnceLock};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect, GetDC,
    GetMonitorInfoW, GetTextExtentPoint32W, InvalidateRect, MonitorFromPoint, ReleaseDC,
    SelectObject, SetBkMode, SetTextColor, CLEARTYPE_QUALITY, DEFAULT_CHARSET, DT_CENTER,
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, HDC, HFONT, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, PAINTSTRUCT, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, SetFocus, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_RETURN, VK_SPACE,
    VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    IsWindow, LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassW, SetForegroundWindow,
    ShowWindow, TranslateMessage, CS_HREDRAW, CS_VREDRAW, IDC_ARROW, MSG, SW_SHOW, WM_ACTIVATE,
    WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN,
    WM_MOUSEMOVE, WM_NULL, WM_PAINT, WM_RBUTTONDOWN, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP,
};

use crate::theme;

const MENU_CLASS: &str = "LaiDeskLaRustMenuV293";
const WA_INACTIVE: usize = 0;
const MENU_FONT_DIP: i32 = 13;
const CHECK_FONT_DIP: i32 = 12;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuEntry {
    Item {
        id: u32,
        label: String,
        checked: Option<bool>,
        enabled: bool,
    },
    Separator,
}

impl MenuEntry {
    pub fn item(id: u32, label: impl Into<String>) -> Self {
        Self::Item {
            id,
            label: label.into(),
            checked: None,
            enabled: true,
        }
    }

    pub fn check(id: u32, label: impl Into<String>, checked: bool) -> Self {
        Self::Item {
            id,
            label: label.into(),
            checked: Some(checked),
            enabled: true,
        }
    }

    pub fn separator() -> Self {
        Self::Separator
    }

    pub fn label(&self) -> Option<&str> {
        match self {
            Self::Item { label, .. } => Some(label),
            Self::Separator => None,
        }
    }

    pub fn id(&self) -> Option<u32> {
        match self {
            Self::Item { id, .. } => Some(*id),
            Self::Separator => None,
        }
    }
}

/// Where the popup is anchored: below a point (top bar / boxes) or with its
/// bottom edge at a point (tray cursor near the taskbar).
#[derive(Clone, Copy)]
pub enum MenuPlacement {
    BelowPoint(POINT),
    AbovePoint(POINT),
}

struct MenuSession {
    hwnd: HWND,
    entries: Vec<MenuEntry>,
    rects: Vec<RECT>,
    selectable: Vec<bool>,
    hover: Option<usize>,
    dpi: u32,
    done: bool,
    result: Option<u32>,
}

// Only ever touched on the UI thread; the mutex makes callback access explicit.
unsafe impl Send for MenuSession {}
static SESSION: OnceLock<Mutex<Option<MenuSession>>> = OnceLock::new();
static CLASS_REGISTERED: OnceLock<Mutex<bool>> = OnceLock::new();
type FontKey = (u32, i32, i32);
static FONT_CACHE: OnceLock<Mutex<HashMap<FontKey, usize>>> = OnceLock::new();

fn session() -> &'static Mutex<Option<MenuSession>> {
    SESSION.get_or_init(|| Mutex::new(None))
}

fn lock_session() -> std::sync::MutexGuard<'static, Option<MenuSession>> {
    session()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn scale_dip(value: i32, dpi: u32) -> i32 {
    ((value as i64 * dpi as i64 + 48) / 96) as i32
}

unsafe fn menu_font(dpi: u32, size_dip: i32, weight: i32) -> HFONT {
    let cache = FONT_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut cache = cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(font) = cache.get(&(dpi, size_dip, weight)) {
        return *font as HFONT;
    }
    let face = wide(theme::FONT_FACE);
    let font = CreateFontW(
        -scale_dip(size_dip, dpi),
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
        CLEARTYPE_QUALITY as u32,
        0,
        face.as_ptr(),
    );
    cache.insert((dpi, size_dip, weight), font as usize);
    font
}

unsafe fn measure_text(dc: HDC, text: &str) -> i32 {
    if text.is_empty() {
        return 0;
    }
    let mut buffer: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let mut extent = zeroed();
    GetTextExtentPoint32W(
        dc,
        buffer.as_mut_ptr(),
        buffer.len() as i32 - 1,
        &mut extent,
    );
    extent.cx
}

fn fill(dc: HDC, rect: RECT, color: u32) {
    unsafe {
        let brush = CreateSolidBrush(color);
        if !brush.is_null() {
            FillRect(dc, &rect, brush);
            DeleteObject(brush);
        }
    }
}

fn item_rects(
    entries: &[MenuEntry],
    dpi: u32,
    text_width: i32,
    monitor_width: i32,
) -> (i32, i32, Vec<RECT>, Vec<bool>) {
    let border = scale_dip(1, dpi).max(1);
    let pad_y = scale_dip(6, dpi);
    let item_h = scale_dip(30, dpi);
    let sep_h = scale_dip(9, dpi);
    let left_pad = scale_dip(12, dpi);
    let check_w = scale_dip(24, dpi);
    let right_pad = scale_dip(14, dpi);
    let min_width = scale_dip(156, dpi);
    let max_width = (monitor_width - scale_dip(16, dpi)).max(min_width);
    let width = (text_width + left_pad + check_w + right_pad)
        .max(min_width)
        .min(max_width);
    let mut y = border + pad_y;
    let mut rects = Vec::with_capacity(entries.len());
    let mut selectable = Vec::with_capacity(entries.len());
    for entry in entries {
        let height = if matches!(entry, MenuEntry::Separator) {
            sep_h
        } else {
            item_h
        };
        rects.push(RECT {
            left: 0,
            top: y,
            right: width,
            bottom: y + height,
        });
        selectable.push(matches!(entry, MenuEntry::Item { enabled: true, .. }));
        y += height;
    }
    let height = y + pad_y + border;
    (width, height, rects, selectable)
}

unsafe fn ensure_class() {
    let registered = CLASS_REGISTERED.get_or_init(|| Mutex::new(false));
    let mut flag = registered
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if *flag {
        return;
    }
    let instance = GetModuleHandleW(null());
    let class_name = wide(MENU_CLASS);
    let window_class = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(menu_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: instance,
        hIcon: null_mut(),
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        hbrBackground: null_mut(),
        lpszMenuName: null(),
        lpszClassName: class_name.as_ptr(),
    };
    RegisterClassW(&window_class);
    *flag = true;
}

fn close_session(hwnd: HWND, result: Option<u32>) {
    let mut guard = lock_session();
    if let Some(active) = guard.as_mut() {
        if active.hwnd == hwnd && !active.done {
            active.result = result;
            active.done = true;
        }
    }
}

fn hit_item(hwnd: HWND, x: i32, y: i32) -> Option<usize> {
    let mut client: RECT = unsafe { zeroed() };
    if unsafe { GetClientRect(hwnd, &mut client) } == 0 {
        return None;
    }
    if x < client.left || x >= client.right || y < client.top || y >= client.bottom {
        return None;
    }
    let guard = lock_session();
    let active = guard.as_ref()?;
    if active.hwnd != hwnd {
        return None;
    }
    active
        .rects
        .iter()
        .enumerate()
        .find(|(index, rect)| {
            active.selectable[*index]
                && x >= rect.left
                && x < rect.right
                && y >= rect.top
                && y < rect.bottom
        })
        .map(|(index, _)| index)
}

fn move_hover(hwnd: HWND, forward: bool) {
    let mut guard = lock_session();
    let Some(active) = guard.as_mut() else {
        return;
    };
    if active.hwnd != hwnd {
        return;
    }
    let count = active.entries.len();
    if count == 0 || !active.selectable.iter().any(|value| *value) {
        return;
    }
    let start = active
        .hover
        .unwrap_or(if forward { count } else { usize::MAX });
    let mut index = start;
    for _ in 0..count {
        index = if forward {
            (index + 1) % count
        } else {
            (index + count - 1) % count
        };
        if active.selectable[index] {
            active.hover = Some(index);
            break;
        }
    }
    unsafe { InvalidateRect(hwnd, null(), 0) };
}

unsafe fn paint_menu(hwnd: HWND) {
    let mut paint: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(hwnd, &mut paint);
    let palette = theme::palette();
    let (entries, rects, hover, dpi) = {
        let guard = lock_session();
        let Some(active) = guard.as_ref() else {
            EndPaint(hwnd, &paint);
            return;
        };
        if active.hwnd != hwnd {
            EndPaint(hwnd, &paint);
            return;
        }
        (
            active.entries.clone(),
            active.rects.clone(),
            active.hover,
            active.dpi,
        )
    };
    let mut client: RECT = zeroed();
    GetClientRect(hwnd, &mut client);
    fill(dc, client, palette.menu_bg);
    let border = scale_dip(1, dpi).max(1);
    fill(
        dc,
        RECT {
            left: 0,
            top: 0,
            right: client.right,
            bottom: border,
        },
        palette.menu_border,
    );
    fill(
        dc,
        RECT {
            left: 0,
            top: client.bottom - border,
            right: client.right,
            bottom: client.bottom,
        },
        palette.menu_border,
    );
    fill(
        dc,
        RECT {
            left: 0,
            top: 0,
            right: border,
            bottom: client.bottom,
        },
        palette.menu_border,
    );
    fill(
        dc,
        RECT {
            left: client.right - border,
            top: 0,
            right: client.right,
            bottom: client.bottom,
        },
        palette.menu_border,
    );
    SetBkMode(dc, TRANSPARENT as i32);
    let item_font = menu_font(dpi, MENU_FONT_DIP, theme::FONT_NORMAL);
    let check_font = menu_font(dpi, CHECK_FONT_DIP, theme::FONT_SEMIBOLD);
    let left_pad = scale_dip(12, dpi);
    let check_w = scale_dip(24, dpi);
    let right_pad = scale_dip(14, dpi);
    for (index, entry) in entries.iter().enumerate() {
        let rect = rects[index];
        match entry {
            MenuEntry::Separator => {
                let thickness = scale_dip(1, dpi).max(1);
                let line_y = (rect.top + rect.bottom - thickness) / 2;
                fill(
                    dc,
                    RECT {
                        left: rect.left + scale_dip(10, dpi),
                        top: line_y,
                        right: rect.right - scale_dip(10, dpi),
                        bottom: line_y + thickness,
                    },
                    palette.menu_separator,
                );
            }
            MenuEntry::Item {
                label,
                checked,
                enabled,
                ..
            } => {
                if hover == Some(index) && *enabled {
                    let inset = scale_dip(2, dpi);
                    fill(
                        dc,
                        RECT {
                            left: rect.left + inset,
                            top: rect.top,
                            right: rect.right - inset,
                            bottom: rect.bottom,
                        },
                        palette.menu_hover,
                    );
                }
                if matches!(checked, Some(true)) {
                    let old = SelectObject(dc, check_font as _);
                    SetTextColor(dc, palette.accent);
                    let mut rect_check = RECT {
                        left: rect.left + left_pad,
                        top: rect.top,
                        right: rect.left + left_pad + check_w,
                        bottom: rect.bottom,
                    };
                    let mut glyph: Vec<u16> =
                        "✓".encode_utf16().chain(std::iter::once(0)).collect();
                    DrawTextW(
                        dc,
                        glyph.as_mut_ptr(),
                        glyph.len() as i32 - 1,
                        &mut rect_check,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                    );
                    SelectObject(dc, old);
                }
                if !label.is_empty() {
                    let old = SelectObject(dc, item_font as _);
                    SetTextColor(
                        dc,
                        if *enabled {
                            palette.menu_text
                        } else {
                            palette.menu_muted
                        },
                    );
                    let mut rect_text = RECT {
                        left: rect.left + left_pad + check_w,
                        top: rect.top,
                        right: rect.right - right_pad,
                        bottom: rect.bottom,
                    };
                    let mut text: Vec<u16> =
                        label.encode_utf16().chain(std::iter::once(0)).collect();
                    DrawTextW(
                        dc,
                        text.as_mut_ptr(),
                        text.len() as i32 - 1,
                        &mut rect_text,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
                    );
                    SelectObject(dc, old);
                }
            }
        }
    }
    EndPaint(hwnd, &paint);
}

unsafe extern "system" fn menu_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => {
            let x = (lp as u32 & 0xffff) as i16 as i32;
            let y = ((lp as u32 >> 16) & 0xffff) as i16 as i32;
            let hover = hit_item(hwnd, x, y);
            let changed = {
                let mut guard = lock_session();
                guard
                    .as_mut()
                    .filter(|active| active.hwnd == hwnd)
                    .is_some_and(|active| {
                        if active.hover == hover {
                            false
                        } else {
                            active.hover = hover;
                            true
                        }
                    })
            };
            if changed {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_LBUTTONDOWN => {
            let x = (lp as u32 & 0xffff) as i16 as i32;
            let y = ((lp as u32 >> 16) & 0xffff) as i16 as i32;
            if let Some(index) = hit_item(hwnd, x, y) {
                let mut guard = lock_session();
                if let Some(active) = guard.as_mut().filter(|active| active.hwnd == hwnd) {
                    active.hover = Some(index);
                }
                drop(guard);
                InvalidateRect(hwnd, null(), 0);
            } else {
                close_session(hwnd, None);
            }
            0
        }
        WM_LBUTTONUP => {
            let x = (lp as u32 & 0xffff) as i16 as i32;
            let y = ((lp as u32 >> 16) & 0xffff) as i16 as i32;
            if let Some(index) = hit_item(hwnd, x, y) {
                let id = {
                    let guard = lock_session();
                    guard
                        .as_ref()
                        .filter(|active| active.hwnd == hwnd)
                        .and_then(|active| active.entries.get(index))
                        .and_then(MenuEntry::id)
                };
                close_session(hwnd, id);
            } else {
                close_session(hwnd, None);
            }
            0
        }
        WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
            close_session(hwnd, None);
            0
        }
        WM_KEYDOWN => {
            match wp as u16 {
                VK_ESCAPE => close_session(hwnd, None),
                VK_UP => move_hover(hwnd, false),
                VK_DOWN => move_hover(hwnd, true),
                VK_HOME | VK_END => {
                    let mut guard = lock_session();
                    if let Some(active) = guard.as_mut().filter(|active| active.hwnd == hwnd) {
                        let indices: Vec<usize> = active
                            .selectable
                            .iter()
                            .enumerate()
                            .filter_map(|(index, selectable)| selectable.then_some(index))
                            .collect();
                        active.hover = if wp as u16 == VK_HOME {
                            indices.first().copied()
                        } else {
                            indices.last().copied()
                        };
                    }
                    drop(guard);
                    InvalidateRect(hwnd, null(), 0);
                }
                VK_RETURN | VK_SPACE => {
                    let chosen = {
                        let guard = lock_session();
                        guard
                            .as_ref()
                            .filter(|active| active.hwnd == hwnd)
                            .and_then(|active| {
                                active
                                    .hover
                                    .filter(|index| {
                                        active.selectable.get(*index).copied().unwrap_or(false)
                                    })
                                    .and_then(|index| active.entries.get(index))
                                    .and_then(MenuEntry::id)
                            })
                    };
                    if let Some(id) = chosen {
                        close_session(hwnd, Some(id));
                    }
                }
                _ => {}
            }
            0
        }
        WM_ACTIVATE => {
            if (wp & 0xffff) == WA_INACTIVE {
                let still_open = {
                    let guard = lock_session();
                    guard
                        .as_ref()
                        .filter(|active| active.hwnd == hwnd)
                        .is_some_and(|active| !active.done)
                };
                if still_open {
                    close_session(hwnd, None);
                }
            }
            0
        }
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint_menu(hwnd);
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            let mut guard = lock_session();
            if let Some(active) = guard.as_mut() {
                if active.hwnd == hwnd {
                    // Forced destruction (owner shutdown) counts as dismissal.
                    active.done = true;
                }
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Show the popup menu modally and return the chosen item id (if any).
pub unsafe fn show_menu(
    owner: HWND,
    entries: &[MenuEntry],
    placement: MenuPlacement,
) -> Option<u32> {
    if entries.is_empty()
        || entries
            .iter()
            .all(|entry| matches!(entry, MenuEntry::Separator))
    {
        return None;
    }
    ensure_class();
    let instance = GetModuleHandleW(null());
    let dpi = if owner.is_null() {
        96
    } else {
        GetDpiForWindow(owner).max(96)
    };
    let font = menu_font(dpi, MENU_FONT_DIP, theme::FONT_NORMAL);
    let dc = GetDC(null_mut());
    if dc.is_null() {
        return None;
    }
    let old_font = SelectObject(dc, font as _);
    let mut text_width = 0;
    for entry in entries {
        if let Some(label) = entry.label() {
            if !label.is_empty() {
                text_width = text_width.max(measure_text(dc, label));
            }
        }
    }
    SelectObject(dc, old_font);
    ReleaseDC(null_mut(), dc);

    let anchor = match placement {
        MenuPlacement::BelowPoint(point) | MenuPlacement::AbovePoint(point) => point,
    };
    let monitor = MonitorFromPoint(anchor, MONITOR_DEFAULTTONEAREST);
    let mut info: MONITORINFO = zeroed();
    info.cbSize = size_of::<MONITORINFO>() as u32;
    let monitor_width = if GetMonitorInfoW(monitor, &mut info) != 0 {
        info.rcMonitor.right
    } else {
        1920
    };
    let (width, height, rects, selectable) = item_rects(entries, dpi, text_width, monitor_width);
    let mut x = anchor.x;
    let mut y = match placement {
        MenuPlacement::BelowPoint(_) => anchor.y,
        MenuPlacement::AbovePoint(_) => anchor.y - height,
    };
    if GetMonitorInfoW(monitor, &mut info) != 0 {
        let margin = scale_dip(4, dpi);
        let max_x = (info.rcWork.right - width - margin).max(info.rcWork.left + margin);
        let max_y = (info.rcWork.bottom - height - margin).max(info.rcWork.top + margin);
        x = x.clamp(info.rcWork.left + margin, max_x);
        y = y.clamp(info.rcWork.top + margin, max_y);
    }
    let class_name = wide(MENU_CLASS);
    let title = wide("");
    let hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
        class_name.as_ptr(),
        title.as_ptr(),
        WS_POPUP,
        x,
        y,
        width,
        height,
        owner,
        null_mut(),
        instance,
        null(),
    );
    if hwnd.is_null() {
        return None;
    }
    *lock_session() = Some(MenuSession {
        hwnd,
        entries: entries.to_vec(),
        rects,
        selectable,
        hover: None,
        dpi,
        done: false,
        result: None,
    });
    if !owner.is_null() {
        SetForegroundWindow(owner);
    }
    ShowWindow(hwnd, SW_SHOW);
    SetForegroundWindow(hwnd);
    SetFocus(hwnd);
    SetCapture(hwnd);
    InvalidateRect(hwnd, null(), 0);

    let mut result = None;
    let mut msg: MSG = zeroed();
    loop {
        {
            let guard = lock_session();
            if let Some(active) = guard.as_ref() {
                if active.done {
                    result = active.result;
                    break;
                }
            } else {
                break;
            }
        }
        let received = GetMessageW(&mut msg, null_mut(), 0, 0);
        if received <= 0 {
            if received == 0 {
                PostQuitMessage(0);
            }
            break;
        }
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    ReleaseCapture();
    if IsWindow(hwnd) != 0 {
        DestroyWindow(hwnd);
    }
    *lock_session() = None;
    if !owner.is_null() && IsWindow(owner) != 0 {
        // Classic TrackPopupMenu epilogue: makes the owner drop any lingering
        // menu mode so the next click is delivered normally.
        PostMessageW(owner, WM_NULL, 0, 0);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_layout_scales_rows_with_dpi_and_clamps_width() {
        let entries = vec![
            MenuEntry::item(1, "显示/隐藏顶栏"),
            MenuEntry::check(2, "分割线", true),
            MenuEntry::separator(),
            MenuEntry::item(3, "快捷方式复查"),
            MenuEntry::item(4, "退出"),
        ];
        let (w96, h96, rects96, selectable) = item_rects(&entries, 96, 120, 1920);
        let (w144, h144, rects144, _) = item_rects(&entries, 144, 180, 2560);
        assert_eq!(w96, 120 + 12 + 24 + 14);
        assert_eq!(w144, scale_dip(w96, 144));
        // Per-row rounding may add a pixel or two of accumulated height at
        // 150% DPI, but every row is 45 px (30 DIP × 1.5) and the total stays
        // within the DPI-scaled envelope.
        assert!(h144 >= scale_dip(h96, 144));
        assert!(h144 <= scale_dip(h96, 144) + 2);
        assert_eq!(rects144[0].bottom - rects144[0].top, 45);
        assert_eq!(rects144.len(), entries.len());
        assert_eq!(rects96.len(), entries.len());
        assert!(selectable[0] && selectable[1] && !selectable[2] && selectable[3]);
        // A very long label is clamped to the monitor width instead of
        // overflowing off-screen; DrawTextW then ellipsizes it.
        let (clamped, _, _, _) = item_rects(&entries, 96, 5000, 800);
        assert_eq!(clamped, 800 - 16);
    }
}
