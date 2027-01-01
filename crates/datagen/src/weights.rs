use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

use centraid_assist::prompt::render_static_prefix;
use serde::{Deserialize, Serialize};

pub const PROMPT_WEIGHT: f32 = 0.0;
pub const BOILERPLATE_WEIGHT: f32 = 0.5;
pub const STRING_SPAN_WEIGHT: f32 = 1.0;
pub const SLOT_WEIGHT: f32 = 2.0;
pub const DECISION_WEIGHT: f32 = 5.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RenderedTokens {
    pub text: String,
    pub input_ids: Vec<u32>,
    pub weights: Vec<f32>,
}

pub fn tokenizer() -> anyhow::Result<&'static crate::tokenizer::Bpe> {
    static TOKENIZER: OnceLock<Result<crate::tokenizer::Bpe, String>> = OnceLock::new();
    TOKENIZER
        .get_or_init(|| {
            crate::tokenizer::Bpe::from_packed(include_bytes!("../assets/qwen-bpe.json.zst"))
                .map_err(|e| e.to_string())
        })
        .as_ref()
        .map_err(|e| anyhow::anyhow!("{e}"))
}

pub fn static_prefix_ids() -> anyhow::Result<&'static [u32]> {
    static PREFIX_IDS: OnceLock<Result<Vec<u32>, String>> = OnceLock::new();
    PREFIX_IDS
        .get_or_init(|| {
            tokenizer()
                .and_then(|bpe| Ok(bpe.encode(render_static_prefix())?.0))
                .map_err(|e| e.to_string())
        })
        .as_ref()
        .map(Vec::as_slice)
        .map_err(|e| anyhow::anyhow!("{e}"))
}

fn cached_prefix_ids(static_prefix: &str) -> anyhow::Result<Vec<u32>> {
    static CACHE: OnceLock<Mutex<BTreeMap<String, Vec<u32>>>> = OnceLock::new();
    let mutex = CACHE.get_or_init(|| Mutex::new(BTreeMap::new()));
    if let Some(ids) = mutex.lock().unwrap().get(static_prefix).cloned() {
        return Ok(ids);
    }
    let ids = tokenizer()?.encode(static_prefix)?.0;
    mutex
        .lock()
        .unwrap()
        .insert(static_prefix.to_owned(), ids.clone());
    Ok(ids)
}

pub fn render_weighted_tokens(prompt: &str, target_stmt: &str) -> anyhow::Result<RenderedTokens> {
    let static_prefix = render_static_prefix();
    let prefix_ids = static_prefix_ids()?;
    render_with_cached_prefix(static_prefix, prefix_ids, prompt, target_stmt)
}

pub fn render_weighted_tokens_for(
    static_prefix: &str,
    prompt: &str,
    target_stmt: &str,
) -> anyhow::Result<RenderedTokens> {
    let prefix_ids = cached_prefix_ids(static_prefix)?;
    render_with_cached_prefix(static_prefix, &prefix_ids, prompt, target_stmt)
}

fn is_short_control(target: &str) -> bool {
    matches!(
        target,
        "CLARIFY()" | "CHAT()" | "MORE()" | "UNDO()" | "CANCEL()"
    ) || target.starts_with("OPEN(")
}

fn render_with_cached_prefix(
    static_prefix: &str,
    prefix_ids: &[u32],
    prompt: &str,
    target_stmt: &str,
) -> anyhow::Result<RenderedTokens> {
    let text = format!("{prompt}{target_stmt}<|im_end|>");
    let eos_weight = if is_short_control(target_stmt) {
        DECISION_WEIGHT
    } else {
        STRING_SPAN_WEIGHT
    };
    if prompt.starts_with(static_prefix) {
        let suffix_text = &text[static_prefix.len()..];
        let suffix_prompt_len = prompt.len() - static_prefix.len();
        let (suffix_ids, suffix_offsets) = tokenizer()?.encode(suffix_text)?;
        let mut suffix_byte_weights = vec![eos_weight; suffix_text.len()];
        suffix_byte_weights[..suffix_prompt_len].fill(PROMPT_WEIGHT);
        assign_byte_weights(
            target_stmt,
            &mut suffix_byte_weights[suffix_prompt_len..suffix_prompt_len + target_stmt.len()],
        );
        let mut input_ids = Vec::with_capacity(prefix_ids.len() + suffix_ids.len());
        input_ids.extend_from_slice(prefix_ids);
        input_ids.extend_from_slice(&suffix_ids);

        let mut weights = Vec::with_capacity(input_ids.len());
        weights.resize(prefix_ids.len(), PROMPT_WEIGHT);
        weights.extend(suffix_offsets.into_iter().map(|(a, b)| {
            suffix_byte_weights[a..b]
                .iter()
                .copied()
                .fold(0.0, f32::max)
        }));
        return Ok(RenderedTokens {
            text,
            input_ids,
            weights,
        });
    }

    let (input_ids, offsets) = tokenizer()?.encode(&text)?;
    let mut byte_weights = vec![eos_weight; text.len()];
    byte_weights[..prompt.len()].fill(PROMPT_WEIGHT);
    assign_byte_weights(
        target_stmt,
        &mut byte_weights[prompt.len()..prompt.len() + target_stmt.len()],
    );
    let weights = offsets
        .into_iter()
        .map(|(a, b)| byte_weights[a..b].iter().copied().fold(0.0, f32::max))
        .collect();
    Ok(RenderedTokens {
        text,
        input_ids,
        weights,
    })
}

