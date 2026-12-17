#![cfg(windows)]

use std::env;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, SetLastError, ERROR_ALREADY_EXISTS, HANDLE, HINSTANCE, HWND,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_SZ,
};
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CheckMenuItem, CreatePopupMenu, DestroyMenu, GetCursorPos, LoadIconW,
    PostMessageW, SetForegroundWindow, TrackPopupMenu, HICON, IDI_APPLICATION, MF_CHECKED,
    MF_STRING, MF_UNCHECKED, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD, WM_APP, WM_LBUTTONUP,
    WM_RBUTTONUP,
};

pub const TRAY_MESSAGE: u32 = WM_APP + 41;

const TRAY_ID: u32 = 1;
const MENU_TOGGLE_BAR: u32 = 0x5001;
const MENU_TOGGLE_AUTOSTART: u32 = 0x5002;
const MENU_EXIT: u32 = 0x5003;
const MENU_TOGGLE_DIVIDERS: u32 = 0x5004;
const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "LaiDeskLa";

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateMutexW(
        mutex_attributes: *const core::ffi::c_void,
        initial_owner: i32,
        name: *const u16,
    ) -> HANDLE;
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn resource_id(id: usize) -> *const u16 {
    id as *const u16
}

fn tray_data(hwnd: HWND, icon: HICON) -> NOTIFYICONDATAW {
    let mut data: NOTIFYICONDATAW = unsafe { zeroed() };
    data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = hwnd;
    data.uID = TRAY_ID;
    data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    data.uCallbackMessage = TRAY_MESSAGE;
    data.hIcon = icon;
    let tip = wide("LaiDeskLa 来桌面啦");
    let length = tip
        .len()
        .saturating_sub(1)
        .min(data.szTip.len().saturating_sub(1));
    data.szTip[..length].copy_from_slice(&tip[..length]);
    data
}

/// Creates the process-wide named mutex. The mutex handle is owned by the caller.
pub fn acquire_single_instance() -> Result<Option<HANDLE>, String> {
    let name = wide(r"Local\LaiDeskLaRust-v2");
    unsafe { SetLastError(0) };
    let handle = unsafe { CreateMutexW(null(), 0, name.as_ptr()) };
    if handle.is_null() {
        return Err(format!("CreateMutexW failed: {}", unsafe {
            GetLastError()
        }));
    }
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        unsafe { CloseHandle(handle) };
        Ok(None)
    } else {
        Ok(Some(handle))
    }
}

pub fn release_single_instance(handle: HANDLE) {
    if !handle.is_null() {
        unsafe { CloseHandle(handle) };
    }
}

/// Loads the embedded resource ID 1, falling back to the standard application icon.
pub fn app_icon(instance: HINSTANCE) -> HICON {
    unsafe {
        let icon = LoadIconW(instance, resource_id(1));
        if icon.is_null() {
            LoadIconW(null_mut(), IDI_APPLICATION)
        } else {
            icon
        }
    }
}

pub fn add_tray_icon(hwnd: HWND) -> Result<(), String> {
    if hwnd.is_null() {
        return Err("Cannot add a tray icon for a null window".to_owned());
    }
    let instance = unsafe { GetModuleHandleW(null()) };
    let data = tray_data(hwnd, app_icon(instance));
    if unsafe { Shell_NotifyIconW(NIM_ADD, &data) } == 0 {
        return Err("Shell_NotifyIconW(NIM_ADD) failed".to_owned());
    }
    Ok(())
}

pub fn remove_tray_icon(hwnd: HWND) {
    if hwnd.is_null() {
        return;
    }
    let data = tray_data(hwnd, null_mut());
    unsafe { Shell_NotifyIconW(NIM_DELETE, &data) };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    ToggleBar,
    ToggleDividers,
    ToggleAutoStart,
    Exit,
    None,
}

pub fn tray_action(hwnd: HWND, event: u32, dividers_shown: bool) -> TrayAction {
    match event {
        WM_LBUTTONUP => TrayAction::ToggleBar,
        WM_RBUTTONUP => unsafe { show_tray_menu(hwnd, dividers_shown) },
        _ => TrayAction::None,
    }
}

