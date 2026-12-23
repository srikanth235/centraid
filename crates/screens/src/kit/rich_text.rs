//! The vault's text reader drawn: its lines as the wire's, with each link resolved and each
//! checklist item given its tap.

use crate::room::selector::Sel;
use crate::strings::{Locale, fill, shared};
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
}
