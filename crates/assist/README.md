# `centraid-assist` — the on-device assistant plane (v0)

Centraid is local-first and visual-first: the assistant runs on the phone (`Qwen3.5-0.8B` via [`crates/assist-llama`](../assist-llama/src/lib.rs)) over a unified `(base, mmproj, adapter)` bundle pinned in [`model.json`](model.json). Every write previews inside a real SQLite `SAVEPOINT` and parks behind a confirm card until the member taps `[Confirm]`.

This crate is the pure-Rust compiler and runtime plane. It holds no SQLite connection and no llama.cpp bindings:
- The vault integration lives in [`crates/core/src/assist/mod.rs`](../core/src/assist/mod.rs) (`Request::Assist`, [`assist.proto`](../api-proto/proto/centraid/core/v1/assist.proto)).
- The inference backend implements [`Model`](src/model.rs) in [`crates/assist-llama`](../assist-llama/src/lib.rs).
- The full architecture specification is [`docs/SPEC.md`](docs/SPEC.md).

## Modules

| Module | Responsibility |
| --- | --- |
| [`manifest`](src/manifest.rs) | Build-derived catalog (`ActionCard`, `ReadCard`, `GuideCard`), `PROTOCOL_HASH` (invariant dialect & meta-protocol), and `CATALOG_HASH` (compile-time domain schema from `crates/domain`). |
| [`schema`](src/schema.rs) | Logical SQL view schema (`AssistSchema`) derived from `crates/domain` [`KINDS`](../domain/src/chat.rs), action micro-cards (`op(req:type, ?opt:enum)`), `CREATE VIEW` prefix rendering, and zero-retrain `EXTRA_TOOLS:` extensions. |
| [`ast`](src/ast.rs), [`parse`](src/parse.rs) | Typed AST (`Statement`: `Select`, `Do`, `More`, `Open`, `Chat`, `Undo`, `Cancel`), recursive-descent parser, and schema/provenance validator (`validate_statement`). |
| [`gbnf`](src/gbnf.rs) | Dynamic constrained-decode GBNF compiler (`compile_gbnf`) locked to `AssistSchema` columns, temporal grammar, `lex`-extracted numbers/phones/emails, and `do(op(...))` action signatures. |
| [`lex`](src/lex.rs), [`temporal`](src/temporal.rs) | Deterministic post-decode number/phone/email provenance extractor (`LexedTurn`) and closed English temporal grammar (`TemporalSpec` + clock-exact evaluator `EvaluatedTemporal`). |
| [`math`](src/math.rs), [`check`](src/check.rs) | Exact decimal arithmetic (`percent(a, b)` and arithmetic expressions) and typed `CheckError` mapping so raw validator errors never reach the member. |
| [`exec`](src/exec.rs), [`ground`](src/ground.rs) | Lowered execution IR (`QueryCall`, `ActionStep`, `SlotValue`) passed across `VaultDoor` and bounded hint/entity types (`CeixHit`, `AmbiguousGroup`, `ScreenFocus`). |
| [`prompt`](src/prompt.rs), [`escape`](src/escape.rs) | Static prefix + bounded dynamic prompt rendering (`TODAY`, `PREV`, `FOCUS`, `PENDING`, `UNDO`, `HINTS`, `EXTRA_ACTIONS`, `OCR`), protected by zero-width special-token escaping (`vault_text`). |
| [`state`](src/state.rs) | `O(1)` `SESSION_STATE`: unified active `Proposal`, last undo, paginated working sets `@s*` (predicates, sort, count, keyset cursor, up to 1,000 IDs), `FOCUS` entity, previous statement, 2-turn image retention, and last-2-turns window. |
| [`turn`](src/turn.rs) | Turn pipeline (`VaultDoor` trait, `TurnOutcome`, decision-margin checks, `ref(...)`/`about(...)` entity resolution, relaxation ladder on empty reads, relative `shift=interval` resolution, and `SAVEPOINT` previews). |
| [`bundle`](src/bundle.rs) | Unified bundle manifest (`ModelManifest`, `BundleSpec`, `AssetPin`, `AdapterLineage`, `GgufLineageHeader`) and pure digest-diff planner (`plan_bundle_transition`). |
| [`model`](src/model.rs), [`host`](src/host.rs) | Engine-agnostic `Model` trait (KV-Cartridge static prefix, dynamic `lora_scale`, grammar, alternate branching, cancel polling) and `ModelHost` lifecycle slot. |
| [`result`](src/result.rs), [`suggest`](src/suggest.rs) | Result cards (`Card`), headers, and deterministic starter suggestions. |

## Security and Runtime Invariants

| Invariant | Enforcement |
| --- | --- |
| No SQL in `crates/assist` | `sql-confinement` scans this crate; model-emitted SQL views parse into [`ast::Statement`](src/ast.rs) and cross `VaultDoor` as typed [`exec::QueryCall`](src/exec.rs). |
| No writes without member confirmation | `act` runs real domain handlers inside `SAVEPOINT assist_preview` to capture diffs, validation errors, pre-image digests, and undo actions, then rolls back until `AssistConfirmRequest`. |
| Locker isolation | Locker secrets never enter `CEIX`, prompts, or chat transcripts; all Locker requests route to `open("locker.wall")`. |
| Prompt-injection confinement | `tests/suite/injection.rs` and `tests/suite/model_record.rs` verify `escape::vault_text` breaks every special token of every pinned bundle in [`model.json`](model.json). |
| Cadence-agnostic bundle pinning | `tests/suite/model_record.rs` verifies `protocol_hash == PROTOCOL_HASH`, commit-pinned Hugging Face URLs, valid SHA-256 digests, and `AdapterLineage` consistency. |

## Commands

- `cargo xtask assist-drift` — compare live `PROTOCOL_HASH` and `CATALOG_HASH` against [`model.json`](model.json).
- `cargo xtask model-pin --url ... --file ... [--mmproj-url ... --mmproj-file ...] [--adapter-url ... --adapter-file ...]` — compute digests, tokenizer special tokens, and embedded GGUF lineage, validate against `PROTOCOL_HASH`, and write [`model.json`](model.json).
- `cargo test -p centraid-assist -- suite::model_record` — run the model-record suite.
- `cargo test -p centraid-assist -- suite::injection` — run the prompt-injection suite.
