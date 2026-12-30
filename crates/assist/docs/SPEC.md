# Centraid Assist v0 — Architecture Specification

## 1. Overview

Centraid Assist is an on-device assistant running `Qwen3.5-0.8B` (`Qwen3.5-0.8B-Q4_0-embq4k.gguf` — `Q4_0` transformer layers + `Q4_K` tied embeddings — with `F16` vision `mmproj` and optional `Q4_0`-dequantized Meta-LoRA adapter) inside the phone's Rust core via [`crates/assist-llama`](../../assist-llama/src/lib.rs). Nothing the member says leaves the device.

The compiler uses a bounded history and a split dynamic prompt budget (`380` tokens for Top-8 full candidate micro-cards + `260` tokens for state/values/entities/OCR, `max_tokens = 144`). The shipped manifest ([`crates/assist/model.json`](../model.json)) pins `Qwen3.5-0.8B-Q4_0-embq4k.gguf`, `Qwen3.5-0.8B-mmproj-F16.gguf`, and the verified `centraid-meta-lora-v8.gguf` adapter; physical-phone latency measurements remain a release target.

A turn has four stages.

1. **Pre-Grounder** ([`crates/assist/src/ground/mod.rs`](../src/ground/mod.rs)) — extracts pointer-only handles over verbatim user text, on-device OS OCR lines (`ocr_lines`), `CEIX` entities, and `SESSION_STATE` without mutating user text or stripping optional schema fields.
2. **Structured Decode** ([`crates/assist/src/grammar.rs`](../src/grammar.rs), [`crates/assist/src/ir.rs`](../src/ir.rs)) — runs `Qwen3.5-0.8B` at `lora_scale = 1.0` over a warm prefix-pinned `LlamaContext` (dual in-RAM `prefix_lora_on` / `prefix_lora_off` snapshots, disk KV-Cartridge on cold load, `ImageCache` deduplicating `mmproj` encodes) and Provenance GBNF grammar to emit a compact composable Python-native call IR.
3. **Deterministic Execution** ([`crates/core/src/assist/mod.rs`](../../core/src/assist/mod.rs)) — executes:
   - `do(...)`: real [`crates/domain`](../../domain/src/lib.rs) handlers inside a unified `execute_steps` pipeline (`SAVEPOINT assist_preview` dry-run + commit), supporting inline `find(...)` and `@s*` bulk expansion, pre-image digests, and undo actions. Every proposed write waits as one card (`AssistPending` with `ready` and tappable filled, missing or ambiguous `fields`), where several changes can each be left out.
   - `find(...)` / `more(@s*)` / `calc(...)`: indexed SQLite execution returning an `@s*` paginated working set and the kind of answer it is. [`reply::tell`](../../core/src/assist/reply/mod.rs) says the sentence and chooses the one thing under it, from the vault, each time the chat is shown.
   - `open("...")`: deterministic guide card whose title, copy, and `@screen.*` route are owned by Rust (including [Locker guides](../catalogue_build.rs)).
   - `chat()`: streams a short free reply from stock `Qwen3.5-0.8B` at `lora_scale = 0.0` (with native ChatML recent turns, separate open-chat vs image-grounded system prompts, and cached `ImageCache` chunks on photo turns). `chat(@s*|@e*|find(...))` without a file or picture shows the items instead. The model never describes them.
   - `undo()` / `cancel()`: 1-token session control.
4. **Persistence** — commits the finished turn and serialized `turn_context BLOB` (`SESSION_STATE`) atomically in the vault's chat tables.

## 2. Token-Optimal Prompt & Handles

- **Warm Prefix-Pinned `LlamaContext`**: keeps dual in-RAM sequence snapshots (`prefix_lora_on` and `prefix_lora_off`) so switching `LoRA ON -> LoRA OFF` never contaminates Gated DeltaNet recurrent states; disk KV-Cartridge loads on cold start only.
- **Candidate Micro-Cards**: Top-8 BM25 + `embed_tokens`-SIF + sibling-closed candidates derived directly from [`crates/domain`](../../domain/src/lib.rs) semantic types (`SemanticType`, `field_label`, `slot_prompt`) with complete compact micro-cards:
  `op(req:type, ?opt:enum[a|b(cue)]) // 5-word gloss`.
- **Pointer-Only Handles** (7 classes; user text and OCR lines remain verbatim):
  - `VALUES`: `@d*` (dates resolved against `tz` and `@d0`), `@m*` (money, including prior-reply values tagged `(prior reply)`), `@n*` (numbers), `@p*` (phones), `@em*` (emails), `@reply`.
  - `ENTITIES`: `CEIX` matches, screen focus, and an 8-item salience ring (`[#1..#6]` card ordinals, `[EXACT]`, `@?*` homonym groups, `[LAST_COMMITTED]`), revalidated against SQLite at turn start (`[DELETED]` guard).
  - `STATE`: active `Proposal`, last undo, `@s*` paginated working sets, `@d0`, and only the last 2 turns.

