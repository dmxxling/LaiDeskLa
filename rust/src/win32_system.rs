#![cfg(windows)]

use std::env;
use std::mem::{size_of, zeroed};
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::ptr::{null, null_mut};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use laideskla::config::ConfigDocument;

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, SetLastError, ERROR_ALREADY_EXISTS, HANDLE, HINSTANCE, HWND,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_SZ,
};
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_ERROR, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CheckMenuItem, CreatePopupMenu, DestroyMenu, FindWindowW, GetCursorPos, LoadIconW,
    PostMessageW, SetForegroundWindow, TrackPopupMenu, HICON, IDI_APPLICATION, MF_CHECKED,
    MF_STRING, MF_UNCHECKED, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD, WM_LBUTTONUP,
    WM_RBUTTONUP,
};

pub use laideskla::messages::{TRAY_MESSAGE, WAKE_MESSAGE};

const TRAY_ID: u32 = 1;
const MENU_TOGGLE_BAR: u32 = 0x5001;
const MENU_TOGGLE_AUTOSTART: u32 = 0x5002;
const MENU_EXIT: u32 = 0x5003;
const MENU_TOGGLE_DIVIDERS: u32 = 0x5004;
const MENU_TOGGLE_MONITOR: u32 = 0x5005;
const MENU_SETTINGS: u32 = 0x5006;
const MENU_TOGGLE_WATCHDOG: u32 = 0x5007;
const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "LaiDeskLa";

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateMutexW(
        mutex_attributes: *const core::ffi::c_void,
        initial_owner: i32,
        name: *const u16,
    ) -> HANDLE;
    fn OpenProcess(access: u32, inherit_handle: i32, process_id: u32) -> HANDLE;
    fn WaitForSingleObject(handle: HANDLE, milliseconds: u32) -> u32;
    fn GetExitCodeProcess(handle: HANDLE, exit_code: *mut u32) -> i32;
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

