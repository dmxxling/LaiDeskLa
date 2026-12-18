//! Win32 basics: CPU load from `GetSystemTimes` deltas, physical memory from
//! `GlobalMemoryStatusEx`, drive space from `GetLogicalDriveStringsW` +
//! `GetDiskFreeSpaceExW`.

use crate::monitor::model::{Memory, Volume};

use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDriveStringsW,
};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::GetSystemTimes;
use windows_sys::Win32::System::WindowsProgramming::{DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOVABLE};

/// UTF-16 → `String`, stopping at the terminator (null → empty).
pub(crate) fn wide_to_string(pointer: *const u16) -> String {
    if pointer.is_null() {
        return String::new();
    }
    let mut length = 0usize;
    // Bound the scan so a dirty pointer cannot run away.
    while length < 4096 && unsafe { *pointer.add(length) } != 0 {
        length += 1;
    }
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(pointer, length) })
}

/// NUL-terminated UTF-16 for `PCWSTR` arguments.
pub(crate) fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn filetime_to_u64(time: FILETIME) -> u64 {
    ((time.dwHighDateTime as u64) << 32) | time.dwLowDateTime as u64
}

/// Cumulative CPU times in 100 ns units; `kernel` already includes idle.
#[derive(Clone, Copy, Debug, Default)]
pub struct CpuTimes {
    pub idle: u64,
    pub kernel: u64,
    pub user: u64,
}

pub fn cpu_times() -> Option<CpuTimes> {
    let mut idle = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    let ok = unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) };
    if ok == 0 {
        return None;
    }
    Some(CpuTimes {
        idle: filetime_to_u64(idle),
        kernel: filetime_to_u64(kernel),
        user: filetime_to_u64(user),
    })
}

/// Total load from two cumulative readings: `1 − Δidle / (Δkernel + Δuser)`.
pub fn cpu_percent(prev: CpuTimes, current: CpuTimes) -> Option<f64> {
    let delta_idle = current.idle.saturating_sub(prev.idle) as f64;
    let delta_kernel = current.kernel.saturating_sub(prev.kernel) as f64;
    let delta_user = current.user.saturating_sub(prev.user) as f64;
    let total = delta_kernel + delta_user;
    if total <= 0.0 {
        return None;
    }
    Some((((total - delta_idle) / total) * 100.0).clamp(0.0, 100.0))
}

/// Used = Total − Available, the Task Manager shape.
pub fn memory() -> Option<Memory> {
    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 {
        return None;
    }
    let total = status.ullTotalPhys;
    let used = total.saturating_sub(status.ullAvailPhys);
    Some(Memory {
        percent: if total > 0 {
            used as f64 / total as f64 * 100.0
        } else {
            0.0
        },
        used_bytes: used,
        total_bytes: total,
    })
}

/// Local drive space. Fixed disks always; removable/ram disks only with media;
/// network and optical drives are left out (their free space moves every second).
pub fn volumes() -> Vec<Volume> {
    let mut out = Vec::new();
    let needed = unsafe { GetLogicalDriveStringsW(0, std::ptr::null_mut()) };
    if needed == 0 {
        return out;
    }
    let mut buffer: Vec<u16> = vec![0; needed as usize];
    let written = unsafe { GetLogicalDriveStringsW(buffer.len() as u32, buffer.as_mut_ptr()) };
    if written == 0 {
        return out;
    }
    buffer.truncate(written as usize);

    let mut roots: Vec<String> = Vec::new();
    let mut start = 0usize;
    for index in 0..buffer.len() {
        if buffer[index] == 0 {
            if index > start {
                roots.push(String::from_utf16_lossy(&buffer[start..index]));
            }
            start = index + 1;
        }
    }

    let system_drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_owned());
    let mut first_fixed_taken = false;
    for root in roots {
        let wide_root = wide(&root);
        let kind = unsafe { GetDriveTypeW(wide_root.as_ptr()) };
        let fixed = kind == DRIVE_FIXED;
        if !(fixed || kind == DRIVE_REMOVABLE || kind == DRIVE_RAMDISK) {
            continue;
        }
        let mut free_to_caller: u64 = 0;
        let mut total: u64 = 0;
        let mut total_free: u64 = 0;
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                wide_root.as_ptr(),
                &mut free_to_caller,
                &mut total,
                &mut total_free,
            )
        };
        if ok == 0 || total == 0 {
            continue;
        }
        let used = total.saturating_sub(total_free);
        let primary = root.starts_with(&system_drive) || (fixed && !first_fixed_taken);
        if primary && fixed {
            first_fixed_taken = true;
        }
        out.push(Volume {
            mount: root,
            // Filled by the collector from the cached friendly-name lookup
            // (physical disk model / volume label, v2.9.6).
            name: String::new(),
            total_bytes: total,
            free_bytes: total_free,
            used_percent: used as f64 / total as f64 * 100.0,
            primary,
            temp_c: None,
        });
    }
    out
}
