//! Table cell navigation and the pure `TableData` edits the editor adds on top of gn-core's
//! append/delete helpers: insert-a-row-below, insert-a-column-right and the caret moves.
//!
//! Ported from `blockEditor/TableBlock.tsx` + the table branch of `Editor.tsx`'s key handler. Cells
//! are inline HTML, exactly as the block model stores them; this module only deals with positions.

use gn_core::block_model::{ColumnAlign, TableData, widest_row};

/// A cell address inside one table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellPos {
    pub row: usize,
    pub column: usize,
}

/// Rows × columns as the editor sees them (the widest row sets the column count).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TableShape {
    pub rows: usize,
    pub columns: usize,
}

impl TableShape {
    pub fn index(self, pos: CellPos) -> usize {
        pos.row * self.columns + pos.column
    }

    pub fn from_index(self, index: usize) -> CellPos {
        let columns = self.columns.max(1);
        CellPos {
            row: index / columns,
            column: index % columns,
        }
    }

    /// Tab: the next cell in row-major order, or `None` at the table's end (the editor adds a row).
    pub fn next(self, pos: CellPos) -> Option<CellPos> {
        let index = self.index(pos) + 1;
        (index < self.rows * self.columns).then(|| self.from_index(index))
    }

    /// Shift-Tab: the previous cell, or `None` before the first (the editor leaves the table).
    pub fn previous(self, pos: CellPos) -> Option<CellPos> {
        if pos.row == 0 && pos.column == 0 {
            return None;
        }
        let index = self.index(pos).checked_sub(1)?;
        Some(self.from_index(index))
    }

    /// Enter: the cell below, or `None` on the last row (the editor appends a row there).
    pub fn below(self, pos: CellPos) -> Option<CellPos> {
        (pos.row + 1 < self.rows).then_some(CellPos {
            row: pos.row + 1,
            column: pos.column,
        })
    }

    /// ArrowUp at the cell's first line: the cell above.
    pub fn above(self, pos: CellPos) -> Option<CellPos> {
        pos.row.checked_sub(1).map(|row| CellPos {
            row,
            column: pos.column,
        })
    }
}

/// The shape of a table (the widest row decides the column count, like `widestRow`).
pub fn shape(table: &TableData) -> TableShape {
    TableShape {
        rows: table.cells.len(),
        columns: widest_row(&table.cells),
    }
}

/// Insert a blank row after `row` (the original's `addTableRow` always appends; ⌘Enter inserts
/// directly below the focused row). The width follows the table's existing widest row.
pub fn insert_row_at(table: &TableData, row: usize) -> TableData {
    let mut next = table.clone();
    let columns = widest_row(&table.cells).max(1);
    let at = (row + 1).min(next.cells.len());
    next.cells.insert(at, vec![String::new(); columns]);
    next
}

/// Insert a blank column after `column`, moving the positional per-column metadata with the
/// columns (the same rule as gn-core's `add_table_column_data`).
pub fn insert_column_at(table: &TableData, column: usize) -> TableData {
    let mut next = table.clone();
    let at = (column + 1).min(widest_row(&table.cells));
    for row in &mut next.cells {
        let cell = String::new();
        if at >= row.len() {
            row.push(cell);
        } else {
            row.insert(at, cell);
        }
    }
    if let Some(align) = next.align.as_mut() {
        let value: Option<ColumnAlign> = None;
        if at >= align.len() {
            align.push(value);
        } else {
            align.insert(at, value);
        }
    }
    if let Some(widths) = next.widths.as_mut() {
        if at >= widths.len() {
            widths.push(0);
        } else {
            widths.insert(at, 0);
        }
    }
    next
}

/// Toggle the header-row flag (a table toolbar action from `TableBlock.tsx`).
pub fn toggle_header_row(table: &TableData) -> TableData {
    let mut next = table.clone();
    next.header_row = Some(!table.header_row.unwrap_or(false));
    next
}

/// Toggle the header-column flag.
pub fn toggle_header_column(table: &TableData) -> TableData {
    let mut next = table.clone();
    next.header_column = Some(!table.header_column.unwrap_or(false));
    next
}

/// The cell's inline HTML, or `""` for a cell that the ragged grid does not spell out.
pub fn cell_html(table: &TableData, pos: CellPos) -> &str {
    table
        .cells
        .get(pos.row)
        .and_then(|row| row.get(pos.column))
        .map(String::as_str)
        .unwrap_or("")
}

