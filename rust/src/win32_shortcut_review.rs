//! Windows-only, synchronous shortcut duplicate review.
//!
//! Integration (in `main.rs`/`windows_ui.rs`, when desired):
//! `mod win32_shortcut_review;` and call
//! `win32_shortcut_review::review_shortcuts(owner, root)` from the button
//! handler.  This file intentionally remains standalone until then.

#![cfg(windows)]

use std::ffi::{c_void, OsStr};
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::OnceLock;
use std::{mem::size_of, mem::zeroed};

use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{GetSysColorBrush, UpdateWindow, COLOR_BTNFACE};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::{
    InitCommonControlsEx, ICC_LISTVIEW_CLASSES, INITCOMMONCONTROLSEX, LVCF_TEXT, LVCF_WIDTH,
    LVCOLUMNW, LVIF_TEXT, LVIS_STATEIMAGEMASK, LVITEMW, LVM_GETITEMSTATE, LVM_INSERTCOLUMNW,
    LVM_INSERTITEMW, LVM_SETEXTENDEDLISTVIEWSTYLE, LVM_SETITEMSTATE, LVS_EX_CHECKBOXES, LVS_REPORT,
    LVS_SHOWSELALWAYS,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows_sys::Win32::UI::Shell::{SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow, DispatchMessageW, GetMessageW,
    IsDialogMessageW, IsWindow, LoadCursorW, RegisterClassW, SendMessageW, SetWindowLongPtrW,
    ShowWindow, TranslateMessage, BN_CLICKED, BS_DEFPUSHBUTTON, BS_PUSHBUTTON, CS_HREDRAW,
    CS_VREDRAW, GWLP_USERDATA, HMENU, IDC_ARROW, MSG, SW_SHOW, WM_CLOSE, WM_COMMAND, WNDCLASSW,
    WS_CAPTION, WS_CHILD, WS_CLIPCHILDREN, WS_EX_CLIENTEDGE, WS_EX_DLGMODALFRAME, WS_HSCROLL,
    WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};

use laideskla::partitions::scan_block;
use laideskla::shortcuts::{duplicate_groups, ShortcutRecord};

const RPC_E_CHANGED_MODE: i32 = -2147417850i32;
const CLSCTX_INPROC_SERVER: u32 = 1;
const STGM_READ: u32 = 0;
const CHECKLIST_ID_ACCEPT: u16 = 4101;
const CHECKLIST_ID_CANCEL: u16 = 4102;
const CHECKLIST_CLASS_NAME: &str = "LaiDeskLaShortcutChecklistV220";

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

impl Guid {
    const fn new(data1: u32, data2: u16, data3: u16, data4: [u8; 8]) -> Self {
        Self {
            data1,
            data2,
            data3,
            data4,
        }
    }
}

// CLSID_ShellLink, IID_IShellLinkW, and IID_IPersistFile from the Windows SDK.
const CLSID_SHELL_LINK: Guid = Guid::new(0x00021401, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_ISHELL_LINK_W: Guid = Guid::new(0x000214f9, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_IPERSIST_FILE: Guid = Guid::new(0x0000010b, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
// IID_IShellItemImageFactory (C# IconExtractor store-icon path).
const IID_ISHELL_ITEM_IMAGE_FACTORY: Guid =
    Guid::new(0xbcc18b79, 0xba16, 0x442f, [0x80, 0xc4, 0x8a, 0x59, 0xc3, 0x0c, 0x46, 0x3b]);

#[repr(C)]
struct UnknownVtbl {
    query_interface: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}

#[repr(C)]
struct ShellLinkVtbl {
    unknown: UnknownVtbl,
    get_path: unsafe extern "system" fn(*mut c_void, *mut u16, i32, *mut c_void, u32) -> i32,
    get_id_list: unsafe extern "system" fn(*mut c_void, *mut *mut c_void),
    set_id_list: usize,
    get_description: usize,
    set_description: usize,
    get_working_directory: usize,
    set_working_directory: usize,
    get_arguments: unsafe extern "system" fn(*mut c_void, *mut u16, i32) -> i32,
    set_arguments: usize,
    get_hotkey: usize,
    set_hotkey: usize,
    get_show_cmd: usize,
    set_show_cmd: usize,
    get_icon_location:
        unsafe extern "system" fn(*mut c_void, *mut u16, i32, *mut i32) -> i32,
}

#[repr(C)]
struct PersistFileVtbl {
    unknown: UnknownVtbl,
    get_class_id: usize,
    is_dirty: usize,
    load: unsafe extern "system" fn(*mut c_void, *const u16, u32) -> i32,
}

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoCreateInstance(
        rclsid: *const Guid,
        outer: *mut c_void,
        cls_context: u32,
        riid: *const Guid,
        result: *mut *mut c_void,
    ) -> i32;
    fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> i32;
    fn CoUninitialize();
    fn CoTaskMemFree(memory: *mut c_void);
}

#[repr(C)]
struct ImageFactoryVtbl {
    unknown: UnknownVtbl,
    get_image: unsafe extern "system" fn(
        *mut c_void,
        SizePx,
        i32,
        *mut *mut c_void,
    ) -> i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SizePx {
    cx: i32,
    cy: i32,
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn SHGetNameFromIDList(
        pidl: *mut c_void,
        sigdn: u32,
        name: *mut *mut u16,
    ) -> i32;
    fn SHCreateItemFromParsingName(
        path: *const u16,
        bind_ctx: *mut c_void,
        riid: *const Guid,
        result: *mut *mut c_void,
    ) -> i32;
    fn SHCreateItemFromIDList(
        pidl: *mut c_void,
        riid: *const Guid,
        result: *mut *mut c_void,
    ) -> i32;
    fn SHGetFileInfoW(
        path: *const u16,
        file_attributes: u32,
        info: *mut SHFILEINFOW,
        info_size: u32,
        flags: u32,
    ) -> usize;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn MessageBoxW(hwnd: HWND, text: *const u16, caption: *const u16, typ: u32) -> i32;
    fn GetIconInfo(icon: *mut c_void, info: *mut IconInfo) -> i32;
    fn CreateIconIndirect(info: *mut IconInfo) -> *mut c_void;
    fn PrivateExtractIconsW(
        file_name: *const u16,
        icon_index: i32,
        cx_icon: i32,
        cy_icon: i32,
        icon: *mut *mut c_void,
        icon_id: *mut u32,
        icons: u32,
        flags: u32,
    ) -> u32;
}

#[repr(C)]
struct IconInfo {
    is_icon: i32,
    x_hotspot: u32,
    y_hotspot: u32,
    mask_bitmap: *mut c_void,
    color_bitmap: *mut c_void,
}

#[repr(C)]
struct Bitmap {
    kind: i32,
    width: i32,
    height: i32,
    width_bytes: i32,
    planes: u16,
    bits_pixel: u16,
    bits: *mut c_void,
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn GetObjectW(object: *mut c_void, size: i32, data: *mut c_void) -> i32;
    fn GetBitmapBits(bitmap: *mut c_void, count: i32, data: *mut c_void) -> i32;
    fn DeleteObject(object: *mut c_void) -> i32;
    fn CreateBitmap(
        width: i32,
        height: i32,
        planes: u32,
        bits_pixel: u32,
        bits: *const c_void,
    ) -> *mut c_void;
    fn CreateCompatibleDC(dc: *mut c_void) -> *mut c_void;
    fn CreateDIBSection(
        dc: *mut c_void,
        info: *const BitmapInfo,
        usage: u32,
        bits: *mut *mut c_void,
        section: *mut c_void,
        offset: u32,
    ) -> *mut c_void;
    fn SelectObject(dc: *mut c_void, object: *mut c_void) -> *mut c_void;
    fn DeleteDC(dc: *mut c_void) -> i32;
}

#[repr(C)]
struct BitmapInfoHeader {
    size: u32,
    width: i32,
    height: i32,
    planes: u16,
    bit_count: u16,
    compression: u32,
    size_image: u32,
    x_pels_per_meter: i32,
    y_pels_per_meter: i32,
    clr_used: u32,
    clr_important: u32,
}

#[repr(C)]
struct BitmapInfo {
    header: BitmapInfoHeader,
    colors: [u32; 3],
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetDC(hwnd: HWND) -> *mut c_void;
    fn ReleaseDC(hwnd: HWND, dc: *mut c_void) -> i32;
    fn DrawIconEx(
        dc: *mut c_void,
        x: i32,
        y: i32,
        icon: *mut c_void,
        width: i32,
        height: i32,
        step: u32,
        brush: *mut c_void,
        flags: u32,
    ) -> i32;
}

/// Offscreen DrawIconEx render check: draw the icon on desktop teal
/// exactly like paint_box (DI_NORMAL) and count pixels that differ
/// from the background. A broken AND mask renders as a blank/white
/// document even when the color bitmap holds the real logo.
pub fn icon_render_diff_pixels(icon: usize, size_px: i32) -> Option<usize> {
    unsafe {
        let screen = GetDC(null_mut());
        if screen.is_null() {
            return None;
        }
        let dc = CreateCompatibleDC(screen);
        let info = BitmapInfo {
            header: BitmapInfoHeader {
                size: size_of::<BitmapInfoHeader>() as u32,
                width: size_px,
                height: -size_px,
                planes: 1,
                bit_count: 32,
                compression: 0,
                size_image: 0,
                x_pels_per_meter: 0,
                y_pels_per_meter: 0,
                clr_used: 0,
                clr_important: 0,
            },
            colors: [0; 3],
        };
        let mut bits: *mut c_void = null_mut();
        let dib = CreateDIBSection(dc, &info, 0, &mut bits, null_mut(), 0);
        let result = if dc.is_null() || dib.is_null() || bits.is_null() {
            None
        } else {
            let pixels =
                std::slice::from_raw_parts_mut(bits as *mut u32, (size_px * size_px) as usize);
            // Desktop teal #2D7D9A as BGRA.
            pixels.fill(0xff9a_7d2d);
            let old = SelectObject(dc, dib);
            // DI_NORMAL = 3, same as paint_box.
            let drawn = DrawIconEx(
                dc,
                0,
                0,
                icon as *mut c_void,
                size_px,
                size_px,
                0,
                null_mut(),
                3,
            );
            SelectObject(dc, old);
            (drawn != 0).then(|| {
                pixels
                    .iter()
                    .filter(|pixel| **pixel != 0xff9a_7d2d)
                    .count()
            })
        };
        if !dib.is_null() {
            DeleteObject(dib);
        }
        if !dc.is_null() {
            DeleteDC(dc);
        }
        ReleaseDC(null_mut(), screen);
        result
    }
}

fn wide(value: impl AsRef<OsStr>) -> Vec<u16> {
    value
        .as_ref()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn hr_error(operation: &str, hr: i32) -> String {
    format!("{operation} failed (HRESULT 0x{:08x})", hr as u32)
}

unsafe fn release(object: *mut c_void) {
    if !object.is_null() {
        let vtbl = *(object as *mut *mut UnknownVtbl);
        ((*vtbl).release)(object);
    }
}

unsafe fn query_interface(object: *mut c_void, iid: &Guid) -> Result<*mut c_void, String> {
    let vtbl = *(object as *mut *mut UnknownVtbl);
    let mut result = null_mut();
    let hr = ((*vtbl).query_interface)(object, iid, &mut result);
    if hr < 0 || result.is_null() {
        Err(hr_error("QueryInterface", hr))
    } else {
        Ok(result)
    }
}

fn trim_nul(buffer: &[u16]) -> String {
    let length = buffer
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..length])
}

/// Resolve one .lnk. Any malformed link or failed ShellLink call is skipped by
/// the caller; fixed-size buffers are deliberately one unit larger than the
/// API capacity so the resulting Rust strings are always NUL-terminated.
unsafe fn resolve_link(path: &Path) -> Result<(String, String), String> {
    let mut shell_link = null_mut();
    let hr = CoCreateInstance(
        &CLSID_SHELL_LINK,
        null_mut(),
        CLSCTX_INPROC_SERVER,
        &IID_ISHELL_LINK_W,
        &mut shell_link,
    );
    if hr < 0 || shell_link.is_null() {
        return Err(hr_error("CoCreateInstance(CLSID_ShellLink)", hr));
    }

    let result = (|| {
        let persist = query_interface(shell_link, &IID_IPERSIST_FILE)?;
        let load_result = {
            let file = wide(path);
            let vtbl = *(persist as *mut *mut PersistFileVtbl);
            ((*vtbl).load)(persist, file.as_ptr(), STGM_READ)
        };
        if load_result < 0 {
            release(persist);
            return Err(hr_error("IPersistFile::Load", load_result));
        }

        let mut target_buffer = vec![0u16; 32768 + 1];
        let mut argument_buffer = vec![0u16; 32768 + 1];
        let link_vtbl = *(shell_link as *mut *mut ShellLinkVtbl);
        let target_hr =
            ((*link_vtbl).get_path)(shell_link, target_buffer.as_mut_ptr(), 32768, null_mut(), 0);
        let argument_hr =
            ((*link_vtbl).get_arguments)(shell_link, argument_buffer.as_mut_ptr(), 32768);
        release(persist);
        if target_hr < 0 {
            return Err(hr_error("IShellLinkW::GetPath", target_hr));
        }
        if argument_hr < 0 {
            return Err(hr_error("IShellLinkW::GetArguments", argument_hr));
        }
        let target = trim_nul(&target_buffer);
        if target.trim().is_empty() {
            return Err("shortcut has an empty target".to_owned());
        }
        Ok((target, trim_nul(&argument_buffer)))
    })();
    release(shell_link);
    result
}

fn display_name(path: &Path) -> String {
    path.file_stem()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn is_lnk(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("lnk"))
}

unsafe fn is_fully_transparent_icon(icon: usize) -> bool {
    let mut info: IconInfo = zeroed();
    if GetIconInfo(icon as *mut c_void, &mut info) == 0 {
        return false;
    }
    let blank = if info.color_bitmap.is_null() {
        false
    } else {
        let mut bitmap: Bitmap = zeroed();
        let got = GetObjectW(
            info.color_bitmap,
            size_of::<Bitmap>() as i32,
            &mut bitmap as *mut Bitmap as *mut c_void,
        );
        if got == size_of::<Bitmap>() as i32
            && bitmap.bits_pixel == 32
            && bitmap.width_bytes > 0
            && bitmap.height > 0
        {
            let byte_count = bitmap.width_bytes.saturating_mul(bitmap.height);
            if byte_count > 0 && byte_count <= 16 * 1024 * 1024 {
                let mut pixels = vec![0u8; byte_count as usize];
                let read = GetBitmapBits(
                    info.color_bitmap,
                    byte_count,
                    pixels.as_mut_ptr() as *mut c_void,
                );
                read == byte_count && pixels.iter().all(|pixel| *pixel == 0)
            } else {
                false
            }
        } else {
            false
        }
    };
    if !info.mask_bitmap.is_null() {
        DeleteObject(info.mask_bitmap);
    }
    if !info.color_bitmap.is_null() {
        DeleteObject(info.color_bitmap);
    }
    blank
}

/// Non-transparent pixel count of a 32bpp color bitmap; None when the
/// bitmap shape cannot be inspected.
unsafe fn bitmap_opaque_pixels(bitmap: *mut c_void) -> Option<usize> {
    if bitmap.is_null() {
        return None;
    }
    let mut info: Bitmap = zeroed();
    let got = GetObjectW(
        bitmap,
        size_of::<Bitmap>() as i32,
        &mut info as *mut Bitmap as *mut c_void,
    );
    if got != size_of::<Bitmap>() as i32
        || info.bits_pixel != 32
        || info.width_bytes <= 0
        || info.height == 0
    {
        return None;
    }
    let byte_count = info.width_bytes.saturating_mul(info.height.abs());
    if byte_count <= 0 || byte_count > 16 * 1024 * 1024 {
        return None;
    }
    let mut pixels = vec![0u8; byte_count as usize];
    let read = GetBitmapBits(bitmap, byte_count, pixels.as_mut_ptr() as *mut c_void);
    if read != byte_count {
        return None;
    }
    Some(
        pixels
            .chunks_exact(4)
            .filter(|pixel| pixel[3] > 16)
            .count(),
    )
}

pub fn icon_pixel_hash(icon: usize) -> Option<(i32, i32, u64)> {
    unsafe {
        let mut info: IconInfo = zeroed();
        if GetIconInfo(icon as *mut c_void, &mut info) == 0 {
            return None;
        }
        let result = (|| {
            let mut bitmap: Bitmap = zeroed();
            let got = GetObjectW(
                info.color_bitmap,
                size_of::<Bitmap>() as i32,
                &mut bitmap as *mut Bitmap as *mut c_void,
            );
            if got != size_of::<Bitmap>() as i32 || bitmap.bits_pixel != 32 {
                return None;
            }
            let byte_count = bitmap.width_bytes.saturating_mul(bitmap.height.abs());
            if byte_count <= 0 || byte_count > 16 * 1024 * 1024 {
                return None;
            }
            let mut pixels = vec![0u8; byte_count as usize];
            if GetBitmapBits(
                info.color_bitmap,
                byte_count,
                pixels.as_mut_ptr() as *mut c_void,
            ) != byte_count
            {
                return None;
            }
            let mut hash = 1469598103934665603u64;
            for byte in &pixels {
                hash ^= *byte as u64;
                hash = hash.wrapping_mul(1099511628211);
            }
            Some((bitmap.width, bitmap.height.abs(), hash))
        })();
        if !info.mask_bitmap.is_null() {
            DeleteObject(info.mask_bitmap);
        }
        if !info.color_bitmap.is_null() {
            DeleteObject(info.color_bitmap);
        }
        result
    }
}

/// Non-zero byte count of the icon AND mask; a correct alpha icon
/// mask is all zero.
pub fn icon_mask_nonzero_bytes(icon: usize) -> Option<usize> {
    unsafe {
        let mut info: IconInfo = zeroed();
        if GetIconInfo(icon as *mut c_void, &mut info) == 0 {
            return None;
        }
        let result = (|| {
            let mut bitmap: Bitmap = zeroed();
            let got = GetObjectW(
                info.mask_bitmap,
                size_of::<Bitmap>() as i32,
                &mut bitmap as *mut Bitmap as *mut c_void,
            );
            if got != size_of::<Bitmap>() as i32 || bitmap.width_bytes <= 0 {
                return None;
            }
            let byte_count = bitmap.width_bytes.saturating_mul(bitmap.height.abs());
            if byte_count <= 0 || byte_count > 1024 * 1024 {
                return None;
            }
            let mut bits = vec![0u8; byte_count as usize];
            if GetBitmapBits(
                info.mask_bitmap,
                byte_count,
                bits.as_mut_ptr() as *mut c_void,
            ) != byte_count
            {
                return None;
            }
            Some(bits.iter().filter(|byte| **byte != 0).count())
        })();
        if !info.mask_bitmap.is_null() {
            DeleteObject(info.mask_bitmap);
        }
        if !info.color_bitmap.is_null() {
            DeleteObject(info.color_bitmap);
        }
        result
    }
}

pub fn icon_opaque_pixels(icon: usize) -> Option<usize> {
    unsafe {
        let mut info: IconInfo = zeroed();
        if GetIconInfo(icon as *mut c_void, &mut info) == 0 {
            return None;
        }
        let count = bitmap_opaque_pixels(info.color_bitmap);
        if !info.mask_bitmap.is_null() {
            DeleteObject(info.mask_bitmap);
        }
        if !info.color_bitmap.is_null() {
            DeleteObject(info.color_bitmap);
        }
        count
    }
}

/// Store/UWP icon via IShellItemImageFactory on the shortcut's PIDL
/// target (shell:AppsFolder\\AUMID), exactly like C# IconExtractor.
/// SHGetFileInfo(SHGFI_PIDL) instead returns the generic white
/// document icon for these targets -- non-transparent, so the blank
/// check passed and it got cached (2026-12-17: only PWA icons came
/// back, store apps stayed blank documents).
unsafe fn pidl_image_factory_icon(pidl: *mut c_void, size_px: i32) -> Option<usize> {
    pidl_image_factory_icon_flags(pidl, size_px, 0x4 | 0x1)
}
unsafe fn pidl_image_factory_icon_flags(
    pidl: *mut c_void,
    size_px: i32,
    flags: i32,
) -> Option<usize> {
    let mut factory = null_mut();
    let hr = SHCreateItemFromIDList(
        pidl,
        &IID_ISHELL_ITEM_IMAGE_FACTORY,
        &mut factory,
    );
    if hr < 0 || factory.is_null() {
        return None;
    }
    let result = (|| {
        let vtbl = *(factory as *mut *mut ImageFactoryVtbl);
        let mut bitmap = null_mut();
        let hr = ((*vtbl).get_image)(
            factory,
            SizePx {
                cx: size_px.max(16),
                cy: size_px.max(16),
            },
            flags,
            &mut bitmap,
        );
        if hr < 0 || bitmap.is_null() {
            return None;
        }
        let opaque = bitmap_opaque_pixels(bitmap);
        if opaque == Some(0) {
            DeleteObject(bitmap);
            return None;
        }
        let mut info: Bitmap = zeroed();
        let got = GetObjectW(
            bitmap,
            size_of::<Bitmap>() as i32,
            &mut info as *mut Bitmap as *mut c_void,
        );
        if got != size_of::<Bitmap>() as i32 || info.width <= 0 || info.height == 0 {
            DeleteObject(bitmap);
            return None;
        }
        // AND mask must be all-zero for a 32bpp alpha color bitmap.
        // CreateBitmap with NULL bits leaves the mask undefined; the
        // garbage mask made DrawIconEx render store icons as blank
        // white documents even though the color bitmap held the real
        // logo (2026-12-17, store apps). Monochrome
        // scan lines are WORD-aligned.
        let mask_row_bytes = ((info.width + 15) / 16) * 2;
        let mask_bits = vec![0u8; (mask_row_bytes * info.height.abs()) as usize];
        let mask = CreateBitmap(
            info.width,
            info.height.abs(),
            1,
            1,
            mask_bits.as_ptr() as *const c_void,
        );
        if mask.is_null() {
            DeleteObject(bitmap);
            return None;
        }
        let mut icon_info = IconInfo {
            is_icon: 1,
            x_hotspot: 0,
            y_hotspot: 0,
            mask_bitmap: mask,
            color_bitmap: bitmap,
        };
        let icon = CreateIconIndirect(&mut icon_info);
        // CreateIconIndirect copies both bitmaps.
        DeleteObject(mask);
        DeleteObject(bitmap);
        (!icon.is_null()).then_some(icon as usize)
    })();
    release(factory);
    result
}

/// Return the Shell icon for a shortcut's PIDL target when available. The
/// caller owns the returned HICON and must destroy it with DestroyIcon.
pub fn pidl_icon_for_shortcut(path: &Path, size_px: i32) -> Option<usize> {
    unsafe {
        let init = CoInitializeEx(null_mut(), 2);
        if init < 0 {
            return None;
        }
        let icon = (|| {
            let mut shell_link = null_mut();
            let hr = CoCreateInstance(
                &CLSID_SHELL_LINK,
                null_mut(),
                CLSCTX_INPROC_SERVER,
                &IID_ISHELL_LINK_W,
                &mut shell_link,
            );
            if hr < 0 || shell_link.is_null() {
                return None;
            }
            let result = (|| {
                let persist = query_interface(shell_link, &IID_IPERSIST_FILE).ok()?;
                let file = wide(path);
                let persist_vtbl = *(persist as *mut *mut PersistFileVtbl);
                let load = ((*persist_vtbl).load)(persist, file.as_ptr(), STGM_READ);
                release(persist);
                if load < 0 {
                    return None;
                }
                let mut pidl = null_mut();
                let link_vtbl = *(shell_link as *mut *mut ShellLinkVtbl);
                ((*link_vtbl).get_id_list)(shell_link, &mut pidl);
                if pidl.is_null() {
                    return None;
                }
                let factory_icon = pidl_image_factory_icon(pidl, size_px);
                if factory_icon.is_some() {
                    CoTaskMemFree(pidl);
                    return factory_icon;
                }
                let mut info = SHFILEINFOW::default();
                let found = SHGetFileInfoW(
                    pidl as *const u16,
                    0,
                    &mut info,
                    std::mem::size_of::<SHFILEINFOW>() as u32,
                    SHGFI_ICON | SHGFI_LARGEICON | 0x0000_0008, // SHGFI_PIDL
                );
                CoTaskMemFree(pidl);
                (found != 0 && !info.hIcon.is_null()).then_some(info.hIcon as usize)
            })();
            release(shell_link);
            result
        })();
        CoUninitialize();
        if let Some(handle) = icon {
            if is_fully_transparent_icon(handle) {
                DestroyIcon(handle as _);
                None
            } else {
                Some(handle)
            }
        } else {
            None
        }
    }
}

/// SHGetFileInfo large icon for a file path itself; fully transparent
/// results count as missing. Caller owns the HICON.
pub fn file_icon(path: &Path) -> Option<usize> {
    unsafe {
        let mut info = SHFILEINFOW::default();
        let path_wide = wide(path);
        let found = SHGetFileInfoW(
            path_wide.as_ptr(),
            0,
            &mut info,
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        );
        if found == 0 || info.hIcon.is_null() {
            return None;
        }
        let handle = info.hIcon as usize;
        if is_fully_transparent_icon(handle) {
            DestroyIcon(handle as _);
            None
        } else {
            Some(handle)
        }
    }
}

/// Icon for a .lnk, ordered like the C# extractor effectively behaved:
/// a shortcut with an explicit IconLocation (Chrome/Edge PWA shortcuts
/// point at their .ico under "Web Applications") must use that icon —
/// PIDL-first returned the chrome_proxy.exe icon and every PWA looked
/// alike (2026-12-17). Store/UWP shortcuts have no IconLocation and no
/// file target, so they keep PIDL-first with the .lnk icon as fallback.
pub fn shortcut_icon(path: &Path, size_px: i32) -> Option<usize> {
    let icon_location: Option<(String, i32)> = unsafe {
        let init = CoInitializeEx(null_mut(), 2);
        if init < 0 {
            None
        } else {
            let found = (|| {
                let mut shell_link = null_mut();
                let hr = CoCreateInstance(
                    &CLSID_SHELL_LINK,
                    null_mut(),
                    CLSCTX_INPROC_SERVER,
                    &IID_ISHELL_LINK_W,
                    &mut shell_link,
                );
                if hr < 0 || shell_link.is_null() {
                    return None;
                }
                let result = (|| {
                    let persist = query_interface(shell_link, &IID_IPERSIST_FILE).ok()?;
                    let file = wide(path);
                    let persist_vtbl = *(persist as *mut *mut PersistFileVtbl);
                    let load = ((*persist_vtbl).load)(persist, file.as_ptr(), STGM_READ);
                    release(persist);
                    if load < 0 {
                        return None;
                    }
                    let mut buffer = vec![0u16; 32768 + 1];
                    let mut index = 0i32;
                    let link_vtbl = *(shell_link as *mut *mut ShellLinkVtbl);
                    let hr = ((*link_vtbl).get_icon_location)(
                        shell_link,
                        buffer.as_mut_ptr(),
                        32768,
                        &mut index,
                    );
                    let location = trim_nul(&buffer);
                    (hr >= 0 && !location.trim().is_empty()).then_some((location, index))
                })();
                release(shell_link);
                result
            })();
            CoUninitialize();
            found
        }
    };
    match icon_location {
        Some((location, index)) => {
            // Extract straight from the IconLocation file (.ico for PWA
            // shortcuts): SHGetFileInfo on the .lnk intermittently
            // returned the generic document icon right after startup
            // (2026-12-17, same build correct one run, generic the next).
            extract_icon_file(&location, index, size_px)
                .or_else(|| file_icon(path))
                .or_else(|| pidl_icon_for_shortcut(path, size_px))
        }
        None => pidl_icon_for_shortcut(path, size_px).or_else(|| file_icon(path)),
    }
}

/// PrivateExtractIcons at the exact display size; caller owns the HICON.
fn extract_icon_file(location: &str, index: i32, size_px: i32) -> Option<usize> {
    unsafe {
        let wide_location = wide(location);
        let mut icon: *mut c_void = null_mut();
        let mut icon_id = 0u32;
        let count = PrivateExtractIconsW(
            wide_location.as_ptr(),
            index,
            size_px,
            size_px,
            &mut icon,
            &mut icon_id,
            1,
            0,
        );
        if count == 0 || icon.is_null() {
            return None;
        }
        let handle = icon as usize;
        if is_fully_transparent_icon(handle) {
            DestroyIcon(handle as _);
            None
        } else {
            Some(handle)
        }
    }
}


fn dump_icon_bmp(icon: usize) {
    unsafe {
        let mut info: IconInfo = zeroed();
        if GetIconInfo(icon as *mut c_void, &mut info) == 0 {
            return;
        }
        let mut bitmap: Bitmap = zeroed();
        if GetObjectW(
            info.color_bitmap,
            size_of::<Bitmap>() as i32,
            &mut bitmap as *mut Bitmap as *mut c_void,
        ) == size_of::<Bitmap>() as i32
            && bitmap.bits_pixel == 32
        {
            let byte_count = bitmap.width_bytes.saturating_mul(bitmap.height.abs());
            let mut pixels = vec![0u8; byte_count as usize];
            if GetBitmapBits(
                info.color_bitmap,
                byte_count,
                pixels.as_mut_ptr() as *mut c_void,
            ) == byte_count
            {
                // 32bpp BMP, bottom-up rows as stored by GetBitmapBits.
                let file_size = 54 + byte_count as u32;
                let mut out = Vec::new();
                out.extend_from_slice(b"BM");
                out.extend_from_slice(&file_size.to_le_bytes());
                out.extend_from_slice(&[0u8; 4]);
                out.extend_from_slice(&54u32.to_le_bytes());
                out.extend_from_slice(&40u32.to_le_bytes());
                out.extend_from_slice(&bitmap.width.to_le_bytes());
                out.extend_from_slice(&bitmap.height.abs().to_le_bytes());
                out.extend_from_slice(&1u16.to_le_bytes());
                out.extend_from_slice(&32u16.to_le_bytes());
                out.extend_from_slice(&[0u8; 24]);
                out.extend_from_slice(&pixels);
                let base = std::env::var_os("TEMP")
                    .map(std::path::PathBuf::from)
                    .unwrap_or_else(std::env::temp_dir);
                let _ = std::fs::write(base.join("df-icon-dump.bmp"), out);
            }
        }
        if !info.mask_bitmap.is_null() {
            DeleteObject(info.mask_bitmap);
        }
        if !info.color_bitmap.is_null() {
            DeleteObject(info.color_bitmap);
        }
    }
}

pub fn run_icon_probe(path: &Path) -> Result<String, String> {
    if !is_lnk(path) {
        return Err("icon-probe expects a .lnk file".into());
    }
    let mut lines = Vec::new();
    match shortcut_icon(path, 72) {
        Some(icon) => {
            lines.push(format!(
                "final opaque={:?} mask_nonzero={:?} render_diff={:?} dims_hash={:?}",
                icon_opaque_pixels(icon),
                icon_mask_nonzero_bytes(icon),
                icon_render_diff_pixels(icon, 72),
                icon_pixel_hash(icon).map(|(w, h, hash)| (w, h, format!("{hash:016x}")))
            ));
            dump_icon_bmp(icon);
            unsafe { DestroyIcon(icon as _) };
        }
        None => lines.push("final none".into()),
    }
    // Stage diagnostics for store shortcuts: parsing name of the PIDL
    // target plus factory results at several sizes/flags, so a generic
    // document icon (identical hash across apps) is distinguishable
    // from a real app logo.
    unsafe {
        let init = CoInitializeEx(null_mut(), 2);
        if init >= 0 {
            let mut shell_link = null_mut();
            if CoCreateInstance(
                &CLSID_SHELL_LINK,
                null_mut(),
                CLSCTX_INPROC_SERVER,
                &IID_ISHELL_LINK_W,
                &mut shell_link,
            ) >= 0
                && !shell_link.is_null()
            {
                if let Ok(persist) = query_interface(shell_link, &IID_IPERSIST_FILE) {
                    let file = wide(path);
                    let vtbl = *(persist as *mut *mut PersistFileVtbl);
                    let load = ((*vtbl).load)(persist, file.as_ptr(), STGM_READ);
                    release(persist);
                    if load >= 0 {
                        let mut pidl = null_mut();
                        let link_vtbl = *(shell_link as *mut *mut ShellLinkVtbl);
                        ((*link_vtbl).get_id_list)(shell_link, &mut pidl);
                        if !pidl.is_null() {
                            for sigdn in [0x80028000u32, 0x80018000, 0x80058000] {
                                let mut name: *mut u16 = null_mut();
                                let hr = SHGetNameFromIDList(pidl, sigdn, &mut name);
                                if hr >= 0 && !name.is_null() {
                                    let mut len = 0usize;
                                    while *name.add(len) != 0 {
                                        len += 1;
                                    }
                                    let text = String::from_utf16_lossy(
                                        std::slice::from_raw_parts(name, len),
                                    );
                                    lines.push(format!("sigdn {sigdn:08x} = {text}"));
                                    CoTaskMemFree(name as *mut c_void);
                                } else {
                                    lines.push(format!("sigdn {sigdn:08x} hr={hr:08x}"));
                                }
                            }
                            for (size, flags) in
                                [(72, 0x5), (72, 0x4), (256, 0x5), (256, 0x0), (48, 0x5)]
                            {
                                match pidl_image_factory_icon_flags(pidl, size, flags) {
                                    Some(icon) => {
                                        lines.push(format!(
                                            "factory size={size} flags={flags} opaque={:?} dims_hash={:?}",
                                            icon_opaque_pixels(icon),
                                            icon_pixel_hash(icon).map(|(w, h, hash)| (
                                                w,
                                                h,
                                                format!("{hash:016x}")
                                            ))
                                        ));
                                        DestroyIcon(icon as _);
                                    }
                                    None => lines
                                        .push(format!("factory size={size} flags={flags} none")),
                                }
                            }
                            CoTaskMemFree(pidl);
                        }
                    }
                }
                release(shell_link);
            }
            CoUninitialize();
        }
    }
    Ok(lines.join(" | "))
}

fn add_folder(records: &mut Vec<ShortcutRecord>, folder: &Path, is_desktop: bool) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !is_lnk(&path) || !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let Ok((target, arguments)) = (unsafe { resolve_link(&path) }) else {
            continue;
        };
        records.push(ShortcutRecord {
            display: display_name(&path),
            path,
            target,
            arguments,
            is_desktop,
        });
    }
}

fn desktop_roots() -> impl Iterator<Item = (PathBuf, bool)> {
    let mut roots = Vec::new();
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        roots.push((PathBuf::from(profile).join("Desktop"), true));
    }
    if let Some(public) = std::env::var_os("PUBLIC") {
        roots.push((PathBuf::from(public).join("Desktop"), true));
    }
    roots.into_iter()
}

