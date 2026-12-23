//! THE ONE MARKDOWN READER. A note's body and a Markdown document are stored as text; this reads
//! that text into lines of typed spans (headings, lists, checklists, emphasis, code, `[[links]]`)
//! that a shell draws without parsing anything. Every line keeps its source, so the spans write
//! back to the exact text they came from, and a checklist tap names the line it flips.
//!
//! A `[[link]]` follows the vault's own rule (`vault::commands::note::wikilinks`): `[[` … `]]` on
//! one line with something between, the later `[[` winning when two open before one closes.
//! Anything this reader does not recognise stays as literal text.

use crate::room::selector::Sel;
use crate::strings::{Locale, fill, shared};

const EN: Locale = Locale::En;
use centraid_api_proto::core_v1 as wire;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LineKind {
    Blank,
    Paragraph,
    Heading(u8),
    Bullet,
    Numbered(String),
    Check(bool),
    Quote,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpanKind {
    Text,
    Code,
    Link(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub kind: SpanKind,
    /// The words drawn: the text without its marks, or a link's title.
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    /// The source this span was read from, marks included.
    pub source: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// The line's position in `body.split('\n')`.
    pub index: usize,
    pub kind: LineKind,
    /// Leading spaces before a list mark, in steps of two.
    pub depth: u32,
    /// The mark the line opened with (`"  - [x] "`, `"## "`), as written.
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

    /// The line's words, marks dropped.
    #[must_use]
    pub fn words(&self) -> String {
        self.spans.iter().map(|s| s.text.as_str()).collect()
    }
}

#[must_use]
pub fn parse(body: &str) -> Vec<Line> {
    body.split('\n')
        .enumerate()
        .map(|(index, raw)| parse_line(index, raw))
        .collect()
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
    let mut lines: Vec<&str> = body.split('\n').collect();
    let raw = *lines.get(index)?;
    let line = parse_line(index, raw);
    let LineKind::Check(done) = line.kind else {
        return None;
    };
    let open = line.marker.find('[')?;
    let flipped = format!(
        "{}[{}]{}",
        &raw[..open],
        if done { ' ' } else { 'x' },
        &raw[open + 3..]
    );
    lines[index] = &flipped;
    let out = lines.join("\n");
    Some(out)
}

/// Where a tap `within` the words drawn on line `line` lands in the body, both in UTF-16 units. A tap
/// past the words lands after them, and one in a link's title, which can be drawn in other words, at
/// the link's start.
#[must_use]
pub fn place(body: &str, line: u32, within: u32) -> u32 {
    let units = |text: &str| text.encode_utf16().count();
    let lines = parse(body);
    let mut at = lines
        .iter()
        .take(line as usize)
        .map(|line| units(&line.source()) + 1)
        .sum::<usize>();
    let Some(line) = lines.get(line as usize) else {
        return u32::try_from(units(body)).unwrap_or(u32::MAX);
    };
    at += units(&line.marker);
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

/// The body after a Return typed in a list: `after` is `before` with one `\n` inserted just
/// before `caret` (a byte offset in `after`). A Return after an item starts the next one (a
/// checklist item unticked, a number one higher); a Return on an empty item ends the list, taking
/// its mark away. `None` when the edit was anything else.
#[must_use]
pub fn continue_list(before: &str, after: &str, caret: usize) -> Option<String> {
    let at = caret.checked_sub(1)?;
    let from = (before.len() + caret).checked_sub(after.len())?;
    let typed = after.get(from..caret)?;
    if from > at
        || !typed.ends_with('\n')
        || typed[..typed.len() - 1].contains('\n')
        || after.get(..from)? != before.get(..from)?
        || after.get(caret..)? != before.get(from..)?
    {
        return None;
    }
    let start = after[..at].rfind('\n').map_or(0, |i| i + 1);
    let head = &after[start..at];
    let rest = after[caret..].split('\n').next().unwrap_or_default();
    let (kind, mark_len) = block_mark(head);
    let indent = &head[..head.len() - head.trim_start_matches(' ').len()];
    let item = &head[indent.len()..];
    let next = match kind {
        LineKind::Bullet => format!("{indent}{}", &item[..2]),
        LineKind::Check(_) => format!("{indent}{}[ ] ", &item[..2]),
        LineKind::Numbered(number) => {
            let n: u64 = number.trim_end_matches('.').parse().ok()?;
            format!("{indent}{}. ", n.saturating_add(1))
        }
        _ => return None,
    };
    if head[mark_len..].trim().is_empty() && rest.trim().is_empty() {
        return Some(format!("{}{}", &after[..start], &after[caret..]));
    }
    Some(format!("{}{next}{}", &after[..caret], &after[caret..]))
}

fn parse_line(index: usize, raw: &str) -> Line {
    let (content, tail) = match raw.strip_suffix('\r') {
        Some(rest) => (rest, "\r"),
        None => (raw, ""),
    };
    let (kind, marker_len) = block_mark(content);
    let indent = content.len() - content.trim_start_matches(' ').len();
    let depth = match kind {
        LineKind::Bullet | LineKind::Numbered(_) | LineKind::Check(_) => (indent / 2) as u32,
        _ => 0,
    };
    let rest = &content[marker_len..];
    let spans = if matches!(kind, LineKind::Blank) {
        if rest.is_empty() {
            Vec::new()
        } else {
            vec![text_span(rest, rest, false, false)]
        }
    } else {
        inline(rest, false, false)
    };
    Line {
        index,
        kind,
        depth,
        marker: content[..marker_len].to_owned(),
        spans,
        tail: tail.to_owned(),
    }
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

fn text_span(text: &str, source: &str, bold: bool, italic: bool) -> Span {
    Span {
        kind: SpanKind::Text,
        text: text.to_owned(),
        bold,
        italic,
        source: source.to_owned(),
    }
}

fn push_text(out: &mut Vec<Span>, text: &str, bold: bool, italic: bool) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut()
        && last.kind == SpanKind::Text
        && last.bold == bold
        && last.italic == italic
        && last.text == last.source
    {
        last.text.push_str(text);
        last.source.push_str(text);
        return;
    }
    out.push(text_span(text, text, bold, italic));
}

/// Inline spans of one line's words.
fn inline(text: &str, bold: bool, italic: bool) -> Vec<Span> {
    let mut out = Vec::new();
    let mut literal_from = 0;
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let found = if rest.starts_with("[[") {
            link_at(rest)
        } else if rest.starts_with('`') {
            code_at(rest)
        } else if rest.starts_with('*') && !(bold && rest.starts_with("**")) {
            emphasis_at(rest, text[..at].chars().next_back(), bold, italic)
        } else {
            None
        };
        match found {
            Some((len, spans)) => {
                push_text(&mut out, &text[literal_from..at], bold, italic);
                for span in spans {
                    if span.kind == SpanKind::Text && span.text == span.source {
                        push_text(&mut out, &span.text, span.bold, span.italic);
                    } else {
                        out.push(span);
                    }
                }
                at += len;
                literal_from = at;
            }
            None => {
                at += 1;
                while at < text.len() && !text.is_char_boundary(at) {
                    at += 1;
                }
            }
        }
    }
    push_text(&mut out, &text[literal_from..], bold, italic);
    out.into_iter()
        .map(|mut span| {
            span.bold |= bold;
            span.italic |= italic;
            span
        })
        .collect()
}

/// A `[[title]]` at the start of `rest`, by the vault's rule.
fn link_at(rest: &str) -> Option<(usize, Vec<Span>)> {
    let after = &rest[2..];
    let close = after.find("]]")?;
    let inner = &after[..close];
    if inner.contains("[[") {
        return None;
    }
    let title = inner.trim();
    if title.is_empty() {
        return None;
    }
    let len = 2 + close + 2;
    Some((
        len,
        vec![Span {
            kind: SpanKind::Link(title.to_owned()),
            text: title.to_owned(),
            bold: false,
            italic: false,
            source: rest[..len].to_owned(),
        }],
    ))
}

fn code_at(rest: &str) -> Option<(usize, Vec<Span>)> {
    let close = rest[1..].find('`')?;
    if close == 0 {
        return None;
    }
    let len = 1 + close + 1;
    Some((
        len,
        vec![Span {
            kind: SpanKind::Code,
            text: rest[1..=close].to_owned(),
            bold: false,
            italic: false,
            source: rest[..len].to_owned(),
        }],
    ))
}

/// `**bold**` or `*italic*` at the start of `rest`. A mark opens only before a word and not
/// inside one (`2*3*4` stays text), and closes only after a word.
fn emphasis_at(
    rest: &str,
    before: Option<char>,
    bold: bool,
    italic: bool,
) -> Option<(usize, Vec<Span>)> {
    let mark = if rest.starts_with("**") && !bold {
        "**"
    } else {
        "*"
    };
    if mark == "*" && italic {
        return None;
    }
    if before.is_some_and(char::is_alphanumeric) {
        return None;
    }
    let body = &rest[mark.len()..];
    if body.starts_with(char::is_whitespace) || body.is_empty() {
        return None;
    }
    let mut search = 0;
    while let Some(found) = body[search..].find(mark) {
        let mut close = search + found;
        if mark == "**" {
            let run = body[close..].bytes().take_while(|&b| b == b'*').count();
            close += run - mark.len();
        }
        let after = &body[close + mark.len()..];
        let inner = &body[..close];
        let closes = !inner.is_empty()
            && !inner.ends_with(char::is_whitespace)
            && !after.starts_with(|c: char| c.is_alphanumeric())
            && (mark != "*" || !after.starts_with('*'));
        if closes {
            let (b, i) = if mark == "**" {
                (true, italic)
            } else {
                (bold, true)
            };
            let mut spans = inline(inner, b, i);
            let len = mark.len() + close + mark.len();
            if spans.len() == 1 && spans[0].kind == SpanKind::Text {
                spans[0].source = rest[..len].to_owned();
            } else {
                if let Some(first) = spans.first_mut() {
                    first.source.insert_str(0, mark);
                }
                if let Some(last) = spans.last_mut() {
                    last.source.push_str(mark);
                }
            }
            return Some((len, spans));
        }
        search = close + mark.len();
    }
    None
}

/// How a `[[title]]` reads once resolved against the vault.
pub struct LinkTarget {
    pub kind: wire::RoomRichSpanKind,
    pub hue_key: String,
    pub selector_id: String,
    /// What the span reads when the target's own title is not the words typed: a mention
    /// follows its target's rename.
    pub label: Option<String>,
}

/// Names the selector a checklist tap sends, given the line index.
pub type CheckSelector<'a> = &'a mut dyn FnMut(&mut Sel, usize) -> String;

/// The wire lines of a body. `link` resolves a title; `check` names the selector a checklist tap
/// sends, given the line index (absent for text that cannot be changed here).
pub fn wire_lines(
    sel: &mut Sel,
    body: &str,
    mut link: impl FnMut(&mut Sel, &str) -> LinkTarget,
    mut check: Option<CheckSelector<'_>>,
) -> Vec<wire::RoomRichLine> {
    parse(body)
        .into_iter()
        .map(|line| {
            let (kind, level, done, marker) = kind_parts(&line.kind);
            let toggle_selector_id = match (&line.kind, check.as_mut()) {
                (LineKind::Check(_), Some(check)) => check(sel, line.index),
                _ => String::new(),
            };
            let spans: Vec<wire::RoomRichSpan> = line
                .spans
                .iter()
                .map(|span| match &span.kind {
                    SpanKind::Text => wire_span(wire::RoomRichSpanKind::Text, span),
                    SpanKind::Code => wire_span(wire::RoomRichSpanKind::Code, span),
                    SpanKind::Link(title) => {
                        let target = link(sel, title);
                        let mut out = wire_span(target.kind, span);
                        out.hue_key = target.hue_key;
                        out.selector_id = target.selector_id;
                        if let Some(label) = target.label {
                            out.text = label;
                        }
                        out
                    }
                })
                .collect();
            let spoken = || {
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
                    .collect::<String>()
            };
            let flagged = spans.iter().any(|span| {
                matches!(
                    span.kind(),
                    wire::RoomRichSpanKind::Missing | wire::RoomRichSpanKind::Trashed
                )
            });
            let a11y_label = if matches!(line.kind, LineKind::Check(_)) {
                let words = if done {
                    shared::check_done(EN)
                } else {
                    shared::check_open(EN)
                };
                fill(&words, &[("text", &spoken())])
            } else if flagged {
                spoken()
            } else {
                String::new()
            };
            wire::RoomRichLine {
                kind: kind as i32,
                level,
                depth: line.depth,
                marker,
                done,
                toggle_selector_id,
                a11y_label,
                spans,
            }
        })
        .collect()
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
        toggle_selector_id: String::new(),
        a11y_label: String::new(),
        spans,
    }
}

/// One span of plain words, marked as the page says.
#[must_use]
pub fn plain_span(kind: wire::RoomRichSpanKind, text: &str) -> wire::RoomRichSpan {
    wire::RoomRichSpan {
        kind: kind as i32,
        text: text.to_owned(),
        bold: false,
        italic: false,
        hue_key: String::new(),
        selector_id: String::new(),
    }
}

/// The line `raw` read on its own.
#[must_use]
pub fn parse_one(raw: &str) -> Line {
    parse_line(0, raw)
}

fn wire_span(kind: wire::RoomRichSpanKind, span: &Span) -> wire::RoomRichSpan {
    wire::RoomRichSpan {
        kind: kind as i32,
        text: span.text.clone(),
        bold: span.bold,
        italic: span.italic,
        hue_key: String::new(),
        selector_id: String::new(),
    }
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
    fn a_missing_or_trashed_target_is_said_aloud() {
        let mut sel = Sel::default();
        let lines = wire_lines(
            &mut sel,
            "see [[Gone]] and [[Bin]] and [[Here]]\n- [ ] ask [[Gone]]\nplain",
            |_, title| LinkTarget {
                kind: match title {
                    "Gone" => wire::RoomRichSpanKind::Missing,
                    "Bin" => wire::RoomRichSpanKind::Trashed,
                    _ => wire::RoomRichSpanKind::Link,
                },
                hue_key: String::new(),
                selector_id: String::new(),
                label: None,
            },
            None,
        );
        assert_eq!(
            lines[0].a11y_label,
            "see Gone, missing and Bin, in Trash and Here"
        );
        assert_eq!(lines[1].a11y_label, "ask Gone, missing, not done");
        assert!(lines[2].a11y_label.is_empty());
    }

    #[test]
    fn emphasis_and_code_are_spans() {
        let line = &parse("a **bold *both*** and *it* `x*y*z` 2*3*4")[0];
        let got: Vec<_> = line
            .spans
            .iter()
            .map(|s| (s.text.as_str(), s.bold, s.italic, s.kind == SpanKind::Code))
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
    fn return_after_an_item_starts_the_next_and_on_an_empty_one_ends_the_list() {
        let go = |before: &str, after: &str, caret: usize| continue_list(before, after, caret);
        assert_eq!(go("- milk", "- milk\n", 7).as_deref(), Some("- milk\n- "));
        assert_eq!(go("* milk", "* milk\n", 7).as_deref(), Some("* milk\n* "));
        assert_eq!(
            go("- [x] milk", "- [x] milk\n", 11).as_deref(),
            Some("- [x] milk\n- [ ] ")
        );
        assert_eq!(go("1. one", "1. one\n", 7).as_deref(), Some("1. one\n2. "));
        assert_eq!(
            go("9. nine", "9. nine\n", 8).as_deref(),
            Some("9. nine\n10. ")
        );
        assert_eq!(
            go("  - nested", "  - nested\n", 11).as_deref(),
            Some("  - nested\n  - ")
        );
        assert_eq!(
            go("- milkbread", "- milk\nbread", 7).as_deref(),
            Some("- milk\n- bread")
        );
        assert_eq!(
            go("a\n- milk\nb", "a\n- milk\n\nb", 9).as_deref(),
            Some("a\n- milk\n- \nb")
        );
        assert_eq!(
            go("- milk\n- ", "- milk\n- \n", 10).as_deref(),
            Some("- milk\n")
        );
        assert_eq!(
            go("- milk\n2. ", "- milk\n2. \n", 11).as_deref(),
            Some("- milk\n")
        );
        assert_eq!(
            go("- milk\n- [ ] ", "- milk\n- [ ] \n", 14).as_deref(),
            Some("- milk\n")
        );
        assert_eq!(go("plain", "plain\n", 6), None);
        assert_eq!(go("- milk\n", "- milk\n\n", 8), None);
        assert_eq!(go("- milk", "- milks", 7), None);
        assert_eq!(go("- é", "- é\n", 5).as_deref(), Some("- é\n- "));
        assert_eq!(
            go("- [ ] ", "- [ ] Hat\n", 10).as_deref(),
            Some("- [ ] Hat\n- [ ] ")
        );
        assert_eq!(go("- milk", "- milk\n\n", 8), None);
        assert_eq!(go("- milk", "- milk\nx\n", 9), None);
    }
}
