//! The single monitor line for the 28 DIP top bar, and its width-based degradation.
//!
//! Full width (`↑1.2M ↓8.0M  CPU 12%  CPU温度 54C  MEM 58%  C:63% 45C  GPU 23% 56C`),
//! then narrower screens drop the drive first, then GPU/temperature detail, and finally
//! everything if even network plus CPU and memory does not fit. Widths are measured by the caller (GDI in the app,
//! an estimate in tests), so this file stays pure.

use crate::monitor::model::Snapshot;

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
    pub runs: Vec<Run>,
}

/// Tier of the always-visible items.
pub const TIER_NARROW: u8 = 2;
/// Tier where GPU joins.
pub const TIER_MEDIUM: u8 = 3;
/// Tier where the drive joins.
pub const TIER_FULL: u8 = 4;

/// Separator between metrics (two spaces, muted).
const SEPARATOR: &str = "  ";

/// CPU/disk/memory above this percentage switch to the accent colour.
const ALERT_PERCENT: f64 = 90.0;
/// GPU above this percentage switches to the accent colour.
const ALERT_GPU_PERCENT: f64 = 95.0;

/// Compact network rate for the bar: always at least K and always one decimal
/// (`2.2K`, `13.3K`, `8.0M`). The bar omits `/s` to save width.
pub fn fmt_rate_compact(value: f64) -> String {
    let units = ["K", "M", "G", "T"];
    let mut scaled = value.abs() / 1024.0;
    let mut unit = 0;
    while scaled >= 1024.0 && unit < units.len() - 1 {
        scaled /= 1024.0;
        unit += 1;
    }
    format!("{scaled:.1}{}", units[unit])
}

