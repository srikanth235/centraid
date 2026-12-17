# The assistant: contract & protocol (v0)

The full specification is [`crates/assist/docs/SPEC.md`](../../../crates/assist/docs/SPEC.md).

## Composable Call IR

Every structured turn decodes into one of eight forms ([`crates/assist/src/ir.rs`](../../../crates/assist/src/ir.rs)):

- `do(op(k=v, ...))` — single or multi-step write intent (`$1`/`$2` backrefs) with depth-1 composable `find(...)` inside target slots.
- `find(kind, k=v, ...)` — registers an `@s*` paginated working set.
- `more(@s1)` — next page of `@s1`.
- `calc(find(...)|@s1, sum|avg|count [, field])` — exact SQLite aggregate in 1 binder pass (and returns up to 6 matching cards for `count`).
- `open("locker.wall")` — Rust supplies the guide title, copy and route. Recognized text requests can also return a [Locker guide](locker.md) before decoding.
- `chat()` / `chat(@s1)` / `chat(@e1)` / `chat(find(...))` — switches to stock `Qwen3.5-0.8B` streaming at `lora_scale = 0.0`, using native ChatML recent turns and splitting general open-chat prompts from vault/image-grounded prompts.
- `undo()` / `cancel()` — session control.

## Provenance GBNF & AST Guard

- [`crates/assist/src/grammar.rs`](../../../crates/assist/src/grammar.rs) generates a per-turn Provenance GBNF restricting every typed slot (`money`, `number`, `phone`, `email`, `entity_ref`, `set`) to live handles from `VALUES`, `ENTITIES`, and `STATE`:
  `@d*`, `@m*`, `@n*`, `@p*`, `@em*`, `@e*`, `[@e1,@e2]`, `@?*`, `@s*`, `@reply`, `$1`, `$2`.
- A name several records share (`@?*`) never fails a lookup: `find(task, id=@?1)` searches that kind for the shared word, and a list (`id=[@e1,@e2]`) reads exactly the records named. In a change it asks which one was meant.
- "Due today" reads every open reminder due by the end of today, overdue ones included and the latest due first; the starter card counts with the same statement. A change to what is due today stays on today's.
- An answer names records in plain words ("due yesterday", "-$24.00, Tue 8 Dec") through [`crates/core/src/assist/said.rs`](../../../crates/core/src/assist/said.rs); the model reads the stored facts.
- [Decoding](../../../crates/assist-llama/src/generate.rs) checkpoints the lowest qualifying decision probability outside a quoted string. Below 0.85 the [turn](../../../crates/assist/src/turn.rs) requests an alternate if available (`beam=2`). The [parser and AstGuard](../../../crates/assist/src/ir.rs) enforce the Locker boundary, depth-one limit, distinct transfer endpoints, live references and numeric handle rules independently of the score.
- Rust computes `missing = required \ bound`: every proposed write renders the unified interactive Proposal Card (`ready = true` after `SAVEPOINT` dry-run, or `ready = false` with tappable filled/missing pills and quick-tap choices).

## Full Static Catalog & Hashes

- [`crates/assist/src/manifest.rs`](../../../crates/assist/src/manifest.rs) compiles the assistant catalogue of actions, reads and guides into compact micro-cards from [`crates/domain`](../../../crates/domain/src/lib.rs) semantic types (`SemanticType`, `field_label`, `slot_prompt`). Compiled tools are pinned once inside the static system prefix (`KV-Cartridge`), while [`ground::prompt`](../../../crates/assist/src/ground/prompt.rs) emits `EXTRA_TOOLS:` only when a runtime catalog differs from the compiled snapshot.
- `PROTOCOL_HASH` hashes the invariant meta-protocol; `CATALOG_HASH` hashes the compile-time domain schema.
  - Changing the meta-protocol moves `PROTOCOL_HASH` and fails `cargo test -p centraid-assist --test suite model_record::`.
  - A change to the public catalogue can change `CATALOG_HASH` without changing the protocol. Run `cargo xtask assist-drift` and follow the [compatibility rules](model.md#reading-assist-drift).

## Prompt-Injection Confinement

- [`crates/assist/src/escape.rs`](../../../crates/assist/src/escape.rs) (`vault_text`) breaks every control and user-defined special token of every pinned base model before vault or OCR text enters a prompt.
- `cargo test -p centraid-assist --test suite injection::` runs [`crates/assist/tests/suite/injection.rs`](../../../crates/assist/tests/suite/injection.rs).
