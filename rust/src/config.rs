use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Keeps the complete JSON tree instead of deserializing only fields known to this
/// prototype. Unknown legacy/future fields remain intact when the app saves state.
#[derive(Clone, Debug)]
pub struct ConfigDocument {
    value: Value,
    source: Option<PathBuf>,
    load_path: Option<PathBuf>,
    load_issue: Option<String>,
    /// Set when a corrupted config file was renamed aside and the document was
    /// rebuilt from defaults; holds the backup file that kept the old bytes.
    corrupt_backup: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceInfo {
    pub path: PathBuf,
    pub title: String,
    pub hidden: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FenceInfo {
    pub block: u8,
    pub sub: u32,
    pub path: PathBuf,
    pub title: String,
    pub hidden: bool,
    pub locked: bool,
    pub item_positions: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceEntry {
    pub name: String,
    pub is_dir: bool,
}

pub struct FenceDraft<'a> {
    pub block: u8,
    pub sub: u32,
    pub title: &'a str,
    pub path: &'a Path,
    pub hidden: bool,
    pub locked: bool,
    pub default_hidden: bool,
}

const DEFAULT_BACKUP_COUNT: usize = 5;

/// Status-bar font size bounds (DIP). The bar is 28 DIP tall, so 16 DIP is the
/// largest size that still leaves room for the 1 DIP border and the 21 DIP
/// arrow glyphs; 10 DIP is the smallest readable size.
pub const TOPBAR_FONT_MIN: i32 = 10;
pub const TOPBAR_FONT_MAX: i32 = 16;
pub const TOPBAR_FONT_DEFAULT: i32 = 13;
/// Settings-page body/control font size bounds (DIP). 13 DIP is the default
/// inherited from v2.9.1 (`SETTINGS_BODY_DIP`).
pub const SETTINGS_FONT_MIN: i32 = 12;
pub const SETTINGS_FONT_MAX: i32 = 16;
pub const SETTINGS_FONT_DEFAULT: i32 = 13;
/// Appearance / theme settings (v2.9.3). `dark` keeps the long-standing
/// dark palette; `light` uses the light palette; `system` follows the
/// Windows `AppsUseLightTheme` personalisation setting. Missing or unknown
/// values fall back to `dark`.
pub const THEME_MODE_DARK: &str = "dark";
pub const THEME_MODE_LIGHT: &str = "light";
pub const THEME_MODE_SYSTEM: &str = "system";
pub const THEME_MODES: [&str; 3] = [THEME_MODE_DARK, THEME_MODE_LIGHT, THEME_MODE_SYSTEM];

/// Normalise a stored theme mode; unknown or hand-edited values fall back to
/// the dark default so the app is never left without a palette.
pub fn normalize_theme_mode(value: &str) -> &'static str {
    match value {
        THEME_MODE_LIGHT => THEME_MODE_LIGHT,
        THEME_MODE_SYSTEM => THEME_MODE_SYSTEM,
        _ => THEME_MODE_DARK,
    }
}

/// Resolve a theme mode to the concrete dark/light palette to paint with.
pub fn resolved_dark_theme(mode: &str, system_prefers_dark: bool) -> bool {
    match normalize_theme_mode(mode) {
        THEME_MODE_LIGHT => false,
        THEME_MODE_SYSTEM => system_prefers_dark,
        _ => true,
    }
}

fn backup_path_for(path: &Path, index: usize) -> PathBuf {
    let file_name = path.file_name().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!("{file_name}.bak{index}"))
}

/// `config.json` → `config.json.corrupt-20261218-112000` (same directory, so
/// the bytes never leave the config folder and the user can inspect them).
fn corrupt_backup_path(path: &Path) -> PathBuf {
    let file_name = path.file_name().unwrap_or_default().to_string_lossy();
    let stamp = local_timestamp();
    let mut candidate = path.with_file_name(format!("{file_name}.corrupt-{stamp}"));
    let mut index = 2;
    while candidate.exists() {
        candidate = path.with_file_name(format!("{file_name}.corrupt-{stamp}-{index}"));
        index += 1;
    }
    candidate
}

#[cfg(windows)]
#[repr(C)]
struct WinLocalTime {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milliseconds: u16,
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetLocalTime(time: *mut WinLocalTime);
}

/// Local wall-clock stamp for the corrupt backup name. Windows uses the local
/// time the user sees; other hosts (unit tests) fall back to UTC.
fn local_timestamp() -> String {
    #[cfg(windows)]
    {
        let mut now = WinLocalTime {
            year: 0,
            month: 0,
            day_of_week: 0,
            day: 0,
            hour: 0,
            minute: 0,
            second: 0,
            milliseconds: 0,
        };
        unsafe { GetLocalTime(&mut now) };
        if now.year > 0 {
            return format!(
                "{:04}{:02}{:02}-{:02}{:02}{:02}",
                now.year, now.month, now.day, now.hour, now.minute, now.second
            );
        }
    }
    timestamp_from_system_time(SystemTime::now())
}

fn timestamp_from_system_time(now: SystemTime) -> String {
    let seconds = now
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0) as i64;
    let days = seconds.div_euclid(86_400);
    let time_of_day = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}{month:02}{day:02}-{:02}{:02}{:02}",
        time_of_day / 3600,
        (time_of_day % 3600) / 60,
        time_of_day % 60
    )
}

/// Days since 1970-01-01 → proleptic Gregorian (year, month, day).
fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let days = days_since_epoch + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    };
    (year + i64::from(month <= 2), month as u32, day as u32)
}

fn clamp_backup_count(value: u64) -> usize {
    value.clamp(1, 20) as usize
}

fn configured_backup_count(value: &Value) -> usize {
    value
        .get("backupCount")
        .and_then(Value::as_u64)
        .map(clamp_backup_count)
        .unwrap_or(DEFAULT_BACKUP_COUNT)
}

fn rotate_config_backups(path: &Path, count: usize) -> io::Result<()> {
    if !path.is_file() {
        return Ok(());
    }
    for index in (1..count).rev() {
        let previous = backup_path_for(path, index);
        if previous.is_file() {
            fs::copy(&previous, backup_path_for(path, index + 1))?;
        }
    }
    fs::copy(path, backup_path_for(path, 1))?;
    for index in (count + 1)..=21 {
        let _ = fs::remove_file(backup_path_for(path, index));
    }
    Ok(())
}

fn atomic_write(path: &Path, value: &Value, replace: bool) -> io::Result<()> {
    if !replace && path.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "destination already exists",
        ));
    }
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let temp = parent.join(format!(".{name}.tmp-{nonce}"));
    let bytes = serde_json::to_vec_pretty(value)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    {
        use std::io::Write;
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
    }
    let result = if replace {
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            use windows_sys::Win32::Storage::FileSystem::{
                MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
            };
            let from: Vec<u16> = temp.as_os_str().encode_wide().chain(Some(0)).collect();
            let to: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
            let ok = unsafe {
                MoveFileExW(
                    from.as_ptr(),
                    to.as_ptr(),
                    MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
                )
            };
            if ok == 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        }
        #[cfg(not(windows))]
        {
            fs::rename(&temp, path)
        }
    } else {
        // The existence check is deliberately before writing; callers use export only
        // for a new path and therefore never overwrite an existing file or directory.
        fs::rename(&temp, path)
    };
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

impl ConfigDocument {
    pub fn from_value(value: Value) -> Self {
        Self {
            value,
            source: None,
            load_path: None,
            load_issue: None,
            corrupt_backup: None,
        }
    }

    pub fn load_default() -> Self {
        Self::load_from_path(migrated_config_path())
    }

