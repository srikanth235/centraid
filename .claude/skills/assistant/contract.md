# The assistant: contract & protocol (v0)

The full specification is [`crates/assist/docs/SPEC.md`](../../../crates/assist/docs/SPEC.md).

## Hybrid Language (`SELECT` + `do`)

Every structured turn decodes into one statement ([`crates/assist/src/ast.rs`](../../../crates/assist/src/ast.rs), [`crates/assist/src/parse.rs`](../../../crates/assist/src/parse.rs)):

- `SELECT ... FROM <table> [WHERE ...] [GROUP BY ...] [ORDER BY ...] [LIMIT n]` — single-table read or aggregate (`count(*)`, `sum`, `avg`, `min`, `max`) over [`AssistSchema`](../../../crates/assist/src/schema.rs) (derived from `crates/domain::chat::KINDS` plus cross-kind `vault`). Includes scalar helpers (`SELECT percent(a, b)`, `SELECT weekday(t)`, `SELECT free_at(t)`, `SELECT <math>`).
- `do(op(k=v, ...), ...)` — up to 3 typed action steps matching [`crates/domain`](../../../crates/domain/src/lib.rs) actions, supporting `$1`/`$2` chain refs, depth-1 `(SELECT id FROM ...)` bulk subqueries, `ref(m)`/`ref(it)` targets, `at(t)` instants, and `shift=interval 'N units'` relative moves. `note.edit` exposes item-level patches (`append`, `remove_item`, `toggle_item`, `body`, `title`).
- `more(N)` — next page of the active `@s*` working set.
- `open("locker.wall")` — deterministic navigation card (Rust owns title, copy, and `@screen.*` route).
- `chat()` — switches to stock base model streaming at `lora_scale = 0.0`, using native ChatML recent turns and splitting general open-chat prompts from vault/image-grounded prompts.
- `undo()` / `cancel()` — 1-token session control.

## Schema-Locked GBNF, Temporal Evaluation & Guards

- [`crates/assist/src/gbnf.rs`](../../../crates/assist/src/gbnf.rs) (`compile_gbnf`) generates a per-turn GBNF locked to live tables, column types, closed English temporal terms, `lex::LexedTurn`-grounded numbers/phones/emails, and valid `do(op(...))` action signatures (`extra_actions` supported via `EXTRA_ACTIONS:`).
- **Temporal grammar** ([`crates/assist/src/temporal.rs`](../../../crates/assist/src/temporal.rs)): the model normalizes spans to closed temporal terms (`'day after tomorrow'`, `'last monday'`, `'monday morning'`, `'this month'`, `'past 7 days'`, `'overdue'`, `'christmas'`, `'now'`), and Rust computes exact instants/ranges against `VaultDoor::vault_now_iso`.
- **Mentions, provenance & dedupe** ([`crates/assist/src/turn.rs`](../../../crates/assist/src/turn.rs)): `about(...)` and `ref(...)` mentions resolve per target kind after decode via FTS + taxonomy aliases instead of pre-model handles. Exact duplicate `do` steps are collapsed, contradictory `remove_item` mutations for added items are rejected, numbers must trace back to the utterance/OCR (with `100` permitted), and empty time-bounded reads run the relaxation ladder to report the nearest real data.
- **Ambiguity & availability**: `ref(...)` resolving to multiple candidates (or overlapping write targets across kinds) renders a kind-labeled Choice card; duplicate-title creates offer `"Add to the existing one"` next to `"Create new"`; clock-time or part-of-day event queries return a yes/no availability verdict; grounded reads state their query header explicitly.
- **Savepoint errors & validation**: typed `CheckError` in [`crates/assist/src/check.rs`](../../../crates/assist/src/check.rs) and coherent query checks map domain validation errors without masking real causes.
- **Proposal cards**: Rust tracks missing required slots (`SAVEPOINT` dry-run -> `ready = true` Proposal Card, or `ready = false` with tappable pills/choices).

## Static Prefix & Hashes

- [`crates/assist/src/schema.rs`](../../../crates/assist/src/schema.rs) renders the compact `CREATE VIEW` + micro-card prefix pinned in `KV-Cartridge`; [`crates/assist/src/prompt.rs`](../../../crates/assist/src/prompt.rs) adds `EXTRA_ACTIONS:` when runtime actions differ.
- `PROTOCOL_HASH` hashes the invariant dialect & meta-protocol; `CATALOG_HASH` hashes the compile-time domain schema ([`crates/assist/build.rs`](../../../crates/assist/build.rs)).
  - Changing the protocol moves `PROTOCOL_HASH` and fails `cargo test -p centraid-assist -- suite::model_record`.
  - Changing domain actions/fields moves `CATALOG_HASH`; run `cargo xtask assist-drift` to inspect drift.

## Prompt-Injection Confinement

- [`crates/assist/src/escape.rs`](../../../crates/assist/src/escape.rs) (`vault_text`) breaks every control and user-defined special token of every pinned base model before vault or OCR text enters a prompt.
- `cargo test -p centraid-assist -- suite::injection` runs [`crates/assist/tests/suite/injection.rs`](../../../crates/assist/tests/suite/injection.rs).
