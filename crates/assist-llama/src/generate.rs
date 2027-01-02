//! THE GENERATION LOOP, WITHOUT AN ENGINE IN IT.
//!
//! Everything [`centraid_assist::model::Model`] promises that is not llama.cpp's to keep is kept
//! here, over a [`Backend`] a test can fake:
//!
//! * [`CancelFlag`](centraid_assist::model::CancelFlag) is polled before every prefill chunk,
//!   before and after vision encoding, and before every sampled token, returning
//!   [`ModelError::Cancelled`];
//! * static-prefix snapshot restore skips prefilling `static_prefix` on a cache hit (`0`
//!   static-prefix tokens evaluated) and snapshots on a cache miss;
//! * stop strings end the text and are not in it, even when split across tokens;
//! * token bytes are streamed only as whole UTF-8 characters;
//! * a prompt that fills the context window returns [`ModelError::TooLong`] before any prefill;
//! * low-margin mid-stream decision tokens (`prob < 0.85` at any `step >= 0`) are checkpointed
//!   so `alternate()` can restore the sequence state and branch with zero second prompt prefill.

use centraid_assist::model::{
    GenerateOutput, GenerateRequest, KvCartridgeKey, LoraMode, ModelError, VisionInput,
};

use crate::cache::{DECISION_PROB_THRESHOLD, prefix_hash};

/// Media marker recognized by the multimodal vision projector (`mtmd`).
pub const MEDIA_MARKER: &str = "<__media__>";

/// Result of sampling one token, with optional top-1 probability and runner-up candidate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SampleResult<T> {
    pub token: T,
    pub prob: Option<f32>,
    pub clarify_prob: Option<f32>,
    pub runner_up: Option<(T, f32)>,
}

/// Engine operations required by [`run`], one generation at a time.
pub trait Backend {
    type Token: Copy + PartialEq;

    /// Tokenizes `text` with special tokens parsed.
    ///
    /// # Errors
    /// Returns [`ModelError`] if tokenization fails.
    fn tokenize(&self, text: &str) -> Result<Vec<Self::Token>, ModelError>;

    /// Tokenizes a static prefix with an optional cache keyed by `prefix_hash`.
    ///
    /// # Errors
    /// Returns [`ModelError`] if tokenization fails.
    fn tokenize_prefix(
        &mut self,
        _prefix_hash: [u8; 32],
        text: &str,
    ) -> Result<Vec<Self::Token>, ModelError> {
        self.tokenize(text)
    }

    /// Context window capacity in tokens (prompt + output).
    fn context_size(&self) -> u32;

    /// Maximum tokens evaluated per prefill call (cancel is polled between chunks).
    fn chunk(&self) -> usize;

    /// Attempts to restore a static-prefix snapshot (in-RAM first, then disk KV-Cartridge on cold load).
    /// Returns the number of leading tokens restored, including a partial warm-up.
    ///
    /// # Errors
    /// Returns [`ModelError`] on unrecoverable engine failure.
    fn restore_prefix(
        &mut self,
        _mode: LoraMode,
        _prefix_hash: [u8; 32],
        _key: Option<&KvCartridgeKey>,
        _prefix_tokens: &[Self::Token],
    ) -> Result<usize, ModelError> {
        Ok(0)
    }

    /// Saves the evaluated static prefix state to the in-RAM prefix cache (and disk KV-Cartridge if configured).
    ///
    /// # Errors
    /// Returns [`ModelError`] on unrecoverable engine failure.
    fn save_prefix(
        &mut self,
        _mode: LoraMode,
        _prefix_hash: [u8; 32],
        _key: Option<&KvCartridgeKey>,
        _prefix_tokens: &[Self::Token],
    ) -> Result<(), ModelError> {
        Ok(())
    }

    /// Whether this request's prefix may be pinned together with the dynamic prompt's head.
    fn keeps_head(&self) -> bool {
        false
    }

    /// Makes room for a request that may occupy `cells` of the context, releasing a pin that
    /// cannot serve it or stay beside it. Called before anything is restored; `head` is empty for
    /// a request without one. Returns whether the static prefix and `head` were restored.
    fn claim_pin(
        &mut self,
        _mode: LoraMode,
        _prefix_hash: Option<[u8; 32]>,
        _head: &[Self::Token],
        _cells: u32,
    ) -> bool {
        false
    }

    /// Pins the static prefix and `head`, just evaluated. Failing to leaves nothing pinned.
    fn pin_head(&mut self, _mode: LoraMode, _prefix_hash: [u8; 32], _head: &[Self::Token]) {}

