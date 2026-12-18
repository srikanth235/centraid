# The assistant: training data (`crates/datagen`) (v0)

[`crates/datagen`](../../../crates/datagen/README.md) is the deterministic offline Rust dataset generator for Centraid Assist. Datasets are reproducible outputs of `(git_commit, CATALOG_HASH, seed)` prepared for publication at immutable tags (`assist-data@vN`, with isolated `assist-heldout@vN`).

## What a Dataset Teaches

- **Hybrid SQL `SELECT` & `do(...)`**: every example renders against live [`AssistSchema`](../../../crates/assist/src/schema.rs) views and action micro-cards (`SELECT` queries, scalar expressions `percent`/`weekday`/`free_at`, `about(...)`/`ref(...)` mentions, closed temporal phrases, and `do(op(...))` calls), verified offline via `parse_statement -> validate_statement -> compile_gbnf -> gbnf_accepts`.
- **Contrastive Pairs**: minimal pairs differing in tense, temporal window, aggregate (`sum`/`avg`/`count`/`min`/`max`), grouping (`GROUP BY`/`ORDER BY`), or kind disambiguation.
- **Meta-Schema Mutations**: renames ops, fields, and enums in `EXTRA_ACTIONS:` episodes so the `Q4_0` Meta-LoRA reads micro-cards at inference time.
- **Synthetic Vision + OCR Turns** (`crates/datagen/src/vision.rs`): synthetic receipts, tickets, and note cards paired with OS `ocr_lines` for V2A and VQA turns.
- **Multi-Turn Follow-ups (`S12`)**: `PREV:` statement rewrites, `FOCUS:` referents (`ref(it)`), `(SELECT id FROM ...)` bulk writes, `more(1)`, `undo()`, and `cancel()`.
- The generator emits two ready-to-upload repo directories (`train-repo/` with `train.jsonl.zst`, `val.jsonl.zst`; and `heldout-repo/` with `test.jsonl.zst`). Image rows carry the PNG inline (`image_png`) and a single multimodal slot.
- **3x Decision Token Weights** (`crates/datagen/src/weights.rs`): emphasizes SQL verbs/tables/columns, `do` op names, slot keys, and enum values in the training loss.

## Drift & Safety

- Run `cargo xtask assist-drift` after changing [`crates/domain`](../../../crates/domain/src/lib.rs) actions or fields to see whether `CATALOG_HASH` moved relative to the pinned adapter's `trained_catalog_hash`.
- All data is English-only and 100% synthetic. Locker secrets never appear; Locker intents target `open("locker.wall")` (or `open("locker.*")`). Held-out worlds (`assist-heldout@vN`) stay strictly isolated from training worlds ([safety.md](safety.md)).
