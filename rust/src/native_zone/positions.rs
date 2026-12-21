//! Persistent icon positions for native Shell folder zones (v2.10.0).
//!
//! Pure logic only — JSON format, folder-key normalization, corrupt-file
//! recovery, restore classification and log formatting — so the host unit
//! tests exercise the same code the Windows host runs. `shell_host.rs` feeds it PIDL
//! display names (SHGDN_FORPARSING | SHGDN_INFOLDER) and
//! `IFolderView2::GetItemPosition` coordinates.
//!
//! File format (`%APPDATA%\LaiDeskLa\native-zone-positions.json`):
//!
//! ```json
//! {
//!   "version": 1,
//!   "saved_at": 1797645600,
//!   "folders": {
//!     "c:\\proto-zone": {
//!       "display_path": "C:\\proto-zone",
//!       "saved_at": 1797645600,
//!       "icon_size": 48,
//!       "view_mode": 1,
//!       "items": {
//!         "ChatGPT.lnk": { "x": 12, "y": 34 }
//!       }
//!     }
//!   }
//! }
//! ```
//!
//! Folder keys are normalized (extended-length prefix stripped, `/` folded to
//! `\`, repeated separators collapsed, trailing separator removed except for a
//! drive root, lower-cased) so `C:\Proto-Zone\`, `c:/proto-zone` and
//! `\\?\C:\proto-zone` all address the same folder entry.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const POSITIONS_FILE_VERSION: u32 = 1;
pub const DEFAULT_POSITIONS_FILE: &str = "native-zone-positions.json";
/// Maximum |dx| and |dy| in pixels that still counts as `ok` after restore.
pub const RESTORE_TOLERANCE_PX: i32 = 2;
/// Absolute coordinate threshold above which a saved point cannot be a real
/// client-area pixel position (0x3fff_ffff ≈ 1.07 billion pixels).
pub const SENTINEL_ABS_THRESHOLD: u32 = 0x3fff_ffff;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SavedPoint {
    pub x: i32,
    pub y: i32,
}

impl SavedPoint {
    pub fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
}

/// Returns true when `(x, y)` is an "unlaid-out item" sentinel coordinate
/// rather than a real position in the shell view's client area.
///
/// `IFolderView2::GetItemPosition` reports `(2147483647, 2147483647)`
/// (`i32::MAX` / `INT_MAX`) for items the shell has not laid out yet — the
/// proto.3 acceptance run saw this for 4 of 15 items (Ollama/OpenBot/AppB/
/// WorkBuddy). Other shells or edge cases use `i32::MIN` or similarly huge
/// negative/large placeholders, so any coordinate on either axis that is
/// exactly `i32::MAX`/`i32::MIN`, or whose magnitude reaches
/// [`SENTINEL_ABS_THRESHOLD`], is treated as a sentinel.
///
/// Why this cannot hit real multi-monitor coordinates: a view client-area
/// position is bounded by the desktop size. Even extreme multi-monitor layouts
/// span roughly `-3840..=32768` px, whose `unsigned_abs` (≤ 32768) is tens of
/// thousands of times below `0x3fff_ffff` (~1.07e9 px). `i32::unsigned_abs`
/// maps `i32::MIN` to `0x8000_0000` without overflow, so `INT_MIN` is covered
/// by the threshold as well as by the explicit equality check.
pub fn is_sentinel_coord(x: i32, y: i32) -> bool {
    x == i32::MAX
        || y == i32::MAX
        || x == i32::MIN
        || y == i32::MIN
        || x.unsigned_abs() >= SENTINEL_ABS_THRESHOLD
        || y.unsigned_abs() >= SENTINEL_ABS_THRESHOLD
}

/// For every item skipped during save because its live position was a
/// sentinel, carries over its previously saved *valid* coordinate (if any) so
/// a temporarily un-laid-out item does not lose its stored position. Returns
/// the number of entries carried over.
pub fn carry_previous_positions(
    previous_items: &BTreeMap<String, SavedPoint>,
    skipped_names: &[String],
    items: &mut BTreeMap<String, SavedPoint>,
) -> u32 {
    let mut kept = 0u32;
    for name in skipped_names {
        if items.contains_key(name) {
            continue;
        }
        if let Some(previous) = previous_items.get(name) {
            if !is_sentinel_coord(previous.x, previous.y) {
                items.insert(name.clone(), *previous);
                kept = kept.saturating_add(1);
            }
        }
    }
    kept
}

