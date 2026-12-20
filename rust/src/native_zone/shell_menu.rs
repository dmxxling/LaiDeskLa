//! v2.10.17: partition-file right-click menu management (second settings
//! group, separate from the v2.10.16 tray/top-bar menu group).
//!
//! The Shell builds the real context menu in `WM_INITMENUPOPUP`; the native
//! host enumerates it read-only (`GetMenuItemCount` + `GetMenuItemInfoW`) and
//! logs `shell-menu-enum …`, then removes hidden leaf items with
//! `RemoveMenu(MF_BYPOSITION)` (never destroying submenu handles and never
//! touching `wID`s of the remaining items).
//!
//! This module holds the platform-neutral decision logic and the runtime
//! cache shared with the settings page:
//! * [`normalize_menu_label`] — strips `&` accelerators, mnemonics like
//!   `(&O)` and trailing `...`;
//! * [`is_locked_item`] — 「打开」「属性」 (and `Open`/`Properties`) are always
//!   visible so the menu can never lock the user out;
//! * [`default_visible_for`] — trimmed default: core high-frequency items
//!   (open / properties / copy / paste / cut / delete / rename / open file
//!   location) are shown, everything else defaults hidden until checked;
//! * runtime `KNOWN` list (persisted to a small JSON cache file so the
//!   settings page can show the real machine's menu items even before the
//!   first right-click of this session) + user visibility overrides.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

/// Normalized labels that are ALWAYS visible (never hidden, never removed).
const LOCKED_LABELS: &[&str] = &["打开", "属性", "open", "properties"];

/// Normalized labels shown by default (trimmed common core). Any other item
/// defaults hidden until the user checks it on the settings page.
const DEFAULT_VISIBLE_LABELS: &[&str] = &[
    "打开",
    "属性",
    "复制",
    "粘贴",
    "剪切",
    "删除",
    "重命名",
    "打开文件所在的位置",
    "open",
    "properties",
    "copy",
    "paste",
    "cut",
    "delete",
    "rename",
    "open file location",
];

/// Normalizes one raw menu item label: removes `&` hotkeys, a tab shortcut
/// suffix, trailing ellipsis (`...` / `…`) and a trailing mnemonic parenthesis
/// such as `(O)` / `(&O)` / `(Open)`.
pub fn normalize_menu_label(raw: &str) -> String {
    let mut text = raw.split('\t').next().unwrap_or("").replace('&', "");
    text = text.trim().to_string();
    loop {
        let trimmed = text.trim_end();
        if let Some(stripped) = trimmed.strip_suffix("...") {
            text = stripped.trim_end().to_string();
            continue;
        }
        if let Some(stripped) = trimmed.strip_suffix('…') {
            text = stripped.trim_end().to_string();
            continue;
        }
        if trimmed.ends_with(')') {
            if let Some(open) = trimmed.rfind('(') {
                let inside = &trimmed[open + 1..trimmed.len() - 1];
                // Only strip short mnemonic suffixes like (O) or (&O).
                if inside.chars().count() <= 3
                    && inside
                        .chars()
                        .all(|ch| ch.is_ascii_alphanumeric() || ch == '&' || ch == ' ')
                {
                    text = trimmed[..open].trim_end().to_string();
                    continue;
                }
            }
        }
        break;
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn canonical(label: &str) -> String {
    normalize_menu_label(label).to_lowercase()
}

/// True when the item is one of the always-visible core entries
/// (「打开」「属性」 / `Open` / `Properties`).
pub fn is_locked_item(label: &str) -> bool {
    let key = canonical(label);
    LOCKED_LABELS.iter().any(|locked| *locked == key)
}

/// Default visibility for a normalized label: locked items and the trimmed
/// common core are visible; every other/low-frequency item defaults hidden.
pub fn default_visible_for(label: &str) -> bool {
    let key = canonical(label);
    if key.is_empty() {
        return false;
    }
    if LOCKED_LABELS.iter().any(|locked| *locked == key) {
        return true;
    }
    DEFAULT_VISIBLE_LABELS.iter().any(|visible| *visible == key)
}

#[derive(Default)]
struct MenuState {
    known: Vec<String>,
    overrides: BTreeMap<String, bool>,
    loaded: bool,
}

fn state() -> &'static Mutex<MenuState> {
    static STATE: OnceLock<Mutex<MenuState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(MenuState::default()))
}

