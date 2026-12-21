pub mod config;
pub mod file_ops;
pub mod geometry;
pub mod icon_repair;
pub mod layout;
pub mod logging;
pub mod messages;
pub mod monitor;
pub mod native_zone;
pub mod partitions;
pub mod pill_board;
pub mod recovery;
pub mod search;
pub mod settings_layout;
pub mod shortcuts;
pub mod ui_watchdog;

use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Compile-time version label (`v` + `Cargo.toml` version), e.g. `v2.10.11`.
/// Shared by the binary (status bar / settings) and the library layout code
/// that reserves the status-bar version slot (`monitor::bar`).
pub const VERSION_LABEL: &str = concat!("v", env!("CARGO_PKG_VERSION"));

/// Returns the number of complete icon rows that fit under the legacy C# rule.
pub fn visible_grid_rows(box_height_dip: f64, cell_height_dip: f64) -> usize {
    if !box_height_dip.is_finite() || !cell_height_dip.is_finite() || cell_height_dip <= 0.0 {
        return 0;
    }
    ((box_height_dip.max(0.0) + 14.0) / cell_height_dip).floor() as usize
}

/// Deterministic, filesystem-only-in-temporary-directory compatibility check.
pub fn selftest() -> Result<(), String> {
    let fixture = json!({
        "layoutVersion": 6,
        "showTopBar": true,
        "useShellViews": false,
        "legacyUnknownOption": { "keep": [1, "two", true] },
        "proxyConfiguration": { "enabled": true, "profile": "3.4" },
        "fences": [
            { "id": "zone-2", "title": "游戏", "folderPath": "C:\\Users\\example\\OneDrive\\文档\\桌面\\2.1.游戏", "block": 2, "sub": 1, "locked": false, "hidden": false, "itemPositions": {}, "subPositions": {} },
            {
                "id": "zone-5", "title": "工作分区",
                "folderPath": "C:\\Users\\example\\OneDrive\\文档\\桌面\\5.1.工作分区",
                "block": 5, "sub": 1, "locked": true, "hidden": false,
                "itemPositions": { "report.docx": "0,0" },
                "subPositions": { "1": { "report.docx": "0,0" } },
                "futureFenceField": { "enabled": true }
            }
        ]
    });
    let document = config::ConfigDocument::from_value(fixture.clone());
    let workspace = document
        .workspace()
        .ok_or_else(|| "block 5 workspace missing".to_owned())?;
    if workspace.title != "工作分区" || !workspace.path.to_string_lossy().contains("5.1.") {
        return Err("block 5 workspace metadata mismatch".to_owned());
    }
    let path = temp_dir()?;
    let src = path.join("source");
    let dst = path.join("destination");
    fs::create_dir_all(&src).map_err(err)?;
    fs::create_dir_all(&dst).map_err(err)?;
    let original = src.join("report.txt");
    fs::write(&original, b"new data").map_err(err)?;
    fs::write(dst.join("report.txt"), b"keep existing").map_err(err)?;
    let copied = file_ops::copy_into(&original, &dst).map_err(err)?;
    let copied_bytes = fs::read(&copied.destination).map_err(err)?;
    let move_source = src.join("move.me");
    fs::write(&move_source, b"move data").map_err(err)?;
    let moved = file_ops::move_into(&move_source, &dst).map_err(err)?;
    let source_dir = src.join("folder");
    fs::create_dir(&source_dir).map_err(err)?;
    fs::write(source_dir.join("child.txt"), b"child").map_err(err)?;
    let copied_dir = file_ops::copy_into(&source_dir, &dst).map_err(err)?;
    fs::write(path.join("desktop.ini"), b"hidden metadata").map_err(err)?;
    fs::create_dir(path.join("z-dir")).map_err(err)?;
    fs::write(path.join("A.txt"), b"a").map_err(err)?;

    let mut update_doc = config::ConfigDocument::from_value(fixture.clone());
    update_doc.update_fence(
        5,
        2,
        "网络代理",
        Path::new("C:/tmp/5.2.网络代理"),
        true,
        false,
    );
    let positions = [("settings.lnk".to_owned(), "3,1".to_owned())]
        .into_iter()
        .collect();
    update_doc.set_item_positions(5, 2, &positions);
    let encoded = serde_json::to_value(update_doc.as_value()).map_err(err)?;
    let fences = update_doc.fences();
    let children = config::list_workspace_entries(&path);
    let shortcut_groups = shortcuts::duplicate_groups(vec![
        shortcuts::ShortcutRecord {
            path: PathBuf::from("fence-copy.lnk"),
            display: "fence-copy".into(),
            target: r"C:\Apps\AppA.exe".into(),
            arguments: " --profile work ".into(),
            is_desktop: false,
        },
        shortcuts::ShortcutRecord {
            path: PathBuf::from("desktop-copy.lnk"),
            display: "desktop-copy".into(),
            target: "c:/apps/appa.exe".into(),
            arguments: "--profile work".into(),
            is_desktop: true,
        },
    ]);
    let checks: [(&str, bool); 25] = [
        (
            "complete JSON tree retained",
            document.as_value() == &fixture,
        ),
        ("block 5 is selected", workspace.title == "工作分区"),
        (
            "numbered display title parsed",
            config::folder_display_name("C:/5.2.网络代理").as_deref() == Some("网络代理"),
        ),
        (
            "invalid numbered title rejected",
            config::folder_display_name("C:/无编号").is_none(),
        ),
        (
            "block id parser",
            partitions::parse_partition_id("5.3.项目.归档")
                .is_some_and(|id| id.block == 5 && id.sub == 3),
        ),
        (
            "empty title rejected",
            partitions::parse_partition_name("5.1.").is_none(),
        ),
        (
            "duplicate shortcut grouping keeps desktop first",
            shortcut_groups.len() == 1 && shortcut_groups[0][0].is_desktop,
        ),
        (
            "file collision suffix",
            file_ops::conflict_name("report.txt", 2, false) == "report (2).txt",
        ),
        (
            "directory collision suffix",
            file_ops::conflict_name("my.folder", 2, true) == "my.folder (2)",
        ),
        (
            "hidden filename suffix",
            file_ops::conflict_name(".profile", 2, false) == ".profile (2)",
        ),
        ("copy content verified", copied_bytes == b"new data"),
        ("copy retains source", original.exists()),
        (
            "copy never overwrites existing file",
            fs::read(dst.join("report.txt")).ok().as_deref() == Some(&b"keep existing"[..]),
        ),
        ("move removes source", !move_source.exists()),
        ("move target exists", moved.destination.exists()),
        (
            "copy nested directory",
            fs::read(copied_dir.destination.join("child.txt"))
                .ok()
                .as_deref()
                == Some(&b"child"[..]),
        ),
        (
            "shortcut display strips .lnk",
            config::display_entry_name("AppA.lnk") == "AppA",
        ),
        (
            "internet shortcut display strips .url",
            config::display_entry_name("web.url") == "web",
        ),
        (
            "normal filenames keep extension",
            config::display_entry_name("report.docx") == "report.docx",
        ),
        (
            "desktop.ini omitted",
            !children
                .iter()
                .any(|item| item.name.eq_ignore_ascii_case("desktop.ini")),
        ),
        (
            "folders ordered before files",
            children.first().is_some_and(|item| item.is_dir),
        ),
        (
            "updated binding reflected",
            fences.iter().any(|fence| {
                fence.block == 5 && fence.sub == 2 && fence.title == "网络代理" && fence.hidden
            }),
        ),
        (
            "item positions updated",
            encoded["fences"][1]["itemPositions"]["settings.lnk"] == "3,1",
        ),
        (
            "per-sub positions updated",
            encoded["fences"][1]["subPositions"]["2"]["settings.lnk"] == "3,1",
        ),
        (
            "visible row rounding fits 9 rows",
            visible_grid_rows(878.0, 98.7) == 9,
        ),
    ];
    let failed: Vec<_> = checks
        .iter()
        .filter(|(_, passed)| !passed)
        .map(|(name, _)| *name)
        .collect();
    let _ = fs::remove_dir_all(&path);
    if failed.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{} of 25 checks failed: {}",
            failed.len(),
            failed.join(", ")
        ))
    }
}

