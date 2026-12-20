//! Platform-neutral diagnostics for native Shell zones (v2.10.0).
//!
//! Deliberately free of `windows-sys` so host unit tests exercise the same
//! logic the Windows host runs at runtime: window style planning,
//! `GetLastError()` decoding and the post-`ready` item-count recheck schedule
//! (the shell view enumerates asynchronously, so the first `ItemCount` after
//! `CreateViewWindow`/`UIActivate` can legitimately be 0).

// Win32 window style bits (winuser.h), mirrored as plain u32 so tests run on
// every platform without the windows-sys crate.
pub const WS_CHILD: u32 = 0x4000_0000;
pub const WS_POPUP: u32 = 0x8000_0000;
pub const WS_CLIPSIBLINGS: u32 = 0x0400_0000;
pub const WS_CLIPCHILDREN: u32 = 0x0200_0000;
pub const WS_VISIBLE: u32 = 0x1000_0000;
pub const WS_VSCROLL: u32 = 0x0020_0000;
pub const WS_HSCROLL: u32 = 0x0010_0000;
pub const WS_EX_LAYERED: u32 = 0x0008_0000;
pub const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
pub const WS_EX_CONTROLPARENT: u32 = 0x0001_0000;
pub const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
pub const WS_EX_CLIENTEDGE: u32 = 0x0000_0200;
pub const WS_EX_STATICEDGE: u32 = 0x0002_0000;
/// `WS_EX_WINDOWEDGE` (winuser.h = 0x0000_0100) — a classic 3D outer edge that
/// Windows draws light unless it is stripped from a dark `#32768` menu window.
pub const WS_EX_WINDOWEDGE: u32 = 0x0000_0100;

// `FOLDERFLAGS` bits (shobjidl_core.h) mirrored for host unit tests.
pub const FWF_AUTOARRANGE_U32: u32 = 0x0000_0001;
pub const FWF_SNAPTOGRID_U32: u32 = 0x0000_0004;
/// Windows Vista+: do not display a column header in the view in any view mode.
pub const FWF_NOCOLUMNHEADER_U32: u32 = 0x0080_0000;
/// Windows Vista+: only show the column header in details view mode
/// (`shobjidl_core.h` spells it `FWF_NOHEADERINALLVIEWS`).
pub const FWF_NOHEADERINALLVIEW_U32: u32 = 0x0100_0000;

// `SVUIA_STATUS` values used by `IShellView::UIActivate`.
pub const SVUIA_DEACTIVATE_U32: u32 = 0;
pub const SVUIA_ACTIVATE_NOFOCUS_U32: u32 = 1;
pub const SVUIA_ACTIVATE_FOCUS_U32: u32 = 2;

// `FOLDERVIEWMODE` value used for the icon view.
pub const FVM_ICON: i32 = 1;

pub fn has_auto_arrange(flags: u32) -> bool {
    flags & FWF_AUTOARRANGE_U32 != 0
}

pub fn has_snap_to_grid(flags: u32) -> bool {
    flags & FWF_SNAPTOGRID_U32 != 0
}

pub fn has_no_header(flags: u32) -> bool {
    flags & FWF_NOHEADERINALLVIEW_U32 != 0
}

pub fn has_no_column_header(flags: u32) -> bool {
    flags & FWF_NOCOLUMNHEADER_U32 != 0
}

/// `FOLDERFLAGS` after clearing `FWF_AUTOARRANGE`, keeping every other bit.
pub fn strip_auto_arrange(flags: u32) -> u32 {
    flags & !FWF_AUTOARRANGE_U32
}

/// `FOLDERFLAGS` written to the view: snap-to-grid on, auto-arrange off (an
/// auto-arranged view silently ignores `SelectAndPositionItems`, so saved
/// icon positions could never be restored), and the column header suppressed
/// in every view mode. Both no-header bits are set: `FWF_NOCOLUMNHEADER`
/// forbids the header in any view mode, `FWF_NOHEADERINALLVIEWS` limits it to
/// details view (we never use details view).
pub fn zone_folder_flags() -> u32 {
    FWF_SNAPTOGRID_U32 | FWF_NOHEADERINALLVIEW_U32 | FWF_NOCOLUMNHEADER_U32
}

/// `(mask, value)` for `IFolderView2::SetCurrentFolderFlags` so the view keeps
/// the no-header bits set and `FWF_AUTOARRANGE` clear without disturbing any
/// other folder flag.
pub fn folder_flags_enforcement() -> (u32, u32) {
    (
        FWF_AUTOARRANGE_U32 | FWF_NOHEADERINALLVIEW_U32 | FWF_NOCOLUMNHEADER_U32,
        FWF_NOHEADERINALLVIEW_U32 | FWF_NOCOLUMNHEADER_U32,
    )
}

/// `FOLDERFLAGS` after the enforcement mask/value is applied.
pub fn enforce_no_header_flags(flags: u32) -> u32 {
    let (mask, value) = folder_flags_enforcement();
    (flags & !mask) | value
}

/// True once a view's folder flags are exactly right for the zone contract
/// (no-header bits on, auto-arrange off).
pub fn folder_flags_satisfy_zone_contract(flags: u32) -> bool {
    let (mask, value) = folder_flags_enforcement();
    (flags & mask) == value
}

/// Name of a `FOLDERVIEWMODE` value for log lines.
pub fn view_mode_name(mode: i32) -> &'static str {
    match mode {
        -1 => "FVM_AUTO",
        1 => "FVM_ICON",
        2 => "FVM_SMALLICON",
        3 => "FVM_LIST",
        4 => "FVM_DETAILS",
        5 => "FVM_THUMBNAIL",
        6 => "FVM_TILE",
        7 => "FVM_THUMBSTRIP",
        8 => "FVM_CONTENT",
        _ => "FVM_UNKNOWN",
    }
}

// ---------------------------------------------------------------------------
// View chrome: hidden column headers, scroll bars and client edges (v2.10.1).
// ---------------------------------------------------------------------------

/// True when a Shell-view child window class is a column header control
/// (`SysHeader32`, or any class whose name mentions "header").
pub fn is_header_class(class_name: &str) -> bool {
    let name = class_name.trim();
    name.eq_ignore_ascii_case("SysHeader32") || name.to_ascii_lowercase().contains("header")
}

/// Classes whose window styles the zone strips of `WS_VSCROLL`/`WS_HSCROLL`
/// and border edges: the view frame, the DirectUI items view, a classic list
/// view and a standalone scroll bar control.
pub fn is_chrome_stripped_class(class_name: &str) -> bool {
    let name = class_name.trim();
    [
        "DirectUIHWND",
        "SysListView32",
        "SHELLDLL_DefView",
        "DUIViewWndClassName",
        "ScrollBar",
    ]
    .iter()
    .any(|known| name.eq_ignore_ascii_case(known))
}

/// Removes both scroll bar window styles, keeping every other bit.
pub fn strip_scroll_styles(style: u32) -> u32 {
    style & !(WS_VSCROLL | WS_HSCROLL)
}

/// Removes the sunken 3D border edge styles so no thin frame line is drawn
/// around the view inside the zone host.
pub fn strip_view_client_edge(ex_style: u32) -> u32 {
    ex_style & !(WS_EX_CLIENTEDGE | WS_EX_STATICEDGE)
}

// ---------------------------------------------------------------------------
// v2.10.6/v2.10.7: system popup-menu frame, list-view selection style and the
// blur-clearing rule.
// ---------------------------------------------------------------------------

/// `WS_BORDER` / `WS_DLGFRAME` / `WS_THICKFRAME`: the three frame styles a
/// Win11 popup menu carries and Windows paints the light 1 px outline for.
pub const WS_BORDER_U32: u32 = 0x0080_0000;
pub const WS_DLGFRAME_U32: u32 = 0x0040_0000;
pub const WS_THICKFRAME_U32: u32 = 0x0004_0000;
/// `LVS_SHOWSELALWAYS`: keeps the selection highlight painted while the list
/// view does not hold the OS keyboard focus. v2.10.6 cleared it, which made
/// the focused zone's selection highlight almost invisible on the real
/// machine (the custom focus model arms a zone without always moving the
/// window focus); v2.10.7 sets it on every zone list view again so the
/// highlight stays at the real desktop's visibility. Residual highlights in
/// unfocused zones are removed explicitly (selection state cleared on switch /
/// blur / disarm / focus-left tick), not by hiding the bit.
pub const LVS_SHOWSELALWAYS_U32: u32 = 0x0000_0008;

/// True for the system popup-menu window class (`#32768`).
pub fn is_menu_window_class(class_name: &str) -> bool {
    class_name.trim().eq_ignore_ascii_case("#32768")
}

/// v2.10.16: true when `hwnd` is a **submenu** `#32768` window: another live
/// menu window of the same thread is already tracked beside it. Main menus
/// (the first live `#32768`) return false; every nested popup returns true.
/// Used by the per-hwnd `menu-ncpaint … is_submenu=…` diagnostic and the
/// unit test locking "all submenus are hit too".
pub fn menu_window_is_submenu(hwnd: usize, live_menu_hwnds: &[usize]) -> bool {
    live_menu_hwnds.iter().any(|other| *other != hwnd)
}

/// v2.10.8: classes that use the Explorer items-view theme (`ItemsView` /
/// `DarkMode_ItemsView`) instead of the classic `Explorer` list-view theme.
///
/// v2.10.9: `SysListView32` is **not** in this list any more. Applying
/// `DarkMode_ItemsView` to the zone's legacy `SysListView32` changed its icon
/// rendering (dimmer icons than the real desktop) and its selection stayed a
/// grey block. The legacy list view goes back to `DarkMode_Explorer` /
/// `Explorer` (native icon brightness, v2.10.7 behaviour) and its selection
/// highlight is custom-drawn in `selection_draw.rs` (light-blue translucent
/// box + light-blue border like the real desktop).
pub fn is_items_view_class(class_name: &str) -> bool {
    let name = class_name.trim();
    ["SysHeader32", "DirectUIHWND", "DUIViewWndClassName"]
        .iter()
        .any(|known| name.eq_ignore_ascii_case(known))
}

/// v2.10.8: theme class name applied to one window of a zone's Shell view.
/// `variant 0` is the primary pass (dark desktop → `DarkMode_ItemsView` for the
/// items view / list view / header, `DarkMode_Explorer` elsewhere; light
/// desktop → `ItemsView` / `Explorer`); `variant 1` is the still-light retry
/// (`DarkMode_Explorer` everywhere, unchanged from v2.10.1).
///
/// v2.10.9: `SysListView32` uses `DarkMode_Explorer` / `Explorer`, restoring
/// the native icon brightness that v2.10.8's `DarkMode_ItemsView` altered.
pub fn view_theme_name(class_name: &str, dark: bool, variant: u8) -> &'static str {
    if !dark {
        return if is_items_view_class(class_name) {
            "ItemsView"
        } else {
            "Explorer"
        };
    }
    if variant != 0 {
        return "DarkMode_Explorer";
    }
    if is_items_view_class(class_name) {
        "DarkMode_ItemsView"
    } else {
        "DarkMode_Explorer"
    }
}

// ---------------------------------------------------------------------------
// v2.10.9: light-blue selection highlight (custom draw) and original-size
// drag ghost helpers.
// ---------------------------------------------------------------------------

/// v2.10.12: light-blue translucent selection fill over the `#2d7c9a` zone
/// background, matching the real Windows 11 desktop selection box. COLORREF is
/// `0x00BBGGRR` — RGBA(205, 235, 255, 0.28). Blended over `#2d7c9a`
/// (45, 125, 154) it gives about (90, 156, 182) `#5a9cb6` — clearly lighter
/// and fresher than the zone background (luma +32).
pub const SELECTION_FILL_COLOR: u32 = 0x00ff_ebcd;
/// Opacity (0–255) of the selection fill: ~28% light-blue tint over the
/// desktop-coloured background, letting the wallpaper colour show through.
pub const SELECTION_FILL_ALPHA: u8 = 71;
/// v2.10.12: light ice-blue 1 DIP (DPI-scaled) selection border —
/// RGB(195, 230, 255).
/// v2.10.14: the outer border is removed — the real-machine work order asks
/// for the rounded light-blue fill only (the tint v2.10.13 already matched the
/// desktop), so the border alpha is **0** and `selection_box_pixels` fills the
/// whole rounded rect with the translucent fill (no ring, no fallback border).
pub const SELECTION_BORDER_COLOR: u32 = 0x00ff_e6c3;
/// Opacity (0–255) of the selection border: **0** (removed in v2.10.14).
pub const SELECTION_BORDER_ALPHA: u8 = 0;
/// v2.10.14: `ILD_TRANSPARENT` (`commctrl.h` = 0x0001) — `ImageList_DrawEx`
/// draws the item icon with its own alpha/mask at 100% native brightness
/// (never `ILD_NORMAL` = 0, which can pull in the image-list background and
/// make the selected icon look washed out).
pub const ILD_TRANSPARENT_STYLE: u32 = 0x0001;
/// v2.10.15: hover (hot) light fill — the real desktop shows a fainter rounded
/// tint under the hovered icon than the selection fill. COLORREF `0x00FFEED7`
/// = RGB(215, 238, 255); alpha **36** (≈14%) is exactly half of the selection
/// alpha 71 (≈28%). No border, same corner radius as the selection box.
pub const HOVER_FILL_COLOR: u32 = 0x00ff_eed7;
pub const HOVER_FILL_ALPHA: u8 = 36;
/// `CDIS_HOT` (commctrl.h = 0x0040): item currently under the mouse pointer.
pub const CDIS_HOT: u32 = 0x0000_0040;
/// `LVM_GETHOTITEM` (`LVM_FIRST + 61` = **0x103D**, 4157) — index of the list
/// view's hot item. `LVM_SETHOTITEM` is `LVM_FIRST + 60` = 0x103C.
pub const LVM_GETHOTITEM: u32 = 0x103D;
pub const LVM_SETHOTITEM: u32 = 0x103C;
/// `WM_MOUSEMOVE` / `WM_MOUSELEAVE`: the hover tracking subclass uses these to
/// keep a per-zone hovered item index in sync with the pointer.
pub const WM_MOUSEMOVE: u32 = 0x0200;
pub const WM_MOUSELEAVE: u32 = 0x02A3;
/// v2.10.12: opacity (0–255) of the **soft feathered** label drop shadow
/// (≈0.33, inside the 0.28–0.38 window). Black at this alpha flattened over
/// `#2d7c9a` is RGB(30, 84, 103) `#1e5467` — a gentle grey-blue shadow, never
/// the dead-black hard ghost of v2.10.11 (`LABEL_SHADOW_ALPHA=184` → `#0d232b`).
pub const LABEL_SHADOW_ALPHA_SOFT: u8 = 84;
/// v2.10.12: soft shadow offset in DIP — **vertical only** `(0, 1)` DIP (the
/// real desktop shadow sits under the glyphs, not to their right).
pub const LABEL_SHADOW_DX_DIP: i32 = 0;
pub const LABEL_SHADOW_DY_DIP: i32 = 1;
/// v2.10.12: legacy v2.10.11 dead-black shadow reference kept only so tests
/// can assert the new soft shadow is clearly lighter than it.
pub const LEGACY_HARD_TEXT_SHADOW_COLOR: u32 = 0x002b_230d;

// v2.10.12: commctrl.h custom-draw constants — all verified against
// `windows-sys 0.61.2` (`Win32/UI/Controls/mod.rs`) and locked by unit tests.
// v2.10.9–v2.10.11 had **two wrong values here** (in selection_draw.rs):
// `CDRF_NOTIFYITEMDRAW` was 0x10 (= CDRF_NOTIFYPOSTPAINT, so the list view
// never sent CDDS_ITEMPREPAINT and no custom draw ever ran) and
// `CDIS_SELECTED` was 0x2 (= CDIS_GRAYED, so the selected item was never
// recognised).
pub const NM_CUSTOMDRAW_CODE: i32 = -12;
pub const CDDS_PREPAINT: u32 = 0x0000_0001;
pub const CDDS_ITEMPREPAINT: u32 = 0x0001_0001;
pub const CDDS_ITEMPOSTPAINT: u32 = 0x0001_0002;
pub const CDRF_DODEFAULT: i32 = 0x0000_0000;
pub const CDRF_SKIPDEFAULT: i32 = 0x0000_0004;
pub const CDRF_NOTIFYPOSTPAINT: i32 = 0x0000_0010;
/// `CDRF_NOTIFYITEMDRAW` (commctrl.h = 0x20 = 32). NEVER 0x10.
pub const CDRF_NOTIFYITEMDRAW: i32 = 0x0000_0020;
pub const CDIS_SELECTED: u32 = 0x0000_0001;
pub const CDIS_GRAYED: u32 = 0x0000_0002;
pub const CDIS_FOCUS: u32 = 0x0000_0010;
pub const LVIS_SELECTED: u32 = 0x0000_0002;
pub const LVM_GETITEMSTATE: u32 = 0x102C;
/// `LVM_HITTEST` (`commctrl.h`: LVM_FIRST + 18 = **0x1012**, 4114).
/// v2.10.13: `drag_drop.rs` wrote `0x1011`, which is `LVM_GETSTRINGWIDTHW`,
/// so `listview_hit_item` never hit an item on the real machine.
pub const LVM_HITTEST: u32 = 0x1012;
/// Zone base colour used by the unit tests / brightness checks (real machine
/// `COLOR_DESKTOP` read: `0x009a7d2d` = RGB 45, 124, 154 `#2d7c9a`).
pub const ZONE_BASE_COLOR_REF: u32 = 0x009a_7d2d;

/// v2.10.9: border pen width in physical pixels: 1 at 96 DPI, 2 at 144 DPI.
pub fn selection_border_px(dpi: u32) -> i32 {
    ((dpi.max(96) as i64 + 48) / 96).max(1) as i32
}

/// v2.10.9: rounded-corner diameter in physical pixels (4 DIP).
pub fn selection_corner_px(dpi: u32) -> i32 {
    ((4 * dpi.max(96) as i64 + 48) / 96).max(1) as i32
}

/// v2.10.9: selection box padding around the item rect in physical pixels
/// (4 DIP).
pub fn selection_padding_px(dpi: u32) -> i32 {
    ((4 * dpi.max(96) as i64 + 48) / 96).max(1) as i32
}

/// v2.10.9: label shadow offset in physical pixels (1 DIP).
pub fn selection_shadow_offset_px(dpi: u32) -> i32 {
    ((dpi.max(96) as i64 + 48) / 96).max(1) as i32
}

/// `COLORREF` (`0x00BBGGRR`) → `(r, g, b)`.
pub fn colorref_to_rgb(color: u32) -> (u8, u8, u8) {
    (
        (color & 0xff) as u8,
        ((color >> 8) & 0xff) as u8,
        ((color >> 16) & 0xff) as u8,
    )
}

/// Rec. 601 luminance of an RGB triple (0–255 scale).
pub fn luma_rgb(rgb: (u8, u8, u8)) -> f64 {
    0.299 * f64::from(rgb.0) + 0.587 * f64::from(rgb.1) + 0.114 * f64::from(rgb.2)
}

/// One source-over blend step: `src_rgb` at `alpha` (0–255) over `dst_rgb`.
pub fn blend_over(src_rgb: (u8, u8, u8), alpha: u8, dst_rgb: (u8, u8, u8)) -> (u8, u8, u8) {
    let a = u32::from(alpha);
    let inv = 255 - a;
    let mix = |s: u8, d: u8| -> u8 { ((u32::from(s) * a + u32::from(d) * inv + 127) / 255) as u8 };
    (
        mix(src_rgb.0, dst_rgb.0),
        mix(src_rgb.1, dst_rgb.1),
        mix(src_rgb.2, dst_rgb.2),
    )
}

/// v2.10.11: COLORREF of black at `alpha` flattened over the list view's solid
/// background `bg`. v2.10.12 keeps this only as a generic colour helper (the
/// label shadow no longer uses an opaque flattened colour — it blends a
/// feathered alpha mask over the live background).
pub fn text_shadow_color_over(bg: u32, alpha: u8) -> u32 {
    let (r, g, b) = colorref_to_rgb(bg);
    let (sr, sg, sb) = blend_over((0, 0, 0), alpha, (r, g, b));
    (u32::from(sb) << 16) | (u32::from(sg) << 8) | u32::from(sr)
}

/// v2.10.12: COLORREF of the opaque fallback fill used only when
/// `AlphaBlend` fails: the light-blue selection fill pre-blended over `bg`
/// (≈ RGB(90, 156, 182) `#5a9cb6` over `#2d7c9a`). The selection is never left
/// as a dark solid block.
pub fn selection_fallback_fill_over(bg: u32) -> u32 {
    let (r, g, b) = colorref_to_rgb(bg);
    let (sr, sg, sb) = blend_over(
        colorref_to_rgb(SELECTION_FILL_COLOR),
        SELECTION_FILL_ALPHA,
        (r, g, b),
    );
    (u32::from(sb) << 16) | (u32::from(sg) << 8) | u32::from(sr)
}

/// v2.10.12: COLORREF of the opaque fallback ice-blue border pre-blended over
/// `bg` (used only when `AlphaBlend` fails).
pub fn selection_fallback_border_over(bg: u32) -> u32 {
    let (r, g, b) = colorref_to_rgb(bg);
    let (sr, sg, sb) = blend_over(
        colorref_to_rgb(SELECTION_BORDER_COLOR),
        SELECTION_BORDER_ALPHA,
        (r, g, b),
    );
    (u32::from(sb) << 16) | (u32::from(sg) << 8) | u32::from(sr)
}

/// v2.10.13: result of the strict single-source selection decision for one
/// list-view item. `draw_box` is the ONLY gate for [`selection_box_blend`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectionDecision {
    /// Draw the light-blue translucent selection box for this item?
    pub draw_box: bool,
    /// The all-box fuse tripped on this item (abnormal selection state).
    pub guard_tripped: bool,
}