/// Removes every item whose coordinate is a sentinel from all folders.
/// Returns how many entries were dropped. Used before writing the JSON so a
/// file polluted by proto.3 always comes out clean.
pub fn strip_sentinel_items(folders: &mut BTreeMap<String, FolderPositions>) -> u32 {
    let mut removed = 0u32;
    for folder in folders.values_mut() {
        let before = folder.items.len();
        folder
            .items
            .retain(|_, point| !is_sentinel_coord(point.x, point.y));
        removed = removed.saturating_add((before - folder.items.len()) as u32);
    }
    removed
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FolderPositions {
    pub display_path: Option<String>,
    pub saved_at: Option<u64>,
    pub icon_size: Option<i32>,
    pub view_mode: Option<u32>,
    pub items: BTreeMap<String, SavedPoint>,
}

/// Outcome of reading the positions JSON. `CorruptBackedUp` means the file was
/// unparsable and has been renamed to a `.corrupt-<nanos>.bak` sibling so the
/// next save starts clean; the app continues with an empty map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadStatus {
    Loaded,
    Missing,
    CorruptBackedUp { backup: String, error: String },
    CorruptSkipped { error: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedPositions {
    pub folders: BTreeMap<String, FolderPositions>,
    pub status: LoadStatus,
}

pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn unix_now_nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

fn is_drive_root(path: &str) -> bool {
    let chars: Vec<char> = path.chars().collect();
    chars.len() == 3 && chars[0].is_ascii_alphabetic() && chars[1] == ':' && chars[2] == '\\'
}

/// Normalizes a folder path into the JSON key described in the module docs.
pub fn normalize_folder_key(raw: &str) -> String {
    let mut path = raw.trim().to_owned();
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        path = format!(r"\\{rest}");
    } else if let Some(rest) = path.strip_prefix(r"\\?\") {
        path = rest.to_owned();
    }
    path = path.replace('/', r"\");
    let unc = path.starts_with(r"\\") && !path.starts_with(r"\\\");
    let body = if unc { &path[2..] } else { path.as_str() };
    let mut collapsed = String::new();
    let mut prev_sep = false;
    for ch in body.chars() {
        if ch == '\\' {
            if !prev_sep {
                collapsed.push(ch);
            }
            prev_sep = true;
        } else {
            collapsed.push(ch);
            prev_sep = false;
        }
    }
    let mut normalized = if unc {
        format!(r"\\{collapsed}")
    } else {
        collapsed
    };
    while normalized.ends_with('\\') && !is_drive_root(&normalized) {
        normalized.pop();
    }
    normalized.to_lowercase()
}

fn parse_items(value: &serde_json::Value) -> BTreeMap<String, SavedPoint> {
    let mut items = BTreeMap::new();
    let Some(map) = value.as_object() else {
        return items;
    };
    for (name, point) in map {
        let Some(obj) = point.as_object() else {
            continue;
        };
        let (Some(x), Some(y)) = (
            obj.get("x").and_then(|v| v.as_i64()),
            obj.get("y").and_then(|v| v.as_i64()),
        ) else {
            continue;
        };
        let (Ok(x), Ok(y)) = (i32::try_from(x), i32::try_from(y)) else {
            continue;
        };
        if name.is_empty() {
            continue;
        }
        items.insert(name.clone(), SavedPoint { x, y });
    }
    items
}

/// Parses the JSON text. Returns `Err` when the document as a whole is not
/// usable (invalid JSON, wrong root type, unsupported newer version); single
/// malformed item entries are skipped silently so one bad line cannot lose the
/// rest of the saved layout.
pub fn parse_positions(text: &str) -> Result<BTreeMap<String, FolderPositions>, String> {
    let root: serde_json::Value =
        serde_json::from_str(text).map_err(|error| format!("invalid JSON: {error}"))?;
    let Some(obj) = root.as_object() else {
        return Err("root is not a JSON object".to_owned());
    };
    if let Some(version) = obj.get("version").and_then(|v| v.as_u64()) {
        if version > u64::from(POSITIONS_FILE_VERSION) {
            return Err(format!("unsupported positions file version {version}"));
        }
    }
    let folders = match obj.get("folders") {
        Some(serde_json::Value::Object(map)) => map,
        Some(_) => return Err("'folders' is not an object".to_owned()),
        None => return Ok(BTreeMap::new()),
    };
    let mut out = BTreeMap::new();
    for (key, value) in folders {
        let Some(folder_obj) = value.as_object() else {
            continue;
        };
        let mut folder = FolderPositions::default();
        if let Some(display) = folder_obj.get("display_path").and_then(|v| v.as_str()) {
            folder.display_path = Some(display.to_owned());
        }
        if let Some(saved_at) = folder_obj.get("saved_at").and_then(|v| v.as_u64()) {
            folder.saved_at = Some(saved_at);
        }
        if let Some(size) = folder_obj.get("icon_size").and_then(|v| v.as_i64()) {
            folder.icon_size = i32::try_from(size).ok();
        }
        if let Some(mode) = folder_obj.get("view_mode").and_then(|v| v.as_u64()) {
            folder.view_mode = u32::try_from(mode).ok();
        }
        if let Some(items) = folder_obj.get("items") {
            folder.items = parse_items(items);
        }
        let normalized = normalize_folder_key(key);
        if normalized.is_empty() {
            continue;
        }
        out.insert(normalized, folder);
    }
    Ok(out)
}

pub fn to_json_value(
    folders: &BTreeMap<String, FolderPositions>,
    saved_at: u64,
) -> serde_json::Value {
    let mut folders_obj = serde_json::Map::new();
    for (key, folder) in folders {
        let mut items_obj = serde_json::Map::new();
        for (name, point) in &folder.items {
            // Defense in depth: never write sentinel coordinates to disk.
            if is_sentinel_coord(point.x, point.y) {
                continue;
            }
            items_obj.insert(
                name.clone(),
                serde_json::json!({ "x": point.x, "y": point.y }),
            );
        }
        let mut folder_obj = serde_json::Map::new();
        if let Some(display) = &folder.display_path {
            folder_obj.insert("display_path".into(), display.clone().into());
        }
        if let Some(saved_at) = folder.saved_at {
            folder_obj.insert("saved_at".into(), saved_at.into());
        }
        if let Some(icon_size) = folder.icon_size {
            folder_obj.insert("icon_size".into(), icon_size.into());
        }
        if let Some(view_mode) = folder.view_mode {
            folder_obj.insert("view_mode".into(), view_mode.into());
        }
        folder_obj.insert("items".into(), serde_json::Value::Object(items_obj));
        folders_obj.insert(key.clone(), serde_json::Value::Object(folder_obj));
    }
    serde_json::json!({
        "version": POSITIONS_FILE_VERSION,
        "saved_at": saved_at,
        "folders": folders_obj,
    })
}

fn backup_corrupt_file(path: &Path) -> Option<PathBuf> {
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| DEFAULT_POSITIONS_FILE.to_owned());
    let backup = path.with_file_name(format!("{file_name}.corrupt-{}.bak", unix_now_nanos()));
    fs::rename(path, &backup).ok().map(|_| backup)
}

/// Loads the positions file. A missing file is not an error; a corrupt one is
/// backed up (renamed) and reported through `LoadStatus`, never panicking.
pub fn load_positions_file(path: &Path) -> LoadedPositions {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return LoadedPositions {
                folders: BTreeMap::new(),
                status: LoadStatus::Missing,
            };
        }
        Err(error) => {
            return LoadedPositions {
                folders: BTreeMap::new(),
                status: LoadStatus::CorruptSkipped {
                    error: format!("read failed: {error}"),
                },
            };
        }
    };
    match parse_positions(&text) {
        Ok(folders) => LoadedPositions {
            folders,
            status: LoadStatus::Loaded,
        },
        Err(error) => {
            let status = match backup_corrupt_file(path) {
                Some(backup) => LoadStatus::CorruptBackedUp {
                    backup: backup.display().to_string(),
                    error,
                },
                None => LoadStatus::CorruptSkipped { error },
            };
            LoadedPositions {
                folders: BTreeMap::new(),
                status,
            }
        }
    }
}

