# The assistant: training data (`crates/datagen`) (v0)

[`crates/datagen`](../../../crates/datagen/README.md) is the deterministic offline Rust dataset generator for Centraid Assist v0. There is no `data.json` pin or `nativetools` dependency; datasets are reproducible outputs of `(git_commit, CATALOG_HASH, seed)` prepared for publication at immutable tags (`assist-data@vN`, with isolated `assist-heldout@vN`).

## What a Dataset Teaches

- **Composable Call IR & Provenance Handles**: every example renders against live micro-cards from [`crates/assist/src/manifest.rs`](../../../crates/assist/src/manifest.rs) and pointer-only handles (`@d*`, `@m*`, `@n*`, `@p*`, `@em*`, `@e*`, `@?*`, `@s*`, `@reply`, `$1`, `$2`), verified offline via `parse_ir -> AstGuard -> GBNF -> SQLite SAVEPOINT`.
- **Contrastive Pairs**: minimal pairs differing in a single constraint, referent, or ambiguity state (exact vs `@?*` homonym).
- **40% Meta-Schema Randomization**: renames ops, fields, and enums in 40% of training episodes so the `Q4_0` Meta-LoRA reads micro-cards at inference time instead of memorizing fixed schemas (enabling zero-retrain schema mutations).
- **Synthetic Vision + OCR Turns** (`crates/datagen/src/vision.rs`): ~800 noisy synthetic receipts, tickets, and note cards paired with OS `ocr_lines` for V2A and VQA turns.
- **Multi-Turn Working Sets (`S12`)**: composable `find(...)` inside `do(...)`/`calc(...)`/`chat(...)`, `more(@s1)` pagination, unified Proposal Card edits, `undo()`, and `cancel()`.
- The generator emits two ready-to-upload repo directories (`train-repo/` with `train.jsonl.zst`, `val.jsonl.zst`, `val.inputs.jsonl.zst`, `manifest.json`; and `heldout-repo/` with `test.jsonl.zst`, `test.inputs.jsonl.zst`, `manifest.json`). Image rows carry the PNG inline (`image_png`) and a single multimodal slot. The trainer expands that slot using the pinned image processor.
- **3x Decision Token Weights** (`crates/datagen/src/weights.rs`): emphasizes IR form, op names, slot keys, pointer handles, and enum values in the training loss.

## Drift & Safety

- Run `cargo xtask assist-drift` after changing [`crates/domain`](../../../crates/domain/src/lib.rs) actions or fields to see whether `CATALOG_HASH` moved relative to the pinned adapter's `trained_catalog_hash`. Apply the [drift decision table](model.md#reading-assist-drift) before considering a training run.
- All data is English-only and 100% synthetic. Locker secrets never appear; Locker intents target `open("locker.wall")` (or `open("locker.*")`). Held-out worlds (`assist-heldout@vN`) stay strictly isolated from training worlds ([safety.md](safety.md)).
