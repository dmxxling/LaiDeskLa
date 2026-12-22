//! The single monitor line for the 28 DIP top bar, and its width-based degradation.
//!
//! Every field is laid out in fixed-width slots so a value change only redraws the
//! digits: percentages and temperatures live in a slot as wide as two digits
//! (`"88"`) and are right-aligned inside it (display capped at 99 so `DrawTextW`
//! never truncates `100`), network rates live in a slot as wide as `"888.8"`
//! (always one decimal place, right-aligned, no zero padding), units sit in their
//! own fixed slots (`K`/`M`/`G`/`T`, `%`, `°C`), and labels never move. Because a
//! tier's total width is constant regardless of the values, the same tier stays
//! selected from frame to frame. Labels are English by default (`CPU `/`MEM `/
//! `DISK `/`GPU `) and can be switched to Chinese (`CPU `/`内存 `/`硬盘 `/`显卡 `)
//! through the `monitorLabelLang` setting (v2.9.6). Since v2.9.9 (#5196) each
//! of the four items also has its own language (`cpuLabel` / `memLabel` /
//! `diskLabel` / `gpuLabel`) so mixed lines such as `内存 58%  DISK 63%
//! GPU 23%` render exactly as configured.
//!
//! Full width (`↑1.2M ↓8.0M  CPU 12%  CPU温度 54°C  MEM 58%  DISK 63% 45°C  GPU 23% 56°C`),
//! then narrower screens drop the drive first, then GPU/temperature detail, and finally
//! everything if even network plus CPU and memory does not fit. Widths are measured by
//! the caller (GDI in the app, an estimate in tests), so this file stays pure.

use crate::config::{TOPBAR_FONT_MAX, TOPBAR_FONT_MIN};
use crate::monitor::model::{GpuDetail, Snapshot, Volume};

/// Monitor label language (`monitorLabelLang`, v2.9.6): English labels by
/// default (`CPU `/`MEM `/`DISK `/`GPU `), or Chinese (`CPU `/`CPU温度 `/
/// `内存 `/`硬盘 `/`显卡 `).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LabelLang {
    En,
    Zh,
    /// v2.10.22: single-character labels (`C` / `M` / `D` / `G`, `C°` / `G°`).
    Short,
}

/// Normalize `monitorLabelLang`: `"zh"` → Chinese, `"short"` → single-letter,
/// anything else (missing, `"en"`, unknown) → English.
pub fn normalize_label_lang(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "zh" => "zh".to_owned(),
        "short" => "short".to_owned(),
        _ => "en".to_owned(),
    }
}

/// Normalize the unified `monitorLabelStyle`: `en` (default) / `zh` / `short`.
pub fn normalize_label_style(raw: &str) -> String {
    normalize_label_lang(raw)
}

impl LabelLang {
    /// Parse a `monitorLabelLang` / `monitorLabelStyle` value; unknown values
    /// fall back to English.
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "zh" => LabelLang::Zh,
            "short" => LabelLang::Short,
            _ => LabelLang::En,
        }
    }

    /// Normalized `en` / `zh` / `short` value for this language.
    pub fn code(self) -> &'static str {
        match self {
            LabelLang::En => "en",
            LabelLang::Zh => "zh",
            LabelLang::Short => "short",
        }
    }

    pub fn cpu(self) -> &'static str {
        match self {
            LabelLang::Short => "C ",
            LabelLang::En | LabelLang::Zh => "CPU ",
        }
    }

    pub fn cpu_temp(self) -> &'static str {
        match self {
            LabelLang::Short => "C° ",
            LabelLang::En | LabelLang::Zh => "CPU温度 ",
        }
    }

    pub fn mem(self) -> &'static str {
        match self {
            LabelLang::Zh => "内存 ",
            LabelLang::Short => "M ",
            LabelLang::En => "MEM ",
        }
    }

    pub fn disk(self) -> &'static str {
        match self {
            LabelLang::Zh => "硬盘 ",
            LabelLang::Short => "D ",
            LabelLang::En => "DISK ",
        }
    }

    pub fn gpu(self) -> &'static str {
        match self {
            LabelLang::Zh => "显卡 ",
            LabelLang::Short => "G ",
            LabelLang::En => "GPU ",
        }
    }

    pub fn gpu_temp(self) -> &'static str {
        match self {
            LabelLang::Short => "G° ",
            LabelLang::En | LabelLang::Zh => "GPU温度 ",
        }
    }
}

/// Per-item label languages (v2.9.9, #5196): each monitored item picks its own
/// English or Chinese label, with the legacy `monitorLabelLang` value as the
/// default for any item without an explicit setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LabelLangs {
    pub cpu: LabelLang,
    pub disk: LabelLang,
    pub gpu: LabelLang,
    pub mem: LabelLang,
}

impl LabelLangs {
    /// All four items use the same language (legacy `monitorLabelLang`).
    pub fn uniform(lang: LabelLang) -> Self {
        Self {
            cpu: lang,
            disk: lang,
            gpu: lang,
            mem: lang,
        }
    }

    /// Parse the four per-item codes (`en` / `zh`, unknown → English).
    pub fn parse(cpu: &str, disk: &str, gpu: &str, mem: &str) -> Self {
        Self {
            cpu: LabelLang::parse(cpu),
            disk: LabelLang::parse(disk),
            gpu: LabelLang::parse(gpu),
            mem: LabelLang::parse(mem),
        }
    }

    pub fn cpu_label(self) -> &'static str {
        self.cpu.cpu()
    }

    pub fn cpu_temp_label(self) -> &'static str {
        self.cpu.cpu_temp()
    }

    pub fn disk_label(self) -> &'static str {
        self.disk.disk()
    }

    pub fn gpu_label(self) -> &'static str {
        self.gpu.gpu()
    }

    pub fn mem_label(self) -> &'static str {
        self.mem.mem()
    }

    pub fn gpu_temp_label(self) -> &'static str {
        self.gpu.gpu_temp()
    }
}

/// Text colour class; the caller maps it to a bar colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Labels, units, separators: `TEXT_MUTED`.
    Muted,
    /// Numbers: `TEXT_MAIN`.
    Value,
    /// Above a threshold: the bar's accent green.
    Alert,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub text: String,
    pub tone: Tone,
}

impl Run {
    fn new(text: impl Into<String>, tone: Tone) -> Self {
        Self {
            text: text.into(),
            tone,
        }
    }
}

/// How wide a [`Piece`]'s slot is and how its text is aligned inside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    /// Natural width of the run's own text (constant labels and separators).
    Natural,
    /// Fixed width of two digits (`"88"`), right-aligned (monitor percentages,
    /// temperatures and date/time fields; displayed values are capped at 99).
    Digits2,
    /// Fixed width of the widest rate number (`"888.8"`), right-aligned (all
    /// network rates, always one decimal place; leading zeros are not shown).
    Rate,
    /// Fixed width of the widest candidate string, left-aligned (units whose
    /// glyph changes with the value: `K`/`M`/`G`/`T`, `AM`/`PM`, or a unit that
    /// must reserve space even when the value is missing: `%`, `C`).
    Widest(&'static [&'static str]),
    /// Fixed-width upload/download arrow slot. The caller draws the arrow with
    /// thick GDI strokes and sizes the slot from [`topbar_arrow_slot`], so the
    /// glyph is wider and bolder than a text arrow at every DPI/theme.
    Arrow,
    /// v2.10.24: explicit fixed pixel width (used to give the `version` and
    /// `time` labels one shared equal width).
    Fixed(i32),
    /// v2.10.25: monitor prefix badge slot. The leading label / arrow of a
    /// taskbar monitor item is drawn centred inside a small rounded badge that
    /// matches the `2 3 4 5` zone number badges (same height, radius, stroke);
    /// the carried value is the badge side in px. Width = badge box width + a
    /// small gap to the value field, so percentages/temperatures are never
    /// enclosed.
    PrefixBadge(i32),
}

/// One drawable piece of a line. `run: None` reserves the slot's width without
/// drawing anything (an optional value such as a missing drive temperature).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    pub run: Option<Run>,
    pub slot: Slot,
}

impl Piece {
    /// Constant label or separator text, drawn at its natural width.
    pub fn label(text: impl Into<String>, tone: Tone) -> Self {
        Self {
            run: Some(Run::new(text, tone)),
            slot: Slot::Natural,
        }
    }

    /// Numeric monitor value (percentage or temperature, displayed at most 99),
    /// right-aligned in a fixed two-digit slot.
    pub fn number(text: impl Into<String>, tone: Tone) -> Self {
        Self {
            run: Some(Run::new(text, tone)),
            slot: Slot::Digits2,
        }
    }

    /// Empty two-digit slot (missing optional value).
    pub fn blank_number() -> Self {
        Self {
            run: None,
            slot: Slot::Digits2,
        }
    }

    /// Network rate number, right-aligned in a fixed slot as wide as `"888.8"`
    /// (always one decimal place; no leading zeros are drawn, only reserved).
    pub fn rate(text: impl Into<String>, tone: Tone) -> Self {
        Self {
            run: Some(Run::new(text, tone)),
            slot: Slot::Rate,
        }
    }

    /// Two-digit numeric field (date/time), right-aligned in a fixed slot.
    pub fn digits2(text: impl Into<String>, tone: Tone) -> Self {
        Self {
            run: Some(Run::new(text, tone)),
            slot: Slot::Digits2,
        }
    }

    /// Unit in a fixed-width slot sized by the widest candidate glyph.
    pub fn unit(text: impl Into<String>, tone: Tone, candidates: &'static [&'static str]) -> Self {
        Self {
            run: Some(Run::new(text, tone)),
            slot: Slot::Widest(candidates),
        }
    }

    /// Empty unit slot (missing optional value).
    pub fn blank_unit(candidates: &'static [&'static str]) -> Self {
        Self {
            run: None,
            slot: Slot::Widest(candidates),
        }
    }

    /// Upload/download arrow in its fixed wide slot (drawn as thick GDI strokes).
    pub fn arrow(text: impl Into<String>, tone: Tone) -> Self {
        Self {
            run: Some(Run::new(text, tone)),
            slot: Slot::Arrow,
        }
    }
}

/// Wide pixel grid: width of one slot under the caller's `measure` function.
pub fn piece_width(piece: &Piece, measure: &dyn Fn(&str) -> i32) -> i32 {
    match piece.slot {
        Slot::Natural => piece
            .run
            .as_ref()
            .map(|run| measure(&run.text))
            .unwrap_or(0),
        Slot::Digits2 => measure("88"),
        Slot::Rate => measure("888.8"),
        Slot::Widest(candidates) => candidates
            .iter()
            .map(|text| measure(text))
            .max()
            .unwrap_or(0),
        // Both directions share the same fixed width (measured once on "↑").
        Slot::Arrow => measure("↑"),
        Slot::Fixed(width) => width.max(0),
        Slot::PrefixBadge(side) => {
            let text = piece
                .run
                .as_ref()
                .map(|run| run.text.as_str())
                .unwrap_or("");
            let (box_w, gap) = prefix_badge_geometry(text, side, measure);
            box_w + gap
        }
    }
}

/// v2.10.25: side (px) of the rounded square badges shared by the taskbar-left
/// zone number badges (`2`/`3`/`4`/`5`) and the monitor prefix badges. Both use
/// the same 62 % of the row height rule so a monitor badge is exactly as tall
/// as the partition number badge on the same bar.
pub fn taskbar_badge_side(row_h: i32) -> i32 {
    taskbar_badge_side_pct(row_h, 62)
}

/// v2.10.26: badge side for an explicit percentage of the row height
/// (`taskbarBadgeScale`: 46 / 62 / 78 / 92). `62` is identical to
/// [`taskbar_badge_side`] so the default scale keeps the v2.10.25 look.
pub fn taskbar_badge_side_pct(row_h: i32, pct: i32) -> i32 {
    let row_h = row_h.max(1);
    let pct = pct.clamp(30, 96);
    ((row_h * pct) / 100).clamp(8, (row_h - 2).max(8))
}

/// v2.10.25: badge box width + gap to the following value for a monitor prefix
/// label (`CPU` / `内存` / `C` / `G` …) or arrow (`↑` / `↓`). Single glyphs and
/// arrows get the exact square of the zone number badge; multi-character
/// labels widen only to their measured label width (the text is then painted
/// at [`prefix_badge_font_px`] = 72 % of the badge side, which leaves a small
/// even margin inside the box). `measure` is evaluated on the trimmed label
/// text so the width matches the GDI mask painted inside the badge.
pub fn prefix_badge_geometry(text: &str, side: i32, measure: &dyn Fn(&str) -> i32) -> (i32, i32) {
    let side = side.max(1);
    let trimmed = text.trim();
    let box_w = if trimmed.is_empty() || matches!(trimmed, "↑" | "↓") {
        side
    } else {
        measure(trimmed).max(0).max(side)
    };
    let gap = (side * 25 / 100).max(3);
    (box_w, gap)
}

/// v2.10.25: glyph height (px) of the text inside a monitor prefix badge —
/// same 72 % of the badge side rule the zone number badges use.
pub fn prefix_badge_font_px(side: i32) -> i32 {
    ((side.max(1) * 72) / 100).max(6)
}

/// v2.10.25: true for the six clickable monitor metric keys.
pub fn is_monitor_metric_key(key: &str) -> bool {
    matches!(key, "cpu" | "gpu" | "mem" | "disk" | "netUp" | "netDown")
}

/// v2.10.25: gives the leading label/arrow piece of one monitor column the
/// prefix-badge slot (badge side in px). Returns true when it tagged a piece.
pub fn tag_prefix_badge(pieces: &mut [Piece], side: i32) -> bool {
    if let Some(first) = pieces.first_mut() {
        if first.run.is_some() {
            first.slot = Slot::PrefixBadge(side.max(1));
            return true;
        }
    }
    false
}

/// v2.10.25: tags the leading piece of every monitor metric part (not
/// `version` / `time`). Used for layout A's single monitor row.
pub fn apply_monitor_prefix_badges(parts: &mut [Part], side: i32) {
    for part in parts.iter_mut() {
        if is_monitor_metric_key(part.metric) {
            tag_prefix_badge(&mut part.pieces, side);
        }
    }
}

/// Total pixel width of a piece list under `measure`.
pub fn pieces_width(pieces: &[Piece], measure: &dyn Fn(&str) -> i32) -> i32 {
    pieces.iter().map(|piece| piece_width(piece, measure)).sum()
}

/// Start offset that horizontally centres a line of `total_width` inside the
/// band `[left, right]` (all in the same unit, pixels or DIP). The line never
/// starts left of `left`; when it is wider than the band it starts at `left`.
///
/// Used by the top-bar monitor readout: because every slot has a fixed width,
/// `total_width` is constant for the chosen tier, so the centred start stays on
/// the same pixel while only the digits change.
pub fn centered_offset(left: i32, right: i32, total_width: i32) -> i32 {
    let available = (right - left).max(0);
    left + (available - total_width.max(0)).max(0) / 2
}

/// Pixel span `(offset, width)` of the metric whose leading label starts with
/// `prefix` (`"GPU "`, `"CPU "`, …) inside a flattened, fitted piece list,
/// measured with `measure`. `None` when the metric is not shown (switched off
/// or dropped by the width tier). The span excludes the separator that follows
/// the metric, so it is exactly the clickable top-bar field.
pub fn metric_span(
    pieces: &[Piece],
    prefix: &str,
    measure: &dyn Fn(&str) -> i32,
) -> Option<(i32, i32)> {
    let mut x = 0;
    let mut start: Option<i32> = None;
    for piece in pieces {
        let width = piece_width(piece, measure);
        let text = piece
            .run
            .as_ref()
            .map(|run| run.text.as_str())
            .unwrap_or("");
        let separator = piece.slot == Slot::Natural && text == SEPARATOR;
        if separator {
            if let Some(left) = start {
                return Some((left, x - left));
            }
        } else if start.is_none() && text.starts_with(prefix) {
            start = Some(x);
        }
        x += width;
    }
    start.map(|left| (left, x - left))
}

/// Like [`metric_span`], matching the first prefix that is present in the
/// line. Used for the English/Chinese monitor labels (`"DISK "`/`"硬盘 "`,
/// `"GPU "`/`"显卡 "`) so a left click keeps working after the label language
/// switch (v2.9.6).
pub fn metric_span_any(
    pieces: &[Piece],
    prefixes: &[&str],
    measure: &dyn Fn(&str) -> i32,
) -> Option<(i32, i32)> {
    prefixes
        .iter()
        .find_map(|prefix| metric_span(pieces, prefix, measure))
}

/// Title and values lines for one row of the GPU details popup: `GPU 1:
/// <name>` with `[顶栏显示]` on the adapter the top-bar field follows, then the
/// card's live utilisation and temperature (`--` when unsupported).
pub fn gpu_detail_text(detail: &GpuDetail) -> (String, String) {
    let name = detail.name.trim();
    let name = if name.is_empty() {
        "未知显卡"
    } else {
        name
    };
    let title = format!(
        "GPU {}: {}{}",
        detail.index + 1,
        name,
        if detail.is_selected {
            "  [顶栏显示]"
        } else {
            ""
        }
    );
    let util = match detail.util_percent {
        Some(percent) if percent.is_finite() => {
            format!("{}%", percent.round().clamp(0.0, 100.0) as i32)
        }
        _ => "--".to_owned(),
    };
    let temp = match detail.temp_c {
        Some(celsius) => format!("{celsius}°C"),
        None => "--".to_owned(),
    };
    (title, format!("占用 {util}    温度 {temp}"))
}

/// Byte count in GB with one decimal place, for the disk details popup
/// (`476.8 GB`).
pub fn fmt_gb(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1_073_741_824.0)
}

/// Title and values lines for one row of the disk details popup:
/// `C: <型号/名称>` with `[顶栏显示]` on the volume the top-bar field follows,
/// then used/total capacity in GB, usage percentage and the volume's disk
/// temperature (`45°C`, or `--` when unsupported).
pub fn disk_detail_text(volume: &Volume, is_selected: bool) -> (String, String) {
    let drive = drive_label(&volume.mount);
    let name = volume.name.trim();
    let name = if name.is_empty() {
        "本地磁盘"
    } else {
        name
    };
    let title = format!(
        "{} {}{}",
        drive,
        name,
        if is_selected { "  [顶栏显示]" } else { "" }
    );
    let used = volume.total_bytes.saturating_sub(volume.free_bytes);
    let percent = if volume.used_percent.is_finite() {
        volume.used_percent.round().clamp(0.0, 100.0) as i32
    } else {
        0
    };
    let temp = match volume.temp_c {
        Some(celsius) => format!("{celsius}°C"),
        None => "--".to_owned(),
    };
    (
        title,
        format!(
            "已用 {} / {}    占用 {}%    温度 {}",
            fmt_gb(used),
            fmt_gb(volume.total_bytes),
            percent,
            temp
        ),
    )
}

/// One metric of the line and the narrowest tier that still shows it.
///
/// Tiers are cumulative: at `level` everything with `tier <= level` is drawn, so a
/// lower level is a shorter line.
/// - 4 full: network, CPU, memory, drive, GPU, CPU temperature
/// - 3 medium: drive dropped (and therefore no drive temperature)
/// - 2 narrow: network, CPU, memory only
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub tier: u8,
    pub pieces: Vec<Piece>,
    /// Stable monitor item key (`netUp` / `netDown` / `cpu` / `cpuTemp` /
    /// `mem` / `disk` / `gpu` / `gpuTemp`, or `version` / `time` for the
    /// taskbar rows). Independent of the visible label language so switching to
    /// single-letter labels can never confuse switch filtering or row ownership.
    pub metric: &'static str,
}

/// Tier of the always-visible items.
pub const TIER_NARROW: u8 = 2;
/// Tier where GPU and CPU temperature join.
pub const TIER_MEDIUM: u8 = 3;
/// Tier where the drive joins.
pub const TIER_FULL: u8 = 4;

/// Separator between metrics (two spaces, muted).
const SEPARATOR: &str = "  ";

/// CPU/disk/memory above this percentage switch to the accent colour.
const ALERT_PERCENT: f64 = 90.0;
/// GPU above this percentage switches to the accent colour.
const ALERT_GPU_PERCENT: f64 = 95.0;

const RATE_UNITS: &[&str] = &["K", "M", "G", "T"];
const PERCENT_GLYPHS: &[&str] = &["%"];
const TEMPERATURE_GLYPHS: &[&str] = &["°C"];
const AM_PM_GLYPHS: &[&str] = &["AM", "PM"];

/// Compact network rate split into a numeric string and its unit.
///
/// Every value is formatted with exactly one decimal place (`0.0`, `2.2`,
/// `13.6`, `146.5`, `999.9`), so the number always fits the fixed `"888.8"`
/// slot. Values at or above 999.95 promote to the next unit (so `999.9K` is
/// the largest `K` reading and the next step is `1.0M`), keeping the scaled
/// value below 999.95 and the text within `"888.8"` (at most three integer
/// digits, a decimal point and one decimal digit).
pub fn fmt_rate_parts(value: f64) -> (String, &'static str) {
    let mut scaled = value.abs() / 1024.0;
    let mut unit = 0;
    while scaled >= 999.95 && unit < RATE_UNITS.len() - 1 {
        scaled /= 1024.0;
        unit += 1;
    }
    let number = format!("{scaled:.1}");
    (number, RATE_UNITS[unit])
}

/// Compact network rate for the bar (`2.2K`, `13.6K`, `146.5K`, `8.0M`).
pub fn fmt_rate_compact(value: f64) -> String {
    let (number, unit) = fmt_rate_parts(value);
    format!("{number}{unit}")
}

/// Network rate with a per-second suffix for the detailed-traffic popup
/// (`1.2M/s`, `146K/s`).
pub fn fmt_rate_detail(value: f64) -> String {
    format!("{}/s", fmt_rate_compact(value.max(0.0)))
}

/// Cumulative byte count for the detailed-traffic popup (`0 B`, `12.3 KB`,
/// `1.2 GB`), 1024-based like the rates.
pub fn fmt_bytes(bytes: u64) -> String {
    const UNITS: &[&str] = &["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0usize;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else if value < 9.95 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.0} {}", UNITS[unit])
    }
}

/// Percentage number text (`0`–`99`, capped for the two-digit slot) or `--`
/// when unavailable. The alert tone still uses the raw value.
fn pct_number(value: Option<f64>) -> String {
    match value {
        Some(number) if number.is_finite() => {
            format!("{}", number.round().clamp(0.0, 99.0) as i32)
        }
        Some(_) => "--".to_owned(),
        None => "--".to_owned(),
    }
}

/// Temperature number text (`0`–`99`, capped for the two-digit slot) or `--`
/// when unavailable. The alert tone still uses the raw value.
fn temp_number(value: Option<i32>) -> String {
    match value {
        Some(number) => format!("{}", number.clamp(0, 99)),
        None => "--".to_owned(),
    }
}

fn tone_for(percent: f64) -> Tone {
    if percent >= ALERT_PERCENT {
        Tone::Alert
    } else {
        Tone::Value
    }
}

/// Temperature at or above this value switches to the alert colour, matching
/// how usage percentages use `Tone::Alert` above their threshold.
const ALERT_TEMPERATURE_C: i32 = 85;

fn temperature_tone(celsius: Option<i32>) -> Tone {
    match celsius {
        Some(value) if value >= ALERT_TEMPERATURE_C => Tone::Alert,
        _ => Tone::Value,
    }
}

/// Drive label from a mount point (`C:\` → `C:`).
pub fn drive_label(mount: &str) -> String {
    match mount.chars().next() {
        Some(letter) if letter.is_ascii_alphabetic() => format!("{letter}:"),
        _ => mount.trim_end_matches('\\').to_owned(),
    }
}

fn percent_pieces(value: Option<f64>, tone: Tone) -> Vec<Piece> {
    vec![
        Piece::number(pct_number(value), tone),
        Piece::unit("%", Tone::Muted, PERCENT_GLYPHS),
    ]
}

/// Optional temperature sub-field with a reserved slot: a missing value leaves
/// the same blank space so the fields after it never move. Only the number is
/// bright (alert when hot); the `°C` unit stays muted like every other unit.
fn temperature_pieces(value: Option<i32>) -> Vec<Piece> {
    match value {
        Some(number) => {
            let tone = temperature_tone(Some(number));
            vec![
                Piece::label(" ", Tone::Muted),
                Piece::number(temp_number(Some(number)), tone),
                Piece::unit("°C", Tone::Muted, TEMPERATURE_GLYPHS),
            ]
        }
        None => vec![
            Piece::label(" ", Tone::Muted),
            Piece::blank_number(),
            Piece::blank_unit(TEMPERATURE_GLYPHS),
        ],
    }
}

/// All metrics the line can show, with their tier. Order is left-to-right.
pub fn parts(snapshot: &Snapshot) -> Vec<Part> {
    parts_with_network_directions(snapshot, true, true, true)
}

/// Build the line with a legacy network master toggle and independent upload/download
/// visibility. The master toggle always suppresses both directions. Labels are
/// English (`LabelLang::En`).
pub fn parts_with_network_directions(
    snapshot: &Snapshot,
    network_enabled: bool,
    upload_enabled: bool,
    download_enabled: bool,
) -> Vec<Part> {
    parts_with_lang(
        snapshot,
        network_enabled,
        upload_enabled,
        download_enabled,
        LabelLang::En,
    )
}

/// Build the line with network visibility switches and the chosen label
/// language (`monitorLabelLang`, v2.9.6); all four items share `lang`.
pub fn parts_with_lang(
    snapshot: &Snapshot,
    network_enabled: bool,
    upload_enabled: bool,
    download_enabled: bool,
    lang: LabelLang,
) -> Vec<Part> {
    parts_with_label_langs(
        snapshot,
        network_enabled,
        upload_enabled,
        download_enabled,
        LabelLangs::uniform(lang),
    )
}

/// Build the line with network visibility switches and independent label
/// languages for CPU / memory / disk / GPU (v2.9.9, #5196).
pub fn parts_with_label_langs(
    snapshot: &Snapshot,
    network_enabled: bool,
    upload_enabled: bool,
    download_enabled: bool,
    langs: LabelLangs,
) -> Vec<Part> {
    let mut parts = Vec::new();
    if network_enabled && (upload_enabled || download_enabled) {
        let mut net_pieces = Vec::new();
        let mut first_direction = true;
        if upload_enabled {
            net_pieces.push(Piece::arrow("↑", Tone::Muted));
            match snapshot.net.as_ref() {
                Some(net) => {
                    let (number, unit) = fmt_rate_parts(net.tx_bps);
                    net_pieces.push(Piece::rate(number, Tone::Value));
                    net_pieces.push(Piece::unit(unit, Tone::Muted, RATE_UNITS));
                }
                None => {
                    net_pieces.push(Piece::rate("--", Tone::Value));
                    net_pieces.push(Piece::blank_unit(RATE_UNITS));
                }
            }
            first_direction = false;
        }
        if download_enabled {
            if !first_direction {
                net_pieces.push(Piece::label(" ", Tone::Muted));
            }
            net_pieces.push(Piece::arrow("↓", Tone::Muted));
            match snapshot.net.as_ref() {
                Some(net) => {
                    let (number, unit) = fmt_rate_parts(net.rx_bps);
                    net_pieces.push(Piece::rate(number, Tone::Value));
                    net_pieces.push(Piece::unit(unit, Tone::Muted, RATE_UNITS));
                }
                None => {
                    net_pieces.push(Piece::rate("--", Tone::Value));
                    net_pieces.push(Piece::blank_unit(RATE_UNITS));
                }
            }
        }
        parts.push(Part {
            tier: TIER_NARROW,
            pieces: net_pieces,
            metric: "network",
        });
    }

    let cpu_tone = snapshot.cpu_percent.map(tone_for).unwrap_or(Tone::Value);
    let mut cpu_pieces = vec![Piece::label(langs.cpu_label(), Tone::Muted)];
    cpu_pieces.extend(percent_pieces(snapshot.cpu_percent, cpu_tone));
    parts.push(Part {
        tier: TIER_NARROW,
        pieces: cpu_pieces,
        metric: "cpu",
    });

    let cpu_temp_tone = temperature_tone(snapshot.cpu_temp_c);
    parts.push(Part {
        tier: TIER_MEDIUM,
        pieces: vec![
            Piece::label(langs.cpu_temp_label(), Tone::Muted),
            Piece::number(temp_number(snapshot.cpu_temp_c), cpu_temp_tone),
            Piece::unit("°C", Tone::Muted, TEMPERATURE_GLYPHS),
        ],
        metric: "cpuTemp",
    });

    if let Some(memory) = &snapshot.mem {
        let tone = tone_for(memory.percent);
        let mut memory_pieces = vec![Piece::label(langs.mem_label(), Tone::Muted)];
        memory_pieces.extend(percent_pieces(Some(memory.percent), tone));
        parts.push(Part {
            tier: TIER_NARROW,
            pieces: memory_pieces,
            metric: "mem",
        });
    }

    if let Some(disk) = snapshot.primary_disk() {
        let tone = tone_for(disk.used_percent);
        let mut disk_pieces = vec![Piece::label(langs.disk_label(), Tone::Muted)];
        disk_pieces.extend(percent_pieces(Some(disk.used_percent), tone));
        disk_pieces.extend(temperature_pieces(disk.temp_c));
        parts.push(Part {
            tier: TIER_FULL,
            pieces: disk_pieces,
            metric: "disk",
        });
    }

    let gpu_percent = snapshot.gpu.util_percent;
    let gpu_tone = match gpu_percent {
        Some(percent) if percent >= ALERT_GPU_PERCENT => Tone::Alert,
        _ => Tone::Value,
    };
    let mut gpu_pieces = vec![Piece::label(langs.gpu_label(), Tone::Muted)];
    gpu_pieces.extend(percent_pieces(gpu_percent, gpu_tone));
    gpu_pieces.extend(temperature_pieces(
        snapshot
            .gpu
            .temp_c
            .map(|temp| temp.min(i32::MAX as u32) as i32),
    ));
    parts.push(Part {
        tier: TIER_MEDIUM,
        pieces: gpu_pieces,
        metric: "gpu",
    });

    parts
}

/// Flatten the pieces of one tier, with separators between metrics.
fn flatten(parts: &[Part], level: u8) -> Vec<Piece> {
    let mut pieces: Vec<Piece> = Vec::new();
    let mut first = true;
    for part in parts.iter().filter(|part| part.tier <= level) {
        if !first {
            pieces.push(Piece::label(SEPARATOR, Tone::Muted));
        }
        first = false;
        pieces.extend(part.pieces.iter().cloned());
    }
    pieces
}

/// Apply the user's monitor switches to the built parts. The temperature
/// switches are independent per device (v2.9.3): disabling GPU or disk
/// temperature trims only the trailing temperature sub-field (space + number +
/// unit) while the usage percentage stays; CPU temperature is its own part.
pub fn apply_item_switches(
    parts: Vec<Part>,
    items: &std::collections::BTreeMap<String, bool>,
) -> Vec<Part> {
    let enabled = |key: &str| items.get(key).copied().unwrap_or(true);
    let mut kept = Vec::new();
    for mut part in parts {
        match part.metric {
            "netUp" | "netDown" | "network" => {
                if enabled("network") {
                    kept.push(part);
                }
            }
            "cpuTemp" => {
                if enabled("cpuTemperature") {
                    kept.push(part);
                }
            }
            "cpu" => {
                if enabled("cpu") {
                    kept.push(part);
                }
            }
            "mem" => {
                if enabled("memory") {
                    kept.push(part);
                }
            }
            "gpu" => {
                if !enabled("gpu") {
                    continue;
                }
                if !enabled("gpuTemperature") && part.pieces.len() >= 4 {
                    let keep = part.pieces.len() - 3;
                    part.pieces.truncate(keep);
                }
                if !part.pieces.is_empty() {
                    kept.push(part);
                }
            }
            "disk" => {
                if !enabled("disk") {
                    continue;
                }
                if !enabled("diskTemperature") && part.pieces.len() >= 4 {
                    let keep = part.pieces.len() - 3;
                    part.pieces.truncate(keep);
                }
                if !part.pieces.is_empty() {
                    kept.push(part);
                }
            }
            _ => kept.push(part),
        }
    }
    kept
}

/// v2.10.21: one network direction (`↑` upload or `↓` download) as its own
/// compact part so the taskbar-left bar can show them independently.
fn network_direction_part(snapshot: &Snapshot, up: bool) -> Part {
    let mut pieces = vec![Piece::arrow(if up { "↑" } else { "↓" }, Tone::Muted)];
    match snapshot.net.as_ref() {
        Some(net) => {
            let (number, unit) = fmt_rate_parts(if up { net.tx_bps } else { net.rx_bps });
            pieces.push(Piece::rate(number, Tone::Value));
            pieces.push(Piece::unit(unit, Tone::Muted, RATE_UNITS));
        }
        None => {
            pieces.push(Piece::rate("--", Tone::Value));
            pieces.push(Piece::blank_unit(RATE_UNITS));
        }
    }
    Part {
        tier: TIER_NARROW,
        pieces,
        metric: if up { "netUp" } else { "netDown" },
    }
}

/// v2.10.22 / v2.10.23: taskbar-left disk part built from the selected volume
/// (`Snapshot::primary_disk`, following `diskDrive` / `diskChoice`), label
/// styled by the shared `LabelLangs` (English / Chinese / single-letter) and
/// with an optional temperature sub-field: `with_temp` comes from the separate
/// `diskTemp` switch (v2.10.23), so `disk=true, diskTemp=false` renders only
/// `DISK 63%` / `硬盘 63%` / `D 63%` without any `°C`.
fn taskbar_disk_part(snapshot: &Snapshot, langs: LabelLangs, with_temp: bool) -> Option<Part> {
    let disk = snapshot.primary_disk()?;
    let tone = tone_for(disk.used_percent);
    let mut pieces = vec![Piece::label(langs.disk_label(), Tone::Muted)];
    pieces.extend(percent_pieces(Some(disk.used_percent), tone));
    if with_temp {
        if disk.temp_c.is_some() {
            pieces.extend(temperature_pieces(disk.temp_c));
        }
    }
    Some(Part {
        tier: TIER_FULL,
        pieces,
        metric: "disk",
    })
}

