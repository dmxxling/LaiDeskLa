//! v2.10.25: pure painting of the real-time line chart shown in the monitor
//! detail popups (CPU / GPU / disk temperature, CPU utilisation fallback).
//!
//! The chart is drawn straight onto a [`TaskbarCanvas`] (anti-aliased software
//! pixels, opaque `#1e1e1e` background) and the caller blits that canvas onto
//! the popup DC. Missing samples (`None`) are gaps — never drawn as numbers —
//! and a series without a single valid reading only paints the background and
//! grid (the popup shows “暂无温度读数” instead).

use crate::monitor::bar::{TaskbarCanvas, TaskbarLeftRect};
use crate::monitor::history::{series_stats, SeriesStats};

/// Dark chart background (`#1e1e1e`).
pub const CHART_BG: (u8, u8, u8) = (0x1e, 0x1e, 0x1e);
/// Dark grey grid lines.
pub const CHART_GRID: (u8, u8, u8) = (0x36, 0x36, 0x36);
/// Slightly brighter grid frame.
pub const CHART_BORDER: (u8, u8, u8) = (0x4a, 0x4a, 0x4a);
/// Warm orange line for temperatures.
pub const CHART_TEMP_LINE: (u8, u8, u8) = (0xff, 0x9a, 0x43);
/// Cyan-blue line for utilisation (used when a temperature sensor is missing).
pub const CHART_USAGE_LINE: (u8, u8, u8) = (0x56, 0xb6, 0xff);
/// Alpha of the soft translucent fill below the line.
const FILL_ALPHA: u8 = 38;

/// Vertical value range of a chart.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChartRange {
    pub min: f32,
    pub max: f32,
}

/// Result of painting one series: the series statistics plus the chosen range.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ChartSummary {
    pub stats: SeriesStats,
    pub range: Option<ChartRange>,
}

/// Auto range for a temperature series: data min/max padded by 15 % (at
/// least 1 °C), floored at 0 °C and never narrower than 5 °C. `None` when the
/// series holds no valid reading. `fixed` overrides auto scaling (e.g. 0–100
/// for percentages).
pub fn chart_range(values: &[Option<f32>], fixed: Option<ChartRange>) -> Option<ChartRange> {
    if let Some(range) = fixed {
        if range.max > range.min && range.min.is_finite() && range.max.is_finite() {
            return Some(range);
        }
    }
    let stats = series_stats(values);
    let (Some(min), Some(max)) = (stats.min, stats.max) else {
        return None;
    };
    let pad = ((max - min) * 0.15).max(1.0);
    let lo = (min - pad).floor().max(0.0);
    let mut hi = (max + pad).ceil();
    if hi - lo < 5.0 {
        hi = lo + 5.0;
    }
    Some(ChartRange { min: lo, max: hi })
}

/// Plot area of a chart rectangle: inset by a small margin so the outer frame
/// (drawn on the chart border) never touches the line.
pub fn chart_plot_rect(rect: TaskbarLeftRect) -> TaskbarLeftRect {
    let inset_x = (rect.w / 40).clamp(4, 10);
    let inset_y = (rect.h / 12).clamp(4, 10);
    TaskbarLeftRect::new(
        rect.x + inset_x,
        rect.y + inset_y,
        (rect.w - 2 * inset_x).max(1),
        (rect.h - 2 * inset_y).max(1),
    )
}

/// Maps a reading to a pixel y inside `plot` for `range`.
fn value_to_y(value: f32, range: ChartRange, plot: &TaskbarLeftRect) -> f32 {
    let span = (range.max - range.min).max(f32::EPSILON);
    let t = ((value - range.min) / span).clamp(0.0, 1.0);
    plot.y as f32 + (1.0 - t) * (plot.h - 1).max(1) as f32
}

