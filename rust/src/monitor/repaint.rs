//! Top-bar repaint policy for the monitor refresh fix (v2.10.0).
//!
//! 2026-12-19 user report: opening the system monitor made the status bar
//! flicker every second. Root cause: `WM_MONITOR_UPDATE` called
//! `InvalidateRect(hwnd, NULL, FALSE)` on the whole top bar while
//! `topbar_proc` had no `WM_ERASEBKGND` override and `paint_topbar` painted
//! straight onto the window DC. Every 1 s the whole bar was invalidated, the
//! default proc erased it, then it was repainted — visible as a flash.
//!
//! Fix (both halves live in `windows_ui.rs`, the pure decisions here):
//! 1. `WM_ERASEBKGND` returns 1 (no background erase) and the bar paints in a
//!    cached GDI memory back buffer (`CreateCompatibleDC` +
//!    `CreateCompatibleBitmap`, full bar drawn, then one `BitBlt`).
//! 2. `WM_MONITOR_UPDATE` only invalidates the monitor line rectangle with
//!    `bErase = FALSE` (see [`monitor_update_plan`]).
//!
//! This module is platform neutral so the plan is unit-tested on any host.

/// Plain pixel rectangle (left/top inclusive, right/bottom exclusive).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct PixelRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl PixelRect {
    pub fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub fn width(self) -> i32 {
        (self.right - self.left).max(0)
    }

    pub fn height(self) -> i32 {
        (self.bottom - self.top).max(0)
    }

    pub fn is_empty(self) -> bool {
        self.width() <= 0 || self.height() <= 0
    }

    /// Clamps the rectangle to `(0, 0, width, height)`; an empty result means
    /// "nothing to invalidate".
    pub fn clamp(self, width: i32, height: i32) -> Self {
        let left = self.left.clamp(0, width.max(0));
        let top = self.top.clamp(0, height.max(0));
        let right = self.right.clamp(left, width.max(0));
        let bottom = self.bottom.clamp(top, height.max(0));
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub fn union(self, other: Self) -> Self {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return self;
        }
        Self {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }

    /// True when this rectangle covers the whole `(0, 0, width, height)` bar.
    pub fn covers(self, width: i32, height: i32) -> bool {
        self.left <= 0 && self.top <= 0 && self.right >= width && self.bottom >= height
    }
}

/// One invalidation request: which rectangle and whether the background is
/// erased (`bErase`). A flicker-free monitor tick always has `erase == false`
/// and a partial rectangle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidatePlan {
    pub rect: PixelRect,
    pub erase: bool,
}

/// Plans the invalidation for `WM_MONITOR_UPDATE`.
///
/// `line` is the monitor readout rectangle laid out in physical pixels
/// (`start_px .. start_px + total_px`, full bar height), or `None` when no
/// snapshot / monitor line exists yet. `band` is the fallback horizontal band
/// between the partition buttons and the version slot.
///
/// The returned rectangle adds a 1 px horizontal guard on each side (the
/// arrow/anti-aliased glyph edge) and is clamped to the bar bounds; `erase`
/// is always `false` so Windows never wipes the bar background first.
pub fn monitor_update_plan(
    line: Option<(i32, i32)>,
    band: (i32, i32),
    bar_width: i32,
    bar_height: i32,
) -> InvalidatePlan {
    let (left, right) = match line {
        Some((start, width)) if width > 0 => (start.saturating_sub(1), start.saturating_add(width).saturating_add(1)),
        _ => band,
    };
    let rect = PixelRect::new(left, 0, right, bar_height).clamp(bar_width, bar_height);
    InvalidatePlan {
        rect,
        erase: false,
    }
}

/// Size/validity bookkeeping for the cached GDI memory back buffer used by
/// `paint_topbar`. The GDI objects stay in `windows_ui.rs`; this policy tells
/// it when the cached `HBITMAP`/memory DC must be recreated (first paint or
/// bar size change) and when it can be reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct BackBufferState {
    width: i32,
    height: i32,
    valid: bool,
}

