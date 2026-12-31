# `centraid-datagen`

This offline deterministic dataset compiler pairs human-authored English prompt families ([`corpus/`](corpus/) loaded via [`src/corpus.rs`](src/corpus.rs)) with disjoint procedural live SQLite worlds ([`src/worlds.rs`](src/worlds.rs)), grounded through real `TurnEngine` and FTS5 search ([`src/planner.rs`](src/planner.rs)) and orchestrated by [`src/synth.rs`](src/synth.rs). It validates every row against the runtime schema and GBNF grammar for SQL `SELECT` reads, `EVAL` calculations and typed `do(...)` actions. Reproduce a build with the same source revision, seed and excluded prompts.

The [write emitter](src/planner/writes.rs) takes field order and required arguments from the same action cards as the prompt and grammar. It checks each candidate before sampling, including previous turns and every step of a chain. An unknown action or a missing, duplicated or unwritable field stops generation. Only reference values depend on the matches available at runtime.

Read targets use the vault’s item and field names, including references and computed columns. A transaction target keeps the decimal digits the member entered and states whether money came in or went out. The vault converts amounts using the account currency.

## Build and verify locally

Run from the repository root. Choose a new output directory for each build. These commands generate local files and do not publish a dataset.

```sh
cargo run --locked -p centraid-datagen --bin datagen -- catalog
out=$(mktemp -d)
cargo run --locked -p centraid-datagen --bin datagen -- build --seed 42 --out "$out" [--forbidden-file PATH] [--only-split train|val|test]
cargo run --locked -p centraid-datagen --bin datagen -- eval-prep --in specs.jsonl --out inputs.jsonl
cargo run --locked -p centraid-datagen --bin datagen -- verify --in "$out" [--forbidden-file PATH]
```

The training seed affects only training. Beginning with the v38 dataset, validation and test each use their own fixed stream from seed 46. Freeze the same source and exclusions for all runs and check that both evaluation hashes in `split_blake3` match. These hashes cover the decompressed JSONL bytes.

Use the same exclusion file for `build` and `verify` when preparing a release. Each uses exact normalized text, canonical stems and token Jaccard similarity. A report with zero `exclusion_keys` did not check benchmark exclusion. Verification reports training counts for all current actions, read views and guides. Each explicitly named field counts once per call or query, including nested queries. Wildcards do not count as explicit field uses. A missing action or view fails verification. Optional fields with no targets stay visible as zero counts.

The output separates `train-repo` (training and validation) from `heldout-repo` (test). Verification checks split directory contents, prompt separation, Locker leaks and whether generated actions parse and satisfy the grammar. Keep worlds disjoint and validation and test answers private. Training-data authors must never open those answers. Use only blind inputs for [prediction](../assist-eval/README.md).

## Prepare a local release

Run `package` on a complete raw build. Supply the full commit used to generate the rows, its training seed and the same nonempty exclusion file. The destination must be new and outside the raw build. Use the [trainer's pinned Python environment](../../experiments/adapter-train/README.md) for the dry run.

```sh
cargo run --locked -p centraid-datagen --bin datagen -- package --in "$out" --out "$payload" --version "$tag" --seed "$seed" --git-commit "$generation_commit" --forbidden-file "$exclusions"
python3 scripts/publish_dataset.py --in "$payload" --tag "$tag" --dry-run
```

Packaging verifies a private copy before making either directory available. Each manifest counts only its own splits and slices and hashes the final compressed files. Training and validation stay in `train-repo`. The separate `heldout-repo` contains only test files and its manifest. The original labelled files stay byte-identical. An independent evaluator uses the extra `val.inputs.jsonl.zst` and `test.inputs.jsonl.zst` files for prediction. The evaluator's [input type](../assist-eval/src/lib.rs) permits only the ID, prompt, grammar and optional PNG. Neither command uploads files.

Review the [model policy](../../.agents/skills/assistant/model.md) before training, evaluation or publication. The [trainer](../../experiments/adapter-train/README.md) preserves lineage when exporting an adapter.

## Offline tokenizer

The offline generator includes the complete BPE vocabulary, merge ranks, normalizer, pre-tokenizer and special tokens from the upstream revision `2fc06364715b967f1860aea9cf38778875588b17`. The upstream tokenizer.json SHA-256 is `5f9e4d4901a92b997e463c1f46055088b6cca5ca61a6522d1b9f64c4bb81cb42`. The asset is distributed under the [upstream Apache 2.0 license](assets/LICENSE-Qwen). [Tokenizer source](https://huggingface.co/Qwen/Qwen3.5-0.8B/blob/2fc06364715b967f1860aea9cf38778875588b17/tokenizer.json)

Rebuild the offline vocabulary with `python3 crates/datagen/assets/pack_tokenizer.py tokenizer.json crates/datagen/assets/qwen-bpe.json.zst`. The packer checks the upstream digest before converting merge pairs to vocabulary IDs.