/// v2.10.13: strict single-source selection decision that ends the v2.10.12
/// “every icon in every zone has a selection box” regression.
///
/// * **Hard gate**: `LVM_GETSELECTEDCOUNT == 0` → never draw a box, whatever
///   `uItemState` or the per-item query say.
/// * **Single source**: `selected_by_query` = `LVM_GETITEMSTATE(item) &
///   LVIS_SELECTED != 0` is the only per-item source. `selected_by_state`
///   (`NMCUSTOMDRAW.uItemState & CDIS_SELECTED`) is accepted for the audit log
///   only and NEVER participates in the decision — in v2.10.12 the custom
///   draw body ran for the first time and its `||` with this unreliable flag
///   marked every item as selected.
/// * **All-box fuse**: with `total_items >= 4` and `selected_count <
///   total_items`, the `drawn_before + 1`-th box of one paint pass may never
///   exceed `selected_count` (the list view's own count). One box more than
///   the list view admits selecting trips the fuse and skips the box.
///   When `selected_count == total_items` (genuinely all selected) or fewer
///   than 4 items exist the fuse stays quiet.
///
/// Accounted for `drawn_before` = boxes already drawn in the current paint
/// pass before this item.
pub fn decide_selection_box(
    total_items: i32,
    selected_count: i32,
    selected_by_state: bool,
    selected_by_query: bool,
    drawn_before: i32,
) -> SelectionDecision {
    // Log-only: never let the unreliable uItemState flag gate a box.
    let _ = selected_by_state;
    if selected_count <= 0 || !selected_by_query {
        return SelectionDecision {
            draw_box: false,
            guard_tripped: false,
        };
    }
    let drawn_now = drawn_before.saturating_add(1);
    let tripped = total_items >= 4
        && selected_count < total_items
        && drawn_now > selected_count.max(0);
    SelectionDecision {
        draw_box: !tripped,
        guard_tripped: tripped,
    }
}

/// v2.10.13: 3×3 binomial blur of a text coverage mask (0–255), kernel
/// `[1 2 1; 2 4 2; 1 2 1] / 16`, zero outside the bitmap. This is the “soft
/// feathering” that turns the sharp glyph coverage into a natural drop shadow
/// (no hard offset ghost, no outline on all four sides).
pub fn blur_coverage_3x3(coverage: &[u8], width: usize, height: usize) -> Vec<u8> {
    if width == 0 || height == 0 || coverage.len() != width * height {
        return Vec::new();
    }
    let mut out = vec![0u8; width * height];
    for y in 0..height {
        for x in 0..width {
            let mut sum: u32 = 0;
            for ky in 0..3usize {
                for kx in 0..3usize {
                    let sx = x as isize + kx as isize - 1;
                    let sy = y as isize + ky as isize - 1;
                    if sx < 0 || sy < 0 || sx >= width as isize || sy >= height as isize {
                        continue;
                    }
                    let weight: u32 = match (kx, ky) {
                        (1, 1) => 4,
                        (1, _) | (_, 1) => 2,
                        _ => 1,
                    };
                    sum += u32::from(coverage[sy as usize * width + sx as usize]) * weight;
                }
            }
            out[y * width + x] = ((sum + 8) / 16) as u8;
        }
    }
    out
}

/// v2.10.12: premultiplied BGRA shadow bitmap: black (B = G = R = 0) with alpha
/// `blurred × alpha / 255`, ready for `AlphaBlend(AC_SRC_ALPHA)`.
pub fn soft_shadow_bgra(blurred: &[u8], alpha: u8) -> Vec<u8> {
    let mut out = Vec::with_capacity(blurred.len() * 4);
    for &coverage in blurred {
        let a = ((u32::from(coverage) * u32::from(alpha) + 127) / 255) as u8;
        // Premultiplied pure black: colour channels are zero, only alpha moves.
        out.extend_from_slice(&[0, 0, 0, a]);
    }
    out
}

/// v2.10.9: premultiplied BGRA bytes of `color` (COLORREF `0x00BBGGRR`) at
/// `alpha`, ready for `AlphaBlend(AC_SRC_ALPHA)` / `CreateDIBSection` fill.
pub fn premultiplied_bgra(color: u32, alpha: u8) -> [u8; 4] {
    let (r, g, b) = colorref_to_rgb(color);
    let a = u32::from(alpha);
    [
        ((u32::from(b) * a + 127) / 255) as u8,
        ((u32::from(g) * a + 127) / 255) as u8,
        ((u32::from(r) * a + 127) / 255) as u8,
        alpha,
    ]
}

/// v2.10.10: premultiplied BGRA image of one rounded-rectangle selection box
/// (`width × height`, top-down rows): outside the rounded rect every pixel is
/// fully transparent `0x00000000`; the interior uses `fill`. The outer
/// `border_px` ring uses `border` only when `border` is actually opaque
/// (`border[3] > 0`); v2.10.14 sets `SELECTION_BORDER_ALPHA = 0`, so no outer
/// border is drawn and the rounded rect is pure translucent fill.
pub fn selection_box_pixels(
    width: usize,
    height: usize,
    corner_px: i32,
    border_px: i32,
    fill: [u8; 4],
    border: [u8; 4],
) -> Vec<u8> {
    let mut pixels = vec![0u8; width * height * 4];
    if width == 0 || height == 0 {
        return pixels;
    }
    let radius = (corner_px.max(0) as f64) / 2.0;
    let border_w = if border[3] == 0 {
        0.0
    } else {
        border_px.max(0) as f64
    };
    let w = width as f64;
    let h = height as f64;
    let inside_round_rect = |x: f64, y: f64, inset: f64| -> bool {
        let x0 = inset;
        let y0 = inset;
        let x1 = w - inset;
        let y1 = h - inset;
        if x < x0 || x > x1 || y < y0 || y > y1 {
            return false;
        }
        let r = (radius - inset).max(0.0);
        if r <= 0.0 {
            return true;
        }
        let cx = if x < x0 + r {
            x0 + r
        } else if x > x1 - r {
            x1 - r
        } else {
            x
        };
        let cy = if y < y0 + r {
            y0 + r
        } else if y > y1 - r {
            y1 - r
        } else {
            y
        };
        let dx = x - cx;
        let dy = y - cy;
        dx * dx + dy * dy <= r * r
    };
    for row in 0..height {
        for col in 0..width {
            // Pixel centre.
            let px = col as f64 + 0.5;
            let py = row as f64 + 0.5;
            let offset = (row * width + col) * 4;
            if !inside_round_rect(px, py, 0.0) {
                continue;
            }
            let on_border = border_w > 0.0 && !inside_round_rect(px, py, border_w);
            pixels[offset..offset + 4].copy_from_slice(if on_border { &border } else { &fill });
        }
    }
    pixels
}

/// v2.10.10: `NMCUSTOMDRAW` as `commctrl.h` lays it out on x64 (the list view's
/// `NMLVCUSTOMDRAW` starts with this struct; only the fields up to
/// `lItemlParam` are read here).
///
/// `NMHDR` is 24 bytes on x64 (`hwndFrom@0`, `idFrom@8`, `code@16` + 4 bytes
/// tail padding), then `dwDrawStage@24`, `hdc@32`, `rc@40`, `dwItemSpec@56`,
/// `uItemState@64`, `lItemlParam@72` — 80 bytes total. v2.10.9 put `itemSpec`
/// before `hdc`, so every `CDDS_ITEMPREPAINT` read garbage as `hdc`/`itemSpec`
/// and fell back to the default (deep-blue solid) selection painting.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NmCustomDrawInfo {
    pub hwnd_from: usize,
    pub id_from: usize,
    pub code: i32,
    pub _pad0: u32,
    pub draw_stage: u32,
    pub _pad1: u32,
    pub hdc: usize,
    pub rc_left: i32,
    pub rc_top: i32,
    pub rc_right: i32,
    pub rc_bottom: i32,
    pub item_spec: usize,
    pub item_state: u32,
    pub _pad2: u32,
    pub item_lparam: isize,
}

/// v2.10.9: `(left, top, right, bottom)` rectangle helpers for the selection
/// box.
pub fn rect_is_valid(r: (i32, i32, i32, i32)) -> bool {
    r.2 > r.0 && r.3 > r.1
}

pub fn union_rect(a: (i32, i32, i32, i32), b: (i32, i32, i32, i32)) -> (i32, i32, i32, i32) {
    (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3))
}

pub fn inflate_rect(r: (i32, i32, i32, i32), pad: i32) -> (i32, i32, i32, i32) {
    let pad = pad.max(0);
    (r.0 - pad, r.1 - pad, r.2 + pad, r.3 + pad)
}

/// v2.10.9: the light-blue selection box of one listview item: prefers the
/// listview's own `LVIR_SELECTBOUNDS` rect, else the union of the icon and
/// label rects, inflated by `pad`.
pub fn selection_box(
    select_bounds: (i32, i32, i32, i32),
    icon: (i32, i32, i32, i32),
    label: (i32, i32, i32, i32),
    pad: i32,
) -> (i32, i32, i32, i32) {
    let base = if rect_is_valid(select_bounds) {
        select_bounds
    } else {
        match (rect_is_valid(icon), rect_is_valid(label)) {
            (true, true) => union_rect(icon, label),
            (true, false) => icon,
            (false, true) => label,
            _ => select_bounds,
        }
    };
    inflate_rect(base, pad)
}

/// v2.10.9: edge in physical pixels of the custom drag ghost.
///
/// The on-screen icon rectangle (`LVM_GETITEMRECT` `LVIR_ICON`, `min(w, h)`)
/// is authoritative — the image list may hold larger icons (96/256 px) than
/// the 48 DIP (= 72 px at 144 DPI) actually shown. Falls back to the image
/// list icon edge, then to 48 DIP scaled by the DPI; clamped to 8..=512 px so
/// a bad rectangle can never produce a giant bitmap.
pub fn drag_ghost_target_px(
    icon_rect_wh: Option<(i32, i32)>,
    imagelist_px: Option<i32>,
    dpi: u32,
) -> i32 {
    let from_rect = icon_rect_wh
        .map(|(w, h)| w.min(h))
        .filter(|v| (8..=512).contains(v));
    let from_list = imagelist_px.filter(|v| (8..=512).contains(v));
    let fallback = ((48 * dpi.max(96) as i64 + 48) / 96) as i32;
    from_rect.or(from_list).unwrap_or(fallback).clamp(8, 512)
}

/// v2.10.14: centres an icon of `img_w × img_h` **at its own 1:1 pixel size**
/// inside `icon_rc = (left, top, right, bottom)` (the list view's `LVIR_ICON`
/// rect, which on `SysListView32` is wider than the icon because it includes
/// the horizontal centring margin). Returns `(x, y, w, h)` ready for
/// `ImageList_DrawEx` — never `(icon_rc width, icon_rc height)`.
///
/// If the image is larger than the rect it is fitted proportionally inside it
/// (still no stretching); a degenerate rect or image returns `icon_rc` with
/// its original corners expressed as `(left, top, w, h)`.
pub fn center_icon_in_rect(
    icon_rc: (i32, i32, i32, i32),
    img_w: i32,
    img_h: i32,
) -> (i32, i32, i32, i32) {
    let (l, t, r, b) = icon_rc;
    let rect_w = (r - l).max(0);
    let rect_h = (b - t).max(0);
    if rect_w <= 0 || rect_h <= 0 {
        return (l, t, rect_w, rect_h);
    }
    let (mut w, mut h) = (img_w.max(0), img_h.max(0));
    if w <= 0 || h <= 0 {
        return (l, t, rect_w, rect_h);
    }
    if w > rect_w || h > rect_h {
        let scale = (rect_w as f64 / w as f64).min(rect_h as f64 / h as f64);
        w = ((w as f64 * scale).floor() as i32).clamp(1, rect_w);
        h = ((h as f64 * scale).floor() as i32).clamp(1, rect_h);
    }
    let x = l + (rect_w - w) / 2;
    let y = t + (rect_h - h) / 2;
    (x, y, w, h)
}

/// v2.10.15: hover (hot) fill decision for one list-view item. Never on a
/// selected item (selection wins); otherwise `CDIS_HOT` from `NMCUSTOMDRAW`,
/// the `LVM_GETHOTITEM` query, or our own `WM_MOUSEMOVE` tracked index.
pub fn decide_hover_fill(
    selected: bool,
    hot_state: bool,
    hot_query: bool,
    tracked_hover: bool,
) -> bool {
    !selected && (hot_state || hot_query || tracked_hover)
}

/// v2.10.15: premultiplied BGRA pixels of the hover light fill — same rounded
/// rect / corner radius as the selection box, **no border**, `HOVER_FILL_COLOR`
/// at `HOVER_FILL_ALPHA`.
pub fn hover_box_pixels(width: usize, height: usize, corner_px: i32) -> Vec<u8> {
    let fill = premultiplied_bgra(HOVER_FILL_COLOR, HOVER_FILL_ALPHA);
    let border = premultiplied_bgra(SELECTION_BORDER_COLOR, 0);
    selection_box_pixels(width, height, corner_px, 0, fill, border)
}

/// v2.10.15: luma of the selection / hover fill flattened over the zone base
/// `#2d7c9a` (`ZONE_BASE_COLOR_REF`) — used by the unit test to lock the
/// brightness ladder `base < hover < selected`.
pub fn fill_luma_over_base(color: u32, alpha: u8) -> f64 {
    let base = colorref_to_rgb(ZONE_BASE_COLOR_REF);
    let mixed = blend_over(colorref_to_rgb(color), alpha, base);
    luma_rgb(mixed)
}

// ---------------------------------------------------------------------------
// v2.10.8: internal-drag drop diversion and ghost drag-image helpers.
// ---------------------------------------------------------------------------

/// v2.10.17: `SHDRAGIMAGE.crColorKey` handed to the Shell — **`CLR_NONE`
/// (0xFFFFFFFF)**, meaning "no colour key; use the 32bpp premultiplied alpha
/// channel". v2.10.14–v2.10.16 used pure magenta `0x00FF00FF` as the key, but
/// every antialiased icon-edge pixel blended with magenta is no longer exactly
/// magenta after Shell keying, leaving the dark-red outline the real machine
/// screenshots showed (Cheat Engine, Microsoft mouse & keyboard centre).
/// Dropping the colour key removes that fringe class entirely.
pub const DRAG_IMAGE_COLOR_KEY: u32 = 0xffff_ffff;

/// v2.10.17: opaque-buffer colours used for the black/white difference icon
/// extraction (`DrawIconEx` onto solid black and solid white 32bpp DIBs).
pub const DRAG_GHOST_BG_BLACK_BGRA: [u8; 4] = [0x00, 0x00, 0x00, 0xff];
pub const DRAG_GHOST_BG_WHITE_BGRA: [u8; 4] = [0xff, 0xff, 0xff, 0xff];

/// v2.10.14: 48 DIP (the real desktop icon size) scaled to physical pixels:
/// 48 at 96 DPI, **72 at 144 DPI** (`48 × 144 / 96`).
pub fn drag_ghost_dpi_px(dpi: u32) -> i32 {
    ((48 * dpi.max(96) as i64 + 48) / 96) as i32
}

/// v2.10.15: clamps `SHDRAGIMAGE.ptOffset` (the cursor hotspot inside the drag
/// image) into `[0, px - 1]`. An offset outside the bitmap draws the ghost far
/// away from the cursor (off-screen → looks like the ghost vanished).
pub fn clamp_drag_ghost_offset(offset: (i32, i32), px: i32) -> (i32, i32) {
    if px <= 0 {
        return (0, 0);
    }
    let max = px - 1;
    (offset.0.clamp(0, max), offset.1.clamp(0, max))
}

/// v2.10.15: pixel statistics of a 32bpp BGRA drag-ghost image. Returns
/// `(non_key_px, center_argb)`: how many pixels have an RGB different from the
/// colour key (i.e. drawn icon pixels — 0 means the bitmap is empty and must
/// NOT be returned to the Shell), and the centre pixel as `0xAARRGGBB` for the
/// log. `bottom_up` matches a positive-`biHeight` DIB (memory row 0 = bottom).
pub fn drag_ghost_pixel_stats(
    pixels_bgra: &[u8],
    width: i32,
    height: i32,
    color_key: u32,
    bottom_up: bool,
) -> (usize, u32) {
    if width <= 0 || height <= 0 {
        return (0, 0);
    }
    let (w, h) = (width as usize, height as usize);
    if pixels_bgra.len() < w * h * 4 {
        return (0, 0);
    }
    let (kr, kg, kb) = colorref_to_rgb(color_key);
    let mut non_key = 0usize;
    for px in pixels_bgra[..w * h * 4].chunks_exact(4) {
        if !(px[0] == kb && px[1] == kg && px[2] == kr) {
            non_key += 1;
        }
    }
    let cx = w / 2;
    let cy_top = h / 2;
    let row = if bottom_up { h - 1 - cy_top } else { cy_top };
    let o = (row * w + cx) * 4;
    let argb = (u32::from(pixels_bgra[o + 3]) << 24)
        | (u32::from(pixels_bgra[o + 2]) << 16)
        | (u32::from(pixels_bgra[o + 1]) << 8)
        | u32::from(pixels_bgra[o]);
    (non_key, argb)
}

/// v2.10.16: layout of the combined **icon + label** drag ghost bitmap, in
/// physical pixels (top-down GDI coordinates; the DIB itself is a positive
/// `biHeight` bottom-up DIB and GDI maps y=0 to the top row). The icon sits
/// centred at the top at its native 1:1 size (`icon_px` = 72 px at 144 DPI);
/// below it a centred text box (max two lines at `line_h`) carries the real
/// item label, so the dragged ghost reads as one piece: icon over name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DragGhostLayout {
    pub width: i32,
    pub height: i32,
    pub icon_px: i32,
    pub icon_x: i32,
    pub icon_y: i32,
    pub text_left: i32,
    pub text_top: i32,
    pub text_right: i32,
    pub text_bottom: i32,
    pub font_px: i32,
    pub line_h: i32,
    pub shadow_px: i32,
}

/// v2.10.16: builds the icon + 2-line-label ghost layout for `icon_px` at
/// `dpi`. `label` is only used for the deterministic width rule (the text box
/// is a fixed 120 DIP wide, at least as wide as the icon, so short labels do
/// not shift the icon off-centre); an empty label still reserves the two-line
/// text area so the icon stays vertically anchored at the top.
pub fn drag_ghost_layout(icon_px: i32, dpi: u32, _label: &str) -> DragGhostLayout {
    let icon_px = icon_px.clamp(8, 512);
    let dpi = dpi.max(96);
    let pad = dip_to_px(2, dpi).max(1);
    let gap = dip_to_px(2, dpi).max(1);
    let font_px = dip_to_px(12, dpi).max(8);
    let line_h = dip_to_px(16, dpi).max(12);
    let text_box_w = dip_to_px(120, dpi).max(icon_px);
    let width = text_box_w + 2 * pad;
    let height = icon_px + gap + 2 * line_h + pad;
    let text_top = icon_px + gap;
    DragGhostLayout {
        width,
        height,
        icon_px,
        icon_x: (width - icon_px) / 2,
        icon_y: 0,
        text_left: pad,
        text_top,
        text_right: width - pad,
        text_bottom: text_top + 2 * line_h,
        font_px,
        line_h,
        shadow_px: dip_to_px(1, dpi).max(1),
    }
}

/// v2.10.16: applies the magenta colour-key alpha model to a 32bpp BGRA
/// drag-ghost buffer in place: pixels whose RGB equals `color_key` get
/// `alpha = 0x00` (keyed out), every other pixel (icon AND label text, drawn
/// with a non-antialiased font so no blended half-key fringe exists) gets
/// `alpha = 0xFF`. Returns the number of non-key pixels (`0` means the bitmap
/// is empty and must never be handed to the Shell).
///
/// v2.10.17 keeps this helper only for legacy unit checks; the live drag
/// ghost is composed as premultiplied alpha (see the helpers below).
pub fn apply_drag_ghost_alpha(pixels_bgra: &mut [u8], color_key: u32) -> usize {
    let (kr, kg, kb) = colorref_to_rgb(color_key);
    let mut non_key = 0usize;
    for chunk in pixels_bgra.chunks_exact_mut(4) {
        let is_key = chunk[0] == kb && chunk[1] == kg && chunk[2] == kr;
        chunk[3] = if is_key { 0x00 } else { 0xff };
        if !is_key {
            non_key += 1;
        }
    }
    non_key
}

// ---------------------------------------------------------------------------
// v2.10.17: premultiplied-alpha drag ghost (no colour key)
// ---------------------------------------------------------------------------

/// Clears a top-down 32bpp BGRA canvas to fully transparent premultiplied
/// zeros (`[0, 0, 0, 0]`).
pub fn clear_premultiplied_bgra(pixels: &mut [u8]) {
    pixels.fill(0);
}

/// Fills a top-down BGRA buffer with one opaque colour (`[b, g, r, 255]`).
pub fn fill_opaque_bgra(pixels: &mut [u8], bgra: [u8; 4]) {
    for chunk in pixels.chunks_exact_mut(4) {
        chunk.copy_from_slice(&bgra);
    }
}

/// v2.10.17: combines the same icon drawn on solid **black** and solid
/// **white** backgrounds into a clean premultiplied-alpha BGRA buffer.
///
/// For every pixel the black render equals `C·a` (premultiplied colour) and the
/// white render equals `C·a + 255·(1−a)`, so `alpha = 255 − (white − black)`
/// and the premultiplied colour is the black render itself (clamped to alpha so
/// a malformed input can never break premultiplication). Antialiased edge
/// pixels therefore keep their true partial coverage; there is no colour-key
/// colour anywhere, so no magenta/red fringe can exist.
pub fn icon_premultiplied_from_black_white(black_bgra: &[u8], white_bgra: &[u8]) -> Vec<u8> {
    let len = black_bgra.len().min(white_bgra.len());
    let count = len / 4;
    let mut out = vec![0u8; count * 4];
    for i in 0..count {
        let o = i * 4;
        let (bb, bg, br) = (black_bgra[o], black_bgra[o + 1], black_bgra[o + 2]);
        let (wb, wg, wr) = (white_bgra[o], white_bgra[o + 1], white_bgra[o + 2]);
        let diff = wb
            .saturating_sub(bb)
            .max(wg.saturating_sub(bg))
            .max(wr.saturating_sub(br));
        let alpha = 255u8.saturating_sub(diff);
        let dst = &mut out[o..o + 4];
        dst[0] = bb.min(alpha);
        dst[1] = bg.min(alpha);
        dst[2] = br.min(alpha);
        dst[3] = alpha;
    }
    out
}