/// v2.10.21 / v2.10.22: builds the taskbar-left monitor parts with independent
/// switches and the user's `taskbarItemOrder`. Supported keys: `netUp` (↑),
/// `netDown` (↓), `cpu`, `cpuTemp`, `gpu`, `gpuTemp`, `mem`, `disk` (v2.10.22).
/// Each metric is its own [`Part`] tagged with a stable `metric` key; the
/// returned order strictly follows `order` (unknown/missing keys are ignored
/// here; callers pass a normalized order from `ConfigDocument::taskbar_item_order`).
pub fn taskbar_left_parts_ordered(
    snapshot: &Snapshot,
    items: &std::collections::BTreeMap<String, bool>,
    langs: LabelLangs,
    order: &[String],
) -> Vec<Part> {
    let enabled = |key: &str| items.get(key).copied().unwrap_or(true);
    let mut available: Vec<Part> = Vec::new();
    if enabled("netUp") {
        available.push(network_direction_part(snapshot, true));
    }
    if enabled("netDown") {
        available.push(network_direction_part(snapshot, false));
    }
    // v2.10.24: temperature is no longer a separate column / Part — it follows
    // the device percentage inside the same cell: `CPU 12% 54°C`,
    // `GPU 23% 56°C`, `硬盘 63% 45°C`. Turning a `*Temp` switch off trims only
    // the trailing temperature field; turning the device switch off hides the
    // whole cell (temperature included).
    if enabled("cpu") {
        let tone = snapshot.cpu_percent.map(tone_for).unwrap_or(Tone::Value);
        let mut pieces = vec![Piece::label(langs.cpu_label(), Tone::Muted)];
        pieces.extend(percent_pieces(snapshot.cpu_percent, tone));
        if enabled("cpuTemp") {
            pieces.extend(temperature_pieces(snapshot.cpu_temp_c));
        }
        available.push(Part {
            tier: TIER_MEDIUM,
            pieces,
            metric: "cpu",
        });
    }
    if enabled("mem") {
        if let Some(memory) = &snapshot.mem {
            let tone = tone_for(memory.percent);
            let mut pieces = vec![Piece::label(langs.mem_label(), Tone::Muted)];
            pieces.extend(percent_pieces(Some(memory.percent), tone));
            available.push(Part {
                tier: TIER_NARROW,
                pieces,
                metric: "mem",
            });
        }
    }
    if enabled("gpu") {
        let gpu_percent = snapshot.gpu.util_percent;
        let gpu_tone = match gpu_percent {
            Some(percent) if percent >= ALERT_GPU_PERCENT => Tone::Alert,
            _ => Tone::Value,
        };
        let mut pieces = vec![Piece::label(langs.gpu_label(), Tone::Muted)];
        pieces.extend(percent_pieces(gpu_percent, gpu_tone));
        if enabled("gpuTemp") {
            pieces.extend(temperature_pieces(
                snapshot
                    .gpu
                    .temp_c
                    .map(|value| value.min(i32::MAX as u32) as i32),
            ));
        }
        available.push(Part {
            tier: TIER_MEDIUM,
            pieces,
            metric: "gpu",
        });
    }
    if enabled("disk") {
        if let Some(disk) = taskbar_disk_part(snapshot, langs, enabled("diskTemp")) {
            available.push(disk);
        }
    }
    let mut ordered = Vec::with_capacity(available.len());
    for key in order {
        if let Some(part) = available.iter().find(|part| part.metric == key.as_str()) {
            if !ordered
                .iter()
                .any(|existing: &Part| existing.metric == part.metric)
            {
                ordered.push(part.clone());
            }
        }
    }
    // Keys omitted from `order` (hand-edited caller) are appended in the
    // canonical default order rather than silently dropped.
    for key in crate::config::TASKBAR_ITEM_ORDER_DEFAULT {
        if let Some(part) = available.iter().find(|part| part.metric == key) {
            if !ordered
                .iter()
                .any(|existing: &Part| existing.metric == part.metric)
            {
                ordered.push(part.clone());
            }
        }
    }
    ordered
}

/// v2.10.21 compatibility wrapper: default [`crate::config::TASKBAR_ITEM_ORDER_DEFAULT`].
pub fn taskbar_left_parts(
    snapshot: &Snapshot,
    items: &std::collections::BTreeMap<String, bool>,
    langs: LabelLangs,
) -> Vec<Part> {
    let default_order: Vec<String> = crate::config::TASKBAR_ITEM_ORDER_DEFAULT
        .iter()
        .map(|key| (*key).to_owned())
        .collect();
    taskbar_left_parts_ordered(snapshot, items, langs, &default_order)
}

/// v2.10.22: orders arbitrary taskbar parts (monitor items plus the optional
/// `version` / `time` parts) by `taskbarItemOrder`. Parts whose key is not in
/// the normalized order are appended in their current order.
pub fn order_taskbar_parts(mut parts: Vec<Part>, order: &[String]) -> Vec<Part> {
    let rank = |metric: &str| -> usize {
        order
            .iter()
            .position(|key| key == metric)
            .unwrap_or(usize::MAX)
    };
    parts.sort_by_key(|part| rank(part.metric));
    parts
}

/// Pick the widest tier that fits `available_px`, measured by `measure`. Returns an
/// empty vector when even network + CPU + memory does not fit (the bar then shows
/// nothing rather than an ellipsised fragment). Because numeric slots are fixed
/// width, the chosen tier never changes just because a value gained a digit.
pub fn fit(parts: &[Part], available_px: i32, measure: &dyn Fn(&str) -> i32) -> Vec<Piece> {
    if available_px <= 0 {
        return Vec::new();
    }
    for level in (TIER_NARROW..=TIER_FULL).rev() {
        let pieces = flatten(parts, level);
        if pieces.is_empty() {
            continue;
        }
        if pieces_width(&pieces, measure) <= available_px {
            return pieces;
        }
    }
    Vec::new()
}

/// v2.10.24: the chosen width tier's parts as per-metric piece groups (no
/// separators), using the exact same tier decision as [`fit`]. The taskbar
/// monitor frames and click rects derive from these groups, so the drawn cell
/// and its hit box can never diverge from the painted text.
pub fn fit_groups(
    parts: &[Part],
    available_px: i32,
    measure: &dyn Fn(&str) -> i32,
) -> Vec<(String, Vec<Piece>)> {
    if available_px <= 0 {
        return Vec::new();
    }
    for level in (TIER_NARROW..=TIER_FULL).rev() {
        let groups: Vec<(String, Vec<Piece>)> = parts
            .iter()
            .filter(|part| part.tier <= level)
            .map(|part| (part.metric.to_owned(), part.pieces.clone()))
            .collect();
        if groups.is_empty() {
            continue;
        }
        let separator = measure(SEPARATOR);
        let total: i32 = groups
            .iter()
            .map(|(_, pieces)| pieces_width(pieces, measure))
            .sum::<i32>()
            + separator * (groups.len() as i32 - 1).max(0);
        if total <= available_px {
            return groups;
        }
    }
    Vec::new()
}

/// Plain text of a piece list (values concatenated without slot padding), used
/// by tests and the debug log.
pub fn line_text(pieces: &[Piece]) -> String {
    pieces
        .iter()
        .filter_map(|piece| piece.run.as_ref())
        .map(|run| run.text.as_str())
        .collect()
}

/// Top-bar font sizes (DIP) derived from the user's `topbarFontSize` setting.
///
/// At the default 13 DIP this reproduces the v2.9.1 design exactly:
/// bar/title/clock 13, version/hint 12, monitor 14, arrows 18.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TopbarFonts {
    /// Title, partition buttons, clock, search box.
    pub bar: i32,
    /// Version label and search-box hint.
    pub small: i32,
    /// Monitor labels and numeric values.
    pub monitor: i32,
    /// Monitor ↑/↓ arrows (bold).
    pub arrow: i32,
}

pub fn topbar_fonts(base: i32) -> TopbarFonts {
    let base = base.clamp(TOPBAR_FONT_MIN, TOPBAR_FONT_MAX);
    TopbarFonts {
        bar: base,
        small: (base - 1).max(8),
        monitor: base + 1,
        // Capped at 20 DIP so the bold arrow glyph still fits the 28 DIP bar.
        arrow: (base + 5).min(20),
    }
}

/// Width (DIP) of the fixed upload/download arrow slot at the given arrow font
/// size. Wider than a text arrow glyph: 16 DIP at the default 18 DIP arrow font
/// and 18 DIP at the largest 20 DIP arrow font, so the thick GDI arrow never
/// touches the neighbouring rate digits.
pub fn topbar_arrow_slot(arrow_font: i32) -> i32 {
    (arrow_font.clamp(12, 24) - 2).max(12)
}

/// Top-bar date format (v2.9.9, #5273/#5276): `12.18` by default, with
/// optional year variants and Chinese / slash forms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DateFormat {
    Dot,
    YmdDot,
    Zh,
    YmdZh,
    Slash,
    YmdSlash,
}

/// Normalize `dateFormat` (`dot` default, six supported values).
pub fn normalize_date_format(raw: &str) -> String {
    DateFormat::parse(raw).code().to_owned()
}

impl DateFormat {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "ymd_dot" => DateFormat::YmdDot,
            "zh" => DateFormat::Zh,
            "ymd_zh" => DateFormat::YmdZh,
            "slash" => DateFormat::Slash,
            "ymd_slash" => DateFormat::YmdSlash,
            _ => DateFormat::Dot,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            DateFormat::Dot => "dot",
            DateFormat::YmdDot => "ymd_dot",
            DateFormat::Zh => "zh",
            DateFormat::YmdZh => "ymd_zh",
            DateFormat::Slash => "slash",
            DateFormat::YmdSlash => "ymd_slash",
        }
    }

    pub fn has_year(self) -> bool {
        matches!(
            self,
            DateFormat::YmdDot | DateFormat::YmdZh | DateFormat::YmdSlash
        )
    }
}

/// Width (DIP) of the clock/date slot at the given bar font size. In 24-hour
/// form without year or seconds it stays 138 DIP at the default 13 DIP
/// (unchanged from v2.9.1); the 12-hour form adds room for the ` AM`/` PM`
/// suffix, year formats add ~48 DIP for `2026年` / `2026.` / `2026/`, and
/// `show_seconds` adds ~28 DIP for `:08`, so the longest clock
/// (`2026年12月18日 周六 11:59:59 PM`) fits at every size.
pub fn topbar_clock_width(
    base: i32,
    twelve_hour: bool,
    date_format: DateFormat,
    show_seconds: bool,
) -> i32 {
    let base = base.clamp(TOPBAR_FONT_MIN, TOPBAR_FONT_MAX);
    let mut width = (138 * base + 6) / 13;
    if date_format.has_year() {
        width += (48 * base + 6) / 13;
    }
    if twelve_hour {
        width += (12 * base + 6) / 13;
    }
    if show_seconds {
        width += (28 * base + 6) / 13;
    }
    width
}

/// Width (DIP) reserved before the next control for the version label (the
/// label itself ends 8 DIP before the box).
///
/// v2.10.11: was a fixed 48 DIP (40 DIP text box) sized for `v2.9.9` (6 chars);
/// `v2.10.10` / `v2.10.11` (8 chars) are ~46 DIP wide at the 12 DIP version
/// font, so `DrawTextW(DT_END_ELLIPSIS)` truncated it to `v2.10....`. The slot
/// now follows [`version_slot_for_label`] for the compile-time
/// [`crate::VERSION_LABEL`], so the whole label always fits.
pub fn topbar_version_slot(base: i32) -> i32 {
    version_slot_for_label(base, crate::VERSION_LABEL)
}

/// Conservative width (DIP) of a version label such as `v2.10.11` at the
/// version font size (`base - 1` DIP): 0.62 em per letter/digit, 0.32 em per
/// dot. Segoe UI's real advances are ≈0.52 em (`v`), ≈0.55 em (digits) and
/// ≈0.27 em (`.`), so the estimate leaves a safety margin at every DPI.
pub fn version_label_width_dip(base: i32, label: &str) -> i32 {
    let base = base.clamp(TOPBAR_FONT_MIN, TOPBAR_FONT_MAX);
    let small = (base - 1).max(8);
    let mut width = 0i32;
    for ch in label.chars() {
        width += if ch == '.' {
            (small * 32 + 50) / 100
        } else {
            (small * 62 + 50) / 100
        };
    }
    width.max(small * 3 / 4)
}

/// DIP slot reserved for `label`: 8 DIP right gap (label ends 8 DIP before the
/// search box / work button) + conservative text width + 4 DIP safety padding.
///
/// Default 13 DIP base: `v2.10.11` (8 chars, box 54 DIP for ~46 DIP of text)
/// → **62 DIP** (was 48); `v2.10.100` (9 chars) → **69 DIP**.
pub fn version_slot_for_label(base: i32, label: &str) -> i32 {
    8 + version_label_width_dip(base, label) + 4
}

/// Local clock fields passed to [`clock_pieces`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClockInput {
    pub year: u32,
    pub month: u32,
    pub day: u32,
    /// 0 = 周日 … 6 = 周六 (Win32 `SYSTEMTIME.wDayOfWeek`).
    pub weekday: u8,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

/// Which clock parts the user enabled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClockDisplay {
    pub visible: bool,
    pub show_date: bool,
    pub show_weekday: bool,
    pub twelve_hour: bool,
    pub date_format: DateFormat,
    pub show_seconds: bool,
}

/// Build the clock/date cluster with fixed sub-slots so that second, minute,
/// hour, day, month and weekday changes never move the separators or any
/// neighbouring field. Date formats (v2.9.9, #5273/#5276): `12.18` (default),
/// `2026.12.18`, `12月18日`, `2026年12月18日`, `12/18`, `2026/12/18`.
pub fn clock_pieces(input: &ClockInput, display: &ClockDisplay) -> Vec<Piece> {
    if !display.visible {
        return Vec::new();
    }
    let mut pieces = Vec::new();
    if display.show_date {
        let year = format!("{:04}", input.year.min(9999));
        let month_value = input.month.clamp(1, 12);
        let day_value = input.day.clamp(1, 31);
        let month = month_value.to_string();
        let day = day_value.to_string();
        let month2 = format!("{month_value:02}");
        let day2 = format!("{day_value:02}");
        match display.date_format {
            DateFormat::Dot => {
                pieces.push(Piece::digits2(month2, Tone::Value));
                pieces.push(Piece::label(".", Tone::Value));
                pieces.push(Piece::digits2(day2, Tone::Value));
            }
            DateFormat::YmdDot => {
                pieces.push(Piece::label(year, Tone::Value));
                pieces.push(Piece::label(".", Tone::Value));
                pieces.push(Piece::digits2(month2, Tone::Value));
                pieces.push(Piece::label(".", Tone::Value));
                pieces.push(Piece::digits2(day2, Tone::Value));
            }
            DateFormat::Zh => {
                pieces.push(Piece::digits2(month, Tone::Value));
                pieces.push(Piece::label("月", Tone::Value));
                pieces.push(Piece::digits2(day, Tone::Value));
                pieces.push(Piece::label("日", Tone::Value));
            }
            DateFormat::YmdZh => {
                pieces.push(Piece::label(year, Tone::Value));
                pieces.push(Piece::label("年", Tone::Value));
                pieces.push(Piece::digits2(month, Tone::Value));
                pieces.push(Piece::label("月", Tone::Value));
                pieces.push(Piece::digits2(day, Tone::Value));
                pieces.push(Piece::label("日", Tone::Value));
            }
            DateFormat::Slash => {
                pieces.push(Piece::digits2(month2, Tone::Value));
                pieces.push(Piece::label("/", Tone::Value));
                pieces.push(Piece::digits2(day2, Tone::Value));
            }
            DateFormat::YmdSlash => {
                pieces.push(Piece::label(year, Tone::Value));
                pieces.push(Piece::label("/", Tone::Value));
                pieces.push(Piece::digits2(month2, Tone::Value));
                pieces.push(Piece::label("/", Tone::Value));
                pieces.push(Piece::digits2(day2, Tone::Value));
            }
        }
    }
    if display.show_weekday {
        if !pieces.is_empty() {
            pieces.push(Piece::label(" ", Tone::Value));
        }
        const WEEKDAYS: [&str; 7] = ["周日", "周一", "周二", "周三", "周四", "周五", "周六"];
        pieces.push(Piece::label(
            WEEKDAYS[(input.weekday as usize) % WEEKDAYS.len()],
            Tone::Value,
        ));
    }
    if !pieces.is_empty() {
        pieces.push(Piece::label(" ", Tone::Value));
    }
    let hour24 = input.hour.min(23);
    let (hour, suffix) = if display.twelve_hour {
        let hour12 = match hour24 % 12 {
            0 => 12,
            value => value,
        };
        (hour12, Some(if hour24 < 12 { "AM" } else { "PM" }))
    } else {
        (hour24, None)
    };
    pieces.push(Piece::digits2(format!("{hour:02}"), Tone::Value));
    pieces.push(Piece::label(":", Tone::Value));
    pieces.push(Piece::digits2(
        format!("{:02}", input.minute.min(59)),
        Tone::Value,
    ));
    if display.show_seconds {
        pieces.push(Piece::label(":", Tone::Value));
        pieces.push(Piece::digits2(
            format!("{:02}", input.second.min(59)),
            Tone::Value,
        ));
    }
    if let Some(suffix) = suffix {
        pieces.push(Piece::label(" ", Tone::Value));
        pieces.push(Piece::unit(suffix, Tone::Value, AM_PM_GLYPHS));
    }
    pieces
}

// ---------------------------------------------------------------------------
// v2.10.17 §8 / v2.10.18 / v2.10.19: taskbar-left status-bar geometry & layout
// (pure, host-tested)
// ---------------------------------------------------------------------------

/// Geometry (physical pixels, window client coordinates inside the paint /
/// hit-test functions; screen coordinates from [`taskbar_left_geometry`]) of
/// the status bar embedded in the empty left end of the Windows 11 taskbar.
/// Content is split into two rows inside the taskbar height:
/// * row 1 (top half): version label (leftmost) + partition chips in layout A
///   (`stacked`), or the left monitor top line in layout B (`split`);
/// * row 2 (bottom half): compact system monitor (layout A), or the left
///   monitor bottom line (layout B).
///
/// v2.10.19: the surface is drawn into a 32bpp premultiplied-ARGB DIB and
/// presented with `UpdateLayeredWindow` (`AC_SRC_ALPHA`). Every background
/// pixel carries `alpha = 1/255` ([`TASKBAR_BG_ALPHA`]) — visually fully
/// transparent, yet `alpha > 0` so Windows never passes mouse input through to
/// the taskbar beneath (v2.10.18's `LWA_COLORKEY` pixels were 100 % click
/// through, which is why zone clicks failed and right-click opened the system
/// taskbar menu).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TaskbarLeftGeometry {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub row1_y: i32,
    pub row1_h: i32,
    pub row2_y: i32,
    pub row2_h: i32,
}

/// DIP → physical pixels for the taskbar geometry helpers.
pub fn taskbar_dip_px(dip: i32, dpi: u32) -> i32 {
    ((dip as i64 * dpi.max(96) as i64 + 48) / 96) as i32
}

/// v2.10.19: alpha of every untouched background pixel of the layered
/// taskbar-left surface (`BGRA = [0, 0, 0, 1]`). 0.4 % opacity is invisible to
/// the eye but `alpha > 0` makes the whole window hit-testable on Windows
/// (layered-window per-pixel hit testing treats `alpha == 0` as click-through).
pub const TASKBAR_BG_ALPHA: u8 = 1;
/// Exact BGRA byte pattern of a transparent-but-clickable background pixel.
pub const TASKBAR_BG_BGRA: [u8; 4] = [0, 0, 0, TASKBAR_BG_ALPHA];

/// Text colours (COLORREF `0x00BBGGRR`) on a dark / light taskbar.
pub const TASKBAR_TEXT_ON_DARK: u32 = 0x00ED_EDED; // RGB(237, 237, 237)
pub const TASKBAR_MUTED_ON_DARK: u32 = 0x00B4_B4B4; // RGB(180, 180, 180)
pub const TASKBAR_TEXT_ON_LIGHT: u32 = 0x001A_1A1A; // RGB(26, 26, 26)
pub const TASKBAR_MUTED_ON_LIGHT: u32 = 0x0052_5252; // RGB(82, 82, 82)
pub const TASKBAR_ALERT_ON_DARK: u32 = 0x006A_C36E; // RGB(110, 195, 106)
pub const TASKBAR_ALERT_ON_LIGHT: u32 = 0x002E_7A25; // RGB(37, 122, 46)
/// v2.10.19: vector number-badge colours (fill / border+digit) on dark / light
/// taskbars, shown vs hidden zones (mirrors the top-bar partition badges).
pub const TASKBAR_BADGE_FILL_ON_DARK: u32 = 0x003C_4E24; // RGB(36, 78, 60)
pub const TASKBAR_BADGE_BORDER_ON_DARK: u32 = 0x006A_C36E; // RGB(110, 195, 106)
pub const TASKBAR_BADGE_MUTED_FILL_ON_DARK: u32 = 0x0036_3636; // v2.10.26: RGB(54, 54, 54) — brighter muted fill
pub const TASKBAR_BADGE_MUTED_BORDER_ON_DARK: u32 = 0x008E_8E8E; // v2.10.26: RGB(142, 142, 142) — clearer outline
pub const TASKBAR_BADGE_FILL_ON_LIGHT: u32 = 0x00DB_E9CF; // RGB(207, 233, 219)
pub const TASKBAR_BADGE_BORDER_ON_LIGHT: u32 = 0x0020_6E1C; // v2.10.26: RGB(28, 110, 32) — darker outline
pub const TASKBAR_BADGE_MUTED_FILL_ON_LIGHT: u32 = 0x00DC_DCDC; // v2.10.26: RGB(220, 220, 220)
pub const TASKBAR_BADGE_MUTED_BORDER_ON_LIGHT: u32 = 0x0060_6060; // v2.10.26: RGB(96, 96, 96) — darker outline

/// Colours of the taskbar-left surface for a dark or light taskbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TaskbarLeftPalette {
    pub light: bool,
    pub text: u32,
    pub muted: u32,
    pub alert: u32,
    pub badge_fill: u32,
    pub badge_border: u32,
    pub badge_muted_fill: u32,
    pub badge_muted_border: u32,
}

/// Palette selection: dark taskbars use `#EDEDED` text, light taskbars
/// `#1A1A1A`; badge colours follow the top-bar partition badges.
pub fn taskbar_left_palette(light_taskbar: bool) -> TaskbarLeftPalette {
    if light_taskbar {
        TaskbarLeftPalette {
            light: true,
            text: TASKBAR_TEXT_ON_LIGHT,
            muted: TASKBAR_MUTED_ON_LIGHT,
            alert: TASKBAR_ALERT_ON_LIGHT,
            badge_fill: TASKBAR_BADGE_FILL_ON_LIGHT,
            badge_border: TASKBAR_BADGE_BORDER_ON_LIGHT,
            badge_muted_fill: TASKBAR_BADGE_MUTED_FILL_ON_LIGHT,
            badge_muted_border: TASKBAR_BADGE_MUTED_BORDER_ON_LIGHT,
        }
    } else {
        TaskbarLeftPalette {
            light: false,
            text: TASKBAR_TEXT_ON_DARK,
            muted: TASKBAR_MUTED_ON_DARK,
            alert: TASKBAR_ALERT_ON_DARK,
            badge_fill: TASKBAR_BADGE_FILL_ON_DARK,
            badge_border: TASKBAR_BADGE_BORDER_ON_DARK,
            badge_muted_fill: TASKBAR_BADGE_MUTED_FILL_ON_DARK,
            badge_muted_border: TASKBAR_BADGE_MUTED_BORDER_ON_DARK,
        }
    }
}

/// `COLORREF` (`0x00BBGGRR`) → `(r, g, b)` for the canvas compositor.
pub fn taskbar_colorref_rgb(colorref: u32) -> (u8, u8, u8) {
    (
        (colorref & 0xff) as u8,
        ((colorref >> 8) & 0xff) as u8,
        ((colorref >> 16) & 0xff) as u8,
    )
}

/// Badge colours `(fill, border, digit)` for a shown or hidden zone.
pub fn taskbar_left_badge_colors(
    palette: &TaskbarLeftPalette,
    active: bool,
) -> ((u8, u8, u8), (u8, u8, u8), (u8, u8, u8)) {
    if active {
        (
            taskbar_colorref_rgb(palette.badge_fill),
            taskbar_colorref_rgb(palette.badge_border),
            taskbar_colorref_rgb(palette.badge_border),
        )
    } else {
        (
            taskbar_colorref_rgb(palette.badge_muted_fill),
            taskbar_colorref_rgb(palette.badge_muted_border),
            // v2.10.26: badge glyphs use the full-contrast text colour (not
            // the muted value grey) so C/G/M/D/↑/↓ and 2/3/4/5 read at a glance.
            taskbar_colorref_rgb(palette.text),
        )
    }
}

/// Translucent pill behind a layout-B big zone button: `(rgb, alpha)`.
pub fn taskbar_left_button_fill(palette: &TaskbarLeftPalette, active: bool) -> ((u8, u8, u8), u8) {
    if palette.light {
        if active {
            ((0, 0, 0), 18)
        } else {
            ((0, 0, 0), 9)
        }
    } else if active {
        ((255, 255, 255), 20)
    } else {
        ((255, 255, 255), 10)
    }
}

/// `SystemUsesLightTheme` registry DWORD → light taskbar? Only an explicit `1`
/// is light (Windows 11's default dark taskbar is `0`/unset).
pub fn taskbar_left_is_light(system_uses_light_theme: Option<u32>) -> bool {
    matches!(system_uses_light_theme, Some(1))
}

/// Font pixel heights for the taskbar-left bar. v2.10.19: fonts fill the real
/// taskbar height (≈ 78 % of each row) instead of shrinking to the top-bar
/// DIP setting; layout B gets a separate `big_px` for its full-height zone
/// buttons. v2.10.20: an explicit `taskbarFontSize` DIP (> 0) overrides the
/// automatic row-filling size (clamped to the row/button height).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TaskbarLeftFonts {
    /// Upper row: layout A zone chips + inline version; layout B monitor row 1 (px).
    pub row1_px: i32,
    /// Lower row: layout A monitor line; layout B monitor row 2 (px).
    pub row2_px: i32,
    /// Standalone leftmost version label (px).
    pub version_px: i32,
    /// Layout B full-height zone big-button maximum label height (px).
    pub big_px: i32,
    /// v2.10.26: badge side percentage of the row height (`taskbar_badge_scale_percent`).
    pub badge_pct: i32,
    /// v2.10.26: layout-B zone button rows (`taskbarZoneRows`: 1 or 2).
    pub zone_rows: i32,
}

/// v2.10.23: automatic-fill ratios. GDI `lfHeight = -px` is the EM cell, whose
/// Latin/digit cap height is only ≈ 70 % of the EM box — at 78 % of the row
/// height digits looked barely half-height. Multiplying the row height by
/// 1.18 puts the real cap height at ≈ 0.83 × row height (true fill, 1–2 px
/// breath). CJK zone glyphs fill nearly the whole EM box, so zones use 100 %.
pub const TASKBAR_FONT_CAP_FILL_PCT: i32 = 118;
pub const TASKBAR_ZONE_FONT_FILL_PCT: i32 = 100;
/// Vertical margin (DIP) above/below layout-B full-height zone buttons.
pub const TASKBAR_BIG_BUTTON_MARGIN_DIP: i32 = 5;
/// v2.10.21: horizontal safety margin (physical px) kept inside every measured
/// text box so real GDI advances (semibold / hinting / rounding) can never
/// trigger `DT_END_ELLIPSIS` on a label that fits its own width.
pub const TASKBAR_TEXT_SAFETY_PX: i32 = 4;

/// v2.10.23: auto-fill physical font size for a `height` px row/button using
/// the given fill percentage: `round(height * pct / 100)`.
pub fn taskbar_auto_fill_px(height: i32, fill_pct: i32) -> i32 {
    ((height.max(1) * fill_pct + 50) / 100).max(9)
}

/// Derives the taskbar-row font sizes from the real taskbar height. v2.10.23
/// splits the taskbar font into three segments: `version_dip` (版本号),
/// `monitor_dip` (监控) and `zone_dip` (分区); `0` = automatic cap-height row
/// fill (`taskbar_auto_fill_px`), explicit DIP sizes are clamped to the
/// segment's fill capacity so text can never exceed the row. Layout A:
/// `row1 = zone chips` + `version = standalone label`, `row2 = monitor line`.
/// Layout B: `row1 / row2 = monitor rows`, `big = zone buttons`,
/// `version = standalone label` (full-height strip).
pub fn taskbar_left_fonts(
    geometry: &TaskbarLeftGeometry,
    dpi: u32,
    version_dip: i32,
    monitor_dip: i32,
    zone_dip: i32,
    kind: TaskbarLeftLayoutKind,
) -> TaskbarLeftFonts {
    taskbar_left_fonts_with_options(
        geometry,
        dpi,
        version_dip,
        monitor_dip,
        zone_dip,
        kind,
        62,
        1,
    )
}

/// v2.10.26: full font/options derivation including the badge scale percent
/// (`taskbarBadgeScale`) and the layout-B zone row count (`taskbarZoneRows`).
#[allow(clippy::too_many_arguments)]
pub fn taskbar_left_fonts_with_options(
    geometry: &TaskbarLeftGeometry,
    dpi: u32,
    version_dip: i32,
    monitor_dip: i32,
    zone_dip: i32,
    kind: TaskbarLeftLayoutKind,
    badge_pct: i32,
    zone_rows: i32,
) -> TaskbarLeftFonts {
    let row1_h = geometry.row1_h.max(8);
    let row2_h = geometry.row2_h.max(8);
    let margin = taskbar_dip_px(TASKBAR_BIG_BUTTON_MARGIN_DIP, dpi).max(2);
    let button_h = (geometry.height - 2 * margin).max(8);
    let explicit_px = |dip: i32| -> Option<i32> {
        if dip > 0 {
            Some(taskbar_dip_px(
                dip.clamp(
                    crate::config::TASKBAR_SEGMENT_FONT_MIN,
                    crate::config::TASKBAR_SEGMENT_FONT_MAX,
                ),
                dpi,
            ))
        } else {
            None
        }
    };
    let cap_fill = |height: i32| taskbar_auto_fill_px(height, TASKBAR_FONT_CAP_FILL_PCT);
    let zone_fill = |height: i32| taskbar_auto_fill_px(height, TASKBAR_ZONE_FONT_FILL_PCT);
    let monitor_px = |row_h: i32| -> i32 {
        let full = cap_fill(row_h);
        match explicit_px(monitor_dip) {
            Some(px) => px.clamp(8, full),
            None => full,
        }
    };
    let zone_px = |height: i32| -> i32 {
        let full = zone_fill(height);
        match explicit_px(zone_dip) {
            Some(px) => px.clamp(8, full),
            None => full,
        }
    };
    let version_height = match kind {
        TaskbarLeftLayoutKind::Split => button_h,
        TaskbarLeftLayoutKind::Stacked => row1_h,
    };
    let version_px = {
        let full = cap_fill(version_height);
        match explicit_px(version_dip) {
            Some(px) => px.clamp(8, full),
            None => full,
        }
    };
    let (row1_px, row2_px, big_px) = match kind {
        TaskbarLeftLayoutKind::Stacked => (zone_px(row1_h), monitor_px(row2_h), zone_px(button_h)),
        TaskbarLeftLayoutKind::Split => (monitor_px(row1_h), monitor_px(row2_h), zone_px(button_h)),
    };
    TaskbarLeftFonts {
        row1_px,
        row2_px,
        version_px,
        big_px,
        badge_pct: badge_pct.clamp(30, 96),
        zone_rows: if zone_rows >= 2 { 2 } else { 1 },
    }
}

/// Deterministic *fallback* width estimate of a label at `font_px` physical
/// pixels (CJK/full-width 1.0 em, ASCII letter/digit 0.62 em). Kept for
/// non-GDI callers (unit tests / no DC); the real Windows layout measures with
/// `GetTextExtentPoint32W` on the very same antialiased `HFONT` used to paint
/// (see `TaskbarMeasure` in `windows_ui.rs`), never this estimate.
pub fn taskbar_left_text_width_px(text: &str, font_px: i32) -> i32 {
    let font_px = font_px.max(1);
    let mut units: i64 = 0;
    for ch in text.chars() {
        let width_units = if ch.is_ascii() {
            if ch == ' ' {
                30
            } else if ch.is_ascii_alphanumeric() {
                62
            } else {
                38
            }
        } else {
            100
        };
        units += width_units;
    }
    ((units * font_px as i64 + 50) / 100) as i32
}

/// Graceful label truncation to `max_px`, measured with `measure(text, font_px)`.
/// Returns the label unchanged when it fits (100 % exact, no early cut on
/// equality), otherwise trims characters and appends `…`; if even the ellipsis
/// does not fit, keeps the first character when it fits. Empty when not even
/// one character fits.
pub fn truncate_taskbar_label_measured(
    label: &str,
    font_px: i32,
    max_px: i32,
    measure: &dyn Fn(&str, i32) -> i32,
) -> String {
    if max_px <= 0 {
        return String::new();
    }
    if measure(label, font_px) <= max_px {
        return label.to_owned();
    }
    let chars: Vec<char> = label.chars().collect();
    if measure("…", font_px) > max_px {
        return chars
            .first()
            .map(|ch| ch.to_string())
            .filter(|first| measure(first, font_px) <= max_px)
            .unwrap_or_default();
    }
    let mut keep = chars.len().saturating_sub(1);
    while keep > 0 {
        let mut candidate: String = chars[..keep].iter().collect();
        candidate.push('…');
        if measure(&candidate, font_px) <= max_px {
            return candidate;
        }
        keep -= 1;
    }
    "…".to_owned()
}

/// v2.10.20 helper kept for pure extractive tests: truncation using the
/// fallback estimate. Real layout code always calls the measured variant.
pub fn truncate_taskbar_label(label: &str, font_px: i32, max_px: i32) -> String {
    truncate_taskbar_label_measured(label, font_px, max_px, &taskbar_left_text_width_px)
}

/// Layout choice of the taskbar-left bar (`taskbarLeftLayout`): A (`stacked`)
/// or B (`split`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskbarLeftLayoutKind {
    /// Layout A: version + zone chips on the top row, monitor on the bottom row.
    Stacked,
    /// Layout B: two-row monitor on the left, full-height zone big buttons on
    /// the right.
    Split,
}

impl TaskbarLeftLayoutKind {
    pub fn parse(raw: &str) -> Self {
        if raw.trim().eq_ignore_ascii_case("split") {
            Self::Split
        } else {
            Self::Stacked
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Stacked => "stacked",
            Self::Split => "split",
        }
    }
}

/// Integer client-coordinate rectangle used by the shared layout/hit-test plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct TaskbarLeftRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl TaskbarLeftRect {
    pub const ZERO: Self = Self {
        x: 0,
        y: 0,
        w: 0,
        h: 0,
    };

    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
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

    pub fn overlaps(&self, other: &Self) -> bool {
        self.w > 0
            && self.h > 0
            && other.w > 0
            && other.h > 0
            && self.x < other.right()
            && other.x < self.right()
            && self.y < other.bottom()
            && other.y < self.bottom()
    }
}

/// One clickable zone button (layout A chip or layout B big button). `rect` is
/// the full hit area; `badge_rect` / `text_rect` are the exact paint boxes —
/// paint and hit-testing share this one plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskbarLeftButton {
    pub block: u8,
    /// Vector badge digit (`2`/`3`/`4`/`5`), empty when the badge is omitted.
    pub badge: String,
    /// 2-character short zone name (may be truncated on narrow widths).
    pub label: String,
    pub rect: TaskbarLeftRect,
    pub badge_rect: TaskbarLeftRect,
    pub text_rect: TaskbarLeftRect,
    /// Layout-B full-height button.
    pub big: bool,
    /// Label glyph height (px) actually used for this button.
    pub font_px: i32,
    /// Badge digit glyph height (px).
    pub badge_font_px: i32,
}

/// A plain label box (the leftmost version label).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskbarLeftLabel {
    pub text: String,
    pub rect: TaskbarLeftRect,
    /// v2.10.20: glyph height actually used for this label (px).
    pub font_px: i32,
}

