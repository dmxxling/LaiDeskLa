//! NVIDIA GPU temperature (and utilisation fallback) via a dynamically loaded
//! `nvml.dll`.
//!
//! NVML ships with the driver but NVIDIA publishes only headers and an import
//! library, so linking at build time would drag a proprietary SDK into the tree.
//! `LoadLibraryW` + `GetProcAddress` keeps the repository to public function names and
//! struct layouts. Without an NVIDIA card the load fails and this module stays quiet.
//!
//! Versioned symbols (`_v2`) are tried first, then the older unsuffixed names.

use std::ffi::c_void;

use crate::monitor::sysinfo::wide;

use windows_sys::Win32::Foundation::{FreeLibrary, FARPROC, HMODULE};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LoadLibraryW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};

type NvmlDevice = *mut c_void;
/// `nvmlReturn_t`: 0 = `NVML_SUCCESS`.
type NvmlReturn = i32;
/// `NVML_TEMPERATURE_GPU` from `nvmlTemperatureSensors_t`.
const NVML_TEMPERATURE_GPU: i32 = 0;
/// Enough for multi-GPU boxes, and bounds a driver reporting a silly count.
const MAX_DEVICES: u32 = 8;

type FnInit = unsafe extern "system" fn() -> NvmlReturn;
type FnShutdown = unsafe extern "system" fn() -> NvmlReturn;
type FnCount = unsafe extern "system" fn(*mut u32) -> NvmlReturn;
type FnHandleByIndex = unsafe extern "system" fn(u32, *mut NvmlDevice) -> NvmlReturn;
type FnUtilization = unsafe extern "system" fn(NvmlDevice, *mut NvmlUtilization) -> NvmlReturn;
type FnTemperature = unsafe extern "system" fn(NvmlDevice, i32, *mut u32) -> NvmlReturn;
type FnName = unsafe extern "system" fn(NvmlDevice, *mut i8, u32) -> NvmlReturn;

/// `nvmlUtilization_t { unsigned int gpu; unsigned int memory; }`
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct NvmlUtilization {
    gpu: u32,
    memory: u32,
}

/// What one device reports; `None` when the driver refused that reading.
#[derive(Clone, Debug, Default)]
pub struct DeviceReading {
    pub index: u32,
    /// `nvmlDeviceGetName` result (`NVIDIA GeForce RTX …`), used to match an
    /// NVML device to the DXGI adapter selected in settings (v2.9.4).
    pub name: String,
    pub util_percent: Option<u32>,
    pub temp_c: Option<u32>,
}

pub struct Nvml {
    lib: HMODULE,
    shutdown: FnShutdown,
    count: FnCount,
    handle_by_index: FnHandleByIndex,
    utilization: Option<FnUtilization>,
    temperature: Option<FnTemperature>,
    name: Option<FnName>,
}

fn get_symbol(lib: HMODULE, function: &str) -> FARPROC {
    let mut name = function.as_bytes().to_vec();
    name.push(0);
    unsafe { GetProcAddress(lib, name.as_ptr()) }
}

/// Casts an untyped `GetProcAddress` result to the declared signature.
macro_rules! symbol_as {
    ($lib:expr, $name:expr, $type:ty) => {
        match get_symbol($lib, $name) {
            Some(function) => Some(unsafe {
                std::mem::transmute::<unsafe extern "system" fn() -> isize, $type>(function)
            }),
            None => None,
        }
    };
}

