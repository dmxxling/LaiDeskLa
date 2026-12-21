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

use windows_sys::Win32::Foundation::{
    HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect,
    InvalidateRect, RoundRect, SelectObject, SetBkColor, SetBkMode, SetTextColor, UpdateWindow,
    CLEARTYPE_QUALITY, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
    HBRUSH, HDC, HFONT, HGDIOBJ, PAINTSTRUCT, PS_SOLID, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::{
    InitCommonControlsEx, SetWindowTheme, HDITEMW, ICC_LISTVIEW_CLASSES, INITCOMMONCONTROLSEX,
    LVCF_TEXT, LVCF_WIDTH, LVCOLUMNW, LVIF_TEXT, LVIS_STATEIMAGEMASK, LVITEMW, LVM_GETHEADER,
    LVM_GETITEMSTATE, LVM_INSERTCOLUMNW, LVM_INSERTITEMW, LVM_SETBKCOLOR,
    LVM_SETEXTENDEDLISTVIEWSTYLE, LVM_SETITEMSTATE, LVM_SETITEMTEXTW, LVM_SETTEXTBKCOLOR,
    LVM_SETTEXTCOLOR, LVS_EX_CHECKBOXES, LVS_REPORT, LVS_SHOWSELALWAYS, ODS_DISABLED, ODS_SELECTED,
    ODT_BUTTON, DRAWITEMSTRUCT,
};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus, VK_ESCAPE};
use windows_sys::Win32::UI::Shell::{
    DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass, SHFILEINFOW, SHGFI_ICON,
    SHGFI_LARGEICON,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow,
    DispatchMessageW, GetClientRect, GetMessageW, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect,
    GetWindowTextW, IsDialogMessageW, IsWindow, LoadCursorW, RegisterClassW, SendMessageW,
    SetForegroundWindow, SetWindowLongPtrW, ShowWindow, TranslateMessage, BN_CLICKED, CS_HREDRAW,
    CS_VREDRAW, GWLP_USERDATA, HMENU, IDC_ARROW, MSG, SM_CXSCREEN, SM_CYSCREEN, SW_SHOW, WM_CLOSE,
    WM_COMMAND, WM_CTLCOLORSTATIC, WM_DRAWITEM, WM_ERASEBKGND, WM_KEYDOWN, WM_NCDESTROY,
    WM_PAINT, WM_SETFONT, WM_THEMECHANGED, WNDCLASSW,
    WS_CAPTION, WS_CHILD, WS_CLIPCHILDREN, WS_EX_DLGMODALFRAME, WS_HSCROLL, WS_OVERLAPPED,
    WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};

use laideskla::partitions::scan_block;
use laideskla::shortcuts::{duplicate_groups, ShortcutRecord};

