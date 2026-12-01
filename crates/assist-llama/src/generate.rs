//! THE GENERATION LOOP, WITHOUT AN ENGINE IN IT.
//!
//! Everything [`centraid_assist::model::Model`] promises that is not llama.cpp's to keep is kept
//! here, over a [`Backend`] a test can fake:
//!
//! * [`CancelFlag`](centraid_assist::model::CancelFlag) is polled before every prefill chunk,
//!   before and after vision encoding, and before every decode token, returning
//!   [`ModelError::Cancelled`];
//! * static-prefix KV-Cartridge restore skips prefilling `static_prefix` on a cache hit (`0`
//!   static-prefix tokens evaluated) and snapshots on a cache miss;
//! * stop strings end the text and are not in it, even when split across tokens;
//! * token bytes are streamed only as whole UTF-8 characters;
//! * a prompt that fills the context window returns [`ModelError::TooLong`] before any prefill;
//! * the first token's probability is captured into [`GenerateOutput::decision_prob`] for
//!   conditional `beam=2` fallback.

use centraid_assist::model::{
    GenerateOutput, GenerateRequest, KvCartridgeKey, ModelError, VisionInput,
};

/// Media marker recognized by the multimodal vision projector (`mtmd`).
pub const MEDIA_MARKER: &str = "<__media__>";

/// Engine operations required by [`run`], one generation at a time.
pub trait Backend {
    type Token: Copy;

    /// Tokenizes `text` with special tokens parsed.
    ///
    /// # Errors
    /// Returns [`ModelError`] if tokenization fails.
    fn tokenize(&self, text: &str) -> Result<Vec<Self::Token>, ModelError>;

    /// Context window capacity in tokens (prompt + output).
    fn context_size(&self) -> u32;

    /// Maximum tokens evaluated per prefill call (cancel is polled between chunks).
    fn chunk(&self) -> usize;

    /// Attempts to restore a disk-backed KV-Cartridge snapshot for `key`.
    /// Returns `Ok(true)` on hit (advancing context position past `prefix_tokens`), `Ok(false)` on miss.
    ///
    /// # Errors
    /// Returns [`ModelError`] on unrecoverable engine failure.
    fn restore_prefix(
        &mut self,
        _key: &KvCartridgeKey,
        _prefix_tokens: &[Self::Token],
    ) -> Result<bool, ModelError> {
        Ok(false)
    }

    /// Saves the evaluated static prefix state to the KV-Cartridge store for `key`.
    ///
    /// # Errors
    /// Returns [`ModelError`] on unrecoverable engine failure.
    fn save_prefix(
        &mut self,
        _key: &KvCartridgeKey,
        _prefix_tokens: &[Self::Token],
    ) -> Result<(), ModelError> {
        Ok(())
    }

    /// Preprocesses `vision` and returns the number of context tokens it occupies.
    ///
    /// # Errors
    /// Returns [`ModelError::VisionAbsent`] when no projector is loaded.
    fn image_tokens(&mut self, _vision: &VisionInput) -> Result<u32, ModelError> {
        Err(ModelError::VisionAbsent)
    }

    /// Encodes and prefills `vision` into the current context position.
    ///
    /// # Errors
    /// Returns [`ModelError::VisionAbsent`] when no projector is loaded.
    fn prefill_image(&mut self, _vision: &VisionInput) -> Result<(), ModelError> {
        Err(ModelError::VisionAbsent)
    }

    /// Evaluates one chunk of prompt tokens. `last` requests logits on the final token.
    ///
    /// # Errors
    /// Returns [`ModelError`] if decoding the batch fails.
    fn prefill(&mut self, tokens: &[Self::Token], last: bool) -> Result<(), ModelError>;

    /// Samples the next token (with grammar applied) and optionally its softmax probability.
    ///
    /// # Errors
    /// Returns [`ModelError`] if sampling fails or the grammar allows no token.
    fn sample(&mut self) -> Result<(Self::Token, Option<f32>), ModelError>;