unsafe fn show_tray_menu(hwnd: HWND, dividers_shown: bool) -> TrayAction {
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return TrayAction::None;
    }
    let show = wide("显示/隐藏顶栏");
    let dividers = wide("分割线");
    let autostart = wide("自启动");
    let exit = wide("退出");
    let mut result = TrayAction::None;
    if AppendMenuW(menu, MF_STRING, MENU_TOGGLE_BAR as usize, show.as_ptr()) == 0
        || AppendMenuW(
            menu,
            MF_STRING,
            MENU_TOGGLE_DIVIDERS as usize,
            dividers.as_ptr(),
        ) == 0
        || AppendMenuW(
            menu,
            MF_STRING,
            MENU_TOGGLE_AUTOSTART as usize,
            autostart.as_ptr(),
        ) == 0
        || AppendMenuW(menu, MF_STRING, MENU_EXIT as usize, exit.as_ptr()) == 0
    {
        DestroyMenu(menu);
        return result;
    }
    let flags = if auto_start_enabled() {
        MF_CHECKED
    } else {
        MF_UNCHECKED
    };
    CheckMenuItem(menu, MENU_TOGGLE_AUTOSTART, flags);
    CheckMenuItem(
        menu,
        MENU_TOGGLE_DIVIDERS,
        if dividers_shown { MF_CHECKED } else { MF_UNCHECKED },
    );
    SetForegroundWindow(hwnd);
    let mut point = zeroed();
    if GetCursorPos(&mut point) != 0 {
        let command = TrackPopupMenu(
            menu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD,
            point.x,
            point.y,
            0,
            hwnd,
            null(),
        );
        result = match command as u32 {
            MENU_TOGGLE_BAR => TrayAction::ToggleBar,
            MENU_TOGGLE_DIVIDERS => TrayAction::ToggleDividers,
            MENU_TOGGLE_AUTOSTART => TrayAction::ToggleAutoStart,
            MENU_EXIT => TrayAction::Exit,
            _ => TrayAction::None,
        };
    }
    DestroyMenu(menu);
    // Required by TrackPopupMenu so the menu closes reliably when the owner loses focus.
    PostMessageW(hwnd, TRAY_MESSAGE, 0, 0);
    result
}

fn open_run_key(access: u32, create: bool) -> Result<HKEY, u32> {
    let subkey = wide(RUN_SUBKEY);
    let mut key: HKEY = null_mut();
    let status = unsafe {
        if create {
            RegCreateKeyW(HKEY_CURRENT_USER, subkey.as_ptr(), &mut key)
        } else {
            RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, access, &mut key)
        }
    };
    if status == 0 {
        Ok(key)
    } else {
        Err(status)
    }
}

pub fn auto_start_enabled() -> bool {
    let Ok(key) = open_run_key(KEY_READ, false) else {
        return false;
    };
    let value_name = wide(RUN_VALUE);
    let mut kind = 0u32;
    let mut bytes = vec![0u8; 4096];
    let mut byte_count = bytes.len() as u32;
    let status = unsafe {
        RegQueryValueExW(
            key,
            value_name.as_ptr(),
            null_mut(),
            &mut kind,
            bytes.as_mut_ptr(),
            &mut byte_count,
        )
    };
    unsafe { RegCloseKey(key) };
    status == 0 && kind == REG_SZ && byte_count >= 2
}

pub fn set_auto_start(enabled: bool) -> Result<(), String> {
    let key = open_run_key(KEY_SET_VALUE, enabled)
        .map_err(|status| format!("open Run registry key failed: {status}"))?;
    let value_name = wide(RUN_VALUE);
    let result = if enabled {
        match env::current_exe() {
            Ok(exe) => {
                let command = format!("\"{}\"", exe.to_string_lossy());
                let value = wide(&command);
                let status = unsafe {
                    RegSetValueExW(
                        key,
                        value_name.as_ptr(),
                        0,
                        REG_SZ,
                        value.as_ptr() as *const u8,
                        (value.len() * size_of::<u16>()) as u32,
                    )
                };
                if status == 0 {
                    Ok(())
                } else {
                    Err(format!(
                        "write LaiDeskLa startup value failed: {status}"
                    ))
                }
            }
            Err(error) => Err(error.to_string()),
        }
    } else {
        let status = unsafe { RegDeleteValueW(key, value_name.as_ptr()) };
        if status == 0 || status == 2 {
            Ok(())
        } else {
            Err(format!(
                "delete LaiDeskLa startup value failed: {status}"
            ))
        }
    };
    unsafe { RegCloseKey(key) };
    result
}
