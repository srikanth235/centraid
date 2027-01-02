//! The vault's text reader drawn: its lines as the wire's, with each link resolved and each
//! checklist item given its tap.

use std::ops::Range;

use crate::room::selector::{Handler, Sel};
use crate::room::{blocks, export};
use crate::strings::{Locale, fill, notes as words, shared};
use centraid_api_proto::core_v1 as wire;

pub use centraid_vault::rich_text::*;

const EN: Locale = Locale::En;

/// How a `[[title]]` reads once resolved against the vault.
pub struct LinkTarget {
    pub kind: wire::RoomRichSpanKind,
    pub hue_key: String,
    pub selector_id: String,
    /// What the span reads when the target's own title is not the words typed: a mention
    /// follows its target's rename.
    pub label: Option<String>,
}

impl LinkTarget {
    /// A link that opens nothing here.
    #[must_use]
    pub fn still(kind: wire::RoomRichSpanKind) -> Self {
        Self {
            kind,
            hue_key: String::new(),
            selector_id: String::new(),
            label: None,
        }
    }
}

/// What a web address in the drawn words does.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Address {
    Opens,
    /// It is drawn as its words.
    Words,
    /// It is drawn as it was typed.
    Typed,
}

/// What the drawn words answer to. The defaults are for words that only open what they name.
pub trait Taps {
    /// What the selectors of the lines begin with, where a room draws several texts.
    fn key(&self) -> &str {
        "words"
    }

    /// Called for every `[[title]]` in the order they are written.
    fn link(&mut self, sel: &mut Sel, title: &str) -> LinkTarget {
        let _ = (sel, title);
        LinkTarget::still(wire::RoomRichSpanKind::Text)
    }

    fn check(&mut self, sel: &mut Sel, line: usize) -> String {
        let _ = (sel, line);
        String::new()
    }

    fn address(&self) -> Address {
        Address::Opens
    }

    /// Whether the room answers `web:edit:<n>` and `web:remove:<n>`, `n` being the address's place
    /// among the body's web links.
    fn edits_links(&self) -> bool {
        false
    }

    fn picture(&mut self, sel: &mut Sel, line: usize, picture: &Picture) -> wire::RoomRichPicture {
        let _ = (sel, line);
        wire::RoomRichPicture {
            caption: picture.caption.clone(),
            ..Default::default()
        }
    }
}

/// Words that are only read: a version, a note in Trash.
pub struct Still;

impl Taps for Still {
    fn address(&self) -> Address {
        Address::Words
    }
}

/// The wire lines of `body`, read into `lines`.
pub fn wire_lines(
    sel: &mut Sel,
    body: &str,
    lines: &[Line],
    taps: &mut dyn Taps,
) -> Vec<wire::RoomRichLine> {
    let mut drawing = Drawing {
        sel,
        units: Units::new(body),
        taps,
        webs: 0,
    };
    lines.iter().map(|line| drawing.line(line)).collect()
}

struct Drawing<'a, 'b> {
    sel: &'a mut Sel,
    units: Units<'b>,
    taps: &'a mut dyn Taps,
    webs: usize,
}

impl Drawing<'_, '_> {
    fn line(&mut self, line: &Line) -> wire::RoomRichLine {
        let spans = self.spans(&line.spans);
        let mut out = still_line(line, spans);
        match &line.kind {
            LineKind::Check(done) => {
                out.toggle_selector_id = self.taps.check(self.sel, line.index);
                let words = if *done {
                    shared::check_done(EN)
                } else {
                    shared::check_open(EN)
                };
                out.a11y_label = fill(&words, &[("text", &spoken(&out.spans))]);
            }
            LineKind::Table(table) => out.table = Some(self.table(table)),
            LineKind::Code(code) => out.code = Some(self.code(line.index, code)),
            LineKind::Picture(picture) => {
                out.picture = Some(self.taps.picture(self.sel, line.index, picture));
            }
            _ if out.spans.iter().any(|span| {
                matches!(
                    span.kind(),
                    wire::RoomRichSpanKind::Missing | wire::RoomRichSpanKind::Trashed
                )
            }) =>
            {
                out.a11y_label = spoken(&out.spans);
            }
            _ => {}
        }
        out
    }