fn load_library() -> Option<HMODULE> {
    // System32 only: that avoids loading a planted nvml.dll next to the executable.
    let name = wide("nvml.dll");
    let handle = unsafe {
        LoadLibraryExW(
            name.as_ptr(),
            std::ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
    };
    if !handle.is_null() {
        return Some(handle);
    }
    // Older drivers keep it in NVSMI; an absolute path does not use the search order
    // either.
    for candidate in [
        r"C:\Program Files\NVIDIA Corporation\NVSMI\nvml.dll",
        r"C:\Program Files (x86)\NVIDIA Corporation\NVSMI\nvml.dll",
    ] {
        let path = wide(candidate);
        let handle = unsafe { LoadLibraryW(path.as_ptr()) };
        if !handle.is_null() {
            return Some(handle);
        }
    }
    None
}

impl Nvml {
    /// Load and initialise; any failure returns the reason for a startup note.
    pub fn load() -> Result<Nvml, String> {
        let lib = load_library().ok_or_else(|| {
            "nvml.dll not found (no NVIDIA GPU or driver): GPU temperature unavailable".to_owned()
        })?;
        let init: FnInit = symbol_as!(lib, "nvmlInit_v2", FnInit)
            .or_else(|| symbol_as!(lib, "nvmlInit", FnInit))
            .ok_or_else(|| "nvml.dll has no nvmlInit_v2/nvmlInit".to_owned())?;
        let shutdown: FnShutdown = symbol_as!(lib, "nvmlShutdown", FnShutdown)
            .ok_or_else(|| "nvml.dll has no nvmlShutdown".to_owned())?;
        let count: FnCount = symbol_as!(lib, "nvmlDeviceGetCount_v2", FnCount)
            .or_else(|| symbol_as!(lib, "nvmlDeviceGetCount", FnCount))
            .ok_or_else(|| "nvml.dll has no nvmlDeviceGetCount".to_owned())?;
        let handle_by_index: FnHandleByIndex =
            symbol_as!(lib, "nvmlDeviceGetHandleByIndex_v2", FnHandleByIndex)
                .or_else(|| symbol_as!(lib, "nvmlDeviceGetHandleByIndex", FnHandleByIndex))
                .ok_or_else(|| "nvml.dll has no nvmlDeviceGetHandleByIndex".to_owned())?;
        let utilization: Option<FnUtilization> =
            symbol_as!(lib, "nvmlDeviceGetUtilizationRates", FnUtilization);
        let temperature: Option<FnTemperature> =
            symbol_as!(lib, "nvmlDeviceGetTemperature", FnTemperature);
        let name: Option<FnName> = symbol_as!(lib, "nvmlDeviceGetName", FnName);

        let ret = unsafe { init() };
        if ret != 0 {
            unsafe { FreeLibrary(lib) };
            return Err(format!("nvmlInit returned {ret}"));
        }
        Ok(Nvml {
            lib,
            shutdown,
            count,
            handle_by_index,
            utilization,
            temperature,
            name,
        })
    }

    /// Readings for every card; an empty vector leaves the caller on PDH.
    pub fn read(&self) -> Vec<DeviceReading> {
        let mut count: u32 = 0;
        if unsafe { (self.count)(&mut count) } != 0 || count == 0 {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(count.min(MAX_DEVICES) as usize);
        for index in 0..count.min(MAX_DEVICES) {
            let mut device: NvmlDevice = std::ptr::null_mut();
            if unsafe { (self.handle_by_index)(index, &mut device) } != 0 {
                continue;
            }
            let util_percent = self.utilization.and_then(|function| {
                let mut utilization = NvmlUtilization::default();
                (unsafe { function(device, &mut utilization) } == 0).then_some(utilization.gpu)
            });
            let temp_c = self.temperature.and_then(|function| {
                let mut temperature: u32 = 0;
                (unsafe { function(device, NVML_TEMPERATURE_GPU, &mut temperature) } == 0)
                    .then_some(temperature)
            });
            let name = self
                .name
                .and_then(|function| {
                    let mut buffer = [0i8; 96];
                    let ret = unsafe {
                        function(device, buffer.as_mut_ptr(), buffer.len() as u32)
                    };
                    (ret == 0).then(|| {
                        let bytes: Vec<u8> = buffer
                            .iter()
                            .take_while(|&&character| character != 0)
                            .map(|&character| character as u8)
                            .collect();
                        String::from_utf8_lossy(&bytes).into_owned()
                    })
                })
                .unwrap_or_default();
            out.push(DeviceReading {
                index,
                name,
                util_percent,
                temp_c,
            });
        }
        out
    }
}

impl Drop for Nvml {
    fn drop(&mut self) {
        // nvmlShutdown before FreeLibrary, or the driver keeps dangling handles.
        unsafe {
            (self.shutdown)();
            FreeLibrary(self.lib);
        }
    }
}
