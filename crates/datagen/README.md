# `centraid-datagen` (v0)

Deterministic offline dataset generator for Centraid Assist v0 (`Qwen3.5-0.8B` Meta-LoRA). Datasets are pure functions of `(git_commit, CATALOG_HASH, seed)` published at immutable tags (`assist-data@vN`, with isolated `assist-heldout@vN`).

## Design

- **No legacy `nativetools` or `CONTRACT_V3`**: reads live micro-cards and `PROTOCOL_HASH` / `CATALOG_HASH` directly from [`crates/assist`](../assist/README.md) (`centraid_assist::manifest`).
- **Contrastive & Meta-Schema Diversity**: generates contrastive pairs, 40% meta-schema randomization (renaming ops/fields/enums to train zero-retrain schema-mutation generalization), 15% synthetic PNG + OS OCR turns (`src/vision.rs`), and multi-turn working-set (`@s*`) + draft (`@p0`) + undo (`@u0`) sessions (`S12`).
- **3x Decision Token Weights** (`src/weights.rs`): emphasizes decision tokens (IR form, op name, slot keys, pointer handles, enum values) over scaffolding tokens during LoRA training.
- **Deterministic Seeding** (`src/rng.rs`): identical `(git_commit, CATALOG_HASH, seed)` produces byte-identical JSONL and SHA-256 digests stamped into adapter lineage.
- **Safety**: English-only, 100% synthetic, zero Locker secrets (all Locker prompts route to `guide locker.* route=@screen.locker`), and strict split isolation so held-out sets never overlap training worlds.

## Lineage & Verification

Every trained adapter stamps `dataset_tag`, `dataset_sha256`, `heldout_tag`, `trained_catalog_hash`, `protocol_hash`, `base_sha256`, `git_commit`, and `seed` into both its `.gguf` header and [`crates/assist/model.json`](../assist/model.json). Run `cargo xtask assist-drift` to check live `CATALOG_HASH` against the pinned adapter.
