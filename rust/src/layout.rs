use crate::visible_grid_rows;
use std::collections::HashSet;

pub const CELL_WIDTH_DIP: f64 = 76.7;
pub const CELL_HEIGHT_DIP: f64 = 98.7;
pub const GRID_TOP_PADDING_DIP: f64 = 8.0;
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
pub enum GridDirection {
    Left,
    Right,
    Up,
    Down,
}

/// Finds the nearest occupied cell in the requested direction without changing layout.
pub fn directional_neighbor(
    cells: &[(usize, usize)],
    current: usize,
    direction: GridDirection,
) -> Option<usize> {
    let (column, row) = *cells.get(current)?;
    cells
        .iter()
        .enumerate()
        .filter(|(index, (candidate_column, candidate_row))| {
            *index != current
                && match direction {
                    GridDirection::Left => *candidate_column < column,
                    GridDirection::Right => *candidate_column > column,
                    GridDirection::Up => *candidate_row < row,
                    GridDirection::Down => *candidate_row > row,
                }
        })
        .min_by_key(|(_, (candidate_column, candidate_row))| match direction {
            GridDirection::Left => (row.abs_diff(*candidate_row), column - *candidate_column),
            GridDirection::Right => (row.abs_diff(*candidate_row), *candidate_column - column),
            GridDirection::Up => (row - *candidate_row, (*candidate_column).abs_diff(column)),
            GridDirection::Down => (*candidate_row - row, (*candidate_column).abs_diff(column)),
        })
        .map(|(index, _)| index)
}

pub fn indices_between_cells(cells: &[(usize, usize)], anchor: usize, target: usize) -> Vec<usize> {
    if anchor >= cells.len() || target >= cells.len() {
        return vec![];
    }
    let mut order: Vec<usize> = (0..cells.len()).collect();
    order.sort_by_key(|&index| (cells[index].1, cells[index].0));
    let Some(anchor_position) = order.iter().position(|&index| index == anchor) else {
        return vec![];
    };
    let Some(target_position) = order.iter().position(|&index| index == target) else {
        return vec![];
    };
    order[anchor_position.min(target_position)..=anchor_position.max(target_position)].to_vec()
}

pub fn indices_between_visible_cells(
    cells: &[(usize, usize)],
    anchor: usize,
    target: usize,
    visible_rows: usize,
) -> Vec<usize> {
    let visible_indices: Vec<usize> = cells
        .iter()
        .enumerate()
        .filter_map(|(index, (_, row))| (*row < visible_rows).then_some(index))
        .collect();
    let visible_cells: Vec<(usize, usize)> =
        visible_indices.iter().map(|&index| cells[index]).collect();
    let Some(anchor_slot) = visible_indices.iter().position(|&index| index == anchor) else {
        return vec![];
    };
    let Some(target_slot) = visible_indices.iter().position(|&index| index == target) else {
        return vec![];
    };
    indices_between_cells(&visible_cells, anchor_slot, target_slot)
        .into_iter()
        .map(|slot| visible_indices[slot])
        .collect()
}

/// Returns the item indices that cannot be painted in the visible grid.
pub fn overflow_indices(
    cells: &[(usize, usize)],
    columns: usize,
    visible_rows: usize,
) -> Vec<usize> {
    cells
        .iter()
        .enumerate()
        .filter_map(|(index, &(column, row))| {
            (column >= columns || row >= visible_rows).then_some(index)
        })
        .collect()
}

/// Returns the first unoccupied grid cell in row-major order.
pub fn first_free_cell(occupied: &HashSet<(usize, usize)>, columns: usize) -> GridCell {
    let columns = columns.max(1);
    let mut row = 0;
    loop {
        if let Some(column) = (0..columns).find(|column| !occupied.contains(&(*column, row))) {
            return GridCell { column, row };
        }
        row += 1;
    }
}

