# When to change the model

A change to the tools is first a question about behaviour. Exercise the affected action, grounding and final tap against the release model. A presentation change alone should never require new weights. Keep the pinned base (`Qwen3.5-0.8B` `q4_0_dequantised`) fixed and preserve full app capability coverage across all catalogue views and actions — never drop capabilities to raise average scores.

## Reading assist drift

The [drift check](../../../crates/xtask/src/assist_drift.rs) distinguishes lineage from incompatibility. A catalogue-only difference is informational by default and fails strict comparison. Keep the historical training hash intact. Protocol or adapter base mismatches are errors in either mode. A passing compatibility check says nothing about answer quality.

Use only [release-pinned assets](../../../crates/assist/model.json). Preserve verifiable training provenance, parity with the device runtime and [bundle integrity](../../../crates/assist/src/bundle.rs). Validate text, tool and image paths before activation. Keep a working fallback if the update fails. Ask before spending storage or mobile data.

## Data preparation

- Author natural mobile English in [the corpus](../../../crates/datagen/corpus/) and ground every training example through [the planner](../../../crates/datagen/src/planner.rs) over disjoint procedural [live SQLite worlds](../../../crates/datagen/src/worlds.rs) using real `TurnEngine` and FTS5 search. Avoid string-concatenated synthetic templates or word-disjoint distractor lists — match lists must carry realistic lookalikes (up to 8 matches, shuffled positions), and multi-turn examples should ground follow-ups via `PREV` v2 (`PREV_ASK:`, `RESULTS:` `@r1..@r5`, `RESULT_VAL:` / `$prev`) placed after `TODAY:`.
- Keep held-out worlds frozen and separate. Training-data authors must never inspect validation, test, `human_blind` or forbidden gold answers or per-case outputs. Never add QA/round failure prompts or rewordings into training; add broad missing capability families and enforce stem and Jaccard exclusion against forbidden prompts.
- Pre-v0 baseline: edit the single current corpus and planner directly and delete obsolete families, poisoned `CLARIFY()` examples or dead generator paths in the same change.

## Training and promotion evidence

- Follow the [trainer](../../../experiments/adapter-train/README.md) on the pinned `q4_0_dequantised` base. Keep the embeddings, language model head and vocabulary unchanged, and preserve dual-stamped lineage (`centraid.*`) through GGUF export.
- Never select a checkpoint on validation loss or token accuracy alone: late or higher-rank checkpoints can improve token accuracy while increasing wrong answers on unseen wording.
- Use [one evaluation harness](../../../crates/assist-eval/README.md) with fixed decoding against **both** the previous pinned release and the previous release on current `HEAD`:
  - Execution-scored `human_blind` vault benchmark (`vault-run`): beat the baseline on passed count without raising wrong answers, with zero Locker leaks and zero sensitive or destructive regressions (a sensitive or destructive regression blocks promotion even if the average improves).
  - Schema-mutation transfer (`S11` unseen actions without retraining) with zero Locker leaks.
  - Label-free input `stability` (reversed `MATCHES` ordering and casing/punctuation flips).
  - Unseen-world held-out evaluation (`predict`, `score`, `compare --promotion`).
- Report only measured aggregate results. Get explicit owner approval before each cloud job, resource creation, spend or upload. Keep credentials in memory, the environment or a secret store. Never record them in files, commits or logs.