const RPC_E_CHANGED_MODE: i32 = -2147417850i32;
const CLSCTX_INPROC_SERVER: u32 = 1;
const STGM_READ: u32 = 0;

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
const IID_ISHELL_ITEM_IMAGE_FACTORY: Guid = Guid::new(
    0xbcc18b79,
    0xba16,
    0x442f,
    [0x80, 0xc4, 0x8a, 0x59, 0xc3, 0x0c, 0x46, 0x3b],
);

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
    get_icon_location: unsafe extern "system" fn(*mut c_void, *mut u16, i32, *mut i32) -> i32,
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
    get_image: unsafe extern "system" fn(*mut c_void, SizePx, i32, *mut *mut c_void) -> i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SizePx {
    cx: i32,
    cy: i32,
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn SHGetNameFromIDList(pidl: *mut c_void, sigdn: u32, name: *mut *mut u16) -> i32;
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
            (drawn != 0).then(|| pixels.iter().filter(|pixel| **pixel != 0xff9a_7d2d).count())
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
    let (pixels, _) = pixels.as_chunks::<4>();
    Some(pixels.iter().filter(|pixel| pixel[3] > 16).count())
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
/// back, AppA/AppC/ChatGPT/AppB stayed blank documents).
unsafe fn pidl_image_factory_icon(pidl: *mut c_void, size_px: i32) -> Option<usize> {
    pidl_image_factory_icon_flags(pidl, size_px, 0x4 | 0x1)
}
unsafe fn pidl_image_factory_icon_flags(
    pidl: *mut c_void,
    size_px: i32,
    flags: i32,
) -> Option<usize> {
    let mut factory = null_mut();
    let hr = SHCreateItemFromIDList(pidl, &IID_ISHELL_ITEM_IMAGE_FACTORY, &mut factory);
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
        // logo (2026-12-17, AppA/AppC/ChatGPT/AppB). Monochrome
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

// ---------------------------------------------------------------------------
// v2.10.15: dark native Win32 dialog layer (checklist / message / confirm)
// ---------------------------------------------------------------------------

/// One row of the dark checklist dialog: name, status and detail columns.
#[derive(Clone, Debug)]
pub struct DialogRow {
    pub name: String,
    pub status: String,
    pub detail: String,
    pub checked: bool,
}

/// Outcome of one `checklist_dialog` run: which button was clicked (0 = the
/// close button / Esc / window X) and the checkbox state of every row.
#[derive(Clone, Debug)]
pub struct ChecklistOutcome {
    pub button_id: u16,
    pub checked: Vec<bool>,
}

pub const DIALOG_BUTTON_CLOSE: u16 = 0;
pub const DIALOG_BUTTON_PRIMARY: u16 = 1;
pub const DIALOG_BUTTON_DELETE: u16 = 2;

const REVIEW_CLASS_NAME: &str = "LaiDeskLaReviewDialogV21015";
const REVIEW_ID_LIST: u16 = 4300;
const REVIEW_ID_LABEL: u16 = 4301;
const REVIEW_BTN_BASE: u16 = 4310;
const SS_NOPREFIX_STYLE: u32 = 0x0080;
const BS_OWNERDRAW_STYLE: u32 = 0x000b;

#[derive(Clone, Copy)]
struct DialogColors {
    bg: u32,
    panel: u32,
    text: u32,
    muted: u32,
    button: u32,
    button_border: u32,
    button_pressed: u32,
    button_text: u32,
}

/// v2.10.15: deep dark palette requested by the work order — panel `#202020`,
/// list `#282828`, light grey-white text. The light theme keeps the same
/// layout with a light surface so the dialog still belongs to the app.
fn dialog_colors() -> DialogColors {
    if crate::theme::is_dark() {
        DialogColors {
            bg: 0x0020_2020,
            panel: 0x0028_2828,
            text: 0x00ed_eded,
            muted: 0x00a8_a8a8,
            button: 0x0032_3232,
            button_border: 0x0050_5050,
            button_pressed: 0x0048_4848,
            button_text: 0x00f2_f2f2,
        }
    } else {
        DialogColors {
            bg: 0x00f3_f3f3,
            panel: 0x00ff_ffff,
            text: 0x001c_1c1c,
            muted: 0x005c_5c5c,
            button: 0x00e8_e8e8,
            button_border: 0x00b8_b8b8,
            button_pressed: 0x00d4_d4d4,
            button_text: 0x001c_1c1c,
        }
    }
}

fn scale_px(dip: i32, dpi: u32) -> i32 {
    ((dip as i64 * dpi.max(96) as i64 + 48) / 96) as i32
}

fn normalize_crlf(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\n', "\r\n")
}

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmSetWindowAttribute(
        hwnd: HWND,
        attribute: u32,
        value: *const c_void,
        size: u32,
    ) -> i32;
}

/// v2.10.15: dark title bar + dark caption/text via DWM (Win10 1809+ attr 20,
/// older 19; caption colour attr 35 / text colour 36 on Win11). Best effort.
unsafe fn apply_dark_frame(hwnd: HWND) {
    let dark = crate::theme::is_dark();
    let enabled: i32 = if dark { 1 } else { 0 };
    for attribute in [20u32, 19u32] {
        let _ = DwmSetWindowAttribute(
            hwnd,
            attribute,
            &enabled as *const i32 as *const c_void,
            size_of::<i32>() as u32,
        );
    }
    let colors = dialog_colors();
    let caption: u32 = colors.bg;
    let _ = DwmSetWindowAttribute(
        hwnd,
        35, // DWMWA_CAPTION_COLOR
        &caption as *const u32 as *const c_void,
        size_of::<u32>() as u32,
    );
    let text: u32 = colors.text;
    let _ = DwmSetWindowAttribute(
        hwnd,
        36, // DWMWA_TEXT_COLOR
        &text as *const u32 as *const c_void,
        size_of::<u32>() as u32,
    );
}

unsafe fn make_dialog_font(pixel_height: i32, weight: i32) -> HFONT {
    let face = wide(OsStr::new("Segoe UI"));
    CreateFontW(
        -pixel_height.max(8),
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        1, // DEFAULT_CHARSET
        0,
        0,
        CLEARTYPE_QUALITY as u32,
        0,
        face.as_ptr(),
    )
}

struct ReviewDialogState {
    hwnd: HWND,
    list: HWND,
    font: HFONT,
    bg_brush: HBRUSH,
    colors: DialogColors,
    result_button: u16,
    checked: Option<Vec<bool>>,
    row_count: usize,
    done: bool,
    buttons: Vec<u16>,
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

unsafe fn draw_dark_button(state: &ReviewDialogState, item: &DRAWITEMSTRUCT) {
    let colors = state.colors;
    let hdc = item.hDC;
    if hdc.is_null() {
        return;
    }
    FillRect(hdc, &item.rcItem, state.bg_brush);
    let pressed = item.itemState & ODS_SELECTED != 0;
    let disabled = item.itemState & ODS_DISABLED != 0;
    let fill = if disabled {
        colors.bg
    } else if pressed {
        colors.button_pressed
    } else {
        colors.button
    };
    let brush = CreateSolidBrush(fill);
    let pen = CreatePen(PS_SOLID, 1, colors.button_border);
    let old_brush = SelectObject(hdc, brush as HGDIOBJ);
    let old_pen = SelectObject(hdc, pen as HGDIOBJ);
    let radius = 10;
    RoundRect(
        hdc,
        item.rcItem.left,
        item.rcItem.top,
        item.rcItem.right,
        item.rcItem.bottom,
        radius,
        radius,
    );
    SelectObject(hdc, old_pen);
    SelectObject(hdc, old_brush);
    DeleteObject(pen as HGDIOBJ);
    DeleteObject(brush as HGDIOBJ);
    let mut buffer = [0u16; 128];
    let len = GetWindowTextW(item.hwndItem, buffer.as_mut_ptr(), buffer.len() as i32);
    let old_font = SelectObject(hdc, state.font as HGDIOBJ);
    let old_mode = SetBkMode(hdc, TRANSPARENT as i32);
    SetTextColor(
        hdc,
        if disabled {
            colors.muted
        } else {
            colors.button_text
        },
    );
    let mut rc = item.rcItem;
    DrawTextW(
        hdc,
        buffer.as_ptr(),
        len.max(0),
        &mut rc,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    SetBkMode(hdc, old_mode);
    SelectObject(hdc, old_font);
}

unsafe extern "system" fn review_window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ReviewDialogState;
    match message {
        WM_ERASEBKGND => {
            if !state_ptr.is_null() {
                let state = &*state_ptr;
                let mut rc: RECT = zeroed();
                GetClientRect(hwnd, &mut rc);
                FillRect(wparam as HDC, &rc, state.bg_brush);
                return 1;
            }
        }
        WM_CTLCOLORSTATIC => {
            if !state_ptr.is_null() {
                let state = &*state_ptr;
                let hdc = wparam as HDC;
                SetTextColor(hdc, state.colors.text);
                SetBkColor(hdc, state.colors.bg);
                return state.bg_brush as LRESULT;
            }
        }
        WM_DRAWITEM => {
            if !state_ptr.is_null() && lparam != 0 {
                let item = &*(lparam as *const DRAWITEMSTRUCT);
                if item.CtlType == ODT_BUTTON {
                    draw_dark_button(&*state_ptr, item);
                    return 1;
                }
            }
        }
        WM_COMMAND => {
            let id = (wparam & 0xffff) as u16;
            let code = ((wparam >> 16) & 0xffff) as u16;
            if !state_ptr.is_null() && code == BN_CLICKED as u16 && id >= REVIEW_BTN_BASE {
                let state = &mut *state_ptr;
                let button_id = id - REVIEW_BTN_BASE;
                if state.buttons.contains(&button_id) {
                    state.result_button = button_id;
                    if state.row_count > 0 && !state.list.is_null() {
                        let checked: Vec<bool> = (0..state.row_count)
                            .map(|index| {
                                let bits = SendMessageW(
                                    state.list,
                                    LVM_GETITEMSTATE,
                                    index as WPARAM,
                                    LVIS_STATEIMAGEMASK as LPARAM,
                                ) as u32;
                                (bits & LVIS_STATEIMAGEMASK) >> 12 == 2
                            })
                            .collect();
                        state.checked = Some(checked);
                    }
                    state.done = true;
                    DestroyWindow(hwnd);
                    return 0;
                }
            }
        }
        WM_CLOSE => {
            if !state_ptr.is_null() {
                let state = &mut *state_ptr;
                state.result_button = DIALOG_BUTTON_CLOSE;
                state.done = true;
            }
            DestroyWindow(hwnd);
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hwnd, message, wparam, lparam)
}

fn register_review_class() -> Result<(), String> {
    static REGISTERED: OnceLock<Result<(), String>> = OnceLock::new();
    REGISTERED
        .get_or_init(|| unsafe {
            let class_name = wide(OsStr::new(REVIEW_CLASS_NAME));
            let instance = GetModuleHandleW(std::ptr::null());
            let class = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(review_window_proc),
                hInstance: instance,
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                hbrBackground: null_mut(),
                lpszClassName: class_name.as_ptr(),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                Err("无法注册快捷方式复查窗口".to_owned())
            } else {
                Ok(())
            }
        })
        .clone()
}

/// v2.10.17: dark custom paint of the list-view column header (`SysHeader32`).
/// `SetWindowTheme("DarkMode_Explorer")` still left a white header background
/// on some Win11 builds, so the header is subclassed and painted directly:
/// background `#282828`, bottom + column separators `#3D3D3D`, text `#EDEDED`
/// in `TRANSPARENT` mode.
const HEADER_DARK_BG: u32 = 0x0028_2828;
const HEADER_DARK_LINE: u32 = 0x003d_3d3d;
const HEADER_DARK_TEXT: u32 = 0x00ed_eded;
const HEADER_SUBCLASS_UID: usize = 0x4850_3231;
const WM_GETFONT_MSG: u32 = 0x0031;
const HDM_GETITEMCOUNT_MSG: u32 = 0x1200;
const HDM_GETITEMRECT_MSG: u32 = 0x1207;
const HDM_GETITEMW_MSG: u32 = 0x120B;
const HDI_TEXT_MASK: u32 = 0x0002;

unsafe fn paint_dark_header(hwnd: HWND, hdc: HDC) {
    let mut cr: RECT = zeroed();
    if GetClientRect(hwnd, &mut cr) == 0 {
        return;
    }
    let full = CreateSolidBrush(HEADER_DARK_BG);
    if !full.is_null() {
        FillRect(hdc, &cr, full);
        DeleteObject(full as HGDIOBJ);
    }
    let line_brush = CreateSolidBrush(HEADER_DARK_LINE);
    let font = SendMessageW(hwnd, WM_GETFONT_MSG, 0, 0) as HFONT;
    let old_font = if !font.is_null() {
        Some(SelectObject(hdc, font as HGDIOBJ))
    } else {
        None
    };
    let old_mode = SetBkMode(hdc, TRANSPARENT as i32);
    let old_color = SetTextColor(hdc, HEADER_DARK_TEXT);
    let count = SendMessageW(hwnd, HDM_GETITEMCOUNT_MSG, 0, 0) as i32;
    let mut buf = vec![0u16; 260];
    for index in 0..count.max(0) {
        let mut item_rc: RECT = zeroed();
        let ok = SendMessageW(
            hwnd,
            HDM_GETITEMRECT_MSG,
            index as usize,
            &mut item_rc as *mut RECT as isize,
        );
        if ok == 0 {
            continue;
        }
        buf.fill(0);
        let mut item: HDITEMW = zeroed();
        item.mask = HDI_TEXT_MASK;
        item.pszText = buf.as_mut_ptr();
        item.cchTextMax = buf.len() as i32;
        let got = SendMessageW(
            hwnd,
            HDM_GETITEMW_MSG,
            index as usize,
            &mut item as *mut HDITEMW as isize,
        );
        if got != 0 && !line_brush.is_null() {
            let sep = RECT {
                left: item_rc.right - 1,
                top: item_rc.top,
                right: item_rc.right,
                bottom: item_rc.bottom,
            };
            FillRect(hdc, &sep, line_brush);
        }
        if got != 0 {
            let len = buf.iter().position(|unit| *unit == 0).unwrap_or(0);
            if len > 0 {
                let mut text_rc = RECT {
                    left: item_rc.left + 8,
                    top: item_rc.top,
                    right: item_rc.right - 8,
                    bottom: item_rc.bottom,
                };
                DrawTextW(
                    hdc,
                    buf.as_ptr(),
                    len as i32,
                    &mut text_rc,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
            }
        }
    }
    if !line_brush.is_null() {
        // Bottom rule #3D3D3D across the full header width.
        let bottom = RECT {
            left: cr.left,
            top: (cr.bottom - 1).max(cr.top),
            right: cr.right,
            bottom: cr.bottom,
        };
        FillRect(hdc, &bottom, line_brush);
        DeleteObject(line_brush as HGDIOBJ);
    }
    SetTextColor(hdc, old_color);
    SetBkMode(hdc, old_mode);
    if let Some(old) = old_font {
        SelectObject(hdc, old);
    }
}

unsafe extern "system" fn header_dark_subclass(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    uid: usize,
    _data: usize,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            if !hdc.is_null() {
                paint_dark_header(hwnd, hdc);
            }
            EndPaint(hwnd, &ps);
            0
        }
        WM_THEMECHANGED | WM_SETFONT => {
            let result = DefSubclassProc(hwnd, msg, wparam, lparam);
            InvalidateRect(hwnd, std::ptr::null(), 1);
            result
        }
        WM_NCDESTROY => {
            RemoveWindowSubclass(hwnd, Some(header_dark_subclass), uid);
            DefSubclassProc(hwnd, msg, wparam, lparam)
        }
        _ => DefSubclassProc(hwnd, msg, wparam, lparam),
    }
}

unsafe fn populate_list(
    state: &mut ReviewDialogState,
    columns: &[(&str, i32)],
    rows: &[DialogRow],
    dpi: u32,
) -> Result<(), String> {
    let list = state.list;
    let colors = state.colors;
    SendMessageW(list, LVM_SETBKCOLOR, 0, colors.panel as LPARAM);
    SendMessageW(list, LVM_SETTEXTCOLOR, 0, colors.text as LPARAM);
    SendMessageW(list, LVM_SETTEXTBKCOLOR, 0, colors.panel as LPARAM);
    if crate::theme::is_dark() {
        let theme = wide(OsStr::new("DarkMode_Explorer"));
        SetWindowTheme(list, theme.as_ptr(), std::ptr::null());
        let header = SendMessageW(list, LVM_GETHEADER, 0, 0) as HWND;
        if !header.is_null() {
            SetWindowTheme(header, theme.as_ptr(), std::ptr::null());
            // v2.10.17: SysHeader32 ignores DarkMode_Explorer on some Win11
            // builds and still paints a white background — subclass it and
            // paint #282828 / #3D3D3D / #EDEDED ourselves.
            SetWindowSubclass(
                header,
                Some(header_dark_subclass),
                HEADER_SUBCLASS_UID,
                0,
            );
        }
    }
    SendMessageW(list, WM_SETFONT, state.font as WPARAM, 1);
    SendMessageW(
        list,
        LVM_SETEXTENDEDLISTVIEWSTYLE,
        LVS_EX_CHECKBOXES as usize,
        LVS_EX_CHECKBOXES as LPARAM,
    );
    let mut inner = 0i32;
    for (index, (title, width_dip)) in columns.iter().enumerate() {
        let mut title_w = wide(OsStr::new(*title));
        let mut column = LVCOLUMNW {
            mask: LVCF_TEXT | LVCF_WIDTH,
            cx: scale_px(*width_dip, dpi),
            pszText: title_w.as_mut_ptr(),
            ..Default::default()
        };
        inner += column.cx;
        SendMessageW(
            list,
            LVM_INSERTCOLUMNW,
            index,
            &mut column as *mut LVCOLUMNW as LPARAM,
        );
    }
    let _ = inner;
    for (index, row) in rows.iter().enumerate() {
        let cells = [&row.name, &row.status, &row.detail];
        for (sub, text) in cells.iter().enumerate() {
            if sub >= columns.len() {
                break;
            }
            let safe = safe_line(text);
            let mut text_w = wide(OsStr::new(&safe));
            let mut item = LVITEMW {
                mask: LVIF_TEXT,
                iItem: index as i32,
                iSubItem: sub as i32,
                pszText: text_w.as_mut_ptr(),
                cchTextMax: text_w.len() as i32,
                ..Default::default()
            };
            let result = if sub == 0 {
                SendMessageW(list, LVM_INSERTITEMW, 0, &mut item as *mut LVITEMW as LPARAM)
            } else {
                SendMessageW(
                    list,
                    LVM_SETITEMTEXTW,
                    index as WPARAM,
                    &mut item as *mut LVITEMW as LPARAM,
                )
            };
            if result < 0 {
                return Err("无法加入快捷方式复查列表项".to_owned());
            }
        }
        let mut check_state = LVITEMW {
            state: (if row.checked { 2u32 } else { 1u32 }) << 12,
            stateMask: LVIS_STATEIMAGEMASK,
            ..Default::default()
        };
        SendMessageW(
            list,
            LVM_SETITEMSTATE,
            index as WPARAM,
            &mut check_state as *mut LVITEMW as LPARAM,
        );
    }
    Ok(())
}

struct DialogRequest<'a> {
    title: &'a str,
    subtitle: &'a str,
    buttons: &'a [(u16, &'a str)],
    columns: &'a [(&'a str, i32)],
    rows: &'a [DialogRow],
    has_list: bool,
}

