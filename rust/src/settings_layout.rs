//! Layout table for the native Win32 settings window.
//!
//! The settings window is a plain Win32 window (no WebView, no egui) so every
//! control needs explicit coordinates. Keeping them in one DIP table instead
//! of scattered literals in `windows_ui.rs` means the same numbers the UI
//! builds can be checked by unit tests, including at 150 % DPI (dpi = 144),
//! where the v2.9.0 page crowded its controls and clipped long labels.
//!
//! All coordinates are DIPs relative to the settings window's client area; the
//! UI scales them with [`scale_dip`] for the actual DPI.

use crate::config::{SETTINGS_FONT_DEFAULT, SETTINGS_FONT_MAX, SETTINGS_FONT_MIN};

/// Window size as created by `show_settings` (DIP).
pub const WINDOW_WIDTH: i32 = 900;
pub const WINDOW_HEIGHT: i32 = 780;
/// Left navigation column.
pub const NAV_WIDTH: i32 = 190;
pub const NAV_BUTTON_X: i32 = 14;
pub const NAV_BUTTON_Y: i32 = 78;
pub const NAV_BUTTON_WIDTH: i32 = 162;
pub const NAV_BUTTON_HEIGHT: i32 = 36;
pub const NAV_BUTTON_STEP: i32 = 44;
/// Right content column: page title, subtitle and every control.
pub const CONTENT_LEFT: i32 = 224;
pub const CONTENT_RIGHT: i32 = 876;
pub const CONTENT_WIDTH: i32 = CONTENT_RIGHT - CONTENT_LEFT;
pub const TITLE_Y: i32 = 18;
pub const SUBTITLE_Y: i32 = 50;
pub const HEADER_RULE_Y: i32 = 82;
/// Tallest page bottom (DIP) that still fits the 780 DIP window with its caption.
pub const CONTENT_BOTTOM_LIMIT: i32 = 740;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotKind {
    Label,
    Button,
    Check,
    /// Owner-drawn two-segment pill language switch (v2.9.9, #5196): the slot
    /// spans both halves; the UI creates the left (English) half with the slot
    /// id and the right (Chinese) half with `id + CAPSULE_RIGHT_OFFSET`.
    Capsule,
    /// v2.10.20: owner-drawn rounded segmented pill (``顶部`` | ``任务栏左侧``)
    /// for the status-bar position; spans both halves, the left control uses
    /// the slot id and the right control uses [`ZONE_POSITION_SEG_RIGHT`].
    Segment,
    Edit,
    Combo,
    /// v2.10.23: owner-drawn monitor pill board on the 「任务栏显示」 page
    /// (capsules toggle items, drag reorder, inner `[°C]` chips toggle temps).
    Board,
}

/// One control of a settings page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot {
    pub id: usize,
    pub kind: SlotKind,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    /// Height of the dropped-down list for a combo; equal to `h` otherwise.
    pub list_h: i32,
}

impl Slot {
    pub fn rect(&self) -> (i32, i32, i32, i32) {
        (self.x, self.y, self.w, self.h)
    }

    /// Closed control height used for hit layout and overlap checks.
    pub fn closed_height(&self) -> i32 {
        self.h
    }

    pub fn right(&self) -> i32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }
}

const fn label(id: usize, x: i32, y: i32, w: i32, h: i32) -> Slot {
    Slot {
        id,
        kind: SlotKind::Label,
        x,
        y,
        w,
        h,
        list_h: h,
    }
}

const fn check(id: usize, x: i32, y: i32, w: i32) -> Slot {
    Slot {
        id,
        kind: SlotKind::Check,
        x,
        y,
        w,
        h: 30,
        list_h: 30,
    }
}

const fn button(id: usize, x: i32, y: i32, w: i32) -> Slot {
    Slot {
        id,
        kind: SlotKind::Button,
        x,
        y,
        w,
        h: 32,
        list_h: 32,
    }
}

const fn segment(id: usize, x: i32, y: i32, w: i32) -> Slot {
    Slot {
        id,
        kind: SlotKind::Segment,
        x,
        y,
        w,
        h: 30,
        list_h: 30,
    }
}

const fn edit(id: usize, x: i32, y: i32, w: i32) -> Slot {
    Slot {
        id,
        kind: SlotKind::Edit,
        x,
        y,
        w,
        h: 30,
        list_h: 30,
    }
}

const fn combo(id: usize, x: i32, y: i32, w: i32, list_h: i32) -> Slot {
    Slot {
        id,
        kind: SlotKind::Combo,
        x,
        y,
        w,
        h: 30,
        list_h,
    }
}

const fn board(id: usize, x: i32, y: i32, w: i32, h: i32) -> Slot {
    Slot {
        id,
        kind: SlotKind::Board,
        x,
        y,
        w,
        h,
        list_h: h,
    }
}

/// Page ids, mirroring `SETTINGS_PAGE_*` in `windows_ui.rs`.
/// v2.10.19: 「顶部显示」 and 「任务栏显示」 are separate pages (9 pages total).
pub const PAGE_GENERAL: usize = 0;
pub const PAGE_UI: usize = 1;
pub const PAGE_PARTITIONS: usize = 2;
/// 「顶部显示」: top-bar font, status-bar position, clock and monitor items.
pub const PAGE_TOPBAR: usize = 3;
/// 「任务栏显示」: taskbar-left layout A/B and taskbar-left display items.
pub const PAGE_TASKBAR: usize = 4;
pub const PAGE_SEARCH: usize = 5;
pub const PAGE_BACKUP: usize = 6;
/// v2.10.16: shared right-click-menu item visibility (tray + top-bar label).
pub const PAGE_MENU: usize = 7;
pub const PAGE_ABOUT: usize = 8;
pub const PAGE_COUNT: usize = 9;

/// Section-label ids, kept inside the UI's 2000..2200 rebuild range.
pub const SECTION_BASE: usize = 2080;

/// v2.9.9 (#5196): each monitored item has its own two-segment language
/// capsule (`[ CPU | CPU ]`, `[ MEM | 内存 ]`, `[ DISK | 硬盘 ]`,
/// `[ GPU | 显卡 ]`). The left (English) half is created with the capsule id
/// below; the right (Chinese) half gets `id + CAPSULE_RIGHT_OFFSET`.
pub const CAPSULE_CPU: usize = 2087;
pub const CAPSULE_DISK: usize = 2088;
pub const CAPSULE_GPU: usize = 2089;
pub const CAPSULE_MEM: usize = 2084;
/// Right (Chinese) half id offset for every capsule (2184/2187/2188/2189).
pub const CAPSULE_RIGHT_OFFSET: usize = 100;
/// All four capsule slot ids, in top-to-bottom settings order.
pub const CAPSULES: [usize; 4] = [CAPSULE_CPU, CAPSULE_MEM, CAPSULE_DISK, CAPSULE_GPU];
/// Memory has no temperature switch (v2.9.9): its own label id (2038 became the
/// 占用 checkbox in the shared first check column).
pub const MEM_LABEL: usize = 2085;
/// Clock date format row (v2.9.9, #5273/#5276/#5284): 「日期格式」 label,
/// six-option dropdown and the 「显示秒」 checkbox on the same row.
pub const DATE_FORMAT_LABEL: usize = 2026;
pub const DATE_FORMAT_COMBO: usize = 2027;
pub const SHOW_SECONDS_CHECK: usize = 2028;
/// v2.10.0: native zone background transparency row on the 界面 page.
pub const ZONE_ALPHA_LABEL: usize = 2029;
pub const ZONE_ALPHA_COMBO: usize = 2079;
pub const ZONE_ALPHA_HINT: usize = 2074;
/// v2.10.17 §8: status-bar position (`顶部` / `任务栏左侧`) row on the 界面
/// page under its own section id 2134 (2083 is the GPU label on 状态栏 page).
pub const ZONE_POSITION_SECTION: usize = 2134;
pub const ZONE_POSITION_LABEL: usize = 2100;
pub const ZONE_POSITION_COMBO: usize = 2101;
pub const ZONE_POSITION_HINT: usize = 2102;
/// v2.10.20: rounded segmented pill（顶部 | 任务栏左侧）on the 界面 page. The
/// layout slot (id 2105) spans both halves; the right half button uses the
/// separate control id [`ZONE_POSITION_SEG_RIGHT`] (not a layout slot).
pub const ZONE_POSITION_SEGMENT: usize = 2105;
pub const ZONE_POSITION_SEG_RIGHT: usize = 2106;
/// v2.10.25: generic rounded capsule segmented pills. Each option is its own
/// `SlotKind::Segment` slot (equal contiguous widths inside the old combo
/// box) except the legacy zone-position right half; clicking a segment saves
/// the option immediately, just like the dropdown it replaced.
/// 「界面」page — 主题模式 (深色 | 浅色 | 跟随系统).
pub const THEME_SEG_IDS: [usize; 3] = [2107, 2108, 2109];
/// 「顶部显示」page — 监控标签风格 (英文 | 中文 | 单字).
pub const MONITOR_LABEL_STYLE_SEG_IDS: [usize; 3] = [2162, 2163, 2164];
/// 「顶部显示」page — 时钟格式 (12 小时制 | 24 小时制).
pub const CLOCK_FORMAT_SEG_IDS: [usize; 2] = [2165, 2166];
/// 「任务栏显示」page — 任务栏布局 (上下两行 | 左右分区).
pub const TASKBAR_LAYOUT_SEG_IDS: [usize; 2] = [2167, 2168];
/// 「任务栏显示」page — 分区名 (全称 | 2字).
pub const TASKBAR_NAME_SEG_IDS: [usize; 2] = [2169, 2170];
/// 「任务栏显示」page — 时间格式 (24h | 24h+秒 | 12h | 12h+秒).
pub const TASKBAR_TIME_FORMAT_SEG_IDS: [usize; 4] = [2171, 2172, 2173, 2174];
/// v2.10.26 「任务栏显示」page — 分区行数 (单行 | 两行).
pub const TASKBAR_ZONE_ROWS_LABEL: usize = 2090;
pub const TASKBAR_ZONE_ROWS_SEG_IDS: [usize; 2] = [2185, 2186];
/// v2.10.26 「任务栏显示」page — 徽章大小 (紧凑 | 标准 | 偏大 | 超大).
pub const TASKBAR_BADGE_SCALE_LABEL: usize = 2100;
pub const TASKBAR_BADGE_SCALE_SEG_IDS: [usize; 4] = [2135, 2145, 2160, 2175];
/// All capsule pill groups (control id lists, left to right).
pub const SEGMENT_PILLS: [&[usize]; 9] = [
    &[ZONE_POSITION_SEGMENT, ZONE_POSITION_SEG_RIGHT],
    &THEME_SEG_IDS,
    &MONITOR_LABEL_STYLE_SEG_IDS,
    &CLOCK_FORMAT_SEG_IDS,
    &TASKBAR_LAYOUT_SEG_IDS,
    &TASKBAR_NAME_SEG_IDS,
    &TASKBAR_TIME_FORMAT_SEG_IDS,
    &TASKBAR_ZONE_ROWS_SEG_IDS,
    &TASKBAR_BADGE_SCALE_SEG_IDS,
];

/// The capsule pill group `id` belongs to, if any.
pub fn segment_pill_of(id: usize) -> Option<&'static [usize]> {
    SEGMENT_PILLS
        .iter()
        .copied()
        .find(|group| group.contains(&id))
}

/// True for every capsule segment control id.
pub fn is_segment_pill_id(id: usize) -> bool {
    segment_pill_of(id).is_some()
}

/// Layout rect `(x, y, w, h)` (DIP) of one capsule segment control. The
/// legacy 状态栏位置 pill stores one two-half slot (2105, 260 DIP wide): the
/// left half button uses the slot id 2105 and the right half button uses
/// [`ZONE_POSITION_SEG_RIGHT`] (2106). Every v2.10.25 segment has its own slot.
///
/// v2.10.29: the left half is now derived as well (130 DIP, symmetric to the
/// right half). Before this fix the 2105 button was created at the full 260
/// DIP slot width and overlapped the 2106 button by 130 DIP — the real mouse
/// hit on the right half depended on child Z-order (and the left "顶部" label
/// was painted at the seam, half-covered by the right button).
pub fn segment_control_rect(page: usize, id: usize) -> Option<(i32, i32, i32, i32)> {
    if id == ZONE_POSITION_SEGMENT {
        let slot = slot(page, ZONE_POSITION_SEGMENT)?;
        let half = slot.w / 2;
        return Some((slot.x, slot.y, half, slot.h));
    }
    if id == ZONE_POSITION_SEG_RIGHT {
        let slot = slot(page, ZONE_POSITION_SEGMENT)?;
        let half = slot.w / 2;
        return Some((slot.x + half, slot.y, slot.w - half, slot.h));
    }
    let slot = slot(page, id)?;
    (slot.kind == SlotKind::Segment).then(|| slot.rect())
}