    /// Advances the context by one generated token.
    ///
    /// # Errors
    /// Returns [`ModelError`] if decoding the token fails.
    fn advance(&mut self, token: Self::Token) -> Result<(), ModelError>;

    /// Returns `true` for end-of-generation / end-of-turn tokens.
    fn is_end(&self, token: Self::Token) -> bool;

    /// Appends `token`'s UTF-8 piece bytes into `into`.
    fn piece(&self, token: Self::Token, into: &mut Vec<u8>);
}

fn take_whole_chars(bytes: &mut Vec<u8>) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => {
            let text = text.to_owned();
            bytes.clear();
            text
        }
        Err(error) => {
            let valid = error.valid_up_to();
            let mut out = String::from_utf8_lossy(&bytes[..valid]).into_owned();
            match error.error_len() {
                None => {
                    bytes.drain(..valid);
                }
                Some(bad) => {
                    out.push(char::REPLACEMENT_CHARACTER);
                    bytes.drain(..valid + bad);
                    out.push_str(&take_whole_chars(bytes));
                }
            }
            out
        }
    }
}

fn find_stop(text: &str, from: usize, stop: &[String]) -> Option<usize> {
    let mut from = from.min(text.len());
    while !text.is_char_boundary(from) {
        from -= 1;
    }
    stop.iter()
        .filter(|s| !s.is_empty())
        .filter_map(|s| text[from..].find(s.as_str()).map(|at| from + at))
        .min()
}

fn held_back(text: &str, stop: &[String]) -> usize {
    stop.iter()
        .filter(|s| !s.is_empty())
        .map(|s| {
            (1..s.len())
                .rev()
                .filter(|n| s.is_char_boundary(*n))
                .find(|n| text.ends_with(&s[..*n]))
                .unwrap_or(0)
        })
        .max()
        .unwrap_or(0)
}

fn longest(stop: &[String]) -> usize {
    stop.iter().map(String::len).max().unwrap_or(0)
}

enum Segment<T> {
    Text(Vec<T>),
    Image,
}

/// Runs one bounded generation over `backend`.
///
/// # Errors
/// Returns [`ModelError::Cancelled`] on cancellation, [`ModelError::TooLong`] on context overflow,
/// [`ModelError::VisionAbsent`] when vision is requested without a projector, or
/// [`ModelError::Engine`] on engine failure.
pub fn run<B: Backend>(
    backend: &mut B,
    request: &GenerateRequest,
    on_token: &mut dyn FnMut(&str),
) -> Result<GenerateOutput, ModelError> {
    run_observed(backend, request, on_token, &mut |_| {})
}

