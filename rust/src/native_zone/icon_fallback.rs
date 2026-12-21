//! v2.10.17: partition-view icon white-paper detection + three-stage fallback.
//! v2.10.18: **the three-stage extraction runs on a background worker pool**.
//!
//! Real-machine findings (AppC, 2026-12-20): the `.lnk` files for Aida64,
//! Oracle VM VirtualBox and Sandboxie-Plus are intact and their targets and
//! `IconLocation` are valid, yet the Shell folder view's own image-list entry
//! renders the generic white paper inside the LaiDeskLa partition.
//!
//! v2.10.17 called stage 1 (`IShellItemImageFactory::GetImage`), stage 2
//! (`SHGetFileInfoW`) and stage 3 (`IShellLinkW::GetPath` +
//! `PrivateExtractIconsW`) **synchronously inside `NM_CUSTOMDRAW`** — i.e.
//! inside `WM_PAINT` on the UI thread. That is the exact re-entrancy / hang
//! hazard the v2.10.18 root-cause analysis called out: Shell/COM calls pump
//! messages and may block on slow targets; a re-entrant paint re-enters the
//! same extraction with no in-flight guard. That design is removed.
//!
//! v2.10.18 architecture:
//!
//! * **UI paint (`draw_item_icon_real`)** only reads in-memory caches, does a
//!   cheap GDI classification **once** per image-list entry (cached), and — on
//!   a white entry's first frame — an in-process `IFolderView2::GetItem`
//!   display-name lookup (no disk, no COM server activation, no manager lock
//!   held). It never calls `CoInitializeEx`, `SHCreateItemFromParsingName`,
//!   `IShellItemImageFactory`, `IShellLinkW`, `SHGetFileInfoW` or
//!   `PrivateExtractIconsW`.
//! * **Background worker pool** (2 threads, COM MTA initialized once per
//!   thread) runs the three-stage extraction for queued `(normalized path, px)`
//!   keys. The queue is de-duplicated per key (`inflight`), failures back off
//!   for [`RETRY_BACKOFF`], and the stages are tried **lazily in order**
//!   (v2.10.17 evaluated all three up front and leaked the unused icons).
//! * When an extraction finishes the worker posts
//!   `WM_APP_ICON_READY` to the zone list view; the list-view subclass merely
//!   invalidates its client area and the next `WM_PAINT` draws the cached
//!   `HICON` in O(1).
//! * A request that stays `Pending` longer than [`PENDING_TIMEOUT`] is marked
//!   timed out (logged once as `stage=timeout`) and retried later while the
//!   worker thread is still guarded by `inflight`, so a slow Shell can never
//!   stall the UI or flood the queue.

#![allow(non_snake_case)]
#![allow(clippy::missing_safety_doc)]

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::path::Path;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{HWND, LPARAM, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateBitmap, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush,
    GetObjectW, SelectObject, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP,
    HDC, HGDIOBJ,
};
use windows_sys::Win32::UI::Controls::{
    ImageList_DrawEx, ImageList_GetIcon, CLR_NONE, HIMAGELIST, ILD_TRANSPARENT,
};
use windows_sys::Win32::UI::Shell::{
    SHCreateItemFromParsingName, SHFILEINFOW, SHGetFileInfoW, SHGFI_ICON, SHGFI_LARGEICON,
    SHGFI_USEFILEATTRIBUTES,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, DestroyIcon, DrawIconEx, PostMessageW, DI_NORMAL, HICON, ICONINFO,
};

use crate::messages::WM_APP_ICON_READY;
use crate::native_zone::diag;
use crate::ui_watchdog;

const SHGFI_USEFILEATTRIBUTES_U32: u32 = SHGFI_USEFILEATTRIBUTES;
const FILE_ATTRIBUTE_NORMAL_U32: u32 = 0x80;
const SIIGBF_BIGGERSIZEOK: i32 = 0x1;
const SIIGBF_ICONONLY: i32 = 0x4;
const COINIT_MULTITHREADED: u32 = 0x0;

/// `IID_IShellItemImageFactory` = {bcc18b79-ba16-442f-80c4-8a59c30c463b}.
const IID_ISHELL_ITEM_IMAGE_FACTORY: GUID = GUID {
    data1: 0xbcc1_8b79,
    data2: 0xba16,
    data3: 0x442f,
    data4: [0x80, 0xc4, 0x8a, 0x59, 0xc3, 0x0c, 0x46, 0x3b],
};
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
struct UnknownVtbl {
    qi: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32,
    addref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}