/// Bounding rect `(x, y, w, h)` (DIP) of the whole capsule track `id` belongs
/// to — used to paint the full pill behind every segment, clipped by each
/// segment's own child window.
pub fn segment_pill_bounds(page: usize, id: usize) -> Option<(i32, i32, i32, i32)> {
    let group = segment_pill_of(id)?;
    let mut left = i32::MAX;
    let mut top = i32::MAX;
    let mut right = i32::MIN;
    let mut bottom = i32::MIN;
    for segment in group {
        if let Some((x, y, w, h)) = segment_control_rect(page, *segment) {
            left = left.min(x);
            top = top.min(y);
            right = right.max(x + w);
            bottom = bottom.max(y + h);
        }
    }
    (right > left && bottom > top).then_some((left, top, right - left, bottom - top))
}
/// v2.10.17 §5: 24 dynamic checkbox slots of the second menu group (partition
/// file right-click menu), 3 columns × 8 rows; labels/checked state are filled
/// by the page builder from `native_zone::shell_menu::settings_items()`.
pub const SHELL_MENU_SECTION: usize = 2081;
pub const SHELL_MENU_HINT: usize = 2103;
pub const SHELL_MENU_CHECK_IDS: [usize; 24] = [
    2110, 2111, 2112, 2113, 2114, 2115, 2116, 2117, 2118, 2119, 2120, 2121, 2122, 2123, 2124, 2125,
    2126, 2127, 2128, 2129, 2130, 2131, 2132, 2133,
];
/// v2.10.23: 「任务栏显示」 page — three tidy sections:
/// ① 布局与分区名 (layout / version position / zone name mode / show zones),
/// ② 监控项排序与开关 (capsule drag-and-drop board — the board replaces the
/// old display-item checkboxes, the order combo/buttons and the layout-B row
/// checkboxes), ③ 三段字体大小 (版本号 / 监控 / 分区).
pub const TASKBAR_SECTION_LAYOUT: usize = 2080;
pub const TASKBAR_SECTION_BOARD: usize = 2081;
pub const TASKBAR_SECTION_FONTS: usize = 2082;
/// v2.10.19: 任务栏显示 page — layout selector (A 上下两行 / B 左监控两行+右分区大按键).
pub const TASKBAR_LAYOUT_LABEL: usize = 2147;
/// v2.10.25: was the layout dropdown (2148); the row now holds a 2-segment
/// capsule (`TASKBAR_LAYOUT_SEG_IDS`).
pub const TASKBAR_LAYOUT_HINT: usize = 2149;
/// v2.10.20: 任务栏显示 page — zone-name mode selector and 显示分区名 switch.
/// v2.10.25: was combo 2159; now the 2-segment capsule `TASKBAR_NAME_SEG_IDS`.
pub const TASKBAR_NAME_LABEL: usize = 2158;
pub const TASKBAR_ZONES_CHECK: usize = 2141;
/// v2.10.22: unified monitor label style selector on the 顶部显示 page
/// (英文 / 中文 / 单字). Shared by the top bar and the taskbar-left monitor.
/// v2.10.25: was combo 2182; now the 3-segment capsule
/// `MONITOR_LABEL_STYLE_SEG_IDS`.
pub const MONITOR_LABEL_STYLE_LABEL: usize = 2137;
pub const MONITOR_LABEL_STYLE_HINT: usize = 2138;
/// v2.10.23: 监控项排序与开关 — hint + native pill board control.
pub const TASKBAR_PILL_HINT: usize = 2193;
pub const TASKBAR_PILL_BOARD: usize = 2190;
/// v2.10.23 / v2.10.24: 任务栏显示 page — three font segments; the「版本号位置」
/// dropdown was removed in v2.10.24 (the version pill drags into 独立 / 上行 /
/// 下行 on the board) and the row slot now holds「时间格式」.
/// v2.10.25: 时间格式 is now a 4-segment capsule (`TASKBAR_TIME_FORMAT_SEG_IDS`)
/// on its own row.
pub const TASKBAR_TIME_FORMAT_LABEL: usize = 2198;
pub const TASKBAR_VERSION_FONT_LABEL: usize = 2156;
pub const TASKBAR_VERSION_FONT_COMBO: usize = 2157;
pub const TASKBAR_MONITOR_FONT_LABEL: usize = 2178;
pub const TASKBAR_MONITOR_FONT_COMBO: usize = 2179;
pub const TASKBAR_ZONE_FONT_LABEL: usize = 2180;
pub const TASKBAR_ZONE_FONT_COMBO: usize = 2181;
pub const TASKBAR_FONT_HINT: usize = 2161;
/// v2.10.19: 分区 page — 2-character zone short name (shortTitle) editor.
pub const SHORT_TITLE_SECTION: usize = 2155;
pub const SHORT_TITLE_LABEL: usize = 2151;
pub const SHORT_TITLE_EDIT: usize = 2152;
pub const SHORT_TITLE_SAVE: usize = 2153;
pub const SHORT_TITLE_HINT: usize = 2154;
/// v2.10.19: 界面 page cross-reference hint to the two status-bar pages.
pub const UI_TIP_HINT: usize = 2104;

/// Control ids that are drawn as muted hint/description text rather than body
/// text (they use the hint font size).
pub const HINT_IDS: &[usize] = &[
    2017, 2021, 2042, 2055, 2060, 2062, 2065, 2068, 2074, 2078, 2094, 2095, 2098, 2102, 2103, 2104,
    2149, 2150, 2154, 2161, 2138, 2139, 2193,
];

/// v2.10.16: checkbox ids of the 右键菜单 page, in the order of
/// `config::CONTEXT_MENU_ITEMS` (key, control id). Two columns of 5 rows.
/// Control ids are per-page; none of these is a capsule id (2084/2087/2088/
/// 2089), a match-arm id or a HINT_IDS id, so BN_CLICKED never gets routed to
/// another page's handler or draws at hint size.
pub const MENU_CHECK_IDS: [(&str, usize); 10] = [
    ("toggleBar", 2090),
    ("dividers", 2091),
    ("monitor", 2092),
    ("watchdog", 2093),
    ("autostart", 2096),
    ("shortcutReview", 2097),
    ("repairIcons", 2099),
    ("settings", 2058),
    ("about", 2059),
    ("exit", 2079),
];
pub const MENU_HINT_TOP: usize = 2074;
pub const MENU_HINT_BOTTOM: usize = 2078;
/// Looks up the config key for a 右键菜单 page checkbox id.
pub fn menu_check_key(id: usize) -> Option<&'static str> {
    MENU_CHECK_IDS
        .iter()
        .find(|(_, control_id)| *control_id == id)
        .map(|(key, _)| *key)
}
/// Looks up the 右键菜单 page checkbox id for a config key.
pub fn menu_check_id(key: &str) -> Option<usize> {
    MENU_CHECK_IDS
        .iter()
        .find(|(candidate, _)| *candidate == key)
        .map(|(_, control_id)| *control_id)
}

/// Section labels are `SECTION_BASE`, `SECTION_BASE + 1`, `SECTION_BASE + 2`
/// on every page (some pages use only the first one or two).
pub fn is_section_id(id: usize) -> bool {
    (SECTION_BASE..=SECTION_BASE + 2).contains(&id)
        || id == ZONE_POSITION_SECTION
        || id == SHORT_TITLE_SECTION
}

/// Settings-page font sizes derived from the configurable body size (DIP).
///
/// At the default 13 DIP these reproduce the v2.9.1 design exactly
/// (title 20, subtitle/section/hint 12, body 13). All values are kept inside
/// the existing slot heights (title 30, subtitle 22, section 22, hint 22,
/// body labels 22, controls 30–32) even at the 16 DIP maximum.
pub fn settings_title_dip(body: i32) -> i32 {
    (body.clamp(SETTINGS_FONT_MIN, SETTINGS_FONT_MAX) + 7).min(22)
}
pub fn settings_subtitle_dip(body: i32) -> i32 {
    (body.clamp(SETTINGS_FONT_MIN, SETTINGS_FONT_MAX) - 1).max(10)
}
pub fn settings_section_dip(body: i32) -> i32 {
    (body.clamp(SETTINGS_FONT_MIN, SETTINGS_FONT_MAX) - 1).max(11)
}
pub fn settings_hint_dip(body: i32) -> i32 {
    (body.clamp(SETTINGS_FONT_MIN, SETTINGS_FONT_MAX) - 1).max(11)
}

/// Font size (DIP) of a settings control id at the given body size.
pub fn font_size_for(id: usize, body: i32) -> i32 {
    if id == 2000 {
        settings_title_dip(body)
    } else if id == 2001 {
        settings_subtitle_dip(body)
    } else if is_section_id(id) {
        settings_section_dip(body)
    } else if HINT_IDS.contains(&id) {
        settings_hint_dip(body)
    } else {
        body.clamp(SETTINGS_FONT_MIN, SETTINGS_FONT_MAX)
    }
}

/// Conservative line height of a DIP font size, matching Segoe UI's
/// ~1.33 line spacing used by GDI; a slot shorter than this clips text.
pub fn line_height_dip(font_dip: i32) -> i32 {
    // ceil(font * 4 / 3); e.g. 16 -> 22, 13 -> 18.
    (font_dip * 4 + 2) / 3
}

/// True when the settings font size is one of the offered presets.
pub fn valid_settings_font(body: i32) -> bool {
    (SETTINGS_FONT_MIN..=SETTINGS_FONT_MAX).contains(&body)
}

/// Default settings body font size re-exported for the UI.
pub const SETTINGS_BODY_DEFAULT: i32 = SETTINGS_FONT_DEFAULT;

/// v2.10.19: 界面 page — settings font, theme mode and native zone background
/// transparency. The status-bar font/position moved to 「顶部显示」 and the
/// taskbar-left layout/items moved to 「任务栏显示」 so each page has room to
/// breathe at the 16 DIP maximum font / 150 % DPI.
const UI: &[Slot] = &[
    label(2000, CONTENT_LEFT, TITLE_Y, 320, 30),
    label(2001, CONTENT_LEFT, SUBTITLE_Y, CONTENT_WIDTH, 22),
    label(2080, CONTENT_LEFT, 96, 220, 22),
    label(2092, CONTENT_LEFT, 124, 300, 30),
    combo(2093, 540, 124, 260, 190),
    label(2095, CONTENT_LEFT, 160, CONTENT_WIDTH, 22),
    label(2081, CONTENT_LEFT, 196, 220, 22),
    label(2096, CONTENT_LEFT, 224, 200, 30),
    // v2.10.25: 主题模式 3-segment capsule (深色 | 浅色 | 跟随系统).
    segment(THEME_SEG_IDS[0], 540, 224, 86),
    segment(THEME_SEG_IDS[1], 626, 224, 87),
    segment(THEME_SEG_IDS[2], 713, 224, 87),
    label(2098, CONTENT_LEFT, 260, CONTENT_WIDTH, 22),
    // v2.10.20: 状态栏位置 moved back to the 界面 page as a rounded segmented
    // pill (顶部 | 任务栏左侧); 顶部显示 keeps only font/clock/monitor.
    label(ZONE_POSITION_SECTION, CONTENT_LEFT, 298, 220, 22),
    label(ZONE_POSITION_LABEL, CONTENT_LEFT, 326, 300, 30),
    segment(ZONE_POSITION_SEGMENT, 540, 326, 260),
    label(ZONE_POSITION_HINT, CONTENT_LEFT, 362, CONTENT_WIDTH, 22),
    label(2082, CONTENT_LEFT, 398, 220, 22),
    label(ZONE_ALPHA_LABEL, CONTENT_LEFT, 426, 300, 30),
    combo(ZONE_ALPHA_COMBO, 540, 426, 260, 250),
    label(ZONE_ALPHA_HINT, CONTENT_LEFT, 462, CONTENT_WIDTH, 22),
    label(UI_TIP_HINT, CONTENT_LEFT, 506, CONTENT_WIDTH, 22),
];

const GENERAL: &[Slot] = &[
    label(2000, CONTENT_LEFT, TITLE_Y, 320, 30),
    label(2001, CONTENT_LEFT, SUBTITLE_Y, CONTENT_WIDTH, 22),
    label(2080, CONTENT_LEFT, 96, 220, 22),
    check(2002, CONTENT_LEFT, 124, CONTENT_WIDTH),
    check(2003, CONTENT_LEFT, 160, CONTENT_WIDTH),
    check(2004, CONTENT_LEFT, 196, CONTENT_WIDTH),
    label(2081, CONTENT_LEFT, 238, 220, 22),
    check(2005, CONTENT_LEFT, 266, CONTENT_WIDTH),
    check(2009, CONTENT_LEFT, 302, CONTENT_WIDTH),
    label(2082, CONTENT_LEFT, 344, 220, 22),
    check(2006, CONTENT_LEFT, 372, CONTENT_WIDTH),
    label(2007, CONTENT_LEFT, 408, 320, 22),
    edit(2008, CONTENT_LEFT, 432, 140),
];

