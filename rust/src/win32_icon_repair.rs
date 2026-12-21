//! Windows-only 「修复失效图标」 (v2.10.6).
//!
//! Scans the `.lnk` files at the top of every numbered partition folder
//! (blocks 2–5), resolves each target through `IShellLinkW`, and rewires the
//! shortcuts whose executable no longer exists to a freshly found copy of the
//! same executable. The **decision** rules (what counts as broken, how a
//! replacement is scored, when it is unique) live in
//! [`laideskla::icon_repair`] and are unit-tested on every host; this file
//! only reads/writes shortcuts, searches the registry and program folders, and
//! reports.
//!
//! Never deletes a shortcut. When several plausible replacements exist the
//! shortcut is left untouched and listed in the summary dialog.

#![cfg(windows)]

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::{c_void, OsStr};
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::{null, null_mut};

use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetDIBits, GetObjectW,
    SelectObject, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER,
    HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY, REG_EXPAND_SZ, REG_SZ,
};
use windows_sys::Win32::UI::Controls::{ImageList_GetIcon, ImageList_GetIconSize, ILD_TRANSPARENT};
use windows_sys::Win32::UI::Shell::{
    ExtractIconExW, ILCreateFromPathW, ILFree, SHChangeNotify, SHGetFileInfoW, SHCNE_ASSOCCHANGED,
    SHCNE_UPDATEIMAGE, SHCNE_UPDATEITEM, SHCNF_DWORD, SHCNF_FLUSH, SHCNF_FLUSHNOWAIT, SHCNF_IDLIST,
    SHCNF_PATHW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_SYSICONINDEX,
    SHGFI_USEFILEATTRIBUTES,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, DrawIconEx, GetIconInfo, DI_NORMAL, HICON, ICONINFO};

use laideskla::icon_repair::{
    self, classify_link_desktop, icon_reset_readback_matches, CandidateSource, IconProbe,
    LinkDesktopClass, RepairChoice, TargetVerdict, GENERIC_WHITE_MAX_DIFF_RATIO,
    ICON_PIXEL_CHANNEL_TOLERANCE, MAX_DIRS_VISITED, MAX_SCAN_DEPTH,
};
use laideskla::partitions::scan_block;

const RPC_E_CHANGED_MODE: i32 = -2147417850i32;
const CLSCTX_INPROC_SERVER: u32 = 1;
const STGM_READ: u32 = 0;
/// Upper bounds that keep the whole run fast (never a full disk scan).
const MAX_LINKS: usize = 400;
const MAX_LINKS_PER_PARTITION: usize = 200;
const MAX_UNINSTALL_ENTRIES: usize = 6000;
const MAX_REPORT_LINES: usize = 24;
/// `FILE_ATTRIBUTE_NORMAL` for the `SHGetFileInfoW` generic-icon probe.
const FILE_ATTRIBUTE_NORMAL_U32: u32 = 0x80;
/// v2.10.10: `SHCNE_UPDATEDIR` (shlobj.h) — refresh one folder's cached icons.
const SHCNE_UPDATEDIR_EVENT: i32 = 0x0000_1000;
/// v2.10.10: `CREATE_NO_WINDOW` for the hidden `ie4uinit.exe -show` cache flush.
const CREATE_NO_WINDOW_FLAG: u32 = 0x0800_0000;

// CLSID_ShellLink, IID_IShellLinkW, IID_IPersistFile (Windows SDK values).
const CLSID_SHELL_LINK: GUID = GUID {
    data1: 0x0002_1401,
    data2: 0,
    data3: 0,
    data4: [0xc0, 0, 0, 0, 0, 0, 0, 0x46],
};
const IID_ISHELL_LINK_W: GUID = GUID {
    data1: 0x0002_14f9,
    data2: 0,
    data3: 0,
    data4: [0xc0, 0, 0, 0, 0, 0, 0, 0x46],
};
const IID_IPERSIST_FILE: GUID = GUID {
    data1: 0x0000_010b,
    data2: 0,
    data3: 0,
    data4: [0xc0, 0, 0, 0, 0, 0, 0, 0x46],
};

#[repr(C)]
struct IShellLinkWVtbl {
    qi: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32,
    addref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    get_path: unsafe extern "system" fn(*mut c_void, *mut u16, i32, *mut c_void, u32) -> i32,
    get_id_list: *const c_void,
    set_id_list: *const c_void,
    get_description: unsafe extern "system" fn(*mut c_void, *mut u16, i32) -> i32,
    set_description: unsafe extern "system" fn(*mut c_void, *const u16) -> i32,
    get_working_directory: unsafe extern "system" fn(*mut c_void, *mut u16, i32) -> i32,
    set_working_directory: unsafe extern "system" fn(*mut c_void, *const u16) -> i32,
    get_arguments: unsafe extern "system" fn(*mut c_void, *mut u16, i32) -> i32,
    set_arguments: unsafe extern "system" fn(*mut c_void, *const u16) -> i32,
    get_hotkey: *const c_void,
    set_hotkey: *const c_void,
    get_show_cmd: *const c_void,
    set_show_cmd: *const c_void,
    get_icon_location: unsafe extern "system" fn(*mut c_void, *mut u16, i32, *mut i32) -> i32,
    set_icon_location: unsafe extern "system" fn(*mut c_void, *const u16, i32) -> i32,
    set_relative_path: *const c_void,
    resolve: *const c_void,
    set_path: unsafe extern "system" fn(*mut c_void, *const u16) -> i32,
}

#[repr(C)]
struct IPersistFileVtbl {
    qi: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32,
    addref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    get_class_id: *const c_void,
    is_dirty: *const c_void,
    load: unsafe extern "system" fn(*mut c_void, *const u16, u32) -> i32,
    save: unsafe extern "system" fn(*mut c_void, *const u16, i32) -> i32,
    save_completed: *const c_void,
    get_cur_file: *const c_void,
}

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoCreateInstance(
        clsid: *const GUID,
        outer: *mut c_void,
        context: u32,
        iid: *const GUID,
        object: *mut *mut c_void,
    ) -> i32;
    fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> i32;
    fn CoUninitialize();
}

fn wide(value: impl AsRef<OsStr>) -> Vec<u16> {
    value
        .as_ref()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn from_wide(buffer: &[u16]) -> String {
    let length = buffer
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..length])
}

fn hr_error(operation: &str, hr: i32) -> String {
    format!("{operation} 失败 (HRESULT 0x{:08x})", hr as u32)
}

unsafe fn release(object: *mut c_void) {
    if object.is_null() {
        return;
    }
    let vtbl = *(object as *const *const IShellLinkWVtbl);
    ((*vtbl).release)(object);
}

/// One shortcut as read from disk (the parts a repair must preserve).
#[derive(Debug, Clone)]
struct LinkRecord {
    path: PathBuf,
    target: String,
    arguments: String,
    description: String,
    working_dir: String,
    icon_path: String,
    icon_index: i32,
}

