use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The numeric identity of a partition within a block.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct PartitionId {
    pub block: u8,
    pub sub: u32,
}

impl PartitionId {
    pub fn new(block: u8, sub: u32) -> Option<Self> {
        if (1..=5).contains(&block) && sub > 0 {
            Some(Self { block, sub })
        } else {
            None
        }
    }
}

impl std::fmt::Display for PartitionId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}.{}", self.block, self.sub)
    }
}

/// A valid numbered partition directory and its display title.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Partition {
    pub id: PartitionId,
    pub title: String,
    pub path: PathBuf,
}

/// Parse a directory name in the form `{block}.{sub}.{display}`.
///
/// The display portion is allowed to contain further dots. The returned title
/// is not trimmed, so a caller can preserve the directory name exactly.
pub fn parse_partition_name(name: &str) -> Option<(PartitionId, String)> {
    let mut pieces = name.splitn(3, '.');
    let block = pieces.next()?.parse::<u8>().ok()?;
    let sub = pieces.next()?.parse::<u32>().ok()?;
    let title = pieces.next()?;
    let id = PartitionId::new(block, sub)?;
    if title.is_empty() {
        None
    } else {
        Some((id, title.to_owned()))
    }
}

/// Parse the numeric partition ID from a complete numbered directory name.
pub fn parse_partition_id(name: &str) -> Option<PartitionId> {
    parse_partition_name(name).map(|(id, _)| id)
}

/// Parse the display title from a complete numbered directory name.
pub fn parse_partition_title(name: &str) -> Option<String> {
    parse_partition_name(name).map(|(_, title)| title)
}

/// Scan direct child directories of `root` belonging to `block`.
///
/// Invalid names, files, and entries belonging to another block are ignored.
/// Valid results are ordered by their numeric sub number, then by path for a
/// deterministic order when duplicate sub numbers are present.
pub fn scan_block(root: &Path, block: u8) -> io::Result<Vec<Partition>> {
    if !(1..=5).contains(&block) {
        return Ok(Vec::new());
    }

    let mut partitions = Vec::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some((id, title)) = parse_partition_name(&name) else {
            continue;
        };
        if id.block == block {
            partitions.push(Partition {
                id,
                title,
                path: entry.path(),
            });
        }
    }
    partitions.sort_by(|left, right| {
        left.id
            .sub
            .cmp(&right.id.sub)
            .then_with(|| left.path.cmp(&right.path))
    });
    Ok(partitions)
}

/// Scan the root directory once and return the numbered partitions of each
/// requested block, in the same order as `blocks`. Startup and the once-a-
/// second refresh need blocks 2..=5; doing one `read_dir` instead of four
/// removes three redundant directory enumerations from the first frame path.
pub fn scan_blocks(root: &Path, blocks: &[u8]) -> io::Result<Vec<Vec<Partition>>> {
    let mut groups: Vec<Vec<Partition>> = vec![Vec::new(); blocks.len()];
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some((id, title)) = parse_partition_name(&name) else {
            continue;
        };
        if let Some(index) = blocks.iter().position(|block| *block == id.block) {
            groups[index].push(Partition {
                id,
                title,
                path: entry.path(),
            });
        }
    }
    for group in &mut groups {
        group.sort_by(|left, right| {
            left.id
                .sub
                .cmp(&right.id.sub)
                .then_with(|| left.path.cmp(&right.path))
        });
    }
    Ok(groups)
}

/// Return the smallest numeric sub number for a block, if one exists.
pub fn smallest_sub_number(root: &Path, block: u8) -> io::Result<Option<u32>> {
    Ok(scan_block(root, block)?
        .into_iter()
        .map(|partition| partition.id.sub)
        .min())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("system clock before Unix epoch")
                .as_nanos();
            let path = std::env::temp_dir().join(format!("laideskla-partitions-{nonce}"));
            fs::create_dir(&path).expect("create temporary test directory");
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn ignores_un_numbered_names() {
        assert_eq!(parse_partition_name("工作区"), None);
        assert_eq!(parse_partition_name("x.1.标题"), None);
        assert_eq!(parse_partition_name("6.1.标题"), None);
    }

    #[test]
    fn preserves_display_names_with_multiple_dots() {
        let (id, title) = parse_partition_name("5.2.项目.归档.v2").unwrap();
        assert_eq!(id, PartitionId { block: 5, sub: 2 });
        assert_eq!(title, "项目.归档.v2");
        assert_eq!(
            parse_partition_title("5.2.项目.归档.v2").as_deref(),
            Some("项目.归档.v2")
        );
        assert_eq!(
            parse_partition_id("5.2.项目.归档.v2"),
            Some(PartitionId { block: 5, sub: 2 })
        );
    }

    #[test]
    fn sorts_by_numeric_sub_number_and_finds_smallest() {
        let temp = TempDir::new();
        for name in ["5.10.十", "5.2.二", "5.1.一"] {
            fs::create_dir(temp.path().join(name)).unwrap();
        }
        let partitions = scan_block(temp.path(), 5).unwrap();
        assert_eq!(
            partitions
                .iter()
                .map(|item| item.id.sub)
                .collect::<Vec<_>>(),
            vec![1, 2, 10]
        );
        assert_eq!(smallest_sub_number(temp.path(), 5).unwrap(), Some(1));
    }

    #[test]
    fn scans_directories_only() {
        let temp = TempDir::new();
        fs::create_dir(temp.path().join("5.1.目录")).unwrap();
        fs::write(temp.path().join("5.2.文件"), b"not a directory").unwrap();
        fs::create_dir_all(temp.path().join("nested/5.3.嵌套")).unwrap();
        assert_eq!(scan_block(temp.path(), 5).unwrap().len(), 1);
    }

    #[test]
    fn scan_blocks_matches_individual_block_scans_in_one_pass() {
        let temp = TempDir::new();
        for name in [
            "2.2.工具二",
            "2.1.工具一",
            "3.1.文档",
            "4.1.影音",
            "5.1.工作",
            "5.2.工作二",
            "6.1.越界",
        ] {
            fs::create_dir(temp.path().join(name)).unwrap();
        }
        let grouped = scan_blocks(temp.path(), &[2, 3, 4, 5]).unwrap();
        assert_eq!(grouped.len(), 4);
        for (index, block) in [2u8, 3, 4, 5].into_iter().enumerate() {
            let single = scan_block(temp.path(), block).unwrap();
            assert_eq!(grouped[index], single, "block {block}");
        }
        assert_eq!(grouped[0][0].title, "工具一");
        assert_eq!(grouped[3].len(), 2);
    }

    #[test]
    fn rejects_invalid_numbers_and_empty_titles() {
        for name in [
            "0.1.标题",
            "6.1.标题",
            "5.0.标题",
            "5.-1.标题",
            "5.1.",
            "5..标题",
            ".1.标题",
        ] {
            assert_eq!(
                parse_partition_name(name),
                None,
                "unexpectedly accepted {name}"
            );
        }
    }
}