fn is_sql_boilerplate_kw(tok: &str) -> bool {
    matches!(
        tok,
        "FROM"
            | "WHERE"
            | "AND"
            | "OR"
            | "ORDER"
            | "BY"
            | "GROUP"
            | "ASC"
            | "DESC"
            | "LIMIT"
            | "IS"
            | "NOT"
            | "NULL"
    )
}

fn is_statement_head(tok: &str) -> bool {
    tok == centraid_domain::chat_dialect::SELECT_KW
        || matches!(
            tok,
            "do" | "EVAL" | "OPEN" | "CLARIFY" | "CHAT" | "MORE" | "UNDO" | "CANCEL"
        )
}

fn is_discriminator_key(tok: &str) -> bool {
    matches!(tok, "flow" | "metric" | "transfer" | "kind" | "status")
}

fn assign_byte_weights(target: &str, byte_weights: &mut [f32]) {
    let bytes = target.as_bytes();
    let mut i = 0usize;
    let mut expecting_enum_quote = false;
    let mut expecting_discriminator_val = false;
    let mut expecting_table = false;
    let mut in_open = false;
    let mut last_key = "";

    while i < bytes.len() {
        let ch = target[i..].chars().next().unwrap_or(' ');
        if ch.is_ascii_whitespace() {
            i += ch.len_utf8();
            continue;
        }
        if ch == '\'' {
            let start = i;
            i += 1;
            while i < bytes.len() {
                let c = target[i..].chars().next().unwrap_or('\'');
                i += c.len_utf8();
                if c == '\'' {
                    if target[i..].starts_with('\'') {
                        i += 1;
                    } else {
                        break;
                    }
                }
            }
            let prefix = &target[..start];
            let is_temporal_quote = prefix.ends_with("during(")
                || prefix.ends_with("at(")
                || prefix.ends_with("date(")
                || prefix.ends_with("days(")
                || prefix.ends_with("free_at(")
                || prefix.ends_with("clashes_at(")
                || prefix.ends_with("interval ");
            let w = if expecting_discriminator_val {
                DECISION_WEIGHT
            } else if expecting_enum_quote || is_temporal_quote {
                SLOT_WEIGHT
            } else {
                STRING_SPAN_WEIGHT
            };
            byte_weights[start..i].fill(w);
            expecting_enum_quote = false;
            expecting_discriminator_val = false;
            continue;
        }
        if ch == '"' {
            let start = i;
            i += 1;
            let mut escaped = false;
            while i < bytes.len() {
                let c = target[i..].chars().next().unwrap_or('"');
                i += c.len_utf8();
                if escaped {
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == '"' {
                    break;
                }
            }
            let w = if in_open {
                in_open = false;
                DECISION_WEIGHT
            } else {
                STRING_SPAN_WEIGHT
            };
            byte_weights[start..i].fill(w);
            expecting_discriminator_val = false;
            continue;
        }
        if ch == '$' || ch == '@' {
            let start = i;
            i += 1;
            while i < bytes.len()
                && ((ch == '$' && bytes[i].is_ascii_digit())
                    || (ch == '@' && bytes[i].is_ascii_alphanumeric()))
            {
                i += 1;
            }
            byte_weights[start..i].fill(SLOT_WEIGHT);
            expecting_enum_quote = false;
            expecting_discriminator_val = false;
            continue;
        }
        if ch.is_ascii_alphanumeric() || ch == '_' {
            let start = i;
            while i < bytes.len() {
                let c = target[i..].chars().next().unwrap_or(' ');
                if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '/') {
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
            let tok = &target[start..i];
            let next_is_lparen = target[i..].starts_with('(');
            let next_is_eq = target[i..].trim_start().starts_with('=');
            let w = if (start == 0 && is_statement_head(tok))
                || is_statement_head(tok)
                || expecting_table
                || (tok.contains('.') && next_is_lparen)
                || (expecting_discriminator_val && matches!(tok, "in" | "out" | "true" | "false"))
                || (expecting_enum_quote && matches!(tok, "true" | "false"))
            {
                DECISION_WEIGHT
            } else if is_sql_boilerplate_kw(tok) {
                BOILERPLATE_WEIGHT
            } else {
                SLOT_WEIGHT
            };
            if tok == "OPEN" {
                in_open = true;
            }
            expecting_table = tok == "FROM";
            if next_is_eq {
                last_key = tok;
            }
            byte_weights[start..i].fill(w);
            expecting_enum_quote = false;
            expecting_discriminator_val = false;
            continue;
        }
        if ch == '=' {
            expecting_enum_quote = true;
            expecting_discriminator_val = is_discriminator_key(last_key);
        } else if matches!(ch, ',' | ')' | ']') {
            expecting_enum_quote = false;
            expecting_discriminator_val = false;
            last_key = "";
        }
        let w = if matches!(ch, '(' | ')' | ',' | '=' | ';' | '[' | ']' | '{' | '}') {
            BOILERPLATE_WEIGHT
        } else {
            SLOT_WEIGHT
        };
        byte_weights[i..i + ch.len_utf8()].fill(w);
        i += ch.len_utf8();
    }
}

#[cfg(test)]
mod tests {
    use centraid_assist::gbnf::compile_gbnf;
    use centraid_assist::lex::LexedTurn;
    use centraid_assist::prompt::{PromptContext, render_dynamic_prompt};
    use centraid_assist::schema::AssistSchema;
    use centraid_domain::chat_dialect::{
        eval_expr, eval_with, select_scalar, select_where, subquery_ids,
    };

    use super::*;
    use crate::gbnf::gbnf_accepts;

    #[test]
    fn static_prefix_fits_budget_and_gbnf_accepts_round5_cases() {
        let prefix_tokens = static_prefix_ids().unwrap().len();
        println!("static_prefix_tokens={prefix_tokens}");
        assert!(
            prefix_tokens < 2200,
            "static prefix too large: {prefix_tokens}"
        );

        let schema = AssistSchema::compiled();
        let samples = [
            (
                "which of my reminders are overdue",
                select_where("*", "task", "status = 'open' AND during('overdue')"),
                false,
            ),
            (
                "did i walk more on monday or tuesday",
                select_where(
                    "day, value",
                    "measurement",
                    "metric = 'steps' AND (during('last monday') OR during('last tuesday'))",
                ),
                false,
            ),
            (
                "whats the biggest single expense i had this year",
                format!(
                    "{} ORDER BY amount DESC LIMIT 1",
                    select_where("*", "txn", "flow = 'out' AND during('this year')")
                ),
                false,
            ),
            (
                "did i spend more on groceries or fuel last month",
                format!(
                    "{} GROUP BY category_id",
                    select_where(
                        "category_id, sum(amount)",
                        "txn",
                        "(about('groceries') OR about('fuel')) AND during('last month')"
                    )
                ),
                false,
            ),
            (
                "anything scheduled for the day after tomorrow",
                select_where("*", "event", "during('day after tomorrow')"),
                false,
            ),
            (
                "total i paid for electricity so far",
                select_where(
                    "sum(amount)",
                    "txn",
                    "flow = 'out' AND about('electricity')",
                ),
                false,
            ),
            ("what is 18 percent of 2450", eval_expr("18% * 2450"), false),
            (
                "what share of my spending this month went to groceries",
                eval_with(
                    &[
                        &select_where(
                            "sum(amount)",
                            "txn",
                            "flow = 'out' AND during('this month')",
                        ),
                        &select_where(
                            "sum(amount)",
                            "txn",
                            "flow = 'out' AND during('this month') AND about('groceries')",
                        ),
                    ],
                    "($2 / $1) in %",
                ),
                false,
            ),
            (
                "move my coffee to 5pm",
                "do(event.edit(id=ref('coffee'), starts=at('today 17:00')))".to_owned(),
                false,
            ),
            (
                "add milk and eggs to the groceries note",
                "do(note.append(id=ref('groceries'), items=['milk', 'eggs']))".to_owned(),
                false,
            ),
            (
                "push the dentist call reminder back by two hours",
                "do(task.edit(id=ref('dentist call'), due=interval '2 hours'))".to_owned(),
                false,
            ),
            (
                "what day of the week is christmas this year",
                eval_expr("weekday(date('christmas'))"),
                false,
            ),
            (
                "remove the pick up dry cleaning reminder",
                "do(entity.trash(id=ref('pick up dry cleaning')))".to_owned(),
                false,
            ),
            (
                "where do things stand with my passport renewal",
                select_where("*", "vault", "about('passport renewal')"),
                false,
            ),
            (
                "cancel everything on my calendar tomorrow",
                format!(
                    "do(event.cancel(id={}))",
                    subquery_ids("event", Some("during('tomorrow')"))
                ),
                false,
            ),
            (
                "am i free at 2:30pm tomorrow",
                select_scalar("free_at('tomorrow 14:30')"),
                false,
            ),
            ("show more", "MORE()".to_owned(), false),
            ("undo that", "UNDO()".to_owned(), false),
            ("hey there", "CHAT()".to_owned(), false),
            ("delete it", "CLARIFY()".to_owned(), false),
            (
                "mark it done",
                "do(task.complete(id=ref(it)))".to_owned(),
                true,
            ),
            (
                "remind me tomorrow",
                "do(task.add(due=at('tomorrow')))".to_owned(),
                false,
            ),
            (
                "dropped 42 dollars at blue bottle coffee",
                "do(txn.add(title='Blue Bottle Coffee', amount=42, flow=out))".to_owned(),
                false,
            ),
        ];

        for (user_text, target, has_focus) in samples {
            let lexed = LexedTurn::extract(user_text, &[], None);
            let focus_kind = has_focus.then_some("task");
            let grammar = compile_gbnf(schema, &lexed, &[], focus_kind, &[]);
            assert!(
                gbnf_accepts(&grammar, &target),
                "GBNF rejected valid target for {user_text:?}: {target}"
            );

            let prompt = format!(
                "{}{}",
                render_static_prefix(),
                render_dynamic_prompt(&PromptContext {
                    today_line: "2026-12-17 Thu 09:00",
                    user_text,
                    ..Default::default()
                })
            );
            let rendered = render_weighted_tokens(&prompt, &target).expect("encode");
            assert_eq!(rendered.input_ids.len(), rendered.weights.len());
            assert!(rendered.weights.contains(&DECISION_WEIGHT));
        }

        let lexed = LexedTurn::extract("empty trash and create album", &[], None);
        let grammar = compile_gbnf(schema, &lexed, &[], None, &[]);
        for bad in [
            "do(entity.empty_trash(due_only=true, due_only=true))",
            "do(container.add(title='Tahoe Trip'))",
            "do(task.add(priority=high, title='Buy milk'))",
            "do(task.add(rule='FREQ=DAILY'))",
        ] {
            assert!(
                !gbnf_accepts(&grammar, bad),
                "expected GBNF rejection for invalid/non-canonical {bad}"
            );
        }
    }

    #[test]
    fn three_tier_weights_separate_decisions_slots_strings_and_boilerplate() {
        let prompt = format!(
            "{}{}",
            render_static_prefix(),
            render_dynamic_prompt(&PromptContext {
                today_line: "2026-12-17 Thu 09:00",
                user_text: "how much did i spend on groceries last month",
                ..Default::default()
            })
        );
        let target = select_where(
            "sum(amount)",
            "txn",
            "flow = 'out' AND about('groceries') AND during('last month')",
        );
        let mut byte_weights = vec![STRING_SPAN_WEIGHT; target.len()];
        assign_byte_weights(&target, &mut byte_weights);
        let weight_of = |needle: &str| {
            let start = target.find(needle).unwrap();
            byte_weights[start]
        };
        assert_eq!(
            weight_of(centraid_domain::chat_dialect::SELECT_KW),
            DECISION_WEIGHT
        );
        assert_eq!(weight_of("txn"), DECISION_WEIGHT);
        assert_eq!(weight_of("'out'"), DECISION_WEIGHT);
        assert_eq!(weight_of("FROM"), BOILERPLATE_WEIGHT);
        assert_eq!(weight_of("WHERE"), BOILERPLATE_WEIGHT);
        assert_eq!(weight_of("AND"), BOILERPLATE_WEIGHT);
        assert_eq!(weight_of("amount"), SLOT_WEIGHT);
        assert_eq!(weight_of("'last month'"), SLOT_WEIGHT);
        assert_eq!(weight_of("'groceries'"), STRING_SPAN_WEIGHT);

        let rendered_clarify = render_weighted_tokens(&prompt, "CLARIFY()").unwrap();
        assert_eq!(
            rendered_clarify.weights.last().copied(),
            Some(DECISION_WEIGHT)
        );
    }
}
