# Changing the tool contract or the prompt

The contract is what the model reads and writes: eight tools (`find`, `compute`, `create`, `edit`, `do`, `answer`, `ask`, `decline`), the kind card, the system turn, the think format and the markers around them. It lives in [`crates/assist/src/native/`](../../../crates/assist/src/native/) (`prompt.rs`, `meta.rs`, `think.rs`, `grammar.rs`, `identity.rs`, `legacy.rs`) and [`escape.rs`](../../../crates/assist/src/escape.rs). The prose is [`SPEC.md`](../../../crates/assist/docs/SPEC.md) and [`CONTRACT_V3.md`](../../../crates/assist/docs/CONTRACT_V3.md). Update them in the same change. The two doors every app is reached through, and what is generated from the manifests, are in [app-plane](../change/app-plane.md).

## What is generated, never hand-edited

- Kinds, fields and links are the model's kinds in [`crates/domain/src/chat.rs`](../../../crates/domain/src/chat.rs). Actions are `ACTIONS` in `crates/domain` ([app-plane](../change/app-plane.md) §4): an action that is `Direct` says one verb of `verbs.json` on its chat kinds, with the names its input fields are said under. [`crates/assist/build.rs`](../../../crates/assist/build.rs) turns both into `Kind`, `Verb`, `ACTIONS`, `KINDS` and `VERBS` at build time. `meta.rs` holds no kind or verb row. A screen, a read or a room is never an input, so a screen change cannot move `tools_hash`.
- The census lists declared actions, not proof of runtime reachability. Assist emits only routes its planner can ground with supported inputs and a faithful inverse; it currently omits event guest and recurrence-exception edits, reminder and snooze edits, version restores, transaction splits, photo-place edits, structural container/album/tag edits, generic entity moves, account deletion/restoration and checkpoint logging, and Locker field-specific direct edits. Owner-gated Locker actions remain subject to their existing authority checks.
- A verb is live when a direct action of a writable kind backs it, or the runtime owns it (`undo`). The build fails on a verb [`verbs.json`](../../../contracts/assist/verbs.json) does not declare, and on two actions that say the same `(verb, kind, qualifier)`.
- [`contracts/assist/export/`](../../../contracts/assist/export/README.md) is written by `nativetools export`. Regenerate it, do not edit it:

```sh
cargo run -p centraid-nativetools --bin nativetools -- export contracts/assist/export
```

## What moves with a change

1. **The export.** `crates/nativetools/tests/export_fixture.rs` renders the export to a scratch directory and diffs every file. It prints the regenerate command and the first differing line.
2. **The census.** [`catalog-census.csv`](../../../contracts/assist/catalog-census.csv) has one row per action and how chat reaches it (`direct:<verb>` or `handoff:<reason>`). `crates/domain/tests/census.rs` holds it to `ACTIONS`; regenerate it with `cargo run -p centraid-domain --bin export-census > contracts/assist/catalog-census.csv`.
3. **The pin.** `tools_hash` and `prompt_hash` in the model record are BLAKE3 hashes over the pinned mode's tools block, its kind card in `USD`, the identity markers and the escape rule. Change any of that text and `model-record` fails until the record is rewritten with `cargo xtask model-pin`. An adapter made against the old hashes is never used, and the stock model answers. So a contract change that reaches the hashed text means a new adapter. See [model.md](./model.md) and [training.md](./training.md).
4. **Tools modes.** The phone and the eval run the mode named in the record. The `s2` signatures are a frozen constant. The `sig` tools derive from `tools()`. `Flags::default()` is `sig`, and `crates/datagen` renders with it. `model-pin` takes the mode the model learned as `--tools-mode`. [`crates/assist/data.json`](../../../crates/assist/data.json) pins the data version with the mode and hashes it was rendered for, and the `data-pin` rule of `cargo xtask rules` fails when the runtime's hashes for that mode differ from the pin. The pin and the model record are separate: a new data version does not move the record, and a new adapter does not move the pin.
5. **The grammar.** `crates/assist/src/native/grammar.rs` builds the think grammar from the catalog and the prompt, per mode. `crates/assist/tests/constrained_output.rs` holds it. `crates/assist/src/native/legacy.rs` renames the tool names the shipped model wrote, so keep it while that model is pinned.
6. **The think and the renderer.** `compile_think` must give back every reference call. `crates/nativetools/tests/golden_v3.json` holds the call shapes, and `crates/assist/tests/transcript_golden.rs` pins the renderer byte for byte. A format change fails them on purpose.
7. **The data.** [`crates/datagen/src/catalog.rs`](../../../crates/datagen/src/catalog.rs) reads the runtime. A runtime verb it does not classify fails `Catalog::build`. Its hash goes in every data version's manifest with the contract block, so a data version made before the change is stale. A change that moves the tools' hashes fails the `data-pin` rule until you publish a new data version and update `crates/assist/data.json`, or mark the pin stale with a level (`wording`, `shape`, `behaviour`, `coverage`) and `at`, the runtime's hashes, after running `datagen drift --in <version dir>`, which says the level. A stale mark covers only the contract it was made at: a later change fails the rule again. See [data.md](./data.md).
8. **The eval.** A set whose gold predates the runtime fails the replay precondition and scores nothing. See [eval.md](./eval.md).
9. **What the member reads.** Cards map in [`native_turn/cards.rs`](../../../crates/assist/src/native_turn/cards.rs). Sentences are keys in [`copy/chat.json`](../../../copy/chat.json). There is not yet a dedicated integration test for the mapped write line-to-row behavior.
10. **The vault side.** A new kind, column or command starts in the vault, not here. Follow [vault-model](../change/vault-model.md) first.

## Prompt text and vault text

- Vault text enters the prompt escaped, with special tokens broken by a zero-width space. One site unescapes, on the model's own words, before the call is parsed. `crates/assist/tests/unescape_guard.rs` fails when a second site appears. The gate step `prompt-injection` runs `tests/injection.rs`.
- The system turn is built in `native/prompt.rs` from the date, the member's name, the kind card, the directory and the escape rule.

## Run

- `cargo test -p centraid-assist -p centraid-nativetools -p centraid-datagen -p centraid-assist-eval`.
- The gate profile `pr` runs `model-record` and `prompt-injection` beside the workspace tests.
