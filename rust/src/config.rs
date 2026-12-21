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
    /// v2.10.19: optional 2-character short name shown on the taskbar-left bar
    /// (layout B big buttons / layout A chips). Empty → auto from `title`.
    pub short_title: String,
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

/// v2.10.33: top-level fields of the removed self-drawn taskbar clock overlay
/// (v2.10.26–v2.10.32). Legacy `config.json` files may still carry them: load
/// accepts the free-form tree (no `deny_unknown_fields`) and strips these keys,
/// and `save` filters them out too, so they are never written back.
pub const REMOVED_CLOCK_OVERLAY_FIELDS: [&str; 5] = [
    "customClockOverlay",
    "clockOverlayFontSize",
    "clockOverlayRow1",
    "clockOverlayRow2",
    "nativeClockRect",
];

/// Removes the obsolete clock-overlay keys from a config object in place.
/// Returns `true` when at least one key was present.
pub fn strip_removed_clock_overlay_fields(value: &mut Value) -> bool {
    let Some(object) = value.as_object_mut() else {
        return false;
    };
    let mut removed = false;
    for key in REMOVED_CLOCK_OVERLAY_FIELDS {
        removed |= object.remove(key).is_some();
    }
    removed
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
                    Ok(mut value) if value.is_object() => {
                        strip_removed_clock_overlay_fields(&mut value);
                        Self {
                            value,
                            source: Some(path.clone()),
                            load_path: Some(path),
                            load_issue: None,
                            corrupt_backup: None,
                        }
                    }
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
    /// Native zone background alpha (v2.10.0, `zoneAlpha`): applied with
    /// `SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA)` on each of the
    /// four native zone hosts. Default 200, clamped to 80–255; a missing or
    /// non-numeric value in an old `config.json` keeps the default.
    pub fn zone_alpha(&self) -> u8 {
        self.value
            .get("zoneAlpha")
            .and_then(Value::as_i64)
            .map(crate::native_zone::clamp_zone_alpha)
            .unwrap_or(crate::native_zone::ZONE_ALPHA_DEFAULT)
    }
    pub fn set_zone_alpha(&mut self, alpha: i64) {
        let clamped = crate::native_zone::clamp_zone_alpha(alpha);
        self.set_u64_setting("zoneAlpha", u64::from(clamped));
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
    /// v2.10.22: unified monitor label style (`monitorLabelStyle`):
    /// `en` (CPU/MEM/DISK/GPU, default), `zh` (CPU/内存/硬盘/显卡) or `short`
    /// (single-letter C/M/D/G, ↑/↓). Shared by the top bar and the taskbar-left
    /// monitor line. When the key is missing the legacy `monitorLabelLang` /
    /// per-item `cpuLabel`… keys still decide (uniform legacy value reported;
    /// mixed legacy configs report `en` in the selector while their per-item
    /// languages remain honoured by [`Self::monitor_label_langs`]).
    pub fn monitor_label_style(&self) -> String {
        if let Some(raw) = self.value.get("monitorLabelStyle").and_then(Value::as_str) {
            return crate::monitor::bar::normalize_label_style(raw);
        }
        let langs = [
            self.monitor_item_label_lang_raw("cpu"),
            self.monitor_item_label_lang_raw("mem"),
            self.monitor_item_label_lang_raw("disk"),
            self.monitor_item_label_lang_raw("gpu"),
        ];
        if langs.iter().all(|lang| lang == "short") {
            "short".to_owned()
        } else if langs.iter().all(|lang| lang == "zh") {
            "zh".to_owned()
        } else {
            "en".to_owned()
        }
    }
    pub fn set_monitor_label_style(&mut self, value: &str) {
        let normalized = crate::monitor::bar::normalize_label_style(value);
        if let Some(object) = self.value.as_object_mut() {
            object.insert("monitorLabelStyle".into(), json!(normalized));
        }
    }
    /// Legacy per-item label language resolution without the unified
    /// `monitorLabelStyle` override.
    fn monitor_item_label_lang_raw(&self, item: &str) -> String {
        let key = match item {
            "cpu" => "cpuLabel",
            "disk" => "diskLabel",
            "gpu" => "gpuLabel",
            "mem" | "memory" => "memLabel",
            _ => return self.monitor_label_lang(),
        };
        let raw = self.value.get(key).and_then(Value::as_str).or_else(|| {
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
    /// v2.9.9 (#5196): per-item label language keys (`en` default / `zh`).
    /// The top-level key (`cpuLabel`, `memLabel`, `diskLabel`, `gpuLabel`) is
    /// preferred; a key inside `monitorItems` is also accepted. Missing keys
    /// inherit the legacy `monitorLabelLang` value so old configs keep their
    /// look, while each item can now be switched independently.
    pub fn monitor_item_label_lang(&self, item: &str) -> String {
        if let Some(raw) = self.value.get("monitorLabelStyle").and_then(Value::as_str) {
            return crate::monitor::bar::normalize_label_style(raw);
        }
        self.monitor_item_label_lang_raw(item)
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
    /// Effective per-item label languages used by the top-bar and taskbar-left
    /// monitor lines. A stored unified `monitorLabelStyle` (`en` / `zh` /
    /// `short`) applies to every item; otherwise the legacy per-item keys with
    /// `monitorLabelLang` as their default remain honoured.
    pub fn monitor_label_langs(&self) -> crate::monitor::bar::LabelLangs {
        if let Some(raw) = self.value.get("monitorLabelStyle").and_then(Value::as_str) {
            let style = crate::monitor::bar::normalize_label_style(raw);
            return crate::monitor::bar::LabelLangs::uniform(
                crate::monitor::bar::LabelLang::parse(&style),
            );
        }
        crate::monitor::bar::LabelLangs::parse(
            &self.monitor_item_label_lang_raw("cpu"),
            &self.monitor_item_label_lang_raw("disk"),
            &self.monitor_item_label_lang_raw("gpu"),
            &self.monitor_item_label_lang_raw("mem"),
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

    /// v2.10.19: persists a zone's 2-character short name (`shortTitle`) for
    /// the taskbar-left bar. An empty/blank value clears the override so the
    /// automatic label (first 2 characters of the title without its block
    /// number) applies again. The stored value is trimmed and capped to two
    /// characters.
    pub fn set_fence_short_title(&mut self, block: u8, sub: u32, short_title: &str) {
        let cleaned: String = short_title.trim().chars().take(2).collect();
        let Some(items) = self.value.get_mut("fences").and_then(Value::as_array_mut) else {
            return;
        };
        let index = items
            .iter()
            .position(|fence| {
                fence.get("block").and_then(Value::as_u64) == Some(block as u64)
                    && fence.get("sub").and_then(Value::as_u64) == Some(sub as u64)
            })
            .or_else(|| {
                let matching: Vec<usize> = items
                    .iter()
                    .enumerate()
                    .filter(|(_, fence)| {
                        fence.get("block").and_then(Value::as_u64) == Some(block as u64)
                    })
                    .map(|(index, _)| index)
                    .collect();
                (matching.len() == 1).then(|| matching[0])
            });
        if let Some(object) = index
            .and_then(|index| items.get_mut(index))
            .and_then(Value::as_object_mut)
        {
            if cleaned.is_empty() {
                object.remove("shortTitle");
            } else {
                object.insert("shortTitle".into(), json!(cleaned));
            }
        }
    }

    /// v2.10.19: the stored short name of the fence record for `block`/`sub`
    /// (used by the partition settings page's 短名 edit box).
    pub fn fence_short_title_for(&self, block: u8, sub: u32) -> String {
        let fences = self
            .value
            .get("fences")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let pick = fences
            .iter()
            .find(|fence| {
                fence.get("block").and_then(Value::as_u64) == Some(block as u64)
                    && fence.get("sub").and_then(Value::as_u64) == Some(sub as u64)
            })
            .or_else(|| {
                fences
                    .iter()
                    .find(|fence| fence.get("block").and_then(Value::as_u64) == Some(block as u64))
            });
        pick.and_then(|fence| fence.get("shortTitle"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_owned()
    }

    /// v2.10.22: marks whether a fence record displays a user-chosen folder
    /// (「右键分区 → 选择文件夹…」) instead of the auto-scanned numbered
    /// partition directory. When set, the once-a-second rescans keep the
    /// chosen path instead of reverting to the root directory scan.
    pub fn fence_custom_folder(&self, block: u8, sub: u32) -> bool {
        let fences = self
            .value
            .get("fences")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let pick = fences
            .iter()
            .find(|fence| {
                fence.get("block").and_then(Value::as_u64) == Some(block as u64)
                    && fence.get("sub").and_then(Value::as_u64) == Some(sub as u64)
            })
            .or_else(|| {
                fences
                    .iter()
                    .find(|fence| fence.get("block").and_then(Value::as_u64) == Some(block as u64))
            });
        pick.and_then(|fence| fence.get("customFolder"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    pub fn set_fence_custom_folder(&mut self, block: u8, sub: u32, value: bool) {
        let Some(fences) = self.value.get_mut("fences").and_then(Value::as_array_mut) else {
            return;
        };
        let index = fences
            .iter()
            .position(|fence| {
                fence.get("block").and_then(Value::as_u64) == Some(block as u64)
                    && fence.get("sub").and_then(Value::as_u64) == Some(sub as u64)
            })
            .or_else(|| {
                let matching: Vec<usize> = fences
                    .iter()
                    .enumerate()
                    .filter(|(_, fence)| {
                        fence.get("block").and_then(Value::as_u64) == Some(block as u64)
                    })
                    .map(|(index, _)| index)
                    .collect();
                (matching.len() == 1).then(|| matching[0])
            });
        if let Some(object) = index
            .and_then(|index| fences.get_mut(index))
            .and_then(Value::as_object_mut)
        {
            if value {
                object.insert("customFolder".into(), json!(true));
            } else {
                object.remove("customFolder");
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

    /// v2.10.16: visibility of one shared right-click-menu item (tray icon and
    /// top-bar left label). Keys are listed in [`CONTEXT_MENU_ITEMS`]; a missing
    /// `contextMenu` map, missing key or non-boolean value falls back to the
    /// item's default (trimmed common items, low-frequency tools hidden),
    /// so an old `config.json` without the field keeps working unchanged.
    /// `settings` and `exit` are **always visible** — the user can never lock
    /// themselves out of the settings page or the quit entry.
    pub fn context_menu_visible(&self, key: &str) -> bool {
        let Some(item) = context_menu_item(key) else {
            return true;
        };
        if item.always_visible {
            return true;
        }
        self.value
            .get("contextMenu")
            .and_then(|menu| menu.get(key))
            .and_then(Value::as_bool)
            .unwrap_or(item.default_visible)
    }

    /// v2.10.16: updates one shared right-click-menu item. Returns `false` when
    /// the key is unknown or always visible (locked on) — those writes are
    /// ignored so `settings`/`exit` can never be hidden. Always-visible keys
    /// still persist `true` when explicitly set.
    pub fn set_context_menu_visible(&mut self, key: &str, visible: bool) -> bool {
        let Some(item) = context_menu_item(key) else {
            return false;
        };
        if item.always_visible {
            self.set_nested_bool("contextMenu", key, true);
            return false;
        }
        self.set_nested_bool("contextMenu", key, visible);
        true
    }

    /// v2.10.16: effective visibility of every shared right-click-menu item,
    /// keyed by its stable camelCase key (used by the tray/top-bar menu builder
    /// and the settings page checkboxes).
    pub fn context_menu_items(&self) -> BTreeMap<String, bool> {
        CONTEXT_MENU_ITEMS
            .iter()
            .map(|item| (item.key.to_owned(), self.context_menu_visible(item.key)))
            .collect()
    }

    /// v2.10.17 §8: status-bar position — `"top"` (default, the classic top
    /// AppBar) or `"taskbar-left"` (embedded in the empty left end of the
    /// Win11 taskbar, no top reservation, two content rows, no clock). Missing
    /// or unknown values fall back to `"top"` so old configs keep working.
    pub fn top_bar_position(&self) -> String {
        match self
            .value
            .get("topBarPosition")
            .and_then(Value::as_str)
            .unwrap_or(TOPBAR_POSITION_TOP)
        {
            TOPBAR_POSITION_TASKBAR_LEFT => TOPBAR_POSITION_TASKBAR_LEFT.to_owned(),
            _ => TOPBAR_POSITION_TOP.to_owned(),
        }
    }
    pub fn set_top_bar_position(&mut self, value: &str) {
        let normalized = if value == TOPBAR_POSITION_TASKBAR_LEFT {
            TOPBAR_POSITION_TASKBAR_LEFT
        } else {
            TOPBAR_POSITION_TOP
        };
        self.set_string_setting("topBarPosition", normalized);
    }
    pub fn top_bar_on_taskbar_left(&self) -> bool {
        self.top_bar_position() == TOPBAR_POSITION_TASKBAR_LEFT
    }

    /// v2.10.19 / v2.10.26: taskbar-left content layout — `"stacked"` (layout A:
    /// top row version + zone chips, bottom row monitor) or `"split"` (layout
    /// B: left two-row monitor, right full-height zone big buttons). v2.10.26
    /// makes `"split"` (左监控 + 右分区) the default for fresh/missing configs;
    /// an explicit `"stacked"` stored by an old user is preserved untouched.
    pub fn taskbar_left_layout(&self) -> String {
        match self
            .value
            .get("taskbarLeftLayout")
            .and_then(Value::as_str)
            .unwrap_or(TASKBAR_LEFT_LAYOUT_SPLIT)
        {
            TASKBAR_LEFT_LAYOUT_STACKED => TASKBAR_LEFT_LAYOUT_STACKED.to_owned(),
            _ => TASKBAR_LEFT_LAYOUT_SPLIT.to_owned(),
        }
    }
    pub fn set_taskbar_left_layout(&mut self, value: &str) {
        let normalized = if value == TASKBAR_LEFT_LAYOUT_STACKED {
            TASKBAR_LEFT_LAYOUT_STACKED
        } else {
            TASKBAR_LEFT_LAYOUT_SPLIT
        };
        self.set_string_setting("taskbarLeftLayout", normalized);
    }
    pub fn taskbar_left_split(&self) -> bool {
        self.taskbar_left_layout() == TASKBAR_LEFT_LAYOUT_SPLIT
    }

    /// v2.10.26: zone button rows inside the taskbar-left bar — `1` (default:
    /// one row of full-height big buttons) or `2` (two rows, two zones per
    /// row: 2/3 on top, 4/5 below, saving horizontal width). Missing or unknown
    /// values fall back to `1`.
    pub fn taskbar_zone_rows(&self) -> i32 {
        match self.value.get("taskbarZoneRows").and_then(Value::as_u64) {
            Some(2) => 2,
            _ => 1,
        }
    }
    pub fn set_taskbar_zone_rows(&mut self, rows: i32) {
        let normalized = if rows >= 2 { 2u64 } else { 1u64 };
        self.set_u64_setting("taskbarZoneRows", normalized);
    }

    /// v2.10.26: badge size scale (`taskbarBadgeScale`) shared by the 2/3/4/5
    /// zone number badges and the monitor prefix badges. `normal` keeps the
    /// v2.10.25 62 % row-height rule byte-for-byte.
    pub fn taskbar_badge_scale(&self) -> String {
        match self
            .value
            .get("taskbarBadgeScale")
            .and_then(Value::as_str)
            .unwrap_or(TASKBAR_BADGE_SCALE_NORMAL)
        {
            TASKBAR_BADGE_SCALE_SMALL => TASKBAR_BADGE_SCALE_SMALL.to_owned(),
            TASKBAR_BADGE_SCALE_LARGE => TASKBAR_BADGE_SCALE_LARGE.to_owned(),
            TASKBAR_BADGE_SCALE_XLARGE => TASKBAR_BADGE_SCALE_XLARGE.to_owned(),
            _ => TASKBAR_BADGE_SCALE_NORMAL.to_owned(),
        }
    }
    pub fn set_taskbar_badge_scale(&mut self, value: &str) {
        let normalized = match value {
            TASKBAR_BADGE_SCALE_SMALL => TASKBAR_BADGE_SCALE_SMALL,
            TASKBAR_BADGE_SCALE_LARGE => TASKBAR_BADGE_SCALE_LARGE,
            TASKBAR_BADGE_SCALE_XLARGE => TASKBAR_BADGE_SCALE_XLARGE,
            _ => TASKBAR_BADGE_SCALE_NORMAL,
        };
        self.set_string_setting("taskbarBadgeScale", normalized);
    }
    /// Badge side percent of the row height for the current scale
    /// (`small` 46 / `normal` 62 / `large` 78 / `xlarge` 92).
    pub fn taskbar_badge_scale_percent(&self) -> i32 {
        taskbar_badge_scale_percent(&self.taskbar_badge_scale())
    }

    /// v2.10.18 §4 / v2.10.21: which items the「任务栏左侧」status bar shows.
    /// Stored under `taskbarLeftItems`. Missing map or missing key falls back
    /// to the per-item default (see [`TASKBAR_LEFT_ITEM_KEYS`]); the v2.10.21
    /// split items (`netUp`, `netDown`, `cpuTemp`, `gpuTemp`) inherit the old
    /// master key (`net` / `cpu` / `gpu`) when not stored explicitly, so an old
    /// `config.json` with only `net: false` migrates smoothly to both
    /// directions off and `cpu: false` hides CPU temperature too. Unknown keys
    /// return `true`.
    pub fn taskbar_left_item(&self, key: &str) -> bool {
        if let Some(value) = self
            .value
            .get("taskbarLeftItems")
            .and_then(|items| items.get(key))
            .and_then(Value::as_bool)
        {
            return value;
        }
        match key {
            "net" => self
                .value
                .get("taskbarLeftItems")
                .and_then(|items| items.get("net"))
                .and_then(Value::as_bool)
                .unwrap_or(true),
            "netUp" | "netDown" => self.taskbar_left_item("net"),
            "cpuTemp" => self.taskbar_left_item("cpu"),
            "gpuTemp" => self.taskbar_left_item("gpu"),
            // v2.10.23: disk temperature follows the disk usage switch until it
            // is stored explicitly, so old configs migrate smoothly.
            "diskTemp" => self.taskbar_left_item("disk"),
            _ => TASKBAR_LEFT_ITEM_KEYS
                .iter()
                .find(|item| item.key == key)
                .map(|item| item.default_on)
                .unwrap_or(true),
        }
    }

    /// v2.10.18 §4 / v2.10.21: persists one「任务栏左侧」display switch.
    /// Unknown keys are ignored. Legacy `net` writes both `netUp` and
    /// `netDown` so the split directions stay in sync.
    pub fn set_taskbar_left_item(&mut self, key: &str, value: bool) {
        if key == "net" {
            self.set_nested_bool("taskbarLeftItems", "net", value);
            self.set_nested_bool("taskbarLeftItems", "netUp", value);
            self.set_nested_bool("taskbarLeftItems", "netDown", value);
            return;
        }
        if !TASKBAR_LEFT_ITEM_KEYS.iter().any(|item| item.key == key) {
            return;
        }
        self.set_nested_bool("taskbarLeftItems", key, value);
        // v2.10.24: version is a draggable pill; its on/off switch only toggles
        // visibility and never edits row membership, so re-enabling it restores
        // the same lane (独立 / 上行 / 下行) automatically.
        if key == "version" {
            return;
        }
        // v2.10.20: keep layout-B row ownership in sync with the switch.
        if !TASKBAR_SPLIT_ITEM_KEYS.contains(&key) {
            return;
        }
        let mut row1 = self.taskbar_split_row1();
        let mut row2 = self.taskbar_split_row2();
        row1.retain(|existing| existing != key);
        row2.retain(|existing| existing != key);
        if value {
            if matches!(key, "cpu" | "cpuTemp" | "gpu" | "gpuTemp") {
                row1.push(key.to_owned());
            } else if matches!(
                key,
                "mem" | "disk" | "diskTemp" | "netUp" | "netDown" | "time"
            ) {
                row2.push(key.to_owned());
            }
            // `version` stays a standalone label unless explicitly placed in a row.
        }
        if self.taskbar_split_rows_explicit() || TASKBAR_SPLIT_ITEM_KEYS.contains(&key) {
            self.write_split_rows(row1, row2);
        }
    }

    /// Effective map of every「任务栏左侧」display switch (stable keys).
    pub fn taskbar_left_items(&self) -> BTreeMap<String, bool> {
        TASKBAR_LEFT_ITEM_KEYS
            .iter()
            .map(|item| (item.key.to_owned(), self.taskbar_left_item(item.key)))
            .collect()
    }

    /// v2.10.22: effective monitor-item order (`taskbarItemOrder`): always a
    /// complete permutation of [`TASKBAR_ITEM_ORDER_KEYS`]. Missing/unknown/
    /// duplicate entries in an old or hand-edited config are repaired on read.
    pub fn taskbar_item_order(&self) -> Vec<String> {
        match self.value.get("taskbarItemOrder").and_then(Value::as_array) {
            Some(items) => {
                let keys: Vec<String> = items
                    .iter()
                    .filter_map(|value| value.as_str().map(str::to_owned))
                    .collect();
                normalize_taskbar_item_order(&keys)
            }
            None => TASKBAR_ITEM_ORDER_DEFAULT
                .iter()
                .map(|key| (*key).to_owned())
                .collect(),
        }
    }

    /// v2.10.22: replaces `taskbarItemOrder` with a normalized permutation.
    pub fn set_taskbar_item_order(&mut self, order: &[String]) {
        let normalized = normalize_taskbar_item_order(order);
        if let Some(object) = self.value.as_object_mut() {
            object.insert("taskbarItemOrder".into(), json!(normalized));
        }
    }

    /// v2.10.22: moves one monitor item up (`up = true`) or down one slot in
    /// `taskbarItemOrder`. Returns `true` when the order changed.
    pub fn move_taskbar_item(&mut self, key: &str, up: bool) -> bool {
        let mut order = self.taskbar_item_order();
        let Some(index) = order.iter().position(|item| item == key) else {
            return false;
        };
        let target = if up {
            index.checked_sub(1)
        } else {
            (index + 1 < order.len()).then_some(index + 1)
        };
        let Some(target) = target else {
            return false;
        };
        order.swap(index, target);
        self.set_taskbar_item_order(&order);
        true
    }

    /// v2.10.23: pill-safe monitor order (8 pills `version / cpu / gpu / mem /
    /// disk / netUp / netDown / time`) derived from `taskbarItemOrder` by
    /// dropping the per-device temperature keys (they live inside their device
    /// pill's `[°C]` switch). Always a complete permutation.
    pub fn taskbar_pill_order(&self) -> Vec<String> {
        taskbar_pill_order_of(&self.taskbar_item_order())
    }

    /// v2.10.23: writes `taskbarItemOrder` from the 8-pill order, placing every
    /// temperature key directly after its device pill.
    pub fn set_taskbar_pill_order(&mut self, pills: &[String]) {
        self.set_taskbar_item_order(&taskbar_order_from_pill_order(pills));
    }

    /// v2.10.23: flips one pill's display switch. A pill placed in a layout-B
    /// row is re-added to its row when switched back on; an inline version
    /// pill returns to row 1 instead of becoming a standalone label.
    pub fn toggle_taskbar_pill(&mut self, key: &str) -> bool {
        if !TASKBAR_PILL_KEYS.contains(&key) {
            return false;
        }
        let next = !self.taskbar_left_item(key);
        self.set_taskbar_left_item(key, next);
        next
    }

    /// v2.10.20: taskbar-left zone name mode (`taskbarZoneNameMode`).
    /// `"short"` → 2-character short name; missing/unknown → `"full"`.
    pub fn taskbar_zone_name_mode(&self) -> String {
        match self
            .value
            .get("taskbarZoneNameMode")
            .and_then(Value::as_str)
            .map(str::trim)
        {
            Some(value) if value.eq_ignore_ascii_case(TASKBAR_ZONE_NAME_SHORT) => {
                TASKBAR_ZONE_NAME_SHORT.to_owned()
            }
            _ => TASKBAR_ZONE_NAME_FULL.to_owned(),
        }
    }
    pub fn set_taskbar_zone_name_mode(&mut self, value: &str) {
        let normalized = if value.trim().eq_ignore_ascii_case(TASKBAR_ZONE_NAME_SHORT) {
            TASKBAR_ZONE_NAME_SHORT
        } else {
            TASKBAR_ZONE_NAME_FULL
        };
        self.set_string_setting("taskbarZoneNameMode", normalized);
    }

    /// v2.10.21: taskbar-left version label position (`taskbarVersionPos`):
    /// `"left"` (independent leftmost label, default) or `"inline"` (rendered
    /// as an ordinary item inside the two rows). Unknown → `"left"`.
    pub fn taskbar_version_pos(&self) -> String {
        match self
            .value
            .get("taskbarVersionPos")
            .and_then(Value::as_str)
            .map(str::trim)
        {
            Some(value) if value.eq_ignore_ascii_case(TASKBAR_VERSION_POS_INLINE) => {
                TASKBAR_VERSION_POS_INLINE.to_owned()
            }
            _ => TASKBAR_VERSION_POS_LEFT.to_owned(),
        }
    }
    pub fn set_taskbar_version_pos(&mut self, value: &str) {
        let normalized = if value
            .trim()
            .eq_ignore_ascii_case(TASKBAR_VERSION_POS_INLINE)
        {
            TASKBAR_VERSION_POS_INLINE
        } else {
            TASKBAR_VERSION_POS_LEFT
        };
        self.set_string_setting("taskbarVersionPos", normalized);
        if normalized == TASKBAR_VERSION_POS_INLINE {
            // Keep inline mode visible immediately: put version into the first
            // split row when the config doesn't own it yet.
            let row1 = self.taskbar_split_row1();
            let row2 = self.taskbar_split_row2();
            if !row1.iter().chain(row2.iter()).any(|key| key == "version") {
                let mut next = row1;
                next.insert(0, "version".to_owned());
                self.write_split_rows(next, row2);
            }
        }
    }

    /// v2.10.24: layout-B version placement: `0` = 独立左侧 (full-height strip),
    /// `1` = 上行 row, `2` = 下行 row. Derived from split-row ownership so the
    /// pill board drag is the single source of truth (the「版本号位置」dropdown
    /// is gone).
    pub fn taskbar_version_lane(&self) -> u8 {
        if self.taskbar_split_row1().iter().any(|key| key == "version") {
            1
        } else if self.taskbar_split_row2().iter().any(|key| key == "version") {
            2
        } else {
            0
        }
    }

    /// v2.10.24: moves the version pill to 独立 (0) / 上行 (1) / 下行 (2) and
    /// persists `taskbarVersionPos` automatically (`left` standalone, `inline`
    /// in either row). Writes explicit split rows so the lane survives reloads.
    pub fn set_taskbar_version_lane(&mut self, lane: u8) {
        let mut row1 = self.taskbar_split_row1();
        let mut row2 = self.taskbar_split_row2();
        row1.retain(|key| key != "version");
        row2.retain(|key| key != "version");
        match lane {
            1 => row1.push("version".to_owned()),
            2 => row2.push("version".to_owned()),
            _ => {}
        }
        self.write_split_rows(row1, row2);
        let position = if lane == 0 {
            TASKBAR_VERSION_POS_LEFT
        } else {
            TASKBAR_VERSION_POS_INLINE
        };
        self.set_string_setting("taskbarVersionPos", position);
    }

    /// v2.10.24: taskbar-left `time` pill format (`taskbarTimeFormat`):
    /// `24h` (`18:03`), `24h_s` (`18:03:05`), `12h` (`6:03 PM`) or `12h_s`
    /// (`6:03:05 PM`). When unset it follows the top-bar clock settings
    /// (`clockFormat` / `showSeconds`) so existing configs migrate smoothly.
    pub fn taskbar_time_format(&self) -> String {
        if let Some(value) = self.value.get("taskbarTimeFormat").and_then(Value::as_str) {
            if let Some((code, _)) = TASKBAR_TIME_FORMAT_OPTIONS
                .iter()
                .find(|(code, _)| *code == value)
            {
                return (*code).to_owned();
            }
        }
        let twelve = self.clock_format() == "12h";
        let seconds = self.show_seconds();
        match (twelve, seconds) {
            (false, false) => TASKBAR_TIME_FORMAT_24H,
            (false, true) => TASKBAR_TIME_FORMAT_24H_SECONDS,
            (true, false) => TASKBAR_TIME_FORMAT_12H,
            (true, true) => TASKBAR_TIME_FORMAT_12H_SECONDS,
        }
        .to_owned()
    }

    pub fn set_taskbar_time_format(&mut self, value: &str) {
        let normalized = TASKBAR_TIME_FORMAT_OPTIONS
            .iter()
            .find(|(code, _)| *code == value)
            .map(|(code, _)| *code)
            .unwrap_or(TASKBAR_TIME_FORMAT_24H);
        self.set_string_setting("taskbarTimeFormat", normalized);
    }

    pub fn taskbar_time_twelve_hour(&self) -> bool {
        matches!(
            self.taskbar_time_format().as_str(),
            TASKBAR_TIME_FORMAT_12H | TASKBAR_TIME_FORMAT_12H_SECONDS
        )
    }

    pub fn taskbar_time_shows_seconds(&self) -> bool {
        matches!(
            self.taskbar_time_format().as_str(),
            TASKBAR_TIME_FORMAT_24H_SECONDS | TASKBAR_TIME_FORMAT_12H_SECONDS
        )
    }
    /// v2.10.20: taskbar-left font size (`taskbarFontSize`): `0` = automatic
    /// row-filling size (default); otherwise explicit DIP clamped to 10–32.
    pub fn taskbar_font_size(&self) -> i32 {
        match self.value.get("taskbarFontSize").and_then(Value::as_i64) {
            Some(value) if value > 0 => (value as i32).clamp(TASKBAR_FONT_MIN, TASKBAR_FONT_MAX),
            _ => TASKBAR_FONT_AUTO,
        }
    }
    /// v2.10.21: independent upper-row font size (`taskbarRow1FontSize`):
    /// `0` = automatic / follow `taskbarFontSize`; else DIP clamped to 10–28.
    pub fn taskbar_row1_font_size(&self) -> i32 {
        self.row_font_size("taskbarRow1FontSize")
    }
    pub fn set_taskbar_row1_font_size(&mut self, value: i32) {
        self.set_row_font_size("taskbarRow1FontSize", value);
    }
    /// v2.10.21: independent lower-row font size (`taskbarRow2FontSize`).
    pub fn taskbar_row2_font_size(&self) -> i32 {
        self.row_font_size("taskbarRow2FontSize")
    }
    pub fn set_taskbar_row2_font_size(&mut self, value: i32) {
        self.set_row_font_size("taskbarRow2FontSize", value);
    }
    fn row_font_size(&self, key: &str) -> i32 {
        match self.value.get(key).and_then(Value::as_i64) {
            Some(value) if value > 0 => {
                (value as i32).clamp(TASKBAR_ROW_FONT_MIN, TASKBAR_ROW_FONT_MAX)
            }
            _ => TASKBAR_ROW_FONT_AUTO,
        }
    }
    fn set_row_font_size(&mut self, key: &str, value: i32) {
        let normalized = if value <= 0 {
            TASKBAR_ROW_FONT_AUTO
        } else {
            value.clamp(TASKBAR_ROW_FONT_MIN, TASKBAR_ROW_FONT_MAX)
        };
        if let Some(object) = self.value.as_object_mut() {
            object.insert(key.into(), json!(normalized));
        }
    }
    pub fn set_taskbar_font_size(&mut self, value: i32) {
        let normalized = if value <= 0 {
            TASKBAR_FONT_AUTO
        } else {
            value.clamp(TASKBAR_FONT_MIN, TASKBAR_FONT_MAX)
        };
        if let Some(object) = self.value.as_object_mut() {
            object.insert("taskbarFontSize".into(), json!(normalized));
        }
    }

    /// v2.10.23: one of the three taskbar font segments (`version` / `monitor`
    /// / `zone`). Stored under `taskbarVersionFontSize` /
    /// `taskbarMonitorFontSize` / `taskbarZoneFontSize`; `0` means automatic
    /// cap-height row fill.
    fn segment_font_size(&self, key: &str) -> i32 {
        match self.value.get(key).and_then(Value::as_i64) {
            Some(value) if value > 0 => {
                (value as i32).clamp(TASKBAR_SEGMENT_FONT_MIN, TASKBAR_SEGMENT_FONT_MAX)
            }
            _ => TASKBAR_SEGMENT_FONT_AUTO,
        }
    }

    fn set_segment_font_size(&mut self, key: &str, value: i32) {
        let normalized = if value <= 0 {
            TASKBAR_SEGMENT_FONT_AUTO
        } else {
            value.clamp(TASKBAR_SEGMENT_FONT_MIN, TASKBAR_SEGMENT_FONT_MAX)
        };
        if let Some(object) = self.value.as_object_mut() {
            object.insert(key.into(), json!(normalized));
        }
    }

    /// v2.10.23: version-label font size (DIP, 0 = auto fill). Applies to both
    /// the standalone leftmost label and the inline version item. Falls back to
    /// the legacy `taskbarRow1FontSize` / `taskbarFontSize` when unset.
    pub fn taskbar_version_font_size(&self) -> i32 {
        let value = self.segment_font_size("taskbarVersionFontSize");
        if value > 0 {
            return value;
        }
        let row1 = self.taskbar_row1_font_size();
        if row1 > 0 {
            return row1;
        }
        self.taskbar_font_size()
    }

    pub fn set_taskbar_version_font_size(&mut self, value: i32) {
        self.set_segment_font_size("taskbarVersionFontSize", value);
    }

    /// v2.10.23: monitor font size (DIP, 0 = auto fill): layout-A lower monitor
    /// line and both layout-B monitor rows. Falls back to the legacy
    /// `taskbarRow2FontSize` / `taskbarRow1FontSize` / `taskbarFontSize`.
    pub fn taskbar_monitor_font_size(&self) -> i32 {
        let value = self.segment_font_size("taskbarMonitorFontSize");
        if value > 0 {
            return value;
        }
        let row2 = self.taskbar_row2_font_size();
        if row2 > 0 {
            return row2;
        }
        let row1 = self.taskbar_row1_font_size();
        if row1 > 0 {
            return row1;
        }
        self.taskbar_font_size()
    }

    pub fn set_taskbar_monitor_font_size(&mut self, value: i32) {
        self.set_segment_font_size("taskbarMonitorFontSize", value);
    }

    /// v2.10.23: zone label font size (DIP, 0 = auto fill): layout-A zone chips
    /// and layout-B full-height zone buttons. Falls back to the legacy
    /// `taskbarRow1FontSize` / `taskbarFontSize`.
    pub fn taskbar_zone_font_size(&self) -> i32 {
        let value = self.segment_font_size("taskbarZoneFontSize");
        if value > 0 {
            return value;
        }
        let row1 = self.taskbar_row1_font_size();
        if row1 > 0 {
            return row1;
        }
        self.taskbar_font_size()
    }

    pub fn set_taskbar_zone_font_size(&mut self, value: i32) {
        self.set_segment_font_size("taskbarZoneFontSize", value);
    }

    fn split_row_raw(&self, key: &str, default: &[&str]) -> Vec<String> {
        match self.value.get(key).and_then(Value::as_array) {
            Some(items) => normalize_split_row_keys(
                &items
                    .iter()
                    .filter_map(|value| value.as_str().map(str::to_owned))
                    .collect::<Vec<_>>(),
            ),
            None => default.iter().map(|value| (*value).to_owned()).collect(),
        }
    }

    /// True when either split-row array is explicitly stored in the config.
    pub fn taskbar_split_rows_explicit(&self) -> bool {
        self.value
            .get("taskbarSplitRow1")
            .and_then(Value::as_array)
            .is_some()
            || self
                .value
                .get("taskbarSplitRow2")
                .and_then(Value::as_array)
                .is_some()
    }

    /// v2.10.20: layout-B monitor row 1 keys (`taskbarSplitRow1`); missing →
    /// `["cpu", "gpu", "gpuTemp"]` (plus `version` first when inline mode is
    /// active).
    pub fn taskbar_split_row1(&self) -> Vec<String> {
        let mut row = self.split_row_raw("taskbarSplitRow1", &TASKBAR_SPLIT_ROW1_DEFAULT);
        if self.value.get("taskbarSplitRow1").is_none()
            && !self.taskbar_split_rows_explicit()
            && self.taskbar_version_pos() == TASKBAR_VERSION_POS_INLINE
            && !row.iter().any(|key| key == "version")
        {
            row.insert(0, "version".to_owned());
        }
        row
    }

    /// v2.10.20: layout-B monitor row 2 keys (`taskbarSplitRow2`); missing →
    /// `["mem", "net"]` (plus `time` in legacy configs when the `time` switch
    /// is already on, so the switch and the row stay in sync).
    pub fn taskbar_split_row2(&self) -> Vec<String> {
        let mut row = self.split_row_raw("taskbarSplitRow2", &TASKBAR_SPLIT_ROW2_DEFAULT);
        if self.value.get("taskbarSplitRow2").is_none()
            && !self.taskbar_split_rows_explicit()
            && self.taskbar_left_item("time")
            && !row.iter().any(|key| key == "time")
        {
            row.push("time".to_owned());
        }
        row
    }

    fn write_split_rows(&mut self, row1: Vec<String>, row2: Vec<String>) {
        let row1 = normalize_split_row_keys(&row1);
        let row2: Vec<String> = normalize_split_row_keys(&row2)
            .into_iter()
            .filter(|key| !row1.contains(key))
            .collect();
        if let Some(object) = self.value.as_object_mut() {
            object.insert("taskbarSplitRow1".into(), json!(row1));
            object.insert("taskbarSplitRow2".into(), json!(row2));
        }
    }

    /// v2.10.20: replaces both layout-B rows (normalized; a key listed in both
    /// rows stays in row 1). Every key placed in a row has its `taskbarLeftItems`
    /// switch turned on, keeping the checkboxes and row ownership in sync.
    pub fn set_taskbar_split_rows(&mut self, row1: &[String], row2: &[String]) {
        let row1 = normalize_split_row_keys(row1);
        let row2: Vec<String> = normalize_split_row_keys(row2)
            .into_iter()
            .filter(|key| !row1.contains(key))
            .collect();
        for key in row1.iter().chain(row2.iter()) {
            self.set_nested_bool("taskbarLeftItems", key, true);
        }
        self.write_split_rows(row1, row2);
    }

    /// v2.10.20: sets one row-ownership checkbox on the 「任务栏显示」 page.
    /// `row` is 1 or 2. Checking adds `key` to that row (removing it from the
    /// other row) and turns its `taskbarLeftItems` switch on; unchecking removes
    /// it from both rows and — except for `version`, which falls back to its
    /// standalone label — turns its switch off. This keeps switches and rows
    /// 100 % in sync (checked ⇒ shown in that row, unchecked ⇒ hidden).
    pub fn set_taskbar_split_row_item(&mut self, row: u8, key: &str, checked: bool) {
        if !TASKBAR_SPLIT_ITEM_KEYS.contains(&key) {
            return;
        }
        let mut row1 = self.taskbar_split_row1();
        let mut row2 = self.taskbar_split_row2();
        row1.retain(|existing| existing != key);
        row2.retain(|existing| existing != key);
        if checked {
            self.set_nested_bool("taskbarLeftItems", key, true);
            if row == 1 {
                row1.push(key.to_owned());
            } else {
                row2.push(key.to_owned());
            }
        } else if key != "version" {
            self.set_nested_bool("taskbarLeftItems", key, false);
        }
        self.write_split_rows(row1, row2);
    }

    /// v2.10.17 §5: partition-file context-menu visibility overrides, stored
    /// under `shellContextMenu` as `{ "<normalized label>": true|false }`.
    /// Separate from the v2.10.16 tray/top-bar `contextMenu` map. Missing or
    /// non-boolean entries fall back to the trimmed default in
    /// `native_zone::shell_menu`.
    pub fn shell_context_menu_overrides(&self) -> BTreeMap<String, bool> {
        self.value
            .get("shellContextMenu")
            .and_then(Value::as_object)
            .map(|map| {
                map.iter()
                    .filter_map(|(key, value)| {
                        let normalized = crate::native_zone::shell_menu::normalize_menu_label(key);
                        let visible = value.as_bool()?;
                        (!normalized.is_empty()).then_some((normalized, visible))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// v2.10.17 §5: sets one partition-file menu item's visibility. 「打开」/
    /// 「属性」 are locked visible: a `false` write is rejected and `true` is
    /// persisted. Returns whether the write was accepted.
    pub fn set_shell_context_menu_visible(&mut self, label: &str, visible: bool) -> bool {
        let normalized = crate::native_zone::shell_menu::normalize_menu_label(label);
        if normalized.is_empty() {
            return false;
        }
        if crate::native_zone::shell_menu::is_locked_item(&normalized) {
            self.set_nested_bool("shellContextMenu", &normalized, true);
            return false;
        }
        self.set_nested_bool("shellContextMenu", &normalized, visible);
        true
    }

    /// Effective visibility of one partition-file menu item (locked → true,
    /// stored override → value, else trimmed default from `shell_menu`).
    pub fn shell_context_menu_visible(&self, label: &str) -> bool {
        let normalized = crate::native_zone::shell_menu::normalize_menu_label(label);
        if normalized.is_empty() {
            return false;
        }
        if crate::native_zone::shell_menu::is_locked_item(&normalized) {
            return true;
        }
        self.shell_context_menu_overrides()
            .get(&normalized)
            .copied()
            .unwrap_or_else(|| crate::native_zone::shell_menu::default_visible_for(&normalized))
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
                let short_title = fence
                    .get("shortTitle")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("")
                    .to_owned();
                Some(FenceInfo {
                    block,
                    sub,
                    path,
                    title,
                    short_title,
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
        // v2.10.33: never write the removed clock-overlay fields back, even for
        // a document built from an in-memory value that still carries them.
        let mut value = self.value.clone();
        strip_removed_clock_overlay_fields(&mut value);
        atomic_write(path, &value, true)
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
        let mut imported = Self::parse_object(src)?;
        strip_removed_clock_overlay_fields(&mut imported);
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

/// v2.10.16: one configurable item of the shared right-click menu (tray icon
/// and top-bar「来桌面啦」label). `group` is `"常用"` (common) or `"工具"`
/// (low-frequency tools/diagnostics); `default_visible` trims the default menu
/// to common items; `always_visible` marks entries that cannot be hidden
/// (`设置` / `退出`) so the user can always reach settings and quit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContextMenuItem {
    pub key: &'static str,
    pub label: &'static str,
    pub group: &'static str,
    pub default_visible: bool,
    pub always_visible: bool,
}

pub const CONTEXT_MENU_GROUP_COMMON: &str = "常用";
pub const CONTEXT_MENU_GROUP_TOOLS: &str = "工具";

/// v2.10.17 §8: status-bar position option values.
pub const TOPBAR_POSITION_TOP: &str = "top";
pub const TOPBAR_POSITION_TASKBAR_LEFT: &str = "taskbar-left";
pub const TOPBAR_POSITION_OPTIONS: [(&str, &str); 2] = [
    (TOPBAR_POSITION_TOP, "顶部"),
    (TOPBAR_POSITION_TASKBAR_LEFT, "任务栏左侧"),
];

/// v2.10.19: taskbar-left layout choices (`taskbarLeftLayout` JSON key).
/// A = 上下两行 (version + zone chips on top, monitor below);
/// B = 左监控两行 + 右分区大按键.
pub const TASKBAR_LEFT_LAYOUT_STACKED: &str = "stacked";
pub const TASKBAR_LEFT_LAYOUT_SPLIT: &str = "split";
pub const TASKBAR_LEFT_LAYOUT_OPTIONS: [(&str, &str); 2] = [
    (TASKBAR_LEFT_LAYOUT_STACKED, "上下两行"),
    (TASKBAR_LEFT_LAYOUT_SPLIT, "左右分区（默认）"),
];

/// v2.10.26: zone rows inside the taskbar-left bar (`taskbarZoneRows`).
/// `1` = one row of full-height big buttons (default); `2` = two rows of two
/// zones each (2/3 on top, 4/5 below).
pub const TASKBAR_ZONE_ROWS_OPTIONS: [(i32, &str); 2] = [(1, "单行"), (2, "两行")];

/// v2.10.26: badge size scale (`taskbarBadgeScale`). Shared by the `2 3 4 5`
/// zone number badges and the monitor prefix badges.
pub const TASKBAR_BADGE_SCALE_SMALL: &str = "small";
pub const TASKBAR_BADGE_SCALE_NORMAL: &str = "normal";
pub const TASKBAR_BADGE_SCALE_LARGE: &str = "large";
pub const TASKBAR_BADGE_SCALE_XLARGE: &str = "xlarge";
pub const TASKBAR_BADGE_SCALE_OPTIONS: [(&str, &str); 4] = [
    (TASKBAR_BADGE_SCALE_SMALL, "紧凑"),
    (TASKBAR_BADGE_SCALE_NORMAL, "标准"),
    (TASKBAR_BADGE_SCALE_LARGE, "偏大"),
    (TASKBAR_BADGE_SCALE_XLARGE, "超大"),
];

/// v2.10.26: badge side as a percentage of the row height for a scale code.
/// `normal` = 62 % (the v2.10.25 rule), so existing layouts stay identical.
pub fn taskbar_badge_scale_percent(code: &str) -> i32 {
    match code {
        TASKBAR_BADGE_SCALE_SMALL => 46,
        TASKBAR_BADGE_SCALE_LARGE => 78,
        TASKBAR_BADGE_SCALE_XLARGE => 92,
        _ => 62,
    }
}

/// v2.10.22: unified monitor label style choices (`monitorLabelStyle` JSON
/// key): English (`CPU`/`MEM`/`DISK`/`GPU`), Chinese (`CPU`/`内存`/`硬盘`/`显卡`)
/// or single-letter (`C`/`M`/`D`/`G`, `C°`/`G°`). Shared by the top bar and the
/// taskbar-left monitor line.
pub const MONITOR_LABEL_STYLE_OPTIONS: [(&str, &str); 3] = [
    ("en", "英文（默认）"),
    ("zh", "中文"),
    ("short", "单字极简"),
];

/// v2.10.20: taskbar-left zone name mode (`taskbarZoneNameMode` JSON key).
/// `full` = full zone title (default, no truncation when space allows);
/// `short` = 2-character short name (`shortTitle` or auto from title).
pub const TASKBAR_ZONE_NAME_FULL: &str = "full";
pub const TASKBAR_ZONE_NAME_SHORT: &str = "short";
pub const TASKBAR_ZONE_NAME_OPTIONS: [(&str, &str); 2] = [
    (TASKBAR_ZONE_NAME_FULL, "全称（默认）"),
    (TASKBAR_ZONE_NAME_SHORT, "2 字短名"),
];

/// v2.10.20: taskbar-left font size (`taskbarFontSize`, DIP). `0` = automatic
/// row-filling size (default, 78 % of the row height / 70 % of the big button
/// height); `10..=32` = explicit DIP size clamped to the row height.
pub const TASKBAR_FONT_AUTO: i32 = 0;
pub const TASKBAR_FONT_MIN: i32 = 10;
pub const TASKBAR_FONT_MAX: i32 = 32;
pub const TASKBAR_FONT_SIZE_OPTIONS: [(i32, &str); 5] = [
    (TASKBAR_FONT_AUTO, "自动填满（默认）"),
    (12, "小（12 DIP）"),
    (16, "中（16 DIP）"),
    (20, "大（20 DIP）"),
    (24, "特大（24 DIP）"),
];

/// v2.10.21: taskbar-left version label position (`taskbarVersionPos`).
/// `left` = independent leftmost label (default); `inline` = ordinary item in
/// the two rows (`taskbarSplitRow1/2` for layout B, bottom monitor row for
/// layout A).
pub const TASKBAR_VERSION_POS_LEFT: &str = "left";
pub const TASKBAR_VERSION_POS_INLINE: &str = "inline";
pub const TASKBAR_VERSION_POS_OPTIONS: [(&str, &str); 2] = [
    (TASKBAR_VERSION_POS_LEFT, "独立最左（默认）"),
    (TASKBAR_VERSION_POS_INLINE, "两行内"),
];

/// v2.10.24: taskbar-left `time` pill formats (`taskbarTimeFormat`).
pub const TASKBAR_TIME_FORMAT_24H: &str = "24h";
pub const TASKBAR_TIME_FORMAT_24H_SECONDS: &str = "24h_s";
pub const TASKBAR_TIME_FORMAT_12H: &str = "12h";
pub const TASKBAR_TIME_FORMAT_12H_SECONDS: &str = "12h_s";
pub const TASKBAR_TIME_FORMAT_OPTIONS: [(&str, &str); 4] = [
    (TASKBAR_TIME_FORMAT_24H, "24 小时制 HH:MM（默认）"),
    (TASKBAR_TIME_FORMAT_24H_SECONDS, "24 小时制 HH:MM:SS"),
    (TASKBAR_TIME_FORMAT_12H, "12 小时制 h:MM AM/PM"),
    (TASKBAR_TIME_FORMAT_12H_SECONDS, "12 小时制 h:MM:SS AM/PM"),
];

/// v2.10.21: independent upper/lower row font size (`taskbarRow1FontSize` /
/// `taskbarRow2FontSize`, DIP). `0` = automatic row fill or follow the main
/// `taskbarFontSize`; explicit 10–28 DIP clamped to the row height.
pub const TASKBAR_ROW_FONT_AUTO: i32 = 0;
pub const TASKBAR_ROW_FONT_MIN: i32 = 10;
pub const TASKBAR_ROW_FONT_MAX: i32 = 28;
pub const TASKBAR_ROW_FONT_OPTIONS: [(i32, &str); 6] = [
    (TASKBAR_ROW_FONT_AUTO, "自动填满（默认）"),
    (12, "小（12 DIP）"),
    (14, "中（14 DIP）"),
    (16, "大（16 DIP）"),
    (18, "特大（18 DIP）"),
    (22, "超大（22 DIP）"),
];

/// v2.10.23: three taskbar font segments (`taskbarVersionFontSize` /
/// `taskbarMonitorFontSize` / `taskbarZoneFontSize`, DIP). `0` = automatic
/// cap-height row fill; explicit sizes are clamped to 10–30 DIP and to the
/// segment's row fill capacity at paint time.
pub const TASKBAR_SEGMENT_FONT_AUTO: i32 = 0;
pub const TASKBAR_SEGMENT_FONT_MIN: i32 = 10;
pub const TASKBAR_SEGMENT_FONT_MAX: i32 = 30;
pub const TASKBAR_SEGMENT_FONT_OPTIONS: [(i32, &str); 7] = [
    (TASKBAR_SEGMENT_FONT_AUTO, "自动填满（默认）"),
    (12, "12 DIP"),
    (14, "14 DIP"),
    (16, "16 DIP"),
    (18, "18 DIP"),
    (22, "22 DIP"),
    (26, "26 DIP"),
];

/// v2.10.21 / v2.10.22: layout-B monitor row ownership (`taskbarSplitRow1` /
/// `taskbarSplitRow2` JSON string arrays). Supported keys are exactly these
/// ten (v2.10.22 adds `disk`); unknown/hand-edited keys are dropped,
/// duplicates removed, and the legacy `net` key expands to both `netUp` and
/// `netDown`. `diskTemp` is not a row token in v2.10.23: disk temperature is
/// bundled into the `disk` part and switched by its own `diskTemp` switch.
pub const TASKBAR_SPLIT_ITEM_KEYS: [&str; 10] = [
    "version", "cpu", "cpuTemp", "gpu", "gpuTemp", "mem", "disk", "netUp", "netDown", "time",
];
pub const TASKBAR_SPLIT_ROW1_DEFAULT: [&str; 3] = ["cpu", "gpu", "gpuTemp"];
pub const TASKBAR_SPLIT_ROW2_DEFAULT: [&str; 4] = ["mem", "disk", "netUp", "netDown"];

/// v2.10.22: global monitor-item order (`taskbarItemOrder` JSON string array).
/// Applies to the layout-A lower monitor row and, within each row, to layout B
/// (layout-B row membership still comes from `taskbarSplitRow1/2`). Missing
/// keys are appended in default order, duplicates removed and unknown keys
/// dropped, so old/messy configs always resolve to a complete permutation of
/// these ten keys.
pub const TASKBAR_ITEM_ORDER_KEYS: [&str; 10] = [
    "version", "cpu", "cpuTemp", "gpu", "gpuTemp", "mem", "disk", "netUp", "netDown", "time",
];
pub const TASKBAR_ITEM_ORDER_DEFAULT: [&str; 10] = [
    "version", "cpu", "cpuTemp", "gpu", "gpuTemp", "mem", "disk", "netUp", "netDown", "time",
];

/// v2.10.23: the eight draggable pills of the settings sort board. Per-device
/// temperature switches (`cpuTemp` / `gpuTemp` / `diskTemp`) are not pills of
/// their own: they live inside their device pill as the `[°C]` toggle.
pub const TASKBAR_PILL_KEYS: [&str; 8] = [
    "version", "cpu", "gpu", "mem", "disk", "netUp", "netDown", "time",
];
pub const TASKBAR_PILL_ORDER_DEFAULT: [&str; 8] = [
    "version", "cpu", "gpu", "mem", "disk", "netUp", "netDown", "time",
];

/// v2.10.23: temperature key carried by a device pill (`[°C]` chip).
pub fn taskbar_pill_temp_key(key: &str) -> Option<&'static str> {
    match key {
        "cpu" => Some("cpuTemp"),
        "gpu" => Some("gpuTemp"),
        "disk" => Some("diskTemp"),
        _ => None,
    }
}

/// Normalizes a pill-order candidate: known pill keys in the given order,
/// duplicates/unknowns dropped, every missing pill appended in default order.
pub fn normalize_taskbar_pill_order(keys: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in keys {
        let key = raw.trim();
        if TASKBAR_PILL_KEYS.contains(&key) && !out.iter().any(|existing| existing == key) {
            out.push(key.to_owned());
        }
    }
    for key in TASKBAR_PILL_ORDER_DEFAULT {
        if !out.iter().any(|existing| existing == key) {
            out.push(key.to_owned());
        }
    }
    out
}

/// Derives the 8-pill order from a full `taskbarItemOrder` permutation.
pub fn taskbar_pill_order_of(order: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in order {
        let key = raw.trim();
        if TASKBAR_PILL_KEYS.contains(&key) && !out.iter().any(|existing| existing == key) {
            out.push(key.to_owned());
        }
    }
    for key in TASKBAR_PILL_ORDER_DEFAULT {
        if !out.iter().any(|existing| existing == key) {
            out.push(key.to_owned());
        }
    }
    out
}

/// Expands an 8-pill order to the full `taskbarItemOrder`: every device pill
/// whose temperature is a standalone order item (`cpuTemp` / `gpuTemp`) is
/// immediately followed by it (disk temperature is bundled in the disk part).
pub fn taskbar_order_from_pill_order(pills: &[String]) -> Vec<String> {
    let normalized = normalize_taskbar_pill_order(pills);
    let mut out: Vec<String> = Vec::with_capacity(TASKBAR_ITEM_ORDER_KEYS.len());
    for pill in normalized {
        out.push(pill.clone());
        if let Some(temp) = taskbar_pill_temp_key(&pill) {
            if TASKBAR_ITEM_ORDER_KEYS.contains(&temp) {
                out.push(temp.to_owned());
            }
        }
    }
    normalize_taskbar_item_order(&out)
}

/// v2.10.23: moves pill `key` to `target_index` (0-based position in the
/// resulting list, clamped) of a single-flow pill order. Returns the
/// normalized order unchanged when `key` is not a known pill.
pub fn move_pill_item(order: &[String], key: &str, target_index: usize) -> Vec<String> {
    let mut pills = normalize_taskbar_pill_order(order);
    let Some(index) = pills.iter().position(|item| item == key) else {
        return pills;
    };
    let item = pills.remove(index);
    let target = target_index.min(pills.len());
    pills.insert(target, item);
    pills
}

/// v2.10.23: reorders the global pill order so that within one layout-B lane
/// (`lane_keys`, the lane's pill order before the drop) the dragged pill `key`
/// lands at `target_index`, while the relative order of every other pill is
/// untouched.
pub fn reorder_pill_in_lane(
    order: &[String],
    lane_keys: &[String],
    key: &str,
    target_index: usize,
) -> Vec<String> {
    let pills = taskbar_pill_order_of(order);
    if !pills.iter().any(|item| item == key) {
        return pills;
    }
    let lane: Vec<String> = lane_keys
        .iter()
        .filter(|item| *item != key && pills.contains(item))
        .cloned()
        .collect();
    let target = target_index.min(lane.len());
    let mut rest: Vec<String> = pills.into_iter().filter(|item| item != key).collect();
    let insert_at = if target < lane.len() {
        let next = &lane[target];
        rest.iter()
            .position(|item| item == next)
            .unwrap_or(rest.len())
    } else if let Some(prev) = lane.last() {
        rest.iter()
            .position(|item| item == prev)
            .map(|index| index + 1)
            .unwrap_or(rest.len())
    } else {
        rest.len()
    };
    rest.insert(insert_at, key.to_owned());
    rest
}

/// Normalizes a `taskbarItemOrder` candidate: keeps known keys in the given
/// order, drops duplicates/unknowns and appends every missing key in default
/// order.
pub fn normalize_taskbar_item_order(keys: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in keys {
        let key = raw.trim();
        if TASKBAR_ITEM_ORDER_KEYS.contains(&key) && !out.iter().any(|existing| existing == key) {
            out.push(key.to_owned());
        }
    }
    for key in TASKBAR_ITEM_ORDER_DEFAULT {
        if !out.iter().any(|existing| existing == key) {
            out.push(key.to_owned());
        }
    }
    out
}

/// Normalizes one split-row key list: only [`TASKBAR_SPLIT_ITEM_KEYS`], trimmed
/// and de-duplicated (order preserved). Legacy `net` expands to `netUp` +
/// `netDown` so old configs keep showing both directions.
pub fn normalize_split_row_keys(keys: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |key: &str| {
        if !out.iter().any(|existing| existing == key) {
            out.push(key.to_owned());
        }
    };
    for raw in keys {
        let key = raw.trim();
        if key == "net" {
            push("netUp");
            push("netDown");
        } else if TASKBAR_SPLIT_ITEM_KEYS.contains(&key) {
            push(key);
        }
    }
    out
}

/// Strips every leading block number and separator from a zone title.
/// v2.10.20 fixes v2.10.19's single-pass strip: `"2.1.系统工具"` now becomes
/// `"系统工具"` (it used to leave `"1.系统工具"` and take `"1."` as the short
/// name). Repeats digit and separator runs until neither matches.
fn strip_zone_numbering(title: &str) -> &str {
    let mut current = title.trim();
    loop {
        let next = current
            .trim_start_matches(|ch: char| ch.is_ascii_digit() || ('０'..='９').contains(&ch))
            .trim_start_matches(|ch: char| {
                ch.is_whitespace()
                    || matches!(
                        ch,
                        '.' | '。'
                            | '．'
                            | '、'
                            | '_'
                            | '-'
                            | '—'
                            | '－'
                            | '：'
                            | ':'
                            | '·'
                            | '，'
                            | ','
                    )
            });
        if next.len() == current.len() {
            break;
        }
        current = next;
    }
    current
}

/// v2.10.19: 2-character zone short name for the taskbar-left bar. An explicit
/// non-blank `shortTitle` wins (trimmed, at most 2 characters); otherwise the
/// title has every leading block number / separator stripped and its first two
/// characters are used (e.g. "2软件" → "软件", "4. 工具" → "工具",
/// "2.1.系统工具" → "系统"). Falls back to 「分区」 only when both inputs are
/// blank.
pub fn zone_short_label(short_title: &str, title: &str) -> String {
    let custom: String = short_title.trim().chars().take(2).collect();
    if !custom.is_empty() {
        return custom;
    }
    let trimmed = title.trim();
    let stripped = strip_zone_numbering(trimmed);
    let source = if stripped.is_empty() {
        trimmed
    } else {
        stripped
    };
    let label: String = source.chars().take(2).collect();
    if label.is_empty() {
        "分区".to_owned()
    } else {
        label
    }
}

/// v2.10.20: full zone label for `taskbarZoneNameMode = "full"` — the zone
/// title with redundant leading numbering stripped (same rule as the short
/// name), never truncated here. Blank titles fall back to 「分区」.
pub fn zone_full_label(title: &str) -> String {
    let trimmed = title.trim();
    let stripped = strip_zone_numbering(trimmed);
    let source = if stripped.is_empty() {
        trimmed
    } else {
        stripped
    };
    if source.is_empty() {
        "分区".to_owned()
    } else {
        source.to_owned()
    }
}

/// v2.10.19: [`zone_short_label`] for one fence record.
pub fn zone_short_label_for_fence(fence: &FenceInfo) -> String {
    zone_short_label(&fence.short_title, &fence.title)
}

/// v2.10.18 §4 / v2.10.21: one toggleable item of the「任务栏左侧」status
/// bar. `label` is the settings checkbox text (fits the 116 DIP slot at the
/// 16 DIP max font / 150 % DPI); `key` is the stable `taskbarLeftItems` JSON
/// key. `cpuTemp` / `gpuTemp` default to the resolved `cpu` / `gpu` value and
/// `netUp` / `netDown` default to the legacy `net` value when absent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TaskbarLeftItem {
    pub key: &'static str,
    pub label: &'static str,
    pub default_on: bool,
}

/// Order matches the settings checkbox grid (5 columns × 2 rows) and the
/// on-device priority. `time` defaults **off** because the Windows taskbar
/// already shows a clock. Legacy key `net` is still honoured by
/// [`ConfigDocument::taskbar_left_item`] / `set_taskbar_left_item` but is not
/// shown as its own checkbox anymore.
pub const TASKBAR_LEFT_ITEM_KEYS: [TaskbarLeftItem; 12] = [
    TaskbarLeftItem {
        key: "version",
        label: "版本号",
        default_on: true,
    },
    TaskbarLeftItem {
        key: "zones",
        label: "分区名",
        default_on: true,
    },
    TaskbarLeftItem {
        key: "cpu",
        label: "CPU",
        default_on: true,
    },
    TaskbarLeftItem {
        key: "cpuTemp",
        label: "CPU温度",
        default_on: true,
    },
    TaskbarLeftItem {
        key: "gpu",
        label: "GPU",
        default_on: true,
    },
    TaskbarLeftItem {
        key: "gpuTemp",
        label: "GPU温度",
        default_on: true,
    },
    TaskbarLeftItem {
        key: "mem",
        label: "内存",
        default_on: true,
    },
    TaskbarLeftItem {
        key: "disk",
        label: "硬盘",
        default_on: true,
    },
    TaskbarLeftItem {
        key: "diskTemp",
        label: "硬盘温度",
        default_on: true,
    },
    TaskbarLeftItem {
        key: "netUp",
        label: "上行",
        default_on: true,
    },
    TaskbarLeftItem {
        key: "netDown",
        label: "下行",
        default_on: true,
    },
    TaskbarLeftItem {
        key: "time",
        label: "时间",
        default_on: false,
    },
];

/// v2.10.22: display label (settings text) for one taskbar item key.
pub fn taskbar_item_label(key: &str) -> &'static str {
    TASKBAR_LEFT_ITEM_KEYS
        .iter()
        .find(|item| item.key == key)
        .map(|item| item.label)
        .unwrap_or("")
}

/// Order matches the menu order (toggle group first, then tools/settings/exit).
pub const CONTEXT_MENU_ITEMS: [ContextMenuItem; 10] = [
    ContextMenuItem {
        key: "toggleBar",
        label: "显示/隐藏顶栏",
        group: CONTEXT_MENU_GROUP_COMMON,
        default_visible: true,
        always_visible: false,
    },
    ContextMenuItem {
        key: "dividers",
        label: "分割线",
        group: CONTEXT_MENU_GROUP_COMMON,
        default_visible: true,
        always_visible: false,
    },
    ContextMenuItem {
        key: "monitor",
        label: "系统监控",
        group: CONTEXT_MENU_GROUP_COMMON,
        default_visible: true,
        always_visible: false,
    },
    ContextMenuItem {
        key: "watchdog",
        label: "崩溃后自动恢复",
        group: CONTEXT_MENU_GROUP_TOOLS,
        default_visible: false,
        always_visible: false,
    },
    ContextMenuItem {
        key: "autostart",
        label: "自启动",
        group: CONTEXT_MENU_GROUP_COMMON,
        default_visible: true,
        always_visible: false,
    },
    ContextMenuItem {
        key: "shortcutReview",
        label: "快捷方式复查",
        group: CONTEXT_MENU_GROUP_TOOLS,
        default_visible: false,
        always_visible: false,
    },
    ContextMenuItem {
        key: "repairIcons",
        label: "修复失效图标",
        group: CONTEXT_MENU_GROUP_TOOLS,
        default_visible: false,
        always_visible: false,
    },
    ContextMenuItem {
        key: "settings",
        label: "设置",
        group: CONTEXT_MENU_GROUP_COMMON,
        default_visible: true,
        always_visible: true,
    },
    ContextMenuItem {
        key: "about",
        label: "关于",
        group: CONTEXT_MENU_GROUP_TOOLS,
        default_visible: false,
        always_visible: false,
    },
    ContextMenuItem {
        key: "exit",
        label: "退出",
        group: CONTEXT_MENU_GROUP_COMMON,
        default_visible: true,
        always_visible: true,
    },
];

/// Looks up one shared right-click-menu item by its stable key.
pub fn context_menu_item(key: &str) -> Option<&'static ContextMenuItem> {
    CONTEXT_MENU_ITEMS.iter().find(|item| item.key == key)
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
        move_pill_item, reorder_pill_in_lane, resolved_dark_theme, taskbar_badge_scale_percent,
        taskbar_order_from_pill_order, taskbar_pill_order_of, zone_full_label, zone_short_label,
        zone_short_label_for_fence, ConfigDocument, FenceDraft, REMOVED_CLOCK_OVERLAY_FIELDS,
        SETTINGS_FONT_DEFAULT, SETTINGS_FONT_MAX, SETTINGS_FONT_MIN,
        TASKBAR_BADGE_SCALE_OPTIONS, TASKBAR_FONT_MAX, TASKBAR_FONT_MIN, TASKBAR_FONT_SIZE_OPTIONS,
        TASKBAR_LEFT_ITEM_KEYS, TASKBAR_LEFT_LAYOUT_OPTIONS, TASKBAR_ROW_FONT_MAX,
        TASKBAR_ROW_FONT_MIN, TASKBAR_ROW_FONT_OPTIONS, TASKBAR_SEGMENT_FONT_MAX,
        TASKBAR_SEGMENT_FONT_MIN, TASKBAR_SEGMENT_FONT_OPTIONS, TASKBAR_SPLIT_ITEM_KEYS,
        TASKBAR_VERSION_POS_OPTIONS, TASKBAR_ZONE_NAME_OPTIONS, THEME_MODE_DARK,
        TOPBAR_FONT_DEFAULT, TOPBAR_FONT_MAX, TOPBAR_FONT_MIN,
    };
    use serde_json::{json, Value};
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
        let unknown =
            ConfigDocument::from_value(json!({"dateFormat":"yyyy-mm-dd","showSeconds":"yes"}));
        assert_eq!(unknown.date_format(), "dot");
        assert!(!unknown.show_seconds());
        let dir = temporary_config_dir("date-format");
        let path = dir.join("config.json");
        std::fs::write(&path, br#"{"dateFormat":"YMD_SLASH","showSeconds":true}"#).unwrap();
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
    fn zone_alpha_defaults_to_200_clamps_and_persists() {
        // v2.10.17 §7: a missing key defaults to 255 (opaque) so the layered
        // window alpha never dims zone icons over the wallpaper.
        let fresh = ConfigDocument::from_value(json!({}));
        assert_eq!(fresh.zone_alpha(), 255);
        assert_eq!(crate::native_zone::ZONE_ALPHA_DEFAULT, 255);
        // Non-numeric values fall back to the default.
        let bad = ConfigDocument::from_value(json!({ "zoneAlpha": "opaque" }));
        assert_eq!(bad.zone_alpha(), 255);
        // Stored out-of-range values clamp to 80..=255.
        assert_eq!(
            ConfigDocument::from_value(json!({ "zoneAlpha": 10 })).zone_alpha(),
            80
        );
        assert_eq!(
            ConfigDocument::from_value(json!({ "zoneAlpha": 999 })).zone_alpha(),
            255
        );
        let dir = temporary_config_dir("zone-alpha");
        let path = dir.join("config.json");
        std::fs::write(&path, br#"{"zoneAlpha":150,"futureOption":7}"#).unwrap();
        let mut document = ConfigDocument::load_from_path(path.clone());
        assert_eq!(document.zone_alpha(), 150);
        document.set_zone_alpha(60);
        assert_eq!(document.zone_alpha(), 80, "setter clamps into 80..=255");
        document.set_zone_alpha(220);
        document.save().unwrap();
        let reloaded = ConfigDocument::load_from_path(path);
        assert_eq!(reloaded.zone_alpha(), 220);
        assert_eq!(reloaded.as_value()["zoneAlpha"], json!(220));
        assert_eq!(reloaded.as_value()["futureOption"], json!(7));
        let _ = std::fs::remove_dir_all(dir);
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

    #[test]
    fn v21016_context_menu_defaults_are_trimmed_and_backward_compatible() {
        use super::{context_menu_item, CONTEXT_MENU_ITEMS};
        // Missing `contextMenu` field in an old config must not crash and
        // must deliver the trimmed default menu (common items visible,
        // low-frequency tools/diagnostics hidden, settings + exit locked on).
        let old = ConfigDocument::from_value(json!({"showTopBar": false}));
        let visible = old.context_menu_items();
        assert_eq!(visible.len(), CONTEXT_MENU_ITEMS.len());
        for item in CONTEXT_MENU_ITEMS.iter() {
            assert_eq!(
                visible.get(item.key).copied(),
                Some(if item.always_visible {
                    true
                } else {
                    item.default_visible
                }),
                "default visibility of {}",
                item.key
            );
            assert!(item.label.chars().count() >= 2);
            assert!(item.group == "常用" || item.group == "工具");
        }
        // Trimmed core defaults requested by the work order.
        for key in [
            "toggleBar",
            "dividers",
            "monitor",
            "autostart",
            "settings",
            "exit",
        ] {
            assert!(
                old.context_menu_visible(key),
                "{key} should default visible"
            );
        }
        for key in ["watchdog", "shortcutReview", "repairIcons", "about"] {
            assert!(
                !old.context_menu_visible(key),
                "{key} should default hidden"
            );
        }
        // Malformed field (string / array / wrong value type) never breaks.
        let malformed = ConfigDocument::from_value(json!({"contextMenu": "oops"}));
        assert!(malformed.context_menu_visible("toggleBar"));
        assert!(!malformed.context_menu_visible("about"));
        let odd = ConfigDocument::from_value(
            json!({"contextMenu": {"about": "yes", "exit": false, "dividers": false}}),
        );
        assert!(
            !odd.context_menu_visible("about"),
            "non-bool falls back to default false"
        );
        assert!(odd.context_menu_visible("exit"), "exit can never be hidden");
        assert!(!odd.context_menu_visible("dividers"));
        // Every key is unique and lookup is exact.
        for (index, item) in CONTEXT_MENU_ITEMS.iter().enumerate() {
            assert!(CONTEXT_MENU_ITEMS[index + 1..]
                .iter()
                .all(|other| other.key != item.key));
            assert_eq!(
                context_menu_item(item.key).map(|found| found.key),
                Some(item.key)
            );
        }
        assert!(context_menu_item("nope").is_none());
    }

    #[test]
    fn v21016_settings_and_exit_can_never_be_hidden() {
        let mut document = ConfigDocument::from_value(json!({}));
        for key in ["settings", "exit"] {
            assert!(document.context_menu_visible(key));
            assert!(!document.set_context_menu_visible(key, false));
            assert!(
                document.context_menu_visible(key),
                "{key} must stay visible after set(false)"
            );
            assert_eq!(document.as_value()["contextMenu"][key], json!(true));
        }
        // Hand-edited config that hides them is still overridden on read.
        let hacked =
            ConfigDocument::from_value(json!({"contextMenu": {"settings": false, "exit": false}}));
        assert!(hacked.context_menu_visible("settings"));
        assert!(hacked.context_menu_visible("exit"));
        // Unknown key is rejected without touching the document.
        assert!(!document.set_context_menu_visible("unknown", false));
        assert!(document
            .as_value()
            .get("contextMenu")
            .and_then(|m| m.get("unknown"))
            .is_none());
    }

    #[test]
    fn v21016_context_menu_visibility_round_trips_and_preserves_other_fields() {
        let dir = temporary_config_dir("context-menu");
        let path = dir.join("config.json");
        std::fs::write(&path, br#"{"futureOption":7}"#).unwrap();
        let mut document = ConfigDocument::load_from_path(path.clone());
        assert!(!document.context_menu_visible("about"));
        assert!(document.set_context_menu_visible("about", true));
        assert!(document.set_context_menu_visible("watchdog", true));
        assert!(document.set_context_menu_visible("dividers", false));
        document.save().unwrap();
        let reloaded = ConfigDocument::load_from_path(path);
        assert!(reloaded.context_menu_visible("about"));
        assert!(reloaded.context_menu_visible("watchdog"));
        assert!(!reloaded.context_menu_visible("dividers"));
        // Untouched items keep their trimmed defaults.
        assert!(reloaded.context_menu_visible("toggleBar"));
        assert!(!reloaded.context_menu_visible("repairIcons"));
        assert!(reloaded.context_menu_visible("settings"));
        assert_eq!(reloaded.as_value()["futureOption"], json!(7));
        assert_eq!(reloaded.as_value()["contextMenu"]["about"], json!(true));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn v21017_top_bar_position_defaults_top_and_round_trips() {
        let fresh = ConfigDocument::from_value(json!({}));
        assert_eq!(fresh.top_bar_position(), "top");
        assert!(!fresh.top_bar_on_taskbar_left());
        let bad = ConfigDocument::from_value(json!({ "topBarPosition": "bottom" }));
        assert_eq!(bad.top_bar_position(), "top");
        assert_eq!(
            ConfigDocument::from_value(json!({ "topBarPosition": "taskbar-left" }))
                .top_bar_position(),
            "taskbar-left"
        );
        let dir = temporary_config_dir("topbar-position");
        let path = dir.join("config.json");
        std::fs::write(&path, br#"{"futureOption":7}"#).unwrap();
        let mut document = ConfigDocument::load_from_path(path.clone());
        document.set_top_bar_position("taskbar-left");
        document.save().unwrap();
        let reloaded = ConfigDocument::load_from_path(path.clone());
        assert_eq!(reloaded.top_bar_position(), "taskbar-left");
        assert!(reloaded.top_bar_on_taskbar_left());
        assert_eq!(reloaded.as_value()["futureOption"], json!(7));
        document.set_top_bar_position("nonsense");
        assert_eq!(document.top_bar_position(), "top");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn v21017_shell_context_menu_overrides_are_separate_from_tray_menu() {
        let mut document = ConfigDocument::from_value(json!({}));
        // Trimmed defaults: core visible, low-frequency hidden.
        assert!(document.shell_context_menu_visible("打开"));
        assert!(document.shell_context_menu_visible("复制"));
        assert!(document.shell_context_menu_visible("打开文件所在的位置"));
        assert!(!document.shell_context_menu_visible("发送到"));
        assert!(!document.shell_context_menu_visible("授予访问权限"));
        // Low-frequency item can be shown; locked core cannot be hidden.
        assert!(document.set_shell_context_menu_visible("发送到", true));
        assert!(document.shell_context_menu_visible("发送到"));
        assert!(!document.set_shell_context_menu_visible("打开", false));
        assert!(!document.set_shell_context_menu_visible("属性", false));
        assert!(document.shell_context_menu_visible("打开"));
        assert!(document.shell_context_menu_visible("属性"));
        // Stored under shellContextMenu (normalized) and NOT under the tray
        // contextMenu map.
        assert_eq!(
            document.as_value()["shellContextMenu"]["发送到"],
            json!(true)
        );
        assert_eq!(document.as_value()["shellContextMenu"]["打开"], json!(true));
        assert!(document.as_value().get("contextMenu").is_none());
        let overrides = document.shell_context_menu_overrides();
        assert_eq!(overrides.get("发送到"), Some(&true));
        // Locked items only ever persist `true` (a false write is rejected).
        assert_eq!(overrides.get("属性"), Some(&true));
    }

    #[test]
    fn v21018_taskbar_left_items_default_on_except_time_and_round_trip() {
        let fresh = ConfigDocument::from_value(json!({}));
        assert_eq!(
            TASKBAR_LEFT_ITEM_KEYS
                .iter()
                .map(|i| i.key)
                .collect::<Vec<_>>(),
            vec![
                "version", "zones", "cpu", "cpuTemp", "gpu", "gpuTemp", "mem", "disk", "diskTemp",
                "netUp", "netDown", "time"
            ]
        );
        for item in TASKBAR_LEFT_ITEM_KEYS {
            assert_eq!(item.default_on, item.key != "time", "{item:?}");
            assert_eq!(fresh.taskbar_left_item(item.key), item.default_on);
        }
        // Every settings label is short enough for its 116 DIP checkbox slot.
        for item in TASKBAR_LEFT_ITEM_KEYS {
            assert!(!item.label.is_empty() && item.label.chars().count() <= 5);
        }
        // Old config without the map + partial map with non-bool values.
        let legacy = ConfigDocument::from_value(json!({
            "taskbarLeftItems": { "version": false, "zones": "yes", "time": true }
        }));
        assert!(!legacy.taskbar_left_item("version"));
        assert!(legacy.taskbar_left_item("zones")); // non-bool → default(true)
        assert!(legacy.taskbar_left_item("cpu"));
        assert!(legacy.taskbar_left_item("time"));
        // Unknown key falls back to the default (true) and is never written.
        assert!(legacy.taskbar_left_item("nope"));
        let mut document = ConfigDocument::from_value(json!({"futureOption": 7}));
        document.set_taskbar_left_item("time", true);
        document.set_taskbar_left_item("gpu", false);
        document.set_taskbar_left_item("nope", false);
        assert!(document.taskbar_left_item("time"));
        assert!(!document.taskbar_left_item("gpu"));
        assert_eq!(document.as_value()["taskbarLeftItems"]["time"], json!(true));
        assert!(document.as_value()["taskbarLeftItems"]
            .get("nope")
            .is_none());
        assert_eq!(document.as_value()["futureOption"], json!(7));
        // Save → reload keeps the switches.
        let dir = temporary_config_dir("taskbar-left-items");
        let path = dir.join("config.json");
        std::fs::write(&path, br#"{"futureOption":7}"#).unwrap();
        let mut saved_doc = ConfigDocument::load_from_path(path.clone());
        saved_doc.set_taskbar_left_item("time", true);
        saved_doc.set_taskbar_left_item("gpu", false);
        saved_doc.save().unwrap();
        let reloaded = ConfigDocument::load_from_path(path.clone());
        assert_eq!(reloaded.as_value()["futureOption"], json!(7));
        assert!(reloaded.taskbar_left_item("time"));
        assert!(!reloaded.taskbar_left_item("gpu"));
        assert!(reloaded.taskbar_left_item("cpu"));
        let map = reloaded.taskbar_left_items();
        assert_eq!(map.len(), 12);
        assert_eq!(map.get("time"), Some(&true));
        assert_eq!(map.get("gpu"), Some(&false));
        // v2.10.23: disk temperature defaults to the disk switch until stored.
        let legacy_disk = ConfigDocument::from_value(json!({
            "taskbarLeftItems": { "disk": false }
        }));
        assert!(!legacy_disk.taskbar_left_item("disk"));
        assert!(!legacy_disk.taskbar_left_item("diskTemp"));
        let explicit_disk = ConfigDocument::from_value(json!({
            "taskbarLeftItems": { "disk": true, "diskTemp": false }
        }));
        assert!(explicit_disk.taskbar_left_item("disk"));
        assert!(!explicit_disk.taskbar_left_item("diskTemp"));
        // v2.10.21: split items follow their legacy master switches when absent.
        let legacy_net = ConfigDocument::from_value(json!({
            "taskbarLeftItems": { "net": false, "cpu": false, "gpu": true }
        }));
        assert!(!legacy_net.taskbar_left_item("net"));
        assert!(!legacy_net.taskbar_left_item("netUp"));
        assert!(!legacy_net.taskbar_left_item("netDown"));
        assert!(!legacy_net.taskbar_left_item("cpuTemp"));
        assert!(legacy_net.taskbar_left_item("gpuTemp"));
        // Explicit new keys win over the legacy master.
        let explicit = ConfigDocument::from_value(json!({
            "taskbarLeftItems": { "net": true, "netUp": false, "cpu": true, "cpuTemp": false }
        }));
        assert!(!explicit.taskbar_left_item("netUp"));
        assert!(explicit.taskbar_left_item("netDown"));
        assert!(!explicit.taskbar_left_item("cpuTemp"));
        let mut split = ConfigDocument::from_value(json!({}));
        split.set_taskbar_left_item("netUp", false);
        assert!(!split.taskbar_left_item("netUp"));
        assert!(split.taskbar_left_item("netDown"));
        assert!(!split.taskbar_split_row2().iter().any(|k| k == "netUp"));
        assert!(split.taskbar_split_row2().iter().any(|k| k == "netDown"));
        split.set_taskbar_left_item("netUp", true);
        assert!(split.taskbar_split_row2().iter().any(|k| k == "netUp"));
        split.set_taskbar_left_item("cpuTemp", false);
        assert!(!split.taskbar_left_item("cpuTemp"));
        assert!(split.taskbar_left_item("cpu"));
        assert!(!split.taskbar_split_row1().iter().any(|k| k == "cpuTemp"));
        split.set_taskbar_left_item("gpuTemp", false);
        assert!(!split.taskbar_split_row1().iter().any(|k| k == "gpuTemp"));
        assert!(split.taskbar_left_item("gpu"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn v21019_taskbar_left_layout_defaults_split_and_round_trips() {
        // v2.10.26: fresh/missing config defaults to 左监控 + 右分区 (split).
        let fresh = ConfigDocument::from_value(json!({}));
        assert_eq!(fresh.taskbar_left_layout(), "split");
        assert!(fresh.taskbar_left_split());
        assert_eq!(TASKBAR_LEFT_LAYOUT_OPTIONS.len(), 2);
        assert_eq!(TASKBAR_LEFT_LAYOUT_OPTIONS[0].0, "stacked");
        assert_eq!(TASKBAR_LEFT_LAYOUT_OPTIONS[1].0, "split");
        let bad = ConfigDocument::from_value(json!({ "taskbarLeftLayout": "grid" }));
        assert_eq!(bad.taskbar_left_layout(), "split");
        // An explicit old choice is preserved, never overwritten.
        let legacy = ConfigDocument::from_value(json!({ "taskbarLeftLayout": "stacked" }));
        assert_eq!(legacy.taskbar_left_layout(), "stacked");
        assert!(!legacy.taskbar_left_split());
        let split = ConfigDocument::from_value(json!({ "taskbarLeftLayout": "split" }));
        assert!(split.taskbar_left_split());
        let dir = temporary_config_dir("taskbar-layout");
        let path = dir.join("config.json");
        std::fs::write(&path, br#"{"futureOption":7}"#).unwrap();
        let mut document = ConfigDocument::load_from_path(path.clone());
        document.set_taskbar_left_layout("stacked");
        document.save().unwrap();
        let reloaded = ConfigDocument::load_from_path(path.clone());
        assert_eq!(reloaded.taskbar_left_layout(), "stacked");
        assert_eq!(reloaded.as_value()["taskbarLeftLayout"], json!("stacked"));
        assert_eq!(reloaded.as_value()["futureOption"], json!(7));
        document.set_taskbar_left_layout("nonsense");
        assert_eq!(document.taskbar_left_layout(), "split");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn v21026_zone_rows_badge_scale_defaults() {
        let fresh = ConfigDocument::from_value(json!({}));
        assert_eq!(fresh.taskbar_zone_rows(), 1);
        assert_eq!(fresh.taskbar_badge_scale(), "normal");
        assert_eq!(fresh.taskbar_badge_scale_percent(), 62);
        let mut document = fresh.clone();
        document.set_taskbar_zone_rows(2);
        document.set_taskbar_badge_scale("xlarge");
        assert_eq!(document.taskbar_zone_rows(), 2);
        assert_eq!(document.taskbar_badge_scale(), "xlarge");
        assert_eq!(document.taskbar_badge_scale_percent(), 92);
        // Unknown values fall back to the defaults.
        let bad = ConfigDocument::from_value(json!({
            "taskbarZoneRows": 9,
            "taskbarBadgeScale": "huge"
        }));
        assert_eq!(bad.taskbar_zone_rows(), 1);
        assert_eq!(bad.taskbar_badge_scale(), "normal");
        document.set_taskbar_zone_rows(1);
        document.set_taskbar_badge_scale("small");
        assert_eq!(document.taskbar_zone_rows(), 1);
        assert_eq!(document.taskbar_badge_scale_percent(), 46);
        assert_eq!(taskbar_badge_scale_percent("large"), 78);
        assert_eq!(TASKBAR_BADGE_SCALE_OPTIONS.len(), 4);
    }

    #[test]
    fn v21033_legacy_clock_overlay_fields_load_and_never_save_back() {
        let dir = temporary_config_dir("clock-overlay-legacy-fields");
        let path = dir.join("config.json");
        std::fs::write(
            &path,
            r#"{
                "futureOption": 7,
                "showTopBar": true,
                "clockFormat": "12h",
                "customClockOverlay": true,
                "clockOverlayFontSize": 14,
                "clockOverlayRow1": ["weekday", "time"],
                "clockOverlayRow2": ["date"],
                "nativeClockRect": [2445, 1040, 2542, 1072],
                "futureFenceField": { "keep": [1, "two"] }
            }"#,
        )
        .unwrap();
        let document = ConfigDocument::load_from_path(path.clone());
        assert!(document.load_issue().is_none(), "legacy config must load cleanly");
        for key in REMOVED_CLOCK_OVERLAY_FIELDS {
            assert!(
                document.as_value().get(key).is_none(),
                "legacy clock field {key} must be dropped on load"
            );
        }
        // Legitimate top-bar clock settings and unknown future fields survive.
        assert_eq!(document.clock_format(), "12h");
        assert_eq!(document.as_value()["futureOption"], json!(7));
        assert_eq!(
            document.as_value()["futureFenceField"],
            json!({ "keep": [1, "two"] })
        );
        document.save().unwrap();
        let saved: Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        for key in REMOVED_CLOCK_OVERLAY_FIELDS {
            assert!(
                saved.get(key).is_none(),
                "legacy clock field {key} must not be written back on save"
            );
        }
        assert_eq!(saved["futureOption"], json!(7));
        assert_eq!(saved["clockFormat"], json!("12h"));

        // Even a document created in memory with the old fields is filtered
        // out by save, and a missing-field config still loads as before.
        let mut memory = ConfigDocument::from_value(json!({
            "customClockOverlay": true,
            "clockOverlayFontSize": 12,
            "clockOverlayRow1": ["date"],
            "clockOverlayRow2": ["weekday", "time"],
            "nativeClockRect": [1, 2, 3, 4],
            "keepMe": 1
        }));
        let memory_path = dir.join("memory.json");
        memory = ConfigDocument {
            source: Some(memory_path.clone()),
            ..memory
        };
        memory.save().unwrap();
        let saved_memory: Value =
            serde_json::from_slice(&std::fs::read(&memory_path).unwrap()).unwrap();
        for key in REMOVED_CLOCK_OVERLAY_FIELDS {
            assert!(saved_memory.get(key).is_none(), "{key} saved back");
        }
        assert_eq!(saved_memory["keepMe"], json!(1));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn v21019_zone_short_label_prefers_custom_then_strips_prefix_and_takes_two() {
        assert_eq!(zone_short_label("", "2软件"), "软件");
        assert_eq!(zone_short_label("", "2. 文档"), "文档");
        assert_eq!(zone_short_label("", "3、工具"), "工具");
        assert_eq!(zone_short_label("", "4杂项"), "杂项");
        assert_eq!(zone_short_label("", "常用工具"), "常用");
        assert_eq!(zone_short_label("", "   "), "分区");
        assert_eq!(zone_short_label("  游戏  ", "文档"), "游戏");
        assert_eq!(zone_short_label("工具文档", "文档"), "工具");
        assert_eq!(zone_short_label("A", "文档"), "A");
        // Empty override → auto; stored value trimmed and capped to two chars.
        let mut document = ConfigDocument::from_value(json!({
            "fences": [
                {"block": 2, "sub": 1, "folderPath": "C:/2.1.软件", "title": "软件", "hidden": false},
                {"block": 3, "sub": 1, "folderPath": "C:/3.1.文档", "title": "文档", "shortTitle": "  资  "}
            ]
        }));
        assert_eq!(document.fence_short_title_for(2, 1), "");
        assert_eq!(document.fence_short_title_for(3, 1), "资");
        assert_eq!(
            zone_short_label_for_fence(&document.fence(2).unwrap()),
            "软件"
        );
        assert_eq!(
            zone_short_label_for_fence(&document.fence(3).unwrap()),
            "资"
        );
        document.set_fence_short_title(2, 1, " 常用 ");
        assert_eq!(document.fence_short_title_for(2, 1), "常用");
        assert_eq!(document.fence_short_title_for(2, 1).chars().count(), 2);
        assert_eq!(
            zone_short_label_for_fence(&document.fence(2).unwrap()),
            "常用"
        );
        document.set_fence_short_title(2, 1, "超长名称");
        assert_eq!(document.fence_short_title_for(2, 1), "超长");
        // Blank override clears the field again.
        document.set_fence_short_title(2, 1, "   ");
        assert_eq!(document.fence_short_title_for(2, 1), "");
        assert!(document.as_value()["fences"][0].get("shortTitle").is_none());
        // FenceInfo carries the stored short title.
        document.set_fence_short_title(2, 1, "工具");
        assert_eq!(document.fence(2).unwrap().short_title, "工具");
        // Updating unrelated fence fields preserves shortTitle.
        document.update_fence(
            2,
            1,
            "软件",
            std::path::Path::new("C:/2.1.软件"),
            true,
            false,
        );
        assert_eq!(document.fence_short_title_for(2, 1), "工具");
    }
    #[test]
    fn v21020_zone_short_label_strips_every_prefix_level_and_full_label_is_complete() {
        // v2.10.19 left the second level behind ("1.系统工具" → "1."); the
        // repeated strip now removes every digit/separator run.
        assert_eq!(zone_short_label("", "2.1.系统工具"), "系统");
        assert_eq!(zone_short_label("", "2. 系统"), "系统");
        assert_eq!(zone_short_label("", "3-文档"), "文档");
        assert_eq!(zone_short_label("", "4_常用工具"), "常用");
        assert_eq!(zone_short_label("", "2.1.2、常用工具"), "常用");
        assert_eq!(zone_short_label("", "１０．１．游戏"), "游戏");
        assert_eq!(zone_short_label("", "5—杂项"), "杂项");
        assert_eq!(zone_short_label("", "2...1...系统工具"), "系统");
        // Custom short name still wins over every auto rule.
        assert_eq!(zone_short_label("工具", "2.1.系统工具"), "工具");
        // Full label: numbering stripped, the whole title kept (never cut to 2).
        assert_eq!(zone_full_label("2.1.系统工具"), "系统工具");
        assert_eq!(zone_full_label("4_常用工具"), "常用工具");
        assert_eq!(zone_full_label("文档资料"), "文档资料");
        assert_eq!(zone_full_label("   "), "分区");
        assert_eq!(zone_full_label("2.1.3"), "2.1.3");
    }

    #[test]
    fn v21020_zone_name_mode_and_taskbar_font_size_defaults_and_round_trip() {
        let fresh = ConfigDocument::from_value(json!({}));
        assert_eq!(fresh.taskbar_zone_name_mode(), "full");
        assert_eq!(fresh.taskbar_font_size(), 0);
        assert_eq!(TASKBAR_ZONE_NAME_OPTIONS.len(), 2);
        assert_eq!(TASKBAR_ZONE_NAME_OPTIONS[0].0, "full");
        assert_eq!(TASKBAR_ZONE_NAME_OPTIONS[1].0, "short");
        assert!(TASKBAR_FONT_SIZE_OPTIONS
            .iter()
            .any(|(value, _)| *value == 0));
        let bad = ConfigDocument::from_value(json!({
            "taskbarZoneNameMode": "wat",
            "taskbarFontSize": -5
        }));
        assert_eq!(bad.taskbar_zone_name_mode(), "full");
        assert_eq!(bad.taskbar_font_size(), 0);
        let dir = temporary_config_dir("taskbar-name-mode");
        let path = dir.join("config.json");
        std::fs::write(&path, br#"{"futureOption":7}"#).unwrap();
        let mut document = ConfigDocument::load_from_path(path.clone());
        document.set_taskbar_zone_name_mode("short");
        document.set_taskbar_font_size(20);
        document.save().unwrap();
        let reloaded = ConfigDocument::load_from_path(path.clone());
        assert_eq!(reloaded.taskbar_zone_name_mode(), "short");
        assert_eq!(reloaded.taskbar_font_size(), 20);
        assert_eq!(reloaded.as_value()["taskbarZoneNameMode"], json!("short"));
        assert_eq!(reloaded.as_value()["taskbarFontSize"], json!(20));
        assert_eq!(reloaded.as_value()["futureOption"], json!(7));
        // Clamping & normalization.
        document.set_taskbar_font_size(999);
        assert_eq!(document.taskbar_font_size(), TASKBAR_FONT_MAX);
        document.set_taskbar_font_size(1);
        assert_eq!(document.taskbar_font_size(), TASKBAR_FONT_MIN);
        document.set_taskbar_font_size(0);
        assert_eq!(document.taskbar_font_size(), 0);
        document.set_taskbar_zone_name_mode("nonsense");
        assert_eq!(document.taskbar_zone_name_mode(), "full");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn v21020_split_rows_defaults_normalize_and_stay_in_sync_with_switches() {
        let fresh = ConfigDocument::from_value(json!({}));
        assert_eq!(fresh.taskbar_split_row1(), vec!["cpu", "gpu", "gpuTemp"]);
        assert_eq!(
            fresh.taskbar_split_row2(),
            vec!["mem", "disk", "netUp", "netDown"]
        );
        // Legacy `net` expands to both directions; unknown keys dropped.
        let legacy_rows = ConfigDocument::from_value(json!({
            "taskbarSplitRow1": ["cpu", "gpu"],
            "taskbarSplitRow2": ["mem", "net"]
        }));
        assert_eq!(legacy_rows.taskbar_split_row1(), vec!["cpu", "gpu"]);
        assert_eq!(
            legacy_rows.taskbar_split_row2(),
            vec!["mem", "netUp", "netDown"]
        );
        assert!(!fresh.taskbar_split_rows_explicit());
        // Hand-edited lists drop unknown keys and duplicates.
        let messy = ConfigDocument::from_value(json!({
            "taskbarSplitRow1": ["gpu", "cpu", "gpu", "nope", "time"],
            "taskbarSplitRow2": ["mem", "mem", "x", 7]
        }));
        assert_eq!(messy.taskbar_split_row1(), vec!["gpu", "cpu", "time"]);
        assert_eq!(messy.taskbar_split_row2(), vec!["mem"]);
        assert!(messy.taskbar_split_rows_explicit());
        // Every supported key can be placed into either row; placing turns the
        // master switch on, moving removes it from the other row, unchecking
        // turns the switch off (except version, which falls back to standalone).
        for key in TASKBAR_SPLIT_ITEM_KEYS {
            let mut document = ConfigDocument::from_value(json!({}));
            document.set_taskbar_split_row_item(1, key, true);
            assert!(document.taskbar_left_item(key), "row1 {key} enables switch");
            assert!(document.taskbar_split_row1().iter().any(|k| k == key));
            assert!(!document.taskbar_split_row2().iter().any(|k| k == key));
            document.set_taskbar_split_row_item(2, key, true);
            assert!(document.taskbar_split_row2().iter().any(|k| k == key));
            assert!(!document.taskbar_split_row1().iter().any(|k| k == key));
            document.set_taskbar_split_row_item(2, key, false);
            assert!(!document.taskbar_split_row2().iter().any(|k| k == key));
            assert!(!document.taskbar_split_row1().iter().any(|k| k == key));
            if key == "version" {
                assert!(
                    document.taskbar_left_item(key),
                    "version stays standalone on"
                );
            } else {
                assert!(
                    !document.taskbar_left_item(key),
                    "uncheck {key} disables switch"
                );
            }
        }
        // Toggling the master switches keeps row ownership in sync.
        let mut document = ConfigDocument::from_value(json!({}));
        document.set_taskbar_left_item("time", true);
        assert!(document.taskbar_split_row2().iter().any(|k| k == "time"));
        assert!(document.taskbar_split_row1().iter().any(|k| k == "cpu"));
        document.set_taskbar_left_item("cpu", false);
        assert!(!document.taskbar_split_row1().iter().any(|k| k == "cpu"));
        assert!(!document.taskbar_split_row2().iter().any(|k| k == "cpu"));
        document.set_taskbar_left_item("cpu", true);
        assert!(document.taskbar_split_row1().iter().any(|k| k == "cpu"));
        assert!(!document.taskbar_split_row2().iter().any(|k| k == "cpu"));
        // Row 1 wins when a caller lists the same key in both rows.
        document.set_taskbar_split_rows(
            &["cpu".to_owned(), "time".to_owned()],
            &["time".to_owned(), "mem".to_owned()],
        );
        assert_eq!(document.taskbar_split_row1(), vec!["cpu", "time"]);
        assert_eq!(document.taskbar_split_row2(), vec!["mem"]);
        // v2.10.24: version switch off hides it but keeps its lane membership,
        // so toggling it back on restores the same row automatically.
        document.set_taskbar_split_row_item(1, "version", true);
        document.set_taskbar_left_item("version", false);
        assert!(!document.taskbar_left_item("version"));
        assert!(document.taskbar_split_row1().iter().any(|k| k == "version"));
        document.set_taskbar_left_item("version", true);
        assert!(document.taskbar_left_item("version"));
        assert!(document.taskbar_split_row1().iter().any(|k| k == "version"));
        assert_eq!(document.taskbar_version_lane(), 1);
        // Round-trip.
        let dir = temporary_config_dir("taskbar-split-rows");
        let path = dir.join("config.json");
        std::fs::write(&path, br#"{"futureOption":7}"#).unwrap();
        let mut saved = ConfigDocument::load_from_path(path.clone());
        saved.set_taskbar_split_row_item(1, "time", true);
        saved.set_taskbar_split_row_item(2, "gpu", true);
        saved.save().unwrap();
        let reloaded = ConfigDocument::load_from_path(path.clone());
        assert_eq!(
            reloaded.taskbar_split_row1(),
            vec!["cpu", "gpuTemp", "time"]
        );
        assert_eq!(
            reloaded.taskbar_split_row2(),
            vec!["mem", "disk", "netUp", "netDown", "gpu"]
        );
        assert!(reloaded.taskbar_left_item("time"));
        assert_eq!(reloaded.as_value()["futureOption"], json!(7));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn v21021_version_pos_row_fonts_defaults_clamp_and_round_trip() {
        let fresh = ConfigDocument::from_value(json!({}));
        assert_eq!(fresh.taskbar_version_pos(), "left");
        assert_eq!(fresh.taskbar_row1_font_size(), 0);
        assert_eq!(fresh.taskbar_row2_font_size(), 0);
        assert_eq!(TASKBAR_VERSION_POS_OPTIONS.len(), 2);
        assert_eq!(TASKBAR_ROW_FONT_OPTIONS.len(), 6);
        assert_eq!(TASKBAR_ROW_FONT_OPTIONS[0].0, 0);
        let bad = ConfigDocument::from_value(json!({
            "taskbarVersionPos": "wat",
            "taskbarRow1FontSize": -3,
            "taskbarRow2FontSize": 999
        }));
        assert_eq!(bad.taskbar_version_pos(), "left");
        assert_eq!(bad.taskbar_row1_font_size(), 0);
        assert_eq!(bad.taskbar_row2_font_size(), TASKBAR_ROW_FONT_MAX);
        // Switching to inline puts version in row 1 so it is immediately shown.
        let mut inline = ConfigDocument::from_value(json!({}));
        inline.set_taskbar_version_pos("inline");
        assert_eq!(inline.taskbar_version_pos(), "inline");
        assert!(inline.taskbar_split_row1().iter().any(|k| k == "version"));
        assert_eq!(inline.as_value()["taskbarVersionPos"], json!("inline"));
        inline.set_taskbar_version_pos("left");
        assert_eq!(inline.taskbar_version_pos(), "left");
        // Clamping row font sizes to 10..=28 DIP.
        let mut document = ConfigDocument::from_value(json!({}));
        document.set_taskbar_row1_font_size(14);
        document.set_taskbar_row2_font_size(22);
        assert_eq!(document.taskbar_row1_font_size(), 14);
        assert_eq!(document.taskbar_row2_font_size(), 22);
        document.set_taskbar_row1_font_size(999);
        assert_eq!(document.taskbar_row1_font_size(), TASKBAR_ROW_FONT_MAX);
        document.set_taskbar_row1_font_size(1);
        assert_eq!(document.taskbar_row1_font_size(), TASKBAR_ROW_FONT_MIN);
        document.set_taskbar_row2_font_size(0);
        assert_eq!(document.taskbar_row2_font_size(), 0);
        // Round trip through disk.
        let dir = temporary_config_dir("taskbar-row-fonts");
        let path = dir.join("config.json");
        std::fs::write(&path, br#"{"futureOption":7}"#).unwrap();
        let mut saved = ConfigDocument::load_from_path(path.clone());
        saved.set_taskbar_version_pos("inline");
        saved.set_taskbar_row1_font_size(16);
        saved.set_taskbar_row2_font_size(20);
        saved.save().unwrap();
        let reloaded = ConfigDocument::load_from_path(path.clone());
        assert_eq!(reloaded.taskbar_version_pos(), "inline");
        assert_eq!(reloaded.taskbar_row1_font_size(), 16);
        assert_eq!(reloaded.taskbar_row2_font_size(), 20);
        assert_eq!(reloaded.as_value()["futureOption"], json!(7));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn v21022_taskbar_item_order_defaults_normalizes_and_moves() {
        let fresh = ConfigDocument::from_value(json!({}));
        assert_eq!(
            fresh.taskbar_item_order(),
            vec![
                "version", "cpu", "cpuTemp", "gpu", "gpuTemp", "mem", "disk", "netUp", "netDown",
                "time"
            ]
        );
        // Old/messy config: unknown dropped, duplicates removed, missing keys
        // appended in default order (always a complete permutation).
        let messy = ConfigDocument::from_value(json!({
            "taskbarItemOrder": ["time", "disk", "nope", "disk", 7, "cpu"]
        }));
        assert_eq!(
            messy.taskbar_item_order(),
            vec![
                "time", "disk", "cpu", "version", "cpuTemp", "gpu", "gpuTemp", "mem", "netUp",
                "netDown"
            ]
        );
        let dir = temporary_config_dir("taskbar-order");
        let path = dir.join("config.json");
        std::fs::write(&path, br#"{"futureOption":7}"#).unwrap();
        // Move up / down persist and clamp at the ends.
        let mut document = ConfigDocument::load_from_path(path.clone());
        assert!(document.move_taskbar_item("disk", true));
        assert_eq!(
            document.taskbar_item_order(),
            vec![
                "version", "cpu", "cpuTemp", "gpu", "gpuTemp", "disk", "mem", "netUp", "netDown",
                "time"
            ]
        );
        assert!(document.move_taskbar_item("disk", true));
        assert!(!document.move_taskbar_item("version", true));
        assert!(!document.move_taskbar_item("time", false));
        assert!(!document.move_taskbar_item("nope", true));
        assert_eq!(
            document.taskbar_item_order()[4..7].to_vec(),
            vec!["disk", "gpuTemp", "mem"]
        );
        document.save().unwrap();
        let reloaded = ConfigDocument::load_from_path(path);
        assert_eq!(reloaded.taskbar_item_order(), document.taskbar_item_order());
        assert_eq!(reloaded.as_value()["futureOption"], json!(7));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn v21023_pill_order_move_and_lane_reorder_helpers() {
        let fresh = ConfigDocument::from_value(json!({}));
        assert_eq!(
            fresh.taskbar_pill_order(),
            vec!["version", "cpu", "gpu", "mem", "disk", "netUp", "netDown", "time"]
        );
        // Deriving pills from an arbitrary full order keeps only main items.
        let order: Vec<String> = [
            "time", "netDown", "cpuTemp", "disk", "gpu", "mem", "cpu", "version",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        let pills = taskbar_pill_order_of(&order);
        assert_eq!(
            pills,
            vec!["time", "netDown", "disk", "gpu", "mem", "cpu", "version", "netUp"]
        );
        // Expanding puts every standalone temperature key directly after its device pill.
        let expanded = taskbar_order_from_pill_order(&pills);
        assert_eq!(expanded.len(), 10);
        assert_eq!(&expanded[3..6], &["gpu", "gpuTemp", "mem"]);
        assert_eq!(taskbar_pill_order_of(&expanded), pills);
        // move_pill_item clamps out-of-range targets and ignores unknown keys.
        let moved = move_pill_item(&pills, "version", 0);
        assert_eq!(moved[0], "version");
        assert_eq!(moved.len(), 8);
        let moved = move_pill_item(&pills, "version", 99);
        assert_eq!(moved[7], "version");
        assert_eq!(move_pill_item(&pills, "nope", 0), pills);
        // Round trip through ConfigDocument: set → read → save → reload.
        let dir = temporary_config_dir("taskbar-pill-order");
        let path = dir.join("config.json");
        std::fs::write(&path, br#"{"futureOption":7}"#).unwrap();
        let mut document = ConfigDocument::load_from_path(path.clone());
        document.set_taskbar_pill_order(&moved);
        assert_eq!(document.taskbar_pill_order(), moved);
        assert_eq!(document.as_value()["taskbarItemOrder"][7], json!("cpuTemp"));
        document.save().unwrap();
        let reloaded = ConfigDocument::load_from_path(path);
        assert_eq!(reloaded.taskbar_pill_order(), moved);
        assert_eq!(reloaded.as_value()["futureOption"], json!(7));
        let _ = std::fs::remove_dir_all(dir);
        // Lane reorder keeps the other lane's relative order untouched.
        let base = ConfigDocument::from_value(json!({}));
        let global = base.taskbar_item_order();
        let lane1 = vec!["cpu".to_owned(), "gpu".to_owned()];
        let lane2 = vec!["mem".to_owned(), "disk".to_owned(), "netUp".to_owned()];
        let moved = reorder_pill_in_lane(&global, &lane1, "cpu", 1);
        let now1: Vec<&String> = moved.iter().filter(|k| lane1.contains(k)).collect();
        let now2: Vec<&String> = moved.iter().filter(|k| lane2.contains(k)).collect();
        assert_eq!(now1, vec!["gpu", "cpu"]);
        assert_eq!(now2, vec!["mem", "disk", "netUp"]);
        // Moving a pill into the start of lane 2 places it before mem.
        let moved = reorder_pill_in_lane(&global, &lane2, "gpu", 0);
        let now2: Vec<&String> = moved
            .iter()
            .filter(|k| {
                k.as_str() == "mem"
                    || k.as_str() == "disk"
                    || k.as_str() == "netUp"
                    || k.as_str() == "gpu"
            })
            .collect();
        assert_eq!(now2, vec!["gpu", "mem", "disk", "netUp"]);
        // Toggle helpers flip switches and restore inline version to row 1.
        let mut toggled = ConfigDocument::from_value(json!({}));
        assert!(toggled.taskbar_left_item("time") == false);
        assert!(toggled.toggle_taskbar_pill("time"));
        assert!(toggled.taskbar_left_item("time"));
        assert!(toggled.taskbar_split_row2().iter().any(|k| k == "time"));
        assert!(!toggled.toggle_taskbar_pill("time"));
        toggled.set_taskbar_version_pos("inline");
        assert!(!toggled.toggle_taskbar_pill("version"));
        assert!(!toggled.taskbar_left_item("version"));
        assert!(toggled.toggle_taskbar_pill("version"));
        assert!(toggled.taskbar_left_item("version"));
        assert!(toggled.taskbar_split_row1().iter().any(|k| k == "version"));
        assert!(!toggled.toggle_taskbar_pill("nope"));
    }

    #[test]
    fn v21024_version_lane_three_states_and_taskbar_time_format() {
        use super::TASKBAR_TIME_FORMAT_OPTIONS;
        let fresh = ConfigDocument::from_value(json!({}));
        assert_eq!(fresh.taskbar_version_lane(), 0, "default 独立左侧");
        assert_eq!(fresh.taskbar_time_format(), "24h");
        assert!(!fresh.taskbar_time_twelve_hour());
        assert!(!fresh.taskbar_time_shows_seconds());
        // Time format falls back to the top-bar clock settings when unset.
        let top12s = ConfigDocument::from_value(json!({
            "clockFormat": "12h",
            "showSeconds": true
        }));
        assert_eq!(top12s.taskbar_time_format(), "12h_s");
        assert!(top12s.taskbar_time_twelve_hour());
        assert!(top12s.taskbar_time_shows_seconds());
        // Explicit value wins and round-trips; unknown falls back to 24h.
        let mut doc = ConfigDocument::from_value(json!({}));
        doc.set_taskbar_time_format("12h_s");
        assert_eq!(doc.taskbar_time_format(), "12h_s");
        assert_eq!(doc.as_value()["taskbarTimeFormat"], json!("12h_s"));
        doc.set_taskbar_time_format("nope");
        assert_eq!(doc.taskbar_time_format(), "24h");
        assert_eq!(TASKBAR_TIME_FORMAT_OPTIONS.len(), 4);
        // Version pill lanes: 独立(0) → 上行(1) → 下行(2) → 独立(0).
        let mut lane = ConfigDocument::from_value(json!({}));
        lane.set_taskbar_version_lane(1);
        assert_eq!(lane.taskbar_version_lane(), 1);
        assert_eq!(lane.taskbar_version_pos(), "inline");
        assert!(lane.taskbar_split_row1().iter().any(|k| k == "version"));
        lane.set_taskbar_version_lane(2);
        assert_eq!(lane.taskbar_version_lane(), 2);
        assert_eq!(lane.taskbar_version_pos(), "inline");
        assert!(lane.taskbar_split_row2().iter().any(|k| k == "version"));
        assert!(!lane.taskbar_split_row1().iter().any(|k| k == "version"));
        lane.set_taskbar_version_lane(0);
        assert_eq!(lane.taskbar_version_lane(), 0);
        assert_eq!(lane.taskbar_version_pos(), "left");
        assert!(!lane.taskbar_split_row1().iter().any(|k| k == "version"));
        assert!(!lane.taskbar_split_row2().iter().any(|k| k == "version"));
        assert!(lane.taskbar_left_item("version"));
    }

    #[test]
    fn v21023_three_segment_font_sizes_default_fallback_and_round_trip() {
        let fresh = ConfigDocument::from_value(json!({}));
        assert_eq!(fresh.taskbar_version_font_size(), 0);
        assert_eq!(fresh.taskbar_monitor_font_size(), 0);
        assert_eq!(fresh.taskbar_zone_font_size(), 0);
        assert_eq!(TASKBAR_SEGMENT_FONT_OPTIONS[0].0, 0);
        assert_eq!(TASKBAR_SEGMENT_FONT_OPTIONS.len(), 7);
        // Legacy main size feeds all three segments when the new keys are absent.
        let legacy_main = ConfigDocument::from_value(json!({ "taskbarFontSize": 16 }));
        assert_eq!(legacy_main.taskbar_version_font_size(), 16);
        assert_eq!(legacy_main.taskbar_monitor_font_size(), 16);
        assert_eq!(legacy_main.taskbar_zone_font_size(), 16);
        // Legacy row fonts: row1 → version/zone, row2 → monitor.
        let legacy_rows = ConfigDocument::from_value(json!({
            "taskbarRow1FontSize": 12,
            "taskbarRow2FontSize": 22
        }));
        assert_eq!(legacy_rows.taskbar_version_font_size(), 12);
        assert_eq!(legacy_rows.taskbar_monitor_font_size(), 22);
        assert_eq!(legacy_rows.taskbar_zone_font_size(), 12);
        // New keys win over the legacy fallbacks; 0 = auto; clamp 10..=30.
        let mut document = ConfigDocument::from_value(json!({
            "taskbarFontSize": 16,
            "taskbarVersionFontSize": 18,
            "taskbarMonitorFontSize": 14,
            "taskbarZoneFontSize": 999
        }));
        assert_eq!(document.taskbar_version_font_size(), 18);
        assert_eq!(document.taskbar_monitor_font_size(), 14);
        assert_eq!(document.taskbar_zone_font_size(), TASKBAR_SEGMENT_FONT_MAX);
        document.set_taskbar_version_font_size(0);
        assert_eq!(document.taskbar_version_font_size(), 16);
        document.set_taskbar_monitor_font_size(1);
        assert_eq!(
            document.taskbar_monitor_font_size(),
            TASKBAR_SEGMENT_FONT_MIN
        );
        document.set_taskbar_zone_font_size(26);
        assert_eq!(document.taskbar_zone_font_size(), 26);
        let dir = temporary_config_dir("taskbar-segment-fonts");
        let path = dir.join("config.json");
        std::fs::write(&path, br#"{"futureOption":7}"#).unwrap();
        let mut saved = ConfigDocument::load_from_path(path.clone());
        saved.set_taskbar_version_font_size(12);
        saved.set_taskbar_monitor_font_size(18);
        saved.set_taskbar_zone_font_size(22);
        saved.save().unwrap();
        let reloaded = ConfigDocument::load_from_path(path);
        assert_eq!(reloaded.taskbar_version_font_size(), 12);
        assert_eq!(reloaded.taskbar_monitor_font_size(), 18);
        assert_eq!(reloaded.taskbar_zone_font_size(), 22);
        assert_eq!(reloaded.as_value()["futureOption"], json!(7));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn v21022_monitor_label_style_unifies_topbar_and_taskbar_labels() {
        use crate::monitor::bar::{LabelLang, LabelLangs};
        let fresh = ConfigDocument::from_value(json!({}));
        assert_eq!(fresh.monitor_label_style(), "en");
        let mut document = ConfigDocument::from_value(json!({}));
        document.set_monitor_label_style("short");
        assert_eq!(document.monitor_label_style(), "short");
        assert_eq!(document.as_value()["monitorLabelStyle"], json!("short"));
        document.set_monitor_label_style("中文");
        assert_eq!(document.monitor_label_style(), "en");
        document.set_monitor_label_style("zh");
        assert_eq!(
            document.monitor_label_langs(),
            LabelLangs::uniform(LabelLang::Zh)
        );
        document.set_monitor_label_style("short");
        assert_eq!(
            document.monitor_label_langs(),
            LabelLangs::uniform(LabelLang::Short)
        );
        // Every per-item query follows the unified style.
        for item in ["cpu", "mem", "disk", "gpu"] {
            assert_eq!(document.monitor_item_label_lang(item), "short");
        }
        // Legacy configs without monitorLabelStyle keep their per-item languages.
        let legacy = ConfigDocument::from_value(json!({
            "monitorLabelLang": "zh",
            "gpuLabel": "en"
        }));
        assert_eq!(legacy.monitor_label_langs().gpu, LabelLang::En);
        assert_eq!(legacy.monitor_label_langs().mem, LabelLang::Zh);
        // A unified style overrides legacy keys, and survives save + reload.
        let dir = temporary_config_dir("label-style");
        let path = dir.join("config.json");
        std::fs::write(&path, br#"{"monitorLabelLang":"zh","gpuLabel":"en"}"#).unwrap();
        let mut saved = ConfigDocument::load_from_path(path.clone());
        saved.set_monitor_label_style("short");
        saved.save().unwrap();
        let reloaded = ConfigDocument::load_from_path(path);
        assert_eq!(reloaded.monitor_label_style(), "short");
        assert_eq!(
            reloaded.monitor_label_langs(),
            LabelLangs::uniform(LabelLang::Short)
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn v21022_fence_custom_folder_flag_round_trips() {
        let mut document = ConfigDocument::from_value(json!({
            "fences": [{
                "block": 2, "sub": 1, "title": "测试",
                "folderPath": "C:/Root/2.1.测试", "hidden": false, "locked": false
            }]
        }));
        assert!(!document.fence_custom_folder(2, 1));
        document.set_fence_custom_folder(2, 1, true);
        assert!(document.fence_custom_folder(2, 1));
        assert_eq!(
            document.as_value()["fences"][0]["customFolder"],
            json!(true)
        );
        document.set_fence_custom_folder(2, 1, false);
        assert!(!document.fence_custom_folder(2, 1));
        assert!(document.as_value()["fences"][0]
            .get("customFolder")
            .is_none());
    }
}
