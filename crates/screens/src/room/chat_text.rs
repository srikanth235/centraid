use super::selector::{Handler, Sel};
use crate::kit::rich_text::{self, Address, LinkTarget};
use crate::strings::{Locale, chat as words};
use centraid_api_proto::core_v1 as wire;

fn cells(line: &str) -> Option<Vec<String>> {
    let inner = line.trim().strip_prefix('|')?.strip_suffix('|')?;
    let parts: Vec<_> = inner.split('|').map(|s| s.trim().to_owned()).collect();
    (2..=12).contains(&parts.len()).then_some(parts)
}

fn table(lines: &[&str]) -> Option<wire::RoomChatPart> {
    let header = cells(lines.first()?)?;
    let separator = cells(lines.get(1)?)?;
    if header.len() != separator.len()
        || !separator.iter().all(|s| {
            let rule = s.trim_matches(':');
            rule.len() >= 3 && rule.bytes().all(|b| b == b'-')
        })
    {
        return None;
    }
    let count = header.len();
    let right_columns = separator
        .iter()
        .enumerate()
        .filter(|(_, rule)| rule.ends_with(':'))
        .filter_map(|(column, _)| u32::try_from(column).ok())
        .collect();
    let mut rows = vec![wire::RoomChatRow { cells: header }];
    for line in &lines[2..] {
        let Some(cells) = cells(line).filter(|v| v.len() == count) else {
            break;
        };
        rows.push(wire::RoomChatRow { cells });
    }
    Some(wire::RoomChatPart {
        rows,
        right_columns,
        ..Default::default()
    })
}

/// An answer's links are the model's words, and open nothing.
struct Said;

impl rich_text::Taps for Said {
    fn link(&mut self, _: &mut Sel, title: &str) -> LinkTarget {
        LinkTarget {
            label: Some(format!("[[{title}]]")),
            ..LinkTarget::still(wire::RoomRichSpanKind::Text)
        }
    }

    fn address(&self) -> Address {
        Address::Typed
    }
}

pub(super) fn parts(
    sel: &mut Sel,
    key: &str,
    text: &str,
    snippets: &mut Vec<String>,
) -> Vec<wire::RoomChatPart> {
    let lines: Vec<_> = text.lines().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if lines[i].trim_start().starts_with("```") {
            let start = i + 1;
            i = start;
            while i < lines.len() && lines[i].trim() != "```" {
                i += 1;
            }
            let code = lines[start..i].join("\n");
            i += 1;
            if code.is_empty() {
                continue;
            }
            let selector_id = sel.on(
                format!("{key}/code/{start}"),
                Handler::Tag(format!("chat:snippet:{}", snippets.len())),
            );
            snippets.push(code.clone());
            out.push(wire::RoomChatPart {
                code,
                copy_code: Some(wire::RoomAction {
                    label: words::copy_code(Locale::En),
                    icon: "Copy".to_owned(),
                    selector_id,
                    enabled: true,
                    ..Default::default()
                }),
                ..Default::default()
            });
        } else if let Some(block) = table(&lines[i..]) {
            i += block.rows.len() + 1;
            out.push(block);
        } else {
            let start = i;
            i += 1;
            while i < lines.len()
                && !lines[i].trim_start().starts_with("```")
                && table(&lines[i..]).is_none()
            {
                i += 1;
            }
            let said = lines[start..i].join("\n");
            let prose = rich_text::wire_lines(sel, &said, &rich_text::parse(&said), &mut Said);
            out.push(wire::RoomChatPart {
                prose,
                ..Default::default()
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_keeps_code_literal_and_tables_rectangular() {
        let mut snippets = Vec::new();
        let blocks = parts(
            &mut Sel::default(),
            "a",
            "# Plan\n| Week | Cost |\n| --- | ---: |\n| 1 | 25 |\n```rs\n  **raw**\n```\nNext",
            &mut snippets,
        );
        assert_eq!(blocks.len(), 4);
        assert_eq!(blocks[1].rows[1].cells, ["1", "25"]);
        assert_eq!(blocks[1].right_columns, [1]);
        assert_eq!(snippets, ["  **raw**"]);
        assert_eq!(
            blocks[2].copy_code.as_ref().map(|copy| copy.icon.as_str()),
            Some("Copy")
        );
        assert_eq!(blocks[3].prose[0].spans[0].text, "Next");
    }
}
