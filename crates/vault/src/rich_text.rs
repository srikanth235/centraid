//! THE ONE MARKDOWN READER. A note's body and a Markdown document are stored as text; this reads
//! that text into lines of typed spans (headings, lists, checklists, emphasis, code, `[[links]]`)
//! and into the tables, code blocks and pictures that take several lines or a line of their own,
//! that a shell draws without parsing anything. Every line keeps its source, so the spans write
//! back to the exact text they came from, and a checklist tap names the line it flips.
//!
//! A `[[link]]` follows the vault's own rule (`crate::commands::mention::wikilinks`): `[[` … `]]` on
//! one line with something between, the later `[[` winning when two open before one closes.
//! Anything this reader does not recognise stays as literal text.

use std::ops::Range;

pub mod edit;
mod inline;
pub mod link;
pub mod table;

pub use edit::{Edit, Format, apply, mend};
pub use table::{Align, Cell, Row, Table};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LineKind {
    Blank,
    Paragraph,
    Heading(u8),
    Bullet,
    Numbered(String),
    Check(bool),
    Quote,
    Table(Table),
    Code(Code),
    Picture(Picture),
}

/// The text between two fences, in bytes of the body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Code {
    /// The first word on the opening fence.
    pub language: String,
    pub text: String,
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub asset: String,
    pub caption: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpanKind {
    Text,
    Code,
    Link(String),
    /// A web address, whole.
    Web(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Bold,
    Italic,
    Strike,
    Highlight,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub highlight: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub kind: SpanKind,
    /// The words drawn: the text without its marks, or a link's title.
    pub text: String,
    pub marks: Marks,
    /// The source this span was read from, marks included.
    pub source: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// The first line's position in `body.split('\n')`.
    pub index: usize,
    /// How many lines of the body this is: more than one for a table and a code block.
    pub count: usize,
    /// Where it stands in the body, in bytes, without the break that ends it.
    pub start: usize,
    pub end: usize,
    pub kind: LineKind,
    /// Leading spaces before a list mark, in steps of two.
    pub depth: u32,
    /// The mark the line opened with (`"  - [x] "`, `"## "`), as written; all of a block's source.
    pub marker: String,
    pub spans: Vec<Span>,
    /// A trailing `\r`, kept so the line writes back as it was.
    pub tail: String,
}

impl Line {
    #[must_use]
    pub fn source(&self) -> String {
        let mut out = self.marker.clone();
        for span in &self.spans {
            out.push_str(&span.source);
        }
        out.push_str(&self.tail);
        out
    }

    /// The line's words, marks dropped: a table's cells, a code block's code, a picture's caption.
    #[must_use]
    pub fn words(&self) -> String {
        match &self.kind {
            LineKind::Table(table) => table
                .rows
                .iter()
                .map(Row::words)
                .filter(|words| !words.is_empty())
                .collect::<Vec<_>>()
                .join("\n"),
            LineKind::Code(code) => code.text.clone(),
            LineKind::Picture(picture) => picture.caption.clone(),
            _ => words_of(&self.spans),
        }
    }

    /// The spans of the line, or of a table's cells in the order they are drawn.
    pub fn every_span(&self) -> impl Iterator<Item = &Span> {
        let cells = match &self.kind {
            LineKind::Table(table) => table.rows.as_slice(),
            _ => &[],
        };
        let cells = cells.iter().flat_map(|row| &row.cells);
        self.spans.iter().chain(cells.flat_map(|cell| &cell.spans))
    }

    #[must_use]
    pub fn is_blank(&self) -> bool {
        self.kind == LineKind::Blank
    }

    #[must_use]
    pub fn is_item(&self) -> bool {
        is_item(&self.kind)
    }

    /// Whether this is a table, a code block or a picture, which is edited on its own.
    #[must_use]
    pub fn is_block(&self) -> bool {
        matches!(
            self.kind,
            LineKind::Table(_) | LineKind::Code(_) | LineKind::Picture(_)
        )
    }

    /// The words after the mark, in bytes of the body.
    pub(crate) fn content(&self) -> Range<usize> {
        self.start + self.marker.len()..self.end - self.tail.len()
    }
}

fn is_item(kind: &LineKind) -> bool {
    matches!(
        kind,
        LineKind::Bullet | LineKind::Numbered(_) | LineKind::Check(_)
    )
}

pub(crate) fn words_of(spans: &[Span]) -> String {
    spans.iter().map(|span| span.text.as_str()).collect()
}

#[must_use]
pub fn parse(body: &str) -> Vec<Line> {
    Reader::new(body, None).read().0
}

/// The body as it is being written, with the caret at byte `caret`: a table whose delimiter row, or
/// a code block one of whose fences, holds the caret is still words. Also whether there was one.
#[must_use]
pub fn parse_writing(body: &str, caret: usize) -> (Vec<Line>, bool) {
    Reader::new(body, Some(caret)).read()
}

/// `body` read as plain words, one line each: a text that is not Markdown.
#[must_use]
pub fn parse_plain(body: &str) -> Vec<Line> {
    raw_lines(body)
        .into_iter()
        .enumerate()
        .map(|(index, raw)| parse_line(index, raw.start, raw.text))
        .collect()
}

/// The first characters of a body as [`flat`] lines. Code still open where they were cut is code.
#[must_use]
pub fn parse_head(head: &str) -> Vec<Line> {
    let mut lines = parse(head);
    let open = lines
        .iter()
        .filter(|line| line.kind == LineKind::Paragraph)
        .find_map(|line| {
            let fence = fence_open(&head[line.start..line.end])?;
            Some(char::from(fence.mark).to_string().repeat(fence.len))
        });
    if let Some(fence) = open {
        lines = parse(&format!("{head}\n{fence}"));
    }
    let named = format!("]({ASSET}");
    lines.pop_if(|line| {
        let text = head.get(line.start..).unwrap_or_default();
        line.kind == LineKind::Paragraph && text.starts_with("![") && text.contains(&named)
    });
    flat(&lines)
}

/// Lines for text that has no page to draw a table on: each row of a table, each line of code and
/// each caption is a line of words.
#[must_use]
pub fn flat(lines: &[Line]) -> Vec<Line> {
    let mut out = Vec::new();
    for line in lines {
        let plain = |spans: Vec<Span>| Line {
            count: 1,
            kind: LineKind::Paragraph,
            marker: String::new(),
            tail: String::new(),
            spans,
            ..line.clone()
        };
        match &line.kind {
            LineKind::Table(table) => out.extend(table.rows.iter().map(|row| {
                let mut spans = Vec::new();
                for cell in row.cells.iter().filter(|cell| !cell.spans.is_empty()) {
                    if !spans.is_empty() {
                        spans.push(text_span(table::BETWEEN));
                    }
                    spans.extend(cell.spans.iter().cloned());
                }
                plain(spans)
            })),
            LineKind::Code(code) => out.extend(code.text.split('\n').map(|text| {
                let text = text.strip_suffix('\r').unwrap_or(text);
                plain(vec![Span {
                    kind: SpanKind::Code,
                    text: text.to_owned(),
                    marks: Marks::default(),
                    source: text.to_owned(),
                }])
            })),
            LineKind::Picture(picture) => out.push(plain(vec![text_span(&picture.caption)])),
            _ => out.push(line.clone()),
        }
    }
    out
}

fn text_span(text: &str) -> Span {
    Span {
        kind: SpanKind::Text,
        text: text.to_owned(),
        marks: Marks::default(),
        source: text.to_owned(),
    }
}

/// The text the lines were read from.
#[must_use]
pub fn source(lines: &[Line]) -> String {
    lines
        .iter()
        .map(Line::source)
        .collect::<Vec<_>>()
        .join("\n")
}

/// The body with the checklist item on line `index` flipped, or `None` when that line is not a
/// checklist item (the text changed under a stale tap).
#[must_use]
pub fn toggle(body: &str, index: usize) -> Option<String> {
    let line = parse(body).into_iter().find(|line| line.index == index)?;
    let LineKind::Check(done) = line.kind else {
        return None;
    };
    let open = line.start + line.marker.find('[')?;
    let mut out = body.to_owned();
    out.replace_range(open + 1..open + 2, if done { " " } else { "x" });
    Some(out)
}

/// The byte offset of the `units`th UTF-16 code unit in `text`, as the shells count a caret.
#[must_use]
pub fn byte_at(text: &str, units: usize) -> usize {
    let mut seen = 0;
    for (at, ch) in text.char_indices() {
        if seen >= units {
            return at;
        }
        seen += ch.len_utf16();
    }
    text.len()
}

/// Counts a body's places in UTF-16 units, going on from the last place asked for.
pub struct Units<'a> {
    body: &'a str,
    byte: usize,
    units: usize,
}

