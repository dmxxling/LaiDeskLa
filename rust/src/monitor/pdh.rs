//! PDH counters: disk read/write rates, disk activity time and GPU 3D utilisation.
//!
//! Two rules carried over from the prototype:
//! 1. Always `PdhAddEnglishCounterW` — the counter paths are English and
//!    `PdhAddCounterW` looks for localised names, which fail on a Chinese Windows.
//! 2. Single-value counters use `PdhGetFormattedCounterValue`; wildcard GPU
//!    instances use `PdhGetFormattedCounterArrayW`.

use crate::monitor::aggregate;
use crate::monitor::sysinfo::{wide, wide_to_string};

use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhGetFormattedCounterValue, PdhOpenQueryW, PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_NO_INSTANCE,
    PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE,
    PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA, PDH_NO_DATA,
};

pub const PATH_DISK_READ: &str = r"\PhysicalDisk(_Total)\Disk Read Bytes/sec";
pub const PATH_DISK_WRITE: &str = r"\PhysicalDisk(_Total)\Disk Write Bytes/sec";
/// Raw `% Disk Time`, kept for comparison (can exceed 100).
pub const PATH_DISK_TIME: &str = r"\PhysicalDisk(_Total)\% Disk Time";
/// Activity time is derived from this: `100 − idle`.
pub const PATH_DISK_IDLE: &str = r"\PhysicalDisk(_Total)\% Idle Time";
/// GPU 3D engine, wildcard over process instances.
pub const PATH_GPU_3D: &str = r"\GPU Engine(*engtype_3D)\Utilization Percentage";

pub struct Counter {
    handle: PDH_HCOUNTER,
    pub path: String,
}

/// One PDH query; every counter of a frame shares a single `PdhCollectQueryData`.
pub struct Query {
    handle: PDH_HQUERY,
}

impl Query {
    pub fn open() -> Result<Query, String> {
        let mut handle: PDH_HQUERY = std::ptr::null_mut();
        let ret = unsafe { PdhOpenQueryW(std::ptr::null(), 0, &mut handle) };
        if ret != ERROR_SUCCESS {
            return Err(format!("PdhOpenQueryW failed, error {ret}"));
        }
        Ok(Query { handle })
    }

    pub fn add(&self, path: &str) -> Result<Counter, String> {
        let path_wide = wide(path);
        let mut handle: PDH_HCOUNTER = std::ptr::null_mut();
        let ret = unsafe { PdhAddEnglishCounterW(self.handle, path_wide.as_ptr(), 0, &mut handle) };
        if ret != ERROR_SUCCESS {
            return Err(format!(
                "PdhAddEnglishCounterW(\"{path}\") failed, error {ret}"
            ));
        }
        Ok(Counter {
            handle,
            path: path.to_owned(),
        })
    }

    /// Rate counters only read meaningfully after two collects.
    pub fn collect(&self) -> Result<(), String> {
        let ret = unsafe { PdhCollectQueryData(self.handle) };
        if ret != ERROR_SUCCESS {
            return Err(format!("PdhCollectQueryData failed, error {ret}"));
        }
        Ok(())
    }
}

impl Drop for Query {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe { PdhCloseQuery(self.handle) };
        }
    }
}

fn status_ok(status: u32) -> bool {
    status == PDH_CSTATUS_VALID_DATA || status == PDH_CSTATUS_NEW_DATA
}

pub fn read_double(counter: &Counter) -> Option<f64> {
    let mut counter_type: u32 = 0;
    let mut value: PDH_FMT_COUNTERVALUE = unsafe { std::mem::zeroed() };
    let ret = unsafe {
        PdhGetFormattedCounterValue(
            counter.handle,
            PDH_FMT_DOUBLE,
            &mut counter_type,
            &mut value,
        )
    };
    if ret != ERROR_SUCCESS || !status_ok(value.CStatus) {
        return None;
    }
    // `Anonymous` is a union; the double member needs the unsafe read.
    let double = unsafe { value.Anonymous.doubleValue };
    double.is_finite().then_some(double)
}

/// Wildcard counter → `(instance name, value)`.
///
/// The buffer is `Vec<u64>` on purpose: `PDH_FMT_COUNTERVALUE_ITEM_W` contains an f64
/// and a pointer, and a `Vec<u8>` would only be 1-byte aligned.
pub fn read_array(counter: &Counter) -> Result<Vec<(String, f64)>, String> {
    let mut size: u32 = 0;
    let mut count: u32 = 0;
    let ret = unsafe {
        PdhGetFormattedCounterArrayW(
            counter.handle,
            PDH_FMT_DOUBLE,
            &mut size,
            &mut count,
            std::ptr::null_mut(),
        )
    };
    if ret == ERROR_SUCCESS {
        // No instances (no 3D work on this machine) is not an error.
        return Ok(Vec::new());
    }
    // A wildcard that matched nothing reports these, not success.
    if ret == PDH_CSTATUS_NO_INSTANCE || ret == PDH_NO_DATA {
        return Ok(Vec::new());
    }
    if ret != PDH_MORE_DATA {
        return Err(format!(
            "PdhGetFormattedCounterArrayW(\"{}\") size probe failed, error {ret}",
            counter.path
        ));
    }

    for _attempt in 0..3 {
        let units = (size as usize).div_ceil(8).max(1);
        let mut buffer = vec![0u64; units];
        let mut size_now = (units * 8) as u32;
        let mut count_now: u32 = 0;
        let ret = unsafe {
            PdhGetFormattedCounterArrayW(
                counter.handle,
                PDH_FMT_DOUBLE,
                &mut size_now,
                &mut count_now,
                buffer.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W,
            )
        };
        if ret == PDH_MORE_DATA {
            // The instance list grew between the two calls; retry with the new size.
            size = size_now;
            continue;
        }
        if ret != ERROR_SUCCESS {
            return Err(format!(
                "PdhGetFormattedCounterArrayW(\"{}\") failed, error {ret}",
                counter.path
            ));
        }
        let items = buffer.as_ptr() as *const PDH_FMT_COUNTERVALUE_ITEM_W;
        let mut out = Vec::with_capacity(count_now as usize);
        for index in 0..count_now as usize {
            let item = unsafe { &*items.add(index) };
            if !status_ok(item.FmtValue.CStatus) {
                continue;
            }
            let value = unsafe { item.FmtValue.Anonymous.doubleValue };
            if !value.is_finite() {
                continue;
            }
            out.push((wide_to_string(item.szName), value));
        }
        return Ok(out);
    }
    Err(format!(
        "PdhGetFormattedCounterArrayW(\"{}\") kept growing its buffer",
        counter.path
    ))
}

/// GPU 3D utilisation folded to one percentage plus the instance count.
pub fn read_gpu_util(counter: &Counter) -> Result<(Option<f64>, usize), String> {
    let items = read_array(counter)?;
    Ok(aggregate::gpu_util(&items))
}