fn temp_dir() -> Result<PathBuf, String> {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(err)?
        .as_nanos();
    let path = std::env::temp_dir().join(format!("laideskla-selftest-{nonce}"));
    fs::create_dir(&path).map_err(err)?;
    Ok(path)
}

fn err(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[cfg(test)]
mod tests {
    use super::config::{folder_display_name, ConfigDocument};
    use super::{selftest, visible_grid_rows};
    use serde_json::json;

    #[test]
    fn preserves_all_v143_and_unknown_fields() {
        let original = json!({
            "layoutVersion": 6, "showTopBar": false, "iconEnforce": false,
            "showZoneOverlay": false, "futureOption": { "nested": ["a", 7, null] },
            "fences": [{ "block": 5, "sub": 2, "locked": true, "title": "旧标题",
                "folderPath": "C:\\OneDrive\\文档\\桌面\\5.2.网络代理", "hidden": false,
                "itemPositions": { "settings.lnk": "3,1" },
                "subPositions": { "2": { "settings.lnk": "3,1" } }, "items": [],
                "futureFenceField": { "revision": 9 } }]
        });
        let document = ConfigDocument::from_value(original.clone());
        assert_eq!(serde_json::to_value(document.as_value()).unwrap(), original);
        let workspace = document.workspace().unwrap();
        assert_eq!(workspace.title, "网络代理");
        assert!(workspace.path.to_string_lossy().contains("5.2."));
        assert!(document.fence(5).unwrap().locked);
    }

    #[test]
    fn dividers_default_on_and_toggle_persists_in_tree() {
        let mut document = ConfigDocument::from_value(json!({ "showZoneOverlay": false }));
        assert!(document.show_dividers());
        document.set_show_dividers(false);
        assert!(!document.show_dividers());
        assert_eq!(document.as_value()["showDividers"], json!(false));
        // Legacy overlay field untouched.
        assert_eq!(document.as_value()["showZoneOverlay"], json!(false));
    }

    #[test]
    fn extracts_display_name_from_numbered_folder() {
        assert_eq!(
            folder_display_name(r"C:\\OneDrive\\文档\\桌面\\5.3.项目.归档").as_deref(),
            Some("项目.归档")
        );
        assert_eq!(
            folder_display_name(r"C:\\OneDrive\\文档\\桌面\\无编号"),
            None
        );
    }

    #[test]
    fn only_selects_block_five() {
        let document = ConfigDocument::from_value(json!({ "fences": [
            { "block": 4, "folderPath": "four", "title": "中下" },
            { "block": 5, "folderPath": "five", "title": "工作区" }
        ] }));
        assert_eq!(document.workspace().unwrap().path.to_string_lossy(), "five");
    }

    #[test]
    fn v143_selftest_passes_all_checks() {
        selftest().unwrap();
    }

    #[test]
    fn visible_rows_follow_legacy_padding_rule() {
        assert_eq!(visible_grid_rows(878.0, 98.7), 9);
        assert_eq!(visible_grid_rows(387.8, 98.7), 4);
        assert_eq!(visible_grid_rows(490.2, 98.7), 5);
    }
}
