//! Windows-only Shell/COM helpers for the UI layer.
//!
//! This file deliberately uses hand-written COM vtables.  `windows-sys 0.61.2`
//! gates several OLE/structured-storage definitions behind features that this
//! crate does not currently enable, so the ABI below is kept local and explicit.
//! All slot numbers follow the Windows SDK interfaces; do not reorder them.

#![cfg(windows)]

use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::io;
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use windows_sys::Win32::Foundation::HWND;

const S_OK: i32 = 0;
const E_NOINTERFACE: i32 = -2147467262i32;
const E_FAIL: i32 = -2147467259i32;
const E_NOTIMPL: i32 = -2147467263i32;
const DV_E_FORMATETC: i32 = -2147221404i32;
const DRAGDROP_S_DROP: i32 = 0x00040100;
const DRAGDROP_S_CANCEL: i32 = 0x00040101;
const DRAGDROP_S_USEDEFAULTCURSORS: i32 = 0x00040102;
const CF_HDROP: u16 = 15;
const TYMED_HGLOBAL: u32 = 1;
const DVASPECT_CONTENT: u32 = 1;
const DROPEFFECT_COPY: u32 = 1;
const DROPEFFECT_MOVE: u32 = 2;
const MK_CONTROL: u32 = 8;
const GMEM_MOVEABLE: u32 = 2;
const GMEM_ZEROINIT: u32 = 0x40;
const FO_DELETE: u32 = 3;
const FOF_ALLOWUNDO: u32 = 0x40;
const FOF_NOCONFIRMATION: u32 = 0x10;
const FOF_NOERRORUI: u32 = 0x400;
const TPM_RETURNCMD: u32 = 0x100;
const TPM_RIGHTBUTTON: u32 = 2;
const CMF_EXPLORE: u32 = 0x0004;
const CMF_CANRENAME: u32 = 0x0010;
const CMF_EXTENDEDVERBS: u32 = 0x0100;
const MF_SEPARATOR: u32 = 0x800;
const MF_STRING: u32 = 0;
const WM_NULL: u32 = 0;
const WM_INITMENUPOPUP: u32 = 0x117;
const WM_DRAWITEM: u32 = 0x2b;
const WM_MEASUREITEM: u32 = 0x2c;
const WM_MENUCHAR: u32 = 0x120;

thread_local! {
    static COM_LEASES: Cell<u32> = const { Cell::new(0) };
}

unsafe fn com_acquire() -> Result<(), String> {
    COM_LEASES.with(|leases| {
        if leases.get() == 0 {
            let hr = OleInitialize(null_mut());
            if hr < 0 {
                return Err(hr_error("OleInitialize", hr));
            }
        }
        leases.set(leases.get().saturating_add(1));
        Ok(())
    })
}
unsafe fn com_release() {
    COM_LEASES.with(|leases| {
        let n = leases.get();
        if n == 1 {
            leases.set(0);
            OleUninitialize();
        } else if n > 1 {
            leases.set(n - 1);
        }
    });
}

pub fn initialize_probe_com() -> Result<(), String> {
    unsafe { com_acquire() }
}

pub fn uninitialize_probe_com() {
    unsafe { com_release() }
}