/// Change one cell's inline HTML, leaving the table's other metadata alone.
pub fn with_cell_html(table: &TableData, pos: CellPos, html: &str) -> TableData {
    let mut next = table.clone();
    if let Some(row) = next.cells.get_mut(pos.row) {
        while row.len() <= pos.column {
            row.push(String::new());
        }
        row[pos.column] = html.to_string();
    }
    next
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> TableData {
        TableData {
            cells: vec![
                vec!["a".to_string(), "<b>b</b>".to_string(), "c".to_string()],
                vec!["d".to_string(), "e".to_string()],
            ],
            header_row: Some(true),
            header_column: Some(false),
            align: Some(vec![Some(ColumnAlign::Center), None, None]),
            widths: Some(vec![3, 4, 5]),
            pad: Some(1),
        }
    }

    #[test]
    fn shape_uses_the_widest_row() {
        let shape = shape(&table());
        assert_eq!(shape.rows, 2);
        assert_eq!(shape.columns, 3);
    }

    #[test]
    fn tab_walks_the_grid_and_stops_at_the_end() {
        let shape = shape(&table());
        assert_eq!(
            shape.next(CellPos { row: 0, column: 0 }),
            Some(CellPos { row: 0, column: 1 })
        );
        assert_eq!(
            shape.next(CellPos { row: 0, column: 2 }),
            Some(CellPos { row: 1, column: 0 })
        );
        // The last linear cell has no next one: Tab at the end appends a row instead.
        assert_eq!(shape.next(CellPos { row: 1, column: 2 }), None);
    }

    #[test]
    fn shift_tab_walks_backwards() {
        let shape = shape(&table());
        assert_eq!(
            shape.previous(CellPos { row: 1, column: 0 }),
            Some(CellPos { row: 0, column: 2 })
        );
        assert_eq!(shape.previous(CellPos { row: 0, column: 0 }), None);
    }

    #[test]
    fn enter_moves_down_and_stops_on_the_last_row() {
        let shape = shape(&table());
        assert_eq!(
            shape.below(CellPos { row: 0, column: 2 }),
            Some(CellPos { row: 1, column: 2 })
        );
        assert_eq!(shape.below(CellPos { row: 1, column: 0 }), None);
        assert_eq!(
            shape.above(CellPos { row: 1, column: 0 }),
            Some(CellPos { row: 0, column: 0 })
        );
        assert_eq!(shape.above(CellPos { row: 0, column: 0 }), None);
    }

    #[test]
    fn insert_row_goes_directly_below_the_target() {
        let next = insert_row_at(&table(), 0);
        assert_eq!(next.cells.len(), 3);
        assert_eq!(next.cells[0][0], "a");
        assert_eq!(next.cells[1], vec!["", "", ""]);
        assert_eq!(next.cells[2][0], "d");
        // The end keeps the table's other metadata.
        assert_eq!(next.align, table().align);
        assert_eq!(next.header_row, Some(true));
    }

    #[test]
    fn insert_row_at_the_last_row_appends() {
        let next = insert_row_at(&table(), 1);
        assert_eq!(next.cells.len(), 3);
        assert_eq!(next.cells[2], vec!["", "", ""]);
    }

    #[test]
    fn insert_column_moves_the_positional_metadata() {
        let next = insert_column_at(&table(), 1);
        assert_eq!(next.cells[0], vec!["a", "<b>b</b>", "", "c"]);
        assert_eq!(next.cells[1], vec!["d", "e", ""]);
        assert_eq!(
            next.align,
            Some(vec![Some(ColumnAlign::Center), None, None, None])
        );
        assert_eq!(next.widths, Some(vec![3, 4, 0, 5]));
        assert_eq!(next.pad, Some(1));
    }

    #[test]
    fn toggles_for_header_flags() {
        let next = toggle_header_row(&table());
        assert_eq!(next.header_row, Some(false));
        let next = toggle_header_column(&table());
        assert_eq!(next.header_column, Some(true));
    }

    #[test]
    fn cell_helpers_tolerate_a_ragged_grid() {
        let table = table();
        assert_eq!(cell_html(&table, CellPos { row: 1, column: 2 }), "");
        let next = with_cell_html(&table, CellPos { row: 1, column: 2 }, "x");
        assert_eq!(next.cells[1], vec!["d", "e", "x"]);
        assert_eq!(next.cells[0], vec!["a", "<b>b</b>", "c"]);
    }
}
