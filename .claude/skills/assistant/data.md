# The assistant: training data (`crates/datagen`) (v0)

[`crates/datagen`](../../../crates/datagen/README.md) is the deterministic offline Rust dataset generator for Centraid Assist v0. There is no `data.json` pin or `nativetools` dependency; datasets are reproducible outputs of `(git_commit, CATALOG_HASH, seed)` prepared for publication at immutable tags (`assist-data@vN`, with isolated `assist-heldout@vN`).

## What a Dataset Teaches

- **Unified Partial IR & Provenance Handles**: every example renders against live micro-cards from [`crates/assist/src/manifest.rs`](../../../crates/assist/src/manifest.rs) and pointer-only handles (`@d*`, `@m*`, `@n*`, `@p*`, `@em*`, `@e*`, `@?*`, `@s*`, `@p0`, `@u0`, `@reply1`).
- **Contrastive Pairs**: minimal pairs differing in a single constraint, referent, or ambiguity state (exact vs `@?*` homonym).
- **40% Meta-Schema Randomization**: renames ops, fields, and enums in 40% of training episodes so the `Q4_0` Meta-LoRA reads micro-cards at inference time instead of memorizing fixed schemas (enabling zero-retrain schema mutations).
- **15% Synthetic Vision + OCR Turns** (`crates/datagen/src/vision.rs`): synthetic receipts, flyers, and notes paired with OS `ocr_lines` for V2A and VQA turns.
- **Multi-Turn Working Sets (`S12`)**: `@s*` pagination, `within=@s*` narrowing, `exclude=@e*` filtering, `@p0` in-place revision/retraction, and `@u0` undo.
- The generator emits blind `*.inputs.jsonl` files alongside labelled training records. Image rows carry the PNG and a single multimodal slot. The trainer expands that slot using the pinned image processor.
- **3x Decision Token Weights** (`crates/datagen/src/weights.rs`): emphasizes IR form, op names, slot keys, pointer handles, and enum values in the training loss.

## Drift & Safety

- Run `cargo xtask assist-drift` after changing [`crates/domain`](../../../crates/domain/src/lib.rs) actions or fields to see whether `CATALOG_HASH` moved relative to the pinned adapter's `trained_catalog_hash`.
- All data is English-only and 100% synthetic. Locker secrets never appear; Locker intents target `guide locker.* route=@screen.locker`. Held-out worlds (`assist-heldout@vN`) stay strictly isolated from training worlds ([safety.md](safety.md)).
