//! Every change a key makes to a body, as the text and the selection it leaves. A place is a byte of
//! the body.

use super::inline::{self, Token, TokenKind};
use super::table::{Align, Grid, Table};
use super::{
    Code, Line, LineKind, Style, block_mark, fence_open, fence_run, indent_of, is_item, parse,
    picture_line,
};
use std::ops::Range;

/// A changed body and the selection in it: one place twice for a caret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub body: String,
    pub selection: Range<usize>,
}

impl Edit {
    pub(super) fn at(body: String, caret: usize) -> Self {
        Self {
            body,
            selection: caret..caret,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Heading,
    Checklist,
    Bullets,
    Numbers,
    Mark(Style),
    Mention,
    Tag,
    Indent,
    Outdent,
    InsertTable,
    InsertCode,
    Align(Align),
    ColumnBefore,
    ColumnAfter,
    ColumnDelete,
    RowAbove,
    RowBelow,
    RowDelete,
    TableDelete,
    NextCell,
    Back,
    WriteBelow,
}

/// `body`, read as `lines`, after `format` is applied to the words `at`. `None` when the format can
/// do nothing there.
#[must_use]
pub fn apply(body: &str, lines: &[Line], at: Range<usize>, format: Format) -> Option<Edit> {
    let last = line_of(lines, at.end);
    match format {
        Format::Heading | Format::Checklist | Format::Bullets | Format::Numbers => {
            mark_lines(body, lines, at, format)
        }
        Format::Mark(style) => mark_words(body, lines, at, style),
        Format::Mention | Format::Tag => {
            if matches!(lines[last].kind, LineKind::Code(_) | LineKind::Picture(_)) {
                return None;
            }
            let mark = if format == Format::Tag { "#" } else { "@" };
            let apart = body[..at.start]
                .chars()
                .next_back()
                .is_some_and(|c| !c.is_whitespace());
            let text = format!("{}{mark}", if apart { " " } else { "" });
            let caret = at.start + text.len();
            let mut out = body.to_owned();
            out.insert_str(at.start, &text);
            Some(Edit::at(out, caret))
        }
        Format::Indent | Format::Outdent => {
            if let LineKind::Code(code) = &lines[last].kind {
                shift_code(body, code, at, format == Format::Indent)
            } else {
                shift_items(body, lines, at, format == Format::Indent)
            }
        }
        Format::InsertTable => {
            let (text, words) = Grid::new(2, 2).write(0, 0);
            let (out, start) = insert_block(body, lines, at.end, &text, "\n\n");
            Some(Edit::at(out, start + words.start))
        }
        Format::InsertCode => {
            let (out, start) = insert_block(body, lines, at.end, "```\n\n```", "\n");
            Some(Edit::at(out, start + 4))
        }
        Format::Back => back(body, lines, at.start),
        Format::WriteBelow => {
            let last = lines.last()?;
            Some(match &last.kind {
                LineKind::Table(_) => step_below(body.to_owned(), body.len(), 2),
                LineKind::Code(_) | LineKind::Picture(_) => {
                    step_below(body.to_owned(), body.len(), 1)
                }
                _ => Edit::at(body.to_owned(), body.len()),
            })
        }
        _ => match &lines[last].kind {
            LineKind::Table(table) => change_table(body, lines, last, table, at.end, format),
            _ => None,
        },
    }
}

/// The body as it should stand after the member typed: `after` is what the shell sent, its caret
/// at byte `caret`, and `before` with its `lines` is what they typed into. `None` when the typing
/// stands as it is.
#[must_use]
pub fn mend(before: &str, lines: &[Line], after: &str, caret: usize) -> Option<Edit> {
    let kept = after.len() - caret;
    let until = before.len().checked_sub(kept)?;
    if before.as_bytes()[until..] != after.as_bytes()[caret..] {
        return None;
    }
    let mut from = before.as_bytes()[..until]
        .iter()
        .zip(&after.as_bytes()[..caret])
        .take_while(|(old, new)| old == new)
        .count();
    while !(before.is_char_boundary(from) && after.is_char_boundary(from)) {
        from -= 1;
    }
    let typed = &after[from..caret];
    let index = line_of(lines, from);
    let line = &lines[index];
    if until > line.end {
        return None;
    }
    match &line.kind {
        LineKind::Code(code) if code.start <= from && until <= code.end => {
            mend_code(before, line, code, after, from..caret)
        }
        LineKind::Table(table) if !table.is_even() => {
            let end = line.end + after.len() - before.len();
            let read = parse(&after[line.start..end]);
            let [read] = read.as_slice() else {
                return None;
            };
            let LineKind::Table(table) = &read.kind else {
                return None;
            };
            let at = caret - line.start;
            let (row, column) = table.cell_at(at);
            let left = table.rows[row]
                .cells
                .get(column)
                .map_or(0, |cell| cell.end.saturating_sub(at.max(cell.start)));
            let grid = Grid::of(&after[line.start..end], table);
            let edit = grid.put(after, line.start..end, row, column);
            let caret = edit.selection.end - left;
            Some(Edit::at(edit.body, caret))
        }
        LineKind::Table(_) | LineKind::Code(_) | LineKind::Picture(_) => None,
        _ if typed == "\n" && from == line.end && opens_code(before, line) => {
            let mut out = after.to_owned();
            out.insert_str(caret, "\n```");
            Some(Edit::at(out, caret))
        }
        LineKind::Blank
            if index > 0
                && matches!(lines[index - 1].kind, LineKind::Table(_))
                && !after[line.start..caret].trim().is_empty() =>
        {
            let mut out = after.to_owned();
            out.insert(line.start, '\n');
            Some(Edit::at(out, caret + 1))
        }
        _ if typed.ends_with('\n') => continue_list(after, from, caret),
        LineKind::Numbered(_) if typed.starts_with('\n') => {
            let edit = renumbered(Edit::at(after.to_owned(), caret), line.start, 2);
            (edit.body != after).then_some(edit)
        }
        _ => None,
    }
}

fn line_of(lines: &[Line], at: usize) -> usize {
    lines.partition_point(|line| line.start <= at).max(1) - 1
}

/// The words a mark or a link may be written in around byte `at`: the line's after its own mark, or
/// one cell's.
pub(super) fn content_at(lines: &[Line], at: usize) -> Option<Range<usize>> {
    let line = &lines[line_of(lines, at)];
    match &line.kind {
        LineKind::Code(_) | LineKind::Picture(_) => None,
        LineKind::Table(table) => {
            let (row, column) = table.cell_at(at);
            let row = &table.rows[row];
            Some(row.cells.get(column).map_or(row.end..row.end, |cell| {
                cell.start.min(at.max(cell.from))..cell.end.max(at.min(cell.until))
            }))
        }
        _ => Some(line.content()),
    }
}

struct Splice {
    at: Range<usize>,
    text: String,
    /// A place where the text goes in stands after it, not before.
    inside: bool,
}

fn splice(body: &str, mut splices: Vec<Splice>, selection: Range<usize>) -> Edit {
    splices.sort_by_key(|each| (each.at.start, each.at.end));
    let moved = |place: usize| {
        let mut out = place;
        for each in &splices {
            let (from, until) = (each.at.start, each.at.end);
            if place > until || (place == until && (from < until || each.inside)) {
                out = out + each.text.len() + from - until;
            } else {
                if place > from {
                    out = out - place + from + each.text.len();
                }
                break;
            }
        }
        out
    };
    let selection = moved(selection.start)..moved(selection.end);
    let mut out = String::with_capacity(body.len());
    let mut at = 0;
    for each in &splices {
        out.push_str(&body[at..each.at.start]);
        out.push_str(&each.text);
        at = each.at.end;
    }
    out.push_str(&body[at..]);
    Edit {
        body: out,
        selection,
    }
}

fn chosen<'a>(lines: &'a [Line], at: &Range<usize>) -> &'a [Line] {
    let first = line_of(lines, at.start);
    let last = if at.end > at.start {
        line_of(lines, at.end - 1).max(first)
    } else {
        first
    };
    &lines[first..=last]
}

