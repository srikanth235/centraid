# Add a read

Use the [registered read path](../reference/read-registry.md) in [the owning app](../../../../crates/domain/src/apps). Define what a failed, empty or partial answer means before writing SQL.

## Change path

1. Declare shape, input, tables, dependencies, returned fields and order. Check the authorizer and keep sealed columns out. For timelines use [the multi-source rules](../reference/timeline.md).
2. Choose bounded keyset pagination with a unique tie-breaker. Inspect the query plan. Link any genuinely required plan exception to its statement and justification. Never weaken the allowlist to pass.
3. Connect the consumer and invalidation path. Preserve [read state](../../design/patterns/empty-states.md). Update search or Chat if exposed.

## Proof

Run `cargo test -p centraid-domain --test suite read_registry::`. Exercise duplicates at page boundaries, a refused read, index consumers and year-three walks for growing data. See [verification by layer](../../land/verification.md) for gates and device evidence.
