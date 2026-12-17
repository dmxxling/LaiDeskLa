use std::collections::HashMap;
use std::path::PathBuf;

/// A shortcut entry used by duplicate detection.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ShortcutRecord {
    pub path: PathBuf,
    pub display: String,
    pub target: String,
    pub arguments: String,
    pub is_desktop: bool,
}

/// Group shortcuts that point to the same target with the same arguments.
///
/// Target paths are compared case-insensitively, with either slash style
/// accepted and trailing slashes ignored. Arguments are compared after
/// trimming whitespace. Empty targets are ignored. Each path occurs at most
/// once in the returned groups. Within each group desktop entries come first;
/// all other entries retain their input order. Consumers can therefore treat
/// the first item in each group as the default deletion candidate.
pub fn duplicate_groups(records: Vec<ShortcutRecord>) -> Vec<Vec<ShortcutRecord>> {
    let mut unique: Vec<ShortcutRecord> = Vec::with_capacity(records.len());
    let mut paths = HashMap::<String, usize>::new();

    for record in records {
        let path_key = normalize_path(&record.path.to_string_lossy());
        if let Some(&index) = paths.get(&path_key) {
            // Prefer the desktop copy when duplicate records describe the same
            // path, while still keeping that path represented only once.
            if record.is_desktop && !unique[index].is_desktop {
                unique[index] = record;
            }
            continue;
        }
        paths.insert(path_key, unique.len());
        unique.push(record);
    }

    let mut groups = Vec::<Vec<ShortcutRecord>>::new();
    let mut group_indices = HashMap::<(String, String), usize>::new();

    for record in unique {
        let target = normalize_path(&record.target);
        if target.is_empty() {
            continue;
        }
        let key = (target, record.arguments.trim().to_owned());
        let index = *group_indices.entry(key).or_insert_with(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        groups[index].push(record);
    }

    groups
        .into_iter()
        .filter(|group| group.len() >= 2)
        .map(|mut group| {
            if let Some(desktop_index) = group.iter().position(|record| record.is_desktop) {
                if desktop_index != 0 {
                    let desktop = group.remove(desktop_index);
                    group.insert(0, desktop);
                }
            }
            group
        })
        .collect()
}

fn normalize_path(value: &str) -> String {
    let mut normalized = value.trim().replace('\\', "/").to_lowercase();
    while normalized.len() > 1 && normalized.ends_with('/') {
        normalized.pop();
    }
    normalized
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(path: &str, target: &str, arguments: &str, is_desktop: bool) -> ShortcutRecord {
        ShortcutRecord {
            path: PathBuf::from(path),
            display: path.to_owned(),
            target: target.to_owned(),
            arguments: arguments.to_owned(),
            is_desktop,
        }
    }

    #[test]
    fn groups_same_target_and_trimmed_arguments() {
        let groups = duplicate_groups(vec![
            record("a.lnk", r"C:\Apps\ExampleApp.exe", "  --profile work  ", false),
            record("b.lnk", "c:/apps/exampleapp.exe", "--profile work", false),
        ]);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].len(), 2);
    }

    #[test]
    fn different_arguments_are_not_duplicates() {
        let groups = duplicate_groups(vec![
            record("a.lnk", r"C:\Apps\ExampleApp.exe", "--profile work", false),
            record("b.lnk", r"C:\Apps\ExampleApp.exe", "--profile personal", false),
        ]);
        assert!(groups.is_empty());
    }

    #[test]
    fn empty_targets_are_excluded() {
        let groups = duplicate_groups(vec![
            record("a.lnk", "   ", "", false),
            record("b.lnk", "", "", false),
            record("c.lnk", "C:/Apps/ExampleApp.exe", "", false),
        ]);
        assert!(groups.is_empty());
    }

    #[test]
    fn desktop_entry_is_first_and_other_entries_keep_order() {
        let groups = duplicate_groups(vec![
            record("first.lnk", "C:/Apps/ExampleApp.exe", "", false),
            record("desktop.lnk", "c:\\apps\\exampleapp.exe", "", true),
            record("last.lnk", "C:/APPS/EXAMPLEAPP.EXE/", "", false),
        ]);
        assert_eq!(groups.len(), 1);
        assert_eq!(
            groups[0]
                .iter()
                .map(|entry| entry.path.to_string_lossy().into_owned())
                .collect::<Vec<_>>(),
            vec!["desktop.lnk", "first.lnk", "last.lnk"]
        );
    }

    #[test]
    fn path_normalization_is_case_and_slash_insensitive() {
        let groups = duplicate_groups(vec![
            record(r"C:\Links\One.lnk", r"C:\Apps\ExampleApp.exe\\", "", false),
            record("c:/links/one.lnk", "c:/apps/exampleapp.exe", "", false),
            record("other.lnk", "C:/Apps/ExampleApp.exe", "", false),
        ]);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].len(), 2);
        assert_eq!(groups[0][0].path, PathBuf::from(r"C:\Links\One.lnk"));
    }

    #[test]
    fn single_items_do_not_enter_results() {
        let groups = duplicate_groups(vec![
            record("only.lnk", "C:/Apps/ExampleApp.exe", "--one", false),
            record("other.lnk", "C:/Apps/Other.exe", "", false),
        ]);
        assert!(groups.is_empty());
    }
}
