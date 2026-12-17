# Add a vault field

First identify both the writer and the reader. Derive a value that can be computed from existing facts. A local preference follows the [setting recipe](add-setting.md). For anything visible start with the [board](../../design/mockups.md) and [form](../../design/patterns/forms.md).

## Change path

1. Edit the [pre-v0 baseline](../vault-model.md) directly. Keep one schema and preserve the refusal path for incompatible files.
2. Classify the field, constrain it in SQL and in the command, update generated lookups, check the schema digest and regenerate DDL. Re-export commands when they change. Review the [commitments and purge rules](../reference/vault-review.md).
3. Trace the field through [reads](add-query.md), [writes](add-action.md), history, trash, search, export and restore. A blob also needs a [backup owner](../../backup/transfer.md). Keep sealed data out of the index and prompts.
4. Update the [room](add-screen.md) and both renderers if the view changes. For model-visible fields inspect [data drift](../../assistant/data.md).

## Proof

Run the [vault checks](../vault-model.md#how-to-check-it). Prove round trip, a refused value using raw SQL and the command, and preservation through reopen and restore. A green JVM run covers the binding only. See [verification by layer](../../land/verification.md) for gates and device evidence.
