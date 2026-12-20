//! v2.10.23: pure layout, hit-testing and drop model of the monitor pill board
//! shown on the 「任务栏显示」 settings page.
//!
//! Every pill is a rounded capsule: its body toggles the item on/off and can be
//! dragged to reorder; CPU / GPU / disk pills carry an inner `[°C]` chip that
//! toggles that device's temperature switch. Layout, painting and hit-testing
//! all consume the same [`PillBoardLayout`], so the drawn capsules and the
//! clickable rectangles can never diverge. The module is platform independent
//! (DIP coordinates) so every rule is unit-tested on any host.

use crate::config::{self, ConfigDocument};

/// Board font size (DIP) used to size pill capsules.
pub const BOARD_FONT_DIP: i32 = 13;
pub const PILL_HEIGHT_DIP: i32 = 34;
pub const PILL_GAP_DIP: i32 = 8;
pub const PILL_PAD_X_DIP: i32 = 12;
pub const PILL_TEMP_W_DIP: i32 = 30;
pub const PILL_TEMP_GAP_DIP: i32 = 2;
pub const LANE_PAD_DIP: i32 = 6;
pub const LANE_LABEL_W_DIP: i32 = 46;
pub const LANE_GAP_DIP: i32 = 10;
pub const BOARD_WIDTH_DIP: i32 = 652;
/// Fixed settings-slot height (DIP): fits the two lanes of layout B with one
/// wrapped row each.
pub const BOARD_HEIGHT_DIP: i32 = 158;

/// One temperature sub-toggle rendered as the `[°C]` chip inside a pill.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TempSpec {
    pub key: &'static str,
    pub enabled: bool,
}

/// One capsule candidate of the board.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PillSpec {
    pub key: String,
    pub label: String,
    pub enabled: bool,
    pub temp: Option<TempSpec>,
    /// 0 = single flow (layout A) or upper lane (layout B); 1 = lower lane.
    pub lane: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct PillRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl PillRect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }
    pub fn right(&self) -> i32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }
    pub fn contains(&self, px: i32, py: i32) -> bool {
        self.w > 0
            && self.h > 0
            && px >= self.x
            && px < self.right()
            && py >= self.y
            && py < self.bottom()
    }
}

/// One capsule with its clickable body rect and optional `[°C]` chip rect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PillBox {
    pub key: String,
    pub lane: usize,
    pub label: String,
    pub enabled: bool,
    pub temp_key: Option<&'static str>,
    pub temp_enabled: bool,
    pub rect: PillRect,
    pub temp_rect: Option<PillRect>,
}

