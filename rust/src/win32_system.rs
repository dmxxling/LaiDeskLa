#![cfg(windows)]

use std::collections::BTreeMap;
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
    FindWindowW, GetCursorPos, LoadIconW, PostMessageW, HICON, IDI_APPLICATION, WM_LBUTTONUP,
    WM_RBUTTONUP,
};

use crate::win32_menu::{self, MenuEntry, MenuPlacement};

pub use laideskla::messages::{TRAY_MESSAGE, WAKE_MESSAGE};

const TRAY_ID: u32 = 1;
pub(crate) const MENU_TOGGLE_BAR: u32 = 0x5001;
pub(crate) const MENU_TOGGLE_AUTOSTART: u32 = 0x5002;
pub(crate) const MENU_EXIT: u32 = 0x5003;
pub(crate) const MENU_TOGGLE_DIVIDERS: u32 = 0x5004;
pub(crate) const MENU_TOGGLE_MONITOR: u32 = 0x5005;
pub(crate) const MENU_SETTINGS: u32 = 0x5006;
pub(crate) const MENU_TOGGLE_WATCHDOG: u32 = 0x5007;
pub(crate) const MENU_SHORTCUT_REVIEW: u32 = 0x5008;
pub(crate) const MENU_REPAIR_ICONS: u32 = 0x500A;
pub(crate) const MENU_ABOUT: u32 = 0x5009;
/// v2.10.22: one-click toggle between full zone names and 2-character names.
pub(crate) const MENU_TOGGLE_ZONE_NAME: u32 = 0x500B;

/// True when Windows is set to dark app mode (`AppsUseLightTheme` = 0).
/// Missing/unreadable registry values fall back to dark, the app's default.
pub fn system_prefers_dark() -> bool {
    let subkey = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let mut key: HKEY = null_mut();
    let status =
        unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut key) };
    if status != 0 {
        return true;
    }
    let value_name = wide("AppsUseLightTheme");
    let mut kind = 0u32;
    let mut value = 0u32;
    let mut byte_count = size_of::<u32>() as u32;
    let status = unsafe {
        RegQueryValueExW(
            key,
            value_name.as_ptr(),
            null_mut(),
            &mut kind,
            &mut value as *mut u32 as *mut u8,
            &mut byte_count,
        )
    };
    unsafe { RegCloseKey(key) };
    if status == 0 && kind == 4 && byte_count >= 4 {
        value == 0
    } else {
        true
    }
}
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
    ShortcutReview,
    RepairBrokenIcons,
    OpenSettings,
    OpenAbout,
    ToggleZoneName,
    Exit,
    None,
}

/// The single shared menu definition used by both the tray icon right-click
/// and the top bar's leftmost「来桌面啦」right-click (v2.9.3). Keeping one
/// builder guarantees both entry points list identical items and checks.
pub fn tray_menu_entries(
    dividers_shown: bool,
    monitor_shown: bool,
    watchdog_enabled: bool,
    visible: &BTreeMap<String, bool>,
    zone_name_short: bool,
) -> Vec<MenuEntry> {
    // v2.10.16: filtered by persisted per-item visibility (`contextMenu` in
    // config.json). `settings` and `exit` are always shown even if the map
    // marks them hidden (no lockout). A separator is emitted only when both
    // groups are non-empty. Missing keys default to visible so direct callers
    // without a config map keep the full legacy menu.
    let shown = |key: &str| -> bool { visible.get(key).copied().unwrap_or(true) };
    let mut group_one = Vec::new();
    if shown("toggleBar") {
        group_one.push(MenuEntry::item(MENU_TOGGLE_BAR, "显示/隐藏顶栏"));
    }
    if shown("dividers") {
        group_one.push(MenuEntry::check(
            MENU_TOGGLE_DIVIDERS,
            "分割线",
            dividers_shown,
        ));
    }
    if shown("monitor") {
        group_one.push(MenuEntry::check(
            MENU_TOGGLE_MONITOR,
            "系统监控",
            monitor_shown,
        ));
    }
    // v2.10.22: quick full / 2-character zone-name toggle, always available in
    // the shared menu (tray, top-bar label and taskbar-left right-click).
    group_one.push(MenuEntry::item(
        MENU_TOGGLE_ZONE_NAME,
        if zone_name_short {
            "分区名：切换为全称"
        } else {
            "分区名：切换为 2 字"
        },
    ));
    if shown("watchdog") {
        group_one.push(MenuEntry::check(
            MENU_TOGGLE_WATCHDOG,
            "崩溃后自动恢复",
            watchdog_enabled,
        ));
    }
    if shown("autostart") {
        group_one.push(MenuEntry::check(
            MENU_TOGGLE_AUTOSTART,
            "自启动",
            auto_start_enabled(),
        ));
    }
    let mut group_two = Vec::new();
    if shown("shortcutReview") {
        group_two.push(MenuEntry::item(MENU_SHORTCUT_REVIEW, "快捷方式复查"));
    }
    if shown("repairIcons") {
        group_two.push(MenuEntry::item(MENU_REPAIR_ICONS, "修复失效图标"));
    }
    // Locked entries are always present regardless of the map value.
    group_two.push(MenuEntry::item(MENU_SETTINGS, "设置"));
    if shown("about") {
        group_two.push(MenuEntry::item(MENU_ABOUT, "关于"));
    }
    group_two.push(MenuEntry::item(MENU_EXIT, "退出"));
    let mut entries = group_one;
    if !entries.is_empty() && !group_two.is_empty() {
        entries.push(MenuEntry::separator());
    }
    entries.extend(group_two);
    entries
}