impl<'a> Units<'a> {
    #[must_use]
    pub fn new(body: &'a str) -> Self {
        Self {
            body,
            byte: 0,
            units: 0,
        }
    }

    pub fn at(&mut self, byte: usize) -> u32 {
        if byte < self.byte {
            self.units -= self.body[byte..self.byte].encode_utf16().count();
        } else {
            self.units += self.body[self.byte..byte].encode_utf16().count();
        }
        self.byte = byte;
        u32::try_from(self.units).unwrap_or(u32::MAX)
    }
}

/// Where a tap `within` the words drawn from source line `line` lands in the body, both in UTF-16
/// units. A tap past the words lands after them, and one in a link's title, which can be drawn in
/// other words, at the link's start. A tap on a table lands in its first cell.
#[must_use]
pub fn place(body: &str, line: u32, within: u32) -> u32 {
    let units = |text: &str| text.encode_utf16().count();
    let lines = parse(body);
    let mut count = Units::new(body);
    let Some(line) = lines
        .iter()
        .find(|each| (each.index..each.index + each.count).contains(&(line as usize)))
    else {
        return count.at(body.len());
    };
    match &line.kind {
        LineKind::Table(table) => return count.at(table.rows[0].cells[0].start),
        LineKind::Code(code) => {
            return count.at(code.start + byte_at(&code.text, within as usize));
        }
        LineKind::Picture(_) => return count.at(line.start),
        _ => {}
    }
    let mut at = count.at(line.start) as usize + units(&line.marker);
    let mut left = within as usize;
    for span in &line.spans {
        let words = units(&span.text);
        if left < words || (left == words && span.source == span.text) {
            if !matches!(span.kind, SpanKind::Link(_)) {
                let lead = span.source.find(span.text.as_str()).unwrap_or_default();
                at += units(&span.source[..lead]) + left;
            }
            return u32::try_from(at).unwrap_or(u32::MAX);
        }
        left -= words;
        at += units(&span.source);
    }
    u32::try_from(at).unwrap_or(u32::MAX)
}