#[repr(C)]
struct ImageFactoryVtbl {
    unknown: UnknownVtbl,
    get_image: unsafe extern "system" fn(*mut c_void, SIZE, i32, *mut *mut c_void) -> i32,
}
#[repr(C)]
struct PersistFileVtbl {
    unknown: UnknownVtbl,
    get_class_id: usize,
    is_dirty: usize,
    load: unsafe extern "system" fn(*mut c_void, *const u16, u32) -> i32,
}
#[repr(C)]
struct ShellLinkVtbl {
    unknown: UnknownVtbl,
    get_path: unsafe extern "system" fn(*mut c_void, *mut u16, i32, *mut c_void, u32) -> i32,
    get_id_list: usize,
    set_id_list: usize,
    get_description: usize,
    set_description: usize,
    get_working_directory: usize,
    set_working_directory: usize,
    get_arguments: usize,
    set_arguments: usize,
    get_hotkey: usize,
    set_hotkey: usize,
    get_show_cmd: usize,
    set_show_cmd: usize,
    get_icon_location: usize,
    set_icon_location: usize,
}

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> i32;
    fn CoUninitialize();
    fn CoCreateInstance(
        rclsid: *const GUID,
        outer: *mut c_void,
        cls_context: u32,
        riid: *const GUID,
        result: *mut *mut c_void,
    ) -> i32;
}

#[link(name = "user32")]
unsafe extern "system" {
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

fn log_line(line: &str) {
    crate::native_zone::shell_host::log(line);
}

fn escape(text: &str) -> String {
    text.chars()
        .map(|ch| match ch {
            '"' => '\'',
            '\\' => '/',
            '\r' | '\n' | '\t' => ' ',
            other => other,
        })
        .collect()
}

/// Lower-cased, slash-normalised cache key for an item path.
pub fn normalize_icon_cache_key(path: &str) -> String {
    path.trim()
        .trim_matches('"')
        .replace('/', "\\")
        .trim_start_matches(r"\\?\")
        .to_ascii_lowercase()
}

/// Failure retry back-off (a failed extraction is retried after this delay so
/// a temporarily busy Shell recovers without hammering it every paint).
const RETRY_BACKOFF: Duration = Duration::from_secs(6);
/// A queued request older than this is reported as stalled (once) and marked
/// failed for the UI; the in-flight guard still prevents duplicate jobs.
const PENDING_TIMEOUT: Duration = Duration::from_secs(8);
const CACHE_LIMIT: usize = 2048;
/// Number of background extraction threads. Two keeps one slow Shell call
/// from blocking every other item while staying lightweight in-process.
const WORKER_THREADS: usize = 2;

/// Cached fallback state of one `(normalized_path, px)` key.
/// (`stage` is kept for diagnostics/tests even though the paint path only
/// needs the icon handle / timestamps.)
#[allow(dead_code)]
enum FallbackStatus {
    /// Queued / being extracted by a worker thread.
    Pending { since: Instant },
    /// A verified non-white HICON (process-lifetime handle owned by the cache).
    Ready { icon: usize, stage: u8 },
    /// All stages failed (or the request timed out); retried after back-off.
    Failed { stage: u8, at: Instant },
}

/// UI-side record of one white item's resolved path. Path resolution happens
/// once per `(lv, item, image_index, px)` with `IFolderView2::GetItem` (a cheap
/// in-process view query, no disk access and no manager lock held across the
/// call) and then only memory-map lookups remain in paint.
#[derive(Clone)]
struct RequestRecord {
    path: String,
    name: String,
    timed_out_logged: bool,
}

#[derive(Default)]
struct IconCache {
    /// `(lv, himl, image_index, px)` → whether that image-list entry is the
    /// generic white paper.
    white_entries: HashMap<(usize, usize, i32, i32), bool>,
    /// `(lv, item, image_index, px)` → resolved path for a white item.
    item_requests: HashMap<(usize, i32, i32, i32), RequestRecord>,
    /// `(normalized_path, px)` → background extraction state.
    fallback: HashMap<(String, i32), FallbackStatus>,
    /// Keys currently owned by a worker thread (never queued twice).
    inflight: HashSet<(String, i32)>,
    /// One-shot classification log keys (avoid per-frame log spam).
    logged_missing_icon: HashSet<(usize, i32, i32, i32)>,
    logged_no_path: HashSet<(usize, i32)>,
}

fn cache() -> &'static Mutex<IconCache> {
    static CACHE: OnceLock<Mutex<IconCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(IconCache::default()))
}

/// One queued extraction job handed to the background pool.
struct Job {
    key: (String, i32),
    path: String,
    name: String,
    px: i32,
    notify_lv: usize,
}

struct WorkerPool {
    queue: Mutex<VecDeque<Job>>,
    ready: Condvar,
}

fn pool() -> &'static WorkerPool {
    static POOL: OnceLock<WorkerPool> = OnceLock::new();
    POOL.get_or_init(|| WorkerPool {
        queue: Mutex::new(VecDeque::new()),
        ready: Condvar::new(),
    })
}

