# The assistant: contract & protocol (v0)

The full specification is [`crates/assist/docs/SPEC.md`](../../../crates/assist/docs/SPEC.md).

## Unified Partial IR

Every structured turn decodes ~14 tokens into one of four forms ([`crates/assist/src/ir.rs`](../../../crates/assist/src/ir.rs)):

- `act [op(k=v, ...); ...]` — write intent; supports `$1`, `$2` chain references; all fields are optional in grammar so partial intents never fail decoding.
- `query [...]` — read/aggregate intent; supports `within=@s*`, `exclude=@e*|@s*`, `page`, and `aggregate`.
- `guide id route=@screen.*` — deterministic navigation card (including all Locker operations via `guide locker.* route=@screen.locker`).
- `chat(?context=@s*|@e*)` — switches to stock `Qwen3.5-0.8B` streaming at `lora_scale = 0.0`, optionally grounded on `@s*` or `@e*`.

## Provenance GBNF & AST Guard

- [`crates/assist/src/grammar.rs`](../../../crates/assist/src/grammar.rs) generates a per-turn Provenance GBNF restricting every typed slot (`money`, `number`, `phone`, `email`, `entity_ref`, `set`) to live handles from `VALUES`, `ENTITIES`, and `STATE`:
  `@d*`, `@m*`, `@n*`, `@p*`, `@em*`, `@e*`, `[@e1,@e2]`, `@?*`, `@s*`, `@reply1`, `$1`, `$2`.
- Conditional `beam=2` (when decision probability `< 0.85`) and the AST Guard block self-referential transfers (`from == to`) and duplicate numeric handle reuse.
- Rust computes `missing = required \ bound`: complete bindings enter SQLite `SAVEPOINT` dry-run; missing required slots or `@?*` homonym groups emit `PendingDraft` + Quick-Tap `AssistChip`s.

## Compact Micro-Cards & Hashes

- [`crates/assist/src/manifest.rs`](../../../crates/assist/src/manifest.rs) derives compact micro-cards directly from [`crates/domain`](../../../crates/domain/src/lib.rs):
  `op(req:type, ?opt:enum[a|b(cue)]) // 5-word gloss`.
- Top-10 candidates per turn are selected by BM25 + `embed_tokens`-SIF + sibling closure.
- `PROTOCOL_HASH` hashes the invariant meta-protocol; `CATALOG_HASH` hashes the compile-time domain schema.
  - Changing the meta-protocol moves `PROTOCOL_HASH` and fails `cargo test -p centraid-assist -- suite::model_record`.
  - Changing domain actions/fields moves `CATALOG_HASH` only; run `cargo xtask assist-drift` to inspect drift (zero-retrain meta-LoRA remains valid without forcing an immediate retrain).

## Prompt-Injection Confinement

- [`crates/assist/src/escape.rs`](../../../crates/assist/src/escape.rs) (`vault_text`) breaks every control and user-defined special token of every pinned base model before vault or OCR text enters a prompt.
- `cargo test -p centraid-assist -- suite::injection` runs [`crates/assist/tests/suite/injection.rs`](../../../crates/assist/tests/suite/injection.rs).
