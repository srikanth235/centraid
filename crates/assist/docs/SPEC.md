# Centraid Assist v0 — Architecture Specification

## 1. Overview

Centraid Assist is an on-device assistant running `Qwen3.5-0.8B` (`Qwen3.5-0.8B-Q4_0-embq4k.gguf` — `Q4_0` transformer layers + `Q4_K` tied embeddings — with `F16` vision `mmproj` and optional `Q4_0`-dequantized Meta-LoRA adapter) inside the phone's Rust core via [`crates/assist-llama`](../../assist-llama/src/lib.rs). Nothing the member says leaves the device.

The assistant uses one hybrid language over the vault's logical schema ([`schema.rs`](../src/schema.rs)):
- **Reads & Calculations** are single-table SQL `SELECT` queries (`SELECT ... FROM <table> WHERE ... [GROUP BY ...] [ORDER BY ... LIMIT ...]`) plus scalar calculations (`SELECT percent(a, b)`, `SELECT weekday(t)`, `SELECT free_at(t)`, `SELECT <expr>`).
- **Writes** are direct domain action invocations `do(op(k=v, ...), ...)` mirroring the same typed operations triggered by mini-app taps, including `$1`/`$2` chain references, depth-1 `(SELECT id FROM ...)` bulk subqueries, `ref(...)` targets, `at(t)` instants, and `shift=interval '...'` shifts.
- **Navigation & Session Control**: `more(N)`, `open("...")`, `chat()`, `undo()`, `cancel()`.

The model never emits raw vault IDs, computed timestamps, or free-form operator names. Instead, it normalizes expressions into closed temporal phrases (`'day after tomorrow'`, `'last monday'`, `'this month'`), mention predicates (`about('electricity')`, `ref('dentist call')`), and exact numbers grounded in the utterance, while Rust validates and evaluates everything against live vault data.

Two paths skip model generation. A complete numeric expression or simple percentage goes through the scalar validator, number provenance check and decimal evaluator when there is no attachment, retained OCR or pending proposal. A starter tap carries a flag and the displayed question. The core matches it against the current starters and runs a fixed vault read. Reminders include overdue tasks. Sleep averages recorded nights over the last seven days. Spending sums the selected category’s outflows by currency, including split transactions. An expired suggestion is refused. Typing the same starter question still goes through the model. Both direct paths keep the normal turn history and persistence.

Model-routed turns run through four stages.

1. **Dynamic Prompt & Constrained Decode** ([`prompt.rs`](../src/prompt.rs), [`lex.rs`](../src/lex.rs), [`gbnf.rs`](../src/gbnf.rs)) — pins the static `CREATE VIEW` + micro-card catalog prefix inside a warm `LlamaContext` (`prefix_lora_on` / `prefix_lora_off`, disk `KV-Cartridge` on cold load, `ImageCache` deduplicating `mmproj` encodes). `LexedTurn` scans numbers/phones/emails and optional OS OCR lines; `compile_gbnf` locks the grammar to valid schema tables, columns, closed temporal phrases, and domain action signatures (`max_tokens = 144`, `lora_scale = 1.0`, decision branching when top-1 prob `< 0.85`).
2. **Parse, Evaluate & Guard** ([`ast.rs`](../src/ast.rs), [`parse.rs`](../src/parse.rs), [`temporal.rs`](../src/temporal.rs), [`turn.rs`](../src/turn.rs)) — parses the raw statement into `Statement`, runs `validate_statement`, enforces Locker isolation, number provenance, duplicate `do` step removal, and contradictory-remove guards, evaluates `TemporalSpec` against `VaultDoor::vault_now_iso`, and checks decision margins (`low_margin_read` / `low_margin_write`).
3. **Deterministic Vault Execution** ([`turn.rs`](../src/turn.rs), [`crates/core/src/assist/mod.rs`](../../core/src/assist/mod.rs)) — resolves `about(...)` and `ref(...)` mentions inside the target table via FTS + taxonomy aliases:
   - `SELECT` reads: execute index-served queries compiled in [`crates/domain/src/chat_query.rs`](../../domain/src/chat_query.rs), run the empty-result relaxation ladder when a scoped/time-filtered read returns zero rows, evaluate `SELECT weekday(...)` / `SELECT free_at(...)` / `SELECT percent(...)` / `math`, update `@s*` pagination state, and render an explicit header naming what was computed plus up to 6 `Card`s and `[Show more]` when truncated.
   - `do(...)` writes: lower to catalog actions (expanding `(SELECT id FROM ...)` subqueries, converting relative `shift=interval '...'` against current row timestamps, lowering checklist helpers to `note.edit`, surfacing duplicate-title choices, and checking missing required slots), then execute through `CoreDoor::execute_steps` inside `SAVEPOINT assist_preview`. Every write parks behind an interactive Proposal Card (`AssistPending`) until `[Confirm]`.
   - `open("...")` / `chat()` / `undo()` / `cancel()`: route Locker/guides deterministically, stream open chat at `lora_scale = 0.0` (with 4-gram repeat blocker over native ChatML recent turns), or apply session undo/cancel.