pub fn clamp_group_translation(
    cells: &[(usize, usize)],
    anchor: usize,
    target: (usize, usize),
    columns: usize,
    visible_rows: usize,
) -> Option<(isize, isize)> {
    let &(anchor_column, anchor_row) = cells.get(anchor)?;
    if columns == 0
        || visible_rows == 0
        || cells
            .iter()
            .any(|&(column, row)| column >= columns || row >= visible_rows)
    {
        return None;
    }
    let min_column = cells.iter().map(|&(column, _)| column).min()?;
    let max_column = cells.iter().map(|&(column, _)| column).max()?;
    let min_row = cells.iter().map(|&(_, row)| row).min()?;
    let max_row = cells.iter().map(|&(_, row)| row).max()?;
    let dx = (target.0 as isize - anchor_column as isize)
        .max(-(min_column as isize))
        .min(columns.saturating_sub(1).saturating_sub(max_column) as isize);
    let dy = (target.1 as isize - anchor_row as isize)
        .max(-(min_row as isize))
        .min(visible_rows.saturating_sub(1).saturating_sub(max_row) as isize);
    Some((dx, dy))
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
            (rect.height() as f64 * 96.0 / dpi.max(96) as f64 - GRID_TOP_PADDING_DIP).max(0.0),
            CELL_HEIGHT_DIP,
        )
    }
    pub fn grid_top_padding_px(self, dpi: u32) -> i32 {
        (GRID_TOP_PADDING_DIP * dpi.max(96) as f64 / 96.0).round() as i32
    }
    pub fn hit_test(self, block: u8, client_x: i32, client_y: i32, dpi: u32) -> Option<GridCell> {
        let padding = self.grid_top_padding_px(dpi);
        if client_x < 0 || client_y < padding {
            return None;
        }
        let cell = GridCell {
            column: (client_x / self.cell_width_px) as usize,
            row: ((client_y - padding) / self.cell_height_px) as usize,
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
        assert_eq!(layout.grid_top_padding_px(96), 8);
        assert_eq!(layout.grid_top_padding_px(144), 12);
        assert_eq!(layout.hit_test(5, 900, 11, 144), None);
        assert_eq!(
            layout.hit_test(5, 900, 12, 144),
            Some(GridCell { column: 7, row: 0 })
        );
        assert_eq!(
            layout.hit_test(5, 900, 1325, 144),
            Some(GridCell { column: 7, row: 8 })
        );
        assert_eq!(layout.hit_test(5, 1000, 1400, 144), None);
        assert_eq!(layout.hit_test(2, 805, 100, 144), None);
    }

    #[test]
    fn four_dpi_levels_keep_visible_icon_and_label_content_inside_each_box() {
        for dpi in [96, 120, 144, 192] {
            let scale = |dip: i32| (dip as f64 * dpi as f64 / 96.0).round() as i32;
            let layout = DesktopLayout::primary(scale(1920), scale(28), scale(1080), dpi);
            for block in 2..=5 {
                let rect = layout.rect(block).unwrap();
                let rows = layout.visible_rows(block, dpi);
                let columns = layout.columns(block);
                let grid_top = layout.grid_top_padding_px(dpi);
                let last_row_top = grid_top + (rows as i32 - 1) * layout.cell_height_px;
                let icon_bottom = last_row_top + scale(48);
                let label_bottom = last_row_top + scale(53 + 24);
                let cell_right = columns as i32 * layout.cell_width_px;

                assert!(rows > 0, "DPI {dpi}, block {block} has no visible rows");
                assert!(
                    cell_right <= rect.width(),
                    "DPI {dpi}, block {block} clips a column"
                );
                assert!(
                    icon_bottom <= rect.height(),
                    "DPI {dpi}, block {block} clips icons"
                );
                assert!(
                    label_bottom + scale(8) <= rect.height(),
                    "DPI {dpi}, block {block} clips labels or the bottom inset"
                );
            }
        }
    }

    #[test]
    fn overflow_indices_match_the_items_outside_visible_rows_and_columns() {
        let cells = [(0, 0), (1, 2), (3, 0), (0, 5), (2, 1)];
        assert_eq!(overflow_indices(&cells, 3, 3), vec![2, 3]);
        assert_eq!(overflow_indices(&cells, 3, 6), vec![2]);
        assert_eq!(overflow_indices(&cells, 0, 0), vec![0, 1, 2, 3, 4]);
    }

    #[test]
    fn first_free_cell_advances_without_reusing_drop_targets() {
        let mut occupied = HashSet::from([(0, 0), (1, 0), (0, 1)]);
        let next = first_free_cell(&occupied, 2);
        assert_eq!(next, GridCell { column: 1, row: 1 });
        occupied.insert((next.column, next.row));
        assert_eq!(
            first_free_cell(&occupied, 2),
            GridCell { column: 0, row: 2 }
        );
    }

    #[test]
    fn first_free_cell_treats_zero_columns_as_one() {
        assert_eq!(
            first_free_cell(&HashSet::from([(0, 0)]), 0),
            GridCell { column: 0, row: 1 }
        );
    }

    #[test]
    fn arrow_navigation_moves_focus_without_reordering_cells() {
        let cells = [(0, 0), (2, 0), (0, 2), (1, 1)];
        assert_eq!(
            directional_neighbor(&cells, 0, GridDirection::Right),
            Some(1)
        );
        assert_eq!(
            directional_neighbor(&cells, 0, GridDirection::Down),
            Some(3)
        );
        assert_eq!(directional_neighbor(&cells, 2, GridDirection::Up), Some(3));
        assert_eq!(directional_neighbor(&cells, 2, GridDirection::Left), None);
        assert_eq!(cells, [(0, 0), (2, 0), (0, 2), (1, 1)]);
    }

    #[test]
    fn shift_range_follows_visual_cell_order() {
        let cells = [(2, 0), (0, 1), (0, 0), (1, 1)];
        assert_eq!(indices_between_cells(&cells, 0, 3), vec![0, 1, 3]);
        assert_eq!(indices_between_cells(&cells, 3, 2), vec![2, 0, 1, 3]);
        assert!(indices_between_cells(&cells, 7, 0).is_empty());
    }

    #[test]
    fn shift_range_excludes_hidden_rows_and_hidden_anchors() {
        let cells = [(0, 0), (0, 9), (1, 0), (1, 1), (0, 7)];
        assert_eq!(
            indices_between_visible_cells(&cells, 0, 3, 2),
            vec![0, 2, 3]
        );
        assert!(indices_between_visible_cells(&cells, 0, 4, 2).is_empty());
        assert!(indices_between_visible_cells(&cells, 1, 3, 2).is_empty());
    }

    #[test]
    fn group_translation_stays_inside_visible_rows() {
        let cells = [(0, 1), (1, 1), (2, 2)];
        let delta = clamp_group_translation(&cells, 0, (0, 4), 4, 4).unwrap();
        assert_eq!(delta, (0, 1));
        assert!(cells.iter().all(|&(_, row)| row as isize + delta.1 < 4));

        let fills_height = [(0, 0), (1, 1)];
        assert_eq!(
            clamp_group_translation(&fills_height, 0, (0, 1), 4, 2),
            Some((0, 0))
        );
        assert_eq!(
            clamp_group_translation(&[(0, 0), (1, 2)], 0, (0, 1), 4, 2),
            None
        );
    }
}