struct ChecklistState {
    list: HWND,
    done: bool,
    selected: Option<Vec<bool>>,
    item_count: usize,
}

fn initialize_list_view() -> Result<(), String> {
    let controls = INITCOMMONCONTROLSEX {
        dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_LISTVIEW_CLASSES,
    };
    if unsafe { InitCommonControlsEx(&controls) } == 0 {
        Err("无法初始化快捷方式复查列表控件".to_owned())
    } else {
        Ok(())
    }
}

unsafe extern "system" fn checklist_window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_COMMAND && ((wparam >> 16) & 0xffff) as u16 == BN_CLICKED as u16 {
        let id = (wparam & 0xffff) as u16;
        let state_ptr =
            windows_sys::Win32::UI::WindowsAndMessaging::GetWindowLongPtrW(hwnd, GWLP_USERDATA)
                as *mut ChecklistState;
        if !state_ptr.is_null() && (id == CHECKLIST_ID_ACCEPT || id == CHECKLIST_ID_CANCEL) {
            let state = &mut *state_ptr;
            if id == CHECKLIST_ID_ACCEPT {
                state.selected = Some(
                    (0..state.item_count)
                        .map(|index| {
                            (SendMessageW(
                                state.list,
                                LVM_GETITEMSTATE,
                                index,
                                LVIS_STATEIMAGEMASK as LPARAM,
                            ) as u32
                                & LVIS_STATEIMAGEMASK)
                                >> 12
                                == 2
                        })
                        .collect(),
                );
            }
            state.done = true;
            DestroyWindow(hwnd);
            return 0;
        }
    } else if message == WM_CLOSE {
        let state_ptr =
            windows_sys::Win32::UI::WindowsAndMessaging::GetWindowLongPtrW(hwnd, GWLP_USERDATA)
                as *mut ChecklistState;
        if !state_ptr.is_null() {
            (*state_ptr).done = true;
        }
        DestroyWindow(hwnd);
        return 0;
    }
    DefWindowProcW(hwnd, message, wparam, lparam)
}

