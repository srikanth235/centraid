use std::collections::BTreeSet;

const MAX_DOC_BLOCKS: usize = 3;

const DOC_STOP_WORDS: &[&str] = &[
    "a", "an", "and", "are", "at", "be", "by", "check", "did", "do", "doc", "document", "does",
    "file", "find", "for", "from", "get", "has", "have", "here", "how", "i", "in", "is", "it",
    "its", "me", "my", "note", "of", "on", "or", "page", "plan", "read", "say", "says", "see",
    "show", "tell", "that", "the", "there", "this", "to", "was", "what", "when", "where", "which",
    "who", "with",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocAnswer {
    pub blocks: Vec<String>,
    pub matched: bool,
}

#[derive(Debug, Clone)]
struct Block {
    heading: Option<String>,
    text: String,
    order: usize,
}

fn query_tokens(query: &str) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for raw in query.split(|c: char| !c.is_alphanumeric()) {
        let tok = raw.trim().to_lowercase();
        if tok.len() < 2 || DOC_STOP_WORDS.contains(&tok.as_str()) {
            continue;
        }
        if seen.insert(tok.clone()) {
            out.push(tok);
        }
    }
    out
}

fn split_blocks(body: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let lines: Vec<&str> = body.lines().collect();
    let mut i = 0;
    let mut current_heading: Option<String> = None;
    let mut order = 0usize;

    while i < lines.len() {
        let trimmed = lines[i].trim();
        if trimmed.is_empty() {
            i += 1;
            continue;
        }
        if trimmed.starts_with('#') {
            current_heading = Some(trimmed.trim_start_matches('#').trim().to_owned());
            i += 1;
            continue;
        }
        if trimmed.starts_with('|') && trimmed.ends_with('|') {
            let header = trimmed;
            let mut j = i + 1;
            let mut sep: Option<&str> = None;
            if j < lines.len() {
                let maybe_sep = lines[j].trim();
                if maybe_sep.starts_with('|')
                    && maybe_sep
                        .chars()
                        .all(|c| matches!(c, '|' | '-' | ':' | ' '))
                {
                    sep = Some(maybe_sep);
                    j += 1;
                }
            }
            let mut had_rows = false;
            while j < lines.len() {
                let row = lines[j].trim();
                if !row.starts_with('|') {
                    break;
                }
                had_rows = true;
                let text = if let Some(s) = sep {
                    format!("{header}\n{s}\n{row}")
                } else {
                    format!("{header}\n{row}")
                };
                blocks.push(Block {
                    heading: current_heading.clone(),
                    text,
                    order,
                });
                order += 1;
                j += 1;
            }
            if !had_rows {
                blocks.push(Block {
                    heading: current_heading.clone(),
                    text: header.to_owned(),
                    order,
                });
                order += 1;
            }
            i = j;
            continue;
        }
        if trimmed.starts_with("- ") || trimmed.starts_with("* ") {
            let mut list_lines = Vec::new();
            while i < lines.len() {
                let l = lines[i].trim();
                if l.starts_with("- ") || l.starts_with("* ") {
                    list_lines.push(l);
                    i += 1;
                } else {
                    break;
                }
            }
            for item in list_lines {
                blocks.push(Block {
                    heading: current_heading.clone(),
                    text: item.to_owned(),
                    order,
                });
                order += 1;
            }
            continue;
        }
        let mut para = Vec::new();
        while i < lines.len() {
            let l = lines[i].trim();
            if l.is_empty()
                || l.starts_with('#')
                || l.starts_with('|')
                || l.starts_with("- ")
                || l.starts_with("* ")
            {
                break;
            }
            para.push(l);
            i += 1;
        }
        if !para.is_empty() {
            blocks.push(Block {
                heading: current_heading.clone(),
                text: para.join(" "),
                order,
            });
            order += 1;
        }
    }
    blocks
}

fn score_block(block: &Block, tokens: &[String]) -> usize {
    if tokens.is_empty() {
        return 0;
    }
    let body_lower = block.text.to_lowercase();
    let heading_lower = block.heading.as_deref().unwrap_or_default().to_lowercase();
    let mut hits = 0usize;
    let mut score = 0usize;
    for tok in tokens {
        let in_body = body_lower.contains(tok.as_str());
        let in_heading = !heading_lower.is_empty() && heading_lower.contains(tok.as_str());
        if in_body {
            hits += 1;
            score += 3;
        } else if in_heading {
            hits += 1;
            score += 1;
        }
    }
    if hits == tokens.len() && tokens.len() >= 2 {
        score += 4;
    }
    score
}

#[must_use]
pub fn extract_answer(body: &str, query: &str) -> DocAnswer {
    let blocks = split_blocks(body);
    if blocks.is_empty() {
        return DocAnswer {
            blocks: Vec::new(),
            matched: false,
        };
    }
    let tokens = query_tokens(query);
    if tokens.is_empty() {
        let preview = blocks
            .into_iter()
            .take(MAX_DOC_BLOCKS)
            .map(format_block)
            .collect();
        return DocAnswer {
            blocks: preview,
            matched: true,
        };
    }
    let mut scored: Vec<(usize, Block)> = blocks
        .into_iter()
        .filter_map(|b| {
            let s = score_block(&b, &tokens);
            (s > 0).then_some((s, b))
        })
        .collect();
    if scored.is_empty() {
        return DocAnswer {
            blocks: Vec::new(),
            matched: false,
        };
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.order.cmp(&b.1.order)));
    let winners: Vec<String> = scored
        .into_iter()
        .take(MAX_DOC_BLOCKS)
        .map(|(_, b)| format_block(b))
        .collect();
    DocAnswer {
        blocks: winners,
        matched: true,
    }
}

fn format_block(block: Block) -> String {
    match block.heading {
        Some(h) if !h.is_empty() => format!("{h}\n{}", block.text),
        _ => block.text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_TRIP: &str = "\
# Itinerary

- 12 Dec: Arrive in Porto, check in at Hotel Flores
- 13 Dec: Walk Ribeira and cross Dom Luis bridge
- 15 Dec: Day trip to Sintra

# Bookings

| Item | Date | Time | Ref |
| --- | --- | --- | --- |
| Outbound flight | 12 Dec | 07:45 | TP-204 |
| Return flight | 17 Dec | 14:20 | TP-209 |
| Hotel Flores | 12–17 Dec | 15:00 check-in | HF-882 |
";

    #[test]
    fn quotes_matching_table_row_intact_without_truncation() {
        let ans = extract_answer(SAMPLE_TRIP, "return flight time");
        assert!(ans.matched);
        assert!(!ans.blocks.is_empty());
        assert!(ans.blocks.len() <= MAX_DOC_BLOCKS);
        assert!(
            ans.blocks[0].contains("Return flight") && ans.blocks[0].contains("14:20"),
            "expected intact return flight table row, got: {:?}",
            ans.blocks
        );
        assert!(
            ans.blocks[0].contains("| Item | Date | Time | Ref |"),
            "expected preserved table header, got: {:?}",
            ans.blocks
        );
    }

    #[test]
    fn returns_unmatched_when_document_does_not_contain_answer() {
        let ans = extract_answer(SAMPLE_TRIP, "dentist insurance policy number");
        assert!(!ans.matched);
        assert!(ans.blocks.is_empty());
    }
}
