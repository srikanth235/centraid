use super::selector::{Handler, Sel};
use crate::kit::rich_text::{self, Address, LinkTarget};
use crate::strings::{Locale, chat as words};
use centraid_api_proto::core_v1 as wire;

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
        } else {
            let start = i;
            i += 1;
            while i < lines.len() && !lines[i].trim_start().starts_with("```") {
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
    fn markdown_keeps_code_literal() {
        let mut snippets = Vec::new();
        let blocks = parts(
            &mut Sel::default(),
            "a",
            "# Plan\n```rs\n  **raw**\n```\nNext",
            &mut snippets,
        );
        assert_eq!(blocks.len(), 3);
        assert_eq!(snippets, ["  **raw**"]);
        assert_eq!(
            blocks[1].copy_code.as_ref().map(|copy| copy.icon.as_str()),
            Some("Copy")
        );
        assert_eq!(blocks[2].prose[0].spans[0].text, "Next");
    }
}
