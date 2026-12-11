use serde::{Deserialize, Serialize};

pub const PROMPT_WEIGHT: f32 = 0.0;
pub const STRING_SPAN_WEIGHT: f32 = 1.0;
pub const DECISION_WEIGHT: f32 = 3.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RenderedTokens {
    pub text: String,
    pub input_ids: Vec<u32>,
    pub weights: Vec<f32>,
}

pub fn tokenizer() -> anyhow::Result<&'static crate::tokenizer::Bpe> {
    static TOKENIZER: std::sync::OnceLock<Result<crate::tokenizer::Bpe, String>> =
        std::sync::OnceLock::new();
    TOKENIZER
        .get_or_init(|| {
            crate::tokenizer::Bpe::from_packed(include_bytes!("../assets/qwen-bpe.json.zst"))
                .map_err(|e| e.to_string())
        })
        .as_ref()
        .map_err(|e| anyhow::anyhow!("{e}"))
}

pub fn static_prefix_ids() -> anyhow::Result<&'static [u32]> {
    static PREFIX_IDS: std::sync::OnceLock<Result<Vec<u32>, String>> = std::sync::OnceLock::new();
    PREFIX_IDS
        .get_or_init(|| {
            tokenizer()
                .and_then(|bpe| {
                    Ok(bpe
                        .encode(centraid_assist::state::static_system_prefix())?
                        .0)
                })
                .map_err(|e| e.to_string())
        })
        .as_ref()
        .map(Vec::as_slice)
        .map_err(|e| anyhow::anyhow!("{e}"))
}