impl BackBufferState {
    /// Returns true when the caller must create a fresh compatible bitmap of
    /// `(width, height)` and replace the cached one.
    pub fn needs_recreate(&mut self, width: i32, height: i32) -> bool {
        if width <= 0 || height <= 0 {
            return false;
        }
        if !self.valid || self.width != width || self.height != height {
            self.width = width;
            self.height = height;
            self.valid = true;
            return true;
        }
        false
    }

    /// Marks the cached buffer invalid (e.g. after theme change or when the
    /// device context creation failed).
    pub fn invalidate(&mut self) {
        self.valid = false;
    }

    pub fn is_valid(&self) -> bool {
        self.valid
    }

    pub fn size(&self) -> (i32, i32) {
        (self.width, self.height)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitor_tick_invalidates_only_the_monitor_line_without_erasing() {
        let plan = monitor_update_plan(Some((900, 240)), (505, 1600), 2560, 42);
        assert!(!plan.erase, "monitor refresh must never erase the background");
        assert!(!plan.rect.is_empty());
        assert!(!plan.rect.covers(2560, 42), "must not invalidate the whole bar");
        // 1 px guard on both sides, clamped to the bar.
        assert_eq!(plan.rect.left, 899);
        assert_eq!(plan.rect.right, 1141);
        assert_eq!(plan.rect.top, 0);
        assert_eq!(plan.rect.bottom, 42);
        // The partition buttons / clock / search regions stay untouched.
        assert!(plan.rect.left > 505);
    }

    #[test]
    fn monitor_line_at_the_edges_clamps_to_the_bar_bounds() {
        let plan = monitor_update_plan(Some((0, 10)), (0, 2560), 2560, 42);
        assert_eq!(plan.rect.left, 0);
        assert_eq!(plan.rect.right, 11);
        let plan = monitor_update_plan(Some((2555, 20)), (0, 2560), 2560, 42);
        assert_eq!(plan.rect.right, 2560);
        // Fully outside the bar collapses to an empty rectangle.
        let plan = monitor_update_plan(Some((3000, 50)), (3000, 3100), 2560, 42);
        assert!(plan.rect.is_empty());
        assert!(!plan.erase);
    }

    #[test]
    fn missing_monitor_line_falls_back_to_the_band_rectangle() {
        let plan = monitor_update_plan(None, (505, 1600), 2560, 42);
        assert!(!plan.erase);
        assert_eq!(plan.rect, PixelRect::new(505, 0, 1600, 42));
        // A zero-width line also falls back.
        let plan = monitor_update_plan(Some((900, 0)), (505, 1600), 2560, 42);
        assert_eq!(plan.rect, PixelRect::new(505, 0, 1600, 42));
    }

    #[test]
    fn back_buffer_is_recreated_only_on_first_paint_or_size_change() {
        let mut state = BackBufferState::default();
        assert!(!state.is_valid());
        assert!(state.needs_recreate(2560, 42));
        assert!(state.is_valid());
        assert_eq!(state.size(), (2560, 42));
        // Same size: reuse the cached bitmap across monitor ticks.
        assert!(!state.needs_recreate(2560, 42));
        assert!(!state.needs_recreate(2560, 42));
        // DPI / resolution change: recreate once.
        assert!(state.needs_recreate(1920, 42));
        assert!(!state.needs_recreate(1920, 42));
        assert!(state.needs_recreate(1920, 63));
        // Degenerate sizes never request a recreate.
        assert!(!state.needs_recreate(0, 42));
        assert!(!state.needs_recreate(100, 0));
        // Explicit invalidation forces the next paint to rebuild.
        state.invalidate();
        assert!(state.needs_recreate(1920, 63));
    }

    #[test]
    fn pixel_rect_union_clamp_and_coverage() {
        let a = PixelRect::new(-5, -2, 10, 50);
        assert_eq!(a.clamp(100, 40), PixelRect::new(0, 0, 10, 40));
        assert!(a.clamp(10, 40).covers(10, 40));
        let u = PixelRect::new(0, 0, 10, 5).union(PixelRect::new(20, 2, 30, 9));
        assert_eq!(u, PixelRect::new(0, 0, 30, 9));
        assert_eq!(
            PixelRect::default().union(PixelRect::new(1, 2, 3, 4)),
            PixelRect::new(1, 2, 3, 4)
        );
        assert!(PixelRect::new(5, 0, 5, 10).is_empty());
    }
}