fn pct0(value: Option<f64>) -> String {
    match value {
        Some(number) => format!("{number:.0}%"),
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

/// Drive label from a mount point (`C:\` → `C:`).
fn drive_label(mount: &str) -> String {
    match mount.chars().next() {
        Some(letter) if letter.is_ascii_alphabetic() => format!("{letter}:"),
        _ => mount.trim_end_matches('\\').to_owned(),
    }
}

/// All metrics the line can show, with their tier. Order is left-to-right.
pub fn parts(snapshot: &Snapshot) -> Vec<Part> {
    parts_with_network_directions(snapshot, true, true, true)
}

/// Build the line with a legacy network master toggle and independent upload/download
/// visibility. The master toggle always suppresses both directions.
pub fn parts_with_network_directions(
    snapshot: &Snapshot,
    network_enabled: bool,
    upload_enabled: bool,
    download_enabled: bool,
) -> Vec<Part> {
    let mut parts = Vec::new();
    if network_enabled && (upload_enabled || download_enabled) {
        let mut net_runs = Vec::new();
        if upload_enabled {
            let rate = snapshot
                .net
                .as_ref()
                .map(|net| fmt_rate_compact(net.tx_bps))
                .unwrap_or_else(|| "--".to_owned());
            net_runs.extend([Run::new("↑", Tone::Muted), Run::new(rate, Tone::Value)]);
        }
        if download_enabled {
            if upload_enabled {
                net_runs.push(Run::new(" ", Tone::Muted));
            }
            let rate = snapshot
                .net
                .as_ref()
                .map(|net| fmt_rate_compact(net.rx_bps))
                .unwrap_or_else(|| "--".to_owned());
            net_runs.extend([Run::new("↓", Tone::Muted), Run::new(rate, Tone::Value)]);
        }
        parts.push(Part {
            tier: TIER_NARROW,
            runs: net_runs,
        });
    }

    let cpu_tone = snapshot.cpu_percent.map(tone_for).unwrap_or(Tone::Value);
    parts.push(Part {
        tier: TIER_NARROW,
        runs: vec![
            Run::new("CPU ", Tone::Muted),
            Run::new(pct0(snapshot.cpu_percent), cpu_tone),
        ],
    });
    parts.push(Part {
        tier: TIER_MEDIUM,
        runs: vec![
            Run::new("CPU温度 ", Tone::Muted),
            Run::new(
                snapshot
                    .cpu_temp_c
                    .map(|temperature| format!("{temperature}C"))
                    .unwrap_or_else(|| "--".to_owned()),
                Tone::Muted,
            ),
        ],
    });

    if let Some(memory) = &snapshot.mem {
        parts.push(Part {
            tier: TIER_NARROW,
            runs: vec![
                Run::new("MEM ", Tone::Muted),
                Run::new(format!("{:.0}%", memory.percent), tone_for(memory.percent)),
            ],
        });
    }

    if let Some(disk) = snapshot.primary_disk() {
        let mut runs = vec![
            Run::new(drive_label(&disk.mount), Tone::Muted),
            Run::new(
                format!("{:.0}%", disk.used_percent),
                tone_for(disk.used_percent),
            ),
        ];
        if let Some(temp) = disk.temp_c {
            runs.push(Run::new(format!(" {temp}C"), Tone::Muted));
        }
        parts.push(Part {
            tier: TIER_FULL,
            runs,
        });
    }

    let gpu_percent = snapshot.gpu.util_percent;
    let gpu_tone = match gpu_percent {
        Some(percent) if percent >= ALERT_GPU_PERCENT => Tone::Alert,
        _ => Tone::Value,
    };
    let mut gpu_runs = vec![
        Run::new("GPU ", Tone::Muted),
        Run::new(pct0(gpu_percent), gpu_tone),
    ];
    if let Some(temp) = snapshot.gpu.temp_c {
        gpu_runs.push(Run::new(format!(" {temp}C"), Tone::Muted));
    }
    parts.push(Part {
        tier: TIER_MEDIUM,
        runs: gpu_runs,
    });

    parts
}

/// Flatten the runs of one tier, with separators between metrics.
fn flatten(parts: &[Part], level: u8) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    let mut first = true;
    for part in parts.iter().filter(|part| part.tier <= level) {
        if !first {
            runs.push(Run::new(SEPARATOR, Tone::Muted));
        }
        first = false;
        runs.extend(part.runs.iter().cloned());
    }
    runs
}

fn width_of(runs: &[Run], measure: &dyn Fn(&str) -> i32) -> i32 {
    runs.iter().map(|run| measure(&run.text)).sum()
}

/// Pick the widest tier that fits `available_px`, measured by `measure`. Returns an
/// empty vector when even network + CPU + memory does not fit (the bar then shows
/// nothing rather than an ellipsised fragment).
pub fn fit(parts: &[Part], available_px: i32, measure: &dyn Fn(&str) -> i32) -> Vec<Run> {
    if available_px <= 0 {
        return Vec::new();
    }
    for level in (TIER_NARROW..=TIER_FULL).rev() {
        let runs = flatten(parts, level);
        if runs.is_empty() {
            continue;
        }
        if width_of(&runs, measure) <= available_px {
            return runs;
        }
    }
    Vec::new()
}

/// Plain text of a run list, used by tests and the debug log.
pub fn line_text(runs: &[Run]) -> String {
    runs.iter().map(|run| run.text.as_str()).collect()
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
            }),
            disks: vec![Volume {
                mount: "C:\\".to_owned(),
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

    #[test]
    fn full_line_matches_the_designed_shape() {
        let runs = fit(&parts(&full_snapshot()), 1000, &measure);
        let line = line_text(&runs);
        assert!(line.contains("CPU 12%"), "got {line}");
        assert!(line.contains("MEM 58%"), "got {line}");
        assert!(line.contains("C:63% 45C"), "got {line}");
        assert!(line.contains("GPU 23% 56C"), "got {line}");
        assert!(line.starts_with("↑1.2M ↓8.0M"), "got {line}");
        assert!(!line.contains('\n'));
    }

    #[test]
    fn medium_width_drops_the_drive_first() {
        let parts = parts(&full_snapshot());
        let full = width_of(&flatten(&parts, TIER_FULL), &measure);
        let runs = fit(&parts, full - 1, &measure);
        let line = line_text(&runs);
        assert!(!line.contains("C:"), "drive should be gone: {line}");
        assert!(line.contains("GPU 23% 56C"), "GPU stays: {line}");
        assert!(line.contains("CPU 12%"), "got {line}");
    }

    #[test]
    fn narrow_width_keeps_only_network_cpu_and_memory() {
        let parts = parts(&full_snapshot());
        let medium = width_of(&flatten(&parts, TIER_MEDIUM), &measure);
        let line = line_text(&fit(&parts, medium - 1, &measure));
        assert!(!line.contains("GPU"), "GPU should be gone: {line}");
        assert!(line.contains("MEM 58%"), "got {line}");
        assert!(line.contains("CPU 12%"), "got {line}");
        assert!(line.contains("↓8.0M"), "got {line}");
    }

    #[test]
    fn too_narrow_shows_nothing() {
        let parts = parts(&full_snapshot());
        let narrow = width_of(&flatten(&parts, TIER_NARROW), &measure);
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
        assert!(line.contains("CPU --"), "got {line}");
        assert!(!line.contains("MEM"), "no memory, no item: {line}");
        assert!(!line.contains("C:"), "no disk, no item: {line}");
    }

    #[test]
    fn a_drive_without_temperature_has_no_trailing_c() {
        let mut snapshot = full_snapshot();
        snapshot.disks[0].temp_c = None;
        let line = line_text(&fit(&parts(&snapshot), 1000, &measure));
        assert!(line.contains("C:63%"), "got {line}");
        assert!(!line.contains("45C"), "got {line}");
    }

    #[test]
    fn high_values_switch_to_the_alert_tone() {
        let mut snapshot = full_snapshot();
        snapshot.cpu_percent = Some(96.0);
        snapshot.disks[0].used_percent = 93.0;
        snapshot.gpu.util_percent = Some(99.0);
        let runs = flatten(&parts(&snapshot), TIER_FULL);
        let alert: Vec<&str> = runs
            .iter()
            .filter(|run| run.tone == Tone::Alert)
            .map(|run| run.text.as_str())
            .collect();
        assert_eq!(alert, vec!["96%", "93%", "99%"]);
    }

    #[test]
    fn compact_rates_use_k_minimum_and_one_decimal() {
        assert_eq!(fmt_rate_compact(2_284.0), "2.2K");
        assert_eq!(fmt_rate_compact(13_619.2), "13.3K");
        assert_eq!(fmt_rate_compact(8_410_000.0), "8.0M");
        assert_eq!(fmt_rate_compact(0.0), "0.0K");
        assert_eq!(fmt_rate_compact(150_000.0), "146.5K");
        assert_eq!(fmt_rate_compact(5_000_000_000.0), "4.7G");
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
        assert!(line.contains("CPU温度 --"), "got {line}");
        snapshot.cpu_temp_c = Some(54);
        let line = line_text(&fit(&parts(&snapshot), 1000, &measure));
        assert!(line.contains("CPU温度 54C"), "got {line}");
    }

    #[test]
    fn drive_labels_come_from_the_mount_point() {
        assert_eq!(drive_label("C:\\"), "C:");
        assert_eq!(drive_label("D:"), "D:");
        assert_eq!(drive_label("\\\\server\\share\\"), "\\\\server\\share");
    }
}
