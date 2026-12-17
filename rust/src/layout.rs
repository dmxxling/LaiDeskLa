use crate::visible_grid_rows;

pub const CELL_WIDTH_DIP: f64 = 76.7;
pub const CELL_HEIGHT_DIP: f64 = 98.7;
pub const TOP_ZONE_ROWS: usize = 4;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}
impl Rect {
    pub fn width(self) -> i32 {
        (self.right - self.left).max(0)
    }
    pub fn height(self) -> i32 {
        (self.bottom - self.top).max(0)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GridCell {
    pub column: usize,
    pub row: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DesktopLayout {
    pub block2: Rect,
    pub block3: Rect,
    pub block4: Rect,
    pub block5: Rect,
    pub cell_width_px: i32,
    pub cell_height_px: i32,
}
impl DesktopLayout {
    /// Physical-pixel geometry. `work_top` includes the AppBar reservation.
    pub fn primary(screen_width: i32, work_top: i32, work_bottom: i32, dpi: u32) -> Self {
        let dpi = dpi.max(96) as f64;
        let cell_width_px = (CELL_WIDTH_DIP * dpi / 96.0).round() as i32;
        let cell_height_px = (CELL_HEIGHT_DIP * dpi / 96.0).round() as i32;
        let left_width = cell_width_px * 7;
        let middle = work_top
            .saturating_add(cell_height_px * TOP_ZONE_ROWS as i32)
            .min(work_bottom);
        Self {
            block2: Rect {
                left: 0,
                top: middle,
                right: left_width,
                bottom: work_bottom,
            },
            block3: Rect {
                left: left_width,
                top: work_top,
                right: left_width * 2,
                bottom: middle,
            },
            block4: Rect {
                left: left_width,
                top: middle,
                right: left_width * 2,
                bottom: work_bottom,
            },
            block5: Rect {
                left: left_width * 2,
                top: work_top,
                right: screen_width.max(1),
                bottom: work_bottom,
            },
            cell_width_px: cell_width_px.max(1),
            cell_height_px: cell_height_px.max(1),
        }
    }
    pub fn rect(self, block: u8) -> Option<Rect> {
        match block {
            2 => Some(self.block2),
            3 => Some(self.block3),
            4 => Some(self.block4),
            5 => Some(self.block5),
            _ => None,
        }
    }
    pub fn columns(self, block: u8) -> usize {
        if block == 5 {
            (self.block5.width() / self.cell_width_px).max(1) as usize
        } else {
            7
        }
    }
    pub fn visible_rows(self, block: u8, dpi: u32) -> usize {
        let Some(rect) = self.rect(block) else {
            return 0;
        };
        visible_grid_rows(
            rect.height() as f64 * 96.0 / dpi.max(96) as f64,
            CELL_HEIGHT_DIP,
        )
    }
    pub fn hit_test(self, block: u8, client_x: i32, client_y: i32, dpi: u32) -> Option<GridCell> {
        if client_x < 0 || client_y < 0 {
            return None;
        }
        let cell = GridCell {
            column: (client_x / self.cell_width_px) as usize,
            row: (client_y / self.cell_height_px) as usize,
        };
        if cell.column >= self.columns(block) || cell.row >= self.visible_rows(block, dpi) {
            None
        } else {
            Some(cell)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dpi_150_primary_layout_matches_v143_physical_geometry() {
        let layout = DesktopLayout::primary(2560, 42, 1368, 144);
        assert_eq!(layout.cell_width_px, 115);
        assert_eq!(layout.cell_height_px, 148);
        assert_eq!(
            layout.block2,
            Rect {
                left: 0,
                top: 634,
                right: 805,
                bottom: 1368
            }
        );
        assert_eq!(
            layout.block3,
            Rect {
                left: 805,
                top: 42,
                right: 1610,
                bottom: 634
            }
        );
        assert_eq!(
            layout.block4,
            Rect {
                left: 805,
                top: 634,
                right: 1610,
                bottom: 1368
            }
        );
        assert_eq!(
            layout.block5,
            Rect {
                left: 1610,
                top: 42,
                right: 2560,
                bottom: 1368
            }
        );
        assert_eq!(layout.visible_rows(3, 144), 4);
        assert_eq!(layout.visible_rows(2, 144), 5);
        assert_eq!(layout.visible_rows(5, 144), 9);
    }
    #[test]
    fn hit_test_rejects_hidden_rows_and_columns() {
        let layout = DesktopLayout::primary(2560, 42, 1368, 144);
        assert_eq!(
            layout.hit_test(5, 900, 1325, 144),
            Some(GridCell { column: 7, row: 8 })
        );
        assert_eq!(layout.hit_test(5, 1000, 1400, 144), None);
        assert_eq!(layout.hit_test(2, 805, 100, 144), None);
    }
}