fn is_kind(kind: &LineKind, format: Format) -> bool {
    matches!(
        (kind, format),
        (LineKind::Heading(_), Format::Heading)
            | (LineKind::Check(_), Format::Checklist)
            | (LineKind::Bullet, Format::Bullets)
            | (LineKind::Numbered(_), Format::Numbers)
    )
}

/// One mark on every line chosen in place of the one each had, or none when every line has it. A
/// checklist item stays one, so a second tap never drops its tick.
fn mark_lines(body: &str, lines: &[Line], selection: Range<usize>, format: Format) -> Option<Edit> {
    let words: Vec<&Line> = chosen(lines, &selection)
        .iter()
        .filter(|line| !line.is_block())
        .collect();
    let some_words = words.iter().any(|line| !line.is_blank());
    let words: Vec<&Line> = words
        .into_iter()
        .filter(|line| !some_words || !line.is_blank())
        .collect();
    let first = words.first()?;
    let off = format != Format::Checklist && words.iter().all(|line| is_kind(&line.kind, format));
    let mut splices = Vec::new();
    for line in &words {
        if !off && is_kind(&line.kind, format) {
            continue;
        }
        let indent = if line.is_item() {
            indent_of(&line.marker)
        } else {
            0
        };
        let keeps_indent = !off && format != Format::Heading;
        let from = line.start + if keeps_indent { indent } else { 0 };
        splices.push(Splice {
            at: from..line.start + line.marker.len(),
            text: match format {
                _ if off => "",
                Format::Heading => "# ",
                Format::Checklist => "- [ ] ",
                Format::Bullets => "- ",
                _ => "1. ",
            }
            .to_owned(),
            inside: true,
        });
    }
    let start = first.start;
    let count = chosen(lines, &selection).len();
    Some(renumbered(splice(body, splices, selection), start, count))
}

/// The numbered items of the list around `at` counted again. An item set further in starts at 1.
fn renumbered(edit: Edit, at: usize, chosen: usize) -> Edit {
    let body = edit.body.as_str();
    let line_start = |at: usize| body[..at].rfind('\n').map_or(0, |found| found + 1);
    let item = |start: usize| {
        let line = body[start..].split('\n').next().unwrap_or_default();
        let (kind, _) = block_mark(line);
        (is_item(&kind).then_some(kind), line)
    };
    let mut from = line_start(at.min(body.len()));
    while from > 0 {
        let above = line_start(from - 1);
        if item(above).0.is_none() {
            break;
        }
        from = above;
    }
    let mut counted: Vec<Option<u64>> = Vec::new();
    let mut splices = Vec::new();
    let mut left = chosen;
    let mut start = from;
    loop {
        let (kind, line) = item(start);
        if start >= at {
            if kind.is_none() && left == 0 {
                break;
            }
            left = left.saturating_sub(1);
        }
        let indent = indent_of(line);
        let depth = (indent / 2).min(64);
        match kind {
            None => counted.clear(),
            Some(LineKind::Numbered(number)) => {
                counted.resize(depth + 1, None);
                let written = number.trim_end_matches('.').parse().unwrap_or(1);
                let next = match counted[depth] {
                    Some(above) => above + 1,
                    None if depth > 0 => 1,
                    None => written,
                };
                counted[depth] = Some(next);
                if next != written {
                    let from = start + indent;
                    splices.push(Splice {
                        at: from..from + number.len(),
                        text: format!("{next}."),
                        inside: false,
                    });
                }
            }
            Some(_) => {
                counted.resize(depth + 1, None);
                counted[depth] = None;
            }
        }
        start += line.len() + 1;
        if start > body.len() {
            break;
        }
    }
    if splices.is_empty() {
        return edit;
    }
    splice(&edit.body, splices, edit.selection)
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '\'' | '’')
}

/// The word that ends at or runs over byte `at`.
fn word_at(body: &str, room: &Range<usize>, at: usize) -> Option<Range<usize>> {
    let before = &body[room.start..at];
    let from = room.start + before.trim_end_matches(is_word).len();
    let after = &body[at..room.end];
    let until = at + after.len() - after.trim_start_matches(is_word).len();
    (from < at && body[from..until].contains(char::is_alphanumeric)).then_some(from..until)
}