/// v2.10.17: composites premultiplied glyph text (white) with a soft dark
/// shadow onto a top-down transparent/premultiplied BGRA canvas region.
///
/// `coverage` is the glyph coverage (0–255, top-down, `text_w × text_h`) and
/// `shadow_coverage` is its blurred 3×3 coverage (same size). The shadow is
/// shifted by `(shadow_dx, shadow_dy)` pixels, pure black with alpha
/// `shadow_cov × shadow_alpha / 255`; the white text (`rgb = cov`, `a = cov`) is
/// then composited over it with premultiplied `over`. Returns the number of
/// canvas pixels whose alpha became non-zero.
pub fn composite_text_and_shadow_premultiplied(
    canvas_bgra: &mut [u8],
    canvas_w: usize,
    canvas_h: usize,
    text_x: i32,
    text_y: i32,
    text_w: usize,
    text_h: usize,
    coverage: &[u8],
    shadow_coverage: &[u8],
    shadow_dx: i32,
    shadow_dy: i32,
    shadow_alpha: u8,
) -> usize {
    let Some(canvas_len) = canvas_w.checked_mul(canvas_h).and_then(|n| n.checked_mul(4)) else {
        return 0;
    };
    if canvas_bgra.len() < canvas_len || coverage.len() < text_w * text_h {
        return 0;
    }
    let sample = |buf: &[u8], x: i32, y: i32| -> u8 {
        if x < 0 || y < 0 || x as usize >= text_w || y as usize >= text_h {
            0
        } else {
            buf[y as usize * text_w + x as usize]
        }
    };
    let mut touched = 0usize;
    for cy in 0..canvas_h {
        for cx in 0..canvas_w {
            let tx = cx as i32 - text_x;
            let ty = cy as i32 - text_y;
            // Shadow at canvas pixel (cx, cy) comes from shadow coverage
            // (tx - dx, ty - dy); text comes from coverage (tx, ty).
            let shadow_px = sample(shadow_coverage, tx - shadow_dx, ty - shadow_dy);
            let text_px = sample(coverage, tx, ty);
            if shadow_px == 0 && text_px == 0 {
                continue;
            }
            let sa = (u32::from(shadow_px) * u32::from(shadow_alpha) + 127) / 255;
            let ta = u32::from(text_px);
            let inv_s = 255 - sa;
            let inv_t = 255 - ta;
            let o = (cy * canvas_w + cx) * 4;
            let dst = &mut canvas_bgra[o..o + 4];
            let (db, dg, dr, da) = (
                u32::from(dst[0]),
                u32::from(dst[1]),
                u32::from(dst[2]),
                u32::from(dst[3]),
            );
            // shadow over dst (shadow is pure black, premultiplied colour 0)
            let sb = db * inv_s / 255;
            let sg = dg * inv_s / 255;
            let sr = dr * inv_s / 255;
            let s_a = sa + da * inv_s / 255;
            // white text over that (premultiplied white = coverage on RGB)
            let ob = ta + sb * inv_t / 255;
            let og = ta + sg * inv_t / 255;
            let or = ta + sr * inv_t / 255;
            let o_a = ta + s_a * inv_t / 255;
            dst[0] = ob.min(255) as u8;
            dst[1] = og.min(255) as u8;
            dst[2] = or.min(255) as u8;
            dst[3] = o_a.min(255) as u8;
            if o_a > 0 {
                touched += 1;
            }
        }
    }
    touched
}

/// v2.10.17: flips a top-down BGRA buffer into bottom-up DIB memory order
/// (row 0 of the output = bottom row of the image), matching a positive
/// `biHeight` 32bpp DIB section.
pub fn topdown_to_bottomup_bgra(pixels: &[u8], width: usize, height: usize) -> Vec<u8> {
    let mut out = vec![0u8; pixels.len()];
    let row = width * 4;
    if row == 0 || height == 0 || pixels.len() < row * height {
        return out;
    }
    for y in 0..height {
        let src = y * row;
        let dst = (height - 1 - y) * row;
        out[dst..dst + row].copy_from_slice(&pixels[src..src + row]);
    }
    out
}

/// v2.10.17: pixel stats of a premultiplied drag-ghost image: `(visible_px,
/// center_argb)` where `visible_px` counts pixels with `alpha > 0` (0 means the
/// bitmap is empty and must never be handed to the Shell).
pub fn premultiplied_ghost_stats(
    pixels_bgra: &[u8],
    width: i32,
    height: i32,
    bottom_up: bool,
) -> (usize, u32) {
    if width <= 0 || height <= 0 {
        return (0, 0);
    }
    let (w, h) = (width as usize, height as usize);
    if pixels_bgra.len() < w * h * 4 {
        return (0, 0);
    }
    let mut visible = 0usize;
    for px in pixels_bgra[..w * h * 4].chunks_exact(4) {
        if px[3] > 0 {
            visible += 1;
        }
    }
    let cx = w / 2;
    let cy_top = h / 2;
    let row = if bottom_up { h - 1 - cy_top } else { cy_top };
    let o = (row * w + cx) * 4;
    let argb = (u32::from(pixels_bgra[o + 3]) << 24)
        | (u32::from(pixels_bgra[o + 2]) << 16)
        | (u32::from(pixels_bgra[o + 1]) << 8)
        | u32::from(pixels_bgra[o]);
    (visible, argb)
}

/// v2.10.17: counts visible pixels (`alpha > 0`) whose RGB looks like the old
/// magenta colour key (`R > 0 && G == 0 && B > 0`) — the red-fringe signature.
/// A clean premultiplied ghost built from real icons/text returns 0 for every
/// synthetic edge test.
pub fn premultiplied_magenta_edge_pixels(pixels_bgra: &[u8]) -> usize {
    pixels_bgra
        .chunks_exact(4)
        .filter(|px| px[3] > 0 && px[2] > 0 && px[1] == 0 && px[0] > 0)
        .count()
}

/// v2.10.17: true when every pixel of a premultiplied BGRA buffer satisfies
/// the premultiplication invariant `channel <= alpha`.
pub fn premultiplied_channels_within_alpha(pixels_bgra: &[u8]) -> bool {
    pixels_bgra
        .chunks_exact(4)
        .all(|px| px[0] <= px[3] && px[1] <= px[3] && px[2] <= px[3])
}

/// v2.10.17: strips the classic 3D edge ex-styles from a dark `#32768` menu
/// window so no light client/window/static edge survives around a submenu.
pub fn strip_menu_ex_edge_styles(ex_style: u32) -> u32 {
    ex_style & !(WS_EX_CLIENTEDGE | WS_EX_STATICEDGE | WS_EX_WINDOWEDGE)
}

/// v2.10.14: pure equivalent of `ScreenToClient` (physical pixels, no DPI
/// scaling: client-local = screen point − client origin on screen).
pub fn screen_to_client_point(
    screen: (i32, i32),
    client_origin_screen: (i32, i32),
) -> (i32, i32) {
    (
        screen.0 - client_origin_screen.0,
        screen.1 - client_origin_screen.1,
    )
}

/// v2.10.14: true when a client-local point lies inside a client area of
/// `client = (width, height)` (left/top inclusive, right/bottom exclusive).
pub fn local_point_inside_client(local: (i32, i32), client: (i32, i32)) -> bool {
    local.0 >= 0 && local.1 >= 0 && local.0 < client.0 && local.1 < client.1
}

/// v2.10.14: one `LVM_SETITEMPOSITION` move (list-view client pixels).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ItemMove {
    pub item: i32,
    pub x: i32,
    pub y: i32,
}

/// v2.10.14: packs `(x, y)` the way `LVM_SETITEMPOSITION` expects in lParam
/// (`LOWORD = x`, `HIWORD = y`).
pub fn pack_item_position(x: i32, y: i32) -> isize {
    (((x as u32) & 0xffff) | (((y as u32) & 0xffff) << 16)) as isize
}

/// v2.10.14: deterministic in-zone drop plan. **All coordinates are list-view
/// client pixels** (`LVM_GETITEMPOSITION`, `LVM_HITTEST`, and the drop point
/// after `ScreenToClient`) — there is no DPI arithmetic here, so 144 DPI can
/// never multiply an offset twice (the v2.10.10 flying-icon bug).
///
/// * Hovering another item → **swap** the two items' own `LVM_GETITEMPOSITION`
///   coordinates (each item gets the other's exact slot; nothing overlaps).
/// * Hovering the dragged item itself → no move.
/// * Empty area → centre the dragged item's cell under `drop_local`, clamped
///   inside the client rect.
#[allow(clippy::too_many_arguments)]
pub fn plan_internal_drop(
    dragged: i32,
    dragged_pos: Option<(i32, i32)>,
    hovered: Option<(i32, (i32, i32))>,
    drop_local: (i32, i32),
    cell: (i32, i32),
    client: (i32, i32),
) -> Vec<ItemMove> {
    if dragged < 0 {
        return Vec::new();
    }
    let Some(dragged_pos) = dragged_pos else {
        return Vec::new();
    };
    if let Some((hovered_item, hovered_pos)) = hovered {
        if hovered_item == dragged {
            return Vec::new();
        }
        if hovered_item >= 0 {
            return vec![
                ItemMove {
                    item: dragged,
                    x: hovered_pos.0,
                    y: hovered_pos.1,
                },
                ItemMove {
                    item: hovered_item,
                    x: dragged_pos.0,
                    y: dragged_pos.1,
                },
            ];
        }
    }
    let cw = cell.0.max(1);
    let ch = cell.1.max(1);
    let max_x = (client.0 - cw).max(0);
    let max_y = (client.1 - ch).max(0);
    let x = (drop_local.0 - cw / 2).clamp(0, max_x);
    let y = (drop_local.1 - ch / 2).clamp(0, max_y);
    vec![ItemMove {
        item: dragged,
        x,
        y,
    }]
}

/// `LVN_BEGINDRAG` notification code (listview: `LVN_FIRST - 87`).
pub const LVN_BEGINDRAG_CODE: i32 = -187;

/// True when a `WM_NOTIFY` code is the listview's left-button drag start.
pub fn is_begin_drag_notification(code: i32) -> bool {
    code == LVN_BEGINDRAG_CODE
}

/// `DROPEFFECT` bits the internal drag diversion works with.
pub const DROPEFFECT_COPY_U32: u32 = 0x0000_0001;
pub const DROPEFFECT_MOVE_U32: u32 = 0x0000_0002;

/// Effect the IDropTarget proxy reports while an internal zone drag hovers an
/// item: always MOVE (in-zone drag rearranges icons, never drops onto a `.lnk`
/// target); falls back to COPY only when the source refuses MOVE, else NONE.
pub fn internal_drag_effect(allowed: u32) -> u32 {
    if allowed & DROPEFFECT_MOVE_U32 != 0 {
        DROPEFFECT_MOVE_U32
    } else if allowed & DROPEFFECT_COPY_U32 != 0 {
        DROPEFFECT_COPY_U32
    } else {
        0
    }
}

/// Opacity (0–100) applied to the custom ghost drag image (v2.10.10: ≈0.65,
/// original size translucent ghost without any white box).
pub const DRAG_GHOST_ALPHA_PERCENT: u8 = 65;

/// Scales every BGRA pixel of a 32bpp DIB by `percent` (0–100) on all four
/// channels so an opaque icon becomes a translucent ghost (premultiplied
/// colour and alpha both scaled). Pure so host tests can verify it.
pub fn scale_drag_ghost_pixels(pixels: &mut [u8], percent: u8) {
    let pct = u32::from(percent.min(100));
    for px in pixels.chunks_exact_mut(4) {
        for channel in px.iter_mut() {
            *channel = ((u32::from(*channel) * pct + 50) / 100) as u8;
        }
    }
}

/// v2.10.10: builds a premultiplied top-down BGRA icon image from the raw
/// colour bitmap (`GetDIBits`, 32bpp straight BGRA) and, when the colour
/// bitmap carries no alpha channel (all alpha bytes zero), from the icon's
/// monochrome AND mask (`mask_topdown`, 1 bit per pixel, `mask_stride` bytes
/// per row; bit 1 = transparent). Fully transparent pixels are returned as
/// `[0, 0, 0, 0]`, never a white/black rectangle.
pub fn compose_icon_premultiplied_bgra(
    color_bgra: &[u8],
    width: usize,
    height: usize,
    mask_topdown: Option<&[u8]>,
    mask_stride: usize,
) -> Vec<u8> {
    let count = width * height;
    if count == 0 || color_bgra.len() < count * 4 {
        return vec![0u8; count * 4];
    }
    let all_zero = color_bgra
        .chunks_exact(4)
        .take(count)
        .all(|px| px[0] == 0 && px[1] == 0 && px[2] == 0 && px[3] == 0);
    if all_zero {
        return vec![0u8; count * 4];
    }
    let has_alpha = color_bgra.chunks_exact(4).take(count).any(|px| px[3] != 0);
    let mut out = vec![0u8; count * 4];
    for row in 0..height {
        for col in 0..width {
            let i = row * width + col;
            let src = &color_bgra[i * 4..i * 4 + 4];
            let alpha = if has_alpha {
                src[3]
            } else if let Some(mask) = mask_topdown {
                let mask_row = row * mask_stride;
                let byte = mask_row + col / 8;
                let transparent = mask
                    .get(byte)
                    .map(|b| b & (0x80 >> (col % 8)) != 0)
                    .unwrap_or(true);
                if transparent {
                    0
                } else {
                    255
                }
            } else {
                255
            };
            if alpha == 0 {
                continue;
            }
            let a = u32::from(alpha);
            let dst = &mut out[i * 4..i * 4 + 4];
            dst[0] = ((u32::from(src[0]) * a + 127) / 255) as u8;
            dst[1] = ((u32::from(src[1]) * a + 127) / 255) as u8;
            dst[2] = ((u32::from(src[2]) * a + 127) / 255) as u8;
            dst[3] = alpha;
        }
    }
    out
}