pub fn tray_action_from_id(id: Option<u32>) -> TrayAction {
    match id {
        Some(MENU_TOGGLE_BAR) => TrayAction::ToggleBar,
        Some(MENU_TOGGLE_DIVIDERS) => TrayAction::ToggleDividers,
        Some(MENU_TOGGLE_MONITOR) => TrayAction::ToggleMonitor,
        Some(MENU_TOGGLE_WATCHDOG) => TrayAction::ToggleWatchdog,
        Some(MENU_TOGGLE_AUTOSTART) => TrayAction::ToggleAutoStart,
        Some(MENU_SHORTCUT_REVIEW) => TrayAction::ShortcutReview,
        Some(MENU_REPAIR_ICONS) => TrayAction::RepairBrokenIcons,
        Some(MENU_SETTINGS) => TrayAction::OpenSettings,
        Some(MENU_ABOUT) => TrayAction::OpenAbout,
        Some(MENU_TOGGLE_ZONE_NAME) => TrayAction::ToggleZoneName,
        Some(MENU_EXIT) => TrayAction::Exit,
        _ => TrayAction::None,
    }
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

/// Tray right-click menu: bottom edge at the cursor, like the system tray.
pub unsafe fn show_tray_menu(
    hwnd: HWND,
    dividers_shown: bool,
    monitor_shown: bool,
    watchdog_enabled: bool,
) -> TrayAction {
    let mut point: windows_sys::Win32::Foundation::POINT = zeroed();
    if GetCursorPos(&mut point) == 0 {
        return TrayAction::None;
    }
    show_tray_menu_at(
        hwnd,
        MenuPlacement::AbovePoint(point),
        dividers_shown,
        monitor_shown,
        watchdog_enabled,
    )
}

/// Top-bar left-label right-click menu: pops below the label without covering
/// the top bar. Uses the exact same entries/action mapping as the tray menu.
pub unsafe fn show_tray_menu_below(
    hwnd: HWND,
    screen_x: i32,
    screen_y: i32,
    dividers_shown: bool,
    monitor_shown: bool,
    watchdog_enabled: bool,
) -> TrayAction {
    show_tray_menu_at(
        hwnd,
        MenuPlacement::BelowPoint(windows_sys::Win32::Foundation::POINT {
            x: screen_x,
            y: screen_y,
        }),
        dividers_shown,
        monitor_shown,
        watchdog_enabled,
    )
}

unsafe fn show_tray_menu_at(
    hwnd: HWND,
    placement: MenuPlacement,
    dividers_shown: bool,
    monitor_shown: bool,
    watchdog_enabled: bool,
) -> TrayAction {
    let config = ConfigDocument::load_default();
    let visible = config.context_menu_items();
    let zone_name_short =
        config.taskbar_zone_name_mode() == laideskla::config::TASKBAR_ZONE_NAME_SHORT;
    let entries = tray_menu_entries(
        dividers_shown,
        monitor_shown,
        watchdog_enabled,
        &visible,
        zone_name_short,
    );
    tray_action_from_id(win32_menu::show_menu(hwnd, &entries, placement))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_menu_lists_shortcut_review_for_tray_and_left_label() {
        // Empty visibility map = legacy full menu (every key defaults visible).
        let entries = tray_menu_entries(true, true, false, &BTreeMap::new(), false);
        let labels: Vec<&str> = entries.iter().filter_map(MenuEntry::label).collect();
        assert_eq!(
            labels,
            vec![
                "显示/隐藏顶栏",
                "分割线",
                "系统监控",
                "分区名：切换为 2 字",
                "崩溃后自动恢复",
                "自启动",
                "快捷方式复查",
                "修复失效图标",
                "设置",
                "关于",
                "退出",
            ]
        );
        let ids: Vec<u32> = entries.iter().filter_map(MenuEntry::id).collect();
        assert!(ids.contains(&MENU_SHORTCUT_REVIEW));
        assert!(ids.contains(&MENU_REPAIR_ICONS));
        assert_eq!(
            tray_action_from_id(Some(MENU_REPAIR_ICONS)),
            TrayAction::RepairBrokenIcons
        );
        assert_eq!(
            tray_action_from_id(Some(MENU_SHORTCUT_REVIEW)),
            TrayAction::ShortcutReview
        );
        assert_eq!(
            tray_action_from_id(Some(MENU_TOGGLE_BAR)),
            TrayAction::ToggleBar
        );
        assert_eq!(
            tray_action_from_id(Some(MENU_SETTINGS)),
            TrayAction::OpenSettings
        );
        assert!(ids.contains(&MENU_ABOUT));
        let about = tray_action_from_id(Some(MENU_ABOUT));
        assert_eq!(about, TrayAction::OpenAbout);
        // All shared-menu ids are unique and inside the 0x5001..=0x500A range.
        let mut unique = ids.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), ids.len());
        assert_eq!(ids.len(), 11);
        assert!(ids.iter().all(|id| (0x5001..=0x500B).contains(id)));
        assert_eq!(
            tray_action_from_id(Some(MENU_TOGGLE_ZONE_NAME)),
            TrayAction::ToggleZoneName
        );
        // Label reflects the current zone-name mode.
        let short_entries = tray_menu_entries(true, true, false, &BTreeMap::new(), true);
        assert!(short_entries
            .iter()
            .any(|entry| entry.label() == Some("分区名：切换为全称")));
        assert_eq!(tray_action_from_id(Some(MENU_EXIT)), TrayAction::Exit);
        assert_eq!(tray_action_from_id(None), TrayAction::None);
    }

    #[test]
    fn v21016_default_trimmed_menu_shows_common_items_and_locks_settings_exit() {
        let visible = ConfigDocument::from_value(serde_json::json!({})).context_menu_items();
        let entries = tray_menu_entries(true, true, false, &visible, false);
        let labels: Vec<&str> = entries.iter().filter_map(MenuEntry::label).collect();
        assert_eq!(
            labels,
            vec![
                "显示/隐藏顶栏",
                "分割线",
                "系统监控",
                "分区名：切换为 2 字",
                "自启动",
                "设置",
                "退出"
            ]
        );
        let ids: Vec<u32> = entries.iter().filter_map(MenuEntry::id).collect();
        assert!(ids.contains(&MENU_SETTINGS));
        assert!(ids.contains(&MENU_EXIT));
        assert!(!ids.contains(&MENU_ABOUT));
        assert!(!ids.contains(&MENU_SHORTCUT_REVIEW));
        assert!(!ids.contains(&MENU_REPAIR_ICONS));
        assert!(!ids.contains(&MENU_TOGGLE_WATCHDOG));
        // Even a map that marks settings/exit hidden keeps them (no lockout).
        let mut hacked = BTreeMap::new();
        hacked.insert("settings".to_owned(), false);
        hacked.insert("exit".to_owned(), false);
        for key in [
            "toggleBar",
            "dividers",
            "monitor",
            "autostart",
            "watchdog",
            "shortcutReview",
            "repairIcons",
            "about",
        ] {
            hacked.insert(key.to_owned(), false);
        }
        let entries = tray_menu_entries(true, true, true, &hacked, false);
        let labels: Vec<&str> = entries.iter().filter_map(MenuEntry::label).collect();
        assert_eq!(labels, vec!["分区名：切换为 2 字", "设置", "退出"]);
        // Enabling only a tool item still yields no stray separator.
        let mut one_tool = BTreeMap::new();
        for key in [
            "toggleBar",
            "dividers",
            "monitor",
            "autostart",
            "watchdog",
            "repairIcons",
            "about",
        ] {
            one_tool.insert(key.to_owned(), false);
        }
        one_tool.insert("shortcutReview".to_owned(), true);
        let entries = tray_menu_entries(true, true, true, &one_tool, false);
        let labels: Vec<&str> = entries.iter().filter_map(MenuEntry::label).collect();
        assert_eq!(
            labels,
            vec!["分区名：切换为 2 字", "快捷方式复查", "设置", "退出"]
        );
        assert_eq!(
            entries
                .iter()
                .filter(|entry| matches!(entry, MenuEntry::Separator))
                .count(),
            1,
            "one separator between the always-present quick toggle and tools"
        );
    }
}
