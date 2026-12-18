//! Physical GPU adapter enumeration for the multi-GPU picker (v2.9.4).
//!
//! Uses `dxgi.dll`'s `CreateDXGIFactory1` through minimal raw COM vtable calls
//! (no extra `windows-sys` feature or crate is pulled in): every adapter's
//! `DXGI_ADAPTER_DESC1` gives the description, `VendorId` and `AdapterLuid`,
//! which is the same LUID PDH puts in `GPU Engine` instance names. Software
//! adapters (`DXGI_ADAPTER_FLAG_SOFTWARE`, e.g. Microsoft Basic Render Driver)
//! are skipped so the settings list only offers real GPUs.

use std::ffi::c_void;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::FARPROC;
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

use crate::monitor::aggregate::format_luid;
use crate::monitor::model::GpuAdapterInfo;
use crate::monitor::sysinfo::{wide, wide_to_string};

#[repr(C)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

/// `IID_IDXGIFactory1` = `{770aae78-f26f-4dba-a829-253c83d1b387}`.
const IID_IDXGIFACTORY1: Guid = Guid {
    data1: 0x770a_ae78,
    data2: 0xf26f,
    data3: 0x4dba,
    data4: [0xa8, 0x29, 0x25, 0x3c, 0x83, 0xd1, 0xb3, 0x87],
};

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Luid {
    low_part: u32,
    high_part: i32,
}

/// `DXGI_ADAPTER_DESC1` (dxgi.h).
#[repr(C)]
#[derive(Clone, Copy)]
struct AdapterDesc1 {
    description: [u16; 128],
    vendor_id: u32,
    device_id: u32,
    subsys_id: u32,
    revision: u32,
    dedicated_video_memory: usize,
    dedicated_system_memory: usize,
    shared_system_memory: usize,
    adapter_luid: Luid,
    flags: u32,
}

impl Default for AdapterDesc1 {
    fn default() -> Self {
        // SAFETY: all-zero is a valid DXGI_ADAPTER_DESC1 placeholder.
        unsafe { std::mem::zeroed() }
    }
}

const DXGI_ADAPTER_FLAG_SOFTWARE: u32 = 2;
const DXGI_ERROR_NOT_FOUND: i32 = 0x887A_0002u32 as i32;
/// `IDXGIFactory1::EnumAdapters1` (vtable slot in IDXGIFactory1, after IUnknown
/// 0-2, IDXGIObject 3-6 and IDXGIFactory 7-11).
const VTABLE_ENUM_ADAPTERS1: usize = 12;
/// `IDXGIAdapter1::GetDesc1` (after IUnknown 0-2, IDXGIObject 3-6,
/// IDXGIAdapter 7-9).
const VTABLE_GET_DESC1: usize = 10;
/// `IUnknown::Release`.
const VTABLE_RELEASE: usize = 2;

type CreateDxgiFactory1Fn = unsafe extern "system" fn(*const Guid, *mut *mut c_void) -> i32;
type EnumAdapters1Fn = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32;
type GetDesc1Fn = unsafe extern "system" fn(*mut c_void, *mut AdapterDesc1) -> i32;
type ReleaseFn = unsafe extern "system" fn(*mut c_void) -> u32;

/// Read vtable slot `index` of a COM object pointer as a function pointer.
unsafe fn vtable_function<T: Copy>(object: *mut c_void, index: usize) -> T {
    let vtable = *(object as *const *const *const c_void);
    let slot = *vtable.add(index);
    debug_assert_eq!(
        std::mem::size_of::<T>(),
        std::mem::size_of::<*const c_void>()
    );
    std::mem::transmute_copy::<*const c_void, T>(&slot)
}

type ProcFn = unsafe extern "system" fn() -> isize;

fn load_create_factory() -> Option<CreateDxgiFactory1Fn> {
    let name = wide("dxgi.dll");
    let module = unsafe { LoadLibraryW(name.as_ptr()) };
    if module.is_null() {
        return None;
    }
    let proc: FARPROC = unsafe { GetProcAddress(module, b"CreateDXGIFactory1\0".as_ptr()) };
    proc.map(|function| unsafe {
        std::mem::transmute::<ProcFn, CreateDxgiFactory1Fn>(function)
    })
}

/// Enumerate physical GPU adapters in DXGI order. Errors are swallowed: an
/// empty list simply means the settings picker offers only `自动`.
pub fn enumerate() -> Vec<GpuAdapterInfo> {
    let Some(create_factory) = load_create_factory() else {
        return Vec::new();
    };
    let mut factory: *mut c_void = null_mut();
    let hr = unsafe { create_factory(&IID_IDXGIFACTORY1, &mut factory) };
    if hr < 0 || factory.is_null() {
        return Vec::new();
    }
    let enum_adapters1: EnumAdapters1Fn = unsafe { vtable_function(factory, VTABLE_ENUM_ADAPTERS1) };
    let release_factory: ReleaseFn = unsafe { vtable_function(factory, VTABLE_RELEASE) };
    let mut adapters = Vec::new();
    let mut ordinal = 0u32;
    let mut index = 0u32;
    loop {
        let mut adapter: *mut c_void = null_mut();
        let hr = unsafe { enum_adapters1(factory, index, &mut adapter) };
        index = index.saturating_add(1);
        if hr == DXGI_ERROR_NOT_FOUND || hr < 0 || adapter.is_null() {
            break;
        }
        let get_desc1: GetDesc1Fn = unsafe { vtable_function(adapter, VTABLE_GET_DESC1) };
        let release_adapter: ReleaseFn = unsafe { vtable_function(adapter, VTABLE_RELEASE) };
        let mut desc = AdapterDesc1::default();
        let desc_hr = unsafe { get_desc1(adapter, &mut desc) };
        unsafe { release_adapter(adapter) };
        if desc_hr < 0 {
            continue;
        }
        if desc.flags & DXGI_ADAPTER_FLAG_SOFTWARE != 0 {
            continue;
        }
        let name = wide_to_string(desc.description.as_ptr());
        if name.is_empty() || name.eq_ignore_ascii_case("Microsoft Basic Render Driver") {
            continue;
        }
        adapters.push(GpuAdapterInfo {
            index: ordinal,
            luid: format_luid(desc.adapter_luid.high_part as u32, desc.adapter_luid.low_part),
            vendor_id: desc.vendor_id,
            is_nvidia: desc.vendor_id == 0x10DE || name.to_ascii_lowercase().contains("nvidia"),
            name,
        });
        ordinal = ordinal.saturating_add(1);
        if index > 32 {
            // Defensive: a driver reporting an endless adapter list.
            break;
        }
    }
    unsafe { release_factory(factory) };
    adapters
}

