# `centraid-datagen` (v0)

Deterministic offline dataset generator for Centraid Assist (`Qwen3.5-0.8B` Meta-LoRA). Datasets are pure functions of `(git_commit, CATALOG_HASH, seed)` prepared for publication at immutable tags (`assist-data@vN`, with isolated `assist-heldout@vN`).

## Design

- **Direct Schema & Hybrid Dialect**: reads `AssistSchema`, `render_static_prefix`, `compile_gbnf`, and `PROTOCOL_HASH` / `CATALOG_HASH` directly from [`crates/assist`](../assist/README.md). Generates SQL `SELECT` queries, scalar expressions (`percent(...)`, `weekday(...)`, `free_at(...)`), and typed `do(op(...))` action invocations.
- **Contrastive & Meta-Schema Diversity**: generates contrastive read/write pairs, `about(...)` / `ref(...)` entity resolution examples, `GROUP BY` / `ORDER BY` / temporal contrasts, meta-schema mutations (`EXTRA_ACTIONS:`), synthetic PNG + OS OCR turns (`src/vision.rs`), and multi-turn `PREV:`/`FOCUS:`/`PENDING:`/`UNDO:` sessions.
- **3x Decision Token Weights** (`src/weights.rs`): emphasizes decision tokens (SQL verb/table/columns/aggregates, `do` op names, slot keys, enum values) over scaffolding tokens during LoRA training.
- **Deterministic Seeding & Two-Repo Output** (`src/rng.rs`, `src/lib.rs`, `src/synth.rs`): identical `(git_commit, CATALOG_HASH, seed)` produces byte-identical zstd-compressed JSONL across two isolated, ready-to-upload repo directories (`train-repo/` with `train.jsonl.zst`, `val.jsonl.zst`; and `heldout-repo/` with `test.jsonl.zst`). Vision PNGs are inlined as base64 `image_png` inside S10 rows so every split is self-contained.
- **Safety**: English-only, 100% synthetic, zero Locker secrets (all Locker prompts route to `open("locker.wall")`), and strict split isolation so held-out sets never overlap training worlds.

## Lineage & Verification

Every trained adapter stamps `dataset_tag`, `dataset_sha256`, `heldout_tag`, `trained_catalog_hash`, `protocol_hash`, `base_sha256`, `git_commit`, and `seed` into both its `.gguf` header and [`crates/assist/model.json`](../assist/model.json). Run `cargo xtask assist-drift` to check live `CATALOG_HASH` against the pinned adapter.

The offline generator includes the complete BPE vocabulary, merge ranks, normalizer, pre-tokenizer and special tokens from the upstream revision `2fc06364715b967f1860aea9cf38778875588b17`. The upstream tokenizer.json SHA-256 is `5f9e4d4901a92b997e463c1f46055088b6cca5ca61a6522d1b9f64c4bb81cb42`. The asset is distributed under the [upstream Apache 2.0 license](assets/LICENSE-Qwen). [Tokenizer source](https://huggingface.co/Qwen/Qwen3.5-0.8B/blob/2fc06364715b967f1860aea9cf38778875588b17/tokenizer.json)

Rebuild the offline vocabulary with `python3 crates/datagen/assets/pack_tokenizer.py tokenizer.json crates/datagen/assets/qwen-bpe.json.zst`. The packer checks the upstream digest before converting merge pairs to vocabulary IDs.