## 3. Composable Call IR, Provenance GBNF & AST Guard

Eight top-level IR forms ([`crates/assist/src/ir.rs`](../src/ir.rs)):

- `do(op(k=v, ...))` — single or multi-step write intent with `$1`/`$2` backrefs and depth-1 composable `find(...)` inside target slots.
- `find(kind, k=v, ...)` — registers `@s*` working set.
- `more(@s1)` — next page of `@s1`.
- `calc(find(...)|@s1, sum|avg|count [, field])` — exact SQLite aggregate in 1 binder pass.
- `open("locker.wall")` — deterministic navigation card.
- `chat()` / `chat(@s1)` / `chat(@e1)` / `chat(find(...))` — switches to `lora_scale = 0.0` streaming.
- `undo()` / `cancel()` — session control.

**Provenance GBNF** ([`crates/assist/src/grammar.rs`](../src/grammar.rs)) restricts typed slots (`money`, `number`, `phone`, `email`, `entity_ref`, `set`) to live handles present in the turn's grounded context. Mid-stream decision `beam=2` (branching at any low-margin decision token `prob < 0.85` via sequence-state checkpoint with zero second prefill) and `AstGuard` reject Locker reads/writes, nesting depth > 1, self-referential transfers (`from == to`), deleted entities, and duplicate numeric handle reuse.

Rust computes `missing = required \ bound`:
- Complete bindings -> SQLite `SAVEPOINT` dry-run -> ready Proposal Card (`ready = true`).
- Missing required slots or `@?*` homonym groups -> interactive Proposal Card (`ready = false`, `Confirm` disabled) with tappable filled/missing pills and quick-tap choices (`AssistChipTapRequest` with `field_name` + `value` updates the card in place in 0 ms and promotes it to `SAVEPOINT`-verified ready).

## 4. SQLite `SAVEPOINT` Dry-Run Preview

There is no shadow-world simulator. [`crates/core/src/assist/door.rs`](../../core/src/assist/door.rs) runs one unified `execute_steps` path over real domain command handlers inside `SAVEPOINT assist_preview`, captures real validation errors, row diffs, pre-image digests, and undo records, and rolls back the savepoint.

When the member taps `[Confirm]` (`AssistConfirmRequest`), the core re-verifies pre-image digests against live rows, commits atomically, and promotes the touched rows to `[LAST_COMMITTED]`. If any row moved in the meantime, confirm returns `ASSIST_SETTLE_OUTCOME_STALE` and writes nothing.

## 5. Locker & Prompt-Injection Confinement

- **Zero-Width Escaping** ([`crates/assist/src/escape.rs`](../src/escape.rs)): every vault string and OCR line is escaped before entering a prompt so no control or user-defined special token of the pinned base model can survive.
- **Locker isolation.** Stored Locker values stay out of `CEIX`, prompts and transcripts. The [turn engine](../src/turn.rs) handles recognized text requests without OCR or vision before model generation. It returns `locker.create` or `locker.wall` with no pending write. [AstGuard](../src/ir.rs) blocks Locker queries and writes. See the [Chat handoff](../../../.agents/skills/assistant/SKILL.md#locker) for route handling and owner-checked Reveal on stored cards.

## 6. Cadence-Agnostic Bundles & Embedded Lineage

[`crates/assist/model.json`](../model.json) pins `current` and `compatible: []` unified bundles `(base, mmproj, adapter)` indexed on disk by SHA-256 digest:

- **One setup/update flow**: computes `digests(current) \ digests_on_disk` (`0 B` on schema-only changes, ~12–24 MB on adapter updates, ~780 MB on fresh text + vision install).
- **Protocol and catalogue compatibility.** [The drift check](../../xtask/src/assist_drift.rs) rejects protocol mismatches and an adapter trained on a different base. Catalogue-only drift is informational by default and fails with `--strict`. The [lineage check](../src/bundle.rs) compares the recorded training hash with the GGUF header independently of the live catalogue.
- **Dual-Stamped Lineage**: each adapter stamps `dataset_tag`, `dataset_sha256`, `heldout_tag`, `trained_catalog_hash`, `protocol_hash`, `base_sha256`, `git_commit`, and `seed` into both `model.json` and the `.gguf` header (`centraid.*` keys). `cargo xtask model-pin` and runtime load verify exact equality.
- **Atomic Activation & OS Lifecycle**: free-space check -> resumable `.part` download -> SHA-256 verification -> text/tool + image self-test -> atomic bundle pointer flip -> retain prior working bundle across one cold reopen -> automatic fallback to prior bundle or `(base, mmproj)` at `lora_scale = 0.0`. Weights unload on background OS memory warning (`AssistUnloadRequest`), and cancellation is polled across `mtmd`, prefill, and decode.