struct Raw<'a> {
    start: usize,
    text: &'a str,
}

fn raw_lines(body: &str) -> Vec<Raw<'_>> {
    let mut start = 0;
    body.split('\n')
        .map(|text| {
            let raw = Raw { start, text };
            start += text.len() + 1;
            raw
        })
        .collect()
}

struct Fence<'a> {
    mark: u8,
    len: usize,
    info: &'a str,
}

fn fence_open(raw: &str) -> Option<Fence<'_>> {
    let text = raw.trim_start_matches([' ', '\t']);
    let mark = *text.as_bytes().first()?;
    if mark != b'`' && mark != b'~' {
        return None;
    }
    let len = text.bytes().take_while(|&byte| byte == mark).count();
    let info = text[len..].trim();
    (len >= 3 && !(mark == b'`' && info.contains('`'))).then_some(Fence { mark, len, info })
}

fn fence_run(raw: &str, mark: u8) -> usize {
    let text = raw.trim();
    if text.bytes().all(|byte| byte == mark) {
        text.len()
    } else {
        0
    }
}

/// The lines of `body` that stand in a code block, its fences with it: nothing in them is read as
/// Markdown, a tag or a mention.
#[must_use]
pub fn fenced(body: &str) -> Vec<Range<usize>> {
    if !body.contains("```") && !body.contains("~~~") {
        return Vec::new();
    }
    let mut reader = Reader::new(body, None);
    let mut out = Vec::new();
    let mut at = 0;
    while at < reader.lines.len() {
        match reader.code_end(at) {
            Some(close) => {
                out.push(at..close + 1);
                at = close + 1;
            }
            None => at += 1,
        }
    }
    out
}

