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
pub const WINDOW_HEIGHT: i32 = 640;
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
/// Tallest page bottom (DIP) that still fits a 640 DIP window with its caption.
pub const CONTENT_BOTTOM_LIMIT: i32 = 600;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotKind {
    Label,
    Button,
    Check,
    Edit,
    Combo,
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

/// Page ids, mirroring `SETTINGS_PAGE_*` in `windows_ui.rs`.
pub const PAGE_GENERAL: usize = 0;
pub const PAGE_UI: usize = 1;
pub const PAGE_PARTITIONS: usize = 2;
pub const PAGE_TOPBAR: usize = 3;
pub const PAGE_SEARCH: usize = 4;
pub const PAGE_BACKUP: usize = 5;
pub const PAGE_ABOUT: usize = 6;
pub const PAGE_COUNT: usize = 7;

/// Section-label ids, kept inside the UI's 2000..2200 rebuild range.
pub const SECTION_BASE: usize = 2080;

/// Control ids that are drawn as muted hint/description text rather than body
/// text (they use the hint font size).
pub const HINT_IDS: &[usize] = &[
    2017, 2021, 2042, 2055, 2060, 2062, 2065, 2068, 2078, 2094, 2095, 2098,
];

/// Section labels are `SECTION_BASE`, `SECTION_BASE + 1`, `SECTION_BASE + 2`
/// on every page (some pages use only the first one or two).
pub fn is_section_id(id: usize) -> bool {
    (SECTION_BASE..=SECTION_BASE + 2).contains(&id)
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

const UI: &[Slot] = &[
    label(2000, CONTENT_LEFT, TITLE_Y, 320, 30),
    label(2001, CONTENT_LEFT, SUBTITLE_Y, CONTENT_WIDTH, 22),
    label(2080, CONTENT_LEFT, 96, 220, 22),
    label(2090, CONTENT_LEFT, 124, 300, 30),
    combo(2091, 548, 124, 160, 250),
    label(2094, CONTENT_LEFT, 162, CONTENT_WIDTH, 22),
    label(2081, CONTENT_LEFT, 208, 220, 22),
    label(2092, CONTENT_LEFT, 236, 300, 30),
    combo(2093, 548, 236, 160, 190),
    label(2095, CONTENT_LEFT, 274, CONTENT_WIDTH, 22),
    label(2082, CONTENT_LEFT, 320, 220, 22),
    label(2096, CONTENT_LEFT, 348, 300, 30),
    combo(2097, 548, 348, 160, 130),
    label(2098, CONTENT_LEFT, 386, CONTENT_WIDTH, 22),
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
];

const TOPBAR: &[Slot] = &[
    label(2000, CONTENT_LEFT, TITLE_Y, 320, 30),
    label(2001, CONTENT_LEFT, SUBTITLE_Y, CONTENT_WIDTH, 22),
    label(2080, CONTENT_LEFT, 96, 220, 22),
    check(2030, CONTENT_LEFT, 124, 300),
    check(2031, 536, 124, 300),
    check(2032, CONTENT_LEFT, 160, 300),
    check(2033, 536, 160, 300),
    check(2034, CONTENT_LEFT, 196, 300),
    label(2081, CONTENT_LEFT, 240, 220, 22),
    // Network row: master switch plus independent upload/download.
    check(2036, CONTENT_LEFT, 268, 300),
    check(2044, 536, 268, 150),
    check(2045, 706, 268, 170),
    // Per-hardware rows: hardware label + independent usage/temperature checks
    // (v2.9.3 temperature split, kept on one row per device to save height).
    label(2048, CONTENT_LEFT, 308, 56, 22),
    check(2037, 288, 304, 280),
    check(2041, 580, 304, 288),
    label(2049, CONTENT_LEFT, 344, 56, 22),
    check(2039, 288, 340, 280),
    check(2046, 580, 340, 288),
    label(2083, CONTENT_LEFT, 380, 56, 22),
    check(2040, 288, 376, 280),
    check(2047, 580, 376, 288),
    // Memory has no temperature sensor here; it keeps its own row.
    check(2038, CONTENT_LEFT, 412, 300),
    label(2042, CONTENT_LEFT, 456, 220, 22),
    edit(2043, 460, 452, 120),
    // v2.9.4: which physical GPU the single top-bar GPU field follows.
    label(2084, CONTENT_LEFT, 496, 220, 22),
    combo(2099, 460, 492, 416, 180),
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

const PAGES: [&[Slot]; PAGE_COUNT] = [GENERAL, UI, PARTITIONS, TOPBAR, SEARCH, BACKUP, ABOUT];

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
                assert!(slot.id >= 2000 && slot.id < 2100, "id {}", slot.id);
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
                    (2090, Label),
                    (2091, Combo),
                    (2094, Label),
                    (SECTION_BASE + 1, Label),
                    (2092, Label),
                    (2093, Combo),
                    (2095, Label),
                    (SECTION_BASE + 2, Label),
                    (2096, Label),
                    (2097, Combo),
                    (2098, Label),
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
                ],
            ),
            (
                PAGE_TOPBAR,
                vec![
                    (SECTION_BASE, Label),
                    (2030, Check),
                    (2031, Check),
                    (2032, Check),
                    (2033, Check),
                    (2034, Check),
                    (SECTION_BASE + 1, Label),
                    (2036, Check),
                    (2044, Check),
                    (2045, Check),
                    (2048, Label),
                    (2037, Check),
                    (2041, Check),
                    (2049, Label),
                    (2039, Check),
                    (2046, Check),
                    (2083, Label),
                    (2040, Check),
                    (2047, Check),
                    (2038, Check),
                    (2042, Label),
                    (2043, Edit),
                    (2084, Label),
                    (2099, Combo),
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
    fn seven_pages_include_the_ui_page_in_second_position() {
        assert_eq!(PAGE_COUNT, 7);
        assert_eq!(PAGE_UI, 1);
        assert_eq!(PAGE_PARTITIONS, 2);
        assert_eq!(PAGE_TOPBAR, 3);
        assert_eq!(PAGE_SEARCH, 4);
        assert_eq!(PAGE_BACKUP, 5);
        assert_eq!(PAGE_ABOUT, 6);
        // The UI page offers both font selectors plus the appearance selector
        // as combos next to labels.
        assert_eq!(slot(PAGE_UI, 2091).unwrap().kind, SlotKind::Combo);
        assert_eq!(slot(PAGE_UI, 2093).unwrap().kind, SlotKind::Combo);
        assert_eq!(slot(PAGE_UI, 2097).unwrap().kind, SlotKind::Combo);
        assert_eq!(slot(PAGE_UI, 2090).unwrap().kind, SlotKind::Label);
        assert_eq!(slot(PAGE_UI, 2092).unwrap().kind, SlotKind::Label);
        assert_eq!(slot(PAGE_UI, 2096).unwrap().kind, SlotKind::Label);
        // The status-bar page pairs usage and temperature switches on one row
        // per hardware device (CPU / 硬盘 / GPU).
        for (usage, temperature, label_id) in
            [(2037, 2041, 2048), (2039, 2046, 2049), (2040, 2047, 2083)]
        {
            let usage_slot = slot(PAGE_TOPBAR, usage).unwrap();
            let temp_slot = slot(PAGE_TOPBAR, temperature).unwrap();
            let label_slot = slot(PAGE_TOPBAR, label_id).unwrap();
            assert_eq!(usage_slot.kind, SlotKind::Check);
            assert_eq!(temp_slot.kind, SlotKind::Check);
            assert_eq!(label_slot.kind, SlotKind::Label);
            assert_eq!(
                usage_slot.y, temp_slot.y,
                "usage/temperature must share a row"
            );
            assert!(label_slot.x < usage_slot.x && usage_slot.right() < temp_slot.x);
        }
        // Three device rows occupy 36 DIP each, above the refresh-interval row.
        assert_eq!(slot(PAGE_TOPBAR, 2037).unwrap().y, 304);
        assert_eq!(slot(PAGE_TOPBAR, 2039).unwrap().y, 340);
        assert_eq!(slot(PAGE_TOPBAR, 2040).unwrap().y, 376);
        assert_eq!(slot(PAGE_TOPBAR, 2038).unwrap().y, 412);
        assert_eq!(slot(PAGE_TOPBAR, 2042).unwrap().y, 456);
        // v2.9.4: the GPU picker sits below the refresh-interval row, with a
        // wide combo for adapter names like "GPU 1: NVIDIA GeForce RTX 4070".
        let gpu_label = slot(PAGE_TOPBAR, 2084).unwrap();
        let gpu_combo = slot(PAGE_TOPBAR, 2099).unwrap();
        assert_eq!(gpu_label.kind, SlotKind::Label);
        assert_eq!(gpu_combo.kind, SlotKind::Combo);
        assert_eq!(gpu_label.y, 496);
        assert_eq!(gpu_combo.y, 492);
        assert!(gpu_label.x < gpu_combo.x && gpu_combo.right() <= CONTENT_RIGHT);
        assert!(gpu_combo.right() - gpu_combo.x >= 400);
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
