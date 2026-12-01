# Centraid Assist v0 — Architecture Specification

## 1. Overview

Centraid Assist is an on-device assistant running `Qwen3.5-0.8B` (`Q4_0` base + `F16` vision `mmproj` + optional `Q4_0`-dequantized Meta-LoRA adapter) inside the phone's Rust core via [`crates/assist-llama`](../../assist-llama/src/lib.rs). Nothing the member says leaves the device.

The compiler uses a bounded history and a 280-token dynamic prompt target. Output length depends on the chosen action. The shipped manifest selects the zero-shot base and vision projector. A trained adapter, independent held-out metrics and physical-phone latency measurements are release targets.

A turn has four stages.

1. **Pre-Grounder** ([`crates/assist/src/ground.rs`](../src/ground.rs)) — extracts pointer-only handles over user text, on-device OS OCR lines (`ocr_lines`), `CEIX` entities, and `SESSION_STATE`.
2. **Structured Decode** ([`crates/assist/src/grammar.rs`](../src/grammar.rs), [`crates/assist/src/ir.rs`](../src/ir.rs)) — runs `Qwen3.5-0.8B` at `lora_scale = 1.0` over a disk-backed KV-Cartridge static prefix and Provenance GBNF grammar to emit a compact Unified Partial IR (~14 tokens).
3. **Deterministic Execution** ([`crates/core/src/assist/mod.rs`](../../core/src/assist/mod.rs)) — executes:
   - `act [...]`: real [`crates/domain`](../../domain/src/lib.rs) handlers inside SQLite `SAVEPOINT assist_preview`, rolling back after capturing validation errors, row diffs, pre-image digests, and `ActInverse` undo. Incomplete slots emit `PendingDraft` + 0-ms Quick-Tap `AssistChip`s.
   - `query [...]`: indexed SQLite execution (<2 ms) returning an `@s*` paginated working set, up to 6 `AssistCard`s, and a 0-ms `[Show more]` chip when more rows exist.
   - `guide id route=@screen.*`: returns a guide card with a deep-link route (including all Locker operations).
   - `chat(?context=@s*|@e*)`: streams a free reply from stock `Qwen3.5-0.8B` at `lora_scale = 0.0`, optionally grounded on `@s*`/`@e*`.
4. **Persistence** — commits the finished turn and serialized `turn_context BLOB` (`SESSION_STATE`) atomically in the vault's chat tables.

## 2. Token-Optimal Prompt & Handles

- **Static Prefix (KV-Cartridge)**: pre-evaluated once per bundle into a disk-backed KV snapshot (`0` prefill tokens per turn).
- **Candidate Micro-Cards**: Top-10 BM25 + `embed_tokens`-SIF + sibling-closed candidates derived directly from [`crates/domain`](../../domain/src/lib.rs) in compact notation:
  `op(req:type, ?opt:enum[a|b(cue)]) // 5-word gloss`.
- **Pointer-Only Handles** (the model never copies prose, UUIDs, or long values):
  - `VALUES`: `@d*` (dates resolved against `tz` and `@d_focus`), `@m*` (money), `@n*` (numbers), `@p*` (phones), `@em*` (emails) over user text, OS OCR lines (2-turn image retention), and `@m_prev*` / `@reply1` from the prior turn.
  - `ENTITIES`: `CEIX` matches, screen focus, and an 8-item salience ring (`[#1..#6]` card ordinals, `[EXACT]`, `@?*` homonym groups, `[LAST_COMMITTED]`), revalidated against SQLite at turn start (`[DELETED]` guard).
  - `STATE`: `@p0` (unconfirmed proposal for in-place revision or retraction), `@u0` (last `AssistUndo`), `@s*` (paginated working sets holding SQL predicate, sort, count, keyset cursor, and up to 1,000 16-byte IDs), `@d_focus`, and only the last 2 turns.

## 3. Unified Partial IR, Provenance GBNF & AST Guard

