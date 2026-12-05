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

// ---------------------------------------------------------------------------------------------
// Multi-cell paste (`Editor.tsx`'s `onTableCellPaste`)
// ---------------------------------------------------------------------------------------------

/// Split clipboard text into the paste matrix `onTableCellPaste` builds.
///
/// CRs are dropped (a Windows/Excel clipboard), ONE trailing newline is treated as the copied
/// range's row terminator rather than an empty row — the original's bug was writing a blank over the
/// cell below the paste — and every remaining line splits on tabs. A tabless line is a one-cell row;
/// the spill across the grid is [`paste_grid`]'s business.
pub fn paste_matrix(text: &str) -> Vec<Vec<String>> {
    let text = text.replace('\r', "");
    let text = text.strip_suffix('\n').unwrap_or(&text);
    text.split('\n')
        .map(|line| line.split('\t').map(str::to_string).collect())
        .collect()
}

/// Whether pasted text is the plain single-cell case: one line, no tab (the original's
/// `!text.includes('\n') && !text.includes('\t')`, which types it into the cell instead of filling
/// the grid).
pub fn is_single_cell_paste(text: &str) -> bool {
    !text.contains('\n') && !text.contains('\t')
}

/// A pasted cell's text as inline HTML — the original's `escapeHtml` over every clipboard cell, so
/// a pasted `<b>` is literal text, not markup.
pub fn escape_cell_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Grow a positional per-column list to `columns`, padding with `fill` (`pasteTableGrid`'s `grow`).
fn grow<T: Clone>(list: Option<&Vec<T>>, columns: usize, fill: T) -> Option<Vec<T>> {
    list.map(|list| {
        (0..columns)
            .map(|index| list.get(index).cloned().unwrap_or_else(|| fill.clone()))
            .collect()
    })
}

/// Fill the table from `matrix`, starting at `(start_row, start_column)` — `pasteTableGrid`, cell
/// for cell. Rows and columns grow as needed; cells the paste does not cover keep their old value.
///
/// The column count starts from the table's FIRST row, not its widest (the original's
/// `table.cells[0]?.length ?? 1`), so a ragged table keeps the paste's own shape instead of being
/// normalised under the user.
pub fn paste_grid(
    table: &TableData,
    start_row: usize,
    start_column: usize,
    matrix: &[Vec<String>],
) -> Option<TableData> {
    if matrix.is_empty() || !matrix.iter().any(|row| !row.is_empty()) {
        return None;
    }
    let target_rows = table.cells.len().max(start_row + matrix.len());
    let widest_paste = widest_row(matrix);
    let first_row_columns = table.cells.first().map(Vec::len).unwrap_or(1);
    let target_columns = first_row_columns.max(start_column + widest_paste);
    let cells = (0..target_rows)
        .map(|row_index| {
            (0..target_columns)
                .map(|column_index| {
                    let pasted = row_index
                        .checked_sub(start_row)
                        .and_then(|row| matrix.get(row))
                        .and_then(|line| {
                            column_index
                                .checked_sub(start_column)
                                .and_then(|column| line.get(column))
                        });
                    match pasted {
                        Some(value) => value.clone(),
                        None => table
                            .cells
                            .get(row_index)
                            .and_then(|row| row.get(column_index))
                            .cloned()
                            .unwrap_or_default(),
                    }
                })
                .collect()
        })
        .collect();
    Some(TableData {
        cells,
        align: grow(table.align.as_ref(), target_columns, None),
        widths: grow(table.widths.as_ref(), target_columns, 0),
        ..table.clone()
    })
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

    // ----- multi-cell paste (`onTableCellPaste`) -------------------------------------------

    #[test]
    fn paste_matrix_drops_crs_and_one_trailing_newline() {
        assert_eq!(
            paste_matrix("a\tb\nc\td\n"),
            vec![vec!["a", "b"], vec!["c", "d"]]
        );
        assert_eq!(
            paste_matrix("a\tb\r\nc\td\r\n"),
            vec![vec!["a", "b"], vec!["c", "d"]]
        );
        // Two trailing newlines mean a real empty last row.
        assert_eq!(paste_matrix("a\n\n"), vec![vec!["a"], vec![""]]);
        // No tabs: one cell per line.
        assert_eq!(paste_matrix("x\ny"), vec![vec!["x"], vec!["y"]]);
        assert_eq!(paste_matrix("single"), vec![vec!["single"]]);
    }

    #[test]
    fn a_single_line_without_tabs_is_typed_into_the_cell() {
        assert!(is_single_cell_paste("hello"));
        assert!(!is_single_cell_paste("hello\tworld"));
        assert!(!is_single_cell_paste("hello\nworld"));
        assert!(!is_single_cell_paste("a\tb"));
    }

    #[test]
    fn pasted_cells_are_escaped_as_inline_html() {
        assert_eq!(
            escape_cell_text("a<b>&\"c\""),
            "a&lt;b&gt;&amp;&quot;c&quot;"
        );
        assert_eq!(escape_cell_text("plain"), "plain");
    }

    #[test]
    fn paste_grid_fills_from_the_cell_and_keeps_the_rest() {
        let table = table();
        let next = paste_grid(
            &table,
            1,
            1,
            &[vec!["X".into(), "Y".into()], vec!["Z".into()]],
        )
        .expect("a paste changes the table");
        // Start row 1 + 2 pasted rows grows the table to 3; the 3 columns stay.
        assert_eq!(next.cells.len(), 3);
        assert_eq!(next.cells[0], vec!["a", "<b>b</b>", "c"]);
        assert_eq!(next.cells[1], vec!["d", "X", "Y"]);
        // The second pasted row is one column wide: `Z` lands under `X`, the rest blank.
        assert_eq!(next.cells[2], vec!["", "Z", ""]);
        // No column grew past the existing 3, so the positional metadata is unchanged.
        assert_eq!(next.align, table.align);
        assert_eq!(next.widths, table.widths);
    }

    #[test]
    fn paste_grid_grows_rows_and_columns() {
        let table = TableData {
            cells: vec![vec!["a".into(), "b".into()]],
            header_row: Some(true),
            header_column: None,
            align: Some(vec![Some(ColumnAlign::Center), None]),
            widths: Some(vec![4, 5]),
            pad: Some(1),
        };
        let next = paste_grid(&table, 0, 1, &[vec!["X".into(), "Y".into(), "Z".into()]])
            .expect("a paste changes the table");
        assert_eq!(next.cells, vec![vec!["a", "X", "Y", "Z"]]);
        // Positional metadata grows to the new column count.
        assert_eq!(
            next.align,
            Some(vec![Some(ColumnAlign::Center), None, None, None])
        );
        assert_eq!(next.widths, Some(vec![4, 5, 0, 0]));
        assert_eq!(next.header_row, Some(true));
        assert_eq!(next.pad, Some(1));

        // Pasting below the last row grows rows, blank-filled on the way down.
        let next = paste_grid(&next, 2, 0, &[vec!["below".into()]]).expect("grows rows");
        assert_eq!(next.cells.len(), 3);
        assert_eq!(next.cells[1], vec!["", "", "", ""]);
        assert_eq!(next.cells[2], vec!["below", "", "", ""]);
    }

    #[test]
    fn paste_grid_uses_the_first_rows_width_for_new_columns_like_the_original() {
        // Ragged: the FIRST row is the column count (not the widest row).
        let ragged = TableData {
            cells: vec![vec!["a".into()], vec!["b".into(), "c".into(), "d".into()]],
            header_row: None,
            header_column: None,
            align: None,
            widths: None,
            pad: None,
        };
        let next = paste_grid(&ragged, 0, 1, &[vec!["X".into()]]).expect("paste");
        // max(first row 1, 1 + 1) = 2 columns, not 4.
        assert_eq!(next.cells[0], vec!["a", "X"]);
        assert_eq!(next.cells[1], vec!["b", "c"]);
    }

    #[test]
    fn an_empty_paste_is_not_an_edit() {
        let table = table();
        assert!(paste_grid(&table, 0, 0, &[]).is_none());
        // A matrix of empty rows is what an empty clipboard would split into; the caller filters
        // it, but the pure function is defensive too.
        assert!(paste_grid(&table, 0, 0, &[vec![]]).is_none());
    }
}
