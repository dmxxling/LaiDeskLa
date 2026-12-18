//! System monitor: background sampling of network / CPU / memory / disk / GPU for the
//! top bar. Ported from `monitor-prototype` v0.2 (same Win32 paths), reshaped so the
//! sampling thread never touches the UI thread and the bar only reads a snapshot.
//!
//! Layout of the module:
//! - [`model`]: snapshot data (plain Rust, unit-tested on any host)
//! - [`net`]: `GetIfTable2` counters plus the v0.2 filter that removed the 7×
//!   inflation from NDIS filter-driver interfaces
//! - [`sysinfo`]: `GetSystemTimes` / `GlobalMemoryStatusEx` / drive space
//! - [`pdh`]: disk read/write/activity and GPU 3D engine utilisation
//! - [`nvml`]: GPU temperature via a dynamically loaded `nvml.dll`
//! - [`disk_temp`]: per-physical-disk temperature over `IOCTL_STORAGE_QUERY_PROPERTY`
//! - [`aggregate`]: pure folding of per-process GPU engine instances
//! - [`bar`]: the 28 DIP single line and its width-based degradation
//! - [`collector`]: the sampling loop (`cfg(windows)` only)
//!
//! The UI never samples: it posts [`WM_MONITOR_UPDATE`] to itself from the sampling
//! thread and paints whatever [`latest`] holds.

pub mod acpi_temp;
pub mod aggregate;
pub mod bar;
pub mod disk_temp;
pub mod model;
pub mod net;

#[cfg(windows)]
pub mod collector;
#[cfg(windows)]
pub mod dxgi;
#[cfg(windows)]
pub mod nvml;
#[cfg(windows)]
pub mod pdh;
#[cfg(windows)]
pub mod sysinfo;

#[cfg(windows)]
pub use collector::{spawn, MonitorThread};

/// Posted by the sampling thread to the top-bar window when a fresh snapshot is ready.
/// Defined with the other private window messages in [`crate::messages`].
pub use crate::messages::WM_MONITOR_UPDATE;

use std::sync::{Mutex, OnceLock};

use model::Snapshot;

fn latest_cell() -> &'static Mutex<Snapshot> {
    static LATEST: OnceLock<Mutex<Snapshot>> = OnceLock::new();
    LATEST.get_or_init(|| Mutex::new(Snapshot::default()))
}

fn gpu_preference_cell() -> &'static Mutex<String> {
    static PREFERENCE: OnceLock<Mutex<String>> = OnceLock::new();
    PREFERENCE.get_or_init(|| Mutex::new("auto".to_owned()))
}

fn disk_preference_cell() -> &'static Mutex<String> {
    static PREFERENCE: OnceLock<Mutex<String>> = OnceLock::new();
    PREFERENCE.get_or_init(|| Mutex::new("auto".to_owned()))
}

/// `gpuAdapter` value the sampling thread should follow (v2.9.4). Defaults to
/// `auto`; the UI calls [`set_gpu_adapter_preference`] at monitor start and
/// whenever the settings dropdown changes.
pub fn gpu_adapter_preference() -> String {
    gpu_preference_cell()
        .lock()
        .map(|value| value.clone())
        .unwrap_or_else(|poisoned| poisoned.into_inner().clone())
}

/// Store the normalized `gpuAdapter` preference for the next sample.
pub fn set_gpu_adapter_preference(value: &str) {
    let normalized = aggregate::normalize_gpu_adapter(value);
    let mut current = gpu_preference_cell()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *current = normalized;
}

/// `diskDrive` value the sampling thread should follow (v2.9.6): `"auto"`
/// (default, system drive first) or a drive letter such as `"C:"` / `"D:"`.
pub fn disk_drive_preference() -> String {
    disk_preference_cell()
        .lock()
        .map(|value| value.clone())
        .unwrap_or_else(|poisoned| poisoned.into_inner().clone())
}

/// Store the normalized `diskDrive` preference for the next sample.
pub fn set_disk_drive_preference(value: &str) {
    let normalized = model::normalize_disk_drive(value);
    let mut current = disk_preference_cell()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *current = normalized;
}

/// Copy of the most recent sample. `None` until the first sample completes
/// (the collector primes baselines first, so the first frame is never a half one).
pub fn latest() -> Option<Snapshot> {
    let cell = latest_cell();
    let snapshot = cell.lock().ok()?;
    snapshot.sampled.then(|| snapshot.clone())
}

/// Store a frame for the UI (sampling thread, and the test that covers it).
#[cfg(any(windows, test))]
fn publish(mut snapshot: Snapshot) {
    snapshot.sampled = true;
    if let Ok(mut cell) = latest_cell().lock() {
        *cell = snapshot;
    }
}

#[cfg(test)]
mod tests {
    use super::model::Snapshot;
    use super::{latest, publish};

    #[test]
    fn publish_makes_the_frame_visible() {
        publish(Snapshot::default());
        let published = latest().expect("a published frame is visible");
        assert!(published.sampled);
    }

    #[test]
    fn gpu_adapter_preference_normalizes_and_round_trips() {
        super::set_gpu_adapter_preference("luid:0x0:0xC1F2");
        assert_eq!(super::gpu_adapter_preference(), "luid:0x00000000:0x0000c1f2");
        super::set_gpu_adapter_preference("index:1");
        assert_eq!(super::gpu_adapter_preference(), "index:1");
        super::set_gpu_adapter_preference("bogus");
        assert_eq!(super::gpu_adapter_preference(), "auto");
        super::set_gpu_adapter_preference("auto");
    }

    #[test]
    fn disk_drive_preference_normalizes_and_round_trips() {
        super::set_disk_drive_preference("d:/");
        assert_eq!(super::disk_drive_preference(), "D:");
        super::set_disk_drive_preference("c:");
        assert_eq!(super::disk_drive_preference(), "C:");
        super::set_disk_drive_preference("auto");
        assert_eq!(super::disk_drive_preference(), "auto");
        super::set_disk_drive_preference("bogus");
        assert_eq!(super::disk_drive_preference(), "auto");
        super::set_disk_drive_preference("auto");
    }
}
