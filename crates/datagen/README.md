# `centraid-datagen` (v0)

Deterministic offline dataset generator for Centraid Assist v0 (`Qwen3.5-0.8B` Meta-LoRA). Datasets are pure functions of `(git_commit, CATALOG_HASH, seed)` published at immutable tags (`assist-data@vN`, with isolated `assist-heldout@vN`).

## Design

- **No legacy `nativetools` or `CONTRACT_V3`**: reads live micro-cards and `PROTOCOL_HASH` / `CATALOG_HASH` directly from [`crates/assist`](../assist/README.md) (`centraid_assist::manifest`).
- **Contrastive & Meta-Schema Diversity**: generates contrastive pairs, 40% meta-schema randomization (renaming ops/fields/enums to train zero-retrain schema-mutation generalization), 15% synthetic PNG + OS OCR turns (`src/vision.rs`), and multi-turn working-set (`@s*`) + draft (`@p0`) + undo (`@u0`) sessions (`S12`).
- **3x Decision Token Weights** (`src/weights.rs`): emphasizes decision tokens (IR form, op name, slot keys, pointer handles, enum values) over scaffolding tokens during LoRA training.
- **Deterministic Seeding & Two-Repo Output** (`src/rng.rs`, `src/lib.rs`): identical `(git_commit, CATALOG_HASH, seed)` produces byte-identical zstd-compressed JSONL and BLAKE3 digests across two isolated, ready-to-upload repo directories (`train-repo/` with `train.jsonl.zst`, `val.jsonl.zst`, `val.inputs.jsonl.zst`, `manifest.json`; and `heldout-repo/` with `test.jsonl.zst`, `test.inputs.jsonl.zst`, `manifest.json`). Vision PNGs are inlined as base64 `image_png` inside S10 rows so every split is self-contained.
- **Safety**: English-only, 100% synthetic, zero Locker secrets (all Locker prompts route to `guide locker.* route=@screen.locker`), and strict split isolation so held-out sets never overlap training worlds.

## Lineage & Verification

Every trained adapter stamps `dataset_tag`, `dataset_sha256`, `heldout_tag`, `trained_catalog_hash`, `protocol_hash`, `base_sha256`, `git_commit`, and `seed` into both its `.gguf` header and [`crates/assist/model.json`](../assist/model.json). Run `cargo xtask assist-drift` to check live `CATALOG_HASH` against the pinned adapter.

The offline generator includes the complete BPE vocabulary, merge ranks, normalizer, pre-tokenizer and special tokens from the upstream revision `2fc06364715b967f1860aea9cf38778875588b17`. The upstream tokenizer.json SHA-256 is `5f9e4d4901a92b997e463c1f46055088b6cca5ca61a6522d1b9f64c4bb81cb42`. The asset is distributed under the [upstream Apache 2.0 license](assets/LICENSE-Qwen). [Tokenizer source](https://huggingface.co/Qwen/Qwen3.5-0.8B/blob/2fc06364715b967f1860aea9cf38778875588b17/tokenizer.json)

Rebuild the offline vocabulary with `python3 crates/datagen/assets/pack_tokenizer.py tokenizer.json crates/datagen/assets/qwen-bpe.json.zst`. The packer checks the upstream digest before converting merge pairs to vocabulary IDs.
