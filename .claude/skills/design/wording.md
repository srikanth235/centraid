# Wording

Copy is signage: calm, concrete, specific, read at a glance. “Photo deleted” names the thing; “Deleted” loses it and “Your photo has been successfully deleted” pads it. Use sentence case, a verb-first action and one noun per destination. The screen title wins; a short form may omit words, never substitute a different noun.

Members read *backup device*; code and docs say *gateway*. The machine-readable vocabulary is [copy/never-words.json](../../../copy/never-words.json); [design_boards](../../../crates/xtask/src/design_boards.rs) enforces it in boards. Literal commands remain literal, and the recovery entry may say “the 24 words of your recovery key”. Do not turn a vocabulary check into rewriting a command the member must type.

- An empty state is one sentence and at most one action. Teach the next step, usually the available import, rather than explaining a feature.
- An error says what happened and what to do. No apology, exception string, vague “Please try again”, or unexplained engine/transport state. A refusal is not emptiness and a skipped check is not an all-clear.
- A status outcome is a fragment; a state is one clause. A consent, destructive confirmation or privacy disclosure uses full sentences where the risk decision is made.
- Defensive reassurance belongs at that decision, not in every shelf header/status/empty state afterwards. State an ontology fact once where the member first encounters it.
- A placeholder is a short noun phrase. A setting's label carries the meaning; add one explanatory sentence only if needed.
- A middle dot separates short metadata facts (“Edited · 3 days ago”), not two competing thoughts. Avoid hard-coded counts that will rot.

Copy lives in the Rust string catalogues under `crates/screens/src/strings`; native Words tables are generated. Keep the shared word-catalogue check, but do not mistake its successful parse for a complete copy review.

Fillers and word caps are data in [copy/catalogue-policy.json](../../../copy/catalogue-policy.json), enforced by `catalogue-copy` in [copy_policy.rs](../../../crates/xtask/src/copy_policy.rs).
