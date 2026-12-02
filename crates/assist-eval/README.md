# `centraid-assist-eval` (v0)

Evaluation harness for Centraid Assist v0 across slices `S1`–`S12`, with paired statistical comparison (`z >= 2.0`) and zero-regression sensitive-action gates.

## Modules

- [`src/score.rs`](src/score.rs) — loads evaluation cases and prediction JSONL records, scores exact-match outcomes across slices `S1`–`S12` (in-distribution, unseen phrasings, zero-retrain schema mutations, V2A/VQA OCR turns, multi-turn working sets `@s*`, draft resolution, undo, Locker guide confinement), and classifies sensitive domains.
- [`src/compare.rs`](src/compare.rs) — paired McNemar/z-score comparison (`DEFAULT_MIN_Z = 2.0`) between baseline and candidate reports, plus `SensitiveRegression` checks that block regressions on destructive or security-sensitive actions.
- [`src/bin/assist-eval.rs`](src/bin/assist-eval.rs) — CLI entrypoint for scoring and comparing reports.

## Evaluation Rules

- Counts and exact-match rates only — no wall-clock duration budgets.
- Frozen, world-disjoint held-out sets (`assist-heldout@vN`) evaluated under deterministic decoding.
- Candidate adapters must clear both overall paired significance (`z >= 2.0`) and sensitive-action gates before pinning in [`crates/assist/model.json`](../assist/model.json) via `cargo xtask model-pin`.

Build with `--features engine` to generate predictions from the same GGUF decoder as the phone. Supply the independent evaluator's feature-only JSONL with one `id`, `prompt`, `grammar` and optional base64 `image_png` per row. Datagen emits the same format as `*.inputs.jsonl` for smoke tests. The blind reader rejects gold fields.

```sh
assist-eval predict --inputs heldout.inputs.jsonl --model base.gguf --mmproj projector.gguf --out base.jsonl
assist-eval predict --inputs heldout.inputs.jsonl --model base.gguf --mmproj projector.gguf --adapter candidate.gguf --out candidate.jsonl
assist-eval score --gold heldout.gold.jsonl --pred base.jsonl --out base-report.json
assist-eval score --gold heldout.gold.jsonl --pred candidate.jsonl --out candidate-report.json
assist-eval compare --base base-report.json --cand candidate-report.json --promotion
```