/// Complete pure layout plan of the taskbar-left bar: version label, zone
/// buttons and monitor band. Painting and hit-testing both consume this.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskbarLeftPlan {
    pub kind: TaskbarLeftLayoutKind,
    pub version: Option<TaskbarLeftLabel>,
    pub buttons: Vec<TaskbarLeftButton>,
    /// Monitor band. Layout A: bottom row across the bar. Layout B: left area
    /// spanning both rows (`monitor_rows == 2`).
    pub monitor: TaskbarLeftRect,
    pub monitor_rows: u8,
    /// v2.10.21: monitor row 1 glyph height actually used (px). Layout B may
    /// shrink each row gently on an extremely narrow taskbar so both rows stay
    /// complete; layout B measures and paints row 1 with exactly this font.
    pub monitor_row1_font_px: i32,
    /// v2.10.21: monitor row 2 glyph height actually used (px). Layout A's
    /// single monitor line also uses this field.
    pub monitor_row2_font_px: i32,
    /// v2.10.24: one cell per monitor item (CPU / GPU / 内存 / 硬盘 / 上行 / 下行),
    /// same-source rect for the soft rounded frame and the click-to-detail hit.
    pub monitor_cells: Vec<TaskbarLeftMonitorCell>,
}

/// v2.10.24: one bordered monitor cell of the taskbar-left bar. `rect` is the
/// exact frame drawn around the item, and the rectangle hit-tested on click.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskbarLeftMonitorCell {
    /// Monitor item key: `cpu` / `gpu` / `mem` / `disk` / `netUp` / `netDown`.
    pub key: String,
    pub rect: TaskbarLeftRect,
    /// `0` = upper row (or the single layout-A row), `1` = lower row.
    pub row: u8,
}

impl TaskbarLeftMonitorCell {
    pub fn is_monitor_metric(&self) -> bool {
        matches!(
            self.key.as_str(),
            "cpu" | "gpu" | "mem" | "disk" | "netUp" | "netDown"
        )
    }
}

/// Result of a click at client `(x, y)` on the taskbar-left plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskbarLeftHit {
    Zone(u8),
    Version,
}

impl TaskbarLeftPlan {
    pub fn button_at(&self, x: i32, y: i32) -> Option<&TaskbarLeftButton> {
        self.buttons
            .iter()
            .find(|button| button.rect.contains(x, y))
    }

    /// v2.10.24: same-source hit test for the bordered monitor cells.
    pub fn monitor_cell_at(&self, x: i32, y: i32) -> Option<&TaskbarLeftMonitorCell> {
        self.monitor_cells
            .iter()
            .find(|cell| cell.is_monitor_metric() && cell.rect.contains(x, y))
    }

    pub fn version_at(&self, x: i32, y: i32) -> bool {
        self.version
            .as_ref()
            .is_some_and(|label| label.rect.contains(x, y))
    }

    /// Same-source hit test: returns the zone whose `rect` contains `(x, y)`
    /// (or `Version` for the version label). No gaps between the painted box
    /// and the clickable rectangle exist because both come from this plan.
    pub fn hit(&self, x: i32, y: i32) -> Option<TaskbarLeftHit> {
        if let Some(button) = self.button_at(x, y) {
            return Some(TaskbarLeftHit::Zone(button.block));
        }
        if self.version_at(x, y) {
            return Some(TaskbarLeftHit::Version);
        }
        None
    }
}

/// Layout A (stacked): top row = optional leftmost version label + zone chips
/// (vector badge + zone name), bottom row = single monitor line. Pure: the
/// same plan drives painting and hit-testing. `measure(text, font_px)` returns
/// the real drawn pixel width (GDI `GetTextExtentPoint32W` on the same HFONT in
/// the app), so natural chip width is always
/// `pad_l + badge_w + gap + text_w + pad_r + TASKBAR_TEXT_SAFETY_PX`.
pub fn taskbar_left_layout_a(
    geometry: &TaskbarLeftGeometry,
    dpi: u32,
    fonts: TaskbarLeftFonts,
    version: Option<&str>,
    zones: &[(u8, String)],
    measure: &dyn Fn(&str, i32) -> i32,
) -> TaskbarLeftPlan {
    let pad = taskbar_dip_px(5, dpi).max(2);
    let gap = taskbar_dip_px(5, dpi).max(2);
    let chip_pad = taskbar_dip_px(4, dpi).max(2);
    let badge_gap = taskbar_dip_px(3, dpi).max(1);
    let safety = TASKBAR_TEXT_SAFETY_PX;
    let left = geometry.x + pad;
    let right = geometry.x + geometry.width - pad;
    let avail = (right - left).max(0);
    let row_y = geometry.row1_y;
    let row_h = geometry.row1_h.max(1);
    let badge_size = taskbar_badge_side_pct(row_h, fonts.badge_pct);

    let version_text = version.filter(|text| !text.is_empty());
    let chips_enabled = !zones.is_empty();
    let chip_count = zones.len() as i32;
    let chip_gaps = gap * (chip_count - 1).max(0);
    let min_chip_w = badge_size + 2 * chip_pad;
    let min_chips_total = chip_count * min_chip_w + chip_gaps;

    let mut version_label: Option<TaskbarLeftLabel> = None;
    let mut cursor = left;
    if let Some(text) = version_text {
        let natural = measure(text, fonts.version_px) + safety + taskbar_dip_px(2, dpi);
        let reserved = if chips_enabled {
            min_chips_total + gap
        } else {
            0
        };
        let width = if avail >= natural + reserved {
            natural
        } else if !chips_enabled {
            natural.min(avail)
        } else if avail > reserved + taskbar_dip_px(14, dpi) {
            natural.min(avail - reserved)
        } else {
            0
        };
        if width > 0 {
            let rect = TaskbarLeftRect::new(cursor, row_y, width, row_h);
            version_label = Some(TaskbarLeftLabel {
                text: text.to_owned(),
                rect,
                font_px: fonts.version_px,
            });
            cursor += width + gap;
        }
    }

    let mut buttons = Vec::new();
    if chips_enabled && cursor < right {
        let chips_avail = right - cursor;
        let natural: Vec<i32> = zones
            .iter()
            .map(|(_, label)| {
                taskbar_left_text_width_px_measured(label, fonts.row1_px, measure)
                    + badge_size
                    + badge_gap
                    + 2 * chip_pad
                    + safety
            })
            .collect();
        let natural_total: i32 = natural.iter().sum::<i32>() + chip_gaps;
        let widths: Vec<i32> = if natural_total <= chips_avail {
            natural
        } else {
            // Proportional shrink keeps short 2-character names readable while
            // long names shed glyphs; the row still fills exactly the space.
            let usable = (chips_avail - chip_gaps).max(1);
            let mut widths: Vec<i32> = natural
                .iter()
                .map(|width| {
                    ((*width as i64 * usable as i64) / natural_total.max(1) as i64).max(1) as i32
                })
                .collect();
            let used: i32 = widths.iter().sum();
            if used < usable {
                if let Some(last) = widths.last_mut() {
                    *last += usable - used;
                }
            } else if used > usable {
                let mut over = used - usable;
                for width in widths.iter_mut().rev() {
                    let cut = (*width - 1).min(over);
                    *width -= cut;
                    over -= cut;
                    if over <= 0 {
                        break;
                    }
                }
            }
            widths
        };
        let mut chip_x = cursor;
        for ((block, label_full), width) in zones.iter().zip(widths.iter()) {
            let width = (*width).max(1);
            let badge_i = badge_size.min((width - 2 * chip_pad.min(1)).max(1)).max(1);
            let badge_font_i = ((badge_i * 72) / 100).max(6);
            let badge_x = chip_x + chip_pad.min((width - badge_i).max(0));
            let badge_y = row_y + ((row_h - badge_i) / 2).max(0);
            let badge_rect = TaskbarLeftRect::new(badge_x, badge_y, badge_i, badge_i);
            let text_x = badge_rect.right() + badge_gap;
            let text_w = (chip_x + width - chip_pad - text_x).max(0);
            let label = truncate_taskbar_label_measured(label_full, fonts.row1_px, text_w, measure);
            let text_rect = if label.is_empty() {
                TaskbarLeftRect::ZERO
            } else {
                TaskbarLeftRect::new(text_x, row_y, text_w, row_h)
            };
            buttons.push(TaskbarLeftButton {
                block: *block,
                badge: block.to_string(),
                label,
                rect: TaskbarLeftRect::new(chip_x, row_y, width, row_h),
                badge_rect,
                text_rect,
                big: false,
                font_px: fonts.row1_px,
                badge_font_px: badge_font_i,
            });
            chip_x += width + gap;
        }
    }

    let monitor = TaskbarLeftRect::new(left, geometry.row2_y, avail, geometry.row2_h.max(1));
    TaskbarLeftPlan {
        kind: TaskbarLeftLayoutKind::Stacked,
        version: version_label,
        buttons,
        monitor,
        monitor_rows: 1,
        monitor_row1_font_px: fonts.row1_px,
        monitor_row2_font_px: fonts.row2_px,
        monitor_cells: Vec::new(),
    }
}

/// Real measurement with a tiny defensive floor: never smaller than the
/// fallback glyph count would allow if a caller passes a broken closure.
fn taskbar_left_text_width_px_measured(
    label: &str,
    font_px: i32,
    measure: &dyn Fn(&str, i32) -> i32,
) -> i32 {
    measure(label, font_px).max(0)
}

/// v2.10.20 / v2.10.21 / v2.10.23: layout-B row piece list builder. Resolves
/// one row's tokens (`version` / `cpu` / `cpuTemp` / `gpu` / `gpuTemp` / `mem`
/// / `disk` / `diskTemp` / `netUp` / `netDown` / `time`) into drawable pieces
/// from the already-switched monitor parts. Rows are complete by construction
/// — no width-based tier dropping / item loss happens here.
pub fn split_row_pieces(
    tokens: &[String],
    parts: &[Part],
    version_text: Option<&str>,
    time_text: Option<&str>,
) -> Vec<Piece> {
    let mut row: Vec<Piece> = Vec::new();
    for group in split_row_columns(tokens, parts, version_text, time_text) {
        if !row.is_empty() {
            row.push(Piece::label(SEPARATOR, Tone::Muted));
        }
        row.extend(group);
    }
    row
}

/// v2.10.23: splits one layout-B row into its per-column piece groups (one
/// group per token that produced pieces, no separator pieces). These columns
/// are the grid cells aligned across the upper and lower monitor rows.
pub fn split_row_columns(
    tokens: &[String],
    parts: &[Part],
    version_text: Option<&str>,
    time_text: Option<&str>,
) -> Vec<Vec<Piece>> {
    split_row_columns_keyed(tokens, parts, version_text, time_text)
        .into_iter()
        .map(|(_, group)| group)
        .collect()
}

/// v2.10.24: like [`split_row_columns`] but keeps each column's token key
/// (`version` / `time` / monitor metric) so monitor frames and click rects can
/// be attached to the exact column they border.
pub fn split_row_columns_keyed(
    tokens: &[String],
    parts: &[Part],
    version_text: Option<&str>,
    time_text: Option<&str>,
) -> Vec<(String, Vec<Piece>)> {
    let mut columns: Vec<(String, Vec<Piece>)> = Vec::new();
    for token in tokens {
        let mut group: Vec<Piece> = Vec::new();
        match token.as_str() {
            "version" => {
                if let Some(text) = version_text.filter(|text| !text.trim().is_empty()) {
                    group.push(Piece::label(text, Tone::Muted));
                }
            }
            "time" => {
                if let Some(text) = time_text.filter(|text| !text.trim().is_empty()) {
                    group.push(Piece::label(text, Tone::Value));
                }
            }
            key => {
                for part in parts {
                    if part_metric_key(part) == Some(key) {
                        group.extend(part.pieces.iter().cloned());
                    }
                }
            }
        }
        if !group.is_empty() {
            columns.push((token.clone(), group));
        }
    }
    columns
}

/// v2.10.23: pixel x of every column of both layout-B monitor rows. Column `i`
/// of row 1 and column `i` of row 2 always share the same left edge:
/// `col_w[i] = max(row1_col_w[i], row2_col_w[i])` and the next column starts
/// `col_gap` px later. `measure(text, font_px)` is the real per-font width.
pub fn aligned_monitor_columns(
    row1: &[Vec<Piece>],
    row2: &[Vec<Piece>],
    font1: i32,
    font2: i32,
    col_gap: i32,
    measure: &dyn Fn(&str, i32) -> i32,
) -> MonitorColumnsLayout {
    let col_width = |column: &[Piece], font: i32| -> i32 {
        column
            .iter()
            .map(|piece| piece_width(piece, &|text| measure(text, font)))
            .sum()
    };
    let count = row1.len().max(row2.len());
    let gap = col_gap.max(0);
    let mut column_widths = Vec::with_capacity(count);
    for index in 0..count {
        let w1 = row1.get(index).map(|c| col_width(c, font1)).unwrap_or(0);
        let w2 = row2.get(index).map(|c| col_width(c, font2)).unwrap_or(0);
        column_widths.push(w1.max(w2));
    }
    let mut xs = Vec::with_capacity(count);
    let mut x = 0;
    for (index, width) in column_widths.iter().enumerate() {
        xs.push(x);
        x += *width;
        if index + 1 < count {
            x += gap;
        }
    }
    MonitorColumnsLayout {
        row1_x: xs.iter().take(row1.len()).copied().collect(),
        row2_x: xs.iter().take(row2.len()).copied().collect(),
        column_widths,
        total_width: x,
    }
}

/// Column-aligned layout result of the two layout-B monitor rows.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct MonitorColumnsLayout {
    pub row1_x: Vec<i32>,
    pub row2_x: Vec<i32>,
    pub column_widths: Vec<i32>,
    pub total_width: i32,
}

/// v2.10.23: horizontal gap between two aligned monitor columns: half the
/// current monitor font size (≈ the old two-space separator at the larger
/// cap-height fill), at least 6 px.
pub fn monitor_column_gap_px(font_px: i32) -> i32 {
    ((font_px.max(1) * 50 + 50) / 100).max(6)
}

/// v2.10.23: vertical baseline shift (px) so that a GDI `DT_VCENTER` line
/// (`tm_ascent` / `tm_height` from `GetTextMetricsW`) puts its real ink box
/// (`ink_above` px above the baseline, `ink_below` px below) centred inside a
/// `box_h` px box. Unused when the ink box is unknown (returns 0 shift).
pub fn ink_center_offset(
    box_h: i32,
    tm_ascent: i32,
    tm_height: i32,
    ink_above: i32,
    ink_below: i32,
) -> i32 {
    if ink_above <= 0 && ink_below <= 0 {
        return 0;
    }
    let baseline_current = (box_h - tm_height) / 2 + tm_ascent;
    let baseline_desired = (box_h + ink_above - ink_below) / 2;
    baseline_desired - baseline_current
}

/// Metric key of one monitor part (`netUp` / `netDown` / `cpu` / `cpuTemp` /
/// `mem` / `gpu` / `gpuTemp` / `disk`).
fn part_metric_key(part: &Part) -> Option<&'static str> {
    if !part.metric.is_empty() {
        return Some(part.metric);
    }
    let text = part.pieces.first()?.run.as_ref()?.text.as_str();
    if text == "↑" {
        Some("netUp")
    } else if text == "↓" {
        Some("netDown")
    } else if text.starts_with("CPU温度") {
        Some("cpuTemp")
    } else if text.starts_with("CPU") || text == "C " {
        Some("cpu")
    } else if text.starts_with("GPU温度") {
        Some("gpuTemp")
    } else if text.starts_with("GPU") || text.starts_with("显卡") || text == "G " {
        Some("gpu")
    } else if text.starts_with("MEM") || text.starts_with("内存") || text == "M " {
        Some("mem")
    } else if text.starts_with("DISK") || text.starts_with("硬盘") || text == "D " {
        Some("disk")
    } else {
        None
    }
}

/// v2.10.20: resolves layout-B row ownership against the `taskbarLeftItems`
/// switches. A key appears in a row only when it is listed in that row's
/// config AND its switch is on (unchecked ⇒ never shown). The result is in the
/// canonical order `version / cpu / cpuTemp / gpu / gpuTemp / mem / netUp /
/// netDown / time`; a key listed in both rows stays in row 1 only.
pub fn resolve_taskbar_split_rows(
    row1_cfg: &[String],
    row2_cfg: &[String],
    taskbar_items: &std::collections::BTreeMap<String, bool>,
    order: &[String],
) -> (Vec<String>, Vec<String>) {
    let enabled = |key: &str| taskbar_items.get(key).copied().unwrap_or(true);
    let row1 = crate::config::normalize_split_row_keys(row1_cfg);
    let row2 = crate::config::normalize_split_row_keys(row2_cfg);
    // v2.10.22: within each row the items follow the global taskbarItemOrder
    // (normalized to always contain every supported key); row membership still
    // comes from taskbarSplitRow1 / taskbarSplitRow2.
    let full_order: Vec<String> = {
        let mut keys: Vec<String> = order.to_vec();
        keys.extend(
            crate::config::TASKBAR_ITEM_ORDER_DEFAULT
                .iter()
                .map(|key| (*key).to_owned()),
        );
        crate::config::normalize_taskbar_item_order(&keys)
    };
    let ordered = |chosen: &[String]| -> Vec<String> {
        full_order
            .iter()
            .filter(|key| chosen.iter().any(|item| item == *key))
            .cloned()
            .collect()
    };
    // v2.10.23: `diskTemp` is bundled in the `disk` part (its switch lives in
    // `taskbarLeftItems`), so no row-token compatibility rule is needed here.
    let row1: Vec<String> = ordered(&row1)
        .into_iter()
        .filter(|key| enabled(key))
        .collect();
    let row2: Vec<String> = ordered(&row2)
        .into_iter()
        .filter(|key| enabled(key))
        .filter(|key| !row1.iter().any(|item| item == key))
        .collect();
    (row1, row2)
}

/// v2.10.20: width of the complete full-tier monitor line (all metrics with
/// separators) under `measure` — used to size the taskbar-left window so the
/// line is never truncated when the blank taskbar area has room.
pub fn full_line_pieces(parts: &[Part]) -> Vec<Piece> {
    flatten(parts, TIER_FULL)
}

/// v2.10.21: natural window width (px) that shows every control complete —
/// version label + zone buttons (real measured text + safety 4 px per label) +
/// monitor rows measured at the actual row font + all gaps/padding. The
/// geometry helper still clamps this to the blank taskbar area left of the
/// centered icons. Layout functions and this function share the same formulas
/// and the same `measure` closure (GDI in the app), so a window of this width
/// lays every name out whole with zero `…`.
#[allow(clippy::too_many_arguments)]
pub fn taskbar_left_desired_width_px(
    kind: TaskbarLeftLayoutKind,
    height: i32,
    row1_h: i32,
    dpi: u32,
    fonts: TaskbarLeftFonts,
    version: Option<&str>,
    zones: &[(u8, String)],
    show_monitor: bool,
    monitor_width_at: &dyn Fn(i32, i32) -> i32,
    measure: &dyn Fn(&str, i32) -> i32,
) -> i32 {
    let safety = TASKBAR_TEXT_SAFETY_PX;
    let version_text = version.filter(|text| !text.trim().is_empty());
    let count = zones.len() as i32;
    match kind {
        TaskbarLeftLayoutKind::Stacked => {
            let pad = taskbar_dip_px(5, dpi).max(2);
            let gap = taskbar_dip_px(5, dpi).max(2);
            let chip_pad = taskbar_dip_px(4, dpi).max(2);
            let badge_gap = taskbar_dip_px(3, dpi).max(1);
            let row_h = row1_h.max(1);
            let badge_size = taskbar_badge_side_pct(row_h, fonts.badge_pct);
            let mut row1 = 0;
            if let Some(text) = version_text {
                row1 += measure(text, fonts.version_px) + safety + taskbar_dip_px(2, dpi);
                if count > 0 {
                    row1 += gap;
                }
            }
            if count > 0 {
                row1 += zones
                    .iter()
                    .map(|(_, label)| {
                        measure(label, fonts.row1_px)
                            + safety
                            + badge_size
                            + badge_gap
                            + 2 * chip_pad
                    })
                    .sum::<i32>()
                    + gap * (count - 1);
            }
            let row2 = if show_monitor {
                let width = monitor_width_at(fonts.row1_px, fonts.row2_px);
                if width > 0 {
                    width + safety
                } else {
                    0
                }
            } else {
                0
            };
            row1.max(row2) + 2 * pad
        }
        TaskbarLeftLayoutKind::Split => {
            let pad = taskbar_dip_px(6, dpi).max(2);
            let gap = taskbar_dip_px(6, dpi).max(2);
            let btn_gap = taskbar_dip_px(4, dpi).max(2);
            let btn_pad = taskbar_dip_px(4, dpi).max(2);
            let monitor_pad = taskbar_dip_px(4, dpi).max(2);
            let btn_margin = taskbar_dip_px(TASKBAR_BIG_BUTTON_MARGIN_DIP, dpi).max(2);
            let btn_h = (height - 2 * btn_margin).max(8);
            let badge_w_single = ((btn_h * 44) / 100).max(10);
            let badge_gap = taskbar_dip_px(3, dpi).max(1);
            let version_w = if let Some(text) = version_text {
                measure(text, fonts.version_px) + safety + taskbar_dip_px(2, dpi)
            } else {
                0
            };
            let has_rows = show_monitor && monitor_width_at(fonts.row1_px, fonts.row2_px) > 0;
            let monitor_w = if has_rows {
                monitor_width_at(fonts.row1_px, fonts.row2_px).max(0) + safety + 2 * monitor_pad
            } else {
                0
            };
            let buttons_w = if count > 0 {
                if fonts.zone_rows >= 2 {
                    // v2.10.26: two rows of zones (上 2/3、下 4/5) — natural
                    // width is the wider of the two rows.
                    let row2_h = (height - row1_h).max(8);
                    let row_font = |row_h: i32| {
                        fonts
                            .big_px
                            .min(taskbar_auto_fill_px(row_h, TASKBAR_ZONE_FONT_FILL_PCT))
                    };
                    let badge1 = taskbar_badge_side_pct(row1_h, fonts.badge_pct);
                    let badge2 = taskbar_badge_side_pct(row2_h, fonts.badge_pct);
                    let row_w = |slice: &[(u8, String)], badge: i32, font: i32| -> i32 {
                        if slice.is_empty() {
                            return 0;
                        }
                        slice
                            .iter()
                            .map(|(_, label)| {
                                measure(label, font) + safety + 2 * btn_pad + badge + badge_gap
                            })
                            .sum::<i32>()
                            + btn_gap * (slice.len() as i32 - 1)
                    };
                    let split_at = zones.len().min(2);
                    row_w(&zones[..split_at], badge1, row_font(row1_h)).max(row_w(
                        &zones[split_at..],
                        badge2,
                        row_font(row2_h),
                    ))
                } else {
                    zones
                        .iter()
                        .map(|(_, label)| {
                            measure(label, fonts.big_px)
                                + safety
                                + 2 * btn_pad
                                + badge_w_single
                                + badge_gap
                        })
                        .sum::<i32>()
                        + btn_gap * (count - 1)
                }
            } else {
                0
            };
            let mut blocks = 0;
            if version_w > 0 {
                blocks += 1;
            }
            if monitor_w > 0 && count > 0 {
                blocks += 1;
            }
            if buttons_w > 0 {
                blocks += 1;
            }
            version_w + monitor_w + buttons_w + gap * (blocks - 1).max(0) + 2 * pad
        }
    }
}

/// v2.10.26: lays out one zone button (badge + optional label) inside `rect`.
/// Shared by layout B's full-height big buttons and its two-row zone grid so
/// both paint and hit-testing read the exact same rects.
#[allow(clippy::too_many_arguments)]
fn build_zone_button(
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    block: u8,
    label_full: &str,
    design_font: i32,
    badge_side: i32,
    badge_gap: i32,
    btn_pad: i32,
    safety: i32,
    min_badge_height: i32,
    measure: &dyn Fn(&str, i32) -> i32,
) -> TaskbarLeftButton {
    let width = width.max(1);
    let label_w = measure(label_full, design_font);
    let room_no_badge = (width - 2 * btn_pad).max(1);
    let room_badge = (width - 2 * btn_pad - badge_side - badge_gap).max(1);
    let show_badge = width >= badge_side + badge_gap + 2 * btn_pad
        && label_w + safety <= room_badge
        && height >= min_badge_height;
    let (font_px, label, badge, badge_rect, text_rect) = if show_badge {
        let label = if label_w <= room_badge {
            label_full.to_owned()
        } else {
            truncate_taskbar_label_measured(label_full, design_font, room_badge, measure)
        };
        let content_w = badge_side
            + if label.is_empty() {
                0
            } else {
                badge_gap + measure(&label, design_font) + safety
            };
        let content_x = x + btn_pad + (width - 2 * btn_pad - content_w).max(0) / 2;
        let badge_y = y + (height - badge_side) / 2;
        let badge_rect = TaskbarLeftRect::new(content_x, badge_y, badge_side, badge_side);
        let text_x = badge_rect.right() + badge_gap;
        let text_w = (x + width - btn_pad - text_x).max(0);
        let text_rect = if label.is_empty() {
            TaskbarLeftRect::ZERO
        } else {
            TaskbarLeftRect::new(text_x, y, text_w, height)
        };
        (design_font, label, block.to_string(), badge_rect, text_rect)
    } else {
        // Full label at the design font when it fits; otherwise shrink the
        // glyph height to the room and truncate only if still over.
        let mut font_px = design_font;
        while font_px > 8 && measure(label_full, font_px) + safety > room_no_badge {
            font_px -= 1;
        }
        let label = if measure(label_full, font_px) + safety <= room_no_badge {
            label_full.to_owned()
        } else {
            truncate_taskbar_label_measured(label_full, font_px, room_no_badge, measure)
        };
        let text_rect = if label.is_empty() {
            TaskbarLeftRect::ZERO
        } else {
            TaskbarLeftRect::new(x + btn_pad, y, room_no_badge, height)
        };
        (
            font_px,
            label,
            String::new(),
            TaskbarLeftRect::ZERO,
            text_rect,
        )
    };
    let badge_font_px = if badge_rect.w > 0 {
        ((badge_rect.w.min(badge_rect.h) * 72) / 100).max(7)
    } else {
        0
    };
    TaskbarLeftButton {
        block,
        badge,
        label,
        rect: TaskbarLeftRect::new(x, y, width, height),
        badge_rect,
        text_rect,
        big: true,
        font_px,
        badge_font_px,
    }
}

/// Distributes `usable` px across `widths` (expand equally when there is
/// surplus, proportional shrink when over). Used by layout-B zone rows.
fn fit_zone_row_widths(widths: &mut [i32], usable: i32) {
    let count = widths.len() as i32;
    if count == 0 {
        return;
    }
    let usable = usable.max(1);
    let natural_total: i32 = widths.iter().sum();
    if natural_total > 0 && usable > natural_total {
        let extra = usable - natural_total;
        let share = extra / count;
        let mut rest = extra - share * count;
        for width in widths.iter_mut() {
            *width += share;
            if rest > 0 {
                *width += 1;
                rest -= 1;
            }
        }
    } else if natural_total > usable {
        let mut used = 0;
        let last_index = widths.len().saturating_sub(1);
        for (index, width) in widths.iter_mut().enumerate() {
            if index == last_index {
                *width = (usable - used).max(1);
            } else {
                let scaled =
                    ((*width as i64 * usable as i64) / natural_total.max(1) as i64).max(1) as i32;
                *width = scaled.min((usable - used).max(1));
            }
            used += *width;
        }
    }
}

/// Layout B (split, v2.10.20 redo / v2.10.21 measured / v2.10.23 columns):
/// left = optional standalone version label + two-row monitor; right =
/// full-height zone big buttons. Row 1 uses `fonts.row1_px` and row 2 uses
/// `fonts.row2_px`; `monitor_width_at(f1, f2)` returns the column-aligned grid
/// width of both rows at those exact fonts (column `i` of both rows shares one
/// left edge: `col_w[i] = max(row1_col_w[i], row2_col_w[i]) + col_gap`). The
/// monitor band receives that full grid width first so both rows stay
/// complete and aligned; every remaining pixel goes to the zone buttons so
/// full zone names stay untruncated. Only on an extremely narrow taskbar are
/// fonts shrunk gently.
#[allow(clippy::too_many_arguments)]
pub fn taskbar_left_layout_b(
    geometry: &TaskbarLeftGeometry,
    dpi: u32,
    fonts: TaskbarLeftFonts,
    version: Option<&str>,
    zones: &[(u8, String)],
    show_monitor: bool,
    monitor_width_at: &dyn Fn(i32, i32) -> i32,
    measure: &dyn Fn(&str, i32) -> i32,
) -> TaskbarLeftPlan {
    let pad = taskbar_dip_px(6, dpi).max(2);
    let gap = taskbar_dip_px(6, dpi).max(2);
    let btn_gap = taskbar_dip_px(4, dpi).max(2);
    let btn_margin = taskbar_dip_px(TASKBAR_BIG_BUTTON_MARGIN_DIP, dpi).max(2);
    let btn_pad = taskbar_dip_px(4, dpi).max(2);
    let monitor_pad = taskbar_dip_px(4, dpi).max(2);
    let safety = TASKBAR_TEXT_SAFETY_PX;
    let left = geometry.x + pad;
    let right = geometry.x + geometry.width - pad;
    let total = (right - left).max(0);
    let full_y = geometry.y;
    let full_h = geometry.height.max(1);
    let btn_y = full_y + btn_margin;
    let btn_h = (full_h - 2 * btn_margin).max(8);

    let version_text = version.filter(|text| !text.trim().is_empty());
    let count = zones.len() as i32;
    let btn_gaps = btn_gap * (count - 1).max(0);
    let base_row1_font = fonts.row1_px.max(1);
    let base_row2_font = fonts.row2_px.max(1);
    let base_big_font = fonts.big_px.max(8);
    let base_version_font = fonts.version_px.max(8);
    let has_rows = show_monitor && monitor_width_at(base_row1_font, base_row2_font) > 0;
    let badge_w = ((btn_h * 44 * fonts.badge_pct) / (100 * 62)).max(10);
    let badge_gap = taskbar_dip_px(3, dpi).max(1);
    let row_h1 = geometry.row1_h.max(8);
    let row_h2 = (full_h - geometry.row1_h).max(8);
    let zone_row_font = |row_h: i32| -> i32 {
        base_big_font.min(taskbar_auto_fill_px(row_h, TASKBAR_ZONE_FONT_FILL_PCT))
    };
    let two_row_button_widths = |slice: &[(u8, String)], row_h: i32| -> i32 {
        if slice.is_empty() {
            return 0;
        }
        let badge = taskbar_badge_side_pct(row_h, fonts.badge_pct);
        let font = zone_row_font(row_h);
        slice
            .iter()
            .map(|(_, label)| measure(label, font) + safety + 2 * btn_pad + badge + badge_gap)
            .sum::<i32>()
            + btn_gap * (slice.len() as i32 - 1)
    };

    let version_width_at = |font: i32| -> i32 {
        version_text
            .map(|text| measure(text, font) + safety + taskbar_dip_px(2, dpi))
            .unwrap_or(0)
    };
    let monitor_width_at_fonts = |f1: i32, f2: i32| -> i32 {
        if has_rows {
            monitor_width_at(f1, f2).max(0) + safety + 2 * monitor_pad
        } else {
            0
        }
    };
    let buttons_min_at = |font: i32| -> i32 {
        if count == 0 {
            return 0;
        }
        if fonts.zone_rows >= 2 {
            let split_at = zones.len().min(2);
            return two_row_button_widths(&zones[..split_at], row_h1)
                .max(two_row_button_widths(&zones[split_at..], row_h2));
        }
        zones
            .iter()
            .map(|(_, label)| measure(label, font) + safety + 2 * btn_pad + badge_w + badge_gap)
            .sum::<i32>()
            + btn_gaps
    };
    let required_at = |pct: i32| -> (i32, i32, i32, i32, i32) {
        let f1 = ((base_row1_font * pct + 50) / 100)
            .max(8)
            .min(base_row1_font);
        let f2 = ((base_row2_font * pct + 50) / 100)
            .max(8)
            .min(base_row2_font);
        let bf = ((base_big_font * pct + 50) / 100).max(8).min(base_big_font);
        let vf = ((base_version_font * pct + 50) / 100)
            .max(8)
            .min(base_version_font);
        let vw = if version_text.is_some() {
            version_width_at(vf)
        } else {
            0
        };
        let mw = monitor_width_at_fonts(f1, f2);
        let bw = buttons_min_at(bf);
        let mut blocks = 0;
        if vw > 0 {
            blocks += 1;
        }
        if mw > 0 && count > 0 {
            blocks += 1;
        }
        if bw > 0 {
            blocks += 1;
        }
        (vw + mw + bw + gap * (blocks - 1).max(0), f1, f2, bf, vf)
    };

    let mut chosen: Option<(i32, i32, i32, i32, i32)> = None;
    let mut pct = 100;
    while pct >= 50 {
        let (need, f1, f2, bf, vf) = required_at(pct);
        if need <= total {
            chosen = Some((need, f1, f2, bf, vf));
            break;
        }
        pct -= 5;
    }
    let (need, mut f1, mut f2, bf, vf) = match chosen {
        Some(found) => found,
        None => required_at(50),
    };
    let mut version_w = if version_text.is_some() {
        version_width_at(vf)
    } else {
        0
    };
    let mut monitor_w = monitor_width_at_fonts(f1, f2);
    let shrink_monitor_to = |mut f1: i32, mut f2: i32, content: i32| -> (i32, i32) {
        let content = content.max(1);
        while monitor_width_at(f1, f2) > content && (f1 > 6 || f2 > 6) {
            if f1 > 6 && f1 >= f2 {
                f1 -= 1;
            } else if f2 > 6 {
                f2 -= 1;
            } else if f1 > 6 {
                f1 -= 1;
            } else {
                break;
            }
        }
        (f1, f2)
    };
    if need > total {
        // Extreme narrow taskbar: keep every zone button and shrink the
        // monitor band (and its row fonts) rather than dropping any item.
        let min_button_w = taskbar_dip_px(24, dpi).max(8);
        let min_buttons_room = if count > 0 {
            count * min_button_w + btn_gaps
        } else {
            0
        };
        if total > 0 && version_w > total / 4 {
            version_w = total / 4;
        }
        let version_gap = if version_w > 0 && (monitor_w > 0 || count > 0) {
            gap
        } else {
            0
        };
        let rest = (total - version_w - version_gap).max(0);
        if count > 0 {
            let monitor_room = (rest - min_buttons_room - gap).max(0);
            monitor_w = monitor_w.min(monitor_room);
        } else if has_rows {
            monitor_w = monitor_w.min(rest);
        }
        if monitor_w > 0 && has_rows {
            let content = (monitor_w - 2 * monitor_pad).max(1);
            let (nf1, nf2) = shrink_monitor_to(f1, f2, content);
            f1 = nf1;
            f2 = nf2;
        }
    }
    // With no zone buttons the monitor takes all remaining width.
    if count == 0 && has_rows && show_monitor && total > 0 {
        let version_gap = if version_w > 0 { gap } else { 0 };
        monitor_w = (total - version_w - version_gap).max(0);
        let content = (monitor_w - 2 * monitor_pad).max(1);
        let (nf1, nf2) = shrink_monitor_to(f1, f2, content);
        f1 = nf1;
        f2 = nf2;
    }

    let mut cursor = left;
    let mut version_label: Option<TaskbarLeftLabel> = None;
    if let Some(text) = version_text {
        if version_w > 0 {
            let gap_after = if monitor_w > 0 || count > 0 { gap } else { 0 };
            version_label = Some(TaskbarLeftLabel {
                text: text.to_owned(),
                rect: TaskbarLeftRect::new(cursor, full_y, version_w, full_h),
                font_px: vf,
            });
            cursor += version_w + gap_after;
        }
    }
    let monitor_x = cursor;
    let monitor = TaskbarLeftRect::new(monitor_x, full_y, monitor_w, full_h);
    if monitor_w > 0 && count > 0 {
        cursor += monitor_w + gap;
    }

    let btn_left = cursor;
    let btn_avail = if count > 0 {
        (right - btn_left).max(0)
    } else {
        0
    };
    let mut buttons = Vec::new();
    if count > 0 && btn_avail > 0 {
        if fonts.zone_rows >= 2 {
            // v2.10.26: two rows of zones — top row 2/3, bottom row 4/5.
            let row_margin = taskbar_dip_px(2, dpi).max(1);
            let split_at = zones.len().min(2);
            for (row, (ys, hs, slice)) in [
                (geometry.row1_y, row_h1, &zones[..split_at]),
                (geometry.row2_y, row_h2, &zones[split_at..]),
            ]
            .into_iter()
            .enumerate()
            {
                if slice.is_empty() {
                    continue;
                }
                let row_count = slice.len() as i32;
                let badge_side = taskbar_badge_side_pct(hs, fonts.badge_pct);
                let row_font = zone_row_font(hs);
                let usable = (btn_avail - btn_gap * (row_count - 1)).max(1);
                let mut widths: Vec<i32> = slice
                    .iter()
                    .map(|(_, label)| {
                        measure(label, row_font) + safety + 2 * btn_pad + badge_side + badge_gap
                    })
                    .collect();
                fit_zone_row_widths(&mut widths, usable);
                let y = ys + row_margin;
                let h = (hs - 2 * row_margin).max(8);
                let mut x = btn_left;
                for ((block, label_full), width) in slice.iter().zip(widths.iter()) {
                    let button = build_zone_button(
                        x,
                        y,
                        *width,
                        h,
                        *block,
                        label_full,
                        row_font,
                        badge_side,
                        badge_gap,
                        btn_pad,
                        safety,
                        taskbar_dip_px(14, dpi),
                        measure,
                    );
                    buttons.push(button);
                    x += *width + btn_gap;
                }
                let _ = row;
            }
        } else {
            let usable = (btn_avail - btn_gaps).max(1);
            let mut widths: Vec<i32> = zones
                .iter()
                .map(|(_, label)| measure(label, bf) + safety + 2 * btn_pad + badge_w + badge_gap)
                .collect();
            fit_zone_row_widths(&mut widths, usable);
            let mut x = btn_left;
            for ((block, label_full), width) in zones.iter().zip(widths.iter()) {
                let button = build_zone_button(
                    x,
                    btn_y,
                    *width,
                    btn_h,
                    *block,
                    label_full,
                    bf,
                    badge_w,
                    badge_gap,
                    btn_pad,
                    safety,
                    taskbar_dip_px(24, dpi),
                    measure,
                );
                buttons.push(button);
                x += *width + btn_gap;
            }
        }
    }

    TaskbarLeftPlan {
        kind: TaskbarLeftLayoutKind::Split,
        version: version_label,
        buttons,
        monitor,
        monitor_rows: 2,
        monitor_row1_font_px: f1,
        monitor_row2_font_px: f2,
        monitor_cells: Vec::new(),
    }
}