    fn spans(&mut self, spans: &[Span]) -> Vec<wire::RoomRichSpan> {
        spans
            .iter()
            .map(|span| match &span.kind {
                SpanKind::Text => wire_span(wire::RoomRichSpanKind::Text, span),
                SpanKind::Code => wire_span(wire::RoomRichSpanKind::Code, span),
                SpanKind::Web(address) => self.web(span, address),
                SpanKind::Link(title) => {
                    let target = self.taps.link(self.sel, title);
                    let mut out = wire_span(target.kind, span);
                    out.hue_key = target.hue_key;
                    out.selector_id = target.selector_id;
                    if let Some(label) = target.label {
                        out.text = label;
                    }
                    out
                }
            })
            .collect()
    }

    fn web(&mut self, span: &Span, address: &str) -> wire::RoomRichSpan {
        let nth = self.webs;
        self.webs += 1;
        let words = wire_span(wire::RoomRichSpanKind::Text, span);
        match self.taps.address() {
            Address::Opens => {}
            Address::Words => return words,
            Address::Typed => {
                return wire::RoomRichSpan {
                    text: span.source.clone(),
                    ..words
                };
            }
        }
        let key = format!("{}/web/{nth}", self.taps.key());
        let open = Handler::Tag(format!("{}{address}", export::OPEN));
        let mut item = |id: &str, label: &str, icon: &str, handler: Handler| {
            let at = format!("{key}/{id}");
            blocks::iconed_item(blocks::menu_item(self.sel, &at, label, handler), icon)
        };
        let mut items = vec![
            item("open", &words::link_open(EN), "OpenExternal", open.clone()),
            item(
                "copy",
                &words::link_copy(EN),
                "Copy",
                export::copies(address, &words::link_copied(EN)),
            ),
        ];
        if self.taps.edits_links() {
            items.push(item(
                "edit",
                &words::link_edit(EN),
                "Pencil",
                Handler::Tag(format!("web:edit:{nth}")),
            ));
            if span.source.starts_with('[') {
                items.push(item(
                    "remove",
                    &words::link_remove(EN),
                    "Unlink",
                    Handler::Tag(format!("web:remove:{nth}")),
                ));
            }
        }
        wire::RoomRichSpan {
            kind: wire::RoomRichSpanKind::Web as i32,
            url: address.to_owned(),
            selector_id: self.sel.on(key.clone(), open),
            menu: Some(wire::RoomMenu {
                title: address.to_owned(),
                ..blocks::menu(
                    &format!("{key}/menu"),
                    vec![blocks::menu_section("", items)],
                    self.sel,
                )
            }),
            ..words
        }
    }

    /// A row written with too few cells is drawn with empty ones, and the cells of one with too many
    /// are left out; neither changes what is written.
    fn table(&mut self, table: &Table) -> wire::RoomRichTable {
        let mut rows = Vec::with_capacity(table.rows.len());
        for row in &table.rows {
            let mut cells = Vec::with_capacity(row.cells.len());
            for cell in &row.cells {
                cells.push(wire::RoomRichCell {
                    spans: self.spans(&cell.spans),
                    text: cell.text.clone(),
                    start: self.units.at(cell.start),
                    end: self.units.at(cell.end),
                });
            }
            let after = self.units.at(row.end);
            cells.resize(
                table.aligns.len(),
                wire::RoomRichCell {
                    start: after,
                    end: after,
                    ..Default::default()
                },
            );
            rows.push(wire::RoomRichRow { cells });
        }
        let aligns = table.aligns.iter().map(|align| match align {
            Align::Unset | Align::Start => wire::RoomRichAlign::Start,
            Align::Center => wire::RoomRichAlign::Center,
            Align::End => wire::RoomRichAlign::End,
        });
        wire::RoomRichTable {
            aligns: aligns.map(|align| align as i32).collect(),
            rows,
        }
    }

