//! One sampling frame. Every field is optional: a source that fails must not take the
//! whole line down, it just leaves `None` and the bar prints `--`.

/// Everything one sample knows. Cloned by the UI thread once per second, so it stays
/// flat and small on purpose (the per-interface diagnostics of the prototype are
/// folded into `net.counted` / `net.filtered` / `net.fallback`).
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    /// Set once the collector has a real sample; `false` means "never sampled".
    pub sampled: bool,
    pub cpu_percent: Option<f64>,
    /// ACPI thermal-zone temperature from WMI; absent means unsupported/unavailable.
    pub cpu_temp_c: Option<i32>,
    pub mem: Option<Memory>,
    pub net: Option<Net>,
    pub disks: Vec<Volume>,
    pub io: DiskIo,
    pub gpu: Gpu,
    /// Physical GPU adapters enumerated at collector start (DXGI order).
    pub gpu_adapters: Vec<GpuAdapterInfo>,
    /// Per-adapter live readings for the top-bar GPU details popup (v2.9.4):
    /// one entry per enumerated physical adapter, in `gpu_adapters` order.
    pub gpu_details: Vec<GpuDetail>,
    /// Per-physical-disk temperatures (`\\.\PhysicalDriveN`).
    pub disk_temps: Vec<DiskTemp>,
    /// Degradation notes fixed at collector start (PDH unavailable, no admin for disk
    /// temperature, …). Not re-evaluated every frame.
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Memory {
    pub percent: f64,
    pub used_bytes: u64,
    pub total_bytes: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Net {
    pub rx_bps: f64,
    pub tx_bps: f64,
    /// Interfaces that went into the totals.
    pub counted: usize,
    /// Interfaces left out (filter driver / virtual / down / loopback / tunnel).
    pub filtered: usize,
    /// True when the strict v0.2 filter found nothing usable and fell back to the old
    /// "skip only down/loopback/tunnel" rule.
    pub fallback: bool,
    /// Counted physical interfaces of this frame (v2.9.4 detailed-traffic popup).
    pub interfaces: Vec<NetInterface>,
    /// Upload bytes accumulated since this process started sampling.
    pub session_tx_bytes: u64,
    /// Download bytes accumulated since this process started sampling.
    pub session_rx_bytes: u64,
}

/// One counted physical interface: live rate plus session cumulative bytes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NetInterface {
    /// Stable `NET_LUID` value of the interface.
    pub key: u64,
    pub name: String,
    pub rx_bps: f64,
    pub tx_bps: f64,
    /// Running total since sampling started (written by `SessionTraffic`).
    pub rx_bytes: u64,
    pub tx_bytes: u64,
}

/// One physical GPU adapter as DXGI describes it (v2.9.4 multi-GPU support).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GpuAdapterInfo {
    /// 0-based ordinal among physical adapters (`GPU 1:` is index 0).
    pub index: u32,
    pub name: String,
    /// PDH-style adapter LUID: `luid_0x<high>_0x<low>` (lowercase hex).
    pub luid: String,
    pub vendor_id: u32,
    pub is_nvidia: bool,
}

/// One physical GPU's live reading for the top-bar GPU details popup.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GpuDetail {
    /// 0-based ordinal among physical adapters (`GPU 1:` is index 0).
    pub index: u32,
    pub name: String,
    /// Busiest engine utilisation on this adapter (0–100); `None` without a
    /// PDH/NVML reading.
    pub util_percent: Option<f64>,
    /// Temperature of this adapter when its sensor is supported (NVIDIA NVML),
    /// otherwise `None` and the popup shows `--`.
    pub temp_c: Option<u32>,
    /// True for the adapter the single top-bar GPU field is following.
    pub is_selected: bool,
}

/// One local volume. `temp_c` is the temperature of the physical disk behind it.
#[derive(Clone, Debug, Default)]
pub struct Volume {
    /// Mount point such as `C:\`.
    pub mount: String,
    /// Friendly name (v2.9.6): the physical disk vendor/product model from
    /// `IOCTL_STORAGE_QUERY_PROPERTY` (`StorageDeviceProperty`), else the
    /// volume label; empty when neither is available.
    pub name: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub used_percent: f64,
    /// System drive (or the first fixed disk) by default; the volume selected
    /// by the `diskDrive` preference after [`apply_disk_preference`].
    pub primary: bool,
    pub temp_c: Option<i32>,
}

#[derive(Clone, Debug, Default)]
pub struct DiskIo {
    pub read_bps: Option<f64>,
    pub write_bps: Option<f64>,
    /// `100 − % Idle Time`, the Task Manager "active time" reading.
    pub busy_percent: Option<f64>,
    /// Raw `% Disk Time`, kept for comparison (it can exceed 100).
    pub disk_time_percent: Option<f64>,
}

#[derive(Clone, Debug, Default)]
pub struct Gpu {
    /// 3D engine utilisation, folded over the engine's process instances.
    pub util_percent: Option<f64>,
    /// Only available when `nvml.dll` loaded (NVIDIA).
    pub temp_c: Option<u32>,
    pub engine_instances: usize,
    /// `pdh`, `nvml`, `pdh+nvml` or `none`.
    pub source: &'static str,
}

/// Temperature of one physical disk (`\\.\PhysicalDrive{device}`).
#[derive(Clone, Debug, Default)]
pub struct DiskTemp {
    pub device: u32,
    /// Hottest sensor reading, °C.
    pub temp_c: Option<i32>,
    pub warning_c: Option<i32>,
    pub critical_c: Option<i32>,
    pub sensors_c: Vec<i32>,
    /// `ok` / `no_temperature` / `unsupported` / `error_<Win32 code>` …
    pub note: String,
}

