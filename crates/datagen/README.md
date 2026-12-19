# `centraid-datagen`

This offline generator builds synthetic English examples from the [assistant catalogue](../assist/src/manifest.rs). The [generator](src/synth.rs) uses the runtime schema and grammar for SQL `SELECT` reads and typed `do(...)` actions. Reproduce a build with the same source revision, seed and excluded prompts.

## Build and verify locally

Run from the repository root. Choose a new output directory for each build. These commands generate local files and do not publish a dataset.

```sh
cargo run --locked -p centraid-datagen --bin datagen -- catalog
out=$(mktemp -d)
cargo run --locked -p centraid-datagen --bin datagen -- build --seed 42 --out "$out"
cargo run --locked -p centraid-datagen --bin datagen -- verify --in "$out"
```

The output separates `train-repo` (training and validation) from `heldout-repo` (test). Verification checks split directory contents, prompt separation, Locker leaks and whether generated actions parse and satisfy the grammar. Keep worlds disjoint and validation and test answers private. Training-data authors must never open those answers. Use only blind inputs for [prediction](../assist-eval/README.md).

Review the [model policy](../../.agents/skills/assistant/model.md) before training, evaluation or publication. The [trainer](../../experiments/adapter-train/README.md) preserves lineage when exporting an adapter.

## Offline tokenizer

The offline generator includes the complete BPE vocabulary, merge ranks, normalizer, pre-tokenizer and special tokens from the upstream revision `2fc06364715b967f1860aea9cf38778875588b17`. The upstream tokenizer.json SHA-256 is `5f9e4d4901a92b997e463c1f46055088b6cca5ca61a6522d1b9f64c4bb81cb42`. The asset is distributed under the [upstream Apache 2.0 license](assets/LICENSE-Qwen). [Tokenizer source](https://huggingface.co/Qwen/Qwen3.5-0.8B/blob/2fc06364715b967f1860aea9cf38778875588b17/tokenizer.json)

Rebuild the offline vocabulary with `python3 crates/datagen/assets/pack_tokenizer.py tokenizer.json crates/datagen/assets/qwen-bpe.json.zst`. The packer checks the upstream digest before converting merge pairs to vocabulary IDs.