    fn code(&mut self, line: usize, code: &Code) -> wire::RoomRichCode {
        let copy = (self.taps.address() == Address::Opens).then(|| {
            blocks::action(
                self.sel,
                &format!("{}/code/{line}", self.taps.key()),
                &words::code_copy(EN),
                "Copy",
                export::copies(&code.text, &words::version_copied(EN)),
            )
        });
        wire::RoomRichCode {
            label: code_label(&code.language),
            text: code.text.clone(),
            copy,
            start: self.units.at(code.start),
            end: self.units.at(code.end),
        }
    }
}

fn spoken(spans: &[wire::RoomRichSpan]) -> String {
    spans
        .iter()
        .map(|span| match span.kind() {
            wire::RoomRichSpanKind::Missing => {
                fill(&shared::link_missing(EN), &[("text", &span.text)])
            }
            wire::RoomRichSpanKind::Trashed => {
                fill(&shared::link_trashed(EN), &[("text", &span.text)])
            }
            _ => span.text.clone(),
        })
        .collect()
}

fn code_label(language: &str) -> String {
    match language.to_ascii_lowercase().as_str() {
        "" => words::code_plain(EN),
        "sh" | "bash" | "zsh" | "shell" => words::code_shell(EN),
        _ => {
            let mut letters = language.chars();
            let first = letters.next().into_iter().flat_map(char::to_uppercase);
            first.chain(letters).collect()
        }
    }
}

/// `body` cut where it stops being running text. `lines` is how it reads while it is written, the
/// caret at byte `caret`, and `rich` the same body drawn. The cell being written keeps the spaces
/// typed before the caret, which are not part of a cell otherwise.
#[must_use]
pub fn wire_parts(
    body: &str,
    lines: &[Line],
    rich: &[wire::RoomRichLine],
    caret: Option<usize>,
) -> Vec<wire::RoomNotePart> {
    let mut units = Units::new(body);
    let mut parts = Vec::new();
    let mut words: Option<Range<usize>> = None;
    for line in lines {
        let kind = match &line.kind {
            LineKind::Table(_) => wire::RoomNotePartKind::Table,
            LineKind::Code(_) => wire::RoomNotePartKind::Code,
            LineKind::Picture(_) => wire::RoomNotePartKind::Picture,
            _ => {
                words = Some(words.map_or(line.start, |words| words.start)..line.end);
                continue;
            }
        };
        parts.extend(words.take().map(|words| text_part(&mut units, words)));
        let mut drawn = drawn_as(body, rich, line);
        if let (LineKind::Table(table), Some(drawn), Some(caret)) =
            (&line.kind, &mut drawn.table, caret)
        {
            for (row, drawn) in table.rows.iter().zip(&mut drawn.rows) {
                for (cell, drawn) in row.cells.iter().zip(&mut drawn.cells) {
                    if cell.end < caret && caret <= cell.until {
                        drawn.text = body[cell.start..caret].replace("\\|", "|");
                        drawn.end = units.at(caret);
                    }
                }
            }
        }
        parts.push(wire::RoomNotePart {
            kind: kind as i32,
            start: units.at(line.start),
            end: units.at(line.end),
            table: drawn.table,
            code: drawn.code,
            picture: drawn.picture,
        });
    }
    parts.extend(words.map(|words| text_part(&mut units, words)));
    parts
}

fn text_part(units: &mut Units<'_>, words: Range<usize>) -> wire::RoomNotePart {
    wire::RoomNotePart {
        kind: wire::RoomNotePartKind::Text as i32,
        start: units.at(words.start),
        end: units.at(words.end),
        ..Default::default()
    }
}