impl LinkRecord {
    fn leaf(&self) -> String {
        self.path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

/// Opens `path` as a `ShellLink` object: `(shell_link, persist_file)`.
unsafe fn open_link(path: &Path) -> Result<(*mut c_void, *mut c_void), String> {
    let mut shell_link: *mut c_void = null_mut();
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
    let mut persist: *mut c_void = null_mut();
    let link_vtbl = *(shell_link as *const *const IShellLinkWVtbl);
    let hr_qi = ((*link_vtbl).qi)(shell_link, &IID_IPERSIST_FILE, &mut persist);
    if hr_qi < 0 || persist.is_null() {
        release(shell_link);
        return Err(hr_error("QueryInterface(IPersistFile)", hr_qi));
    }
    let persist_vtbl = *(persist as *const *const IPersistFileVtbl);
    let file = wide(path);
    let hr_load = ((*persist_vtbl).load)(persist, file.as_ptr(), STGM_READ);
    if hr_load < 0 {
        release(persist);
        release(shell_link);
        return Err(hr_error("IPersistFile::Load", hr_load));
    }
    Ok((shell_link, persist))
}

unsafe fn read_link(path: &Path) -> Result<LinkRecord, String> {
    let (shell_link, persist) = open_link(path)?;
    let vtbl = *(shell_link as *const *const IShellLinkWVtbl);
    let mut target = vec![0u16; 32768 + 1];
    let mut arguments = vec![0u16; 32768 + 1];
    let mut description = vec![0u16; 1024 + 1];
    let mut working_dir = vec![0u16; 1024 + 1];
    let mut icon_path = vec![0u16; 1024 + 1];
    let mut icon_index: i32 = 0;
    let hr_target = ((*vtbl).get_path)(shell_link, target.as_mut_ptr(), 32768, null_mut(), 0);
    let hr_arguments = ((*vtbl).get_arguments)(shell_link, arguments.as_mut_ptr(), 32768);
    let hr_description = ((*vtbl).get_description)(shell_link, description.as_mut_ptr(), 1024);
    let hr_working = ((*vtbl).get_working_directory)(shell_link, working_dir.as_mut_ptr(), 1024);
    let hr_icon =
        ((*vtbl).get_icon_location)(shell_link, icon_path.as_mut_ptr(), 1024, &mut icon_index);
    release(persist);
    release(shell_link);
    if hr_target < 0 {
        return Err(hr_error("IShellLinkW::GetPath", hr_target));
    }
    // A shortcut without a file target (namespace, store app) shows up as an
    // empty path here; that is not an error, `icon_repair` judges it.
    let _ = (hr_arguments, hr_description, hr_working, hr_icon);
    Ok(LinkRecord {
        path: path.to_path_buf(),
        target: from_wide(&target),
        arguments: from_wide(&arguments),
        description: from_wide(&description),
        working_dir: from_wide(&working_dir),
        icon_path: from_wide(&icon_path),
        icon_index,
    })
}

/// Rewrites the shortcut to `new_target`, keeping its arguments and
/// description, and only touching the icon/working directory when they pointed
/// at the now-missing executable.
unsafe fn rewrite_link(record: &LinkRecord, new_target: &str) -> Result<(), String> {
    let (shell_link, persist) = open_link(&record.path)?;
    let vtbl = *(shell_link as *const *const IShellLinkWVtbl);
    let mut result = Ok(());
    let new_wide = wide(new_target);
    let hr_path = ((*vtbl).set_path)(shell_link, new_wide.as_ptr());
    if hr_path < 0 {
        result = Err(hr_error("IShellLinkW::SetPath", hr_path));
    }
    if result.is_ok() {
        let old_dir = record.working_dir.trim();
        if old_dir.is_empty() || !Path::new(old_dir).exists() {
            if let Some(parent) = Path::new(new_target).parent() {
                let parent_wide = wide(parent);
                let _ = ((*vtbl).set_working_directory)(shell_link, parent_wide.as_ptr());
            }
        }
        let icon = record.icon_path.trim().trim_matches('"');
        let icon_points_at_old =
            icon.is_empty() || icon.eq_ignore_ascii_case(record.target.trim().trim_matches('"'));
        if icon_points_at_old {
            let index = if icon.is_empty() {
                0
            } else {
                record.icon_index
            };
            let _ = ((*vtbl).set_icon_location)(shell_link, new_wide.as_ptr(), index);
        }
        let persist_vtbl = *(persist as *const *const IPersistFileVtbl);
        let file = wide(&record.path);
        let hr_save = ((*persist_vtbl).save)(persist, file.as_ptr(), 1);
        if hr_save < 0 {
            result = Err(hr_error("IPersistFile::Save", hr_save));
        }
    }
    release(persist);
    release(shell_link);
    if result.is_ok() {
        // Tell Explorer the shortcut's icon/target changed and flush now.
        let file = wide(&record.path);
        SHChangeNotify(
            SHCNE_UPDATEITEM as i32,
            SHCNF_PATHW | SHCNF_FLUSH,
            file.as_ptr() as *const c_void,
            null(),
        );
    }
    result
}

/// v2.10.7: true when `ExtractIconExW(path, index)` yields an icon handle.
unsafe fn icon_extractable(path: &str, index: i32) -> bool {
    icon_extract_count(path, index) > 0
}

/// v2.10.12: number of icons `ExtractIconExW(path, index)` reports for this
/// exact index (0 = none). Recorded in the focus probe line so a white icon
/// caused by an unreadable target resource is distinguishable at a glance.
unsafe fn icon_extract_count(path: &str, index: i32) -> u32 {
    let trimmed = path.trim().trim_matches('"');
    if trimmed.is_empty() {
        return 0;
    }
    let wide_path = wide(trimmed);
    let mut large: HICON = null_mut();
    let mut small: HICON = null_mut();
    let count = ExtractIconExW(wide_path.as_ptr(), index, &mut large, &mut small, 1);
    if !large.is_null() {
        DestroyIcon(large);
    }
    if !small.is_null() {
        DestroyIcon(small);
    }
    count.max(0) as u32
}

/// v2.10.16: hard-rescue icon source — extracts icon #0 of `target_exe`,
/// verifies it is a real non-empty icon (not the generic white paper) and
/// exports it as a real `.ico` file under `%LOCALAPPDATA%\LaiDeskLa\icon-cache`
/// (falling back to `%TEMP%`). The exported `.ico` becomes the shortcut's
/// `IconLocation` when the target-executable reset + icon-cache rebuild still
/// leaves the Shell serving the white paper. Returns `(ico_path, w, h, bytes)`.
unsafe fn export_target_ico(
    target_exe: &str,
    white: &WhiteReference,
    logger: fn(&str),
) -> Result<(PathBuf, i32, i32, usize), String> {
    let normalized = icon_repair::normalize_absolute_icon_target(target_exe);
    if normalized.is_empty() || !Path::new(&normalized).is_file() {
        return Err("target-missing".into());
    }
    let wide_exe = wide(&normalized);
    let mut large: HICON = null_mut();
    let mut small: HICON = null_mut();
    let count = ExtractIconExW(wide_exe.as_ptr(), 0, &mut large, &mut small, 1);
    if !small.is_null() {
        DestroyIcon(small);
    }
    if count <= 0 || large.is_null() {
        if !large.is_null() {
            DestroyIcon(large);
        }
        return Err("extract-icon-failed".into());
    }
    // Reject the generic white-paper signature: a target whose own icon
    // resource is the blank page is not a real icon source.
    let render = icon_render_signature(large);
    let ratio = match (&render, &white.render) {
        (Some((aw, ah, ap)), Some((bw, bh, bp))) if aw == bw && ah == bh => {
            icon_repair::pixel_diff_ratio(ap, bp, ICON_PIXEL_CHANNEL_TOLERANCE)
        }
        _ => 1.0,
    };
    if ratio <= GENERIC_WHITE_MAX_DIFF_RATIO {
        DestroyIcon(large);
        return Err("generic-white-source".into());
    }
    let Some((w, h, pixels)) = icon_bitmap_signature(large) else {
        DestroyIcon(large);
        return Err("icon-pixels-unreadable".into());
    };
    DestroyIcon(large);
    let non_empty = pixels
        .chunks_exact(4)
        .any(|px| px[3] != 0 || px[0] != 0 || px[1] != 0 || px[2] != 0);
    if !non_empty {
        return Err("empty-icon-pixels".into());
    }
    let Some(ico_bytes) = icon_repair::build_ico_from_bgra(w as usize, h as usize, &pixels) else {
        return Err("ico-build-failed".into());
    };
    if !icon_repair::ico_bytes_are_valid(&ico_bytes) {
        return Err("ico-invalid".into());
    }
    let base_dir = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("LaiDeskLa")
        .join("icon-cache");
    if let Err(error) = std::fs::create_dir_all(&base_dir) {
        return Err(format!("ico-dir-failed: {error}"));
    }
    let ico_path = base_dir.join(icon_repair::icon_export_file_name(&normalized));
    let write_ok = std::fs::write(&ico_path, &ico_bytes).is_ok();
    let file_len = std::fs::metadata(&ico_path)
        .map(|meta| meta.len() as usize)
        .unwrap_or(0);
    if !write_ok || file_len != ico_bytes.len() {
        return Err("ico-write-failed".into());
    }
    logger(&format!(
        "icon-export-ico target=\"{}\" ico=\"{}\" w={} h={} bytes={} write_ok=1 valid=1 non_white_ratio={:.4}",
        normalized.replace('"', "'"),
        ico_path.display().to_string().replace('"', "'"),
        w,
        h,
        ico_bytes.len(),
        ratio
    ));
    Ok((ico_path, w, h, ico_bytes.len()))
}

/// v2.10.12: whether the shortcut file itself can be written right now
/// (attribute not READONLY and a write handle opens — catches Public\Desktop
/// or ACL-protected locations where `IPersistFile::Save` would fail).
fn lnk_writable(path: &Path) -> bool {
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(_) => return false,
    };
    if meta.permissions().readonly() {
        return false;
    }
    std::fs::OpenOptions::new().write(true).open(path).is_ok()
}

/// Decodes an `HICON`'s 32-bit colour bitmap into `(width, height, top-down
/// BGRA pixels)` so two icons can be compared for equality.
unsafe fn icon_bitmap_signature(icon: HICON) -> Option<(i32, i32, Vec<u8>)> {
    if icon.is_null() {
        return None;
    }
    let mut info: ICONINFO = zeroed();
    if GetIconInfo(icon, &mut info) == 0 {
        return None;
    }
    let mut result = None;
    if !info.hbmColor.is_null() {
        let mut bitmap: BITMAP = zeroed();
        if GetObjectW(
            info.hbmColor as HGDIOBJ,
            size_of::<BITMAP>() as i32,
            &mut bitmap as *mut BITMAP as *mut c_void,
        ) != 0
        {
            let w = bitmap.bmWidth.max(0);
            let h = bitmap.bmHeight.max(0);
            if (1..=512).contains(&w) && (1..=512).contains(&h) {
                let mut header: BITMAPINFO = zeroed();
                header.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
                header.bmiHeader.biWidth = w;
                header.bmiHeader.biHeight = -h;
                header.bmiHeader.biPlanes = 1;
                header.bmiHeader.biBitCount = 32;
                header.bmiHeader.biCompression = BI_RGB;
                let mut pixels = vec![0u8; (w * h * 4) as usize];
                let dc = CreateCompatibleDC(null_mut());
                if !dc.is_null() {
                    let lines = GetDIBits(
                        dc,
                        info.hbmColor,
                        0,
                        h as u32,
                        pixels.as_mut_ptr() as *mut c_void,
                        &mut header,
                        DIB_RGB_COLORS,
                    );
                    DeleteDC(dc);
                    if lines > 0 {
                        result = Some((w, h, pixels));
                    }
                }
            }
        }
    }
    if !info.hbmMask.is_null() {
        DeleteObject(info.hbmMask as HGDIOBJ);
    }
    if !info.hbmColor.is_null() {
        DeleteObject(info.hbmColor as HGDIOBJ);
    }
    result
}

/// v2.10.8: renders `icon` with `DrawIconEx(DI_NORMAL)` onto a fixed solid
/// background into a 32bpp top-down DIB and returns the BGRA pixels. Both
/// sides of the white-paper comparison go through this path, so alpha channel,
/// mask and bit-depth differences are normalized away (the raw `GetDIBits`
/// byte equality of v2.10.7 missed exactly such differences).
unsafe fn icon_render_signature(icon: HICON) -> Option<(i32, i32, Vec<u8>)> {
    if icon.is_null() {
        return None;
    }
    let mut info: ICONINFO = zeroed();
    if GetIconInfo(icon, &mut info) == 0 {
        return None;
    }
    let mut result = None;
    if !info.hbmColor.is_null() {
        let mut bitmap: BITMAP = zeroed();
        if GetObjectW(
            info.hbmColor as HGDIOBJ,
            size_of::<BITMAP>() as i32,
            &mut bitmap as *mut BITMAP as *mut c_void,
        ) != 0
        {
            let w = bitmap.bmWidth.max(0);
            let h = bitmap.bmHeight.max(0);
            if (1..=512).contains(&w) && (1..=512).contains(&h) {
                let mut header: BITMAPINFO = zeroed();
                header.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
                header.bmiHeader.biWidth = w;
                header.bmiHeader.biHeight = -h;
                header.bmiHeader.biPlanes = 1;
                header.bmiHeader.biBitCount = 32;
                header.bmiHeader.biCompression = BI_RGB;
                let dc = CreateCompatibleDC(null_mut());
                if !dc.is_null() {
                    let mut bits: *mut c_void = null_mut();
                    let dib =
                        CreateDIBSection(dc, &header, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
                    if !dib.is_null() && !bits.is_null() {
                        let old = SelectObject(dc, dib as HGDIOBJ);
                        // Fixed opaque background (same for both icons):
                        // RGB(0,160,160) -> BGRA 160,160,0,255.
                        let len = (w * h * 4) as usize;
                        let px = std::slice::from_raw_parts_mut(bits as *mut u8, len);
                        for chunk in px.chunks_exact_mut(4) {
                            chunk[0] = 160;
                            chunk[1] = 160;
                            chunk[2] = 0;
                            chunk[3] = 255;
                        }
                        DrawIconEx(dc, 0, 0, icon, w, h, 0, null_mut(), DI_NORMAL);
                        GdiFlush();
                        result = Some((
                            w,
                            h,
                            std::slice::from_raw_parts(bits as *const u8, len).to_vec(),
                        ));
                        SelectObject(dc, old);
                    }
                    if !dib.is_null() {
                        DeleteObject(dib as HGDIOBJ);
                    }
                    DeleteDC(dc);
                }
            }
        }
    }
    if !info.hbmMask.is_null() {
        DeleteObject(info.hbmMask as HGDIOBJ);
    }
    if !info.hbmColor.is_null() {
        DeleteObject(info.hbmColor as HGDIOBJ);
    }
    result
}

/// v2.10.8: one `SHGetFileInfoW` icon sample (handle, system image-list index,
/// rendered pixels, raw DIB bytes).
struct ShellIconSample {
    handle_ok: bool,
    sysindex: Option<i32>,
    render: Option<(i32, i32, Vec<u8>)>,
    raw: Option<(i32, i32, Vec<u8>)>,
}

unsafe fn shell_icon_sample(
    path_ptr: *const u16,
    attributes: u32,
    use_file_attributes: bool,
) -> ShellIconSample {
    let mut info: SHFILEINFOW = zeroed();
    let mut flags = SHGFI_ICON | SHGFI_LARGEICON | SHGFI_SYSICONINDEX;
    if use_file_attributes {
        flags |= SHGFI_USEFILEATTRIBUTES;
    }
    let got = SHGetFileInfoW(
        path_ptr,
        attributes,
        &mut info,
        size_of::<SHFILEINFOW>() as u32,
        flags,
    );
    if got == 0 {
        return ShellIconSample {
            handle_ok: false,
            sysindex: None,
            render: None,
            raw: None,
        };
    }
    let sysindex = Some(info.iIcon);
    if info.hIcon.is_null() {
        return ShellIconSample {
            handle_ok: false,
            sysindex,
            render: None,
            raw: None,
        };
    }
    let render = icon_render_signature(info.hIcon);
    let raw = icon_bitmap_signature(info.hIcon);
    DestroyIcon(info.hIcon);
    ShellIconSample {
        handle_ok: true,
        sysindex,
        render,
        raw,
    }
}

/// v2.10.8: the Shell's generic unknown-file white-paper reference: index,
/// rendered pixels and raw DIB bytes from `SHGetFileInfoW` on a non-existent
/// unknown-extension name with `SHGFI_USEFILEATTRIBUTES` (no disk access).
#[derive(Default, Clone)]
struct WhiteReference {
    sysindex: Option<i32>,
    render: Option<(i32, i32, Vec<u8>)>,
    raw: Option<(i32, i32, Vec<u8>)>,
}

unsafe fn generic_white_reference() -> WhiteReference {
    let probe_name = wide("laideskla_icon_probe.zzzlaideskla");
    let sample = shell_icon_sample(probe_name.as_ptr(), FILE_ATTRIBUTE_NORMAL_U32, true);
    WhiteReference {
        sysindex: sample.sysindex,
        render: sample.render,
        raw: sample.raw,
    }
}

/// The Shell icon currently displayed for a shortcut:
/// `(handle_ok, shgfi_sysindex, pixel_diff_ratio, matches_generic_white)`.
///
/// v2.10.8: generic white-paper when ANY of these holds:
/// * the system image-list `iIcon` equals the probe's `iIcon` (immune to
///   alpha/bit-depth/DPI differences — catches Aida64/VirtualBox/Sandboxie);
/// * the rendered icons differ in at most `GENERIC_WHITE_MAX_DIFF_RATIO` of
///   their pixels (per-channel tolerance);
/// * the raw DIB bytes are exactly equal (v2.10.7 fallback).
unsafe fn shell_icon_state(
    lnk_path: &Path,
    white: &WhiteReference,
) -> (bool, Option<i32>, f32, bool) {
    let path = wide(lnk_path);
    let sample = shell_icon_sample(path.as_ptr(), 0, false);
    let ratio = match (&sample.render, &white.render) {
        (Some((aw, ah, ap)), Some((bw, bh, bp))) if aw == bw && ah == bh => {
            icon_repair::pixel_diff_ratio(ap, bp, ICON_PIXEL_CHANNEL_TOLERANCE)
        }
        _ => 1.0,
    };
    let exact = match (&sample.raw, &white.raw) {
        (Some(actual), Some(blank)) => actual == blank,
        _ => false,
    };
    let index_match = matches!(
        (sample.sysindex, white.sysindex),
        (Some(actual), Some(expected)) if actual == expected
    );
    let rendered_match =
        sample.render.is_some() && white.render.is_some() && ratio <= GENERIC_WHITE_MAX_DIFF_RATIO;
    (
        sample.handle_ok,
        sample.sysindex,
        ratio,
        exact || index_match || rendered_match,
    )
}

/// Measures the icon probes for one shortcut whose target exists.
///
/// v2.10.9: `icon_extractable` stays `false` when the shortcut has no explicit
/// `IconLocation` — that is exactly the `icon_raw="" icon_extractable=0
/// target_extractable=1` combination `classify_icon` now reports as broken so
/// the shortcut gets an explicit `SetIconLocation(target_exe, 0)` and the
/// Shell redraws it.
/// v2.10.17: renders an icon at `px × px` onto the opaque teal desktop
/// background into a top-down BGRA buffer (for white-paper comparison).
unsafe fn render_icon_at(icon: HICON, px: i32) -> Option<Vec<u8>> {
    let px = px.clamp(8, 512);
    if icon.is_null() {
        return None;
    }
    let dc = CreateCompatibleDC(null_mut());
    if dc.is_null() {
        return None;
    }
    let mut header: BITMAPINFO = zeroed();
    header.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    header.bmiHeader.biWidth = px;
    header.bmiHeader.biHeight = -px;
    header.bmiHeader.biPlanes = 1;
    header.bmiHeader.biBitCount = 32;
    header.bmiHeader.biCompression = BI_RGB;
    let mut bits: *mut c_void = null_mut();
    let dib = CreateDIBSection(dc, &header, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    let out = if dib.is_null() || bits.is_null() {
        None
    } else {
        let len = (px as usize) * (px as usize) * 4;
        let slice = std::slice::from_raw_parts_mut(bits as *mut u8, len);
        for chunk in slice.chunks_exact_mut(4) {
            // desktop teal #2D7D9A as BGRA
            chunk.copy_from_slice(&[0x9a, 0x7d, 0x2d, 0xff]);
        }
        let old = SelectObject(dc, dib as HGDIOBJ);
        let drawn = DrawIconEx(dc, 0, 0, icon, px, px, 0, null_mut(), DI_NORMAL);
        GdiFlush();
        SelectObject(dc, old);
        (drawn != 0).then(|| std::slice::from_raw_parts(bits as *const u8, len).to_vec())
    };
    if !dib.is_null() {
        DeleteObject(dib as HGDIOBJ);
    }
    DeleteDC(dc);
    out
}

/// v2.10.17: generic white-paper probe icon handle (cached).
unsafe fn generic_white_probe_icon() -> HICON {
    static PROBE: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let value = *PROBE.get_or_init(|| {
        let name = wide("laideskla_icon_probe.zzzlaideskla");
        let mut info: SHFILEINFOW = zeroed();
        let got = SHGetFileInfoW(
            name.as_ptr(),
            FILE_ATTRIBUTE_NORMAL_U32,
            &mut info,
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON | SHGFI_USEFILEATTRIBUTES,
        );
        if got == 0 {
            0
        } else {
            info.hIcon as usize
        }
    });
    value as HICON
}

/// v2.10.17: checks the icon the **partition view** itself would render for
/// this shortcut: the system image-list entry at the view's icon size
/// (`SHGetFileInfoW(SHGFI_SYSICONINDEX)` → `ImageList_GetIcon`). Returns true
/// when that entry is missing or renders the generic white paper — the exact
/// failure AppC confirmed for Aida64 / VirtualBox / Sandboxie while every
/// SHGetFileInfo-based probe passed.
unsafe fn zone_view_icon_white_or_failed(path: &Path) -> bool {
    let path_w = wide(path);
    let mut info: SHFILEINFOW = zeroed();
    let himl = SHGetFileInfoW(
        path_w.as_ptr(),
        0,
        &mut info,
        size_of::<SHFILEINFOW>() as u32,
        SHGFI_SYSICONINDEX,
    ) as windows_sys::Win32::UI::Controls::HIMAGELIST;
    if himl == 0 {
        return true;
    }
    let mut cx = 0i32;
    let mut cy = 0i32;
    if ImageList_GetIconSize(himl, &mut cx, &mut cy) == 0 || cx <= 0 || cy <= 0 {
        return true;
    }
    let icon = ImageList_GetIcon(himl, info.iIcon, ILD_TRANSPARENT as u32);
    if icon.is_null() {
        return true;
    }
    let white = generic_white_probe_icon();
    let result = match (render_icon_at(icon, cx), render_icon_at(white, cx)) {
        (Some(actual), Some(blank)) => {
            let bg = [0x9au8, 0x7d, 0x2d, 0xff];
            if actual.chunks_exact(4).all(|pixel| pixel == bg) {
                true
            } else {
                icon_repair::pixel_diff_ratio(&actual, &blank, ICON_PIXEL_CHANNEL_TOLERANCE)
                    <= GENERIC_WHITE_MAX_DIFF_RATIO
            }
        }
        (None, _) => true,
        (_, None) => false,
    };
    DestroyIcon(icon);
    result
}

unsafe fn measure_icon_probe(
    record: &LinkRecord,
    resolved_target: &str,
    vars: &BTreeMap<String, String>,
    white: &WhiteReference,
) -> IconProbe {
    let mut probe = IconProbe::default();
    let explicit = record.icon_path.trim().trim_matches('"');
    if !explicit.is_empty() {
        let (expanded, _) = icon_repair::expand_env_vars(explicit, vars);
        let resolved_icon = expanded.trim().trim_matches('"');
        probe.icon_extractable = if resolved_icon.is_empty() {
            false
        } else {
            icon_extractable(resolved_icon, record.icon_index)
        };
    }
    probe.target_extractable = icon_extractable(resolved_target, 0);
    let (handle_ok, sysindex, ratio, white_verdict) = shell_icon_state(&record.path, white);
    probe.shell_icon_handle = handle_ok;
    probe.shgfi_sysindex = sysindex;
    probe.white_sysindex = white.sysindex;
    probe.pixel_diff_ratio = ratio;
    probe.shell_generic_white = white_verdict;
    probe.zone_view_white_or_failed = zone_view_icon_white_or_failed(&record.path);
    probe
}

/// v2.10.12: result of one `IconLocation` reset — every field goes into the
/// single-line diagnostic (`icon-reset-probe`).
/// v2.10.13: adds the Public/User Desktop classification and the read-back
/// verification (`IPersistFile::Save` success is NOT trusted until the saved
/// `.lnk` reads back the requested target at index 0).
#[derive(Debug, Clone, Default)]
struct ResetReport {
    lnk_writable: bool,
    lnk_existed: bool,
    lnk_kind: &'static str,
    icon_loc_hr: i32,
    save_hr: i32,
    readback_ok: bool,
    after_icon_loc: String,
    after_icon_index: i32,
    notify_pathw: u32,
    notify_idlist: u32,
    notify_dir: u32,
    /// v2.10.15: non-blocking `SHCNF_PATHW | SHCNF_FLUSHNOWAIT` notifications
    /// sent beside the blocking FLUSH ones (some Shell components only react
    /// to the posted form).
    notify_nowait: u32,
    /// v2.10.15: `SHCNE_UPDATEIMAGE` notifications for the old/new system
    /// image-list indexes.
    notify_image: u32,
    pidl_ok: bool,
}

/// v2.10.13: classifies the shortcut against `%PUBLIC%\Desktop` and
/// `%USERPROFILE%\Desktop` (empty variables classify as other).
fn lnk_desktop_class(path: &Path) -> LinkDesktopClass {
    let user = std::env::var_os("USERPROFILE")
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_default();
    let public = std::env::var_os("PUBLIC")
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_default();
    classify_link_desktop(&path.to_string_lossy(), &user, &public)
}

unsafe fn shcn_update_item_path(path: &Path) {
    let file = wide(path);
    SHChangeNotify(
        SHCNE_UPDATEITEM as i32,
        SHCNF_PATHW | SHCNF_FLUSH,
        file.as_ptr() as *const c_void,
        null(),
    );
}

/// v2.10.15: posted form of `SHCNE_UPDATEITEM` (`SHCNF_PATHW |
/// SHCNF_FLUSHNOWAIT`), sent beside the blocking notification.
unsafe fn shcn_update_item_path_nowait(path: &Path) {
    let file = wide(path);
    SHChangeNotify(
        SHCNE_UPDATEITEM as i32,
        SHCNF_PATHW | SHCNF_FLUSHNOWAIT,
        file.as_ptr() as *const c_void,
        null(),
    );
}

/// v2.10.15: `SHCNE_UPDATEIMAGE` (shlobj_core.h) — "an image in the system
/// image list has changed": `SHCNF_DWORD`, `dwItem2` = the system image list
/// index. This is the notification that targets the image-list entry itself
/// (an icon reset only rewrites the `.lnk`; the cached image is a separate
/// entry).
unsafe fn shcn_update_image(index: i32) -> bool {
    if index < 0 {
        return false;
    }
    SHChangeNotify(
        SHCNE_UPDATEIMAGE as i32,
        SHCNF_DWORD | SHCNF_FLUSH,
        null(),
        index as usize as *const c_void,
    );
    true
}

/// v2.10.12: PIDL form of `SHCNE_UPDATEITEM | SHCNF_IDLIST | SHCNF_FLUSH`.
unsafe fn shcn_update_item_idlist(path: &Path) -> bool {
    let file = wide(path);
    let pidl = ILCreateFromPathW(file.as_ptr());
    if pidl.is_null() {
        return false;
    }
    SHChangeNotify(
        SHCNE_UPDATEITEM as i32,
        SHCNF_IDLIST | SHCNF_FLUSH,
        pidl as *const c_void,
        null(),
    );
    ILFree(pidl);
    true
}

/// v2.10.12: directory refresh (`SHCNE_UPDATEDIR`) with both PATHW and IDLIST.
unsafe fn shcn_update_dir(dir: &Path) -> bool {
    let dir_w = wide(dir);
    SHChangeNotify(
        SHCNE_UPDATEDIR_EVENT,
        SHCNF_PATHW | SHCNF_FLUSH,
        dir_w.as_ptr() as *const c_void,
        null(),
    );
    let pidl = ILCreateFromPathW(dir_w.as_ptr());
    if pidl.is_null() {
        return false;
    }
    SHChangeNotify(
        SHCNE_UPDATEDIR_EVENT,
        SHCNF_IDLIST | SHCNF_FLUSH,
        pidl as *const c_void,
        null(),
    );
    ILFree(pidl);
    true
}

/// v2.10.7: resets the shortcut's icon to the target executable (index 0),
/// saves, and flushes the Shell notifications for this item (PATHW + IDLIST)
/// and the target executable, plus the containing directory.
/// v2.10.12: returns the HRESULTs / notification facts in a [`ResetReport`]
/// instead of discarding `save_hr` on the success path.
/// v2.10.16: the target path is normalized to the full absolute unquoted
/// executable path (`normalize_absolute_icon_target`) before
/// `SetIconLocation(path, 0)`; `reset_icon_to_location` also serves the
/// `.ico` fallback below.
unsafe fn reset_icon_to_target(path: &Path, target: &str) -> Result<ResetReport, String> {
    let normalized = icon_repair::normalize_absolute_icon_target(target);
    reset_icon_to_location(path, &normalized, 0)
}

/// v2.10.16: generalized icon reset — `SetIconLocation(icon_path, icon_index)`
/// + Save + read-back verification + Shell notifications. Used for the target
/// executable at index 0 and, as the hard-rescue fallback, for an exported
/// real `.ico` file at index 0.
unsafe fn reset_icon_to_location(
    path: &Path,
    icon_path: &str,
    icon_index: i32,
) -> Result<ResetReport, String> {
    let target = icon_path;
    let mut report = ResetReport {
        lnk_writable: lnk_writable(path),
        lnk_existed: path.is_file(),
        lnk_kind: lnk_desktop_class(path).log_name(),
        icon_loc_hr: 0,
        save_hr: 0,
        readback_ok: false,
        after_icon_loc: String::new(),
        after_icon_index: -1,
        notify_pathw: 0,
        notify_idlist: 0,
        notify_dir: 0,
        notify_nowait: 0,
        notify_image: 0,
        pidl_ok: false,
    };
    let (shell_link, persist) = open_link(path)?;
    let vtbl = *(shell_link as *const *const IShellLinkWVtbl);
    let target_wide = wide(target);
    let hr_icon = ((*vtbl).set_icon_location)(shell_link, target_wide.as_ptr(), icon_index);
    report.icon_loc_hr = hr_icon;
    let mut result = if hr_icon < 0 {
        Err(hr_error("IShellLinkW::SetIconLocation", hr_icon))
    } else {
        Ok(())
    };
    if result.is_ok() {
        let persist_vtbl = *(persist as *const *const IPersistFileVtbl);
        let file = wide(path);
        let hr_save = ((*persist_vtbl).save)(persist, file.as_ptr(), 1);
        report.save_hr = hr_save;
        if hr_save < 0 {
            result = Err(hr_error("IPersistFile::Save", hr_save));
        }
    }
    release(persist);
    release(shell_link);
    if result.is_ok() {
        // v2.10.13: never trust Save alone — re-open the `.lnk` and verify the
        // stored IconLocation is the target at index 0. A read-only Public
        // Desktop link, a redirected folder or a failed flush would otherwise
        // be reported as fixed while the icon stays white.
        let readback = read_link(path);
        match readback {
            Ok(after) => {
                report.after_icon_loc = after.icon_path.clone();
                report.after_icon_index = after.icon_index;
                report.readback_ok = icon_reset_readback_matches(
                    &after.icon_path,
                    after.icon_index,
                    target,
                ) && after.icon_index == icon_index;
            }
            Err(_) => {
                report.readback_ok = false;
            }
        }
        if !report.readback_ok {
            result = Err(format!(
                "readback-mismatch after Save hr=0x{:08x}: after_icon_loc=\"{}\" after_icon_index={} expected=\"{}\" (lnk_kind={} lnk_writable={})",
                report.save_hr as u32,
                report.after_icon_loc.replace('"', "'"),
                report.after_icon_index,
                target.replace('"', "'"),
                report.lnk_kind,
                report.lnk_writable as u8
            ));
        }
    }
    if result.is_ok() {
        // v2.10.10: flush the .lnk item, the target executable item and the
        // containing folder. v2.10.12: ALSO send the PIDL (SHCNF_IDLIST) form
        // of SHCNE_UPDATEITEM, which is what actually rebuilds a corrupted
        // icon-cache entry on Windows 10/11.
        shcn_update_item_path(path);
        report.notify_pathw += 1;
        let target_path = Path::new(target);
        shcn_update_item_path(target_path);
        report.notify_pathw += 1;
        // v2.10.15: posted variant beside the blocking FLUSH notifications.
        shcn_update_item_path_nowait(path);
        report.notify_nowait += 1;
        shcn_update_item_path_nowait(target_path);
        report.notify_nowait += 1;
        if shcn_update_item_idlist(path) {
            report.notify_idlist += 1;
            report.pidl_ok = true;
        }
        if shcn_update_item_idlist(target_path) {
            report.notify_idlist += 1;
            report.pidl_ok = true;
        }
        // v2.10.15: tell the Shell the system image-list entries changed too.
        for index in [shell_sysindex(path), shell_sysindex(target_path)]
            .into_iter()
            .flatten()
        {
            if shcn_update_image(index) {
                report.notify_image += 1;
            }
        }
        if let Some(parent) = path.parent() {
            if shcn_update_dir(parent) {
                report.notify_dir += 1;
                report.pidl_ok = true;
            }
        }
        // v2.10.13: the target exe's own folder (often a different drive) also
        // gets an UPDATEDIR so its cached icon entry is re-read.
        if let Some(target_parent) = target_path.parent() {
            if !target_parent.as_os_str().is_empty() && shcn_update_dir(target_parent) {
                report.notify_dir += 1;
                report.pidl_ok = true;
            }
        }
    }
    result.map(|()| report)
}

/// v2.10.15: icon size `(cx, cy)` of the Shell system image list used for
/// `path` (`SHGetFileInfoW(SHGFI_SYSICONINDEX)` returns the HIMAGELIST;
/// `ImageList_GetIconSize` reads its icon edge — 48×48 at 96 DPI, 72×72 at
/// 144 DPI). Recorded in the focus probe lines.
unsafe fn shell_sysicon_size(path: &Path) -> Option<(i32, i32)> {
    let path_w = wide(path);
    let mut info: SHFILEINFOW = zeroed();
    let himl = SHGetFileInfoW(
        path_w.as_ptr(),
        0,
        &mut info,
        size_of::<SHFILEINFOW>() as u32,
        SHGFI_SYSICONINDEX,
    ) as windows_sys::Win32::UI::Controls::HIMAGELIST;
    if himl == 0 {
        return None;
    }
    let mut cx = 0i32;
    let mut cy = 0i32;
    if ImageList_GetIconSize(himl, &mut cx, &mut cy) == 0 || cx <= 0 || cy <= 0 {
        return None;
    }
    Some((cx, cy))
}

/// v2.10.10: the Shell's current system image-list index for a path
/// (`SHGetFileInfoW(SHGFI_SYSICONINDEX)`) — used to verify the icon after the
/// `.lnk` was rewritten and to detect a stubborn white-paper cache entry.
unsafe fn shell_sysindex(path: &Path) -> Option<i32> {
    let path_w = wide(path);
    let mut info: SHFILEINFOW = zeroed();
    let got = SHGetFileInfoW(
        path_w.as_ptr(),
        0,
        &mut info,
        size_of::<SHFILEINFOW>() as u32,
        SHGFI_SYSICONINDEX,
    );
    if got == 0 {
        None
    } else {
        Some(info.iIcon)
    }
}

/// v2.10.12: resolves `ie4uinit.exe` without trusting PATH:
/// `%SystemRoot%\System32\ie4uinit.exe` (a 32-bit WOW64 process tries
/// `%SystemRoot%\Sysnative\ie4uinit.exe` first — `System32` is redirected for
/// 32-bit processes).
fn ie4uinit_exe_path() -> Option<PathBuf> {
    let root = std::env::var_os("SystemRoot").or_else(|| std::env::var_os("WINDIR"))?;
    let root = PathBuf::from(root);
    if cfg!(target_pointer_width = "32") {
        let native = root.join("Sysnative").join("ie4uinit.exe");
        if native.is_file() {
            return Some(native);
        }
    }
    let sys32 = root.join("System32").join("ie4uinit.exe");
    if sys32.is_file() {
        Some(sys32)
    } else {
        None
    }
}

/// v2.10.12: runs `ie4uinit.exe <flag>` from the absolute System32 path with
/// `CREATE_NO_WINDOW` (never kills explorer.exe). Returns the exit code, or
/// `-1` when the exe is missing or the spawn failed.
fn run_ie4uinit(flag: &str, logger: fn(&str)) -> i32 {
    let Some(exe) = ie4uinit_exe_path() else {
        logger(&format!(
            "icon-repair ie4uinit spawn_failed flag={flag} error=\"ie4uinit.exe-not-found\""
        ));
        return -1;
    };
    match Command::new(&exe)
        .arg(flag)
        .creation_flags(CREATE_NO_WINDOW_FLAG)
        .status()
    {
        Ok(status) => {
            let code = status.code().unwrap_or(-1);
            logger(&format!(
                "icon-repair ie4uinit flag={flag} exe=\"{}\" exit={code} create_no_window=1",
                exe.display()
            ));
            code
        }
        Err(error) => {
            logger(&format!(
                "icon-repair ie4uinit spawn_failed flag={flag} exe=\"{}\" error=\"{}\"",
                exe.display(),
                error.to_string().replace('"', "'")
            ));
            -1
        }
    }
}

/// v2.10.12: full icon-cache rebuild (Win10/11): `-ClearIconCache` first
/// (drops the corrupted `iconcache_*.db` entries), then `-show` (triggers the
/// refresh). Both `CREATE_NO_WINDOW`, never kills explorer.exe.
fn run_ie4uinit_rebuild(logger: fn(&str)) -> (i32, i32) {
    let clear_exit = run_ie4uinit("-ClearIconCache", logger);
    let show_exit = run_ie4uinit("-show", logger);
    (clear_exit, show_exit)
}

/// Uninstall entries that can point at an installed program's folder.
#[derive(Debug, Clone, Default)]
struct UninstallEntry {
    display_name: String,
    install_location: String,
    display_icon: String,
}

const UNINSTALL_KEYS: [(HKEY, &str, u32); 4] = [
    (
        HKEY_LOCAL_MACHINE,
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        KEY_WOW64_64KEY,
    ),
    (
        HKEY_LOCAL_MACHINE,
        r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
        0,
    ),
    (
        HKEY_CURRENT_USER,
        r"Software\Microsoft\Windows\CurrentVersion\Uninstall",
        0,
    ),
    (
        HKEY_CURRENT_USER,
        r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
        0,
    ),
];

fn read_registry_string(key: HKEY, name: &str, vars: &BTreeMap<String, String>) -> Option<String> {
    let value_name = wide(name);
    let mut kind = 0u32;
    let mut bytes = 0u32;
    let status = unsafe {
        RegQueryValueExW(
            key,
            value_name.as_ptr(),
            null(),
            &mut kind,
            null_mut(),
            &mut bytes,
        )
    };
    if status != 0 || bytes == 0 || bytes > 64 * 1024 {
        return None;
    }
    let mut buffer = vec![0u8; bytes as usize + 2];
    let status = unsafe {
        RegQueryValueExW(
            key,
            value_name.as_ptr(),
            null(),
            &mut kind,
            buffer.as_mut_ptr(),
            &mut bytes,
        )
    };
    if status != 0 {
        return None;
    }
    if kind != REG_SZ && kind != REG_EXPAND_SZ {
        return None;
    }
    let units: Vec<u16> = buffer
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    let text = from_wide(&units);
    let text = text.trim().to_owned();
    if text.is_empty() {
        return None;
    }
    if kind == REG_EXPAND_SZ {
        let (expanded, _) = icon_repair::expand_env_vars(&text, vars);
        return Some(expanded);
    }
    Some(text)
}

fn collect_uninstall_entries(logger: fn(&str)) -> Vec<UninstallEntry> {
    let vars = environment_map();
    let mut entries = Vec::new();
    for (root, key_path, view) in UNINSTALL_KEYS {
        let key_name = wide(key_path);
        let mut key: HKEY = null_mut();
        let status =
            unsafe { RegOpenKeyExW(root, key_name.as_ptr(), 0, KEY_READ | view, &mut key) };
        if status != 0 {
            logger(&format!(
                "icon-repair: 跳过注册表项 {key_path} view=0x{view:x} status={status}"
            ));
            continue;
        }
        let mut index = 0u32;
        loop {
            let mut name = vec![0u16; 512];
            let mut name_len = (name.len() - 1) as u32;
            let status = unsafe {
                RegEnumKeyExW(
                    key,
                    index,
                    name.as_mut_ptr(),
                    &mut name_len,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                )
            };
            if status != 0 {
                break;
            }
            index += 1;
            if entries.len() >= MAX_UNINSTALL_ENTRIES {
                break;
            }
            let mut subkey: HKEY = null_mut();
            let status =
                unsafe { RegOpenKeyExW(key, name.as_ptr(), 0, KEY_READ | view, &mut subkey) };
            if status != 0 {
                continue;
            }
            let display_name =
                read_registry_string(subkey, "DisplayName", &vars).unwrap_or_default();
            let install_location =
                read_registry_string(subkey, "InstallLocation", &vars).unwrap_or_default();
            let display_icon =
                read_registry_string(subkey, "DisplayIcon", &vars).unwrap_or_default();
            unsafe { RegCloseKey(subkey) };
            if display_name.is_empty() && install_location.is_empty() && display_icon.is_empty() {
                continue;
            }
            entries.push(UninstallEntry {
                display_name,
                install_location,
                display_icon,
            });
        }
        unsafe { RegCloseKey(key) };
    }
    logger(&format!(
        "icon-repair: 注册表卸载项 entries={}",
        entries.len()
    ));
    entries
}

fn environment_map() -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for (key, value) in std::env::vars_os() {
        let key = key.to_string_lossy().into_owned();
        let value = value.to_string_lossy().into_owned();
        if !key.is_empty() && !value.is_empty() {
            map.insert(key, value);
        }
    }
    map
}

/// Walks the program folders once, collecting every file whose name is one of
/// `wanted` (lower-case exe names). Depth and directory count are bounded.
fn scan_program_folders(
    roots: &[String],
    wanted: &HashSet<String>,
    logger: fn(&str),
) -> HashMap<String, Vec<String>> {
    let mut found: HashMap<String, Vec<String>> = HashMap::new();
    if wanted.is_empty() {
        return found;
    }
    let mut visited = 0usize;
    let mut stack: Vec<(PathBuf, usize)> = roots
        .iter()
        .filter(|root| Path::new(root.as_str()).is_dir())
        .map(|root| (PathBuf::from(root), 0usize))
        .collect();
    let mut scanned_roots = 0usize;
    while let Some((dir, depth)) = stack.pop() {
        if depth > MAX_SCAN_DEPTH || visited >= MAX_DIRS_VISITED {
            continue;
        }
        visited += 1;
        if depth == 0 {
            scanned_roots += 1;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_dir() {
                stack.push((path, depth + 1));
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if !wanted.contains(&name) {
                continue;
            }
            if let Some(slot) = found.get_mut(&name) {
                if slot.len() < 64 {
                    slot.push(path.to_string_lossy().into_owned());
                }
            } else {
                found.insert(name, vec![path.to_string_lossy().into_owned()]);
            }
        }
    }
    logger(&format!(
        "icon-repair: 扫描程序目录 roots={scanned_roots} dirs={visited} wanted={} hits={}",
        wanted.len(),
        found.values().map(|paths| paths.len()).sum::<usize>()
    ));
    found
}

/// What the run did, for the log and the summary dialog.
/// v2.10.15: one reviewable shortcut row shown in the dark dialog — name,
/// status (已修复 / 未找到目标 / 多候选 / 商店快捷方式 / 修复失败) and detail.
#[derive(Clone, Debug)]
pub struct ReviewRow {
    pub path: PathBuf,
    pub name: String,
    pub status: String,
    pub detail: String,
    /// True when 「修复选中」 may re-run the icon reset/refresh (已修复 /
    /// 修复失败); false for 未找到目标 / 多候选 / 商店快捷方式.
    pub repairable: bool,
}

#[derive(Debug, Default)]
pub struct RepairOutcome {
    pub scanned: usize,
    /// Shortcuts whose target file was missing (v2.10.6 class).
    pub broken_target: usize,
    /// Shortcuts whose target exists but whose icon could not be extracted or
    /// showed the generic white-paper icon (v2.10.7 class).
    pub broken_icon: usize,
    /// Repointed (target missing) fixes.
    pub fixed: Vec<String>,
    /// White-paper icon resets (target present, icon reset to target exe 0).
    pub fixed_icons: Vec<String>,
    pub ambiguous: Vec<String>,
    pub not_found: Vec<String>,
    pub skipped: Vec<String>,
    /// v2.10.15: rows for the dark review/repair dialog.
    pub rows: Vec<ReviewRow>,
}

impl RepairOutcome {
    fn summary_text(&self) -> String {
        let mut lines: Vec<String> = Vec::new();
        lines.push(format!(
            "扫描快捷方式 {} 个，自动修复 {} 个（改指失效路径 {} 个，重置白纸图标 {} 个）。",
            self.scanned,
            self.fixed.len() + self.fixed_icons.len(),
            self.fixed.len(),
            self.fixed_icons.len()
        ));
        if !self.fixed.is_empty() {
            lines.push(String::new());
            lines.push("已改指失效路径：".to_owned());
            for line in self.fixed.iter().take(MAX_REPORT_LINES) {
                lines.push(format!("  • {line}"));
            }
            if self.fixed.len() > MAX_REPORT_LINES {
                lines.push(format!(
                    "  …其余 {} 个见日志",
                    self.fixed.len() - MAX_REPORT_LINES
                ));
            }
        }
        if !self.fixed_icons.is_empty() {
            lines.push(String::new());
            lines.push("已重置白纸图标：".to_owned());
            for line in self.fixed_icons.iter().take(MAX_REPORT_LINES) {
                lines.push(format!("  • {line}"));
            }
            if self.fixed_icons.len() > MAX_REPORT_LINES {
                lines.push(format!(
                    "  …其余 {} 个见日志",
                    self.fixed_icons.len() - MAX_REPORT_LINES
                ));
            }
        }
        if !self.ambiguous.is_empty() {
            lines.push(String::new());
            lines.push("找到多个同名程序，未自动改指（请手动确认）：".to_owned());
            for line in self.ambiguous.iter().take(MAX_REPORT_LINES) {
                lines.push(format!("  • {line}"));
            }
            if self.ambiguous.len() > MAX_REPORT_LINES {
                lines.push(format!(
                    "  …其余 {} 个见日志",
                    self.ambiguous.len() - MAX_REPORT_LINES
                ));
            }
        }
        if !self.not_found.is_empty() {
            lines.push(String::new());
            lines.push("未找到同名程序（原样保留，未删除）：".to_owned());
            for line in self.not_found.iter().take(MAX_REPORT_LINES) {
                lines.push(format!("  • {line}"));
            }
            if self.not_found.len() > MAX_REPORT_LINES {
                lines.push(format!(
                    "  …其余 {} 个见日志",
                    self.not_found.len() - MAX_REPORT_LINES
                ));
            }
        }
        if !self.skipped.is_empty() {
            lines.push(String::new());
            lines.push(format!(
                "另有 {} 个快捷方式无法解析或不是文件目标（未改动，详见日志）。",
                self.skipped.len()
            ));
        }
        lines.join("\r\n")
    }
}

/// Collects the `.lnk` files at the top of every numbered partition folder.
fn collect_zone_links(root: &Path, logger: fn(&str)) -> Vec<PathBuf> {
    let mut links = Vec::new();
    for block in 2..=5u8 {
        let Ok(partitions) = scan_block(root, block) else {
            continue;
        };
        for partition in partitions {
            let mut per_partition = 0usize;
            let Ok(entries) = std::fs::read_dir(&partition.path) else {
                continue;
            };
            for entry in entries.flatten() {
                if links.len() >= MAX_LINKS || per_partition >= MAX_LINKS_PER_PARTITION {
                    break;
                }
                let path = entry.path();
                if !icon_repair::is_shortcut_path(&path) {
                    continue;
                }
                links.push(path);
                per_partition += 1;
            }
        }
    }
    logger(&format!(
        "icon-repair: 分区快捷方式 root=\"{}\" links={}",
        root.display(),
        links.len()
    ));
    links
}

/// Entry point used by the tray / top-bar menu.
pub fn repair_broken_icons(
    owner: HWND,
    root: &Path,
    logger: fn(&str),
) -> Result<RepairOutcome, String> {
    unsafe {
        let init = CoInitializeEx(null_mut(), 2);
        if init == RPC_E_CHANGED_MODE {
            return Err("CoInitializeEx: RPC_E_CHANGED_MODE，修复失效图标需要 STA".into());
        }
        if init < 0 {
            return Err(hr_error("CoInitializeEx", init));
        }
        let result = repair_initialized(owner, root, logger);
        CoUninitialize();
        result
    }
}

fn repair_initialized(owner: HWND, root: &Path, logger: fn(&str)) -> Result<RepairOutcome, String> {
    let vars = environment_map();
    let links = collect_zone_links(root, logger);
    let mut outcome = RepairOutcome::default();
    let generic_white = unsafe { generic_white_reference() };
    logger(&format!(
        "icon-repair: generic-white-icon signature={} white_sysindex={} rendered={} raw={}",
        if generic_white.render.is_some() || generic_white.raw.is_some() {
            "present"
        } else {
            "unavailable"
        },
        match generic_white.sysindex {
            Some(index) => index.to_string(),
            None => "none".to_owned(),
        },
        match &generic_white.render {
            Some((w, h, pixels)) => format!("{w}x{h} bytes={}", pixels.len()),
            None => "none".to_owned(),
        },
        match &generic_white.raw {
            Some((w, h, pixels)) => format!("{w}x{h} bytes={}", pixels.len()),
            None => "none".to_owned(),
        }
    ));
    // Pass 1: read every link; classify the target (missing vs present) and —
    // v2.10.7 — probe the icon of every present executable target: a valid
    // target can still show a white paper when IconLocation / the cache is
    // broken (Aida64 / VirtualBox / Sandboxie).
    let mut broken: Vec<(LinkRecord, String)> = Vec::new();
    let mut broken_icons: Vec<(LinkRecord, String)> = Vec::new();
    // v2.10.12: how many broken icons were actually served as the generic
    // white paper by the Shell before the reset — used to decide whether the
    // icon cache rebuild (`ie4uinit -ClearIconCache`) must run even when
    // SHGetFileInfoW already reports the target index right after the save.
    let mut white_before_icons = 0usize;
    // v2.10.17 §3: the partition view's own list-view image-list entries that
    // render the generic white paper right now (real live view data).
    let zone_white_paths: HashSet<String> = unsafe {
        laideskla::native_zone::shell_host::zone_white_item_paths()
            .into_iter()
            .map(|path| path.to_lowercase().replace('/', "\\"))
            .collect()
    };
    logger(&format!(
        "icon-repair: zone-view white entries={} paths=[{}]",
        zone_white_paths.len(),
        zone_white_paths.iter().cloned().collect::<Vec<_>>().join(" | ")
    ));
    for path in &links {
        outcome.scanned += 1;
        let record = match unsafe { read_link(path) } {
            Ok(record) => record,
            Err(error) => {
                logger(&format!(
                    "icon-repair link=\"{}\" verdict=unreadable error=\"{}\"",
                    path.display(),
                    error.replace('"', "'")
                ));
                outcome.skipped.push(format!("{}：{error}", path.display()));
                continue;
            }
        };
        let exists = |candidate: &str| Path::new(candidate).exists();
        let verdict = icon_repair::classify_target(&record.target, &vars, &exists);
        let focus = icon_repair::is_focus_icon_name(&record.path.to_string_lossy());
        let focus_flag = focus as u8;
        match &verdict {
            TargetVerdict::Missing {
                resolved,
                exe_name: Some(_),
            } => {
                logger(&format!(
                    "icon-repair link=\"{}\" focus={focus_flag} target=\"{}\" verdict=missing exe={} icon_raw=\"{}\" icon_index={} icon_probe=skipped reason=target-missing resolved=\"{}\"",
                    record.path.display(),
                    record.target,
                    icon_repair::exe_file_name(resolved).as_deref().unwrap_or("none"),
                    record.icon_path,
                    record.icon_index,
                    resolved
                ));
                outcome.broken_target += 1;
                broken.push((record, resolved.clone()));
            }
            TargetVerdict::Present { resolved } => {
                // Only executable targets carry an icon that SetIconLocation can
                // reset; documents/folders keep their inherited Shell icon.
                if icon_repair::exe_file_name(resolved).is_none() {
                    logger(&format!(
                        "icon-repair link=\"{}\" focus={focus_flag} target=\"{}\" verdict=present exe=none icon_raw=\"{}\" icon_index={} icon_probe=skipped reason=non-exe",
                        record.path.display(),
                        record.target,
                        record.icon_path,
                        record.icon_index
                    ));
                    if focus {
                        // v2.10.14: never silently skip a focus link whose
                        // target is not an .exe (store / document target).
                        // v2.10.15: icon_extractable + system image-list size.
                        let explicit_icon = record.icon_path.trim().trim_matches('"');
                        let icon_ext = if explicit_icon.is_empty() {
                            false
                        } else {
                            let (expanded, _) =
                                icon_repair::expand_env_vars(explicit_icon, &vars);
                            unsafe { icon_extractable(&expanded, record.icon_index) }
                        };
                        let icon_size = unsafe { shell_sysicon_size(&record.path) }
                            .map(|(w, h)| format!("{w}x{h}"))
                            .unwrap_or_else(|| "none".to_owned());
                        logger(&format!(
                            "icon-probe focus=1 lnk_path=\"{}\" lnk_writable={} lnk_kind={} save_hr=not-yet target_path=\"{}\" target_exists={} verdict=present exe=none store_or_appx={} before_icon_loc=\"{}\" target_extract_count=0 lnk_hicon_ok=0 icon_extractable={} icon_size={} sysindex=none focus_match={} action=skip reason=non-exe",
                            record.path.display(),
                            lnk_writable(&record.path) as u8,
                            lnk_desktop_class(&record.path).log_name(),
                            resolved,
                            exists(resolved) as u8,
                            icon_repair::is_store_or_appx_shortcut(&verdict) as u8,
                            record.icon_path.replace('"', "'"),
                            icon_ext as u8,
                            icon_size,
                            icon_repair::FOCUS_MATCH_LABEL
                        ));
                    }
                    continue;
                }
                let mut probe = unsafe { measure_icon_probe(&record, resolved, &vars, &generic_white) };
                let path_key = record.path.to_string_lossy().to_lowercase().replace('/', "\\");
                if zone_white_paths.contains(&path_key) {
                    probe.zone_view_white_or_failed = true;
                }
                let icon_verdict = icon_repair::classify_icon(
                    &record.icon_path,
                    record.icon_index,
                    resolved,
                    &vars,
                    &exists,
                    probe,
                );
                let focus_text = match focus {
                    true => icon_repair::FOCUS_MATCH_LABEL,
                    false => "none",
                };
                logger(&format!(
                    "icon-repair link=\"{}\" focus={focus_flag} focus_match={focus_text} target=\"{}\" verdict=present exe={} icon_raw=\"{}\" icon_index={} icon_extractable={} target_extractable={} shgfi_handle={} shgfi_sysindex={} white_sysindex={} pixel_diff_ratio={:.4} shell_icon_handle={} shell_generic_white={} icon_verdict={} icon_reason={}",
                    record.path.display(),
                    record.target,
                    icon_repair::exe_file_name(resolved).as_deref().unwrap_or("none"),
                    record.icon_path,
                    record.icon_index,
                    probe.icon_extractable as u8,
                    probe.target_extractable as u8,
                    probe.shell_icon_handle as u8,
                    probe
                        .shgfi_sysindex
                        .map(|index| index.to_string())
                        .unwrap_or_else(|| "none".to_owned()),
                    probe
                        .white_sysindex
                        .map(|index| index.to_string())
                        .unwrap_or_else(|| "none".to_owned()),
                    probe.pixel_diff_ratio,
                    probe.shell_icon_handle as u8,
                    icon_repair::probe_is_generic_white(&probe) as u8,
                    icon_verdict.log_name(),
                    icon_verdict.reason()
                ));
                if focus {
                    let lnk_w = lnk_writable(&record.path);
                    let target_exists = exists(resolved);
                    let target_count = unsafe { icon_extract_count(resolved, 0) };
                    let sysindex_before = probe
                        .shgfi_sysindex
                        .map(|index| index.to_string())
                        .unwrap_or_else(|| "none".to_owned());
                    let sysindex_target = unsafe { shell_sysindex(Path::new(resolved)) }
                        .map(|index| index.to_string())
                        .unwrap_or_else(|| "none".to_owned());
                    let focus_icon_size = unsafe { shell_sysicon_size(&record.path) }
                        .map(|(w, h)| format!("{w}x{h}"))
                        .unwrap_or_else(|| "none".to_owned());
                    logger(&format!(
                        "icon-probe focus=1 lnk_path=\"{}\" lnk_writable={} lnk_kind={} save_hr=not-yet target_path=\"{}\" target_exists={} before_icon_loc=\"{}\" after_icon_loc=not-yet target_extract_count={} lnk_hicon_ok={} icon_extractable={} icon_size={} sysindex_before={} sysindex_after=not-yet sysindex_target={} white_sysindex={} focus_match={} verdict=present icon_verdict={} icon_reason={}",
                        record.path.display(),
                        lnk_w as u8,
                        lnk_desktop_class(&record.path).log_name(),
                        resolved,
                        target_exists as u8,
                        record.icon_path.replace('"', "'"),
                        target_count,
                        probe.shell_icon_handle as u8,
                        probe.icon_extractable as u8,
                        focus_icon_size,
                        sysindex_before,
                        sysindex_target,
                        probe
                            .white_sysindex
                            .map(|index| index.to_string())
                            .unwrap_or_else(|| "none".to_owned()),
                        icon_repair::FOCUS_MATCH_LABEL,
                        icon_verdict.log_name(),
                        icon_verdict.reason()
                    ));
                }
                if icon_verdict.is_broken() {
                    outcome.broken_icon += 1;
                    if probe.shell_generic_white {
                        white_before_icons += 1;
                    }
                    broken_icons.push((record.clone(), resolved.clone()));
                }
            }
            _ => {
                logger(&format!(
                    "icon-repair link=\"{}\" focus={focus_flag} target=\"{}\" verdict={} exe=none icon_raw=\"{}\" icon_index={} icon_probe=skipped reason=non-filesystem-or-empty",
                    record.path.display(),
                    record.target,
                    verdict.log_name(),
                    record.icon_path,
                    record.icon_index
                ));
                // v2.10.15: store / AppX shortcuts are listed in the dark
                // review dialog as 「商店快捷方式」 (read-only, never rewritten).
                if icon_repair::is_store_or_appx_shortcut(&verdict) {
                    let detail = if record.target.trim().is_empty() {
                        "商店应用，暂不可自动修复：空目标（无文件路径可重置图标）".to_owned()
                    } else {
                        format!(
                            "商店应用，暂不可自动修复：{}（{}）",
                            record.target.replace('"', "'"),
                            verdict.log_name()
                        )
                    };
                    outcome.rows.push(ReviewRow {
                        path: record.path.clone(),
                        name: record.leaf(),
                        status: "商店快捷方式".to_owned(),
                        detail,
                        repairable: false,
                    });
                }
                if focus {
                    // v2.10.14: UWP / store / AppX shortcuts (e.g. AppC) have an
                    // empty GetPath or an AUMID `PackageFamily!AppId` target.
                    // Never rewrite them and never skip silently: log the full
                    // focus probe so the real machine shows exactly why.
                    let scheme = match &verdict {
                        TargetVerdict::NotFilesystem { scheme } => scheme.clone(),
                        _ => "none".to_owned(),
                    };
                    let explicit_icon = record.icon_path.trim().trim_matches('"');
                    let icon_ext = if explicit_icon.is_empty() {
                        false
                    } else {
                        let (expanded, _) = icon_repair::expand_env_vars(explicit_icon, &vars);
                        unsafe { icon_extractable(&expanded, record.icon_index) }
                    };
                    let icon_size = unsafe { shell_sysicon_size(&record.path) }
                        .map(|(w, h)| format!("{w}x{h}"))
                        .unwrap_or_else(|| "none".to_owned());
                    logger(&format!(
                        "icon-probe focus=1 lnk_path=\"{}\" lnk_writable={} lnk_kind={} save_hr=not-yet target_path=\"{}\" target_exists=0 verdict={} scheme={} store_or_appx={} before_icon_loc=\"{}\" target_extract_count=0 lnk_hicon_ok=0 icon_extractable={} icon_size={} sysindex_before=none sysindex_after=not-yet white_sysindex={} focus_match={} action=skip reason=non-filesystem-or-empty",
                        record.path.display(),
                        lnk_writable(&record.path) as u8,
                        lnk_desktop_class(&record.path).log_name(),
                        record.target.replace('"', "'"),
                        verdict.log_name(),
                        scheme,
                        icon_repair::is_store_or_appx_shortcut(&verdict) as u8,
                        record.icon_path.replace('"', "'"),
                        icon_ext as u8,
                        icon_size,
                        generic_white
                            .sysindex
                            .map(|index| index.to_string())
                            .unwrap_or_else(|| "none".to_owned()),
                        icon_repair::FOCUS_MATCH_LABEL
                    ));
                }
            }
        }
    }
    if broken.is_empty() && broken_icons.is_empty() {
        logger(&format!(
            "icon-repair done scanned={} broken_target=0 broken_icon=0 fixed_target=0 fixed_icon=0 ambiguous=0 not_found=0 skipped={}",
            outcome.scanned,
            outcome.skipped.len()
        ));
        logger(&format!(
            "icon-repair summary: {}",
            outcome.summary_text().replace("\r\n", " | ")
        ));
        // v2.10.15: dark review dialog (replaces the plain MessageBoxW).
        show_review_dialog(owner, &mut outcome, logger);
        return Ok(outcome);
    }
    // Pass 2 (v2.10.6): target-missing repairs. Registry first, then one
    // bounded program-folder scan for all wanted executable names at once.
    if !broken.is_empty() {
        let entries = collect_uninstall_entries(logger);
        let wanted: HashSet<String> = broken
            .iter()
            .filter_map(|(_, resolved)| icon_repair::exe_file_name(resolved))
            .map(|name| name.to_ascii_lowercase())
            .collect();
        let roots = icon_repair::program_search_roots(&vars);
        let scanned = scan_program_folders(&roots, &wanted, logger);
        for (record, resolved) in &broken {
            let mut hits: Vec<(String, CandidateSource)> = Vec::new();
            let Some(exe_name) = icon_repair::exe_file_name(resolved) else {
                continue;
            };
            for entry in &entries {
                let hint = if entry.display_name.is_empty() {
                    entry.install_location.clone()
                } else {
                    entry.display_name.clone()
                };
                let install_matches = icon_repair::registry_hint_matches(&hint, resolved)
                    || (!entry.install_location.is_empty()
                        && icon_repair::registry_hint_matches(&entry.install_location, resolved));
                if install_matches && !entry.install_location.trim().is_empty() {
                    let candidate = Path::new(entry.install_location.trim())
                        .join(&exe_name)
                        .to_string_lossy()
                        .into_owned();
                    if Path::new(&candidate).is_file() {
                        hits.push((candidate, CandidateSource::RegistryInstallLocation));
                    }
                }
                if hits.len() >= 8 {
                    break;
                }
                if install_matches && !entry.display_icon.trim().is_empty() {
                    let candidate = icon_repair::clean_display_icon(&entry.display_icon);
                    if Path::new(&candidate).is_file()
                        && icon_repair::exe_file_name(&candidate)
                            .is_some_and(|name| name.eq_ignore_ascii_case(&exe_name))
                    {
                        hits.push((candidate, CandidateSource::RegistryDisplayIcon));
                    }
                }
            }
            if let Some(paths) = scanned.get(&exe_name.to_ascii_lowercase()) {
                for path in paths {
                    hits.push((path.clone(), CandidateSource::ProgramFilesScan));
                }
            }
            let ranked = icon_repair::rank_candidates(resolved, &hits);
            let choice = icon_repair::choose_repair(&ranked);
            let scored_text = ranked
                .iter()
                .take(4)
                .map(|item| format!("{}:{}:{}", item.path, item.source.as_str(), item.score))
                .collect::<Vec<_>>()
                .join(" | ");
            match &choice {
                RepairChoice::Unique { path, score } => {
                    match unsafe { rewrite_link(record, path) } {
                        Ok(()) => {
                            // Prove the arguments and description survived: a
                            // repointed shortcut must keep launching the same way.
                            let (args_kept, desc_kept) = match unsafe { read_link(&record.path) } {
                                Ok(after) => (
                                    after.arguments == record.arguments,
                                    after.description == record.description,
                                ),
                                Err(_) => (false, false),
                            };
                            logger(&format!(
                                "icon-repair link=\"{}\" verdict=missing action=repointed old=\"{}\" new=\"{}\" score={score} candidates={} args_kept={} desc_kept={} notify=updateitem+flush",
                                record.path.display(),
                                resolved,
                                path,
                                ranked.len(),
                                args_kept as u8,
                                desc_kept as u8
                            ));
                            outcome.fixed.push(icon_repair::repair_line(
                                &record.path.to_string_lossy(),
                                resolved,
                                path,
                            ));
                            outcome.rows.push(ReviewRow {
                                path: record.path.clone(),
                                name: record.leaf(),
                                status: "已修复".to_owned(),
                                detail: format!("已改指失效路径 → {path}"),
                                repairable: true,
                            });
                        }
                        Err(error) => {
                            logger(&format!(
                                "icon-repair link=\"{}\" verdict=missing action=repoint-failed new=\"{}\" error=\"{}\"",
                                record.path.display(),
                                path,
                                error.replace('"', "'")
                            ));
                            outcome
                                .skipped
                                .push(format!("{}：{error}", record.path.display()));
                            outcome.rows.push(ReviewRow {
                                path: record.path.clone(),
                                name: record.leaf(),
                                status: "修复失败".to_owned(),
                                detail: format!("改指 {path} 失败：{}", error.replace('"', "'")),
                                repairable: true,
                            });
                        }
                    }
                }
                RepairChoice::Ambiguous { candidates, .. } => {
                    logger(&format!(
                        "icon-repair link=\"{}\" verdict=missing action=ambiguous candidates={} ranked=[{scored_text}]",
                        record.path.display(),
                        candidates.len()
                    ));
                    outcome.ambiguous.push(format!(
                        "{}：原目标 {} → 候选 {}",
                        record.leaf(),
                        resolved,
                        candidates
                            .iter()
                            .take(3)
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(" / ")
                    ));
                    outcome.rows.push(ReviewRow {
                        path: record.path.clone(),
                        name: record.leaf(),
                        status: "多候选".to_owned(),
                        detail: format!(
                            "原目标 {resolved} → 候选 {}",
                            candidates
                                .iter()
                                .take(3)
                                .cloned()
                                .collect::<Vec<_>>()
                                .join(" / ")
                        ),
                        repairable: false,
                    });
                }
                RepairChoice::NotFound => {
                    logger(&format!(
                        "icon-repair link=\"{}\" verdict=missing action=not-found candidates=0 ranked=[{scored_text}]",
                        record.path.display()
                    ));
                    outcome
                        .not_found
                        .push(format!("{}：原目标 {}", record.leaf(), resolved));
                    outcome.rows.push(ReviewRow {
                        path: record.path.clone(),
                        name: record.leaf(),
                        status: "未找到目标".to_owned(),
                        detail: format!("原目标 {resolved}"),
                        repairable: false,
                    });
                }
            }
        }
    }
    // Pass 3 (v2.10.7): present-target white-paper icons → reset IconLocation
    // to the target executable (index 0), save, and flush the Shell item.
    // v2.10.10: read back the `.lnk` IconLocation AND the Shell system image
    // index (for both the link and the target exe) to prove whether the link
    // changed or the Shell still serves the white-paper icon from its cache.
    let mut reset_links: Vec<(PathBuf, String)> = Vec::new();
    for (record, resolved_target) in &broken_icons {
        let old_icon = record.icon_path.clone();
        let old_index = record.icon_index;
        let focus = icon_repair::is_focus_icon_name(&record.path.to_string_lossy());
        let sysindex_before = unsafe { shell_sysindex(&record.path) };
        match unsafe { reset_icon_to_target(&record.path, resolved_target) } {
            Ok(report) => {
                let (icon_kept, after_icon_raw, after_icon_index) =
                    match unsafe { read_link(&record.path) } {
                        Ok(after) => (
                            after
                                .icon_path
                                .trim()
                                .trim_matches('"')
                                .eq_ignore_ascii_case(resolved_target.trim())
                                && after.icon_index == 0,
                            after.icon_path.clone(),
                            after.icon_index,
                        ),
                        Err(_) => (false, String::new(), -1),
                    };
                let after_sysindex = unsafe { shell_sysindex(&record.path) };
                let target_sysindex = unsafe { shell_sysindex(Path::new(resolved_target)) };
                let white_sysindex = generic_white.sysindex;
                let still_white = matches!(
                    (after_sysindex, white_sysindex),
                    (Some(after), Some(white_idx)) if after == white_idx
                );
                let target_exists = Path::new(resolved_target).is_file();
                let target_extract_count = unsafe { icon_extract_count(resolved_target, 0) };
                let lnk_hicon_ok = unsafe { shell_icon_state(&record.path, &generic_white).0 };
                logger(&format!(
                    "icon-repair link=\"{}\" verdict=present action=icon-reset old_icon=\"{}\" old_index={} new_icon=\"{}\" new_index=0 icon_kept={} after_icon_raw=\"{}\" after_icon_index={} after_sysindex={} target_sysindex={} white_sysindex={} cache_still_white={} notify=updateitem+flush+target+updatedir lnk_writable={} lnk_kind={} readback_ok={} save_hr=0x{:08x} notify_pathw={} notify_idlist={} notify_dir={} notify_nowait={} notify_image={} pidl_ok={}",
                    record.path.display(),
                    old_icon,
                    old_index,
                    resolved_target,
                    icon_kept as u8,
                    after_icon_raw.replace('"', "'"),
                    after_icon_index,
                    after_sysindex
                        .map(|index| index.to_string())
                        .unwrap_or_else(|| "none".to_owned()),
                    target_sysindex
                        .map(|index| index.to_string())
                        .unwrap_or_else(|| "none".to_owned()),
                    white_sysindex
                        .map(|index| index.to_string())
                        .unwrap_or_else(|| "none".to_owned()),
                    still_white as u8,
                    report.lnk_writable as u8,
                    report.lnk_kind,
                    report.readback_ok as u8,
                    report.save_hr as u32,
                    report.notify_pathw,
                    report.notify_idlist,
                    report.notify_dir,
                    report.notify_nowait,
                    report.notify_image,
                    report.pidl_ok as u8
                ));
                // v2.10.12: one complete, untruncated line per reset link —
                // focus=1 for Aida64 / VirtualBox / Sandboxie. v2.10.15 adds
                // notify_nowait / notify_image.
                logger(&format!(
                    "icon-reset-probe focus={} lnk_path=\"{}\" lnk_writable={} lnk_existed={} lnk_kind={} readback_ok={} icon_loc_hr=0x{:08x} save_hr=0x{:08x} target_path=\"{}\" target_exists={} before_icon_loc=\"{}\" before_icon_index={} after_icon_loc=\"{}\" after_icon_index={} target_extract_count={} lnk_hicon_ok={} sysindex_before={} sysindex_after={} sysindex_target={} white_sysindex={} cache_still_white={} notify_pathw={} notify_idlist={} notify_dir={} notify_nowait={} notify_image={} pidl_ok={}",
                    focus as u8,
                    record.path.display(),
                    report.lnk_writable as u8,
                    report.lnk_existed as u8,
                    report.lnk_kind,
                    report.readback_ok as u8,
                    report.icon_loc_hr as u32,
                    report.save_hr as u32,
                    resolved_target,
                    target_exists as u8,
                    old_icon.replace('"', "'"),
                    old_index,
                    after_icon_raw.replace('"', "'"),
                    after_icon_index,
                    target_extract_count,
                    lnk_hicon_ok as u8,
                    sysindex_before
                        .map(|index| index.to_string())
                        .unwrap_or_else(|| "none".to_owned()),
                    after_sysindex
                        .map(|index| index.to_string())
                        .unwrap_or_else(|| "none".to_owned()),
                    target_sysindex
                        .map(|index| index.to_string())
                        .unwrap_or_else(|| "none".to_owned()),
                    white_sysindex
                        .map(|index| index.to_string())
                        .unwrap_or_else(|| "none".to_owned()),
                    still_white as u8,
                    report.notify_pathw,
                    report.notify_idlist,
                    report.notify_dir,
                    report.notify_nowait,
                    report.notify_image,
                    report.pidl_ok as u8
                ));
                outcome.fixed_icons.push(icon_repair::icon_reset_line(
                    &record.path.to_string_lossy(),
                    &old_icon,
                    old_index,
                    resolved_target,
                ));
                outcome.rows.push(ReviewRow {
                    path: record.path.clone(),
                    name: record.leaf(),
                    status: "已修复".to_owned(),
                    detail: format!("已重置白纸图标 → {resolved_target} (索引 0)"),
                    repairable: true,
                });
                reset_links.push((record.path.clone(), resolved_target.clone()));
            }
            Err(error) => {
                logger(&format!(
                    "icon-repair link=\"{}\" verdict=present action=icon-reset-failed new_icon=\"{}\" error=\"{}\"",
                    record.path.display(),
                    resolved_target,
                    error.replace('"', "'")
                ));
                outcome
                    .skipped
                    .push(format!("{}：{error}", record.path.display()));
                outcome.rows.push(ReviewRow {
                    path: record.path.clone(),
                    name: record.leaf(),
                    status: "修复失败".to_owned(),
                    detail: format!("重置图标失败：{}", error.replace('"', "'")),
                    repairable: true,
                });
            }
        }
    }
    // v2.10.7: one ASSOC_CHANGED per run flushes the whole Shell icon cache
    // when anything was rewritten (per-item UPDATEITEM+FLUSH already ran).
    // v2.10.10: SHCNF_FLUSH makes the call synchronous; then refresh every
    // running zone view and check whether the white-paper system index still
    // sticks — only then run the hidden `ie4uinit.exe -show` cache rebuild.
    if !outcome.fixed.is_empty() || !outcome.fixed_icons.is_empty() {
        unsafe {
            SHChangeNotify(
                SHCNE_ASSOCCHANGED as i32,
                SHCNF_IDLIST | SHCNF_FLUSH,
                null(),
                null(),
            );
        }
        logger(&format!(
            "icon-repair shell-notify assoc_changed=1 flush=1 update_items={}",
            outcome.fixed.len() + outcome.fixed_icons.len()
        ));
        if !reset_links.is_empty() {
            unsafe {
                laideskla::native_zone::shell_host::refresh_all_views("icon-repair");
            }
            let mut stale_after_refresh = 0usize;
            for (path, _target) in &reset_links {
                let after = unsafe { shell_sysindex(path) };
                let still_white = matches!(
                    (after, generic_white.sysindex),
                    (Some(a), Some(w)) if a == w
                );
                if still_white {
                    stale_after_refresh += 1;
                    logger(&format!(
                        "icon-repair link=\"{}\" cache-check after_refresh_sysindex={} white_sysindex={} still_white=1",
                        path.display(),
                        after.unwrap_or(-1),
                        generic_white.sysindex.unwrap_or(-1)
                    ));
                }
            }
            let mut ie4uinit_triggered = 0u8;
            let mut ie4uinit_clear_exit = -2i32;
            let mut ie4uinit_show_exit = -2i32;
            // v2.10.16: links whose system image index is STILL the generic
            // white paper after the ie4uinit rebuild — candidates for the
            // exported-.ico hard rescue below.
            let mut still_white_after_rebuild: Vec<(PathBuf, String)> = Vec::new();
            if stale_after_refresh > 0 || white_before_icons > 0 || !reset_links.is_empty() {
                ie4uinit_triggered = 1;
                let (clear_exit, show_exit) = run_ie4uinit_rebuild(logger);
                ie4uinit_clear_exit = clear_exit;
                ie4uinit_show_exit = show_exit;
                // v2.10.15: the icon cache was just rebuilt — invalidate the
                // Shell's icon/thumbnail cache and the system image-list entries
                // again AFTER ie4uinit, then refresh our views. Previously only
                // the views were refreshed here, so the freshly rebuilt cache
                // entries were not forced to be re-read.
                unsafe {
                    SHChangeNotify(
                        SHCNE_ASSOCCHANGED as i32,
                        SHCNF_IDLIST | SHCNF_FLUSH,
                        null(),
                        null(),
                    );
                }
                let mut post_images = 0usize;
                for (path, target) in &reset_links {
                    for idx in [
                        unsafe { shell_sysindex(path) },
                        unsafe { shell_sysindex(Path::new(target)) },
                    ]
                    .into_iter()
                    .flatten()
                    {
                        if unsafe { shcn_update_image(idx) } {
                            post_images += 1;
                        }
                    }
                }
                logger(&format!(
                    "icon-repair shell-notify stage=after-ie4uinit assoc_changed=1 flush=1 updateimage={post_images}"
                ));
                unsafe {
                    laideskla::native_zone::shell_host::refresh_all_views(
                        "icon-repair-after-ie4uinit",
                    );
                }
                // v2.10.12: re-check after the rebuild so the log proves the
                // cache entry finally moved off the white paper.
                for (path, target) in &reset_links {
                    let after = unsafe { shell_sysindex(path) };
                    let target_idx = unsafe { shell_sysindex(Path::new(target)) };
                    let still_white = matches!(
                        (after, generic_white.sysindex),
                        (Some(a), Some(w)) if a == w
                    );
                    if still_white {
                        logger(&format!(
                            "icon-repair cache-check stage=after-ie4uinit link=\"{}\" sysindex_after={} sysindex_target={} white_sysindex={} still_white=1",
                            path.display(),
                            after.unwrap_or(-1),
                            target_idx.unwrap_or(-1),
                            generic_white.sysindex.unwrap_or(-1)
                        ));
                        still_white_after_rebuild.push((path.clone(), target.clone()));
                    }
                }
            }
            logger(&format!(
                "icon-repair cache-refresh assoc_changed=1 view_refresh=1 reset_links={} stale_after_refresh={stale_after_refresh} white_before_icons={white_before_icons} ie4uinit_triggered={ie4uinit_triggered} ie4uinit_clear_exit={ie4uinit_clear_exit} ie4uinit_show_exit={ie4uinit_show_exit} ie4uinit_exit={ie4uinit_show_exit}",
                reset_links.len()
            ));
            // v2.10.16: hard-rescue fallback. If the Shell STILL reports the
            // white-paper system index after SetIconLocation(abs_exe, 0) +
            // ie4uinit rebuild, export the target executable's icon #0 as a
            // real `.ico` file and point the shortcut's IconLocation at that
            // `.ico` (index 0), then flush the Shell cache again. Only real,
            // extractable, non-white-paper icons are exported; UWP/Store
            // shortcuts (e.g. AppC) never reach here — they were skipped
            // earlier and their targets are never rewritten.
            if !still_white_after_rebuild.is_empty() {
                let mut ico_targets: Vec<(PathBuf, String)> = Vec::new();
                for (path, target) in &still_white_after_rebuild {
                    let focus = icon_repair::is_focus_icon_name(&path.to_string_lossy());
                    match unsafe { export_target_ico(target, &generic_white, logger) } {
                        Ok((ico_path, ico_w, ico_h, ico_bytes)) => {
                            let ico_text = ico_path.to_string_lossy().into_owned();
                            logger(&format!(
                                "icon-repair link=\"{}\" focus={} action=ico-fallback target=\"{}\" ico=\"{}\" ico_w={ico_w} ico_h={ico_h} ico_bytes={ico_bytes}",
                                path.display(),
                                focus as u8,
                                target.replace('"', "'"),
                                ico_text.replace('"', "'")
                            ));
                            match unsafe { reset_icon_to_location(path, &ico_text, 0) } {
                                Ok(report) => {
                                    let after = unsafe { shell_sysindex(path) };
                                    let still_white = matches!(
                                        (after, generic_white.sysindex),
                                        (Some(a), Some(w)) if a == w
                                    );
                                    logger(&format!(
                                        "icon-reset-probe focus={} lnk_path=\"{}\" action=ico-fallback readback_ok={} save_hr=0x{:08x} ico=\"{}\" after_icon_loc=\"{}\" after_icon_index={} after_sysindex={} white_sysindex={} cache_still_white={} notify_pathw={} notify_idlist={} notify_dir={} notify_nowait={} notify_image={}",
                                        focus as u8,
                                        path.display(),
                                        report.readback_ok as u8,
                                        report.save_hr as u32,
                                        ico_text.replace('"', "'"),
                                        report.after_icon_loc.replace('"', "'"),
                                        report.after_icon_index,
                                        after
                                            .map(|value| value.to_string())
                                            .unwrap_or_else(|| "none".to_owned()),
                                        generic_white
                                            .sysindex
                                            .map(|value| value.to_string())
                                            .unwrap_or_else(|| "none".to_owned()),
                                        still_white as u8,
                                        report.notify_pathw,
                                        report.notify_idlist,
                                        report.notify_dir,
                                        report.notify_nowait,
                                        report.notify_image
                                    ));
                                    ico_targets.push((path.clone(), ico_text));
                                }
                                Err(error) => {
                                    logger(&format!(
                                        "icon-repair link=\"{}\" focus={} action=ico-fallback-failed ico=\"{}\" error=\"{}\"",
                                        path.display(),
                                        focus as u8,
                                        ico_text.replace('"', "'"),
                                        error.replace('"', "'")
                                    ));
                                }
                            }
                        }
                        Err(reason) => {
                            logger(&format!(
                                "icon-repair link=\"{}\" focus={} action=ico-fallback-skipped reason={reason} target=\"{}\"",
                                path.display(),
                                focus as u8,
                                target.replace('"', "'")
                            ));
                        }
                    }
                }
                if !ico_targets.is_empty() {
                    unsafe {
                        SHChangeNotify(
                            SHCNE_ASSOCCHANGED as i32,
                            SHCNF_IDLIST | SHCNF_FLUSH,
                            null(),
                            null(),
                        );
                    }
                    let (clear_exit, show_exit) = run_ie4uinit_rebuild(logger);
                    unsafe {
                        SHChangeNotify(
                            SHCNE_ASSOCCHANGED as i32,
                            SHCNF_IDLIST | SHCNF_FLUSH,
                            null(),
                            null(),
                        );
                        laideskla::native_zone::shell_host::refresh_all_views(
                            "icon-repair-ico-fallback",
                        );
                    }
                    for (path, ico_text) in &ico_targets {
                        let after = unsafe { shell_sysindex(path) };
                        let still_white = matches!(
                            (after, generic_white.sysindex),
                            (Some(a), Some(w)) if a == w
                        );
                        logger(&format!(
                            "icon-repair cache-check stage=after-ico-fallback link=\"{}\" ico=\"{}\" sysindex_after={} white_sysindex={} still_white={} ie4uinit_clear_exit={clear_exit} ie4uinit_show_exit={show_exit}",
                            path.display(),
                            ico_text.replace('"', "'"),
                            after.unwrap_or(-1),
                            generic_white.sysindex.unwrap_or(-1),
                            still_white as u8
                        ));
                    }
                }
            }
        }
    }
    logger(&format!(
        "icon-repair done scanned={} broken_target={} broken_icon={} fixed_target={} fixed_icon={} ambiguous={} not_found={} skipped={}",
        outcome.scanned,
        outcome.broken_target,
        outcome.broken_icon,
        outcome.fixed.len(),
        outcome.fixed_icons.len(),
        outcome.ambiguous.len(),
        outcome.not_found.len(),
        outcome.skipped.len()
    ));
    logger(&format!(
        "icon-repair summary: {}",
        outcome.summary_text().replace("\r\n", " | ")
    ));
    // v2.10.15: dark review/repair dialog with 「修复选中」「删除选中」「关闭」
    // (replaces the plain MessageBoxW).
    show_review_dialog(owner, &mut outcome, logger);
    Ok(outcome)
}

/// v2.10.15: concise one-line subtitle for the dark review dialog.
fn review_subtitle(outcome: &RepairOutcome) -> String {
    if outcome.rows.is_empty() {
        return format!(
            "没有发现失效的快捷方式。已扫描四分区快捷方式 {} 个。",
            outcome.scanned
        );
    }
    let store = outcome
        .rows
        .iter()
        .filter(|row| row.status == "商店快捷方式")
        .count();
    format!(
        "已扫描 {} 个快捷方式：已修复 {} 个（改指 {}、重置白纸图标 {}），未找到目标 {} 个，多候选 {} 个，商店快捷方式 {} 个。可勾选后「修复选中」或「删除选中」（移入回收站）。",
        outcome.scanned,
        outcome.fixed.len() + outcome.fixed_icons.len(),
        outcome.fixed.len(),
        outcome.fixed_icons.len(),
        outcome.not_found.len(),
        outcome.ambiguous.len(),
        store
    )
}

/// v2.10.15: dark modal review loop. 「修复选中」 re-runs the icon reset for
/// the checked repairable rows only; 「删除选中」 asks a dark confirmation and
/// then moves the checked shortcuts to the recycle bin (`FOF_ALLOWUNDO`) —
/// never silently, never automatically. 「关闭」/Esc ends the dialog.
fn show_review_dialog(owner: HWND, outcome: &mut RepairOutcome, logger: fn(&str)) {
    use crate::win32_shortcut_review::{
        checklist_dialog, confirm_dialog, message_dialog, DialogRow, DIALOG_BUTTON_CLOSE,
        DIALOG_BUTTON_DELETE, DIALOG_BUTTON_PRIMARY,
    };
    let mut checked: Vec<bool> = vec![false; outcome.rows.len()];
    loop {
        if checked.len() != outcome.rows.len() {
            checked.resize(outcome.rows.len(), false);
        }
        let rows: Vec<DialogRow> = outcome
            .rows
            .iter()
            .enumerate()
            .map(|(index, row)| DialogRow {
                name: row.name.clone(),
                status: row.status.clone(),
                detail: row.detail.clone(),
                checked: checked[index],
            })
            .collect();
        let subtitle = review_subtitle(outcome);
        let dialog = checklist_dialog(
            owner,
            "快捷方式复查 / 修复失效图标",
            &subtitle,
            &[
                (DIALOG_BUTTON_PRIMARY, "修复选中"),
                (DIALOG_BUTTON_DELETE, "删除选中"),
                (DIALOG_BUTTON_CLOSE, "关闭"),
            ],
            &[("名称", 200), ("状态", 110), ("详情", 400)],
            &rows,
        );
        let outcome_dialog = match dialog {
            Ok(value) => value,
            Err(error) => {
                logger(&format!("icon-repair dialog failed: {error}"));
                return;
            }
        };
        checked = outcome_dialog.checked;
        match outcome_dialog.button_id {
            DIALOG_BUTTON_PRIMARY => {
                let chosen: Vec<usize> = checked
                    .iter()
                    .enumerate()
                    .filter(|(_, is_checked)| **is_checked)
                    .map(|(index, _)| index)
                    .collect();
                if chosen.is_empty() {
                    let _ = message_dialog(
                        owner,
                        "修复失效图标",
                        "请先勾选要修复的快捷方式。",
                        &[(DIALOG_BUTTON_CLOSE, "关闭")],
                    );
                    continue;
                }
                let mut repaired = 0usize;
                let mut skipped = 0usize;
                let mut store_skipped = 0usize;
                for &index in &chosen {
                    let path = outcome.rows[index].path.clone();
                    if !outcome.rows[index].repairable {
                        skipped += 1;
                        logger(&format!(
                            "icon-repair-selected link=\"{}\" action=skip reason=not-repairable status={}",
                            path.display(),
                            outcome.rows[index].status
                        ));
                        store_skipped += 1;
                        continue;
                    }
                    logger(&format!(
                        "icon-repair-selected link=\"{}\" action=reset-attempt",
                        path.display()
                    ));
                    match repair_selected_icon(&path, logger) {
                        Ok(detail) => {
                            outcome.rows[index].status = "已修复".to_owned();
                            outcome.rows[index].detail = detail;
                            outcome.rows[index].repairable = true;
                            repaired += 1;
                        }
                        Err(error) => {
                            outcome.rows[index].status = "修复失败".to_owned();
                            outcome.rows[index].detail = error.replace('"', "'");
                        }
                    }
                }
                logger(&format!(
                    "icon-repair-selected done chosen={} repaired={} skipped={}",
                    chosen.len(),
                    repaired,
                    skipped
                ));
                if repaired > 0 {
                    refresh_after_selected_repair(logger);
                }
                if store_skipped > 0 {
                    // v2.10.17: never let 「修复选中」 do nothing silently for
                    // store-app shortcuts — say why they cannot be auto-fixed.
                    let _ = message_dialog(
                        owner,
                        "商店应用",
                        &format!(
                            "选中的项中有 {store_skipped} 个为商店应用（无文件目标），暂不可自动修复。\n\n可保持选中直接「删除选中」将其移入回收站（可还原），或右键该快捷方式手动更改图标。"
                        ),
                        &[(DIALOG_BUTTON_CLOSE, "关闭")],
                    );
                }
            }
            DIALOG_BUTTON_DELETE => {
                let chosen: Vec<usize> = checked
                    .iter()
                    .enumerate()
                    .filter(|(_, is_checked)| **is_checked)
                    .map(|(index, _)| index)
                    .collect();
                if chosen.is_empty() {
                    let _ = message_dialog(
                        owner,
                        "删除选中",
                        "请先勾选要删除的项",
                        &[(DIALOG_BUTTON_CLOSE, "关闭")],
                    );
                    continue;
                }
                let confirmed = confirm_dialog(
                    owner,
                    "移入回收站确认",
                    &format!(
                        "将选中的 {} 个快捷方式移入回收站？\n\n它们会从分区文件夹移到回收站，可在回收站中还原；不会永久删除。",
                        chosen.len()
                    ),
                    "移入回收站",
                )
                .unwrap_or(false);
                if !confirmed {
                    continue;
                }
                let paths: Vec<PathBuf> = chosen
                    .iter()
                    .map(|index| outcome.rows[*index].path.clone())
                    .collect();
                match crate::win32_shell::delete_items_to_recycle_bin(&paths) {
                    Ok(()) => {
                        logger(&format!(
                            "icon-repair-delete count={} action=recycle-bin",
                            paths.len()
                        ));
                        let mut removed = vec![false; outcome.rows.len()];
                        for index in &chosen {
                            removed[*index] = true;
                        }
                        let mut new_rows = Vec::with_capacity(outcome.rows.len());
                        let mut new_checked = Vec::with_capacity(checked.len());
                        for (index, row) in outcome.rows.iter().cloned().enumerate() {
                            if !removed[index] {
                                new_rows.push(row);
                                new_checked.push(checked.get(index).copied().unwrap_or(false));
                            }
                        }
                        outcome.rows = new_rows;
                        checked = new_checked;
                    }
                    Err(error) => {
                        logger(&format!(
                            "icon-repair-delete count={} action=failed error=\"{}\"",
                            paths.len(),
                            error.to_string().replace('"', "'")
                        ));
                        let _ = message_dialog(
                            owner,
                            "删除失败",
                            &format!("移入回收站失败：{error}"),
                            &[(DIALOG_BUTTON_CLOSE, "关闭")],
                        );
                    }
                }
            }
            _ => break,
        }
    }
}

/// v2.10.15: 「修复选中」 for one row — only an existing executable target can
/// be reset: `SetIconLocation(target, 0)` + readback + Shell notifications
/// (`reset_icon_to_target`). Store / missing / ambiguous rows never reach here.
fn repair_selected_icon(path: &Path, logger: fn(&str)) -> Result<String, String> {
    let record = unsafe { read_link(path) }?;
    let vars = environment_map();
    let exists = |candidate: &str| Path::new(candidate).exists();
    let verdict = icon_repair::classify_target(&record.target, &vars, &exists);
    let resolved = match &verdict {
        TargetVerdict::Present { resolved } if icon_repair::exe_file_name(resolved).is_some() => {
            resolved.clone()
        }
        other => {
            logger(&format!(
                "icon-repair-selected link=\"{}\" action=skip reason=target-not-exe verdict={}",
                path.display(),
                other.log_name()
            ));
            return Err(format!("目标不是可执行文件（{}），无法重置图标", other.log_name()));
        }
    };
    let report = unsafe { reset_icon_to_target(path, &resolved) }?;
    logger(&format!(
        "icon-repair-selected link=\"{}\" action=icon-reset new_icon=\"{}\" readback_ok={} save_hr=0x{:08x} notify_pathw={} notify_idlist={} notify_dir={} notify_nowait={} notify_image={}",
        path.display(),
        resolved,
        report.readback_ok as u8,
        report.save_hr as u32,
        report.notify_pathw,
        report.notify_idlist,
        report.notify_dir,
        report.notify_nowait,
        report.notify_image
    ));
    Ok(format!("已重置图标 → {resolved} (索引 0)"))
}

/// v2.10.15: after 「修复选中」 reset at least one icon: flush the Shell icon
/// cache (ASSOCCHANGED → refresh views → ie4uinit rebuild → ASSOCCHANGED →
/// refresh views again).
fn refresh_after_selected_repair(logger: fn(&str)) {
    unsafe {
        SHChangeNotify(
            SHCNE_ASSOCCHANGED as i32,
            SHCNF_IDLIST | SHCNF_FLUSH,
            null(),
            null(),
        );
        laideskla::native_zone::shell_host::refresh_all_views("icon-repair-selected");
    }
    let (clear_exit, show_exit) = run_ie4uinit_rebuild(logger);
    unsafe {
        SHChangeNotify(
            SHCNE_ASSOCCHANGED as i32,
            SHCNF_IDLIST | SHCNF_FLUSH,
            null(),
            null(),
        );
        laideskla::native_zone::shell_host::refresh_all_views(
            "icon-repair-selected-after-ie4uinit",
        );
    }
    logger(&format!(
        "icon-repair-selected cache-refresh assoc_changed=1 view_refresh=1 ie4uinit_clear_exit={clear_exit} ie4uinit_show_exit={show_exit}"
    ));
}

/// Keeps `size_of` referenced for the layout assertions below.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_lists_fixed_ambiguous_and_missing_without_deleting() {
        let outcome = RepairOutcome {
            scanned: 12,
            broken_target: 1,
            broken_icon: 1,
            fixed: vec!["已修复：Aida64.lnk：D:\\Program Files\\Aida64\\aida64.exe → C:\\Program Files\\FinalWire\\Aida64 Business\\aida64.exe".to_owned()],
            fixed_icons: vec!["已重置白纸图标：VirtualBox.lnk：D:\\Old\\vbox.exe ,2 → C:\\Program Files\\Oracle\\VirtualBox\\VirtualBox.exe (索引 0)".to_owned()],
            ambiguous: vec!["Tool.lnk：原目标 D:\\Tool\\tool.exe → 候选 C:\\A\\tool.exe / C:\\B\\tool.exe".to_owned()],
            not_found: vec!["Old.lnk：原目标 D:\\Gone\\old.exe".to_owned()],
            skipped: Vec::new(),
            rows: Vec::new(),
        };
        let text = outcome.summary_text();
        assert!(text
            .contains("扫描快捷方式 12 个，自动修复 2 个（改指失效路径 1 个，重置白纸图标 1 个）"));
        assert!(text.contains("已改指失效路径"));
        assert!(text.contains("已重置白纸图标"));
        assert!(text.contains("找到多个同名程序"));
        assert!(text.contains("未找到同名程序"));
        // Nothing is ever deleted: the summary only ever says things were kept.
        assert!(text.contains("未删除"));
        assert!(!text.contains("已删除"));
    }

    #[test]
    fn done_line_separates_the_two_broken_classes() {
        let scanned = 98usize;
        let outcome = RepairOutcome::default();
        let line = format!(
            "icon-repair done scanned={} broken_target={} broken_icon={} fixed_target={} fixed_icon={} ambiguous={} not_found={} skipped={}",
            scanned,
            outcome.broken_target,
            outcome.broken_icon,
            outcome.fixed.len(),
            outcome.fixed_icons.len(),
            outcome.ambiguous.len(),
            outcome.not_found.len(),
            outcome.skipped.len()
        );
        assert!(line.contains("broken_target=0 broken_icon=0 fixed_target=0 fixed_icon=0"));
    }

    #[test]
    fn vtable_prefix_sizes_match_the_com_layout() {
        // IUnknown (3) + 18 more IShellLinkW slots.
        assert_eq!(size_of::<IShellLinkWVtbl>(), size_of::<usize>() * 21);
        // IUnknown (3) + GetClassID/IsDirty/Load/Save/SaveCompleted/GetCurFile.
        assert_eq!(size_of::<IPersistFileVtbl>(), size_of::<usize>() * 9);
    }

    #[test]
    fn uninstall_keys_cover_both_registry_views_and_the_user_hive() {
        assert_eq!(UNINSTALL_KEYS.len(), 4);
        assert!(UNINSTALL_KEYS
            .iter()
            .any(|(root, _, view)| *root == HKEY_LOCAL_MACHINE && *view == KEY_WOW64_64KEY));
        assert!(UNINSTALL_KEYS
            .iter()
            .any(|(root, path, _)| *root == HKEY_CURRENT_USER && path.contains("Uninstall")));
        assert!(UNINSTALL_KEYS
            .iter()
            .any(|(_, path, _)| path.contains("WOW6432Node")));
    }
}