struct Reader<'a> {
    body: &'a str,
    lines: Vec<Raw<'a>>,
    writing: Option<usize>,
    held: bool,
    unclosed: [usize; 2],
}

impl<'a> Reader<'a> {
    fn new(body: &'a str, caret: Option<usize>) -> Self {
        let lines = raw_lines(body);
        let writing =
            caret.map(|caret| lines.partition_point(|line| line.start <= caret).max(1) - 1);
        Self {
            body,
            lines,
            writing,
            held: false,
            unclosed: [usize::MAX; 2],
        }
    }

    fn read(mut self) -> (Vec<Line>, bool) {
        let mut out = Vec::new();
        let mut at = 0;
        while at < self.lines.len() {
            let line = self.line_at(at);
            at += line.count;
            out.push(line);
        }
        (out, self.held)
    }

    fn line_at(&mut self, at: usize) -> Line {
        self.code_at(at)
            .or_else(|| self.table_at(at))
            .or_else(|| self.picture_at(at))
            .unwrap_or_else(|| parse_line(at, self.lines[at].start, self.lines[at].text))
    }

    fn block(&self, at: usize, count: usize, kind: LineKind) -> Line {
        let last = &self.lines[at + count - 1];
        let start = self.lines[at].start;
        let end = last.start + last.text.len();
        Line {
            index: at,
            count,
            start,
            end,
            kind,
            depth: 0,
            marker: self.body[start..end].to_owned(),
            spans: Vec::new(),
            tail: String::new(),
        }
    }

    /// The line that closes the code block line `at` opens.
    fn code_end(&mut self, at: usize) -> Option<usize> {
        let fence = fence_open(self.lines[at].text)?;
        let without = &mut self.unclosed[usize::from(fence.mark == b'~')];
        if fence.len >= *without {
            return None;
        }
        let close = (at + 1..self.lines.len())
            .find(|&each| fence_run(self.lines[each].text, fence.mark) >= fence.len);
        if close.is_none() {
            *without = fence.len;
        }
        close
    }

    fn code_at(&mut self, at: usize) -> Option<Line> {
        let mut close = self.code_end(at)?;
        if let Some(writing) = self.writing
            && (writing == at || writing == close)
        {
            self.held = true;
            if writing == at {
                return None;
            }
            let fence = fence_open(self.lines[at].text)?;
            close = (close + 1..self.lines.len())
                .find(|&each| fence_run(self.lines[each].text, fence.mark) >= fence.len)?;
        }
        let language = fence_open(self.lines[at].text)?
            .info
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .to_owned();
        let start = self.lines[at + 1].start;
        let end = if close == at + 1 {
            start
        } else {
            let last = &self.lines[close - 1];
            last.start + last.text.strip_suffix('\r').unwrap_or(last.text).len()
        };
        let code = Code {
            language,
            text: self.body[start..end].to_owned(),
            start,
            end,
        };
        Some(self.block(at, close + 1 - at, LineKind::Code(code)))
    }

    fn table_at(&mut self, at: usize) -> Option<Line> {
        let below = self.lines.get(at + 1)?;
        let heading = self.row_at(at)?;
        let aligns = table::delimiter(below.text)?;
        if aligns.len() != heading.cells.len() {
            return None;
        }
        if self.writing == Some(at + 1) {
            self.held = true;
            return None;
        }
        let mut rows = vec![heading];
        rows.extend((at + 2..self.lines.len()).map_while(|each| self.row_at(each)));
        let count = rows.len() + 1;
        Some(self.block(at, count, LineKind::Table(Table { aligns, rows })))
    }

