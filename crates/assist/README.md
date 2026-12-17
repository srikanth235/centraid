# `centraid-assist` — the on-device assistant plane (v0)

Centraid is local-first and visual-first: the assistant runs on the phone (`Qwen3.5-0.8B` via [`crates/assist-llama`](../assist-llama/src/lib.rs)) over a unified `(base, mmproj, adapter)` bundle pinned in [`model.json`](model.json). Every write previews inside a real SQLite `SAVEPOINT` and parks behind a confirm card until the member taps `[Confirm]`.

This crate is the pure-Rust compiler and runtime plane. It holds no SQLite connection and no llama.cpp bindings:
- The vault integration lives in [`crates/core/src/assist/mod.rs`](../core/src/assist/mod.rs) (`Request::Assist`, [`assist.proto`](../api-proto/proto/centraid/core/v1/assist.proto)).
- The inference backend implements [`Model`](src/model.rs) in [`crates/assist-llama`](../assist-llama/src/lib.rs).
- The full v0 architecture specification is [`docs/SPEC.md`](docs/SPEC.md).

## Modules

| Module | Responsibility |
| --- | --- |
| [`manifest`](src/manifest.rs) | Build-derived full compact micro-cards (`op(req:type, ?opt:E1)`), `PROTOCOL_HASH` (invariant meta-protocol), `CATALOG_HASH` (compile-time domain schema from `crates/domain`), and full-catalog `KV-Cartridge` prefix + `EXTRA_TOOLS:` schema-delta rendering. |
| [`ground`](src/ground/mod.rs) | English-only deterministic pre-grounder (`extract.rs`, `prompt.rs`) over verbatim user text and OS OCR lines (`ocr_lines`): resolves pointer-only handles (`@d*` dates vs `tz` + `@d0`, including time+day composition, part-of-day/weekend windows, and `next <weekday>`, `@m*` money, `@n*` numbers, `@p*` phones, `@em*` emails, `@e*` entities, `@?*` homonym groups, `[#1..#6]` ordinals, `[EXACT]`, `[LAST_COMMITTED]`, `[DELETED]`). |
| [`grammar`](src/grammar.rs) | Full-catalog Provenance GBNF generator restricting every typed slot (`money`, `number`, `phone`, `email`, `entity_ref`, `set`) to live handles from `VALUES`, `ENTITIES`, and `STATE`, and gating bare Step-1 child ops without a parent handle. |
| [`ir`](src/ir.rs) | Composable Call IR parser (`do(...)`, `find(...)`, `more(@s*)`, `calc(...)`, `math(...)`, `open("...")`, `chat(...)`, `undo()`, `cancel()`), `AstGuard` (blocks Locker reads/writes, nesting > 1, `from == to`, deleted entities, and duplicate numeric handle reuse), and partial slot resolver (`missing = required \ bound`). |
| [`math`](src/math.rs), [`check`](src/check.rs) | Exact decimal arithmetic over grounded `@n`/`@m` handles with step-by-step output, and typed `CheckError` mapping so raw validator text never reaches the member. |
| [`state`](src/state.rs) | `O(1)` `SESSION_STATE`: unified active `Proposal`, last undo, paginated working sets `@s*` (SQL predicate + sort + count + keyset cursor + up to 1,000 16-byte IDs), `@d0`, `@reply`, 2-turn image retention, and last-2-turns window. |
| [`turn`](src/turn.rs) | Turn orchestrator (`VaultDoor` trait, `TurnOutcome`, 0-ms Proposal pill edits and `[Show more]` pagination, `lora_scale = 1.0` for structured turns vs `lora_scale = 0.0` for `chat`). |
| [`bundle`](src/bundle.rs) | Cadence-agnostic unified bundle manifest (`ModelManifest`, `BundleSpec`, `AssetPin`, `AdapterLineage`, `GgufLineageHeader`) and pure digest-diff planner (`plan_bundle_transition`). |
| [`escape`](src/escape.rs) | Zero-width prompt-injection confinement (`vault_text`) breaking every control and user-defined special token of every pinned base model before vault or OCR text enters a prompt. |
| [`model`](src/model.rs), [`host`](src/host.rs) | Engine-agnostic `Model` trait (KV-Cartridge static prefix, dynamic `lora_scale`, grammar, beam/cancel polling) and `ModelHost` lifecycle slot. |
| [`result`](src/result.rs), [`suggest`](src/suggest.rs) | Result cards (`Card`) and deterministic starter suggestions. |

## Security and Runtime Invariants

| Invariant | Enforcement |
| --- | --- |
| No SQL in `crates/assist` | `sql-confinement` scans this crate; all vault reads and `SAVEPOINT` dry-runs cross `TurnDoor`. |
| No writes without member confirmation | `act` runs real domain handlers inside `SAVEPOINT assist_preview` to capture diffs, validation errors, pre-image digests, and undo actions, then rolls back until `AssistConfirmRequest`. |
| Locker isolation | Locker secrets never enter `CEIX`, prompts, or chat transcripts; all Locker requests route to `guide locker.* route=@screen.locker`. |
| Prompt-injection confinement | `tests/suite/injection.rs` and `tests/suite/model_record.rs` verify `escape::vault_text` breaks every special token of every pinned bundle in [`model.json`](model.json). |
| Cadence-agnostic bundle pinning | `tests/suite/model_record.rs` verifies `protocol_hash == PROTOCOL_HASH`, commit-pinned Hugging Face URLs, valid SHA-256 digests, and `AdapterLineage` consistency. |

## Commands

- `cargo xtask assist-drift` — compare live `PROTOCOL_HASH` and `CATALOG_HASH` against [`model.json`](model.json).
- `cargo xtask model-pin --url ... --file ... [--mmproj-url ... --mmproj-file ...] [--adapter-url ... --adapter-file ...]` — compute digests, tokenizer special tokens, and embedded GGUF lineage, validate against `PROTOCOL_HASH`, and write [`model.json`](model.json).
- `cargo test -p centraid-assist -- suite::model_record` — run the model-record suite.
- `cargo test -p centraid-assist -- suite::injection` — run the prompt-injection suite.