/// Sends the explicit wake request to the existing top-bar window. The short
/// retry covers the interval between mutex creation and top-bar construction.
pub fn wake_existing_instance() -> Result<(), String> {
    let class_name = wide("LaiDeskLaRustTopBarV22");
    for _ in 0..100 {
        let window = unsafe { FindWindowW(class_name.as_ptr(), null()) };
        if !window.is_null() {
            if unsafe { PostMessageW(window, WAKE_MESSAGE, 0, 0) } == 0 {
                return Err("Could not send wake request to the existing instance".to_owned());
            }
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err("The instance mutex exists, but its top-bar window did not appear".to_owned())
}

/// Starts a tiny companion that can outlive the UI process and relaunch it
/// after a non-zero exit. The companion does not own the app's single-instance
/// mutex; the UI process continues to own that mutex as before.
pub fn spawn_watchdog_guardian(parent_pid: u32) -> Result<(), String> {
    let executable = env::current_exe().map_err(|error| error.to_string())?;
    Command::new(executable)
        .arg("--watchdog-guard")
        .arg(parent_pid.to_string())
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("could not start watchdog guardian: {error}"))
}

/// Entry point for `--watchdog-guard <pid>`. Restart attempts are bounded to
/// five per guardian, with exponential backoff, to prevent a crash loop.
pub fn run_watchdog_guardian(parent_pid: u32) {
    if parent_pid == 0 {
        watchdog_log("guardian rejected an empty parent PID");
        return;
    }
    let mutex_name = wide(&format!("Local\\LaiDeskLaWatchdog-{parent_pid}"));
    unsafe { SetLastError(0) };
    let mutex = unsafe { CreateMutexW(null(), 1, mutex_name.as_ptr()) };
    if mutex.is_null() {
        watchdog_log("guardian could not create its guard mutex");
        return;
    }
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        unsafe { CloseHandle(mutex) };
        return;
    }

    let parent = unsafe { OpenProcess(0x0010_0000 | 0x1000, 0, parent_pid) };
    if parent.is_null() {
        watchdog_log(&format!(
            "guardian could not open parent PID {parent_pid}; recovery is unavailable"
        ));
        unsafe { CloseHandle(mutex) };
        return;
    }

    let wait_result = loop {
        let result = unsafe { WaitForSingleObject(parent, 1000) };
        if result == 0 || result != 0x0000_0102 {
            break result;
        }
    };
    let mut exit_code = 1u32;
    let queried = unsafe { GetExitCodeProcess(parent, &mut exit_code) } != 0;
    unsafe { CloseHandle(parent) };
    if wait_result != 0 || !queried {
        watchdog_log(&format!(
            "guardian wait/query failed for parent PID {parent_pid} (wait={wait_result}, query={queried})"
        ));
        unsafe { CloseHandle(mutex) };
        return;
    }
    if exit_code == 0 {
        watchdog_log(&format!("parent PID {parent_pid} exited normally"));
        unsafe { CloseHandle(mutex) };
        return;
    }
    if !ConfigDocument::load_default().watchdog_enabled() {
        watchdog_log(&format!(
            "parent PID {parent_pid} exited with code {exit_code}; watchdog is disabled"
        ));
        unsafe { CloseHandle(mutex) };
        return;
    }

    let mut restart_count = 0u32;
    loop {
        if !ConfigDocument::load_default().watchdog_enabled() {
            watchdog_log("watchdog disabled; guardian stopped restarting LaiDeskLa");
            break;
        }
        if restart_count >= 5 {
            watchdog_log("watchdog reached its five-restart limit; guardian stopped");
            break;
        }
        let delay = 1u64 << restart_count.min(4);
        std::thread::sleep(Duration::from_secs(delay));
        restart_count += 1;
        watchdog_log(&format!(
            "restarting LaiDeskLa after exit code {exit_code} (attempt {restart_count}/5)"
        ));
        let executable = match env::current_exe() {
            Ok(executable) => executable,
            Err(error) => {
                watchdog_log(&format!("could not locate executable for restart: {error}"));
                break;
            }
        };
        let mut child = match Command::new(executable)
            .arg("--watchdog-managed")
            .creation_flags(0x0800_0000)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => child,
            Err(error) => {
                watchdog_log(&format!("could not launch LaiDeskLa: {error}"));
                exit_code = 1;
                continue;
            }
        };
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    exit_code = status.code().unwrap_or(-1) as u32;
                    watchdog_log(&format!("managed LaiDeskLa exited with code {exit_code}"));
                    break;
                }
                Ok(None) if !ConfigDocument::load_default().watchdog_enabled() => {
                    watchdog_log("watchdog disabled while the managed instance was running");
                    unsafe { CloseHandle(mutex) };
                    return;
                }
                Ok(None) => std::thread::sleep(Duration::from_secs(1)),
                Err(error) => {
                    watchdog_log(&format!("could not wait for managed LaiDeskLa: {error}"));
                    exit_code = 1;
                    break;
                }
            }
        }
        if exit_code == 0 {
            watchdog_log("managed LaiDeskLa exited normally; guardian stopped");
            break;
        }
    }
    unsafe { CloseHandle(mutex) };
}

fn watchdog_log(message: &str) {
    let path = env::var_os("TEMP")
        .or_else(|| env::var_os("TMP"))
        .map(std::path::PathBuf::from)
        .unwrap_or_else(env::temp_dir)
        .join("LaiDeskLa-rust-watchdog.log");
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let timestamp = format!("{}.{:03}", elapsed.as_secs(), elapsed.subsec_millis());
    let _ = laideskla::logging::append_timestamped(&path, &timestamp, message);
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

pub fn show_tray_error(hwnd: HWND, title: &str, message: &str) -> Result<(), String> {
    if hwnd.is_null() {
        return Err("Cannot show a tray balloon for a null window".to_owned());
    }
    let instance = unsafe { GetModuleHandleW(null()) };
    let mut data = tray_data(hwnd, app_icon(instance));
    data.uFlags |= NIF_INFO;
    data.dwInfoFlags = NIIF_ERROR;
    copy_wide_text(title, &mut data.szInfoTitle);
    copy_wide_text(message, &mut data.szInfo);
    if unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) } == 0 {
        return Err("Shell_NotifyIconW(NIM_MODIFY) for tray balloon failed".to_owned());
    }
    Ok(())
}

