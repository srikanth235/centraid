use crate::Highlight;
use centraid_ontology::text::{fold_like_index, search_index_words, segmented};
use std::ops::Range;

const EXCERPT_CHARS: usize = 192;

struct Word {
    chars: Range<usize>,
    mask: u16,
    highlight_end: usize,
}

struct Text {
    chars: Vec<(usize, char, u32)>,
    words: Vec<Word>,
}

impl Text {
    fn parse(text: &str, tokens: &[String], in_word: bool) -> Self {
        let tokens: Vec<_> = tokens.iter().take(16).map(|w| fold_like_index(w)).collect();
        let mut utf16 = 0;
        let mut chars = Vec::new();
        for (byte, ch) in text.char_indices() {
            chars.push((byte, ch, utf16));
            utf16 += ch.len_utf16() as u32;
        }
        let len = chars.len();
        chars.push((text.len(), '\0', utf16));
        let mut words = Vec::new();
        let mut i = 0;
        while i < len {
            let (byte, ch, _) = chars[i];
            if !ch.is_alphanumeric() && !segmented(ch) {
                i += 1;
                continue;
            }
            let mut end = i + 1;
            let mut mask = 0;
            let mut highlight_end = end;
            if segmented(ch) {
                let single = fold_like_index(&text[byte..chars[end].0]);
                let pair = (end < len && segmented(chars[end].1))
                    .then(|| fold_like_index(&text[byte..chars[end + 1].0]));
                for (at, token) in tokens.iter().enumerate() {
                    if token == &single {
                        mask |= 1 << at;
                    } else if pair.as_ref() == Some(token) {
                        mask |= 1 << at;
                        highlight_end = end + 1;
                    }
                }
            } else {
                while end < len {
                    let next = chars[end].1;
                    let numeric_comma = next == ','
                        && chars[end - 1].1.is_ascii_digit()
                        && chars[end + 1].1.is_ascii_digit();
                    if segmented(next)
                        || !(next.is_alphanumeric()
                            || matches!(next, '\u{0300}'..='\u{036f}')
                            || numeric_comma)
                    {
                        break;
                    }
                    end += 1;
                }
                let raw = &text[byte..chars[end].0];
                let indexed = search_index_words(raw);
                let folded = in_word.then(|| fold_like_index(raw));
                for (at, token) in tokens.iter().enumerate() {
                    let matches = if token.chars().count() == 1 {
                        indexed.contains(token)
                    } else {
                        indexed.iter().any(|w| w.starts_with(token))
                            || folded.as_ref().is_some_and(|w| w.contains(token))
                    };
                    if matches {
                        mask |= 1 << at;
                    }
                }
                highlight_end = end;
            }
            words.push(Word {
                chars: i..end,
                mask,
                highlight_end,
            });
            i = end;
        }
        Self { chars, words }
    }

    fn spans(&self) -> Vec<Highlight> {
        let mut spans = Vec::<Highlight>::new();
        for word in self.words.iter().filter(|word| word.mask != 0) {
            let start = self.chars[word.chars.start].2;
            let end = self.chars[word.highlight_end].2;
            if let Some(last) = spans.last_mut()
                && last.start + last.length >= start
            {
                last.length = (last.start + last.length).max(end) - last.start;
            } else {
                spans.push(Highlight {
                    start,
                    length: end - start,
                });
            }
        }
        spans
    }
}

pub fn highlights(text: &str, tokens: &[String]) -> Vec<Highlight> {
    Text::parse(text, tokens, false).spans()
}

pub fn title_highlights(text: &str, tokens: &[String]) -> Vec<Highlight> {
    Text::parse(text, tokens, true).spans()
}

pub fn unlinked(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(open) = rest.find("[[") {
        let Some(close) = rest[open + 2..].find("]]") else {
            break;
        };
        out.push_str(&rest[..open]);
        out.push_str(&rest[open + 2..open + 2 + close]);
        rest = &rest[open + 2 + close + 2..];
    }
    out.push_str(rest);
    out
}