pub(crate) fn run_observed<B: Backend>(
    backend: &mut B,
    request: &GenerateRequest,
    on_token: &mut dyn FnMut(&str),
    observe: &mut dyn FnMut(B::Token),
) -> Result<GenerateOutput, ModelError> {
    if request.cancel.is_cancelled() {
        return Err(ModelError::Cancelled);
    }

    let prefix_tokens = if request.static_prefix.is_empty() {
        Vec::new()
    } else {
        backend.tokenize(&request.static_prefix)?
    };

    let mut segments: Vec<Segment<B::Token>> = Vec::new();
    let mut counted = prefix_tokens.len() as u64;

    if let Some(vision) = &request.vision {
        if request.dynamic_prompt.contains(MEDIA_MARKER) {
            let parts: Vec<&str> = request.dynamic_prompt.splitn(2, MEDIA_MARKER).collect();
            if !parts[0].is_empty() {
                let tokens = backend.tokenize(parts[0])?;
                counted += tokens.len() as u64;
                segments.push(Segment::Text(tokens));
            }
            counted += u64::from(backend.image_tokens(vision)?);
            segments.push(Segment::Image);
            if parts.len() > 1 && !parts[1].is_empty() {
                let tokens = backend.tokenize(parts[1])?;
                counted += tokens.len() as u64;
                segments.push(Segment::Text(tokens));
            }
        } else {
            counted += u64::from(backend.image_tokens(vision)?);
            segments.push(Segment::Image);
            if !request.dynamic_prompt.is_empty() {
                let tokens = backend.tokenize(&request.dynamic_prompt)?;
                counted += tokens.len() as u64;
                segments.push(Segment::Text(tokens));
            }
        }
    } else if !request.dynamic_prompt.is_empty() {
        let tokens = backend.tokenize(&request.dynamic_prompt)?;
        counted += tokens.len() as u64;
        segments.push(Segment::Text(tokens));
    }

    let held = backend.context_size();
    let prompt_tokens = u32::try_from(counted).unwrap_or(u32::MAX);
    if prompt_tokens >= held {
        return Err(ModelError::TooLong);
    }
    if prefix_tokens.is_empty() && segments.is_empty() {
        return Err(ModelError::Engine("prompt has no tokens".to_owned()));
    }

    let chunk = backend.chunk().max(1);
    let dynamic_has_text = segments
        .iter()
        .any(|seg| matches!(seg, Segment::Text(tokens) if !tokens.is_empty()));

    if !prefix_tokens.is_empty() {
        let restored = match &request.kv_cartridge {
            Some(key) => backend.restore_prefix(key, &prefix_tokens)?,
            None => false,
        };
        if !restored {
            let mut chunks = prefix_tokens.chunks(chunk).peekable();
            while let Some(slice) = chunks.next() {
                if request.cancel.is_cancelled() {
                    return Err(ModelError::Cancelled);
                }
                let is_last = !dynamic_has_text && chunks.peek().is_none();
                backend.prefill(slice, is_last)?;
            }
            if let Some(key) = &request.kv_cartridge {
                let _ = backend.save_prefix(key, &prefix_tokens);
            }
        }
    }

    let last_text_idx = segments
        .iter()
        .rposition(|seg| matches!(seg, Segment::Text(tokens) if !tokens.is_empty()));

    for (idx, segment) in segments.iter().enumerate() {
        match segment {
            Segment::Text(tokens) => {
                let mut chunks = tokens.chunks(chunk).peekable();
                while let Some(slice) = chunks.next() {
                    if request.cancel.is_cancelled() {
                        return Err(ModelError::Cancelled);
                    }
                    let is_last = Some(idx) == last_text_idx && chunks.peek().is_none();
                    backend.prefill(slice, is_last)?;
                }
            }
            Segment::Image => {
                if request.cancel.is_cancelled() {
                    return Err(ModelError::Cancelled);
                }
                if let Some(vision) = &request.vision {
                    backend.prefill_image(vision)?;
                }
                if request.cancel.is_cancelled() {
                    return Err(ModelError::Cancelled);
                }
            }
        }
    }

    let max_tokens = request.max_tokens.min(held - prompt_tokens);
    let mut text = String::new();
    let mut streamed = 0usize;
    let mut pending = Vec::new();
    let mut generated = 0u32;
    let mut decision_prob: Option<f32> = None;

    loop {
        if request.cancel.is_cancelled() {
            return Err(ModelError::Cancelled);
        }
        if generated >= max_tokens {
            break;
        }
        let (token, prob) = backend.sample()?;
        observe(token);
        if generated == 0 {
            decision_prob = prob;
        }
        if backend.is_end(token) {
            break;
        }
        generated += 1;
        backend.piece(token, &mut pending);
        let from = text.len();
        text.push_str(&take_whole_chars(&mut pending));
        if let Some(at) = find_stop(
            &text,
            from.saturating_sub(longest(&request.stop)),
            &request.stop,
        ) {
            text.truncate(at);
            if streamed < text.len() {
                on_token(&text[streamed..]);
            }
            return Ok(GenerateOutput {
                text,
                decision_prob,
                tokens_generated: generated,
            });
        }
        let safe = text.len() - held_back(&text, &request.stop);
        if safe > streamed {
            on_token(&text[streamed..safe]);
            streamed = safe;
        }
        if generated < max_tokens {
            backend.advance(token)?;
        }
    }

    if streamed < text.len() {
        on_token(&text[streamed..]);
    }
    Ok(GenerateOutput {
        text,
        decision_prob,
        tokens_generated: generated,
    })
}