/// The drawn line of a block. A block that reads another way while a mark above it is being written is
/// drawn with nothing in it to tap.
fn drawn_as(body: &str, rich: &[wire::RoomRichLine], line: &Line) -> wire::RoomRichLine {
    let same = |drawn: &&wire::RoomRichLine| {
        drawn.kind() == kind_parts(&line.kind).0
            && match (&line.kind, &drawn.code) {
                (LineKind::Code(code), Some(drawn)) => code.text == drawn.text,
                _ => true,
            }
    };
    rich.binary_search_by_key(&line.index, |drawn| drawn.source_line as usize)
        .ok()
        .and_then(|at| rich.get(at))
        .filter(same)
        .cloned()
        .unwrap_or_else(|| {
            wire_lines(
                &mut Sel::default(),
                body,
                std::slice::from_ref(line),
                &mut Still,
            )
            .remove(0)
        })
}

fn kind_parts(kind: &LineKind) -> (wire::RoomRichLineKind, u32, bool, String) {
    match kind {
        LineKind::Blank => (wire::RoomRichLineKind::Blank, 0, false, String::new()),
        LineKind::Paragraph => (wire::RoomRichLineKind::Paragraph, 0, false, String::new()),
        LineKind::Heading(level) => (
            wire::RoomRichLineKind::Heading,
            u32::from(*level),
            false,
            String::new(),
        ),
        LineKind::Bullet => (wire::RoomRichLineKind::Bullet, 0, false, String::new()),
        LineKind::Numbered(label) => (wire::RoomRichLineKind::Numbered, 0, false, label.clone()),
        LineKind::Check(done) => (wire::RoomRichLineKind::Check, 0, *done, String::new()),
        LineKind::Quote => (wire::RoomRichLineKind::Quote, 0, false, String::new()),
        LineKind::Table(_) => (wire::RoomRichLineKind::Table, 0, false, String::new()),
        LineKind::Code(_) => (wire::RoomRichLineKind::Code, 0, false, String::new()),
        LineKind::Picture(_) => (wire::RoomRichLineKind::Picture, 0, false, String::new()),
    }
}

/// A read line drawn with the given spans and no tap of its own: a version of a note, read only.
#[must_use]
pub fn still_line(line: &Line, spans: Vec<wire::RoomRichSpan>) -> wire::RoomRichLine {
    let (kind, level, done, marker) = kind_parts(&line.kind);
    wire::RoomRichLine {
        kind: kind as i32,
        level,
        depth: line.depth,
        marker,
        done,
        spans,
        source_line: u32::try_from(line.index).unwrap_or(u32::MAX),
        ..Default::default()
    }
}

/// One span of plain words, marked as the page says.
#[must_use]
pub fn plain_span(kind: wire::RoomRichSpanKind, text: &str) -> wire::RoomRichSpan {
    wire::RoomRichSpan {
        kind: kind as i32,
        text: text.to_owned(),
        ..Default::default()
    }
}