const PARTITIONS: &[Slot] = &[
    label(2000, CONTENT_LEFT, TITLE_Y, 320, 30),
    label(2001, CONTENT_LEFT, SUBTITLE_Y, CONTENT_WIDTH, 22),
    label(2080, CONTENT_LEFT, 96, 220, 22),
    label(2010, CONTENT_LEFT, 124, 70, 30),
    combo(2011, 302, 124, 150, 140),
    label(2012, 470, 124, 100, 30),
    combo(2013, 578, 124, 298, 180),
    check(2014, CONTENT_LEFT, 166, 300),
    check(2015, 536, 166, 340),
    check(2016, CONTENT_LEFT, 202, 400),
    label(2081, CONTENT_LEFT, 246, 220, 22),
    label(2017, CONTENT_LEFT, 276, 220, 22),
    edit(2018, CONTENT_LEFT, 300, 500),
    button(2019, 736, 300, 140),
    button(2020, CONTENT_LEFT, 340, 140),
    label(2082, CONTENT_LEFT, 384, 220, 22),
    label(2021, CONTENT_LEFT, 414, 220, 22),
    edit(2022, CONTENT_LEFT, 438, 300),
    button(2023, 536, 438, 140),
    button(2024, 688, 438, 140),
    // v2.10.19: 2-character short name shown on the taskbar-left bar.
    label(SHORT_TITLE_SECTION, CONTENT_LEFT, 478, 320, 22),
    label(SHORT_TITLE_LABEL, CONTENT_LEFT, 502, 300, 30),
    edit(SHORT_TITLE_EDIT, CONTENT_LEFT, 536, 140),
    button(SHORT_TITLE_SAVE, 376, 536, 140),
    label(SHORT_TITLE_HINT, CONTENT_LEFT, 572, CONTENT_WIDTH, 22),
];

/// v2.10.19: 「顶部显示」 page — top-bar font size, status-bar position, clock
/// and monitor items. All four device rows share the aligned columns
/// label x=224 w=44 | capsule x=272 w=120 | 占用 x=404 w=92 | 温度 x=504 w=92,
/// with the disk / GPU pickers on the same row at x=604 w=272 so everything
/// fits above 600 DIP even at the 16 DIP maximum font.
const TOPBAR: &[Slot] = &[
    label(2000, CONTENT_LEFT, TITLE_Y, 320, 30),
    label(2001, CONTENT_LEFT, SUBTITLE_Y, CONTENT_WIDTH, 22),
    // 状态栏字体
    label(2080, CONTENT_LEFT, 88, 220, 22),
    label(2090, CONTENT_LEFT, 112, 340, 30),
    combo(2091, 580, 112, 180, 170),
    label(2094, CONTENT_LEFT, 146, CONTENT_WIDTH, 22),
    // 时钟
    label(2081, CONTENT_LEFT, 176, 220, 22),
    check(2030, CONTENT_LEFT, 200, 180),
    // v2.10.25: 12/24 小时制 is a 2-segment capsule (12 小时制 | 24 小时制).
    segment(CLOCK_FORMAT_SEG_IDS[0], 412, 200, 100),
    segment(CLOCK_FORMAT_SEG_IDS[1], 512, 200, 100),
    check(2032, 620, 200, 200),
    check(2033, CONTENT_LEFT, 230, 180),
    check(2034, 412, 230, 200),
    check(2025, 620, 230, 200),
    label(DATE_FORMAT_LABEL, CONTENT_LEFT, 260, 90, 30),
    combo(DATE_FORMAT_COMBO, 322, 260, 200, 200),
    check(SHOW_SECONDS_CHECK, 540, 260, 140),
    // 监控项与设备选择
    label(2082, CONTENT_LEFT, 290, 220, 22),
    label(MONITOR_LABEL_STYLE_LABEL, CONTENT_LEFT, 316, 128, 30),
    // v2.10.25: 监控标签风格 3-segment capsule (英文 | 中文 | 单字).
    segment(MONITOR_LABEL_STYLE_SEG_IDS[0], 360, 316, 66),
    segment(MONITOR_LABEL_STYLE_SEG_IDS[1], 426, 316, 67),
    segment(MONITOR_LABEL_STYLE_SEG_IDS[2], 493, 316, 67),
    label(MONITOR_LABEL_STYLE_HINT, 572, 320, 304, 22),
    // Network row aligned with the shared check columns x=404 / x=504.
    check(2036, CONTENT_LEFT, 352, 172),
    check(2044, 404, 352, 92),
    check(2045, 504, 352, 92),
    // Unified four-row monitor layout: CPU → 内存 → 硬盘 → GPU.
    label(2048, CONTENT_LEFT, 390, 44, 22),
    check(2037, 404, 386, 92),
    check(2041, 504, 386, 92),
    label(MEM_LABEL, CONTENT_LEFT, 424, 44, 22),
    check(2038, 404, 420, 92),
    label(2049, CONTENT_LEFT, 458, 44, 22),
    check(2039, 404, 454, 92),
    check(2046, 504, 454, 92),
    combo(2086, 604, 454, 272, 180),
    label(2083, CONTENT_LEFT, 492, 44, 22),
    check(2040, 404, 488, 92),
    check(2047, 504, 488, 92),
    combo(2099, 604, 488, 272, 180),
    label(2042, CONTENT_LEFT, 526, 172, 22),
    edit(2043, 404, 522, 120),
];

/// v2.10.23 / v2.10.25: 「任务栏显示」 page — three tidy sections:
/// ① 布局与分区名 (capsule pills: 布局 2-seg / 分区名 2-seg / 时间格式 4-seg),
/// ② 监控项排序与开关 (pill drag-and-drop board), ③ 三段字体大小.
const TASKBAR: &[Slot] = &[
    label(2000, CONTENT_LEFT, TITLE_Y, 320, 30),
    label(2001, CONTENT_LEFT, SUBTITLE_Y, CONTENT_WIDTH, 22),
    // ① 布局与分区名
    label(TASKBAR_SECTION_LAYOUT, CONTENT_LEFT, 88, 300, 22),
    label(TASKBAR_LAYOUT_LABEL, CONTENT_LEFT, 112, 112, 30),
    // v2.10.25: 任务栏布局 2-segment capsule (上下两行 | 左右分区).
    segment(TASKBAR_LAYOUT_SEG_IDS[0], 340, 112, 130),
    segment(TASKBAR_LAYOUT_SEG_IDS[1], 470, 112, 130),
    label(TASKBAR_NAME_LABEL, CONTENT_LEFT, 146, 112, 30),
    // v2.10.25: 分区名 2-segment capsule (全称 | 2字).
    segment(TASKBAR_NAME_SEG_IDS[0], 340, 146, 100),
    segment(TASKBAR_NAME_SEG_IDS[1], 440, 146, 100),
    check(TASKBAR_ZONES_CHECK, 560, 146, 160),
    // v2.10.25: 时间格式 got its own row for a roomy 4-segment capsule.
    label(TASKBAR_TIME_FORMAT_LABEL, CONTENT_LEFT, 180, 96, 30),
    segment(TASKBAR_TIME_FORMAT_SEG_IDS[0], 330, 180, 130),
    segment(TASKBAR_TIME_FORMAT_SEG_IDS[1], 460, 180, 130),
    segment(TASKBAR_TIME_FORMAT_SEG_IDS[2], 590, 180, 130),
    segment(TASKBAR_TIME_FORMAT_SEG_IDS[3], 720, 180, 130),
    // v2.10.26: 分区行数 单行 | 两行 (v2.10.33: 自制时钟 switch removed).
    label(TASKBAR_ZONE_ROWS_LABEL, CONTENT_LEFT, 214, 96, 30),
    segment(TASKBAR_ZONE_ROWS_SEG_IDS[0], 330, 214, 100),
    segment(TASKBAR_ZONE_ROWS_SEG_IDS[1], 430, 214, 100),
    // v2.10.26: 徽章大小 紧凑 | 标准 | 偏大 | 超大.
    label(TASKBAR_BADGE_SCALE_LABEL, CONTENT_LEFT, 244, 96, 30),
    segment(TASKBAR_BADGE_SCALE_SEG_IDS[0], 330, 244, 100),
    segment(TASKBAR_BADGE_SCALE_SEG_IDS[1], 430, 244, 100),
    segment(TASKBAR_BADGE_SCALE_SEG_IDS[2], 530, 244, 100),
    segment(TASKBAR_BADGE_SCALE_SEG_IDS[3], 630, 244, 100),
    label(TASKBAR_LAYOUT_HINT, CONTENT_LEFT, 278, CONTENT_WIDTH, 22),
    // ② 监控项排序与开关 (native pill drag-and-drop board)
    label(TASKBAR_SECTION_BOARD, CONTENT_LEFT, 306, 320, 22),
    label(TASKBAR_PILL_HINT, CONTENT_LEFT, 328, CONTENT_WIDTH, 22),
    board(TASKBAR_PILL_BOARD, CONTENT_LEFT, 354, CONTENT_WIDTH, 158),
    // ③ 三段字体大小
    label(TASKBAR_SECTION_FONTS, CONTENT_LEFT, 526, 320, 22),
    label(TASKBAR_VERSION_FONT_LABEL, CONTENT_LEFT, 550, 120, 30),
    combo(TASKBAR_VERSION_FONT_COMBO, 352, 550, 160, 220),
    label(TASKBAR_MONITOR_FONT_LABEL, 532, 550, 96, 30),
    combo(TASKBAR_MONITOR_FONT_COMBO, 632, 550, 180, 220),
    label(TASKBAR_ZONE_FONT_LABEL, CONTENT_LEFT, 584, 120, 30),
    combo(TASKBAR_ZONE_FONT_COMBO, 352, 584, 160, 220),
    label(TASKBAR_FONT_HINT, CONTENT_LEFT, 620, CONTENT_WIDTH, 22),
];

const SEARCH: &[Slot] = &[
    label(2000, CONTENT_LEFT, TITLE_Y, 320, 30),
    label(2001, CONTENT_LEFT, SUBTITLE_Y, CONTENT_WIDTH, 22),
    label(2080, CONTENT_LEFT, 96, 220, 22),
    check(2050, CONTENT_LEFT, 124, CONTENT_WIDTH),
    check(2051, CONTENT_LEFT, 160, CONTENT_WIDTH),
    check(2052, CONTENT_LEFT, 196, CONTENT_WIDTH),
    label(2081, CONTENT_LEFT, 240, 220, 22),
    check(2053, CONTENT_LEFT, 268, CONTENT_WIDTH),
    check(2054, CONTENT_LEFT, 304, CONTENT_WIDTH),
    label(2055, CONTENT_LEFT, 344, 320, 22),
    edit(2056, CONTENT_LEFT, 368, 320),
    button(2057, 556, 368, 140),
];

const BACKUP: &[Slot] = &[
    label(2000, CONTENT_LEFT, TITLE_Y, 320, 30),
    label(2001, CONTENT_LEFT, SUBTITLE_Y, CONTENT_WIDTH, 22),
    label(2080, CONTENT_LEFT, 96, 220, 22),
    label(2060, CONTENT_LEFT, 124, 260, 22),
    edit(2061, CONTENT_LEFT, 148, 100),
    label(2081, CONTENT_LEFT, 192, 220, 22),
    label(2062, CONTENT_LEFT, 220, 260, 22),
    edit(2063, CONTENT_LEFT, 244, 500),
    button(2064, 736, 244, 140),
    label(2065, CONTENT_LEFT, 286, 260, 22),
    edit(2066, CONTENT_LEFT, 310, 500),
    button(2067, 736, 310, 140),
    label(2082, CONTENT_LEFT, 354, 220, 22),
    label(2068, CONTENT_LEFT, 382, 220, 22),
    combo(2069, CONTENT_LEFT, 406, 250, 150),
    button(2070, 486, 406, 150),
    button(2071, CONTENT_LEFT, 450, 150),
    button(2072, 386, 450, 150),
    button(2073, CONTENT_LEFT, 492, 150),
];