/// Backdrop of one lane (a single wrapping flow in layout A, or the 上行 / 下行
/// lanes of layout B).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PillLaneBox {
    pub index: usize,
    pub label: String,
    pub rect: PillRect,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PillBoardLayout {
    pub split: bool,
    pub lanes: Vec<PillLaneBox>,
    pub pills: Vec<PillBox>,
    pub width: i32,
    pub height: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PillHit {
    /// Index into `PillBoardLayout::pills`: capsule body (toggle / drag).
    Body(usize),
    /// Index into `PillBoardLayout::pills`: the inner `[°C]` chip (toggle temp).
    Temp(usize),
}

impl PillBoardLayout {
    /// Same-source hit test: `[°C]` chips win over their capsule body.
    pub fn hit(&self, x: i32, y: i32) -> Option<PillHit> {
        for (index, pill) in self.pills.iter().enumerate() {
            if let Some(temp) = pill.temp_rect {
                if temp.contains(x, y) {
                    return Some(PillHit::Temp(index));
                }
            }
        }
        for (index, pill) in self.pills.iter().enumerate() {
            if pill.rect.contains(x, y) {
                return Some(PillHit::Body(index));
            }
        }
        None
    }

    pub fn lane_indices(&self, lane: usize) -> Vec<usize> {
        self.pills
            .iter()
            .enumerate()
            .filter(|(_, pill)| pill.lane == lane)
            .map(|(index, _)| index)
            .collect()
    }

    pub fn lane_keys(&self, lane: usize) -> Vec<String> {
        self.pills
            .iter()
            .filter(|pill| pill.lane == lane)
            .map(|pill| pill.key.clone())
            .collect()
    }

    /// Drop target for dragging pill `dragged` to pointer `(x, y)`: the lane
    /// under the pointer (nearest lane when outside both) and the insertion
    /// index inside that lane, counted without the dragged pill itself.
    ///
    /// v2.10.24: in layout B lane `0` = 上行, `1` = 下行, `2` = 独立 (version
    /// only). Lane selection is tolerant: the boundary between two lanes is the
    /// mid-line of the gap between them, so dragging across the gap or onto the
    /// other lane's half always resolves (no need to stab a thin strip). Only
    /// the version pill can target the 独立 lane; other pills fall to 上行/下行.
    pub fn drop_target(&self, dragged: usize, x: i32, y: i32) -> (usize, usize) {
        if !self.split {
            return (0, self.insertion_index_in(0, dragged, x, y));
        }
        let lane_rect = |index: usize| -> Option<PillRect> {
            self.lanes
                .iter()
                .find(|lane| lane.index == index)
                .map(|lane| lane.rect)
        };
        let (l0, l1, l2) = (lane_rect(0), lane_rect(1), lane_rect(2));
        let dragged_key = self
            .pills
            .get(dragged)
            .map(|pill| pill.key.as_str())
            .unwrap_or("");
        if dragged_key == "version" {
            if let (Some(independent), Some(upper)) = (l2, l0) {
                let boundary = (independent.bottom() + upper.y) / 2;
                if y < boundary {
                    return (2, 0);
                }
            }
        }
        let lane = match (l0, l1) {
            (Some(upper), Some(lower)) => {
                let boundary = (upper.bottom() + lower.y) / 2;
                if y < boundary {
                    0
                } else {
                    1
                }
            }
            (Some(_), None) => 0,
            _ => 1,
        };
        (lane, self.insertion_index_in(lane, dragged, x, y))
    }

    fn insertion_index_in(&self, lane: usize, dragged: usize, x: i32, y: i32) -> usize {
        let mut index = 0;
        for pill_index in self.lane_indices(lane) {
            if pill_index == dragged {
                continue;
            }
            let rect = self.pills[pill_index].rect;
            let before = if y >= rect.bottom() {
                true
            } else if y < rect.y {
                false
            } else {
                x >= rect.x + rect.w / 2
            };
            if before {
                index += 1;
            } else {
                break;
            }
        }
        index
    }

    /// v2.10.24: lane index of the insertion preview, clamped for layout A.
    pub fn lane_bounds(&self, lane: usize) -> Option<PillRect> {
        self.lanes
            .iter()
            .find(|item| item.index == lane)
            .map(|item| item.rect)
    }
}

/// Deterministic text width estimate (DIP) for pill sizing; the Windows board
/// measures with GDI and passes that closure, tests use this fallback.
pub fn estimate_text_width_dip(text: &str, font_dip: i32) -> i32 {
    let font_dip = font_dip.max(1);
    let mut units: i64 = 0;
    for ch in text.chars() {
        let w = if ch.is_ascii() {
            if ch == ' ' {
                32
            } else if ch.is_ascii_alphanumeric() {
                62
            } else {
                46
            }
        } else {
            100
        };
        units += w;
    }
    ((units * font_dip as i64 + 50) / 100) as i32
}

/// Natural capsule width (DIP) for one spec at the default board font.
pub fn pill_width(spec: &PillSpec) -> i32 {
    pill_width_for(&spec.label, spec.temp.is_some())
}

pub fn pill_width_for(label: &str, has_temp: bool) -> i32 {
    pill_width_at(label, has_temp, BOARD_FONT_DIP)
}

/// Natural capsule width (DIP) at a specific settings body font size.
pub fn pill_width_at(label: &str, has_temp: bool, font_dip: i32) -> i32 {
    let text_w = estimate_text_width_dip(label, font_dip) + 6;
    let temp_w = if has_temp {
        PILL_TEMP_GAP_DIP + PILL_TEMP_W_DIP.max(font_dip * 2 + 4)
    } else {
        0
    };
    (PILL_PAD_X_DIP + text_w + temp_w + PILL_PAD_X_DIP).max(56)
}

/// Pure board layout at the default board font.
pub fn layout_pill_board(specs: &[PillSpec], split: bool, width_dip: i32) -> PillBoardLayout {
    layout_pill_board_at(specs, split, width_dip, BOARD_FONT_DIP)
}

/// Pure board layout. In layout A (`split = false`) all pills flow in one lane
/// (ignoring `spec.lane`); in layout B the pills are placed in the 上行
/// (`lane = 0`) and 下行 (`lane = 1`) lanes, wrapping inside each lane.
/// `font_dip` is the settings body font the board is painted with.
pub fn layout_pill_board_at(
    specs: &[PillSpec],
    split: bool,
    width_dip: i32,
    font_dip: i32,
) -> PillBoardLayout {
    let width = width_dip.max(120);
    // v2.10.24: 版本号与时间等宽 —— both capsules take the larger of the two
    // natural widths so they align strictly in every layout.
    let mut widths: Vec<i32> = specs
        .iter()
        .map(|spec| pill_width_at(&spec.label, spec.temp.is_some(), font_dip))
        .collect();
    let version_index = specs.iter().position(|spec| spec.key == "version");
    let time_index = specs.iter().position(|spec| spec.key == "time");
    if let (Some(version), Some(time)) = (version_index, time_index) {
        let shared = widths[version].max(widths[time]);
        widths[version] = shared;
        widths[time] = shared;
    }
    let chip_w = PILL_TEMP_W_DIP.max(font_dip * 2 + 4);
    let mut lanes: Vec<PillLaneBox> = Vec::new();
    let mut pills: Vec<PillBox> = Vec::new();
    if !split {
        let lane_label = String::new();
        let content_x = LANE_PAD_DIP;
        let content_w = (width - 2 * LANE_PAD_DIP).max(40);
        let mut x = content_x;
        let mut y = LANE_PAD_DIP;
        let mut rows = 0;
        for (spec_index, spec) in specs.iter().enumerate() {
            let pw = widths[spec_index];
            if x > content_x && x + pw > content_x + content_w {
                x = content_x;
                y += PILL_HEIGHT_DIP + PILL_GAP_DIP;
                rows += 1;
            }
            if rows == 0 {
                rows = 1;
            }
            let temp_rect = spec.temp.as_ref().map(|_| {
                PillRect::new(
                    x + pw - PILL_PAD_X_DIP - chip_w,
                    y + (PILL_HEIGHT_DIP - 22) / 2,
                    chip_w,
                    22,
                )
            });
            pills.push(PillBox {
                key: spec.key.clone(),
                lane: 0,
                label: spec.label.clone(),
                enabled: spec.enabled,
                temp_key: spec.temp.as_ref().map(|t| t.key),
                temp_enabled: spec.temp.as_ref().is_some_and(|t| t.enabled),
                rect: PillRect::new(x, y, pw, PILL_HEIGHT_DIP),
                temp_rect,
            });
            x += pw + PILL_GAP_DIP;
        }
        let lane_h =
            LANE_PAD_DIP * 2 + rows.max(1) * PILL_HEIGHT_DIP + (rows.max(1) - 1) * PILL_GAP_DIP;
        lanes.push(PillLaneBox {
            index: 0,
            label: lane_label,
            rect: PillRect::new(0, 0, width, lane_h),
        });
        return PillBoardLayout {
            split: false,
            lanes,
            pills,
            width,
            height: lane_h,
        };
    }
    // Layout B (v2.10.24): three visible drop zones — 独立 (version
    // standalone slot on top), 上行 (lane 0) and 下行 (lane 1). One row each
    // costs 3 * 46 + 2 * 10 = 158 DIP, exactly BOARD_HEIGHT_DIP.
    let content_x = LANE_PAD_DIP + LANE_LABEL_W_DIP;
    let content_w = (width - content_x - LANE_PAD_DIP).max(40);
    let rows_of = |lane_index: usize| -> i32 {
        let mut x = content_x;
        let mut rows = 1;
        for (spec_index, spec) in specs.iter().enumerate() {
            if spec.lane != lane_index {
                continue;
            }
            let pw = widths[spec_index];
            if x > content_x && x + pw > content_x + content_w {
                x = content_x;
                rows += 1;
            }
            x += pw + PILL_GAP_DIP;
        }
        rows
    };
    let lane_height = |rows: i32| -> i32 {
        let rows = rows.max(1);
        LANE_PAD_DIP * 2 + rows * PILL_HEIGHT_DIP + (rows - 1) * PILL_GAP_DIP
    };
    let independent_h = lane_height(rows_of(2));
    let upper_y = independent_h + LANE_GAP_DIP;
    let upper_h = lane_height(rows_of(0));
    let lower_y = upper_y + upper_h + LANE_GAP_DIP;
    let lower_h = lane_height(rows_of(1));
    let origin_y = [upper_y, lower_y, 0];
    let lane_labels = ["上行", "下行", "独立"];
    for lane_index in [0usize, 1, 2] {
        let mut x = content_x;
        let mut y = origin_y[lane_index] + LANE_PAD_DIP;
        for (spec_index, spec) in specs.iter().enumerate() {
            if spec.lane != lane_index {
                continue;
            }
            let pw = widths[spec_index];
            if x > content_x && x + pw > content_x + content_w {
                x = content_x;
                y += PILL_HEIGHT_DIP + PILL_GAP_DIP;
            }
            let temp_rect = spec.temp.as_ref().map(|_| {
                PillRect::new(
                    x + pw - PILL_PAD_X_DIP - chip_w,
                    y + (PILL_HEIGHT_DIP - 22) / 2,
                    chip_w,
                    22,
                )
            });
            pills.push(PillBox {
                key: spec.key.clone(),
                lane: lane_index,
                label: spec.label.clone(),
                enabled: spec.enabled,
                temp_key: spec.temp.as_ref().map(|t| t.key),
                temp_enabled: spec.temp.as_ref().is_some_and(|t| t.enabled),
                rect: PillRect::new(x, y, pw, PILL_HEIGHT_DIP),
                temp_rect,
            });
            x += pw + PILL_GAP_DIP;
        }
    }
    lanes.push(PillLaneBox {
        index: 0,
        label: lane_labels[0].to_owned(),
        rect: PillRect::new(0, upper_y, width, upper_h),
    });
    lanes.push(PillLaneBox {
        index: 1,
        label: lane_labels[1].to_owned(),
        rect: PillRect::new(0, lower_y, width, lower_h),
    });
    lanes.push(PillLaneBox {
        index: 2,
        label: lane_labels[2].to_owned(),
        rect: PillRect::new(0, 0, width, independent_h),
    });
    let height = (lower_y + lower_h).max(independent_h);
    PillBoardLayout {
        split: true,
        lanes,
        pills,
        width,
        height,
    }
}

fn pill_label(key: &str) -> String {
    match key {
        "netUp" => "↑ 上行".to_owned(),
        "netDown" => "↓ 下行".to_owned(),
        other => config::taskbar_item_label(other).to_owned(),
    }
}

/// Default lane (layout B) of a pill that is not stored in either row.
fn default_lane(key: &str) -> usize {
    if matches!(key, "cpu" | "gpu") {
        0
    } else {
        1
    }
}

/// Builds the board specs from the live config. When `split` is true the specs
/// are ordered lane by lane (独立 first, then 上行, then 下行); otherwise in the
/// global 8-pill order.
pub fn build_board_specs(config: &ConfigDocument, split: bool) -> Vec<PillSpec> {
    let pills = config.taskbar_pill_order();
    let row1 = config.taskbar_split_row1();
    let row2 = config.taskbar_split_row2();
    let make = |key: &String, lane: usize| -> PillSpec {
        let temp = config::taskbar_pill_temp_key(key).map(|temp_key| TempSpec {
            key: temp_key,
            enabled: config.taskbar_left_item(temp_key),
        });
        PillSpec {
            key: key.clone(),
            label: pill_label(key),
            enabled: config.taskbar_left_item(key),
            temp,
            lane,
        }
    };
    if !split {
        return pills.iter().map(|key| make(key, 0)).collect();
    }
    // v2.10.24: `version` lives in lane 2 (独立) unless the user dragged it
    // into 上行 (row1 → lane 0) or 下行 (row2 → lane 1).
    let lane_of = |key: &String| -> usize {
        if row1.contains(key) {
            0
        } else if row2.contains(key) {
            1
        } else if key == "version" {
            2
        } else {
            default_lane(key)
        }
    };
    let mut specs: Vec<PillSpec> = Vec::with_capacity(pills.len());
    for lane in [2usize, 0, 1] {
        for key in &pills {
            if lane_of(key) == lane {
                specs.push(make(key, lane));
            }
        }
    }
    specs
}

/// Toggles one pill's display switch; returns the updated document.
pub fn apply_pill_toggle(config: &ConfigDocument, key: &str) -> ConfigDocument {
    let mut doc = config.clone();
    doc.toggle_taskbar_pill(key);
    doc
}

/// Toggles one device `[°C]` temperature switch; returns the updated document.
/// v2.10.24: temperature is bundled into its device part, so only the switch
/// changes (no separate column / row token is moved).
pub fn apply_temp_toggle(config: &ConfigDocument, temp_key: &str) -> ConfigDocument {
    let mut doc = config.clone();
    let next = !config.taskbar_left_item(temp_key);
    doc.set_taskbar_left_item(temp_key, next);
    doc
}

/// Applies a drop of pill `dragged_key` at `(target_lane, target_index)` and
/// returns the updated document (order and, in layout B, row ownership).
/// `target_lane` is ignored in layout A, `target_index` is clamped to the lane.
pub fn apply_pill_drop(
    config: &ConfigDocument,
    split: bool,
    dragged_key: &str,
    target_lane: usize,
    target_index: usize,
) -> ConfigDocument {
    let mut doc = config.clone();
    if !config::TASKBAR_PILL_KEYS.contains(&dragged_key) {
        return doc;
    }
    if !split {
        let moved = config::move_pill_item(&doc.taskbar_pill_order(), dragged_key, target_index);
        doc.set_taskbar_pill_order(&moved);
        return doc;
    }
    // v2.10.24: `version` is draggable into 独立 (lane 2) / 上行 (0) / 下行 (1);
    // `taskbarVersionPos` is derived from where it lands (left vs inline).
    if dragged_key == "version" {
        match target_lane {
            0 => {
                doc.set_taskbar_version_lane(1);
            }
            1 => {
                doc.set_taskbar_version_lane(2);
            }
            _ => {
                doc.set_taskbar_version_lane(0);
                return doc;
            }
        }
        let row_keys = if target_lane == 0 {
            doc.taskbar_split_row1()
        } else {
            doc.taskbar_split_row2()
        };
        let lane_keys: Vec<String> = doc
            .taskbar_pill_order()
            .into_iter()
            .filter(|key| row_keys.iter().any(|item| item == key))
            .collect();
        let moved = config::reorder_pill_in_lane(
            &doc.taskbar_item_order(),
            &lane_keys,
            dragged_key,
            target_index,
        );
        doc.set_taskbar_pill_order(&moved);
        return doc;
    }
    if !doc.taskbar_left_item(dragged_key) {
        // An off pill keeps its row ownership; dragging only reorders it.
        let moved = config::move_pill_item(&doc.taskbar_pill_order(), dragged_key, target_index);
        doc.set_taskbar_pill_order(&moved);
        return doc;
    }
    // Only 上行 (0) and 下行 (1) accept non-version pills; the 独立 lane maps to 上行.
    let lane = if target_lane > 1 { 0 } else { target_lane };
    let row1 = doc.taskbar_split_row1();
    let row2 = doc.taskbar_split_row2();
    let already_in_target = if lane == 0 {
        row1.iter().any(|key| key == dragged_key)
    } else {
        row2.iter().any(|key| key == dragged_key)
    };
    if !already_in_target {
        doc.set_taskbar_split_row_item(lane as u8 + 1, dragged_key, true);
    }
    let row_keys = if lane == 0 {
        doc.taskbar_split_row1()
    } else {
        doc.taskbar_split_row2()
    };
    let lane_keys: Vec<String> = doc
        .taskbar_pill_order()
        .into_iter()
        .filter(|key| row_keys.iter().any(|item| item == key))
        .collect();
    let moved = config::reorder_pill_in_lane(
        &doc.taskbar_item_order(),
        &lane_keys,
        dragged_key,
        target_index,
    );
    doc.set_taskbar_pill_order(&moved);
    doc
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn full_config() -> ConfigDocument {
        let mut doc = ConfigDocument::from_value(json!({}));
        doc.set_taskbar_left_item("time", true);
        doc
    }

    #[test]
    fn v21023_board_specs_have_eight_pills_with_inner_temp_chips() {
        let doc = full_config();
        let specs = build_board_specs(&doc, false);
        let keys: Vec<&str> = specs.iter().map(|s| s.key.as_str()).collect();
        assert_eq!(
            keys,
            vec!["version", "cpu", "gpu", "mem", "disk", "netUp", "netDown", "time"]
        );
        let temp_keys: Vec<Option<&str>> = specs
            .iter()
            .map(|s| s.temp.as_ref().map(|t| t.key))
            .collect();
        assert_eq!(
            temp_keys,
            vec![
                None,
                Some("cpuTemp"),
                Some("gpuTemp"),
                None,
                Some("diskTemp"),
                None,
                None,
                None
            ]
        );
        assert!(specs.iter().all(|s| s.enabled));
        // Every pill with a temp chip is wider than the same label without it.
        let cpu = &specs[1];
        assert!(pill_width(cpu) > pill_width_for(&cpu.label, false));
        // Turning the temps off is reflected on the chips, turning a pill off dims it.
        let mut toggled = doc.clone();
        toggled.set_taskbar_left_item("cpuTemp", false);
        toggled.set_taskbar_left_item("diskTemp", false);
        toggled.set_taskbar_left_item("time", false);
        let specs = build_board_specs(&toggled, false);
        assert!(!specs[1].temp.as_ref().unwrap().enabled);
        assert!(specs[2].temp.as_ref().unwrap().enabled);
        assert!(!specs[4].temp.as_ref().unwrap().enabled);
        assert!(!specs[7].enabled);
    }

    #[test]
    fn v21023_layout_a_pills_flow_inside_the_board_with_same_source_hits() {
        let doc = full_config();
        let specs = build_board_specs(&doc, false);
        let layout = layout_pill_board(&specs, false, BOARD_WIDTH_DIP);
        assert_eq!(layout.pills.len(), 8);
        assert_eq!(layout.lanes.len(), 1);
        assert_eq!(layout.width, BOARD_WIDTH_DIP);
        assert!(
            layout.height <= BOARD_HEIGHT_DIP,
            "height {}",
            layout.height
        );
        for pill in &layout.pills {
            assert!(pill.rect.x >= LANE_PAD_DIP);
            assert!(pill.rect.right() <= BOARD_WIDTH_DIP - LANE_PAD_DIP);
            assert!(pill.rect.bottom() <= layout.height);
            // Body hit (left padding) and temp chip hit (right chip) are distinct.
            assert_eq!(
                layout.hit(pill.rect.x + 2, pill.rect.y + pill.rect.h / 2),
                Some(PillHit::Body(
                    layout.pills.iter().position(|p| p.key == pill.key).unwrap()
                ))
            );
            if let Some(temp) = pill.temp_rect {
                assert!(pill.rect.x <= temp.x && temp.right() <= pill.rect.right());
                assert!(pill.rect.y <= temp.y && temp.bottom() <= pill.rect.bottom());
                let index = layout.pills.iter().position(|p| p.key == pill.key).unwrap();
                assert_eq!(
                    layout.hit(temp.x + temp.w / 2, temp.y + temp.h / 2),
                    Some(PillHit::Temp(index)),
                    "temp chip of {} wins over the body",
                    pill.key
                );
            }
        }
        // Pills never overlap each other.
        for (i, a) in layout.pills.iter().enumerate() {
            for b in layout.pills.iter().skip(i + 1) {
                let overlap = a.rect.x < b.rect.right()
                    && b.rect.x < a.rect.right()
                    && a.rect.y < b.rect.bottom()
                    && b.rect.y < a.rect.bottom();
                assert!(!overlap, "{} overlaps {}", a.key, b.key);
            }
        }
        // Empty board area hits nothing.
        assert_eq!(layout.hit(2, layout.height - 1), None);
    }

    #[test]
    fn v21023_layout_b_shows_two_lanes_and_lane_drop_targets() {
        let mut doc = full_config();
        doc.set_taskbar_left_layout("split");
        let specs = build_board_specs(&doc, true);
        // v2.10.24: lane 2 = 独立 (version standalone); lane 0 = 上行 (cpu/gpu);
        // lane 1 = 下行 (mem/disk/netUp/netDown/time).
        let lane0: Vec<&str> = specs
            .iter()
            .filter(|s| s.lane == 0)
            .map(|s| s.key.as_str())
            .collect();
        let lane1: Vec<&str> = specs
            .iter()
            .filter(|s| s.lane == 1)
            .map(|s| s.key.as_str())
            .collect();
        let lane2: Vec<&str> = specs
            .iter()
            .filter(|s| s.lane == 2)
            .map(|s| s.key.as_str())
            .collect();
        assert_eq!(lane2, vec!["version"]);
        assert_eq!(lane0, vec!["cpu", "gpu"]);
        assert_eq!(lane1, vec!["mem", "disk", "netUp", "netDown", "time"]);
        let layout = layout_pill_board(&specs, true, BOARD_WIDTH_DIP);
        assert!(layout.split);
        assert_eq!(layout.lanes.len(), 3);
        assert_eq!(layout.lanes[0].label, "上行");
        assert_eq!(layout.lanes[1].label, "下行");
        assert_eq!(layout.lanes[2].label, "独立");
        assert!(layout.lanes[0].rect.bottom() <= layout.lanes[1].rect.y);
        assert!(layout.lanes[2].rect.bottom() <= layout.lanes[0].rect.y);
        assert_eq!(layout.height, BOARD_HEIGHT_DIP);
        for pill in &layout.pills {
            let lane = layout
                .lanes
                .iter()
                .find(|lane| lane.index == pill.lane)
                .unwrap();
            assert!(pill.rect.x >= LANE_PAD_DIP + LANE_LABEL_W_DIP);
            assert!(pill.rect.y >= lane.rect.y && pill.rect.bottom() <= lane.rect.bottom());
        }
        // 版本号与时间胶囊 strictly share one width.
        let vw = layout.pills.iter().find(|p| p.key == "version").unwrap().rect.w;
        let tw = layout.pills.iter().find(|p| p.key == "time").unwrap().rect.w;
        assert_eq!(vw, tw);
        // Tolerant lane boundaries: mid-gap belongs to the lane below/above,
        // and the 独立 lane only accepts the version pill.
        let cpu_index = layout.pills.iter().position(|p| p.key == "cpu").unwrap();
        let version_index = layout.pills.iter().position(|p| p.key == "version").unwrap();
        let gap_y = (layout.lanes[0].rect.bottom() + layout.lanes[1].rect.y) / 2;
        assert_eq!(layout.drop_target(cpu_index, 200, gap_y).0, 1);
        assert_eq!(layout.drop_target(cpu_index, 200, gap_y - 1).0, 0);
        let ind_gap_y = (layout.lanes[2].rect.bottom() + layout.lanes[0].rect.y) / 2;
        assert_eq!(layout.drop_target(version_index, 200, ind_gap_y - 1).0, 2);
        assert_eq!(layout.drop_target(version_index, 200, ind_gap_y).0, 0);
        assert_eq!(layout.drop_target(cpu_index, 200, 2).0, 0);
        // Dropping cpu at the start of lane 1 resolves to lane 1, index 0.
        let lane1_pill = layout.pills.iter().find(|p| p.key == "mem").unwrap();
        let (lane, index) = layout.drop_target(
            cpu_index,
            lane1_pill.rect.x + 1,
            lane1_pill.rect.y + lane1_pill.rect.h / 2,
        );
        assert_eq!(lane, 1);
        assert_eq!(index, 0);
        let netdown = layout.pills.iter().find(|p| p.key == "netDown").unwrap();
        let (lane, index) = layout.drop_target(
            cpu_index,
            netdown.rect.right() + 4,
            netdown.rect.y + netdown.rect.h / 2,
        );
        assert_eq!((lane, index), (1, 4));
    }

    #[test]
    fn v21023_pill_drop_moves_order_in_layout_a_and_rows_in_layout_b() {
        let doc = full_config();
        // Layout A: drag disk to the front.
        let dropped = apply_pill_drop(&doc, false, "disk", 0, 0);
        assert_eq!(
            dropped.taskbar_pill_order(),
            vec!["disk", "version", "cpu", "gpu", "mem", "netUp", "netDown", "time"]
        );
        // Layout B: drag cpu from 上行 to 下行 before index 1 (after mem).
        let split = apply_pill_drop(&doc, true, "cpu", 1, 1);
        assert!(split.taskbar_split_row2().iter().any(|k| k == "cpu"));
        assert!(!split.taskbar_split_row1().iter().any(|k| k == "cpu"));
        // Temperature is bundled in the cpu part (v2.10.24) — it is never a
        // standalone row token, so nothing extra is added to row 2.
        assert!(!split.taskbar_split_row2().iter().any(|k| k == "cpuTemp"));
        // Within the lane the order follows the global pill order: mem, cpu, ...
        let order = split.taskbar_pill_order();
        let mem_at = order.iter().position(|k| k == "mem").unwrap();
        let cpu_at = order.iter().position(|k| k == "cpu").unwrap();
        assert_eq!(cpu_at, mem_at + 1, "order={order:?}");
        // Dragging version to the lower lane moves it inline into row 2 at index 2.
        let split = apply_pill_drop(&doc, true, "version", 1, 2);
        assert!(split.taskbar_split_row2().iter().any(|k| k == "version"));
        assert_eq!(split.taskbar_version_pos(), "inline");
        let lane2: Vec<String> = split
            .taskbar_pill_order()
            .into_iter()
            .filter(|k| split.taskbar_split_row2().iter().any(|item| item == k))
            .collect();
        assert_eq!(lane2[2], "version");
        // Dragging version into the upper lane makes it inline in row 1 at index 1.
        let split = apply_pill_drop(&doc, true, "version", 0, 1);
        assert!(split.taskbar_split_row1().iter().any(|k| k == "version"));
        assert_eq!(split.taskbar_version_pos(), "inline");
        let lane1: Vec<String> = split
            .taskbar_pill_order()
            .into_iter()
            .filter(|k| split.taskbar_split_row1().iter().any(|item| item == k))
            .collect();
        assert_eq!(lane1[1], "version");
        assert_eq!(lane1[0], "cpu");
        // Dragging version to the 独立 lane (2) restores the standalone label.
        let split = apply_pill_drop(&split, true, "version", 2, 0);
        assert_eq!(split.taskbar_version_pos(), "left");
        assert!(!split.taskbar_split_row1().iter().any(|k| k == "version"));
        assert!(!split.taskbar_split_row2().iter().any(|k| k == "version"));
        let specs = build_board_specs(&split, true);
        assert!(specs
            .iter()
            .any(|s| s.key == "version" && s.lane == 2));
        // Unknown keys are ignored.
        assert_eq!(
            apply_pill_drop(&doc, false, "nope", 0, 0).taskbar_item_order(),
            doc.taskbar_item_order()
        );
    }

    #[test]
    fn v21024_layout_a_version_and_time_pills_share_one_width() {
        let doc = full_config();
        let specs = build_board_specs(&doc, false);
        let layout = layout_pill_board(&specs, false, BOARD_WIDTH_DIP);
        let version = layout.pills.iter().find(|p| p.key == "version").unwrap();
        let time = layout.pills.iter().find(|p| p.key == "time").unwrap();
        assert_eq!(version.rect.w, time.rect.w);
        assert_eq!(layout.lanes.len(), 1);
    }

    #[test]
    fn v21023_pill_and_temp_toggles_update_the_document() {
        let doc = full_config();
        let off = apply_pill_toggle(&doc, "time");
        assert!(!off.taskbar_left_item("time"));
        let on = apply_pill_toggle(&off, "time");
        assert!(on.taskbar_left_item("time"));
        let no_temp = apply_temp_toggle(&doc, "diskTemp");
        assert!(no_temp.taskbar_left_item("disk"));
        assert!(!no_temp.taskbar_left_item("diskTemp"));
        let back = apply_temp_toggle(&no_temp, "diskTemp");
        assert!(back.taskbar_left_item("diskTemp"));
        assert!(back.taskbar_left_item("disk"));
        assert!(back.taskbar_item_order().iter().any(|k| k == "disk"));
    }
}
