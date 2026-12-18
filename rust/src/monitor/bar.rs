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
}

/// Normalize `monitorLabelLang`: `"zh"` (case-insensitive) → Chinese, anything
/// else (missing, `"en"`, unknown) → English.
pub fn normalize_label_lang(raw: &str) -> String {
    if raw.trim().eq_ignore_ascii_case("zh") {
        "zh".to_owned()
    } else {
        "en".to_owned()
    }
}

impl LabelLang {
    /// Parse a `monitorLabelLang` value; unknown values fall back to English.
    pub fn parse(raw: &str) -> Self {
        if raw.trim().eq_ignore_ascii_case("zh") {
            LabelLang::Zh
        } else {
            LabelLang::En
        }
    }

    /// Normalized `en` / `zh` value for this language.
    pub fn code(self) -> &'static str {
        match self {
            LabelLang::En => "en",
            LabelLang::Zh => "zh",
        }
    }

    pub fn cpu(self) -> &'static str {
        "CPU "
    }

    pub fn cpu_temp(self) -> &'static str {
        "CPU温度 "
    }

    pub fn mem(self) -> &'static str {
        match self {
            LabelLang::Zh => "内存 ",
            LabelLang::En => "MEM ",
        }
    }

    pub fn disk(self) -> &'static str {
        match self {
            LabelLang::Zh => "硬盘 ",
            LabelLang::En => "DISK ",
        }
    }

    pub fn gpu(self) -> &'static str {
        match self {
            LabelLang::Zh => "显卡 ",
            LabelLang::En => "GPU ",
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
    let name = if name.is_empty() { "本地磁盘" } else { name };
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
        });
    }

    let cpu_tone = snapshot.cpu_percent.map(tone_for).unwrap_or(Tone::Value);
    let mut cpu_pieces = vec![Piece::label(langs.cpu_label(), Tone::Muted)];
    cpu_pieces.extend(percent_pieces(snapshot.cpu_percent, cpu_tone));
    parts.push(Part {
        tier: TIER_NARROW,
        pieces: cpu_pieces,
    });

    let cpu_temp_tone = temperature_tone(snapshot.cpu_temp_c);
    parts.push(Part {
        tier: TIER_MEDIUM,
        pieces: vec![
            Piece::label(langs.cpu_temp_label(), Tone::Muted),
            Piece::number(temp_number(snapshot.cpu_temp_c), cpu_temp_tone),
            Piece::unit("°C", Tone::Muted, TEMPERATURE_GLYPHS),
        ],
    });

    if let Some(memory) = &snapshot.mem {
        let tone = tone_for(memory.percent);
        let mut memory_pieces = vec![Piece::label(langs.mem_label(), Tone::Muted)];
        memory_pieces.extend(percent_pieces(Some(memory.percent), tone));
        parts.push(Part {
            tier: TIER_NARROW,
            pieces: memory_pieces,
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
        let metric = part
            .pieces
            .first()
            .and_then(|piece| piece.run.as_ref())
            .map(|run| run.text.as_str())
            .unwrap_or("");
        if metric == "↑" || metric == "↓" {
            if enabled("network") {
                kept.push(part);
            }
            continue;
        }
        if metric.starts_with("CPU温度") {
            if enabled("cpuTemperature") {
                kept.push(part);
            }
            continue;
        }
        if metric.starts_with("CPU") {
            if enabled("cpu") {
                kept.push(part);
            }
            continue;
        }
        if metric.starts_with("MEM") || metric.starts_with("内存") {
            if enabled("memory") {
                kept.push(part);
            }
            continue;
        }
        let (usage_key, temperature_key) =
            if metric.starts_with("GPU") || metric.starts_with("显卡") {
                ("gpu", "gpuTemperature")
            } else {
                ("disk", "diskTemperature")
            };
        if !enabled(usage_key) {
            continue;
        }
        if !enabled(temperature_key) && part.pieces.len() >= 4 {
            let keep = part.pieces.len() - 3;
            part.pieces.truncate(keep);
        }
        if !part.pieces.is_empty() {
            kept.push(part);
        }
    }
    kept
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

/// Width (DIP) reserved before the search box for the version label (the label
/// itself ends 8 DIP before the box). 48 DIP at the default 13 DIP.
pub fn topbar_version_slot(base: i32) -> i32 {
    let base = base.clamp(TOPBAR_FONT_MIN, TOPBAR_FONT_MAX);
    (48 * base + 6) / 13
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
                    Slot::Natural | Slot::Arrow => {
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
        assert_eq!(topbar_version_slot(13), 48);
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
        assert!(line.contains("DISK 63% 45°C"), "disk temperature stays: {line}");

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
        assert!(line.contains("DISK 63% 45°C"), "disk temperature stays: {line}");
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
        assert_eq!(line_text(&clock_pieces(&input, &display(DateFormat::Dot, false))), "12.18 16:45");
        assert_eq!(line_text(&clock_pieces(&input, &display(DateFormat::YmdDot, false))), "2026.12.18 16:45");
        assert_eq!(line_text(&clock_pieces(&input, &display(DateFormat::Zh, false))), "12月18日 16:45");
        assert_eq!(line_text(&clock_pieces(&input, &display(DateFormat::YmdZh, false))), "2026年12月18日 16:45");
        assert_eq!(line_text(&clock_pieces(&input, &display(DateFormat::Slash, false))), "12/18 16:45");
        assert_eq!(line_text(&clock_pieces(&input, &display(DateFormat::YmdSlash, false))), "2026/12/18 16:45");
        assert_eq!(line_text(&clock_pieces(&input, &display(DateFormat::Dot, true))), "12.18 16:45:08");
        assert_eq!(line_text(&clock_pieces(&input, &display(DateFormat::YmdZh, true))), "2026年12月18日 16:45:08");
        let afternoon = ClockInput { hour: 16, ..input };
        let mut twelve = display(DateFormat::Dot, true);
        twelve.twelve_hour = true;
        assert_eq!(line_text(&clock_pieces(&afternoon, &twelve)), "12.18 04:45:08 PM");
        // Single-digit month/day are zero-padded in dot/slash forms.
        let jan = ClockInput { month: 1, day: 9, hour: 4, minute: 5, second: 6, ..input };
        assert_eq!(line_text(&clock_pieces(&jan, &display(DateFormat::Dot, true))), "01.09 04:05:06");
        assert_eq!(line_text(&clock_pieces(&jan, &display(DateFormat::Slash, false))), "01/09 04:05");
        assert_eq!(line_text(&clock_pieces(&jan, &display(DateFormat::Zh, false))), "1月9日 04:05");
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
        assert_eq!(metric_span_any(&narrow, &["DISK ", "硬盘 "], &measure), None);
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
        assert_eq!(metric_span_any(&filtered, &["DISK ", "硬盘 "], &measure), None);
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
        assert_eq!(LabelLangs::uniform(LabelLang::Zh), LabelLangs::parse("zh", "zh", "zh", "zh"));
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
}