    fn row_at(&self, at: usize) -> Option<Row> {
        let raw = &self.lines[at];
        if !raw.text.contains('|')
            || block_mark(raw.text).0 != LineKind::Paragraph
            || fence_open(raw.text).is_some()
        {
            return None;
        }
        table::row(raw.text, raw.start)
    }

    fn picture_at(&self, at: usize) -> Option<Line> {
        let picture = picture(self.lines[at].text.trim())?;
        Some(self.block(at, 1, LineKind::Picture(picture)))
    }
}

/// `![caption](asset:<id>)`: one of the note's own attachments, drawn among its words.
fn picture(text: &str) -> Option<Picture> {
    let file = picture_file(text)?;
    let asset = text[file.clone()].strip_prefix(ASSET)?;
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '-';
    (!asset.is_empty() && asset.chars().all(plain)).then(|| Picture {
        asset: asset.to_owned(),
        caption: inline::unescaped(&text[2..file.start - 2]),
    })
}

/// What a picture's line writes before the id of the attachment it names.
pub const ASSET: &str = "asset:";

/// A picture's line as it is written.
#[must_use]
pub fn picture_line(asset: &str, caption: &str) -> String {
    format!("![{}]({ASSET}{asset})", inline::escaped(caption))
}

#[must_use]
pub fn blank_checklist(body: &str) -> bool {
    body.lines().all(|line| {
        let (kind, mark) = block_mark(line);
        matches!(kind, LineKind::Blank | LineKind::Check(false)) && line[mark..].trim().is_empty()
    })
}

fn parse_line(index: usize, start: usize, raw: &str) -> Line {
    let (content, tail) = match raw.strip_suffix('\r') {
        Some(rest) => (rest, "\r"),
        None => (raw, ""),
    };
    let (kind, marker_len) = block_mark(content);
    let depth = if is_item(&kind) {
        u32::try_from(indent_of(content) / 2).unwrap_or(u32::MAX)
    } else {
        0
    };
    let rest = &content[marker_len..];
    let spans = if matches!(kind, LineKind::Blank) {
        if rest.is_empty() {
            Vec::new()
        } else {
            vec![text_span(rest)]
        }
    } else {
        inline::read(rest)
    };
    Line {
        index,
        count: 1,
        start,
        end: start + raw.len(),
        kind,
        depth,
        marker: content[..marker_len].to_owned(),
        spans,
        tail: tail.to_owned(),
    }
}

fn indent_of(content: &str) -> usize {
    content.len() - content.trim_start_matches(' ').len()
}

/// The line's kind and the byte length of its opening mark.
fn block_mark(content: &str) -> (LineKind, usize) {
    if content.trim().is_empty() {
        return (LineKind::Blank, 0);
    }
    let hashes = content.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&hashes) && content[hashes..].starts_with(' ') {
        return (LineKind::Heading(hashes as u8), hashes + 1);
    }
    if content.starts_with("> ") {
        return (LineKind::Quote, 2);
    }
    let indent = content.len() - content.trim_start_matches(' ').len();
    let item = &content[indent..];
    for bullet in ["- ", "* ", "+ "] {
        if let Some(after) = item.strip_prefix(bullet) {
            for (box_mark, done) in [("[ ]", false), ("[x]", true), ("[X]", true)] {
                if let Some(rest) = after.strip_prefix(box_mark) {
                    if rest.is_empty() {
                        return (LineKind::Check(done), indent + 2 + 3);
                    }
                    if rest.starts_with(' ') {
                        return (LineKind::Check(done), indent + 2 + 4);
                    }
                }
            }
            return (LineKind::Bullet, indent + 2);
        }
    }
    let digits = item.bytes().take_while(u8::is_ascii_digit).count();
    if (1..=9).contains(&digits) && item[digits..].starts_with(". ") {
        return (
            LineKind::Numbered(item[..=digits].to_owned()),
            indent + digits + 2,
        );
    }
    (LineKind::Paragraph, 0)
}