    /// Captures a sequence-state checkpoint immediately before a low-margin decision token so
    /// `alternate()` can restore it and branch `second_token` without re-prefilling the prompt.
    ///
    /// # Errors
    /// Returns [`ModelError`] if snapshotting the sequence state fails.
    #[allow(clippy::too_many_arguments)]
    fn checkpoint_decision(
        &mut self,
        _step: u32,
        _prompt_tokens: u32,
        _prefix_tokens: &[Self::Token],
        _prefix_text: &str,
        _second_token: Self::Token,
        _second_prob: f32,
        _decision_prob: f32,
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

    /// Samples the next token (with grammar applied), and optional probability/runner-up when `need_probs`.
    ///
    /// # Errors
    /// Returns [`ModelError`] if sampling fails or the grammar allows no token.
    fn sample(&mut self, need_probs: bool) -> Result<SampleResult<Self::Token>, ModelError>;

    /// Tokens the grammar leaves no choice about after the last sampled one. The grammar has
    /// accepted them; they are not yet in the context.
    ///
    /// # Errors
    /// Returns [`ModelError`] if working them out fails.
    fn forced_after(&mut self) -> Result<Vec<Self::Token>, ModelError> {
        Ok(Vec::new())
    }

    /// Advances the context by generated tokens in one batch, keeping the logits of the last.
    ///
    /// # Errors
    /// Returns [`ModelError`] if decoding the tokens fails.
    fn advance(&mut self, tokens: &[Self::Token]) -> Result<(), ModelError>;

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

fn is_decision_kwarg(before: &str) -> bool {
    const KWARGS: &[&str] = &[
        "kind=",
        "rule=",
        "metric=",
        "type=",
        "currency=",
        "flow=",
        "status=",
    ];
    KWARGS.iter().any(|kw| {
        before.strip_suffix(kw).is_some_and(|prefix| {
            prefix
                .chars()
                .last()
                .is_none_or(|c| matches!(c, '(' | ',' | ' ' | '\t' | '\n'))
        })
    })
}

fn in_quoted_string(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut in_double = false;
    let mut in_free_single = false;
    let mut escaped = false;

    while i < bytes.len() {
        let ch = text[i..].chars().next().unwrap_or(' ');
        if in_double {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_double = false;
            }
            i += ch.len_utf8();
            continue;
        }
        if in_free_single {
            if ch == '\'' {
                if text[i + 1..].starts_with('\'') {
                    i += 2;
                    continue;
                }
                in_free_single = false;
            }
            i += ch.len_utf8();
            continue;
        }
        if ch == '"' {
            let before = text[..i].trim_end();
            if before.ends_with("OPEN(") {
                let mut j = i + 1;
                let mut esc = false;
                let mut closed = false;
                while j < bytes.len() {
                    let b = bytes[j];
                    j += 1;
                    if esc {
                        esc = false;
                    } else if b == b'\\' {
                        esc = true;
                    } else if b == b'"' {
                        closed = true;
                        break;
                    }
                }
                if !closed {
                    return false;
                }
                i = j;
                continue;
            }
            in_double = true;
        } else if ch == '\'' {
            let before = text[..i].trim_end();
            let is_decision_single = before.ends_with("during(")
                || before.ends_with("at(")
                || before.ends_with("date(")
                || before.ends_with("days(")
                || before.ends_with("weekday(")
                || before.ends_with("free_at(")
                || before.ends_with("clashes_at(")
                || before.ends_with("interval")
                || before.ends_with(" =")
                || before.ends_with(" !=")
                || is_decision_kwarg(before);
            if !is_decision_single {
                in_free_single = true;
            } else {
                // Skip through the closed single-quoted token so its closing quote doesn't invert state.
                let mut j = i + 1;
                while j < bytes.len() {
                    if bytes[j] == b'\'' {
                        j += 1;
                        if j < bytes.len() && bytes[j] == b'\'' {
                            j += 1;
                        } else {
                            break;
                        }
                    } else {
                        j += 1;
                    }
                }
                if j >= bytes.len() && !text[i + 1..].contains('\'') {
                    return false;
                }
                i = j;
                continue;
            }
        }
        i += ch.len_utf8();
    }
    in_double || in_free_single
}

struct Reply<'a> {
    stop: &'a [String],
    on_token: &'a mut dyn FnMut(&str),
    text: String,
    streamed: usize,
    pending: Vec<u8>,
    generated: u32,
}

impl<'a> Reply<'a> {
    fn new(
        stop: &'a [String],
        on_token: &'a mut dyn FnMut(&str),
        prefix: &str,
        generated: u32,
    ) -> Self {
        Self {
            stop,
            on_token,
            text: prefix.to_owned(),
            streamed: prefix.len(),
            pending: Vec::new(),
            generated,
        }
    }

    /// Appends one token and returns whether a stop string ended the text.
    fn push<B: Backend>(&mut self, backend: &B, token: B::Token) -> bool {
        self.generated += 1;
        backend.piece(token, &mut self.pending);
        let from = self.text.len();
        self.text.push_str(&take_whole_chars(&mut self.pending));
        let from = from.saturating_sub(longest(self.stop));
        if let Some(at) = find_stop(&self.text, from, self.stop) {
            self.text.truncate(at);
            return true;
        }
        let safe = self.text.len() - held_back(&self.text, self.stop);
        if safe > self.streamed {
            (self.on_token)(&self.text[self.streamed..safe]);
            self.streamed = safe;
        }
        false
    }

    fn finish(self, decision_prob: Option<f32>, clarify_prob: Option<f32>) -> GenerateOutput {
        if self.streamed < self.text.len() {
            (self.on_token)(&self.text[self.streamed..]);
        }
        GenerateOutput {
            text: self.text,
            decision_prob,
            clarify_prob,
            tokens_generated: self.generated,
        }
    }
}

