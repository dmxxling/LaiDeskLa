use std::mem::size_of;
use std::ptr::{null, null_mut};
use windows_sys::core::BOOL;
use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::UI::Shell::{
    SHAppBarMessage, ABE_TOP, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS, ABM_WINDOWPOSCHANGED,
    APPBARDATA,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, FindWindowW, GetParent, GetWindowLongPtrW, IsWindow,
    RegisterWindowMessageW, SetParent, SetWindowLongPtrW, SetWindowPos, GWL_STYLE, HWND_TOP,
    HWND_TOPMOST, SWP_FRAMECHANGED, SWP_NOACTIVATE, WS_CHILD, WS_CLIPSIBLINGS, WS_POPUP,
};

pub unsafe fn register_appbar_message() -> Result<u32, String> {
    let name = wide("LaiDeskLa.Rust.AppBar.Callback.v2");
    let message = RegisterWindowMessageW(name.as_ptr());
    if message == 0 {
        Err("Could not register the AppBar callback message".to_owned())
    } else {
        Ok(message)
    }
}

pub unsafe fn register_taskbar_created_message() -> Result<u32, String> {
    let name = wide("TaskbarCreated");
    let message = RegisterWindowMessageW(name.as_ptr());
    if message == 0 {
        Err("Could not register the TaskbarCreated shell message".to_owned())
    } else {
        Ok(message)
    }
}

/// Registers a top-edge AppBar and reserves its requested physical-pixel height.
pub unsafe fn register_appbar(
    hwnd: HWND,
    screen_width: i32,
    height: i32,
    callback_message: u32,
) -> Result<(), String> {
    let mut data = appbar_registration_data(hwnd, callback_message);
    if SHAppBarMessage(ABM_NEW, &mut data) == 0 {
        return Err(
            "Explorer refused to register the status bar as an AppBar (ABM_NEW returned FALSE; check for an existing registration or shell/session mismatch)".to_owned(),
        );
    }
    if let Err(error) = position_appbar(hwnd, screen_width, height, callback_message) {
        let mut remove = appbar_data(hwnd, screen_width, height, callback_message);
        SHAppBarMessage(ABM_REMOVE, &mut remove);
        return Err(error);
    }
    Ok(())
}

/// Requeries the shell's available top edge and applies the AppBar rectangle.
pub unsafe fn position_appbar(
    hwnd: HWND,
    screen_width: i32,
    height: i32,
    callback_message: u32,
) -> Result<(), String> {
    let mut data = appbar_data(hwnd, screen_width, height, callback_message);
    SHAppBarMessage(ABM_QUERYPOS, &mut data);
    data.rc.bottom = data.rc.top.saturating_add(height);
    SHAppBarMessage(ABM_SETPOS, &mut data);
    let width = data.rc.right.saturating_sub(data.rc.left).max(1);
    let height = data.rc.bottom.saturating_sub(data.rc.top).max(1);
    if SetWindowPos(
        hwnd,
        HWND_TOPMOST,
        data.rc.left,
        data.rc.top,
        width,
        height,
        SWP_NOACTIVATE | SWP_FRAMECHANGED,
    ) == 0
    {
        return Err("Could not position the status bar after AppBar registration".to_owned());
    }
    Ok(())
}

pub unsafe fn notify_appbar_window_pos_changed(
    hwnd: HWND,
    screen_width: i32,
    height: i32,
    callback_message: u32,
) {
    let mut data = appbar_data(hwnd, screen_width, height, callback_message);
    SHAppBarMessage(ABM_WINDOWPOSCHANGED, &mut data);
}

pub unsafe fn remove_appbar(hwnd: HWND, screen_width: i32, height: i32, callback_message: u32) {
    let mut data = appbar_data(hwnd, screen_width, height, callback_message);
    SHAppBarMessage(ABM_REMOVE, &mut data);
}

