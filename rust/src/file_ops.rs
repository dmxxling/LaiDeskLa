//! Non-destructive filesystem operations used by LaiDeskLa 来桌面啦.
//!
//! This module deliberately does not implement permanent deletion.  Callers receive
//! the actual destination chosen for every successful copy or move.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The operation requested by [`execute`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileOperation {
    Copy,
    Move,
}

/// Source and actual destination of a completed operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileOperationResult {
    pub source: PathBuf,
    pub destination: PathBuf,
}

/// Creates the conventional conflict name, preserving a file extension.
///
/// Hidden names such as `.profile` have no extension and become `.profile (2)`;
/// `.config.json` becomes `.config (2).json`. Directory callers should pass
/// `is_directory = true`, so dots in directory names are never treated as an
/// extension.
#[must_use]
pub fn conflict_name(name: &str, index: u32, is_directory: bool) -> String {
    assert!(index >= 2, "conflict indexes start at 2");
    if is_directory {
        return format!("{name} ({index})");
    }

    let extension = Path::new(name)
        .extension()
        .filter(|_| !name.starts_with('.') || name[1..].contains('.'))
        .map(|ext| format!(".{}", ext.to_string_lossy()));
    match extension {
        Some(ext) => {
            let stem_len = name.len() - ext.len();
            format!("{} ({index}){ext}", &name[..stem_len])
        }
        None => format!("{name} ({index})"),
    }
}

/// Pure conflict-name selection for callers that already have a directory listing.
/// Comparison is case-insensitive, matching Windows filesystem behavior.
#[must_use]
pub fn unique_name(name: &str, occupied: &[&str], is_directory: bool) -> String {
    if !occupied.iter().any(|item| item.eq_ignore_ascii_case(name)) {
        return name.to_owned();
    }
    (2..)
        .map(|index| conflict_name(name, index, is_directory))
        .find(|candidate| {
            !occupied
                .iter()
                .any(|item| item.eq_ignore_ascii_case(candidate))
        })
        .expect("infinite conflict-name iterator cannot be exhausted")
}

/// Copies `source` into `destination_dir`, never replacing an existing entry.
pub fn copy_into(
    source: impl AsRef<Path>,
    destination_dir: impl AsRef<Path>,
) -> io::Result<FileOperationResult> {
    execute(FileOperation::Copy, source, destination_dir)
}

/// Moves `source` into `destination_dir`, never replacing an existing entry.
/// A failed rename is treated as a possible cross-volume move: the source is
/// copied completely first, and is removed only after copying succeeds.
pub fn move_into(
    source: impl AsRef<Path>,
    destination_dir: impl AsRef<Path>,
) -> io::Result<FileOperationResult> {
    execute(FileOperation::Move, source, destination_dir)
}

/// Executes a copy or move into a directory and returns the selected destination.
pub fn execute(
    operation: FileOperation,
    source: impl AsRef<Path>,
    destination_dir: impl AsRef<Path>,
) -> io::Result<FileOperationResult> {
    execute_with_rename(operation, source.as_ref(), destination_dir.as_ref(), true)
}

fn execute_with_rename(
    operation: FileOperation,
    source: &Path,
    destination_dir: &Path,
    try_rename: bool,
) -> io::Result<FileOperationResult> {
    let source = source.to_path_buf();
    let metadata = fs::symlink_metadata(&source)?;
    let is_directory = metadata.is_dir();
    fs::create_dir_all(destination_dir)?;

    // Moving an item into its current parent is already complete.
    if operation == FileOperation::Move {
        if let Some(parent) = source.parent() {
            if same_path(parent, destination_dir) {
                return Ok(FileOperationResult {
                    source: source.clone(),
                    destination: source,
                });
            }
        }
        if is_directory && is_self_or_descendant(&source, destination_dir) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "cannot move a directory into itself",
            ));
        }
    } else if is_directory && is_self_or_descendant(&source, destination_dir) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "cannot copy a directory into itself",
        ));
    }

    let destination = unique_destination(&source, destination_dir, is_directory)?;
    match operation {
        FileOperation::Copy => copy_entry(&source, &destination, is_directory)?,
        FileOperation::Move if try_rename => match fs::rename(&source, &destination) {
            Ok(()) => {}
            Err(_) => {
                copy_entry(&source, &destination, is_directory)?;
                remove_source_after_copy(&source, is_directory)?;
            }
        },
        FileOperation::Move => {
            copy_entry(&source, &destination, is_directory)?;
            remove_source_after_copy(&source, is_directory)?;
        }
    }
    Ok(FileOperationResult {
        source,
        destination,
    })
}

fn unique_destination(
    source: &Path,
    destination_dir: &Path,
    is_directory: bool,
) -> io::Result<PathBuf> {
    let name = source
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "source has no file name"))?;
    let name = name.to_string_lossy();
    let mut candidate = destination_dir.join(name.as_ref());
    if !candidate.exists() {
        return Ok(candidate);
    }
    for index in 2.. {
        candidate = destination_dir.join(conflict_name(&name, index, is_directory));
        if !candidate.exists() {
            return Ok(candidate);
        }
    }
    unreachable!()
}

