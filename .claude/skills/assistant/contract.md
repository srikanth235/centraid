# The assistant: contract & protocol (v0)

The full specification is [`crates/assist/docs/SPEC.md`](../../../crates/assist/docs/SPEC.md).

## Composable Call IR

Every structured turn decodes into one of nine forms ([`crates/assist/src/ir.rs`](../../../crates/assist/src/ir.rs)):

- `do(op(k=v, ...))` — single or multi-step write intent (`$1`/`$2` backrefs) with depth-1 composable `find(...)` inside target slots. `note.edit` exposes item-level patches (`append`, `toggle_item`, `remove_item`) and `title`; whole-body replacement is never reachable from chat (editor only).
- `find(kind, k=v, ...)` — registers an `@s*` paginated working set (with optional `sort`/`limit` on transactions, `sort=upcoming` for next non-cancelled events, and `due_reconnect` on people; person records include `last_touch_at`, and photo searches include `caption`/`text` derivatives). `flow=outflow` ("spending") and `flow=inflow` ("income") share Home's `CASHFLOW_WINDOW` rules (posted transactions only, linked transfers excluded). Unknown `category` or `tag` filter values that match 0 rows report the real vault categories/tags instead of silent empty results. Document reads quote up to 3 intact markdown blocks via deterministic block extraction ([`crates/core/src/assist/doc_answer.rs`](../../../crates/core/src/assist/doc_answer.rs)), checklist notes answer remaining vs ticked items structurally, and event queries targeting an explicit clock time return a yes/no availability verdict.
- `more(@s1)` — next page of `@s1`.
- `calc(find(...)|@s1, sum|avg|count|max|min [, field])` — exact SQLite aggregate in 1 binder pass (returns up to 6 matching cards for `count`, and the winning record card for `max`/`min`).
- `math(expr)` — exact decimal arithmetic over grounded `@n`/`@m` handles (`+`, `-`, `*`, `/`, `%`) with step-by-step working, without touching the vault ([`crates/assist/src/math.rs`](../../../crates/assist/src/math.rs)).
- `open("locker.wall")` — deterministic navigation card (Rust owns title, copy, and `@screen.*` route).
- `chat()` / `chat(@s1)` / `chat(@e1)` / `chat(find(...))` — switches to stock base model streaming at `lora_scale = 0.0`, using native ChatML recent turns and splitting general open-chat prompts from vault/image-grounded prompts; single non-compose reads of documents and checklist notes route to deterministic answers before calling the model.
- `undo()` / `cancel()` — 1-token session control.

## Provenance GBNF & AST Guard

- [`crates/assist/src/grammar.rs`](../../../crates/assist/src/grammar.rs) generates a per-turn Provenance GBNF restricting every typed slot (`money`, `number`, `phone`, `email`, `entity_ref`, `set`) to live handles from `VALUES`, `ENTITIES`, and `STATE`:
  `@d*`, `@m*`, `@n*`, `@p*`, `@em*`, `@e*`, `[@e1,@e2]`, `@?*`, `@s*`, `@reply`, `$1`, `$2`. `math(...)` is only offered when grounded `@n`/`@m` handles are live.
- The recognizer loads embedded locale packs (`en`, `es`, `fr`, `de`, `hi`) from [`crates/assist/locales/`](../../../crates/assist/locales) for relative dates, plus bare `"at <hour>"` clock times, word durations (`"an hour"`, `"half an hour"`), and `"last night"` (mapped to the wake day for `sleep_min`); replies stay English in v0.
- A name several records share (`@?*`) never fails a lookup: `find(task, id=@?1)` searches that kind for the shared word, and a list (`id=[@e1,@e2]`) reads exactly the records named. In a write, overlapping same-kind sibling candidates—or a non-exact target when an exact title was named—always surface a Choice card, and `chat(@eN)` asks for clarification under the same exact-title mismatch.
- "Due today" reads every open reminder due by the end of today, overdue ones included and the latest due first; the starter card counts with the same statement. Date-only `event.edit` and `task.edit` preserve an existing wall-clock time, while `duration_min` without a wall-clock start time refuses with `NeedsTime`.
- An answer names records in plain words ("due yesterday", "18 Dec 2026, 18:00") through [`crates/core/src/assist/said.rs`](../../../crates/core/src/assist/said.rs) and [`crates/core/src/assist/changes.rs`](../../../crates/core/src/assist/changes.rs) (skipping internal `timing`/`due_timing` fields); savepoint/validator errors and contradictory query date ranges (`check_query_coherence`) are mapped through [`crates/assist/src/check.rs`](../../../crates/assist/src/check.rs) so raw validator text or ISO bounds never reach the member.
- Mid-stream decision `beam=2` (branching at any low-margin decision token `prob < 0.85` via sequence-state checkpoint), `AstGuard`, and post-parse turn guards enforce: full-step write op comparison under `0.65`, confirmation ask for destructive writes under `0.80` or over an earlier `@s*` set when nothing is grounded, solo-only `entity.empty_trash`, and holding `@s*` reuse when a fresh grounded date is unused; Locker reads/writes, nesting depth > 1, self-referential transfers (`from == to`), deleted entities, and duplicate numeric handle reuse are rejected.
- Rust computes `missing = required \ bound`: every proposed write renders the unified interactive Proposal Card (`ready = true` after `SAVEPOINT` dry-run, or `ready = false` with tappable filled/missing pills and quick-tap choices, supporting both chip payloads and direct `field_name=slot_spec=value` selections).

## Full Static Catalog & Hashes

- [`crates/assist/src/manifest.rs`](../../../crates/assist/src/manifest.rs) compiles **100% of domain actions, reads, and guides** into compact micro-cards from [`crates/domain`](../../../crates/domain/src/lib.rs) semantic types (`SemanticType`, `field_label`, `slot_prompt`). All 110 tools are pinned once inside the static system prefix (`KV-Cartridge`), while [`ground::prompt`](../../../crates/assist/src/ground/prompt.rs) emits `EXTRA_TOOLS:` only when a runtime catalog differs from the compiled snapshot.
- `PROTOCOL_HASH` hashes the invariant meta-protocol; `CATALOG_HASH` hashes the compile-time domain schema.
  - Changing the meta-protocol moves `PROTOCOL_HASH` and fails `cargo test -p centraid-assist -- suite::model_record`.
  - Changing domain actions/fields moves `CATALOG_HASH` only; run `cargo xtask assist-drift` to inspect drift (zero-retrain meta-LoRA remains valid without forcing an immediate retrain).

## Prompt-Injection Confinement

- [`crates/assist/src/escape.rs`](../../../crates/assist/src/escape.rs) (`vault_text`) breaks every control and user-defined special token of every pinned base model before vault or OCR text enters a prompt.
- `cargo test -p centraid-assist -- suite::injection` runs [`crates/assist/tests/suite/injection.rs`](../../../crates/assist/tests/suite/injection.rs).
