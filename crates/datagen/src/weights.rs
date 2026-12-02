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

/// Encodes the complete wire text once so BPE merges across IR punctuation keep their real IDs.
///
/// # Errors
/// Returns an error if the pinned tokenizer or loss spans are invalid.
pub fn render_weighted_tokens(prompt: &str, target_ir: &str) -> anyhow::Result<RenderedTokens> {
    let text = format!("{prompt}{target_ir}<|im_end|>");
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
    let mut expecting_op = false;
    let mut expecting_value = false;

    while i < bytes.len() {
        let ch = target_ir[i..].chars().next().unwrap_or(' ');
        if ch.is_ascii_whitespace() {
            i += ch.len_utf8();
            continue;
        }

        // Quoted string spans get 1.0 weight.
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
            for part in span.split_whitespace() {
                out.push((part.to_owned(), STRING_SPAN_WEIGHT));
            }
            expecting_value = false;
            continue;
        }

        // Handles (`@*`, `$*`) always get 3.0 decision weight.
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

        // Identifiers (root verb, action/kind/guide name, slot keys, enum/bool values).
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
            let is_root = out.is_empty() && matches!(tok, "act" | "query" | "guide" | "chat");
            let weight = if is_root {
                if tok == "guide" {
                    expecting_op = true;
                }
                DECISION_WEIGHT
            } else if expecting_op {
                expecting_op = false;
                DECISION_WEIGHT
            } else if expecting_value {
                expecting_value = false;
                DECISION_WEIGHT
            } else {
                STRING_SPAN_WEIGHT
            };
            out.push((tok.to_owned(), weight));
            continue;
        }

        // Punctuation / structural delimiters.
        match ch {
            '[' | ';' => {
                expecting_op = !expecting_value;
            }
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
        let prompt = "<|im_start|>system\nhi<|im_end|>\n<|im_start|>user\nlog coffee<|im_end|>\n<|im_start|>assistant\n";
        let target = r#"act [touch.log(kind=in_person, people=[@e1, @e2], note="great coffee")]"#;
        let rendered = render_weighted_tokens(prompt, target).expect("valid tokenizer");
        assert_eq!(rendered.input_ids.last(), Some(&248046));
        assert_eq!(rendered.input_ids.len(), rendered.weights.len());

        let prompt_len = tokenizer().unwrap().encode(prompt).unwrap().0.len();
        assert!(rendered.weights[..prompt_len].iter().all(|&w| w == 0.0));

        let target_pairs = tokenize_target_with_weights(target);
        assert_eq!(target_pairs[0], ("act".to_owned(), 3.0));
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
}