fn copy_entry(source: &Path, destination: &Path, is_directory: bool) -> io::Result<()> {
    if is_directory {
        copy_directory(source, destination)
    } else {
        // create_new is intentional: even a race after name selection cannot overwrite.
        let mut input = fs::File::open(source)?;
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(destination)?;
        io::copy(&mut input, &mut output)?;
        Ok(())
    }
}

fn copy_directory(source: &Path, destination: &Path) -> io::Result<()> {
    fs::create_dir(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let child_source = entry.path();
        let child_destination = destination.join(entry.file_name());
        let child_is_directory = entry.file_type()?.is_dir();
        copy_entry(&child_source, &child_destination, child_is_directory)?;
    }
    Ok(())
}

fn remove_source_after_copy(source: &Path, is_directory: bool) -> io::Result<()> {
    if is_directory {
        fs::remove_dir_all(source)
    } else {
        fs::remove_file(source)
    }
}

fn same_path(left: &Path, right: &Path) -> bool {
    normalized(left) == normalized(right)
}

fn is_self_or_descendant(source: &Path, destination: &Path) -> bool {
    let source = normalized(source);
    let destination = normalized(destination);
    destination == source || destination.starts_with(&(source + std::path::MAIN_SEPARATOR_STR))
}

fn normalized(path: &Path) -> String {
    let path = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let text = path
        .to_string_lossy()
        .trim_end_matches(std::path::MAIN_SEPARATOR)
        .to_owned();
    if cfg!(windows) {
        text.to_lowercase()
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir(PathBuf);
    impl TempDir {
        fn new() -> Self {
            let suffix = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!("laideskla-file-ops-{suffix}"));
            fs::create_dir(&path).unwrap();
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
    fn conflict_names_preserve_extensions_and_hidden_names() {
        assert_eq!(conflict_name("name.ext", 2, false), "name (2).ext");
        assert_eq!(conflict_name("folder", 2, true), "folder (2)");
        assert_eq!(conflict_name("folder.name", 2, true), "folder.name (2)");
        assert_eq!(conflict_name(".profile", 2, false), ".profile (2)");
        assert_eq!(conflict_name(".config.json", 2, false), ".config (2).json");
        assert_eq!(
            unique_name("a.txt", &["A.TXT", "a (2).txt"], false),
            "a (3).txt"
        );
    }

    #[test]
    fn copy_and_move_never_overwrite_file() {
        let temp = TempDir::new();
        let source_dir = temp.path().join("source");
        let target_dir = temp.path().join("target");
        fs::create_dir_all(&source_dir).unwrap();
        fs::create_dir_all(&target_dir).unwrap();
        let source = source_dir.join("report.txt");
        fs::write(&source, "new").unwrap();
        fs::write(target_dir.join("report.txt"), "old").unwrap();

        let copied = copy_into(&source, &target_dir).unwrap();
        assert_eq!(copied.destination.file_name().unwrap(), "report (2).txt");
        assert_eq!(fs::read(target_dir.join("report.txt")).unwrap(), b"old");
        let moved = move_into(&source, &target_dir).unwrap();
        assert_eq!(moved.destination.file_name().unwrap(), "report (3).txt");
        assert!(!source.exists());
        assert_eq!(fs::read(moved.destination).unwrap(), b"new");
    }

    #[test]
    fn directory_conflict_and_nested_copy_are_safe() {
        let temp = TempDir::new();
        let source = temp.path().join("folder.name");
        let target = temp.path().join("target");
        fs::create_dir_all(source.join("nested")).unwrap();
        fs::create_dir_all(&target).unwrap();
        fs::write(source.join("nested/data.bin"), b"payload").unwrap();
        fs::create_dir(target.join("folder.name")).unwrap();
        fs::write(target.join("folder.name/existing"), b"keep").unwrap();
        let result = copy_into(&source, &target).unwrap();
        assert_eq!(result.destination.file_name().unwrap(), "folder.name (2)");
        assert!(source.exists());
        assert_eq!(
            fs::read(target.join("folder.name/existing")).unwrap(),
            b"keep"
        );
        assert_eq!(
            fs::read(result.destination.join("nested/data.bin")).unwrap(),
            b"payload"
        );
    }

    #[test]
    fn failed_rename_fallback_copies_before_removing_source() {
        let temp = TempDir::new();
        let source = temp.path().join("source.bin");
        let target = temp.path().join("target");
        fs::write(&source, b"safe").unwrap();
        fs::create_dir(&target).unwrap();
        let result = execute_with_rename(FileOperation::Move, &source, &target, false).unwrap();
        assert!(!source.exists());
        assert_eq!(fs::read(result.destination).unwrap(), b"safe");

        let source_dir = temp.path().join("dir");
        fs::create_dir(&source_dir).unwrap();
        fs::write(source_dir.join("item"), b"item").unwrap();
        let bad_target = temp.path().join("bad-target");
        fs::write(&bad_target, b"not a directory").unwrap();
        assert!(execute_with_rename(FileOperation::Move, &source_dir, &bad_target, false).is_err());
        assert!(source_dir.join("item").exists());
    }
}
