#![cfg(windows)]
//! v2.10.26 / v2.10.33: logon autostart through ONE Windows Task Scheduler task.
//!
//! v2.10.33 unifies autostart on the scheduled task `LaiDeskLaAutostart`:
//!
//! * **on** — registers a logon-trigger task from a temporary UTF-16 XML
//!   definition (`schtasks /Create /TN LaiDeskLaAutostart /XML <tmp> /F`) so
//!   the action's `WorkingDirectory` (= the exe's folder), `ExecutionTimeLimit
//!   =PT0S`, battery flags and `Priority` are written, runs as
//!   `HighestAvailable` (`/RL HIGHEST` equivalent) and deletes the legacy
//!   `HKCU\...\Run` value (and the old `LaiDeskLa` task, if any);
//! * **off** — deletes `LaiDeskLaAutostart` (plus the legacy task) and clears
//!   the old Run value;
//! * **migration** — at startup, if the legacy `HKCU\...\Run` value still
//!   exists, it is migrated once to `LaiDeskLaAutostart` and removed, logging
//!   `autostart: migrated Run -> scheduled task LaiDeskLaAutostart …`. The
//!   migration is idempotent: once the Run value is gone it never runs again.
//!
//! `schtasks /Create` cannot express `WorkingDirectory` or the battery /
//! execution-time-limit settings, hence the XML path. The XML builder, UTF-16
//! encoder and migration decision are pure functions with unit tests.

use std::env;
use std::fs;
use std::mem::size_of;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::ptr::null_mut;

use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_SZ,
};

/// Fixed scheduled-task name (v2.10.33).
pub const TASK_NAME: &str = "LaiDeskLaAutostart";
/// Task name used by v2.10.26–v2.10.32; cleaned up on enable/disable/migration.
pub const LEGACY_TASK_NAME: &str = "LaiDeskLa";
const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "LaiDeskLa";
/// `CREATE_NO_WINDOW`: never flash a console window for schtasks.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Task Scheduler process priority class written to `<Priority>` (0 highest …
/// 10 idle; 4 = High, above the default 7 = Normal).
pub const TASK_PRIORITY: u32 = 4;
/// Dedicated logon → task ready check interval used only in documents below.

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn log(message: &str) {
    crate::windows_ui::log_error(message);
}

