//! JSON lines protocol spoken by `assist-step` (v0).

use centraid_assist::model::{CancelFlag, GenerateOutput, GenerateRequest, LoraMode};
use serde::{Deserialize, Serialize};

/// One v0 generation request over stdin.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    #[serde(default)]
    pub static_prefix: String,
    #[serde(default)]
    pub image_png: Option<String>,
    #[serde(default)]
    pub return_ids: bool,
    pub dynamic_prompt: String,
    #[serde(default)]
    pub prompt_head: usize,
    #[serde(default)]
    pub count_only: bool,
    #[serde(default)]
    pub gbnf_grammar: Option<String>,
    #[serde(default = "default_lora_on")]
    pub lora_on: bool,
    #[serde(default = "default_max_tokens")]
    pub max_tokens: u32,
    #[serde(default)]
    pub stop: Vec<String>,
}

const fn default_lora_on() -> bool {
    true
}

const fn default_max_tokens() -> u32 {
    64
}

impl Request {
    pub fn to_generate_request(&self) -> Result<GenerateRequest, String> {
        use base64::Engine as _;
        let vision = self
            .image_png
            .as_ref()
            .map(|s| {
                if s.len() > 32 * 1024 * 1024 {
                    return Err("image exceeds request limit".to_owned());
                }
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(s)
                    .map_err(|e| e.to_string())?;
                Ok(centraid_assist::model::VisionInput {
                    bytes,
                    mime: "image/png".into(),
                })
            })
            .transpose()?;
        Ok(GenerateRequest {
            static_prefix: self.static_prefix.clone(),
            dynamic_prompt: self.dynamic_prompt.clone(),
            prompt_head: self.prompt_head,
            gbnf_grammar: self.gbnf_grammar.clone(),
            lora_mode: if self.lora_on {
                LoraMode::On
            } else {
                LoraMode::Off
            },
            kv_cartridge: None,
            vision,
            max_tokens: self.max_tokens,
            stop: self.stop.clone(),
            cancel: CancelFlag::new(),
        })
    }
}

/// Parses one JSON request line.
///
/// # Errors
/// Returns an error string when `line` is not a valid [`Request`].
pub fn parse_request(line: &str) -> Result<Request, String> {
    serde_json::from_str(line).map_err(|error| format!("not a step request: {error}"))
}

/// One generation reply over stdout.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Reply {
    pub text: String,
    pub decision_prob: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clarify_prob: Option<f32>,
    pub tokens_generated: u32,
    pub ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ttft_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt_tokens: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub generated_ids: Option<Vec<i32>>,
}

impl Reply {
    #[must_use]
    pub fn of(output: GenerateOutput, ms: u64) -> Self {
        Self {
            text: output.text,
            decision_prob: output.decision_prob,
            clarify_prob: output.clarify_prob,
            tokens_generated: output.tokens_generated,
            ms,
            ttft_ms: None,
            prompt_tokens: None,
            generated_ids: None,
        }
    }

    #[must_use]
    pub fn line(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|error| error_line(&error.to_string()))
    }
}

#[must_use]
pub fn error_line(message: &str) -> String {
    serde_json::json!({ "error": message }).to_string()
}

#[must_use]
pub fn ready_line(model: &str, threads: i32, context: u32) -> String {
    serde_json::json!({ "ready": true, "model": model, "threads": threads, "context": context })
        .to_string()
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    #[test]
    fn request_defaults_and_reply_round_trip() {
        let req = parse_request(r#"{"dynamic_prompt": "hello"}"#).unwrap();
        assert!(req.lora_on);
        assert_eq!(req.max_tokens, 64);
        let gen_req = req.to_generate_request().unwrap();
        assert_eq!(gen_req.lora_mode, LoraMode::On);

        let reply = Reply::of(
            GenerateOutput {
                text: "chat".to_owned(),
                decision_prob: Some(0.95),
                clarify_prob: Some(0.02),
                tokens_generated: 1,
            },
            12,
        );
        let parsed: Value = serde_json::from_str(&reply.line()).unwrap();
        assert_eq!(parsed["text"], json!("chat"));
        assert_eq!(parsed["tokens_generated"], json!(1));
        assert_eq!(parsed["ms"], json!(12));
    }

    #[test]
    fn invalid_request_is_an_error() {
        assert!(parse_request("not json").is_err());
        assert!(parse_request("{}").is_err());
    }
}