4. **Persistence & Observability** — commits the turn and serialized `turn_context BLOB` (`SessionState`, including `prev_stmt`, `focus_entity`, `@s*` working sets, and bounded last-2-turn history) atomically in vault chat tables while capturing an in-memory `TurnTrace` on `SessionState.last_trace` (`CENTRAID_ASSIST_TRACE`).

## 2. Schema, Grammar & Dialect

[`AssistSchema`](../src/schema.rs) is derived directly from [`crates/domain/src/chat.rs`](../../domain/src/chat.rs) (`KINDS`) and [`crates/domain/src/action.rs`](../../domain/src/action.rs):
- **Logical Tables**: every domain kind plus `vault` (cross-kind mention search).
- **Columns & Aggregates**: typed per column (`Id`, `Text`, `Number`, `Money`, `Date`, `Bool`, `Enum`, `LinkRef`) so `sum`/`avg`/`min`/`max`, `GROUP BY`, `ORDER BY`, and `WHERE` predicates only allow schema-valid columns and enum values.
- **Temporal Grammar** ([`temporal.rs`](../src/temporal.rs)): closed grammar covering relative days (`today`, `tomorrow`, `yesterday`, `day after tomorrow`, `day before yesterday`), weeks/months/years (`this/last/next week|month|year`), `past N days|weeks|months|years`, weekday/part-of-day/clock expressions (`last monday`, `monday morning`, `tomorrow 20:00`, `day 22`), fixed holidays (`christmas`, `new year`), `overdue`, and `now`.
- **Provenance & Margins**: number literals must appear in the utterance or OCR lines (with `100` permitted); `about(...)`/`ref(...)` resolve per target kind instead of letting the model invent category or tag names.

## 3. SQLite `SAVEPOINT` Dry-Run Preview

There is no shadow-world simulator. [`crates/core/src/assist/door.rs`](../../core/src/assist/door.rs) runs one unified `execute_steps` path over real domain command handlers inside `SAVEPOINT assist_preview`, captures typed `CheckError` validation failures ([`check.rs`](../src/check.rs)), row diffs, pre-image digests, and undo records, and rolls back the savepoint.

When the member taps `[Confirm]` (`AssistConfirmRequest`), the core re-verifies pre-image digests against live rows, commits atomically, and marks the touched rows cleanly. If any row moved in the meantime, confirm returns stale and writes nothing.

## 4. Locker & Prompt-Injection Confinement

- **Zero-Width Escaping** ([`escape.rs`](../src/escape.rs)): every vault string and OCR line is escaped before entering a prompt so no control or user-defined special token of the pinned base model survives.
- **Locker isolation.** Stored Locker values stay out of prompts and transcripts. The [turn engine](../src/turn.rs) routes recognized text requests to `locker.create` or `locker.wall` without a pending write. See the [Chat handoff](../../../.agents/skills/assistant/SKILL.md#locker) for owner-checked Reveal on stored cards.

## 5. Cadence-Agnostic Bundles & Embedded Lineage

[`crates/assist/model.json`](../model.json) pins `current` and `compatible: []` unified bundles `(base, mmproj, adapter)` indexed on disk by SHA-256 digest:

- **One setup/update flow**: computes `digests(current) \ digests_on_disk`.
- **Protocol and catalogue compatibility.** [The drift check](../../xtask/src/assist_drift.rs) rejects protocol mismatches and an adapter trained on a different base. Catalogue-only drift is informational by default and fails with `--strict`. The [lineage check](../src/bundle.rs) compares the recorded training hash with the GGUF header independently of the live catalogue.
- **Dual-Stamped Lineage**: each adapter stamps `dataset_tag`, `dataset_sha256`, `heldout_tag`, `trained_catalog_hash`, `protocol_hash`, `base_sha256`, `git_commit`, and `seed` into both `model.json` and the `.gguf` header (`centraid.*` keys). `cargo xtask model-pin` and runtime load verify exact equality.
- **Router preparation.** After the verified bundle pointer is committed, the same engine prepares the static router prefix in the background. Opening Chat can also restore or prepare it. A waiting turn takes over at a completed chunk boundary when the prefix hash and effective adapter mode match. Partial state stays on that engine. Only a complete static prefix is saved to the disk cartridge.
- **New Chat.** On Unix, a verified load can be reused while the same engine remains loaded and the active pointer, paths and file metadata (device, inode, size, modification and change times) match. Any mismatch, missing metadata or unload requires verification again. A cold process always verifies the files.
- **Atomic Activation & OS Lifecycle**: free-space check -> resumable `.part` download -> SHA-256 verification -> text/tool + image self-test -> atomic bundle pointer flip -> retain prior working bundle across one cold reopen -> automatic fallback to prior bundle or `(base, mmproj)` at `lora_scale = 0.0`. Weights unload on background OS memory warning (`AssistUnloadRequest`), and cancellation is polled across `mtmd`, prefill, and decode.
