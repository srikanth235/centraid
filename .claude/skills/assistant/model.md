# The assistant: unified bundles, lineage & pins (v0)

## Unified Bundle Manifest (`crates/assist/model.json`)

[`crates/assist/model.json`](../../../crates/assist/model.json) pins `current` and `compatible: []` bundles (`ModelManifest` in [`crates/assist/src/bundle.rs`](../../../crates/assist/src/bundle.rs)):

- `current.protocol_hash`: must equal compiled `centraid_assist::manifest::PROTOCOL_HASH`.
- `current.base`: `Qwen3.5-0.8B-Q4_0-embq4k.gguf` (`Q4_0` transformer layers + `Q4_K` tied token embeddings) commit-pinned Hugging Face URL, SHA-256, byte size, and `special_tokens` read directly from the GGUF tokenizer (`special_tokens_source: "file"`).
- `current.mmproj`: `Qwen3.5-0.8B-mmproj-F16.gguf` commit-pinned Hugging Face URL, SHA-256, and byte size (unified text + vision from day 1).
- `current.adapter`: `null` (zero-shot) or an `AdapterLineage` object carrying `asset` plus `dataset_tag`, `dataset_sha256`, `heldout_tag`, `trained_catalog_hash`, `protocol_hash`, `base_sha256`, `git_commit`, `seed`, and measured `eval` rates.

Assets are stored on disk by SHA-256 digest. Setup and updates compute `digests(current) \ digests_on_disk` (`0 B` on schema-only updates, ~20 MB on adapter updates, ~631 MiB / 661 MB decimal on fresh setup).

## Dual-Stamped Lineage & Atomic Activation

Every adapter stamps its lineage into both `model.json` and the `.gguf` header (`centraid.*` metadata keys). The [test step](../../../crates/xtask/src/gate.rs) calls [verify_recorded_adapters](../../../crates/xtask/src/model_pin.rs) before the workspace suite and checks the digest, byte count and all nine GGUF lineage values for each published adapter. Set `CENTRAID_ASSIST_ASSET_DIR` to a verified download directory for offline checks. Both `cargo xtask model-pin` and runtime load (`crates/assist-llama/src/adapter.rs`) verify exact equality.

On device, bundle activation follows: free-space check -> resumable `.part` download -> SHA-256 check -> text/tool + image self-test -> atomic pointer flip -> retain prior working bundle across one cold reopen -> automatic fallback to prior bundle or `(base, mmproj)` at `lora_scale = 0.0` on failure.

The tool and red/blue image probes use Chat's pinned non-thinking assistant turn prefix. A debug build logs load failures, including the expected and received color when an image probe fails.

## Commands

- Pin or update a bundle (computes SHA-256, bytes, tokenizer specials, and GGUF lineage offline):
  ```bash
  cargo xtask model-pin --url <HF_COMMIT_URL> --file <BASE_GGUF> \
    --mmproj-url <HF_COMMIT_URL> --mmproj-file <MMPROJ_GGUF> \
    [--adapter-url <HF_COMMIT_URL> --adapter-file <ADAPTER_GGUF>]
  ```
- Inspect protocol/catalog drift against `model.json`:
  ```bash
  cargo xtask assist-drift
  ```
- Manifest tests: `cargo test -p centraid-assist --test suite model_record::`. For recorded adapter bytes and the workspace suite run `cargo xtask gate --profile pr --lane test`.

## Reading assist-drift

Use the [checker](../../../crates/xtask/src/assist_drift.rs) to compare the live runtime with the pinned bundle. The adapter's `trained_catalog_hash` records the catalogue used for training. Keep that historical value intact.

| Result | Meaning and action |
| --- | --- |
| `zero-shot` | No adapter is pinned. The base and vision projector are active. |
| `trained` | The adapter's training catalogue matches the live one. |
| `drifted` | Only the catalogue differs after compatibility checks. The command succeeds and the existing adapter remains active in zero-retrain mode. Report the difference and test the changed tools. This result alone requires no retraining or repinning. |
| Protocol or base mismatch | A bundle or adapter protocol mismatch, or a different base digest from the one used for training, fails even the default check. Resolve compatibility before activation. |

Use `cargo xtask assist-drift --strict` when an exact catalogue match is required. It also fails on `drifted`. [Bundle verification](../../../crates/assist/src/bundle.rs) still requires the GGUF lineage to match its manifest. Never replace the training hash with the live hash to clear a report. A matching catalogue alone proves neither downloaded bytes nor model quality.

## Debug-Only Loaders

Debug builds support `CENTRAID_DEV_MODEL`, `CENTRAID_DEV_CHAT_SCRIPT` and `CENTRAID_DEV_MODEL_MANIFEST` (a manifest other than `model.json`, see [debug-states.md](debug-states.md)) solely under `#[cfg(debug_assertions)]`. [`crates/xtask/src/dev_paths.rs`](../../../crates/xtask/src/dev_paths.rs) scans both source and release artifacts to ensure none of those strings can ship in a release build.
