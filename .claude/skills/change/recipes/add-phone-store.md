# Connect a phone store

Use [one-way following](../../product/rulings/arrive-take-out.md). A file import is a different [arrival path](../../product/rulings/imports.md).

## Change path

1. Work through the [adapter checklist](../following.md#adding-or-changing-a-followed-store). Define durable source identity, cursor, origin, selection, field-level merge and deletion evidence in the vault.
2. Connect the [follow protocol](../reference/follow-wire.md), device key and [shell effects](../reference/effects.md). Request permission only on the appropriate tap. Preserve unavailable, refused and partial states.
3. Use the [store-specific adapters](../following.md) for both shells. For photo discovery include [native streaming](../../backup/conductor.md).

## Proof

Prove idempotent replay, interruption before cursor advance, user edits winning, partial reads preserving items, trash staying trashed and disconnect retaining content. Verify real OS handoffs separately. See [verification by layer](../../land/verification.md) for gates and device evidence.
