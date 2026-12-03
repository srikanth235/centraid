use crate::Highlight;
use centraid_ontology::text::{fold_like_index, search_words, segmented};

pub fn highlights(text: &str, tokens: &[String]) -> Vec<Highlight> {
    spans(text, tokens, false)
}
pub fn title_highlights(text: &str, tokens: &[String]) -> Vec<Highlight> {
    spans(text, tokens, true)
}
fn spans(text: &str, tokens: &[String], in_word: bool) -> Vec<Highlight> {
    let tokens: Vec<_> = tokens.iter().flat_map(|w| search_words(w)).collect();
    let chars: Vec<_> = text.char_indices().collect();
    let mut spans = Vec::<(usize, usize)>::new();
    for (i, &(start, ch)) in chars.iter().enumerate() {
        if !ch.is_alphanumeric() {
            continue;
        }
        if !segmented(ch) && i > 0 && chars[i - 1].1.is_alphanumeric() {
            continue;
        }
        let mut end = i + 1;
        if !segmented(ch) {
            while end < chars.len()
                && (chars[end].1.is_alphanumeric()
                    || matches!(chars[end].1, '\u{0300}'..='\u{036f}')
                    || (chars[end].1 == ','
                        && end > 0
                        && chars[end - 1].1.is_ascii_digit()
                        && chars.get(end + 1).is_some_and(|c| c.1.is_ascii_digit())))
            {
                end += 1;
            }
        }
        let end_byte = chars.get(end).map_or(text.len(), |c| c.0);
        let folded = fold_like_index(&text[start..end_byte]);
        let token = tokens.iter().filter(|t| !t.is_empty()).find(|t| {
            if segmented(ch) {
                fold_like_index(&text[start..]).starts_with(t.as_str())
            } else if t.chars().count() < 2 {
                folded == **t
            } else {
                search_words(&text[start..end_byte])
                    .iter()
                    .any(|w| w.starts_with(t.as_str()))
                    || (in_word && folded.contains(t.as_str()))
            }
        });
        if let Some(token) = token {
            let stop = if segmented(ch) {
                chars
                    .get(i + token.chars().count())
                    .map_or(text.len(), |c| c.0)
            } else {
                end_byte
            };
            if let Some(last) = spans.last_mut()
                && last.1 >= start
            {
                last.1 = last.1.max(stop);
            } else {
                spans.push((start, stop));
            }
        }
    }
    spans
        .into_iter()
        .map(|(start, end)| Highlight {
            start: text[..start].encode_utf16().count() as u32,
            length: text[start..end].encode_utf16().count() as u32,
        })
        .collect()
}

pub fn snippet_of(text: &str, tokens: &[String]) -> Option<String> {
    let words: Vec<_> = text.split_whitespace().collect();
    let folded: Vec<_> = tokens.iter().map(|w| fold_like_index(w)).collect();
    let masks = words
        .iter()
        .map(|word| {
            let indexed = search_words(word);
            folded
                .iter()
                .take(16)
                .enumerate()
                .fold(0_u16, |mask, (at, token)| {
                    let matches = indexed.iter().any(|word| {
                        if token.chars().count() < 2 {
                            word == token
                        } else {
                            word.starts_with(token)
                        }
                    });
                    mask | if matches { 1 << at } else { 0 }
                })
        })
        .collect::<Vec<_>>();
    let first = masks.iter().position(|mask| *mask != 0)?;
    let mut best = (0, first.saturating_sub(4), (first + 9).min(words.len()));
    for (at, _) in masks.iter().enumerate().filter(|(_, mask)| **mask != 0) {
        let start = at.saturating_sub(4);
        let end = (at + 9).min(words.len());
        let count = masks[start..end]
            .iter()
            .fold(0, |held, mask| held | mask)
            .count_ones();
        if count > best.0 {
            best = (count, start, end);
        }
    }
    let text = words[best.1..best.2].join(" ");
    let ranges = highlights(&text, &folded);
    let mut out = String::new();
    if best.1 > 0 {
        out.push('…');
    }
    let mut offset = 0_u32;
    for ch in text.chars() {
        if ranges.iter().any(|r| r.start == offset) {
            out.push('⟦');
        }
        out.push(ch);
        offset += ch.len_utf16() as u32;
        if ranges.iter().any(|r| r.start + r.length == offset) {
            out.push('⟧');
        }
    }
    if best.2 < words.len() {
        out.push('…');
    }
    Some(out)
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
}