/// v2.10.10: bilinear resize of a premultiplied top-down BGRA image to
/// `target × target` (premultiplied interpolation keeps transparent edges
/// clean — no dark/white halo). Pure so host tests can verify it.
pub fn resize_premultiplied_bgra(src: &[u8], src_w: usize, src_h: usize, target: usize) -> Vec<u8> {
    if target == 0 {
        return Vec::new();
    }
    if src_w == 0 || src_h == 0 || src.len() < src_w * src_h * 4 {
        return vec![0u8; target * target * 4];
    }
    let mut out = vec![0u8; target * target * 4];
    for ty in 0..target {
        let fy = ((ty as f64 + 0.5) * src_h as f64 / target as f64 - 0.5).max(0.0);
        let y0 = fy.floor() as usize;
        let y1 = (y0 + 1).min(src_h - 1);
        let wy = fy - y0 as f64;
        for tx in 0..target {
            let fx = ((tx as f64 + 0.5) * src_w as f64 / target as f64 - 0.5).max(0.0);
            let x0 = fx.floor() as usize;
            let x1 = (x0 + 1).min(src_w - 1);
            let wx = fx - x0 as f64;
            let sample =
                |x: usize, y: usize, c: usize| -> f64 { f64::from(src[(y * src_w + x) * 4 + c]) };
            let dst = &mut out[(ty * target + tx) * 4..(ty * target + tx) * 4 + 4];
            for (c, slot) in dst.iter_mut().enumerate() {
                let top = sample(x0, y0, c) * (1.0 - wx) + sample(x1, y0, c) * wx;
                let bottom = sample(x0, y1, c) * (1.0 - wx) + sample(x1, y1, c) * wx;
                let value = top * (1.0 - wy) + bottom * wy;
                *slot = value.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

/// Removes the window frame styles of a popup-menu window so Windows stops
/// drawing its light outline around the dark menu. Every other style bit is
/// kept.
pub fn strip_menu_frame_styles(style: u32) -> u32 {
    style & !(WS_BORDER_U32 | WS_DLGFRAME_U32 | WS_THICKFRAME_U32)
}

/// `DWMWA_BORDER_COLOR` value for the popup-menu frame: v2.10.8 sets the DWM
/// border colour to the same `0x002d2d2d` as the painted frame ring so the
/// 1 px rounded DWM border drawn above the window surface is invisible against
/// the dark frame (v2.10.7 used `0x3f453a`, a lighter grey-green that survived
/// as the thin light line on the real machine). Light keeps the light value.
pub fn menu_border_color(dark: bool) -> u32 {
    if dark {
        0x002d_2d2d
    } else {
        0x00bc_c5b8
    }
}

/// v2.10.7: thickness in physical pixels of the dark frame painted over the
/// popup menu's outer ring (`WM_NCPAINT`/`WM_PAINT`), so no 1 px light line
/// left by uxtheme/DWM can survive physically. v2.10.8 keeps this as the
/// 100% DPI minimum; the live thickness is computed by
/// [`menu_frame_thickness_px`] from the window DPI and `rect - client`.
pub const MENU_NCPAINT_THICKNESS_PX: i32 = 2;
/// v2.10.8: hard cap of the painted outer ring so it can never reach menu
/// content (a popup menu's icon gutter is wider than this on every DPI).
pub const MENU_FRAME_MAX_THICKNESS_PX: i32 = 8;
/// v2.10.8: thickness in physical pixels of the dark ring painted over a
/// `#32768` popup menu.
///
/// * `base = max(2, ceil(3 * dpi / 96))` (96 DPI → 3, 144 DPI → 5);
/// * `border_diff_x` / `border_diff_y` are `window rect − client rect` (sum of
///   both sides), so one side's non-client width is `ceil(diff / 2)`; the ring
///   covers that side plus 1 px;
/// * the result is clamped to `[2, MENU_FRAME_MAX_THICKNESS_PX]`.
pub fn menu_frame_thickness_px(border_diff_x: i32, border_diff_y: i32, dpi: u32) -> i32 {
    let dpi = dpi.max(96);
    let base = ((3 * dpi as i64 + 95) / 96).max(2) as i32;
    let diff = border_diff_x.max(border_diff_y).max(0);
    let nc_side = (diff + 1) / 2;
    base.max(nc_side + 1)
        .clamp(MENU_NCPAINT_THICKNESS_PX, MENU_FRAME_MAX_THICKNESS_PX)
}

/// v2.10.7: brush colour of the painted outer frame on a dark menu.
pub fn menu_frame_paint_color(dark: bool) -> u32 {
    if dark {
        0x002d_2d2d
    } else {
        0x00bc_c5b8
    }
}

/// v2.10.7: solid fill used by the menu's `WM_ERASEBKGND` in dark mode so no
/// light erase can flash before the menu items are drawn.
pub fn menu_dark_fill_color() -> u32 {
    0x0020_2020
}

/// v2.10.7: the four `(left, top, right, bottom)` strips that cover the outer
/// `thickness` px ring of a `width × height` window (window-DC coordinates).
/// Degenerate sizes yield empty strips; the thickness is clamped to half of
/// either extent so the strips never overlap or invert.
pub fn menu_frame_bands(width: i32, height: i32, thickness: i32) -> [(i32, i32, i32, i32); 4] {
    let w = width.max(0);
    let h = height.max(0);
    let t = thickness.max(0).min(w / 2).min(h / 2);
    if w == 0 || h == 0 || t == 0 {
        return [(0, 0, 0, 0); 4];
    }
    [
        (0, 0, w, t),         // top
        (0, h - t, w, h),     // bottom
        (0, t, t, h - t),     // left
        (w - t, t, w, h - t), // right
    ]
}

/// Sets `LVS_SHOWSELALWAYS` on a list-view style, keeping every other bit.
pub fn ensure_show_sel_always(style: u32) -> u32 {
    style | LVS_SHOWSELALWAYS_U32
}

pub fn has_show_sel_always(style: u32) -> bool {
    style & LVS_SHOWSELALWAYS_U32 != 0
}

/// v2.10.7: whether a `WM_KILLFOCUS` on a zone view should clear that zone's
/// selection highlight. Never on a transient `wparam == NULL` focus loss or
/// while focus stays inside the zone's own view/host tree (just-clicked state
/// where focus has not settled yet); only a genuine move to another window
/// (another zone, the real desktop, another app) clears.
pub fn should_clear_selection_on_blur(
    new_focus_is_null: bool,
    inside_view_subtree: bool,
    inside_own_zone_frame: bool,
) -> bool {
    !new_focus_is_null && !inside_view_subtree && !inside_own_zone_frame
}

/// `LVM_SETITEMSTATE` / `LVM_GETSELECTEDCOUNT` and the two item state bits the
/// blur-clearing path uses (`commctrl.h`).
pub const LVM_SETITEMSTATE_MSG: u32 = 0x102b;
pub const LVM_GETSELECTEDCOUNT_MSG: u32 = 0x1032;
pub const LVIS_FOCUSED_BIT: u32 = 0x0001;
pub const LVIS_SELECTED_BIT: u32 = 0x0002;

/// `LVITEMW` as `commctrl.h` (Win32 SDK / mingw-w64) defines it: `mask@0`,
/// `iItem@4`, `iSubItem@8`, `state@12`, `stateMask@16`, `pszText@24`,
/// `cchTextMax@32`, `iImage@36`, `lParam@40`, `iIndent@48`, `iGroupId@52`,
/// `cColumns@56`, `puColumns@64`, `piColFmt@72`, `iGroup@80` — 88 bytes on
/// x64.
///
/// v2.10.8: the v2.10.6/v2.10.7 struct put `state` at offset 0 and
/// `stateMask` at offset 4 (a field order that exists in no SDK header).
/// `LVM_SETITEMSTATE` reads `state`/`stateMask` from a real `LVITEMW`
/// (offsets 12/16), so the old bytes delivered `stateMask = 0` and cleared
/// nothing: `clear_zone_selection` and the 900 ms stale-focus tick never
/// removed a residual highlight. The layout and its x64 offset test now follow
/// the SDK header field by field.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct LvItemW {
    pub mask: u32,
    pub item: i32,
    pub sub_item: i32,
    pub state: u32,
    pub state_mask: u32,
    pub text: *const u16,
    pub text_len: i32,
    pub image: i32,
    pub param: isize,
    pub indent: i32,
    pub group_id: i32,
    pub columns: u32,
    pub column_ptrs: *mut u32,
    pub col_fmt: *mut i32,
    pub group: i32,
}

/// `LVIF_IMAGE`: `iImage` is the field to retrieve.
pub const LVIF_IMAGE_U32: u32 = 0x0000_0002;
/// `LVIF_TEXT`: `pszText`/`cchTextMax` carry the item label (v2.10.9).
pub const LVIF_TEXT_U32: u32 = 0x0000_0001;

impl LvItemW {
    /// The `LVM_SETITEMSTATE` argument that clears every item's selected and
    /// focused state (caller passes `wParam = -1`; `state = 0`,
    /// `stateMask = LVIS_SELECTED | LVIS_FOCUSED`).
    pub const fn clear_all_selection() -> Self {
        Self {
            mask: 0,
            item: -1,
            sub_item: 0,
            state: 0,
            state_mask: LVIS_SELECTED_BIT | LVIS_FOCUSED_BIT,
            text: std::ptr::null(),
            text_len: 0,
            image: 0,
            param: 0,
            indent: 0,
            group_id: -1,
            columns: 0,
            column_ptrs: std::ptr::null_mut(),
            col_fmt: std::ptr::null_mut(),
            group: -1,
        }
    }

    /// An `LVM_GETITEMW` request for the item's icon image index.
    pub const fn image_query(item: i32) -> Self {
        Self {
            mask: LVIF_IMAGE_U32,
            item,
            ..Self::clear_all_selection()
        }
    }

    /// An `LVM_GETITEMTEXTW` request for the item's label (v2.10.9 custom
    /// draw). `text` must stay valid for the duration of the call.
    pub fn text_query(item: i32, text: *mut u16, text_len: i32) -> Self {
        Self {
            mask: LVIF_TEXT_U32,
            item,
            sub_item: 0,
            text,
            text_len,
            ..Self::clear_all_selection()
        }
    }
}

/// Fits the Shell view to the host's client rectangle. A zero or negative
/// host client size is clamped to 1 so `SetWindowPos`/`CreateViewWindow`
/// never receive a negative extent (no clipping, no wrap-around).
pub fn fit_view_size(host_client_w: i32, host_client_h: i32) -> (i32, i32) {
    (host_client_w.max(1), host_client_h.max(1))
}

// ---------------------------------------------------------------------------
// Real-desktop metrics (v2.10.1): icon spacing, icon size and base colour.
// ---------------------------------------------------------------------------

/// Unpacks the `LVM_GETITEMSPACING` DWORD: LOWORD = x spacing, HIWORD = y.
pub fn unpack_item_spacing(lresult: u32) -> (i32, i32) {
    ((lresult & 0xffff) as i32, ((lresult >> 16) & 0xffff) as i32)
}

/// Packs `(x, y)` spacing into the `LVM_SETICONSPACING` lParam DWORD.
pub fn pack_icon_spacing(cx: i32, cy: i32) -> u32 {
    ((cx.clamp(1, 0xffff) as u32) & 0xffff) | (((cy.clamp(1, 0xffff) as u32) & 0xffff) << 16)
}

/// Rejects zero/garbage spacing values read from the list view.
pub fn is_plausible_spacing(cx: i32, cy: i32) -> bool {
    (4..=1024).contains(&cx) && (4..=1024).contains(&cy)
}

/// Converts pixels at `dpi` to device-independent pixels (96 = 100%).
pub fn px_to_dip(px: i32, dpi: u32) -> i32 {
    let dpi = i64::from(dpi.max(48));
    ((i64::from(px) * 96 + dpi / 2) / dpi) as i32
}

/// Converts device-independent pixels to pixels at `dpi`.
pub fn dip_to_px(dip: i32, dpi: u32) -> i32 {
    let dpi = i64::from(dpi.max(48));
    ((i64::from(dip) * dpi + 48) / 96) as i32
}

/// Re-scales a spacing measured in pixels at `from_dpi` to pixels at
/// `to_dpi`; identical DPIs keep the exact source numbers.
pub fn scale_spacing_between_dpis(px: i32, from_dpi: u32, to_dpi: u32) -> i32 {
    if from_dpi == to_dpi {
        px
    } else {
        dip_to_px(px_to_dip(px, from_dpi), to_dpi)
    }
}

/// Parses a `HKCU\Control Panel\Desktop\WindowMetrics` spacing value
/// (`IconSpacing` / `IconVerticalSpacing`): negative twips at 96 DPI
/// (15 twips per pixel, `-1125` = 75 px) scaled to `dpi` and clamped to a
/// sane 16..=240 DIP range.
pub fn parse_twips_spacing(raw: &str, dpi: u32) -> Option<i32> {
    let twips: i64 = raw.trim().parse().ok()?;
    if twips == 0 {
        return None;
    }
    let px96 = (twips.unsigned_abs() + 7) / 15;
    let px96 = px96.clamp(16, 240) as i32;
    Some(dip_to_px(px96, dpi).clamp(16, 600))
}

/// Converts a desktop icon edge measured in pixels to the logical icon size
/// (`IFolderView2::SetViewModeAndIconSize` takes the 100% size).
pub fn desktop_icon_size_dip(icon_px: i32, desktop_dpi: u32) -> Option<i32> {
    if icon_px < 8 {
        return None;
    }
    Some(px_to_dip(icon_px, desktop_dpi).clamp(16, 256))
}

// ---------------------------------------------------------------------------
// v2.10.2: LVM_SETICONSPACING DPI pre-division + closed-loop correction and
// SysListView32 colour helpers.
// ---------------------------------------------------------------------------

/// Tolerance in pixels when comparing a read-back spacing with the target.
pub const SPACING_MATCH_TOLERANCE_PX: i32 = 2;
/// Lower bound for every axis after the DPI pre-division.
pub const MIN_LVM_SETTER_SPACING: i32 = 32;
/// Shell default desktop icon size in logical pixels (100% DPI), used when
/// the real desktop image list cannot be measured (`icon_px=None`).
pub const DEFAULT_DESKTOP_ICON_DIP: i32 = 48;

/// `LVM_SETBKCOLOR` / `LVM_GETBKCOLOR` (`commctrl.h`).
pub const LVM_GETBKCOLOR: u32 = 0x1000;
pub const LVM_SETBKCOLOR: u32 = 0x1001;
/// `LVM_GETTEXTCOLOR` / `LVM_SETTEXTCOLOR`.
pub const LVM_GETTEXTCOLOR: u32 = 0x1023;
pub const LVM_SETTEXTCOLOR: u32 = 0x1024;
/// `LVM_GETTEXTBKCOLOR` / `LVM_SETTEXTBKCOLOR`.
pub const LVM_GETTEXTBKCOLOR: u32 = 0x1025;
pub const LVM_SETTEXTBKCOLOR: u32 = 0x1026;
/// `CLR_NONE`: no background behind list-view item text.
pub const CLR_NONE: u32 = 0xffff_ffff;

/// Pre-divides a target spacing in physical pixels by the view's DPI scale
/// (`view_dpi / 96`) before it is sent to `LVM_SETICONSPACING`.
///
/// Real-device log (v2.10.1, `desktop_dpi=144`): the desktop's
/// `LVM_GETITEMSPACING` reports `(115, 147)` physical pixels, yet sending
/// exactly `(115, 147)` to the zone's `SysListView32` produced
/// `after_spacing=(173, 221)` — `115 × 1.5 = 172.5 → 173`,
/// `147 × 1.5 = 220.5 → 221` — because the Shell view multiplies the setter
/// argument by `view_dpi / 96` internally. Dividing first turns `(115, 147)`
/// at 144 DPI into `(77, 98)`, which the view scales back to `(115, 147)`.
/// Each axis is rounded to the nearest integer and clamped to at least
/// [`MIN_LVM_SETTER_SPACING`].
pub fn spacing_for_lvm_setter(target_px: (i32, i32), view_dpi: u32) -> (i32, i32) {
    let scale = f64::from(view_dpi.max(96)) / 96.0;
    let adjust = |value: i32| -> i32 {
        let scaled = (f64::from(value) / scale).round() as i32;
        scaled.max(MIN_LVM_SETTER_SPACING)
    };
    (adjust(target_px.0), adjust(target_px.1))
}

/// Measured per-axis amplification `after / req` of the view's spacing setter
/// (0.0 for an axis without a usable measurement).
pub fn spacing_scale(req: (i32, i32), after: (i32, i32)) -> (f64, f64) {
    let ratio = |r: i32, a: i32| -> f64 {
        if r > 0 && a > 0 {
            f64::from(a) / f64::from(r)
        } else {
            0.0
        }
    };
    (ratio(req.0, after.0), ratio(req.1, after.1))
}

/// Whether a read-back spacing matches the target within
/// [`SPACING_MATCH_TOLERANCE_PX`] on each axis.
pub fn spacing_matches(target: (i32, i32), after: Option<(i32, i32)>) -> (bool, bool) {
    match after {
        Some((ax, ay)) => (
            (target.0 - ax).abs() <= SPACING_MATCH_TOLERANCE_PX,
            (target.1 - ay).abs() <= SPACING_MATCH_TOLERANCE_PX,
        ),
        None => (false, false),
    }
}

/// One closed-loop correction for `LVM_SETICONSPACING`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpacingRetry {
    /// Corrected request: `round(req × target / after)` per axis.
    pub req: (i32, i32),
    /// Detected amplification `after / req` per axis.
    pub scale: (f64, f64),
}

/// Closed-loop correction after the first `LVM_SETICONSPACING` call.
///
/// Returns `None` when the read-back already matches the target within
/// [`SPACING_MATCH_TOLERANCE_PX`] (or the measurement is unusable, so a retry
/// would be a guess). Otherwise rescales the request by the measured ratio
/// `req × target / after` per axis so one retry converges — whether the view
/// multiplies the setter by its DPI or not at all.
pub fn closed_loop_spacing_correction(
    target_px: (i32, i32),
    req: (i32, i32),
    after: Option<(i32, i32)>,
) -> Option<SpacingRetry> {
    let after = after?;
    if after.0 <= 0 || after.1 <= 0 {
        return None;
    }
    let (match_x, match_y) = spacing_matches(target_px, Some(after));
    if match_x && match_y {
        return None;
    }
    let fix = |req_axis: i32, target_axis: i32, after_axis: i32| -> i32 {
        let scaled =
            (f64::from(req_axis) * f64::from(target_axis) / f64::from(after_axis)).round() as i32;
        scaled.max(MIN_LVM_SETTER_SPACING)
    };
    Some(SpacingRetry {
        req: (
            fix(req.0, target_px.0, after.0),
            fix(req.1, target_px.1, after.1),
        ),
        scale: spacing_scale(req, after),
    })
}

/// `SetPreferredAppMode` argument for the process-wide uxtheme policy:
/// 2 = ForceDark when the zone view must be dark, else 1 = AllowDark.
pub fn preferred_app_mode(view_dark: bool) -> i32 {
    if view_dark {
        2
    } else {
        1
    }
}

/// Text colour for a list view painted on `background` (COLORREF): pure white
/// on a dark background, near-black on a light one.
pub fn lv_text_color_for(background: u32) -> u32 {
    if is_dark_color(background) {
        0x00ff_ffff
    } else {
        0x0018_1818
    }
}

/// Logical (100% DPI) icon size requested from
/// `IFolderView2::SetViewModeAndIconSize`: the desktop edge converted from
/// pixels at `desktop_dpi`, else the Shell default 48 DIP. The API takes the
/// 100% size, so Windows scales it once to the zone DPI (48 DIP → 72 px at
/// 144 DPI) and the icon is never doubled.
pub fn zone_icon_size_dip(icon_px: Option<i32>, desktop_dpi: u32) -> i32 {
    icon_px
        .and_then(|px| desktop_icon_size_dip(px, desktop_dpi))
        .unwrap_or(DEFAULT_DESKTOP_ICON_DIP)
}

/// Perceived brightness of a `COLORREF` (0x00BBGGRR), 0..255.
pub fn color_luminance(colorref: u32) -> f64 {
    let r = f64::from(colorref & 0xff);
    let g = f64::from((colorref >> 8) & 0xff);
    let b = f64::from((colorref >> 16) & 0xff);
    0.299 * r + 0.587 * g + 0.114 * b
}

/// A desktop colour darker than mid-grey is treated as a dark desktop.
pub fn is_dark_color(colorref: u32) -> bool {
    color_luminance(colorref) < 128.0
}

/// Channel-wise median of valid `COLORREF` screen samples (drops
/// `CLR_INVALID` 0xFFFFFFFF and values with a non-zero high byte). The median
/// ignores icons/text/windows covering a minority of the sampled grid.
pub fn median_color(samples: &[u32]) -> Option<u32> {
    let valid: Vec<u32> = samples
        .iter()
        .copied()
        .filter(|c| *c != 0xffff_ffff && (*c & 0xff00_0000) == 0)
        .collect();
    if valid.is_empty() {
        return None;
    }
    let mut rs: Vec<u8> = valid.iter().map(|c| (c & 0xff) as u8).collect();
    let mut gs: Vec<u8> = valid.iter().map(|c| ((c >> 8) & 0xff) as u8).collect();
    let mut bs: Vec<u8> = valid.iter().map(|c| ((c >> 16) & 0xff) as u8).collect();
    rs.sort_unstable();
    gs.sort_unstable();
    bs.sort_unstable();
    let mid = valid.len() / 2;
    Some(u32::from(rs[mid]) | (u32::from(gs[mid]) << 8) | (u32::from(bs[mid]) << 16))
}

/// Chooses the zone base colour: the system `COLOR_DESKTOP` when it is not
/// black (solid-colour desktops report the exact desktop colour there), else
/// the screen-sampled wallpaper median, else black.
pub fn choose_desktop_color(sys_color: u32, sampled: Option<u32>) -> (u32, &'static str) {
    let sys = sys_color & 0x00ff_ffff;
    if sys != 0 {
        (sys, "color_desktop")
    } else if let Some(sample) = sampled {
        (sample & 0x00ff_ffff, "sample_median")
    } else {
        (0, "color_desktop_default_black")
    }
}

/// The zone host is painted with the real desktop base colour when known so
/// the zone matches the desktop; otherwise the app palette colour is used.
pub fn resolve_zone_color(theme_color: u32, desktop_color: Option<u32>) -> u32 {
    desktop_color.unwrap_or(theme_color)
}

/// Dark view theme when the desktop is dark or the app theme is dark (v2.10.1
/// brief: `DarkMode_Explorer`/`DarkMode_ItemsView` for a dark desktop or a
/// dark/system-dark app theme).
pub fn view_should_use_dark(desktop_color: Option<u32>, theme_dark: bool) -> bool {
    theme_dark || desktop_color.is_some_and(is_dark_color)
}

/// Base extended style of the zone host window before the background layer
/// adds `WS_EX_LAYERED`.
pub fn host_base_ex_style() -> u32 {
    WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_CONTROLPARENT
}

/// Extended style for `CreateWindowExW`.
///
/// `include_layered` requests the `WS_EX_LAYERED` bit at creation time. On
/// Windows 8+ a child window may carry this bit **only** when the executable
/// declares Windows 8+ compatibility in its application manifest; without it
/// Windows applies the Windows 7 compatibility mode and `CreateWindowExW`
/// fails with `ERROR_INVALID_PARAMETER` (87). The app embeds `app.manifest`
/// through `build.rs`; the plain retry path passes `false` and adds the bit
/// afterwards with `SetWindowLongPtrW(GWL_EXSTYLE, ..)`.
pub fn host_ex_style(include_layered: bool) -> u32 {
    let mut ex = host_base_ex_style();
    if include_layered {
        ex |= WS_EX_LAYERED;
    }
    ex
}

/// Style of the host window at creation (a popup that `ensure_embedded`
/// converts into a `SHELLDLL_DefView` child — same contract as the owner-drawn
/// boxes it replaces).
pub fn host_window_style() -> u32 {
    WS_POPUP | WS_CLIPSIBLINGS | WS_CLIPCHILDREN
}

/// Style conversion used when attaching an existing top-level host as a
/// `SHELLDLL_DefView` child.
pub fn attach_child_style(old_style: u32) -> u32 {
    (old_style & !WS_POPUP) | WS_CHILD | WS_CLIPSIBLINGS
}

/// Win32 error code name (`ERROR_*`) for the codes the host can hit.
pub fn win32_error_name(code: u32) -> &'static str {
    match code {
        0 => "ERROR_SUCCESS",
        2 => "ERROR_FILE_NOT_FOUND",
        3 => "ERROR_PATH_NOT_FOUND",
        5 => "ERROR_ACCESS_DENIED",
        6 => "ERROR_INVALID_HANDLE",
        8 => "ERROR_NOT_ENOUGH_MEMORY",
        13 => "ERROR_INVALID_DATA",
        14 => "ERROR_OUTOFMEMORY",
        87 => "ERROR_INVALID_PARAMETER",
        123 => "ERROR_INVALID_NAME",
        183 => "ERROR_ALREADY_EXISTS",
        1400 => "ERROR_INVALID_WINDOW_HANDLE",
        1407 => "ERROR_CANNOT_FIND_WND_CLASS",
        1411 => "ERROR_CLASS_ALREADY_EXISTS",
        _ => "UNKNOWN_WIN32_ERROR",
    }
}

/// One-line `GetLastError()` description: numeric code, symbolic name and —
/// on Windows — the system message text (through the OS error table).
pub fn describe_last_error(code: u32) -> String {
    let name = win32_error_name(code);
    #[cfg(windows)]
    {
        let text = std::io::Error::from_raw_os_error(code as i32).to_string();
        format!("last_error={code} ({name}: {text})")
    }
    #[cfg(not(windows))]
    {
        format!("last_error={code} ({name})")
    }
}

/// What the 1 s tick should do about the item-count poll.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PollAction {
    /// Nothing due yet (or already resolved / disabled).
    Idle,
    /// Call `IFolderView2::ItemCount` again and pass the result to
    /// [`ItemPoll::record`].
    Recheck,
    /// The polling window elapsed without seeing any item; log once.
    TimedOut,
}

/// Result of one `ItemCount` recheck.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PollOutcome {
    /// Count did not change (the recheck line still proves polling is alive).
    Unchanged,
    /// Count changed but is still zero/unknown.
    Changed { from: i32, to: i32 },
    /// Count became positive: the shell view has enumerated the folder.
    Resolved { from: i32, to: i32 },
}

/// Exponential-backoff recheck schedule for `IFolderView2::ItemCount`.
///
/// The shell view populates asynchronously on the UI thread, so the count read
/// immediately after `UIActivate`/`Refresh` may still be 0. The poll rechecks
/// at ~1 s, 3 s, 7 s, 15 s and 23 s (interval doubles from 1 s, capped at 8 s)
/// until the count is positive or `timeout_ms` elapses (default 30 s), then
/// stops logging. `timeout_ms == 0` disables polling entirely.
#[derive(Debug, Clone)]
pub struct ItemPoll {
    count: i32,
    started_ms: u64,
    timeout_ms: u64,
    interval_ms: u64,
    next_due_ms: u64,
    checks: u32,
    resolved: bool,
    timed_out: bool,
}

impl ItemPoll {
    pub fn new(initial_count: i32, started_ms: u64, timeout_ms: u64) -> Self {
        let resolved = initial_count > 0;
        let enabled = !resolved && timeout_ms > 0;
        Self {
            count: initial_count,
            started_ms,
            timeout_ms,
            interval_ms: 1000,
            next_due_ms: if enabled {
                started_ms.saturating_add(1000)
            } else {
                u64::MAX
            },
            checks: 0,
            resolved,
            timed_out: false,
        }
    }

    pub fn count(&self) -> i32 {
        self.count
    }

    pub fn is_resolved(&self) -> bool {
        self.resolved
    }

    pub fn timed_out(&self) -> bool {
        self.timed_out
    }

    pub fn checks(&self) -> u32 {
        self.checks
    }

    pub fn timeout_ms(&self) -> u64 {
        self.timeout_ms
    }

    /// Asks what to do at `now_ms` (milliseconds since process entry).
    pub fn due(&mut self, now_ms: u64) -> PollAction {
        if self.resolved || self.timed_out || self.timeout_ms == 0 {
            return PollAction::Idle;
        }
        if now_ms >= self.started_ms.saturating_add(self.timeout_ms) {
            self.timed_out = true;
            self.next_due_ms = u64::MAX;
            return PollAction::TimedOut;
        }
        if now_ms >= self.next_due_ms {
            PollAction::Recheck
        } else {
            PollAction::Idle
        }
    }

    /// Records the result of one recheck made at `now_ms`. A negative count
    /// (failed `ItemCount` HRESULT) is treated as "unchanged".
    pub fn record(&mut self, now_ms: u64, new_count: i32) -> PollOutcome {
        self.checks = self.checks.saturating_add(1);
        let from = self.count;
        let effective = if new_count < 0 { from } else { new_count };
        self.count = effective;
        if effective > 0 && !self.resolved {
            self.resolved = true;
            self.next_due_ms = u64::MAX;
            return PollOutcome::Resolved {
                from,
                to: effective,
            };
        }
        self.interval_ms = self.interval_ms.saturating_mul(2).min(8000);
        self.next_due_ms = now_ms.saturating_add(self.interval_ms);
        if effective != from {
            PollOutcome::Changed {
                from,
                to: effective,
            }
        } else {
            PollOutcome::Unchanged
        }
    }
}

// ---------------------------------------------------------------------------
// v2.10.3: icon-label shadow text (LVS_EX_TRANSPARENTSHADOWTEXT) and grid
// origin alignment with the real desktop.
// ---------------------------------------------------------------------------

/// `LVM_GETITEMCOUNT` (`commctrl.h`).
pub const LVM_GETITEMCOUNT: u32 = 0x1004;
/// `LVM_GETITEMRECT` (v2.10.4): wParam = item index, lParam = `RECT *` whose
/// `left` field is preset to the `LVIR_*` part to measure; returns TRUE and
/// fills the rectangle in list-view client coordinates.
pub const LVM_GETITEMRECT: u32 = 0x100E;
/// `LVIR_*` part selectors for `LVM_GETITEMRECT` (`commctrl.h`).
pub const LVIR_BOUNDS: i32 = 0;
pub const LVIR_ICON: i32 = 1;
pub const LVIR_LABEL: i32 = 2;
pub const LVIR_SELECTBOUNDS: i32 = 3;
/// `LVM_GETITEMPOSITION`: wParam = item index, lParam = `POINT *` receiving
/// the item's upper-left corner in list-view client coordinates.
pub const LVM_GETITEMPOSITION: u32 = 0x1010;
/// `LVM_SETEXTENDEDLISTVIEWSTYLE`: wParam = mask of bits to change,
/// lParam = new values for the masked bits.
pub const LVM_SETEXTENDEDLISTVIEWSTYLE: u32 = 0x1036;
/// `LVM_GETEXTENDEDLISTVIEWSTYLE`: returns the list view's extended style.
pub const LVM_GETEXTENDEDLISTVIEWSTYLE: u32 = 0x1037;
/// List-view extended styles (`commctrl.h`).
pub const LVS_EX_DOUBLEBUFFER: u32 = 0x0001_0000;
/// Background painted by the parent via `WM_PRINTCLIENT`. v2.10.4 set this bit
/// together with `LVS_EX_TRANSPARENTSHADOWTEXT`; the parent-painted path caused
/// every-frame whole-tree repaints and visible flicker on the real machine, so
/// **v2.10.5 never sets it** and `shadow_style_mask` explicitly clears it.
pub const LVS_EX_TRANSPARENTBKGND: u32 = 0x0040_0000;
/// Windows Vista+: draw icon-label text with a shadow. Works on transparent
/// text backgrounds (`LVM_SETTEXTBKCOLOR(CLR_NONE)`), exactly the state the
/// zone list views are already in.
pub const LVS_EX_TRANSPARENTSHADOWTEXT: u32 = 0x0080_0000;
/// `LVS_EX_BORDERSELECT` (`commctrl.h`, 0x8000) and the `0x0000_2000` bit the
/// real-device desktop style carries (`commctrl.h` names 0x2000
/// `LVS_EX_MULTIWORKAREAS`; the v2.10.3 log exposed it as the residual
/// `0x0000_2000` diff after `ex_diff_vs_desktop=0xc1402000`). Logged only.
pub const LVS_EX_BORDERSELECT: u32 = 0x0000_8000;
pub const LVS_EX_DIFF_BIT_0X2000: u32 = 0x0000_2000;
/// `SystemParametersInfo` action value used for the list-view shadow check
/// (0x1024, the brief's `SPI_GETLISTVIEWSHADOW`; in `winuser.h` this numeric
/// value is `SPI_GETDROPSHADOW`). `pvParam` receives a `BOOL`.
pub const SPI_GETLISTVIEWSHADOW: u32 = 0x1024;