/// Normalize `diskDrive`: `"auto"` (default) or a drive letter such as `"C:"`.
/// Accepts `"c:"`, `"C:\\"` and `"C:/"`; anything else falls back to `"auto"`.
pub fn normalize_disk_drive(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        return "auto".to_owned();
    }
    let cleaned = trimmed.trim_end_matches(['\\', '/']);
    let bytes = cleaned.as_bytes();
    if bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return format!("{}:", (bytes[0] as char).to_ascii_uppercase());
    }
    "auto".to_owned()
}

/// Drive letter of a volume mount point (`C:\\` → `C:`), or `None` when the
/// mount is not a local drive letter (e.g. a UNC share).
pub fn mount_drive(mount: &str) -> Option<String> {
    let cleaned = mount.trim_end_matches(['\\', '/']);
    let bytes = cleaned.as_bytes();
    (bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
        .then(|| format!("{}:", (bytes[0] as char).to_ascii_uppercase()))
}

/// Apply the `diskDrive` preference to a frame's volumes (v2.9.6): a matching
/// drive letter becomes the single primary disk; `auto` or a drive that is not
/// present keeps the system-drive/first-volume primary chosen by the collector,
/// falling back to the first volume.
pub fn apply_disk_preference(disks: &mut [Volume], preference: &str) {
    if disks.is_empty() {
        return;
    }
    let normalized = normalize_disk_drive(preference);
    let explicit = if normalized == "auto" {
        None
    } else {
        disks
            .iter()
            .position(|disk| mount_drive(&disk.mount).as_deref() == Some(normalized.as_str()))
    };
    let target = explicit
        .or_else(|| disks.iter().position(|disk| disk.primary))
        .unwrap_or(0);
    for (index, disk) in disks.iter_mut().enumerate() {
        disk.primary = index == target;
    }
}

impl Snapshot {
    /// The volume the single line shows: system drive first, else the first volume.
    pub fn primary_disk(&self) -> Option<&Volume> {
        self.disks
            .iter()
            .find(|disk| disk.primary)
            .or_else(|| self.disks.first())
    }
}

#[cfg(test)]
mod tests {
    use super::{Snapshot, Volume};

    fn volume(mount: &str, primary: bool) -> Volume {
        Volume {
            mount: mount.to_owned(),
            name: String::new(),
            total_bytes: 100,
            free_bytes: 40,
            used_percent: 60.0,
            primary,
            temp_c: None,
        }
    }

    #[test]
    fn primary_disk_prefers_the_system_drive() {
        let snapshot = Snapshot {
            disks: vec![volume("D:\\", false), volume("C:\\", true)],
            ..Default::default()
        };
        assert_eq!(
            snapshot.primary_disk().map(|d| d.mount.as_str()),
            Some("C:\\")
        );
    }

    #[test]
    fn primary_disk_falls_back_to_the_first_volume() {
        let snapshot = Snapshot {
            disks: vec![volume("D:\\", false)],
            ..Default::default()
        };
        assert_eq!(
            snapshot.primary_disk().map(|d| d.mount.as_str()),
            Some("D:\\")
        );
        assert!(Snapshot::default().primary_disk().is_none());
    }

    #[test]
    fn disk_drive_normalization_accepts_letters_and_falls_back_to_auto() {
        assert_eq!(super::normalize_disk_drive("auto"), "auto");
        assert_eq!(super::normalize_disk_drive(" AUTO "), "auto");
        assert_eq!(super::normalize_disk_drive(""), "auto");
        assert_eq!(super::normalize_disk_drive("c:"), "C:");
        assert_eq!(super::normalize_disk_drive("d:\\"), "D:");
        assert_eq!(super::normalize_disk_drive("E:/"), "E:");
        assert_eq!(super::normalize_disk_drive("C"), "auto");
        assert_eq!(super::normalize_disk_drive("CD:"), "auto");
        assert_eq!(super::normalize_disk_drive("nonsense"), "auto");
        assert_eq!(super::mount_drive("C:\\"), Some("C:".to_owned()));
        assert_eq!(super::mount_drive("d:"), Some("D:".to_owned()));
        assert_eq!(super::mount_drive("\\\\server\\share\\"), None);
    }

    #[test]
    fn disk_preference_selects_one_primary_and_falls_back_when_missing() {
        let disks = vec![
            volume("C:\\", true),
            volume("D:\\", false),
            volume("E:\\", false),
        ];
        let mut selected = disks.clone();
        super::apply_disk_preference(&mut selected, "D:");
        assert_eq!(
            selected.iter().filter(|disk| disk.primary).count(),
            1,
            "exactly one primary"
        );
        assert_eq!(
            selected.iter().position(|disk| disk.primary),
            Some(1)
        );
        let snapshot = Snapshot {
            disks: selected,
            ..Default::default()
        };
        assert_eq!(
            snapshot.primary_disk().map(|disk| disk.mount.as_str()),
            Some("D:\\")
        );
        // auto keeps the system-drive default.
        let mut auto = disks.clone();
        super::apply_disk_preference(&mut auto, "auto");
        assert_eq!(auto.iter().position(|disk| disk.primary), Some(0));
        // A drive that is not present falls back to auto (system drive here).
        let mut missing = disks.clone();
        super::apply_disk_preference(&mut missing, "Z:");
        assert_eq!(missing.iter().position(|disk| disk.primary), Some(0));
        // auto with no pre-marked primary falls back to the first volume.
        let mut unmarked = vec![volume("D:\\", false), volume("E:\\", false)];
        super::apply_disk_preference(&mut unmarked, "auto");
        assert_eq!(unmarked.iter().position(|disk| disk.primary), Some(0));
        // Empty list stays empty.
        let mut none: Vec<Volume> = Vec::new();
        super::apply_disk_preference(&mut none, "C:");
        assert!(none.is_empty());
    }
}