#[cfg(test)]
mod tests {
    use centraid_assist::model::{CancelFlag, LoraMode};

    use super::*;

    const END: u16 = 0xFFFF;

    struct Fake {
        script: Vec<u16>,
        at: usize,
        context: u32,
        chunk: usize,
        prefilled: Vec<usize>,
        decoded: usize,
        cartridge_hit: bool,
        cartridge_saved: bool,
        first_prob: Option<f32>,
        cancel_after_prefill_chunks: Option<(usize, CancelFlag)>,
        cancel_after_samples: Option<(usize, CancelFlag)>,
        cancel_in_encode: Option<CancelFlag>,
        image_cost: u32,
        order: Vec<String>,
    }

    impl Fake {
        fn saying(text: &str) -> Self {
            let mut script: Vec<u16> = text.bytes().map(u16::from).collect();
            script.push(END);
            Self {
                script,
                at: 0,
                context: 2048,
                chunk: 4,
                prefilled: Vec::new(),
                decoded: 0,
                cartridge_hit: false,
                cartridge_saved: false,
                first_prob: Some(0.92),
                cancel_after_prefill_chunks: None,
                cancel_after_samples: None,
                cancel_in_encode: None,
                image_cost: 50,
                order: Vec::new(),
            }
        }
    }

    impl Backend for Fake {
        type Token = u16;

        fn tokenize(&self, text: &str) -> Result<Vec<u16>, ModelError> {
            Ok(text.bytes().map(u16::from).collect())
        }

        fn context_size(&self) -> u32 {
            self.context
        }

        fn chunk(&self) -> usize {
            self.chunk
        }

        fn restore_prefix(
            &mut self,
            _key: &KvCartridgeKey,
            _prefix_tokens: &[u16],
        ) -> Result<bool, ModelError> {
            Ok(self.cartridge_hit)
        }

        fn save_prefix(
            &mut self,
            _key: &KvCartridgeKey,
            _prefix_tokens: &[u16],
        ) -> Result<(), ModelError> {
            self.cartridge_saved = true;
            Ok(())
        }

        fn image_tokens(&mut self, _: &VisionInput) -> Result<u32, ModelError> {
            Ok(self.image_cost)
        }

        fn prefill_image(&mut self, _: &VisionInput) -> Result<(), ModelError> {
            self.order.push("image".to_owned());
            if let Some(cancel) = &self.cancel_in_encode {
                cancel.cancel();
            }
            Ok(())
        }

        fn prefill(&mut self, tokens: &[u16], _last: bool) -> Result<(), ModelError> {
            self.order.push(format!("text:{}", tokens.len()));
            self.prefilled.push(tokens.len());
            if let Some((n, cancel)) = &self.cancel_after_prefill_chunks
                && self.prefilled.len() == *n
            {
                cancel.cancel();
            }
            Ok(())
        }

        fn sample(&mut self) -> Result<(u16, Option<f32>), ModelError> {
            let token = self.script.get(self.at).copied().unwrap_or(END);
            let prob = if self.at == 0 { self.first_prob } else { None };
            self.at += 1;
            if let Some((n, cancel)) = &self.cancel_after_samples
                && self.at == *n
            {
                cancel.cancel();
            }
            Ok((token, prob))
        }

        fn advance(&mut self, _: u16) -> Result<(), ModelError> {
            self.decoded += 1;
            Ok(())
        }

        fn is_end(&self, token: u16) -> bool {
            token == END
        }

        fn piece(&self, token: u16, into: &mut Vec<u8>) {
            into.push(u8::try_from(token).unwrap());
        }
    }

