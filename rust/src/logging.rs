use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::sync::{Mutex, OnceLock};

pub const MAX_UI_LOG_BYTES: u64 = 1024 * 1024;
static LOG_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

pub fn append_timestamped(path: &Path, timestamp: &str, message: &str) -> io::Result<()> {
    append_with_limit(path, timestamp, message, MAX_UI_LOG_BYTES)
}

fn append_with_limit(
    path: &Path,
    timestamp: &str,
    message: &str,
    max_bytes: u64,
) -> io::Result<()> {
    let _guard = LOG_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
    }

    let line = format!("[{timestamp}] {message}\n").into_bytes();
    let current_len = match fs::metadata(path) {
        Ok(metadata) => metadata.len(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => 0,
        Err(error) => return Err(error),
    };
    if current_len > 0 && current_len.saturating_add(line.len() as u64) > max_bytes {
        rotate_one_file(path)?;
    }

    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(&line)?;
    file.flush()?;
    Ok(())
}

fn rotate_one_file(path: &Path) -> io::Result<()> {
    let file_name = path.file_name().unwrap_or_default().to_string_lossy();
    let rotated = path.with_file_name(format!("{file_name}.1"));
    if rotated.exists() {
        fs::remove_file(&rotated)?;
    }
    fs::rename(path, rotated)
}

#[cfg(test)]
mod tests {
    use super::append_with_limit;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temporary_log_path() -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("laideskla-ui-log-{nonce}"));
        fs::create_dir_all(&dir).unwrap();
        dir.join("LaiDeskLa-rust-ui.log")
    }

    #[test]
    fn timestamped_log_rotates_one_previous_file_at_size_limit() {
        let path = temporary_log_path();
        const TEST_LIMIT: u64 = 64;
        let original = vec![b'x'; TEST_LIMIT as usize];
        fs::write(&path, &original).unwrap();

        append_with_limit(&path, "2026-12-17 23:00:00.000", "first event", TEST_LIMIT).unwrap();
        let rotated = path.with_file_name("LaiDeskLa-rust-ui.log.1");
        assert_eq!(fs::read(&rotated).unwrap(), original);
        let first_current = fs::read_to_string(&path).unwrap();
        assert_eq!(first_current, "[2026-12-17 23:00:00.000] first event\n");
        assert!(fs::metadata(&path).unwrap().len() <= TEST_LIMIT);

        append_with_limit(&path, "2026-12-17 23:00:01.000", "second event", TEST_LIMIT).unwrap();
        assert_eq!(fs::read_to_string(&rotated).unwrap(), first_current);
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "[2026-12-17 23:00:01.000] second event\n"
        );
        assert!(fs::metadata(&path).unwrap().len() <= TEST_LIMIT);
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