/// Renders `icon` at `px × px` onto an opaque solid BGRA background into a
/// top-down BGRA buffer. Returns `None` when the icon handle or DIB fails.
pub unsafe fn render_icon_on_solid(
    icon: HICON,
    px: i32,
    bg_bgra: [u8; 4],
) -> Option<Vec<u8>> {
    let px = px.clamp(8, 512);
    if icon.is_null() {
        return None;
    }
    let dc = CreateCompatibleDC(null_mut());
    if dc.is_null() {
        return None;
    }
    let mut head: BITMAPINFO = zeroed();
    head.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    head.bmiHeader.biWidth = px;
    head.bmiHeader.biHeight = -px;
    head.bmiHeader.biPlanes = 1;
    head.bmiHeader.biBitCount = 32;
    head.bmiHeader.biCompression = BI_RGB;
    let mut bits: *mut c_void = null_mut();
    let dib = CreateDIBSection(dc, &head, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    if dib.is_null() || bits.is_null() {
        DeleteDC(dc);
        return None;
    }
    let len = (px as usize) * (px as usize) * 4;
    let out = {
        let slice = std::slice::from_raw_parts_mut(bits as *mut u8, len);
        diag::fill_opaque_bgra(slice, bg_bgra);
        let old = SelectObject(dc, dib as HGDIOBJ);
        let drawn = DrawIconEx(dc, 0, 0, icon, px, px, 0, null_mut(), DI_NORMAL);
        GdiFlush();
        SelectObject(dc, old);
        if drawn != 0 {
            Some(std::slice::from_raw_parts(bits as *const u8, len).to_vec())
        } else {
            None
        }
    };
    DeleteObject(dib as HGDIOBJ);
    DeleteDC(dc);
    out
}

/// Generic white-paper reference icon (unknown extension, `USEFILEATTRIBUTES`,
/// no disk access) cached per process. Prepared once by
/// [`warm_icon_fallback`] before the first paint, so the paint path never
/// calls `SHGetFileInfoW`.
unsafe fn generic_white_icon() -> HICON {
    static WHITE: OnceLock<usize> = OnceLock::new();
    let value = *WHITE.get_or_init(|| {
        let name: Vec<u16> = "laideskla_icon_probe.zzzlaideskla"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut info: SHFILEINFOW = zeroed();
        let got = SHGetFileInfoW(
            name.as_ptr(),
            FILE_ATTRIBUTE_NORMAL_U32,
            &mut info,
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON | SHGFI_USEFILEATTRIBUTES_U32,
        );
        if got == 0 {
            0
        } else {
            info.hIcon as usize
        }
    });
    value as HICON
}

static WHITE_REFERENCE_READY: AtomicBool = AtomicBool::new(false);

/// True once the generic white-paper reference has been cached. Paint skips
/// classification until then (it draws the image-list icon normally and
/// classifies on a later frame), so paint never triggers `SHGetFileInfoW`.
pub fn white_reference_ready() -> bool {
    WHITE_REFERENCE_READY.load(Ordering::Relaxed)
}

/// True when `icon` renders (at `px`) the Shell's generic white-paper document
/// icon — or renders nothing visible at all (a failed extraction).
pub unsafe fn is_white_or_empty_icon(icon: HICON, px: i32) -> bool {
    let Some(rendered) = render_icon_on_solid(icon, px, [0xff, 0x9a, 0x7d, 0x2d]) else {
        return true;
    };
    let bg = [0xffu8, 0x9a, 0x7d, 0x2d];
    if rendered.chunks_exact(4).all(|p| p == bg) {
        return true;
    }
    let white_icon = generic_white_icon();
    if white_icon.is_null() {
        return false;
    }
    let Some(white) = render_icon_on_solid(white_icon, px, bg) else {
        return false;
    };
    if white.len() != rendered.len() {
        return false;
    }
    let ratio = crate::icon_repair::pixel_diff_ratio(
        &rendered,
        &white,
        crate::icon_repair::ICON_PIXEL_CHANNEL_TOLERANCE,
    );
    ratio <= crate::icon_repair::GENERIC_WHITE_MAX_DIFF_RATIO
}

/// Extracts a 32bpp HBITMAP (from `IShellItemImageFactory::GetImage`) into a
/// new HICON with an all-zero monochrome mask (correct alpha icon).
unsafe fn hbitmap_to_hicon(bitmap: HBITMAP) -> Option<HICON> {
    if bitmap.is_null() {
        return None;
    }
    let mut info: BITMAP = zeroed();
    if GetObjectW(
        bitmap as HGDIOBJ,
        size_of::<BITMAP>() as i32,
        &mut info as *mut BITMAP as *mut c_void,
    ) != size_of::<BITMAP>() as i32
        || info.bmWidth <= 0
        || info.bmHeight == 0
    {
        return None;
    }
    let mask_row_bytes = ((info.bmWidth + 15) / 16) * 2;
    let mask_bits = vec![0u8; (mask_row_bytes * info.bmHeight.abs()) as usize];
    let mask = CreateBitmap(
        info.bmWidth,
        info.bmHeight.abs(),
        1,
        1,
        mask_bits.as_ptr() as *const c_void,
    );
    if mask.is_null() {
        return None;
    }
    let mut icon_info = ICONINFO {
        fIcon: 1,
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: mask,
        hbmColor: bitmap,
    };
    let icon = CreateIconIndirect(&mut icon_info);
    DeleteObject(mask as HGDIOBJ);
    (!icon.is_null()).then_some(icon)
}

/// Stage 1: `IShellItemImageFactory::GetImage` on `path` at `px`. Runs on a
/// background worker thread with COM already initialized (MTA): never calls
/// `CoInitializeEx`/`CoUninitialize` per call.
unsafe fn stage1_shell_item_image(path: &str, px: i32) -> Option<HICON> {
    let wide_path: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    let mut factory: *mut c_void = null_mut();
    let hr = SHCreateItemFromParsingName(
        wide_path.as_ptr(),
        null_mut(),
        &IID_ISHELL_ITEM_IMAGE_FACTORY,
        &mut factory,
    );
    if hr < 0 || factory.is_null() {
        return None;
    }
    let mut bitmap: *mut c_void = null_mut();
    let vtbl = *(factory as *const *const ImageFactoryVtbl);
    let hr = ((*vtbl).get_image)(
        factory,
        SIZE {
            cx: px.max(16),
            cy: px.max(16),
        },
        SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK,
        &mut bitmap,
    );
    ((*vtbl).unknown.release)(factory);
    if hr < 0 || bitmap.is_null() {
        return None;
    }
    let icon = hbitmap_to_hicon(bitmap);
    DeleteObject(bitmap as HGDIOBJ);
    icon
}

/// Stage 2: `SHGetFileInfoW(SHGFI_ICON | SHGFI_LARGEICON)` on `path`.
unsafe fn stage2_shgetfileinfo(path: &str) -> Option<HICON> {
    let wide_path: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    let mut info: SHFILEINFOW = zeroed();
    let got = SHGetFileInfoW(
        wide_path.as_ptr(),
        0,
        &mut info,
        size_of::<SHFILEINFOW>() as u32,
        SHGFI_ICON | SHGFI_LARGEICON,
    );
    (got != 0 && !info.hIcon.is_null()).then_some(info.hIcon)
}

/// Resolves a `.lnk` target executable via `IShellLinkW::GetPath` (worker
/// thread, COM already initialized).
unsafe fn shortcut_target(path: &str) -> Option<String> {
    if !path.to_ascii_lowercase().ends_with(".lnk") {
        return None;
    }
    let mut link: *mut c_void = null_mut();
    let hr = CoCreateInstance(
        &CLSID_SHELL_LINK,
        null_mut(),
        1,
        &IID_ISHELL_LINK_W,
        &mut link,
    );
    if hr < 0 || link.is_null() {
        return None;
    }
    let mut persist: *mut c_void = null_mut();
    let vtbl = *(link as *const *const ShellLinkVtbl);
    let hr = ((*vtbl).unknown.qi)(link, &IID_IPERSIST_FILE, &mut persist);
    if hr < 0 || persist.is_null() {
        ((*vtbl).unknown.release)(link);
        return None;
    }
    let wide_path: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    let pv = *(persist as *const *const PersistFileVtbl);
    let load = ((*pv).load)(persist, wide_path.as_ptr(), 0);
    ((*pv).unknown.release)(persist);
    if load < 0 {
        ((*vtbl).unknown.release)(link);
        return None;
    }
    let mut buffer = vec![0u16; 32768];
    let got = ((*vtbl).get_path)(link, buffer.as_mut_ptr(), 32767, null_mut(), 0);
    ((*vtbl).unknown.release)(link);
    if got < 0 {
        return None;
    }
    let len = buffer.iter().position(|c| *c == 0).unwrap_or(0);
    let text = String::from_utf16_lossy(&buffer[..len]);
    (!text.trim().is_empty()).then_some(text)
}

/// Stage 3: `PrivateExtractIconsW(target_exe, 0, px, px)`.
unsafe fn stage3_private_extract(target_exe: &str, px: i32) -> Option<HICON> {
    let wide_exe: Vec<u16> = target_exe.encode_utf16().chain(std::iter::once(0)).collect();
    let mut icon: *mut c_void = null_mut();
    let mut icon_id = 0u32;
    let count = PrivateExtractIconsW(
        wide_exe.as_ptr(),
        0,
        px.max(16),
        px.max(16),
        &mut icon,
        &mut icon_id,
        1,
        0,
    );
    (count > 0 && !icon.is_null()).then_some(icon as HICON)
}

/// Result of a three-stage extraction attempt: either a real HICON with the
/// stage that produced it, or the last stage that was tried.
enum Extraction {
    Found { icon: HICON, stage: u8 },
    Failed { last_stage: u8 },
}

/// Lazy three-stage extraction (worker thread only). Stages run in order and
/// stop at the first verified non-white icon; icons from white/empty stages
/// are destroyed so nothing leaks.
unsafe fn extract_fallback_blocking(path: &str, px: i32, name: &str) -> Extraction {
    let px = px.clamp(16, 512);
    let mut last_stage = 0u8;
    for stage in 1..=3u8 {
        last_stage = stage;
        let (label, icon) = match stage {
            1 => (
                "stage1-shell-item-image",
                stage1_shell_item_image(path, px),
            ),
            2 => ("stage2-shgetfileinfo", stage2_shgetfileinfo(path)),
            _ => (
                "stage3-private-extract",
                shortcut_target(path)
                    .filter(|target| Path::new(target).is_file())
                    .and_then(|target| stage3_private_extract(&target, px)),
            ),
        };
        let Some(icon) = icon else {
            log_line(&format!(
                "icon-fallback name=\"{name}\" path=\"{}\" px={px} stage={stage} result=no-icon reason={label}-failed",
                escape(path)
            ));
            continue;
        };
        if is_white_or_empty_icon(icon, px) {
            log_line(&format!(
                "icon-fallback name=\"{name}\" path=\"{}\" px={px} stage={stage} result=white-or-empty reason={label}-white-paper",
                escape(path)
            ));
            DestroyIcon(icon);
            continue;
        }
        log_line(&format!(
            "icon-fallback name=\"{name}\" path=\"{}\" px={px} stage={stage} result=ok reason={label}-real-icon",
            escape(path)
        ));
        return Extraction::Found { icon, stage };
    }
    Extraction::Failed { last_stage }
}

/// Worker thread body: COM MTA init once, then drain the job queue forever.
unsafe fn worker_loop() {
    let co = CoInitializeEx(null_mut(), COINIT_MULTITHREADED);
    let com_ok = co >= 0;
    loop {
        let job = {
            let pool = pool();
            let mut queue = match pool.queue.lock() {
                Ok(guard) => guard,
                Err(_) => return,
            };
            loop {
                if let Some(job) = queue.pop_front() {
                    break job;
                }
                queue = match pool.ready.wait(queue) {
                    Ok(guard) => guard,
                    Err(_) => return,
                };
            }
        };
        ui_watchdog::stage_enter(ui_watchdog::STAGE_ICON_FALLBACK_WORKER);
        let started = Instant::now();
        log_line(&format!(
            "ui-stage stage=icon-fallback-worker phase=enter name=\"{}\" path=\"{}\" px={} com_ok={}",
            job.name,
            escape(&job.path),
            job.px,
            com_ok as u8
        ));
        let extraction = extract_fallback_blocking(&job.path, job.px, &job.name);
        {
            if let Ok(mut cache) = cache().lock() {
                cache.inflight.remove(&job.key);
                if cache.fallback.len() > CACHE_LIMIT {
                    cache.fallback.clear();
                }
                match &extraction {
                    Extraction::Found { icon, stage } => {
                        cache.fallback.insert(
                            job.key.clone(),
                            FallbackStatus::Ready {
                                icon: *icon as usize,
                                stage: *stage,
                            },
                        );
                    }
                    Extraction::Failed { last_stage } => {
                        cache.fallback.insert(
                            job.key.clone(),
                            FallbackStatus::Failed {
                                stage: *last_stage,
                                at: Instant::now(),
                            },
                        );
                    }
                }
            }
        }
        if let Extraction::Failed { last_stage } = &extraction {
            log_line(&format!(
                "icon-fallback name=\"{}\" path=\"{}\" px={} stage=failed reason=all-stages-failed last_stage={last_stage}",
                job.name,
                escape(&job.path),
                job.px
            ));
        }
        log_line(&format!(
            "ui-stage stage=icon-fallback-worker phase=exit name=\"{}\" ms={} result={} notify_lv=0x{:x}",
            job.name,
            started.elapsed().as_millis(),
            match extraction {
                Extraction::Found { stage, .. } => format!("ok stage={stage}"),
                Extraction::Failed { .. } => "failed".to_owned(),
            },
            job.notify_lv
        ));
        ui_watchdog::stage_exit(ui_watchdog::STAGE_ICON_FALLBACK_WORKER);
        if job.notify_lv != 0 {
            // Wake the list view so the next WM_PAINT reads the cached HICON.
            PostMessageW(
                job.notify_lv as HWND,
                WM_APP_ICON_READY,
                0 as WPARAM,
                0 as LPARAM,
            );
        }
    }
    #[allow(unreachable_code)]
    {
        if com_ok {
            CoUninitialize();
        }
    }
}

/// Starts the background worker pool and prepares the generic white-paper
/// reference. Called once at UI startup (never from paint): the reference is
/// created with `SHGFI_USEFILEATTRIBUTES` (no disk access) and stays cached
/// for the process lifetime, so `NM_CUSTOMDRAW` never calls `SHGetFileInfoW`.
pub fn warm_icon_fallback() {
    static WARMED: OnceLock<()> = OnceLock::new();
    WARMED.get_or_init(|| {
        unsafe {
            let white = generic_white_icon();
            WHITE_REFERENCE_READY.store(!white.is_null(), Ordering::Relaxed);
        }
        for index in 0..WORKER_THREADS {
            let spawned = std::thread::Builder::new()
                .name(format!("laideskla-icon-fallback-{index}"))
                .spawn(|| unsafe { worker_loop() });
            if spawned.is_err() {
                log_line(&format!(
                    "icon-fallback-worker spawn-failed index={index} workers={WORKER_THREADS}"
                ));
            }
        }
        log_line(&format!(
            "icon-fallback-worker started=1 workers={WORKER_THREADS} white_ready={}",
            white_reference_ready() as u8
        ));
    });
}

/// Enqueues one background extraction unless the key is already Ready,
/// Pending, in-flight or within its failure back-off. Never blocks on Shell.
unsafe fn request_background_extraction(path: String, px: i32, name: String, lv: HWND) {
    let key = (normalize_icon_cache_key(&path), px);
    let now = Instant::now();
    {
        let Ok(mut cache) = cache().lock() else {
            return;
        };
        if cache.inflight.contains(&key) {
            return;
        }
        match cache.fallback.get(&key) {
            Some(FallbackStatus::Ready { .. }) => return,
            Some(FallbackStatus::Pending { since }) if now.duration_since(*since) < PENDING_TIMEOUT => {
                return;
            }
            Some(FallbackStatus::Failed { at, .. })
                if now.duration_since(*at) < RETRY_BACKOFF =>
            {
                return;
            }
            _ => {}
        }
        if cache.fallback.len() > CACHE_LIMIT {
            cache.fallback.clear();
        }
        cache
            .fallback
            .insert(key.clone(), FallbackStatus::Pending { since: now });
        cache.inflight.insert(key.clone());
    }
    {
        let pool = pool();
        if let Ok(mut queue) = pool.queue.lock() {
            queue.push_back(Job {
                key,
                path: path.clone(),
                name: name.clone(),
                px,
                notify_lv: lv as usize,
            });
            pool.ready.notify_one();
        }
    }
    log_line(&format!(
        "icon-fallback-queue name=\"{name}\" path=\"{}\" px={px} lv=0x{:x} queued=1 inflight_cap={WORKER_THREADS}",
        escape(&path),
        lv as usize
    ));
}

/// Resolves the full filesystem path of one list-view item inside the zone's
/// Shell view (delegates to a short snapshot in `shell_host` that releases
/// the manager lock before any COM call).
pub unsafe fn zone_item_full_path(block: u8, item: i32) -> Option<String> {
    crate::native_zone::shell_host::zone_item_path(block, item)
}

/// What the paint path should do for one white list-view entry right now.
enum PaintAction {
    /// Draw this cached fallback HICON.
    Draw(HICON),
    /// Extraction queued / waiting / backing off — keep the image-list icon.
    Wait,
}

/// Paint-path decision for one white item; only memory lookups plus (once per
/// item) an in-process `IFolderView2::GetItem` path lookup.
unsafe fn white_item_action(
    block: u8,
    lv: HWND,
    item: i32,
    image_index: i32,
    px: i32,
) -> PaintAction {
    let lv_key = lv as usize;
    let request_key = (lv_key, item, image_index, px);
    let existing = cache()
        .lock()
        .ok()
        .and_then(|cache| cache.item_requests.get(&request_key).cloned());
    let record = match existing {
        Some(record) => record,
        None => {
            let Some(path) = zone_item_full_path(block, item) else {
                let first = cache()
                    .lock()
                    .ok()
                    .map(|mut cache| cache.logged_no_path.insert((lv_key, item)))
                    .unwrap_or(false);
                if first {
                    log_line(&format!(
                        "icon-fallback block={block} item={item} image_index={image_index} px={px} stage=0 result=path-unavailable reason=item-path-unavailable"
                    ));
                }
                return PaintAction::Wait;
            };
            let name = Path::new(&path)
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_default();
            let record = RequestRecord {
                path,
                name,
                timed_out_logged: false,
            };
            if let Ok(mut cache) = cache().lock() {
                if cache.item_requests.len() > CACHE_LIMIT {
                    cache.item_requests.clear();
                }
                cache.item_requests.insert(request_key, record.clone());
            }
            record
        }
    };
    let key = (normalize_icon_cache_key(&record.path), px);
    let now = Instant::now();
    enum Step {
        Draw(usize),
        Wait,
        Request,
    }
    let (step, timeout_elapsed) = match cache().lock() {
        Ok(mut cache) => {
            let mut timeout_elapsed: Option<u128> = None;
            let step = match cache.fallback.get(&key) {
                Some(FallbackStatus::Ready { icon, .. }) if *icon != 0 => Step::Draw(*icon),
                Some(FallbackStatus::Pending { since }) => {
                    let elapsed = now.duration_since(*since);
                    if elapsed >= PENDING_TIMEOUT {
                        // Reported stalled; the in-flight guard still prevents
                        // duplicate jobs while the worker finishes.
                        cache.fallback.insert(
                            key.clone(),
                            FallbackStatus::Failed { stage: 0, at: now },
                        );
                        timeout_elapsed = Some(elapsed.as_millis());
                    }
                    Step::Wait
                }
                Some(FallbackStatus::Failed { at, .. })
                    if now.duration_since(*at) < RETRY_BACKOFF =>
                {
                    Step::Wait
                }
                _ => Step::Request,
            };
            (step, timeout_elapsed)
        }
        Err(_) => (Step::Wait, None),
    };
    if let Some(elapsed) = timeout_elapsed {
        let mut logged = false;
        if let Ok(mut cache) = cache().lock() {
            if let Some(entry) = cache.item_requests.get_mut(&request_key) {
                if !entry.timed_out_logged {
                    entry.timed_out_logged = true;
                    logged = true;
                }
            }
        }
        if logged {
            log_line(&format!(
                "icon-fallback name=\"{}\" path=\"{}\" px={px} stage=timeout result=pending-timeout elapsed_ms={elapsed} action=keep-image-list-icon",
                record.name,
                escape(&record.path)
            ));
        }
    }
    match step {
        Step::Draw(icon) => PaintAction::Draw(icon as HICON),
        Step::Wait => PaintAction::Wait,
        Step::Request => {
            request_background_extraction(
                record.path.clone(),
                px,
                record.name.clone(),
                lv,
            );
            PaintAction::Wait
        }
    }
}

/// Classifies and (when needed) resolves the icon for one `SysListView32`
/// item. Returns `Some(icon)` when the image-list icon is white paper / failed
/// and a cached fallback HICON is ready; `None` means "draw the image-list
/// icon normally this frame" (real icon, extraction pending, or back-off).
/// Never performs Shell/COM extraction on the calling (UI) thread.
pub unsafe fn fallback_icon_for_item(
    block: u8,
    lv: HWND,
    item: i32,
    image_index: i32,
    himl: HIMAGELIST,
    px: i32,
) -> Option<HICON> {
    ui_watchdog::stage_enter(ui_watchdog::STAGE_ICON_FALLBACK_PAINT);
    let result = fallback_icon_for_item_inner(block, lv, item, image_index, himl, px);
    let _ = ui_watchdog::stage_exit(ui_watchdog::STAGE_ICON_FALLBACK_PAINT);
    result
}

unsafe fn fallback_icon_for_item_inner(
    block: u8,
    lv: HWND,
    item: i32,
    image_index: i32,
    himl: HIMAGELIST,
    px: i32,
) -> Option<HICON> {
    let lv_key = lv as usize;
    let entry_key = (lv_key, himl as usize, image_index, px);
    let known_white = cache()
        .lock()
        .ok()
        .and_then(|cache| cache.white_entries.get(&entry_key).copied());
    let white = match known_white {
        Some(value) => value,
        None => {
            // Classification needs the cached generic white reference; until
            // `warm_icon_fallback` prepared it, leave the item to normal
            // drawing (no SHGetFileInfoW on the paint path).
            if !white_reference_ready() {
                return None;
            }
            let current = ImageList_GetIcon(himl, image_index, ILD_TRANSPARENT as u32);
            let verdict = if current.is_null() {
                let first = cache()
                    .lock()
                    .ok()
                    .map(|mut cache| cache.logged_missing_icon.insert((lv_key, item, image_index, px)))
                    .unwrap_or(false);
                if first {
                    log_line(&format!(
                        "icon-fallback block={block} item={item} image_index={image_index} px={px} stage=0 result=no-image-list-icon reason=image_list_get_icon-failed"
                    ));
                }
                true
            } else {
                let white = is_white_or_empty_icon(current, px);
                DestroyIcon(current);
                white
            };
            if let Ok(mut cache) = cache().lock() {
                if cache.white_entries.len() > CACHE_LIMIT {
                    cache.white_entries.clear();
                }
                cache.white_entries.insert(entry_key, verdict);
            }
            verdict
        }
    };
    if !white {
        return None;
    }
    match white_item_action(block, lv, item, image_index, px) {
        PaintAction::Draw(icon) => Some(icon),
        PaintAction::Wait => None,
    }
}

/// Draws one zone item icon into `hdc` at `(x, y, w, h)`: real image-list icon
/// at 100 % brightness, or the cached fallback HICON when the entry is white
/// paper. Never blocks on Shell/COM extraction; a pending extraction shows the
/// image-list icon until the worker posts `WM_APP_ICON_READY`.
pub unsafe fn draw_item_icon_real(
    block: u8,
    lv: HWND,
    himl: HIMAGELIST,
    item: i32,
    image_index: i32,
    hdc: HDC,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    px: i32,
) -> bool {
    if let Some(icon) = fallback_icon_for_item(block, lv, item, image_index, himl, px) {
        return DrawIconEx(hdc, x, y, icon, w, h, 0, null_mut(), DI_NORMAL) != 0;
    }
    let mut ok = ImageList_DrawEx(
        himl,
        image_index,
        hdc,
        x,
        y,
        w,
        h,
        CLR_NONE as u32,
        CLR_NONE as u32,
        ILD_TRANSPARENT as u32,
    );
    if ok == 0 && image_index != item {
        ok = ImageList_DrawEx(
            himl,
            item,
            hdc,
            x,
            y,
            w,
            h,
            CLR_NONE as u32,
            CLR_NONE as u32,
            ILD_TRANSPARENT as u32,
        );
    }
    ok != 0
}

/// Cached fallback HICON (borrowed from the cache) for a path, or `None` while
/// the background extraction is pending.
unsafe fn cached_fallback_icon(path: &str, px: i32) -> Option<HICON> {
    let key = (normalize_icon_cache_key(path), px);
    cache().lock().ok().and_then(|cache| match cache.fallback.get(&key) {
        Some(FallbackStatus::Ready { icon, .. }) if *icon != 0 => Some(*icon as HICON),
        _ => None,
    })
}

/// Gets a HICON for the ghost/icon-list path: tries the image-list icon and,
/// when it renders white paper, requests the background three-stage chain and
/// returns a cached fallback if already ready. Never blocks on Shell/COM; the
/// caller falls back to the native Shell drag image for that drag.
pub unsafe fn item_hicon_with_fallback(
    block: u8,
    lv: HWND,
    himl: HIMAGELIST,
    item: i32,
    image_index: i32,
    px: i32,
) -> Option<(HICON, &'static str)> {
    // Try image-list icon(s).
    for index in [image_index, item] {
        if index < 0 {
            continue;
        }
        let icon = ImageList_GetIcon(himl, index, ILD_TRANSPARENT as u32);
        if !icon.is_null() && !is_white_or_empty_icon(icon, px) {
            return Some((icon, "image-list"));
        }
        if !icon.is_null() {
            DestroyIcon(icon);
        }
    }
    let path = zone_item_full_path(block, item)?;
    if let Some(icon) = cached_fallback_icon(&path, px) {
        return Some((icon, "fallback"));
    }
    let name = Path::new(&path)
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let notify = if lv.is_null() {
        // Drag ghost: no list-view repaint needed, still queue so a later
        // drag/paint can use the cached icon.
        null_mut()
    } else {
        lv
    };
    request_background_extraction(path, px, name, notify);
    None
}

/// Clears white-entry decisions and resolved item paths for one list view
/// (called when a view is rebuilt). The path-keyed fallback cache survives.
pub fn forget_listview(lv: HWND) {
    if let Ok(mut cache) = cache().lock() {
        let key = lv as usize;
        cache.white_entries.retain(|(h, _, _, _), _| *h != key);
        cache.item_requests.retain(|(h, _, _, _), _| *h != key);
        cache.logged_missing_icon.retain(|(h, _, _, _)| *h != key);
        cache.logged_no_path.retain(|(h, _)| *h != key);
    }
}

/// Clears every cached fallback icon / classification (e.g. after icon
/// repair) so the next paint re-classifies and re-extracts. In-flight keys stay
/// guarded so a worker completing later still lands its verified icon.
pub fn invalidate_fallback_cache(reason: &str) {
    if let Ok(mut cache) = cache().lock() {
        cache.fallback.clear();
        cache.white_entries.clear();
        cache.item_requests.clear();
        cache.logged_missing_icon.clear();
        cache.logged_no_path.clear();
    }
    log_line(&format!("icon-fallback-cache cleared=1 reason={reason}"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v21017_fallback_cache_key_normalizes_slashes_case_and_prefix() {
        assert_eq!(
            normalize_icon_cache_key(r"\\?\C:\Apps\Cheat Engine\Cheat Engine.lnk"),
            r"c:\apps\cheat engine\cheat engine.lnk"
        );
        assert_eq!(
            normalize_icon_cache_key("  \"C:/Program Files/Oracle/VirtualBox/VirtualBox.lnk\" "),
            r"c:\program files\oracle\virtualbox\virtualbox.lnk"
        );
        // Aida64 / VirtualBox / Sandboxie .lnk keys are stable and distinct.
        let a = normalize_icon_cache_key(r"C:\Program Files\FinalWire\Aida64 Business\aida64.lnk");
        let v = normalize_icon_cache_key(r"C:\Program Files\Oracle\VirtualBox\VirtualBox.lnk");
        let s = normalize_icon_cache_key(r"C:\Program Files\Sandboxie-Plus\SandMan.lnk");
        assert_ne!(a, v);
        assert_ne!(v, s);
        assert_ne!(a, s);
    }

    #[test]
    fn v21017_fallback_log_escape_keeps_single_line() {
        assert_eq!(escape("Aida64 \"Business\"\r\nC:\\x"), "Aida64 'Business'  C:/x");
    }

    #[test]
    fn v21018_backoff_and_timeout_constants_are_bounded() {
        // A failed extraction retries after 6 s; a pending request is reported
        // stalled after 8 s — long enough for a slow local Shell extraction,
        // short enough that the watchdog classes it before the UI watchdog.
        assert_eq!(RETRY_BACKOFF, Duration::from_secs(6));
        assert_eq!(PENDING_TIMEOUT, Duration::from_secs(8));
        assert!(PENDING_TIMEOUT > RETRY_BACKOFF);
        assert!(WORKER_THREADS >= 1 && WORKER_THREADS <= 4);
        assert!(CACHE_LIMIT >= 512);
    }
}