fn mark_words(body: &str, lines: &[Line], selection: Range<usize>, style: Style) -> Option<Edit> {
    let mark = style.mark();
    if selection.is_empty() {
        let room = content_at(lines, selection.start)?;
        let at = selection.start.clamp(room.start, room.end);
        let tokens = inline::tokens(&body[room.clone()], room.start);
        if let Some(token) = around(&tokens, style, &(at..at)) {
            return Some(splice(body, off(token, mark), at..at));
        }
        let whole = tokens
            .iter()
            .find(|token| {
                matches!(token.kind, TokenKind::Whole(_))
                    && token.at.start < at
                    && at < token.at.end
            })
            .map(|token| token.at.clone());
        if let Some(word) = whole.or_else(|| word_at(body, &room, at)) {
            return Some(splice(body, on(body, &room, &tokens, word, style), at..at));
        }
        let apart = body[at..room.end].starts_with(char::is_alphanumeric);
        let text = format!("{mark}text{mark}{}", if apart { " " } else { "" });
        let from = at + mark.len();
        let mut out = body.to_owned();
        out.insert_str(at, &text);
        return Some(Edit {
            body: out,
            selection: from..from + 4,
        });
    }
    let mut picked: Vec<(Range<usize>, Vec<Token>, Range<usize>)> = Vec::new();
    for line in chosen(lines, &selection) {
        let rooms = match &line.kind {
            LineKind::Code(_) | LineKind::Picture(_) | LineKind::Blank => Vec::new(),
            LineKind::Table(table) => table
                .rows
                .iter()
                .flat_map(|row| row.cells.iter().map(|cell| cell.start..cell.end))
                .collect(),
            _ => vec![line.content()],
        };
        for room in rooms {
            let from = selection.start.max(room.start);
            let until = selection.end.min(room.end);
            if from >= until {
                continue;
            }
            let words = &body[from..until];
            let from = from + words.len() - words.trim_start().len();
            let until = from + words.trim().len();
            if from < until {
                let tokens = inline::tokens(&body[room.clone()], room.start);
                picked.push((room, tokens, from..until));
            }
        }
    }
    if picked.is_empty() {
        return mark_words(body, lines, selection.start..selection.start, style);
    }
    let on_already: Vec<Option<&Token>> = picked
        .iter()
        .map(|(_, tokens, words)| around(tokens, style, words))
        .collect();
    let mut splices = Vec::new();
    if on_already.iter().all(Option::is_some) {
        for token in on_already.into_iter().flatten() {
            splices.extend(off(token, mark));
        }
        splices.dedup_by(|a, b| a.at == b.at);
    } else {
        for ((room, tokens, words), already) in picked.iter().zip(on_already) {
            if already.is_none() {
                splices.extend(on(body, room, tokens, words.clone(), style));
            }
        }
    }
    Some(splice(body, splices, selection))
}

fn around<'a>(tokens: &'a [Token], style: Style, words: &Range<usize>) -> Option<&'a Token> {
    tokens.iter().find(|token| {
        token.kind == TokenKind::Styled(style)
            && token.at.start <= words.start
            && words.end <= token.at.end
    })
}

fn off(token: &Token, mark: &str) -> Vec<Splice> {
    let gone = |at: Range<usize>| Splice {
        at,
        text: String::new(),
        inside: false,
    };
    vec![
        gone(token.at.start..token.at.start + mark.len()),
        gone(token.at.end - mark.len()..token.at.end),
    ]
}

/// The mark written around `words`, which grow to whole words and over any mark they cut in two.
fn on(
    body: &str,
    room: &Range<usize>,
    tokens: &[Token],
    words: Range<usize>,
    style: Style,
) -> Vec<Splice> {
    let Range {
        start: mut from,
        end: mut until,
    } = words;
    loop {
        let (was_from, was_until) = (from, until);
        if body[room.start..from].ends_with(char::is_alphanumeric) {
            from = room.start
                + body[room.start..from]
                    .trim_end_matches(char::is_alphanumeric)
                    .len();
        }
        if body[until..room.end].starts_with(char::is_alphanumeric) {
            until = room.end
                - body[until..room.end]
                    .trim_start_matches(char::is_alphanumeric)
                    .len();
        }
        for token in tokens {
            let Range { start, end } = token.at;
            if end <= from || until <= start {
                continue;
            }
            let width = match &token.kind {
                TokenKind::Styled(each) => each.mark().len(),
                TokenKind::Whole(_) => 0,
            };
            let within = start <= from && until <= end && (start, end) != (from, until);
            match &token.kind {
                TokenKind::Styled(each) if *each != style && within => {
                    from = from.max(start + width);
                    until = until.min(end - width);
                }
                _ => {
                    from = from.min(start);
                    until = until.max(end);
                }
            }
        }
        if (from, until) == (was_from, was_until) {
            break;
        }
    }
    let mut out: Vec<Splice> = tokens
        .iter()
        .filter(|token| {
            token.kind == TokenKind::Styled(style)
                && from <= token.at.start
                && token.at.end <= until
        })
        .flat_map(|token| off(token, style.mark()))
        .collect();
    out.push(Splice {
        at: from..from,
        text: style.mark().to_owned(),
        inside: true,
    });
    out.push(Splice {
        at: until..until,
        text: style.mark().to_owned(),
        inside: false,
    });
    out
}

/// The items chosen moved one level in or out, each with the items under it.
fn shift_items(body: &str, lines: &[Line], at: Range<usize>, deeper: bool) -> Option<Edit> {
    let first = line_of(lines, at.start);
    let last = first + chosen(lines, &at).len();
    let mut above = first
        .checked_sub(1)
        .map(|above| &lines[above])
        .filter(|line| line.is_item())
        .map(|line| line.depth);
    let mut splices = Vec::new();
    let mut index = first;
    while index < last {
        let line = &lines[index];
        let under = lines[index + 1..]
            .iter()
            .take_while(|each| each.is_item() && each.depth > line.depth)
            .count();
        let moves = line.is_item()
            && if deeper {
                above.is_some_and(|above| line.depth <= above)
            } else {
                line.depth > 0
            };
        if !moves {
            above = line.is_item().then_some(line.depth);
            index += 1;
            continue;
        }
        for each in &lines[index..=index + under] {
            splices.push(if deeper {
                Splice {
                    at: each.start..each.start,
                    text: "  ".to_owned(),
                    inside: true,
                }
            } else {
                Splice {
                    at: each.start..each.start + 2,
                    text: String::new(),
                    inside: false,
                }
            });
        }
        above = Some(if deeper {
            line.depth + 1
        } else {
            line.depth - 1
        });
        index += 1 + under;
    }
    if splices.is_empty() {
        return None;
    }
    let count = splices.len().max(last - first);
    Some(renumbered(
        splice(body, splices, at),
        lines[first].start,
        count,
    ))
}

fn shift_code(body: &str, code: &Code, at: Range<usize>, deeper: bool) -> Option<Edit> {
    let mut start = code.start;
    let splices: Vec<Splice> = code
        .text
        .split('\n')
        .filter_map(|line| {
            let from = start;
            start += line.len() + 1;
            let chosen = at.start < start && (from < at.end || from <= at.start);
            if !chosen {
                return None;
            }
            let width = if deeper { 0 } else { indent_of(line).min(2) };
            (deeper || width > 0).then(|| Splice {
                at: from..from + width,
                text: if deeper { "  " } else { "" }.to_owned(),
                inside: true,
            })
        })
        .collect();
    (!splices.is_empty()).then(|| splice(body, splices, at))
}