    fn base_request(dynamic: &str) -> GenerateRequest {
        GenerateRequest {
            static_prefix: String::new(),
            dynamic_prompt: dynamic.to_owned(),
            gbnf_grammar: None,
            lora_mode: LoraMode::On,
            kv_cartridge: None,
            vision: None,
            max_tokens: 64,
            stop: Vec::new(),
            cancel: CancelFlag::new(),
        }
    }

    fn sample_key() -> KvCartridgeKey {
        KvCartridgeKey {
            base_sha256: "a".repeat(64),
            adapter_sha256: Some("b".repeat(64)),
            protocol_hash: "proto-v0".to_owned(),
            prefix_hash: "pref-v0".to_owned(),
        }
    }

    #[test]
    fn kv_cartridge_hit_skips_static_prefix_prefill() {
        let mut fake = Fake::saying("act [task.add(title=\"x\")]");
        fake.cartridge_hit = true;
        let mut req = base_request("dyn");
        req.static_prefix = "static_prefix_tokens".to_owned();
        req.kv_cartridge = Some(sample_key());
        let out = run(&mut fake, &req, &mut |_| {}).expect("generates");
        assert_eq!(out.text, "act [task.add(title=\"x\")]");
        assert_eq!(out.decision_prob, Some(0.92));
        assert_eq!(fake.prefilled, vec![3], "only dynamic prompt prefilled");
        assert!(!fake.cartridge_saved);
    }

    #[test]
    fn kv_cartridge_miss_prefills_and_saves_static_prefix() {
        let mut fake = Fake::saying("chat");
        fake.cartridge_hit = false;
        let mut req = base_request("dyn");
        req.static_prefix = "123456".to_owned();
        req.kv_cartridge = Some(sample_key());
        let out = run(&mut fake, &req, &mut |_| {}).expect("generates");
        assert_eq!(out.text, "chat");
        assert_eq!(fake.prefilled, vec![4, 2, 3]);
        assert!(fake.cartridge_saved);
    }

    #[test]
    fn cancel_during_prefill_vision_or_decode_returns_cancelled() {
        let mut fake = Fake::saying("hello");
        let req = base_request("0123456789");
        fake.cancel_after_prefill_chunks = Some((1, req.cancel.clone()));
        assert!(matches!(
            run(&mut fake, &req, &mut |_| {}),
            Err(ModelError::Cancelled)
        ));
        assert_eq!(fake.prefilled, vec![4]);

        let mut fake_vis = Fake::saying("ok");
        let mut req_vis = base_request(&format!("abcd{MEDIA_MARKER}efgh"));
        req_vis.vision = Some(VisionInput {
            bytes: vec![1, 2, 3],
            mime: "image/png".to_owned(),
        });
        fake_vis.cancel_in_encode = Some(req_vis.cancel.clone());
        assert!(matches!(
            run(&mut fake_vis, &req_vis, &mut |_| {}),
            Err(ModelError::Cancelled)
        ));
        assert_eq!(fake_vis.order, vec!["text:4", "image"]);

        let mut fake_dec = Fake::saying("hello world");
        let req_dec = base_request("p");
        fake_dec.cancel_after_samples = Some((3, req_dec.cancel.clone()));
        assert!(matches!(
            run(&mut fake_dec, &req_dec, &mut |_| {}),
            Err(ModelError::Cancelled)
        ));
    }

    #[test]
    fn stop_string_and_utf8_streaming_hold_back_cleanly() {
        let mut fake = Fake::saying("caf\u{e9}<|im_end|>rest");
        let mut req = base_request("p");
        req.stop = vec!["<|im_end|>".to_owned()];
        let mut streamed = String::new();
        let out = run(&mut fake, &req, &mut |piece| streamed.push_str(piece)).expect("ok");
        assert_eq!(out.text, "caf\u{e9}");
        assert_eq!(streamed, "caf\u{e9}");
    }

    #[test]
    fn context_overflow_returns_too_long() {
        let mut fake = Fake::saying("x");
        fake.context = 4;
        let req = base_request("abcd");
        assert!(matches!(
            run(&mut fake, &req, &mut |_| {}),
            Err(ModelError::TooLong)
        ));
    }
}
