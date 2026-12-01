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

/// Deterministic offline tokenizer & per-token decision weighter compatible with `adapter_train`.
///
/// - Prompt tokens receive `0.0`.
/// - Target decision tokens (root verb, action/kind/guide name, handles `@*`/`$*`, enum values,
///   routes `@screen.*`) receive `3.0`.
/// - Quoted string spans, punctuation/delimiters, and `<|im_end|>` receive `1.0`.
#[must_use]
pub fn render_weighted_tokens(prompt: &str, target_ir: &str) -> RenderedTokens {
    let mut input_ids = Vec::new();
    let mut weights = Vec::new();

    for tok in tokenize_stream(prompt) {
        input_ids.push(hash_token_id(&tok));
        weights.push(PROMPT_WEIGHT);
    }

    for (tok, weight) in tokenize_target_with_weights(target_ir) {
        input_ids.push(hash_token_id(&tok));
        weights.push(weight);
    }

    let eos = "<|im_end|>";
    input_ids.push(hash_token_id(eos));
    weights.push(STRING_SPAN_WEIGHT);

    let text = format!("{prompt}{target_ir}{eos}");
    RenderedTokens {
        text,
        input_ids,
        weights,
    }
}

fn hash_token_id(token: &str) -> u32 {
    let digest = blake3::hash(token.as_bytes());
    let bytes = digest.as_bytes();
    let raw = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    // Keep IDs in a realistic positive vocab range [16, 151_936).
    16 + (raw % 151_900)
}

fn tokenize_stream(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if text[i..].starts_with("<|im_start|>") {
            out.push("<|im_start|>".to_owned());
            i += "<|im_start|>".len();
            continue;
        }
        if text[i..].starts_with("<|im_end|>") {
            out.push("<|im_end|>".to_owned());
            i += "<|im_end|>".len();
            continue;
        }
        let ch = text[i..].chars().next().unwrap_or(' ');
        if ch.is_ascii_whitespace() {
            i += ch.len_utf8();
            continue;
        }
        if ch == '@' || ch == '$' {
            let start = i;
            i += ch.len_utf8();
            while i < bytes.len() {
                let c = text[i..].chars().next().unwrap_or(' ');
                if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '?') {
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
            out.push(text[start..i].to_owned());
            continue;
        }
        if ch.is_ascii_alphanumeric() || ch == '_' {
            let start = i;
            while i < bytes.len() {
                let c = text[i..].chars().next().unwrap_or(' ');
                if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-') {
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
            out.push(text[start..i].to_owned());
            continue;
        }
        out.push(ch.to_string());
        i += ch.len_utf8();
    }
    out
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
        let rendered = render_weighted_tokens(prompt, target);
        assert_eq!(rendered.input_ids.len(), rendered.weights.len());

        let prompt_len = tokenize_stream(prompt).len();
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
