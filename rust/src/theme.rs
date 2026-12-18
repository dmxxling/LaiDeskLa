#![cfg(windows)]

//! Runtime colour palette for the dark/light/system theme setting (v2.9.3).
//!
//! The app had a single hard-coded dark palette through v2.9.2. Every UI
//! paint path now reads its colours from [`palette`], which returns one of two
//! `'static` palettes selected by an atomic flag. The flag is updated on the
//! UI thread when the settings combo changes (or when Windows broadcasts a
//! personalisation change in "follow system" mode), so the top bar, desktop
//! boxes, settings window and popup menus switch together without restarting.

use std::sync::atomic::{AtomicBool, Ordering};

pub const FONT_FACE: &str = "Segoe UI";
pub const FONT_SYMBOL_FACE: &str = "Segoe UI Symbol";
pub const FONT_NORMAL: i32 = 400;
pub const FONT_SEMIBOLD: i32 = 600;
pub const FONT_BOLD: i32 = 700;

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub dark: bool,
    pub bar_bg: u32,
    pub bar_border: u32,
    pub button_active: u32,
    pub button_idle: u32,
    pub text_main: u32,
    pub text_muted: u32,
    pub accent: u32,
    pub field_bg: u32,
    pub field_border: u32,
    pub nav_bg: u32,
    pub menu_bg: u32,
    pub menu_border: u32,
    pub menu_hover: u32,
    pub menu_text: u32,
    pub menu_muted: u32,
    pub menu_separator: u32,
    /// `None` keeps the long-standing dark behaviour of filling desktop boxes
    /// with the system `COLOR_DESKTOP`; `Some` paints a light panel surface.
    pub box_bg: Option<u32>,
    pub box_selection: u32,
    pub box_drop: u32,
    pub box_label: u32,
}

/// The original v2.9.2 palette, unchanged so the default `dark` mode looks
/// exactly as accepted before.
pub const DARK: Palette = Palette {
    dark: true,
    bar_bg: 0x0021_241e,
    bar_border: 0x003f_453a,
    button_active: 0x0044_4f35,
    button_idle: 0x002f_332b,
    text_main: 0x00ed_e9e8,
    text_muted: 0x00a0_a89a,
    accent: 0x00a3_d063,
    field_bg: 0x0023_2a26,
    field_border: 0x0039_423c,
    nav_bg: 0x0027_2f2a,
    menu_bg: 0x0029_2e26,
    menu_border: 0x003f_453a,
    menu_hover: 0x0044_4f35,
    menu_text: 0x00ed_e9e8,
    menu_muted: 0x00a0_a89a,
    menu_separator: 0x003f_453a,
    box_bg: None,
    box_selection: 0x0050_6c5e,
    box_drop: 0x003f_735f,
    box_label: 0x00ff_ffff,
};

/// Light counterpart using the same green accent family, with a darker accent
/// so coloured text and checks keep contrast on light surfaces.
pub const LIGHT: Palette = Palette {
    dark: false,
    bar_bg: 0x00f2_f5f2,
    bar_border: 0x00c8_d0c5,
    button_active: 0x00db_e9cf,
    button_idle: 0x00e8_ede6,
    text_main: 0x001c_2118,
    text_muted: 0x0060_6a5a,
    accent: 0x0050_7a17,
    field_bg: 0x00ff_ffff,
    field_border: 0x00c0_c8bc,
    nav_bg: 0x00e9_eee8,
    menu_bg: 0x00ff_ffff,
    menu_border: 0x00bc_c5b8,
    menu_hover: 0x00e3_eed9,
    menu_text: 0x001c_2118,
    menu_muted: 0x0060_6a5a,
    menu_separator: 0x00d7_ddd5,
    box_bg: Some(0x00ee_f2ee),
    box_selection: 0x00d9_e7cf,
    box_drop: 0x00c8_e0b6,
    box_label: 0x001c_2118,
};

static DARK_ACTIVE: AtomicBool = AtomicBool::new(true);

pub fn is_dark() -> bool {
    DARK_ACTIVE.load(Ordering::Relaxed)
}

pub fn palette() -> &'static Palette {
    if is_dark() {
        &DARK
    } else {
        &LIGHT
    }
}

pub fn set_dark(dark: bool) {
    DARK_ACTIVE.store(dark, Ordering::Relaxed);
}

/// Best-effort process-wide dark/light mode for system-drawn pieces (the Shell
/// item context menu, combo drop-down arrow and scroll bars) through the
/// undocumented uxtheme ordinals documented by the win32-darkmode research:
/// 135 `SetPreferredAppMode` (2 = ForceDark, 3 = ForceLight) and
/// 136 `FlushMenuThemes`. Missing exports on older Windows are ignored.
pub unsafe fn apply_preferred_app_mode(dark: bool) {
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    let name: Vec<u16> = "uxtheme.dll".encode_utf16().chain(Some(0)).collect();
    let module = LoadLibraryW(name.as_ptr());
    if module.is_null() {
        return;
    }
    let ordinal_135 = 135usize as *const u8;
    if let Some(address) = GetProcAddress(module, ordinal_135) {
        let set_preferred_app_mode: unsafe extern "system" fn(i32) -> i32 =
            std::mem::transmute(address);
        let _ = set_preferred_app_mode(if dark { 2 } else { 3 });
    }
    let ordinal_136 = 136usize as *const u8;
    if let Some(address) = GetProcAddress(module, ordinal_136) {
        let flush_menu_themes: unsafe extern "system" fn() = std::mem::transmute(address);
        flush_menu_themes();
    }
}
