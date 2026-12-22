use crate::escape::vault_text;
use crate::manifest::ActionCard;
use crate::schema::{AssistSchema, canonicalize_action_fields};
use crate::state::ASSISTANT_START;

pub const OPEN_CHAT_PREFIX: &str = "<|im_start|>system\nYou are Centraid Assist, a helpful, concise on-device assistant. Answer general questions, explain concepts, translate text, or draft messages directly in plain text without markdown headings or LaTeX markup. You have no live internet access for current weather, news, or prices, so never invent live forecasts, never offer to look up current weather or live data, and never ask for dates or locations to look them up.\n<|im_end|>\n";

#[derive(Debug, Clone, Default)]
pub struct PromptContext<'a> {
    pub today_line: &'a str,
    pub prev_stmt: Option<&'a str>,
    pub focus: Option<(&'a str, &'a str)>,
    pub pending: Option<&'a str>,
    pub undo: Option<&'a str>,
    pub extra_actions: &'a [ActionCard],
    pub ocr_lines: &'a [String],
    pub user_text: &'a str,
    pub image: bool,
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
pub fn render_dynamic_prompt(ctx: &PromptContext<'_>) -> String {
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
    if let Some(prev) = ctx.prev_stmt {
        out.push_str("PREV: ");
        out.push_str(prev);
        out.push('\n');
    }
    if let Some((kind, title)) = ctx.focus {
        out.push_str("FOCUS: ");
        out.push_str(&vault_text(kind));
        out.push_str(":\"");
        out.push_str(&vault_text(title));
        out.push_str("\"\n");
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
    out.push_str(&vault_text(ctx.user_text));
    out.push_str(ASSISTANT_START);
    out
}