/// Encodes the complete wire text once so BPE merges across IR punctuation keep their real IDs.
///
/// # Errors
/// Returns an error if the pinned tokenizer or loss spans are invalid.
pub fn render_weighted_tokens(prompt: &str, target_ir: &str) -> anyhow::Result<RenderedTokens> {
    let static_prefix = centraid_assist::state::static_system_prefix();
    let text = format!("{prompt}{target_ir}<|im_end|>");
    if prompt.starts_with(static_prefix) {
        let prefix_ids = static_prefix_ids()?;
        let suffix_text = &text[static_prefix.len()..];
        let suffix_prompt_len = prompt.len() - static_prefix.len();
        let (suffix_ids, suffix_offsets) = tokenizer()?.encode(suffix_text)?;
        let mut suffix_byte_weights = vec![STRING_SPAN_WEIGHT; suffix_text.len()];
        suffix_byte_weights[..suffix_prompt_len].fill(PROMPT_WEIGHT);
        let mut pos = 0;
        for (word, weight) in tokenize_target_with_weights(target_ir) {
            let offset = target_ir[pos..]
                .find(&word)
                .ok_or_else(|| anyhow::anyhow!("unaligned loss span {word}"))?;
            pos += offset;
            suffix_byte_weights[suffix_prompt_len + pos..suffix_prompt_len + pos + word.len()]
                .fill(weight);
            pos += word.len();
        }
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
    let mut byte_weights = vec![STRING_SPAN_WEIGHT; text.len()];
    byte_weights[..prompt.len()].fill(PROMPT_WEIGHT);
    let mut pos = 0;
    for (word, weight) in tokenize_target_with_weights(target_ir) {
        let offset = target_ir[pos..]
            .find(&word)
            .ok_or_else(|| anyhow::anyhow!("unaligned loss span {word}"))?;
        pos += offset;
        byte_weights[prompt.len() + pos..prompt.len() + pos + word.len()].fill(weight);
        pos += word.len();
    }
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

fn tokenize_target_with_weights(target_ir: &str) -> Vec<(String, f32)> {
    let mut out = Vec::new();
    let bytes = target_ir.as_bytes();
    let mut i = 0usize;
    let mut expecting_value = false;
    let mut expecting_find_kind = false;
    let mut in_open = false;
    let mut in_calc = false;

    while i < bytes.len() {
        let ch = target_ir[i..].chars().next().unwrap_or(' ');
        if ch.is_ascii_whitespace() {
            i += ch.len_utf8();
            continue;
        }

        if ch == '"' {
            let start = i;
            i += 1;
            let mut escaped = false;
            while i < bytes.len() {
                let c = target_ir[i..].chars().next().unwrap_or('"');
                i += c.len_utf8();
                if escaped {
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == '"' {
                    break;
                }
            }
            let span = &target_ir[start..i];
            let weight = if in_open {
                in_open = false;
                DECISION_WEIGHT
            } else {
                STRING_SPAN_WEIGHT
            };
            for part in span.split_whitespace() {
                out.push((part.to_owned(), weight));
            }
            expecting_value = false;
            continue;
        }

        if ch == '@' || ch == '$' {
            let start = i;
            i += 1;
            while i < bytes.len() {
                let c = target_ir[i..].chars().next().unwrap_or(' ');
                if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '?') {
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
            out.push((target_ir[start..i].to_owned(), DECISION_WEIGHT));
            expecting_value = false;
            continue;
        }

        if ch.is_ascii_alphanumeric() || ch == '_' {
            let start = i;
            while i < bytes.len() {
                let c = target_ir[i..].chars().next().unwrap_or(' ');
                if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-' | '/') {
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
            let tok = &target_ir[start..i];
            let followed_by_paren = target_ir[i..].trim_start().starts_with('(');
            let is_root = out.is_empty()
                && matches!(
                    tok,
                    "do" | "find" | "more" | "calc" | "chat" | "open" | "undo" | "cancel"
                );
            let weight = if is_root {
                if tok == "find" {
                    expecting_find_kind = true;
                } else if tok == "open" {
                    in_open = true;
                } else if tok == "calc" {
                    in_calc = true;
                }
                DECISION_WEIGHT
            } else if tok == "find" && followed_by_paren {
                expecting_find_kind = true;
                expecting_value = false;
                DECISION_WEIGHT
            } else if expecting_find_kind {
                expecting_find_kind = false;
                DECISION_WEIGHT
            } else if followed_by_paren || expecting_value {
                expecting_value = false;
                DECISION_WEIGHT
            } else if in_calc && !target_ir[i..].trim_start().starts_with('=') {
                DECISION_WEIGHT
            } else {
                STRING_SPAN_WEIGHT
            };
            out.push((tok.to_owned(), weight));
            continue;
        }

        match ch {
            '=' => {
                expecting_value = true;
            }
            ',' | ')' | ']' => {
                expecting_value = false;
            }
            _ => {}
        }
        out.push((ch.to_string(), STRING_SPAN_WEIGHT));
        i += ch.len_utf8();
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assigns_zero_prompt_three_decision_and_one_string_weights() {
        let prompt = "<|im_start|>system\nhi<|im_end|>\n<|im_start|>user\nlog coffee<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n";
        let target = r#"do(touch.log(kind=in_person, people=[@e1, @e2], note="great coffee"))"#;
        let rendered = render_weighted_tokens(prompt, target).expect("valid tokenizer");
        assert_eq!(rendered.input_ids.last(), Some(&248046));
        assert_eq!(rendered.input_ids.len(), rendered.weights.len());

        let prompt_len = tokenizer().unwrap().encode(prompt).unwrap().0.len();
        assert!(rendered.weights[..prompt_len].iter().all(|&w| w == 0.0));

        let target_pairs = tokenize_target_with_weights(target);
        assert_eq!(target_pairs[0], ("do".to_owned(), 3.0));
        assert!(
            target_pairs
                .iter()
                .any(|(t, w)| t == "touch.log" && *w == 3.0)
        );
        assert!(
            target_pairs
                .iter()
                .any(|(t, w)| t == "in_person" && *w == 3.0)
        );
        assert!(target_pairs.iter().any(|(t, w)| t == "@e1" && *w == 3.0));
        assert!(target_pairs.iter().any(|(t, w)| t == "@e2" && *w == 3.0));
        assert!(
            target_pairs
                .iter()
                .any(|(t, w)| t == "\"great" && *w == 1.0)
        );
    }

    #[test]
    fn weights_composable_calc_find_and_open_decisions() {
        let calc = r#"calc(find(transaction, payee="Blue Bottle"), sum, amount_minor)"#;
        let pairs = tokenize_target_with_weights(calc);
        assert_eq!(pairs[0], ("calc".to_owned(), 3.0));
        assert!(pairs.iter().any(|(t, w)| t == "find" && *w == 3.0));
        assert!(pairs.iter().any(|(t, w)| t == "transaction" && *w == 3.0));
        assert!(pairs.iter().any(|(t, w)| t == "sum" && *w == 3.0));
        assert!(pairs.iter().any(|(t, w)| t == "amount_minor" && *w == 3.0));
        assert!(pairs.iter().any(|(t, w)| t == "\"Blue" && *w == 1.0));

        let open = r#"open("locker.wall")"#;
        let open_pairs = tokenize_target_with_weights(open);
        assert_eq!(open_pairs[0], ("open".to_owned(), 3.0));
        assert!(
            open_pairs
                .iter()
                .any(|(t, w)| t == "\"locker.wall\"" && *w == 3.0)
        );
    }

    #[test]
    fn cached_static_prefix_encoding_matches_full_encoding_bit_for_bit() {
        let prefix = centraid_assist::state::static_system_prefix();
        let tail = "<|im_start|>user\nVALUES: @d1=2026-12-08\nRemind me to buy milk<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n";
        let full_prompt = format!("{prefix}{tail}");
        let target = r#"do(task.add(title="buy milk", due=@d1))"#;

        let cached = render_weighted_tokens(&full_prompt, target).expect("cached");
        let full_text = format!("{full_prompt}{target}<|im_end|>");
        let (uncached_ids, uncached_offsets) = tokenizer().unwrap().encode(&full_text).unwrap();

        assert_eq!(cached.input_ids, uncached_ids);
        assert_eq!(cached.weights.len(), cached.input_ids.len());
        let prefix_len = static_prefix_ids().unwrap().len();
        println!("static_system_prefix_tokens={prefix_len}");
        assert!(
            prefix_len > 500 && prefix_len <= 3100,
            "unexpected prefix token len: {prefix_len}"
        );

        let prompt_byte_len = full_prompt.len();
        let uncached_prompt_tokens = uncached_offsets
            .iter()
            .filter(|&&(a, _)| a < prompt_byte_len)
            .count();
        assert!(
            cached.weights[..uncached_prompt_tokens]
                .iter()
                .all(|&w| w == 0.0)
        );
        assert!(cached.weights[uncached_prompt_tokens..].contains(&3.0));
    }
}