    fn load_from_path(path: PathBuf) -> Self {
        match fs::read(&path) {
            Ok(bytes) => {
                let json_bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
                match serde_json::from_slice::<Value>(json_bytes) {
                    Ok(value) if value.is_object() => Self {
                        value,
                        source: Some(path.clone()),
                        load_path: Some(path),
                        load_issue: None,
                        corrupt_backup: None,
                    },
                    Ok(_) => Self::recover_corrupt(&path, "JSON root is not an object"),
                    Err(error) => Self::recover_corrupt(&path, &format!("invalid JSON ({error})")),
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                Self::empty(Some(path.clone()), Some(path), None)
            }
            Err(error) => Self::empty(
                None,
                Some(path.clone()),
                Some(format!(
                    "{}: cannot read config ({error}); refusing to overwrite",
                    path.display()
                )),
            ),
        }
    }

    fn empty(
        source: Option<PathBuf>,
        load_path: Option<PathBuf>,
        load_issue: Option<String>,
    ) -> Self {
        Self {
            value: Value::Object(Map::new()),
            source,
            load_path,
            load_issue,
            corrupt_backup: None,
        }
    }

    /// Handles a config file that was read but is not usable JSON.
    ///
    /// v2.9.0 (and earlier) refused to save anything once parsing failed, so a
    /// legacy `config.json` with a corrupted entry left the settings page
    /// unusable (`configuration source is unavailable; refusing to overwrite
    /// it`). The file's bytes are valuable, so they are renamed aside to
    /// `config.json.corrupt-<timestamp>` in the same directory; only then is a
    /// default document attached to the real path, which allows saving again.
    /// If the rename itself fails (permissions, read-only media), nothing is
    /// overwritten and saving stays refused.
    fn recover_corrupt(path: &Path, reason: &str) -> Self {
        let backup = corrupt_backup_path(path);
        match fs::rename(path, &backup) {
            Ok(()) => {
                let value = Value::Object(Map::new());
                if let Err(error) = atomic_write(path, &value, true) {
                    // The backup already holds the old bytes; a failed rebuild
                    // still leaves a usable document bound to the real path,
                    // and the next save retries the write.
                    return Self {
                        value,
                        source: Some(path.to_path_buf()),
                        load_path: Some(path.to_path_buf()),
                        load_issue: Some(format!(
                            "{}: {reason}; corrupted file backed up to {} but the rebuilt default could not be written ({error})",
                            path.display(),
                            backup.display()
                        )),
                        corrupt_backup: Some(backup),
                    };
                }
                Self {
                    value,
                    source: Some(path.to_path_buf()),
                    load_path: Some(path.to_path_buf()),
                    load_issue: Some(format!(
                        "{}: {reason}; corrupted file backed up to {} and rebuilt from defaults",
                        path.display(),
                        backup.display()
                    )),
                    corrupt_backup: Some(backup),
                }
            }
            Err(error) => Self::empty(
                None,
                Some(path.to_path_buf()),
                Some(format!(
                    "{}: {reason}; could not back up the corrupted file ({error}); refusing to overwrite",
                    path.display()
                )),
            ),
        }
    }

    pub fn source(&self) -> Option<&Path> {
        self.source.as_deref()
    }

    pub fn load_path(&self) -> Option<&Path> {
        self.load_path.as_deref()
    }

    pub fn load_issue(&self) -> Option<&str> {
        self.load_issue.as_deref()
    }

    /// Backup file that preserved a corrupted config, when this document was
    /// rebuilt from defaults during load.
    pub fn corrupt_backup(&self) -> Option<&Path> {
        self.corrupt_backup.as_deref()
    }

    pub fn as_value(&self) -> &Value {
        &self.value
    }

    pub fn show_topbar(&self) -> bool {
        self.value
            .get("showTopBar")
            .and_then(Value::as_bool)
            .unwrap_or(true)
    }

    pub fn set_show_topbar(&mut self, visible: bool) {
        if let Some(object) = self.value.as_object_mut() {
            object.insert("showTopBar".into(), json!(visible));
        }
    }

    /// Zone divider lines (box borders). C# FolderBox always drew a 1 DIP
    /// white-alpha border; the Rust port dropped it, so dividers simply
    /// vanished. Default on (C# look), tray-toggleable, persisted here.
    /// Separate from legacy `showZoneOverlay` (old 5-zone overlay, off).
    pub fn show_dividers(&self) -> bool {
        self.value
            .get("showDividers")
            .and_then(Value::as_bool)
            .unwrap_or(true)
    }

    pub fn set_show_dividers(&mut self, visible: bool) {
        if let Some(object) = self.value.as_object_mut() {
            object.insert("showDividers".into(), json!(visible));
        }
    }

    /// Whether the top bar draws the system monitor line. Default on; an old
    /// `config.json` without the key keeps working unchanged.
    ///
    /// The config is a free-form JSON tree (unknown fields are preserved), so this is
    /// read/written like `showTopBar`/`showDividers` rather than through a serde struct.
    /// Both spellings are accepted on read; `showMonitor` is written.
    pub fn show_monitor(&self) -> bool {
        self.value
            .get("showMonitor")
            .or_else(|| self.value.get("show_monitor"))
            .and_then(Value::as_bool)
            .unwrap_or(true)
    }

    pub fn set_show_monitor(&mut self, visible: bool) {
        if let Some(object) = self.value.as_object_mut() {
            object.insert("showMonitor".into(), json!(visible));
        }
    }

    /// Optional external crash recovery. Disabled by default so a deliberate
    /// exit or an unstable build is never relaunched without user opt-in.
    pub fn watchdog_enabled(&self) -> bool {
        self.value
            .get("watchdogEnabled")
            .or_else(|| self.value.get("watchdog_enabled"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    pub fn set_watchdog_enabled(&mut self, enabled: bool) {
        if let Some(object) = self.value.as_object_mut() {
            object.insert("watchdogEnabled".into(), json!(enabled));
        }
    }

    fn bool_setting(&self, key: &str, default: bool) -> bool {
        self.value
            .get(key)
            .and_then(Value::as_bool)
            .unwrap_or(default)
    }
    fn set_bool_setting(&mut self, key: &str, value: bool) {
        if let Some(object) = self.value.as_object_mut() {
            object.insert(key.into(), json!(value));
        }
    }
    fn set_string_setting(&mut self, key: &str, value: &str) {
        if let Some(object) = self.value.as_object_mut() {
            object.insert(key.into(), json!(value));
        }
    }
    fn set_u64_setting(&mut self, key: &str, value: u64) {
        if let Some(object) = self.value.as_object_mut() {
            object.insert(key.into(), json!(value));
        }
    }
    pub fn set_option_bool(&mut self, key: &str, value: bool) {
        self.set_bool_setting(key, value);
    }
    pub fn set_option_string(&mut self, key: &str, value: &str) {
        self.set_string_setting(key, value);
    }
    pub fn auto_start(&self) -> bool {
        self.bool_setting("autoStart", false)
    }
    pub fn set_auto_start(&mut self, value: bool) {
        self.set_bool_setting("autoStart", value);
    }
    pub fn overflow_badge(&self) -> bool {
        self.bool_setting("overflowBadge", true)
    }
    pub fn set_overflow_badge(&mut self, value: bool) {
        self.set_bool_setting("overflowBadge", value);
    }
    pub fn partition_fade_enabled(&self) -> bool {
        self.bool_setting("partitionFadeEnabled", true)
    }
    pub fn set_partition_fade_enabled(&mut self, value: bool) {
        self.set_bool_setting("partitionFadeEnabled", value);
    }
    pub fn clock_visible(&self) -> bool {
        self.bool_setting("clockVisible", true)
    }
    pub fn set_clock_visible(&mut self, value: bool) {
        self.set_bool_setting("clockVisible", value);
    }
    pub fn clock_format(&self) -> String {
        if self.value.get("clockFormat").and_then(Value::as_str) == Some("12h") {
            "12h"
        } else {
            "24h"
        }
        .into()
    }
    pub fn set_clock_format(&mut self, value: &str) {
        self.set_string_setting("clockFormat", if value == "12h" { "12h" } else { "24h" });
    }
    pub fn show_date(&self) -> bool {
        self.bool_setting("showDate", true)
    }
    pub fn set_show_date(&mut self, value: bool) {
        self.set_bool_setting("showDate", value);
    }
    pub fn show_weekday(&self) -> bool {
        self.bool_setting("showWeekday", true)
    }
    pub fn set_show_weekday(&mut self, value: bool) {
        self.set_bool_setting("showWeekday", value);
    }
    pub fn show_version(&self) -> bool {
        self.bool_setting("showVersion", true)
    }
    pub fn set_show_version(&mut self, value: bool) {
        self.set_bool_setting("showVersion", value);
    }
    /// Top-bar date format (v2.9.9, #5273/#5276): `dot` (default, `12.18`),
    /// `ymd_dot` (`2026.12.18`), `zh` (`12月18日`), `ymd_zh`
    /// (`2026年12月18日`), `slash` (`12/18`), `ymd_slash` (`2026/12/18`).
    /// Missing or unknown values fall back to `dot`.
    pub fn date_format(&self) -> String {
        crate::monitor::bar::normalize_date_format(
            self.value
                .get("dateFormat")
                .and_then(Value::as_str)
                .unwrap_or("dot"),
        )
    }
    pub fn set_date_format(&mut self, value: &str) {
        let normalized = crate::monitor::bar::normalize_date_format(value);
        self.set_string_setting("dateFormat", &normalized);
    }
    /// Whether the top-bar clock shows seconds (v2.9.9, #5284). Default off;
    /// missing or non-boolean values stay off.
    pub fn show_seconds(&self) -> bool {
        self.bool_setting("showSeconds", false)
    }
    pub fn set_show_seconds(&mut self, value: bool) {
        self.set_bool_setting("showSeconds", value);
    }
    /// Selectable date formats in settings order: `(code, label)`.
    pub const DATE_FORMAT_OPTIONS: [(&'static str, &'static str); 6] = [
        ("dot", "12.18"),
        ("ymd_dot", "2026.12.18"),
        ("zh", "12月18日"),
        ("ymd_zh", "2026年12月18日"),
        ("slash", "12/18"),
        ("ymd_slash", "2026/12/18"),
    ];
    /// Whether the top bar shows its search box (v2.9.7, #5142). Default on;
    /// an old `config.json` without `showSearch` keeps the search box visible.
    /// When off, the search box width is released to the monitor line.
    pub fn show_search(&self) -> bool {
        self.bool_setting("showSearch", true)
    }
    pub fn set_show_search(&mut self, value: bool) {
        self.set_bool_setting("showSearch", value);
    }
    /// Top-bar text size in DIP. Missing keys fall back to 13 DIP (the v2.9.1
    /// design); out-of-range values stored by hand or by an older build are
    /// clamped so the 28 DIP bar can never be overrun.
    pub fn topbar_font_size(&self) -> i32 {
        self.value
            .get("topbarFontSize")
            .and_then(Value::as_i64)
            .map(|value| (value as i32).clamp(TOPBAR_FONT_MIN, TOPBAR_FONT_MAX))
            .unwrap_or(TOPBAR_FONT_DEFAULT)
    }
    pub fn set_topbar_font_size(&mut self, value: i32) {
        let clamped = value.clamp(TOPBAR_FONT_MIN, TOPBAR_FONT_MAX);
        if let Some(object) = self.value.as_object_mut() {
            object.insert("topbarFontSize".into(), json!(clamped));
        }
    }
    /// Settings-page body/control text size in DIP (12–16, default 13).
    pub fn settings_font_size(&self) -> i32 {
        self.value
            .get("settingsFontSize")
            .and_then(Value::as_i64)
            .map(|value| (value as i32).clamp(SETTINGS_FONT_MIN, SETTINGS_FONT_MAX))
            .unwrap_or(SETTINGS_FONT_DEFAULT)
    }
    pub fn set_settings_font_size(&mut self, value: i32) {
        let clamped = value.clamp(SETTINGS_FONT_MIN, SETTINGS_FONT_MAX);
        if let Some(object) = self.value.as_object_mut() {
            object.insert("settingsFontSize".into(), json!(clamped));
        }
    }
    /// Appearance mode: `dark` (default), `light` or `system`.
    pub fn theme_mode(&self) -> String {
        normalize_theme_mode(
            self.value
                .get("themeMode")
                .and_then(Value::as_str)
                .unwrap_or(THEME_MODE_DARK),
        )
        .to_owned()
    }
    pub fn set_theme_mode(&mut self, value: &str) {
        if let Some(object) = self.value.as_object_mut() {
            object.insert("themeMode".into(), json!(normalize_theme_mode(value)));
        }
    }
    pub fn set_monitor_interval_ms(&mut self, value: u64) {
        self.set_u64_setting("monitorIntervalMs", value.clamp(250, 10_000));
    }
    pub fn backup_count(&self) -> usize {
        configured_backup_count(&self.value)
    }
    pub fn set_backup_count(&mut self, value: usize) {
        self.set_u64_setting("backupCount", value.clamp(1, 20) as u64);
    }
    pub fn pinyin_initials(&self) -> bool {
        self.bool_setting("pinyinInitials", true)
    }
    pub fn set_pinyin_initials(&mut self, value: bool) {
        self.set_bool_setting("pinyinInitials", value);
    }
    pub fn global_hotkey_enabled(&self) -> bool {
        self.bool_setting("globalHotkeyEnabled", true)
    }
    pub fn set_global_hotkey_enabled(&mut self, value: bool) {
        self.set_bool_setting("globalHotkeyEnabled", value);
    }
    pub fn global_hotkey(&self) -> String {
        self.value
            .get("globalHotkey")
            .and_then(Value::as_str)
            .unwrap_or("Ctrl+Alt+Space")
            .into()
    }
    pub fn set_global_hotkey(&mut self, value: &str) {
        self.set_string_setting("globalHotkey", value);
    }
    fn bool_map(&self, key: &str, names: &[&str], default: bool) -> BTreeMap<String, bool> {
        names
            .iter()
            .map(|name| {
                (
                    (*name).into(),
                    self.value
                        .get(key)
                        .and_then(|v| v.get(*name))
                        .and_then(Value::as_bool)
                        .unwrap_or(default),
                )
            })
            .collect()
    }
    fn set_nested_bool(&mut self, key: &str, name: &str, value: bool) {
        if let Some(object) = self.value.as_object_mut() {
            let child = object.entry(key).or_insert_with(|| json!({}));
            if let Some(map) = child.as_object_mut() {
                map.insert(name.into(), json!(value));
            }
        }
    }
    pub fn monitor_items(&self) -> BTreeMap<String, bool> {
        let mut items = self.bool_map(
            "monitorItems",
            &["network", "cpu", "memory", "disk", "gpu", "temperature"],
            true,
        );
        let legacy_network = items.get("network").copied().unwrap_or(true);
        for name in ["networkUpload", "networkDownload"] {
            let enabled = self
                .value
                .get("monitorItems")
                .and_then(|value| value.get(name))
                .and_then(Value::as_bool)
                .unwrap_or(legacy_network);
            items.insert(name.to_owned(), enabled);
        }
        // v2.9.3 splits the single temperature switch into three independent
        // switches. Missing new keys inherit the legacy `temperature` master
        // value (default true) so existing config files keep their look.
        let legacy_temperature = items.get("temperature").copied().unwrap_or(true);
        for name in ["cpuTemperature", "diskTemperature", "gpuTemperature"] {
            let enabled = self
                .value
                .get("monitorItems")
                .and_then(|value| value.get(name))
                .and_then(Value::as_bool)
                .unwrap_or(legacy_temperature);
            items.insert(name.to_owned(), enabled);
        }
        items
    }
    pub fn set_monitor_item(&mut self, name: &str, value: bool) {
        self.set_nested_bool("monitorItems", name, value);
    }
    /// Which physical GPU adapter the single top-bar GPU field follows (v2.9.4).
    /// `gpuAdapter` is `auto` (default), `luid:0x<high>:0x<low>` or `index:<n>`;
    /// missing or unknown values fall back to `auto`.
    pub fn gpu_adapter(&self) -> String {
        crate::monitor::aggregate::normalize_gpu_adapter(
            self.value
                .get("gpuAdapter")
                .and_then(Value::as_str)
                .unwrap_or("auto"),
        )
    }
    pub fn set_gpu_adapter(&mut self, value: &str) {
        let normalized = crate::monitor::aggregate::normalize_gpu_adapter(value);
        if let Some(object) = self.value.as_object_mut() {
            object.insert("gpuAdapter".into(), json!(normalized));
        }
    }
    /// Which volume the single top-bar DISK field follows (v2.9.6).
    /// `diskDrive` is `auto` (default, system drive first) or a drive letter
    /// such as `C:` / `D:`; missing or unknown values fall back to `auto`.
    pub fn disk_drive(&self) -> String {
        crate::monitor::model::normalize_disk_drive(
            self.value
                .get("diskDrive")
                .and_then(Value::as_str)
                .unwrap_or("auto"),
        )
    }
    pub fn set_disk_drive(&mut self, value: &str) {
        let normalized = crate::monitor::model::normalize_disk_drive(value);
        if let Some(object) = self.value.as_object_mut() {
            object.insert("diskDrive".into(), json!(normalized));
        }
    }
    /// Monitor label language (v2.9.6): `monitorLabelLang` is `en` (default,
    /// `CPU `/`MEM `/`DISK `/`GPU `) or `zh` (`CPU `/`内存 `/`硬盘 `/`显卡 `);
    /// missing or unknown values fall back to `en`.
    pub fn monitor_label_lang(&self) -> String {
        crate::monitor::bar::normalize_label_lang(
            self.value
                .get("monitorLabelLang")
                .and_then(Value::as_str)
                .unwrap_or("en"),
        )
    }
    pub fn set_monitor_label_lang(&mut self, value: &str) {
        let normalized = crate::monitor::bar::normalize_label_lang(value);
        if let Some(object) = self.value.as_object_mut() {
            object.insert("monitorLabelLang".into(), json!(normalized));
        }
    }
    /// v2.9.9 (#5196): per-item label language keys (`en` default / `zh`).
    /// The top-level key (`cpuLabel`, `memLabel`, `diskLabel`, `gpuLabel`) is
    /// preferred; a key inside `monitorItems` is also accepted. Missing keys
    /// inherit the legacy `monitorLabelLang` value so old configs keep their
    /// look, while each item can now be switched independently.
    pub fn monitor_item_label_lang(&self, item: &str) -> String {
        let key = match item {
            "cpu" => "cpuLabel",
            "disk" => "diskLabel",
            "gpu" => "gpuLabel",
            "mem" | "memory" => "memLabel",
            _ => return self.monitor_label_lang(),
        };
        let raw = self
            .value
            .get(key)
            .and_then(Value::as_str)
            .or_else(|| {
                self.value
                    .get("monitorItems")
                    .and_then(|items| items.get(key))
                    .and_then(Value::as_str)
            });
        match raw {
            Some(value) => crate::monitor::bar::normalize_label_lang(value),
            None => self.monitor_label_lang(),
        }
    }
    pub fn set_monitor_item_label_lang(&mut self, item: &str, value: &str) {
        let key = match item {
            "cpu" => "cpuLabel",
            "disk" => "diskLabel",
            "gpu" => "gpuLabel",
            "mem" | "memory" => "memLabel",
            _ => return,
        };
        let normalized = crate::monitor::bar::normalize_label_lang(value);
        if let Some(object) = self.value.as_object_mut() {
            object.insert(key.into(), json!(normalized));
        }
    }
    /// Effective per-item label languages used by the top-bar monitor line.
    pub fn monitor_label_langs(&self) -> crate::monitor::bar::LabelLangs {
        crate::monitor::bar::LabelLangs::parse(
            &self.monitor_item_label_lang("cpu"),
            &self.monitor_item_label_lang("disk"),
            &self.monitor_item_label_lang("gpu"),
            &self.monitor_item_label_lang("mem"),
        )
    }
    pub fn search_scope(&self) -> BTreeMap<String, bool> {
        self.bool_map("searchScope", &["partitions", "desktop", "startMenu"], true)
    }
    pub fn set_search_scope(&mut self, name: &str, value: bool) {
        self.set_nested_bool("searchScope", name, value);
    }
    pub fn fence_default_hidden(&self, block: u8) -> bool {
        self.value
            .get("defaultHiddenByBlock")
            .and_then(|settings| settings.get(block.to_string()))
            .and_then(Value::as_bool)
            .or_else(|| {
                self.value
                    .get("fences")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .find(|fence| fence.get("block").and_then(Value::as_u64) == Some(block as u64))
                    .and_then(|fence| fence.get("defaultHidden"))
                    .and_then(Value::as_bool)
            })
            .unwrap_or(block != 5)
    }
    pub fn set_fence_default_hidden(&mut self, block: u8, value: bool) {
        if let Some(object) = self.value.as_object_mut() {
            let settings = object
                .entry("defaultHiddenByBlock")
                .or_insert_with(|| json!({}));
            if let Some(settings) = settings.as_object_mut() {
                settings.insert(block.to_string(), json!(value));
            }
        }
        if let Some(fences) = self.value.get_mut("fences").and_then(Value::as_array_mut) {
            for fence in fences
                .iter_mut()
                .filter(|fence| fence.get("block").and_then(Value::as_u64) == Some(block as u64))
            {
                if let Some(object) = fence.as_object_mut() {
                    object.insert("defaultHidden".into(), json!(value));
                }
            }
        }
    }

    pub fn set_fence_default_hidden_for_sub(&mut self, block: u8, sub: u32, value: bool) {
        let fence = self
            .value
            .get_mut("fences")
            .and_then(Value::as_array_mut)
            .and_then(|items| {
                items.iter_mut().find(|fence| {
                    fence.get("block").and_then(Value::as_u64) == Some(block as u64)
                        && fence.get("sub").and_then(Value::as_u64) == Some(sub as u64)
                })
            });
        if let Some(object) = fence.and_then(Value::as_object_mut) {
            object.insert("defaultHidden".into(), json!(value));
        } else {
            self.set_fence_default_hidden(block, value);
        }
    }

    /// Sampling interval for the monitor thread in milliseconds (default 1000).
    /// Clamped to 250–10000 ms so a bad value cannot spin the machine or freeze the
    /// line. `monitorIntervalMs` is written; `monitor_interval_ms` is accepted too.
    pub fn monitor_interval_ms(&self) -> u64 {
        self.value
            .get("monitorIntervalMs")
            .or_else(|| self.value.get("monitor_interval_ms"))
            .and_then(Value::as_u64)
            .unwrap_or(1000)
            .clamp(250, 10_000)
    }

    /// Return blocks 2–5 in the same camelCase schema as the C# v1.4.3 config.
    pub fn fences(&self) -> Vec<FenceInfo> {
        self.value
            .get("fences")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|fence| {
                let block = u8::try_from(fence.get("block")?.as_i64()?).ok()?;
                if !(2..=5).contains(&block) {
                    return None;
                }
                let raw_path = fence.get("folderPath")?.as_str()?.trim();
                if raw_path.is_empty() {
                    return None;
                }
                let path = PathBuf::from(raw_path);
                let title = folder_display_name(raw_path)
                    .or_else(|| {
                        fence
                            .get("title")
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                    })
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(|| format!("区块 {block}"));
                let sub = fence
                    .get("sub")
                    .and_then(Value::as_u64)
                    .and_then(|value| u32::try_from(value).ok())
                    .unwrap_or(1);
                // v1.4.3 wrote the currently selected sub-division's positions to
                // itemPositions. Newer files may retain that field as a legacy
                // fallback while storing every sub-division under subPositions.
                let item_positions = positions_for_subdivision(fence, sub);
                Some(FenceInfo {
                    block,
                    sub,
                    path,
                    title,
                    hidden: fence
                        .get("hidden")
                        .and_then(Value::as_bool)
                        .unwrap_or(block != 5),
                    locked: fence
                        .get("locked")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    item_positions,
                })
            })
            .collect()
    }

    pub fn fence(&self, block: u8) -> Option<FenceInfo> {
        self.fences().into_iter().find(|fence| fence.block == block)
    }

    /// Update a fence binding/status while preserving every unknown JSON field.
    pub fn update_fence(
        &mut self,
        block: u8,
        sub: u32,
        title: &str,
        path: &Path,
        hidden: bool,
        locked: bool,
    ) {
        if !(2..=5).contains(&block) {
            return;
        }
        let array = self
            .value
            .as_object_mut()
            .expect("config root remains object")
            .entry("fences")
            .or_insert_with(|| Value::Array(Vec::new()))
            .as_array_mut()
            .expect("fences must be an array");
        // Prefer an exact block/sub match. For the legacy one-record-per-block
        // shape, retain the old API behaviour and update its sole block record.
        let exact_index = array.iter().position(|item| {
            item.get("block").and_then(Value::as_u64) == Some(block as u64)
                && item.get("sub").and_then(Value::as_u64) == Some(sub as u64)
        });
        let legacy_index = array
            .iter()
            .enumerate()
            .filter(|(_, item)| item.get("block").and_then(Value::as_u64) == Some(block as u64))
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        let index = exact_index.or_else(|| (legacy_index.len() == 1).then(|| legacy_index[0]));
        let value = if let Some(index) = index {
            &mut array[index]
        } else {
            array.push(json!({
                "id": format!("rust-block-{block}"), "block": block,
                "sub": sub, "title": title, "folderPath": path.to_string_lossy(),
                "hidden": hidden, "locked": locked,
                "itemPositions": {}, "subPositions": {}
            }));
            array.last_mut().expect("just pushed a fence")
        };
        let object = value
            .as_object_mut()
            .expect("fence entry must be an object");
        object.insert("block".into(), json!(block));
        object.insert("sub".into(), json!(sub));
        object.insert("title".into(), json!(title));
        object.insert("folderPath".into(), json!(path.to_string_lossy().as_ref()));
        object.insert("hidden".into(), json!(hidden));
        object.insert("locked".into(), json!(locked));
    }

    pub fn add_fence(&mut self, draft: FenceDraft<'_>) {
        let FenceDraft {
            block,
            sub,
            title,
            path,
            hidden,
            locked,
            default_hidden,
        } = draft;
        if !(2..=5).contains(&block)
            || self
                .value
                .get("fences")
                .and_then(Value::as_array)
                .is_some_and(|items| {
                    items.iter().any(|item| {
                        item.get("block").and_then(Value::as_u64) == Some(block as u64)
                            && item.get("sub").and_then(Value::as_u64) == Some(sub as u64)
                    })
                })
        {
            return;
        }
        let array = self
            .value
            .as_object_mut()
            .expect("config root remains object")
            .entry("fences")
            .or_insert_with(|| Value::Array(Vec::new()))
            .as_array_mut()
            .expect("fences must be an array");
        array.push(json!({
            "id": format!("rust-block-{block}-{sub}"),
            "block": block,
            "sub": sub,
            "title": title,
            "folderPath": path.to_string_lossy(),
            "hidden": hidden,
            "locked": locked,
            "defaultHidden": default_hidden,
            "itemPositions": {},
            "subPositions": {}
        }));
    }

    pub fn set_item_positions(
        &mut self,
        block: u8,
        sub: u32,
        positions: &BTreeMap<String, String>,
    ) {
        let Some(array) = self.value.get_mut("fences").and_then(Value::as_array_mut) else {
            return;
        };
        let exact_index = array.iter().position(|item| {
            item.get("block").and_then(Value::as_u64) == Some(block as u64)
                && item.get("sub").and_then(Value::as_u64) == Some(sub as u64)
        });
        let block_indices: Vec<_> = array
            .iter()
            .enumerate()
            .filter(|(_, item)| item.get("block").and_then(Value::as_u64) == Some(block as u64))
            .map(|(index, _)| index)
            .collect();
        let Some(index) = exact_index.or_else(|| {
            // The old format has one record per block and no reliable
            // sub-specific record to select. Keep that compatibility path.
            (block_indices.len() == 1).then(|| block_indices[0])
        }) else {
            return;
        };
        let fence = &mut array[index];
        let Some(object) = fence.as_object_mut() else {
            return;
        };
        object.insert(
            "itemPositions".into(),
            serde_json::to_value(positions).unwrap_or_else(|_| json!({})),
        );
        let sub_positions = object.entry("subPositions").or_insert_with(|| json!({}));
        if let Some(sub_map) = sub_positions.as_object_mut() {
            sub_map.insert(
                sub.to_string(),
                serde_json::to_value(positions).unwrap_or_else(|_| json!({})),
            );
        }
    }

    /// Persist via same-directory temporary file and an atomic replace. It writes
    /// only the configured path, so development and tests must set the override.
    pub fn save(&self) -> io::Result<()> {
        let path = self.source.as_ref().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::PermissionDenied,
                "configuration source is unavailable; refusing to overwrite it",
            )
        })?;
        rotate_config_backups(path, configured_backup_count(&self.value))?;
        atomic_write(path, &self.value, true)
    }

