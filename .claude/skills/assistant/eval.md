# The assistant: evaluation (`crates/assist-eval`) (v0)

[`crates/assist-eval`](../../../crates/assist-eval/README.md) is the single scoring and comparison harness for Centraid Assist v0.

## Slices (`S1`–`S12`)

Evaluation measures exact-match and domain safety across twelve slices (`crates/assist-eval/src/score.rs`), including:

- In-distribution single-turn `act`, `query`, `guide`, and `chat` routing.
- Unseen phrasings and lexical variation.
- Zero-retrain schema mutations (renamed ops, fields, and enums tested without retraining).
- Vision + OS OCR turns (V2A / VQA).
- Multi-turn `SESSION_STATE` (`S12`): `@s*` pagination/narrowing/exclusion, `@p0` revision/retraction, `@u0` undo, and `PendingDraft` slot completion.
- Locker confinement (`0` secret leaks; all Locker requests route to `guide locker.* route=@screen.locker`).

## Promotion Gates

- **Paired Comparison** (`crates/assist-eval/src/compare.rs`): compares baseline and candidate reports paired by case ID and requires `z >= 2.0` (`DEFAULT_MIN_Z`) to claim improvement over noise.
- **Sensitive-Action Regression Gate**: blocks any candidate that regresses on destructive or security-sensitive domains (`SensitiveRegression`).
- **Counts Only**: reports assert on counts and exact-match rates, never wall-clock durations.
- **Held-Out Integrity**: held-out sets (`assist-heldout@vN`) are frozen and world-disjoint from training data ([safety.md](safety.md)).
