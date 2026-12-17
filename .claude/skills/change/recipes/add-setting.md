# Add a setting

Name the consumer and define what happens when the member changes this setting offline, restarts, or restores the vault. Reject a control without a consumer.

## Change path

1. Check [scope and units](../../product/rulings/see-truthfully.md). Durable member data follows [the vault path](add-field.md). For local state choose the vault or device scope and a safe initial value.
2. For a device key declare its owner, version and shape in the [registry](../../../../crates/core/src/device/registry.rs). Use the [device store](../reference/device-store.md). Credentials belong in the platform secure store.
3. Update the [board and screen](add-screen.md), [choice control](../../design/patterns/forms.md) and actual consumer. Keep state decisions in Rust.

## Proof

Test missing and saved values, invalid data, restart, isolation across vault transitions, and the visible effect of changing the setting. Check both shells. See [verification by layer](../../land/verification.md) for gates and device evidence.
