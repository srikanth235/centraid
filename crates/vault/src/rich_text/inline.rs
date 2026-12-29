use super::{Marks, Span, SpanKind, Style, link, text_span, words_of};
use std::ops::Range;

/// A stretch of one line that is written with marks of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Token {
    pub at: Range<usize>,
    pub kind: TokenKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum TokenKind {
    Styled(Style),
    /// Inline code, a `[[link]]` or a web address, which no other mark can start or end inside.
    Whole(SpanKind),
}

impl Style {
    pub(super) fn mark(self) -> &'static str {
        match self {
            Self::Bold => "**",
            Self::Italic => "*",
            Self::Strike => "~~",
            Self::Highlight => "==",
        }
    }
}

impl Marks {
    fn has(self, style: Style) -> bool {
        match style {
            Style::Bold => self.bold,
            Style::Italic => self.italic,
            Style::Strike => self.strike,
            Style::Highlight => self.highlight,
        }
    }

    fn with(mut self, style: Style) -> Self {
        match style {
            Style::Bold => self.bold = true,
            Style::Italic => self.italic = true,
            Style::Strike => self.strike = true,
            Style::Highlight => self.highlight = true,
        }
        self
    }

    fn and(self, other: Self) -> Self {
        Self {
            bold: self.bold || other.bold,
            italic: self.italic || other.italic,
            strike: self.strike || other.strike,
            highlight: self.highlight || other.highlight,
        }
    }
}

/// The spans of one line's words.
pub(super) fn read(text: &str) -> Vec<Span> {
    spans(text, 0, Marks::default(), &mut Vec::new())
}

/// The marked stretches of `text`, which starts at `base` in the body.
pub(super) fn tokens(text: &str, base: usize) -> Vec<Token> {
    let mut found = Vec::new();
    spans(text, base, Marks::default(), &mut found);
    found
}

fn push_text(out: &mut Vec<Span>, text: &str, marks: Marks) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut()
        && last.kind == SpanKind::Text
        && last.marks == marks
        && last.text == last.source
    {
        last.text.push_str(text);
        last.source.push_str(text);
        return;
    }
    out.push(Span {
        marks,
        ..text_span(text)
    });
}

fn spans(text: &str, base: usize, marks: Marks, tokens: &mut Vec<Token>) -> Vec<Span> {
    let mut out = Vec::new();
    let last_link = text.rfind("](").unwrap_or(0);
    let mut literal_from = 0;
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let before = text[..at].chars().next_back();
        let styled = matches!(rest.as_bytes()[0], b'*' | b'~' | b'=');
        let found = match rest.as_bytes()[0] {
            _ if styled => emphasis_at(rest, base + at, before, marks, tokens),
            b'[' => wiki_at(rest).or_else(|| (at < last_link).then(|| link_at(rest)).flatten()),
            b'`' => code_at(rest),
            b'h' | b'H' | b'w' | b'W' => address_at(rest, before),
            _ => None,
        };
        match found {
            Some((len, spans)) => {
                push_text(&mut out, &text[literal_from..at], marks);
                for span in spans {
                    if !styled {
                        tokens.push(Token {
                            at: base + at..base + at + len,
                            kind: TokenKind::Whole(span.kind.clone()),
                        });
                    }
                    if span.kind == SpanKind::Text && span.text == span.source {
                        push_text(&mut out, &span.text, span.marks);
                    } else {
                        out.push(span);
                    }
                }
                at += len;
                literal_from = at;
            }
            None => at += rest.chars().next().map_or(1, char::len_utf8),
        }
    }
    push_text(&mut out, &text[literal_from..], marks);
    for span in &mut out {
        span.marks = span.marks.and(marks);
    }
    out
}

fn whole(kind: SpanKind, text: String, source: &str) -> (usize, Vec<Span>) {
    (
        source.len(),
        vec![Span {
            kind,
            text,
            marks: Marks::default(),
            source: source.to_owned(),
        }],
    )
}

/// A `[[title]]` at the start of `rest`, by the vault's rule.
fn wiki_at(rest: &str) -> Option<(usize, Vec<Span>)> {
    let after = rest.strip_prefix("[[")?;
    let close = after.find("]]")?;
    let inner = &after[..close];
    let title = inner.trim();
    if inner.contains("[[") || title.is_empty() {
        return None;
    }
    Some(whole(
        SpanKind::Link(title.to_owned()),
        title.to_owned(),
        &rest[..close + 4],
    ))
}

fn code_at(rest: &str) -> Option<(usize, Vec<Span>)> {
    let close = rest[1..].find('`')?;
    if close == 0 {
        return None;
    }
    Some(whole(
        SpanKind::Code,
        rest[1..=close].to_owned(),
        &rest[..close + 2],
    ))
}