/// Unified entry point: picks layout A (`stacked`) or B (`split`) from `kind`.
/// `row1_width_at` / `row2_width_at` return the measured layout-B monitor row
/// widths at a given font size (layout A uses `row2_width_at` only for the
/// desired-width calculation).
#[allow(clippy::too_many_arguments)]
pub fn taskbar_left_plan(
    geometry: &TaskbarLeftGeometry,
    dpi: u32,
    fonts: TaskbarLeftFonts,
    kind: TaskbarLeftLayoutKind,
    version: Option<&str>,
    zones: &[(u8, String)],
    show_monitor: bool,
    monitor_width_at: &dyn Fn(i32, i32) -> i32,
    measure: &dyn Fn(&str, i32) -> i32,
) -> TaskbarLeftPlan {
    match kind {
        TaskbarLeftLayoutKind::Stacked => {
            taskbar_left_layout_a(geometry, dpi, fonts, version, zones, measure)
        }
        TaskbarLeftLayoutKind::Split => taskbar_left_layout_b(
            geometry,
            dpi,
            fonts,
            version,
            zones,
            show_monitor,
            monitor_width_at,
            measure,
        ),
    }
}

/// Splits a fitted monitor piece list into two balanced rows at a separator
/// boundary (layout B's left two-row monitor). Both rows are subsets of
/// `pieces`, so their widths stay within the already-fitted band. Returns the
/// bottom row empty when there is no separator to split at.
pub fn split_monitor_rows(
    pieces: Vec<Piece>,
    measure: &dyn Fn(&str) -> i32,
) -> (Vec<Piece>, Vec<Piece>) {
    let total: i32 = pieces_width(&pieces, measure);
    let mut best: Option<(usize, i32)> = None;
    let mut x = 0;
    for (index, piece) in pieces.iter().enumerate() {
        let is_separator = piece.slot == Slot::Natural
            && piece.run.as_ref().is_some_and(|run| run.text == SEPARATOR);
        if is_separator && index > 0 && index + 1 < pieces.len() {
            let score = (x + piece_width(piece, measure) / 2 - total / 2).abs();
            if best.map_or(true, |(_, best_score)| score < best_score) {
                best = Some((index, score));
            }
        }
        x += piece_width(piece, measure);
    }
    if let Some((index, _)) = best {
        let mut right = pieces;
        let mut left: Vec<Piece> = right.drain(..=index).collect();
        left.pop(); // drop the separator that ended row 1
        (left, right)
    } else {
        (pieces, Vec::new())
    }
}

/// v2.10.28: blank taskbar width (px) left of the centered icon band after
/// the two 6 DIP edge margins — the maximum width the taskbar-left bar may
/// use without covering taskbar icons. Pure helper shared by geometry and the
/// `bar-pos-switch avail_w=..` diagnostic log.
pub fn taskbar_left_available_width(
    taskbar: (i32, i32, i32, i32),
    icon_area_left: Option<i32>,
    dpi: u32,
) -> i32 {
    let (left, _top, right, _bottom) = taskbar;
    let width = right - left;
    if width <= 0 {
        return 0;
    }
    let margin = taskbar_dip_px(6, dpi).max(2);
    let band_left = icon_area_left.unwrap_or(left + width * 32 / 100);
    (band_left - left) - 2 * margin
}

/// Computes the taskbar-left bar rectangle from the taskbar rect
/// `(left, top, right, bottom)`, the left edge of the centered icon band
/// (`icon_area_left`, `None` falls back to 32 % of the taskbar width) and the
/// desired/minimum content width in physical pixels. Returns `None` when the
/// available blank area is narrower than `min_px` (caller falls back to the
/// top bar so taskbar icons are never covered/squeezed).
pub fn taskbar_left_geometry(
    taskbar: (i32, i32, i32, i32),
    icon_area_left: Option<i32>,
    desired_px: i32,
    min_px: i32,
    dpi: u32,
) -> Option<TaskbarLeftGeometry> {
    let (left, top, right, bottom) = taskbar;
    let width = right - left;
    let height = bottom - top;
    if width <= 0 || height <= 0 {
        return None;
    }
    let margin = taskbar_dip_px(6, dpi).max(2);
    let available = taskbar_left_available_width(taskbar, icon_area_left, dpi);
    if available < min_px || available <= 0 {
        return None;
    }
    let w = desired_px.clamp(min_px, available);
    let row1_y = top;
    let row1_h = height / 2;
    let row2_y = top + row1_h;
    let row2_h = height - row1_h;
    Some(TaskbarLeftGeometry {
        x: left + margin,
        y: top,
        width: w,
        height,
        row1_y,
        row1_h,
        row2_y,
        row2_h,
    })
}

/// v2.10.35: converts the taskbar-left status-bar screen rectangle into
/// child-window coordinates inside `Shell_TrayWnd`'s client area. Win32 child
/// windows are positioned relative to the parent client origin (normally
/// (0, 0) for the Win11 taskbar, but never assumed).
pub fn taskbar_embed_child_rect(
    tray_client_origin: (i32, i32),
    geo: &TaskbarLeftGeometry,
) -> (i32, i32, i32, i32) {
    (
        geo.x - tray_client_origin.0,
        geo.y - tray_client_origin.1,
        geo.width,
        geo.height,
    )
}

/// v2.10.35: native-zone layout bottom. The work-area bottom from
/// `SPI_GETWORKAREA` normally equals the bottom-docked taskbar top; if it is
/// ever smaller (stale work area / DPI change), the zones would stop short of
/// the taskbar and leave a wallpaper strip right above it. `max` only ever
/// extends the zones down to the taskbar top and never shrinks them (an
/// auto-hidden taskbar has work_area_bottom == screen height, which stays).
pub fn resolve_layout_bottom(work_area_bottom: i32, taskbar_top: Option<i32>) -> i32 {
    match taskbar_top {
        Some(top) if top > 0 => work_area_bottom.max(top),
        _ => work_area_bottom,
    }
}

/// v2.10.35: true when any *visible* sibling window listed above the embedded
/// taskbar panel (z-order) overlaps the panel's screen rectangle. The Win11
/// taskbar hosts `Windows.UI.Composition.DesktopWindowContentBridge` (XAML
/// island) spanning the whole taskbar; if it ever lands above our layered
/// child panel the panel would be invisible (occluded) and the caller raises it
/// with `HWND_TOP` (or falls back to the floating surface).
pub fn taskbar_panel_occluded(
    panel_rect: (i32, i32, i32, i32),
    above: &[(bool, (i32, i32, i32, i32))],
) -> bool {
    let (pl, pt, pr, pb) = panel_rect;
    above.iter().any(|&(visible, (l, t, r, b))| {
        visible && r > l && b > t && l < pr && r > pl && t < pb && b > pt
    })
}

/// v2.10.36: resolves `(surface_top, y)` for a monitor detail popup anchored
/// above the taskbar (`PopupPlacement::AboveTaskbar`).
///
/// - In embedded mode (`embedded == true`), use `panel_top` (the visible child
///   panel's screen rect top) and ignore `anchor_top` (the hidden top-level
///   anchor `bar_hwnd`).
/// - In floating fallback mode (`embedded == false`), use `anchor_top` (at that
///   point the anchor is the visible status bar).
/// - If the preferred surface top is missing or non-positive, fall back to
///   `probe_taskbar_top` (when `> 0`), and finally to `fallback_top` (the old
///   `bar_height` fallback).
///
/// Returns `(resolved_surface_top, y)` with `y = (surface_top - height - gap).max(margin)`.
#[allow(clippy::too_many_arguments)]
pub fn resolve_above_taskbar_popup_y(
    embedded: bool,
    panel_top: Option<i32>,
    anchor_top: Option<i32>,
    probe_taskbar_top: Option<i32>,
    fallback_top: i32,
    height: i32,
    gap: i32,
    margin: i32,
) -> (i32, i32) {
    let preferred = if embedded { panel_top } else { anchor_top };
    let surface_top = preferred
        .filter(|&top| top > 0)
        .or_else(|| probe_taskbar_top.filter(|&top| top > 0))
        .unwrap_or(fallback_top);
    let y = (surface_top - height - gap).max(margin);
    (surface_top, y)
}

/// Maps the `taskbarLeftItems` switches (`version` / `zones` / `cpu` /
/// `cpuTemp` / `gpu` / `gpuTemp` / `mem` / `netUp` / `netDown` / `time`, with
/// legacy `net` fallback) onto the keys `monitor::bar::apply_item_switches`
/// consumes: `networkUpload` / `networkDownload` are now independent, CPU and
/// GPU temperatures follow `cpuTemp` / `gpuTemp` (which default to `cpu` /
/// `gpu`), and the disk part is always hidden in the compact taskbar-left
/// line.
pub fn taskbar_left_monitor_items(
    taskbar_items: &std::collections::BTreeMap<String, bool>,
    monitor_items: &std::collections::BTreeMap<String, bool>,
) -> std::collections::BTreeMap<String, bool> {
    let stored = |key: &str| taskbar_items.get(key).copied();
    let legacy_net = stored("net").or_else(|| monitor_items.get("net").copied());
    let enabled = |key: &str, fallback: bool| {
        taskbar_items
            .get(key)
            .copied()
            .or_else(|| monitor_items.get(key).copied())
            .unwrap_or(fallback)
    };
    let cpu = enabled("cpu", true);
    let gpu = enabled("gpu", true);
    let mem = enabled("mem", true);
    let net_up = stored("netUp").or(legacy_net).unwrap_or(true);
    let net_down = stored("netDown").or(legacy_net).unwrap_or(true);
    let cpu_temp = stored("cpuTemp").unwrap_or(cpu);
    let gpu_temp = stored("gpuTemp").unwrap_or(gpu);
    [
        ("network", net_up || net_down),
        ("networkUpload", net_up),
        ("networkDownload", net_down),
        ("cpu", cpu),
        ("cpuTemperature", cpu_temp),
        ("memory", mem),
        ("gpu", gpu),
        ("gpuTemperature", gpu_temp),
        ("disk", stored("disk").unwrap_or(true)),
        (
            "diskTemperature",
            stored("diskTemp").unwrap_or_else(|| stored("disk").unwrap_or(true)),
        ),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_owned(), value))
    .collect()
}

/// Compact `HH:MM` (or 12-hour `H:MM AM/PM`) text for the optional `time`
/// taskbar-left item (default off because the taskbar already shows a clock).
pub fn taskbar_left_time_text(hour: u32, minute: u32, twelve_hour: bool) -> String {
    taskbar_left_time_text_full(hour, minute, 0, twelve_hour, false)
}

/// v2.10.24: taskbar-left time text for all four `taskbarTimeFormat` modes:
/// `HH:MM`, `HH:MM:SS`, `h:MM AM/PM`, `h:MM:SS AM/PM`.
pub fn taskbar_left_time_text_full(
    hour: u32,
    minute: u32,
    second: u32,
    twelve_hour: bool,
    show_seconds: bool,
) -> String {
    let hour24 = hour % 24;
    let minute = minute % 60;
    let second = second % 60;
    if twelve_hour {
        let suffix = if hour24 < 12 { "AM" } else { "PM" };
        let display = match hour24 % 12 {
            0 => 12,
            other => other,
        };
        if show_seconds {
            format!("{display}:{minute:02}:{second:02} {suffix}")
        } else {
            format!("{display}:{minute:02} {suffix}")
        }
    } else if show_seconds {
        format!("{hour24:02}:{minute:02}:{second:02}")
    } else {
        format!("{hour24:02}:{minute:02}")
    }
}

// ---------------------------------------------------------------------------
// v2.10.19: 32bpp premultiplied-ARGB canvas + vector drawing for the layered
// taskbar-left window (UpdateLayeredWindow AC_SRC_OVER | AC_SRC_ALPHA).
// ---------------------------------------------------------------------------

/// BGRA premultiplied software canvas. Background pixels are
/// [`TASKBAR_BG_BGRA`] (`[0, 0, 0, 1]`): visually transparent, hit-testable.
/// Shapes are anti-aliased analytically (rounded-rect SDF / supersampled
/// triangles); text arrives as an 8-bit GDI grayscale coverage mask and is
/// composited with the exact text colour (no ClearType fringes, no colour-key
/// halo).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskbarCanvas {
    pub width: i32,
    pub height: i32,
    /// BGRA premultiplied bytes, `width * height * 4` long.
    pub pixels: Vec<u8>,
}

impl TaskbarCanvas {
    pub fn new(width: i32, height: i32) -> Self {
        let width = width.max(0);
        let height = height.max(0);
        let mut pixels = vec![0u8; (width as usize) * (height as usize) * 4];
        for chunk in pixels.chunks_exact_mut(4) {
            chunk.copy_from_slice(&TASKBAR_BG_BGRA);
        }
        Self {
            width,
            height,
            pixels,
        }
    }

    pub fn pixel(&self, x: i32, y: i32) -> [u8; 4] {
        if x < 0 || y < 0 || x >= self.width || y >= self.height {
            return [0, 0, 0, 0];
        }
        let idx = ((y as usize) * (self.width as usize) + x as usize) * 4;
        [
            self.pixels[idx],
            self.pixels[idx + 1],
            self.pixels[idx + 2],
            self.pixels[idx + 3],
        ]
    }

    /// Point `(x, y)` is background (default transparent alpha-1 pixel)?
    pub fn is_background_pixel(&self, x: i32, y: i32) -> bool {
        self.pixel(x, y) == TASKBAR_BG_BGRA
    }

    pub fn min_alpha(&self) -> u8 {
        self.pixels.chunks_exact(4).map(|p| p[3]).min().unwrap_or(0)
    }

    /// v2.10.26: fills the whole canvas with an opaque solid colour (BGRA
    /// premultiplied, alpha = 255).
    pub fn fill_solid(&mut self, rgb: (u8, u8, u8)) {
        for chunk in self.pixels.chunks_exact_mut(4) {
            chunk[0] = rgb.2;
            chunk[1] = rgb.1;
            chunk[2] = rgb.0;
            chunk[3] = 255;
        }
    }

    /// Source-over composite of a straight RGB colour at coverage `alpha`
    /// (0..=255) onto a premultiplied destination pixel.
    pub fn blend_pixel(&mut self, x: i32, y: i32, rgb: (u8, u8, u8), alpha: u8) {
        if alpha == 0 || x < 0 || y < 0 || x >= self.width || y >= self.height {
            return;
        }
        let idx = ((y as usize) * (self.width as usize) + x as usize) * 4;
        let a = alpha as u32;
        let inv = 255 - a;
        let src = [rgb.2 as u32, rgb.1 as u32, rgb.0 as u32]; // B, G, R
        for channel in 0..3 {
            let dst = self.pixels[idx + channel] as u32;
            let out = (src[channel] * a + dst * inv + 127) / 255;
            self.pixels[idx + channel] = out.min(255) as u8;
        }
        let dst_a = self.pixels[idx + 3] as u32;
        let out_a = (a * 255 + dst_a * inv + 127) / 255;
        self.pixels[idx + 3] = out_a.min(255) as u8;
    }

    /// Anti-aliased rounded rectangle via signed-distance-field coverage.
    pub fn fill_rounded_rect(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        radius: f32,
        rgb: (u8, u8, u8),
        alpha: u8,
    ) {
        if w <= 0 || h <= 0 || alpha == 0 {
            return;
        }
        let r = radius.clamp(0.0, (w.min(h) as f32) / 2.0);
        let cx = x as f32 + w as f32 / 2.0;
        let cy = y as f32 + h as f32 / 2.0;
        let hx = w as f32 / 2.0 - r;
        let hy = h as f32 / 2.0 - r;
        let sx = x.max(0);
        let sy = y.max(0);
        let ex = (x + w).min(self.width);
        let ey = (y + h).min(self.height);
        for py in sy..ey {
            let dy = (py as f32 + 0.5 - cy).abs() - hy;
            for px in sx..ex {
                let dx = (px as f32 + 0.5 - cx).abs() - hx;
                let qx = dx.max(0.0);
                let qy = dy.max(0.0);
                let dist = (qx * qx + qy * qy).sqrt() + dx.max(dy).min(0.0) - r;
                let coverage = (0.5 - dist).clamp(0.0, 1.0);
                if coverage > 0.0 {
                    let a = (coverage * alpha as f32).round().clamp(0.0, 255.0) as u8;
                    self.blend_pixel(px, py, rgb, a);
                }
            }
        }
    }

    /// Rounded rectangle outline (1 px anti-aliased ring of `thickness` px).
    pub fn stroke_rounded_rect(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        radius: f32,
        thickness: f32,
        rgb: (u8, u8, u8),
        alpha: u8,
    ) {
        if w <= 0 || h <= 0 || alpha == 0 || thickness <= 0.0 {
            return;
        }
        let r = radius.clamp(0.0, (w.min(h) as f32) / 2.0);
        let cx = x as f32 + w as f32 / 2.0;
        let cy = y as f32 + h as f32 / 2.0;
        let hx = w as f32 / 2.0 - r;
        let hy = h as f32 / 2.0 - r;
        let sx = x.max(0);
        let sy = y.max(0);
        let ex = (x + w).min(self.width);
        let ey = (y + h).min(self.height);
        for py in sy..ey {
            let dy = (py as f32 + 0.5 - cy).abs() - hy;
            for px in sx..ex {
                let dx = (px as f32 + 0.5 - cx).abs() - hx;
                let qx = dx.max(0.0);
                let qy = dy.max(0.0);
                let dist = (qx * qx + qy * qy).sqrt() + dx.max(dy).min(0.0) - r;
                // SDF < 0 inside the rect; the ring covers [-thickness, 0].
                let coverage = if dist > 0.5 {
                    0.0
                } else if dist > -0.5 {
                    0.5 - dist
                } else if dist >= -thickness {
                    1.0
                } else {
                    (dist + thickness + 0.5).clamp(0.0, 1.0)
                };
                if coverage > 0.0 {
                    let a = (coverage * alpha as f32).round().clamp(0.0, 255.0) as u8;
                    self.blend_pixel(px, py, rgb, a);
                }
            }
        }
    }