/// Largest grid-origin correction (px) applied to a zone view in one go.
/// Anything farther than this means the two grids are not on the same row of
/// columns (or the measurement is unusable), so the origin is left alone.
pub const GRID_ORIGIN_MAX_ADJUST_PX: i32 = 24;
/// Maximum number of live grid-origin corrections per zone view; never loops.
pub const GRID_ALIGN_MAX_ATTEMPTS: u8 = 3;

/// True when the extended style has `LVS_EX_TRANSPARENTSHADOWTEXT`.
pub fn has_shadow_text(ex_style: u32) -> bool {
    ex_style & LVS_EX_TRANSPARENTSHADOWTEXT != 0
}

/// True when the extended style has `LVS_EX_TRANSPARENTBKGND` (v2.10.5: only
/// used to detect a stale bit and clear it; the bit must stay 0).
pub fn has_transparent_bkgnd(ex_style: u32) -> bool {
    ex_style & LVS_EX_TRANSPARENTBKGND != 0
}

/// `(mask, value)` for `LVM_SETEXTENDEDLISTVIEWSTYLE` (v2.10.5):
///
/// - `enable` sets **only** `LVS_EX_TRANSPARENTSHADOWTEXT` and explicitly
///   clears `LVS_EX_TRANSPARENTBKGND` (the bit is in the mask with value 0).
///   `LVS_EX_TRANSPARENTBKGND` hands background painting to the parent chain
///   (`WM_PRINTCLIENT` on every frame), which made the real machine flicker;
///   v2.10.5 retracts it so the list view paints its own solid desktop colour.
/// - `!enable` clears both bits.
///
/// Every other bit (`LVS_EX_DOUBLEBUFFER`, …) is left untouched because it is
/// zero in the mask.
pub fn shadow_style_mask(enable: bool) -> (u32, u32) {
    let both = LVS_EX_TRANSPARENTBKGND | LVS_EX_TRANSPARENTSHADOWTEXT;
    if enable {
        (both, LVS_EX_TRANSPARENTSHADOWTEXT)
    } else {
        (both, 0)
    }
}

/// Resulting extended style after a masked
/// `LVM_SETEXTENDEDLISTVIEWSTYLE(current, mask, flags)`.
pub fn masked_extended_style(current: u32, mask: u32, flags: u32) -> u32 {
    (current & !mask) | (flags & mask)
}

/// Whether the zone list views should get `LVS_EX_TRANSPARENTSHADOWTEXT` to
/// match the real desktop: the desktop list view itself has the bit, or the
/// system-wide list-view shadow setting is on (the `SPI_GETLISTVIEWSHADOW`
/// query or the Explorer `ListviewShadow` registry value).
pub fn should_enable_shadow_text(
    desktop_shadow_on: bool,
    spi_shadow: bool,
    reg_listview_shadow: Option<bool>,
) -> bool {
    desktop_shadow_on || spi_shadow || reg_listview_shadow.unwrap_or(false)
}

/// Offset from a zone's first grid column to the nearest column line of the
/// real desktop grid, in screen pixels (negative = shift the zone left).
///
/// `desktop_origin_x` is the desktop's first-column reference X and
/// `zone_left_x` the zone's current first-column reference X, both measured
/// the same way (icon centre in screen pixels). Desktop grid columns sit at
/// `desktop_origin_x + k * spacing_x` for any integer `k` (the zone normally
/// covers columns to the right of the visible real-desktop area). The
/// function picks the desktop column line nearest to `zone_left_x`; when the
/// error is `1..=GRID_ORIGIN_MAX_ADJUST_PX` px it returns that correction,
/// otherwise `0` (already aligned or too far to be the same grid).
pub fn grid_origin_offset_px(desktop_origin_x: i32, zone_left_x: i32, spacing_x: i32) -> i32 {
    if spacing_x <= 0 {
        return 0;
    }
    let spacing = i64::from(spacing_x);
    let rel = i64::from(zone_left_x) - i64::from(desktop_origin_x);
    let k = (rel as f64 / spacing as f64).round() as i64;
    let nearest = i64::from(desktop_origin_x) + k * spacing;
    let dx = nearest - i64::from(zone_left_x);
    if dx != 0 && dx.abs() <= i64::from(GRID_ORIGIN_MAX_ADJUST_PX) {
        dx as i32
    } else {
        0
    }
}

/// Column-centre X from a list-view item's left edge and the icon edge in
/// pixels (the fallback grid measurement when `LVM_GETITEMRECT` is
/// unavailable).
pub fn column_center_x(item_left_x: i32, icon_px: i32) -> i32 {
    item_left_x + icon_px / 2
}

/// Centre X of a rectangle (`LVM_GETITEMRECT` result), in the same client
/// coordinates as its edges.
pub fn rect_center_x(left: i32, right: i32) -> i32 {
    (left + right) / 2
}

/// Soft tolerance (px) for the transparent cell / `LVIR_BOUNDS` padding when a
/// left shift lands the icon image itself inside the host but leaves up to
/// this many px of non-icon padding clipped. The real machine's `dx = -5` on
/// `left_room=4` (bounds-based) is exactly this case.
pub const GRID_LEFT_SOFT_MARGIN_PX: i32 = 2;

/// Whether shifting the zone view by `dx` keeps the leftmost **icon image**
/// inside the host client area. `left_room_px` is how far the leftmost item's
/// real icon left edge (`LVM_GETITEMRECT(LVIR_ICON)`) currently sits right of
/// the host client's left edge. A left shift (`dx < 0`) must not push the icon
/// past that edge; up to [`GRID_LEFT_SOFT_MARGIN_PX`] px of transparent
/// bounds/label padding overhang is tolerated so a correction like `dx = -5`
/// on `left_room_icon = 4` is applied instead of being rejected by 1 px.
pub fn grid_shift_left_safe(dx: i32, left_room_px: i32) -> bool {
    dx >= 0 || left_room_px + dx >= -GRID_LEFT_SOFT_MARGIN_PX
}

