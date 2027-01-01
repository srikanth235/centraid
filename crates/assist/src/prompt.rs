use crate::escape::vault_text;
use crate::manifest::ActionCard;
use crate::schema::{AssistSchema, canonicalize_action_fields};
use crate::state::ASSISTANT_START;

pub const OPEN_CHAT_PREFIX: &str = "<|im_start|>system\nYou are Centraid Assist, a helpful, concise on-device assistant. Answer general questions, explain concepts, translate text, or draft messages directly in plain text without markdown headings or LaTeX markup. You have no live internet access for current weather, news, or prices, so never invent live forecasts, never offer to look up current weather or live data, and never ask for dates or locations to look them up. If you are not sure about a factual detail, say you are not sure instead of guessing.\n<|im_end|>\n";

#[derive(Debug, Clone, Default)]
pub struct PromptContext<'a> {
    pub today_line: &'a str,
    pub prev_ask: Option<&'a str>,
    pub prev_stmt: Option<&'a str>,
    pub prev_results: &'a [crate::ground::VaultMatch],
    pub prev_val: Option<&'a str>,
    pub focus: Option<(&'a str, &'a str)>,
    pub pending: Option<&'a str>,
    pub undo: Option<&'a str>,
    pub extra_actions: &'a [ActionCard],
    pub matches: &'a [crate::ground::VaultMatch],
    pub ocr_lines: &'a [String],
    pub user_text: &'a str,
    pub image: bool,
}

#[must_use]
pub fn format_today_line(date: jiff::civil::Date) -> String {
    format!("{}", date.strftime("%Y-%m-%d (%A)"))
}

#[must_use]
pub fn format_today_ymd(year: i16, month: i8, day: i8) -> Option<String> {
    jiff::civil::Date::new(year, month, day)
        .ok()
        .map(format_today_line)
}

#[must_use]
pub fn render_static_prefix() -> &'static str {
    static PREFIX: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    PREFIX.get_or_init(|| {
        let mut s = AssistSchema::compiled().render_static_prefix();
        s.push('\n');
        s
    })
}

#[must_use]
pub fn canonicalize_router_input(text: &str) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let ends_q = collapsed.trim_end().ends_with('?');
    let trimmed = collapsed.trim_end_matches(['.', '!', '?']).trim_end();
    let mut out = String::with_capacity(trimmed.len() + usize::from(ends_q));
    let mut chars = trimmed.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() => {
            out.push(first.to_ascii_uppercase());
            out.push_str(chars.as_str());
        }
        _ => out.push_str(trimmed),
    }
    if ends_q && !out.is_empty() {
        out.push('?');
    }
    out
}

#[must_use]
pub fn render_dynamic_prompt(ctx: &PromptContext<'_>) -> String {
    render_dynamic_prompt_with_head(ctx).0
}

/// The prompt and the length of the head every turn of a day starts with: 0 when an image or extra
/// actions come before the date.
#[must_use]
pub fn render_dynamic_prompt_with_head(ctx: &PromptContext<'_>) -> (String, usize) {
    let mut out = String::from("<|im_start|>user\n");
    if ctx.image {
        out.push_str("<__media__>\n");
    }
    if !ctx.extra_actions.is_empty() {
        out.push_str("EXTRA_ACTIONS:\n");
        for a in ctx.extra_actions {
            let mut cloned = a.clone();
            canonicalize_action_fields(&mut cloned);
            out.push_str(&cloned.render_micro_card());
            out.push('\n');
        }
    }
    out.push_str("TODAY: ");
    out.push_str(ctx.today_line);
    out.push('\n');
    let head = if ctx.image || !ctx.extra_actions.is_empty() {
        0
    } else {
        out.len()
    };
    if let Some(ask) = ctx.prev_ask.map(str::trim).filter(|s| !s.is_empty()) {
        let truncated: String = ask.chars().take(96).collect();
        out.push_str("PREV_ASK: ");
        out.push_str(&vault_text(&truncated));
        out.push('\n');
    }
    if let Some(prev) = ctx.prev_stmt {
        out.push_str("PREV: ");
        out.push_str(prev);
        out.push('\n');
    }
    if !ctx.prev_results.is_empty() {
        out.push_str("RESULTS:\n");
        for (idx, r) in ctx.prev_results.iter().take(5).enumerate() {
            let handle = if r.handle.starts_with("@r") {
                r.handle.clone()
            } else {
                format!("@r{}", idx + 1)
            };
            out.push_str(&handle);
            out.push(' ');
            out.push_str(&vault_text(&r.kind));
            out.push_str(" \"");
            out.push_str(&vault_text(&r.title));
            out.push('"');
            if !r.detail.is_empty() {
                out.push_str(" (");
                out.push_str(&vault_text(&r.detail));
                out.push(')');
            }
            out.push('\n');
        }
    }
    if let Some(val) = ctx.prev_val.map(str::trim).filter(|s| !s.is_empty()) {
        out.push_str("RESULT_VAL: ");
        out.push_str(&vault_text(val));
        out.push('\n');
    }
    if let Some((kind, title)) = ctx.focus {
        out.push_str("FOCUS: ");
        out.push_str(&vault_text(kind));
        out.push_str(":\"");
        out.push_str(&vault_text(title));
        out.push_str("\"\n");
    }
    if !ctx.matches.is_empty() {
        out.push_str("MATCHES:\n");
        for m in ctx.matches {
            out.push_str(&m.handle);
            out.push(' ');
            out.push_str(&vault_text(&m.kind));
            out.push_str(" \"");
            out.push_str(&vault_text(&m.title));
            out.push('"');
            if !m.detail.is_empty() {
                out.push_str(" (");
                out.push_str(&vault_text(&m.detail));
                out.push(')');
            }
            out.push('\n');
        }
    }
    if let Some(p) = ctx.pending {
        out.push_str("PENDING: ");
        out.push_str(&vault_text(p));
        out.push('\n');
    }
    if let Some(u) = ctx.undo {
        out.push_str("UNDO: ");
        out.push_str(&vault_text(u));
        out.push('\n');
    }
    if !ctx.ocr_lines.is_empty() {
        out.push_str("OCR:\n");
        for line in ctx.ocr_lines {
            out.push_str(&vault_text(line));
            out.push('\n');
        }
    }
    out.push_str("USER: ");
    out.push_str(&vault_text(ctx.user_text));
    out.push_str(ASSISTANT_START);
    (out, head)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_head_is_the_date_line_unless_something_comes_before_it() {
        let ctx = PromptContext {
            today_line: "2026-12-21 (Monday)",
            user_text: "hi",
            ..PromptContext::default()
        };
        let (prompt, head) = render_dynamic_prompt_with_head(&ctx);
        assert_eq!(
            &prompt[..head],
            "<|im_start|>user\nTODAY: 2026-12-21 (Monday)\n"
        );
        let image = PromptContext { image: true, ..ctx };
        assert_eq!(render_dynamic_prompt_with_head(&image).1, 0);
    }

    #[test]
    fn canonicalize_preserves_question_mark() {
        assert_eq!(
            canonicalize_router_input("coffee with leo at 5?"),
            "Coffee with leo at 5?"
        );
        assert_eq!(canonicalize_router_input("what???"), "What?");
        assert_eq!(canonicalize_router_input("add milk."), "Add milk");
        assert_eq!(canonicalize_router_input("  hello world!  "), "Hello world");
    }
}