const IID_ISHELLFOLDER: Guid = Guid::new(0x000214e6, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_ICONTEXTMENU: Guid = Guid::new(0x000214e4, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_ICONTEXTMENU2: Guid = Guid::new(0x000214f4, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_ICONTEXTMENU3: Guid = Guid::new(
    0xbcfce0a0,
    0xec17,
    0x11d0,
    [0x8d, 0x10, 0, 0xa0, 0xc9, 0x0f, 0x27, 0x19],
);
const CLSID_SHELL_LINK: Guid = Guid::new(0x00021401, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_ISHELLLINKW: Guid = Guid::new(0x000214f9, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);

const IID_IDROPTARGET: Guid = Guid::new(0x00000122, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_IDROPSOURCE: Guid = Guid::new(0x00000121, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_IUNKNOWN: Guid = Guid::new(0, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_IDATAOBJECT: Guid = Guid::new(0x0000010e, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid {
    d1: u32,
    d2: u16,
    d3: u16,
    d4: [u8; 8],
}
impl Guid {
    const fn new(d1: u32, d2: u16, d3: u16, d4: [u8; 8]) -> Self {
        Self { d1, d2, d3, d4 }
    }
}

#[repr(C)]
struct UnknownVtbl {
    qi: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}
#[inline]
unsafe fn qi(p: *mut c_void, iid: &Guid) -> Result<*mut c_void, i32> {
    let mut q = null_mut();
    let vt = *(p as *mut *mut UnknownVtbl);
    let hr = ((*vt).qi)(p, iid, &mut q);
    if hr >= 0 {
        Ok(q)
    } else {
        Err(hr)
    }
}
#[inline]
unsafe fn release(p: *mut c_void) {
    if !p.is_null() {
        let vt = *(p as *mut *mut UnknownVtbl);
        ((*vt).release)(p);
    }
}

#[repr(C)]
struct FormatEtc {
    cf_format: u16,
    ptd: *mut c_void,
    aspect: u32,
    lindex: i32,
    tymed: u32,
}
#[repr(C)]
union MediumUnion {
    h_global: *mut c_void,
    ptr: *mut c_void,
}
#[repr(C)]
struct StgMedium {
    tymed: u32,
    u: MediumUnion,
    p_unk_for_release: *mut c_void,
}
#[repr(C)]
struct DropFiles {
    p_files: u32,
    pt_x: i32,
    pt_y: i32,
    f_nc: i32,
    f_wide: i32,
}

#[repr(C)]
struct CminvokeCommandInfo {
    cb_size: u32,
    f_mask: u32,
    hwnd: HWND,
    lp_verb: *const c_void,
    lp_parameters: *const u16,
    lp_directory: *const u16,
    n_show: i32,
    dw_hot_key: u32,
    h_icon: *mut c_void,
}
#[repr(C)]
struct ShFileOp {
    hwnd: HWND,
    w_func: u32,
    p_from: *const u16,
    p_to: *const u16,
    flags: u16,
    aborted: i32,
    mappings: *mut c_void,
    title: *const u16,
}

#[repr(C)]
struct ContextMenuVtbl {
    u: UnknownVtbl,
    query: unsafe extern "system" fn(*mut c_void, *mut c_void, u32, i32, i32, u32) -> i32,
    invoke: unsafe extern "system" fn(*mut c_void, *const CminvokeCommandInfo) -> i32,
    command_string:
        unsafe extern "system" fn(*mut c_void, usize, u32, *mut c_void, *mut u16, u32) -> i32,
}
#[repr(C)]
struct ContextMenu2Vtbl {
    base: ContextMenuVtbl,
    handle: unsafe extern "system" fn(*mut c_void, u32, usize, isize) -> i32,
}
#[repr(C)]
struct ContextMenu3Vtbl {
    base: ContextMenu2Vtbl,
    handle2: unsafe extern "system" fn(*mut c_void, u32, usize, isize, *mut isize) -> i32,
}
#[repr(C)]
struct ShellFolderVtbl {
    u: UnknownVtbl,
    parse: usize,
    enum_objects: usize,
    bind_object: usize,
    bind_storage: usize,
    compare: usize,
    create_view: usize,
    attrs: usize,
    get_ui: unsafe extern "system" fn(
        *mut c_void,
        HWND,
        u32,
        *const *mut c_void,
        *const Guid,
        *mut c_void,
        *mut *mut c_void,
    ) -> i32,
}
#[repr(C)]
struct ShellLinkVtbl {
    u: UnknownVtbl,
    get_path: unsafe extern "system" fn(*mut c_void, *mut u16, i32, *mut c_void, u32) -> i32,
}

#[link(name = "shell32")]
extern "system" {
    fn SHParseDisplayName(
        name: *const u16,
        pbc: *mut c_void,
        pidl: *mut *mut c_void,
        attrs: u32,
        out_attrs: *mut u32,
    ) -> i32;
    fn SHBindToParent(
        pidl: *mut c_void,
        iid: *const Guid,
        parent: *mut *mut c_void,
        child: *mut *mut c_void,
    ) -> i32;
    fn SHFileOperationW(op: *mut ShFileOp) -> i32;
    fn SHOpenFolderAndSelectItems(
        pidl: *mut c_void,
        count: u32,
        children: *const *mut c_void,
        flags: u32,
    ) -> i32;
    fn DragQueryFileW(hdrop: *mut c_void, index: u32, buf: *mut u16, cch: u32) -> u32;
}
#[link(name = "user32")]
extern "system" {
    fn CreatePopupMenu() -> *mut c_void;
    fn DestroyMenu(menu: *mut c_void) -> i32;
    fn AppendMenuW(menu: *mut c_void, flags: u32, id: usize, text: *const u16) -> i32;
    fn TrackPopupMenuEx(
        menu: *mut c_void,
        flags: u32,
        x: i32,
        y: i32,
        owner: HWND,
        params: *const c_void,
    ) -> u32;
    fn SetForegroundWindow(hwnd: HWND) -> i32;
    fn GetAncestor(hwnd: HWND, flags: u32) -> HWND;
    fn PostMessageW(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> i32;
    fn OpenClipboard(hwnd: HWND) -> i32;
    fn CloseClipboard() -> i32;
    fn EmptyClipboard() -> i32;
    fn SetClipboardData(format: u32, handle: *mut c_void) -> *mut c_void;
    fn GetClipboardData(format: u32) -> *mut c_void;
}
#[link(name = "ole32")]
extern "system" {
    fn OleInitialize(reserved: *mut c_void) -> i32;
    fn OleUninitialize();
    fn CoCreateInstance(
        clsid: *const Guid,
        outer: *mut c_void,
        context: u32,
        iid: *const Guid,
        object: *mut *mut c_void,
    ) -> i32;
    fn CoTaskMemFree(p: *mut c_void);
    fn RegisterDragDrop(hwnd: HWND, target: *mut c_void) -> i32;
    fn RevokeDragDrop(hwnd: HWND) -> i32;
    fn DoDragDrop(data: *mut c_void, source: *mut c_void, effects: u32, effect: *mut u32) -> i32;
    fn ReleaseStgMedium(medium: *mut StgMedium);
    fn RegisterClipboardFormatW(name: *const u16) -> u16;
}
#[link(name = "kernel32")]
extern "system" {
    fn GlobalAlloc(flags: u32, bytes: usize) -> *mut c_void;
    fn GlobalLock(h: *mut c_void) -> *mut c_void;
    fn GlobalUnlock(h: *mut c_void) -> i32;
    fn GlobalFree(h: *mut c_void) -> *mut c_void;
}

fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    s.as_ref().encode_wide().chain(Some(0)).collect()
}

/// Returns the location shown for a Shell item in an Explorer-style tooltip.
/// For shortcut files this is the target's containing folder (or target folder
/// itself); for all other items it is the item's own path.
pub fn tooltip_location(path: &Path) -> PathBuf {
    let fallback = path.to_path_buf();
    if !path
        .extension()
        .is_some_and(|extension| extension.to_string_lossy().eq_ignore_ascii_case("lnk"))
    {
        return fallback;
    }

    unsafe {
        if com_acquire().is_err() {
            return fallback;
        }
        let location = (|| {
            let mut link = null_mut();
            let hr = CoCreateInstance(
                &CLSID_SHELL_LINK,
                null_mut(),
                1,
                &IID_ISHELLLINKW,
                &mut link,
            );
            if hr < 0 || link.is_null() {
                return None;
            }
            let slot = *(link as *mut *mut ShellLinkVtbl);
            let mut buffer = vec![0u16; 32_768];
            let hr = ((*slot).get_path)(
                link,
                buffer.as_mut_ptr(),
                buffer.len() as i32,
                null_mut(),
                0,
            );
            let result = if hr >= 0 {
                let length = buffer
                    .iter()
                    .position(|unit| *unit == 0)
                    .unwrap_or(buffer.len());
                if length == 0 {
                    None
                } else {
                    use std::os::windows::ffi::OsStringExt;
                    let target = PathBuf::from(std::ffi::OsString::from_wide(&buffer[..length]));
                    if target.is_dir() {
                        Some(target)
                    } else {
                        target.parent().map(|parent| parent.to_path_buf())
                    }
                }
            } else {
                None
            };
            release(link);
            result
        })();
        com_release();
        location.unwrap_or(fallback)
    }
}

fn hr_error(what: &str, hr: i32) -> String {
    format!("{what} failed (HRESULT 0x{:08x})", hr as u32)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellMenuAction {
    None,
    MoveBack,
    Reveal,
    DeleteToRecycleBin,
}
static MENU: OnceLock<Mutex<Option<MenuPtrs>>> = OnceLock::new();
unsafe impl Send for MenuPtrs {}
#[derive(Clone, Copy)]
struct MenuPtrs(*mut c_void, *mut c_void);

/// Shows the real Shell context menu. Shell commands use 1..=0x7ffc; application
/// commands occupy 0x7ffd..=0x7fff to avoid collisions.
pub fn show_item_context_menu(
    owner: HWND,
    path: &Path,
    screen_x: i32,
    screen_y: i32,
) -> Result<ShellMenuAction, String> {
    show_items_context_menu(owner, &[path.to_path_buf()], screen_x, screen_y)
}

pub fn show_items_context_menu(
    owner: HWND,
    paths: &[PathBuf],
    screen_x: i32,
    screen_y: i32,
) -> Result<ShellMenuAction, String> {
    if paths.is_empty() {
        return Ok(ShellMenuAction::None);
    }
    unsafe {
        let mut folder: *mut c_void = null_mut();
        let mut pidls = Vec::with_capacity(paths.len());
        let mut children = Vec::with_capacity(paths.len());
        for path in paths {
            let name = wide(path);
            let mut pidl = null_mut();
            let mut attrs = 0;
            let hr = SHParseDisplayName(name.as_ptr(), null_mut(), &mut pidl, 0, &mut attrs);
            if hr < 0 || pidl.is_null() {
                for old in pidls {
                    CoTaskMemFree(old);
                }
                if !folder.is_null() {
                    release(folder);
                }
                return Err(hr_error("SHParseDisplayName", hr));
            }
            let mut parent = null_mut();
            let mut child = null_mut();
            let hr = SHBindToParent(pidl, &IID_ISHELLFOLDER, &mut parent, &mut child);
            if hr < 0 || parent.is_null() || child.is_null() {
                CoTaskMemFree(pidl);
                for old in pidls {
                    CoTaskMemFree(old);
                }
                if !parent.is_null() {
                    release(parent);
                }
                if !folder.is_null() {
                    release(folder);
                }
                return Err(hr_error("SHBindToParent", hr));
            }
            if folder.is_null() {
                folder = parent;
            } else {
                release(parent);
            }
            pidls.push(pidl);
            children.push(child);
        }

        let mut menu = null_mut();
        let mut popup = null_mut();
        let mut menu2 = null_mut();
        let mut menu3 = null_mut();
        let result = (|| {
            let slot = *(folder as *mut *mut ShellFolderVtbl);
            let hr = ((*slot).get_ui)(
                folder,
                owner,
                children.len() as u32,
                children.as_ptr(),
                &IID_ICONTEXTMENU,
                null_mut(),
                &mut menu,
            );
            if hr < 0 || menu.is_null() {
                return Err(hr_error("IShellFolder::GetUIObjectOf", hr));
            }
            let cv = *(menu as *mut *mut ContextMenuVtbl);
            popup = CreatePopupMenu();
            if popup.is_null() {
                return Err("CreatePopupMenu failed".into());
            }
            // Request the real Shell menu with rename and extended verbs. The
            // Win11 Explorer top command strip is Explorer-hosted; this shows
            // the actual legacy/extended menu for the selected filesystem items.
            let hr = ((*cv).query)(
                menu,
                popup,
                0,
                1,
                0x7ffc,
                CMF_EXPLORE | CMF_CANRENAME | CMF_EXTENDEDVERBS,
            );
            if hr < 0 {
                return Err(hr_error("IContextMenu::QueryContextMenu", hr));
            }
            let sep = wide("");
            AppendMenuW(popup, MF_SEPARATOR, 0, sep.as_ptr());
            let delete_text = wide("删除到回收站");
            let move_text = wide("移回桌面");
            let reveal_text = wide("在资源管理器中显示");
            AppendMenuW(popup, MF_STRING, 0x7ffd, delete_text.as_ptr());
            AppendMenuW(popup, MF_STRING, 0x7ffe, move_text.as_ptr());
            AppendMenuW(popup, MF_STRING, 0x7fff, reveal_text.as_ptr());
            menu2 = qi(menu, &IID_ICONTEXTMENU2).unwrap_or(null_mut());
            menu3 = qi(menu, &IID_ICONTEXTMENU3).unwrap_or(null_mut());
            let root = GetAncestor(owner, 2);
            if !root.is_null() {
                SetForegroundWindow(root);
            }
            let lock = MENU.get_or_init(|| Mutex::new(None));
            *lock.lock().unwrap() = Some(MenuPtrs(menu2, menu3));
            let id = TrackPopupMenuEx(
                popup,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                screen_x,
                screen_y,
                owner,
                null(),
            );
            PostMessageW(owner, WM_NULL, 0, 0);
            *lock.lock().unwrap() = None;
            let mut action = ShellMenuAction::None;
            if id == 0x7ffd {
                action = ShellMenuAction::DeleteToRecycleBin;
            } else if id == 0x7ffe {
                action = ShellMenuAction::MoveBack;
            } else if id == 0x7fff {
                action = ShellMenuAction::Reveal;
            } else if id != 0 {
                let info = CminvokeCommandInfo {
                    cb_size: size_of::<CminvokeCommandInfo>() as u32,
                    f_mask: 0,
                    hwnd: owner,
                    lp_verb: (id - 1) as usize as *const c_void,
                    lp_parameters: null(),
                    lp_directory: null(),
                    n_show: 1,
                    dw_hot_key: 0,
                    h_icon: null_mut(),
                };
                let invoke = ((*cv).invoke)(menu, &info);
                if invoke < 0 {
                    return Err(hr_error("IContextMenu::InvokeCommand", invoke));
                }
            }
            Ok(action)
        })();
        *MENU.get_or_init(|| Mutex::new(None)).lock().unwrap() = None;
        if !menu3.is_null() {
            release(menu3);
        }
        if !menu2.is_null() {
            release(menu2);
        }
        if !popup.is_null() {
            DestroyMenu(popup);
        }
        if !menu.is_null() {
            release(menu);
        }
        if !folder.is_null() {
            release(folder);
        }
        for pidl in pidls {
            CoTaskMemFree(pidl);
        }
        result
    }
}

/// Forward only the four menu messages accepted by IContextMenu2/3.
pub fn handle_menu_message(msg: u32, wparam: usize, lparam: isize) -> Option<isize> {
    if !matches!(
        msg,
        WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR
    ) {
        return None;
    }
    unsafe {
        let pair = (*MENU.get()?.lock().ok()?)?;
        if !pair.1.is_null() {
            let v = *(pair.1 as *mut *mut ContextMenu3Vtbl);
            let mut r = 0;
            if ((*v).handle2)(pair.1, msg, wparam, lparam, &mut r) >= 0 {
                return Some(r);
            }
        }
        if !pair.0.is_null() {
            let v = *(pair.0 as *mut *mut ContextMenu2Vtbl);
            if ((*v).handle)(pair.0, msg, wparam, lparam) >= 0 {
                return Some(0);
            }
        }
        None
    }
}

#[repr(C)]
struct DropTargetVtbl {
    u: UnknownVtbl,
    drag_enter: unsafe extern "system" fn(*mut c_void, *mut c_void, u32, PointL, *mut u32) -> i32,
    drag_over: unsafe extern "system" fn(*mut c_void, u32, PointL, *mut u32) -> i32,
    drag_leave: unsafe extern "system" fn(*mut c_void) -> i32,
    drop: unsafe extern "system" fn(*mut c_void, *mut c_void, u32, PointL, *mut u32) -> i32,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct PointL {
    x: i32,
    y: i32,
}
#[repr(C)]
struct DropTarget {
    vtbl: *const DropTargetVtbl,
    refs: AtomicU32,
    allowed_effects: AtomicU32,
    callback: unsafe fn(HWND, Vec<PathBuf>, bool, i32, i32),
    hwnd: HWND,
}
static TARGETS: OnceLock<Mutex<HashMap<isize, usize>>> = OnceLock::new();
unsafe impl Send for DropTarget {}

unsafe extern "system" fn dt_qi(this: *mut c_void, iid: *const Guid, out: *mut *mut c_void) -> i32 {
    if *iid != IID_IUNKNOWN && *iid != IID_IDROPTARGET {
        *out = null_mut();
        return E_NOINTERFACE;
    }
    *out = this;
    dt_add(this);
    S_OK
}
unsafe extern "system" fn dt_add(this: *mut c_void) -> u32 {
    let t = &*(this as *mut DropTarget);
    t.refs.fetch_add(1, Ordering::Relaxed).saturating_add(1)
}
unsafe extern "system" fn dt_release(this: *mut c_void) -> u32 {
    let t = &*(this as *mut DropTarget);
    let mut old = t.refs.load(Ordering::Acquire);
    loop {
        if old == 0 {
            return 0;
        }
        match t
            .refs
            .compare_exchange_weak(old, old - 1, Ordering::AcqRel, Ordering::Acquire)
        {
            Ok(_) => {
                if old == 1 {
                    drop(Box::from_raw(this as *mut DropTarget));
                    return 0;
                }
                return old - 1;
            }
            Err(actual) => old = actual,
        }
    }
}
unsafe extern "system" fn dt_enter(
    this: *mut c_void,
    _: *mut c_void,
    key: u32,
    _: PointL,
    effect: *mut u32,
) -> i32 {
    if effect.is_null() {
        return E_FAIL;
    }
    let target = &*(this as *mut DropTarget);
    let allowed = *effect;
    target.allowed_effects.store(allowed, Ordering::Release);
    *effect = choose_drop_effect(allowed, key);
    S_OK
}
unsafe extern "system" fn dt_over(this: *mut c_void, key: u32, _: PointL, effect: *mut u32) -> i32 {
    if effect.is_null() {
        return E_FAIL;
    }
    let target = &*(this as *mut DropTarget);
    let allowed = target.allowed_effects.load(Ordering::Acquire);
    *effect = choose_drop_effect(allowed, key);
    S_OK
}
unsafe extern "system" fn dt_leave(this: *mut c_void) -> i32 {
    let target = &*(this as *mut DropTarget);
    target.allowed_effects.store(0, Ordering::Release);
    S_OK
}
unsafe extern "system" fn dt_drop(
    this: *mut c_void,
    data: *mut c_void,
    key: u32,
    pt: PointL,
    effect: *mut u32,
) -> i32 {
    if effect.is_null() {
        return E_FAIL;
    }
    let t = &*(this as *mut DropTarget);
    let allowed = t.allowed_effects.swap(0, Ordering::AcqRel);
    let chosen = choose_drop_effect(allowed, key);
    if chosen == 0 {
        *effect = 0;
        return S_OK;
    }
    let paths = read_hdrop(data);
    if paths.is_empty() {
        *effect = 0;
        return S_OK;
    }
    let copy = chosen == DROPEFFECT_COPY;
    *effect = chosen;
    (t.callback)(t.hwnd, paths, copy, pt.x, pt.y);
    S_OK
}
fn choose_drop_effect(allowed: u32, key: u32) -> u32 {
    if key & MK_CONTROL != 0 {
        if allowed & DROPEFFECT_COPY != 0 {
            DROPEFFECT_COPY
        } else {
            0
        }
    } else if allowed & DROPEFFECT_MOVE != 0 {
        DROPEFFECT_MOVE
    } else if allowed & DROPEFFECT_COPY != 0 {
        DROPEFFECT_COPY
    } else {
        0
    }
}
static DT_VTBL: DropTargetVtbl = DropTargetVtbl {
    u: UnknownVtbl {
        qi: dt_qi,
        add_ref: dt_add,
        release: dt_release,
    },
    drag_enter: dt_enter,
    drag_over: dt_over,
    drag_leave: dt_leave,
    drop: dt_drop,
};

fn read_hdrop(data: *mut c_void) -> Vec<PathBuf> {
    unsafe {
        if data.is_null() {
            return vec![];
        }
        let v = *(data as *mut *mut *mut c_void);
        let fe = FormatEtc {
            cf_format: CF_HDROP,
            ptd: null_mut(),
            aspect: DVASPECT_CONTENT,
            lindex: -1,
            tymed: TYMED_HGLOBAL,
        };
        let mut m = StgMedium {
            tymed: 0,
            u: MediumUnion { ptr: null_mut() },
            p_unk_for_release: null_mut(),
        };
        let get = *(v.add(3));
        let f: unsafe extern "system" fn(*mut c_void, *const FormatEtc, *mut StgMedium) -> i32 =
            std::mem::transmute(get);
        let hr = f(data, &fe, &mut m);
        if hr < 0 {
            return vec![];
        }
        if m.tymed != TYMED_HGLOBAL {
            ReleaseStgMedium(&mut m);
            return vec![];
        }
        let out = read_hdrop_handle(m.u.h_global);
        ReleaseStgMedium(&mut m);
        out
    }
}

unsafe fn read_hdrop_handle(handle: *mut c_void) -> Vec<PathBuf> {
    if handle.is_null() {
        return vec![];
    }
    let count = DragQueryFileW(handle, u32::MAX, null_mut(), 0);
    let mut out = Vec::with_capacity(count as usize);
    for i in 0..count {
        let n = DragQueryFileW(handle, i, null_mut(), 0);
        let mut buffer = vec![0u16; n as usize + 1];
        DragQueryFileW(handle, i, buffer.as_mut_ptr(), buffer.len() as u32);
        out.push(PathBuf::from(String::from_utf16_lossy(
            &buffer[..n as usize],
        )));
    }
    out
}

/// Reads ordinary files copied or cut in Explorer or another compatible Shell view.
pub fn read_file_clipboard() -> Result<Option<(Vec<PathBuf>, bool)>, String> {
    unsafe {
        if OpenClipboard(null_mut()) == 0 {
            return Err("OpenClipboard failed".into());
        }
        let handle = GetClipboardData(CF_HDROP as u32);
        if handle.is_null() {
            CloseClipboard();
            return Ok(None);
        }
        let paths = read_hdrop_handle(handle);
        let effect_name = wide("Preferred DropEffect");
        let effect_format = RegisterClipboardFormatW(effect_name.as_ptr());
        let effect_handle = GetClipboardData(effect_format as u32);
        let copy = if effect_handle.is_null() {
            true
        } else {
            let value = GlobalLock(effect_handle) as *const u32;
            if value.is_null() {
                true
            } else {
                let effect = *value;
                GlobalUnlock(effect_handle);
                effect & DROPEFFECT_MOVE == 0
            }
        };
        CloseClipboard();
        if paths.is_empty() {
            Ok(None)
        } else {
            Ok(Some((paths, copy)))
        }
    }
}

/// Places a list of filesystem paths on the standard Windows file clipboard.
pub fn write_file_clipboard(paths: &[PathBuf], copy: bool) -> Result<(), String> {
    if paths.is_empty() {
        return Err("no file paths to copy".into());
    }
    unsafe {
        let drop_handle =
            make_hdrop(paths).ok_or_else(|| "GlobalAlloc for CF_HDROP failed".to_owned())?;
        let effect_handle = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, size_of::<u32>());
        if effect_handle.is_null() {
            GlobalFree(drop_handle);
            return Err("GlobalAlloc for Preferred DropEffect failed".into());
        }
        let effect_ptr = GlobalLock(effect_handle) as *mut u32;
        if effect_ptr.is_null() {
            GlobalFree(drop_handle);
            GlobalFree(effect_handle);
            return Err("GlobalLock for Preferred DropEffect failed".into());
        }
        *effect_ptr = if copy {
            DROPEFFECT_COPY
        } else {
            DROPEFFECT_MOVE
        };
        GlobalUnlock(effect_handle);

        if OpenClipboard(null_mut()) == 0 {
            GlobalFree(drop_handle);
            GlobalFree(effect_handle);
            return Err("OpenClipboard failed".into());
        }
        if EmptyClipboard() == 0 {
            CloseClipboard();
            GlobalFree(drop_handle);
            GlobalFree(effect_handle);
            return Err("EmptyClipboard failed".into());
        }
        let effect_name = wide("Preferred DropEffect");
        let effect_format = RegisterClipboardFormatW(effect_name.as_ptr());
        if SetClipboardData(effect_format as u32, effect_handle).is_null() {
            CloseClipboard();
            GlobalFree(drop_handle);
            GlobalFree(effect_handle);
            return Err("SetClipboardData for Preferred DropEffect failed".into());
        }
        if SetClipboardData(CF_HDROP as u32, drop_handle).is_null() {
            EmptyClipboard();
            CloseClipboard();
            GlobalFree(drop_handle);
            return Err("SetClipboardData for CF_HDROP failed".into());
        }
        CloseClipboard();
        Ok(())
    }
}

pub type DropCallback = unsafe fn(HWND, Vec<PathBuf>, bool, i32, i32);

pub fn register_drop_target(hwnd: HWND, callback: DropCallback) -> Result<(), String> {
    unsafe {
        if TARGETS
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .unwrap()
            .contains_key(&(hwnd as isize))
        {
            return Ok(());
        }
        com_acquire()?;
        let t = Box::into_raw(Box::new(DropTarget {
            vtbl: &DT_VTBL,
            refs: AtomicU32::new(1),
            allowed_effects: AtomicU32::new(0),
            callback,
            hwnd,
        }));
        let hr = RegisterDragDrop(hwnd, t as *mut c_void);
        if hr < 0 {
            dt_release(t as *mut c_void);
            com_release();
            return Err(hr_error("RegisterDragDrop", hr));
        }
        TARGETS
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .unwrap()
            .insert(hwnd as isize, t as usize);
        Ok(())
    }
}
pub fn unregister_drop_target(hwnd: HWND) {
    unsafe {
        let target = TARGETS
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .unwrap()
            .remove(&(hwnd as isize));
        if let Some(target) = target {
            let _ = RevokeDragDrop(hwnd);
            dt_release(target as *mut c_void);
            com_release();
        }
    }
}

#[repr(C)]
struct DropSourceVtbl {
    u: UnknownVtbl,
    query_continue: unsafe extern "system" fn(*mut c_void, i32, u32) -> i32,
    give_feedback: unsafe extern "system" fn(*mut c_void, u32) -> i32,
}
#[repr(C)]
struct DropSource {
    vtbl: *const DropSourceVtbl,
    refs: AtomicU32,
}
unsafe extern "system" fn ds_qi(this: *mut c_void, iid: *const Guid, out: *mut *mut c_void) -> i32 {
    if iid.is_null() || out.is_null() {
        return E_NOINTERFACE;
    }
    if *iid != IID_IUNKNOWN && *iid != IID_IDROPSOURCE {
        *out = null_mut();
        return E_NOINTERFACE;
    }
    *out = this;
    ds_add(this);
    S_OK
}
unsafe extern "system" fn ds_add(this: *mut c_void) -> u32 {
    let x = &*(this as *mut DropSource);
    x.refs.fetch_add(1, Ordering::Relaxed).saturating_add(1)
}
unsafe extern "system" fn ds_release(this: *mut c_void) -> u32 {
    let x = &*(this as *mut DropSource);
    let n = x.refs.load(Ordering::Acquire);
    if n == 0 {
        return 0;
    }
    let n = x.refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if n == 0 {
        drop(Box::from_raw(this as *mut DropSource));
    }
    n
}
unsafe extern "system" fn ds_qc(_: *mut c_void, esc: i32, key: u32) -> i32 {
    if esc != 0 {
        return DRAGDROP_S_CANCEL;
    }
    if key & 1 == 0 {
        return DRAGDROP_S_DROP;
    }
    S_OK
}
unsafe extern "system" fn ds_gf(_: *mut c_void, e: u32) -> i32 {
    if e & (DROPEFFECT_COPY | DROPEFFECT_MOVE) != 0 {
        S_OK
    } else {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}
static DS_VTBL: DropSourceVtbl = DropSourceVtbl {
    u: UnknownVtbl {
        qi: ds_qi,
        add_ref: ds_add,
        release: ds_release,
    },
    query_continue: ds_qc,
    give_feedback: ds_gf,
};

#[repr(C)]
struct DataObjectVtbl {
    u: UnknownVtbl,
    get_data: unsafe extern "system" fn(*mut c_void, *const FormatEtc, *mut StgMedium) -> i32,
    get_data_here: unsafe extern "system" fn(*mut c_void, *const FormatEtc, *mut StgMedium) -> i32,
    query_get: unsafe extern "system" fn(*mut c_void, *const FormatEtc) -> i32,
    canonical: unsafe extern "system" fn(*mut c_void, *const FormatEtc, *mut FormatEtc) -> i32,
    set_data: unsafe extern "system" fn(*mut c_void, *mut FormatEtc, *mut StgMedium, i32) -> i32,
    enum_format: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32,
    advise:
        unsafe extern "system" fn(*mut c_void, *const FormatEtc, u32, *mut c_void, *mut u32) -> i32,
    unadvise: unsafe extern "system" fn(*mut c_void, u32) -> i32,
    enum_advise: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32,
}
#[repr(C)]
struct DataObject {
    vtbl: *const DataObjectVtbl,
    refs: AtomicU32,
    paths: Vec<PathBuf>,
    preferred: u16,
    preferred_effect: u32,
}
unsafe extern "system" fn do_qi(this: *mut c_void, iid: *const Guid, out: *mut *mut c_void) -> i32 {
    if *iid != IID_IUNKNOWN && *iid != IID_IDATAOBJECT {
        *out = null_mut();
        return E_NOINTERFACE;
    }
    *out = this;
    do_add(this);
    S_OK
}
unsafe extern "system" fn do_add(this: *mut c_void) -> u32 {
    let x = &*(this as *mut DataObject);
    x.refs.fetch_add(1, Ordering::Relaxed).saturating_add(1)
}
unsafe extern "system" fn do_release(this: *mut c_void) -> u32 {
    let x = &*(this as *mut DataObject);
    let n = x.refs.load(Ordering::Acquire);
    if n == 0 {
        return 0;
    }
    let n = x.refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if n == 0 {
        drop(Box::from_raw(this as *mut DataObject));
    }
    n
}
unsafe extern "system" fn do_get(
    this: *mut c_void,
    fe: *const FormatEtc,
    m: *mut StgMedium,
) -> i32 {
    let x = &*(this as *mut DataObject);
    if fe.is_null() || m.is_null() || (*fe).tymed & TYMED_HGLOBAL == 0 {
        return DV_E_FORMATETC;
    }
    if (*fe).cf_format == CF_HDROP {
        if let Some(h) = make_hdrop(&x.paths) {
            (*m).tymed = TYMED_HGLOBAL;
            (*m).u.h_global = h;
            (*m).p_unk_for_release = null_mut();
            return S_OK;
        }
    }
    if (*fe).cf_format == x.preferred {
        let h = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, 4);
        if h.is_null() {
            return E_FAIL;
        }
        let p = GlobalLock(h) as *mut u32;
        if p.is_null() {
            GlobalFree(h);
            return E_FAIL;
        }
        *p = x.preferred_effect;
        GlobalUnlock(h);
        (*m).tymed = TYMED_HGLOBAL;
        (*m).u.h_global = h;
        (*m).p_unk_for_release = null_mut();
        return S_OK;
    }
    -2147221404
}
unsafe extern "system" fn do_get_here(
    _: *mut c_void,
    _: *const FormatEtc,
    _: *mut StgMedium,
) -> i32 {
    E_NOTIMPL
}
unsafe extern "system" fn do_query_get(this: *mut c_void, fe: *const FormatEtc) -> i32 {
    if fe.is_null() {
        return DV_E_FORMATETC;
    }
    let x = &*(this as *mut DataObject);
    if (*fe).tymed & TYMED_HGLOBAL == 0 {
        return DV_E_FORMATETC;
    }
    if (*fe).cf_format == CF_HDROP || (*fe).cf_format == x.preferred {
        S_OK
    } else {
        DV_E_FORMATETC
    }
}
unsafe extern "system" fn do_canonical(
    _: *mut c_void,
    _: *const FormatEtc,
    _: *mut FormatEtc,
) -> i32 {
    E_NOTIMPL
}
unsafe extern "system" fn do_set_data(
    _: *mut c_void,
    _: *mut FormatEtc,
    _: *mut StgMedium,
    _: i32,
) -> i32 {
    E_NOTIMPL
}
unsafe extern "system" fn do_enum_format(_: *mut c_void, _: u32, _: *mut *mut c_void) -> i32 {
    E_NOTIMPL
}
unsafe extern "system" fn do_advise(
    _: *mut c_void,
    _: *const FormatEtc,
    _: u32,
    _: *mut c_void,
    _: *mut u32,
) -> i32 {
    E_NOTIMPL
}
unsafe extern "system" fn do_unadvise(_: *mut c_void, _: u32) -> i32 {
    E_NOTIMPL
}
unsafe extern "system" fn do_enum_advise(_: *mut c_void, _: *mut *mut c_void) -> i32 {
    E_NOTIMPL
}
static DO_VTBL: DataObjectVtbl = DataObjectVtbl {
    u: UnknownVtbl {
        qi: do_qi,
        add_ref: do_add,
        release: do_release,
    },
    get_data: do_get,
    get_data_here: do_get_here,
    query_get: do_query_get,
    canonical: do_canonical,
    set_data: do_set_data,
    enum_format: do_enum_format,
    advise: do_advise,
    unadvise: do_unadvise,
    enum_advise: do_enum_advise,
};
fn make_hdrop(paths: &[PathBuf]) -> Option<*mut c_void> {
    unsafe {
        let mut bytes = vec![0u16; (size_of::<DropFiles>() / 2) + 1];
        bytes[0] = (size_of::<DropFiles>()) as u16;
        for p in paths {
            let w = wide(p);
            bytes.extend_from_slice(&w[..w.len() - 1]);
            bytes.push(0);
        }
        bytes.push(0);
        let h = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes.len() * 2);
        if h.is_null() {
            return None;
        }
        let q = GlobalLock(h) as *mut u8;
        if q.is_null() {
            GlobalFree(h);
            return None;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr() as *const u8, q, bytes.len() * 2);
        let d = q as *mut DropFiles;
        (*d).p_files = size_of::<DropFiles>() as u32;
        (*d).f_wide = 1;
        GlobalUnlock(h);
        Some(h)
    }
}

pub fn start_drag_files(hwnd: HWND, paths: &[PathBuf]) -> Result<u32, String> {
    if paths.is_empty() {
        return Ok(0);
    }
    unsafe {
        com_acquire()?;
        let name = wide("Preferred DropEffect");
        let preferred = RegisterClipboardFormatW(name.as_ptr());
        let data = Box::into_raw(Box::new(DataObject {
            vtbl: &DO_VTBL,
            refs: AtomicU32::new(1),
            paths: paths.to_vec(),
            preferred,
            preferred_effect: DROPEFFECT_MOVE,
        }));
        let source = Box::into_raw(Box::new(DropSource {
            vtbl: &DS_VTBL,
            refs: AtomicU32::new(1),
        }));
        let mut effect = 0;
        let hr = DoDragDrop(
            data as *mut c_void,
            source as *mut c_void,
            DROPEFFECT_COPY | DROPEFFECT_MOVE,
            &mut effect,
        );
        do_release(data as *mut c_void);
        ds_release(source as *mut c_void);
        com_release();
        if hr < 0 {
            return Err(hr_error("DoDragDrop", hr));
        }
        let _ = hwnd;
        Ok(effect)
    }
}

/// Single-path recycle-bin delete wrapper (kept as the public convenience API;
/// the review dialogs call [`delete_items_to_recycle_bin`] directly).
#[allow(dead_code)]
pub fn delete_to_recycle_bin(path: &Path) -> io::Result<()> {
    delete_items_to_recycle_bin(&[path.to_path_buf()])
}

pub fn delete_items_to_recycle_bin(paths: &[PathBuf]) -> io::Result<()> {
    if paths.is_empty() {
        return Ok(());
    }
    unsafe {
        let mut from = Vec::new();
        for path in paths {
            from.extend(wide(path).into_iter().take_while(|unit| *unit != 0));
            from.push(0);
        }
        from.push(0);
        let mut op = ShFileOp {
            hwnd: null_mut(),
            w_func: FO_DELETE,
            p_from: from.as_ptr(),
            p_to: null(),
            flags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI) as u16,
            aborted: 0,
            mappings: null_mut(),
            title: null(),
        };
        let r = SHFileOperationW(&mut op);
        if r != 0 || op.aborted != 0 {
            Err(io::Error::from_raw_os_error(if r != 0 { r } else { 1 }))
        } else {
            Ok(())
        }
    }
}
pub fn reveal_in_explorer(path: &Path) -> Result<(), String> {
    unsafe {
        let p = wide(path);
        let mut pidl = null_mut();
        let mut attrs = 0;
        let hr = SHParseDisplayName(p.as_ptr(), null_mut(), &mut pidl, 0, &mut attrs);
        if hr < 0 || pidl.is_null() {
            return Err(hr_error("SHParseDisplayName", hr));
        }
        let mut parent = null_mut();
        let mut child = null_mut();
        let bind = SHBindToParent(pidl, &IID_ISHELLFOLDER, &mut parent, &mut child);
        if bind < 0 || parent.is_null() || child.is_null() {
            CoTaskMemFree(pidl);
            return Err(hr_error("SHBindToParent", bind));
        }
        let children = [child];
        let r = SHOpenFolderAndSelectItems(parent, 1, children.as_ptr(), 0);
        release(parent);
        CoTaskMemFree(pidl);
        if r < 0 {
            Err(hr_error("SHOpenFolderAndSelectItems", r))
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chooses_only_effects_allowed_by_the_drag_source() {
        assert_eq!(choose_drop_effect(DROPEFFECT_COPY, 0), DROPEFFECT_COPY);
        assert_eq!(choose_drop_effect(DROPEFFECT_MOVE, 0), DROPEFFECT_MOVE);
        assert_eq!(
            choose_drop_effect(DROPEFFECT_COPY, MK_CONTROL),
            DROPEFFECT_COPY
        );
        assert_eq!(choose_drop_effect(DROPEFFECT_MOVE, MK_CONTROL), 0);
        assert_eq!(
            choose_drop_effect(DROPEFFECT_COPY | DROPEFFECT_MOVE, 0),
            DROPEFFECT_MOVE
        );
        assert_eq!(
            choose_drop_effect(DROPEFFECT_COPY | DROPEFFECT_MOVE, MK_CONTROL),
            DROPEFFECT_COPY
        );
        assert_eq!(choose_drop_effect(0, 0), 0);
    }
}