/// `block` put among the lines near byte `at`, a blank line on each side of it: in the place of a
/// blank line, before a line the caret starts, and after any other. `tail` ends a body it ends.
fn insert_block(body: &str, lines: &[Line], at: usize, block: &str, tail: &str) -> (String, usize) {
    let index = line_of(lines, at);
    let line = &lines[index];
    let (above, below) = if line.is_blank() {
        (index, index + 1)
    } else if at == line.start && !line.is_block() {
        (index, index)
    } else {
        (index + 1, index + 1)
    };
    let mut out = String::with_capacity(body.len() + block.len() + 4);
    match lines.get(above) {
        Some(next) => out.push_str(&body[..next.start]),
        None => {
            out.push_str(body);
            out.push('\n');
        }
    }
    if above > 0 && !lines[above - 1].is_blank() {
        out.push('\n');
    }
    let start = out.len();
    out.push_str(block);
    match lines.get(below) {
        Some(next) => {
            out.push('\n');
            if !next.is_blank() {
                out.push('\n');
            }
            out.push_str(&body[next.start..]);
        }
        None => out.push_str(tail),
    }
    (out, start)
}

/// `body` without line `index`, and without one of the two blank lines that would then meet.
fn take_out(body: &str, lines: &[Line], index: usize) -> Edit {
    let blank = |at: Option<usize>| at.and_then(|at| lines.get(at)).is_none_or(Line::is_blank);
    let mut next = index + 1;
    if blank(index.checked_sub(1)) && next < lines.len() && blank(Some(next)) {
        next += 1;
    }
    let head = &body[..lines[index].start];
    let (body, caret) = match lines.get(next) {
        Some(line) => (format!("{head}{}", &body[line.start..]), head.len()),
        None => {
            let head = head.strip_suffix('\n').unwrap_or(head);
            (head.to_owned(), head.len())
        }
    };
    Edit::at(body, caret)
}

/// The caret on the `count`th blank line below the block that ends at byte `at`, made if it is not
/// there.
fn step_below(mut body: String, mut at: usize, count: usize) -> Edit {
    for _ in 0..count {
        let next = body[at..].find('\n').map(|found| at + found + 1);
        at = match next {
            Some(next)
                if body[next..]
                    .split('\n')
                    .next()
                    .is_some_and(|line| line.trim().is_empty()) =>
            {
                next
            }
            _ => {
                let end = next.map_or(body.len(), |next| next - 1);
                body.insert(end, '\n');
                end + 1
            }
        };
    }
    Edit::at(body, at)
}

fn back(body: &str, lines: &[Line], at: usize) -> Option<Edit> {
    let index = line_of(lines, at);
    let line = &lines[index];
    if let LineKind::Code(code) = &line.kind {
        return code
            .text
            .trim()
            .is_empty()
            .then(|| take_out(body, lines, index));
    }
    if at != line.start || line.is_block() {
        return None;
    }
    let above = index.checked_sub(1)?;
    let caret = match &lines[above].kind {
        LineKind::Table(table) => {
            let row = table.rows.last()?;
            row.cells
                .get(table.aligns.len() - 1)
                .map_or(row.end, |cell| cell.end)
        }
        LineKind::Code(code) => code.end,
        LineKind::Picture(_) => return Some(take_out(body, lines, above)),
        _ => return None,
    };
    Some(Edit::at(body.to_owned(), caret))
}

fn change_table(
    body: &str,
    lines: &[Line],
    index: usize,
    table: &Table,
    at: usize,
    format: Format,
) -> Option<Edit> {
    let old = lines[index].start..lines[index].end;
    let mut grid = Grid::of(body, table);
    let (mut row, mut column) = table.cell_at(at);
    let columns = grid.aligns.len();
    let empty_row = || vec![String::new(); columns];
    match format {
        Format::Align(align) => grid.aligns[column] = align,
        Format::ColumnBefore | Format::ColumnAfter => {
            column += usize::from(format == Format::ColumnAfter);
            grid.aligns.insert(column, Align::Unset);
            for cells in &mut grid.rows {
                cells.insert(column, String::new());
            }
        }
        Format::ColumnDelete if columns > 1 => {
            grid.aligns.remove(column);
            for cells in &mut grid.rows {
                cells.remove(column);
            }
            column = column.min(columns - 2);
        }
        Format::RowAbove | Format::RowBelow => {
            row += usize::from(format == Format::RowBelow);
            grid.rows.insert(row, empty_row());
        }
        Format::RowDelete if grid.rows.len() > 1 => {
            grid.rows.remove(row);
            row = row.min(grid.rows.len() - 1);
        }
        Format::ColumnDelete | Format::RowDelete | Format::TableDelete => {
            return Some(take_out(body, lines, index));
        }
        Format::NextCell => {
            let last_row = row + 1 == grid.rows.len();
            if last_row && row > 0 && grid.rows[row].iter().all(String::is_empty) {
                grid.rows.remove(row);
                let edit = grid.put(body, old.clone(), 0, 0);
                let end = old.start + grid.write(0, 0).0.len();
                return Some(step_below(edit.body, end, 2));
            }
            if column + 1 < columns {
                column += 1;
            } else {
                column = 0;
                row += 1;
                if last_row {
                    grid.rows.push(empty_row());
                }
            }
            let there = table.rows.get(row).and_then(|row| row.cells.get(column));
            if let Some(cell) = there {
                return Some(Edit::at(body.to_owned(), cell.end));
            }
        }
        _ => return None,
    }
    Some(grid.put(body, old, row, column))
}

/// Typing in a code block: a Return on its empty last line leaves it, and a line that would close it
/// is kept as code by longer fences.
fn mend_code(
    before: &str,
    line: &Line,
    code: &Code,
    after: &str,
    typed: Range<usize>,
) -> Option<Edit> {
    let grown = |end: usize| end + after.len() - before.len();
    if &after[typed.clone()] == "\n" && typed.start == code.end {
        let last_is_empty = code.text.is_empty() || code.text.ends_with('\n');
        if last_is_empty {
            let mut out = before.to_owned();
            let mut end = line.end;
            if code.text.ends_with('\n') {
                out.remove(code.end - 1);
                end -= 1;
            }
            return Some(step_below(out, end, 1));
        }
    }
    let no_line = code.text.is_empty() && !before[code.start..].starts_with(['\n', '\r']);
    let mut out = after.to_owned();
    let mut caret = typed.end;
    if no_line && !typed.is_empty() {
        out.insert(caret, '\n');
    }
    let fence = fence_open(&before[line.start..code.start])?;
    let longest = after[code.start..grown(code.end)]
        .split('\n')
        .map(|text| fence_run(text, fence.mark))
        .max()
        .unwrap_or_default();
    if longest >= fence.len {
        let more = char::from(fence.mark)
            .to_string()
            .repeat(longest + 1 - fence.len);
        let close = out.len() - (before.len() - line.end);
        out.insert_str(close, &more);
        let open = line.start + indent_of(&before[line.start..]);
        out.insert_str(open, &more);
        caret += more.len();
    }
    (out != after).then(|| Edit::at(out, caret))
}