    pub fn config_backup_path(&self, index: usize) -> Option<PathBuf> {
        self.source
            .as_deref()
            .map(|path| backup_path_for(path, index))
    }

    fn parse_object(path: &Path) -> io::Result<Value> {
        let bytes = fs::read(path)?;
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
        let value: Value = serde_json::from_slice(bytes)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        if !value.is_object() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "JSON root must be an object",
            ));
        }
        Ok(value)
    }

    pub fn export_to(&self, dest: &Path) -> io::Result<()> {
        if dest.exists() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "export destination exists",
            ));
        }
        atomic_write(dest, &self.value, false)
    }

    pub fn import_from(&mut self, src: &Path) -> io::Result<()> {
        let imported = Self::parse_object(src)?;
        let path = self.source.clone().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::PermissionDenied,
                "configuration source is unavailable",
            )
        })?;
        rotate_config_backups(&path, configured_backup_count(&self.value))?;
        atomic_write(&path, &imported, true)?;
        self.value = imported;
        Ok(())
    }

    pub fn restore_backup(&mut self, index: usize) -> io::Result<()> {
        if !(1..=self.backup_count()).contains(&index) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "backup index out of range",
            ));
        }
        let path = self.source.clone().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::PermissionDenied,
                "configuration source is unavailable",
            )
        })?;
        let restored = Self::parse_object(&backup_path_for(&path, index))?;
        rotate_config_backups(&path, self.backup_count())?;
        atomic_write(&path, &restored, true)?;
        self.value = restored;
        Ok(())
    }

    pub fn reset_layout(&mut self) {
        if let Some(array) = self.value.get_mut("fences").and_then(Value::as_array_mut) {
            for fence in array {
                let block = fence.get("block").and_then(Value::as_u64).unwrap_or(0);
                if let Some(object) = fence.as_object_mut() {
                    object.remove("itemPositions");
                    object.remove("subPositions");
                    object.remove("defaultHidden");
                    object.insert("hidden".into(), json!(block != 5));
                    object.insert("locked".into(), json!(false));
                }
            }
        }
        for key in [
            "layout",
            "windowPositions",
            "itemPositions",
            "defaultHiddenByBlock",
        ] {
            self.value.as_object_mut().map(|object| object.remove(key));
        }
    }

    /// Locate the current block-5 folder from the v1.4.3 `fences` collection.
    pub fn workspace(&self) -> Option<WorkspaceInfo> {
        let fence = self.fence(5)?;
        Some(WorkspaceInfo {
            path: fence.path,
            title: fence.title,
            hidden: fence.hidden,
        })
    }

    pub fn workspace_path_or_default(&self) -> PathBuf {
        self.workspace()
            .map(|workspace| workspace.path)
            .unwrap_or_else(|| fences_root().join("5.1.工作分区"))
    }

    /// Prefer the root recorded by the user's current v1.4.3 folder bindings.
    /// This keeps partition discovery aligned with `folderPath` even when the
    /// process has a missing or stale OneDrive environment variable.
    pub fn partition_root_or_default(&self) -> PathBuf {
        self.fences()
            .into_iter()
            .find_map(|fence| fence.path.parent().map(Path::to_path_buf))
            .unwrap_or_else(fences_root)
    }
}