/// `body` for search: its words with the marks dropped, and apart from them what a link names
/// without saying it (a web address, a title under other words).
#[must_use]
pub fn search_words(body: &str) -> (String, String) {
    let lines = parse(body);
    let mut named: Vec<&str> = Vec::new();
    for line in &lines {
        for span in line.every_span() {
            match &span.kind {
                SpanKind::Web(target) | SpanKind::Link(target) if *target != span.text => {
                    named.push(target);
                }
                _ => {}
            }
        }
    }
    let words: Vec<String> = lines.iter().map(Line::words).collect();
    (words.join("\n"), named.join("\n"))
}

/// What a body with no title is called: the words of its first line, which for a table is its
/// heading row, for a code block its first line and for a picture its caption.
#[must_use]
pub fn title_words(body: &str) -> String {
    let mut reader = Reader::new(body, None);
    let words = match reader.line_at(0).kind {
        LineKind::Table(table) => table.rows[0].words(),
        LineKind::Code(code) => code.text,
        LineKind::Picture(picture) => picture.caption,
        _ => parse_one(reader.lines[0].text).words(),
    };
    words.lines().next().unwrap_or_default().trim().to_owned()
}

/// `body` for a place that has none of its files: each picture is its caption.
#[must_use]
pub fn without_pictures(body: &str) -> String {
    if !body.contains("![") {
        return body.to_owned();
    }
    let lines: Vec<String> = parse(body)
        .iter()
        .map(|line| match &line.kind {
            LineKind::Picture(picture) => picture.caption.clone(),
            _ => line.source(),
        })
        .collect();
    lines.join("\n")
}

/// `body` with the file each `![caption](file)` line names written as `named` gives it. A line it
/// gives nothing for stays as it is, and so does one in a code block.
#[must_use]
pub fn rename_pictures(body: &str, mut named: impl FnMut(&str) -> Option<String>) -> String {
    if !body.contains("![") {
        return body.to_owned();
    }
    let code = fenced(body);
    let mut out = String::with_capacity(body.len());
    for (index, line) in body.split('\n').enumerate() {
        if index > 0 {
            out.push('\n');
        }
        let file = picture_file(line).filter(|_| !code.iter().any(|lines| lines.contains(&index)));
        match file.and_then(|file| named(&line[file.clone()]).map(|name| (file, name))) {
            Some((file, name)) => {
                out.push_str(&line[..file.start]);
                out.push_str(&name);
                out.push_str(&line[file.end..]);
            }
            None => out.push_str(line),
        }
    }
    out
}

/// Where a line that is one `![caption](file)` names the file.
fn picture_file(line: &str) -> Option<Range<usize>> {
    let text = line.trim();
    let from = line.len() - line.trim_start().len();
    let close = inline::bracket_end(text.strip_prefix('!')?)? + 1;
    let file = text[close + 1..].strip_prefix('(')?.strip_suffix(')')?;
    let start = from + close + 2;
    (!file.trim().is_empty()).then_some(start..start + file.len())
}