/// Whether `line` is a fence that opens a code block, not one that closes the block above it.
fn opens_code(body: &str, line: &Line) -> bool {
    fence_open(&body[line.start..line.end]).is_some()
        && !parse(body).iter().any(|each| {
            matches!(each.kind, LineKind::Code(_))
                && each.start < line.start
                && each.end == line.end
        })
}

/// A Return typed after an item starts the next one (a checklist item unticked, a number one
/// higher); a Return on an empty item ends the list, taking its mark away.
fn continue_list(after: &str, from: usize, caret: usize) -> Option<Edit> {
    let at = caret - 1;
    if after[from..at].contains('\n') {
        return None;
    }
    let start = after[..at].rfind('\n').map_or(0, |found| found + 1);
    let head = &after[start..at];
    let rest = after[caret..].split('\n').next().unwrap_or_default();
    let (kind, mark_len) = block_mark(head);
    let indent = &head[..indent_of(head)];
    let item = &head[indent.len()..];
    let next = match kind {
        LineKind::Bullet => format!("{indent}{}", &item[..2]),
        LineKind::Check(_) => format!("{indent}{}[ ] ", &item[..2]),
        LineKind::Numbered(number) => {
            let number: u64 = number.trim_end_matches('.').parse().ok()?;
            format!("{indent}{}. ", number.saturating_add(1))
        }
        _ => return None,
    };
    if head[mark_len..].trim().is_empty() && rest.trim().is_empty() {
        return Some(Edit::at(
            format!("{}{}", &after[..start], &after[caret..]),
            start,
        ));
    }
    let edit = Edit::at(
        format!("{}{next}{}", &after[..caret], &after[caret..]),
        caret + next.len(),
    );
    Some(renumbered(edit, start, 2))
}

/// `body` with a picture put where the caret stood, and the caret on the blank line below it.
#[must_use]
pub fn insert_picture(body: &str, lines: &[Line], at: usize, asset: &str, caption: &str) -> Edit {
    let line = picture_line(asset, caption);
    let (out, start) = insert_block(body, lines, at, &line, "\n");
    step_below(out, start + line.len(), 1)
}

/// `body` with the picture on source line `index` moved past the next thing written above or below.
#[must_use]
pub fn move_picture(body: &str, lines: &[Line], index: usize, up: bool) -> Option<String> {
    let at = lines.iter().position(|line| line.index == index)?;
    let other = if up {
        lines[..at].iter().rposition(|line| !line.is_blank())?
    } else {
        at + 1 + lines[at + 1..].iter().position(|line| !line.is_blank())?
    };
    let mut parts: Vec<&str> = lines
        .iter()
        .map(|line| &body[line.start..line.end])
        .collect();
    parts.swap(at, other);
    Some(parts.join("\n"))
}

#[must_use]
pub fn caption_picture(body: &str, line: &Line, asset: &str, caption: &str) -> String {
    let mut out = body.to_owned();
    out.replace_range(line.start..line.end, &picture_line(asset, caption));
    out
}

#[must_use]
pub fn remove_picture(body: &str, lines: &[Line], index: usize) -> Option<Edit> {
    let at = lines.iter().position(|line| line.index == index)?;
    Some(take_out(body, lines, at))
}

