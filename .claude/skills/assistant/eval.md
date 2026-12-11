# The assistant: evaluation (`crates/assist-eval`) (v0)

[`crates/assist-eval`](../../../crates/assist-eval/README.md) is the single scoring and comparison harness for Centraid Assist v0.

## Slices (`S1`–`S12`)

Evaluation measures exact-match and domain safety across twelve slices (`crates/assist-eval/src/score.rs`), including:

- In-distribution single-turn `do`, `find`, `calc`, `open`, `chat`, `more`, `undo`, and `cancel` routing.
- Unseen phrasings and lexical variation.
- Zero-retrain schema mutations (renamed ops, fields, and enums tested without retraining).
- Vision + OS OCR turns (V2A / VQA).
- Multi-turn & Composable (`S12`): composable `find(...)` inside `do`/`calc`/`chat`, `more(@s1)` pagination, Proposal Card slot completion, `undo()`, and `cancel()`.
- Locker confinement (`0` secret leaks; all Locker requests route to `open("locker.wall")` or `open("locker.*")`).

## Promotion Gates

For local text diagnostics, `ASSIST_STEP_ALTERNATES=1` makes `assist-step` include the alternate routing candidate for low-confidence structured requests. The primary answer is unchanged. These predictions are diagnostic evidence, not automatically approved fine-tuning labels or promotion scores. The [everyday text harness](../../../scripts/assistant-text-qa/README.md) runs the synthetic corpus, shuffled routing repeat and paired adapter-off answer probes; `crates/assist/examples/audit_text_routes.rs` records parser, guard and candidate-selection evidence without executing vault actions.

- **Paired Comparison** (`crates/assist-eval/src/compare.rs`): compares baseline and candidate reports paired by case ID and requires `z >= 2.0` (`DEFAULT_MIN_Z`) to claim improvement over noise.
- **Sensitive-Action Regression Gate**: blocks any candidate that regresses on destructive or security-sensitive domains (`SensitiveRegression`).
- **Counts Only**: reports assert on counts and exact-match rates, never wall-clock durations.
- **Held-Out Integrity**: held-out sets (`assist-heldout@vN`) are frozen and world-disjoint from training data ([safety.md](safety.md)).
