# Add an action

Start with the [catalogue](../reference/action-catalogue.md). Choose the intended final state, actor, scope, target set and reversal before wiring the UI.

## Change path

1. Reuse a typed command or follow [the vault change](../vault-model.md). Declare the input, inverse or confirmation, and Chat surface in [catalogue.rs](../../../../crates/domain/src/catalogue.rs). Check command exceptions and qualified variants.
2. Keep compound writes in one commit with one Undo. For irreversible work require confirmation first. Preserve the [owner checks](../../product/promises.md).
3. Regenerate the [Chat census](../reference/chat.md) with `cargo run -p centraid-domain --bin export-census > contracts/assist/catalog-census.csv`. Check model-visible fields and run `cargo xtask assist-drift`. A protocol change also needs the [bundle procedure](../../assistant/model.md).

## Proof

Run `cargo test -p centraid-domain --test suite kind_action_registry::` and the census tests. Prove rejection writes nothing, Undo restores the set, and Chat requires a tap or hands off to the correct screen. See [verification by layer](../../land/verification.md) for gates and device evidence.