/// `body` without the pictures that name `asset`; `None` when none does.
#[must_use]
pub fn without_asset(body: &str, asset: &str) -> Option<String> {
    let mut out = None;
    loop {
        let now = out.as_deref().unwrap_or(body);
        let lines = parse(now);
        let named = |line: &Line| matches!(&line.kind, LineKind::Picture(picture) if picture.asset == asset);
        let Some(at) = lines.iter().position(named) else {
            return out;
        };
        out = Some(take_out(now, &lines, at).body);
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Units, byte_at, place, source, table::Align, toggle};
    use super::*;

    fn marked(text: &str) -> (String, Range<usize>) {
        let from = text.find('‸').expect("a caret");
        let body = text.replacen('‸', "", 1);
        let until = body.find('‸').unwrap_or(from);
        (body.replace('‸', ""), from..until)
    }

    fn shown(edit: &Edit) -> String {
        let mut out = edit.body.clone();
        out.insert(edit.selection.end, '‸');
        if !edit.selection.is_empty() {
            out.insert(edit.selection.start, '‸');
        }
        out
    }

    fn go(text: &str, format: Format) -> Option<String> {
        let (body, at) = marked(text);
        let lines = parse(&body);
        assert_eq!(source(&lines), body);
        apply(&body, &lines, at, format).map(|edit| shown(&edit))
    }

    #[track_caller]
    fn is(text: &str, format: Format, after: &str) {
        assert_eq!(go(text, format).as_deref(), Some(after), "{text:?}");
    }

    fn typed(before: &str, after: &str) -> Option<String> {
        let (after, at) = marked(after);
        mend(before, &parse(before), &after, at.end).map(|edit| shown(&edit))
    }

    const BOLD: Format = Format::Mark(Style::Bold);
    const ITALIC: Format = Format::Mark(Style::Italic);

    #[test]
    fn a_line_takes_one_mark_and_gives_it_back() {
        use Format::{Bullets, Checklist, Heading, Numbers};
        is("‸", Heading, "# ‸");
        is("‸alpha\nbeta‸", Heading, "# ‸alpha\n# beta‸");
        is("## Plan‸", Heading, "Plan‸");
        is("Intro‸", Checklist, "- [ ] Intro‸");
        is("M‸ilk\nEg‸gs", Checklist, "- [ ] M‸ilk\n- [ ] Eg‸gs");
        is(
            "‸- [x] Mix\nBake‸\nCool",
            Checklist,
            "‸- [x] Mix\n- [ ] Bake‸\nCool",
        );
        is("- [ ] ‸A\n- [X] B‸", Checklist, "- [ ] ‸A\n- [X] B‸");
        is("Line\n‸", Bullets, "Line\n- ‸");
        is("- Milk‸", Bullets, "Milk‸");
        is("  - Milk‸", Bullets, "Milk‸");
        is("‸Milk\nEggs‸", Numbers, "1. ‸Milk\n2. Eggs‸");
        is("3. Milk\nEggs‸", Numbers, "3. Milk\n4. Eggs‸");
        is("- ‸Milk\n  - Eggs‸", Numbers, "1. ‸Milk\n  1. Eggs‸");
        is("12. Milk‸", Numbers, "Milk‸");
        is("- Milk‸", Checklist, "- [ ] Milk‸");
        is("## Plan‸", Bullets, "- Plan‸");
        is("> Said‸", Bullets, "- Said‸");
        is("‸\nNext", Bullets, "- ‸\nNext");
        is("‸a\n\nb‸", Bullets, "- ‸a\n\n- b‸");
        is("été 😀‸ x", Heading, "# été 😀‸ x");
    }

    #[test]
    fn a_mark_goes_round_words_and_comes_off_again() {
        is("‸", BOLD, "**‸text‸**");
        is("mid ‸text‸ end", BOLD, "mid **‸text‸** end");
        is("mid **‸text‸** end", BOLD, "mid ‸text‸ end");
        is("left ‸right", ITALIC, "left *‸text‸* right");
        is("left ‸", ITALIC, "left *‸text‸*");
        is("lef‸t right", ITALIC, "*lef‸t* right");
        is("left‸ right", ITALIC, "*left‸* right");
        is("so *‸soon*", ITALIC, "so ‸soon");
        is("Go ‸😀‸", ITALIC, "Go *‸😀‸*");
        is("‸", Format::Mark(Style::Strike), "~~‸text‸~~");
        is("‸été‸ là", Format::Mark(Style::Strike), "~~‸été‸~~ là");
        is("a ==b‸c== d", Format::Mark(Style::Highlight), "a b‸c d");
        is("‸a b‸", Format::Mark(Style::Highlight), "==‸a b‸==");
        is("**‸a b‸**", ITALIC, "***‸a b‸***");
        is("***‸a b‸***", BOLD, "*‸a b‸*");
        is("wo‸r‸d go", BOLD, "**wo‸r‸d** go");
        is("‸aa **bb‸ cc** dd", BOLD, "**‸aa bb‸ cc** dd");
        is("‸a *b‸ c* d", BOLD, "**‸a *b‸ c*** d");
        is(
            "- ‸Milk\n- [ ] Eggs‸\n",
            BOLD,
            "- **‸Milk**\n- [ ] **Eggs‸**\n",
        );
        is("- **‸Milk**\n- **Eggs‸**", BOLD, "- ‸Milk\n- Eggs‸");
        is("see [[Pl‸an]] now", BOLD, "see **[[Pl‸an]]** now");
        is(
            "| a | b |\n| --- | --- |\n| ‸ | d |",
            BOLD,
            "| a | b |\n| --- | --- |\n| **‸text‸** | d |",
        );
        is(
            "| a | b |\n| --- | --- |\n| x\\|y‸ | d |",
            BOLD,
            "| a | b |\n| --- | --- |\n| x\\|**y‸** | d |",
        );
        assert_eq!(go("```\n‸code‸\n```", BOLD), None);
        for text in ["‸a b‸", "‸aa **bb‸ cc** dd", "‸a *b‸ c* d", "x ‸~~a~~ b‸"] {
            let once = go(text, BOLD).unwrap();
            let (body, _) = marked(&once);
            assert!(
                parse(&body)[0].spans.iter().any(|span| span.marks.bold),
                "{once}"
            );
            let twice = marked(&go(&once, BOLD).unwrap()).0;
            assert!(!twice.contains("**"), "{twice}");
        }
    }

    #[test]
    fn a_mention_and_a_tag_stand_apart_from_the_word_before() {
        is("Ask‸", Format::Mention, "Ask @‸");
        is("Ask ‸", Format::Mention, "Ask @‸");
        is("Pack‸", Format::Tag, "Pack #‸");
        is("Pack\n‸", Format::Tag, "Pack\n#‸");
        assert_eq!(go("```\nx‸\n```", Format::Tag), None);
    }

    #[test]
    fn an_item_moves_with_what_is_under_it_and_numbers_are_counted_again() {
        use Format::{Indent, Outdent};
        is("- a\n- b‸", Indent, "- a\n  - b‸");
        assert_eq!(go("- a‸", Indent), None);
        assert_eq!(go("a\n- b‸", Indent), None);
        assert_eq!(go("- a\n  - b‸", Indent), None);
        assert_eq!(go("- a‸", Outdent), None);
        assert_eq!(go("plain‸", Indent), None);
        is("1. a\n2. b‸\n3. c", Indent, "1. a\n  1. b‸\n2. c");
        is("1. a\n  1. b‸\n2. c", Outdent, "1. a\n2. b‸\n3. c");
        is("- a\n- b‸\n  - c\n- d", Indent, "- a\n  - b‸\n    - c\n- d");
        is("- a\n  - b‸\n    - c", Outdent, "- a\n- b‸\n  - c");
        is("- a\n- ‸b\n- [ ] c‸", Indent, "- a\n  - ‸b\n  - [ ] c‸");
        is(
            "1. a\n2. b\n  1. c‸\n  2. d\n3. e",
            Outdent,
            "1. a\n2. b\n3. c‸\n  1. d\n4. e",
        );
        is("```\na‸\n  b\n```", Indent, "```\n  a‸\n  b\n```");
        is("```\n‸a\n  b‸\n```", Indent, "```\n  ‸a\n    b‸\n```");
        is("```\na\n   b‸\n```", Outdent, "```\na\n b‸\n```");
        assert_eq!(go("```\na‸\n```", Outdent), None);
    }

    #[test]
    fn a_block_goes_in_with_a_blank_line_on_each_side() {
        let table = "| ‸ |  |\n| --- | --- |\n|  |  |";
        let at = |before: &str, after: &str| format!("{before}{table}{after}");
        is("‸", Format::InsertTable, &at("", "\n\n"));
        is("words‸", Format::InsertTable, &at("words\n\n", "\n\n"));
        is(
            "wo‸rds\nmore",
            Format::InsertTable,
            &at("words\n\n", "\n\nmore"),
        );
        is("a\n‸b", Format::InsertTable, &at("a\n\n", "\n\nb"));
        is("a\n\n‸\n\nb", Format::InsertTable, &at("a\n\n", "\n\nb"));
        is("a\n‸\nb", Format::InsertTable, &at("a\n\n", "\n\nb"));
        is("- a‸\n- b", Format::InsertCode, "- a\n\n```\n‸\n```\n\n- b");
        is("‸", Format::InsertCode, "```\n‸\n```\n");
        let (body, at) = marked("été 😀‸\nnext");
        let lines = parse(&body);
        assert_eq!(
            shown(&insert_picture(&body, &lines, at.end, "a-1", "Dock [2]\n")),
            "été 😀\n\n![Dock \\[2\\]](asset:a-1)\n‸\nnext"
        );
        assert_eq!(
            shown(&insert_picture("", &parse(""), 0, "a-1", "")),
            "![](asset:a-1)\n‸"
        );
    }

    const TABLE: &str = "| a | b |\n| --- | :-: |\n| c | d |";

    #[test]
    fn a_table_is_changed_by_the_cell_the_caret_is_in() {
        use Format::{
            ColumnAfter, ColumnBefore, ColumnDelete, RowAbove, RowBelow, RowDelete, TableDelete,
        };
        let c = "| a | b |\n| --- | :-: |\n| c‸ | d |";
        is(
            c,
            ColumnBefore,
            "| a | b |\n| --- | --- | :---: |\n| c | d |"
                .replace("| a | b", "|  | a | b")
                .replace("| c | d", "| ‸ | c | d")
                .as_str(),
        );
        is(
            c,
            ColumnAfter,
            "| a |  | b |\n| --- | --- | :---: |\n| c | ‸ | d |",
        );
        is(c, ColumnDelete, "| b |\n| :---: |\n| d‸ |");
        is(
            "| a | b |\n| --- | :-: |\n| c | d‸ |",
            ColumnDelete,
            "| a |\n| --- |\n| c‸ |",
        );
        is(
            c,
            RowAbove,
            "| a | b |\n| --- | :---: |\n| ‸ |  |\n| c | d |",
        );
        is(
            c,
            RowBelow,
            "| a | b |\n| --- | :---: |\n| c | d |\n| ‸ |  |",
        );
        is(c, RowDelete, "| a‸ | b |\n| --- | :---: |");
        is(
            "| a‸ | b |\n| --- | --- |\n| c | d |",
            RowDelete,
            "| c‸ | d |\n| --- | --- |",
        );
        is(
            "| a‸ | b |\n| --- | --- |\n| c | d |",
            RowAbove,
            "| ‸ |  |\n| --- | --- |\n| a | b |\n| c | d |",
        );
        is("x\n\n| a‸ |\n| --- |\n\ny", ColumnDelete, "x\n\n‸y");
        is("x\n\n| a‸ |\n| --- |\n\ny", RowDelete, "x\n\n‸y");
        is("x\n| a‸ |\n| --- |\ny", TableDelete, "x\n‸y");
        is("x\n\n| a‸ |\n| --- |", TableDelete, "x\n‸");
        is("| a‸ |\n| --- |", TableDelete, "‸");
        is(
            c,
            Format::Align(Align::Start),
            "| a | b |\n| :--- | :---: |\n| c‸ | d |",
        );
        is(
            c,
            Format::Align(Align::Center),
            "| a | b |\n| :---: | :---: |\n| c‸ | d |",
        );
        is(
            c,
            Format::Align(Align::End),
            "| a | b |\n| ---: | :---: |\n| c‸ | d |",
        );
        for format in [
            ColumnBefore,
            RowBelow,
            TableDelete,
            Format::NextCell,
            Format::Align(Align::End),
        ] {
            assert_eq!(go("a‸", format), None);
            assert_eq!(go("```\na‸\n```", format), None);
        }
    }

    #[test]
    fn return_walks_a_table_and_leaves_it_from_an_empty_last_row() {
        let go = |text: &str, after: &str| is(text, Format::NextCell, after);
        go(
            "| a‸ | b |\n| --- | --- |\n| c | d |",
            "| a | b‸ |\n| --- | --- |\n| c | d |",
        );
        go(
            "| a | b‸ |\n| --- | --- |\n| c | d |",
            "| a | b |\n| --- | --- |\n| c‸ | d |",
        );
        go(
            "| a | b |\n| --- | --- |\n| c | d‸ |",
            "| a | b |\n| --- | --- |\n| c | d |\n| ‸ |  |",
        );
        go(
            "| a | b‸ |\n| --- | --- |",
            "| a | b |\n| --- | --- |\n| ‸ |  |",
        );
        go(
            "| a | b |\n| --- | --- |\n| c | d |\n| ‸ |  |",
            "| a | b |\n| --- | --- |\n| c | d |\n\n‸",
        );
        go(
            "| a | b |\n| --- | --- |\n|  | ‸ |\n\nx",
            "| a | b |\n| --- | --- |\n\n‸\nx",
        );
        go(
            "| a | b |\n| --- | --- |\n|  | ‸ |\n\n\nx",
            "| a | b |\n| --- | --- |\n\n‸\nx",
        );
        go(
            "| a |‸ b |\n| --- | --- |\n| c |",
            "| a | b |\n| --- | --- |\n| c‸ |",
        );
        go(
            "| a | b |\n| --- | --- |\n| c‸ |",
            "| a | b |\n| --- | --- |\n| c | ‸ |",
        );
    }

    #[test]
    fn a_ragged_table_is_evened_out_only_when_it_is_typed_in() {
        let ragged = "| a | b |\r\n|---|---|\r\n| c |\r\n| d | e | f |\r\nafter";
        assert_eq!(source(&parse(ragged)), ragged);
        assert_eq!(
            typed(
                ragged,
                "| ax‸ | b |\r\n|---|---|\r\n| c |\r\n| d | e | f |\r\nafter"
            )
            .as_deref(),
            Some("| ax‸ | b |\r\n| --- | --- |\r\n| c |  |\r\n| d | e |\r\nafter")
        );
        assert_eq!(
            typed(
                ragged,
                "| a | b |\r\n|---|---|\r\n| c |x‸\r\n| d | e | f |\r\nafter"
            )
            .as_deref(),
            Some("| a | b |\r\n| --- | --- |\r\n| c | x‸ |\r\n| d | e |\r\nafter")
        );
        assert_eq!(typed(TABLE, "| a | b |\n| --- | :-: |\n| c | dx‸ |"), None);
        assert_eq!(
            typed("| a |\n| - |\n", "| a |\n| - |\nw‸").as_deref(),
            Some("| a |\n| - |\n\nw‸")
        );
    }

    #[test]
    fn return_opens_and_leaves_a_code_block() {
        assert_eq!(
            typed("a\n```sh", "a\n```sh\n‸").as_deref(),
            Some("a\n```sh\n‸\n```")
        );
        assert_eq!(typed("```\nb\n```", "```\nb\n\n‸\n```"), None);
        assert_eq!(
            typed("```\nb\n\n```\nc", "```\nb\n\n‸\n```\nc").as_deref(),
            Some("```\nb\n```\n‸\nc")
        );
        assert_eq!(
            typed("```\n\n```", "```\n\n‸\n```").as_deref(),
            Some("```\n\n```\n‸")
        );
        assert_eq!(typed("```\nb\n```", "```\nb\n‸\n```"), None);
        assert_eq!(
            typed("```\n```", "```\nx‸```").as_deref(),
            Some("```\nx‸\n```")
        );
        assert_eq!(typed("```\n- a\n```", "```\n- a\n‸\n```"), None);
        assert_eq!(
            typed("```\na\n\n```\nz", "```\na\n```‸\n```\nz").as_deref(),
            Some("````\na\n```‸\n````\nz")
        );
        assert_eq!(typed("```\na\n```", "```\na\n```\n‸"), None);
        assert_eq!(
            typed("a\n```", "a\n```\n‸").as_deref(),
            Some("a\n```\n‸\n```")
        );
    }

    #[test]
    fn return_after_an_item_starts_the_next_and_on_an_empty_one_ends_the_list() {
        let go = |before: &str, after: &str| typed(before, after);
        assert_eq!(go("- milk", "- milk\n‸").as_deref(), Some("- milk\n- ‸"));
        assert_eq!(go("* milk", "* milk\n‸").as_deref(), Some("* milk\n* ‸"));
        assert_eq!(
            go("- [x] milk", "- [x] milk\n‸").as_deref(),
            Some("- [x] milk\n- [ ] ‸")
        );
        assert_eq!(
            go("9. nine", "9. nine\n‸").as_deref(),
            Some("9. nine\n10. ‸")
        );
        assert_eq!(go("  - in", "  - in\n‸").as_deref(), Some("  - in\n  - ‸"));
        assert_eq!(
            go("- milkbread", "- milk\n‸bread").as_deref(),
            Some("- milk\n- ‸bread")
        );
        assert_eq!(
            go("1. a\n2. b", "1. a\n‸\n2. b").as_deref(),
            Some("1. a\n2. ‸\n3. b")
        );
        assert_eq!(
            go("- milk\n- ", "- milk\n- \n‸").as_deref(),
            Some("- milk\n‸")
        );
        assert_eq!(
            go("- milk\n- [ ] ", "- milk\n- [ ] \n‸").as_deref(),
            Some("- milk\n‸")
        );
        assert_eq!(go("- é 😀", "- é 😀\n‸").as_deref(), Some("- é 😀\n- ‸"));
        assert_eq!(
            go("- [ ] ", "- [ ] Hat\n‸").as_deref(),
            Some("- [ ] Hat\n- [ ] ‸")
        );
        assert_eq!(go("plain", "plain\n‸"), None);
        assert_eq!(go("- milk\n", "- milk\n\n‸"), None);
        assert_eq!(go("- milk", "- milks‸"), None);
        assert_eq!(go("- milk", "- milk\n\n‸"), None);
        assert_eq!(go("- milk", "- milk\nx\n‸"), None);
        assert_eq!(go("- milk", "- mil‸"), None);
        assert_eq!(
            go("1. a\n2. b", "1. a\n2. ‸\n2. b").as_deref(),
            Some("1. a\n2. ‸\n3. b")
        );
        assert_eq!(go("1. a", "1. a\n2. ‸"), None);
    }

    #[test]
    fn return_leaves_what_both_phones_expect() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../contracts/screens/note-formatting.json"
        );
        let cases: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        for case in cases["returns"].as_array().unwrap() {
            let before = case["before"].as_str().unwrap();
            let at = byte_at(before, case["caret"].as_u64().unwrap() as usize);
            let mut after = before.to_owned();
            after.insert(at, '\n');
            let edit = mend(before, &parse(before), &after, at + 1)
                .unwrap_or_else(|| Edit::at(after, at + 1));
            assert_eq!(edit.body, case["after"].as_str().unwrap(), "{before:?}");
            assert_eq!(
                Units::new(&edit.body).at(edit.selection.start),
                case["newCaret"].as_u64().unwrap() as u32
            );
        }
    }

    #[test]
    fn backspace_after_a_block_goes_into_it_or_takes_the_picture() {
        is(
            "| a |\n| --- |\n| b |\n‸x",
            Format::Back,
            "| a |\n| --- |\n| b‸ |\nx",
        );
        is("```\ncode\n```\n‸x", Format::Back, "```\ncode‸\n```\nx");
        is("a\n\n![](asset:1)\n‸\nx", Format::Back, "a\n\n‸x");
        is("a\n```\n‸\n```\nb", Format::Back, "a\n‸b");
        assert_eq!(go("a\n‸b", Format::Back), None);
        assert_eq!(go("```\nx\n```\ny‸", Format::Back), None);
    }

    #[test]
    fn a_tap_below_the_last_block_makes_room_for_words() {
        is("| a |\n| --- |‸", Format::WriteBelow, "| a |\n| --- |\n\n‸");
        is("![](asset:1)‸", Format::WriteBelow, "![](asset:1)\n‸");
        is("```\n```‸", Format::WriteBelow, "```\n```\n‸");
        is("‸words", Format::WriteBelow, "words‸");
    }

    #[test]
    fn a_picture_moves_is_captioned_and_leaves() {
        let body = "a\n\n![x](asset:1)\n\n| t |\n| - |\n| u |\n![y](asset:1)";
        let lines = parse(body);
        assert_eq!(
            move_picture(body, &lines, 2, true).as_deref(),
            Some("![x](asset:1)\n\na\n\n| t |\n| - |\n| u |\n![y](asset:1)")
        );
        assert_eq!(
            move_picture(body, &lines, 2, false).as_deref(),
            Some("a\n\n| t |\n| - |\n| u |\n\n![x](asset:1)\n![y](asset:1)")
        );
        assert_eq!(move_picture(body, &lines, 7, false), None);
        assert_eq!(
            move_picture("![x](asset:1)", &parse("![x](asset:1)"), 0, true),
            None
        );
        assert_eq!(
            remove_picture(body, &lines, 2).unwrap().body,
            "a\n\n| t |\n| - |\n| u |\n![y](asset:1)"
        );
        assert_eq!(
            without_asset(body, "1").as_deref(),
            Some("a\n\n| t |\n| - |\n| u |")
        );
        assert_eq!(without_asset(body, "2"), None);
    }

    #[test]
    fn a_table_is_never_read_out_of_step_with_its_text() {
        let body = "x | y\nz\n| a \\| b | c |\n| :-- | --: |\n| ** d ** |\nend\n```\n| q |\n| - |\n```\n```\nopen";
        assert_eq!(source(&parse(body)), body);
        let kinds: Vec<_> = parse(body)
            .iter()
            .map(|line| (line.index, line.count, line.is_block()))
            .collect();
        assert_eq!(
            kinds,
            [
                (0, 1, false),
                (1, 1, false),
                (2, 3, true),
                (5, 1, false),
                (6, 4, true),
                (10, 1, false),
                (11, 1, false)
            ]
        );
        let lines = parse(body);
        let LineKind::Table(table) = &lines[2].kind else {
            panic!("a table");
        };
        assert_eq!(table.rows[0].cells[0].text, "a | b");
        assert_eq!(table.aligns, [Align::Start, Align::End]);
        assert_eq!(place(body, 2, 0), 10);
        assert_eq!(place(body, 7, 2), 59);
        assert_eq!(toggle("```\n- [ ] a\n```", 1), None);
    }
}