fn is_boilerplate_decision_piece(piece: &str) -> bool {
    let trimmed = piece.trim();
    if trimmed.is_empty() {
        return true;
    }
    if trimmed
        .chars()
        .all(|c| matches!(c, '(' | ')' | ',' | '=' | ';' | '[' | ']' | '{' | '}'))
    {
        return true;
    }
    matches!(
        trimmed,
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

/// The tokens of the request's repeated head, only when they are a strict prefix of the whole
/// dynamic prompt's, so the tokens evaluated never depend on the split.
fn repeated_head<B: Backend>(
    backend: &B,
    request: &GenerateRequest,
    tokens: &[B::Token],
) -> Result<Vec<B::Token>, ModelError> {
    let Some(text) = request
        .dynamic_prompt
        .get(..request.prompt_head)
        .filter(|text| !text.is_empty())
    else {
        return Ok(Vec::new());
    };
    let head = backend.tokenize(text)?;
    Ok(if head.len() < tokens.len() && tokens.starts_with(&head) {
        head
    } else {
        Vec::new()
    })
}

/// Takes a chosen token and whatever the grammar then forces, and advances the context past them
/// while there is room for more. Returns whether a stop string ended the text.
fn take<B: Backend>(
    backend: &mut B,
    reply: &mut Reply<'_>,
    token: B::Token,
    max_tokens: u32,
    constrained: bool,
    taken: &mut dyn FnMut(B::Token),
) -> Result<bool, ModelError> {
    taken(token);
    if reply.push(backend, token) {
        return Ok(true);
    }
    if reply.generated >= max_tokens {
        return Ok(false);
    }
    let mut batch = vec![token];
    if constrained {
        let room = (max_tokens - reply.generated) as usize;
        for forced in backend.forced_after()?.into_iter().take(room) {
            batch.push(forced);
            taken(forced);
            if reply.push(backend, forced) {
                return Ok(true);
            }
        }
    }
    if reply.generated < max_tokens {
        backend.advance(&batch)?;
    }
    Ok(false)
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

    let static_prefix_hash =
        (!request.static_prefix.is_empty()).then(|| prefix_hash(&request.static_prefix));
    let prefix_tokens = if let Some(hash) = static_prefix_hash {
        backend.tokenize_prefix(hash, &request.static_prefix)?
    } else {
        Vec::new()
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

    let head = match (&segments[..], &static_prefix_hash) {
        ([Segment::Text(tokens)], Some(_)) if request.vision.is_none() && backend.keeps_head() => {
            repeated_head(backend, request, tokens)?
        }
        _ => Vec::new(),
    };
    let cells = if request.vision.is_some() {
        u32::MAX
    } else {
        prompt_tokens.saturating_add(request.max_tokens)
    };
    if !head.is_empty()
        && let Some(Segment::Text(tokens)) = segments.first_mut()
    {
        tokens.drain(..head.len());
    }
    let restored_head = backend.claim_pin(request.lora_mode, static_prefix_hash, &head, cells);

    if !restored_head
        && !prefix_tokens.is_empty()
        && let Some(hash) = static_prefix_hash
    {
        let restored = backend.restore_prefix(
            request.lora_mode,
            hash,
            request.kv_cartridge.as_ref(),
            &prefix_tokens,
        )?;
        let remaining = prefix_tokens
            .get(restored..)
            .ok_or_else(|| ModelError::Engine("invalid restored prefix length".into()))?;
        if !remaining.is_empty() {
            let mut chunks = remaining.chunks(chunk).peekable();
            while let Some(slice) = chunks.next() {
                if request.cancel.is_cancelled() {
                    return Err(ModelError::Cancelled);
                }
                let is_last = !dynamic_has_text && chunks.peek().is_none();
                backend.prefill(slice, is_last)?;
            }
            let _ = backend.save_prefix(
                request.lora_mode,
                hash,
                request.kv_cartridge.as_ref(),
                &prefix_tokens,
            );
        }
        if !head.is_empty() {
            for slice in head.chunks(chunk) {
                if request.cancel.is_cancelled() {
                    return Err(ModelError::Cancelled);
                }
                backend.prefill(slice, false)?;
            }
            backend.pin_head(request.lora_mode, hash, &head);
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
    let constrained = request.gbnf_grammar.is_some();
    let mut reply = Reply::new(&request.stop, on_token, "", 0);
    let mut generated_tokens: Vec<B::Token> = Vec::new();
    let mut decision_prob: Option<f32> = None;
    let mut clarify_prob: Option<f32> = None;
    let mut lowest_low_margin: Option<f32> = None;

    loop {
        if request.cancel.is_cancelled() {
            return Err(ModelError::Cancelled);
        }
        if reply.generated >= max_tokens {
            break;
        }
        let need_probs = reply.generated == 0 || (constrained && !in_quoted_string(&reply.text));
        let sampled = backend.sample(need_probs)?;
        if reply.generated == 0 {
            clarify_prob = sampled.clarify_prob;
        }
        let skip_decision = if reply.generated > 0 && !backend.is_end(sampled.token) {
            let mut piece_bytes = Vec::new();
            backend.piece(sampled.token, &mut piece_bytes);
            let piece = std::str::from_utf8(&piece_bytes).unwrap_or("");
            in_quoted_string(&reply.text) || is_boilerplate_decision_piece(piece)
        } else {
            reply.generated > 0 && in_quoted_string(&reply.text)
        };
        if let Some(prob) = sampled.prob
            && !skip_decision
            && decision_prob.is_none_or(|prev| prob < prev)
        {
            decision_prob = Some(prob);
        }
        if let (Some(prob), Some((second_token, second_prob))) = (sampled.prob, sampled.runner_up)
            && prob < DECISION_PROB_THRESHOLD
            && !in_quoted_string(&reply.text)
            && lowest_low_margin.is_none_or(|prev| prob < prev)
        {
            lowest_low_margin = Some(prob);
            backend.checkpoint_decision(
                reply.generated,
                prompt_tokens,
                &generated_tokens,
                &reply.text,
                second_token,
                second_prob,
                prob,
            )?;
        }
        if backend.is_end(sampled.token) {
            observe(sampled.token);
            break;
        }
        let stopped = take(
            backend,
            &mut reply,
            sampled.token,
            max_tokens,
            constrained,
            &mut |token| {
                observe(token);
                generated_tokens.push(token);
            },
        )?;
        if stopped {
            break;
        }
    }

    Ok(reply.finish(decision_prob, clarify_prob))
}

/// Continues decoding from a restored mid-stream [`DecisionCheckpoint`](crate::DecisionCheckpoint)
/// by forcing `first_token` and decoding the remaining suffix with zero prompt prefill.
///
/// # Errors
/// Returns [`ModelError::Cancelled`] on cancellation or [`ModelError::Engine`] on decode failure.
#[allow(clippy::too_many_arguments)]
pub fn run_from_checkpoint<B: Backend>(
    backend: &mut B,
    request: &GenerateRequest,
    prefix_text: &str,
    first_token: B::Token,
    first_prob: f32,
    initial_generated: u32,
    prompt_tokens: u32,
    on_token: &mut dyn FnMut(&str),
) -> Result<GenerateOutput, ModelError> {
    if request.cancel.is_cancelled() {
        return Err(ModelError::Cancelled);
    }

    let held = backend.context_size();
    let max_tokens = request.max_tokens.min(held.saturating_sub(prompt_tokens));
    let constrained = request.gbnf_grammar.is_some();
    let mut reply = Reply::new(&request.stop, on_token, prefix_text, initial_generated);

    let mut first = Some(first_token);
    loop {
        if request.cancel.is_cancelled() {
            return Err(ModelError::Cancelled);
        }
        if reply.generated >= max_tokens {
            break;
        }
        let token = match first.take() {
            Some(tok) => tok,
            None => backend.sample(false)?.token,
        };
        if backend.is_end(token) {
            break;
        }
        if take(
            backend,
            &mut reply,
            token,
            max_tokens,
            constrained,
            &mut |_| {},
        )? {
            break;
        }
    }

    Ok(reply.finish(Some(first_prob), None))
}

#[cfg(test)]
mod tests {
    use centraid_assist::model::CancelFlag;

    use crate::cache::{
        DecisionCheckpoint, EngineCounters, ImageCache, Pin, PinClaim, PrefixCache, claim_pin,
        request_fingerprint,
    };

    use super::*;

    const END: u16 = 0xFFFF;

    struct Fake {
        script: Vec<u16>,
        at: usize,
        context: u32,
        chunk: usize,
        prefilled: Vec<usize>,
        batches: Vec<String>,
        forced: std::collections::VecDeque<&'static str>,
        forced_calls: usize,
        restored: usize,
        cartridge_saved: bool,
        first_prob: Option<f32>,
        cancel_after_prefill_chunks: Option<(usize, CancelFlag)>,
        cancel_after_samples: Option<(usize, CancelFlag)>,
        cancel_in_encode: Option<CancelFlag>,
        image_cost: u32,
        order: Vec<String>,
        need_probs_log: Vec<bool>,
        pin: Option<Pin<u16>>,
        snapshots: Vec<(LoraMode, [u8; 32])>,
        adapter: bool,
        offloaded: bool,
        merges_after_newline: bool,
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
                batches: Vec::new(),
                forced: std::collections::VecDeque::new(),
                forced_calls: 0,
                restored: 0,
                cartridge_saved: false,
                first_prob: Some(0.92),
                cancel_after_prefill_chunks: None,
                cancel_after_samples: None,
                cancel_in_encode: None,
                image_cost: 50,
                order: Vec::new(),
                need_probs_log: Vec::new(),
                pin: None,
                snapshots: Vec::new(),
                adapter: true,
                offloaded: false,
                merges_after_newline: false,
            }
        }
    }

    impl Fake {
        fn pins(&self, mode: LoraMode) -> bool {
            !self.adapter || mode == LoraMode::On
        }

        fn pin(&mut self, mode: LoraMode, hash: [u8; 32], head: &[u16], tokens: usize) {
            if self.pins(mode) {
                self.pin = Some(Pin {
                    mode,
                    hash,
                    head: head.to_vec(),
                    tokens: u32::try_from(tokens).unwrap(),
                });
            }
        }
    }

    impl Backend for Fake {
        type Token = u16;

        fn tokenize(&self, text: &str) -> Result<Vec<u16>, ModelError> {
            let mut tokens: Vec<u16> = Vec::new();
            for byte in text.bytes() {
                match tokens.last_mut() {
                    Some(last) if self.merges_after_newline && *last == u16::from(b'\n') => {
                        *last = 0x100 + u16::from(byte);
                    }
                    _ => tokens.push(u16::from(byte)),
                }
            }
            Ok(tokens)
        }

        fn context_size(&self) -> u32 {
            self.context
        }

        fn chunk(&self) -> usize {
            self.chunk
        }

        fn restore_prefix(
            &mut self,
            mode: LoraMode,
            hash: [u8; 32],
            _key: Option<&KvCartridgeKey>,
            prefix_tokens: &[u16],
        ) -> Result<usize, ModelError> {
            if !self.snapshots.contains(&(mode, hash)) {
                return Ok(self.restored);
            }
            self.pin(mode, hash, &[], prefix_tokens.len());
            Ok(prefix_tokens.len())
        }

        fn keeps_head(&self) -> bool {
            !self.offloaded
        }

        fn claim_pin(
            &mut self,
            mode: LoraMode,
            hash: Option<[u8; 32]>,
            head: &[u16],
            cells: u32,
        ) -> bool {
            let Some(pin) = &self.pin else {
                return false;
            };
            let pins = hash.is_some() && self.pins(mode);
            match claim_pin(self.context, cells, pins, mode, hash, head, pin) {
                PinClaim::Use => return !pin.head.is_empty(),
                PinClaim::Keep => {}
                PinClaim::Release => self.pin = None,
            }
            false
        }

        fn pin_head(&mut self, mode: LoraMode, hash: [u8; 32], head: &[u16]) {
            let statics = self.pin.as_ref().map_or(0, |pin| pin.tokens as usize);
            self.pin(mode, hash, head, statics + head.len());
        }

        fn save_prefix(
            &mut self,
            mode: LoraMode,
            hash: [u8; 32],
            _key: Option<&KvCartridgeKey>,
            prefix_tokens: &[u16],
        ) -> Result<(), ModelError> {
            self.cartridge_saved = true;
            self.snapshots.push((mode, hash));
            self.pin(mode, hash, &[], prefix_tokens.len());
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

        fn sample(&mut self, need_probs: bool) -> Result<SampleResult<u16>, ModelError> {
            self.need_probs_log.push(need_probs);
            let token = self.script.get(self.at).copied().unwrap_or(END);
            let prob = if self.at == 0 { self.first_prob } else { None };
            self.at += 1;
            if let Some((n, cancel)) = &self.cancel_after_samples
                && self.at == *n
            {
                cancel.cancel();
            }
            Ok(SampleResult {
                token,
                prob,
                clarify_prob: None,
                runner_up: None,
            })
        }

        fn forced_after(&mut self) -> Result<Vec<u16>, ModelError> {
            self.forced_calls += 1;
            let text = self.forced.pop_front().unwrap_or_default();
            Ok(text.bytes().map(u16::from).collect())
        }

        fn advance(&mut self, tokens: &[u16]) -> Result<(), ModelError> {
            let text = tokens.iter().map(|&t| char::from(t as u8)).collect();
            self.batches.push(text);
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
            prompt_head: 0,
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
    fn partial_warmup_prefills_only_the_suffix_and_saves_the_complete_prefix() {
        let mut fake = Fake::saying("ok");
        let mut req = base_request("dyn");
        req.static_prefix = "abcdefghijk".to_owned();
        fake.restored = 5;
        let out = run(&mut fake, &req, &mut |_| {}).unwrap();
        assert_eq!(out.text, "ok");
        assert_eq!(fake.prefilled, [4, 2, 3]);
        assert!(fake.cartridge_saved);
    }

    #[test]
    fn cancelled_resume_never_saves_a_partial_prefix() {
        let mut fake = Fake::saying("ok");
        let mut req = base_request("dyn");
        req.static_prefix = "abcdefghijk".to_owned();
        fake.restored = 5;
        fake.cancel_after_prefill_chunks = Some((1, req.cancel.clone()));
        assert!(matches!(
            run(&mut fake, &req, &mut |_| {}),
            Err(ModelError::Cancelled)
        ));
        assert_eq!(fake.prefilled, [4]);
        assert!(!fake.cartridge_saved);
    }

    #[test]
    fn kv_cartridge_hit_skips_static_prefix_prefill() {
        let mut fake = Fake::saying("act [task.add(title=\"x\")]");
        fake.restored = "static_prefix_tokens".len();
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

    struct WarmFake {
        prefix_cache: PrefixCache<String>,
        image_cache: ImageCache<u32>,
        stats: EngineCounters,
        checkpoint: Option<DecisionCheckpoint<i32, u16>>,
        active_fingerprint: [u8; 32],
        active_state_tag: String,
        position: i32,
        samples: Vec<SampleResult<u16>>,
        sample_at: usize,
        forced: std::collections::VecDeque<&'static str>,
        branch_suffix: Vec<u16>,
        in_branch: bool,
    }

    impl WarmFake {
        fn new() -> Self {
            Self {
                prefix_cache: PrefixCache::new(),
                image_cache: ImageCache::default(),
                stats: EngineCounters::new(),
                checkpoint: None,
                active_fingerprint: [0; 32],
                active_state_tag: String::new(),
                position: 0,
                samples: Vec::new(),
                sample_at: 0,
                forced: std::collections::VecDeque::new(),
                branch_suffix: Vec::new(),
                in_branch: false,
            }
        }

        fn load_script(&mut self, samples: Vec<SampleResult<u16>>, req: &GenerateRequest) {
            self.samples = samples;
            self.sample_at = 0;
            self.position = 0;
            self.in_branch = false;
            self.active_fingerprint = request_fingerprint(req);
            self.active_state_tag.clear();
        }
    }

    impl Backend for WarmFake {
        type Token = u16;

        fn tokenize(&self, text: &str) -> Result<Vec<u16>, ModelError> {
            Ok(text.bytes().map(u16::from).collect())
        }

        fn context_size(&self) -> u32 {
            2048
        }

        fn chunk(&self) -> usize {
            64
        }

        fn restore_prefix(
            &mut self,
            mode: LoraMode,
            hash: [u8; 32],
            _key: Option<&KvCartridgeKey>,
            prefix_tokens: &[u16],
        ) -> Result<usize, ModelError> {
            let count = u32::try_from(prefix_tokens.len()).unwrap_or(u32::MAX);
            if let Some(tag) = self.prefix_cache.get(mode, hash, count) {
                self.active_state_tag = tag.clone();
                self.position = i32::try_from(prefix_tokens.len()).unwrap_or(i32::MAX);
                self.stats.record_prefix_cache_hit();
                return Ok(prefix_tokens.len());
            }
            Ok(0)
        }

        fn save_prefix(
            &mut self,
            mode: LoraMode,
            hash: [u8; 32],
            _key: Option<&KvCartridgeKey>,
            prefix_tokens: &[u16],
        ) -> Result<(), ModelError> {
            let count = u32::try_from(prefix_tokens.len()).unwrap_or(u32::MAX);
            let tag = match mode {
                LoraMode::On => "snapshot:lora_on".to_owned(),
                LoraMode::Off => "snapshot:lora_off".to_owned(),
            };
            self.active_state_tag = tag.clone();
            self.prefix_cache.insert(mode, hash, count, tag);
            Ok(())
        }

        fn checkpoint_decision(
            &mut self,
            step: u32,
            prompt_tokens: u32,
            prefix_tokens: &[u16],
            prefix_text: &str,
            second_token: u16,
            second_prob: f32,
            decision_prob: f32,
        ) -> Result<(), ModelError> {
            self.checkpoint = Some(DecisionCheckpoint {
                request_fingerprint: self.active_fingerprint,
                step,
                position: self.position,
                prompt_tokens,
                prefix_tokens: prefix_tokens.to_vec(),
                prefix_text: prefix_text.to_owned(),
                second_token,
                second_prob,
                decision_prob,
                state: self.position,
            });
            Ok(())
        }

        fn image_tokens(&mut self, vision: &VisionInput) -> Result<u32, ModelError> {
            let key = ImageCache::<u32>::key_for(&vision.bytes);
            let (tokens, hit) = self
                .image_cache
                .get_or_try_insert_with(key, || Ok::<u32, ModelError>(48))?;
            if hit {
                self.stats.record_vision_cache_hit();
            } else {
                self.stats.record_vision_encode();
            }
            Ok(*tokens)
        }

        fn prefill_image(&mut self, _vision: &VisionInput) -> Result<(), ModelError> {
            self.position += 48;
            Ok(())
        }

        fn prefill(&mut self, tokens: &[u16], _last: bool) -> Result<(), ModelError> {
            self.stats.record_text_prefill(tokens.len());
            self.position += i32::try_from(tokens.len()).unwrap_or(0);
            Ok(())
        }

        fn sample(&mut self, _need_probs: bool) -> Result<SampleResult<u16>, ModelError> {
            if self.in_branch {
                let tok = self
                    .branch_suffix
                    .get(self.sample_at)
                    .copied()
                    .unwrap_or(END);
                self.sample_at += 1;
                return Ok(SampleResult {
                    token: tok,
                    prob: Some(0.99),
                    clarify_prob: None,
                    runner_up: None,
                });
            }
            let res = self
                .samples
                .get(self.sample_at)
                .copied()
                .unwrap_or(SampleResult {
                    token: END,
                    prob: None,
                    clarify_prob: None,
                    runner_up: None,
                });
            self.sample_at += 1;
            Ok(res)
        }

        fn forced_after(&mut self) -> Result<Vec<u16>, ModelError> {
            let text = self.forced.pop_front().unwrap_or_default();
            Ok(text.bytes().map(u16::from).collect())
        }

        fn advance(&mut self, tokens: &[u16]) -> Result<(), ModelError> {
            self.position += i32::try_from(tokens.len()).unwrap_or(0);
            Ok(())
        }

        fn is_end(&self, token: u16) -> bool {
            token == END
        }

        fn piece(&self, token: u16, into: &mut Vec<u8>) {
            into.push(u8::try_from(token).unwrap());
        }
    }

    fn confident_samples(text: &str) -> Vec<SampleResult<u16>> {
        text.bytes()
            .map(|b| SampleResult {
                token: u16::from(b),
                prob: Some(0.98),
                clarify_prob: None,
                runner_up: None,
            })
            .chain(std::iter::once(SampleResult {
                token: END,
                prob: Some(0.99),
                clarify_prob: None,
                runner_up: None,
            }))
            .collect()
    }

    #[test]
    fn dual_prefix_snapshots_hit_without_lora_cross_contamination() {
        let mut fake = WarmFake::new();

        let mut req_on = base_request("u1");
        req_on.static_prefix = "system_prefix".to_owned();
        req_on.lora_mode = LoraMode::On;
        fake.load_script(confident_samples("act"), &req_on);
        run(&mut fake, &req_on, &mut |_| {}).unwrap();
        assert_eq!(fake.active_state_tag, "snapshot:lora_on");
        assert_eq!(fake.stats.snapshot().prefix_cache_hits, 0);
        assert_eq!(fake.stats.snapshot().text_prefill_count, 2);

        let mut req_off = req_on.clone();
        req_off.lora_mode = LoraMode::Off;
        fake.load_script(confident_samples("hello"), &req_off);
        run(&mut fake, &req_off, &mut |_| {}).unwrap();
        assert_eq!(fake.active_state_tag, "snapshot:lora_off");
        assert_eq!(
            fake.stats.snapshot().prefix_cache_hits,
            0,
            "LoRA OFF must not reuse LoRA ON snapshot"
        );
        assert_eq!(fake.stats.snapshot().text_prefill_count, 4);

        fake.load_script(confident_samples("act"), &req_on);
        run(&mut fake, &req_on, &mut |_| {}).unwrap();
        assert_eq!(fake.active_state_tag, "snapshot:lora_on");
        assert_eq!(fake.stats.snapshot().prefix_cache_hits, 1);
        assert_eq!(fake.stats.snapshot().text_prefill_count, 5);

        fake.load_script(confident_samples("hi"), &req_off);
        run(&mut fake, &req_off, &mut |_| {}).unwrap();
        assert_eq!(fake.active_state_tag, "snapshot:lora_off");
        assert_eq!(fake.stats.snapshot().prefix_cache_hits, 2);
        assert_eq!(fake.stats.snapshot().text_prefill_count, 6);
    }

    #[test]
    fn image_cache_encodes_once_across_lora_on_and_lora_off_turns() {
        let mut fake = WarmFake::new();
        let photo = VisionInput {
            bytes: vec![0x89, 0x50, 0x4e, 0x47, 1, 2, 3, 4],
            mime: "image/png".to_owned(),
        };

        let mut route_req = base_request(&format!("look {MEDIA_MARKER}"));
        route_req.lora_mode = LoraMode::On;
        route_req.vision = Some(photo.clone());
        fake.load_script(confident_samples("chat"), &route_req);
        run(&mut fake, &route_req, &mut |_| {}).unwrap();

        let mut chat_req = base_request(&format!("describe {MEDIA_MARKER}"));
        chat_req.lora_mode = LoraMode::Off;
        chat_req.vision = Some(photo);
        fake.load_script(confident_samples("a receipt"), &chat_req);
        run(&mut fake, &chat_req, &mut |_| {}).unwrap();

        let stats = fake.stats.snapshot();
        assert_eq!(stats.vision_encode_count, 1);
        assert_eq!(stats.vision_cache_hits, 1);
    }

    #[test]
    fn mid_stream_decision_checkpoint_detects_step_gt_0_and_branches_with_zero_prefill() {
        let mut fake = WarmFake::new();
        let req = base_request("done");

        // Steps 0..=5 are high-confidence syntax ("act @e"), step 6 is the low-margin
        // decision token ('1' at 0.58 vs runner-up '2' at 0.41).
        let mut samples = Vec::new();
        for b in b"act @e" {
            samples.push(SampleResult {
                token: u16::from(*b),
                prob: Some(0.99),
                clarify_prob: None,
                runner_up: None,
            });
        }
        samples.push(SampleResult {
            token: u16::from(b'1'),
            prob: Some(0.58),
            clarify_prob: None,
            runner_up: Some((u16::from(b'2'), 0.41)),
        });
        samples.push(SampleResult {
            token: END,
            prob: Some(0.99),
            clarify_prob: None,
            runner_up: None,
        });

        fake.load_script(samples, &req);
        let first = run(&mut fake, &req, &mut |_| {}).unwrap();
        assert_eq!(first.text, "act @e1");
        assert_eq!(first.decision_prob, Some(0.58));

        let cp = fake
            .checkpoint
            .clone()
            .expect("mid-stream checkpoint captured");
        assert_eq!(cp.step, 6);
        assert_eq!(cp.prefix_text, "act @e");
        assert_eq!(cp.second_token, u16::from(b'2'));

        let prefills_before_branch = fake.stats.snapshot().text_prefill_count;
        fake.position = cp.state;
        fake.in_branch = true;
        fake.sample_at = 0;
        fake.branch_suffix = vec![END];

        let second = run_from_checkpoint(
            &mut fake,
            &req,
            &cp.prefix_text,
            cp.second_token,
            cp.second_prob,
            cp.step,
            cp.prompt_tokens,
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(second.text, "act @e2");
        assert_eq!(second.decision_prob, Some(0.41));
        assert_eq!(
            fake.stats.snapshot().text_prefill_count,
            prefills_before_branch,
            "checkpoint branch must perform zero second prompt prefill"
        );
    }

    #[test]
    fn checkpoint_skips_low_margin_tokens_inside_quoted_string() {
        let mut fake = WarmFake::new();
        let req = base_request("done");
        let mut samples = Vec::new();
        for b in br#"do(t="buy "# {
            samples.push(SampleResult {
                token: u16::from(*b),
                prob: Some(0.99),
                clarify_prob: None,
                runner_up: None,
            });
        }
        samples.push(SampleResult {
            token: u16::from(b'x'),
            prob: Some(0.55),
            clarify_prob: None,
            runner_up: Some((u16::from(b'y'), 0.44)),
        });
        for b in br#"")"# {
            samples.push(SampleResult {
                token: u16::from(*b),
                prob: Some(0.99),
                clarify_prob: None,
                runner_up: None,
            });
        }
        samples.push(SampleResult {
            token: END,
            prob: Some(0.99),
            clarify_prob: None,
            runner_up: None,
        });

        fake.load_script(samples, &req);
        let out = run(&mut fake, &req, &mut |_| {}).unwrap();
        assert_eq!(out.text, r#"do(t="buy x")"#);
        assert_eq!(out.decision_prob, Some(0.99));
        assert!(
            fake.checkpoint.is_none(),
            "must not snapshot inside quoted string"
        );
    }

    #[test]
    fn decision_prob_tracks_min_non_quoted_including_date_and_days() {
        assert!(!in_quoted_string("EVAL date('last saturday"));
        assert!(!in_quoted_string("EVAL days('this month"));
        assert!(!in_quoted_string(
            "do(person.save_contact_point(id=ref(@m1), kind='mobile"
        ));
        assert!(!in_quoted_string(
            "do(task.add(title='Pay rent', rule='FREQ=WEEKLY"
        ));
        assert!(!in_quoted_string(
            "do(workout.add(starts=at('today'), kind='run"
        ));
        assert!(!in_quoted_string("OPEN(\"locker.wall"));
        assert!(in_quoted_string("do(task.add(title='Pay rent"));
        assert!(in_quoted_string("notes WHERE about('foo"));

        let mut fake = WarmFake::new();
        let mut req = base_request("done");
        req.gbnf_grammar = Some(r#"root ::= "EVAL date('x')""#.to_owned());
        let text = b"EVAL date('x')";
        let mut samples = Vec::new();
        for (i, &b) in text.iter().enumerate() {
            let prob = if b == b'x' { 0.88 } else { 0.99 };
            samples.push(SampleResult {
                token: u16::from(b),
                prob: Some(if i == 0 { 0.99 } else { prob }),
                clarify_prob: None,
                runner_up: None,
            });
        }
        samples.push(SampleResult {
            token: END,
            prob: Some(0.99),
            clarify_prob: None,
            runner_up: None,
        });
        fake.load_script(samples, &req);
        let out = run(&mut fake, &req, &mut |_| {}).unwrap();
        assert_eq!(out.text, "EVAL date('x')");
        assert_eq!(out.decision_prob, Some(0.88));
        assert!(fake.checkpoint.is_none());
    }

    #[test]
    fn clarify_prob_propagates_from_step0_and_boilerplate_is_skipped() {
        assert!(is_boilerplate_decision_piece("FROM"));
        assert!(is_boilerplate_decision_piece(" WHERE "));
        assert!(is_boilerplate_decision_piece("AND"));
        assert!(is_boilerplate_decision_piece(","));
        assert!(is_boilerplate_decision_piece("("));
        assert!(is_boilerplate_decision_piece("   "));
        assert!(!is_boilerplate_decision_piece("txn"));
        assert!(!is_boilerplate_decision_piece("x"));
        assert!(!is_boilerplate_decision_piece("out"));

        let mut fake = WarmFake::new();
        let mut req = base_request("done");
        req.gbnf_grammar = Some(r#"root ::= "FIND FROM txn""#.to_owned());
        let pieces = [
            ("F", Some(0.95), Some(0.31)),
            ("I", Some(0.96), Some(0.99)),
            ("N", Some(0.97), None),
            ("D", Some(0.98), None),
            (" ", Some(0.40), None),
            ("F", Some(0.99), None),
            ("R", Some(0.99), None),
            ("O", Some(0.99), None),
            ("M", Some(0.99), None),
            (" ", Some(0.35), None),
            ("t", Some(0.86), None),
        ];
        let mut samples: Vec<SampleResult<u16>> = pieces
            .iter()
            .map(|(s, prob, cp)| SampleResult {
                token: u16::from(s.as_bytes()[0]),
                prob: *prob,
                clarify_prob: *cp,
                runner_up: None,
            })
            .collect();
        samples.push(SampleResult {
            token: END,
            prob: Some(0.99),
            clarify_prob: None,
            runner_up: None,
        });
        fake.load_script(samples, &req);
        let out = run(&mut fake, &req, &mut |_| {}).unwrap();
        assert_eq!(out.clarify_prob, Some(0.31));
        assert_eq!(out.decision_prob, Some(0.86));
    }

    #[test]
    fn sample_skips_probability_scan_inside_quoted_strings_plain_chat_and_replays() {
        let mut gbnf_fake = Fake::saying(r#"do(t="ab")"#);
        let mut gbnf_req = base_request("done");
        gbnf_req.gbnf_grammar = Some("root ::= \"do(t=\\\"ab\\\")\"".to_owned());
        let out = run(&mut gbnf_fake, &gbnf_req, &mut |_| {}).unwrap();
        assert_eq!(out.text, r#"do(t="ab")"#);
        assert_eq!(
            gbnf_fake.need_probs_log,
            vec![
                true, true, true, true, true, true, // d o ( t = "
                false, false, false, // a b "
                true, true, // ) END
            ]
        );

        let mut chat_fake = Fake::saying("hello");
        let chat_req = base_request("hi");
        let chat_out = run(&mut chat_fake, &chat_req, &mut |_| {}).unwrap();
        assert_eq!(chat_out.text, "hello");
        assert_eq!(
            chat_fake.need_probs_log,
            vec![true, false, false, false, false, false]
        );

        let mut replay_fake = Fake::saying(")");
        let replay_req = base_request("done");
        let replay_out = run_from_checkpoint(
            &mut replay_fake,
            &replay_req,
            "act @e",
            u16::from(b'1'),
            0.55,
            6,
            12,
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(replay_out.text, "act @e1)");
        assert_eq!(replay_fake.need_probs_log, vec![false, false]);
    }

    fn constrained_request() -> GenerateRequest {
        let mut req = base_request("p");
        req.gbnf_grammar = Some("root ::= [a-z<>]*".to_owned());
        req
    }

    #[test]
    fn forced_tokens_are_advanced_with_the_sampled_one_in_one_batch() {
        let mut fake = Fake::saying("f*");
        fake.forced = ["ind(a) ", ""].into();
        let mut streamed = String::new();
        let mut ids = Vec::new();
        let out = run_observed(
            &mut fake,
            &constrained_request(),
            &mut |piece| streamed.push_str(piece),
            &mut |token| ids.push(token),
        )
        .unwrap();
        assert_eq!(out.text, "find(a) *");
        assert_eq!(streamed, out.text);
        assert_eq!(out.tokens_generated, 9);
        assert_eq!(fake.batches, ["find(a) ", "*"]);
        assert_eq!(fake.need_probs_log.len(), 3);
        assert_eq!(ids.len(), 10, "nine tokens and the end");
    }

    #[test]
    fn a_stop_string_inside_forced_text_ends_without_advancing() {
        let mut fake = Fake::saying("a");
        fake.forced = ["bc<x>d"].into();
        let mut req = constrained_request();
        req.stop = vec!["<x>".to_owned()];
        let mut streamed = String::new();
        let out = run(&mut fake, &req, &mut |piece| streamed.push_str(piece)).unwrap();
        assert_eq!(out.text, "abc");
        assert_eq!(streamed, "abc");
        assert_eq!(out.tokens_generated, 6);
        assert!(fake.batches.is_empty());
        assert_eq!(fake.need_probs_log.len(), 1);
    }

    #[test]
    fn forced_text_never_passes_max_tokens() {
        let mut fake = Fake::saying("a");
        fake.forced = ["bcdef"].into();
        let mut req = constrained_request();
        req.max_tokens = 3;
        let out = run(&mut fake, &req, &mut |_| {}).unwrap();
        assert_eq!(out.text, "abc");
        assert_eq!(out.tokens_generated, 3);
        assert!(fake.batches.is_empty());
    }

    #[test]
    fn cancelling_on_forced_text_samples_nothing_more() {
        let mut fake = Fake::saying("ax");
        fake.forced = ["bc"].into();
        let req = constrained_request();
        let cancel = req.cancel.clone();
        let result = run(&mut fake, &req, &mut |piece| {
            if piece == "b" {
                cancel.cancel();
            }
        });
        assert!(matches!(result, Err(ModelError::Cancelled)));
        assert_eq!(fake.need_probs_log.len(), 1);
    }

    #[test]
    fn free_text_is_never_forced() {
        let mut fake = Fake::saying("hi");
        fake.forced = ["zz"].into();
        let out = run(&mut fake, &base_request("p"), &mut |_| {}).unwrap();
        assert_eq!(out.text, "hi");
        assert_eq!(fake.forced_calls, 0);
        assert_eq!(fake.batches, ["h", "i"]);
    }

    #[test]
    fn a_branch_from_a_checkpoint_after_forced_tokens_keeps_them() {
        let mut fake = WarmFake::new();
        let req = constrained_request();
        let mut samples = confident_samples("a");
        samples.insert(
            1,
            SampleResult {
                token: u16::from(b'1'),
                prob: Some(0.58),
                clarify_prob: None,
                runner_up: Some((u16::from(b'2'), 0.41)),
            },
        );
        fake.load_script(samples, &req);
        fake.forced = ["ct @e"].into();
        let first = run(&mut fake, &req, &mut |_| {}).unwrap();
        assert_eq!(first.text, "act @e1");

        let cp = fake.checkpoint.clone().expect("checkpoint");
        assert_eq!((cp.step, cp.prefix_tokens.len()), (6, 6));
        assert_eq!(cp.prefix_text, "act @e");
        assert_eq!(cp.position, 1 + 6);

        fake.position = cp.state;
        fake.in_branch = true;
        fake.sample_at = 0;
        fake.branch_suffix = vec![END];
        fake.forced = [")"].into();
        let second = run_from_checkpoint(
            &mut fake,
            &req,
            &cp.prefix_text,
            cp.second_token,
            cp.second_prob,
            cp.step,
            cp.prompt_tokens,
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(second.text, "act @e2)");
        assert_eq!(second.tokens_generated, 8);
        assert_eq!(fake.position, cp.state + 2);
    }

    const STATIC: &str = "static prefix";

    fn router_request(head: &str, question: &str) -> GenerateRequest {
        let mut req = base_request(&format!("{head}{question}"));
        req.static_prefix = STATIC.to_owned();
        req.prompt_head = head.len();
        req
    }

    fn chat_request(prompt: &str) -> GenerateRequest {
        let mut req = base_request(prompt);
        req.static_prefix = "chat".to_owned();
        req.lora_mode = LoraMode::Off;
        req
    }

    fn prefilled(fake: &mut Fake, req: &GenerateRequest) -> usize {
        fake.prefilled.clear();
        fake.at = 0;
        assert_eq!(run(fake, req, &mut |_| {}).unwrap().text, "ok");
        fake.prefilled.iter().sum()
    }

    fn head_fake() -> Fake {
        let mut fake = Fake::saying("ok");
        fake.chunk = 64;
        fake
    }

    #[test]
    fn a_second_turn_of_the_day_evaluates_only_what_follows_the_head() {
        let mut fake = head_fake();
        let first = prefilled(&mut fake, &router_request("day 1\n", "why"));
        assert_eq!(first, STATIC.len() + 6 + 3);
        assert_eq!(fake.prefilled, [STATIC.len(), 6, 3]);
        assert_eq!(prefilled(&mut fake, &router_request("day 1\n", "where")), 5);
        assert_eq!(prefilled(&mut fake, &router_request("day 2\n", "why")), 9);
        assert_eq!(fake.prefilled, [6, 3]);
        assert_eq!(prefilled(&mut fake, &router_request("day 2\n", "who")), 3);
    }

    fn pinned_head_len(fake: &Fake) -> usize {
        fake.pin.as_ref().map_or(0, |pin| pin.head.len())
    }

    #[test]
    fn an_image_turn_releases_the_head_and_keeps_the_static_prefix() {
        let mut fake = head_fake();
        prefilled(&mut fake, &router_request("day 1\n", "why"));
        let mut photo = router_request("day 1\n", "why");
        photo.vision = Some(VisionInput {
            bytes: vec![1],
            mime: "image/png".to_owned(),
        });
        assert_eq!(prefilled(&mut fake, &photo), 9);
        assert_eq!(pinned_head_len(&fake), 0);
        assert!(fake.pin.is_some());
        assert_eq!(prefilled(&mut fake, &router_request("day 1\n", "why")), 9);
        assert_eq!(pinned_head_len(&fake), 6);
    }

    #[test]
    fn a_chat_pass_between_router_turns_keeps_the_head_while_it_fits() {
        let mut fake = head_fake();
        let router = router_request("day 1\n", "why");
        prefilled(&mut fake, &router);
        assert_eq!(prefilled(&mut fake, &chat_request("hello")), 4 + 5);
        assert_eq!(prefilled(&mut fake, &router), 3);
        assert_eq!(prefilled(&mut fake, &chat_request("hello")), 5);

        let mut long = chat_request("hello");
        long.max_tokens = fake.context;
        prefilled(&mut fake, &long);
        assert!(fake.pin.is_none());
        assert_eq!(prefilled(&mut fake, &router), 9);
        assert_eq!(pinned_head_len(&fake), 6);
    }

    #[test]
    fn without_an_adapter_the_chat_pass_takes_the_pin() {
        let mut fake = head_fake();
        fake.adapter = false;
        let mut router = router_request("day 1\n", "why");
        router.lora_mode = LoraMode::Off;
        prefilled(&mut fake, &router);
        prefilled(&mut fake, &chat_request("hello"));
        assert_eq!(pinned_head_len(&fake), 0);
        assert_eq!(prefilled(&mut fake, &router), 9);
        assert_eq!(prefilled(&mut fake, &router), 3);
    }

    #[test]
    fn with_layers_offloaded_the_whole_dynamic_prompt_is_one_batch() {
        let mut fake = head_fake();
        fake.offloaded = true;
        let router = router_request("day 1\n", "why");
        prefilled(&mut fake, &router);
        assert_eq!(prefilled(&mut fake, &router), 9);
        assert_eq!(fake.prefilled, [9]);
        assert_eq!(pinned_head_len(&fake), 0);
    }

    #[test]
    fn a_head_that_is_not_a_strict_token_prefix_is_ignored() {
        let mut fake = head_fake();
        fake.merges_after_newline = true;
        let req = router_request("day 1\n", "why");
        assert_eq!(prefilled(&mut fake, &req), STATIC.len() + 8);
        assert_eq!(fake.prefilled, [STATIC.len(), 8]);
        assert_eq!(pinned_head_len(&fake), 0);

        fake.merges_after_newline = false;
        assert_eq!(prefilled(&mut fake, &router_request("day 1\n", "")), 6);
        assert_eq!(pinned_head_len(&fake), 0);
    }
}
