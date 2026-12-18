# When to change the model

A change to the tools is first a question about behaviour. Exercise the affected action, grounding and final tap against the release model. A presentation change alone should never require new weights.

## Reading assist drift

The [drift check](../../../crates/xtask/src/assist_drift.rs) distinguishes lineage from incompatibility. A catalogue-only difference is informational by default and fails strict comparison. Keep the historical training hash intact. Protocol or adapter base mismatches are errors in either mode. A passing compatibility check says nothing about answer quality.

Use only [release-pinned assets](../../../crates/assist/model.json). Preserve verifiable training provenance, parity with the device runtime and [bundle integrity](../../../crates/assist/src/bundle.rs). Validate text, tool and image paths before activation. Keep a working fallback if the update fails. Ask before spending storage or mobile data.

## Evidence for promotion

- Use [synthetic English training data](../../../crates/datagen/README.md). Keep held-out worlds frozen and separate. Whoever generates training examples must never inspect validation or test gold.
- Follow the [trainer](../../../experiments/adapter-train/README.md) for the actual recipe. Verify exported behaviour on the pinned base and preserve lineage through publication.
- Use [one evaluation harness](../../../crates/assist-eval/README.md) with fixed decoding and a paired baseline. Check schema changes without retraining, multi-turn grounding and secret isolation. A sensitive or destructive regression blocks promotion even if the average improves. Report only measured results.
- Get explicit owner approval before each cloud job, resource creation, spend or upload. Keep credentials in memory, the environment or a secret store. Never record them in files, commits or logs.