fn register_checklist_class() -> Result<(), String> {
    static REGISTERED: OnceLock<Result<(), String>> = OnceLock::new();
    REGISTERED
        .get_or_init(|| unsafe {
            let class_name = wide(OsStr::new(CHECKLIST_CLASS_NAME));
            let instance = GetModuleHandleW(std::ptr::null());
            let class = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(checklist_window_proc),
                hInstance: instance,
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                hbrBackground: GetSysColorBrush(COLOR_BTNFACE),
                lpszClassName: class_name.as_ptr(),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                Err("无法注册快捷方式复查清单窗口".to_owned())
            } else {
                Ok(())
            }
        })
        .clone()
}

fn safe_line(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if character == '\r' || character == '\n' {
                ' '
            } else {
                character
            }
        })
        .collect()
}

fn show_duplicate_checklist(
    owner: HWND,
    duplicates: &[ShortcutRecord],
) -> Result<Option<Vec<bool>>, String> {
    if duplicates.is_empty() {
        return Ok(Some(Vec::new()));
    }
    register_checklist_class()?;
    initialize_list_view()?;
    let mut state = Box::new(ChecklistState {
        list: null_mut(),
        done: false,
        selected: None,
        item_count: duplicates.len(),
    });
    let class_name = wide(OsStr::new(CHECKLIST_CLASS_NAME));
    let title = wide(OsStr::new("快捷方式复查"));
    let instance: HINSTANCE = unsafe { GetModuleHandleW(std::ptr::null()) };
    unsafe { EnableWindow(owner, 0) };
    let window = unsafe {
        CreateWindowExW(
            WS_EX_DLGMODALFRAME,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN,
            100,
            100,
            920,
            650,
            owner,
            null_mut(),
            instance,
            null_mut(),
        )
    };
    if window.is_null() {
        unsafe { EnableWindow(owner, 1) };
        return Err("无法创建快捷方式复查清单窗口".to_owned());
    }
    unsafe {
        SetWindowLongPtrW(
            window,
            GWLP_USERDATA,
            (&mut *state as *mut ChecklistState) as isize,
        );
    }

    let instruction = wide(OsStr::new(
        "默认勾选要删除的多余副本（每组保留桌面副本）。取消勾选即可保留该项。",
    ));
    let static_class = wide(OsStr::new("STATIC"));
    let list_class = wide(OsStr::new("SysListView32"));
    let button_class = wide(OsStr::new("BUTTON"));
    let ok_label = wide(OsStr::new("删除勾选项"));
    let cancel_label = wide(OsStr::new("取消"));
    let column_text = wide(OsStr::new("重复快捷方式（勾选要删除）"));
    unsafe {
        let label_control = CreateWindowExW(
            0,
            static_class.as_ptr(),
            instruction.as_ptr(),
            WS_CHILD | WS_VISIBLE,
            16,
            14,
            875,
            38,
            window,
            null_mut(),
            instance,
            null_mut(),
        );
        state.list = CreateWindowExW(
            WS_EX_CLIENTEDGE,
            list_class.as_ptr(),
            std::ptr::null(),
            WS_CHILD
                | WS_VISIBLE
                | WS_TABSTOP
                | WS_VSCROLL
                | WS_HSCROLL
                | LVS_REPORT
                | LVS_SHOWSELALWAYS,
            16,
            58,
            875,
            520,
            window,
            4200usize as HMENU,
            instance,
            null_mut(),
        );
        let accept_button = CreateWindowExW(
            0,
            button_class.as_ptr(),
            ok_label.as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
            650,
            588,
            145,
            30,
            window,
            CHECKLIST_ID_ACCEPT as usize as HMENU,
            instance,
            null_mut(),
        );
        let cancel_button = CreateWindowExW(
            0,
            button_class.as_ptr(),
            cancel_label.as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
            806,
            588,
            85,
            30,
            window,
            CHECKLIST_ID_CANCEL as usize as HMENU,
            instance,
            null_mut(),
        );
        if label_control.is_null()
            || state.list.is_null()
            || accept_button.is_null()
            || cancel_button.is_null()
        {
            DestroyWindow(window);
            EnableWindow(owner, 1);
            return Err("无法创建快捷方式复查清单控件".to_owned());
        }
        SendMessageW(
            state.list,
            LVM_SETEXTENDEDLISTVIEWSTYLE,
            LVS_EX_CHECKBOXES as usize,
            LVS_EX_CHECKBOXES as LPARAM,
        );
        let mut column = LVCOLUMNW {
            mask: LVCF_TEXT | LVCF_WIDTH,
            cx: 1600,
            pszText: column_text.as_ptr() as *mut u16,
            ..Default::default()
        };
        SendMessageW(
            state.list,
            LVM_INSERTCOLUMNW,
            0,
            &mut column as *mut LVCOLUMNW as LPARAM,
        );
        for (index, item) in duplicates.iter().enumerate() {
            let label = format!(
                "{} — 目标：{} — 参数：{} — 路径：{}",
                safe_line(&item.display),
                safe_line(&item.target),
                safe_line(&item.arguments),
                safe_line(&item.path.to_string_lossy())
            );
            let mut label_wide = wide(OsStr::new(&label));
            let mut native_item = LVITEMW {
                mask: LVIF_TEXT,
                iItem: index as i32,
                pszText: label_wide.as_mut_ptr(),
                cchTextMax: label_wide.len() as i32,
                ..Default::default()
            };
            if SendMessageW(
                state.list,
                LVM_INSERTITEMW,
                0,
                &mut native_item as *mut LVITEMW as LPARAM,
            ) < 0
            {
                DestroyWindow(window);
                EnableWindow(owner, 1);
                return Err("无法加入快捷方式复查列表项".to_owned());
            }
            let mut check_state = LVITEMW {
                state: 2 << 12,
                stateMask: LVIS_STATEIMAGEMASK,
                ..Default::default()
            };
            SendMessageW(
                state.list,
                LVM_SETITEMSTATE,
                index,
                &mut check_state as *mut LVITEMW as LPARAM,
            );
        }
        ShowWindow(window, SW_SHOW);
        UpdateWindow(window);
    }

    while !state.done {
        let mut message = MSG::default();
        let received = unsafe { GetMessageW(&mut message, null_mut(), 0, 0) };
        if received <= 0 {
            state.done = true;
            break;
        }
        let is_dialog_message = unsafe { IsDialogMessageW(window, &message) };
        if is_dialog_message == 0 {
            unsafe {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
    unsafe {
        if IsWindow(window) != 0 {
            DestroyWindow(window);
        }
        EnableWindow(owner, 1);
    }
    Ok(state.selected.take())
}

/// Scan desktop/public desktop and top-level .lnk files in all 2–5 numbered
/// partition folders below `root`, then present one native prechecked checkbox list.
/// Deletions always go to the recycle bin through `win32_shell`.
pub fn review_shortcuts(owner: HWND, root: &Path) -> Result<usize, String> {
    unsafe {
        let init = CoInitializeEx(null_mut(), 2);
        if init == RPC_E_CHANGED_MODE {
            return Err(
                "CoInitializeEx: RPC_E_CHANGED_MODE; shortcut review requires an STA".into(),
            );
        }
        if init < 0 {
            return Err(hr_error("CoInitializeEx", init));
        }
        // Both S_OK and S_FALSE indicate a successful call requiring one matching uninit.
        let result = review_shortcuts_initialized(owner, root);
        CoUninitialize();
        result
    }
}

fn review_shortcuts_initialized(owner: HWND, root: &Path) -> Result<usize, String> {
    let mut records = Vec::new();
    for (folder, is_desktop) in desktop_roots() {
        add_folder(&mut records, &folder, is_desktop);
    }
    for block in 2..=5 {
        let Ok(partitions) = scan_block(root, block) else {
            continue;
        };
        for partition in partitions {
            add_folder(&mut records, &partition.path, false);
        }
    }

    let groups = duplicate_groups(records);
    if groups.is_empty() {
        let text = wide(OsStr::new("没有找到重复快捷方式"));
        let title = wide(OsStr::new("快捷方式复查"));
        unsafe {
            MessageBoxW(owner, text.as_ptr(), title.as_ptr(), 0);
        }
        return Ok(0);
    }

    let mut duplicates = Vec::new();
    for group in &groups {
        duplicates.extend(group.iter().skip(1).cloned());
    }
    let Some(checked) = show_duplicate_checklist(owner, &duplicates)? else {
        return Ok(0);
    };

    let mut deleted = 0usize;
    let mut errors = Vec::new();
    for (item, should_delete) in duplicates.iter().zip(checked) {
        if should_delete {
            match crate::win32_shell::delete_to_recycle_bin(&item.path) {
                Ok(()) => deleted += 1,
                Err(error) => errors.push(format!("{}: {error}", item.path.display())),
            }
        }
    }
    if errors.is_empty() {
        Ok(deleted)
    } else {
        Err(format!(
            "快捷方式复查发生 {} 个错误：{}",
            errors.len(),
            errors.join("；")
        ))
    }
}
