use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Keeps the complete JSON tree instead of deserializing only fields known to this
/// prototype. Unknown legacy/future fields remain intact when the app saves state.
#[derive(Clone, Debug)]
pub struct ConfigDocument {
    value: Value,
    source: Option<PathBuf>,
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

impl ConfigDocument {
    pub fn from_value(value: Value) -> Self {
        Self {
            value,
            source: None,
        }
    }

    pub fn load_default() -> Self {
        let path = migrated_config_path();
        match fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
                Ok(value) if value.is_object() => Self {
                    value,
                    source: Some(path),
                },
                // Do not replace a malformed/non-object user's file on the next action.
                _ => Self::empty(None),
            },
            Err(error) if error.kind() == io::ErrorKind::NotFound => Self::empty(Some(path)),
            Err(_) => Self::empty(None),
        }
    }

    fn empty(source: Option<PathBuf>) -> Self {
        Self {
            value: Value::Object(Map::new()),
            source,
        }
    }

    pub fn source(&self) -> Option<&Path> {
        self.source.as_deref()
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
        let parent = path.parent().unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)?;
        let mut temp = path.clone();
        let file_name = path.file_name().unwrap_or_default().to_string_lossy();
        temp.set_file_name(format!("{file_name}.tmp"));
        let bytes = serde_json::to_vec_pretty(&self.value)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        {
            use std::io::Write;
            let mut file = fs::File::create(&temp)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
        }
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
                return Err(io::Error::last_os_error());
            }
        }
        #[cfg(not(windows))]
        fs::rename(&temp, path)?;
        Ok(())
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
        return PathBuf::from(app_data).join("LaiDeskLa").join("config.json");
    }
    if let Some(home) = env::var_os("HOME").filter(|value| !value.is_empty()) {
        return PathBuf::from(home)
            .join(".config")
            .join("LaiDeskLa")
            .join("config.json");
    }
    PathBuf::from("config.json")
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
            .map(|parent| fs::create_dir_all(parent))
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
    use super::ConfigDocument;
    use serde_json::json;
    use std::collections::BTreeMap;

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
        let mut fresh = ConfigDocument::from_value(json!({}));
        fresh.source = Some(base.join("config2.json"));
        assert!(fresh.ensure_first_run(&root2).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&base);
    }
}