/// v2.10.16: 右键菜单 page — one section, two hint lines and ten checkboxes
/// (common vs tools columns aligned at x=224 / x=536, 300 DIP each).
/// v2.10.17: keeps the tray/top-bar group in 2 columns × 5 rows and adds the
/// second group「分区文件右键菜单」(separate from the tray menu) below with 24
/// dynamic checkbox slots (3 columns × 8 rows, 210 DIP each).
const MENU: &[Slot] = &[
    label(2000, CONTENT_LEFT, TITLE_Y, 320, 30),
    label(2001, CONTENT_LEFT, SUBTITLE_Y, CONTENT_WIDTH, 22),
    label(2080, CONTENT_LEFT, 88, 220, 22),
    label(MENU_HINT_TOP, CONTENT_LEFT, 110, CONTENT_WIDTH, 20),
    check(2090, CONTENT_LEFT, 130, 300),
    check(2091, 536, 130, 300),
    check(2092, CONTENT_LEFT, 160, 300),
    check(2093, 536, 160, 300),
    check(2096, CONTENT_LEFT, 190, 300),
    check(2097, 536, 190, 300),
    check(2099, CONTENT_LEFT, 220, 300),
    check(2058, 536, 220, 300),
    check(2059, CONTENT_LEFT, 250, 300),
    check(2079, 536, 250, 300),
    label(MENU_HINT_BOTTOM, CONTENT_LEFT, 280, CONTENT_WIDTH, 20),
    label(SHELL_MENU_SECTION, CONTENT_LEFT, 304, 400, 22),
    label(SHELL_MENU_HINT, CONTENT_LEFT, 326, CONTENT_WIDTH, 32),
    check(2110, CONTENT_LEFT, 358, 210),
    check(2111, 444, 358, 210),
    check(2112, 664, 358, 210),
    check(2113, CONTENT_LEFT, 388, 210),
    check(2114, 444, 388, 210),
    check(2115, 664, 388, 210),
    check(2116, CONTENT_LEFT, 418, 210),
    check(2117, 444, 418, 210),
    check(2118, 664, 418, 210),
    check(2119, CONTENT_LEFT, 448, 210),
    check(2120, 444, 448, 210),
    check(2121, 664, 448, 210),
    check(2122, CONTENT_LEFT, 478, 210),
    check(2123, 444, 478, 210),
    check(2124, 664, 478, 210),
    check(2125, CONTENT_LEFT, 508, 210),
    check(2126, 444, 508, 210),
    check(2127, 664, 508, 210),
    check(2128, CONTENT_LEFT, 538, 210),
    check(2129, 444, 538, 210),
    check(2130, 664, 538, 210),
    check(2131, CONTENT_LEFT, 568, 210),
    check(2132, 444, 568, 210),
    check(2133, 664, 568, 210),
];

const ABOUT: &[Slot] = &[
    label(2000, CONTENT_LEFT, TITLE_Y, 320, 30),
    label(2001, CONTENT_LEFT, SUBTITLE_Y, CONTENT_WIDTH, 22),
    label(2080, CONTENT_LEFT, 96, 220, 22),
    label(2075, CONTENT_LEFT, 124, 500, 26),
    label(2081, CONTENT_LEFT, 168, 220, 22),
    button(2076, CONTENT_LEFT, 196, 220),
    button(2077, 456, 196, 180),
    label(2078, CONTENT_LEFT, 246, CONTENT_WIDTH, 44),
];

const PAGES: [&[Slot]; PAGE_COUNT] = [
    GENERAL, UI, PARTITIONS, TOPBAR, TASKBAR, SEARCH, BACKUP, MENU, ABOUT,
];

/// Ordered controls of one settings page.
pub fn page_slots(page: usize) -> &'static [Slot] {
    PAGES.get(page).copied().unwrap_or(&[])
}

/// The slot with `id` on `page`.
pub fn slot(page: usize, id: usize) -> Option<&'static Slot> {
    page_slots(page).iter().find(|candidate| candidate.id == id)
}

/// Left-navigation button rectangle for page index 0..PAGE_COUNT.
pub fn nav_button_rect(page: usize) -> (i32, i32, i32, i32) {
    (
        NAV_BUTTON_X,
        NAV_BUTTON_Y + page as i32 * NAV_BUTTON_STEP,
        NAV_BUTTON_WIDTH,
        NAV_BUTTON_HEIGHT,
    )
}

