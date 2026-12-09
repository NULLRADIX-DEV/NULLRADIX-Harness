pub(crate) struct Column {
    head: &'static str,
    right: bool,
}

impl Column {
    pub(crate) const fn left(head: &'static str) -> Self {
        Self { head, right: false }
    }

    pub(crate) const fn right(head: &'static str) -> Self {
        Self { head, right: true }
    }
}

/// The text with everything but printable ASCII replaced; a name cannot steer the terminal.
pub(crate) fn ascii(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_ascii_graphic() || c == ' ' {
                c
            } else {
                '?'
            }
        })
        .collect()
}

/// A header and one line per row, columns padded to their widest cell and apart by two spaces.
pub(crate) fn render(columns: &[Column], rows: &[Vec<String>]) -> String {
    let widths: Vec<usize> = columns
        .iter()
        .enumerate()
        .map(|(at, column)| {
            rows.iter()
                .filter_map(|row| row.get(at))
                .map(|cell| cell.chars().count())
                .fold(column.head.len(), usize::max)
        })
        .collect();
    let mut out = line(columns, &widths, columns.iter().map(|column| column.head));
    for row in rows {
        out.push_str(&line(columns, &widths, row.iter().map(String::as_str)));
    }
    out
}

fn line<'a>(columns: &[Column], widths: &[usize], cells: impl Iterator<Item = &'a str>) -> String {
    let padded: Vec<String> = cells
        .zip(columns.iter().zip(widths))
        .map(|(cell, (column, width))| {
            if column.right {
                format!("{cell:>width$}")
            } else {
                format!("{cell:<width$}")
            }
        })
        .collect();
    format!("{}\n", padded.join("  ").trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(cells: &[&str]) -> Vec<String> {
        cells.iter().map(|cell| (*cell).to_owned()).collect()
    }

    #[test]
    fn columns_are_as_wide_as_their_widest_cell_and_numbers_end_together() {
        let table = render(
            &[
                Column::left("KEY"),
                Column::right("COST"),
                Column::left("NAME"),
            ],
            &[
                row(&["ARC", "0.43", "Arches"]),
                row(&["LONGER", "12.00", "x"]),
            ],
        );
        assert_eq!(
            table,
            "KEY      COST  NAME\nARC      0.43  Arches\nLONGER  12.00  x\n"
        );
    }

    #[test]
    fn a_cell_wider_than_its_head_widens_the_column_by_characters() {
        let table = render(
            &[Column::right("N"), Column::left("NAME")],
            &[row(&["1", "abc"]), row(&["1000", "d"])],
        );
        assert_eq!(table, "   N  NAME\n   1  abc\n1000  d\n");
    }

    #[test]
    fn the_last_column_leaves_no_trailing_space() {
        let table = render(
            &[Column::left("A"), Column::left("B")],
            &[row(&["long", ""])],
        );
        assert_eq!(table, "A     B\nlong\n");
    }

    #[test]
    fn names_are_ascii_without_controls() {
        assert_eq!(ascii("Login \u{1b}[31mred\u{1b}[0m"), "Login ?[31mred?[0m");
        assert_eq!(ascii("caf\u{e9}\nnext"), "caf??next");
        assert_eq!(ascii("plain text 1-2"), "plain text 1-2");
    }
}