/// One contiguous run of valid samples as `(x, y)` points in plot pixels.
fn series_runs(
    values: &[Option<f32>],
    range: ChartRange,
    plot: &TaskbarLeftRect,
) -> Vec<Vec<(f32, f32)>> {
    let count = values.len();
    if count == 0 {
        return Vec::new();
    }
    let x_at = |index: usize| -> f32 {
        if count == 1 {
            plot.x as f32 + (plot.w as f32 - 1.0) / 2.0
        } else {
            plot.x as f32 + index as f32 * (plot.w as f32 - 1.0) / (count as f32 - 1.0)
        }
    };
    let mut runs: Vec<Vec<(f32, f32)>> = Vec::new();
    let mut current: Vec<(f32, f32)> = Vec::new();
    for (index, value) in values.iter().enumerate() {
        match value.filter(|number| number.is_finite()) {
            Some(number) => current.push((x_at(index), value_to_y(number, range, plot))),
            None => {
                if !current.is_empty() {
                    runs.push(std::mem::take(&mut current));
                }
            }
        }
    }
    if !current.is_empty() {
        runs.push(current);
    }
    runs
}

/// Catmull-Rom smoothing of one run, sampled at every pixel column so the
/// polyline reads as a smooth curve while staying inside the plot.
fn smooth_run(run: &[(f32, f32)], plot: &TaskbarLeftRect) -> Vec<(f32, f32)> {
    if run.len() < 3 {
        return run.to_vec();
    }
    let clamp_y = |y: f32| -> f32 { y.clamp(plot.y as f32, (plot.y + plot.h - 1).max(plot.y) as f32) };
    let mut out: Vec<(f32, f32)> = Vec::new();
    for index in 0..run.len() - 1 {
        let p0 = run[index.saturating_sub(1)];
        let p1 = run[index];
        let p2 = run[index + 1];
        let p3 = run[(index + 2).min(run.len() - 1)];
        let dx = p2.0 - p1.0;
        let steps = (dx.abs().round() as i32).clamp(1, 400);
        for step in 0..=steps {
            let t = step as f32 / steps as f32;
            let t2 = t * t;
            let t3 = t2 * t;
            let y = 0.5
                * ((2.0 * p1.1)
                    + (-p0.1 + p2.1) * t
                    + (2.0 * p0.1 - 5.0 * p1.1 + 4.0 * p2.1 - p3.1) * t2
                    + (-p0.1 + 3.0 * p1.1 - 3.0 * p2.1 + p3.1) * t3);
            // Keep each column once: the first sample of a segment duplicates
            // the previous segment's last sample.
            if step == 0 && !out.is_empty() {
                continue;
            }
            out.push((p1.0 + dx * t, clamp_y(y)));
        }
    }
    out
}

/// Paints the chart box (dark background, grid, frame, translucent fill and
/// smooth line) into `canvas` at `rect`. Returns the series statistics and the
/// chosen value range so the caller can print “当前 / 最低 / 最高” labels.
pub fn paint_line_chart(
    canvas: &mut TaskbarCanvas,
    rect: TaskbarLeftRect,
    values: &[Option<f32>],
    line_rgb: (u8, u8, u8),
    fixed_range: Option<ChartRange>,
) -> ChartSummary {
    let stats = series_stats(values);
    if rect.w <= 0 || rect.h <= 0 {
        return ChartSummary { stats, range: None };
    }
    // Opaque dark background (#1e1e1e) over the whole chart rectangle.
    canvas.fill_rounded_rect(rect.x, rect.y, rect.w, rect.h, 0.0, CHART_BG, 255);
    let plot = chart_plot_rect(rect);
    // Grid: three inner horizontal and vertical lines.
    for step in 1..4 {
        let y = plot.y as f32 + plot.h as f32 * step as f32 / 4.0;
        canvas.draw_line(
            plot.x as f32,
            y,
            (plot.x + plot.w) as f32,
            y,
            1.0,
            CHART_GRID,
            255,
        );
        let x = plot.x as f32 + plot.w as f32 * step as f32 / 4.0;
        canvas.draw_line(
            x,
            plot.y as f32,
            x,
            (plot.y + plot.h) as f32,
            1.0,
            CHART_GRID,
            255,
        );
    }
    // Outer frame (rounded like the rest of the popup chrome).
    let radius = (rect.h as f32 * 0.08).clamp(2.0, 6.0);
    canvas.stroke_rounded_rect(rect.x, rect.y, rect.w, rect.h, radius, 1.0, CHART_BORDER, 255);

    let Some(range) = chart_range(values, fixed_range) else {
        return ChartSummary { stats, range: None };
    };
    if stats.valid == 0 {
        return ChartSummary { stats, range: Some(range) };
    }
    let runs = series_runs(values, range, &plot);
    let thickness = ((rect.h as f32) / 36.0).clamp(1.5, 3.0);
    let baseline = (plot.y + plot.h - 1) as f32;
    for run in &runs {
        let dense = smooth_run(run, &plot);
        // Soft translucent fill between the curve and the plot bottom.
        for &(px_f, py_f) in &dense {
            let px = (px_f.round() as i32).clamp(plot.x, plot.x + plot.w - 1);
            let top = (py_f.round() as i32).clamp(plot.y, plot.y + plot.h - 1);
            let bottom = baseline.round() as i32;
            for py in top..=bottom {
                canvas.blend_pixel(px, py, line_rgb, FILL_ALPHA);
            }
        }
        // Smooth stroke.
        if dense.len() == 1 {
            let (x, y) = dense[0];
            let dot = (thickness * 1.4).max(2.0);
            canvas.draw_line(x - dot * 0.3, y, x + dot * 0.3, y, dot, line_rgb, 255);
        } else {
            for pair in dense.windows(2) {
                canvas.draw_line(
                    pair[0].0,
                    pair[0].1,
                    pair[1].0,
                    pair[1].1,
                    thickness,
                    line_rgb,
                    255,
                );
            }
        }
    }
    ChartSummary {
        stats,
        range: Some(range),
    }
}