/// DIP → physical pixels, rounded to nearest like the rest of the UI.
pub fn scale_dip(value: i32, dpi: u32) -> i32 {
    ((value as i64 * dpi as i64 + 48) / 96) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_DPIS: [u32; 5] = [96, 120, 144, 168, 192];

    fn overlap(a: &Slot, b: &Slot) -> bool {
        a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
    }

    #[test]
    fn every_page_has_a_header_and_stays_inside_the_content_column() {
        for page in 0..PAGE_COUNT {
            let slots = page_slots(page);
            assert!(!slots.is_empty(), "page {page} has no controls");
            assert!(slot(page, 2000).is_some(), "page {page} has no title");
            assert!(slot(page, 2001).is_some(), "page {page} has no subtitle");
            for slot in slots {
                assert!(
                    slot.x >= CONTENT_LEFT && slot.right() <= CONTENT_RIGHT,
                    "page {page} slot {} horizontal overflow: {}..{}",
                    slot.id,
                    slot.x,
                    slot.right()
                );
                assert!(
                    slot.y >= TITLE_Y && slot.bottom() <= CONTENT_BOTTOM_LIMIT,
                    "page {page} slot {} vertical overflow: {}..{}",
                    slot.id,
                    slot.y,
                    slot.bottom()
                );
                // The page title/subtitle own the header band; nothing may
                // share it, otherwise text draws over a control.
                if slot.id > 2001 {
                    assert!(
                        slot.y >= HEADER_RULE_Y,
                        "page {page} slot {} overlaps the header",
                        slot.id
                    );
                }
            }
        }
    }

    #[test]
    fn controls_on_a_page_never_overlap() {
        for page in 0..PAGE_COUNT {
            let slots = page_slots(page);
            for (index, left) in slots.iter().enumerate() {
                for right in &slots[index + 1..] {
                    assert!(
                        !overlap(left, right),
                        "page {page}: controls {} and {} overlap ({:?} / {:?})",
                        left.id,
                        right.id,
                        left.rect(),
                        right.rect()
                    );
                }
            }
        }
    }

    #[test]
    fn control_ids_are_unique_on_each_page() {
        for page in 0..PAGE_COUNT {
            let mut seen = std::collections::HashSet::new();
            for slot in page_slots(page) {
                assert!(slot.id >= 2000 && slot.id < 2200, "id {}", slot.id);
                assert!(
                    seen.insert(slot.id),
                    "page {page}: duplicate id {}",
                    slot.id
                );
            }
        }
    }

    #[test]
    fn every_page_is_complete_for_its_settings() {
        use SlotKind::*;
        // Every control a page builder creates, with the kind of control it
        // must be. Guards against dropping a control, an id/kind mismatch, or
        // a builder creating an id that has no layout slot (which used to
        // panic inside the settings window procedure).
        let required: Vec<(usize, Vec<(usize, SlotKind)>)> = vec![
            (
                PAGE_GENERAL,
                vec![
                    (SECTION_BASE, Label),
                    (2002, Check),
                    (2003, Check),
                    (2004, Check),
                    (SECTION_BASE + 1, Label),
                    (2005, Check),
                    (2009, Check),
                    (SECTION_BASE + 2, Label),
                    (2006, Check),
                    (2007, Label),
                    (2008, Edit),
                ],
            ),
            (
                PAGE_UI,
                vec![
                    (SECTION_BASE, Label),
                    (2092, Label),
                    (2093, Combo),
                    (2095, Label),
                    (SECTION_BASE + 1, Label),
                    (2096, Label),
                    // v2.10.25: 主题模式 became a 3-segment capsule.
                    (THEME_SEG_IDS[0], Segment),
                    (THEME_SEG_IDS[1], Segment),
                    (THEME_SEG_IDS[2], Segment),
                    (2098, Label),
                    (SECTION_BASE + 2, Label),
                    (ZONE_ALPHA_LABEL, Label),
                    (ZONE_ALPHA_COMBO, Combo),
                    (ZONE_ALPHA_HINT, Label),
                    (UI_TIP_HINT, Label),
                    (ZONE_POSITION_SECTION, Label),
                    (ZONE_POSITION_LABEL, Label),
                    (ZONE_POSITION_SEGMENT, Segment),
                    (ZONE_POSITION_HINT, Label),
                ],
            ),
            (
                PAGE_PARTITIONS,
                vec![
                    (SECTION_BASE, Label),
                    (2010, Label),
                    (2011, Combo),
                    (2012, Label),
                    (2013, Combo),
                    (2014, Check),
                    (2015, Check),
                    (2016, Check),
                    (SECTION_BASE + 1, Label),
                    (2017, Label),
                    (2018, Edit),
                    (2019, Button),
                    (2020, Button),
                    (SECTION_BASE + 2, Label),
                    (2021, Label),
                    (2022, Edit),
                    (2023, Button),
                    (2024, Button),
                    (SHORT_TITLE_SECTION, Label),
                    (SHORT_TITLE_LABEL, Label),
                    (SHORT_TITLE_EDIT, Edit),
                    (SHORT_TITLE_SAVE, Button),
                    (SHORT_TITLE_HINT, Label),
                ],
            ),
            (
                PAGE_TOPBAR,
                vec![
                    (SECTION_BASE, Label),
                    (2090, Label),
                    (2091, Combo),
                    (2094, Label),
                    (SECTION_BASE + 1, Label),
                    (2030, Check),
                    // v2.10.25: 12/24 小时制 became a 2-segment capsule.
                    (CLOCK_FORMAT_SEG_IDS[0], Segment),
                    (CLOCK_FORMAT_SEG_IDS[1], Segment),
                    (2032, Check),
                    (2033, Check),
                    (2034, Check),
                    (2025, Check),
                    (DATE_FORMAT_LABEL, Label),
                    (DATE_FORMAT_COMBO, Combo),
                    (SHOW_SECONDS_CHECK, Check),
                    (SECTION_BASE + 2, Label),
                    (MONITOR_LABEL_STYLE_LABEL, Label),
                    // v2.10.25: label style became a 3-segment capsule.
                    (MONITOR_LABEL_STYLE_SEG_IDS[0], Segment),
                    (MONITOR_LABEL_STYLE_SEG_IDS[1], Segment),
                    (MONITOR_LABEL_STYLE_SEG_IDS[2], Segment),
                    (MONITOR_LABEL_STYLE_HINT, Label),
                    (2036, Check),
                    (2044, Check),
                    (2045, Check),
                    (2048, Label),
                    (2037, Check),
                    (2041, Check),
                    (MEM_LABEL, Label),
                    (2038, Check),
                    (2049, Label),
                    (2039, Check),
                    (2046, Check),
                    (2086, Combo),
                    (2083, Label),
                    (2040, Check),
                    (2047, Check),
                    (2099, Combo),
                    (2042, Label),
                    (2043, Edit),
                ],
            ),
            (
                PAGE_TASKBAR,
                vec![
                    (TASKBAR_SECTION_LAYOUT, Label),
                    (TASKBAR_LAYOUT_LABEL, Label),
                    // v2.10.25: layout / zone name / time format became capsules.
                    (TASKBAR_LAYOUT_SEG_IDS[0], Segment),
                    (TASKBAR_LAYOUT_SEG_IDS[1], Segment),
                    (TASKBAR_TIME_FORMAT_LABEL, Label),
                    (TASKBAR_TIME_FORMAT_SEG_IDS[0], Segment),
                    (TASKBAR_TIME_FORMAT_SEG_IDS[1], Segment),
                    (TASKBAR_TIME_FORMAT_SEG_IDS[2], Segment),
                    (TASKBAR_TIME_FORMAT_SEG_IDS[3], Segment),
                    (TASKBAR_ZONE_ROWS_LABEL, Label),
                    (TASKBAR_ZONE_ROWS_SEG_IDS[0], Segment),
                    (TASKBAR_ZONE_ROWS_SEG_IDS[1], Segment),
                    (TASKBAR_BADGE_SCALE_LABEL, Label),
                    (TASKBAR_BADGE_SCALE_SEG_IDS[0], Segment),
                    (TASKBAR_BADGE_SCALE_SEG_IDS[1], Segment),
                    (TASKBAR_BADGE_SCALE_SEG_IDS[2], Segment),
                    (TASKBAR_BADGE_SCALE_SEG_IDS[3], Segment),
                    (TASKBAR_NAME_LABEL, Label),
                    (TASKBAR_NAME_SEG_IDS[0], Segment),
                    (TASKBAR_NAME_SEG_IDS[1], Segment),
                    (TASKBAR_ZONES_CHECK, Check),
                    (TASKBAR_LAYOUT_HINT, Label),
                    (TASKBAR_SECTION_BOARD, Label),
                    (TASKBAR_PILL_HINT, Label),
                    (TASKBAR_PILL_BOARD, Board),
                    (TASKBAR_SECTION_FONTS, Label),
                    (TASKBAR_VERSION_FONT_LABEL, Label),
                    (TASKBAR_VERSION_FONT_COMBO, Combo),
                    (TASKBAR_MONITOR_FONT_LABEL, Label),
                    (TASKBAR_MONITOR_FONT_COMBO, Combo),
                    (TASKBAR_ZONE_FONT_LABEL, Label),
                    (TASKBAR_ZONE_FONT_COMBO, Combo),
                    (TASKBAR_FONT_HINT, Label),
                ],
            ),
            (
                PAGE_SEARCH,
                vec![
                    (SECTION_BASE, Label),
                    (2050, Check),
                    (2051, Check),
                    (2052, Check),
                    (SECTION_BASE + 1, Label),
                    (2053, Check),
                    (2054, Check),
                    (2055, Label),
                    (2056, Edit),
                    (2057, Button),
                ],
            ),
            (
                PAGE_BACKUP,
                vec![
                    (SECTION_BASE, Label),
                    (2060, Label),
                    (2061, Edit),
                    (SECTION_BASE + 1, Label),
                    (2062, Label),
                    (2063, Edit),
                    (2064, Button),
                    (2065, Label),
                    (2066, Edit),
                    (2067, Button),
                    (SECTION_BASE + 2, Label),
                    (2068, Label),
                    (2069, Combo),
                    (2070, Button),
                    (2071, Button),
                    (2072, Button),
                    (2073, Button),
                ],
            ),
            (
                PAGE_MENU,
                vec![
                    (SECTION_BASE, Label),
                    (MENU_HINT_TOP, Label),
                    (2090, Check),
                    (2091, Check),
                    (2092, Check),
                    (2093, Check),
                    (2096, Check),
                    (2097, Check),
                    (2099, Check),
                    (2058, Check),
                    (2059, Check),
                    (2079, Check),
                    (MENU_HINT_BOTTOM, Label),
                    (SECTION_BASE + 1, Label),
                    (SHELL_MENU_HINT, Label),
                    (2110, Check),
                    (2111, Check),
                    (2112, Check),
                    (2113, Check),
                    (2114, Check),
                    (2115, Check),
                    (2116, Check),
                    (2117, Check),
                    (2118, Check),
                    (2119, Check),
                    (2120, Check),
                    (2121, Check),
                    (2122, Check),
                    (2123, Check),
                    (2124, Check),
                    (2125, Check),
                    (2126, Check),
                    (2127, Check),
                    (2128, Check),
                    (2129, Check),
                    (2130, Check),
                    (2131, Check),
                    (2132, Check),
                    (2133, Check),
                ],
            ),
            (
                PAGE_ABOUT,
                vec![
                    (SECTION_BASE, Label),
                    (2075, Label),
                    (SECTION_BASE + 1, Label),
                    (2076, Button),
                    (2077, Button),
                    (2078, Label),
                ],
            ),
        ];
        for (page, controls) in required {
            let mut expected_ids = vec![2000usize, 2001];
            for (id, kind) in &controls {
                let slot =
                    slot(page, *id).unwrap_or_else(|| panic!("page {page} lost control {id}"));
                assert_eq!(
                    slot.kind, *kind,
                    "page {page} control {id} changed kind: expected {kind:?}, found {:?}",
                    slot.kind
                );
                expected_ids.push(*id);
            }
            expected_ids.sort_unstable();
            let mut actual_ids = page_slots(page)
                .iter()
                .map(|slot| slot.id)
                .collect::<Vec<_>>();
            actual_ids.sort_unstable();
            assert_eq!(
                actual_ids, expected_ids,
                "page {page} layout ids drifted from the page builder's controls"
            );
        }
    }

    #[test]
    fn navigation_buttons_fit_the_sidebar() {
        for dpi in TEST_DPIS {
            for page in 0..PAGE_COUNT {
                let (x, y, w, h) = nav_button_rect(page);
                assert!(x >= 0 && x + w <= NAV_WIDTH);
                assert!(y >= NAV_BUTTON_Y && y + h <= CONTENT_BOTTOM_LIMIT);
                let top = scale_dip(y, dpi);
                let bottom = scale_dip(y + h, dpi);
                let right = scale_dip(x + w, dpi);
                assert!(right <= scale_dip(NAV_WIDTH, dpi));
                assert!(bottom <= scale_dip(CONTENT_BOTTOM_LIMIT, dpi));
                if page > 0 {
                    let (_px, py, _pw, ph) = nav_button_rect(page - 1);
                    assert!(
                        top >= scale_dip(py + ph, dpi),
                        "dpi {dpi}: nav buttons {} and {} overlap",
                        page - 1,
                        page
                    );
                }
            }
        }
    }

    #[test]
    fn nine_pages_split_topbar_and_taskbar_and_include_the_ui_page_in_second_position() {
        assert_eq!(PAGE_COUNT, 9);
        assert_eq!(PAGE_UI, 1);
        assert_eq!(PAGE_PARTITIONS, 2);
        assert_eq!(PAGE_TOPBAR, 3);
        assert_eq!(PAGE_TASKBAR, 4);
        assert_eq!(PAGE_SEARCH, 5);
        assert_eq!(PAGE_BACKUP, 6);
        assert_eq!(PAGE_MENU, 7);
        assert_eq!(PAGE_ABOUT, 8);
        // v2.10.16: 右键菜单 page — ten checkboxes in two columns, all keys map
        // to a unique config::CONTEXT_MENU_ITEMS key and never collide with
        // the page's title/section/hint ids.
        let menu_ids: Vec<usize> = MENU_CHECK_IDS.iter().map(|(_, id)| *id).collect();
        let mut unique = menu_ids.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), 10);
        for (key, id) in MENU_CHECK_IDS {
            assert_eq!(menu_check_key(id), Some(key));
            assert_eq!(menu_check_id(key), Some(id));
            let slot = slot(PAGE_MENU, id).unwrap_or_else(|| panic!("menu lost {id}"));
            assert_eq!(slot.kind, SlotKind::Check);
            // v2.10.17: tray group stays 2 columns × 5 rows, 300 DIP each.
            assert!([CONTENT_LEFT, 536].contains(&slot.x));
            assert_eq!(slot.w, 300);
            assert!(slot.bottom() <= CONTENT_BOTTOM_LIMIT);
        }
        // v2.10.17 §5: second group「分区文件右键菜单」— separate section, hint,
        // and 24 dynamic checkbox slots in 3 columns × 8 rows (210 DIP each).
        assert_eq!(
            slot(PAGE_MENU, SHELL_MENU_SECTION).unwrap().kind,
            SlotKind::Label
        );
        assert!(is_section_id(SHELL_MENU_SECTION));
        assert_eq!(
            slot(PAGE_MENU, SHELL_MENU_HINT).unwrap().kind,
            SlotKind::Label
        );
        assert!(
            slot(PAGE_MENU, SHELL_MENU_HINT).unwrap().h
                >= 2 * line_height_dip(settings_hint_dip(13))
        );
        assert!(
            slot(PAGE_MENU, SHELL_MENU_SECTION).unwrap().y
                > slot(PAGE_MENU, MENU_HINT_BOTTOM).unwrap().bottom()
        );
        for (index, id) in SHELL_MENU_CHECK_IDS.iter().enumerate() {
            let shell_slot = slot(PAGE_MENU, *id).unwrap_or_else(|| panic!("shell menu lost {id}"));
            assert_eq!(shell_slot.kind, SlotKind::Check);
            assert_eq!(shell_slot.w, 210);
            assert!([CONTENT_LEFT, 444, 664].contains(&shell_slot.x));
            assert_eq!(shell_slot.x, [CONTENT_LEFT, 444, 664][index % 3]);
            assert_eq!(shell_slot.y, 358 + (index / 3) as i32 * 30);
            assert!(shell_slot.bottom() <= CONTENT_BOTTOM_LIMIT);
        }
        assert!(slot(PAGE_MENU, MENU_HINT_TOP).unwrap().kind == SlotKind::Label);
        assert!(slot(PAGE_MENU, MENU_HINT_BOTTOM).unwrap().kind == SlotKind::Label);
        assert!(
            slot(PAGE_MENU, MENU_HINT_BOTTOM).unwrap().h >= line_height_dip(settings_hint_dip(13))
        );
        assert!(menu_check_key(2000).is_none());
        assert!(menu_check_id("nope").is_none());
        let required_keys: Vec<&str> = crate::config::CONTEXT_MENU_ITEMS
            .iter()
            .map(|item| item.key)
            .collect();
        let menu_keys: Vec<&str> = MENU_CHECK_IDS.iter().map(|(key, _)| *key).collect();
        assert_eq!(
            menu_keys, required_keys,
            "menu page must expose every configurable item"
        );
        // v2.10.19: 界面 page keeps the settings-font, theme and zone-alpha
        // controls; the status-bar font/position and taskbar items moved to
        // their own 「顶部显示」 / 「任务栏显示」 pages.
        assert_eq!(slot(PAGE_UI, 2093).unwrap().kind, SlotKind::Combo);
        // v2.10.25: 主题模式 is a 3-segment capsule on the old combo box.
        assert!(slot(PAGE_UI, 2097).is_none(), "theme combo replaced");
        let theme_segments: Vec<&Slot> = THEME_SEG_IDS
            .iter()
            .map(|id| slot(PAGE_UI, *id).unwrap())
            .collect();
        for segment_slot in &theme_segments {
            assert_eq!(segment_slot.kind, SlotKind::Segment);
            assert_eq!(segment_slot.y, 224);
            assert_eq!(segment_slot.h, 30);
        }
        assert_eq!(theme_segments[0].x, 540);
        assert_eq!(theme_segments[0].right(), theme_segments[1].x);
        assert_eq!(theme_segments[1].right(), theme_segments[2].x);
        assert_eq!(theme_segments[2].right(), 800);
        assert_eq!(slot(PAGE_UI, 2092).unwrap().kind, SlotKind::Label);
        assert_eq!(slot(PAGE_UI, 2096).unwrap().kind, SlotKind::Label);
        assert!(
            slot(PAGE_UI, 2091).is_none(),
            "状态栏字体大小 moved to 顶部显示"
        );
        assert!(
            slot(PAGE_UI, 2140).is_none(),
            "taskbar items moved to 任务栏显示"
        );
        // v2.10.20: 状态栏位置 lives on the 界面 page as a two-half segmented pill.
        let pos_section = slot(PAGE_UI, ZONE_POSITION_SECTION).unwrap();
        let pos_label = slot(PAGE_UI, ZONE_POSITION_LABEL).unwrap();
        let pos_seg = slot(PAGE_UI, ZONE_POSITION_SEGMENT).unwrap();
        let pos_hint = slot(PAGE_UI, ZONE_POSITION_HINT).unwrap();
        assert!(is_section_id(ZONE_POSITION_SECTION));
        assert_eq!(pos_label.kind, SlotKind::Label);
        assert_eq!(pos_seg.kind, SlotKind::Segment);
        assert_eq!(pos_hint.kind, SlotKind::Label);
        assert!(!HINT_IDS.contains(&ZONE_POSITION_SECTION));
        assert!(HINT_IDS.contains(&ZONE_POSITION_HINT));
        assert_eq!(pos_label.y, pos_seg.y);
        assert!(pos_label.right() < pos_seg.x);
        assert_eq!(pos_seg.w, 260);
        // v2.10.29: the two half buttons of the 状态栏位置 pill are symmetric
        // and never overlap (the 2105 control used to be created 260 DIP wide).
        let left_half = segment_control_rect(PAGE_UI, ZONE_POSITION_SEGMENT).unwrap();
        let right_half = segment_control_rect(PAGE_UI, ZONE_POSITION_SEG_RIGHT).unwrap();
        assert_eq!(left_half, (pos_seg.x, pos_seg.y, pos_seg.w / 2, pos_seg.h));
        assert_eq!(
            right_half,
            (
                pos_seg.x + pos_seg.w / 2,
                pos_seg.y,
                pos_seg.w - pos_seg.w / 2,
                pos_seg.h
            )
        );
        assert_eq!(left_half.0 + left_half.2, right_half.0, "halves touch, never overlap");
        assert_eq!(
            segment_pill_bounds(PAGE_UI, ZONE_POSITION_SEGMENT),
            Some(pos_seg.rect()),
            "the pill track still spans both halves"
        );
        assert_eq!(pos_seg.x, slot(PAGE_UI, ZONE_ALPHA_COMBO).unwrap().x);
        assert_eq!(
            pos_seg.right(),
            slot(PAGE_UI, ZONE_ALPHA_COMBO).unwrap().right()
        );
        assert!(pos_section.y > slot(PAGE_UI, 2098).unwrap().bottom());
        assert!(pos_hint.y > pos_seg.bottom());
        assert!(
            slot(PAGE_UI, ZONE_POSITION_COMBO).is_none(),
            "combo replaced by segment"
        );
        assert!(
            slot(PAGE_UI, ZONE_POSITION_SEG_RIGHT).is_none(),
            "right half is not a layout slot"
        );
        assert!(ZONE_POSITION_SEG_RIGHT < 2200);
        assert_eq!(crate::config::TOPBAR_POSITION_OPTIONS.len(), 2);
        let alpha_label = slot(PAGE_UI, ZONE_ALPHA_LABEL).unwrap();
        let alpha_combo = slot(PAGE_UI, ZONE_ALPHA_COMBO).unwrap();
        let alpha_hint = slot(PAGE_UI, ZONE_ALPHA_HINT).unwrap();
        assert_eq!(alpha_label.kind, SlotKind::Label);
        assert_eq!(alpha_combo.kind, SlotKind::Combo);
        assert_eq!(alpha_hint.kind, SlotKind::Label);
        assert_eq!(alpha_label.y, alpha_combo.y);
        assert!(alpha_label.right() < alpha_combo.x);
        assert!(alpha_combo.right() <= CONTENT_RIGHT);
        assert_eq!(alpha_combo.w, 260);
        assert!(alpha_label.y > pos_hint.bottom());
        assert!(alpha_hint.y > alpha_combo.bottom());
        assert!(alpha_hint.bottom() <= CONTENT_BOTTOM_LIMIT);
        let tip = slot(PAGE_UI, UI_TIP_HINT).unwrap();
        assert_eq!(tip.kind, SlotKind::Label);
        assert!(HINT_IDS.contains(&UI_TIP_HINT));
        assert!(tip.y > alpha_hint.bottom());
        assert!(tip.bottom() <= CONTENT_BOTTOM_LIMIT);

        // 「顶部显示」 page: 状态栏字体 / 时钟 / 监控项与设备选择.
        let font_label = slot(PAGE_TOPBAR, 2090).unwrap();
        let font_combo = slot(PAGE_TOPBAR, 2091).unwrap();
        assert_eq!(font_label.kind, SlotKind::Label);
        assert_eq!(font_combo.kind, SlotKind::Combo);
        assert_eq!(font_combo.w, 180);
        assert!(font_label.right() < font_combo.x);
        assert!(font_combo.right() <= CONTENT_RIGHT);
        assert_eq!(font_label.y, font_combo.y);
        let font_hint = slot(PAGE_TOPBAR, 2094).unwrap();
        assert!(HINT_IDS.contains(&2094));
        assert!(font_hint.y >= font_combo.bottom());
        assert!(slot(PAGE_TOPBAR, ZONE_POSITION_SECTION).is_none());
        assert!(slot(PAGE_TOPBAR, ZONE_POSITION_LABEL).is_none());
        assert!(slot(PAGE_TOPBAR, ZONE_POSITION_COMBO).is_none());
        assert!(slot(PAGE_TOPBAR, ZONE_POSITION_HINT).is_none());
        assert!(slot(PAGE_TOPBAR, 2081).unwrap().y > font_hint.bottom());
        // v2.10.22: unified label style selector replaced the four per-item
        // capsules; v2.10.25 turns it into a 3-segment capsule
        // (英文 | 中文 | 单字) on the old combo box.
        assert_eq!(
            slot(PAGE_TOPBAR, MONITOR_LABEL_STYLE_LABEL).unwrap().kind,
            SlotKind::Label
        );
        assert!(slot(PAGE_TOPBAR, 2182).is_none(), "style combo replaced");
        let style_segments: Vec<&Slot> = MONITOR_LABEL_STYLE_SEG_IDS
            .iter()
            .map(|id| slot(PAGE_TOPBAR, *id).unwrap())
            .collect();
        for segment_slot in &style_segments {
            assert_eq!(segment_slot.kind, SlotKind::Segment);
            assert_eq!(segment_slot.y, 316);
            assert_eq!(segment_slot.h, 30);
        }
        assert_eq!(style_segments[0].x, 360);
        assert_eq!(style_segments[1].x, style_segments[0].right());
        assert_eq!(style_segments[2].x, style_segments[1].right());
        assert_eq!(style_segments[2].right(), 560);
        assert_eq!(
            slot(PAGE_TOPBAR, MONITOR_LABEL_STYLE_HINT).unwrap().kind,
            SlotKind::Label
        );
        assert!(HINT_IDS.contains(&MONITOR_LABEL_STYLE_HINT));
        assert!(!HINT_IDS.contains(&MONITOR_LABEL_STYLE_LABEL));
        let style_label = slot(PAGE_TOPBAR, MONITOR_LABEL_STYLE_LABEL).unwrap();
        assert!(style_label.right() < style_segments[0].x);
        assert_eq!(style_label.y, style_segments[0].y);
        let style_hint = slot(PAGE_TOPBAR, MONITOR_LABEL_STYLE_HINT).unwrap();
        assert!(style_segments[2].right() < style_hint.x);
        assert!(style_hint.right() <= CONTENT_RIGHT);
        assert_eq!(crate::config::MONITOR_LABEL_STYLE_OPTIONS.len(), 3);
        // v2.10.25: 12/24 小时制 is a 2-segment capsule on the old checkbox
        // 2031, between 显示时钟 (2030) and 显示日期 (2032).
        assert!(slot(PAGE_TOPBAR, 2031).is_none(), "12h check replaced");
        let clock_segments: Vec<&Slot> = CLOCK_FORMAT_SEG_IDS
            .iter()
            .map(|id| slot(PAGE_TOPBAR, *id).unwrap())
            .collect();
        for segment_slot in &clock_segments {
            assert_eq!(segment_slot.kind, SlotKind::Segment);
            assert_eq!(segment_slot.y, 200);
            assert_eq!(segment_slot.w, 100);
        }
        assert_eq!(clock_segments[0].x, 412);
        assert_eq!(clock_segments[1].x, 512);
        let clock_check = slot(PAGE_TOPBAR, 2030).unwrap();
        let date_check = slot(PAGE_TOPBAR, 2032).unwrap();
        assert!(clock_check.right() < clock_segments[0].x);
        assert!(clock_segments[1].right() < date_check.x);
        for capsule_id in CAPSULES {
            assert!(
                slot(PAGE_TOPBAR, capsule_id).is_none(),
                "capsule {capsule_id} removed"
            );
        }

        // 「任务栏显示」 page: ① 布局与分区名, ② 监控项排序与开关 (pill board),
        // ③ 三段字体大小 (版本号 / 监控 / 分区).
        // v2.10.25: 布局 / 分区名 / 时间格式 are capsule pills now.
        let layout_label = slot(PAGE_TASKBAR, TASKBAR_LAYOUT_LABEL).unwrap();
        let layout_hint = slot(PAGE_TASKBAR, TASKBAR_LAYOUT_HINT).unwrap();
        assert_eq!(layout_label.kind, SlotKind::Label);
        assert_eq!(layout_hint.kind, SlotKind::Label);
        assert!(HINT_IDS.contains(&TASKBAR_LAYOUT_HINT));
        assert!(slot(PAGE_TASKBAR, 2148).is_none(), "layout combo replaced");
        assert!(slot(PAGE_TASKBAR, 2159).is_none(), "name combo replaced");
        assert!(
            slot(PAGE_TASKBAR, 2199).is_none(),
            "time format combo replaced"
        );
        let layout_segments: Vec<&Slot> = TASKBAR_LAYOUT_SEG_IDS
            .iter()
            .map(|id| slot(PAGE_TASKBAR, *id).unwrap())
            .collect();
        for segment_slot in &layout_segments {
            assert_eq!(segment_slot.kind, SlotKind::Segment);
            assert_eq!(segment_slot.y, 112);
            assert_eq!(segment_slot.w, 130);
        }
        assert_eq!(layout_segments[0].x, 340);
        assert_eq!(layout_segments[1].x, 470);
        assert!(layout_label.right() < layout_segments[0].x);
        assert_eq!(layout_label.y, layout_segments[0].y);
        let name_label = slot(PAGE_TASKBAR, TASKBAR_NAME_LABEL).unwrap();
        let name_segments: Vec<&Slot> = TASKBAR_NAME_SEG_IDS
            .iter()
            .map(|id| slot(PAGE_TASKBAR, *id).unwrap())
            .collect();
        for segment_slot in &name_segments {
            assert_eq!(segment_slot.kind, SlotKind::Segment);
            assert_eq!(segment_slot.y, 146);
            assert_eq!(segment_slot.w, 100);
        }
        assert_eq!(name_segments[0].x, 340);
        assert_eq!(name_segments[1].x, 440);
        assert!(name_label.right() < name_segments[0].x);
        assert_eq!(name_label.y, name_segments[0].y);
        let time_label = slot(PAGE_TASKBAR, TASKBAR_TIME_FORMAT_LABEL).unwrap();
        let time_segments: Vec<&Slot> = TASKBAR_TIME_FORMAT_SEG_IDS
            .iter()
            .map(|id| slot(PAGE_TASKBAR, *id).unwrap())
            .collect();
        for segment_slot in &time_segments {
            assert_eq!(segment_slot.kind, SlotKind::Segment);
            assert_eq!(segment_slot.y, 180);
            assert_eq!(segment_slot.w, 130);
            assert!(segment_slot.right() <= CONTENT_RIGHT);
        }
        assert_eq!(time_segments[0].x, 330);
        assert_eq!(time_segments[1].x, time_segments[0].right());
        assert_eq!(time_segments[2].x, time_segments[1].right());
        assert_eq!(time_segments[3].x, time_segments[2].right());
        assert!(time_label.right() < time_segments[0].x);
        assert_eq!(time_label.y, time_segments[0].y);
        assert!(layout_hint.y >= time_segments[0].bottom());
        for (label_id, combo_id, list_h, x, lab_x, w) in [
            (
                TASKBAR_VERSION_FONT_LABEL,
                TASKBAR_VERSION_FONT_COMBO,
                220,
                352,
                CONTENT_LEFT,
                160,
            ),
            (
                TASKBAR_MONITOR_FONT_LABEL,
                TASKBAR_MONITOR_FONT_COMBO,
                220,
                632,
                532,
                180,
            ),
            (
                TASKBAR_ZONE_FONT_LABEL,
                TASKBAR_ZONE_FONT_COMBO,
                220,
                352,
                CONTENT_LEFT,
                160,
            ),
        ] {
            let label = slot(PAGE_TASKBAR, label_id).unwrap();
            let combo_slot = slot(PAGE_TASKBAR, combo_id).unwrap();
            assert_eq!(label.kind, SlotKind::Label);
            assert_eq!(combo_slot.kind, SlotKind::Combo);
            assert_eq!(label.y, combo_slot.y);
            assert_eq!(label.x, lab_x);
            assert!(label.right() < combo_slot.x);
            assert_eq!(combo_slot.x, x);
            assert_eq!(combo_slot.w, w);
            assert_eq!(combo_slot.list_h, list_h);
            assert!(combo_slot.right() <= CONTENT_RIGHT);
        }
        // ① 布局与分区名: 显示分区名 switch on the zone-name row.
        let zones_check = slot(PAGE_TASKBAR, TASKBAR_ZONES_CHECK).unwrap();
        assert_eq!(zones_check.kind, SlotKind::Check);
        assert_eq!(zones_check.y, name_segments[0].y);
        assert!(zones_check.x >= name_segments[1].right());
        assert!(zones_check.right() <= CONTENT_RIGHT);
        // ② 监控项排序与开关: hint + the native pill board (652 × 158 DIP, within
        // the pill_board board size constants).
        let board_section = slot(PAGE_TASKBAR, TASKBAR_SECTION_BOARD).unwrap();
        let pill_hint = slot(PAGE_TASKBAR, TASKBAR_PILL_HINT).unwrap();
        let board_slot = slot(PAGE_TASKBAR, TASKBAR_PILL_BOARD).unwrap();
        assert!(is_section_id(board_section.id));
        assert_eq!(board_section.kind, SlotKind::Label);
        assert_eq!(pill_hint.kind, SlotKind::Label);
        assert!(HINT_IDS.contains(&TASKBAR_PILL_HINT));
        assert!(!HINT_IDS.contains(&TASKBAR_SECTION_BOARD));
        assert_eq!(board_slot.kind, SlotKind::Board);
        assert_eq!(board_slot.x, CONTENT_LEFT);
        assert_eq!(board_slot.w, crate::pill_board::BOARD_WIDTH_DIP);
        assert_eq!(board_slot.h, crate::pill_board::BOARD_HEIGHT_DIP);
        assert_eq!(board_slot.right(), CONTENT_RIGHT);
        assert!(board_section.y > layout_hint.bottom());
        assert!(pill_hint.y >= board_section.bottom());
        assert!(pill_hint.h >= line_height_dip(settings_hint_dip(13)));
        assert!(board_slot.y >= pill_hint.bottom());
        assert!(board_slot.bottom() <= CONTENT_BOTTOM_LIMIT);
        // The old display-item checkboxes, order controls and the removed
        // 「版本号位置」 dropdown (2176/2177) are gone for good.
        for removed in [
            2140, 2142, 2143, 2144, 2146, 2176, 2177, 2183, 2184, 2192, 2194, 2195, 2196, 2197,
        ] {
            assert!(
                slot(PAGE_TASKBAR, removed).is_none(),
                "old taskbar control {removed} must be gone"
            );
        }
        // Keep the item labels short enough for the capsules.
        let max_item_label: usize = crate::config::TASKBAR_LEFT_ITEM_KEYS
            .iter()
            .map(|item| item.label.chars().count())
            .max()
            .unwrap_or(0);
        assert!(
            max_item_label <= 5,
            "longest item label {max_item_label} glyphs"
        );
        // ③ 三段字体大小 sits below the board.
        let font_section = slot(PAGE_TASKBAR, TASKBAR_SECTION_FONTS).unwrap();
        assert!(is_section_id(font_section.id));
        assert_eq!(font_section.kind, SlotKind::Label);
        assert!(font_section.y > board_slot.bottom());
        assert!(slot(PAGE_TASKBAR, TASKBAR_VERSION_FONT_LABEL).unwrap().y > font_section.bottom());
        let font_hint = slot(PAGE_TASKBAR, TASKBAR_FONT_HINT).unwrap();
        assert!(HINT_IDS.contains(&TASKBAR_FONT_HINT));
        assert!(
            font_hint.y
                >= slot(PAGE_TASKBAR, TASKBAR_ZONE_FONT_COMBO)
                    .unwrap()
                    .bottom()
        );
        assert!(font_hint.bottom() <= CONTENT_BOTTOM_LIMIT);
        // v2.10.33: self-drawn taskbar clock removed — the 任务栏显示 page has no
        // clock switch, font-size dropdown or layout board, and the retired
        // control ids are not reused by any remaining slot.
        for retired in [2035usize, 2136, 2187, 2188, 2189, 2191] {
            assert!(
                slot(PAGE_TASKBAR, retired).is_none(),
                "retired clock control {retired} must be gone from 任务栏显示"
            );
        }
        assert!(!HINT_IDS.contains(&2188));
        assert!(!is_section_id(2187));
        // The page now ends at the three-font hint row, comfortably inside the
        // content bottom limit at every tested DPI.
        assert!(font_hint.bottom() <= CONTENT_BOTTOM_LIMIT);
        assert_eq!(
            page_slots(PAGE_TASKBAR)
                .iter()
                .map(|slot| slot.bottom())
                .max()
                .unwrap(),
            font_hint.bottom()
        );
        for dpi in TEST_DPIS {
            assert!(scale_dip(font_hint.bottom(), dpi) <= scale_dip(CONTENT_BOTTOM_LIMIT, dpi));
        }

        // 「分区」 page: 2-character short-name editor at the bottom.
        let short_section = slot(PAGE_PARTITIONS, SHORT_TITLE_SECTION).unwrap();
        assert!(is_section_id(SHORT_TITLE_SECTION));
        let short_label = slot(PAGE_PARTITIONS, SHORT_TITLE_LABEL).unwrap();
        let short_edit = slot(PAGE_PARTITIONS, SHORT_TITLE_EDIT).unwrap();
        let short_save = slot(PAGE_PARTITIONS, SHORT_TITLE_SAVE).unwrap();
        let short_tip = slot(PAGE_PARTITIONS, SHORT_TITLE_HINT).unwrap();
        assert_eq!(short_label.kind, SlotKind::Label);
        assert_eq!(short_edit.kind, SlotKind::Edit);
        assert_eq!(short_save.kind, SlotKind::Button);
        assert_eq!(short_tip.kind, SlotKind::Label);
        assert!(short_section.y > slot(PAGE_PARTITIONS, 2024).unwrap().bottom());
        assert!(short_edit.w >= 100);
        assert!(short_save.x >= short_edit.right() && short_save.right() <= CONTENT_RIGHT);
        assert!(short_save.y > short_label.bottom() || short_save.y == short_edit.y);
        assert!(short_tip.bottom() <= CONTENT_BOTTOM_LIMIT);
        assert!(HINT_IDS.contains(&SHORT_TITLE_HINT));

        // v2.9.9 (#5273/#5276/#5284): clock date-format dropdown + 显示秒 row.
        let date_label = slot(PAGE_TOPBAR, DATE_FORMAT_LABEL).unwrap();
        let date_combo = slot(PAGE_TOPBAR, DATE_FORMAT_COMBO).unwrap();
        let seconds = slot(PAGE_TOPBAR, SHOW_SECONDS_CHECK).unwrap();
        assert_eq!(date_label.kind, SlotKind::Label);
        assert_eq!(date_combo.kind, SlotKind::Combo);
        assert_eq!(seconds.kind, SlotKind::Check);
        assert_eq!(date_label.y, date_combo.y);
        assert_eq!(date_combo.y, seconds.y);
        assert!(date_label.right() < date_combo.x);
        assert!(date_combo.right() < seconds.x);
        assert!(seconds.right() <= CONTENT_RIGHT);
        assert_eq!(date_combo.w, 200);
        assert!(date_combo.y >= slot(PAGE_TOPBAR, 2025).unwrap().bottom());
        assert_eq!(seconds.w, 140);
        assert!(seconds.w - 29 >= 3 * SETTINGS_FONT_MAX);

        // Monitor section, ordered like the top bar: CPU → 内存 → 硬盘 → GPU.
        let section = slot(PAGE_TOPBAR, SECTION_BASE + 2).unwrap();
        assert_eq!(section.kind, SlotKind::Label);
        assert_eq!(section.y, 290);
        let rows: [(usize, usize, Option<usize>, Option<usize>, i32); 4] = [
            (2048, 2037, Some(2041), None, 386),
            (MEM_LABEL, 2038, None, None, 420),
            (2049, 2039, Some(2046), Some(2086), 454),
            (2083, 2040, Some(2047), Some(2099), 488),
        ];
        for (label_id, usage_id, temp_id, _picker_id, row_y) in rows {
            let label = slot(PAGE_TOPBAR, label_id).unwrap();
            let usage = slot(PAGE_TOPBAR, usage_id).unwrap();
            assert_eq!(label.kind, SlotKind::Label);
            assert_eq!(usage.kind, SlotKind::Check);
            assert_eq!(label.x, CONTENT_LEFT);
            assert_eq!(label.w, 44);
            assert_eq!(label.right(), 268);
            assert_eq!(label.y, row_y + 4);
            assert_eq!(usage.x, 404);
            assert_eq!(usage.w, 92);
            assert_eq!(usage.right(), 496);
            assert_eq!(usage.y, row_y);
            assert_eq!(usage.h, 30);
            if let Some(temp_id) = temp_id {
                let temp = slot(PAGE_TOPBAR, temp_id).unwrap();
                assert_eq!(temp.kind, SlotKind::Check);
                assert_eq!(temp.x, 504);
                assert_eq!(temp.w, 92);
                assert_eq!(temp.right(), 596);
                assert_eq!(temp.y, row_y);
            }
        }
        assert_eq!(MEM_LABEL, 2085);

        // Network row aligns with the same check columns x=404 / x=504.
        let net = slot(PAGE_TOPBAR, 2036).unwrap();
        let up = slot(PAGE_TOPBAR, 2044).unwrap();
        let down = slot(PAGE_TOPBAR, 2045).unwrap();
        assert_eq!(net.x, CONTENT_LEFT);
        assert_eq!(net.w, 172);
        assert_eq!(net.right(), 396);
        assert_eq!(up.x, 404);
        assert_eq!(up.w, 92);
        assert_eq!(down.x, 504);
        assert_eq!(down.w, 92);
        assert_eq!(net.y, 352);
        assert_eq!(up.y, 352);
        assert_eq!(down.y, 352);
        assert_eq!(up.x, slot(PAGE_TOPBAR, 2037).unwrap().x);
        assert_eq!(down.x, slot(PAGE_TOPBAR, 2041).unwrap().x);
        assert!(net.right() < up.x);

        // Disk/GPU pickers sit on the same row as 硬盘/GPU at x=604..876.
        let disk_combo = slot(PAGE_TOPBAR, 2086).unwrap();
        let gpu_combo = slot(PAGE_TOPBAR, 2099).unwrap();
        for (combo_slot, row_y) in [(disk_combo, 454), (gpu_combo, 488)] {
            assert_eq!(combo_slot.kind, SlotKind::Combo);
            assert_eq!(combo_slot.x, 604);
            assert_eq!(combo_slot.w, 272);
            assert_eq!(combo_slot.right(), CONTENT_RIGHT);
            assert_eq!(combo_slot.h, 30);
            assert_eq!(combo_slot.y, row_y);
        }
        let cpu_y = slot(PAGE_TOPBAR, 2048).unwrap().y;
        let mem_y = slot(PAGE_TOPBAR, MEM_LABEL).unwrap().y;
        let disk_y = slot(PAGE_TOPBAR, 2049).unwrap().y;
        let gpu_y = slot(PAGE_TOPBAR, 2083).unwrap().y;
        assert_eq!((cpu_y, mem_y, disk_y, gpu_y), (390, 424, 458, 492));
        assert!(cpu_y < mem_y && mem_y < disk_y && disk_y < gpu_y);
        let refresh_label = slot(PAGE_TOPBAR, 2042).unwrap();
        let refresh_edit = slot(PAGE_TOPBAR, 2043).unwrap();
        assert_eq!(refresh_label.kind, SlotKind::Label);
        assert_eq!(refresh_label.x, CONTENT_LEFT);
        assert_eq!(refresh_label.y, 526);
        assert_eq!(refresh_edit.kind, SlotKind::Edit);
        assert_eq!(refresh_edit.x, 404);
        assert_eq!(refresh_edit.x, slot(PAGE_TOPBAR, 2037).unwrap().x);
        assert_eq!(refresh_edit.w, 120);
        assert_eq!(refresh_edit.h, 30);
        assert_eq!(refresh_edit.y, 522);
        assert_eq!(refresh_edit.bottom(), 552);
        assert!(gpu_y + 30 <= refresh_edit.y);
        assert!(refresh_edit.bottom() <= CONTENT_BOTTOM_LIMIT);

        for check_id in [2037, 2041, 2038, 2039, 2046, 2040, 2047, 2044, 2045] {
            let check = slot(PAGE_TOPBAR, check_id).unwrap();
            let text_dip = check.w - 29;
            assert!(
                text_dip >= 2 * SETTINGS_FONT_MAX,
                "check {check_id} leaves only {text_dip} DIP for a 2-glyph label at max font"
            );
        }
        // 150% DPI: content edge 1314 px, combos fit the 30 DIP row.
        let dpi = 144;
        assert_eq!(scale_dip(CONTENT_RIGHT, dpi), 1314);
        for slot_id in [2086, 2099] {
            let combo_slot = slot(PAGE_TOPBAR, slot_id).unwrap();
            assert_eq!(scale_dip(combo_slot.right(), dpi), 1314);
            assert!(
                scale_dip(combo_slot.right(), dpi)
                    < scale_dip(WINDOW_WIDTH, dpi) - scale_dip(8, dpi)
            );
        }
        for slot_id in [DATE_FORMAT_COMBO, 2086, 2099, 2091] {
            let combo_slot = slot(PAGE_TOPBAR, slot_id).unwrap();
            assert!(
                scale_dip(combo_slot.right(), dpi)
                    < scale_dip(WINDOW_WIDTH, dpi) - scale_dip(8, dpi)
            );
            let font = font_size_for(combo_slot.id, SETTINGS_FONT_MAX);
            assert!(
                scale_dip(line_height_dip(font), dpi) <= scale_dip(combo_slot.h, dpi),
                "combo {} font {font} clipped at 150% DPI",
                combo_slot.id
            );
        }
        // v2.10.25: every capsule segment stays inside the 900 DIP window at
        // 150 % DPI and is tall enough for the 16 DIP maximum settings font.
        for (page, ids) in [
            (PAGE_UI, &THEME_SEG_IDS[..]),
            (PAGE_TOPBAR, &MONITOR_LABEL_STYLE_SEG_IDS[..]),
            (PAGE_TOPBAR, &CLOCK_FORMAT_SEG_IDS[..]),
            (PAGE_TASKBAR, &TASKBAR_LAYOUT_SEG_IDS[..]),
            (PAGE_TASKBAR, &TASKBAR_NAME_SEG_IDS[..]),
            (PAGE_TASKBAR, &TASKBAR_TIME_FORMAT_SEG_IDS[..]),
        ] {
            for id in ids {
                let segment_slot = slot(page, *id).unwrap();
                assert_eq!(segment_slot.kind, SlotKind::Segment);
                assert!(
                    scale_dip(segment_slot.right(), dpi)
                        < scale_dip(WINDOW_WIDTH, dpi) - scale_dip(8, dpi)
                );
                let font = font_size_for(segment_slot.id, SETTINGS_FONT_MAX);
                assert!(
                    scale_dip(line_height_dip(font), dpi) <= scale_dip(segment_slot.h, dpi),
                    "segment {} font {font} clipped at 150% DPI",
                    segment_slot.id
                );
            }
        }
        // Taskbar segment-font combos fit at 150% DPI.
        for slot_id in [
            TASKBAR_VERSION_FONT_COMBO,
            TASKBAR_MONITOR_FONT_COMBO,
            TASKBAR_ZONE_FONT_COMBO,
        ] {
            let combo_slot = slot(PAGE_TASKBAR, slot_id).unwrap();
            let font = font_size_for(combo_slot.id, SETTINGS_FONT_MAX);
            assert!(scale_dip(line_height_dip(font), dpi) <= scale_dip(combo_slot.h, dpi));
            assert!(scale_dip(combo_slot.right(), dpi) <= scale_dip(CONTENT_RIGHT, dpi));
        }
    }

    #[test]
    fn topbar_device_rows_keep_a_safe_gap_between_checks_and_pickers_at_every_dpi() {
        let rows: [(usize, usize, Option<usize>, Option<usize>, i32); 4] = [
            (2048, 2037, Some(2041), None, 386),
            (MEM_LABEL, 2038, None, None, 420),
            (2049, 2039, Some(2046), Some(2086), 454),
            (2083, 2040, Some(2047), Some(2099), 488),
        ];
        for dpi in TEST_DPIS {
            for (label_id, usage_id, temp_id, picker_id, row_y) in rows {
                let label = slot(PAGE_TOPBAR, label_id).unwrap();
                let usage = slot(PAGE_TOPBAR, usage_id).unwrap();
                assert_eq!(label.y, usage.y + 4);
                assert_eq!(usage.y, row_y);
                assert!(
                    scale_dip(usage.x, dpi) - scale_dip(label.right(), dpi) >= scale_dip(40, dpi),
                    "dpi {dpi}: label {label_id} touches 占用 {usage_id}"
                );
                if let Some(temp_id) = temp_id {
                    let temp = slot(PAGE_TOPBAR, temp_id).unwrap();
                    assert_eq!(temp.y, usage.y);
                    assert!(
                        scale_dip(temp.x, dpi) - scale_dip(usage.right(), dpi) >= scale_dip(8, dpi),
                        "dpi {dpi}: 占用 {usage_id} touches 温度 {temp_id}"
                    );
                    if let Some(picker_id) = picker_id {
                        let picker = slot(PAGE_TOPBAR, picker_id).unwrap();
                        assert_eq!(picker.y, row_y);
                        assert!(
                            scale_dip(picker.x, dpi) - scale_dip(temp.right(), dpi)
                                >= scale_dip(8, dpi),
                            "dpi {dpi}: 温度 {temp_id} touches picker {picker_id}"
                        );
                        assert_eq!(
                            scale_dip(picker.right(), dpi),
                            scale_dip(CONTENT_RIGHT, dpi)
                        );
                        assert!(
                            scale_dip(picker.bottom(), dpi) <= scale_dip(CONTENT_BOTTOM_LIMIT, dpi)
                        );
                    }
                }
            }
            // Network row shares the two check columns.
            let up = slot(PAGE_TOPBAR, 2044).unwrap();
            let down = slot(PAGE_TOPBAR, 2045).unwrap();
            let net = slot(PAGE_TOPBAR, 2036).unwrap();
            assert_eq!(up.x, slot(PAGE_TOPBAR, 2037).unwrap().x);
            assert_eq!(down.x, slot(PAGE_TOPBAR, 2041).unwrap().x);
            assert!(scale_dip(up.x, dpi) - scale_dip(net.right(), dpi) >= scale_dip(8, dpi));
            assert!(scale_dip(down.x, dpi) - scale_dip(up.right(), dpi) >= scale_dip(8, dpi));
            // Style selector row stays clear of its neighbours at every DPI.
            let style_label = slot(PAGE_TOPBAR, MONITOR_LABEL_STYLE_LABEL).unwrap();
            let style_first = slot(PAGE_TOPBAR, MONITOR_LABEL_STYLE_SEG_IDS[0]).unwrap();
            let style_last = slot(PAGE_TOPBAR, MONITOR_LABEL_STYLE_SEG_IDS[2]).unwrap();
            let style_hint = slot(PAGE_TOPBAR, MONITOR_LABEL_STYLE_HINT).unwrap();
            assert!(scale_dip(style_label.right(), dpi) < scale_dip(style_first.x, dpi));
            assert!(scale_dip(style_last.right(), dpi) < scale_dip(style_hint.x, dpi));
            assert!(scale_dip(style_hint.right(), dpi) <= scale_dip(CONTENT_RIGHT, dpi));
            let cpu_y = slot(PAGE_TOPBAR, 2048).unwrap().y;
            let mem_y = slot(PAGE_TOPBAR, MEM_LABEL).unwrap().y;
            let disk_y = slot(PAGE_TOPBAR, 2049).unwrap().y;
            let gpu_y = slot(PAGE_TOPBAR, 2083).unwrap().y;
            let refresh_edit = slot(PAGE_TOPBAR, 2043).unwrap();
            assert!(scale_dip(cpu_y, dpi) < scale_dip(mem_y, dpi));
            assert!(scale_dip(mem_y, dpi) < scale_dip(disk_y, dpi));
            assert!(scale_dip(disk_y, dpi) < scale_dip(gpu_y, dpi));
            assert!(scale_dip(gpu_y + 26, dpi) <= scale_dip(refresh_edit.y, dpi));
            assert_eq!(scale_dip(refresh_edit.x, dpi), scale_dip(404, dpi));
            assert!(scale_dip(refresh_edit.bottom(), dpi) <= scale_dip(CONTENT_BOTTOM_LIMIT, dpi));
            // Clock date-format row stays clear of its neighbours at every DPI.
            let date_combo = slot(PAGE_TOPBAR, DATE_FORMAT_COMBO).unwrap();
            let seconds = slot(PAGE_TOPBAR, SHOW_SECONDS_CHECK).unwrap();
            assert!(scale_dip(date_combo.right(), dpi) < scale_dip(seconds.x, dpi));
            assert!(scale_dip(seconds.right(), dpi) <= scale_dip(CONTENT_RIGHT, dpi));
            // Taskbar page: layout capsule and the pill board stay clear at every DPI.
            let layout_first = slot(PAGE_TASKBAR, TASKBAR_LAYOUT_SEG_IDS[0]).unwrap();
            let layout_last = slot(PAGE_TASKBAR, TASKBAR_LAYOUT_SEG_IDS[1]).unwrap();
            let layout_label = slot(PAGE_TASKBAR, TASKBAR_LAYOUT_LABEL).unwrap();
            assert!(scale_dip(layout_label.right(), dpi) < scale_dip(layout_first.x, dpi));
            assert!(scale_dip(layout_last.right(), dpi) <= scale_dip(CONTENT_RIGHT, dpi));
            // Capsule segments of every pill are contiguous and share one row.
            for (page, ids) in [
                (PAGE_UI, &THEME_SEG_IDS[..]),
                (PAGE_TOPBAR, &MONITOR_LABEL_STYLE_SEG_IDS[..]),
                (PAGE_TOPBAR, &CLOCK_FORMAT_SEG_IDS[..]),
                (PAGE_TASKBAR, &TASKBAR_LAYOUT_SEG_IDS[..]),
                (PAGE_TASKBAR, &TASKBAR_NAME_SEG_IDS[..]),
                (PAGE_TASKBAR, &TASKBAR_TIME_FORMAT_SEG_IDS[..]),
            ] {
                for pair in ids.windows(2) {
                    let left = slot(page, pair[0]).unwrap();
                    let right = slot(page, pair[1]).unwrap();
                    assert_eq!(scale_dip(left.right(), dpi), scale_dip(right.x, dpi));
                    assert_eq!(scale_dip(left.y, dpi), scale_dip(right.y, dpi));
                    assert_eq!(
                        scale_dip(left.bottom(), dpi),
                        scale_dip(right.bottom(), dpi)
                    );
                }
            }
            let board_slot = slot(PAGE_TASKBAR, TASKBAR_PILL_BOARD).unwrap();
            assert_eq!(
                scale_dip(board_slot.right(), dpi),
                scale_dip(CONTENT_RIGHT, dpi)
            );
            assert!(scale_dip(board_slot.x, dpi) < scale_dip(board_slot.right(), dpi));
            let pill_hint = slot(PAGE_TASKBAR, TASKBAR_PILL_HINT).unwrap();
            assert!(scale_dip(pill_hint.bottom(), dpi) <= scale_dip(board_slot.y, dpi));
            // Font segment rows keep their gaps at every DPI.
            let vf_label = slot(PAGE_TASKBAR, TASKBAR_VERSION_FONT_LABEL).unwrap();
            let vf_combo = slot(PAGE_TASKBAR, TASKBAR_VERSION_FONT_COMBO).unwrap();
            let mf_label = slot(PAGE_TASKBAR, TASKBAR_MONITOR_FONT_LABEL).unwrap();
            let mf_combo = slot(PAGE_TASKBAR, TASKBAR_MONITOR_FONT_COMBO).unwrap();
            assert!(scale_dip(vf_label.right(), dpi) < scale_dip(vf_combo.x, dpi));
            assert!(scale_dip(vf_combo.right(), dpi) < scale_dip(mf_label.x, dpi));
            assert!(scale_dip(mf_label.right(), dpi) < scale_dip(mf_combo.x, dpi));
            assert!(scale_dip(mf_combo.right(), dpi) <= scale_dip(CONTENT_RIGHT, dpi));
            assert_eq!(scale_dip(vf_combo.y, dpi), scale_dip(mf_combo.y, dpi));
        }
        // Both pickers share the exact same x=604..876 span (272 DIP).
        for dpi in TEST_DPIS {
            let disk_picker = slot(PAGE_TOPBAR, 2086).unwrap();
            let gpu_picker = slot(PAGE_TOPBAR, 2099).unwrap();
            assert_eq!(scale_dip(disk_picker.x, dpi), scale_dip(604, dpi));
            assert_eq!(scale_dip(disk_picker.right(), dpi), scale_dip(876, dpi));
            assert_eq!(scale_dip(gpu_picker.x, dpi), scale_dip(604, dpi));
            assert_eq!(scale_dip(gpu_picker.right(), dpi), scale_dip(876, dpi));
            assert_eq!(disk_picker.w, gpu_picker.w);
        }
    }

    #[test]
    fn max_settings_font_fits_every_slot_height_at_every_dpi() {
        for dpi in TEST_DPIS {
            for page in 0..PAGE_COUNT {
                for slot in page_slots(page) {
                    let font = font_size_for(slot.id, SETTINGS_FONT_MAX);
                    let needed = scale_dip(line_height_dip(font), dpi);
                    let available = scale_dip(slot.h, dpi);
                    assert!(
                        needed <= available,
                        "dpi {dpi} page {page} slot {} font {font} needs {needed}px but slot is {available}px",
                        slot.id
                    );
                }
            }
        }
    }

    #[test]
    fn font_helpers_reproduce_defaults_and_stay_in_preset_range() {
        assert_eq!(settings_title_dip(13), 20);
        assert_eq!(settings_subtitle_dip(13), 12);
        assert_eq!(settings_section_dip(13), 12);
        assert_eq!(settings_hint_dip(13), 12);
        assert_eq!(font_size_for(2000, 13), 20);
        assert_eq!(font_size_for(2001, 13), 12);
        assert_eq!(font_size_for(SECTION_BASE, 13), 12);
        assert_eq!(font_size_for(2078, 13), 12);
        assert_eq!(font_size_for(2002, 13), 13);
        assert_eq!(font_size_for(2090, 16), 16);
        assert_eq!(font_size_for(2094, 16), 15);
        for body in SETTINGS_FONT_MIN..=SETTINGS_FONT_MAX {
            assert!(valid_settings_font(body));
            assert_eq!(font_size_for(2000, body), settings_title_dip(body));
            assert!(font_size_for(2002, body) == body);
        }
        assert!(!valid_settings_font(SETTINGS_FONT_MIN - 1));
        assert!(!valid_settings_font(SETTINGS_FONT_MAX + 1));
    }

    #[test]
    fn scaling_keeps_every_page_inside_the_window_at_all_dpis() {
        for dpi in TEST_DPIS {
            let window_w = scale_dip(WINDOW_WIDTH, dpi);
            let window_h = scale_dip(WINDOW_HEIGHT, dpi);
            for page in 0..PAGE_COUNT {
                for slot in page_slots(page) {
                    let x = scale_dip(slot.x, dpi);
                    let right = scale_dip(slot.right(), dpi);
                    let y = scale_dip(slot.y, dpi);
                    let bottom = scale_dip(slot.bottom(), dpi);
                    assert!(
                        right <= window_w && bottom <= window_h,
                        "dpi {dpi} page {page} slot {} outside window: {x},{y}..{right},{bottom}",
                        slot.id
                    );
                }
            }
        }
    }

    #[test]
    fn dpi_144_keeps_controls_separated_and_full_width_checks_aligned() {
        let dpi = 144;
        for page in 0..PAGE_COUNT {
            for slot in page_slots(page) {
                for other in page_slots(page) {
                    if slot.id >= other.id {
                        continue;
                    }
                    let a = (
                        scale_dip(slot.x, dpi),
                        scale_dip(slot.y, dpi),
                        scale_dip(slot.right(), dpi),
                        scale_dip(slot.bottom(), dpi),
                    );
                    let b = (
                        scale_dip(other.x, dpi),
                        scale_dip(other.y, dpi),
                        scale_dip(other.right(), dpi),
                        scale_dip(other.bottom(), dpi),
                    );
                    assert!(
                        !(a.0 < b.2 && b.0 < a.2 && a.1 < b.3 && b.1 < a.3),
                        "dpi 144 page {page}: {} and {} overlap after scaling",
                        slot.id,
                        other.id
                    );
                }
            }
        }
        // 150 %: the content column must stay narrower than the client area and
        // the two 300 DIP checkbox columns must not touch.
        assert_eq!(scale_dip(CONTENT_LEFT, dpi), 336);
        assert_eq!(scale_dip(CONTENT_RIGHT, dpi), 1314);
        assert!(scale_dip(CONTENT_RIGHT, dpi) < scale_dip(WINDOW_WIDTH, dpi) - scale_dip(8, dpi));
        assert!(scale_dip(536, dpi) > scale_dip(224 + 300, dpi));
    }
}