/// Where the `]` stands that closes the `[` that `text` opens with.
pub(super) fn bracket_end(text: &str) -> Option<usize> {
    let mut depth = 0_usize;
    let mut escaped = false;
    for (at, c) in text.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '[' => depth += 1,
            ']' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ if depth == 0 => return None,
            _ => {}
        }
    }
    None
}

pub(super) fn unescaped(words: &str) -> String {
    words.replace("\\[", "[").replace("\\]", "]")
}

pub(super) fn escaped(words: &str) -> String {
    words
        .split(['\n', '\r'])
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .replace('[', "\\[")
        .replace(']', "\\]")
}

/// The parts of a `[words](address)` that `rest` opens with.
pub(super) fn link_parts(rest: &str) -> Option<(usize, &str, &str)> {
    let close = bracket_end(rest)?;
    let words = &rest[1..close];
    let after = rest[close + 1..].strip_prefix('(')?;
    let mut depth = 0_usize;
    for (at, c) in after.char_indices() {
        match c {
            _ if c.is_whitespace() => return None,
            '(' => depth += 1,
            ')' if depth == 0 => {
                let len = close + 2 + at + 1;
                return (!words.trim().is_empty()).then_some((len, words, &after[..at]));
            }
            ')' => depth -= 1,
            _ => {}
        }
    }
    None
}

fn link_at(rest: &str) -> Option<(usize, Vec<Span>)> {
    let (len, words, address) = link_parts(rest)?;
    if !link::is_address(address) {
        return None;
    }
    let inner = read(words);
    let (at, mut made) = whole(
        SpanKind::Web(address.to_owned()),
        unescaped(&words_of(&inner)),
        &rest[..len],
    );
    if let [only] = inner.as_slice() {
        made[0].marks = only.marks;
    }
    Some((at, made))
}

/// An address written in the words, up to the punctuation that ends the sentence it is in.
fn address_at(rest: &str, before: Option<char>) -> Option<(usize, Vec<Span>)> {
    let starts = |prefix: &str| {
        rest.get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
    };
    let bare = starts("www.");
    let lead = if bare {
        4
    } else if starts("http://") {
        7
    } else if starts("https://") {
        8
    } else {
        return None;
    };
    if before.is_some_and(char::is_alphanumeric) {
        return None;
    }
    let mut text = &rest[..rest
        .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '`'))
        .unwrap_or(rest.len())];
    loop {
        let shorter = text.trim_end_matches(['.', ',', ';', ':', '!', '?', '\'', '*']);
        let shorter = [('(', ')'), ('[', ']')]
            .into_iter()
            .fold(shorter, |text, (open, close)| {
                if text.ends_with(close) && text.matches(close).count() > text.matches(open).count()
                {
                    &text[..text.len() - 1]
                } else {
                    text
                }
            });
        if shorter == text {
            break;
        }
        text = shorter;
    }
    let host = text.get(lead..)?;
    if !host.starts_with(char::is_alphanumeric) || (bare && !host.contains('.')) {
        return None;
    }
    let address = if bare {
        format!("https://{text}")
    } else {
        text.to_owned()
    };
    Some(whole(SpanKind::Web(address), text.to_owned(), text))
}

fn style_at(rest: &str, marks: Marks) -> Option<Style> {
    [Style::Bold, Style::Italic, Style::Strike, Style::Highlight]
        .into_iter()
        .find(|style| rest.starts_with(style.mark()))
        .and_then(|style| {
            let next = &rest[style.mark().len()..];
            let runs_on = matches!(style, Style::Strike | Style::Highlight)
                && next.starts_with(&style.mark()[..1]);
            match style {
                _ if marks.has(style) || runs_on => None,
                _ => Some(style),
            }
        })
}

/// `**bold**`, `*italic*`, `~~struck~~` or `==highlighted==` at the start of `rest`. A mark opens
/// only before a word and not inside one (`2*3*4` stays text), and closes only after a word.
fn emphasis_at(
    rest: &str,
    base: usize,
    before: Option<char>,
    marks: Marks,
    tokens: &mut Vec<Token>,
) -> Option<(usize, Vec<Span>)> {
    let style = style_at(rest, marks)?;
    let mark = style.mark();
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
        if mark.len() == 2 {
            let run = body.as_bytes()[close..]
                .iter()
                .take_while(|&&byte| byte == mark.as_bytes()[0])
                .count();
            close += run - mark.len();
        }
        let after = &body[close + mark.len()..];
        let inner = &body[..close];
        let closes = !inner.is_empty()
            && !inner.ends_with(char::is_whitespace)
            && !after.starts_with(char::is_alphanumeric)
            && (style != Style::Italic || !after.starts_with('*'));
        if closes {
            let len = mark.len() + close + mark.len();
            let mut spans = spans(inner, base + mark.len(), marks.with(style), tokens);
            tokens.push(Token {
                at: base..base + len,
                kind: TokenKind::Styled(style),
            });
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
