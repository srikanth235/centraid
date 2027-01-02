//! A Markdown pipe table: how a row is cut into cells, and the table written again after a change.

use super::{Edit, Span, inline, words_of};

/// What stands between two cells where a row is read as one line of words.
pub(super) const BETWEEN: &str = " · ";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    /// `---`: no side was chosen, and it is drawn from the start.
    #[default]
    Unset,
    Start,
    Center,
    End,
}

/// The rows as they are written: one can hold fewer or more cells than there are `aligns`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Table {
    pub aligns: Vec<Align>,
    pub rows: Vec<Row>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub start: usize,
    /// After the last thing written in the row.
    pub end: usize,
    pub cells: Vec<Cell>,
}

/// One cell; every place is in bytes of the body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    pub spans: Vec<Span>,
    /// The cell as it is written, with `\|` read as `|`.
    pub text: String,
    pub start: usize,
    pub end: usize,
    /// The whole room between the bars, spaces included.
    pub from: usize,
    pub until: usize,
}

impl Row {
    #[must_use]
    pub fn words(&self) -> String {
        self.cells
            .iter()
            .map(|cell| words_of(&cell.spans))
            .filter(|words| !words.is_empty())
            .collect::<Vec<_>>()
            .join(BETWEEN)
    }
}

impl Table {
    /// Whether every row holds one cell for each column.
    #[must_use]
    pub fn is_even(&self) -> bool {
        self.rows
            .iter()
            .all(|row| row.cells.len() == self.aligns.len())
    }

    /// The row and column byte `at` of the body stands in.
    pub(super) fn cell_at(&self, at: usize) -> (usize, usize) {
        let row = self.rows.partition_point(|row| row.start <= at).max(1) - 1;
        let cells = &self.rows[row].cells;
        let column = match cells.last() {
            Some(last) if at > last.until => cells.len(),
            _ => cells.partition_point(|cell| cell.from <= at).max(1) - 1,
        };
        let last = if self.rows[row].cells.len() < self.aligns.len() {
            self.aligns.len() - 1
        } else {
            self.aligns.len().min(cells.len()) - 1
        };
        (row, column.min(last))
    }
}

/// Where each unescaped `|` stands.
fn bars(text: &str) -> impl Iterator<Item = usize> + '_ {
    text.match_indices('|')
        .map(|(at, _)| at)
        .filter(|&at| at == 0 || text.as_bytes()[at - 1] != b'\\')
}

pub(super) fn row(raw: &str, start: usize) -> Option<Row> {
    let content = raw.trim_end();
    let lead = content.len() - content.trim_start().len();
    let bars: Vec<usize> = bars(content).collect();
    let (&first, &last) = (bars.first()?, bars.last()?);
    let mut edges = Vec::with_capacity(bars.len() + 2);
    if first != lead {
        edges.push(None);
    }
    edges.extend(bars.iter().map(|&at| Some(at)));
    let open_end = last + 1 != content.len();
    let mut cells = Vec::with_capacity(edges.len());
    for (at, edge) in edges.iter().enumerate() {
        let from = edge.map_or(lead, |bar| bar + 1);
        let until = match edges.get(at + 1) {
            Some(next) => next.unwrap_or(content.len()),
            None if open_end => content.len(),
            None => break,
        };
        cells.push(cell(content, from, until, start));
    }
    (!cells.is_empty()).then(|| Row {
        start,
        end: start + content.len(),
        cells,
    })
}

fn cell(content: &str, from: usize, until: usize, base: usize) -> Cell {
    let room = &content[from..until];
    let written = room.trim();
    let start = if written.is_empty() {
        from + room.len().min(1)
    } else {
        from + room.len() - room.trim_start().len()
    };
    let text = written.replace("\\|", "|");
    Cell {
        spans: inline::read(&text),
        text,
        start: base + start,
        end: base + start + written.len(),
        from: base + from,
        until: base + until,
    }
}

/// The columns a delimiter row (`| :--- | ---: |`) names.
pub(super) fn delimiter(raw: &str) -> Option<Vec<Align>> {
    let content = raw.trim();
    if !content.contains('|')
        || !content
            .bytes()
            .all(|byte| matches!(byte, b'|' | b'-' | b':' | b' ' | b'\t'))
    {
        return None;
    }
    let content = content.strip_prefix('|').unwrap_or(content);
    let content = content.strip_suffix('|').unwrap_or(content);
    content
        .split('|')
        .map(|cell| {
            let cell = cell.trim();
            let dashes = cell.strip_prefix(':').unwrap_or(cell);
            let dashes = dashes.strip_suffix(':').unwrap_or(dashes);
            if dashes.is_empty() || !dashes.bytes().all(|byte| byte == b'-') {
                return None;
            }
            Some(match (cell.starts_with(':'), cell.ends_with(':')) {
                (false, false) => Align::Unset,
                (true, false) => Align::Start,
                (true, true) => Align::Center,
                (false, true) => Align::End,
            })
        })
        .collect()
}

/// A table being changed: every row has one cell for each column, each as it is written.
#[derive(Clone, Debug)]
pub(super) struct Grid {
    pub aligns: Vec<Align>,
    pub rows: Vec<Vec<String>>,
    broken_by: &'static str,
}

impl Grid {
    pub fn new(columns: usize, rows: usize) -> Self {
        Self {
            aligns: vec![Align::Unset; columns],
            rows: vec![vec![String::new(); columns]; rows],
            broken_by: "\n",
        }
    }

    pub fn of(body: &str, table: &Table) -> Self {
        let columns = table.aligns.len();
        let rows = table
            .rows
            .iter()
            .map(|row| {
                let mut cells: Vec<String> = row
                    .cells
                    .iter()
                    .take(columns)
                    .map(|cell| body[cell.start..cell.end].to_owned())
                    .collect();
                cells.resize(columns, String::new());
                cells
            })
            .collect();
        Self {
            aligns: table.aligns.clone(),
            rows,
            broken_by: if body[table.rows[0].end..].starts_with("\r\n") {
                "\r\n"
            } else {
                "\n"
            },
        }
    }

    /// The table as text, and where the words of the cell at `row` and `column` stand in it.
    pub fn write(&self, row: usize, column: usize) -> (String, std::ops::Range<usize>) {
        let mut out = String::new();
        let mut at = 0..0;
        for (r, cells) in self.rows.iter().enumerate() {
            if r > 0 {
                out.push_str(self.broken_by);
            }
            out.push('|');
            for (c, words) in cells.iter().enumerate() {
                out.push(' ');
                if (r, c) == (row, column) {
                    at = out.len()..out.len() + words.len();
                }
                out.push_str(words);
                out.push_str(" |");
            }
            if r == 0 {
                out.push_str(self.broken_by);
                out.push('|');
                for align in &self.aligns {
                    out.push_str(match align {
                        Align::Unset => " --- |",
                        Align::Start => " :--- |",
                        Align::Center => " :---: |",
                        Align::End => " ---: |",
                    });
                }
            }
        }
        (out, at)
    }

    /// `body` with this table in the place of `lines`, the caret after the words of one cell.
    pub fn put(&self, body: &str, old: std::ops::Range<usize>, row: usize, column: usize) -> Edit {
        let (text, at) = self.write(row, column);
        let tail = if body[old.clone()].ends_with('\r') {
            "\r"
        } else {
            ""
        };
        let caret = old.start + at.end;
        let mut out = body.to_owned();
        out.replace_range(old, &(text + tail));
        Edit::at(out, caret)
    }
}