/// Writes the whole positions document atomically (temp file + rename, direct
/// write fallback).
pub fn save_positions_file(
    path: &Path,
    folders: &BTreeMap<String, FolderPositions>,
    saved_at: u64,
) -> Result<(), String> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)
            .map_err(|error| format!("create_dir_all({}): {error}", parent.display()))?;
    }
    let value = to_json_value(folders, saved_at);
    let mut text = serde_json::to_string_pretty(&value).map_err(|error| error.to_string())?;
    text.push('\n');
    let tmp = path.with_extension("json.tmp");
    match fs::write(&tmp, &text).and_then(|_| fs::rename(&tmp, path)) {
        Ok(()) => Ok(()),
        Err(rename_error) => {
            let _ = fs::remove_file(&tmp);
            fs::write(path, &text).map_err(|write_error| {
                format!("rename failed ({rename_error}); direct write failed ({write_error})")
            })
        }
    }
}

/// Inserts/replaces one folder entry while keeping every other folder intact.
pub fn merge_folder(
    folders: &mut BTreeMap<String, FolderPositions>,
    folder_key: &str,
    display_path: &str,
    saved_at: u64,
    icon_size: Option<i32>,
    view_mode: Option<u32>,
    items: BTreeMap<String, SavedPoint>,
) {
    folders.insert(
        normalize_folder_key(folder_key),
        FolderPositions {
            display_path: Some(display_path.to_owned()),
            saved_at: Some(saved_at),
            icon_size,
            view_mode,
            items,
        },
    );
}

/// Deterministic signature of one folder's item positions (normalized folder
/// key + sorted name→x,y). Two reads with the same icon layout produce the
/// same string; the 20 s autosave uses it to write only changed zones.
pub fn positions_signature(
    folder_key: &str,
    items: &BTreeMap<String, SavedPoint>,
) -> String {
    let mut sig = normalize_folder_key(folder_key);
    for (name, point) in items {
        sig.push('\u{1}');
        sig.push_str(name);
        sig.push('\u{1}');
        sig.push_str(&point.x.to_string());
        sig.push(',');
        sig.push_str(&point.y.to_string());
    }
    sig
}

/// One zone's freshly read positions, ready to be merged into the shared
/// `native-zone-positions.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZonePositionsUpdate {
    pub folder_key: String,
    pub display_path: String,
    pub icon_size: Option<i32>,
    pub view_mode: Option<u32>,
    /// Valid items (no sentinel coordinates).
    pub items: BTreeMap<String, SavedPoint>,
    /// Item names skipped during this save because the live coordinate was a
    /// sentinel; their previous valid coordinate (if any) is carried over.
    pub skipped_names: Vec<String>,
}

/// Per-folder outcome of one merge step inside [`merge_updates_and_save`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeReport {
    pub folder_key: String,
    pub items: usize,
    pub kept_previous: u32,
    pub cleaned_sentinel: u32,
}