/// Finds the real Explorer desktop view, first via Progman and then other top-level
/// hosts used by some Explorer builds (including WorkerW).
pub unsafe fn find_def_view() -> HWND {
    let progman_name = wide("Progman");
    let def_view_name = wide("SHELLDLL_DefView");
    let progman = FindWindowW(progman_name.as_ptr(), null());
    if !progman.is_null() {
        let view = FindWindowExW(progman, null_mut(), def_view_name.as_ptr(), null());
        if !view.is_null() {
            return view;
        }
    }

    let mut result: HWND = null_mut();
    EnumWindows(
        Some(find_def_view_callback),
        &mut result as *mut HWND as LPARAM,
    );
    result
}

pub unsafe fn is_child_of_def_view(hwnd: HWND, def_view: HWND) -> bool {
    !hwnd.is_null()
        && !def_view.is_null()
        && IsWindow(hwnd) != 0
        && IsWindow(def_view) != 0
        && GetParent(hwnd) == def_view
}

unsafe extern "system" fn find_def_view_callback(top: HWND, data: LPARAM) -> BOOL {
    let result = &mut *(data as *mut HWND);
    let class_name = wide("SHELLDLL_DefView");
    let view = FindWindowExW(top, null_mut(), class_name.as_ptr(), null());
    if view.is_null() {
        1
    } else {
        *result = view;
        0
    }
}

/// Converts a popup window into a child of Explorer's DefView and positions it
/// in physical screen coordinates, translated through the DefView client origin.
pub unsafe fn embed_in_def_view(
    hwnd: HWND,
    def_view: HWND,
    screen_left: i32,
    screen_top: i32,
    width: i32,
    height: i32,
) -> Result<(), String> {
    if hwnd.is_null() || def_view.is_null() || IsWindow(def_view) == 0 {
        return Err("Explorer desktop view is not available".to_owned());
    }

    if GetParent(hwnd) != def_view {
        let old_style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let new_style = ((old_style as u32 & !WS_POPUP) | WS_CHILD | WS_CLIPSIBLINGS) as isize;
        SetWindowLongPtrW(hwnd, GWL_STYLE, new_style);
        SetParent(hwnd, def_view);
        if GetParent(hwnd) != def_view {
            SetWindowLongPtrW(hwnd, GWL_STYLE, old_style);
            return Err(
                "Could not attach the workspace window to Explorer's desktop view".to_owned(),
            );
        }
    }

    let mut client_origin = POINT { x: 0, y: 0 };
    if ClientToScreen(def_view, &mut client_origin) == 0 {
        return Err("Could not read Explorer desktop-view client coordinates".to_owned());
    }
    let x = screen_left.saturating_sub(client_origin.x);
    let y = screen_top.saturating_sub(client_origin.y);
    if SetWindowPos(
        hwnd,
        HWND_TOP,
        x,
        y,
        width.max(1),
        height.max(1),
        SWP_NOACTIVATE | SWP_FRAMECHANGED,
    ) == 0
    {
        return Err("Could not position the workspace over the desktop icons".to_owned());
    }
    // Force z-order above SysListView32: a same-rect SetWindowPos can be
    // optimized away by Windows, leaving the box under the icon layer.
    SetWindowPos(
        hwnd,
        HWND_TOP,
        0,
        0,
        0,
        0,
        SWP_NOACTIVATE | 0x0002 | 0x0001, // SWP_NOMOVE | SWP_NOSIZE
    );
    Ok(())
}

fn appbar_data(hwnd: HWND, screen_width: i32, height: i32, callback_message: u32) -> APPBARDATA {
    APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: hwnd,
        uCallbackMessage: callback_message,
        uEdge: ABE_TOP,
        rc: RECT {
            left: 0,
            top: 0,
            right: screen_width.max(1),
            bottom: height.max(1),
        },
        lParam: 0,
    }
}

/// ABM_NEW only requires cbSize, hWnd, and uCallbackMessage. Keep all other
/// members zero, matching the C# v1.4.3 registration payload.
fn appbar_registration_data(hwnd: HWND, callback_message: u32) -> APPBARDATA {
    APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: hwnd,
        uCallbackMessage: callback_message,
        uEdge: 0,
        rc: RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
        lParam: 0,
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}