pub fn config_path() -> PathBuf {
    if let Some(override_dir) = env::var_os("LAIDESKLA_CONFIG_DIR")
        .filter(|value| !value.is_empty())
        .or_else(|| env::var_os("LAIDESK_CONFIG_DIR").filter(|value| !value.is_empty()))
        .or_else(|| env::var_os("DESKTOPFENCES_CONFIG_DIR").filter(|value| !value.is_empty()))
    {
        return PathBuf::from(override_dir).join("config.json");
    }
    if let Some(app_data) = env::var_os("APPDATA").filter(|value| !value.is_empty()) {
        return PathBuf::from(app_data)
            .join("LaiDeskLa")
            .join("config.json");
    }
    if let Some(home) = env::var_os("HOME").filter(|value| !value.is_empty()) {
        return PathBuf::from(home)
            .join(".config")
            .join("LaiDeskLa")
            .join("config.json");
    }
    PathBuf::from("config.json")
}

pub fn config_backup_path(index: usize) -> PathBuf {
    backup_path_for(&config_path(), index)
}

/// Pre-rename config locations, siblings of the LaiDeskLa one:
/// the short-lived LaiDesk name first, then the original DesktopFences.
fn legacy_config_paths() -> Vec<PathBuf> {
    let current = config_path();
    let Some(parent) = current.parent() else {
        return Vec::new();
    };
    if parent.file_name().is_some_and(|name| name == "LaiDeskLa") {
        ["LaiDesk", "DesktopFences"]
            .iter()
            .map(|name| parent.with_file_name(name).join("config.json"))
            .collect()
    } else {
        Vec::new()
    }
}