fn cache_file_path() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .or_else(|| std::env::var_os("LOCALAPPDATA"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("LaiDeskLa").join("shell-menu-known.json")
}

fn load_cache_locked(state: &mut MenuState) {
    if state.loaded {
        return;
    }
    state.loaded = true;
    let Ok(bytes) = std::fs::read(cache_file_path()) else {
        return;
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return;
    };
    if let Some(known) = value.get("known").and_then(|v| v.as_array()) {
        for item in known.iter().filter_map(|v| v.as_str()) {
            let normalized = normalize_menu_label(item);
            if !normalized.is_empty() && !state.known.contains(&normalized) {
                state.known.push(normalized);
            }
        }
    }
}

fn save_cache_locked(state: &MenuState) {
    let path = cache_file_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let value = serde_json::json!({ "known": state.known });
    if let Ok(bytes) = serde_json::to_vec_pretty(&value) {
        let _ = std::fs::write(path, bytes);
    }
}

/// Merges freshly enumerated top-level menu labels into the known list.
/// Returns the normalized labels in first-seen order (existing + new).
pub fn record_enumerated(labels: &[String]) -> Vec<String> {
    let mut guard = state().lock().unwrap();
    load_cache_locked(&mut guard);
    let mut changed = false;
    for raw in labels {
        let normalized = normalize_menu_label(raw);
        if normalized.is_empty() || is_locked_separator(&normalized) {
            continue;
        }
        if !guard.known.contains(&normalized) {
            guard.known.push(normalized);
            changed = true;
        }
    }
    if changed {
        save_cache_locked(&guard);
    }
    guard.known.clone()
}

fn is_locked_separator(label: &str) -> bool {
    label.is_empty() || label == "-" || label.chars().all(|ch| ch == '-')
}

/// All known top-level partition menu labels, in discovery order.
pub fn known_items() -> Vec<String> {
    let mut guard = state().lock().unwrap();
    load_cache_locked(&mut guard);
    guard.known.clone()
}

/// Replaces the persisted user overrides (loaded from `config.json` at
/// startup or after import/restore).
pub fn load_overrides(overrides: BTreeMap<String, bool>) {
    let mut guard = state().lock().unwrap();
    load_cache_locked(&mut guard);
    guard.overrides = overrides
        .into_iter()
        .map(|(label, visible)| (normalize_menu_label(&label), visible))
        .filter(|(label, _)| !label.is_empty())
        .collect();
}

/// Current user overrides (normalized label → visible).
pub fn overrides_snapshot() -> BTreeMap<String, bool> {
    let mut guard = state().lock().unwrap();
    load_cache_locked(&mut guard);
    guard.overrides.clone()
}

/// Sets visibility for one menu label. Locked items (打开/属性) can never be
/// hidden: returns `false` without storing `false`.
pub fn set_visibility(label: &str, visible: bool) -> bool {
    let normalized = normalize_menu_label(label);
    if normalized.is_empty() {
        return false;
    }
    if is_locked_item(&normalized) && !visible {
        return false;
    }
    let mut guard = state().lock().unwrap();
    load_cache_locked(&mut guard);
    guard.overrides.insert(normalized, visible);
    true
}

/// Effective visibility of one menu label: locked → always true; explicit
/// override → that value; otherwise the trimmed default.
pub fn is_item_visible(label: &str) -> bool {
    let normalized = normalize_menu_label(label);
    if normalized.is_empty() {
        return false;
    }
    if is_locked_item(&normalized) {
        return true;
    }
    let mut guard = state().lock().unwrap();
    load_cache_locked(&mut guard);
    guard
        .overrides
        .get(&normalized)
        .copied()
        .unwrap_or_else(|| default_visible_for(&normalized))
}

/// Decides which positions of a top-level menu should be removed. Separators
/// and locked core items are never removed. Returns positions in ascending
/// order; callers remove them in reverse position order.
pub fn hidden_positions(items: &[(usize, String)]) -> Vec<usize> {
    let mut hidden = Vec::new();
    for (position, label) in items {
        let normalized = normalize_menu_label(label);
        if normalized.is_empty() || is_locked_separator(&normalized) {
            continue;
        }
        if is_locked_item(&normalized) {
            continue;
        }
        if !is_item_visible(&normalized) {
            hidden.push(*position);
        }
    }
    hidden
}

/// v2.10.17: logical snapshot of the settings page's second group: every known
/// menu item with its effective checkbox state. Locked items are listed first
/// (they are always checked) and cannot be unchecked.
pub fn settings_items() -> Vec<(String, bool, bool)> {
    let known = known_items();
    let mut listed: Vec<String> = Vec::new();
    for locked in ["打开", "属性"] {
        if known.iter().any(|item| item == locked) || true {
            listed.push(locked.to_string());
        }
    }
    for item in known {
        if !listed.contains(&item) {
            listed.push(item);
        }
    }
    listed
        .into_iter()
        .map(|label| {
            let locked = is_locked_item(&label);
            (label.clone(), is_item_visible(&label), locked)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v21017_normalize_menu_label_strips_accelerators_and_mnemonics() {
        assert_eq!(normalize_menu_label("打开(&O)"), "打开");
        assert_eq!(normalize_menu_label("打开(O)"), "打开");
        assert_eq!(normalize_menu_label("Open"), "Open");
        assert_eq!(normalize_menu_label("Open file location"), "Open file location");
        assert_eq!(normalize_menu_label("打开文件所在的位置(&I)"), "打开文件所在的位置");
        assert_eq!(normalize_menu_label("通过电子邮件发送(E)..."), "通过电子邮件发送");
        assert_eq!(normalize_menu_label("属性(R)"), "属性");
        assert_eq!(normalize_menu_label("Cut\tCtrl+X"), "Cut");
        assert_eq!(normalize_menu_label("  复制(&C)  "), "复制");
        assert_eq!(normalize_menu_label(""), "");
    }

    #[test]
    fn v21017_open_and_properties_are_locked_and_core_defaults_are_trimmed() {
        for locked in ["打开", "打开(&O)", "属性", "属性(R)", "Open", "Properties"] {
            assert!(is_locked_item(locked), "{locked} must be locked");
        }
        for core in ["复制", "粘贴", "剪切", "删除", "重命名", "打开文件所在的位置", "Copy"] {
            assert!(!is_locked_item(core));
            assert!(default_visible_for(core), "{core} must be default-visible");
        }
        for low in ["打开方式", "发送到", "授予访问权限", "还原以前的版本", "包含到库中", "压缩到 ZIP 文件", "共享"] {
            assert!(!is_locked_item(low));
            assert!(!default_visible_for(low), "{low} must default hidden");
        }
    }

    #[test]
    fn v21017_hidden_positions_never_remove_locked_or_separators() {
        let items = vec![
            (0, "打开".to_string()),
            (1, "".to_string()),
            (2, "打开方式".to_string()),
            (3, "复制".to_string()),
            (4, "属性".to_string()),
        ];
        let hidden = hidden_positions(&items);
        assert_eq!(hidden, vec![2]);
        assert!(!hidden.contains(&0));
        assert!(!hidden.contains(&4));
    }

    #[test]
    fn v21017_visibility_overrides_drive_hidden_positions_and_locked_cannot_hide() {
        // Use a unique isolated test label set to avoid cross-test state noise.
        let label = "测试低频项-v21017";
        assert!(!is_item_visible(label));
        assert!(set_visibility(label, true));
        assert!(is_item_visible(label));
        let items = vec![(0, label.to_string()), (1, "打开".to_string())];
        assert!(hidden_positions(&items).is_empty());
        assert!(set_visibility(label, false));
        assert_eq!(hidden_positions(&items), vec![0]);
        assert!(!set_visibility("打开", false));
        assert!(is_item_visible("打开"));
        assert!(!set_visibility("属性", false));
        assert!(is_item_visible("属性"));
    }
}