/// Loads the positions file once, merges every zone update into the in-memory
/// map — cleaning sentinel entries from every folder, carrying over previous
/// valid coordinates for items skipped as sentinel this time, and replacing
/// only the folders in `updates` while **keeping every other folder already
/// on disk** — then writes the whole document back atomically (temp file +
/// rename).
///
/// This is the single write path for all zones (v2.10.5): four blocks saved
/// back to back can never overwrite each other's entries.
///
pub fn merge_updates_and_save(
    path: &Path,
    updates: &[ZonePositionsUpdate],
    saved_at: u64,
) -> (LoadedPositions, Vec<MergeReport>, Result<(), String>) {
    let mut loaded = load_positions_file(path);
    let cleaned_sentinel = strip_sentinel_items(&mut loaded.folders);
    let mut reports = Vec::with_capacity(updates.len());
    for (index, update) in updates.iter().enumerate() {
        let key = normalize_folder_key(&update.folder_key);
        let previous_items = loaded
            .folders
            .get(&key)
            .map(|folder| folder.items.clone())
            .unwrap_or_default();
        let mut items = update.items.clone();
        items.retain(|_, point| !is_sentinel_coord(point.x, point.y));
        let kept_previous =
            carry_previous_positions(&previous_items, &update.skipped_names, &mut items);
        let count = items.len();
        merge_folder(
            &mut loaded.folders,
            &update.folder_key,
            &update.display_path,
            saved_at,
            update.icon_size,
            update.view_mode,
            items,
        );
        reports.push(MergeReport {
            folder_key: key,
            items: count,
            kept_previous,
            cleaned_sentinel: if index == 0 { cleaned_sentinel } else { 0 },
        });
    }
    let write = save_positions_file(path, &loaded.folders, saved_at);
    (loaded, reports, write)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestoreStatus {
    Ok,
    Drift,
    Missing,
    Failed,
}

impl RestoreStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Drift => "drift",
            Self::Missing => "missing",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreItemReport {
    pub name: String,
    pub target: Option<SavedPoint>,
    pub actual: Option<SavedPoint>,
    pub dx: Option<i32>,
    pub dy: Option<i32>,
    pub hr: i32,
    pub status: RestoreStatus,
}

fn fmt_point(point: Option<SavedPoint>) -> String {
    match point {
        Some(point) => format!("({},{})", point.x, point.y),
        None => "(none)".to_owned(),
    }
}

fn log_safe_name(name: &str) -> String {
    name.replace('"', "'").replace(['\r', '\n'], " ")
}

impl RestoreItemReport {
    /// Classifies one view item. `hr` is the HRESULT of
    /// `SelectAndPositionItems` (0 when it was not attempted because there is
    /// no saved target). `actual` is the read-back position (None when the
    /// read-back failed or no target existed).
    pub fn classify(
        name: String,
        target: Option<SavedPoint>,
        actual: Option<SavedPoint>,
        hr: i32,
        tolerance: i32,
    ) -> Self {
        let (dx, dy) = match (target, actual) {
            (Some(t), Some(a)) => (Some(a.x - t.x), Some(a.y - t.y)),
            _ => (None, None),
        };
        let status = if target.is_none() {
            RestoreStatus::Missing
        } else if hr < 0 || actual.is_none() {
            RestoreStatus::Failed
        } else {
            let dx_abs = dx.unwrap_or(0).abs();
            let dy_abs = dy.unwrap_or(0).abs();
            if dx_abs <= tolerance && dy_abs <= tolerance {
                RestoreStatus::Ok
            } else {
                RestoreStatus::Drift
            }
        };
        Self {
            name,
            target,
            actual,
            dx,
            dy,
            hr,
            status,
        }
    }

    /// `pos-restore-item name="..." target=(tx,ty) actual=(ax,ay) dx=.. dy=.. hr=0x........ status=ok|drift|missing|failed`
    pub fn log_fields(&self) -> String {
        let dx = self
            .dx
            .map(|value| value.to_string())
            .unwrap_or_else(|| "-".to_owned());
        let dy = self
            .dy
            .map(|value| value.to_string())
            .unwrap_or_else(|| "-".to_owned());
        format!(
            "name=\"{}\" target={} actual={} dx={} dy={} hr=0x{:08x} status={}",
            log_safe_name(&self.name),
            fmt_point(self.target),
            fmt_point(self.actual),
            dx,
            dy,
            self.hr as u32,
            self.status.as_str()
        )
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RestoreSummary {
    pub total: u32,
    pub matched: u32,
    pub drifted: u32,
    pub missing: u32,
    pub failed: u32,
    pub skipped_sentinel: u32,
    pub orphaned: u32,
}

impl RestoreSummary {
    pub fn record(&mut self, status: RestoreStatus) {
        self.total = self.total.saturating_add(1);
        match status {
            RestoreStatus::Ok => self.matched = self.matched.saturating_add(1),
            RestoreStatus::Drift => self.drifted = self.drifted.saturating_add(1),
            RestoreStatus::Missing => self.missing = self.missing.saturating_add(1),
            RestoreStatus::Failed => self.failed = self.failed.saturating_add(1),
        }
    }

    /// Records a saved target that was a sentinel coordinate (unlaid-out item):
    /// counted in `total` and `skipped_sentinel`, never attempted, so it is not
    /// classified as ok/drift/failed.
    pub fn record_skipped_sentinel(&mut self) {
        self.total = self.total.saturating_add(1);
        self.skipped_sentinel = self.skipped_sentinel.saturating_add(1);
    }

    pub fn record_orphan(&mut self) {
        self.orphaned = self.orphaned.saturating_add(1);
    }

    /// `pos-restore total=... matched=... drifted=... missing=... failed=... skipped_sentinel=... orphaned=... folder_key="..."`
    pub fn log_fields(&self, folder_key: &str) -> String {
        format!(
            "total={} matched={} drifted={} missing={} failed={} skipped_sentinel={} orphaned={} folder_key=\"{}\"",
            self.total,
            self.matched,
            self.drifted,
            self.missing,
            self.failed,
            self.skipped_sentinel,
            self.orphaned,
            log_safe_name(folder_key)
        )
    }
}

/// Default positions file: `%APPDATA%\LaiDeskLa\native-zone-positions.json`
/// with `%USERPROFILE%\AppData\Roaming` and `$HOME/.config` fallbacks.
pub fn default_positions_path(
    appdata: Option<&str>,
    userprofile: Option<&str>,
    home: Option<&str>,
) -> PathBuf {
    if let Some(dir) = appdata.filter(|value| !value.trim().is_empty()) {
        return PathBuf::from(dir)
            .join("LaiDeskLa")
            .join(DEFAULT_POSITIONS_FILE);
    }
    if let Some(profile) = userprofile.filter(|value| !value.trim().is_empty()) {
        return PathBuf::from(profile)
            .join("AppData")
            .join("Roaming")
            .join("LaiDeskLa")
            .join(DEFAULT_POSITIONS_FILE);
    }
    if let Some(home) = home.filter(|value| !value.trim().is_empty()) {
        return PathBuf::from(home)
            .join(".config")
            .join("LaiDeskLa")
            .join(DEFAULT_POSITIONS_FILE);
    }
    PathBuf::from(DEFAULT_POSITIONS_FILE)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("native-zone-pos-{tag}-{nonce}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn normalize_folder_key_folds_case_slashes_and_extended_prefix() {
        assert_eq!(
            normalize_folder_key(r"C:\Users\Zheng\Desktop\"),
            r"c:\users\zheng\desktop"
        );
        assert_eq!(
            normalize_folder_key("c:/users/zheng/desktop"),
            r"c:\users\zheng\desktop"
        );
        assert_eq!(normalize_folder_key(r"\\?\C:\Proto-Zone"), r"c:\proto-zone");
        assert_eq!(normalize_folder_key(r"C:\ "), r"c:\");
        assert_eq!(normalize_folder_key(r"C:\\Proto\\Zone\\"), r"c:\proto\zone");
        assert_eq!(
            normalize_folder_key(r"\\?\UNC\Server\Share\Dir\"),
            r"\\server\share\dir"
        );
        assert_eq!(normalize_folder_key(r"\\Server\Share\"), r"\\server\share");
        assert_eq!(normalize_folder_key("  "), "");
    }

    #[test]
    fn malformed_json_is_backed_up_and_skipped() {
        let dir = temp_dir("corrupt");
        let path = dir.join(DEFAULT_POSITIONS_FILE);
        fs::write(&path, "{ this is not json").unwrap();
        let loaded = load_positions_file(&path);
        assert!(loaded.folders.is_empty());
        match &loaded.status {
            LoadStatus::CorruptBackedUp { backup, error } => {
                assert!(backup.contains(".corrupt-"));
                assert!(backup.ends_with(".bak"));
                assert!(Path::new(backup).is_file());
                assert!(!backup.is_empty() && !error.is_empty());
            }
            other => panic!("expected CorruptBackedUp, got {other:?}"),
        }
        assert!(!path.exists(), "corrupt original is renamed to the backup");
        let names: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names.len(), 1);
        assert!(names[0].starts_with(DEFAULT_POSITIONS_FILE));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn wrong_root_type_and_newer_version_are_rejected() {
        assert!(parse_positions("[1,2,3]")
            .unwrap_err()
            .contains("not a JSON object"));
        assert!(parse_positions(r#"{"version": 99, "folders": {}}"#)
            .unwrap_err()
            .contains("unsupported positions file version 99"));
        assert!(parse_positions(r#"{"version": 1, "folders": []}"#)
            .unwrap_err()
            .contains("'folders' is not an object"));
        // An object without folders is an empty (not corrupt) document.
        assert!(parse_positions(r#"{"version": 1}"#).unwrap().is_empty());
    }

    #[test]
    fn missing_file_reports_missing_without_creating_anything() {
        let dir = temp_dir("missing");
        let path = dir.join(DEFAULT_POSITIONS_FILE);
        let loaded = load_positions_file(&path);
        assert_eq!(loaded.status, LoadStatus::Missing);
        assert!(loaded.folders.is_empty());
        assert!(!path.exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn save_load_roundtrip_and_merge_preserves_other_folders() {
        let dir = temp_dir("roundtrip");
        let path = dir.join(DEFAULT_POSITIONS_FILE);
        let mut folders = BTreeMap::new();
        let mut items = BTreeMap::new();
        items.insert("ChatGPT.lnk".to_owned(), SavedPoint::new(12, 34));
        items.insert("会话 文件.txt".to_owned(), SavedPoint::new(-4, 250));
        merge_folder(
            &mut folders,
            r"C:\Proto-Zone",
            r"C:\Proto-Zone",
            1_700_000_000,
            Some(48),
            Some(1),
            items.clone(),
        );
        save_positions_file(&path, &folders, 1_700_000_000).unwrap();

        let loaded = load_positions_file(&path);
        assert_eq!(loaded.status, LoadStatus::Loaded);
        let entry = loaded.folders.get(r"c:\proto-zone").unwrap();
        assert_eq!(entry.items, items);
        assert_eq!(entry.display_path.as_deref(), Some(r"C:\Proto-Zone"));
        assert_eq!(entry.icon_size, Some(48));
        assert_eq!(entry.view_mode, Some(1));
        assert_eq!(entry.saved_at, Some(1_700_000_000));

        // Re-saving via the normalized variant must update the same entry and
        // keep an unrelated folder untouched.
        let mut folders2 = loaded.folders.clone();
        let mut other = BTreeMap::new();
        other.insert("a.reg".to_owned(), SavedPoint::new(7, 8));
        merge_folder(
            &mut folders2,
            r"\\?\C:\Users\Zheng\Desktop",
            r"C:\Users\Zheng\Desktop",
            1_700_000_100,
            None,
            None,
            other,
        );
        let mut updated = BTreeMap::new();
        updated.insert("ChatGPT.lnk".to_owned(), SavedPoint::new(60, 70));
        merge_folder(
            &mut folders2,
            "c:/proto-zone/",
            r"C:\Proto-Zone",
            1_700_000_200,
            Some(64),
            Some(4),
            updated.clone(),
        );
        save_positions_file(&path, &folders2, 1_700_000_200).unwrap();

        let reloaded = load_positions_file(&path);
        assert_eq!(reloaded.folders.len(), 2);
        let proto = reloaded.folders.get(r"c:\proto-zone").unwrap();
        assert_eq!(proto.items, updated);
        assert_eq!(proto.icon_size, Some(64));
        assert_eq!(proto.view_mode, Some(4));
        let desktop = reloaded.folders.get(r"c:\users\zheng\desktop").unwrap();
        assert_eq!(
            desktop.items.get("a.reg").copied(),
            Some(SavedPoint::new(7, 8))
        );
        // Rewriting the same path really replaced the file (valid JSON object).
        let text = fs::read_to_string(&path).unwrap();
        let root: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(root["version"], 1);
        assert_eq!(root["saved_at"], 1_700_000_200u64);
        assert!(root["folders"].as_object().unwrap().len() == 2);
        fs::remove_dir_all(&dir).unwrap();
    }

    fn update(
        key: &str,
        items: &[(&str, i32, i32)],
    ) -> ZonePositionsUpdate {
        let mut map = BTreeMap::new();
        for (name, x, y) in items {
            map.insert((*name).to_owned(), SavedPoint::new(*x, *y));
        }
        ZonePositionsUpdate {
            folder_key: key.to_owned(),
            display_path: key.to_owned(),
            icon_size: Some(48),
            view_mode: Some(1),
            items: map,
            skipped_names: Vec::new(),
        }
    }

    #[test]
    fn four_blocks_saved_one_after_another_all_survive_in_the_same_json() {
        // v2.10.5 regression: block 2/3/4/5 each write the shared positions file
        // in turn; every earlier folder entry must survive the next write.
        let dir = temp_dir("four-zones-sequential");
        let path = dir.join(DEFAULT_POSITIONS_FILE);
        let zones = [
            (r"C:\Root\2.1.常用工具", "block2.lnk", 10, 20),
            (r"C:\Root\3.1.文档资料", "block3.lnk", 30, 40),
            (r"C:\Root\4.1.娱乐影音", "block4.lnk", 50, 60),
            (r"C:\Root\5.1.工作分区", "block5.lnk", 70, 80),
        ];
        for (index, (folder, item, x, y)) in zones.iter().enumerate() {
            let mut z = update(folder, &[(item, *x, *y)]);
            // Each block also has a second item to mimic a real multi-icon zone.
            z.items
                .insert(format!("extra{index}.lnk"), SavedPoint::new(*x + 100, *y + 100));
            let (loaded, reports, write) =
                merge_updates_and_save(&path, &[z], 1_700_000_000 + index as u64);
            write.unwrap();
            assert_eq!(reports.len(), 1);
            assert_eq!(reports[0].items, 2);
            assert_eq!(loaded.folders.len(), index + 1);
        }
        let reloaded = load_positions_file(&path);
        assert_eq!(reloaded.status, LoadStatus::Loaded);
        assert_eq!(reloaded.folders.len(), 4);
        for (folder, item, x, y) in zones {
            let key = normalize_folder_key(folder);
            let saved = reloaded
                .folders
                .get(&key)
                .unwrap_or_else(|| panic!("missing folder {key}"));
            assert_eq!(
                saved.items.get(item).copied(),
                Some(SavedPoint::new(x, y)),
                "folder {key}"
            );
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn one_batch_save_of_four_blocks_keeps_every_folder_and_updates_only_targets() {
        let dir = temp_dir("four-zones-batch");
        let path = dir.join(DEFAULT_POSITIONS_FILE);
        let batch = vec![
            update(r"C:\Root\2.1.常用工具", &[("a.lnk", 1, 2)]),
            update(r"C:\Root\3.1.文档资料", &[("b.lnk", 3, 4)]),
            update(r"C:\Root\4.1.娱乐影音", &[("c.lnk", 5, 6)]),
            update(r"C:\Root\5.1.工作分区", &[("d.lnk", 7, 8)]),
        ];
        let (loaded, reports, write) = merge_updates_and_save(&path, &batch, 1_700_000_500);
        write.unwrap();
        assert_eq!(reports.len(), 4);
        assert_eq!(loaded.folders.len(), 4);
        let reloaded = load_positions_file(&path);
        assert_eq!(reloaded.folders.len(), 4);
        for (key, item) in [
            (r"c:\root\2.1.常用工具", "a.lnk"),
            (r"c:\root\3.1.文档资料", "b.lnk"),
            (r"c:\root\4.1.娱乐影音", "c.lnk"),
            (r"c:\root\5.1.工作分区", "d.lnk"),
        ] {
            assert!(reloaded.folders.get(key).unwrap().items.contains_key(item));
        }
        // A later single-zone save must not touch the other three folders.
        let (_, _, write) = merge_updates_and_save(
            &path,
            &[update(r"C:\Root\3.1.文档资料", &[("b2.lnk", 9, 10)])],
            1_700_000_600,
        );
        write.unwrap();
        let again = load_positions_file(&path);
        assert_eq!(again.folders.len(), 4);
        assert_eq!(again.folders[r"c:\root\2.1.常用工具"].items.len(), 1);
        assert_eq!(again.folders[r"c:\root\3.1.文档资料"].items.len(), 1);
        assert!(again.folders[r"c:\root\3.1.文档资料"]
            .items
            .contains_key("b2.lnk"));
        assert_eq!(again.folders[r"c:\root\4.1.娱乐影音"].items.len(), 1);
        assert_eq!(again.folders[r"c:\root\5.1.工作分区"].items.len(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn merge_updates_carry_previous_valid_position_and_clean_sentinels() {
        let dir = temp_dir("carry-merge");
        let path = dir.join(DEFAULT_POSITIONS_FILE);
        let mut first = update(r"C:\Root\2.1.常用工具", &[("Ollama.lnk", 40, 50), ("A.lnk", 1, 2)]);
        first.items.insert("Stale.lnk".into(), SavedPoint::new(i32::MAX, i32::MAX));
        let (_, _, write) = merge_updates_and_save(&path, &[first], 1_700_000_000);
        write.unwrap();
        // Second save: Ollama is a sentinel this time (skipped); its previous
        // valid (40,50) must be carried over instead of being lost.
        let mut second = update(r"C:\Root\2.1.常用工具", &[("A.lnk", 11, 12)]);
        second.skipped_names.push("Ollama.lnk".into());
        let (_, reports, write) = merge_updates_and_save(&path, &[second], 1_700_000_100);
        write.unwrap();
        assert_eq!(reports[0].kept_previous, 1);
        let reloaded = load_positions_file(&path);
        let folder = reloaded.folders.get(r"c:\root\2.1.常用工具").unwrap();
        assert_eq!(folder.items.get("Ollama.lnk").copied(), Some(SavedPoint::new(40, 50)));
        assert_eq!(folder.items.get("A.lnk").copied(), Some(SavedPoint::new(11, 12)));
        assert!(!folder.items.contains_key("Stale.lnk"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn positions_signature_tracks_layout_changes_deterministically() {
        let mut items = BTreeMap::new();
        items.insert("b.lnk".to_owned(), SavedPoint::new(10, 20));
        items.insert("a.lnk".to_owned(), SavedPoint::new(1, 2));
        let base = positions_signature(r"C:\Root\2.1.常用工具", &items);
        assert_eq!(base, positions_signature(r"c:/root/2.1.常用工具/", &items));
        let mut same = BTreeMap::new();
        same.insert("a.lnk".to_owned(), SavedPoint::new(1, 2));
        same.insert("b.lnk".to_owned(), SavedPoint::new(10, 20));
        assert_eq!(base, positions_signature(r"c:\root\2.1.常用工具", &same));
        let mut moved = same.clone();
        moved.insert("b.lnk".to_owned(), SavedPoint::new(11, 20));
        assert_ne!(base, positions_signature(r"c:\root\2.1.常用工具", &moved));
        let mut other_folder = same.clone();
        other_folder.insert("c.lnk".to_owned(), SavedPoint::new(0, 0));
        assert_ne!(
            base,
            positions_signature(r"c:\root\3.1.文档资料", &other_folder)
        );
    }

    #[test]
    fn malformed_item_entries_are_skipped_without_losing_valid_ones() {
        let text = r#"{
            "version": 1,
            "folders": {
                "C:\\Zone": {
                    "items": {
                        "good.lnk": {"x": 5, "y": 6},
                        "float.lnk": {"x": 5.5, "y": 6},
                        "text.lnk": {"x": "5", "y": 6},
                        "partial.lnk": {"x": 5},
                        "null.lnk": null,
                        "huge.lnk": {"x": 999999999999, "y": 0},
                        "": {"x": 1, "y": 2}
                    }
                },
                "ignored": 42
            }
        }"#;
        let parsed = parse_positions(text).unwrap();
        assert_eq!(parsed.len(), 1);
        let folder = parsed.get(r"c:\zone").unwrap();
        assert_eq!(folder.items.len(), 1);
        assert_eq!(
            folder.items.get("good.lnk").copied(),
            Some(SavedPoint::new(5, 6))
        );
    }

    #[test]
    fn restore_classification_covers_ok_drift_missing_failed() {
        let tol = RESTORE_TOLERANCE_PX;
        let target = SavedPoint::new(10, 20);
        let ok = RestoreItemReport::classify(
            "a.lnk".into(),
            Some(target),
            Some(SavedPoint::new(11, 22)),
            0,
            tol,
        );
        assert_eq!(ok.status, RestoreStatus::Ok);
        assert_eq!((ok.dx, ok.dy), (Some(1), Some(2)));

        let drift = RestoreItemReport::classify(
            "b.lnk".into(),
            Some(target),
            Some(SavedPoint::new(13, 20)),
            0,
            tol,
        );
        assert_eq!(drift.status, RestoreStatus::Drift);
        assert_eq!((drift.dx, drift.dy), (Some(3), Some(0)));

        let negative_drift = RestoreItemReport::classify(
            "n.lnk".into(),
            Some(target),
            Some(SavedPoint::new(10, 17)),
            0,
            tol,
        );
        assert_eq!(negative_drift.status, RestoreStatus::Drift);
        assert_eq!((negative_drift.dx, negative_drift.dy), (Some(0), Some(-3)));

        let missing =
            RestoreItemReport::classify("c.lnk".into(), None, Some(SavedPoint::new(1, 2)), 0, tol);
        assert_eq!(missing.status, RestoreStatus::Missing);
        assert_eq!((missing.dx, missing.dy), (None, None));

        let failed_hr = RestoreItemReport::classify(
            "d.lnk".into(),
            Some(target),
            Some(SavedPoint::new(10, 20)),
            E_FAIL_TEST,
            tol,
        );
        assert_eq!(failed_hr.status, RestoreStatus::Failed);

        let failed_no_readback =
            RestoreItemReport::classify("e.lnk".into(), Some(target), None, 0, tol);
        assert_eq!(failed_no_readback.status, RestoreStatus::Failed);
    }

    const E_FAIL_TEST: i32 = 0x8000_4005u32 as i32;

    #[test]
    fn restore_log_fields_and_summary_counts_match_contract() {
        let report = RestoreItemReport::classify(
            "ChatGPT.lnk".into(),
            Some(SavedPoint::new(10, 20)),
            Some(SavedPoint::new(11, 22)),
            0,
            RESTORE_TOLERANCE_PX,
        );
        let fields = report.log_fields();
        assert_eq!(
            fields,
            "name=\"ChatGPT.lnk\" target=(10,20) actual=(11,22) dx=1 dy=2 hr=0x00000000 status=ok"
        );

        let failed = RestoreItemReport::classify(
            "bad\"name".into(),
            Some(SavedPoint::new(1, 2)),
            None,
            E_FAIL_TEST,
            RESTORE_TOLERANCE_PX,
        );
        assert!(failed.log_fields().contains(
            "name=\"bad'name\" target=(1,2) actual=(none) dx=- dy=- hr=0x80004005 status=failed"
        ));

        let missing = RestoreItemReport::classify("new.lnk".into(), None, None, 0, 2);
        assert!(missing
            .log_fields()
            .contains("target=(none) actual=(none) dx=- dy=- hr=0x00000000 status=missing"));

        let mut summary = RestoreSummary::default();
        for status in [
            RestoreStatus::Ok,
            RestoreStatus::Ok,
            RestoreStatus::Drift,
            RestoreStatus::Missing,
            RestoreStatus::Failed,
        ] {
            summary.record(status);
        }
        summary.record_orphan();
        assert_eq!(summary.skipped_sentinel, 0);
        let line = summary.log_fields(r"c:\proto-zone");
        assert_eq!(
            line,
            "total=5 matched=2 drifted=1 missing=1 failed=1 skipped_sentinel=0 orphaned=1 folder_key=\"c:\\proto-zone\""
        );

        // Sentinel-skipped items count in total + skipped_sentinel but never in
        // ok/drift/failed; orphaned stays separate.
        let mut dirty = RestoreSummary::default();
        dirty.record(RestoreStatus::Ok);
        dirty.record_skipped_sentinel();
        dirty.record_skipped_sentinel();
        dirty.record_orphan();
        assert_eq!(
            dirty.log_fields(r"c:\proto-zone"),
            "total=3 matched=1 drifted=0 missing=0 failed=0 skipped_sentinel=2 orphaned=1 folder_key=\"c:\\proto-zone\""
        );
    }

    #[test]
    fn sentinel_coord_detection_covers_int_max_min_and_huge_values() {
        // Unlaid-out items: i32::MAX on both axes (what proto.3 wrote).
        assert!(is_sentinel_coord(i32::MAX, i32::MAX));
        assert!(is_sentinel_coord(i32::MAX, 0));
        assert!(is_sentinel_coord(0, i32::MAX));
        // i32::MIN on either axis.
        assert!(is_sentinel_coord(i32::MIN, i32::MIN));
        assert!(is_sentinel_coord(i32::MIN, 12));
        assert!(is_sentinel_coord(34, i32::MIN));
        // Huge magnitudes / negative sentinels at or beyond the threshold.
        assert!(is_sentinel_coord(0x4000_0000, 0));
        assert!(is_sentinel_coord(0, 0x4000_0000));
        assert!(is_sentinel_coord(-0x4000_0000 - 1, 0));
        assert!(is_sentinel_coord(0, i32::MIN + 1));
        assert!(is_sentinel_coord(SENTINEL_ABS_THRESHOLD as i32, 0));
        assert!(is_sentinel_coord(
            0,
            -(SENTINEL_ABS_THRESHOLD as i64) as i32
        ));
        // Real coordinates, including extreme multi-monitor spans, are never
        // mistaken for sentinels.
        for (x, y) in [
            (0, 0),
            (12, 34),
            (-4, 250),
            (-3840, 32768),
            (32768, -3840),
            (-32768, 32767),
            (1_000_000, -1_000_000),
            (SENTINEL_ABS_THRESHOLD as i32 - 1, 0),
            (0, -(SENTINEL_ABS_THRESHOLD as i64 - 1) as i32),
        ] {
            assert!(!is_sentinel_coord(x, y), "({x},{y}) must not be sentinel");
        }
    }

    #[test]
    fn sentinel_entries_are_filtered_on_disk_but_kept_for_restore_skip_logs() {
        let dir = temp_dir("sentinel");
        let path = dir.join(DEFAULT_POSITIONS_FILE);
        let mut folders = BTreeMap::new();
        let mut items = BTreeMap::new();
        items.insert("ChatGPT.lnk".to_owned(), SavedPoint::new(12, 34));
        items.insert("Ollama.lnk".to_owned(), SavedPoint::new(i32::MAX, i32::MAX));
        items.insert("OpenBot.lnk".to_owned(), SavedPoint::new(i32::MIN, 0));
        merge_folder(
            &mut folders,
            r"C:\Proto-Zone",
            r"C:\Proto-Zone",
            1_700_000_000,
            None,
            None,
            items,
        );
        // The JSON written on disk never contains sentinel coordinates.
        save_positions_file(&path, &folders, 1_700_000_000).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("2147483647"), "{text}");
        assert!(!text.contains("-2147483648"), "{text}");
        let reloaded = load_positions_file(&path);
        let entry = reloaded.folders.get(r"c:\proto-zone").unwrap();
        assert_eq!(entry.items.len(), 1);
        assert_eq!(
            entry.items.get("ChatGPT.lnk").copied(),
            Some(SavedPoint::new(12, 34))
        );

        // Reading dirty proto.3 JSON keeps the sentinel entries visible so the
        // restore path can log and skip each one, then strip cleans them.
        let dirty = r#"{
            "version": 1,
            "folders": {
                "c:\\proto-zone": {
                    "items": {
                        "ChatGPT.lnk": {"x": 12, "y": 34},
                        "Ollama.lnk": {"x": 2147483647, "y": 2147483647}
                    }
                }
            }
        }"#;
        let mut parsed = parse_positions(dirty).unwrap();
        assert_eq!(parsed.get(r"c:\proto-zone").unwrap().items.len(), 2);
        assert_eq!(
            parsed
                .get(r"c:\proto-zone")
                .unwrap()
                .items
                .get("Ollama.lnk"),
            Some(&SavedPoint::new(i32::MAX, i32::MAX))
        );
        let removed = strip_sentinel_items(&mut parsed);
        assert_eq!(removed, 1);
        assert_eq!(parsed.get(r"c:\proto-zone").unwrap().items.len(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn skipped_sentinel_items_keep_previous_valid_position() {
        let mut previous = BTreeMap::new();
        previous.insert("Ollama.lnk".to_owned(), SavedPoint::new(40, 50));
        previous.insert(
            "OpenBot.lnk".to_owned(),
            SavedPoint::new(i32::MAX, i32::MAX),
        );
        let mut items = BTreeMap::new();
        items.insert("ChatGPT.lnk".to_owned(), SavedPoint::new(12, 34));
        let skipped = vec![
            "Ollama.lnk".to_owned(),
            "OpenBot.lnk".to_owned(),
            "AppB.lnk".to_owned(),
        ];
        let kept = carry_previous_positions(&previous, &skipped, &mut items);
        assert_eq!(kept, 1, "only a previous valid coordinate is carried over");
        assert_eq!(items.len(), 2);
        assert_eq!(
            items.get("Ollama.lnk").copied(),
            Some(SavedPoint::new(40, 50))
        );
        assert_eq!(items.get("OpenBot.lnk"), None);
        assert_eq!(items.get("AppB.lnk"), None);
        assert_eq!(
            items.get("ChatGPT.lnk").copied(),
            Some(SavedPoint::new(12, 34))
        );
    }

    #[test]
    fn default_positions_path_prefers_appdata_then_profile_then_home() {
        let appdata = default_positions_path(
            Some(r"C:\Users\Z\AppData\Roaming"),
            Some(r"C:\Users\Z"),
            Some(r"/home/z"),
        );
        assert_eq!(
            appdata,
            PathBuf::from(r"C:\Users\Z\AppData\Roaming")
                .join("LaiDeskLa")
                .join(DEFAULT_POSITIONS_FILE)
        );
        let profile = default_positions_path(Some("  "), Some(r"C:\Users\Z"), Some(r"/home/z"));
        assert!(
            profile.ends_with("LaiDeskLa\\native-zone-positions.json")
                || profile.ends_with("LaiDeskLa/native-zone-positions.json")
        );
        assert!(profile.to_string_lossy().contains("AppData"));
        let home = default_positions_path(None, None, Some(r"/home/z"));
        assert_eq!(
            home,
            PathBuf::from(r"/home/z")
                .join(".config")
                .join("LaiDeskLa")
                .join(DEFAULT_POSITIONS_FILE)
        );
        let bare = default_positions_path(None, None, None);
        assert_eq!(bare, PathBuf::from(DEFAULT_POSITIONS_FILE));
    }
}