fn run_schtasks(args: &[&str]) -> Result<String, String> {
    let output = Command::new("schtasks")
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|error| format!("spawn failed: {error}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(format!(
            "exit={:?} stderr={}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

/// XML text escaping for element character data / attribute-free values.
/// Spaces are left untouched (Task Scheduler accepts them inside `<Command>`
/// and `<WorkingDirectory>`); `& < > " '` become their XML entities.
pub fn xml_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Task Scheduler 1.2 XML for `LaiDeskLaAutostart` (pure, unit-tested).
///
/// The task name itself is passed on the `schtasks` command line
/// ([`create_task_args`]); the XML carries the logon trigger, the
/// `HighestAvailable` run level, the exe command, the exe folder as
/// `WorkingDirectory`, unlimited run time (`PT0S`) and the battery settings
/// (never blocked by / stopped on battery).
pub fn autostart_task_xml(exe: &str, working_dir: &str, user_id: &str) -> String {
    let exe = xml_escape(exe);
    let working_dir = xml_escape(working_dir);
    let user_id = xml_escape(user_id);
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Author>LaiDeskLa</Author>
    <Description>LaiDeskLa logon autostart ({task})</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      <UserId>{user_id}</UserId>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{user_id}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>true</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <WakeToRun>false</WakeToRun>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>{priority}</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{exe}</Command>
      <WorkingDirectory>{working_dir}</WorkingDirectory>
    </Exec>
  </Actions>
</Task>
"#,
        task = TASK_NAME,
        priority = TASK_PRIORITY
    )
}

/// UTF-16 LE bytes with a BOM (`FF FE`) for `schtasks /XML`; the XML declares
/// `encoding="UTF-16"`, so non-ASCII paths (e.g. Chinese folder names) round
/// trip exactly.
pub fn encode_task_xml_utf16(xml: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(2 + xml.len() * 2);
    bytes.extend_from_slice(&[0xFF, 0xFE]);
    for unit in xml.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

/// `schtasks` arguments that register (and replace, `/F`) the autostart task
/// from a temporary XML file.
pub fn create_task_args(xml_path: &str) -> Vec<String> {
    vec![
        "/Create".to_owned(),
        "/TN".to_owned(),
        TASK_NAME.to_owned(),
        "/XML".to_owned(),
        xml_path.to_owned(),
        "/F".to_owned(),
    ]
}

/// `schtasks` arguments that delete a task by name.
pub fn delete_task_args(task_name: &str) -> Vec<String> {
    vec![
        "/Delete".to_owned(),
        "/TN".to_owned(),
        task_name.to_owned(),
        "/F".to_owned(),
    ]
}

/// Formats `DOMAIN\User` (or just `User` when no domain is present).
pub fn user_id_from(domain: Option<&str>, user: &str) -> Option<String> {
    let user = user.trim();
    if user.is_empty() {
        return None;
    }
    match domain.map(str::trim).filter(|value| !value.is_empty()) {
        Some(domain) => Some(format!("{domain}\\{user}")),
        None => Some(user.to_owned()),
    }
}

fn current_user_id() -> Result<String, String> {
    let domain = env::var("USERDOMAIN").ok();
    let user = env::var("USERNAME").map_err(|_| "USERNAME is not set".to_owned())?;
    user_id_from(domain.as_deref(), &user)
        .ok_or_else(|| "USERNAME is empty; cannot build the task principal".to_owned())
}

/// True when the `LaiDeskLaAutostart` logon task exists.
pub fn logon_task_exists() -> bool {
    run_schtasks(&["/Query", "/TN", TASK_NAME]).is_ok()
}

fn legacy_task_exists() -> bool {
    run_schtasks(&["/Query", "/TN", LEGACY_TASK_NAME]).is_ok()
}

/// Best-effort removal of the old v2.10.26–v2.10.32 `LaiDeskLa` task.
/// Returns `true` when it no longer exists afterwards.
fn delete_legacy_task() -> bool {
    if !legacy_task_exists() {
        return true;
    }
    let args = delete_task_args(LEGACY_TASK_NAME);
    let args_ref: Vec<&str> = args.iter().map(String::as_str).collect();
    let _ = run_schtasks(&args_ref);
    !legacy_task_exists()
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

/// True when the legacy `HKCU\...\Run\LaiDeskLa` value exists.
pub fn run_value_exists() -> bool {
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

/// Kept for completeness of the legacy registry helpers (never called on the
/// enable path any more: v2.10.33 writes no Run value).
#[allow(dead_code)]
fn write_run_value(exe: &str) -> Result<(), String> {
    let key = open_run_key(KEY_SET_VALUE, true)
        .map_err(|status| format!("open Run key failed: {status}"))?;
    let value_name = wide(RUN_VALUE);
    let command = format!("\"{exe}\"");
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
    unsafe { RegCloseKey(key) };
    if status == 0 {
        Ok(())
    } else {
        Err(format!("write startup value failed: {status}"))
    }
}

fn remove_run_value() -> Result<(), String> {
    let key = open_run_key(KEY_SET_VALUE, false)
        .map_err(|status| format!("open Run key failed: {status}"))?;
    let value_name = wide(RUN_VALUE);
    let status = unsafe { RegDeleteValueW(key, value_name.as_ptr()) };
    unsafe { RegCloseKey(key) };
    if status == 0 || status == 2 {
        Ok(())
    } else {
        Err(format!("delete startup value failed: {status}"))
    }
}

/// Autostart is on when the scheduled task or the legacy Run value exists.
pub fn auto_start_enabled() -> bool {
    logon_task_exists() || run_value_exists()
}

fn create_logon_task(exe: &str, working_dir: &str) -> Result<(), String> {
    let user = current_user_id()?;
    let xml = autostart_task_xml(exe, working_dir, &user);
    let path = env::temp_dir().join(format!(
        "LaiDeskLa-autostart-{}.xml",
        std::process::id()
    ));
    fs::write(&path, encode_task_xml_utf16(&xml))
        .map_err(|error| format!("write task xml failed: {error}"))?;
    let path_text = path.to_string_lossy().into_owned();
    let args = create_task_args(&path_text);
    let args_ref: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = run_schtasks(&args_ref);
    let _ = fs::remove_file(&path);
    result.map(|_| ())
}

/// Turns autostart on (registers `LaiDeskLaAutostart` from XML, removes the
/// legacy Run value and old task) or off (deletes both tasks and the Run
/// value), writing an `autostart: ...` diagnostic line either way.
pub fn set_auto_start(enabled: bool) -> Result<(), String> {
    if enabled {
        let exe_path = env::current_exe()
            .map_err(|error| format!("current_exe failed: {error}"))?;
        let exe = exe_path.to_string_lossy().into_owned();
        let working_dir = exe_path
            .parent()
            .map(|dir| dir.to_string_lossy().into_owned())
            .filter(|dir| !dir.is_empty())
            .ok_or_else(|| "executable has no parent directory".to_owned())?;
        match create_logon_task(&exe, &working_dir) {
            Ok(()) => {
                let cleaned = remove_run_value();
                let legacy_removed = delete_legacy_task();
                log(&format!(
                    "autostart: mode=task ok=1 task={TASK_NAME} workdir=\"{working_dir}\" run_level=HighestAvailable workdir_set=1 execution_time_limit=PT0S run_cleared={} legacy_task_removed={}",
                    cleaned.is_ok() as u8,
                    legacy_removed as u8
                ));
                Ok(())
            }
            Err(error) => {
                // v2.10.33: no silent Run-key fallback — report the failure so
                // the settings page/tray shows it; the user's old Run value
                // (if any) is left untouched for the next start.
                log(&format!(
                    "autostart: mode=task ok=0 task={TASK_NAME} reason=\"{error}\" fallback=none"
                ));
                Err(format!("创建计划任务 {TASK_NAME} 失败：{error}"))
            }
        }
    } else {
        let args = delete_task_args(TASK_NAME);
        let args_ref: Vec<&str> = args.iter().map(String::as_str).collect();
        let task_result = run_schtasks(&args_ref);
        let task_gone = !logon_task_exists();
        let legacy_removed = delete_legacy_task();
        let run_result = remove_run_value();
        let ok = task_gone && run_result.is_ok();
        log(&format!(
            "autostart: mode=task ok={} task_deleted={} task_rc={} legacy_task_removed={} run_ok={}",
            ok as u8,
            task_gone as u8,
            task_result.is_ok() as u8,
            legacy_removed as u8,
            run_result.is_ok() as u8
        ));
        if ok {
            Ok(())
        } else {
            Err(run_result
                .err()
                .unwrap_or_else(|| "scheduled task could not be removed".to_owned()))
        }
    }
}

/// What the startup migration should do with the legacy Run value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunMigration {
    /// Nothing to migrate (no Run value → also the state after one migration).
    None,
    /// Create `LaiDeskLaAutostart`, then delete the Run value.
    Migrate,
    /// The task already exists; only delete the duplicate Run value.
    CleanupRunOnly,
}

/// Decides the startup migration from three observed facts. The Run value is
/// only written when autostart was turned on and removed when it is turned
/// off, so its presence means the old autostart is on. `config_auto_start` is
/// the settings-page `autoStart` flag. Migrate when autostart should stay on
/// (config says on, or there is no task yet and the Run value is the only
/// autostart); if the task already exists and config says off, just clean the
/// stale Run value.
pub fn migration_decision(
    run_exists: bool,
    config_auto_start: bool,
    task_exists: bool,
) -> RunMigration {
    if !run_exists {
        return RunMigration::None;
    }
    if config_auto_start || !task_exists {
        RunMigration::Migrate
    } else {
        RunMigration::CleanupRunOnly
    }
}

/// One-time (idempotent) startup migration: legacy `HKCU\...\Run` →
/// scheduled task `LaiDeskLaAutostart`. Called from a short-lived background
/// thread so it never delays the first frame. If task creation fails the Run
/// value is kept so the next start retries; after success it is deleted and
/// the migration never runs again.
pub fn migrate_legacy_run_on_startup(config_auto_start: bool) {
    let run_exists = run_value_exists();
    let task_exists = logon_task_exists();
    match migration_decision(run_exists, config_auto_start, task_exists) {
        RunMigration::None => {}
        RunMigration::CleanupRunOnly => {
            let removed = remove_run_value();
            log(&format!(
                "autostart: migrated Run -> scheduled task {TASK_NAME} skipped=1 task_already=1 config_auto_start=0 run_cleared={}",
                removed.is_ok() as u8
            ));
        }
        RunMigration::Migrate => {
            let exe_path = match env::current_exe() {
                Ok(path) => path,
                Err(error) => {
                    log(&format!(
                        "autostart: migrated Run -> scheduled task {TASK_NAME} ok=0 current_exe failed: {error}"
                    ));
                    return;
                }
            };
            let Some(parent) = exe_path.parent() else {
                log(&format!(
                    "autostart: migrated Run -> scheduled task {TASK_NAME} ok=0 executable has no parent directory"
                ));
                return;
            };
            let exe = exe_path.to_string_lossy().into_owned();
            let working_dir = parent.to_string_lossy().into_owned();
            match create_logon_task(&exe, &working_dir) {
                Ok(()) => {
                    let removed = remove_run_value();
                    let legacy_removed = delete_legacy_task();
                    log(&format!(
                        "autostart: migrated Run -> scheduled task {TASK_NAME} ok=1 exe=\"{exe}\" workdir=\"{working_dir}\" run_cleared={} legacy_task_removed={} config_auto_start={}",
                        removed.is_ok() as u8,
                        legacy_removed as u8,
                        config_auto_start as u8
                    ));
                }
                Err(error) => {
                    log(&format!(
                        "autostart: migrated Run -> scheduled task {TASK_NAME} ok=0 reason=\"{error}\" run_kept=1"
                    ));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v21033_task_xml_has_logon_trigger_workdir_and_battery_settings() {
        let exe = r"C:\Program Files\Lai Desk\laideskla.exe";
        let dir = r"C:\Program Files\Lai Desk";
        let xml = autostart_task_xml(exe, dir, r"DESKTOP-1\zheng");
        assert!(xml.contains("<LogonTrigger>"));
        assert!(xml.contains("<Enabled>true</Enabled>"));
        assert!(xml.contains(r"<UserId>DESKTOP-1\zheng</UserId>"));
        assert!(xml.contains("<LogonType>InteractiveToken</LogonType>"));
        assert!(xml.contains("<RunLevel>HighestAvailable</RunLevel>"));
        assert!(xml.contains("<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>"));
        assert!(xml.contains("<StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>"));
        assert!(xml.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
        assert!(xml.contains(&format!("<Priority>{TASK_PRIORITY}</Priority>")));
        // Working directory carries the exe folder and spaces survive intact.
        assert!(xml.contains(&format!("<WorkingDirectory>{dir}</WorkingDirectory>")));
        assert!(xml.contains(&format!("<Command>{exe}</Command>")));
        // Exactly one action, command before working directory (schema order).
        assert_eq!(xml.matches("<Exec>").count(), 1);
        assert!(xml.find("<Command>").unwrap() < xml.find("<WorkingDirectory>").unwrap());
        assert!(xml.contains(TASK_NAME));
    }

    #[test]
    fn v21033_task_xml_escapes_special_characters_in_paths() {
        let exe = r#"C:\A&B <x> "q" 'p'\laideskla.exe"#;
        let dir = r#"C:\A&B <x> "q" 'p'"#;
        let xml = autostart_task_xml(exe, dir, r"DOM\user&<>");
        assert!(xml.contains(
            r#"<Command>C:\A&amp;B &lt;x&gt; &quot;q&quot; &apos;p&apos;\laideskla.exe</Command>"#
        ));
        assert!(xml.contains(
            r#"<WorkingDirectory>C:\A&amp;B &lt;x&gt; &quot;q&quot; &apos;p&apos;</WorkingDirectory>"#
        ));
        assert!(xml.contains(r"<UserId>DOM\user&amp;&lt;&gt;</UserId>"));
        // No raw ampersand / angle bracket from the paths leaks unescaped.
        assert!(!xml.contains("A&B"));
        assert_eq!(xml_escape("a & b < c > d \"e\" 'f'"), "a &amp; b &lt; c &gt; d &quot;e&quot; &apos;f&apos;");
        assert_eq!(xml_escape("C:\\Users\\张三\\桌面"), "C:\\Users\\张三\\桌面");
    }

    #[test]
    fn v21033_task_name_is_fixed_and_schtasks_args_use_it() {
        assert_eq!(TASK_NAME, "LaiDeskLaAutostart");
        assert_eq!(LEGACY_TASK_NAME, "LaiDeskLa");
        assert_eq!(
            create_task_args(r"C:\Temp\laideskla.xml"),
            vec![
                "/Create",
                "/TN",
                "LaiDeskLaAutostart",
                "/XML",
                r"C:\Temp\laideskla.xml",
                "/F"
            ]
        );
        assert_eq!(
            delete_task_args(TASK_NAME),
            vec!["/Delete", "/TN", "LaiDeskLaAutostart", "/F"]
        );
    }

    #[test]
    fn v21033_task_xml_utf16_round_trips_with_bom() {
        let xml = autostart_task_xml(
            r"C:\Users\张三\AppData\Local\LaiDeskLa\laideskla.exe",
            r"C:\Users\张三\AppData\Local\LaiDeskLa",
            r"DESKTOP-1\张三",
        );
        let bytes = encode_task_xml_utf16(&xml);
        assert_eq!(&bytes[..2], &[0xFF, 0xFE]);
        assert_eq!(bytes.len() % 2, 0);
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        assert_eq!(String::from_utf16(&units).unwrap(), xml);
        assert!(xml.contains("张三"));
    }

    #[test]
    fn v21033_user_id_prefers_domain_backslash_user() {
        assert_eq!(user_id_from(Some("DESKTOP-1"), "zheng").as_deref(), Some("DESKTOP-1\\zheng"));
        assert_eq!(user_id_from(None, "zheng").as_deref(), Some("zheng"));
        assert_eq!(user_id_from(Some("  "), " zheng ").as_deref(), Some("zheng"));
        assert_eq!(user_id_from(Some("DOM"), "   "), None);
    }

    #[test]
    fn v21033_migration_decision_runs_once_and_respects_config() {
        // No Run value → never migrate (also the post-migration steady state).
        assert_eq!(migration_decision(false, true, false), RunMigration::None);
        assert_eq!(migration_decision(false, true, true), RunMigration::None);
        assert_eq!(migration_decision(false, false, false), RunMigration::None);
        // Run value + config on → migrate (with or without an existing task).
        assert_eq!(migration_decision(true, true, false), RunMigration::Migrate);
        assert_eq!(migration_decision(true, true, true), RunMigration::Migrate);
        // Run value is the only autostart (tray toggle, config false, no task)
        // → migrate so the sensitive Run key disappears.
        assert_eq!(migration_decision(true, false, false), RunMigration::Migrate);
        // Task already there and config says off → only clean the stale value.
        assert_eq!(
            migration_decision(true, false, true),
            RunMigration::CleanupRunOnly
        );
    }
}