fn safe_line(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if character == '\r' || character == '\n' || character == '\t' {
                ' '
            } else {
                character
            }
        })
        .collect()
}

unsafe fn run_dialog(owner: HWND, req: &DialogRequest) -> Result<ChecklistOutcome, String> {
    if req.has_list {
        initialize_list_view()?;
    }
    register_review_class()?;
    let dpi = {
        let d = GetDpiForWindow(owner);
        if d >= 96 {
            d
        } else {
            96
        }
    };
    let colors = dialog_colors();
    let (client_w_dip, client_h_dip) = if req.has_list {
        (760, 560)
    } else {
        (440, 190)
    };
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN;
    let mut client_w = scale_px(client_w_dip, dpi);
    let mut client_h = scale_px(client_h_dip, dpi);
    let screen_w = GetSystemMetrics(SM_CXSCREEN).max(640);
    let screen_h = GetSystemMetrics(SM_CYSCREEN).max(480);
    let max_client_w = screen_w - scale_px(48, dpi);
    let max_client_h = screen_h - scale_px(96, dpi);
    if client_w > max_client_w {
        client_w = max_client_w;
    }
    if client_h > max_client_h {
        client_h = max_client_h;
    }
    let mut frame = RECT {
        left: 0,
        top: 0,
        right: client_w,
        bottom: client_h,
    };
    AdjustWindowRectEx(&mut frame, style, 0, 0);
    let win_w = frame.right - frame.left;
    let win_h = frame.bottom - frame.top;
    let mut owner_rc: RECT = zeroed();
    let (mut px, mut py) = (100, 100);
    if GetWindowRect(owner, &mut owner_rc) != 0 {
        px = owner_rc.left + ((owner_rc.right - owner_rc.left) - win_w) / 2;
        py = owner_rc.top + ((owner_rc.bottom - owner_rc.top) - win_h) / 2;
    }
    if px < 0 {
        px = 0;
    }
    if py < 0 {
        py = 0;
    }
    let font = make_dialog_font(scale_px(13, dpi), 400);
    let bg_brush = CreateSolidBrush(colors.bg);
    let mut state = Box::new(ReviewDialogState {
        hwnd: null_mut(),
        list: null_mut(),
        font,
        bg_brush,
        colors,
        result_button: DIALOG_BUTTON_CLOSE,
        checked: None,
        row_count: req.rows.len(),
        done: false,
        buttons: Vec::new(),
    });
    let class_name = wide(OsStr::new(REVIEW_CLASS_NAME));
    let title = wide(OsStr::new(req.title));
    let instance: HINSTANCE = GetModuleHandleW(std::ptr::null());
    let window = CreateWindowExW(
        WS_EX_DLGMODALFRAME,
        class_name.as_ptr(),
        title.as_ptr(),
        style,
        px,
        py,
        win_w,
        win_h,
        owner,
        null_mut(),
        instance,
        null_mut(),
    );
    if window.is_null() {
        DeleteObject(state.bg_brush as HGDIOBJ);
        DeleteObject(state.font as HGDIOBJ);
        return Err("无法创建快捷方式复查窗口".to_owned());
    }
    state.hwnd = window;
    SetWindowLongPtrW(
        window,
        GWLP_USERDATA,
        (&mut *state as *mut ReviewDialogState) as isize,
    );
    apply_dark_frame(window);

    let static_class = wide(OsStr::new("STATIC"));
    let list_class = wide(OsStr::new("SysListView32"));
    let button_class = wide(OsStr::new("BUTTON"));
    let margin = scale_px(16, dpi);
    let btn_h = scale_px(32, dpi);
    let btn_w = scale_px(112, dpi);
    let gap = scale_px(10, dpi);
    let n_buttons = req.buttons.len() as i32;
    let by = client_h - margin - btn_h;
    let subtitle = wide(OsStr::new(&normalize_crlf(req.subtitle)));
    let label_y = scale_px(12, dpi);
    let label_h = if req.has_list {
        scale_px(48, dpi)
    } else {
        (by - scale_px(8, dpi) - label_y).max(scale_px(40, dpi))
    };
    let label = CreateWindowExW(
        0,
        static_class.as_ptr(),
        subtitle.as_ptr(),
        WS_CHILD | WS_VISIBLE | SS_NOPREFIX_STYLE,
        margin,
        label_y,
        client_w - 2 * margin,
        label_h,
        window,
        REVIEW_ID_LABEL as usize as HMENU,
        instance,
        null_mut(),
    );
    if !label.is_null() {
        SendMessageW(label, WM_SETFONT, state.font as WPARAM, 1);
    }
    if req.has_list {
        let list_y = label_y + label_h + scale_px(8, dpi);
        let list_h = (by - scale_px(10, dpi) - list_y).max(scale_px(80, dpi));
        state.list = CreateWindowExW(
            0,
            list_class.as_ptr(),
            std::ptr::null(),
            WS_CHILD
                | WS_VISIBLE
                | WS_TABSTOP
                | WS_VSCROLL
                | WS_HSCROLL
                | LVS_REPORT
                | LVS_SHOWSELALWAYS,
            margin,
            list_y,
            client_w - 2 * margin,
            list_h,
            window,
            REVIEW_ID_LIST as usize as HMENU,
            instance,
            null_mut(),
        );
        if state.list.is_null() {
            DestroyWindow(window);
            return Err("无法创建快捷方式复查列表控件".to_owned());
        }
        let populate = populate_list(&mut state, req.columns, req.rows, dpi);
        if let Err(error) = populate {
            DestroyWindow(window);
            return Err(error);
        }
    }
    let mut bx = client_w - margin - (n_buttons * btn_w + (n_buttons - 1).max(0) * gap);
    if bx < margin {
        bx = margin;
    }
    for (button_id, label_text) in req.buttons {
        let text_w = wide(OsStr::new(*label_text));
        let button = CreateWindowExW(
            0,
            button_class.as_ptr(),
            text_w.as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW_STYLE,
            bx,
            by,
            btn_w,
            btn_h,
            window,
            (REVIEW_BTN_BASE + *button_id) as usize as HMENU,
            instance,
            null_mut(),
        );
        if button.is_null() {
            DestroyWindow(window);
            return Err("无法创建快捷方式复查按钮".to_owned());
        }
        SendMessageW(button, WM_SETFONT, state.font as WPARAM, 1);
        state.buttons.push(*button_id);
        bx += btn_w + gap;
    }
    EnableWindow(owner, 0);
    ShowWindow(window, SW_SHOW);
    UpdateWindow(window);
    SetForegroundWindow(window);
    if !state.list.is_null() {
        SetFocus(state.list);
    } else {
        SetFocus(window);
    }
    while !state.done {
        let mut message = MSG::default();
        let received = GetMessageW(&mut message, null_mut(), 0, 0);
        if received <= 0 {
            state.done = true;
            break;
        }
        if message.message == WM_KEYDOWN && message.wParam as u16 == VK_ESCAPE {
            state.result_button = DIALOG_BUTTON_CLOSE;
            state.done = true;
            DestroyWindow(window);
            break;
        }
        if IsDialogMessageW(window, &message) == 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    if IsWindow(window) != 0 {
        DestroyWindow(window);
    }
    EnableWindow(owner, 1);
    let checked = state
        .checked
        .clone()
        .unwrap_or_else(|| req.rows.iter().map(|row| row.checked).collect());
    let result_button = state.result_button;
    DeleteObject(state.bg_brush as HGDIOBJ);
    DeleteObject(state.font as HGDIOBJ);
    Ok(ChecklistOutcome {
        button_id: result_button,
        checked,
    })
}

/// v2.10.15: shows the dark checklist dialog (name / status / detail columns,
/// checkbox per row, owner-drawn rounded dark buttons). Returns the clicked
/// button id (0 = closed / Esc) together with the checkbox state of each row.
pub fn checklist_dialog(
    owner: HWND,
    title: &str,
    subtitle: &str,
    buttons: &[(u16, &str)],
    columns: &[(&str, i32)],
    rows: &[DialogRow],
) -> Result<ChecklistOutcome, String> {
    let request = DialogRequest {
        title,
        subtitle,
        buttons,
        columns,
        rows,
        has_list: true,
    };
    unsafe { run_dialog(owner, &request) }
}

/// v2.10.15: dark message box replacement (Esc / X / Close button → 0).
pub fn message_dialog(
    owner: HWND,
    title: &str,
    message: &str,
    buttons: &[(u16, &str)],
) -> Result<u16, String> {
    let request = DialogRequest {
        title,
        subtitle: message,
        buttons,
        columns: &[],
        rows: &[],
        has_list: false,
    };
    Ok(unsafe { run_dialog(owner, &request) }?.button_id)
}

/// v2.10.15: dark confirmation prompt; true only when the primary (OK) button
/// was clicked (Esc / X / Cancel → false).
pub fn confirm_dialog(
    owner: HWND,
    title: &str,
    message: &str,
    ok_label: &str,
) -> Result<bool, String> {
    let buttons = [
        (DIALOG_BUTTON_PRIMARY, ok_label),
        (DIALOG_BUTTON_CLOSE, "取消"),
    ];
    let id = message_dialog(owner, title, message, &buttons)?;
    Ok(id == DIALOG_BUTTON_PRIMARY)
}

/// Scan desktop/public desktop and top-level .lnk files in all 2–5 numbered
/// partition folders below `root`, then present the dark duplicate checklist.
/// Deletions always go to the recycle bin through `win32_shell`, after a dark
/// confirmation prompt — never silently and never automatically.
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
        let _ = message_dialog(
            owner,
            "快捷方式复查",
            "没有找到重复快捷方式。",
            &[(DIALOG_BUTTON_CLOSE, "关闭")],
        );
        return Ok(0);
    }

    let mut duplicates = Vec::new();
    for group in &groups {
        duplicates.extend(group.iter().skip(1).cloned());
    }
    // v2.10.16: never pre-check anything — duplicate copies stay UNchecked so
    // the user picks exactly which items to send to the recycle bin; nothing
    // is ever deleted by default.
    let mut checked: Vec<bool> = vec![false; duplicates.len()];
    let mut deleted = 0usize;
    let mut errors: Vec<String> = Vec::new();
    loop {
        if checked.len() != duplicates.len() {
            checked.resize(duplicates.len(), false);
        }
        let rows: Vec<DialogRow> = duplicates
            .iter()
            .enumerate()
            .map(|(index, item)| DialogRow {
                name: safe_line(&item.display),
                status: "重复副本".to_owned(),
                detail: format!(
                    "目标：{} 参数：{} 路径：{}",
                    safe_line(&item.target),
                    safe_line(&item.arguments),
                    safe_line(&item.path.to_string_lossy())
                ),
                checked: checked[index],
            })
            .collect();
        let outcome = checklist_dialog(
            owner,
            "快捷方式复查",
            "请勾选要移入回收站的快捷方式（默认不勾选，不会自动删除）。删除前会再确认一次。",
            &[
                (DIALOG_BUTTON_DELETE, "删除选中"),
                (DIALOG_BUTTON_CLOSE, "关闭"),
            ],
            &[("名称", 200), ("状态", 90), ("详情", 420)],
            &rows,
        )?;
        checked = outcome.checked;
        if outcome.button_id != DIALOG_BUTTON_DELETE {
            break;
        }
        let chosen: Vec<usize> = checked
            .iter()
            .enumerate()
            .filter(|(_, is_checked)| **is_checked)
            .map(|(index, _)| index)
            .collect();
        if chosen.is_empty() {
            let _ = message_dialog(
                owner,
                "快捷方式复查",
                "请先勾选要删除的项",
                &[(DIALOG_BUTTON_CLOSE, "关闭")],
            );
            continue;
        }
        // v2.10.16: the dark second confirmation lists the count AND names of
        // the checked shortcuts before anything is moved to the recycle bin.
        let mut name_lines = String::new();
        for (position, index) in chosen.iter().enumerate() {
            if position >= 8 {
                name_lines.push_str(&format!("…另有 {} 个\n", chosen.len() - position));
                break;
            }
            name_lines.push_str(&format!("• {}\n", safe_line(&duplicates[*index].display)));
        }
        let confirmed = confirm_dialog(
            owner,
            "移入回收站确认",
            &format!(
                "将选中的 {} 个快捷方式移入回收站？\n\n{}\n它们会移到回收站，可在回收站中还原；不会永久删除。",
                chosen.len(),
                name_lines
            ),
            "移入回收站",
        )?;
        if !confirmed {
            continue;
        }
        let paths: Vec<PathBuf> = chosen
            .iter()
            .map(|index| duplicates[*index].path.clone())
            .collect();
        match crate::win32_shell::delete_items_to_recycle_bin(&paths) {
            Ok(()) => {
                deleted += paths.len();
                let mut removed = vec![false; duplicates.len()];
                for index in &chosen {
                    removed[*index] = true;
                }
                let mut new_duplicates = Vec::new();
                let mut new_checked = Vec::new();
                for (index, item) in duplicates.into_iter().enumerate() {
                    if !removed[index] {
                        new_duplicates.push(item);
                        new_checked.push(checked.get(index).copied().unwrap_or(false));
                    }
                }
                duplicates = new_duplicates;
                checked = new_checked;
                if duplicates.is_empty() {
                    break;
                }
            }
            Err(error) => {
                errors.push(format!("{error}"));
                let _ = message_dialog(
                    owner,
                    "删除失败",
                    &format!("移入回收站失败：{error}"),
                    &[(DIALOG_BUTTON_CLOSE, "关闭")],
                );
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