Four top-level IR forms ([`crates/assist/src/ir.rs`](../src/ir.rs)):

- `act [op(k=v, ...); ...]` — supports `$1`, `$2` chain references; all fields are optional in grammar so partial intents never fail decoding.
- `query [...]` — supports `within=@s*`, `exclude=@e*|@s*`, `page`, and `aggregate`.
- `guide id route=@screen.*` — deterministic navigation card.
- `chat(?context=@s*|@e*)` — switches to `lora_scale = 0.0` streaming.

**Provenance GBNF** ([`crates/assist/src/grammar.rs`](../src/grammar.rs)) restricts typed slots (`money`, `number`, `phone`, `email`, `entity_ref`, `set`) to live handles present in the turn's grounded context. Conditional `beam=2` (when decision probability `< 0.85`) and the **AST Guard** reject self-referential transfers (`from == to`) and duplicate numeric handle reuse.

Rust computes `missing = required \ bound`:
- Complete bindings -> SQLite `SAVEPOINT` dry-run -> `AssistPending` confirm card.
- Missing required slots or `@?*` homonym groups -> `PendingDraft` + Quick-Tap `AssistChip`s (`AssistChipTapRequest` merges the tapped value in 0 ms without invoking the model).

## 4. SQLite `SAVEPOINT` Dry-Run Preview

There is no shadow-world simulator. [`crates/core/src/assist/mod.rs`](../../core/src/assist/mod.rs) executes the real domain command handlers inside `SAVEPOINT assist_preview`, inspects real validation errors, row diffs, pre-image digests, and `ActInverse` undo records, and rolls back the savepoint.

When the member taps `[Confirm]` (`AssistConfirmRequest`), the core re-verifies pre-image digests against live rows, commits atomically, and promotes the touched rows to `[LAST_COMMITTED]` and `@u0`. If any row moved in the meantime, confirm returns `ASSIST_SETTLE_OUTCOME_STALE` and writes nothing.

## 5. Locker & Prompt-Injection Confinement

- **Zero-Width Escaping** ([`crates/assist/src/escape.rs`](../src/escape.rs)): every vault string and OCR line is escaped before entering a prompt so no control or user-defined special token of the pinned base model can survive.
- **Locker Isolation**: Locker secrets never touch `CEIX`, prompts, or chat transcripts. All Locker reads, creates, and edits route via `guide locker.* route=@screen.locker`.

## 6. Cadence-Agnostic Bundles & Embedded Lineage

[`crates/assist/model.json`](../model.json) pins `current` and `compatible: []` unified bundles `(base, mmproj, adapter)` indexed on disk by SHA-256 digest:

- **One setup/update flow**: computes `digests(current) \ digests_on_disk` (`0 B` on schema-only changes, ~12–24 MB on adapter updates, ~780 MB on fresh text + vision install).
- **Protocol vs Catalog Decoupling**: `PROTOCOL_HASH` (invariant meta-protocol) is decoupled from `CATALOG_HASH` (compile-time domain schema). `model-record` gates `PROTOCOL_HASH`; `cargo xtask assist-drift` reports `CATALOG_HASH` drift cleanly (zero-shot vs trained match vs zero-retrain drifted).
- **Dual-Stamped Lineage**: each adapter stamps `dataset_tag`, `dataset_sha256`, `heldout_tag`, `trained_catalog_hash`, `protocol_hash`, `base_sha256`, `git_commit`, and `seed` into both `model.json` and the `.gguf` header (`centraid.*` keys). `cargo xtask model-pin` and runtime load verify exact equality.
- **Atomic Activation & OS Lifecycle**: free-space check -> resumable `.part` download -> SHA-256 verification -> text/tool + image self-test -> atomic bundle pointer flip -> retain prior working bundle across one cold reopen -> automatic fallback to prior bundle or `(base, mmproj)` at `lora_scale = 0.0`. Weights unload on background OS memory warning (`AssistUnloadRequest`), and cancellation is polled across `mtmd`, prefill, and decode.