/// Config path to load, migrating a pre-rename config by copying it to
/// the LaiDeskLa location (the old file is kept untouched).
/// If the copy fails, fall back to loading the legacy file in place so
/// existing partitions are never lost to the rename.
fn migrated_config_path() -> PathBuf {
    let current = config_path();
    if current.is_file() {
        return current;
    }
    if let Some(legacy) = legacy_config_paths()
        .into_iter()
        .find(|path| path.is_file())
    {
        let copied = current
            .parent()
            .map(fs::create_dir_all)
            .transpose()
            .and_then(|_| fs::copy(&legacy, &current));
        if copied.is_err() {
            return legacy;
        }
    }
    current
}

/// Default partition root: `$LAIDESKLA_ROOT`, else the pre-rename
/// `OneDrive/文档/桌面` when it already holds numbered partitions
/// (existing installs keep their folders), else `Documents/LaiDeskLa`
/// for a true first run. Existing configs keep their recorded folders;
/// this default only applies when there are no bindings.
pub fn fences_root() -> PathBuf {
    if let Some(override_root) = env::var_os("LAIDESKLA_ROOT")
        .filter(|value| !value.is_empty())
        .or_else(|| env::var_os("LAIDESK_ROOT").filter(|value| !value.is_empty()))
    {
        return PathBuf::from(override_root);
    }
    let home = env::var_os("USERPROFILE")
        .or_else(|| env::var_os("HOME"))
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let legacy_root = env::var_os("OneDrive")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join("OneDrive"))
        .join("文档")
        .join("桌面");
    let legacy_in_use = (2..=5).any(|block| {
        crate::partitions::scan_block(&legacy_root, block)
            .map(|parts| !parts.is_empty())
            .unwrap_or(false)
    });
    if legacy_in_use {
        return legacy_root;
    }
    // Short-lived LaiDesk first-run root, if it already holds partitions.
    let interim_root = home.join("Documents").join("LaiDesk");
    let interim_in_use = (2..=5).any(|block| {
        crate::partitions::scan_block(&interim_root, block)
            .map(|parts| !parts.is_empty())
            .unwrap_or(false)
    });
    if interim_in_use {
        interim_root
    } else {
        home.join("Documents").join("LaiDeskLa")
    }
}

/// Default partitions created on a true first run (no config bindings and
/// no numbered folders yet). Block 1 is the real desktop and is not ours.
pub const DEFAULT_PARTITIONS: [(u8, &str); 4] = [
    (2, "常用工具"),
    (3, "文档资料"),
    (4, "娱乐影音"),
    (5, "工作分区"),
];

impl ConfigDocument {
    /// First-run bootstrap. Returns the folders created (empty when the
    /// config already has bindings or numbered folders already exist, in
    /// which case nothing is touched). Creates the default partition
    /// folders under `root`, records them in the config and saves it.
    pub fn ensure_first_run(&mut self, root: &Path) -> io::Result<Vec<PathBuf>> {
        if !self.fences().is_empty() {
            return Ok(Vec::new());
        }
        let has_numbered = (2..=5).any(|block| {
            crate::partitions::scan_block(root, block)
                .map(|parts| !parts.is_empty())
                .unwrap_or(false)
        });
        if has_numbered {
            return Ok(Vec::new());
        }
        let mut created = Vec::new();
        for (block, title) in DEFAULT_PARTITIONS {
            let path = root.join(format!("{block}.1.{title}"));
            fs::create_dir_all(&path)?;
            self.update_fence(block, 1, title, &path, block != 5, false);
            created.push(path);
        }
        self.save()?;
        Ok(created)
    }
}

pub fn list_workspace_entries(path: &Path) -> Vec<WorkspaceEntry> {
    let Ok(entries) = fs::read_dir(path) else {
        return Vec::new();
    };
    let mut items: Vec<_> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.eq_ignore_ascii_case("desktop.ini") {
                return None;
            }
            let is_dir = entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false);
            Some(WorkspaceEntry { name, is_dir })
        })
        .collect();
    items.sort_by(|left, right| {
        right
            .is_dir
            .cmp(&left.is_dir)
            .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
    });
    items
}

pub fn display_entry_name(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".lnk") || lower.ends_with(".url") {
        name.rsplit_once('.')
            .map(|(stem, _)| stem)
            .unwrap_or(name)
            .to_owned()
    } else {
        name.to_owned()
    }
}

pub fn folder_display_name(path: &str) -> Option<String> {
    let name = path.rsplit(['\\', '/']).next()?;
    let mut pieces = name.splitn(3, '.');
    let block = pieces.next()?;
    let sub = pieces.next()?;
    let display = pieces.next()?;
    if block
        .parse::<u8>()
        .ok()
        .filter(|number| (1..=5).contains(number))
        .is_some()
        && sub
            .parse::<u32>()
            .ok()
            .filter(|number| *number > 0)
            .is_some()
        && !display.trim_end_matches(['.', ' ']).is_empty()
    {
        Some(display.trim_end_matches(['.', ' ']).to_owned())
    } else {
        None
    }
}

fn positions_for_subdivision(fence: &Value, sub: u32) -> BTreeMap<String, String> {
    let from_sub_positions = fence
        .get("subPositions")
        .and_then(Value::as_object)
        .and_then(|positions| positions.get(&sub.to_string()))
        .and_then(Value::as_object)
        .map(string_positions);
    from_sub_positions
        .or_else(|| {
            fence
                .get("itemPositions")
                .and_then(Value::as_object)
                .map(string_positions)
        })
        .unwrap_or_default()
}

