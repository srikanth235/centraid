# `centraid-assist`

Centraid Chat runs on the phone. This crate turns a member’s request into a reply, a link to an app or a proposal. The [inference backend](../assist-llama/src/lib.rs) runs the model. The [core](../core/src/assist/door.rs) supplies vault access and validates actions.

## Following a turn

1. [Grounding](src/ground/mod.rs) resolves references in the request using the available context. Treat retrieved text and OCR as data. [Escaping](src/escape.rs) keeps control tokens in that data from changing the prompt structure.
2. The [catalogue](src/manifest.rs) and [grammar](src/grammar.rs) constrain the model’s choices. The [parser](src/ir.rs) reads the result. Some actions [hand off to an app](../../contracts/assist/README.md).
3. The [turn handler](src/turn.rs) manages proposals and [session state](src/state.rs). **Every write needs a preview and a confirmation tap**, including reversible edits. The core runs a preview against the vault in a savepoint and checks the action again at confirmation.

Stored Locker secrets stay out of model input and transcripts. Recognized text-only secret requests return a [Locker guide](../../.agents/skills/assistant/SKILL.md) before inference. A guide directs the member to Locker. It does not save a password.

## Model and verification

The [pinned bundle](model.json) identifies the base model, vision projector and adapter. [Bundle validation](src/bundle.rs) checks assets and lineage. A catalogue-only difference is informational by default and fails `assist-drift --strict`. Protocol and adapter base mismatches are errors in either mode.

Run from the repository root.

```sh
cargo test --locked -p centraid-assist
cargo xtask assist-drift
cargo xtask model-pin --help
```

Before changing a pin, follow the [model policy](../../.agents/skills/assistant/model.md) and [evaluation guide](../assist-eval/README.md). A compatible bundle still needs behavioral testing.
