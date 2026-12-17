# Add a notification

Read [the alert and time rulings](../../product/rulings/be-told-glance.md). Establish who asked for the alert, its time zone, lock-screen wording and the state that cancels it.

## Change path

1. Extend the [scheduler](../../../../crates/core/src/notify) and [notification contract](../reference/notifications.md) with stable identity and an injected clock. Keep imported dates silent unless requested.
2. Map effects, receipt handling and deep links in [device state](../reference/device-store.md). Preserve Snooze and task Done, apply presses once, and cancel obsolete pending and delivered entries.
3. Update the [shared cases](../../../../contracts/notify/reconcile-cases.json) and both native consumers for any shared change.

## Proof

Test a duplicate press, stale action, refusal, changed zone and trash. Compare native reconciliation results and verify OS delivery and taps separately. See [verification by layer](../../land/verification.md) for gates and device evidence.