/// The line `raw` read on its own.
#[must_use]
pub fn parse_one(raw: &str) -> Line {
    parse_line(0, 0, raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTE: &str = "# Lisbon trip\n\
        Flights are **booked**: out on 12 December.\n\
        \n\
        Day by day is in [[Lisbon itinerary]]\n\
        Still to write: [[Packing list]] and [[ Old plan ]].\n\
        - [x] Book the flights\n\
        - [X] Book the flat in *Alfama*\n\
        - [ ] Ask [[Ana Díaz]] to water the plants\r\n\
        \x20 - [ ] Nested\n\
        - a bullet with `code`\n\
        1. first\n\
        > quoted\n\
        2*3*4 and **open and *open\n\
        #nohash and [[]] and [[unclosed";

    #[test]
    fn every_line_writes_back_to_its_source() {
        assert_eq!(source(&parse(NOTE)), NOTE);
        for body in [
            "",
            "\n",
            "a\n\nb\n",
            "**",
            "*a*b",
            "[[a [[b]]",
            "``",
            "日本 **語**",
        ] {
            assert_eq!(source(&parse(body)), body, "{body:?}");
        }
    }

    #[test]
    fn lines_have_kinds() {
        let kinds: Vec<_> = parse(NOTE).into_iter().map(|l| l.kind).collect();
        assert_eq!(
            kinds,
            vec![
                LineKind::Heading(1),
                LineKind::Paragraph,
                LineKind::Blank,
                LineKind::Paragraph,
                LineKind::Paragraph,
                LineKind::Check(true),
                LineKind::Check(true),
                LineKind::Check(false),
                LineKind::Check(false),
                LineKind::Bullet,
                LineKind::Numbered("1.".into()),
                LineKind::Quote,
                LineKind::Paragraph,
                LineKind::Paragraph,
            ]
        );
        assert_eq!(parse(NOTE)[8].depth, 1);
        assert_eq!(parse("#nohash")[0].kind, LineKind::Paragraph);
        assert_eq!(parse("- [ ]")[0].kind, LineKind::Check(false));
        assert_eq!(parse("- [ ]x")[0].kind, LineKind::Bullet);
    }

    #[test]
    fn links_follow_the_vault_rule() {
        let titles = |body: &str| -> Vec<String> {
            parse(body)
                .into_iter()
                .flat_map(|l| l.spans)
                .filter_map(|s| match s.kind {
                    SpanKind::Link(t) => Some(t),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(
            titles("see [[Plan]] and [[ plan ]] and [[Mum]]"),
            ["Plan", "plan", "Mum"]
        );
        assert!(titles("[[]] [[   ]] [[unclosed").is_empty());
        assert!(titles("[[one\ntwo]]").is_empty());
        assert_eq!(titles("[[a [[b]]"), ["b"]);
    }

    #[test]
    fn emphasis_and_code_are_spans() {
        let line = &parse("a **bold *both*** and *it* `x*y*z` 2*3*4")[0];
        let got: Vec<_> = line
            .spans
            .iter()
            .map(|s| {
                (
                    s.text.as_str(),
                    s.marks.bold,
                    s.marks.italic,
                    s.kind == SpanKind::Code,
                )
            })
            .collect();
        assert_eq!(
            got,
            vec![
                ("a ", false, false, false),
                ("bold ", true, false, false),
                ("both", true, true, false),
                (" and ", false, false, false),
                ("it", false, true, false),
                (" ", false, false, false),
                ("x*y*z", false, false, true),
                (" 2*3*4", false, false, false),
            ]
        );
        assert_eq!(parse("**open and *open")[0].words(), "**open and *open");
    }

    #[test]
    fn a_toggle_flips_only_its_line() {
        let open = toggle(NOTE, 7).unwrap();
        assert_eq!(open, NOTE.replace("- [ ] Ask [[Ana", "- [x] Ask [[Ana"));
        let closed = toggle(NOTE, 6).unwrap();
        assert_eq!(
            closed,
            NOTE.replace("- [X] Book the flat", "- [ ] Book the flat")
        );
        let nested = toggle(NOTE, 8).unwrap();
        assert_eq!(nested, NOTE.replace("  - [ ] Nested", "  - [x] Nested"));
        assert_eq!(toggle(&toggle(NOTE, 5).unwrap(), 5).unwrap(), NOTE);
    }

    #[test]
    fn a_stale_toggle_is_refused() {
        assert_eq!(toggle(NOTE, 0), None);
        assert_eq!(toggle(NOTE, 99), None);
        assert_eq!(toggle("- [ ]", 0).as_deref(), Some("- [x]"));
    }

    #[test]
    fn struck_and_highlighted_words_open_and_close_like_bold() {
        let read = |body: &str| -> Vec<(String, String)> {
            parse(body)[0]
                .spans
                .iter()
                .map(|span| {
                    let marks = span.marks;
                    let on = [
                        (marks.bold, 'b'),
                        (marks.italic, 'i'),
                        (marks.strike, 's'),
                        (marks.highlight, 'h'),
                    ];
                    let on = on.into_iter().filter(|(on, _)| *on).map(|(_, c)| c);
                    (span.text.clone(), on.collect())
                })
                .collect()
        };
        let is = |body: &str, spans: &[(&str, &str)]| {
            let spans: Vec<_> = spans
                .iter()
                .map(|(text, on)| ((*text).to_owned(), (*on).to_owned()))
                .collect();
            assert_eq!(read(body), spans, "{body}");
            assert_eq!(source(&parse(body)), body);
        };
        is("a ~~b~~ c", &[("a ", ""), ("b", "s"), (" c", "")]);
        is("==é 😀==", &[("é 😀", "h")]);
        is(
            "**a ~~b ==*c*==~~**",
            &[("a ", "b"), ("b ", "bs"), ("c", "bish")],
        );
        for plain in [
            "a == b == c",
            "x==y==z",
            "=====",
            "~~~~",
            "~~ a~~",
            "==a",
            "~a~",
        ] {
            is(plain, &[(plain, "")]);
        }
    }

    #[test]
    fn a_block_being_written_is_words_until_the_caret_leaves_its_marks() {
        let kinds = |body: &str, caret: usize| -> Vec<bool> {
            parse_writing(body, caret)
                .0
                .iter()
                .map(Line::is_block)
                .collect()
        };
        let fences = "```\nnew\n```\nold\n```";
        assert_eq!(kinds(fences, 3), [false, false, true]);
        assert_eq!(kinds(fences, 5), [true, false, false]);
        let table = "| a |\n| - |\n| b |";
        assert_eq!(kinds(table, 9), [false, false, false]);
        assert_eq!(kinds(table, 14), [true]);
        assert!(!parse_writing(table, 14).1 && parse_writing(table, 9).1);
        assert_eq!(kinds("```\nopen", 9), [false, false]);
    }

    #[test]
    fn search_reads_words_and_keeps_what_a_link_names() {
        let body = "**b** [[Plan|the plan]] [map](https://m.org) [[Hotel]]\n\n| a | b |\n| - | - |\n| [x](https://n.org) | y |\n\n![Dock](asset:77)";
        assert_eq!(
            search_words(body),
            (
                "b Plan|the plan map Hotel\n\na · b\nx · y\n\nDock".to_owned(),
                "https://m.org\nhttps://n.org".to_owned()
            )
        );
    }

    #[test]
    fn a_body_is_named_by_the_words_of_its_first_line() {
        for (body, title) in [
            ("# **Plan** a\nb", "Plan a"),
            (
                "| **Day** | | Place |\n| - | - | - |\n| x | y | z |",
                "Day · Place",
            ),
            ("```sh\nls -l\ncd\n```", "ls -l"),
            ("![Dock](asset:1)", "Dock"),
            ("![](asset:1)\nb", ""),
            ("see [the map](https://m.org)", "see the map"),
            ("```", "```"),
            ("", ""),
        ] {
            assert_eq!(title_words(body), title, "{body}");
        }
    }

    #[test]
    fn a_picture_file_is_renamed_only_on_a_line_of_its_own() {
        let body =
            "![a \\]](one.png)\r\nsee ![b](two.png)\n```\n![c](three.png)\n```\n ![d](four.png) ";
        assert_eq!(
            rename_pictures(body, |file| (file != "four.png")
                .then(|| format!("x/{file}"))),
            body.replace("(one", "(x/one")
        );
    }

    #[test]
    fn a_text_reads_flat_where_nothing_can_be_drawn_on_it() {
        let words = |lines: &[Line]| lines.iter().map(Line::words).collect::<Vec<_>>();
        let body = "| a | |\n| - | - |\n| **b** | c |\n```\nx y\nz\n```\n![Dock](asset:1)";
        assert_eq!(
            words(&flat(&parse(body))),
            ["a", "b · c", "x y", "z", "Dock"]
        );
        assert_eq!(words(&parse_head("a\n~~~~sh\n# b")), ["a", "# b"]);
        assert_eq!(words(&parse_head("a\n![Dock](asset:0")), ["a"]);
        assert_eq!(words(&parse_head("a\n![Dock](http")), ["a", "![Dock](http"]);
    }
}