    /// v2.10.25: anti-aliased line segment (`thickness` px wide, round caps)
    /// via per-pixel distance-to-segment coverage. Used by the detail charts.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_line(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        thickness: f32,
        rgb: (u8, u8, u8),
        alpha: u8,
    ) {
        if alpha == 0 || thickness <= 0.0 {
            return;
        }
        let half = (thickness / 2.0).max(0.5);
        let min_x = ((x0.min(x1) - half - 1.0).floor() as i32).max(0);
        let max_x = ((x0.max(x1) + half + 1.0).ceil() as i32).min(self.width - 1);
        let min_y = ((y0.min(y1) - half - 1.0).floor() as i32).max(0);
        let max_y = ((y0.max(y1) + half + 1.0).ceil() as i32).min(self.height - 1);
        let dx = x1 - x0;
        let dy = y1 - y0;
        let len2 = dx * dx + dy * dy;
        for py in min_y..=max_y {
            let cy = py as f32 + 0.5;
            for px in min_x..=max_x {
                let cx = px as f32 + 0.5;
                let t = if len2 > 0.0 {
                    (((cx - x0) * dx + (cy - y0) * dy) / len2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let qx = x0 + t * dx;
                let qy = y0 + t * dy;
                let dist = ((cx - qx) * (cx - qx) + (cy - qy) * (cy - qy)).sqrt();
                let coverage = (half + 0.5 - dist).clamp(0.0, 1.0);
                if coverage > 0.0 {
                    let a = (coverage * alpha as f32).round().clamp(0.0, 255.0) as u8;
                    self.blend_pixel(px, py, rgb, a);
                }
            }
        }
    }

    /// Supersampled (4×4) anti-aliased filled triangle.
    pub fn fill_triangle(
        &mut self,
        p0: (i32, i32),
        p1: (i32, i32),
        p2: (i32, i32),
        rgb: (u8, u8, u8),
        alpha: u8,
    ) {
        if alpha == 0 {
            return;
        }
        let min_x = p0.0.min(p1.0).min(p2.0).max(0);
        let max_x = p0.0.max(p1.0).max(p2.0).min(self.width);
        let min_y = p0.1.min(p1.1).min(p2.1).max(0);
        let max_y = p0.1.max(p1.1).max(p2.1).min(self.height);
        let area = (p1.0 - p0.0) as i64 * (p2.1 - p0.1) as i64
            - (p2.0 - p0.0) as i64 * (p1.1 - p0.1) as i64;
        if area == 0 {
            return;
        }
        let sign = if area > 0 { 1 } else { -1 };
        let inside = |x: f32, y: f32| -> bool {
            let e0 =
                (p1.0 - p0.0) as f32 * (y - p0.1 as f32) - (p1.1 - p0.1) as f32 * (x - p0.0 as f32);
            let e1 =
                (p2.0 - p1.0) as f32 * (y - p1.1 as f32) - (p2.1 - p1.1) as f32 * (x - p1.0 as f32);
            let e2 =
                (p0.0 - p2.0) as f32 * (y - p2.1 as f32) - (p0.1 - p2.1) as f32 * (x - p2.0 as f32);
            let s = sign as f32;
            e0 * s >= 0.0 && e1 * s >= 0.0 && e2 * s >= 0.0
        };
        let sub = [0.125f32, 0.375, 0.625, 0.875];
        for py in min_y..max_y {
            for px in min_x..max_x {
                let mut hits = 0u32;
                for sy in sub {
                    for sx in sub {
                        if inside(px as f32 + sx, py as f32 + sy) {
                            hits += 1;
                        }
                    }
                }
                if hits > 0 {
                    let cov = (hits as f32 / 16.0 * alpha as f32).round() as u8;
                    self.blend_pixel(px, py, rgb, cov);
                }
            }
        }
    }

    /// Composite an 8-bit text/shape coverage mask (row-major, `mw * mh`) at
    /// `(x0, y0)` in the given colour and overall opacity.
    #[allow(clippy::too_many_arguments)]
    pub fn blend_mask(
        &mut self,
        x0: i32,
        y0: i32,
        mw: i32,
        mh: i32,
        mask: &[u8],
        rgb: (u8, u8, u8),
        alpha: u8,
    ) {
        if alpha == 0 || mw <= 0 || mh <= 0 {
            return;
        }
        for my in 0..mh {
            let py = y0 + my;
            if py < 0 || py >= self.height {
                continue;
            }
            let row = (my * mw) as usize;
            for mx in 0..mw {
                let px = x0 + mx;
                if px < 0 || px >= self.width {
                    continue;
                }
                let coverage = mask.get(row + mx as usize).copied().unwrap_or(0);
                if coverage == 0 {
                    continue;
                }
                let a = ((coverage as u32 * alpha as u32 + 127) / 255) as u8;
                self.blend_pixel(px, py, rgb, a);
            }
        }
    }
}

/// Like [`TaskbarCanvas::blend_mask`], clipped to a rounded rectangle (used
/// for digit masks inside a vector badge so corners stay transparent).
impl TaskbarCanvas {
    #[allow(clippy::too_many_arguments)]
    pub fn blend_mask_rounded(
        &mut self,
        x0: i32,
        y0: i32,
        w: i32,
        h: i32,
        radius: f32,
        mask: &[u8],
        rgb: (u8, u8, u8),
        alpha: u8,
    ) {
        if alpha == 0 || w <= 0 || h <= 0 {
            return;
        }
        let r = radius.clamp(0.0, (w.min(h) as f32) / 2.0);
        let cx = x0 as f32 + w as f32 / 2.0;
        let cy = y0 as f32 + h as f32 / 2.0;
        let hx = w as f32 / 2.0 - r;
        let hy = h as f32 / 2.0 - r;
        for my in 0..h {
            let py = y0 + my;
            if py < 0 || py >= self.height {
                continue;
            }
            let dy = (py as f32 + 0.5 - cy).abs() - hy;
            let row = (my * w) as usize;
            for mx in 0..w {
                let px = x0 + mx;
                if px < 0 || px >= self.width {
                    continue;
                }
                let coverage = mask.get(row + mx as usize).copied().unwrap_or(0);
                if coverage == 0 {
                    continue;
                }
                let dx = (px as f32 + 0.5 - cx).abs() - hx;
                let qx = dx.max(0.0);
                let qy = dy.max(0.0);
                let dist = (qx * qx + qy * qy).sqrt() + dx.max(dy).min(0.0) - r;
                let shape = (0.5 - dist).clamp(0.0, 1.0);
                if shape <= 0.0 {
                    continue;
                }
                let a = ((coverage as f32 * shape * alpha as f32) / 255.0).round() as u8;
                self.blend_pixel(px, py, rgb, a);
            }
        }
    }
}

/// Draws one vector zone badge (rounded square + border ring + digit mask)
/// into the canvas. `digit_mask` is the GDI grayscale coverage of the digit
/// sized `badge_rect.w × badge_rect.h`.
pub fn paint_taskbar_badge(
    canvas: &mut TaskbarCanvas,
    badge_rect: TaskbarLeftRect,
    palette: &TaskbarLeftPalette,
    active: bool,
    digit_mask: &[u8],
) {
    if badge_rect.w <= 0 || badge_rect.h <= 0 {
        return;
    }
    let (fill, border, digit) = taskbar_left_badge_colors(palette, active);
    let radius = badge_rect.w.min(badge_rect.h) as f32 * 0.28;
    let alpha = if active { 240 } else { 190 };
    canvas.fill_rounded_rect(
        badge_rect.x,
        badge_rect.y,
        badge_rect.w,
        badge_rect.h,
        radius,
        fill,
        alpha,
    );
    let ring = (badge_rect.w.min(badge_rect.h) as f32 * 0.09).max(1.0);
    canvas.stroke_rounded_rect(
        badge_rect.x,
        badge_rect.y,
        badge_rect.w,
        badge_rect.h,
        radius,
        ring,
        border,
        if active { 235 } else { 210 },
    );
    let expected = (badge_rect.w as usize) * (badge_rect.h as usize);
    if digit_mask.len() == expected {
        canvas.blend_mask_rounded(
            badge_rect.x,
            badge_rect.y,
            badge_rect.w,
            badge_rect.h,
            radius,
            digit_mask,
            digit,
            255,
        );
    }
}

/// v2.10.25: soft high-contrast outline/fill colours for the monitor prefix
/// badges — the same rounded badge family as the `2 3 4 5` zone number badges,
/// drawn in the muted (unfilled) style so it stays soft on dark and light
/// taskbars. Returns `(fill, border, text)` RGB.
pub fn taskbar_prefix_badge_colors(
    palette: &TaskbarLeftPalette,
) -> ((u8, u8, u8), (u8, u8, u8), (u8, u8, u8)) {
    taskbar_left_badge_colors(palette, false)
}

/// v2.10.25: draws one monitor prefix badge: the same anti-aliased rounded
/// square, ring and centred text mask geometry as `paint_taskbar_badge` (the
/// zone number badge), so sizes, corner radius and stroke match the `2 3 4 5`
/// badges exactly. `text_mask` may be empty (arrow badge). Untouched canvas
/// background stays alpha = 1.
pub fn paint_taskbar_prefix_badge(
    canvas: &mut TaskbarCanvas,
    badge_rect: TaskbarLeftRect,
    palette: &TaskbarLeftPalette,
    text_mask: &[u8],
) {
    paint_taskbar_badge(canvas, badge_rect, palette, false, text_mask);
}
/// Draws a layout-B big zone button pill (anti-aliased rounded translucent
/// fill) behind its badge/label.
pub fn paint_taskbar_button_pill(
    canvas: &mut TaskbarCanvas,
    rect: TaskbarLeftRect,
    palette: &TaskbarLeftPalette,
    active: bool,
) {
    if rect.w <= 0 || rect.h <= 0 {
        return;
    }
    let (rgb, alpha) = taskbar_left_button_fill(palette, active);
    let radius = (rect.h.min(rect.w) as f32 * 0.18).clamp(4.0, 14.0);
    canvas.fill_rounded_rect(rect.x, rect.y, rect.w, rect.h, radius, rgb, alpha);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monitor::model::{Gpu, Memory, Net, Snapshot, Volume};

    fn full_snapshot() -> Snapshot {
        Snapshot {
            sampled: true,
            cpu_percent: Some(12.34),
            mem: Some(Memory {
                percent: 58.4,
                used_bytes: 20_000_000_000,
                total_bytes: 34_000_000_000,
            }),
            net: Some(Net {
                rx_bps: 8_410_000.0,
                tx_bps: 1_240_000.0,
                counted: 1,
                filtered: 6,
                fallback: false,
                ..Default::default()
            }),
            disks: vec![Volume {
                mount: "C:\\".to_owned(),
                name: "Samsung SSD 980 PRO 1TB".to_owned(),
                total_bytes: 512_000_000_000,
                free_bytes: 190_000_000_000,
                used_percent: 62.9,
                primary: true,
                temp_c: Some(45),
            }],
            gpu: Gpu {
                util_percent: Some(23.0),
                temp_c: Some(56),
                engine_instances: 3,
                source: "pdh+nvml",
            },
            ..Default::default()
        }
    }

    /// Rough 12 DIP Segoe UI advance widths; only the ordering matters here.
    fn measure(text: &str) -> i32 {
        text.chars()
            .map(|character| if character.is_ascii() { 7 } else { 12 })
            .sum()
    }

    fn widths(pieces: &[Piece]) -> Vec<i32> {
        pieces
            .iter()
            .map(|piece| piece_width(piece, &measure))
            .collect()
    }

    #[test]
    fn full_line_matches_the_designed_shape() {
        let pieces = fit(&parts(&full_snapshot()), 1000, &measure);
        let line = line_text(&pieces);
        assert!(line.contains("CPU 12%"), "got {line}");
        assert!(line.contains("MEM 58%"), "got {line}");
        assert!(line.contains("DISK 63% 45°C"), "got {line}");
        assert!(line.contains("GPU 23% 56°C"), "got {line}");
        assert!(line.starts_with("↑1.2M ↓8.0M"), "got {line}");
        assert!(!line.contains('\n'));
    }

    #[test]
    fn medium_width_drops_the_drive_first() {
        let parts = parts(&full_snapshot());
        let full = pieces_width(&flatten(&parts, TIER_FULL), &measure);
        let pieces = fit(&parts, full - 1, &measure);
        let line = line_text(&pieces);
        assert!(!line.contains("DISK"), "drive should be gone: {line}");
        assert!(line.contains("GPU 23% 56°C"), "GPU stays: {line}");
        assert!(line.contains("CPU 12%"), "got {line}");
    }

    #[test]
    fn narrow_width_keeps_only_network_cpu_and_memory() {
        let parts = parts(&full_snapshot());
        let medium = pieces_width(&flatten(&parts, TIER_MEDIUM), &measure);
        let line = line_text(&fit(&parts, medium - 1, &measure));
        assert!(!line.contains("GPU"), "GPU should be gone: {line}");
        assert!(line.contains("MEM 58%"), "got {line}");
        assert!(line.contains("CPU 12%"), "got {line}");
        assert!(line.contains("↓8.0M"), "got {line}");
    }

    #[test]
    fn too_narrow_shows_nothing() {
        let parts = parts(&full_snapshot());
        let narrow = pieces_width(&flatten(&parts, TIER_NARROW), &measure);
        assert!(fit(&parts, narrow - 1, &measure).is_empty());
        assert!(fit(&parts, 0, &measure).is_empty());
        assert_eq!(
            fit(&parts, narrow, &measure).len(),
            flatten(&parts, TIER_NARROW).len()
        );
    }

    #[test]
    fn missing_sources_render_placeholders_instead_of_panicking() {
        let snapshot = Snapshot::default();
        let line = line_text(&fit(&parts(&snapshot), 1000, &measure));
        assert!(line.contains("CPU --%"), "got {line}");
        assert!(line.contains("CPU温度 --°C"), "got {line}");
        assert!(!line.contains("MEM"), "no memory, no item: {line}");
        assert!(!line.contains("DISK"), "no disk, no item: {line}");
    }

    #[test]
    fn a_drive_without_temperature_reserves_the_slot_but_draws_no_unit() {
        let mut snapshot = full_snapshot();
        snapshot.disks[0].temp_c = None;
        let pieces = fit(&parts(&snapshot), 1000, &measure);
        let line = line_text(&pieces);
        assert!(line.contains("DISK 63%"), "got {line}");
        assert!(!line.contains("45°C"), "got {line}");
        // No stray unit after the percent sign, and the GPU field keeps the same
        // pixel position as when the temperature is present.
        let with_temp = fit(&parts(&full_snapshot()), 1000, &measure);
        assert_eq!(widths(&pieces), widths(&with_temp));
        let gpu_x_without = start_x_of(&pieces, "GPU ");
        let gpu_x_with = start_x_of(&with_temp, "GPU ");
        assert_eq!(gpu_x_without, gpu_x_with);
        let last_label = line.trim_end();
        assert!(last_label.ends_with("56°C"), "got {line}");
    }

    fn start_x_of(pieces: &[Piece], label: &str) -> i32 {
        let mut x = 0;
        for piece in pieces {
            if piece.run.as_ref().is_some_and(|run| run.text == label) {
                return x;
            }
            x += piece_width(piece, &measure);
        }
        -1
    }

    fn starts_x(pieces: &[Piece]) -> Vec<i32> {
        let mut x = 0;
        let mut out = Vec::with_capacity(pieces.len());
        for piece in pieces {
            out.push(x);
            x += piece_width(piece, &measure);
        }
        out
    }

    #[test]
    fn high_values_switch_to_the_alert_tone() {
        let mut snapshot = full_snapshot();
        snapshot.cpu_percent = Some(96.0);
        snapshot.disks[0].used_percent = 93.0;
        snapshot.gpu.util_percent = Some(99.0);
        let pieces = flatten(&parts(&snapshot), TIER_FULL);
        let alert: Vec<&str> = pieces
            .iter()
            .filter_map(|piece| piece.run.as_ref())
            .filter(|run| run.tone == Tone::Alert)
            .map(|run| run.text.as_str())
            .collect();
        // Only the numbers use the alert tone; all units (%, °C) stay muted.
        assert_eq!(alert, vec!["96", "93", "99"]);
    }

    #[test]
    fn monitor_tones_keep_labels_and_arrows_muted_and_values_bright() {
        let mut snapshot = full_snapshot();
        snapshot.cpu_temp_c = Some(54);
        let pieces = flatten(&parts(&snapshot), TIER_FULL);
        // Network arrows are labels, so they share the muted label tone; the
        // rates stay in the bright value tone while the unit (K/M/G/T) is muted.
        for (arrow, number, unit) in [("↑", "1.2", "M"), ("↓", "8.0", "M")] {
            let index = pieces
                .iter()
                .position(|piece| piece.run.as_ref().is_some_and(|run| run.text == arrow))
                .unwrap_or_else(|| panic!("missing arrow {arrow}"));
            assert_eq!(pieces[index].run.as_ref().unwrap().tone, Tone::Muted);
            let number_run = pieces[index + 1].run.as_ref().unwrap();
            assert_eq!(number_run.text, number);
            assert_eq!(number_run.tone, Tone::Value);
            let unit_run = pieces[index + 2].run.as_ref().unwrap();
            assert_eq!(unit_run.text, unit);
            assert_eq!(
                unit_run.tone,
                Tone::Muted,
                "rate unit {unit} must stay muted so only the digits are bright"
            );
        }
        // Every temperature number is bright while its °C unit is muted:
        // CPU 54°C, disk 45°C, GPU 56°C in the fixture.
        for number in ["54", "45", "56"] {
            let index = pieces
                .iter()
                .position(|piece| piece.run.as_ref().is_some_and(|run| run.text == number))
                .unwrap_or_else(|| panic!("missing temperature {number}"));
            let unit = pieces[index + 1].run.as_ref().expect("unit follows number");
            assert_eq!(unit.text, "°C");
            assert_eq!(pieces[index].run.as_ref().unwrap().tone, Tone::Value);
            assert_eq!(unit.tone, Tone::Muted);
        }
        // Every % and °C unit is muted while the number right before it is bright.
        for (index, piece) in pieces.iter().enumerate() {
            let Some(run) = piece.run.as_ref() else {
                continue;
            };
            if run.text == "%" || run.text == "°C" {
                assert_eq!(run.tone, Tone::Muted, "unit {} must be muted", run.text);
                let number = pieces[index - 1].run.as_ref().expect("number before unit");
                assert_eq!(number.tone, Tone::Value, "number before unit stays bright");
            }
        }
        // Hot temperatures switch only the number to the alert tone; °C stays muted.
        let mut hot = full_snapshot();
        hot.cpu_temp_c = Some(85);
        hot.disks[0].temp_c = Some(90);
        hot.gpu.temp_c = Some(95);
        let pieces = flatten(&parts(&hot), TIER_FULL);
        let alert: Vec<&str> = pieces
            .iter()
            .filter_map(|piece| piece.run.as_ref())
            .filter(|run| run.tone == Tone::Alert)
            .map(|run| run.text.as_str())
            .collect();
        assert_eq!(alert, vec!["85", "90", "95"]);
        for piece in &pieces {
            if piece
                .run
                .as_ref()
                .is_some_and(|run| run.text == "°C" || run.text == "%")
            {
                assert_eq!(piece.run.as_ref().unwrap().tone, Tone::Muted);
            }
        }
        // A missing temperature keeps the bright tone for its placeholder.
        let mut missing = full_snapshot();
        missing.cpu_temp_c = None;
        let pieces = flatten(&parts(&missing), TIER_FULL);
        let cpu_temp = pieces
            .iter()
            .filter_map(|piece| piece.run.as_ref())
            .skip_while(|run| run.text != "CPU温度 ")
            .nth(1)
            .expect("CPU temperature placeholder");
        assert_eq!(cpu_temp.text, "--");
        assert_eq!(cpu_temp.tone, Tone::Value);
    }

    #[test]
    fn compact_rates_use_one_decimal_and_fit_the_888_8_slot() {
        assert_eq!(fmt_rate_compact(2_284.0), "2.2K");
        assert_eq!(fmt_rate_compact(13_619.2), "13.3K");
        assert_eq!(fmt_rate_compact(8_410_000.0), "8.0M");
        assert_eq!(fmt_rate_compact(0.0), "0.0K");
        assert_eq!(fmt_rate_compact(150_000.0), "146.5K");
        assert_eq!(fmt_rate_compact(5_000_000_000.0), "4.7G");
        assert_eq!(fmt_rate_compact(1024.0 * 999.0), "999.0K");
        assert_eq!(fmt_rate_compact(1024.0 * 999.0 * 1.5), "1.5M");
        assert_eq!(fmt_rate_compact(1024.0 * 9.94), "9.9K");
        assert_eq!(fmt_rate_compact(1024.0 * 9.96), "10.0K");
        // Carry threshold: 999.94 K stays in K as 999.9, 999.95 K promotes.
        assert_eq!(fmt_rate_compact(1024.0 * 999.94), "999.9K");
        assert_eq!(fmt_rate_compact(1024.0 * 999.95), "1.0M");
        // No leading zeros: the number is not padded to 888.8 width, it is
        // only right-aligned inside the fixed slot.
        let (number, unit) = fmt_rate_parts(0.0);
        assert_eq!((number.as_str(), unit), ("0.0", "K"));
        // Every numeric part keeps exactly one decimal place and never exceeds
        // the fixed "888.8" slot.
        let slot = measure("888.8");
        for value in [
            0.0,
            1.0,
            2_284.0,
            9_000.0,
            13_619.2,
            150_000.0,
            500_000.0,
            1_000_000.0,
            8_410_000.0,
            500_000_000.0,
            5_000_000_000.0,
            9_999_999_999.0,
        ] {
            let (number, unit) = fmt_rate_parts(value);
            assert!(number.chars().count() <= 5, "{value} -> {number}{unit}");
            assert_eq!(
                number.split('.').nth(1).map(str::len),
                Some(1),
                "{value} -> {number}{unit} must keep one decimal place"
            );
            assert!(
                measure(&number) <= slot,
                "{value} -> {number}{unit} wider than 888.8"
            );
            assert!(["K", "M", "G", "T"].contains(&unit));
        }
    }

    #[test]
    fn changing_values_never_moves_labels_units_or_neighbouring_fields() {
        let mut low = full_snapshot();
        low.net.as_mut().unwrap().tx_bps = 0.0;
        low.net.as_mut().unwrap().rx_bps = 900.0;
        low.cpu_percent = Some(5.0);
        low.mem.as_mut().unwrap().percent = 4.0;
        low.disks[0].used_percent = 9.0;
        low.disks[0].temp_c = Some(9);
        low.gpu.util_percent = Some(3.0);
        low.gpu.temp_c = Some(9);
        low.cpu_temp_c = Some(9);

        let mut high = full_snapshot();
        high.net.as_mut().unwrap().tx_bps = 1_500_000.0;
        high.net.as_mut().unwrap().rx_bps = 999.0 * 1024.0;
        high.cpu_percent = Some(100.0);
        high.mem.as_mut().unwrap().percent = 100.0;
        high.disks[0].used_percent = 100.0;
        high.disks[0].temp_c = Some(100);
        high.gpu.util_percent = Some(100.0);
        high.gpu.temp_c = Some(100);
        high.cpu_temp_c = Some(100);

        let low_pieces = flatten(&parts(&low), TIER_FULL);
        let high_pieces = flatten(&parts(&high), TIER_FULL);
        assert_eq!(low_pieces.len(), high_pieces.len());
        // Same slots, identical widths, identical fixed text at every index.
        assert_eq!(widths(&low_pieces), widths(&high_pieces));
        for (a, b) in low_pieces.iter().zip(high_pieces.iter()) {
            assert_eq!(a.slot, b.slot);
            match (&a.run, &b.run) {
                (Some(left), Some(right)) => match a.slot {
                    Slot::Digits2 | Slot::Rate => {
                        assert!(left.text != right.text, "expected changing value");
                    }
                    Slot::Natural | Slot::Arrow | Slot::Fixed(_) | Slot::PrefixBadge(_) => {
                        assert_eq!(left.text, right.text, "label moved or changed");
                        assert_eq!(left.tone, right.tone);
                    }
                    // Units keep their slot width; the glyph itself may change
                    // (K → M), and the next field still starts at the same x.
                    Slot::Widest(_) => {}
                },
                (None, None) => {}
                other => panic!("optional slot presence changed: {other:?}"),
            }
        }
        // Every numeric slot is exactly as wide as its template: two digits
        // ("88") for percentages/temperatures, "888.8" for network rates.
        let digit_slot = measure("88");
        let rate_slot = measure("888.8");
        for piece in &low_pieces {
            match piece.slot {
                Slot::Digits2 => assert_eq!(piece_width(piece, &measure), digit_slot),
                Slot::Rate => assert_eq!(piece_width(piece, &measure), rate_slot),
                _ => {}
            }
        }
    }

    #[test]
    fn rate_slot_keeps_labels_and_units_fixed_from_zero_to_999_9() {
        // Values whose numeric text spans 0.0, 2.2, 13.6, 146.5 and 999.9: all
        // labels, units and neighbours keep the same start pixel.
        let values = [0.0, 2.2, 13.6, 146.5, 999.9];
        let mut reference: Option<(Vec<i32>, Vec<i32>)> = None;
        for value in values {
            let mut snapshot = full_snapshot();
            snapshot.net.as_mut().unwrap().tx_bps = value * 1024.0;
            snapshot.net.as_mut().unwrap().rx_bps = value * 1024.0;
            let pieces = flatten(&parts(&snapshot), TIER_FULL);
            let line = line_text(&pieces);
            assert!(
                line.contains(&format!("↑{value:.1}K ↓{value:.1}K")),
                "got {line}"
            );
            let starts = starts_x(&pieces);
            let slot_widths = widths(&pieces);
            match &reference {
                None => reference = Some((starts, slot_widths)),
                Some((reference_starts, reference_widths)) => {
                    assert_eq!(&starts, reference_starts, "a piece moved at {value}");
                    assert_eq!(&slot_widths, reference_widths);
                }
            }
        }
        // The rate slots are fixed "888.8" width.
        let snapshot = full_snapshot();
        let pieces = flatten(&parts(&snapshot), TIER_FULL);
        let rate_slots: Vec<&Piece> = pieces.iter().filter(|p| p.slot == Slot::Rate).collect();
        assert_eq!(rate_slots.len(), 2);
        for piece in rate_slots {
            assert_eq!(piece_width(piece, &measure), measure("888.8"));
        }
    }

    #[test]
    fn percentages_and_temperatures_cap_at_two_digits_and_keep_alert_tone() {
        let mut snapshot = full_snapshot();
        snapshot.cpu_percent = Some(100.0);
        snapshot.cpu_temp_c = Some(100);
        snapshot.mem.as_mut().unwrap().percent = 99.6;
        snapshot.disks[0].used_percent = 100.0;
        snapshot.disks[0].temp_c = Some(123);
        snapshot.gpu.util_percent = Some(100.0);
        snapshot.gpu.temp_c = Some(105);
        let pieces = flatten(&parts(&snapshot), TIER_FULL);
        let line = line_text(&pieces);
        assert!(line.contains("CPU 99%"), "got {line}");
        assert!(line.contains("CPU温度 99°C"), "got {line}");
        assert!(line.contains("MEM 99%"), "got {line}");
        assert!(line.contains("DISK 99% 99°C"), "got {line}");
        assert!(line.contains("GPU 99% 99°C"), "got {line}");
        assert!(!line.contains("100"), "three-digit value leaked: {line}");
        // High-load alert tone still comes from the raw snapshot values
        // (CPU 100, TEMP 100, MEM 99.6, DISK 100/123, GPU 100/105); only the
        // numbers turn alert, units stay muted.
        let alert: Vec<&str> = pieces
            .iter()
            .filter_map(|piece| piece.run.as_ref())
            .filter(|run| run.tone == Tone::Alert)
            .map(|run| run.text.as_str())
            .collect();
        assert_eq!(alert, vec!["99", "99", "99", "99", "99", "99", "99"]);
        // Direct cap boundaries: percentages round then clamp to 99, and
        // temperatures clamp to 0..=99 for the two-digit slot.
        assert_eq!(pct_number(Some(0.0)), "0");
        assert_eq!(pct_number(Some(98.6)), "99");
        assert_eq!(pct_number(Some(150.0)), "99");
        assert_eq!(temp_number(Some(-5)), "0");
        assert_eq!(temp_number(Some(0)), "0");
        assert_eq!(temp_number(Some(99)), "99");
        assert_eq!(temp_number(Some(120)), "99");
    }

    #[test]
    fn gpu_metric_span_matches_the_drawn_gpu_field() {
        let pieces = fit(&parts(&full_snapshot()), 1000, &measure);
        let (offset, width) =
            metric_span(&pieces, "GPU ", &measure).expect("GPU field is shown at full width");
        assert_eq!(offset, start_x_of(&pieces, "GPU "));
        assert_eq!(offset + width, pieces_width(&pieces, &measure));
        assert_eq!(
            width,
            measure("GPU ")
                + measure("88")
                + measure("%")
                + measure(" ")
                + measure("88")
                + measure("°C")
        );
        // A narrow tier (network + CPU + MEM) drops the GPU field: no hit span.
        let narrow = fit(&parts(&full_snapshot()), 350, &measure);
        assert!(!line_text(&narrow).contains("GPU"));
        assert_eq!(metric_span(&narrow, "GPU ", &measure), None);
        // Switched off in the per-item menu: also no hit span.
        let mut items = std::collections::BTreeMap::new();
        items.insert("gpu".to_owned(), false);
        let filtered = fit(
            &apply_item_switches(parts(&full_snapshot()), &items),
            1000,
            &measure,
        );
        assert_eq!(metric_span(&filtered, "GPU ", &measure), None);
    }

    #[test]
    fn gpu_detail_text_marks_selected_card_and_missing_readings() {
        let intel = GpuDetail {
            index: 0,
            name: "Intel(R) UHD Graphics 770".to_owned(),
            util_percent: Some(70.0),
            temp_c: None,
            is_selected: false,
        };
        let nvidia = GpuDetail {
            index: 1,
            name: "NVIDIA GeForce RTX 4070".to_owned(),
            util_percent: Some(5.0),
            temp_c: Some(52),
            is_selected: true,
        };
        assert_eq!(
            gpu_detail_text(&intel),
            (
                "GPU 1: Intel(R) UHD Graphics 770".to_owned(),
                "占用 70%    温度 --".to_owned()
            )
        );
        assert_eq!(
            gpu_detail_text(&nvidia),
            (
                "GPU 2: NVIDIA GeForce RTX 4070  [顶栏显示]".to_owned(),
                "占用 5%    温度 52°C".to_owned()
            )
        );
        // Missing utilisation and an unnamed adapter still render cleanly.
        let unknown = GpuDetail {
            index: 2,
            ..Default::default()
        };
        assert_eq!(
            gpu_detail_text(&unknown),
            (
                "GPU 3: 未知显卡".to_owned(),
                "占用 --    温度 --".to_owned()
            )
        );
    }

    #[test]
    fn missing_optional_values_keep_the_same_field_positions() {
        let with_values = full_snapshot();
        let mut without_temp = full_snapshot();
        without_temp.cpu_temp_c = None;
        without_temp.disks[0].temp_c = None;
        without_temp.gpu.temp_c = None;
        let a = flatten(&parts(&with_values), TIER_FULL);
        let b = flatten(&parts(&without_temp), TIER_FULL);
        assert_eq!(widths(&a), widths(&b));
        assert_eq!(start_x_of(&a, "GPU "), start_x_of(&b, "GPU "));
    }

    #[test]
    fn network_directions_can_be_shown_independently() {
        let snapshot = full_snapshot();
        let upload = line_text(&flatten(
            &parts_with_network_directions(&snapshot, true, true, false),
            TIER_NARROW,
        ));
        assert!(upload.starts_with("↑1.2M"), "got {upload}");
        assert!(!upload.contains('↓'), "got {upload}");

        let download = line_text(&flatten(
            &parts_with_network_directions(&snapshot, true, false, true),
            TIER_NARROW,
        ));
        assert!(download.starts_with("↓8.0M"), "got {download}");
        assert!(!download.contains('↑'), "got {download}");

        let master_off = line_text(&flatten(
            &parts_with_network_directions(&snapshot, false, true, true),
            TIER_NARROW,
        ));
        assert!(!master_off.contains('↑') && !master_off.contains('↓'));
    }

    #[test]
    fn unavailable_cpu_temperature_is_an_explicit_placeholder() {
        let mut snapshot = full_snapshot();
        snapshot.cpu_temp_c = None;
        let narrow = line_text(&flatten(&parts(&snapshot), TIER_NARROW));
        assert!(narrow.contains("CPU 12%"), "got {narrow}");
        assert!(!narrow.contains("CPU温度"), "got {narrow}");
        let line = line_text(&fit(&parts(&snapshot), 1000, &measure));
        assert!(line.contains("CPU温度 --°C"), "got {line}");
        snapshot.cpu_temp_c = Some(54);
        let line = line_text(&fit(&parts(&snapshot), 1000, &measure));
        assert!(line.contains("CPU温度 54°C"), "got {line}");
    }

    #[test]
    fn drive_labels_come_from_the_mount_point() {
        assert_eq!(drive_label("C:\\"), "C:");
        assert_eq!(drive_label("D:"), "D:");
        assert_eq!(drive_label("\\\\server\\share\\"), "\\\\server\\share");
    }

    #[test]
    fn topbar_fonts_scale_from_the_configured_base() {
        let default = topbar_fonts(13);
        assert_eq!(
            default,
            TopbarFonts {
                bar: 13,
                small: 12,
                monitor: 14,
                arrow: 18
            }
        );
        let small = topbar_fonts(10);
        assert_eq!(
            small,
            TopbarFonts {
                bar: 10,
                small: 9,
                monitor: 11,
                arrow: 15
            }
        );
        let large = topbar_fonts(16);
        assert_eq!(
            large,
            TopbarFonts {
                bar: 16,
                small: 15,
                monitor: 17,
                arrow: 20
            }
        );
        assert_eq!(topbar_fonts(99), large);
        assert_eq!(topbar_fonts(-5), small);
        // The arrow glyph stays inside the 28 DIP bar at every offered size.
        for base in TOPBAR_FONT_MIN..=TOPBAR_FONT_MAX {
            let fonts = topbar_fonts(base);
            assert!(fonts.arrow <= 20);
            assert!(fonts.monitor <= 17);
        }
    }

    #[test]
    fn topbar_geometry_widths_grow_with_the_font() {
        assert_eq!(topbar_clock_width(13, false, DateFormat::Dot, false), 138);
        assert_eq!(topbar_clock_width(13, true, DateFormat::Dot, false), 150);
        assert_eq!(version_slot_for_label(13, "v2.10.11"), 62);
        assert_eq!(version_slot_for_label(13, "v2.10.100"), 69);
        assert_eq!(
            topbar_version_slot(13),
            version_slot_for_label(13, crate::VERSION_LABEL)
        );
        assert!(
            topbar_version_slot(13) >= 48,
            "slot never shrinks below the old fixed width"
        );
        let mut previous = 0;
        for base in TOPBAR_FONT_MIN..=TOPBAR_FONT_MAX {
            assert!(topbar_clock_width(base, false, DateFormat::Dot, false) > previous);
            assert!(
                topbar_clock_width(base, true, DateFormat::Dot, false)
                    > topbar_clock_width(base, false, DateFormat::Dot, false)
            );
            previous = topbar_clock_width(base, false, DateFormat::Dot, false);
        }
        assert_eq!(
            topbar_clock_width(99, true, DateFormat::Dot, false),
            topbar_clock_width(16, true, DateFormat::Dot, false)
        );
        // Year formats add ~48 DIP at the default font; seconds add ~28 DIP.
        assert_eq!(
            topbar_clock_width(13, false, DateFormat::YmdZh, false)
                - topbar_clock_width(13, false, DateFormat::Dot, false),
            48
        );
        assert_eq!(
            topbar_clock_width(13, false, DateFormat::Dot, true)
                - topbar_clock_width(13, false, DateFormat::Dot, false),
            28
        );
        for base in TOPBAR_FONT_MIN..=TOPBAR_FONT_MAX {
            assert!(
                topbar_clock_width(base, true, DateFormat::YmdZh, true)
                    > topbar_clock_width(base, true, DateFormat::Zh, true)
            );
            assert!(
                topbar_clock_width(base, true, DateFormat::YmdSlash, false)
                    > topbar_clock_width(base, true, DateFormat::Slash, false)
            );
            assert!(
                topbar_clock_width(base, false, DateFormat::Dot, true)
                    > topbar_clock_width(base, false, DateFormat::Dot, false)
            );
        }
    }

    #[test]
    fn version_slot_fits_v21011_and_v210100_labels_without_ellipsis() {
        // v2.10.11: the old 48 DIP slot left only 40 DIP for the text; Segoe UI
        // 12 DIP `v2.10.11` is ~46 DIP wide, so DrawTextW ellipsized it to
        // `v2.10....`. The new slot reserves 8 DIP gap + measured allowance +
        // 4 DIP safety, so the full label always fits inside the text box.
        for base in TOPBAR_FONT_MIN..=TOPBAR_FONT_MAX {
            for label in ["v2.10.11", "v2.10.100"] {
                let slot = version_slot_for_label(base, label);
                let text_box = slot - 8;
                let needed = version_label_width_dip(base, label);
                assert!(
                    text_box >= needed + 4,
                    "base={base} label={label} text_box={text_box} needed={needed}"
                );
                // The conservative estimate itself covers the real Segoe UI
                // advance (≈0.52 em per letter/digit, ≈0.27 em per dot).
                let real_dip = {
                    let small = (base - 1).max(8);
                    label
                        .chars()
                        .map(|c| {
                            if c == '.' {
                                0.27 * small as f64
                            } else {
                                0.55 * small as f64
                            }
                        })
                        .sum::<f64>()
                };
                assert!(
                    f64::from(needed) >= real_dip,
                    "base={base} label={label} needed={needed} real_dip≈{real_dip:.1}"
                );
            }
        }
        // 8-char label at the default 13 DIP base: 62 DIP (was 48).
        assert_eq!(version_slot_for_label(13, "v2.10.11"), 62);
        assert_eq!(version_label_width_dip(13, "v2.10.11"), 50);
        assert!(
            version_label_width_dip(13, "v2.10.11") > 40,
            "old text box was 40 DIP"
        );
        assert_eq!(version_slot_for_label(13, "v2.10.100"), 69);
        // The live slot always uses the compile-time label.
        assert_eq!(
            topbar_version_slot(13),
            version_slot_for_label(13, crate::VERSION_LABEL)
        );
        assert_eq!(crate::VERSION_LABEL, "v2.10.36");
    }

    #[test]
    fn network_arrows_use_a_wide_fixed_slot() {
        let pieces = flatten(&parts(&full_snapshot()), TIER_NARROW);
        let arrows: Vec<Piece> = pieces
            .iter()
            .filter(|piece| piece.slot == Slot::Arrow)
            .cloned()
            .collect();
        assert_eq!(arrows.len(), 2);
        assert_eq!(arrows[0].run.as_ref().unwrap().text, "↑");
        assert_eq!(arrows[1].run.as_ref().unwrap().text, "↓");
        assert_eq!(
            widths(&arrows),
            vec![measure("↑"), measure("↑")],
            "both arrows reserve the same fixed width"
        );
        // The GDI slot is wider than the default arrow font is tall and grows
        // with the configured top-bar size (100% and 150% both scale from DIP).
        assert_eq!(topbar_arrow_slot(18), 16);
        assert_eq!(topbar_arrow_slot(20), 18);
        assert!(topbar_arrow_slot(20) > topbar_arrow_slot(18));
        // Changing the rate values never moves the arrows or following fields.
        let mut low = full_snapshot();
        low.net.as_mut().unwrap().tx_bps = 0.0;
        low.net.as_mut().unwrap().rx_bps = 0.0;
        assert_eq!(widths(&flatten(&parts(&low), TIER_NARROW)), widths(&pieces));
    }

    #[test]
    fn temperature_switches_are_independent_per_device() {
        use std::collections::BTreeMap;
        let all_on: BTreeMap<String, bool> = [
            "network",
            "cpu",
            "memory",
            "disk",
            "gpu",
            "cpuTemperature",
            "diskTemperature",
            "gpuTemperature",
        ]
        .into_iter()
        .map(|key| (key.to_owned(), true))
        .collect();
        let mut snapshot = full_snapshot();
        snapshot.cpu_temp_c = Some(54);
        let full = line_text(&fit(
            &apply_item_switches(parts(&snapshot), &all_on),
            1000,
            &measure,
        ));
        assert!(full.contains("CPU温度 54°C"), "{full}");
        assert!(full.contains("DISK 63% 45°C"), "{full}");
        assert!(full.contains("GPU 23% 56°C"), "{full}");

        let mut no_cpu_temp = all_on.clone();
        no_cpu_temp.insert("cpuTemperature".into(), false);
        let line = line_text(&fit(
            &apply_item_switches(parts(&snapshot), &no_cpu_temp),
            1000,
            &measure,
        ));
        assert!(!line.contains("CPU温度"), "{line}");
        assert!(line.contains("CPU 12%"), "CPU usage stays: {line}");
        assert!(
            line.contains("GPU 23% 56°C"),
            "other temperatures stay: {line}"
        );
        assert!(
            line.contains("DISK 63% 45°C"),
            "disk temperature stays: {line}"
        );

        let mut no_disk_temp = all_on.clone();
        no_disk_temp.insert("diskTemperature".into(), false);
        let line = line_text(&fit(
            &apply_item_switches(parts(&snapshot), &no_disk_temp),
            1000,
            &measure,
        ));
        assert!(line.contains("DISK 63%"), "disk usage stays: {line}");
        assert!(!line.contains("45°C"), "disk temperature hidden: {line}");
        assert!(
            line.contains("GPU 23% 56°C"),
            "GPU temperature stays: {line}"
        );

        let mut no_gpu_temp = all_on.clone();
        no_gpu_temp.insert("gpuTemperature".into(), false);
        let line = line_text(&fit(
            &apply_item_switches(parts(&snapshot), &no_gpu_temp),
            1000,
            &measure,
        ));
        assert!(line.contains("GPU 23%"), "GPU usage stays: {line}");
        assert!(!line.contains("56°C"), "GPU temperature hidden: {line}");
        assert!(
            line.contains("DISK 63% 45°C"),
            "disk temperature stays: {line}"
        );
        assert!(
            line.contains("CPU温度 54°C"),
            "CPU temperature stays: {line}"
        );

        let mut usage_only = all_on.clone();
        usage_only.insert("cpu".into(), false);
        let line = line_text(&fit(
            &apply_item_switches(parts(&snapshot), &usage_only),
            1000,
            &measure,
        ));
        assert!(!line.contains("CPU 12%"), "{line}");
        assert!(
            line.contains("CPU温度 54°C"),
            "CPU temperature switch is independent of usage: {line}"
        );
    }

    #[test]
    fn clock_pieces_keep_every_label_fixed_when_the_time_changes() {
        let display = ClockDisplay {
            visible: true,
            show_date: true,
            show_weekday: true,
            twelve_hour: true,
            date_format: DateFormat::Zh,
            show_seconds: false,
        };
        let morning = clock_pieces(
            &ClockInput {
                year: 2026,
                month: 1,
                day: 9,
                weekday: 1,
                hour: 8,
                minute: 5,
                second: 0,
            },
            &display,
        );
        let evening = clock_pieces(
            &ClockInput {
                year: 2026,
                month: 12,
                day: 31,
                weekday: 6,
                hour: 23,
                minute: 59,
                second: 0,
            },
            &display,
        );
        assert_eq!(widths(&morning), widths(&evening));
        const WEEKDAYS: [&str; 7] = ["周日", "周一", "周二", "周三", "周四", "周五", "周六"];
        for (a, b) in morning.iter().zip(evening.iter()) {
            assert_eq!(a.slot, b.slot);
            let left = a.run.as_ref().unwrap();
            let right = b.run.as_ref().unwrap();
            match a.slot {
                Slot::Digits2 => assert!(left.text != right.text, "expected changing digit"),
                Slot::Widest(_) => {
                    // AM/PM keeps its fixed slot width.
                    assert!(left.text != right.text);
                }
                Slot::Natural => {
                    if !(WEEKDAYS.contains(&left.text.as_str())
                        && WEEKDAYS.contains(&right.text.as_str()))
                    {
                        assert_eq!(left.text, right.text, "fixed label changed");
                    }
                }
                Slot::Rate => unreachable!("clock has no rate slot"),
                Slot::Arrow => unreachable!("clock has no arrow slot"),
                Slot::Fixed(_) => unreachable!("clock has no fixed slot"),
                Slot::PrefixBadge(_) => unreachable!("clock has no prefix badge slot"),
            }
        }
        assert_eq!(line_text(&morning), "1月9日 周一 08:05 AM");
        assert_eq!(line_text(&evening), "12月31日 周六 11:59 PM");
        // The two-digit slots are exactly as wide as "88".
        for piece in &morning {
            if piece.slot == Slot::Digits2 {
                assert_eq!(piece_width(piece, &measure), measure("88"));
            }
        }
    }

    #[test]
    fn date_formats_and_seconds_render_all_variants() {
        let input = ClockInput {
            year: 2026,
            month: 12,
            day: 18,
            weekday: 5,
            hour: 16,
            minute: 45,
            second: 8,
        };
        let display = |date_format, show_seconds| ClockDisplay {
            visible: true,
            show_date: true,
            show_weekday: false,
            twelve_hour: false,
            date_format,
            show_seconds,
        };
        assert_eq!(
            line_text(&clock_pieces(&input, &display(DateFormat::Dot, false))),
            "12.18 16:45"
        );
        assert_eq!(
            line_text(&clock_pieces(&input, &display(DateFormat::YmdDot, false))),
            "2026.12.18 16:45"
        );
        assert_eq!(
            line_text(&clock_pieces(&input, &display(DateFormat::Zh, false))),
            "12月18日 16:45"
        );
        assert_eq!(
            line_text(&clock_pieces(&input, &display(DateFormat::YmdZh, false))),
            "2026年12月18日 16:45"
        );
        assert_eq!(
            line_text(&clock_pieces(&input, &display(DateFormat::Slash, false))),
            "12/18 16:45"
        );
        assert_eq!(
            line_text(&clock_pieces(&input, &display(DateFormat::YmdSlash, false))),
            "2026/12/18 16:45"
        );
        assert_eq!(
            line_text(&clock_pieces(&input, &display(DateFormat::Dot, true))),
            "12.18 16:45:08"
        );
        assert_eq!(
            line_text(&clock_pieces(&input, &display(DateFormat::YmdZh, true))),
            "2026年12月18日 16:45:08"
        );
        let afternoon = ClockInput { hour: 16, ..input };
        let mut twelve = display(DateFormat::Dot, true);
        twelve.twelve_hour = true;
        assert_eq!(
            line_text(&clock_pieces(&afternoon, &twelve)),
            "12.18 04:45:08 PM"
        );
        // Single-digit month/day are zero-padded in dot/slash forms.
        let jan = ClockInput {
            month: 1,
            day: 9,
            hour: 4,
            minute: 5,
            second: 6,
            ..input
        };
        assert_eq!(
            line_text(&clock_pieces(&jan, &display(DateFormat::Dot, true))),
            "01.09 04:05:06"
        );
        assert_eq!(
            line_text(&clock_pieces(&jan, &display(DateFormat::Slash, false))),
            "01/09 04:05"
        );
        assert_eq!(
            line_text(&clock_pieces(&jan, &display(DateFormat::Zh, false))),
            "1月9日 04:05"
        );
        // Parsing and normalization.
        assert_eq!(normalize_date_format("YMD_ZH"), "ymd_zh");
        assert_eq!(normalize_date_format("slash"), "slash");
        assert_eq!(normalize_date_format("bogus"), "dot");
        assert_eq!(normalize_date_format(""), "dot");
        assert_eq!(DateFormat::parse("ymd_dot").has_year(), true);
        assert_eq!(DateFormat::parse("dot").has_year(), false);
        assert_eq!(DateFormat::parse("zh").code(), "zh");
    }

    #[test]
    fn centered_offset_centres_a_fixed_width_line_in_the_band() {
        // Exact centring when the leftover space is even.
        assert_eq!(centered_offset(335, 1535, 600), 635);
        assert_eq!(centered_offset(335, 1535, 600) - 335, 1535 - (635 + 600));
        // Odd leftover space: half a pixel rounds down, never past the band.
        assert_eq!(centered_offset(335, 1534, 600), 634);
        // The two gaps differ by at most one pixel.
        let start = centered_offset(335, 1534, 600);
        assert!((start - 335 - (1534 - start - 600)).abs() <= 1);
        // A line as wide as the band starts at the band's left edge.
        assert_eq!(centered_offset(335, 1535, 1200), 335);
        // A line wider than the band or a collapsed band never starts left of it.
        assert_eq!(centered_offset(335, 1535, 1500), 335);
        assert_eq!(centered_offset(500, 400, 100), 500);
        // The centred origin is constant across value changes because the fixed
        // slots keep the tier's total width unchanged.
        let mut low = full_snapshot();
        low.net.as_mut().unwrap().tx_bps = 0.0;
        low.net.as_mut().unwrap().rx_bps = 0.0;
        low.cpu_percent = Some(3.0);
        let full = full_snapshot();
        for snap in [&full, &low] {
            let pieces = fit(&parts(snap), 1000, &measure);
            let total = pieces_width(&pieces, &measure);
            assert_eq!(
                centered_offset(335, 1535, total),
                centered_offset(
                    335,
                    1535,
                    pieces_width(&fit(&parts(&full), 1000, &measure), &measure)
                )
            );
            assert!(centered_offset(335, 1535, total) >= 335);
            assert!(centered_offset(335, 1535, total) + total <= 1535);
        }
    }

    #[test]
    fn clock_respects_visibility_and_hour_format() {
        let input = ClockInput {
            year: 2026,
            month: 12,
            day: 18,
            weekday: 5,
            hour: 0,
            minute: 0,
            second: 0,
        };
        let hidden = clock_pieces(
            &input,
            &ClockDisplay {
                visible: false,
                show_date: true,
                show_weekday: true,
                twelve_hour: false,
                date_format: DateFormat::Dot,
                show_seconds: false,
            },
        );
        assert!(hidden.is_empty());
        let midnight12 = line_text(&clock_pieces(
            &input,
            &ClockDisplay {
                visible: true,
                show_date: false,
                show_weekday: false,
                twelve_hour: true,
                date_format: DateFormat::Dot,
                show_seconds: false,
            },
        ));
        assert_eq!(midnight12, "12:00 AM");
        let midnight24 = line_text(&clock_pieces(
            &input,
            &ClockDisplay {
                visible: true,
                show_date: false,
                show_weekday: false,
                twelve_hour: false,
                date_format: DateFormat::Dot,
                show_seconds: false,
            },
        ));
        assert_eq!(midnight24, "00:00");
        let date_only = line_text(&clock_pieces(
            &input,
            &ClockDisplay {
                visible: true,
                show_date: true,
                show_weekday: false,
                twelve_hour: false,
                date_format: DateFormat::Zh,
                show_seconds: false,
            },
        ));
        assert_eq!(date_only, "12月18日 00:00");
    }

    #[test]
    fn detailed_traffic_formats_rates_and_cumulative_bytes() {
        assert_eq!(fmt_rate_detail(1_240_000.0), "1.2M/s");
        assert_eq!(fmt_rate_detail(13_619.2), "13.3K/s");
        assert_eq!(fmt_rate_detail(150_000.0), "146.5K/s");
        assert_eq!(fmt_rate_detail(8_410_000.0), "8.0M/s");
        assert_eq!(fmt_rate_detail(0.0), "0.0K/s");
        assert_eq!(fmt_rate_detail(-5.0), "0.0K/s");
        assert_eq!(fmt_bytes(0), "0 B");
        assert_eq!(fmt_bytes(999), "999 B");
        assert_eq!(fmt_bytes(1024), "1.0 KB");
        assert_eq!(fmt_bytes(12_288), "12 KB");
        assert_eq!(fmt_bytes(1_288_490_188), "1.2 GB");
        assert_eq!(fmt_bytes(1_099_511_627_776), "1.0 TB");
    }

    #[test]
    fn disk_label_uses_disk_and_celsius_with_a_disk_metric_span() {
        let pieces = fit(&parts(&full_snapshot()), 1000, &measure);
        let line = line_text(&pieces);
        assert!(line.contains("DISK 63% 45°C"), "got {line}");
        assert!(!line.contains("C:63"), "old drive label leaked: {line}");
        assert!(line.contains("CPU温度 --°C"), "got {line}");
        assert!(line.contains("GPU 23% 56°C"), "got {line}");
        let (offset, width) =
            metric_span(&pieces, "DISK ", &measure).expect("DISK field is shown at full width");
        assert_eq!(offset, start_x_of(&pieces, "DISK "));
        assert_eq!(
            width,
            measure("DISK ")
                + measure("88")
                + measure("%")
                + measure(" ")
                + measure("88")
                + measure("°C")
        );
        // Picking the metric with the bilingual helper works for English too.
        assert_eq!(
            metric_span_any(&pieces, &["DISK ", "硬盘 "], &measure),
            Some((offset, width))
        );
        // Temperature units are muted even on the normal (non-alert) line.
        for (index, piece) in pieces.iter().enumerate() {
            let Some(run) = piece.run.as_ref() else {
                continue;
            };
            if run.text == "°C" || run.text == "%" {
                assert_eq!(run.tone, Tone::Muted, "unit {} must be muted", run.text);
                let number = pieces[index - 1].run.as_ref().expect("number before unit");
                assert_eq!(number.tone, Tone::Value);
            }
        }
        // A narrow tier drops the DISK field: no hit span for either language.
        let narrow = fit(&parts(&full_snapshot()), 350, &measure);
        assert_eq!(
            metric_span_any(&narrow, &["DISK ", "硬盘 "], &measure),
            None
        );
    }

    #[test]
    fn chinese_labels_and_hit_spans_follow_the_language_switch() {
        let zh = parts_with_lang(&full_snapshot(), true, true, true, LabelLang::Zh);
        let pieces = fit(&zh, 1000, &measure);
        let line = line_text(&pieces);
        assert!(line.contains("CPU 12%"), "got {line}");
        assert!(line.contains("CPU温度 --°C"), "got {line}");
        assert!(line.contains("内存 58%"), "got {line}");
        assert!(line.contains("硬盘 63% 45°C"), "got {line}");
        assert!(line.contains("显卡 23% 56°C"), "got {line}");
        assert!(!line.contains("MEM"), "got {line}");
        assert!(!line.contains("DISK"), "got {line}");
        assert!(!line.contains("GPU"), "got {line}");
        let disk_span =
            metric_span_any(&pieces, &["DISK ", "硬盘 "], &measure).expect("Chinese disk span");
        let gpu_span =
            metric_span_any(&pieces, &["GPU ", "显卡 "], &measure).expect("Chinese GPU span");
        assert_eq!(disk_span.0, start_x_of(&pieces, "硬盘 "));
        assert_eq!(gpu_span.0, start_x_of(&pieces, "显卡 "));
        assert_eq!(
            disk_span.1,
            measure("硬盘 ")
                + measure("88")
                + measure("%")
                + measure(" ")
                + measure("88")
                + measure("°C")
        );
        assert_eq!(
            gpu_span.1,
            measure("显卡 ")
                + measure("88")
                + measure("%")
                + measure(" ")
                + measure("88")
                + measure("°C")
        );
        // Per-item switches still recognize the Chinese labels.
        let mut items = std::collections::BTreeMap::new();
        items.insert("gpuTemperature".to_owned(), false);
        items.insert("disk".to_owned(), false);
        items.insert("memory".to_owned(), false);
        let filtered = fit(&apply_item_switches(zh.clone(), &items), 1000, &measure);
        let line = line_text(&filtered);
        assert!(line.contains("显卡 23%"), "got {line}");
        assert!(!line.contains("56°C"), "got {line}");
        assert!(!line.contains("硬盘"), "got {line}");
        assert!(!line.contains("内存"), "got {line}");
        assert_eq!(
            metric_span_any(&filtered, &["DISK ", "硬盘 "], &measure),
            None
        );
        // normalize_label_lang defaults to English and accepts zh.
        assert_eq!(normalize_label_lang("zh"), "zh");
        assert_eq!(normalize_label_lang(" ZH "), "zh");
        assert_eq!(normalize_label_lang("en"), "en");
        assert_eq!(normalize_label_lang("bogus"), "en");
        assert_eq!(normalize_label_lang(""), "en");
        assert_eq!(LabelLang::parse("zh"), LabelLang::Zh);
        assert_eq!(LabelLang::parse("nonsense"), LabelLang::En);
        assert_eq!(LabelLang::Zh.cpu(), "CPU ");
        assert_eq!(LabelLang::Zh.cpu_temp(), "CPU温度 ");
        assert_eq!(LabelLang::Zh.mem(), "内存 ");
        assert_eq!(LabelLang::Zh.disk(), "硬盘 ");
        assert_eq!(LabelLang::Zh.gpu(), "显卡 ");
        assert_eq!(LabelLang::En.mem(), "MEM ");
        assert_eq!(LabelLang::En.disk(), "DISK ");
        assert_eq!(LabelLang::En.gpu(), "GPU ");
    }

    #[test]
    fn per_item_labels_mix_languages_and_keep_hit_spans_and_switches() {
        // v2.9.9 (#5196): MEM in Chinese while GPU/DISK stay English, CPU stays CPU.
        let mixed = LabelLangs::parse("en", "en", "en", "zh");
        assert_eq!(mixed.cpu_label(), "CPU ");
        assert_eq!(mixed.mem_label(), "内存 ");
        assert_eq!(mixed.disk_label(), "DISK ");
        assert_eq!(mixed.gpu_label(), "GPU ");
        let parts = parts_with_label_langs(&full_snapshot(), true, true, true, mixed);
        let pieces = fit(&parts, 1000, &measure);
        let line = line_text(&pieces);
        assert!(line.contains("CPU 12%"), "got {line}");
        assert!(line.contains("内存 58%"), "got {line}");
        assert!(line.contains("DISK 63% 45°C"), "got {line}");
        assert!(line.contains("GPU 23% 56°C"), "got {line}");
        assert!(!line.contains("MEM"), "got {line}");
        assert!(!line.contains("硬盘"), "got {line}");
        assert!(!line.contains("显卡"), "got {line}");
        assert_eq!(
            metric_span_any(&pieces, &["DISK ", "硬盘 "], &measure).map(|span| span.0),
            Some(start_x_of(&pieces, "DISK "))
        );
        assert_eq!(
            metric_span_any(&pieces, &["GPU ", "显卡 "], &measure).map(|span| span.0),
            Some(start_x_of(&pieces, "GPU "))
        );
        // Per-item switches still match the mixed labels.
        let mut items = std::collections::BTreeMap::new();
        items.insert("memory".to_owned(), false);
        items.insert("diskTemperature".to_owned(), false);
        let filtered = fit(&apply_item_switches(parts.clone(), &items), 1000, &measure);
        let text = line_text(&filtered);
        assert!(!text.contains("内存"), "got {text}");
        assert!(text.contains("DISK 63%"), "got {text}");
        assert!(!text.contains("45°C"), "got {text}");
        assert!(text.contains("GPU 23% 56°C"), "got {text}");
        // Opposite mix: DISK/GPU Chinese, MEM English.
        let mixed2 = LabelLangs::parse("zh", "zh", "zh", "en");
        let pieces2 = fit(
            &parts_with_label_langs(&full_snapshot(), true, true, true, mixed2),
            1000,
            &measure,
        );
        let line2 = line_text(&pieces2);
        assert!(line2.contains("MEM 58%"), "got {line2}");
        assert!(line2.contains("硬盘 63% 45°C"), "got {line2}");
        assert!(line2.contains("显卡 23% 56°C"), "got {line2}");
        assert_eq!(
            metric_span_any(&pieces2, &["DISK ", "硬盘 "], &measure).map(|span| span.0),
            Some(start_x_of(&pieces2, "硬盘 "))
        );
        assert_eq!(LabelLang::Zh.code(), "zh");
        assert_eq!(LabelLang::En.code(), "en");
        assert_eq!(
            LabelLangs::uniform(LabelLang::Zh),
            LabelLangs::parse("zh", "zh", "zh", "zh")
        );
    }

    #[test]
    fn disk_detail_text_marks_selected_volume_and_missing_readings() {
        let selected = Volume {
            mount: "C:\\".to_owned(),
            name: "Samsung SSD 980 PRO 1TB".to_owned(),
            total_bytes: 512_000_000_000,
            free_bytes: 190_000_000_000,
            used_percent: 62.9,
            primary: true,
            temp_c: Some(45),
        };
        assert_eq!(
            disk_detail_text(&selected, true),
            (
                "C: Samsung SSD 980 PRO 1TB  [顶栏显示]".to_owned(),
                "已用 299.9 GB / 476.8 GB    占用 63%    温度 45°C".to_owned()
            )
        );
        assert_eq!(
            disk_detail_text(&selected, false),
            (
                "C: Samsung SSD 980 PRO 1TB".to_owned(),
                "已用 299.9 GB / 476.8 GB    占用 63%    温度 45°C".to_owned()
            )
        );
        // Unsupported temperature shows --, an unnamed volume falls back to 本地磁盘.
        let data = Volume {
            mount: "D:\\".to_owned(),
            name: "  ".to_owned(),
            total_bytes: 107_374_182_400,
            free_bytes: 21_474_836_480,
            used_percent: 80.0,
            primary: false,
            temp_c: None,
        };
        assert_eq!(
            disk_detail_text(&data, false),
            (
                "D: 本地磁盘".to_owned(),
                "已用 80.0 GB / 100.0 GB    占用 80%    温度 --".to_owned()
            )
        );
    }

    fn taskbar_left_client_geometry(geo: &TaskbarLeftGeometry) -> TaskbarLeftGeometry {
        TaskbarLeftGeometry {
            x: 0,
            y: 0,
            width: geo.width,
            height: geo.height,
            row1_y: 0,
            row1_h: geo.row1_h,
            row2_y: geo.row1_h,
            row2_h: geo.row2_h,
        }
    }

    fn sample_zone_titles() -> Vec<(u8, String)> {
        vec![
            (2, "软件".to_owned()),
            (3, "文档".to_owned()),
            (4, "工具".to_owned()),
            (5, "杂项".to_owned()),
        ]
    }

    fn client_geo(width: i32, height: i32) -> TaskbarLeftGeometry {
        TaskbarLeftGeometry {
            x: 0,
            y: 0,
            width,
            height,
            row1_y: 0,
            row1_h: height / 2,
            row2_y: height / 2,
            row2_h: height - height / 2,
        }
    }

    fn est_measure(text: &str, font_px: i32) -> i32 {
        taskbar_left_text_width_px(text, font_px)
    }

    fn scaled_row(base_width: i32, base_font: i32) -> impl Fn(i32) -> i32 {
        move |font: i32| {
            ((base_width as i64 * font.max(1) as i64 + (base_font.max(1) / 2) as i64)
                / base_font.max(1) as i64) as i32
        }
    }

    fn layout_a_est(
        geometry: &TaskbarLeftGeometry,
        dpi: u32,
        fonts: TaskbarLeftFonts,
        version: Option<&str>,
        zones: &[(u8, String)],
    ) -> TaskbarLeftPlan {
        taskbar_left_layout_a(geometry, dpi, fonts, version, zones, &est_measure)
    }

    #[allow(clippy::too_many_arguments)]
    fn layout_b_est(
        geometry: &TaskbarLeftGeometry,
        dpi: u32,
        fonts: TaskbarLeftFonts,
        version: Option<&str>,
        zones: &[(u8, String)],
        show_monitor: bool,
        row1_w: i32,
        row2_w: i32,
    ) -> TaskbarLeftPlan {
        let row1_at = scaled_row(row1_w, fonts.row1_px);
        let row2_at = scaled_row(row2_w, fonts.row2_px);
        let grid_at = move |f1: i32, f2: i32| -> i32 { row1_at(f1).max(row2_at(f2)) };
        taskbar_left_layout_b(
            geometry,
            dpi,
            fonts,
            version,
            zones,
            show_monitor,
            &grid_at,
            &est_measure,
        )
    }

    #[test]
    fn v21017_taskbar_left_geometry_clamps_to_blank_area_and_splits_two_rows() {
        // 2560×1440 taskbar at 150 % DPI: taskbar (0,1368)-(2560,1440), 72 px high.
        let taskbar = (0, 1368, 2560, 1440);
        let dpi = 144;
        let min_px = taskbar_dip_px(140, dpi);
        let desired = taskbar_dip_px(420, dpi);
        let geo = taskbar_left_geometry(taskbar, Some(900), desired, min_px, dpi).unwrap();
        assert_eq!(geo.x, 9);
        assert_eq!(geo.y, 1368);
        assert_eq!(geo.height, 72);
        assert_eq!(geo.width, desired);
        assert_eq!(geo.row1_h, 36);
        assert_eq!(geo.row2_y, 1404);
        assert_eq!(geo.row2_h, 36);
        assert!(geo.x + geo.width < 900, "must stay left of the icon band");
        let narrow = taskbar_left_geometry(taskbar, Some(260), desired, min_px, dpi).unwrap();
        assert!(narrow.width < desired);
        assert_eq!(narrow.width, 260 - 0 - 18);
        assert!(narrow.x + narrow.width < 260);
        assert!(taskbar_left_geometry(taskbar, Some(100), desired, min_px, dpi).is_none());
        let fallback = taskbar_left_geometry(taskbar, None, desired, min_px, dpi).unwrap();
        assert!(fallback.x + fallback.width <= 2560 * 32 / 100);
        assert!(taskbar_left_geometry(taskbar, None, desired, min_px, dpi).is_some());
        assert_eq!(
            taskbar_left_available_width(taskbar, Some(900), dpi),
            900 - 18
        );
        assert_eq!(
            taskbar_left_available_width(taskbar, Some(260), dpi),
            260 - 18
        );
        assert_eq!(
            taskbar_left_available_width(taskbar, None, dpi),
            2560 * 32 / 100 - 18
        );
        assert_eq!(
            taskbar_left_available_width((0, 0, 0, 0), Some(100), dpi),
            0
        );
        assert!(taskbar_left_geometry((0, 0, 0, 0), Some(100), desired, min_px, dpi).is_none());
    }

    #[test]
    fn v21019_layout_a_chips_are_vector_badges_with_same_source_hit_rects() {
        for dpi in [96u32, 144] {
            let taskbar = (0, 1368, 2560, 1440);
            let geo = taskbar_left_geometry(
                taskbar,
                Some(1200),
                taskbar_dip_px(640, dpi),
                taskbar_dip_px(140, dpi),
                dpi,
            )
            .unwrap();
            let client = taskbar_left_client_geometry(&geo);
            let fonts = taskbar_left_fonts(&client, dpi, 0, 0, 0, TaskbarLeftLayoutKind::Stacked);
            let zones = sample_zone_titles();
            let plan = layout_a_est(&client, dpi, fonts, Some("v2.10.18"), &zones);
            assert_eq!(plan.kind, TaskbarLeftLayoutKind::Stacked);
            assert_eq!(plan.buttons.len(), 4);
            assert_eq!(
                plan.buttons.iter().map(|b| b.block).collect::<Vec<_>>(),
                vec![2, 3, 4, 5]
            );
            let version = plan
                .version
                .as_ref()
                .expect("version label on the far left");
            assert_eq!(version.text, "v2.10.18");
            assert_eq!(version.rect.x, taskbar_dip_px(5, dpi));
            assert_eq!(version.rect.y, 0);
            assert_eq!(version.rect.h, client.row1_h);
            let gap = taskbar_dip_px(5, dpi);
            assert_eq!(plan.buttons[0].rect.x, version.rect.right() + gap);
            let mut last_right = 0;
            for button in &plan.buttons {
                assert_eq!(button.badge, button.block.to_string());
                assert!(!button.label.is_empty() && button.label.chars().count() <= 2);
                assert!(!button.big);
                assert_eq!(button.rect.y, 0);
                assert_eq!(button.rect.h, client.row1_h);
                assert!(button.rect.x >= 0 && button.rect.right() <= client.width);
                if last_right != 0 {
                    assert_eq!(button.rect.x, last_right + gap);
                }
                last_right = button.rect.right();
                // Badge and text boxes sit inside the clickable chip rect and never overlap.
                assert!(button.rect.x <= button.badge_rect.x);
                assert!(button.badge_rect.right() <= button.rect.right());
                assert!(!button.badge_rect.overlaps(&button.text_rect));
                assert!(button.text_rect.x >= button.badge_rect.right());
                assert!(button.text_rect.right() <= button.rect.right());
                // Hit test matches the painted rect (corners included, padded area counts).
                assert_eq!(
                    plan.hit(button.rect.x, button.rect.y),
                    Some(TaskbarLeftHit::Zone(button.block))
                );
                assert_eq!(
                    plan.hit(button.rect.right() - 1, button.rect.bottom() - 1),
                    Some(TaskbarLeftHit::Zone(button.block))
                );
                assert_eq!(
                    plan.hit(button.rect.x + button.rect.w / 2, button.rect.h / 2),
                    Some(TaskbarLeftHit::Zone(button.block))
                );
            }
            // The version label is its own hit target, never a zone; the right
            // padding and the whole bottom monitor row are not zone hits.
            assert_eq!(
                plan.hit(version.rect.x + version.rect.w / 2, version.rect.h / 2),
                Some(TaskbarLeftHit::Version)
            );
            assert_eq!(plan.hit(client.width - 1, 0), None);
            assert_eq!(plan.hit(plan.buttons[0].rect.x, client.height - 1), None);
            // Monitor band is the bottom row across the inner width in layout A.
            assert_eq!(plan.monitor_rows, 1);
            assert_eq!(plan.monitor.y, client.row2_y);
            assert_eq!(plan.monitor.h, client.row2_h);
            assert_eq!(plan.monitor.x, taskbar_dip_px(5, dpi));
        }
    }

    #[test]
    fn v21019_layout_a_truncates_narrow_widths_without_overlap_and_keeps_clicks() {
        let dpi = 96;
        let geo = taskbar_left_geometry((0, 1032, 1920, 1080), Some(180), 420, 140, dpi).unwrap();
        let client = taskbar_left_client_geometry(&geo);
        let fonts = taskbar_left_fonts(&client, dpi, 0, 0, 0, TaskbarLeftLayoutKind::Stacked);
        let zones = vec![
            (2, "软件与游戏".to_owned()),
            (3, "文档资料".to_owned()),
            (4, "常用工具".to_owned()),
            (5, "杂物".to_owned()),
        ];
        let plan = layout_a_est(&client, dpi, fonts, Some("v2.10.18"), &zones);
        assert_eq!(plan.buttons.len(), 4);
        let mut last_right = 0;
        for button in &plan.buttons {
            assert!(
                button.rect.x >= 0 && button.rect.right() <= client.width,
                "chip overflows: {:?}",
                button.rect
            );
            if last_right != 0 {
                assert!(button.rect.x >= last_right + 1, "chips overlap");
            }
            last_right = button.rect.right();
            let text_w = taskbar_left_text_width_px(&button.label, button.font_px);
            assert!(
                text_w <= button.text_rect.w.max(1)
                    || button.label.is_empty()
                    || button.text_rect.w == 0
            );
            assert!(
                text_w <= button.text_rect.w,
                "label {:?} wider than its box",
                button.label
            );
            assert_eq!(
                plan.hit(button.rect.x + button.rect.w / 2, button.rect.h / 2),
                Some(TaskbarLeftHit::Zone(button.block))
            );
        }
        // Long labels were graceful-clipped (ellipsis or fewer chars).
        assert!(!plan.buttons[0].label.starts_with("软件与游戏"));
        // Extreme minimum width (140 DIP at 100 %): chips shrink and stay inside.
        let tiny_client = client_geo(140, 48);
        let tiny_fonts =
            taskbar_left_fonts(&tiny_client, dpi, 0, 0, 0, TaskbarLeftLayoutKind::Stacked);
        let tiny = layout_a_est(&tiny_client, dpi, tiny_fonts, Some("v2.10.18"), &zones);
        let mut last_right = 0;
        for button in &tiny.buttons {
            assert!(
                button.rect.x >= 0 && button.rect.right() <= tiny_client.width,
                "tiny chip overflows"
            );
            assert!(button.rect.x >= last_right, "tiny chip overlaps");
            last_right = button.rect.right();
            assert_eq!(
                tiny.hit(button.rect.x + button.rect.w / 2, button.rect.h / 2),
                Some(TaskbarLeftHit::Zone(button.block))
            );
        }
        if let Some(version) = &tiny.version {
            assert!(version.rect.right() <= tiny_client.width);
        }
    }

    #[test]
    fn v21019_layout_a_respects_switched_off_items() {
        let dpi = 96;
        let client = client_geo(420, 48);
        let fonts = taskbar_left_fonts(&client, dpi, 0, 0, 0, TaskbarLeftLayoutKind::Stacked);
        let zones = sample_zone_titles();
        let version_only = layout_a_est(&client, dpi, fonts, Some("v2.10.18"), &[]);
        assert!(version_only.version.is_some());
        assert!(version_only.buttons.is_empty());
        assert_eq!(version_only.hit(300, 10), None);
        let zones_only = layout_a_est(&client, dpi, fonts, None, &zones);
        assert!(zones_only.version.is_none());
        assert_eq!(zones_only.buttons[0].rect.x, taskbar_dip_px(5, dpi));
        let empty = layout_a_est(&client, dpi, fonts, None, &[]);
        assert!(empty.version.is_none());
        assert!(empty.buttons.is_empty());
    }

    #[test]
    fn v21019_layout_b_big_buttons_fill_height_and_split_monitor_left() {
        for dpi in [96u32, 144] {
            let height = taskbar_dip_px(48, dpi);
            let client = client_geo(taskbar_dip_px(600, dpi), height);
            let fonts = taskbar_left_fonts(&client, dpi, 0, 0, 0, TaskbarLeftLayoutKind::Split);
            let zones = sample_zone_titles();
            let row_w = taskbar_dip_px(110, dpi);
            let plan = layout_b_est(
                &client,
                dpi,
                fonts,
                Some("v2.10.18"),
                &zones,
                true,
                row_w,
                row_w,
            );
            assert_eq!(plan.kind, TaskbarLeftLayoutKind::Split);
            assert_eq!(plan.monitor_rows, 2);
            assert_eq!(plan.buttons.len(), 4);
            let margin = taskbar_dip_px(TASKBAR_BIG_BUTTON_MARGIN_DIP, dpi);
            assert!(margin >= taskbar_dip_px(4, dpi) && margin <= taskbar_dip_px(6, dpi));
            let version = plan.version.as_ref().expect("version in layout B");
            assert_eq!(version.rect.x, taskbar_dip_px(6, dpi));
            assert_eq!(version.rect.h, height);
            let monitor = plan.monitor;
            assert_eq!(monitor.x, version.rect.right() + taskbar_dip_px(6, dpi));
            assert_eq!(monitor.y, 0);
            assert_eq!(monitor.h, height);
            assert!(monitor.w > 0);
            let mut last_right = 0;
            for button in &plan.buttons {
                assert!(button.big);
                assert_eq!(button.label.chars().count(), 2);
                assert_eq!(button.rect.y, margin);
                assert_eq!(
                    button.rect.h,
                    height - 2 * margin,
                    "big button fills the bar height"
                );
                assert!(
                    button.rect.x >= monitor.right() + taskbar_dip_px(6, dpi) - 1,
                    "dpi {dpi}: button x {} monitor right {} gap",
                    button.rect.x,
                    monitor.right()
                );
                assert!(button.rect.right() <= client.width);
                if last_right != 0 {
                    assert!(button.rect.x >= last_right);
                }
                last_right = button.rect.right();
                assert!(
                    button.font_px > plan.monitor_row2_font_px,
                    "big label larger than the monitor row font actually used"
                );
                let needed = taskbar_left_text_width_px(&button.label, button.font_px);
                if !button.label.is_empty() {
                    assert!(
                        needed <= button.text_rect.w + 2,
                        "big label overflows: {needed} vs {}",
                        button.text_rect.w
                    );
                }
                assert_eq!(
                    plan.hit(
                        button.rect.x + button.rect.w / 2,
                        button.rect.y + button.rect.h / 2
                    ),
                    Some(TaskbarLeftHit::Zone(button.block))
                );
                // The 5 DIP margin above/below is not clickable (no accidental hits).
                assert_eq!(plan.hit(button.rect.x + 2, 0), None);
            }
            // A wider bar shows vector badges beside the big labels.
            let wide_client = client_geo(taskbar_dip_px(900, dpi), height);
            let wide_fonts =
                taskbar_left_fonts(&wide_client, dpi, 0, 0, 0, TaskbarLeftLayoutKind::Split);
            let wide = layout_b_est(
                &wide_client,
                dpi,
                wide_fonts,
                Some("v2.10.18"),
                &zones,
                true,
                row_w,
                row_w,
            );
            assert!(
                wide.buttons.iter().any(|b| !b.badge.is_empty()),
                "wide layout B shows vector badges"
            );
            for button in &wide.buttons {
                if !button.badge.is_empty() {
                    assert_eq!(button.badge, button.block.to_string());
                    assert!(button.badge_rect.w > 0);
                    assert!(!button.badge_rect.overlaps(&button.text_rect));
                }
            }
        }
    }

    #[test]
    fn v21019_layout_b_narrow_and_switches_off_stay_inside_the_bar() {
        let dpi = 96;
        let client = client_geo(140, 48);
        let fonts = taskbar_left_fonts(&client, dpi, 0, 0, 0, TaskbarLeftLayoutKind::Split);
        let zones = sample_zone_titles();
        let row_w = 60;
        let plan = layout_b_est(
            &client,
            dpi,
            fonts,
            Some("v2.10.18"),
            &zones,
            true,
            row_w,
            row_w,
        );
        let mut last_right = 0;
        for button in &plan.buttons {
            assert!(
                button.rect.x >= 0 && button.rect.right() <= client.width,
                "overflow {:?}",
                button.rect
            );
            assert!(button.rect.x >= last_right);
            last_right = button.rect.right();
            assert_eq!(
                plan.hit(
                    button.rect.x + button.rect.w / 2,
                    button.rect.y + button.rect.h / 2
                ),
                Some(TaskbarLeftHit::Zone(button.block))
            );
        }
        assert!(plan.monitor.right() <= client.width);
        // zones off → all remaining width is monitor.
        let monitors_only = layout_b_est(&client, dpi, fonts, None, &[], true, row_w, row_w);
        assert!(monitors_only.buttons.is_empty());
        assert_eq!(monitors_only.monitor.x, taskbar_dip_px(6, dpi));
        assert_eq!(
            monitors_only.monitor.right(),
            client.width - taskbar_dip_px(6, dpi)
        );
        // monitor off → zones still laid out (no zero-width monitor gap issue).
        let zones_only = layout_b_est(&client, dpi, fonts, None, &zones, false, row_w, row_w);
        assert_eq!(zones_only.monitor.w, 0);
        assert_eq!(zones_only.buttons.len(), 4);
    }

    #[test]
    fn v21019_fonts_fill_the_row_height_at_every_dpi_and_layout() {
        // v2.10.23: automatic mode compensates the ~70 % cap-height ratio of
        // GDI fonts on monitor/version rows (118 % of the row height) and uses
        // 100 % of the row for CJK zone glyphs; text always fills the row.
        for dpi in [96u32, 120, 144, 168, 192] {
            for taskbar_dip in [40, 48, 60] {
                let height = taskbar_dip_px(taskbar_dip, dpi);
                let geo = client_geo(taskbar_dip_px(430, dpi), height);
                for kind in [TaskbarLeftLayoutKind::Stacked, TaskbarLeftLayoutKind::Split] {
                    let fonts = taskbar_left_fonts(&geo, dpi, 0, 0, 0, kind);
                    let row1_h = geo.row1_h;
                    let row2_h = geo.row2_h;
                    let cap1 = taskbar_auto_fill_px(row1_h, TASKBAR_FONT_CAP_FILL_PCT);
                    let cap2 = taskbar_auto_fill_px(row2_h, TASKBAR_FONT_CAP_FILL_PCT);
                    let zone1 = taskbar_auto_fill_px(row1_h, TASKBAR_ZONE_FONT_FILL_PCT);
                    let margin = taskbar_dip_px(TASKBAR_BIG_BUTTON_MARGIN_DIP, dpi).max(2);
                    let button_h = height - 2 * margin;
                    let cap_button = taskbar_auto_fill_px(button_h, TASKBAR_FONT_CAP_FILL_PCT);
                    match kind {
                        TaskbarLeftLayoutKind::Stacked => {
                            assert_eq!(fonts.row1_px, zone1);
                            assert_eq!(fonts.row2_px, cap2);
                            assert_eq!(fonts.version_px, cap1);
                        }
                        TaskbarLeftLayoutKind::Split => {
                            assert_eq!(fonts.row1_px, cap1);
                            assert_eq!(fonts.row2_px, cap2);
                            assert_eq!(fonts.version_px, cap_button);
                        }
                    }
                    assert_eq!(
                        fonts.big_px,
                        taskbar_auto_fill_px(button_h, TASKBAR_ZONE_FONT_FILL_PCT)
                    );
                    // Cap height (≈ 70 % of the EM font size) of the monitor
                    // font fills ≥ 80 % of the row without exceeding it.
                    for (cap_fill, row_h) in [(cap1, row1_h), (cap2, row2_h)] {
                        let cap_est = cap_fill * 70 / 100;
                        assert!(
                            cap_est >= row_h * 80 / 100,
                            "dpi {dpi} dip {taskbar_dip}: cap {cap_est} of row {row_h}"
                        );
                        assert!(
                            cap_est <= row_h,
                            "dpi {dpi} dip {taskbar_dip}: cap {cap_est} overflows row {row_h}"
                        );
                    }
                    let cap_fill = cap1;
                    let zone_fill = zone1;
                    // 72 px taskbar → 36 px row → 42 px EM (≈ 29 px cap).
                    if dpi == 144 && taskbar_dip == 48 {
                        assert_eq!(cap_fill, 42);
                        assert_eq!(zone_fill, 36);
                        if kind == TaskbarLeftLayoutKind::Split {
                            assert_eq!(fonts.row1_px, 42, "Split row1");
                        } else {
                            assert_eq!(fonts.row1_px, 36, "Stacked zone chip");
                            assert_eq!(fonts.row2_px, 42, "Stacked monitor row");
                        }
                    }
                    if dpi == 96 && taskbar_dip == 48 {
                        // 24 px row → 28 px EM (≈ 20 px cap = 83 %).
                        assert_eq!(cap_fill, 28);
                        assert_eq!(zone_fill, 24);
                    }
                }
            }
        }
    }

    #[test]
    fn v21019_palette_adapts_text_and_badge_colours_for_dark_and_light() {
        let dark = taskbar_left_palette(false);
        assert!(!dark.light);
        assert_eq!(dark.text, TASKBAR_TEXT_ON_DARK);
        assert_eq!(taskbar_colorref_rgb(dark.text), (0xed, 0xed, 0xed));
        let light = taskbar_left_palette(true);
        assert!(light.light);
        assert_eq!(light.text, 0x001A_1A1A);
        let luma = |(r, g, b): (u8, u8, u8)| {
            r as i32 * 299 / 1000 + g as i32 * 587 / 1000 + b as i32 * 114 / 1000
        };
        assert!(luma(taskbar_colorref_rgb(dark.text)) > 180);
        assert!(luma(taskbar_colorref_rgb(light.text)) < 60);
        for palette in [dark, light] {
            let (fill, border, digit) = taskbar_left_badge_colors(&palette, true);
            let (mfill, mborder, mdigit) = taskbar_left_badge_colors(&palette, false);
            assert_ne!(fill, border);
            assert_eq!(border, digit);
            assert_ne!(mfill, mborder);
            assert_eq!(mborder, taskbar_colorref_rgb(palette.badge_muted_border));
            // v2.10.26: badge glyphs use the full-contrast text colour.
            assert_eq!(mdigit, taskbar_colorref_rgb(palette.text));
            assert!((luma(mdigit) - luma(mfill)).abs() >= 100);
            // Badge digit contrasts with the badge fill.
            assert!((luma(digit) - luma(fill)).abs() >= 40);
            let (_, alpha_active) = taskbar_left_button_fill(&palette, true);
            let (_, alpha_muted) = taskbar_left_button_fill(&palette, false);
            assert!(alpha_active > alpha_muted && alpha_muted > 0);
        }
        assert!(!taskbar_left_is_light(None));
        assert!(!taskbar_left_is_light(Some(0)));
        assert!(taskbar_left_is_light(Some(1)));
    }

    #[test]
    fn v21019_canvas_background_is_alpha1_hit_testable_and_shapes_are_antialiased() {
        let mut canvas = TaskbarCanvas::new(64, 32);
        assert_eq!(canvas.pixels.len(), 64 * 32 * 4);
        // Every untouched pixel is exactly BGRA [0, 0, 0, 1] (alpha > 0 → no click-through).
        for y in 0..32 {
            for x in 0..64 {
                assert_eq!(
                    canvas.pixel(x, y),
                    [0, 0, 0, 1],
                    "background pixel ({x},{y})"
                );
            }
        }
        assert_eq!(canvas.min_alpha(), 1);
        // Rounded rect: solid interior, anti-aliased corner, transparent outside.
        canvas.fill_rounded_rect(10, 6, 20, 20, 5.0, (120, 90, 60), 230);
        let center = canvas.pixel(20, 16);
        assert_eq!(center[3], 230, "alpha = 230 over alpha-1 background");
        assert!(
            center[0] < center[1] && center[1] < center[2],
            "BGRA order: B<G<R {:?}",
            center
        );
        let corner = canvas.pixel(10, 6); // outside the rounded corner
        assert_eq!(
            corner,
            [0, 0, 0, 1],
            "rounded corner stays transparent (AA)"
        );
        // A pixel on the rounded edge is partially covered (0 < a < interior).
        let edge = canvas.pixel(11, 7);
        assert!(
            edge[3] > 1 && edge[3] < center[3],
            "corner AA coverage: {:?}",
            edge
        );
        // Alpha is never below 1 anywhere after drawing (no click-through hole).
        assert!(canvas.min_alpha() >= 1);
        // Triangle and mask blending work and stay opaque enough.
        canvas.fill_triangle((40, 4), (52, 4), (46, 16), (230, 230, 230), 255);
        assert_eq!(canvas.pixel(46, 8)[3], 255);
        let mask = vec![255u8; 4];
        canvas.blend_mask(54, 4, 2, 2, &mask, (255, 0, 0), 255);
        assert_eq!(canvas.pixel(55, 5), [0, 0, 255, 255]);
    }

    #[test]
    fn v21019_vector_badge_has_fill_border_digit_and_keeps_transparent_corners() {
        let palette = taskbar_left_palette(false);
        let mut canvas = TaskbarCanvas::new(40, 40);
        let rect = TaskbarLeftRect::new(4, 4, 32, 32);
        let mask = vec![255u8; 32 * 32];
        paint_taskbar_badge(&mut canvas, rect, &palette, true, &mask);
        // Center is the badge digit colour (mask=255) over the fill.
        let center = canvas.pixel(20, 20);
        let (_, _border, digit) = taskbar_left_badge_colors(&palette, true);
        assert_eq!(center[3], 255);
        assert_eq!(center[0], digit.2);
        assert_eq!(center[1], digit.1);
        assert_eq!(center[2], digit.0);
        assert_ne!(center, [0, 0, 0, 1]);
        // The extreme corner outside the rounded square remains background-ish.
        assert_eq!(canvas.pixel(4, 4), [0, 0, 0, 1]);
        // The ring pixel just inside the edge uses the border colour (blended).
        let ring = canvas.pixel(19, 4);
        assert!(ring[3] > 100);
        // Hidden zone badge uses muted colours, never the active fill.
        let mut muted = TaskbarCanvas::new(40, 40);
        paint_taskbar_badge(&mut muted, rect, &palette, false, &mask);
        let (mfill, _, mdigit) = taskbar_left_badge_colors(&palette, false);
        let mcenter = muted.pixel(20, 20);
        assert_eq!(
            [mcenter[2], mcenter[1], mcenter[0]],
            [mdigit.0, mdigit.1, mdigit.2]
        );
        assert_ne!(
            [mcenter[2], mcenter[1], mcenter[0]],
            [mfill.0, mfill.1, mfill.2]
        );
        // Big-button pill only blends translucent fill over opaque-alpha-1 bg.
        let mut pill = TaskbarCanvas::new(80, 48);
        paint_taskbar_button_pill(
            &mut pill,
            TaskbarLeftRect::new(4, 4, 72, 40),
            &palette,
            true,
        );
        let c = pill.pixel(40, 24);
        assert!(c[3] >= 15 && c[3] <= 25, "translucent pill alpha {:?}", c);
        assert!(c[0] > 0 && pill.pixel(0, 0) == [0, 0, 0, 1]);
    }

    #[test]
    fn v21019_split_monitor_rows_balances_at_a_separator() {
        let snapshot = full_snapshot();
        let parts = parts(&snapshot);
        let all_items: std::collections::BTreeMap<String, bool> = [
            "network",
            "networkUpload",
            "networkDownload",
            "cpu",
            "cpuTemperature",
            "memory",
            "gpu",
            "gpuTemperature",
        ]
        .into_iter()
        .map(|key| (key.to_owned(), true))
        .collect();
        let parts = apply_item_switches(parts, &all_items);
        let pieces = flatten(&parts, TIER_FULL);
        let total = pieces_width(&pieces, &measure);
        let fitted = fit(&parts, total, &measure);
        let (top, bottom) = split_monitor_rows(fitted.clone(), &measure);
        assert!(
            !top.is_empty() && !bottom.is_empty(),
            "expected a two-row split"
        );
        assert!(pieces_width(&top, &measure) <= total);
        assert!(pieces_width(&bottom, &measure) <= total);
        assert!(pieces_width(&top, &measure) + pieces_width(&bottom, &measure) <= total + 1);
        // No separator is left dangling at the end of the top row.
        assert!(!top.last().is_some_and(
            |p| p.slot == Slot::Natural && p.run.as_ref().is_some_and(|r| r.text == SEPARATOR)
        ));
        // Single metric → top only, bottom empty.
        let single = fit(&parts, pieces_width(&pieces[..1], &measure), &measure);
        let (t, b) = split_monitor_rows(single.clone(), &measure);
        assert_eq!(t.len(), single.len());
        assert!(b.is_empty());
    }

    #[test]
    fn v21018_taskbar_left_monitor_items_follow_taskbar_switches() {
        let snapshot = full_snapshot();
        let all_monitor: std::collections::BTreeMap<String, bool> = [
            ("cpu", true),
            ("memory", true),
            ("disk", true),
            ("gpu", true),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect();
        let make = |cpu: bool, gpu: bool, mem: bool, net: bool| {
            [
                ("version", true),
                ("zones", true),
                ("cpu", cpu),
                ("gpu", gpu),
                ("mem", mem),
                ("disk", mem),
                ("net", net),
                ("time", false),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect::<std::collections::BTreeMap<String, bool>>()
        };
        let items = taskbar_left_monitor_items(&make(false, false, false, false), &all_monitor);
        let kept = apply_item_switches(parts(&snapshot), &items);
        assert!(
            kept.is_empty(),
            "got {}",
            line_text(&fit(&kept, 1000, &measure))
        );
        let items = taskbar_left_monitor_items(&make(true, false, false, false), &all_monitor);
        let kept = apply_item_switches(parts(&snapshot), &items);
        let line = line_text(&fit(&kept, 1000, &measure));
        assert!(line.contains("CPU 12%"), "got {line}");
        assert!(!line.contains("MEM"), "got {line}");
        assert!(!line.contains("GPU"), "got {line}");
        assert!(!line.contains("DISK"), "got {line}");
        let items = taskbar_left_monitor_items(&make(false, false, false, true), &all_monitor);
        let kept = apply_item_switches(parts(&snapshot), &items);
        let line = line_text(&fit(&kept, 1000, &measure));
        assert!(line.contains('↑') && line.contains('↓'), "got {line}");
        assert!(!line.contains("CPU"), "got {line}");
        let items = taskbar_left_monitor_items(&make(true, true, true, true), &all_monitor);
        let kept = apply_item_switches(parts(&snapshot), &items);
        let line = line_text(&fit(&kept, 1000, &measure));
        assert!(line.contains("CPU 12%"), "got {line}");
        assert!(line.contains("MEM 58%"), "got {line}");
        assert!(line.contains("GPU 23%"), "got {line}");
        assert!(line.contains("DISK 63% 45°C"), "got {line}");
        assert_eq!(taskbar_left_time_text(18, 3, false), "18:03");
        assert_eq!(taskbar_left_time_text(0, 5, true), "12:05 AM");
        assert_eq!(taskbar_left_time_text(13, 7, true), "1:07 PM");
    }
    #[test]
    fn v21020_split_rows_resolve_and_every_switch_shows_or_hides_its_item() {
        use crate::config::ConfigDocument;
        let snapshot = full_snapshot();
        let langs = LabelLangs {
            cpu: LabelLang::En,
            disk: LabelLang::En,
            gpu: LabelLang::En,
            mem: LabelLang::En,
        };
        let build_rows = |document: &ConfigDocument| {
            let items = document.taskbar_left_items();
            let parts = taskbar_left_parts(&snapshot, &items, langs);
            let (row1, row2) = resolve_taskbar_split_rows(
                &document.taskbar_split_row1(),
                &document.taskbar_split_row2(),
                &items,
                &document.taskbar_item_order(),
            );
            let row1_pieces = split_row_pieces(&row1, &parts, Some("v2.10.20"), Some("18:03"));
            let row2_pieces = split_row_pieces(&row2, &parts, Some("v2.10.20"), Some("18:03"));
            (row1, row2, line_text(&row1_pieces), line_text(&row2_pieces))
        };
        let expected = |key: &str| -> &'static str {
            match key {
                "version" => "v2.10.20",
                "cpu" => "CPU 12%",
                "gpu" => "GPU 23% 56°C",
                "mem" => "MEM 58%",
                "disk" => "DISK 63% 45°C",
                "netUp" => "↑1.2M",
                "netDown" => "↓8.0M",
                "time" => "18:03",
                _ => "",
            }
        };
        // Defaults: cpu/gpu(/gpuTemp token) on row1, mem/disk/netUp/netDown on
        // row2; version standalone. v2.10.24: temperature is merged into its
        // device part (`GPU 23% 56°C`), never a separate column.
        let fresh = ConfigDocument::from_value(serde_json::json!({}));
        let (row1, row2, line1, line2) = build_rows(&fresh);
        assert_eq!(row1, vec!["cpu", "gpu", "gpuTemp"]);
        assert_eq!(row2, vec!["mem", "disk", "netUp", "netDown"]);
        assert!(
            line1.contains("CPU 12%")
                && line1.contains("GPU 23% 56°C")
                && !line1.contains("GPU温度"),
            "row1={line1}"
        );
        assert!(
            !line1.contains("MEM") && !line1.contains('↑'),
            "row1={line1}"
        );
        assert!(
            line2.contains("MEM 58%")
                && line2.contains("DISK 63% 45°C")
                && line2.contains('↑')
                && line2.contains('↓'),
            "row2={line2}"
        );
        assert!(
            !line2.contains("CPU") && !line2.contains("GPU"),
            "row2={line2}"
        );
        // Per-item: placing in a row shows it, unchecking the master switch
        // hides it completely (never shown in either row). Temperature keys
        // (`cpuTemp` / `gpuTemp`) are chips of their device pill, not columns.
        for key in [
            "version", "cpu", "gpu", "mem", "disk", "netUp", "netDown", "time",
        ] {
            let mut document = ConfigDocument::from_value(serde_json::json!({}));
            document.set_taskbar_split_row_item(1, key, true);
            let (row1, row2, line1, line2) = build_rows(&document);
            let needle = expected(key);
            assert!(row1.iter().any(|k| k == key), "row1 missing {key}");
            assert!(!row2.iter().any(|k| k == key), "row2 also has {key}");
            assert!(line1.contains(needle), "{key} shown row1: {line1}");
            assert!(!line2.contains(needle), "{key} must not show row2: {line2}");
            // Disable the master switch → hidden from both rows.
            document.set_taskbar_left_item(key, false);
            let (row1, row2, line1, line2) = build_rows(&document);
            assert!(!row1.iter().any(|k| k == key), "{key} still in row1");
            assert!(!row2.iter().any(|k| k == key), "{key} still in row2");
            assert!(!line1.contains(needle), "{key} still painted row1: {line1}");
            assert!(!line2.contains(needle), "{key} still painted row2: {line2}");
            // Unchecking the row checkbox also turns the switch off (except version).
            let mut document = ConfigDocument::from_value(serde_json::json!({}));
            document.set_taskbar_split_row_item(2, key, true);
            let (row1, row2, _, line2) = build_rows(&document);
            assert!(!row1.iter().any(|k| k == key));
            assert!(row2.iter().any(|k| k == key));
            assert!(line2.contains(needle), "{key} shown row2: {line2}");
            document.set_taskbar_split_row_item(2, key, false);
            let (row1, row2, line1, line2) = build_rows(&document);
            assert!(!row1.iter().any(|k| k == key) && !row2.iter().any(|k| k == key));
            assert!(!line1.contains(needle) && !line2.contains(needle));
        }
        // Legacy `net` token in hand-edited rows expands to both directions.
        let legacy = ConfigDocument::from_value(serde_json::json!({
            "taskbarSplitRow1": ["cpu"],
            "taskbarSplitRow2": ["mem", "net"]
        }));
        let (r1, r2) = resolve_taskbar_split_rows(
            &legacy.taskbar_split_row1(),
            &legacy.taskbar_split_row2(),
            &legacy.taskbar_left_items(),
            &legacy.taskbar_item_order(),
        );
        assert_eq!(r1, vec!["cpu"]);
        assert_eq!(r2, vec!["mem", "netUp", "netDown"]);
        // Master switch on for time lands in the default second row.
        let mut document = ConfigDocument::from_value(serde_json::json!({}));
        document.set_taskbar_left_item("time", true);
        let (row1, row2, line1, line2) = build_rows(&document);
        assert!(!row1.iter().any(|k| k == "time"));
        assert!(row2.iter().any(|k| k == "time"), "row2={row2:?}");
        assert!(line2.contains("18:03"), "line2={line2}");
        assert!(!line1.contains("18:03"), "line1={line1}");
        // Resolver itself filters a hand-edited config where a row lists a
        // switched-off key (unchecked never shows).
        let items: std::collections::BTreeMap<String, bool> = [
            ("version", false),
            ("cpu", true),
            ("cpuTemp", false),
            ("gpu", false),
            ("gpuTemp", true),
            ("mem", true),
            ("disk", true),
            ("netUp", false),
            ("netDown", false),
            ("time", true),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect();
        let (r1, r2) = resolve_taskbar_split_rows(
            &[
                "version".to_owned(),
                "cpu".to_owned(),
                "cpuTemp".to_owned(),
                "gpu".to_owned(),
            ],
            &["mem".to_owned(), "net".to_owned(), "time".to_owned()],
            &items,
            &document.taskbar_item_order(),
        );
        assert_eq!(r1, vec!["cpu"]);
        assert_eq!(r2, vec!["mem", "time"]);
    }

    #[test]
    fn v21020_layout_b_gives_monitor_rows_full_width_and_buttons_all_surplus() {
        for dpi in [96u32, 144] {
            let height = taskbar_dip_px(48, dpi);
            let zones = vec![
                (2, "系统工具".to_owned()),
                (3, "文档资料".to_owned()),
                (4, "常用工具".to_owned()),
                (5, "项目杂项".to_owned()),
            ];
            let probe = client_geo(taskbar_dip_px(1440, dpi), height);
            let fonts = taskbar_left_fonts(&probe, dpi, 0, 0, 0, TaskbarLeftLayoutKind::Split);
            let row1_w = taskbar_dip_px(190, dpi);
            let row2_w = taskbar_dip_px(140, dpi);
            let grid_at = {
                let r1 = scaled_row(row1_w, fonts.row1_px);
                let r2 = scaled_row(row2_w, fonts.row2_px);
                move |f1: i32, f2: i32| -> i32 { r1(f1).max(r2(f2)) }
            };
            let desired = taskbar_left_desired_width_px(
                TaskbarLeftLayoutKind::Split,
                height,
                probe.row1_h,
                dpi,
                fonts,
                Some("v2.10.20"),
                &zones,
                true,
                &grid_at,
                &est_measure,
            );
            let width = desired;
            let client = client_geo(width, height);
            let plan = taskbar_left_layout_b(
                &client,
                dpi,
                fonts,
                Some("v2.10.20"),
                &zones,
                true,
                &grid_at,
                &est_measure,
            );
            assert_eq!(plan.monitor_rows, 2);
            assert_eq!(
                plan.monitor_row1_font_px, fonts.row1_px,
                "ample width keeps the design row-1 font"
            );
            assert_eq!(
                plan.monitor_row2_font_px, fonts.row2_px,
                "ample width keeps the design row-2 font"
            );
            let pad = taskbar_dip_px(6, dpi);
            let monitor_pad = taskbar_dip_px(4, dpi);
            assert!(
                plan.monitor.w >= row1_w.max(row2_w) + TASKBAR_TEXT_SAFETY_PX + 2 * monitor_pad,
                "dpi {dpi}: monitor band {} must fit the wider row {row1_w}",
                plan.monitor.w
            );
            assert_eq!(plan.buttons.len(), 4, "no zone is dropped");
            let right = width - pad;
            let mut last_right = 0;
            for (button, (_, expected_label)) in plan.buttons.iter().zip(zones.iter()) {
                assert_eq!(
                    button.label, *expected_label,
                    "full zone name is never truncated at desired width"
                );
                assert_eq!(
                    button.font_px, fonts.big_px,
                    "design big font kept when width suffices"
                );
                need_le(
                    est_measure(&button.label, button.font_px) + TASKBAR_TEXT_SAFETY_PX,
                    button.text_rect.w,
                );
                assert!(
                    button.rect.x >= plan.monitor.right() + pad,
                    "gap after monitor band"
                );
                if last_right != 0 {
                    assert!(button.rect.x >= last_right + taskbar_dip_px(4, dpi) - 1);
                }
                last_right = button.rect.right();
                assert_eq!(
                    plan.hit(
                        button.rect.x + button.rect.w / 2,
                        button.rect.y + button.rect.h / 2
                    ),
                    Some(TaskbarLeftHit::Zone(button.block))
                );
            }
            assert_eq!(
                last_right, right,
                "desired width gives the buttons exactly their natural width"
            );
            // Full-label layout A chips too: desired width keeps every name whole.
            let probe_a = client_geo(taskbar_dip_px(1440, dpi), height);
            let fonts_a =
                taskbar_left_fonts(&probe_a, dpi, 0, 0, 0, TaskbarLeftLayoutKind::Stacked);
            let desired_a = taskbar_left_desired_width_px(
                TaskbarLeftLayoutKind::Stacked,
                height,
                probe_a.row1_h,
                dpi,
                fonts_a,
                Some("v2.10.20"),
                &zones,
                false,
                &|_, _| 0,
                &est_measure,
            );
            let client_a = client_geo(desired_a, height);
            let plan_a = taskbar_left_layout_a(
                &client_a,
                dpi,
                fonts_a,
                Some("v2.10.20"),
                &zones,
                &est_measure,
            );
            assert_eq!(plan_a.buttons.len(), 4);
            for (button, (_, expected_label)) in plan_a.buttons.iter().zip(zones.iter()) {
                assert_eq!(
                    button.label, *expected_label,
                    "layout A full chip not truncated at desired width"
                );
            }
        }
    }

    fn need_le(needed: i32, room: i32) {
        assert!(
            needed <= room,
            "label needs {needed}px but only {room}px available"
        );
    }

    #[test]
    fn v21020_layout_b_extreme_narrow_shrinks_gently_and_keeps_every_zone() {
        let dpi = 96;
        let client = client_geo(140, 48);
        let fonts = taskbar_left_fonts(&client, dpi, 0, 0, 0, TaskbarLeftLayoutKind::Split);
        let zones = vec![
            (2, "系统工具".to_owned()),
            (3, "文档资料".to_owned()),
            (4, "常用工具".to_owned()),
            (5, "项目杂项".to_owned()),
        ];
        let plan = layout_b_est(
            &client,
            dpi,
            fonts,
            Some("v2.10.20"),
            &zones,
            true,
            120,
            100,
        );
        assert_eq!(
            plan.buttons.len(),
            4,
            "every zone keeps a big button even when tiny"
        );
        assert!(plan.monitor_row2_font_px <= fonts.row2_px);
        assert!(
            plan.monitor_row2_font_px >= 6,
            "font shrinks gently, never disappears"
        );
        let mut last_right = 0;
        for button in &plan.buttons {
            assert!(
                button.rect.x >= 0 && button.rect.right() <= client.width,
                "overflow {:?}",
                button.rect
            );
            assert!(button.rect.x >= last_right, "buttons never overlap");
            assert!(
                !button.label.is_empty(),
                "a zone label is never silently lost"
            );
            assert!(button.font_px <= fonts.big_px);
            // The hit rectangle still covers the whole button.
            assert_eq!(
                plan.hit(
                    button.rect.x + button.rect.w / 2,
                    button.rect.y + button.rect.h / 2
                ),
                Some(TaskbarLeftHit::Zone(button.block))
            );
            last_right = button.rect.right();
        }
        assert!(plan.monitor.right() <= client.width);
        // No rows at all → monitor band collapses and buttons take the width.
        let no_rows = layout_b_est(&client, dpi, fonts, Some("v2.10.20"), &zones, true, 0, 0);
        assert_eq!(no_rows.monitor.w, 0);
        assert_eq!(no_rows.buttons.len(), 4);
        // Zones off: monitor takes every remaining pixel.
        let monitor_only = layout_b_est(&client, dpi, fonts, None, &[], true, 80, 60);
        assert!(monitor_only.buttons.is_empty());
        assert!(monitor_only.monitor.w >= 80);
        assert_eq!(monitor_only.monitor.x, taskbar_dip_px(6, dpi));
        assert_eq!(
            monitor_only.monitor.right(),
            client.width - taskbar_dip_px(6, dpi)
        );
    }

    #[test]
    fn v21020_taskbar_fonts_auto_and_explicit_sizes_clamp_to_row_height() {
        // v2.10.23: the three segment parameters are (version, monitor, zone).
        let dpi = 144;
        let height = taskbar_dip_px(48, dpi);
        let geo = client_geo(taskbar_dip_px(600, dpi), height);
        let auto = taskbar_left_fonts(&geo, dpi, 0, 0, 0, TaskbarLeftLayoutKind::Split);
        // 36 px row → 42 px monitor EM (cap-height fill); 56 px button →
        // 56 px zone EM and 66 px version EM.
        assert_eq!(auto.row1_px, 42);
        assert_eq!(auto.row2_px, 42);
        assert_eq!(auto.big_px, 56);
        assert_eq!(auto.version_px, 66);
        // Explicit monitor 16 DIP at 150 % = 24 px (smaller than the 42 px auto fill).
        let explicit = taskbar_left_fonts(&geo, dpi, 0, 16, 0, TaskbarLeftLayoutKind::Split);
        assert_eq!(explicit.row1_px, 24);
        assert_eq!(explicit.row2_px, 24);
        assert_eq!(explicit.big_px, 56);
        // Explicit zone 26 DIP = 39 px, clamped to the zone fill capacity (56 px).
        let zone = taskbar_left_fonts(&geo, dpi, 0, 0, 26, TaskbarLeftLayoutKind::Split);
        assert_eq!(zone.big_px, 39);
        assert!(zone.big_px <= height - 2 * taskbar_dip_px(TASKBAR_BIG_BUTTON_MARGIN_DIP, dpi));
        // Out-of-range values clamp to 10..=30 DIP and to the segment fill capacity.
        let huge = taskbar_left_fonts(&geo, dpi, 99, 99, 99, TaskbarLeftLayoutKind::Split);
        assert_eq!(
            huge.row1_px,
            taskbar_dip_px(crate::config::TASKBAR_SEGMENT_FONT_MAX, dpi).min(42)
        );
        assert!(huge.row2_px <= huge.row1_px);
        let tiny = taskbar_left_fonts(&geo, dpi, 1, 1, 1, TaskbarLeftLayoutKind::Split);
        assert_eq!(
            tiny.row1_px,
            taskbar_dip_px(crate::config::TASKBAR_SEGMENT_FONT_MIN, dpi)
        );
    }

    /// Realistic GDI-like advance widths at `lfHeight = -font_px` for
    /// Segoe UI + font-linked Microsoft YaHei: CJK ≈ 0.75 em, ASCII ≈ 0.58 em.
    /// Deliberately smaller than the old 1.0 em heuristic so any regression to
    /// estimate-based layout immediately truncates and fails these tests.
    fn gdi_like_measure(text: &str, font_px: i32) -> i32 {
        let units: f64 = text
            .chars()
            .map(|ch| if ch.is_ascii() { 0.58 } else { 0.75 })
            .sum();
        ((units * font_px.max(1) as f64).round() as i32).max(1)
    }

    #[test]
    fn v21021_full_and_two_char_zone_names_never_truncate_at_100_and_150_dpi() {
        for dpi in [96u32, 144] {
            let height = taskbar_dip_px(48, dpi);
            let probe = client_geo(taskbar_dip_px(1440, dpi), height);
            let fonts_a = taskbar_left_fonts(&probe, dpi, 0, 0, 0, TaskbarLeftLayoutKind::Stacked);
            let fonts_b = taskbar_left_fonts(&probe, dpi, 0, 0, 0, TaskbarLeftLayoutKind::Split);
            let cases: Vec<(Vec<String>, Vec<String>)> = vec![
                (
                    vec![
                        "系统工具".to_owned(),
                        "文档资料".to_owned(),
                        "常用软件".to_owned(),
                        "娱乐影音".to_owned(),
                    ],
                    vec![
                        "系统工具".to_owned(),
                        "文档资料".to_owned(),
                        "常用软件".to_owned(),
                        "娱乐影音".to_owned(),
                    ],
                ),
                (
                    vec![
                        "系统".to_owned(),
                        "文档".to_owned(),
                        "常用".to_owned(),
                        "娱乐".to_owned(),
                    ],
                    vec![
                        "系统".to_owned(),
                        "文档".to_owned(),
                        "常用".to_owned(),
                        "娱乐".to_owned(),
                    ],
                ),
            ];
            for (names, expected) in cases {
                let zones: Vec<(u8, String)> = (2u8..=5).zip(names.iter().cloned()).collect();
                // Layout A at exactly the desired width.
                let desired_a = taskbar_left_desired_width_px(
                    TaskbarLeftLayoutKind::Stacked,
                    height,
                    probe.row1_h,
                    dpi,
                    fonts_a,
                    Some("v2.10.21"),
                    &zones,
                    false,
                    &|_, _| 0,
                    &gdi_like_measure,
                );
                let client_a = client_geo(desired_a, height);
                let plan_a = taskbar_left_layout_a(
                    &client_a,
                    dpi,
                    fonts_a,
                    Some("v2.10.21"),
                    &zones,
                    &gdi_like_measure,
                );
                assert_eq!(plan_a.buttons.len(), 4);
                let version = plan_a.version.as_ref().expect("version label");
                assert!(
                    gdi_like_measure(&version.text, version.font_px) + TASKBAR_TEXT_SAFETY_PX
                        <= version.rect.w,
                    "dpi {dpi}: version label too narrow"
                );
                for (button, want) in plan_a.buttons.iter().zip(expected.iter()) {
                    assert_eq!(
                        &button.label, want,
                        "dpi {dpi} layout A label `{want}` was truncated: {:?}",
                        button.label
                    );
                    assert!(!button.label.contains('…'));
                    assert!(
                        gdi_like_measure(&button.label, button.font_px) + TASKBAR_TEXT_SAFETY_PX
                            <= button.text_rect.w,
                        "dpi {dpi} layout A `{want}` box {} lacks 4px safety over {}",
                        button.text_rect.w,
                        gdi_like_measure(&button.label, button.font_px)
                    );
                }
                let pad = taskbar_dip_px(5, dpi);
                assert_eq!(
                    plan_a.buttons.last().unwrap().rect.right(),
                    client_a.width - pad,
                    "desired width must exactly fill the row"
                );
                // Layout B at exactly the desired width.
                let base_row1_w = taskbar_dip_px(170, dpi);
                let base_row2_w = taskbar_dip_px(150, dpi);
                let grid_at = {
                    let r1 = scaled_row(base_row1_w, fonts_b.row1_px);
                    let r2 = scaled_row(base_row2_w, fonts_b.row2_px);
                    move |f1: i32, f2: i32| -> i32 { r1(f1).max(r2(f2)) }
                };
                let desired_b = taskbar_left_desired_width_px(
                    TaskbarLeftLayoutKind::Split,
                    height,
                    probe.row1_h,
                    dpi,
                    fonts_b,
                    Some("v2.10.21"),
                    &zones,
                    true,
                    &grid_at,
                    &gdi_like_measure,
                );
                let client_b = client_geo(desired_b, height);
                let plan_b = taskbar_left_layout_b(
                    &client_b,
                    dpi,
                    fonts_b,
                    Some("v2.10.21"),
                    &zones,
                    true,
                    &grid_at,
                    &gdi_like_measure,
                );
                assert_eq!(plan_b.buttons.len(), 4);
                assert_eq!(plan_b.monitor_row1_font_px, fonts_b.row1_px);
                assert_eq!(plan_b.monitor_row2_font_px, fonts_b.row2_px);
                for (button, want) in plan_b.buttons.iter().zip(expected.iter()) {
                    assert_eq!(
                        &button.label, want,
                        "dpi {dpi} layout B label `{want}` was truncated: {:?}",
                        button.label
                    );
                    assert!(!button.label.contains('…'));
                    assert!(
                        gdi_like_measure(&button.label, button.font_px) + TASKBAR_TEXT_SAFETY_PX
                            <= button.text_rect.w,
                        "dpi {dpi} layout B `{want}` box {} too narrow",
                        button.text_rect.w
                    );
                    assert_eq!(button.font_px, fonts_b.big_px);
                }
                assert_eq!(
                    plan_b.buttons.last().unwrap().rect.right(),
                    client_b.width - taskbar_dip_px(6, dpi),
                    "layout B desired width gives exactly the natural button width"
                );
            }
        }
    }

    #[test]
    fn v21021_truncation_keeps_a_label_that_fits_exactly_and_never_cuts_early() {
        // Exact equality (measured == max_px) is never truncated.
        let text = "系统工具";
        let width = gdi_like_measure(text, 28);
        assert_eq!(
            truncate_taskbar_label_measured(text, 28, width, &gdi_like_measure),
            text
        );
        assert_eq!(
            truncate_taskbar_label_measured(text, 28, width + 1, &gdi_like_measure),
            text
        );
        // One pixel short truncates gracefully with an ellipsis.
        let cut = truncate_taskbar_label_measured(text, 28, width - 1, &gdi_like_measure);
        assert!(cut.ends_with('…') && cut.chars().count() < text.chars().count());
    }

    #[test]
    fn v21023_three_font_segments_are_independent_and_auto_fills_each_height() {
        let dpi = 144;
        let height = taskbar_dip_px(48, dpi);
        let geo = client_geo(taskbar_dip_px(600, dpi), height);
        // Auto: monitor = cap-height fill of the row, zones = row fill,
        // version = cap fill of its own height depending on the layout.
        let auto = taskbar_left_fonts(&geo, dpi, 0, 0, 0, TaskbarLeftLayoutKind::Split);
        assert_eq!(auto.row1_px, 42);
        assert_eq!(auto.row2_px, 42);
        assert_eq!(auto.big_px, 56);
        assert_eq!(auto.version_px, 66);
        let auto_a = taskbar_left_fonts(&geo, dpi, 0, 0, 0, TaskbarLeftLayoutKind::Stacked);
        assert_eq!(auto_a.row1_px, 36, "layout A row 1 = zone chips");
        assert_eq!(auto_a.row2_px, 42, "layout A row 2 = monitor line");
        assert_eq!(auto_a.version_px, 42);
        // Explicit version / monitor / zone sizes are independent.
        let split = taskbar_left_fonts(&geo, dpi, 12, 18, 22, TaskbarLeftLayoutKind::Split);
        assert_eq!(split.version_px, 18);
        assert_eq!(split.row1_px, 27);
        assert_eq!(split.row2_px, 27);
        assert_eq!(split.big_px, 33);
        let stacked = taskbar_left_fonts(&geo, dpi, 12, 18, 22, TaskbarLeftLayoutKind::Stacked);
        assert_eq!(stacked.row1_px, 33, "zone chips use the zone size");
        assert_eq!(stacked.row2_px, 27, "monitor line uses the monitor size");
        // Explicit sizes clamp to 10..=30 DIP and to each segment's fill capacity.
        let low = taskbar_left_fonts(&geo, dpi, 1, 1, 999, TaskbarLeftLayoutKind::Split);
        assert_eq!(
            low.version_px,
            taskbar_dip_px(crate::config::TASKBAR_SEGMENT_FONT_MIN, dpi)
        );
        assert_eq!(
            low.row1_px,
            taskbar_dip_px(crate::config::TASKBAR_SEGMENT_FONT_MIN, dpi)
        );
        assert_eq!(
            low.big_px,
            taskbar_dip_px(crate::config::TASKBAR_SEGMENT_FONT_MAX, dpi).min(56)
        );
        // A 30 DIP explicit monitor size (45 px) exceeds the 36 px row fill
        // capacity (42 px) and clamps to 42 px, never beyond the auto fill.
        let high = taskbar_left_fonts(&geo, dpi, 0, 30, 0, TaskbarLeftLayoutKind::Split);
        assert_eq!(high.row1_px, 42);
        assert_eq!(high.row2_px, 42);
    }

    #[test]
    fn v21023_layout_b_uses_monitor_font_for_both_rows_and_sizes_band_by_grid() {
        let dpi = 144;
        let height = taskbar_dip_px(48, dpi);
        let client = client_geo(taskbar_dip_px(900, dpi), height);
        let fonts = taskbar_left_fonts(&client, dpi, 0, 12, 22, TaskbarLeftLayoutKind::Split);
        // monitor 12 DIP → 18 px on both rows; zone 22 DIP → 33 px buttons.
        assert_eq!(fonts.row1_px, 18);
        assert_eq!(fonts.row2_px, 18);
        assert_eq!(fonts.big_px, 33);
        let zones = vec![(2, "系统工具".to_owned())];
        let row1_at =
            |font: i32| gdi_like_measure("CPU 12%", font) + gdi_like_measure("GPU 23%", font);
        let row2_at = |font: i32| gdi_like_measure("↑1.2M ↓8.0M", font);
        let grid_at = move |f1: i32, f2: i32| -> i32 { row1_at(f1).max(row2_at(f2)) };
        let plan = taskbar_left_layout_b(
            &client,
            dpi,
            fonts,
            None,
            &zones,
            true,
            &grid_at,
            &gdi_like_measure,
        );
        assert_eq!(plan.monitor_row1_font_px, fonts.row1_px);
        assert_eq!(plan.monitor_row2_font_px, fonts.row2_px);
        let monitor_pad = taskbar_dip_px(4, dpi);
        let needed =
            grid_at(fonts.row1_px, fonts.row2_px) + TASKBAR_TEXT_SAFETY_PX + 2 * monitor_pad;
        assert!(
            plan.monitor.w >= needed,
            "monitor band {} must fit the grid width ({needed})",
            plan.monitor.w
        );
        assert_eq!(plan.buttons[0].label, "系统工具");
        let narrow = client_geo(taskbar_dip_px(500, dpi), height);
        let plan_narrow = taskbar_left_layout_b(
            &narrow,
            dpi,
            fonts,
            None,
            &zones,
            true,
            &grid_at,
            &gdi_like_measure,
        );
        assert!(plan_narrow.monitor_row1_font_px <= fonts.row1_px);
        assert!(plan_narrow.monitor_row2_font_px <= fonts.row2_px);
    }

    #[test]
    fn v21023_layout_b_monitor_columns_align_pixel_exact_across_both_rows() {
        let dpi = 144;
        let measure = |text: &str, font: i32| gdi_like_measure(text, font);
        let snapshot = full_snapshot();
        let langs = LabelLangs::uniform(LabelLang::En);
        let items: std::collections::BTreeMap<String, bool> = [
            "cpu", "cpuTemp", "gpu", "mem", "disk", "diskTemp", "netUp", "netDown",
        ]
        .into_iter()
        .map(|key| (key.to_owned(), true))
        .collect();
        let parts = taskbar_left_parts(&snapshot, &items, langs);
        let row1_tokens: Vec<String> = ["cpu", "gpu"].into_iter().map(str::to_owned).collect();
        let row2_tokens: Vec<String> = ["mem", "disk", "netUp"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        let row1 = split_row_columns(&row1_tokens, &parts, None, None);
        let row2 = split_row_columns(&row2_tokens, &parts, None, None);
        assert_eq!(row1.len(), 2);
        assert_eq!(row2.len(), 3);
        let layout = aligned_monitor_columns(&row1, &row2, 18, 18, 16, &measure);
        assert_eq!(layout.row1_x.len(), 2);
        assert_eq!(layout.row2_x.len(), 3);
        // Every shared column starts at the exact same pixel x in both rows.
        for index in 0..layout.row1_x.len().min(layout.row2_x.len()) {
            assert_eq!(
                layout.row1_x[index], layout.row2_x[index],
                "column {index} must align: row1 {:?} row2 {:?}",
                layout.row1_x, layout.row2_x
            );
        }
        // Column widths are the max of both rows, and columns are evenly gapped.
        let w = |col: &Vec<Piece>| -> i32 {
            col.iter()
                .map(|p| piece_width(p, &|t| measure(t, 18)))
                .sum()
        };
        for index in 0..layout.column_widths.len() {
            let w1 = row1.get(index).map(w).unwrap_or(0);
            let w2 = row2.get(index).map(w).unwrap_or(0);
            assert_eq!(layout.column_widths[index], w1.max(w2));
        }
        for index in 1..layout.row2_x.len() {
            assert_eq!(
                layout.row2_x[index],
                layout.row2_x[index - 1] + layout.column_widths[index - 1] + 16
            );
        }
        assert_eq!(
            layout.total_width,
            layout.column_widths.iter().sum::<i32>() + 16 * (layout.column_widths.len() as i32 - 1)
        );
        // A row with a wider font pushes the shared columns and column width.
        let mixed = aligned_monitor_columns(&row1, &row2, 30, 18, 16, &measure);
        for index in 0..2 {
            assert_eq!(mixed.row1_x[index], mixed.row2_x[index]);
        }
        assert!(mixed.column_widths[0] >= layout.column_widths[0]);
        assert!(mixed.total_width >= layout.total_width);
        // Fewer columns in row 1: common columns still align.
        let row1_single = split_row_columns(&row1_tokens[..1], &parts, None, None);
        let partial = aligned_monitor_columns(&row1_single, &row2, 18, 18, 16, &measure);
        assert_eq!(partial.row1_x.len(), 1);
        assert_eq!(partial.row1_x[0], partial.row2_x[0]);
        let _ = dpi;
    }

    #[test]
    fn v21023_ink_center_offset_centres_the_real_glyph_box() {
        // 36 px row, 42 px EM font: tm_ascent 34, tm_height 42 → DT_VCENTER
        // baseline sits at (36-42)/2 + 34 = 31; a 29 px cap (ink below 0) should
        // centre at baseline 32.5 → shift +1 or +2 px (never negative clipping).
        let shift = ink_center_offset(36, 34, 42, 29, 1);
        assert_eq!(shift, (36 + 29 - 1) / 2 - 31);
        assert!(shift >= 0);
        // CJK glyph (ink 25 above, 4 below on a 24 px row with 24 px EM):
        // centring pulls the glyph box into the row instead of clipping its top.
        let cjk = ink_center_offset(24, 20, 24, 17, 3);
        assert_eq!(cjk, (24 + 17 - 3) / 2 - 20);
        // Unknown ink box → no shift.
        assert_eq!(ink_center_offset(36, 34, 42, 0, 0), 0);
    }

    #[test]
    fn v21021_taskbar_left_parts_split_directions_and_temperatures_independently() {
        let mut snapshot = full_snapshot();
        snapshot.cpu_temp_c = Some(54);
        let langs = LabelLangs::uniform(LabelLang::En);
        let with = |pairs: &[(&str, bool)]| -> std::collections::BTreeMap<String, bool> {
            let mut map: std::collections::BTreeMap<String, bool> = [
                "netUp", "netDown", "cpu", "cpuTemp", "gpu", "gpuTemp", "mem",
            ]
            .into_iter()
            .map(|key| (key.to_owned(), true))
            .collect();
            for (key, value) in pairs {
                map.insert((*key).to_owned(), *value);
            }
            map
        };
        // Only netDown: only ↓ (no ↑).
        let only_down = taskbar_left_parts(&snapshot, &with(&[("netUp", false)]), langs);
        let text = line_text(
            &only_down
                .iter()
                .flat_map(|p| p.pieces.clone())
                .collect::<Vec<_>>(),
        );
        assert!(text.contains("↓8.0M"), "got {text}");
        assert!(!text.contains('↑'), "got {text}");
        // Only netUp: only ↑ (no ↓).
        let only_up = taskbar_left_parts(&snapshot, &with(&[("netDown", false)]), langs);
        let text = line_text(
            &only_up
                .iter()
                .flat_map(|p| p.pieces.clone())
                .collect::<Vec<_>>(),
        );
        assert!(text.contains("↑1.2M"), "got {text}");
        assert!(!text.contains('↓'), "got {text}");
        // v2.10.24: temperature follows the device percentage in the same cell.
        let all_on = taskbar_left_parts(&snapshot, &with(&[]), langs);
        let text = line_text(
            &all_on
                .iter()
                .flat_map(|p| p.pieces.clone())
                .collect::<Vec<_>>(),
        );
        assert!(text.contains("CPU 12% 54°C"), "got {text}");
        assert!(text.contains("GPU 23% 56°C"), "got {text}");
        assert!(text.contains("DISK 63% 45°C"), "got {text}");
        assert!(
            !text.contains("CPU温度") && !text.contains("GPU温度"),
            "got {text}"
        );
        // cpuTemp off → CPU % stays, its °C is trimmed.
        let no_cpu_temp = taskbar_left_parts(&snapshot, &with(&[("cpuTemp", false)]), langs);
        let text = line_text(
            &no_cpu_temp
                .iter()
                .flat_map(|p| p.pieces.clone())
                .collect::<Vec<_>>(),
        );
        assert!(text.contains("CPU 12%"), "got {text}");
        assert!(!text.contains("54°C"), "got {text}");
        assert!(text.contains("GPU 23% 56°C"), "got {text}");
        // gpuTemp off → GPU usage stays, its °C is trimmed.
        let no_gpu_temp = taskbar_left_parts(&snapshot, &with(&[("gpuTemp", false)]), langs);
        let text = line_text(
            &no_gpu_temp
                .iter()
                .flat_map(|p| p.pieces.clone())
                .collect::<Vec<_>>(),
        );
        assert!(text.contains("GPU 23%"), "got {text}");
        assert!(!text.contains("56°C"), "got {text}");
        assert!(!text.contains("GPU温度"), "got {text}");
        // Temperature never appears on its own: GPU usage off hides GPU incl. °C.
        let only_gpu_temp = taskbar_left_parts(
            &snapshot,
            &with(&[("gpu", false), ("gpuTemp", true)]),
            langs,
        );
        let text = line_text(
            &only_gpu_temp
                .iter()
                .flat_map(|p| p.pieces.clone())
                .collect::<Vec<_>>(),
        );
        assert!(!text.contains("GPU"), "got {text}");
        assert!(!text.contains("56°C"), "got {text}");
        // CPU usage off hides CPU incl. its temperature.
        let only_cpu_temp = taskbar_left_parts(
            &snapshot,
            &with(&[("cpu", false), ("cpuTemp", true)]),
            langs,
        );
        let text = line_text(
            &only_cpu_temp
                .iter()
                .flat_map(|p| p.pieces.clone())
                .collect::<Vec<_>>(),
        );
        assert!(!text.contains("CPU"), "got {text}");
        assert!(!text.contains("54°C"), "got {text}");
    }

    #[test]
    fn v21022_taskbar_item_order_and_short_labels_render_strictly_in_order() {
        let snapshot = full_snapshot();
        let items: std::collections::BTreeMap<String, bool> = [
            "version", "zones", "cpu", "cpuTemp", "gpu", "gpuTemp", "mem", "disk", "netUp",
            "netDown", "time",
        ]
        .into_iter()
        .map(|key| (key.to_owned(), true))
        .collect();
        let order: Vec<String> = [
            "time", "netDown", "disk", "gpuTemp", "gpu", "mem", "cpuTemp", "cpu", "version",
            "netUp",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        let langs = LabelLangs::uniform(LabelLang::Short);
        let mut parts = taskbar_left_parts_ordered(&snapshot, &items, langs, &order);
        parts.push(Part {
            tier: TIER_MEDIUM,
            pieces: vec![Piece::label("18:03", Tone::Value)],
            metric: "time",
        });
        parts.push(Part {
            tier: TIER_NARROW,
            pieces: vec![Piece::label("v2.10.22", Tone::Muted)],
            metric: "version",
        });
        let parts = order_taskbar_parts(parts, &order);
        let line = line_text(&full_line_pieces(&parts));
        let mut cursor = 0usize;
        for needle in [
            "18:03",
            "↓8.0M",
            "D 63% 45°C",
            "G 23% 56°C",
            "M 58%",
            "C 12%",
            "v2.10.22",
            "↑1.2M",
        ] {
            let found = line[cursor..]
                .find(needle)
                .unwrap_or_else(|| panic!("missing or out of order {needle:?} in {line:?}"));
            cursor += found + needle.len();
        }
        // Single-character labels come from the shared label functions (top bar
        // and taskbar use the exact same LabelLangs).
        let topbar = parts_with_label_langs(&snapshot, false, false, false, langs);
        let top_line = line_text(&full_line_pieces(&topbar));
        for needle in ["C 12%", "C° --°C", "M 58%", "D 63% 45°C", "G 23% 56°C"] {
            assert!(
                top_line.contains(needle),
                "short top-bar line {top_line:?} missing {needle:?}"
            );
        }
        assert_eq!(LabelLang::Short.cpu_temp(), "C° ");
        assert_eq!(LabelLang::Short.gpu_temp(), "G° ");
        // Switching back to full/2-character rows still honours the same order.
        let default_order: Vec<String> = crate::config::TASKBAR_ITEM_ORDER_DEFAULT
            .iter()
            .map(|key| (*key).to_owned())
            .collect();
        let (r1, r2) = resolve_taskbar_split_rows(
            &["cpu".to_owned(), "gpu".to_owned(), "gpuTemp".to_owned()],
            &[
                "mem".to_owned(),
                "disk".to_owned(),
                "netUp".to_owned(),
                "netDown".to_owned(),
            ],
            &items,
            &order,
        );
        // Row inner order follows `order` (netDown before disk before gpuTemp before gpu before cpu).
        assert_eq!(r1, vec!["gpuTemp", "gpu", "cpu"]);
        assert_eq!(r2, vec!["netDown", "disk", "mem", "netUp"]);
        let (dr1, _) = resolve_taskbar_split_rows(
            &["cpu".to_owned(), "gpu".to_owned(), "gpuTemp".to_owned()],
            &[],
            &items,
            &default_order,
        );
        assert_eq!(dr1, vec!["cpu", "gpu", "gpuTemp"]);
    }

    #[test]
    fn v21023_disk_temp_switch_is_independent_from_disk_usage() {
        use crate::config::ConfigDocument;
        let snapshot = full_snapshot();
        let langs = LabelLangs::uniform(LabelLang::En);
        let build = |doc: &ConfigDocument| -> String {
            let items = doc.taskbar_left_items();
            let parts =
                taskbar_left_parts_ordered(&snapshot, &items, langs, &doc.taskbar_item_order());
            line_text(&full_line_pieces(&parts))
        };
        // Default: disk on + diskTemp on (defaults to the disk switch) → °C shown.
        let fresh = ConfigDocument::from_value(serde_json::json!({}));
        assert!(fresh.taskbar_left_item("diskTemp"));
        let line = build(&fresh);
        assert!(line.contains("DISK 63% 45°C"), "line={line}");
        // disk=true, diskTemp=false → usage stays, no °C anywhere in the disk part.
        let mut no_temp = ConfigDocument::from_value(serde_json::json!({
            "taskbarLeftItems": { "disk": true, "diskTemp": false }
        }));
        assert!(no_temp.taskbar_left_item("disk"));
        assert!(!no_temp.taskbar_left_item("diskTemp"));
        let line = build(&no_temp);
        assert!(line.contains("DISK 63%"), "line={line}");
        assert!(
            !line.contains("45°C"),
            "diskTemp=false must hide disk °C: {line}"
        );
        assert!(line.contains("DISK 63%") && !line.contains("DISK 63% 45°C"));
        // disk=true, diskTemp=true explicit → back to the full reading.
        no_temp.set_taskbar_left_item("diskTemp", true);
        assert!(no_temp.taskbar_left_item("diskTemp"));
        let line = build(&no_temp);
        assert!(line.contains("DISK 63% 45°C"), "line={line}");
        // disk=false hides the part entirely even with diskTemp=true.
        no_temp.set_taskbar_left_item("disk", false);
        let line = build(&no_temp);
        assert!(!line.contains("DISK"), "line={line}");
        // Empty line: only disk + disk off → no disk reading at all.
        let line = line_text(&full_line_pieces(&taskbar_left_parts_ordered(
            &snapshot,
            &[("disk".to_owned(), false), ("diskTemp".to_owned(), true)]
                .into_iter()
                .collect(),
            langs,
            &no_temp.taskbar_item_order(),
        )));
        assert!(!line.contains("DISK"), "line={line}");
        let _ = &mut no_temp;
    }

    #[test]
    fn v21024_time_formats_fit_groups_and_monitor_cell_frame() {
        // All four taskbar time formats (v2.10.24).
        assert_eq!(taskbar_left_time_text_full(18, 3, 5, false, false), "18:03");
        assert_eq!(
            taskbar_left_time_text_full(18, 3, 5, false, true),
            "18:03:05"
        );
        assert_eq!(
            taskbar_left_time_text_full(0, 5, 9, true, false),
            "12:05 AM"
        );
        assert_eq!(
            taskbar_left_time_text_full(13, 7, 9, true, true),
            "1:07:09 PM"
        );
        assert_eq!(
            taskbar_left_time_text_full(12, 0, 0, true, true),
            "12:00:00 PM"
        );
        // fit_groups picks the same tier as fit and returns per-metric groups.
        let snapshot = full_snapshot();
        let all_parts = parts(&snapshot);
        let full_width = pieces_width(&flatten(&all_parts, TIER_FULL), &measure);
        let groups = fit_groups(&all_parts, full_width, &measure);
        let flat = fit(&all_parts, full_width, &measure);
        assert!(!groups.is_empty());
        assert_eq!(
            line_text(&flat).replace("  ", ""),
            groups
                .iter()
                .map(|(_, group)| line_text(group))
                .collect::<String>()
        );
        let narrow_width = pieces_width(&flatten(&all_parts, TIER_NARROW), &measure);
        let narrow_groups = fit_groups(&all_parts, narrow_width, &measure);
        assert!(narrow_groups
            .iter()
            .all(|(key, _)| key != "disk" && key != "gpu" && key != "cpuTemp"));
        assert!(fit_groups(&all_parts, 0, &measure).is_empty());
        // Slot::Fixed width is exact (used for 版本号 ↔ 时间 equal width).
        let fixed = Piece {
            run: Some(Run::new("x", Tone::Value)),
            slot: Slot::Fixed(123),
        };
        assert_eq!(piece_width(&fixed, &measure), 123);
        // Same-source monitor cell hit test.
        let geo = client_geo(400, 48);
        let fonts = taskbar_left_fonts(&geo, 96, 0, 0, 0, TaskbarLeftLayoutKind::Stacked);
        let mut plan = taskbar_left_layout_a(&geo, 96, fonts, None, &[], &est_measure);
        plan.monitor_cells.push(TaskbarLeftMonitorCell {
            key: "cpu".to_owned(),
            rect: TaskbarLeftRect::new(10, 30, 40, 14),
            row: 0,
        });
        plan.monitor_cells.push(TaskbarLeftMonitorCell {
            key: "time".to_owned(),
            rect: TaskbarLeftRect::new(60, 30, 40, 14),
            row: 0,
        });
        assert_eq!(
            plan.monitor_cell_at(20, 35).map(|cell| cell.key.as_str()),
            Some("cpu")
        );
        assert!(
            plan.monitor_cell_at(70, 35).is_none(),
            "time is not a monitor item"
        );
        assert!(plan.monitor_cell_at(200, 5).is_none());
    }

    #[test]
    fn v21025_monitor_prefix_badges_match_zone_badges_and_never_frame_values() {
        // Same 62 % row-height rule as the 2/3/4/5 zone number badges.
        assert_eq!(taskbar_badge_side(24), 14);
        assert_eq!(taskbar_badge_side(30), 18);
        assert_eq!(prefix_badge_font_px(14), 10);
        let geo = client_geo(900, 48);
        let fonts = taskbar_left_fonts(&geo, 96, 0, 0, 0, TaskbarLeftLayoutKind::Stacked);
        let zones = sample_zone_titles();
        let plan = taskbar_left_layout_a(&geo, 96, fonts, None, &zones, &est_measure);
        let zone_badge_side = plan.buttons[0].badge_rect.w;
        assert_eq!(zone_badge_side, taskbar_badge_side(geo.row1_h));
        let snapshot = full_snapshot();
        let items: std::collections::BTreeMap<String, bool> = [
            "version", "zones", "cpu", "cpuTemp", "gpu", "gpuTemp", "mem", "disk", "netUp",
            "netDown", "time",
        ]
        .into_iter()
        .map(|key| (key.to_owned(), true))
        .collect();
        let order: Vec<String> = crate::config::TASKBAR_ITEM_ORDER_DEFAULT
            .iter()
            .map(|key| (*key).to_owned())
            .collect();
        // Single-letter labels (`C` / `M` / `D` / `G`) and arrows (`↑` / `↓`)
        // get the exact square of the zone number badge.
        let langs = LabelLangs::uniform(LabelLang::Short);
        let mut parts = taskbar_left_parts_ordered(&snapshot, &items, langs, &order);
        apply_monitor_prefix_badges(&mut parts, zone_badge_side);
        let cpu = parts.iter().find(|part| part.metric == "cpu").unwrap();
        assert!(matches!(cpu.pieces[0].slot, Slot::PrefixBadge(side) if side == zone_badge_side));
        let (box_w, gap) = prefix_badge_geometry("C ", zone_badge_side, &measure);
        assert_eq!(box_w, zone_badge_side);
        assert_eq!(piece_width(&cpu.pieces[0], &measure), zone_badge_side + gap);
        // The percentage / temperature pieces after the badge are untouched:
        // no slot frames the whole cell any more.
        assert_eq!(cpu.pieces[1].slot, Slot::Digits2);
        assert_eq!(piece_width(&cpu.pieces[1], &measure), measure("88"));
        let up = parts.iter().find(|part| part.metric == "netUp").unwrap();
        assert_eq!(up.pieces[0].run.as_ref().unwrap().text, "↑");
        assert!(matches!(up.pieces[0].slot, Slot::PrefixBadge(side) if side == zone_badge_side));
        assert_eq!(
            prefix_badge_geometry("↑", zone_badge_side, &measure).0,
            zone_badge_side
        );
        // English `CPU ` / Chinese `内存 ` widen only to hold the prefix text
        // itself — strictly narrower than prefix + value + temperature.
        let langs_en = LabelLangs::uniform(LabelLang::En);
        let mut en_parts = taskbar_left_parts_ordered(&snapshot, &items, langs_en, &order);
        apply_monitor_prefix_badges(&mut en_parts, zone_badge_side);
        let cpu_en = en_parts.iter().find(|part| part.metric == "cpu").unwrap();
        let (en_box, en_gap) = prefix_badge_geometry("CPU ", zone_badge_side, &measure);
        assert!(en_box > zone_badge_side);
        assert_eq!(piece_width(&cpu_en.pieces[0], &measure), en_box + en_gap);
        let cell_w: i32 = cpu_en
            .pieces
            .iter()
            .map(|piece| piece_width(piece, &measure))
            .sum();
        assert!(en_box + en_gap < cell_w, "badge must not frame the values");
        let langs_zh = LabelLangs::uniform(LabelLang::Zh);
        let zh_parts = taskbar_left_parts_ordered(&snapshot, &items, langs_zh, &order);
        let mem = zh_parts.iter().find(|part| part.metric == "mem").unwrap();
        let (zh_box, _) = prefix_badge_geometry("内存 ", zone_badge_side, &measure);
        assert!(zh_box > zone_badge_side);
        assert_eq!(mem.pieces[0].run.as_ref().unwrap().text.trim(), "内存");
        // version / time are not monitor metrics and never get a badge.
        let mut extra = vec![Part {
            tier: TIER_NARROW,
            pieces: vec![Piece::label("v2.10.25", Tone::Muted)],
            metric: "version",
        }];
        apply_monitor_prefix_badges(&mut extra, zone_badge_side);
        assert_eq!(extra[0].pieces[0].slot, Slot::Natural);
        let mut column = vec![
            Piece::label("GPU ", Tone::Muted),
            Piece::number("23", Tone::Value),
        ];
        assert!(tag_prefix_badge(&mut column, zone_badge_side));
        assert!(matches!(column[0].slot, Slot::PrefixBadge(_)));
        assert_eq!(column[1].slot, Slot::Digits2);
        // Canvas: the prefix badge paints ONLY inside its own small box; the
        // untouched background stays alpha = 1 (never click-through).
        let mut canvas = TaskbarCanvas::new(160, 40);
        let palette = taskbar_left_palette(false);
        let badge = TaskbarLeftRect::new(8, 6, zone_badge_side, zone_badge_side);
        let mask = vec![255u8; (zone_badge_side * zone_badge_side) as usize];
        paint_taskbar_prefix_badge(&mut canvas, badge, &palette, &mask);
        assert_eq!(canvas.min_alpha(), 1);
        let mut inside = false;
        for y in 0..40 {
            for x in 0..160 {
                let px = canvas.pixel(x, y);
                let within =
                    x >= badge.x && x < badge.right() && y >= badge.y && y < badge.bottom();
                if within && px != TASKBAR_BG_BGRA {
                    inside = true;
                }
                if !within && px != TASKBAR_BG_BGRA {
                    panic!("prefix badge painted outside its box at ({x},{y})");
                }
            }
        }
        assert!(inside, "the badge box must be painted");
    }

    #[test]
    fn v21026_badge_scale_drives_zone_and_prefix_badges() {
        // 62 % stays the v2.10.25 default; the new scales widen/narrow both.
        assert_eq!(taskbar_badge_side_pct(48, 62), taskbar_badge_side(48));
        assert_eq!(taskbar_badge_side_pct(48, 46), 22);
        assert_eq!(taskbar_badge_side_pct(48, 78), 37);
        assert_eq!(taskbar_badge_side_pct(48, 92), 44);
        // Never exceeds the row minus 2 px, never below 8 px.
        assert_eq!(taskbar_badge_side_pct(10, 92), 8);
        assert_eq!(taskbar_badge_side_pct(48, 96), 46);
        let geo = client_geo(900, 48);
        let fonts_xl = taskbar_left_fonts_with_options(
            &geo,
            96,
            0,
            0,
            0,
            TaskbarLeftLayoutKind::Stacked,
            92,
            1,
        );
        let zones = sample_zone_titles();
        let plan_xl = taskbar_left_layout_a(&geo, 96, fonts_xl, None, &zones, &est_measure);
        assert_eq!(
            plan_xl.buttons[0].badge_rect.w,
            taskbar_badge_side_pct(geo.row1_h, 92)
        );
        let fonts_sm = taskbar_left_fonts_with_options(
            &geo,
            96,
            0,
            0,
            0,
            TaskbarLeftLayoutKind::Stacked,
            46,
            1,
        );
        let plan_sm = taskbar_left_layout_a(&geo, 96, fonts_sm, None, &zones, &est_measure);
        assert_eq!(
            plan_sm.buttons[0].badge_rect.w,
            taskbar_badge_side_pct(geo.row1_h, 46)
        );
        assert!(plan_xl.buttons[0].badge_rect.w > plan_sm.buttons[0].badge_rect.w);
        // Contrast uplift: muted badges use the full text colour and a
        // brighter ring on dark, darker ring on light.
        let dark = taskbar_left_palette(false);
        let (_, dark_border, dark_digit) = taskbar_left_badge_colors(&dark, false);
        assert_eq!(dark_digit, taskbar_colorref_rgb(dark.text));
        assert!(dark_border.0 > 110 && dark_border.1 > 110 && dark_border.2 > 110);
        let light = taskbar_left_palette(true);
        let (_, light_border, light_digit) = taskbar_left_badge_colors(&light, false);
        assert_eq!(light_digit, taskbar_colorref_rgb(light.text));
        assert!(light_border.0 < 110 && light_border.1 < 110 && light_border.2 < 110);
        // Canvas fill_solid produces opaque premultiplied pixels.
        let mut canvas = TaskbarCanvas::new(4, 3);
        canvas.fill_solid((32, 32, 32));
        assert_eq!(canvas.pixel(1, 1), [32, 32, 32, 255]);
        assert_eq!(canvas.min_alpha(), 255);
    }

    #[test]
    fn v21026_split_layout_supports_two_zone_rows_with_shared_hit_rects() {
        let geo = client_geo(1100, 48);
        let fonts =
            taskbar_left_fonts_with_options(&geo, 96, 0, 0, 0, TaskbarLeftLayoutKind::Split, 62, 2);
        let zones = sample_zone_titles();
        let grid = |_f1: i32, _f2: i32| 260;
        let monitor_on = true;
        let plan = taskbar_left_layout_b(
            &geo,
            96,
            fonts,
            Some("v2.10.26"),
            &zones,
            monitor_on,
            &grid,
            &est_measure,
        );
        assert_eq!(plan.buttons.len(), 4);
        // Top row: 2, 3; bottom row: 4, 5 — two distinct rows, non-overlapping.
        let top: Vec<&TaskbarLeftButton> = plan
            .buttons
            .iter()
            .filter(|b| b.rect.y < geo.row2_y)
            .collect();
        let bottom: Vec<&TaskbarLeftButton> = plan
            .buttons
            .iter()
            .filter(|b| b.rect.y >= geo.row2_y)
            .collect();
        assert_eq!(top.len(), 2);
        assert_eq!(bottom.len(), 2);
        assert_eq!((top[0].block, top[1].block), (2, 3));
        assert_eq!((bottom[0].block, bottom[1].block), (4, 5));
        assert_eq!(bottom[0].rect.x, top[0].rect.x);
        assert!(top[0].rect.right() <= top[1].rect.x);
        assert!(top[0].badge_rect.w <= top[0].rect.h);
        // Hit-testing uses the exact same plan rects.
        let cx = |b: &TaskbarLeftButton| (b.rect.x + b.rect.w / 2, b.rect.y + b.rect.h / 2);
        for button in &plan.buttons {
            let (x, y) = cx(button);
            assert_eq!(plan.hit(x, y), Some(TaskbarLeftHit::Zone(button.block)));
        }
        // Single-row mode still puts all four zones in one full-height row.
        let fonts1 =
            taskbar_left_fonts_with_options(&geo, 96, 0, 0, 0, TaskbarLeftLayoutKind::Split, 62, 1);
        let plan1 = taskbar_left_layout_b(
            &geo,
            96,
            fonts1,
            Some("v2.10.26"),
            &zones,
            monitor_on,
            &grid,
            &est_measure,
        );
        assert_eq!(plan1.buttons.len(), 4);
        assert!(plan1
            .buttons
            .iter()
            .all(|b| b.rect.y == plan1.buttons[0].rect.y));
    }

    // v2.10.35: taskbar-embedding geometry helpers (before/after numbers).
    #[test]
    fn v21035_embed_child_rect_maps_taskbar_screen_rect_into_tray_client_coords() {
        // 2560x1600 @150%: taskbar top=1528, height=72, left margin 6 DIP=9 px.
        let geo = TaskbarLeftGeometry {
            x: 9,
            y: 1528,
            width: 520,
            height: 72,
            row1_y: 1528,
            row1_h: 36,
            row2_y: 1564,
            row2_h: 36,
        };
        assert_eq!(taskbar_embed_child_rect((0, 0), &geo), (9, 1528, 520, 72));
        // A non-zero tray client origin subtracts cleanly.
        assert_eq!(taskbar_embed_child_rect((0, 1528), &geo), (9, 0, 520, 72));
        assert_eq!(taskbar_embed_child_rect((4, 2), &geo), (5, 1526, 520, 72));
        // Sanity: the real geometry helper at 150% DPI yields height 72 (48 DIP),
        // margin 9 px (6 DIP) and y == taskbar top (no vertical gap DIP or px).
        let taskbar = (0, 1528, 2560, 1600);
        let geo2 = taskbar_left_geometry(taskbar, Some(900), 500, 210, 144).unwrap();
        assert_eq!((geo2.x, geo2.y, geo2.height), (9, 1528, 72));
        assert_eq!(geo2.y + geo2.height, taskbar.3);
    }

    #[test]
    fn v21035_resolve_layout_bottom_closes_zone_gap_and_never_shrinks() {
        // Normal 150%: work-area bottom == taskbar top -> unchanged.
        assert_eq!(resolve_layout_bottom(1528, Some(1528)), 1528);
        // Stale/short work area (10 px gap above taskbar) -> extended to taskbar top.
        assert_eq!(resolve_layout_bottom(1518, Some(1528)), 1528);
        // Auto-hidden taskbar: work area is the full screen height -> never shrinks.
        assert_eq!(resolve_layout_bottom(1600, Some(1598)), 1600);
        // No usable taskbar top -> unchanged.
        assert_eq!(resolve_layout_bottom(1528, None), 1528);
        assert_eq!(resolve_layout_bottom(1528, Some(0)), 1528);
    }

    #[test]
    fn v21035_panel_occlusion_uses_only_visible_overlapping_siblings_above() {
        let panel = (9, 1528, 529, 1600);
        // Content bridge spanning the whole taskbar and visible -> occludes.
        assert!(taskbar_panel_occluded(
            panel,
            &[(true, (0, 1528, 2560, 1600))]
        ));
        // Hidden bridge or non-overlapping sibling (tray right side) -> no occlusion.
        assert!(!taskbar_panel_occluded(
            panel,
            &[(false, (0, 1528, 2560, 1600))]
        ));
        assert!(!taskbar_panel_occluded(
            panel,
            &[(true, (1900, 1528, 2560, 1600))]
        ));
        assert!(!taskbar_panel_occluded(panel, &[]));
        // Partially overlapping sibling above -> occludes.
        assert!(taskbar_panel_occluded(
            panel,
            &[(true, (400, 1528, 800, 1600))]
        ));
    }

    // v2.10.36: above-taskbar popup anchor y calculation (150% DPI baseline:
    // gap=6 DIP -> 9 px, margin=8 DIP -> 12 px, taskbar/panel top=1368 px).
    #[test]
    fn v21036_popup_anchor_uses_embedded_panel_top_and_ignores_hidden_anchor() {
        let (top, y) = resolve_above_taskbar_popup_y(
            true,
            Some(1368),
            Some(0), // hidden top-level anchor rect top ≈ 0 must be ignored
            Some(1360),
            42,
            318,
            9,
            12,
        );
        assert_eq!(top, 1368);
        assert_eq!(y, 1368 - 318 - 9);
    }

    #[test]
    fn v21036_popup_anchor_uses_anchor_top_in_floating_fallback_mode() {
        let (top, y) = resolve_above_taskbar_popup_y(
            false,
            None,
            Some(1368), // visible floating status bar
            Some(1360),
            42,
            318,
            9,
            12,
        );
        assert_eq!(top, 1368);
        assert_eq!(y, 1368 - 318 - 9);
    }

    #[test]
    fn v21036_popup_anchor_falls_back_to_probe_then_legacy_bar_height() {
        // Embedded panel missing -> probe taskbar top.
        let (top, y) = resolve_above_taskbar_popup_y(
            true,
            None,
            Some(0),
            Some(1368),
            42,
            318,
            9,
            12,
        );
        assert_eq!(top, 1368);
        assert_eq!(y, 1368 - 318 - 9);

        // Embedded panel reports bogus non-positive rect -> probe taskbar top.
        let (top, y) = resolve_above_taskbar_popup_y(
            true,
            Some(0),
            Some(0),
            Some(1368),
            42,
            318,
            9,
            12,
        );
        assert_eq!(top, 1368);
        assert_eq!(y, 1368 - 318 - 9);

        // Floating anchor unavailable -> probe taskbar top.
        let (top, y) = resolve_above_taskbar_popup_y(
            false,
            None,
            None,
            Some(1368),
            42,
            318,
            9,
            12,
        );
        assert_eq!(top, 1368);
        assert_eq!(y, 1368 - 318 - 9);

        // Both surface and probe unavailable -> legacy bar_height fallback, clamped to margin.
        let (top, y) = resolve_above_taskbar_popup_y(
            true,
            None,
            Some(0),
            None,
            42,
            318,
            9,
            12,
        );
        assert_eq!(top, 42);
        assert_eq!(y, 12);
    }
}