fn string_positions(map: &Map<String, Value>) -> BTreeMap<String, String> {
    map.iter()
        .filter_map(|(key, value)| value.as_str().map(|value| (key.clone(), value.to_owned())))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{
        resolved_dark_theme, ConfigDocument, FenceDraft, SETTINGS_FONT_DEFAULT, SETTINGS_FONT_MAX,
        SETTINGS_FONT_MIN, THEME_MODE_DARK, TOPBAR_FONT_DEFAULT, TOPBAR_FONT_MAX, TOPBAR_FONT_MIN,
    };
    use serde_json::json;
    use std::collections::BTreeMap;

    fn temporary_config_dir(label: &str) -> std::path::PathBuf {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("laideskla-config-{label}-{nonce}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn loads_utf8_bom_config_and_preserves_unknown_fields() {
        let dir = temporary_config_dir("bom-load");
        let path = dir.join("config.json");
        std::fs::write(
            &path,
            b"\xEF\xBB\xBF{\"showTopBar\":false,\"future\":{\"keep\":true}}",
        )
        .unwrap();

        let document = ConfigDocument::load_from_path(path.clone());
        assert_eq!(document.source(), Some(path.as_path()));
        assert!(!document.show_topbar());
        assert_eq!(document.as_value()["future"]["keep"], json!(true));

        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn save_writes_without_bom_and_reloads_persisted_changes() {
        let dir = temporary_config_dir("bom-save");
        let path = dir.join("config.json");
        std::fs::write(
            &path,
            b"\xEF\xBB\xBF{\"showTopBar\":true,\"showMonitor\":true,\"future\":\"keep\"}",
        )
        .unwrap();

        let mut document = ConfigDocument::load_from_path(path.clone());
        assert!(document.show_topbar());
        document.set_show_topbar(false);
        document.set_show_monitor(false);
        document.save().unwrap();

        let bytes = std::fs::read(&path).unwrap();
        assert!(!bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
        let reloaded = ConfigDocument::load_from_path(path);
        assert!(!reloaded.show_topbar());
        assert!(!reloaded.show_monitor());
        assert_eq!(reloaded.as_value()["future"], json!("keep"));

        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn saves_preserve_unknown_legacy_fields_after_reload() {
        let dir = temporary_config_dir("legacy-roundtrip");
        let path = dir.join("config.json");
        std::fs::write(
            &path,
            br#"{"showTopBar":true,"layoutVersion":3,"legacyUi":{"mode":"compact"},"fences":[{"block":5,"sub":1,"folderPath":"C:/5.1.Work","title":"Work","hidden":false,"locked":false,"itemPositions":{"a.lnk":"1,1"},"legacyFenceField":{"keep":true}}]}"#,
        )
        .unwrap();

        let mut document = ConfigDocument::load_from_path(path.clone());
        document.set_show_monitor(false);
        document.save().unwrap();
        let reloaded = ConfigDocument::load_from_path(path);

        assert_eq!(reloaded.as_value()["layoutVersion"], json!(3));
        assert_eq!(reloaded.as_value()["legacyUi"]["mode"], json!("compact"));
        assert_eq!(
            reloaded.as_value()["fences"][0]["legacyFenceField"]["keep"],
            json!(true)
        );
        assert_eq!(
            reloaded.as_value()["fences"][0]["itemPositions"]["a.lnk"],
            json!("1,1")
        );
        assert!(!reloaded.show_monitor());

        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn malformed_config_is_backed_up_and_rebuilt_then_saves() {
        let dir = temporary_config_dir("malformed-recover");
        let path = dir.join("config.json");
        // A real-world legacy file: BOM plus a corrupted entry that is not
        // valid JSON (v2.9.0 log: expected `:` at line 223).
        let original = b"\xEF\xBB\xBF{\"showTopBar\":true,\n\"fences\":[{\"block\":2,\n\"\xE6\x96\x87\xE4\xBB\xB6\xEF\xBF\xBD?: \"1,0\"}]}";
        std::fs::write(&path, original).unwrap();

        let mut document = ConfigDocument::load_from_path(path.clone());
        // The document is usable and bound to the real path again.
        assert_eq!(document.source(), Some(path.as_path()));
        assert!(document
            .load_issue()
            .unwrap()
            .contains("rebuilt from defaults"));
        let backup = document.corrupt_backup().unwrap().to_path_buf();
        let name = backup.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("config.json.corrupt-"), "{name}");
        assert_eq!(backup.parent(), path.parent());
        // The old bytes are preserved byte-for-byte.
        assert_eq!(std::fs::read(&backup).unwrap(), original);
        // The real file now holds a fresh default document.
        let rebuilt: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert!(rebuilt.is_object());

        // Saving works again and reloads with the change.
        document.set_show_topbar(false);
        document.set_show_monitor(false);
        document.save().unwrap();
        let reloaded = ConfigDocument::load_from_path(path.clone());
        assert!(!reloaded.show_topbar());
        assert!(!reloaded.show_monitor());
        assert!(reloaded.load_issue().is_none());
        assert_eq!(std::fs::read(&backup).unwrap(), original);

        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn non_object_config_is_backed_up_too() {
        let dir = temporary_config_dir("non-object");
        let path = dir.join("config.json");
        std::fs::write(&path, b"[1, 2, 3]").unwrap();
        let document = ConfigDocument::load_from_path(path.clone());
        assert_eq!(document.source(), Some(path.as_path()));
        assert!(document
            .load_issue()
            .unwrap()
            .contains("JSON root is not an object"));
        let backup = document.corrupt_backup().unwrap();
        assert_eq!(std::fs::read(backup).unwrap(), b"[1, 2, 3]");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn repeated_corruption_keeps_every_backup_file() {
        let dir = temporary_config_dir("repeat-corrupt");
        let path = dir.join("config.json");
        std::fs::write(&path, b"{broken").unwrap();
        let first = ConfigDocument::load_from_path(path.clone());
        let first_backup = first.corrupt_backup().unwrap().to_path_buf();
        // Overwrite the rebuilt config with garbage again.
        std::fs::write(&path, b"{also broken").unwrap();
        let second = ConfigDocument::load_from_path(path.clone());
        let second_backup = second.corrupt_backup().unwrap().to_path_buf();
        assert_ne!(first_backup, second_backup);
        assert!(first_backup.is_file() && second_backup.is_file());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn corrupt_backup_timestamp_roundtrips_a_known_date() {
        // 2026-12-18 11:20:00 UTC → the local stamp format used in the name.
        let stamp = super::timestamp_from_system_time(
            std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_797_592_800),
        );
        assert_eq!(stamp, "20261218-112000");
    }

    #[test]
    fn save_rotates_exactly_the_five_most_recent_config_versions() {
        let dir = temporary_config_dir("backup-rotation");
        let path = dir.join("config.json");
        std::fs::write(&path, br#"{"generation":0}"#).unwrap();

        for generation in 1..=7 {
            let mut document = ConfigDocument::load_from_path(path.clone());
            document.value["generation"] = json!(generation);
            document.save().unwrap();
        }

        let current: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(current["generation"], json!(7));
        for index in 1..=5 {
            let backup_path = dir.join(format!("config.json.bak{index}"));
            let backup: serde_json::Value =
                serde_json::from_slice(&std::fs::read(backup_path).unwrap()).unwrap();
            assert_eq!(backup["generation"], json!(7 - index));
        }
        assert!(!dir.join("config.json.bak6").exists());

        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reads_sub_positions_before_legacy_item_positions() {
        let document = ConfigDocument::from_value(json!({"fences": [{
            "block": 3, "sub": 4, "folderPath": "C:/3.4.代理", "title": "旧标题",
            "locked": true, "hidden": true,
            "itemPositions": {"legacy.lnk": "1,1"},
            "subPositions": {"4": {"current.lnk": "2,3"}, "2": {"other.lnk": "0,0"}}
        }]}));
        let fence = document.fence(3).unwrap();
        assert_eq!(fence.sub, 4);
        assert_eq!(
            fence.item_positions.get("current.lnk"),
            Some(&"2,3".to_owned())
        );
        assert!(!fence.item_positions.contains_key("legacy.lnk"));
        assert!(fence.locked && fence.hidden);
    }

    #[test]
    fn falls_back_to_legacy_positions_when_sub_positions_are_missing() {
        let document = ConfigDocument::from_value(json!({"fences": [{
            "block": 2, "sub": 1, "folderPath": "C:/2.1.游戏",
            "itemPositions": {"legacy.lnk": "1,1"}
        }]}));
        assert_eq!(
            document.fence(2).unwrap().item_positions["legacy.lnk"],
            "1,1"
        );
    }

    #[test]
    fn derives_partition_root_from_configured_folder_path() {
        let document = ConfigDocument::from_value(json!({"fences": [
            {"block": 2, "sub": 2, "folderPath": "D:/OneDrive/文档/桌面/2.2.媒体"},
            {"block": 5, "sub": 1, "folderPath": "D:/OneDrive/文档/桌面/5.1.工作"}
        ]}));
        assert_eq!(
            document.partition_root_or_default(),
            std::path::PathBuf::from("D:/OneDrive/文档/桌面")
        );
    }

    #[test]
    fn updates_exact_subdivision_without_overwriting_siblings() {
        let mut document = ConfigDocument::from_value(json!({"fences": [
            {"block": 5, "sub": 1, "folderPath": "C:/5.1.工作", "future": {"keep": true}},
            {"block": 5, "sub": 2, "folderPath": "C:/5.2.网络"}
        ]}));
        let positions = BTreeMap::from([(String::from("x.lnk"), String::from("3,1"))]);
        document.set_item_positions(5, 2, &positions);
        assert_eq!(
            document.as_value()["fences"][0]["future"]["keep"].as_bool(),
            Some(true)
        );
        assert_eq!(document.as_value()["fences"][0].get("itemPositions"), None);
        assert_eq!(
            document.as_value()["fences"][1]["subPositions"]["2"]["x.lnk"],
            "3,1"
        );
        assert_eq!(document.fence(5).unwrap().sub, 1);
    }

    #[test]
    fn creates_first_fence_without_panicking_and_saves_positions() {
        let mut document = ConfigDocument::from_value(json!({"fences": []}));
        document.update_fence(
            3,
            1,
            "项目",
            std::path::Path::new("C:/3.1.项目"),
            false,
            false,
        );
        let positions = BTreeMap::from([(String::from("a.lnk"), String::from("0,0"))]);
        document.set_item_positions(3, 1, &positions);
        assert_eq!(document.fence(3).unwrap().item_positions["a.lnk"], "0,0");
        assert_eq!(
            document.as_value()["fences"][0]["future"],
            serde_json::Value::Null
        );
    }
    #[test]
    fn monitor_defaults_on_and_toggle_persists_in_tree() {
        // An old config.json without the key keeps the monitor line on.
        let mut document = ConfigDocument::from_value(json!({ "showTopBar": true }));
        assert!(document.show_monitor());
        assert_eq!(document.monitor_interval_ms(), 1000);
        document.set_show_monitor(false);
        assert!(!document.show_monitor());
        assert_eq!(document.as_value()["showMonitor"], json!(false));
        assert_eq!(document.as_value()["showTopBar"], json!(true));
    }

    #[test]
    fn watchdog_defaults_off_and_toggle_persists_to_disk() {
        let dir = temporary_config_dir("watchdog");
        let path = dir.join("config.json");
        std::fs::write(&path, br#"{"futureOption":7}"#).unwrap();
        let mut document = ConfigDocument::load_from_path(path.clone());
        assert!(!document.watchdog_enabled());
        document.set_watchdog_enabled(true);
        assert!(document.watchdog_enabled());
        assert_eq!(document.as_value()["futureOption"], json!(7));
        document.save().unwrap();
        let reloaded = ConfigDocument::load_from_path(path);
        assert!(reloaded.watchdog_enabled());
        assert_eq!(reloaded.as_value()["futureOption"], json!(7));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn ui_font_sizes_default_clamp_and_persist() {
        let mut document = ConfigDocument::from_value(json!({ "futureOption": 7 }));
        assert_eq!(document.topbar_font_size(), TOPBAR_FONT_DEFAULT);
        assert_eq!(document.settings_font_size(), SETTINGS_FONT_DEFAULT);
        document.set_topbar_font_size(99);
        assert_eq!(document.topbar_font_size(), TOPBAR_FONT_MAX);
        document.set_topbar_font_size(-3);
        assert_eq!(document.topbar_font_size(), TOPBAR_FONT_MIN);
        document.set_settings_font_size(99);
        assert_eq!(document.settings_font_size(), SETTINGS_FONT_MAX);
        document.set_settings_font_size(1);
        assert_eq!(document.settings_font_size(), SETTINGS_FONT_MIN);
        document.set_topbar_font_size(11);
        document.set_settings_font_size(15);
        assert_eq!(document.as_value()["topbarFontSize"], json!(11));
        assert_eq!(document.as_value()["settingsFontSize"], json!(15));
        assert_eq!(document.as_value()["futureOption"], json!(7));
        // Legacy / hand-edited out-of-range values are clamped on read.
        let legacy = ConfigDocument::from_value(json!({
            "topbarFontSize": 3,
            "settingsFontSize": 40
        }));
        assert_eq!(legacy.topbar_font_size(), TOPBAR_FONT_MIN);
        assert_eq!(legacy.settings_font_size(), SETTINGS_FONT_MAX);
    }

    #[test]
    fn ui_font_sizes_survive_save_and_reload() {
        let dir = temporary_config_dir("ui-fonts");
        let path = dir.join("config.json");
        std::fs::write(&path, br#"{"futureOption":7}"#).unwrap();
        let mut document = ConfigDocument::load_from_path(path.clone());
        document.set_topbar_font_size(16);
        document.set_settings_font_size(12);
        document.save().unwrap();
        let reloaded = ConfigDocument::load_from_path(path);
        assert_eq!(reloaded.topbar_font_size(), 16);
        assert_eq!(reloaded.settings_font_size(), 12);
        assert_eq!(reloaded.as_value()["futureOption"], json!(7));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn monitor_interval_reads_either_key_and_is_clamped() {
        let snake = ConfigDocument::from_value(json!({ "monitor_interval_ms": 2000 }));
        assert_eq!(snake.monitor_interval_ms(), 2000);
        let low = ConfigDocument::from_value(json!({ "monitorIntervalMs": 50 }));
        assert_eq!(low.monitor_interval_ms(), 250);
        let high = ConfigDocument::from_value(json!({ "monitorIntervalMs": 999_999 }));
        assert_eq!(high.monitor_interval_ms(), 10_000);
    }

    #[test]
    fn first_run_creates_defaults_once_and_never_overwrites() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!("laideskla-first-run-{nonce}"));
        let root = base.join("root");
        let mut document = ConfigDocument::from_value(json!({}));
        document.source = Some(base.join("config.json"));
        let created = document.ensure_first_run(&root).unwrap();
        assert_eq!(created.len(), 4);
        assert_eq!(document.fences().len(), 4);
        assert!(root.join("5.1.工作分区").is_dir());
        assert!(!document.fence(5).unwrap().hidden);
        assert!(document.fence(2).unwrap().hidden);
        assert!(base.join("config.json").is_file());
        // Second run: bindings exist, nothing recreated or changed.
        assert!(document.ensure_first_run(&root).unwrap().is_empty());
        // Existing numbered folders without config: left alone.
        let root2 = base.join("root2");
        std::fs::create_dir_all(root2.join("5.1.已有分区")).unwrap();
        let mut fresh = ConfigDocument::load_from_path(base.join("config2.json"));
        assert!(fresh.ensure_first_run(&root2).unwrap().is_empty());
        assert!(root2.join("5.1.已有分区").is_dir());
        assert!(!base.join("config2.json").exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn v26_settings_defaults_enable_search_and_preserve_scope() {
        let mut document = ConfigDocument::from_value(json!({}));
        assert!(document.clock_visible());
        assert!(document.show_date());
        assert!(document.show_weekday());
        assert!(document.show_version());
        assert!(document.overflow_badge());
        assert!(document.partition_fade_enabled());
        assert_eq!(document.clock_format(), "24h");
        assert_eq!(document.global_hotkey(), "Ctrl+Alt+Space");
        assert!(document.global_hotkey_enabled());
        assert!(document.pinyin_initials());
        let scope = document.search_scope();
        assert!(scope["partitions"]);
        assert!(scope["desktop"]);
        assert!(scope["startMenu"]);
        assert!(document.monitor_items().values().all(|enabled| *enabled));
        document.set_pinyin_initials(true);
        assert!(document.pinyin_initials());
    }

    #[test]
    fn network_direction_settings_inherit_legacy_master_then_override_independently() {
        let legacy = ConfigDocument::from_value(json!({ "monitorItems": { "network": false } }));
        let legacy_items = legacy.monitor_items();
        assert!(!legacy_items["network"]);
        assert!(!legacy_items["networkUpload"]);
        assert!(!legacy_items["networkDownload"]);

        let mut split = ConfigDocument::from_value(json!({ "monitorItems": { "network": true } }));
        split.set_monitor_item("networkUpload", false);
        split.set_monitor_item("networkDownload", true);
        let items = split.monitor_items();
        assert!(!items["networkUpload"]);
        assert!(items["networkDownload"]);
        assert!(items["network"]);
    }

    #[test]
    fn temperature_switches_split_and_inherit_legacy_master() {
        // Missing everything: all three temperature switches default on.
        let fresh = ConfigDocument::from_value(json!({}));
        let fresh_items = fresh.monitor_items();
        assert!(fresh_items["cpuTemperature"]);
        assert!(fresh_items["diskTemperature"]);
        assert!(fresh_items["gpuTemperature"]);
        // Legacy config with the single master off: all three inherit off.
        let legacy_off =
            ConfigDocument::from_value(json!({ "monitorItems": { "temperature": false } }));
        let legacy_items = legacy_off.monitor_items();
        assert!(!legacy_items["cpuTemperature"]);
        assert!(!legacy_items["diskTemperature"]);
        assert!(!legacy_items["gpuTemperature"]);
        // Legacy master on (or absent) keeps missing new keys on.
        let legacy_on =
            ConfigDocument::from_value(json!({ "monitorItems": { "temperature": true } }));
        assert!(legacy_on.monitor_items()["cpuTemperature"]);
        // New per-metric keys override the legacy master independently.
        let mut split =
            ConfigDocument::from_value(json!({ "monitorItems": { "temperature": true } }));
        split.set_monitor_item("cpuTemperature", false);
        split.set_monitor_item("gpuTemperature", true);
        let items = split.monitor_items();
        assert!(!items["cpuTemperature"]);
        assert!(items["diskTemperature"]);
        assert!(items["gpuTemperature"]);
        assert_eq!(
            split.as_value()["monitorItems"]["cpuTemperature"],
            json!(false)
        );
    }

    #[test]
    fn theme_mode_defaults_normalises_and_persists() {
        let mut document = ConfigDocument::from_value(json!({ "futureOption": 7 }));
        assert_eq!(document.theme_mode(), THEME_MODE_DARK);
        assert!(resolved_dark_theme(&document.theme_mode(), false));
        document.set_theme_mode("light");
        assert_eq!(document.theme_mode(), "light");
        assert!(!resolved_dark_theme(&document.theme_mode(), true));
        document.set_theme_mode("system");
        assert_eq!(document.theme_mode(), "system");
        assert!(resolved_dark_theme(&document.theme_mode(), true));
        assert!(!resolved_dark_theme(&document.theme_mode(), false));
        document.set_theme_mode("neon-unknown");
        assert_eq!(document.theme_mode(), THEME_MODE_DARK);
        assert_eq!(document.as_value()["themeMode"], json!("dark"));
        let hand_edited = ConfigDocument::from_value(json!({ "themeMode": 9 }));
        assert_eq!(hand_edited.theme_mode(), THEME_MODE_DARK);
        assert_eq!(document.as_value()["futureOption"], json!(7));
    }

    #[test]
    fn theme_mode_survives_save_and_reload() {
        let dir = temporary_config_dir("theme-mode");
        let path = dir.join("config.json");
        std::fs::write(&path, br#"{"futureOption":7}"#).unwrap();
        let mut document = ConfigDocument::load_from_path(path.clone());
        document.set_theme_mode("light");
        document.save().unwrap();
        let reloaded = ConfigDocument::load_from_path(path);
        assert_eq!(reloaded.theme_mode(), "light");
        assert_eq!(reloaded.as_value()["futureOption"], json!(7));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn partition_fade_setting_defaults_on_and_persists_when_disabled() {
        let mut document = ConfigDocument::from_value(json!({ "futureOption": 42 }));
        assert!(document.partition_fade_enabled());
        document.set_partition_fade_enabled(false);
        assert!(!document.partition_fade_enabled());
        assert_eq!(document.as_value()["partitionFadeEnabled"], json!(false));
        assert_eq!(document.as_value()["futureOption"], json!(42));
    }

    #[test]
    fn adding_partition_keeps_existing_siblings_and_shared_default() {
        let mut document = ConfigDocument::from_value(json!({"fences": [
            {"block": 3, "sub": 1, "folderPath": "C:/3.1.项目", "future": {"keep": true}}
        ]}));
        document.set_fence_default_hidden(3, false);
        document.add_fence(FenceDraft {
            block: 3,
            sub: 2,
            title: "媒体",
            path: std::path::Path::new("C:/3.2.媒体"),
            hidden: false,
            locked: false,
            default_hidden: false,
        });
        assert_eq!(document.fences().len(), 2);
        assert_eq!(
            document.as_value()["fences"][0]["future"]["keep"],
            json!(true)
        );
        assert_eq!(document.as_value()["fences"][1]["sub"], json!(2));
        assert!(!document.fence_default_hidden(3));
        assert_eq!(
            document.as_value()["fences"][0]["defaultHidden"],
            json!(false)
        );
    }

    #[test]
    fn malformed_import_is_rejected_without_touching_current_config() {
        let dir = temporary_config_dir("malformed-import");
        let current = dir.join("config.json");
        let import = dir.join("bad.json");
        let original = br#"{"future":"keep","version":1}"#;
        std::fs::write(&current, original).unwrap();
        std::fs::write(&import, b"[]").unwrap();
        let mut document = ConfigDocument::load_from_path(current.clone());
        assert!(document.import_from(&import).is_err());
        assert_eq!(std::fs::read(&current).unwrap(), original);
        assert!(!dir.join("config.json.bak1").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn gpu_adapter_defaults_auto_and_persists_normalized_values() {
        let fresh = ConfigDocument::from_value(json!({}));
        assert_eq!(fresh.gpu_adapter(), "auto");
        let unknown = ConfigDocument::from_value(json!({ "gpuAdapter": "nonsense" }));
        assert_eq!(unknown.gpu_adapter(), "auto");
        let dir = temporary_config_dir("gpu-adapter");
        let path = dir.join("config.json");
        std::fs::write(&path, br#"{"gpuAdapter":"luid:0x0:0xC1F2"}"#).unwrap();
        let mut document = ConfigDocument::load_from_path(path.clone());
        assert_eq!(document.gpu_adapter(), "luid:0x00000000:0x0000c1f2");
        document.set_gpu_adapter("index:1");
        document.save().unwrap();
        let reloaded = ConfigDocument::load_from_path(path);
        assert_eq!(reloaded.gpu_adapter(), "index:1");
        assert_eq!(reloaded.as_value()["gpuAdapter"], json!("index:1"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn disk_drive_defaults_auto_and_persists_normalized_drive_letters() {
        let fresh = ConfigDocument::from_value(json!({}));
        assert_eq!(fresh.disk_drive(), "auto");
        let unknown = ConfigDocument::from_value(json!({ "diskDrive": "nonsense" }));
        assert_eq!(unknown.disk_drive(), "auto");
        let dir = temporary_config_dir("disk-drive");
        let path = dir.join("config.json");
        std::fs::write(&path, br#"{"diskDrive":"d:\\"}"#).unwrap();
        let mut document = ConfigDocument::load_from_path(path.clone());
        assert_eq!(document.disk_drive(), "D:");
        document.set_disk_drive("c:");
        document.save().unwrap();
        let reloaded = ConfigDocument::load_from_path(path);
        assert_eq!(reloaded.disk_drive(), "C:");
        assert_eq!(reloaded.as_value()["diskDrive"], json!("C:"));
        document.set_disk_drive("bogus");
        assert_eq!(document.disk_drive(), "auto");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn monitor_label_lang_defaults_en_and_persists_zh() {
        let fresh = ConfigDocument::from_value(json!({}));
        assert_eq!(fresh.monitor_label_lang(), "en");
        let unknown = ConfigDocument::from_value(json!({ "monitorLabelLang": "fr" }));
        assert_eq!(unknown.monitor_label_lang(), "en");
        let dir = temporary_config_dir("label-lang");
        let path = dir.join("config.json");
        std::fs::write(&path, br#"{"monitorLabelLang":"ZH"}"#).unwrap();
        let mut document = ConfigDocument::load_from_path(path.clone());
        assert_eq!(document.monitor_label_lang(), "zh");
        document.set_monitor_label_lang("en");
        document.save().unwrap();
        let reloaded = ConfigDocument::load_from_path(path);
        assert_eq!(reloaded.monitor_label_lang(), "en");
        assert_eq!(reloaded.as_value()["monitorLabelLang"], json!("en"));
        document.set_monitor_label_lang("中文");
        assert_eq!(document.monitor_label_lang(), "en");
        document.set_monitor_label_lang("zh");
        assert_eq!(document.monitor_label_lang(), "zh");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn per_item_label_langs_inherit_legacy_and_persist_independently() {
        // Legacy monitorLabelLang is the default for every item.
        let legacy_zh = ConfigDocument::from_value(json!({ "monitorLabelLang": "zh" }));
        assert_eq!(legacy_zh.monitor_item_label_lang("cpu"), "zh");
        assert_eq!(legacy_zh.monitor_item_label_lang("disk"), "zh");
        assert_eq!(legacy_zh.monitor_item_label_lang("gpu"), "zh");
        assert_eq!(legacy_zh.monitor_item_label_lang("mem"), "zh");
        assert_eq!(
            legacy_zh.monitor_label_langs(),
            crate::monitor::bar::LabelLangs::uniform(crate::monitor::bar::LabelLang::Zh)
        );
        // One item overriding to English leaves the other three on the legacy zh.
        let mixed = ConfigDocument::from_value(json!({
            "monitorLabelLang": "zh",
            "gpuLabel": "en"
        }));
        assert_eq!(mixed.monitor_item_label_lang("gpu"), "en");
        assert_eq!(mixed.monitor_item_label_lang("mem"), "zh");
        // Nested monitorItems keys are accepted too.
        let nested = ConfigDocument::from_value(json!({
            "monitorItems": { "memLabel": "zh", "cpuLabel": "en" }
        }));
        assert_eq!(nested.monitor_item_label_lang("mem"), "zh");
        assert_eq!(nested.monitor_item_label_lang("cpu"), "en");
        assert_eq!(nested.monitor_item_label_lang("disk"), "en");
        // Invalid values normalize to English, missing keys default to en.
        let fresh = ConfigDocument::from_value(json!({}));
        assert_eq!(fresh.monitor_item_label_lang("gpu"), "en");
        let bogus = ConfigDocument::from_value(json!({ "gpuLabel": "fr" }));
        assert_eq!(bogus.monitor_item_label_lang("gpu"), "en");
        // Independently saved keys survive save + reload.
        let dir = temporary_config_dir("item-labels");
        let path = dir.join("config.json");
        std::fs::write(&path, br#"{"monitorLabelLang":"en"}"#).unwrap();
        let mut document = ConfigDocument::load_from_path(path.clone());
        document.set_monitor_item_label_lang("mem", "zh");
        document.set_monitor_item_label_lang("gpu", "en");
        document.set_monitor_item_label_lang("disk", "ZH");
        document.set_monitor_item_label_lang("cpu", "zh");
        document.save().unwrap();
        let reloaded = ConfigDocument::load_from_path(path);
        assert_eq!(reloaded.monitor_item_label_lang("mem"), "zh");
        assert_eq!(reloaded.monitor_item_label_lang("gpu"), "en");
        assert_eq!(reloaded.monitor_item_label_lang("disk"), "zh");
        assert_eq!(reloaded.monitor_item_label_lang("cpu"), "zh");
        assert_eq!(reloaded.as_value()["memLabel"], json!("zh"));
        assert_eq!(reloaded.as_value()["gpuLabel"], json!("en"));
        assert_eq!(reloaded.as_value()["diskLabel"], json!("zh"));
        assert_eq!(reloaded.as_value()["cpuLabel"], json!("zh"));
        assert_eq!(reloaded.monitor_label_lang(), "en");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn date_format_and_show_seconds_default_and_persist_all_values() {
        let fresh = ConfigDocument::from_value(json!({}));
        assert_eq!(fresh.date_format(), "dot");
        assert!(!fresh.show_seconds());
        let unknown = ConfigDocument::from_value(json!({"dateFormat":"yyyy-mm-dd","showSeconds":"yes"}));
        assert_eq!(unknown.date_format(), "dot");
        assert!(!unknown.show_seconds());
        let dir = temporary_config_dir("date-format");
        let path = dir.join("config.json");
        std::fs::write(
            &path,
            br#"{"dateFormat":"YMD_SLASH","showSeconds":true}"#,
        )
        .unwrap();
        let mut document = ConfigDocument::load_from_path(path.clone());
        assert_eq!(document.date_format(), "ymd_slash");
        assert!(document.show_seconds());
        for (code, _) in ConfigDocument::DATE_FORMAT_OPTIONS {
            document.set_date_format(code);
            assert_eq!(document.date_format(), code);
            document.save().unwrap();
            let reloaded = ConfigDocument::load_from_path(path.clone());
            assert_eq!(reloaded.date_format(), code);
            assert_eq!(reloaded.as_value()["dateFormat"], json!(code));
        }
        document.set_date_format("nonsense");
        assert_eq!(document.date_format(), "dot");
        document.set_show_seconds(false);
        document.save().unwrap();
        let reloaded = ConfigDocument::load_from_path(path);
        assert!(!reloaded.show_seconds());
        assert_eq!(reloaded.as_value()["showSeconds"], json!(false));
        assert_eq!(ConfigDocument::DATE_FORMAT_OPTIONS.len(), 6);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn show_search_defaults_true_and_persists_false_across_save_reload() {
        // v2.9.7 (#5142): top-bar search box switch, default visible.
        let fresh = ConfigDocument::from_value(json!({}));
        assert!(fresh.show_search());
        let non_bool = ConfigDocument::from_value(json!({ "showSearch": "no" }));
        assert!(non_bool.show_search());
        let dir = temporary_config_dir("show-search");
        let path = dir.join("config.json");
        std::fs::write(&path, br#"{"showSearch":false,"futureOption":7}"#).unwrap();
        let mut document = ConfigDocument::load_from_path(path.clone());
        assert!(!document.show_search());
        document.set_show_search(true);
        assert!(document.show_search());
        document.save().unwrap();
        let reloaded = ConfigDocument::load_from_path(path.clone());
        assert!(reloaded.show_search());
        assert_eq!(reloaded.as_value()["showSearch"], json!(true));
        assert_eq!(reloaded.as_value()["futureOption"], json!(7));
        reloaded_set_false_and_check_saved(path);
        let _ = std::fs::remove_dir_all(dir);
    }

    fn reloaded_set_false_and_check_saved(path: std::path::PathBuf) {
        let mut document = ConfigDocument::load_from_path(path.clone());
        document.set_show_search(false);
        document.save().unwrap();
        let reloaded = ConfigDocument::load_from_path(path);
        assert!(!reloaded.show_search());
        assert_eq!(reloaded.as_value()["showSearch"], json!(false));
    }

    #[test]
    fn valid_import_is_backed_up_and_restore_returns_previous_unknown_fields() {
        let dir = temporary_config_dir("import-restore");
        let current = dir.join("config.json");
        let import = dir.join("new.json");
        std::fs::write(&current, br#"{"version":"old","future":{"keep":true}}"#).unwrap();
        std::fs::write(&import, br#"{"version":"new"}"#).unwrap();
        let mut document = ConfigDocument::load_from_path(current.clone());
        document.import_from(&import).unwrap();
        assert_eq!(document.as_value()["version"], json!("new"));
        document.restore_backup(1).unwrap();
        assert_eq!(document.as_value()["version"], json!("old"));
        assert_eq!(document.as_value()["future"]["keep"], json!(true));
        let _ = std::fs::remove_dir_all(dir);
    }
}