/// Markdown heading marks are layout, not words a member reads in an excerpt.
pub fn unheaded(text: &str) -> String {
    text.lines()
        .map(|line| match line.trim_start_matches('#') {
            rest if rest.len() < line.len() && rest.starts_with(' ') => rest.trim_start(),
            _ => line,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn snippet_of(text: &str, tokens: &[String]) -> Option<String> {
    let text = unlinked(text);
    let text = text.as_str();
    let parsed = Text::parse(text, tokens, false);
    let mut best = None;
    let mut best_count = 0;
    for (at, word) in parsed
        .words
        .iter()
        .enumerate()
        .filter(|(_, word)| word.mask != 0)
    {
        let start = at.saturating_sub(4);
        let end = (at + 9).min(parsed.words.len());
        let mask = parsed.words[start..end]
            .iter()
            .fold(0, |mask, w| mask | w.mask);
        if mask.count_ones() > best_count {
            best_count = mask.count_ones();
            let from = if start == 0 {
                0
            } else {
                parsed.words[start].chars.start
            };
            let to = if end == parsed.words.len() {
                parsed.chars.len() - 1
            } else {
                parsed.words[end - 1].chars.end.max(word.highlight_end)
            };
            let from = from.max(word.chars.start.saturating_sub(EXCERPT_CHARS / 3));
            best = Some(from..to.min(from + EXCERPT_CHARS));
        }
    }
    let window = best?;
    let excerpt = text[parsed.chars[window.start].0..parsed.chars[window.end].0]
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut indices = highlights(&excerpt, tokens).into_iter().peekable();
    let mut marked = String::new();
    if window.start > 0 {
        marked.push('…');
    }
    let mut offset = 0;
    for ch in excerpt.chars() {
        if indices.peek().is_some_and(|range| range.start == offset) {
            marked.push('⟦');
        }
        marked.push(ch);
        offset += ch.len_utf16() as u32;
        if indices
            .peek()
            .is_some_and(|range| range.start + range.length == offset)
        {
            marked.push('⟧');
            indices.next();
        }
    }
    if window.end < parsed.chars.len() - 1 {
        marked.push('…');
    }
    Some(marked)
}

pub fn unmark(text: &str) -> (String, Vec<Highlight>) {
    let mut out = String::new();
    let mut ranges = Vec::new();
    let mut start = None;
    let mut offset = 0;
    for ch in text.chars() {
        match ch {
            '⟦' => start = Some(offset),
            '⟧' => {
                if let Some(begin) = start.take() {
                    ranges.push(Highlight {
                        start: begin,
                        length: offset - begin,
                    });
                }
            }
            _ => {
                out.push(ch);
                offset += ch.len_utf16() as u32;
            }
        }
    }
    (out, ranges)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn folded_snippets_choose_the_window_with_the_most_words() {
        assert_eq!(
            snippet_of("Café Cabin", &["cafe".into(), "Cabin".into()]).as_deref(),
            Some("⟦Café⟧ ⟦Cabin⟧")
        );
        let text = format!("cabin {} cafe cabin", "other ".repeat(30));
        let snippet = snippet_of(&text, &["cafe".into(), "cabin".into()]).expect("snippet");
        assert!(snippet.contains("⟦cafe⟧ ⟦cabin⟧"));
    }
    #[test]
    fn spans_follow_utf16_and_cjk_inside_a_sentence() {
        let ranges = highlights("😀 我们在东京开会", &["东京".into()]);
        assert_eq!(
            ranges,
            [Highlight {
                start: 6,
                length: 2
            }]
        );
        let (text, ranges) = unmark("😀 ⟦Café⟧");
        assert_eq!(text, "😀 Café");
        assert_eq!(
            ranges,
            [Highlight {
                start: 3,
                length: 4
            }]
        );
    }
    #[test]
    fn an_unspaced_paragraph_has_a_bounded_excerpt_around_the_match() {
        let text = format!("{}東京{}", "文".repeat(2_000), "章".repeat(2_000));
        let marked = snippet_of(&text, &["東京".into()]).expect("match");
        assert!(marked.contains("⟦東京⟧"));
        assert!(marked.starts_with('…') && marked.ends_with('…'));
        assert!(marked.chars().count() <= EXCERPT_CHARS + 4);
    }
}