fn copy_wide_text(text: &str, target: &mut [u16]) {
    let mut written = 0;
    for character in text.chars() {
        let mut encoded = [0u16; 2];
        let units = character.encode_utf16(&mut encoded);
        if written + units.len() >= target.len() {
            break;
        }
        target[written..written + units.len()].copy_from_slice(units);
        written += units.len();
    }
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
    ToggleMonitor,
    ToggleWatchdog,
    ToggleAutoStart,
    OpenSettings,
    Exit,
    None,
}

pub fn tray_action(
    hwnd: HWND,
    event: u32,
    dividers_shown: bool,
    monitor_shown: bool,
    watchdog_enabled: bool,
) -> TrayAction {
    match event {
        WM_LBUTTONUP => TrayAction::ToggleBar,
        WM_RBUTTONUP => unsafe {
            show_tray_menu(hwnd, dividers_shown, monitor_shown, watchdog_enabled)
        },
        _ => TrayAction::None,
    }
}

unsafe fn show_tray_menu(
    hwnd: HWND,
    dividers_shown: bool,
    monitor_shown: bool,
    watchdog_enabled: bool,
) -> TrayAction {
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return TrayAction::None;
    }
    let show = wide("显示/隐藏顶栏");
    let dividers = wide("分割线");
    let monitor = wide("系统监控");
    let watchdog = wide("崩溃后自动恢复");
    let autostart = wide("自启动");
    let settings = wide("设置");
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
            MENU_TOGGLE_MONITOR as usize,
            monitor.as_ptr(),
        ) == 0
        || AppendMenuW(
            menu,
            MF_STRING,
            MENU_TOGGLE_WATCHDOG as usize,
            watchdog.as_ptr(),
        ) == 0
        || AppendMenuW(
            menu,
            MF_STRING,
            MENU_TOGGLE_AUTOSTART as usize,
            autostart.as_ptr(),
        ) == 0
        || AppendMenuW(menu, MF_STRING, MENU_SETTINGS as usize, settings.as_ptr()) == 0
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
        if dividers_shown {
            MF_CHECKED
        } else {
            MF_UNCHECKED
        },
    );
    CheckMenuItem(
        menu,
        MENU_TOGGLE_MONITOR,
        if monitor_shown {
            MF_CHECKED
        } else {
            MF_UNCHECKED
        },
    );
    CheckMenuItem(
        menu,
        MENU_TOGGLE_WATCHDOG,
        if watchdog_enabled {
            MF_CHECKED
        } else {
            MF_UNCHECKED
        },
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
            MENU_TOGGLE_MONITOR => TrayAction::ToggleMonitor,
            MENU_TOGGLE_WATCHDOG => TrayAction::ToggleWatchdog,
            MENU_TOGGLE_AUTOSTART => TrayAction::ToggleAutoStart,
            MENU_SETTINGS => TrayAction::OpenSettings,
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
                    Err(format!("write LaiDeskLa startup value failed: {status}"))
                }
            }
            Err(error) => Err(error.to_string()),
        }
    } else {
        let status = unsafe { RegDeleteValueW(key, value_name.as_ptr()) };
        if status == 0 || status == 2 {
            Ok(())
        } else {
            Err(format!("delete LaiDeskLa startup value failed: {status}"))
        }
    };
    unsafe { RegCloseKey(key) };
    result
}