/// “当前 56°C    最低 48°C    最高 61°C” for a temperature series, or
/// “暂无温度读数” when the series has no valid sample.
pub fn temperature_stats_text(stats: &SeriesStats) -> String {
    match (stats.latest, stats.min, stats.max) {
        (Some(current), Some(min), Some(max)) => format!(
            "当前 {:.0}°C    最低 {:.0}°C    最高 {:.0}°C",
            current.round(),
            min.round(),
            max.round()
        ),
        _ => "暂无温度读数".to_owned(),
    }
}

/// “当前 12%    最低 3%    最高 45%” for a utilisation series.
pub fn percent_stats_text(stats: &SeriesStats) -> String {
    match (stats.latest, stats.min, stats.max) {
        (Some(current), Some(min), Some(max)) => format!(
            "当前 {:.0}%    最低 {:.0}%    最高 {:.0}%",
            current.round(),
            min.round(),
            max.round()
        ),
        _ => "暂无占用率读数".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monitor::bar::TASKBAR_BG_BGRA;

    fn close(a: (u8, u8, u8), b: (u8, u8, u8)) -> bool {
        let diff = |x: u8, y: u8| (x as i32 - y as i32).abs();
        diff(a.0, b.0) <= 24 && diff(a.1, b.1) <= 24 && diff(a.2, b.2) <= 24
    }

    #[test]
    fn auto_range_pads_and_handles_flat_or_missing_series() {
        let range = chart_range(&[None, Some(50.0), Some(60.0)], None).unwrap();
        assert!(range.min <= 48.0 && range.max >= 62.0);
        let flat = chart_range(&[Some(45.0)], None).unwrap();
        assert!(flat.max - flat.min >= 5.0);
        assert!(flat.min <= 45.0 && flat.max >= 45.0);
        assert!(chart_range(&[None, None], None).is_none());
        let fixed = chart_range(&[Some(12.0)], Some(ChartRange { min: 0.0, max: 100.0 }));
        assert_eq!(fixed, Some(ChartRange { min: 0.0, max: 100.0 }));
    }

    #[test]
    fn missing_series_paints_only_dark_background_frame_and_grid() {
        let mut canvas = TaskbarCanvas::new(220, 80);
        let rect = TaskbarLeftRect::new(0, 0, 220, 80);
        let summary = paint_line_chart(&mut canvas, rect, &[None; 60], CHART_TEMP_LINE, None);
        assert_eq!(summary.stats.valid, 0);
        assert!(summary.range.is_none());
        assert_eq!(canvas.min_alpha(), 255, "chart background is opaque");
        let center = canvas.pixel(110, 40);
        assert!(close((center[2], center[1], center[0]), CHART_BG));
        // No line-coloured pixel anywhere when there is no reading.
        for y in 0..80 {
            for x in 0..220 {
                let px = canvas.pixel(x, y);
                assert!(
                    !close((px[2], px[1], px[0]), CHART_TEMP_LINE),
                    "fake temperature line at ({x},{y})"
                );
            }
        }
        assert_eq!(temperature_stats_text(&summary.stats), "暂无温度读数");
    }

    #[test]
    fn series_draws_soft_orange_line_with_fill_and_reports_stats() {
        let values: Vec<Option<f32>> = (0..60)
            .map(|index| {
                if index < 10 {
                    None
                } else {
                    Some(45.0 + (index as f32 * 0.2).sin() * 5.0 + index as f32 * 0.05)
                }
            })
            .collect();
        let mut canvas = TaskbarCanvas::new(220, 80);
        let rect = TaskbarLeftRect::new(0, 0, 220, 80);
        let summary = paint_line_chart(&mut canvas, rect, &values, CHART_TEMP_LINE, None);
        assert_eq!(summary.stats.valid, 50);
        assert!(summary.stats.min.unwrap() < summary.stats.max.unwrap());
        assert!(summary.stats.latest.is_some());
        assert!(summary.range.is_some());
        let mut line_pixels = 0;
        let mut fill_pixels = 0;
        for y in 0..80 {
            for x in 0..220 {
                let px = canvas.pixel(x, y);
                let rgb = (px[2], px[1], px[0]);
                if close(rgb, CHART_TEMP_LINE) {
                    line_pixels += 1;
                } else if rgb.0 > CHART_BG.0 + 8 && rgb.1 > CHART_BG.1 + 2 && rgb.2 < rgb.0 {
                    fill_pixels += 1;
                }
            }
        }
        assert!(line_pixels > 80, "expected a visible orange line, got {line_pixels}");
        assert!(fill_pixels > 200, "expected the soft fill below the line, got {fill_pixels}");
        let stats_text = temperature_stats_text(&summary.stats);
        assert!(stats_text.contains("当前") && stats_text.contains("最低") && stats_text.contains("最高"));
        assert!(stats_text.contains('°'));
    }

    #[test]
    fn usage_chart_uses_fixed_zero_to_hundred_range() {
        let values: Vec<Option<f32>> = (0..20).map(|index| Some(index as f32 * 5.0)).collect();
        let mut canvas = TaskbarCanvas::new(200, 70);
        let summary = paint_line_chart(
            &mut canvas,
            TaskbarLeftRect::new(0, 0, 200, 70),
            &values,
            CHART_USAGE_LINE,
            Some(ChartRange { min: 0.0, max: 100.0 }),
        );
        assert_eq!(summary.range, Some(ChartRange { min: 0.0, max: 100.0 }));
        assert_eq!(summary.stats.latest, Some(95.0));
        assert!(percent_stats_text(&summary.stats).contains("95%"));
        // The line ends near the top (95 %) and stays inside the plot rect.
        let plot = chart_plot_rect(TaskbarLeftRect::new(0, 0, 200, 70));
        let mut top_most = 70;
        for y in 0..70 {
            for x in 0..200 {
                let px = canvas.pixel(x, y);
                if close((px[2], px[1], px[0]), CHART_USAGE_LINE) {
                    top_most = top_most.min(y);
                }
            }
        }
        assert!(top_most >= plot.y, "line must stay inside the plot");
        assert!(top_most < 20, "95 % must sit near the top, got y={top_most}");
    }

    #[test]
    fn chart_box_is_fully_opaque_over_transparent_canvas_background() {
        let mut canvas = TaskbarCanvas::new(120, 50);
        paint_line_chart(
            &mut canvas,
            TaskbarLeftRect::new(0, 0, 120, 50),
            &[Some(40.0), Some(42.0)],
            CHART_TEMP_LINE,
            None,
        );
        for y in 0..50 {
            for x in 0..120 {
                assert_ne!(canvas.pixel(x, y), TASKBAR_BG_BGRA);
                assert_eq!(canvas.pixel(x, y)[3], 255);
            }
        }
    }
}