fn wire_span(kind: wire::RoomRichSpanKind, span: &Span) -> wire::RoomRichSpan {
    wire::RoomRichSpan {
        kind: kind as i32,
        text: span.text.clone(),
        bold: span.marks.bold,
        italic: span.marks.italic,
        strike: span.marks.strike,
        highlight: span.marks.highlight,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Named;

    impl Taps for Named {
        fn link(&mut self, _: &mut Sel, title: &str) -> LinkTarget {
            LinkTarget::still(match title {
                "Gone" => wire::RoomRichSpanKind::Missing,
                "Bin" => wire::RoomRichSpanKind::Trashed,
                _ => wire::RoomRichSpanKind::Link,
            })
        }

        fn edits_links(&self) -> bool {
            true
        }
    }

    fn drawn(body: &str, taps: &mut dyn Taps) -> Vec<wire::RoomRichLine> {
        wire_lines(&mut Sel::default(), body, &parse(body), taps)
    }

    #[test]
    fn a_missing_or_trashed_target_is_said_aloud() {
        let body = "see [[Gone]] and [[Bin]] and [[Here]]\n- [ ] ask [[Gone]]\nplain";
        let lines = drawn(body, &mut Named);
        assert_eq!(
            lines[0].a11y_label,
            "see Gone, missing and Bin, in Trash and Here"
        );
        assert_eq!(lines[1].a11y_label, "ask Gone, missing, not done");
        assert!(lines[2].a11y_label.is_empty());
    }

    #[test]
    fn a_block_is_one_line_and_the_next_one_skips_past_it() {
        let body =
            "é😀\n| a | b |\n| :- | -: |\n| x \\| y |\n```zsh\nls\n```\n![Dock](asset:7)\nend";
        let lines = drawn(body, &mut Still);
        let at: Vec<_> = lines.iter().map(|line| line.source_line).collect();
        assert_eq!(at, [0, 1, 4, 7, 8]);
        let table = lines[1].table.as_ref().unwrap();
        assert_eq!(
            table.aligns,
            [
                wire::RoomRichAlign::Start as i32,
                wire::RoomRichAlign::End as i32
            ]
        );
        let said: Vec<Vec<_>> = table
            .rows
            .iter()
            .map(|row| row.cells.iter().map(|cell| cell.text.as_str()).collect())
            .collect();
        assert_eq!(said, [["a", "b"], ["x | y", ""]]);
        assert_eq!(
            (table.rows[0].cells[0].start, table.rows[0].cells[0].end),
            (6, 7)
        );
        let code = lines[2].code.as_ref().unwrap();
        assert_eq!((code.label.as_str(), code.text.as_str()), ("Shell", "ls"));
        assert!(code.copy.is_none());
        assert_eq!(lines[3].picture.as_ref().unwrap().caption, "Dock");
    }

    #[test]
    fn web_links_are_counted_as_the_editor_counts_them() {
        let body = "**bold [a](https://a.org)** www.b.org ==[c](https://c.org)==\n| [d](https://d.org) | x |\n| - | - |\n| y | z | https://e.org |";
        let lines = drawn(body, &mut Named);
        let drawn: Vec<String> = lines
            .iter()
            .flat_map(|line| {
                let rows = line.table.iter().flat_map(|table| &table.rows);
                let cells = rows.flat_map(|row| &row.cells).flat_map(|cell| &cell.spans);
                line.spans.iter().chain(cells)
            })
            .filter(|span| span.kind() == wire::RoomRichSpanKind::Web)
            .map(|span| format!("{} {}", span.selector_id, span.url))
            .collect();
        let read: Vec<String> = link::web_links(body, &parse(body))
            .iter()
            .enumerate()
            .map(|(nth, link)| format!("words/web/{nth} {}", link.address))
            .collect();
        assert_eq!(drawn, read[..4]);
        let menu = lines[0]
            .spans
            .iter()
            .find_map(|span| span.menu.as_ref())
            .unwrap();
        assert_eq!(menu.title, "https://a.org");
        assert_eq!(menu.sections[0].items.len(), 4);
    }

    #[test]
    fn a_body_is_cut_where_it_stops_being_words() {
        let body = "a\nb\n\n| x | y |\n| - | - |\n```\nls\n```\n";
        let lines = parse(body);
        let rich = drawn(body, &mut Still);
        let parts = wire_parts(body, &lines, &rich, None);
        let cut: Vec<_> = parts
            .iter()
            .map(|part| (part.kind(), &body[part.start as usize..part.end as usize]))
            .collect();
        use wire::RoomNotePartKind as Kind;
        assert_eq!(
            cut,
            [
                (Kind::Text, "a\nb\n"),
                (Kind::Table, "| x | y |\n| - | - |"),
                (Kind::Code, "```\nls\n```"),
                (Kind::Text, ""),
            ]
        );
    }

    #[test]
    fn the_cell_being_written_keeps_the_spaces_typed_in_it() {
        let body = "| a b  | c |\n| - | - |";
        let (lines, _) = parse_writing(body, 6);
        let rich = drawn(body, &mut Still);
        let parts = wire_parts(body, &lines, &rich, Some(6));
        let cell = &parts[0].table.as_ref().unwrap().rows[0].cells[0];
        assert_eq!((cell.text.as_str(), cell.start, cell.end), ("a b ", 2, 6));
    }
}
