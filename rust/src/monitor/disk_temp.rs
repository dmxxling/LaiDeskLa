//! Per-physical-disk temperature: `IOCTL_STORAGE_QUERY_PROPERTY` with
//! `StorageDeviceTemperatureProperty`.
//!
//! Path: `CreateFileW("\\.\PhysicalDriveN")`, `DeviceIoControl(IOCTL_STORAGE_QUERY_PROPERTY)`,
//! then read a `STORAGE_TEMPERATURE_DATA_DESCRIPTOR` (24-byte header) followed by N
//! `STORAGE_TEMPERATURE_INFO` records (16 bytes each). A volume is tied to its disk with
//! `IOCTL_STORAGE_GET_DEVICE_NUMBER`, so `C:` shows the temperature of the disk it sits on.
//!
//! Limitations: needs administrator rights (opening `\\.\PhysicalDriveN` otherwise fails
//! with error 5, and the whole item is skipped with one note); USB enclosures and RAID
//! cards usually do not report temperatures; only reads, no SMART commands, no writes.
//!
//! Parsing is done by byte offset on little-endian fields: the output buffer is only
//! 8-byte aligned, so casting it to the struct would be UB.

/// Bytes up to `TemperatureInfo[0]`.
const DESCRIPTOR_HEADER: usize = 24;
/// Bytes per `STORAGE_TEMPERATURE_INFO`.
const INFO_SIZE: usize = 16;
/// Driver value meaning "not measured".
pub const TEMP_NOT_REPORTED: i32 = 0x8000;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TempDescriptor {
    pub info_count: u16,
    pub warning_c: Option<i32>,
    pub critical_c: Option<i32>,
    pub sensors_c: Vec<i32>,
}

impl TempDescriptor {
    /// Hottest sensor — what the bar shows.
    pub fn hottest(&self) -> Option<i32> {
        self.sensors_c.iter().copied().max()
    }
}