/// `(x, width)` of the zone view inside a host client of `host_client_w` when
/// its grid is shifted by `offset_x` px. A negative offset moves the view
/// left while keeping its width (the same columns still fit, the host clips
/// the small overhang on the left); a positive offset trims the width so the
/// view never pokes past the host's right edge. Always returns width ≥ 1.
pub fn grid_shifted_view_geometry(host_client_w: i32, offset_x: i32) -> (i32, i32) {
    let w = host_client_w.max(1);
    if offset_x < 0 {
        (offset_x, w)
    } else {
        (offset_x, (w - offset_x).max(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layered_bit_is_only_added_when_requested() {
        let layered = host_ex_style(true);
        assert_ne!(layered & WS_EX_LAYERED, 0);
        for ex in [host_ex_style(true), host_ex_style(false)] {
            assert_eq!(
                ex & host_base_ex_style(),
                host_base_ex_style(),
                "base ex-style bits must survive: 0x{ex:x}"
            );
        }
        assert_eq!(host_ex_style(false) & WS_EX_LAYERED, 0);
        assert_eq!(host_ex_style(true), host_base_ex_style() | WS_EX_LAYERED);
    }

    #[test]
    fn host_styles_match_the_desktop_embed_contract() {
        let popup = host_window_style();
        assert_eq!(popup & WS_POPUP, WS_POPUP);
        assert_eq!(popup & WS_CHILD, 0);
        assert_ne!(popup & WS_CLIPCHILDREN, 0);
        assert_ne!(popup & WS_CLIPSIBLINGS, 0);
        let attached = attach_child_style(popup);
        assert_eq!(attached & WS_CHILD, WS_CHILD);
        assert_eq!(attached & WS_POPUP, 0);
        assert_eq!(attached & WS_CLIPSIBLINGS, WS_CLIPSIBLINGS);
    }

    #[test]
    fn folder_flags_helpers_detect_and_strip_auto_arrange() {
        assert!(has_auto_arrange(FWF_AUTOARRANGE_U32 | FWF_SNAPTOGRID_U32));
        assert!(!has_auto_arrange(FWF_SNAPTOGRID_U32));
        assert!(has_snap_to_grid(FWF_AUTOARRANGE_U32 | FWF_SNAPTOGRID_U32));
        assert!(!has_snap_to_grid(FWF_AUTOARRANGE_U32));
        let stripped = strip_auto_arrange(FWF_AUTOARRANGE_U32 | FWF_SNAPTOGRID_U32 | 0x200);
        assert!(!has_auto_arrange(stripped));
        assert!(has_snap_to_grid(stripped));
        assert_ne!(stripped & 0x200, 0);
        assert_eq!(strip_auto_arrange(FWF_SNAPTOGRID_U32), FWF_SNAPTOGRID_U32);
        // Default zone folder flags: snap-to-grid on, auto-arrange off.
        let flags = zone_folder_flags();
        assert!(!has_auto_arrange(flags));
        assert!(has_snap_to_grid(flags));
        assert_eq!(view_mode_name(1), "FVM_ICON");
        assert_eq!(view_mode_name(4), "FVM_DETAILS");
        assert_eq!(view_mode_name(-1), "FVM_AUTO");
        assert_eq!(view_mode_name(99), "FVM_UNKNOWN");
        assert_eq!(FVM_ICON, 1);
        assert_eq!(SVUIA_ACTIVATE_NOFOCUS_U32, 1);
        assert_eq!(SVUIA_ACTIVATE_FOCUS_U32, 2);
        assert_eq!(SVUIA_DEACTIVATE_U32, 0);
    }

    #[test]
    fn known_win32_errors_are_named() {
        assert_eq!(win32_error_name(87), "ERROR_INVALID_PARAMETER");
        assert_eq!(win32_error_name(1400), "ERROR_INVALID_WINDOW_HANDLE");
        assert_eq!(win32_error_name(1407), "ERROR_CANNOT_FIND_WND_CLASS");
        assert_eq!(win32_error_name(5), "ERROR_ACCESS_DENIED");
        assert_eq!(win32_error_name(0), "ERROR_SUCCESS");
        assert_eq!(win32_error_name(123456), "UNKNOWN_WIN32_ERROR");
        let line = describe_last_error(87);
        assert!(line.starts_with("last_error=87 (ERROR_INVALID_PARAMETER"));
    }

    #[test]
    fn item_poll_resolves_immediately_when_initial_count_positive() {
        let mut poll = ItemPoll::new(15, 0, 30_000);
        assert!(poll.is_resolved());
        assert_eq!(poll.count(), 15);
        assert_eq!(poll.due(1_000), PollAction::Idle);
        assert_eq!(poll.due(30_000), PollAction::Idle);
        assert!(!poll.timed_out());
    }

    #[test]
    fn item_poll_backs_off_and_resolves_on_first_positive_count() {
        let mut poll = ItemPoll::new(0, 0, 30_000);
        assert!(!poll.is_resolved());
        assert_eq!(poll.due(999), PollAction::Idle);
        assert_eq!(poll.due(1_000), PollAction::Recheck);
        assert_eq!(poll.record(1_000, 0), PollOutcome::Unchanged);
        assert_eq!(poll.due(2_999), PollAction::Idle);
        assert_eq!(poll.due(3_000), PollAction::Recheck);
        assert_eq!(poll.record(3_000, 0), PollOutcome::Unchanged);
        assert_eq!(poll.due(6_999), PollAction::Idle);
        assert_eq!(poll.due(7_000), PollAction::Recheck);
        assert_eq!(
            poll.record(7_000, 15),
            PollOutcome::Resolved { from: 0, to: 15 }
        );
        assert!(poll.is_resolved());
        assert_eq!(poll.count(), 15);
        assert_eq!(poll.checks(), 3);
        assert_eq!(poll.due(100_000), PollAction::Idle);
        assert!(!poll.timed_out());
    }

    #[test]
    fn item_poll_times_out_once_after_window_and_caps_interval() {
        let mut poll = ItemPoll::new(0, 0, 30_000);
        let mut checks_at = Vec::new();
        for now in (0..30_000).step_by(250) {
            if poll.due(now) == PollAction::Recheck {
                checks_at.push(now);
                assert_eq!(poll.record(now, 0), PollOutcome::Unchanged);
            }
        }
        assert_eq!(checks_at, vec![1_000, 3_000, 7_000, 15_000, 23_000]);
        assert_eq!(poll.checks(), 5);
        assert_eq!(poll.due(30_000), PollAction::TimedOut);
        assert!(poll.timed_out());
        assert_eq!(poll.due(31_000), PollAction::Idle);
        assert_eq!(poll.checks(), 5);
    }

    #[test]
    fn item_poll_handles_failed_queries_as_unchanged_and_zero_timeout_disables() {
        let mut poll = ItemPoll::new(0, 0, 30_000);
        assert_eq!(poll.due(1_000), PollAction::Recheck);
        assert_eq!(poll.record(1_000, -1), PollOutcome::Unchanged);
        assert_eq!(poll.count(), 0);
        assert_eq!(poll.due(2_999), PollAction::Idle);
        assert_eq!(poll.due(3_000), PollAction::Recheck);
        assert_eq!(
            poll.record(3_000, 7),
            PollOutcome::Resolved { from: 0, to: 7 }
        );

        let mut disabled = ItemPoll::new(0, 0, 0);
        assert_eq!(disabled.due(1_000), PollAction::Idle);
        assert_eq!(disabled.due(1_000_000), PollAction::Idle);
        assert!(!disabled.timed_out());
    }

    #[test]
    fn no_header_flags_are_always_on_and_auto_arrange_stays_off() {
        // FWF_NOHEADERINALLVIEW (0x01000000) and FWF_NOCOLUMNHEADER (0x00800000).
        assert_eq!(FWF_NOHEADERINALLVIEW_U32, 0x0100_0000);
        assert_eq!(FWF_NOCOLUMNHEADER_U32, 0x0080_0000);
        let flags = zone_folder_flags();
        assert!(has_no_header(flags));
        assert!(has_no_column_header(flags));
        assert!(has_snap_to_grid(flags));
        assert!(!has_auto_arrange(flags));

        // The SetCurrentFolderFlags mask/value keeps the no-header bits set and
        // clears auto-arrange, preserving unrelated bits.
        let (mask, value) = folder_flags_enforcement();
        assert_ne!(mask & FWF_NOHEADERINALLVIEW_U32, 0);
        assert_ne!(value & FWF_NOHEADERINALLVIEW_U32, 0);
        assert_eq!(value & FWF_AUTOARRANGE_U32, 0);
        assert_eq!(enforce_no_header_flags(0), value);
        assert_eq!(
            enforce_no_header_flags(FWF_AUTOARRANGE_U32 | FWF_SNAPTOGRID_U32 | 0x2000),
            value | FWF_SNAPTOGRID_U32 | 0x2000
        );
        // Restore flow: flags the shell reports back with auto-arrange or a
        // lost header bit fail the contract and are fixed back to the value.
        assert!(folder_flags_satisfy_zone_contract(zone_folder_flags()));
        assert!(!folder_flags_satisfy_zone_contract(FWF_SNAPTOGRID_U32));
        assert!(!folder_flags_satisfy_zone_contract(
            zone_folder_flags() | FWF_AUTOARRANGE_U32
        ));
        assert!(!folder_flags_satisfy_zone_contract(0));
    }

    #[test]
    fn chrome_classes_styles_and_header_hiding_helpers() {
        assert!(is_header_class("SysHeader32"));
        assert!(is_header_class("sysheader32"));
        assert!(is_header_class("SomeHeaderClass"));
        assert!(!is_header_class("DirectUIHWND"));
        assert!(!is_header_class("SysListView32"));
        for class in [
            "DirectUIHWND",
            "SysListView32",
            "SHELLDLL_DefView",
            "DUIViewWndClassName",
            "ScrollBar",
            "directuihwnd",
        ] {
            assert!(is_chrome_stripped_class(class), "{class}");
        }
        assert!(!is_chrome_stripped_class("Button"));
        // WS_VSCROLL 0x00200000 | WS_HSCROLL 0x00100000 are removed, other bits kept.
        let style = WS_VISIBLE | WS_CLIPSIBLINGS | WS_VSCROLL | WS_HSCROLL;
        assert_eq!(strip_scroll_styles(style), WS_VISIBLE | WS_CLIPSIBLINGS);
        assert_eq!(strip_scroll_styles(WS_VISIBLE), WS_VISIBLE);
        let ex = WS_EX_CLIENTEDGE | WS_EX_STATICEDGE | WS_EX_CONTROLPARENT;
        assert_eq!(strip_view_client_edge(ex), WS_EX_CONTROLPARENT);
        // View client size never negative or zero.
        assert_eq!(fit_view_size(400, 300), (400, 300));
        assert_eq!(fit_view_size(0, 0), (1, 1));
        assert_eq!(fit_view_size(-20, 10), (1, 10));
        assert_eq!(fit_view_size(10, -5), (10, 1));
    }

    #[test]
    fn desktop_spacing_unpack_pack_and_twips_parse() {
        // LVM_GETITEMSPACING: LOWORD x, HIWORD y.
        assert_eq!(unpack_item_spacing(0x0064_0048), (72, 100));
        assert_eq!(unpack_item_spacing(0), (0, 0));
        assert_eq!(unpack_item_spacing(pack_icon_spacing(75, 99)), (75, 99));
        assert_eq!(pack_icon_spacing(75, 99), 0x0063_004b);
        assert!(is_plausible_spacing(75, 99));
        assert!(is_plausible_spacing(113, 149));
        assert!(!is_plausible_spacing(0, 99));
        assert!(!is_plausible_spacing(75, 2000));

        // WindowMetrics IconSpacing: -1125 twips = 75 px at 96 DPI.
        assert_eq!(parse_twips_spacing("-1125", 96), Some(75));
        assert_eq!(parse_twips_spacing(" -1125 ", 96), Some(75));
        assert_eq!(parse_twips_spacing("-1125", 144), Some(113));
        assert_eq!(parse_twips_spacing("-1485", 96), Some(99));
        assert_eq!(parse_twips_spacing("-1485", 144), Some(149));
        assert_eq!(parse_twips_spacing("-999999", 96), Some(240));
        assert_eq!(parse_twips_spacing("-30", 96), Some(16));
        assert_eq!(parse_twips_spacing("0", 96), None);
        assert_eq!(parse_twips_spacing("garbage", 96), None);
        assert_eq!(parse_twips_spacing("", 96), None);
    }

    #[test]
    fn dpi_conversions_match_real_desktop_measurements() {
        assert_eq!(px_to_dip(75, 96), 75);
        assert_eq!(px_to_dip(113, 144), 75);
        assert_eq!(px_to_dip(149, 144), 99);
        assert_eq!(dip_to_px(75, 96), 75);
        assert_eq!(dip_to_px(75, 144), 113);
        assert_eq!(dip_to_px(99, 144), 149);
        // Same DPI keeps exact source pixels; cross-DPI rescales via DIPs.
        assert_eq!(scale_spacing_between_dpis(113, 144, 144), 113);
        assert_eq!(scale_spacing_between_dpis(75, 96, 144), 113);
        assert_eq!(scale_spacing_between_dpis(113, 144, 96), 75);
        // Icon edge: 48 DIP at 96 = 48 px, at 144 = 72 px, back to 48 DIP.
        assert_eq!(desktop_icon_size_dip(48, 96), Some(48));
        assert_eq!(desktop_icon_size_dip(72, 144), Some(48));
        assert_eq!(desktop_icon_size_dip(60, 120), Some(48));
        assert_eq!(desktop_icon_size_dip(0, 144), None);
        assert_eq!(desktop_icon_size_dip(4, 144), None);
        assert_eq!(desktop_icon_size_dip(400, 96), Some(256));
    }

    #[test]
    fn desktop_colour_median_brightness_and_theme_choice() {
        // COLORREF is 0x00BBGGRR: the screenshot's dark teal #2f7188.
        let teal = 0x0088_712f;
        assert!((color_luminance(teal) - 95.7).abs() < 0.2);
        assert!(is_dark_color(teal));
        assert!(!is_dark_color(0x00ff_ffff));
        assert!(is_dark_color(0x0028_2c25));
        assert!(is_dark_color(0));

        // Median drops CLR_INVALID and high-byte garbage; minority outliers
        // (white icons) do not move the result.
        let samples = [
            teal,
            teal,
            0xffff_ffff,
            0xff11_2233,
            teal,
            0x00ff_ffff,
            teal,
        ];
        assert_eq!(median_color(&samples), Some(teal));
        assert_eq!(median_color(&[]), None);
        assert_eq!(median_color(&[0xffff_ffff, 0xff00_0000]), None);
        // Even count takes the upper-middle channel value.
        assert_eq!(median_color(&[0x0000_0000, 0x0010_1010]), Some(0x0010_1010));

        // COLOR_DESKTOP wins when non-black; sampled median when black clip;
        // fallback to black when nothing is readable.
        assert_eq!(
            choose_desktop_color(teal, Some(0x0011_2233)),
            (teal, "color_desktop")
        );
        assert_eq!(choose_desktop_color(0, Some(teal)), (teal, "sample_median"));
        assert_eq!(
            choose_desktop_color(0, None),
            (0, "color_desktop_default_black")
        );
        // Host fill: desktop colour when known, palette colour otherwise.
        assert_eq!(resolve_zone_color(0x00ee_f2ee, Some(teal)), teal);
        assert_eq!(resolve_zone_color(0x00ee_f2ee, None), 0x00ee_f2ee);
        // Dark view theme when desktop dark or app theme dark.
        assert!(view_should_use_dark(Some(teal), false));
        assert!(view_should_use_dark(Some(0x00ff_ffff), true));
        assert!(!view_should_use_dark(Some(0x00ff_ffff), false));
        assert!(view_should_use_dark(None, true));
        assert!(!view_should_use_dark(None, false));
    }

    #[test]
    fn spacing_for_lvm_setter_divides_by_view_dpi_scale() {
        // 100% DPI: unchanged.
        assert_eq!(spacing_for_lvm_setter((75, 99), 96), (75, 99));
        assert_eq!(spacing_for_lvm_setter((115, 147), 96), (115, 147));
        // 125% DPI (1.25): 75/1.25 = 60, 99/1.25 = 79.2 -> 79.
        assert_eq!(spacing_for_lvm_setter((75, 99), 120), (60, 79));
        // 150% DPI (1.5): the real-device (115, 147) -> (77, 98); the Shell
        // view's inner x1.5 then lands back on 115-116 / 147 (within 2 px).
        assert_eq!(spacing_for_lvm_setter((115, 147), 144), (77, 98));
        // 200% DPI (2.0): 115/2 = 57.5 -> 58, 147/2 = 73.5 -> 74.
        assert_eq!(spacing_for_lvm_setter((115, 147), 192), (58, 74));
        // Never below the sane lower bound of 32.
        assert_eq!(spacing_for_lvm_setter((20, 24), 144), (32, 32));
        assert_eq!(spacing_for_lvm_setter((0, 0), 192), (32, 32));
        // A low-DPI clamp still uses 96 = 1.0 for realistic DPIs.
        assert_eq!(spacing_for_lvm_setter((100, 120), 48), (100, 120));
    }

    #[test]
    fn closed_loop_spacing_correction_converges_whether_view_scales_or_not() {
        // Simulated view: applied = round(req * scale).
        let simulate = |req: (i32, i32), scale: f64| -> (i32, i32) {
            (
                (f64::from(req.0) * scale).round() as i32,
                (f64::from(req.1) * scale).round() as i32,
            )
        };

        // 1) View multiplies by 1.5 and we pre-divided: (77,98)*1.5 = (116,147).
        let target = (115, 147);
        let req = spacing_for_lvm_setter(target, 144);
        assert_eq!(req, (77, 98));
        let after = simulate(req, 1.5);
        assert_eq!(spacing_matches(target, Some(after)), (true, true));
        assert!(closed_loop_spacing_correction(target, req, Some(after)).is_none());

        // 2) Naive v2.10.1 request (115,147) scaled 1.5 -> (173,221), exactly
        //    the real-device log. One closed-loop retry uses 115*115/173=76,
        //    147*147/221=98 -> view applies (114,147), inside the 2 px tol.
        let naive_after = simulate(target, 1.5);
        assert_eq!(naive_after, (173, 221));
        let retry = closed_loop_spacing_correction(target, target, Some(naive_after)).unwrap();
        assert_eq!(retry.req, (76, 98));
        assert!((retry.scale.0 - 173.0 / 115.0).abs() < 1e-9);
        assert!((retry.scale.1 - 221.0 / 147.0).abs() < 1e-9);
        let after_retry = simulate(retry.req, 1.5);
        assert_eq!(spacing_matches(target, Some(after_retry)), (true, true));
        assert!(closed_loop_spacing_correction(target, retry.req, Some(after_retry)).is_none());

        // 3) View does not scale at all: the pre-divided request reads back as
        //    (77,98); one closed-loop correction restores the exact target.
        let after_identity = simulate(req, 1.0);
        assert_eq!(generated_identity(req), after_identity);
        let retry_identity =
            closed_loop_spacing_correction(target, req, Some(after_identity)).unwrap();
        assert_eq!(retry_identity.req, (115, 147));
        assert_eq!(simulate(retry_identity.req, 1.0), target);
        assert!(closed_loop_spacing_correction(target, retry_identity.req, Some(target)).is_none());

        // 4) A view that scaled with a different factor (e.g. 1.25) still
        //    converges with one correction: req (115,147) -> after (144,184),
        //    corrected (92,117) -> (115,146) within 2 px.
        let other_after = simulate(target, 1.25);
        let retry2 = closed_loop_spacing_correction(target, target, Some(other_after)).unwrap();
        assert_eq!(retry2.req, (92, 117));
        assert_eq!(
            spacing_matches(target, Some(simulate(retry2.req, 1.25))),
            (true, true)
        );

        // 5) Unusable read-backs never cause a blind retry.
        assert!(closed_loop_spacing_correction(target, req, None).is_none());
        assert!(closed_loop_spacing_correction(target, req, Some((0, 0))).is_none());
        assert!(closed_loop_spacing_correction(target, req, Some((173, 0))).is_none());
        assert_eq!(spacing_scale(req, (0, 0)), (0.0, 0.0));
        assert!((spacing_scale((100, 100), (150, 200)).0 - 1.5).abs() < 1e-9);
        assert_eq!(spacing_matches(target, None), (false, false));
    }

    fn generated_identity(v: (i32, i32)) -> (i32, i32) {
        v
    }

    #[test]
    fn grid_origin_offset_aligns_to_nearest_desktop_column() {
        // The real-device screenshot case: desktop col0 centre 36, zone col0
        // centre 42, pitch 115 -> shift the zone 6 px left.
        assert_eq!(grid_origin_offset_px(36, 42, 115), -6);
        // Same measurement in raw item-left pixels (desktop 0, zone 6).
        assert_eq!(grid_origin_offset_px(0, 6, 115), -6);
        // Exactly aligned -> no correction.
        assert_eq!(grid_origin_offset_px(36, 36, 115), 0);
        // Zone columns further right snap to the matching desktop grid line
        // (desktop grid: 36, 151, 266, 381 ...).
        assert_eq!(grid_origin_offset_px(36, 152, 115), -1);
        assert_eq!(grid_origin_offset_px(36, 157, 115), -6);
        assert_eq!(grid_origin_offset_px(36, 42 + 2 * 115, 115), -6);
        assert_eq!(grid_origin_offset_px(36, 42 + 7 * 115, 115), -6);
        // Small right-shift corrections are symmetric.
        assert_eq!(grid_origin_offset_px(36, 30, 115), 6);
        // Errors beyond 24 px are not a grid mismatch -> no correction.
        assert_eq!(grid_origin_offset_px(36, 42 + 40, 115), 0);
        assert_eq!(grid_origin_offset_px(36, 100, 115), 0);
        // Degenerate spacing never produces a correction.
        assert_eq!(grid_origin_offset_px(36, 42, 0), 0);
        assert_eq!(grid_origin_offset_px(36, 42, -115), 0);
        // Column centre helper.
        assert_eq!(column_center_x(0, 72), 36);
        assert_eq!(column_center_x(6, 72), 42);
        assert_eq!(column_center_x(0, 48), 24);
    }

    #[test]
    fn shadow_text_style_constants_mask_and_preserve_existing_bits() {
        assert_eq!(LVM_SETEXTENDEDLISTVIEWSTYLE, 0x1036);
        assert_eq!(LVM_GETEXTENDEDLISTVIEWSTYLE, 0x1037);
        assert_eq!(LVM_GETITEMPOSITION, 0x1010);
        assert_eq!(LVS_EX_TRANSPARENTBKGND, 0x0040_0000);
        assert_eq!(LVS_EX_TRANSPARENTSHADOWTEXT, 0x0080_0000);
        assert_eq!(LVS_EX_DOUBLEBUFFER, 0x0001_0000);
        assert_eq!(SPI_GETLISTVIEWSHADOW, 0x1024);
        assert_eq!(GRID_ORIGIN_MAX_ADJUST_PX, 24);

        assert!(has_shadow_text(0x0080_0000));
        assert!(!has_shadow_text(0x0001_0000));
        assert!(has_transparent_bkgnd(0x0040_0000));
        assert!(!has_transparent_bkgnd(LVS_EX_TRANSPARENTSHADOWTEXT));

        // v2.10.5: the mask sets ONLY LVS_EX_TRANSPARENTSHADOWTEXT and
        // explicitly clears LVS_EX_TRANSPARENTBKGND (0 in the mask value),
        // while preserving DOUBLEBUFFER and every other existing style bit.
        let current = LVS_EX_DOUBLEBUFFER | 0x0000_0001 | 0x0000_0008;
        let (mask, flags) = shadow_style_mask(true);
        assert_eq!(mask, LVS_EX_TRANSPARENTBKGND | LVS_EX_TRANSPARENTSHADOWTEXT);
        assert_eq!(mask, 0x00c0_0000);
        assert_eq!(flags, LVS_EX_TRANSPARENTSHADOWTEXT);
        assert_eq!(flags, 0x0080_0000);
        assert_eq!(flags & LVS_EX_TRANSPARENTBKGND, 0);
        let after = masked_extended_style(current, mask, flags);
        assert!(has_shadow_text(after));
        assert!(
            !has_transparent_bkgnd(after),
            "v2.10.5 must never set LVS_EX_TRANSPARENTBKGND"
        );
        assert_eq!(after & LVS_EX_DOUBLEBUFFER, LVS_EX_DOUBLEBUFFER);
        assert_eq!(
            after & !(LVS_EX_TRANSPARENTBKGND | LVS_EX_TRANSPARENTSHADOWTEXT),
            current
        );
        // A stale TRANSPARENTBKGND left by a previous build is cleared when the
        // shadow bit is applied.
        let stale = current | LVS_EX_TRANSPARENTBKGND;
        let cleaned = masked_extended_style(stale, mask, flags);
        assert!(!has_transparent_bkgnd(cleaned));
        assert!(has_shadow_text(cleaned));
        assert_eq!(cleaned, after);
        // A clear request removes both bits, keeping DOUBLEBUFFER etc.
        let (mask2, flags2) = shadow_style_mask(false);
        assert_eq!(
            (mask2, flags2),
            (LVS_EX_TRANSPARENTBKGND | LVS_EX_TRANSPARENTSHADOWTEXT, 0)
        );
        assert_eq!(masked_extended_style(after, mask2, flags2), current);
        // Applying the same request twice is idempotent.
        assert_eq!(masked_extended_style(after, mask, flags), after);
        // v2.10.4 constants for the real-icon-rect measurement.
        assert_eq!(LVM_GETITEMRECT, 0x100E);
        assert_eq!(LVIR_BOUNDS, 0);
        assert_eq!(LVIR_ICON, 1);
        assert_eq!(LVIR_LABEL, 2);
        assert_eq!(LVIR_SELECTBOUNDS, 3);
        assert_eq!(LVS_EX_BORDERSELECT, 0x0000_8000);
        assert_eq!(LVS_EX_DIFF_BIT_0X2000, 0x0000_2000);
        assert_eq!(rect_center_x(72, 144), 108);
        assert_eq!(rect_center_x(0, 72), 36);
        assert_eq!(rect_center_x(57, 129), 93);
        assert_eq!(rect_center_x(58, 131), 94);

        // Shadow decision: desktop bit OR SPI setting OR registry value.
        assert!(should_enable_shadow_text(true, false, None));
        assert!(should_enable_shadow_text(false, true, None));
        assert!(should_enable_shadow_text(false, false, Some(true)));
        assert!(!should_enable_shadow_text(false, false, Some(false)));
        assert!(!should_enable_shadow_text(false, false, None));
    }

    #[test]
    fn grid_shift_geometry_and_left_safety() {
        // Left shift: view keeps host width (columns unchanged), host clips.
        assert_eq!(grid_shifted_view_geometry(400, 0), (0, 400));
        assert_eq!(grid_shifted_view_geometry(400, -6), (-6, 400));
        // Right shift: width is trimmed so the view stays inside the host.
        assert_eq!(grid_shifted_view_geometry(400, 5), (5, 395));
        // Degenerate sizes always yield a positive width.
        assert_eq!(grid_shifted_view_geometry(0, 0), (0, 1));
        assert_eq!(grid_shifted_view_geometry(4, 5), (5, 1));
        // Left safety (v2.10.5): the leftmost ICON edge must stay inside the
        // host, with up to GRID_LEFT_SOFT_MARGIN_PX (2 px) of transparent
        // cell/bounds padding allowed to overhang.
        assert_eq!(GRID_LEFT_SOFT_MARGIN_PX, 2);
        assert!(grid_shift_left_safe(0, 0));
        assert!(grid_shift_left_safe(5, 0));
        assert!(grid_shift_left_safe(-6, 6));
        assert!(grid_shift_left_safe(-6, 10));
        // Real machine v2.10.4 case: dx=-5 with only 4 px of room was rejected
        // by 1 px before; it must now pass.
        assert!(grid_shift_left_safe(-5, 4));
        // 4 + (-6) = -2 is exactly the soft margin and still allowed;
        // 3 + (-6) = -3 exceeds it and is rejected.
        assert!(grid_shift_left_safe(-6, 4));
        assert!(!grid_shift_left_safe(-6, 3));
        assert!(grid_shift_left_safe(-1, 0));
        assert!(!grid_shift_left_safe(-3, 0));
    }

    #[test]
    fn listview_colour_constants_and_text_contrast() {
        assert_eq!(LVM_GETBKCOLOR, 0x1000);
        assert_eq!(LVM_SETBKCOLOR, 0x1001);
        assert_eq!(LVM_GETTEXTCOLOR, 0x1023);
        assert_eq!(LVM_SETTEXTCOLOR, 0x1024);
        assert_eq!(LVM_GETTEXTBKCOLOR, 0x1025);
        assert_eq!(LVM_SETTEXTBKCOLOR, 0x1026);
        assert_eq!(CLR_NONE, 0xffff_ffff);
        // Real-device desktop colour 0x9a7d2d (RGB 45,125,154) is dark -> white text.
        assert!(is_dark_color(0x009a_7d2d));
        assert_eq!(lv_text_color_for(0x009a_7d2d), 0x00ff_ffff);
        // Light background -> near-black text.
        assert_eq!(lv_text_color_for(0x00ee_f2ee), 0x0018_1818);
        assert_eq!(lv_text_color_for(0x00ff_ffff), 0x0018_1818);
        // Preferred app mode: ForceDark (2) for a dark view, AllowDark (1) otherwise.
        assert_eq!(preferred_app_mode(true), 2);
        assert_eq!(preferred_app_mode(false), 1);
        // Icon size fallback: missing desktop measurement -> 48 DIP default.
        assert_eq!(DEFAULT_DESKTOP_ICON_DIP, 48);
        assert_eq!(zone_icon_size_dip(None, 144), 48);
        assert_eq!(zone_icon_size_dip(Some(72), 144), 48);
        assert_eq!(zone_icon_size_dip(Some(0), 144), 48);
        assert_eq!(zone_icon_size_dip(Some(64), 144), 43);
    }

    #[test]
    fn menu_frame_and_selection_style_helpers() {
        assert!(is_menu_window_class("#32768"));
        assert!(is_menu_window_class(" #32768 "));
        assert!(!is_menu_window_class("SysListView32"));
        // Menu popup style from a real Win11 `#32768` window
        // (WS_POPUP | WS_BORDER | WS_CLIPSIBLINGS | WS_VISIBLE).
        let style = WS_POPUP | WS_BORDER_U32 | WS_CLIPSIBLINGS | WS_VISIBLE;
        let stripped = strip_menu_frame_styles(style);
        assert_eq!(stripped & WS_BORDER_U32, 0);
        assert_eq!(stripped & WS_POPUP, WS_POPUP);
        assert_eq!(stripped & WS_CLIPSIBLINGS, WS_CLIPSIBLINGS);
        assert_eq!(strip_menu_frame_styles(stripped), stripped);
        // v2.10.8: the DWM border colour equals the painted frame ring in dark.
        assert_eq!(menu_border_color(true), 0x002d_2d2d);
        assert_eq!(menu_border_color(true), menu_frame_paint_color(true));
        assert_eq!(menu_border_color(false), 0x00bc_c5b8);
        // v2.10.8: dynamic ring thickness from DPI and rect-client.
        assert_eq!(menu_frame_thickness_px(0, 0, 96), 3);
        assert_eq!(menu_frame_thickness_px(0, 0, 144), 5);
        assert_eq!(menu_frame_thickness_px(6, 6, 144), 5);
        assert_eq!(menu_frame_thickness_px(12, 4, 144), 7);
        assert_eq!(
            menu_frame_thickness_px(100, 100, 144),
            MENU_FRAME_MAX_THICKNESS_PX
        );
        // v2.10.9: the zone's legacy SysListView32 goes back to
        // DarkMode_Explorer / Explorer (native icon brightness); only the
        // DirectUI/header windows keep the items-view theme.
        assert_eq!(
            view_theme_name("SysListView32", true, 0),
            "DarkMode_Explorer"
        );
        assert_eq!(
            view_theme_name("SysHeader32", true, 0),
            "DarkMode_ItemsView"
        );
        assert_eq!(
            view_theme_name("DirectUIHWND", true, 0),
            "DarkMode_ItemsView"
        );
        assert_eq!(
            view_theme_name("SHELLDLL_DefView", true, 0),
            "DarkMode_Explorer"
        );
        assert_eq!(view_theme_name("SysListView32", false, 0), "Explorer");
        assert_eq!(view_theme_name("SHELLDLL_DefView", false, 0), "Explorer");
        assert_eq!(view_theme_name("DirectUIHWND", false, 0), "ItemsView");
        assert_eq!(
            view_theme_name("SysListView32", true, 1),
            "DarkMode_Explorer"
        );
        assert!(!is_items_view_class("SysListView32"));
        assert!(is_items_view_class("SysHeader32"));
        // v2.10.8: internal-drag helpers.
        assert!(is_begin_drag_notification(LVN_BEGINDRAG_CODE));
        assert!(!is_begin_drag_notification(-189));
        assert_eq!(
            internal_drag_effect(DROPEFFECT_MOVE_U32 | DROPEFFECT_COPY_U32),
            DROPEFFECT_MOVE_U32
        );
        assert_eq!(
            internal_drag_effect(DROPEFFECT_COPY_U32),
            DROPEFFECT_COPY_U32
        );
        assert_eq!(internal_drag_effect(0), 0);
        let mut px = vec![100, 150, 200, 255];
        scale_drag_ghost_pixels(&mut px, DRAG_GHOST_ALPHA_PERCENT);
        assert_eq!(DRAG_GHOST_ALPHA_PERCENT, 65);
        assert_eq!(px, vec![65, 98, 130, 166]);
        // v2.10.7 menu frame paint helpers.
        assert_eq!(MENU_NCPAINT_THICKNESS_PX, 2);
        assert_eq!(menu_frame_paint_color(true), 0x002d_2d2d);
        assert_eq!(menu_frame_paint_color(false), 0x00bc_c5b8);
        assert_eq!(menu_dark_fill_color(), 0x0020_2020);
        assert_eq!(
            menu_frame_bands(200, 300, 2),
            [
                (0, 0, 200, 2),
                (0, 298, 200, 300),
                (0, 2, 2, 298),
                (198, 2, 200, 298)
            ]
        );
        // Degenerate sizes / thickness are clamped, never inverted.
        assert_eq!(menu_frame_bands(0, 300, 2), [(0, 0, 0, 0); 4]);
        assert_eq!(
            menu_frame_bands(3, 3, 99),
            [(0, 0, 3, 1), (0, 2, 3, 3), (0, 1, 1, 2), (2, 1, 3, 2)]
        );
        // Selection style: LVS_SHOWSELALWAYS (0x8) set, others kept (v2.10.7).
        let lv = 0x5000_0001u32; // WS_CHILD | WS_VISIBLE | LVS_SINGLESEL
        assert!(!has_show_sel_always(lv));
        let fixed = ensure_show_sel_always(lv);
        assert!(has_show_sel_always(fixed));
        assert_eq!(fixed, 0x5000_0009);
        assert_eq!(ensure_show_sel_always(0x5000_0009), 0x5000_0009);
        // Blur clearing: transient NULL focus and own-tree focus never clear;
        // a genuine move to another window does.
        assert!(!should_clear_selection_on_blur(true, false, false));
        assert!(!should_clear_selection_on_blur(false, true, false));
        assert!(!should_clear_selection_on_blur(false, false, true));
        assert!(should_clear_selection_on_blur(false, false, false));
    }

    #[test]
    fn v2109_selection_highlight_and_drag_ghost_helpers() {
        // v2.10.12 fill: COLORREF 0x00ff_ebcd -> R=205,G=235,B=255 (light blue).
        assert_eq!(colorref_to_rgb(SELECTION_FILL_COLOR), (205, 235, 255));
        let px = premultiplied_bgra(SELECTION_FILL_COLOR, 255);
        assert_eq!(px, [0xff, 0xeb, 0xcd, 255]);
        let half = premultiplied_bgra(SELECTION_FILL_COLOR, 128);
        assert_eq!(half[3], 128);
        assert!((i32::from(half[2]) - 103).abs() <= 1); // R 205*128/255≈103
        assert!((i32::from(half[1]) - 118).abs() <= 1); // G 235*128/255≈118
        assert!((i32::from(half[0]) - 128).abs() <= 1); // B 255*128/255≈128
                                                        // Border/fill/radius scale with DPI.
        assert_eq!(selection_border_px(96), 1);
        assert_eq!(selection_border_px(144), 2);
        assert_eq!(selection_corner_px(96), 4);
        assert_eq!(selection_corner_px(144), 6);
        assert_eq!(selection_padding_px(144), 6);
        assert_eq!(selection_shadow_offset_px(96), 1);
        assert_eq!(selection_shadow_offset_px(144), 2);
        // Selection box: LVIR_SELECTBOUNDS wins, else icon ∪ label, inflated.
        assert_eq!(
            selection_box((10, 10, 110, 130), (20, 20, 92, 92), (15, 100, 105, 125), 6),
            (4, 4, 116, 136)
        );
        assert_eq!(
            selection_box((0, 0, 0, 0), (20, 20, 92, 92), (15, 100, 105, 125), 6),
            (9, 14, 111, 131)
        );
        assert_eq!(
            selection_box((0, 0, 0, 0), (20, 20, 92, 92), (0, 0, 0, 0), 4),
            (16, 16, 96, 96)
        );
        assert_eq!(
            selection_box((0, 0, 0, 0), (0, 0, 0, 0), (0, 0, 0, 0), 4),
            (-4, -4, 4, 4)
        );
        // Drag ghost edge: on-screen icon rect beats a larger image list.
        assert_eq!(drag_ghost_target_px(Some((72, 72)), Some(96), 144), 72);
        assert_eq!(drag_ghost_target_px(Some((72, 72)), Some(256), 144), 72);
        assert_eq!(drag_ghost_target_px(Some((48, 48)), Some(72), 144), 48);
        assert_eq!(drag_ghost_target_px(None, Some(256), 144), 256);
        assert_eq!(drag_ghost_target_px(None, None, 144), 72);
        assert_eq!(drag_ghost_target_px(None, None, 96), 48);
        assert_eq!(drag_ghost_target_px(Some((0, 0)), None, 144), 72);
        assert_eq!(drag_ghost_target_px(Some((4096, 4096)), None, 144), 72);
    }

    #[test]
    fn v21010_selection_blend_is_lighter_than_zone_and_channels_not_swapped() {
        let base = colorref_to_rgb(ZONE_BASE_COLOR_REF);
        assert_eq!(base, (45, 125, 154));
        let fill_rgb = colorref_to_rgb(SELECTION_FILL_COLOR);
        assert_eq!(fill_rgb, (205, 235, 255));
        let blended = blend_over(fill_rgb, SELECTION_FILL_ALPHA, base);
        // v2.10.12: RGBA(205,235,255,0.28) over #2d7c9a ≈ (90, 156, 182) #5a9cb6.
        assert!(
            (i32::from(blended.0) - 90).abs() <= 2,
            "blended={blended:?}"
        );
        assert!(
            (i32::from(blended.1) - 156).abs() <= 2,
            "blended={blended:?}"
        );
        assert!(
            (i32::from(blended.2) - 182).abs() <= 2,
            "blended={blended:?}"
        );
        assert!(
            luma_rgb(blended) - luma_rgb(base) >= 25.0,
            "blended luma {} base {}",
            luma_rgb(blended),
            luma_rgb(base)
        );
        // BGRA byte order of the premultiplied fill: B is largest, then G, then R.
        let pre = premultiplied_bgra(SELECTION_FILL_COLOR, SELECTION_FILL_ALPHA);
        assert_eq!(pre[3], SELECTION_FILL_ALPHA);
        assert!(pre[0] > pre[1] && pre[1] > pre[2], "premultiplied={pre:?}");
        // The AlphaBlend-failure fallback must be the same light blue, never dark.
        let fb_fill = selection_fallback_fill_over(ZONE_BASE_COLOR_REF);
        let fb_rgb = colorref_to_rgb(fb_fill);
        assert!((i32::from(fb_rgb.0) - 90).abs() <= 2, "fb={fb_rgb:?}");
        assert!((i32::from(fb_rgb.1) - 156).abs() <= 2, "fb={fb_rgb:?}");
        assert!((i32::from(fb_rgb.2) - 182).abs() <= 2, "fb={fb_rgb:?}");
        assert!(luma_rgb(fb_rgb) - luma_rgb(base) >= 25.0);
        let fb_border = colorref_to_rgb(selection_fallback_border_over(ZONE_BASE_COLOR_REF));
        // v2.10.14: the border alpha is 0 (outer border removed), so the
        // fallback border helper collapses to the background colour.
        assert_eq!(colorref_to_rgb(SELECTION_BORDER_COLOR), (195, 230, 255));
        assert_eq!(SELECTION_BORDER_ALPHA, 0);
        assert_eq!(fb_border, base);
        // Selection box pixels: inside fill, transparent corners, and with
        // border alpha 0 the top edge is the same translucent fill (no ring).
        let corner = selection_corner_px(144);
        let border_px = selection_border_px(144);
        let fill = premultiplied_bgra(SELECTION_FILL_COLOR, SELECTION_FILL_ALPHA);
        let border = premultiplied_bgra(SELECTION_BORDER_COLOR, SELECTION_BORDER_ALPHA);
        assert_eq!(border[3], 0);
        let pixels = selection_box_pixels(120, 140, corner, border_px, fill, border);
        assert_eq!(pixels.len(), 120 * 140 * 4);
        let at = |x: usize, y: usize| -> [u8; 4] {
            let o = (y * 120 + x) * 4;
            [pixels[o], pixels[o + 1], pixels[o + 2], pixels[o + 3]]
        };
        // Transparent rounded corner (outside the arc).
        assert_eq!(at(0, 0), [0, 0, 0, 0]);
        // Top edge, centre column → fill only, no separate border ring.
        assert_eq!(at(60, 0), fill);
        // Interior → translucent fill.
        assert_eq!(at(60, 70), fill);
        // Bottom-right corner outside the arc stays fully transparent.
        assert_eq!(at(119, 139), [0, 0, 0, 0]);
        // Degenerate sizes never panic.
        assert!(selection_box_pixels(0, 10, 6, 2, fill, border).is_empty());
    }

    #[test]
    fn v21010_drag_ghost_alpha_composition_and_resize_have_no_white_box() {
        // 2×2 icon: top-left opaque red, top-right opaque blue, bottom row
        // alpha-only geometry (mask says transparent on the bottom-left).
        let color = vec![
            0, 0, 255, 255, // BGR(A) red, alpha 255
            255, 0, 0, 255, // blue
            255, 255, 255, 0, // zero alpha -> transparent
            0, 255, 0, 128, // half alpha green
        ];
        let composed = compose_icon_premultiplied_bgra(&color, 2, 2, None, 0);
        assert_eq!(composed.len(), 16);
        assert_eq!(&composed[0..4], &[0, 0, 255, 255]); // red premultiplied
        assert_eq!(&composed[4..8], &[255, 0, 0, 255]); // blue
        assert_eq!(&composed[8..12], &[0, 0, 0, 0]); // zero alpha stays 0
        assert_eq!(composed[12], 0); // B 0*128/255
        assert_eq!(composed[13], 128); // G 255*128/255
        assert_eq!(composed[14], 0);
        assert_eq!(composed[15], 128);
        // Resize to 4×4 then apply 65% ghost opacity: transparent pixels stay 0,
        // opaque pixels get scaled on all four channels (no opaque white box).
        let mut resized = resize_premultiplied_bgra(&composed, 2, 2, 4);
        assert_eq!(resized.len(), 64);
        scale_drag_ghost_pixels(&mut resized, DRAG_GHOST_ALPHA_PERCENT);
        for px in resized.chunks_exact(4) {
            if px[3] == 0 {
                assert_eq!(px, [0, 0, 0, 0]);
            }
        }
        // Top-left corner sample is the red pixel at 65% alpha≈166.
        assert_eq!(&resized[0..4], &[0, 0, 166, 166]);
        // All-zero source stays fully transparent.
        let zero = compose_icon_premultiplied_bgra(&vec![0u8; 16], 2, 2, None, 0);
        assert!(zero.iter().all(|b| *b == 0));
        // Mask-derived alpha: when the colour bitmap has no alpha channel,
        // mask bit 1 = transparent, bit 0 = opaque.
        let mut color_no_alpha = vec![
            255, 255, 255, 0, // white paper, alpha 0
            255, 255, 255, 0, 10, 20, 30, 0, // some colour, alpha 0
            10, 20, 30, 0,
        ];
        // 2×2 mask, stride 4: row0 = 0b10 (pixel0 transparent, pixel1 opaque),
        // row1 = 0b00 (both opaque).
        let mask = vec![0b1000_0000u8, 0, 0, 0, 0, 0, 0, 0];
        let masked = compose_icon_premultiplied_bgra(&color_no_alpha, 2, 2, Some(&mask), 4);
        assert_eq!(&masked[0..4], &[0, 0, 0, 0]);
        assert_eq!(&masked[4..8], &[255, 255, 255, 255]);
        assert_eq!(&masked[8..12], &[10, 20, 30, 255]);
        color_no_alpha[0] = 10; // silence unused-mut if refactored
    }

    #[test]
    fn v21010_nm_custom_draw_info_matches_commctrl_x64_layout() {
        #[cfg(target_pointer_width = "64")]
        {
            use std::mem::{offset_of, size_of};
            assert_eq!(size_of::<NmCustomDrawInfo>(), 80);
            assert_eq!(offset_of!(NmCustomDrawInfo, hwnd_from), 0);
            assert_eq!(offset_of!(NmCustomDrawInfo, id_from), 8);
            assert_eq!(offset_of!(NmCustomDrawInfo, code), 16);
            assert_eq!(offset_of!(NmCustomDrawInfo, draw_stage), 24);
            assert_eq!(offset_of!(NmCustomDrawInfo, hdc), 32);
            assert_eq!(offset_of!(NmCustomDrawInfo, rc_left), 40);
            assert_eq!(offset_of!(NmCustomDrawInfo, rc_top), 44);
            assert_eq!(offset_of!(NmCustomDrawInfo, rc_right), 48);
            assert_eq!(offset_of!(NmCustomDrawInfo, rc_bottom), 52);
            assert_eq!(offset_of!(NmCustomDrawInfo, item_spec), 56);
            assert_eq!(offset_of!(NmCustomDrawInfo, item_state), 64);
            assert_eq!(offset_of!(NmCustomDrawInfo, item_lparam), 72);
        }
    }

    #[test]
    fn v21012_customdraw_constants_match_commctrl_and_are_not_swapped() {
        // Regression for the two wrong constants that kept v2.10.9–v2.10.11
        // from ever running the custom-draw branch on the real machine:
        // CDRF_NOTIFYITEMDRAW is 0x20 (32), NOT 0x10 (that is NOTIFYPOSTPAINT);
        // CDIS_SELECTED is 0x1, NOT 0x2 (that is CDIS_GRAYED).
        assert_eq!(CDRF_NOTIFYITEMDRAW, 0x20);
        assert_eq!(CDRF_NOTIFYITEMDRAW, 32);
        assert_eq!(CDRF_NOTIFYPOSTPAINT, 0x10);
        assert_ne!(CDRF_NOTIFYITEMDRAW, CDRF_NOTIFYPOSTPAINT);
        assert_eq!(CDIS_SELECTED, 0x1);
        assert_eq!(CDIS_GRAYED, 0x2);
        assert_ne!(CDIS_SELECTED, CDIS_GRAYED);
        assert_eq!(CDIS_FOCUS, 0x10);
        assert_eq!(LVIS_SELECTED, 0x2);
        assert_eq!(LVM_GETITEMSTATE, 0x102C);
        assert_eq!(CDDS_PREPAINT, 0x1);
        assert_eq!(CDDS_ITEMPREPAINT, 0x0001_0001);
        assert_eq!(CDRF_SKIPDEFAULT, 0x4);
        // The two numbers must not look alike: item state vs list view state.
        assert_ne!(CDIS_SELECTED, LVIS_SELECTED);
        assert_eq!(NM_CUSTOMDRAW_CODE, -12);
    }

    #[test]
    fn v21012_soft_label_shadow_is_gentle_feathered_and_not_dead_black() {
        // Opacity sits in the restrained 0.28–0.38 window.
        assert_eq!(LABEL_SHADOW_ALPHA_SOFT, 84);
        assert!((71..=97).contains(&LABEL_SHADOW_ALPHA_SOFT));
        // Materialised over the #2d7c9a zone base: RGB(30, 84, 103) — a soft
        // grey-blue shadow, NOT the dead-black #0d232b of v2.10.11.
        let base = colorref_to_rgb(ZONE_BASE_COLOR_REF);
        let composited = blend_over((0, 0, 0), LABEL_SHADOW_ALPHA_SOFT, base);
        assert_eq!(composited, (30, 84, 103));
        let base_luma = luma_rgb(base);
        let shadow_luma = luma_rgb(composited);
        assert!(shadow_luma > base_luma * 0.55, "too dark: {shadow_luma}");
        assert!(shadow_luma < base_luma * 0.80, "too faint: {shadow_luma}");
        let legacy_luma = luma_rgb(colorref_to_rgb(LEGACY_HARD_TEXT_SHADOW_COLOR));
        assert!(shadow_luma > legacy_luma + 15.0);
        assert_ne!(
            text_shadow_color_over(ZONE_BASE_COLOR_REF, LABEL_SHADOW_ALPHA_SOFT),
            LEGACY_HARD_TEXT_SHADOW_COLOR
        );
        // Vertical-only 1 DIP offset: no right-hand ghost.
        assert_eq!(LABEL_SHADOW_DX_DIP, 0);
        assert_eq!(LABEL_SHADOW_DY_DIP, 1);
        assert_eq!(selection_shadow_offset_px(96), 1);
        assert_eq!(selection_shadow_offset_px(144), 2);
        // 3×3 binomial feathering of a single covered pixel (5×5 mask, centre).
        let mut dot = vec![0u8; 25];
        dot[2 * 5 + 2] = 255;
        let blurred = blur_coverage_3x3(&dot, 5, 5);
        assert_eq!(blurred.len(), 25);
        assert_eq!(blurred[2 * 5 + 2], 64); // centre weight 4/16
        assert_eq!(blurred[2 * 5 + 1], 32); // orthogonal weight 2/16
        assert_eq!(blurred[1 * 5 + 1], 16); // diagonal weight 1/16
        assert_eq!(blurred[0], 0);
        // Premultiplied shadow: black RGB with alpha = coverage × alpha / 255,
        // never above LABEL_SHADOW_ALPHA_SOFT.
        let bgra = soft_shadow_bgra(&blurred, LABEL_SHADOW_ALPHA_SOFT);
        assert_eq!(bgra.len(), 25 * 4);
        let center = &bgra[(2 * 5 + 2) * 4..(2 * 5 + 2) * 4 + 4];
        assert_eq!(&center[..3], &[0, 0, 0]);
        assert_eq!(center[3], 21); // 64 × 84 / 255 ≈ 21 (≈8% alpha)
        assert!(bgra
            .chunks_exact(4)
            .all(|p| p[3] <= LABEL_SHADOW_ALPHA_SOFT));
        // A solid 5×5 mask reaches exactly the configured soft alpha in its
        // interior; the border feathers toward zero at the bitmap edge.
        let solid = vec![255u8; 25];
        let blurred_solid = blur_coverage_3x3(&solid, 5, 5);
        assert_eq!(blurred_solid[2 * 5 + 2], 255);
        assert!(blurred_solid[0] < 255 && blurred_solid[0] > 0);
        let bgra_solid = soft_shadow_bgra(&blurred_solid, LABEL_SHADOW_ALPHA_SOFT);
        assert_eq!(bgra_solid[(2 * 5 + 2) * 4 + 3], LABEL_SHADOW_ALPHA_SOFT);
        assert!(bgra_solid
            .chunks_exact(4)
            .all(|p| p[3] <= LABEL_SHADOW_ALPHA_SOFT));
        // No four-sided outline: a horizontal 1-px line's feather spreads only
        // one pixel up and one pixel down (blur radius 1), nothing further.
        let mut line = vec![0u8; 7 * 5];
        for x in 0..7 {
            line[2 * 7 + x] = 255;
        }
        let blurred_line = blur_coverage_3x3(&line, 7, 5);
        assert!(blurred_line[0 * 7 + 3] == 0); // two rows above: untouched
        assert!(blurred_line[1 * 7 + 3] > 0 && blurred_line[1 * 7 + 3] < 255);
        assert_eq!(blurred_line[2 * 7 + 3], 128); // 1-px line: half weight
        assert!(blurred_line[3 * 7 + 3] > 0 && blurred_line[3 * 7 + 3] < 255);
        assert!(blurred_line[4 * 7 + 3] == 0); // two rows below: untouched
                                               // Degenerate inputs never panic.
        assert!(blur_coverage_3x3(&[], 0, 0).is_empty());
        assert!(blur_coverage_3x3(&[1, 2, 3], 2, 2).is_empty());
    }

    #[test]
    fn lvitem_layout_matches_commctrl_on_x64() {
        let item = LvItemW::clear_all_selection();
        assert_eq!(item.item, -1);
        assert_eq!(item.state, 0);
        assert_eq!(item.state_mask, LVIS_SELECTED_BIT | LVIS_FOCUSED_BIT);
        assert_eq!(item.state_mask, 0x3);
        assert_eq!(item.mask, 0);
        assert_eq!(LVM_SETITEMSTATE_MSG, 0x102b);
        assert_eq!(LVM_GETSELECTEDCOUNT_MSG, 0x1032);
        let query = LvItemW::image_query(7);
        assert_eq!(query.mask, LVIF_IMAGE_U32);
        assert_eq!(query.item, 7);
        #[cfg(target_pointer_width = "64")]
        {
            use std::mem::{offset_of, size_of};
            // commctrl.h LVITEMW (x64, Win32 SDK / mingw-w64).
            assert_eq!(size_of::<LvItemW>(), 88);
            assert_eq!(offset_of!(LvItemW, mask), 0);
            assert_eq!(offset_of!(LvItemW, item), 4);
            assert_eq!(offset_of!(LvItemW, sub_item), 8);
            assert_eq!(offset_of!(LvItemW, state), 12);
            assert_eq!(offset_of!(LvItemW, state_mask), 16);
            assert_eq!(offset_of!(LvItemW, text), 24);
            assert_eq!(offset_of!(LvItemW, text_len), 32);
            assert_eq!(offset_of!(LvItemW, image), 36);
            assert_eq!(offset_of!(LvItemW, param), 40);
            assert_eq!(offset_of!(LvItemW, indent), 48);
            assert_eq!(offset_of!(LvItemW, group_id), 52);
            assert_eq!(offset_of!(LvItemW, columns), 56);
            assert_eq!(offset_of!(LvItemW, column_ptrs), 64);
            assert_eq!(offset_of!(LvItemW, col_fmt), 72);
            assert_eq!(offset_of!(LvItemW, group), 80);
        }
    }

    #[test]
    fn v21013_selection_is_single_source_and_never_all_box() {
        // Hard gate: LVM_GETSELECTEDCOUNT == 0 → no box, even when the stale
        // uItemState flag and the per-item query both claim "selected".
        for drawn in 0..8 {
            let d = decide_selection_box(12, 0, true, true, drawn);
            assert!(!d.draw_box, "sel_count=0 must never draw a box");
            assert!(!d.guard_tripped);
        }
        // Unselected item: never a box, even with uItemState claiming selected
        // (the v2.10.12 all-box trigger) as long as the query says no.
        for sel_count in [0, 1, 2, 11] {
            let d = decide_selection_box(12, sel_count, true, false, 0);
            assert!(!d.draw_box, "unselected item must never get a box");
            assert!(!d.guard_tripped);
        }
        // The single selected item DOES get its box (query=yes, count=1).
        let d = decide_selection_box(12, 1, false, true, 0);
        assert!(d.draw_box);
        assert!(!d.guard_tripped);
        let d = decide_selection_box(12, 1, true, true, 0);
        assert!(d.draw_box);
        assert!(!d.guard_tripped);
        // uItemState alone never creates a box.
        let d = decide_selection_box(12, 1, true, false, 0);
        assert!(!d.draw_box);
        // All-box fuse: a pass that wants to box more items than
        // LVM_GETSELECTEDCOUNT admits trips on the (sel_count+1)-th box.
        let d = decide_selection_box(12, 1, true, true, 1);
        assert!(!d.draw_box);
        assert!(d.guard_tripped, "second box with sel_count=1 must trip");
        // Drawn boxes == total_items with sel_count < total_items → guarded.
        let d = decide_selection_box(4, 3, true, true, 3);
        assert!(!d.draw_box);
        assert!(d.guard_tripped);
        // Genuinely all selected (sel_count == total_items) stays allowed.
        let d = decide_selection_box(10, 10, true, true, 9);
        assert!(d.draw_box);
        assert!(!d.guard_tripped);
        // Small zones (< 4 items) are not fussed over by the fuse.
        let d = decide_selection_box(3, 1, true, true, 2);
        assert!(d.draw_box);
        assert!(!d.guard_tripped);
        // Constants are the verified commctrl.h values.
        assert_eq!(LVM_GETITEMCOUNT, 0x1004);
        assert_eq!(LVM_GETSELECTEDCOUNT_MSG, 0x1032);
        assert_eq!(LVM_GETITEMSTATE, 0x102C);
        assert_eq!(LVIS_SELECTED, 0x0002);
        assert_eq!(LVM_HITTEST, 0x1012);
        assert_ne!(LVM_HITTEST, 0x1011); // LVM_GETSTRINGWIDTHW
    }

    #[test]
    fn v21013_soft_shadow_bitmap_is_strictly_zero_outside_glyphs_and_never_a_box() {
        // Empty coverage → every BGRA byte strictly zero (RGBA 0,0,0,0):
        // the scratch DIB leaves no background colour / box residue.
        let empty_cov = vec![0u8; 8 * 5];
        let empty_blur = blur_coverage_3x3(&empty_cov, 8, 5);
        let empty = soft_shadow_bgra(&empty_blur, LABEL_SHADOW_ALPHA_SOFT);
        assert_eq!(empty.len(), 8 * 5 * 4);
        assert!(empty.chunks_exact(4).all(|p| p == [0, 0, 0, 0]));
        // One glyph pixel at the centre of a 9×7 label mask: the feather halo
        // reaches only its 3×3 neighbourhood. Everything outside is exactly
        // [0,0,0,0] — no grey rectangle, no frame on any edge.
        let (w, h) = (9usize, 7usize);
        let mut cov = vec![0u8; w * h];
        cov[3 * w + 4] = 255;
        let blurred = blur_coverage_3x3(&cov, w, h);
        let shadow = soft_shadow_bgra(&blurred, LABEL_SHADOW_ALPHA_SOFT);
        assert_eq!(shadow.len(), w * h * 4);
        let at = |x: usize, y: usize| -> [u8; 4] {
            let o = (y * w + x) * 4;
            [shadow[o], shadow[o + 1], shadow[o + 2], shadow[o + 3]]
        };
        for y in 0..h {
            for x in 0..w {
                let px = at(x, y);
                // Colour channels are always premultiplied black: blur never
                // turns a clear pixel into a grey block.
                assert_eq!(&px[..3], &[0, 0, 0], "pixel ({x},{y}) colour");
                let outside = (x as i32 - 4).abs() > 1 || (y as i32 - 3).abs() > 1;
                if outside {
                    assert_eq!(
                        px,
                        [0, 0, 0, 0],
                        "pixel ({x},{y}) outside the glyph halo must be strictly transparent"
                    );
                }
                assert!(px[3] <= LABEL_SHADOW_ALPHA_SOFT);
            }
        }
        // The four edges / corners of the scratch bitmap stay zero → no frame.
        for x in 0..w {
            assert_eq!(at(x, 0), [0, 0, 0, 0]);
            assert_eq!(at(x, h - 1), [0, 0, 0, 0]);
        }
        for y in 0..h {
            assert_eq!(at(0, y), [0, 0, 0, 0]);
            assert_eq!(at(w - 1, y), [0, 0, 0, 0]);
        }
        // The glyph itself still casts its gentle shadow, straight down 1 DIP.
        assert!(at(4, 3)[3] > 0);
        assert_eq!(LABEL_SHADOW_DX_DIP, 0);
        assert_eq!(LABEL_SHADOW_DY_DIP, 1);
    }

    #[test]
    fn v21014_icon_is_centered_at_native_square_size_never_stretched() {
        // The real-machine LVIR_ICON rect is a wide cell (115×72 at 144 DPI);
        // drawing a 72×72 image-list icon must stay 72×72 centred inside it.
        assert_eq!(center_icon_in_rect((10, 10, 125, 82), 72, 72), (31, 10, 72, 72));
        assert_eq!(center_icon_in_rect((0, 0, 120, 72), 72, 72), (24, 0, 72, 72));
        assert_eq!(center_icon_in_rect((10, 10, 82, 82), 72, 72), (10, 10, 72, 72));
        // Wider than tall cell at 96 DPI: 48×48 stays 48×48.
        assert_eq!(center_icon_in_rect((5, 5, 88, 53), 48, 48), (22, 5, 48, 48));
        // Never stretches: output width equals height for a square icon.
        let (_, _, w, h) = center_icon_in_rect((0, 0, 200, 90), 72, 72);
        assert_eq!(w, h);
        assert_eq!(w, 72);
        // Oversized image fits proportionally inside a smaller rect.
        assert_eq!(center_icon_in_rect((0, 0, 40, 40), 72, 72), (0, 0, 40, 40));
        assert_eq!(center_icon_in_rect((0, 0, 60, 30), 72, 72), (15, 0, 30, 30));
        // Degenerate inputs return the rect unchanged (as x, y, w, h).
        assert_eq!(center_icon_in_rect((10, 20, 10, 20), 72, 72), (10, 20, 0, 0));
        assert_eq!(center_icon_in_rect((10, 10, 82, 82), 0, 0), (10, 10, 72, 72));
        // The draw style is ILD_TRANSPARENT (1), never ILD_NORMAL (0).
        assert_eq!(ILD_TRANSPARENT_STYLE, 0x0001);
        assert_ne!(ILD_TRANSPARENT_STYLE, 0);
    }

    #[test]
    fn v21014_selection_has_no_outer_border_but_keeps_rounded_fill() {
        assert_eq!(SELECTION_BORDER_ALPHA, 0);
        let corner = selection_corner_px(144);
        let border_px = selection_border_px(144);
        let fill = premultiplied_bgra(SELECTION_FILL_COLOR, SELECTION_FILL_ALPHA);
        let border = premultiplied_bgra(SELECTION_BORDER_COLOR, SELECTION_BORDER_ALPHA);
        let (w, h) = (120usize, 140usize);
        let pixels = selection_box_pixels(w, h, corner, border_px, fill, border);
        let at = |x: usize, y: usize| -> [u8; 4] {
            let o = (y * w + x) * 4;
            [pixels[o], pixels[o + 1], pixels[o + 2], pixels[o + 3]]
        };
        // Every non-transparent pixel is the fill — no border ring anywhere.
        for y in 0..h {
            for x in 0..w {
                let px = at(x, y);
                assert!(
                    px == [0, 0, 0, 0] || px == fill,
                    "unexpected border/pixel at ({x},{y}): {px:?}"
                );
            }
        }
        // The four edge centres are fill (not a distinct border colour).
        assert_eq!(at(w / 2, 0), fill);
        assert_eq!(at(w / 2, h - 1), fill);
        assert_eq!(at(0, h / 2), fill);
        assert_eq!(at(w - 1, h / 2), fill);
        // Corners stay rounded-transparent, interior fill.
        assert_eq!(at(0, 0), [0, 0, 0, 0]);
        assert_eq!(at(w / 2, h / 2), fill);
        // Even if a non-zero border_px is passed, alpha 0 means no ring.
        let border_px_big = selection_border_px(144).max(1);
        assert_eq!(border_px_big, 2);
    }

    #[test]
    fn v21014_internal_drop_swap_and_client_coords_are_deterministic() {
        // ScreenToClient math in physical pixels (144 DPI changes nothing).
        assert_eq!(screen_to_client_point((1440, 960), (100, 200)), (1340, 760));
        assert_eq!(screen_to_client_point((100, 200), (100, 200)), (0, 0));
        assert!(local_point_inside_client((0, 0), (400, 300)));
        assert!(local_point_inside_client((399, 299), (400, 300)));
        assert!(!local_point_inside_client((-1, 10), (400, 300)));
        assert!(!local_point_inside_client((400, 10), (400, 300)));
        // Hovering another item swaps their exact LVM_GETITEMPOSITION slots.
        let swap = plan_internal_drop(
            1,
            Some((100, 20)),
            Some((3, (300, 20))),
            (320, 30),
            (100, 90),
            (800, 600),
        );
        assert_eq!(
            swap,
            vec![
                ItemMove { item: 1, x: 300, y: 20 },
                ItemMove { item: 3, x: 100, y: 20 },
            ]
        );
        // Dropping onto the dragged item itself moves nothing.
        assert!(plan_internal_drop(
            1,
            Some((100, 20)),
            Some((1, (100, 20))),
            (110, 30),
            (100, 90),
            (800, 600),
        )
        .is_empty());
        // Empty area: cell centred under the local drop point.
        let place = plan_internal_drop(2, Some((0, 0)), None, (200, 100), (100, 90), (400, 300));
        assert_eq!(place, vec![ItemMove { item: 2, x: 150, y: 55 }]);
        // Clamped inside the client rect (never negative / off-client).
        assert_eq!(
            plan_internal_drop(2, Some((0, 0)), None, (10, 10), (100, 90), (400, 300)),
            vec![ItemMove { item: 2, x: 0, y: 0 }]
        );
        assert_eq!(
            plan_internal_drop(2, Some((0, 0)), None, (395, 295), (100, 90), (400, 300)),
            vec![ItemMove { item: 2, x: 300, y: 210 }]
        );
        // Missing dragged item or position → nothing.
        assert!(plan_internal_drop(-1, None, None, (1, 1), (10, 10), (100, 100)).is_empty());
        assert!(plan_internal_drop(1, None, None, (1, 1), (10, 10), (100, 100)).is_empty());
        // LVM_SETITEMPOSITION lParam packs LOWORD=x, HIWORD=y.
        assert_eq!(pack_item_position(300, 20) as u32, 0x0014_012c);
        assert_eq!(pack_item_position(0, 0) as usize, 0);
        // Ghost edge: 48 DIP × 150% = 72 px at 144 DPI.
        assert_eq!(drag_ghost_dpi_px(144), 72);
        assert_eq!(drag_ghost_dpi_px(96), 48);
        assert_eq!(drag_ghost_target_px(Some((115, 72)), Some(48), 144), 72);
        assert_eq!(drag_ghost_target_px(None, None, 144), 72);
        // v2.10.17: no colour key any more — CLR_NONE selects the 32bpp
        // premultiplied alpha channel (no magenta fringe can exist).
        assert_eq!(DRAG_IMAGE_COLOR_KEY, 0xffff_ffff);
        assert_eq!(DRAG_IMAGE_COLOR_KEY, 0xffff_ffffu32);
    }

    #[test]
    fn v21015_hover_fill_is_lighter_than_base_and_dimmer_than_selection() {
        // Constants locked against commctrl.h.
        assert_eq!(CDIS_HOT, 0x0040);
        assert_eq!(LVM_GETHOTITEM, 0x103D);
        assert_eq!(LVM_GETHOTITEM, 4157);
        assert_eq!(LVM_SETHOTITEM, 0x103C);
        assert_eq!(LVM_GETHOTITEM, LVM_SETHOTITEM + 1);
        assert_eq!(WM_MOUSELEAVE, 0x02A3);
        // Hover fill: RGB(215,238,255), alpha 36 = exactly half of selection 71.
        assert_eq!(colorref_to_rgb(HOVER_FILL_COLOR), (215, 238, 255));
        assert_eq!(HOVER_FILL_ALPHA, 36);
        // 36 is ceil(71 / 2) — half of the selection opacity (71 ≈ 28%, 36 ≈ 14%).
        assert_eq!(HOVER_FILL_ALPHA, SELECTION_FILL_ALPHA.div_ceil(2));
        assert!(HOVER_FILL_ALPHA < SELECTION_FILL_ALPHA);
        // Brightness ladder over #2d7c9a: base < hover < selected.
        let base = luma_rgb(colorref_to_rgb(ZONE_BASE_COLOR_REF));
        let hover = fill_luma_over_base(HOVER_FILL_COLOR, HOVER_FILL_ALPHA);
        let selected = fill_luma_over_base(SELECTION_FILL_COLOR, SELECTION_FILL_ALPHA);
        assert!(
            base + 5.0 < hover && hover + 5.0 < selected,
            "luma ladder broken: base={base:.1} hover={hover:.1} selected={selected:.1}"
        );
        // Blended hover pixel ≈ RGB(69,141,168), clearly lighter than the base.
        let base_rgb = colorref_to_rgb(ZONE_BASE_COLOR_REF);
        let mixed = blend_over(colorref_to_rgb(HOVER_FILL_COLOR), HOVER_FILL_ALPHA, base_rgb);
        assert_eq!(mixed, (69, 141, 168));
        // Hover box: same rounded shape as selection, no border ring at all.
        let corner = selection_corner_px(144);
        let fill = premultiplied_bgra(HOVER_FILL_COLOR, HOVER_FILL_ALPHA);
        let (w, h) = (120usize, 140usize);
        let pixels = hover_box_pixels(w, h, corner);
        let at = |x: usize, y: usize| -> [u8; 4] {
            let o = (y * w + x) * 4;
            [pixels[o], pixels[o + 1], pixels[o + 2], pixels[o + 3]]
        };
        for y in 0..h {
            for x in 0..w {
                let px = at(x, y);
                assert!(px == [0, 0, 0, 0] || px == fill, "ring pixel at ({x},{y})");
            }
        }
        assert_eq!(at(0, 0), [0, 0, 0, 0]);
        assert_eq!(at(w / 2, 0), fill);
        assert_eq!(at(w / 2, h / 2), fill);
        assert_eq!(at(w - 1, h / 2), fill);
        // Selection is never hovered; hover gates on hot state/query/tracked.
        assert!(!decide_hover_fill(true, true, true, true));
        assert!(!decide_hover_fill(false, false, false, false));
        assert!(decide_hover_fill(false, true, false, false));
        assert!(decide_hover_fill(false, false, true, false));
        assert!(decide_hover_fill(false, false, false, true));
    }

    #[test]
    fn v21015_drag_ghost_pixels_stats_and_offset_clamp() {
        // 2×2 top-down BGRA: three magenta key pixels + one opaque icon pixel.
        let key = 0x00ff_00ffu32;
        let (kr, kg, kb) = colorref_to_rgb(key);
        let mut px = vec![0u8; 2 * 2 * 4];
        for chunk in px.chunks_exact_mut(4) {
            chunk[0] = kb;
            chunk[1] = kg;
            chunk[2] = kr;
            chunk[3] = 0x00;
        }
        // Memory pixel (row 0, col 1) = opaque red icon pixel (BGRA
        // 0,0,255,255): for a bottom-up 2×2 DIB that is the top-down centre
        // (1,1); for a top-down DIB the centre is memory (row 1, col 1).
        px[4] = 0;
        px[5] = 0;
        px[6] = 255;
        px[7] = 255;
        let (non_key, center) = drag_ghost_pixel_stats(&px, 2, 2, key, false);
        assert_eq!(non_key, 1);
        // Top-down centre for 2×2 is (1,1) (index 3) = magenta key pixel
        // with alpha 0 → ARGB 0x00FF00FF (RGB magenta, alpha 0).
        assert_eq!(center, 0x00FF_00FF);
        // Bottom-up: centre (1,1) reads memory row 0 → (0,1) = the red pixel
        // (BGRA 0,0,255,255) → ARGB 0xFFFF0000.
        let (_, center_bu) = drag_ghost_pixel_stats(&px, 2, 2, key, true);
        assert_eq!(center_bu, 0xFFFF_0000);
        // All-key bitmap → 0 non-key pixels: the caller must fall back native.
        let blank = vec![kb, kg, kr, 0x00].repeat(4);
        assert_eq!(drag_ghost_pixel_stats(&blank, 2, 2, key, false).0, 0);
        // Degenerate / short buffers are empty, never a panic.
        assert_eq!(drag_ghost_pixel_stats(&[], 2, 2, key, false), (0, 0));
        assert_eq!(drag_ghost_pixel_stats(&px, 0, 2, key, false), (0, 0));
        assert_eq!(drag_ghost_pixel_stats(&px[..4], 2, 2, key, false), (0, 0));
        // ptOffset is clamped into [0, px-1]; a 72 px ghost mid-point is (36,36).
        assert_eq!(clamp_drag_ghost_offset((36, 36), 72), (36, 36));
        assert_eq!(clamp_drag_ghost_offset((-5, 200), 72), (0, 71));
        assert_eq!(clamp_drag_ghost_offset((72, 72), 72), (71, 71));
        assert_eq!(clamp_drag_ghost_offset((10, 10), 0), (0, 0));
    }

    #[test]
    fn v21015_selection_and_hover_edges_are_pure_fill_no_ring() {
        // v2.10.15 recheck: the outer ring of the selection/hover rounded rect
        // is the exact same fill as the interior (no darker/lighter border).
        let corner = selection_corner_px(144);
        let fill = premultiplied_bgra(SELECTION_FILL_COLOR, SELECTION_FILL_ALPHA);
        let border = premultiplied_bgra(SELECTION_BORDER_COLOR, SELECTION_BORDER_ALPHA);
        let (w, h) = (120usize, 140usize);
        let pixels = selection_box_pixels(w, h, corner, selection_border_px(144), fill, border);
        let at = |x: usize, y: usize| -> [u8; 4] {
            let o = (y * w + x) * 4;
            [pixels[o], pixels[o + 1], pixels[o + 2], pixels[o + 3]]
        };
        let inner = at(w / 2, h / 2);
        assert_eq!(inner, fill);
        for x in 1..w - 1 {
            let top = at(x, 1);
            let bottom = at(x, h - 2);
            if top != [0, 0, 0, 0] {
                assert_eq!(top, inner, "top edge differs at x={x}");
            }
            if bottom != [0, 0, 0, 0] {
                assert_eq!(bottom, inner, "bottom edge differs at x={x}");
            }
        }
        for y in 1..h - 1 {
            let left = at(1, y);
            let right = at(w - 2, y);
            if left != [0, 0, 0, 0] {
                assert_eq!(left, inner, "left edge differs at y={y}");
            }
            if right != [0, 0, 0, 0] {
                assert_eq!(right, inner, "right edge differs at y={y}");
            }
        }
    }

    #[test]
    fn v21016_drag_ghost_layout_centers_icon_above_two_line_label() {
        // 144 DPI: 72 px icon, 2-line text box below, icon horizontally centred.
        let layout = drag_ghost_layout(72, 144, "VirtualBox");
        assert_eq!(layout.icon_px, 72);
        assert_eq!(layout.icon_y, 0);
        assert_eq!(layout.width, 2 * layout.icon_x + layout.icon_px);
        assert_eq!(layout.font_px, 18); // 12 DIP × 1.5
        assert_eq!(layout.line_h, 24); // 16 DIP × 1.5
        assert_eq!(layout.shadow_px, 2); // 1 DIP × 1.5 rounds to 2
        assert_eq!(layout.text_top, layout.icon_px + 3);
        assert_eq!(layout.text_bottom - layout.text_top, 2 * layout.line_h);
        assert!(layout.text_left < layout.icon_x);
        assert!(layout.text_right > layout.icon_x + layout.icon_px);
        assert_eq!(layout.height, layout.text_bottom + 3);
        // Width does not depend on the label (short labels never shift the icon).
        assert_eq!(layout, drag_ghost_layout(72, 144, ""));
        // 100% DPI: 48 px icon, 12 DIP font = 12 px, 16 DIP line = 16 px.
        let layout96 = drag_ghost_layout(48, 96, "此电脑");
        assert_eq!(layout96.font_px, 12);
        assert_eq!(layout96.line_h, 16);
        assert_eq!(layout96.width, 120 + 4);
        assert_eq!(layout96.icon_x, 38);
        assert_eq!(layout96.height, 48 + 2 + 32 + 2);
        // The default 48 DIP × dpi/96 icon edge still comes from v2.10.14.
        assert_eq!(drag_ghost_target_px(None, None, 144), 72);
    }

    #[test]
    fn v21016_apply_drag_ghost_alpha_keys_bg_and_keeps_icon_and_text() {
        let mut pixels = vec![
            0xff, 0x00, 0xff, 0x00, // magenta key (BGR) -> alpha 0
            0xff, 0x00, 0xff, 0xff, // magenta key with stale alpha -> still 0
            0xff, 0xff, 0xff, 0x00, // white text pixel -> alpha 0xFF
            0x20, 0x20, 0x20, 0x00, // dark shadow pixel -> alpha 0xFF
        ];
        let non_key = apply_drag_ghost_alpha(&mut pixels, 0x00ff_00ff);
        assert_eq!(non_key, 2);
        assert_eq!(pixels[3], 0x00);
        assert_eq!(pixels[7], 0x00);
        assert_eq!(pixels[11], 0xff);
        assert_eq!(pixels[15], 0xff);
        // A buffer that is all key returns 0 ("empty bitmap" guard).
        let mut empty = vec![0xff, 0x00, 0xff, 0xff].repeat(16);
        assert_eq!(apply_drag_ghost_alpha(&mut empty, 0x00ff_00ff), 0);
        assert!(empty.iter().skip(3).step_by(4).all(|alpha| *alpha == 0));
    }

    #[test]
    fn v21016_menu_window_is_submenu_tracks_every_live_menu_window() {
        // First live #32768 is the main menu; any other menu beside it is a
        // submenu. Every tracked hwnd gets the same styling (never just one).
        assert!(!menu_window_is_submenu(0x100, &[0x100]));
        assert!(menu_window_is_submenu(0x200, &[0x100]));
        assert!(menu_window_is_submenu(0x300, &[0x100, 0x200]));
        assert!(!menu_window_is_submenu(0x100, &[]));
        // The dark frame colour is #2d2d2d for both main and submenu.
        assert_eq!(menu_border_color(true), 0x002d_2d2d);
        assert_eq!(menu_frame_paint_color(true), 0x002d_2d2d);
        assert_eq!(menu_frame_thickness_px(10, 10, 144), 6);
        assert_eq!(menu_frame_thickness_px(0, 0, 144), 5);
        assert_eq!(menu_frame_thickness_px(0, 0, 96), 3);
    }

    #[test]
    fn v21017_premultiplied_icon_composition_has_no_magenta_or_colored_edge() {
        // Synthetic antialiased deep-blue icon (like Cheat Engine's dark icon):
        // an opaque core and a half-transparent edge drawn over black and white.
        // Core RGB(20, 40, 160); edge = 50% coverage.
        let mut black = vec![0u8; 4 * 3];
        let mut white = vec![0u8; 4 * 3];
        // pixel 0: opaque core (over black = colour; over white = colour)
        black[0..4].copy_from_slice(&[160, 40, 20, 255]);
        white[0..4].copy_from_slice(&[160, 40, 20, 255]);
        // pixel 1: 50% antialiased edge: black = C*0.5; white = C*0.5 + 127
        black[4..8].copy_from_slice(&[80, 20, 10, 255]);
        white[4..8].copy_from_slice(&[207, 147, 137, 255]);
        // pixel 2: fully transparent (black 0, white 255)
        black[8..12].copy_from_slice(&[0, 0, 0, 255]);
        white[8..12].copy_from_slice(&[255, 255, 255, 255]);
        let out = icon_premultiplied_from_black_white(&black, &white);
        assert_eq!(&out[0..4], &[160, 40, 20, 255]);
        assert_eq!(out[7], 128); // alpha = 255 - 127
        assert_eq!(out[4], 80);
        assert_eq!(&out[8..12], &[0, 0, 0, 0]);
        assert!(premultiplied_channels_within_alpha(&out));
        assert_eq!(premultiplied_magenta_edge_pixels(&out), 0);
    }

    #[test]
    fn v21017_text_shadow_composition_is_premultiplied_and_keeps_alpha() {
        let (w, h) = (4usize, 2usize);
        let mut canvas = vec![0u8; w * h * 4];
        clear_premultiplied_bgra(&mut canvas);
        // One full-coverage glyph pixel at (1,0) and one 50% pixel at (2,0).
        let coverage = vec![0u8, 255, 128, 0, 0, 0, 0, 0];
        let shadow = vec![0u8, 255, 128, 0, 0, 0, 0, 0];
        let touched = composite_text_and_shadow_premultiplied(
            &mut canvas, w, h, 0, 0, w, h, &coverage, &shadow, 0, 0, 84,
        );
        assert_eq!(touched, 2);
        // full coverage text pixel: premultiplied white with alpha 255
        assert_eq!(&canvas[4..8], &[255, 255, 255, 255]);
        // 50% pixel: white over shadow
        assert!(canvas[11] > canvas[10]);
        assert!(premultiplied_channels_within_alpha(&canvas));
        assert_eq!(premultiplied_magenta_edge_pixels(&canvas), 0);
        // Bottom-up flip maps top row to the last memory row.
        let flipped = topdown_to_bottomup_bgra(&canvas, w, h);
        assert_eq!(&flipped[(w + 1) * 4..(w + 1) * 4 + 4], &[255, 255, 255, 255]);
        let (visible, _) = premultiplied_ghost_stats(&canvas, w as i32, h as i32, false);
        assert_eq!(visible, 2);
    }

    #[test]
    fn v21017_strip_menu_ex_edge_styles_removes_3d_edges_only() {
        let ex = WS_EX_CLIENTEDGE | WS_EX_STATICEDGE | WS_EX_WINDOWEDGE | WS_EX_TOOLWINDOW;
        let stripped = strip_menu_ex_edge_styles(ex);
        assert_eq!(stripped, WS_EX_TOOLWINDOW);
        assert_eq!(strip_menu_ex_edge_styles(WS_EX_TOOLWINDOW), WS_EX_TOOLWINDOW);
        assert_eq!(WS_EX_WINDOWEDGE, 0x0000_0100);
    }
}