fn u16_at(buffer: &[u8], offset: usize) -> Option<u16> {
    let bytes = buffer.get(offset..offset + 2)?;
    Some(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn i16_at(buffer: &[u8], offset: usize) -> Option<i16> {
    let bytes = buffer.get(offset..offset + 2)?;
    Some(i16::from_le_bytes([bytes[0], bytes[1]]))
}

fn u32_at(buffer: &[u8], offset: usize) -> Option<u32> {
    let bytes = buffer.get(offset..offset + 4)?;
    Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

/// Raw reading → plausible °C. `0x8000` is "not measured", and many drives also report
/// 0 when they have no sensor; values outside −40..150 are garbage.
pub fn normalize_temp(raw: i32) -> Option<i32> {
    if raw == TEMP_NOT_REPORTED || raw == 0 || !(-40..=150).contains(&raw) {
        None
    } else {
        Some(raw)
    }
}

/// Parse a `STORAGE_TEMPERATURE_DATA_DESCRIPTOR`. The error is a short ASCII reason code.
pub fn parse_descriptor(buffer: &[u8]) -> Result<TempDescriptor, &'static str> {
    if buffer.len() < DESCRIPTOR_HEADER {
        return Err("descriptor_too_short");
    }
    let declared = u32_at(buffer, 4).ok_or("descriptor_too_short")? as usize;
    if declared < DESCRIPTOR_HEADER {
        return Err("descriptor_bad_size");
    }
    let info_count = u16_at(buffer, 12).ok_or("descriptor_too_short")?;
    let critical_c = normalize_temp(i16_at(buffer, 8).ok_or("descriptor_too_short")? as i32);
    let warning_c = normalize_temp(i16_at(buffer, 10).ok_or("descriptor_too_short")? as i32);

    // Only read sensors that actually arrived, so a dirty InfoCount cannot overrun.
    let available = ((buffer.len() - DESCRIPTOR_HEADER) / INFO_SIZE) as u16;
    let mut sensors_c = Vec::with_capacity(info_count.min(available) as usize);
    for index in 0..info_count.min(available) as usize {
        let offset = DESCRIPTOR_HEADER + index * INFO_SIZE;
        // Index(2) then Temperature(2).
        let raw = i16_at(buffer, offset + 2).ok_or("descriptor_too_short")? as i32;
        if let Some(temp) = normalize_temp(raw) {
            sensors_c.push(temp);
        }
    }
    if sensors_c.is_empty() {
        return Err("no_temperature");
    }
    Ok(TempDescriptor {
        info_count,
        warning_c,
        critical_c,
        sensors_c,
    })
}

#[cfg(windows)]
mod win {
    use super::parse_descriptor;
    use crate::monitor::model::{DiskTemp, Volume};

    use std::ffi::c_void;

    use crate::monitor::sysinfo::wide;

    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND,
        GENERIC_READ, HANDLE, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::Ioctl::{
        PropertyStandardQuery, StorageDeviceTemperatureProperty, IOCTL_STORAGE_GET_DEVICE_NUMBER,
        IOCTL_STORAGE_QUERY_PROPERTY, STORAGE_DEVICE_NUMBER, STORAGE_PROPERTY_QUERY,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;

    /// Highest `PhysicalDriveN` probed.
    const MAX_PHYSICAL_DRIVES: u32 = 16;
    /// Output buffer; `Vec<u64>` keeps it 8-byte aligned.
    const QUERY_BUF_BYTES: usize = 1024;

    enum OpenError {
        NotFound,
        AccessDenied,
        Other(u32),
    }

    fn open_device(path: &str) -> Result<HANDLE, OpenError> {
        let wide_path = wide(path);
        let handle = unsafe {
            CreateFileW(
                wide_path.as_ptr(),
                GENERIC_READ,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            let error = unsafe { GetLastError() };
            Err(match error {
                ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => OpenError::NotFound,
                ERROR_ACCESS_DENIED => OpenError::AccessDenied,
                other => OpenError::Other(other),
            })
        } else {
            Ok(handle)
        }
    }

    fn empty(device: u32, note: &str) -> DiskTemp {
        DiskTemp {
            device,
            note: note.to_owned(),
            ..Default::default()
        }
    }

    /// Ask one disk for its temperature. `Ok` may still mean "this disk has none".
    fn query_temperature(device: u32) -> Result<DiskTemp, OpenError> {
        let handle = open_device(&format!("\\\\.\\PhysicalDrive{device}"))?;
        let query = STORAGE_PROPERTY_QUERY {
            PropertyId: StorageDeviceTemperatureProperty,
            QueryType: PropertyStandardQuery,
            AdditionalParameters: [0],
        };
        let mut buffer = vec![0u64; QUERY_BUF_BYTES / 8];
        let mut returned: u32 = 0;
        let ok = unsafe {
            DeviceIoControl(
                handle,
                IOCTL_STORAGE_QUERY_PROPERTY,
                &query as *const STORAGE_PROPERTY_QUERY as *const c_void,
                std::mem::size_of::<STORAGE_PROPERTY_QUERY>() as u32,
                buffer.as_mut_ptr() as *mut c_void,
                QUERY_BUF_BYTES as u32,
                &mut returned,
                std::ptr::null_mut(),
            )
        };
        let error = (ok == 0).then(|| unsafe { GetLastError() });
        unsafe { CloseHandle(handle) };

        let Some(code) = error else {
            let length = (returned as usize).min(QUERY_BUF_BYTES);
            let bytes = unsafe { std::slice::from_raw_parts(buffer.as_ptr() as *const u8, length) };
            return Ok(match parse_descriptor(bytes) {
                Ok(descriptor) => DiskTemp {
                    device,
                    temp_c: descriptor.hottest(),
                    warning_c: descriptor.warning_c,
                    critical_c: descriptor.critical_c,
                    sensors_c: descriptor.sensors_c,
                    note: "ok".to_owned(),
                },
                Err(reason) => empty(device, reason),
            });
        };
        Ok(match code {
            // ERROR_INVALID_FUNCTION / NOT_SUPPORTED / INVALID_PARAMETER
            1 | 50 | 87 => empty(device, "unsupported"),
            5 => empty(device, "access_denied"),
            2 | 3 => empty(device, "not_found"),
            other => empty(device, &format!("error_{other}")),
        })
    }

    /// Probe every physical disk. Returns the per-disk results plus anything worth
    /// telling the user once at startup.
    pub fn probe() -> (Vec<DiskTemp>, Vec<String>) {
        let mut out: Vec<DiskTemp> = Vec::new();
        let mut notes: Vec<String> = Vec::new();
        let mut consecutive_missing = 0u32;
        for device in 0..MAX_PHYSICAL_DRIVES {
            match query_temperature(device) {
                Ok(temp) => {
                    consecutive_missing = 0;
                    out.push(temp);
                }
                Err(OpenError::NotFound) => {
                    // Drive numbers are usually consecutive; stop after two gaps but
                    // tolerate a machine whose disk 0 is missing.
                    consecutive_missing += 1;
                    if consecutive_missing >= 2 {
                        break;
                    }
                }
                Err(OpenError::AccessDenied) => {
                    notes.push(
                        "disk temperature needs administrator rights (opening \\\\.\\PhysicalDrive \
                         was denied); the rest of the monitor is unaffected"
                            .to_owned(),
                    );
                    return (Vec::new(), notes);
                }
                Err(OpenError::Other(code)) => {
                    consecutive_missing = 0;
                    out.push(empty(device, &format!("error_{code}")));
                }
            }
        }
        if !out.is_empty() && out.iter().all(|disk| disk.temp_c.is_none()) && notes.is_empty() {
            notes.push(
                "disk temperature: these disks do not report it (common behind USB enclosures \
                 and RAID cards)"
                    .to_owned(),
            );
        }
        (out, notes)
    }

    /// Map volumes to their physical disk (`IOCTL_STORAGE_GET_DEVICE_NUMBER`) and fill
    /// `Volume::temp_c`.
    pub fn attach_to_volumes(volumes: &mut [Volume], temps: &[DiskTemp]) {
        if temps.is_empty() {
            return;
        }
        for volume in volumes.iter_mut() {
            let root = volume.mount.trim_end_matches('\\');
            if root.len() != 2 {
                continue;
            }
            let Ok(handle) = open_device(&format!("\\\\.\\{root}")) else {
                continue;
            };
            let mut number = STORAGE_DEVICE_NUMBER::default();
            let mut returned: u32 = 0;
            let ok = unsafe {
                DeviceIoControl(
                    handle,
                    IOCTL_STORAGE_GET_DEVICE_NUMBER,
                    std::ptr::null(),
                    0,
                    &mut number as *mut STORAGE_DEVICE_NUMBER as *mut c_void,
                    std::mem::size_of::<STORAGE_DEVICE_NUMBER>() as u32,
                    &mut returned,
                    std::ptr::null_mut(),
                )
            };
            unsafe { CloseHandle(handle) };
            if ok == 0 {
                continue;
            }
            if let Some(temp) = temps.iter().find(|t| t.device == number.DeviceNumber) {
                volume.temp_c = temp.temp_c;
            }
        }
    }
}

#[cfg(windows)]
pub use win::{attach_to_volumes, probe};

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a `STORAGE_TEMPERATURE_DATA_DESCRIPTOR` the way a driver lays it out.
    fn descriptor(warning: i16, critical: i16, temps: &[i16]) -> Vec<u8> {
        let mut buffer = Vec::new();
        buffer.extend_from_slice(&1u32.to_le_bytes()); // Version
        buffer.extend_from_slice(
            &((DESCRIPTOR_HEADER + INFO_SIZE * temps.len()) as u32).to_le_bytes(),
        );
        buffer.extend_from_slice(&critical.to_le_bytes());
        buffer.extend_from_slice(&warning.to_le_bytes());
        buffer.extend_from_slice(&(temps.len() as u16).to_le_bytes());
        buffer.extend_from_slice(&[0u8; 2]); // Reserved0
        buffer.extend_from_slice(&[0u8; 8]); // Reserved1
        for (index, temp) in temps.iter().enumerate() {
            buffer.extend_from_slice(&(index as u16).to_le_bytes());
            buffer.extend_from_slice(&temp.to_le_bytes());
            buffer.extend_from_slice(&0i16.to_le_bytes()); // OverThreshold
            buffer.extend_from_slice(&0i16.to_le_bytes()); // UnderThreshold
            buffer.extend_from_slice(&[0u8; 4]);
            buffer.extend_from_slice(&0u32.to_le_bytes());
        }
        buffer
    }

    #[test]
    fn parses_a_single_sensor_nvme_descriptor() {
        let parsed = parse_descriptor(&descriptor(80, 85, &[41])).expect("parses");
        assert_eq!(parsed.info_count, 1);
        assert_eq!(parsed.sensors_c, vec![41]);
        assert_eq!(parsed.hottest(), Some(41));
        assert_eq!(parsed.warning_c, Some(80));
        assert_eq!(parsed.critical_c, Some(85));
    }

    #[test]
    fn multiple_sensors_report_the_hottest() {
        let parsed = parse_descriptor(&descriptor(70, 90, &[38, 47, 44])).expect("parses");
        assert_eq!(parsed.sensors_c, vec![38, 47, 44]);
        assert_eq!(parsed.hottest(), Some(47));
    }

    #[test]
    fn unreported_and_zero_sensors_are_dropped() {
        let parsed = parse_descriptor(&descriptor(0, 0, &[TEMP_NOT_REPORTED as i16, 0, 52]))
            .expect("parses");
        assert_eq!(parsed.sensors_c, vec![52]);
        // A zero threshold means "no threshold", not 0 °C.
        assert_eq!(parsed.warning_c, None);
        assert_eq!(parsed.critical_c, None);
    }

    #[test]
    fn all_sensors_unreported_is_an_error_not_zero_degrees() {
        let buffer = descriptor(0, 0, &[TEMP_NOT_REPORTED as i16, 0]);
        assert_eq!(parse_descriptor(&buffer), Err("no_temperature"));
    }

    #[test]
    fn truncated_or_dirty_buffers_do_not_panic() {
        assert_eq!(parse_descriptor(&[]), Err("descriptor_too_short"));
        assert_eq!(parse_descriptor(&[0u8; 12]), Err("descriptor_too_short"));
        let mut buffer = descriptor(0, 0, &[40]);
        buffer[4..8].copy_from_slice(&16u32.to_le_bytes());
        assert_eq!(parse_descriptor(&buffer), Err("descriptor_bad_size"));
        // InfoCount claims nine sensors but only one arrived: read the one, no overrun.
        let mut buffer = descriptor(0, 0, &[39]);
        buffer[12..14].copy_from_slice(&9u16.to_le_bytes());
        assert_eq!(parse_descriptor(&buffer).map(|d| d.sensors_c), Ok(vec![39]));
    }

    #[test]
    fn implausible_temperatures_are_rejected() {
        assert_eq!(normalize_temp(41), Some(41));
        assert_eq!(normalize_temp(-10), Some(-10));
        assert_eq!(normalize_temp(0), None);
        assert_eq!(normalize_temp(TEMP_NOT_REPORTED), None);
        assert_eq!(normalize_temp(200), None);
        assert_eq!(normalize_temp(-100), None);
    }
}
