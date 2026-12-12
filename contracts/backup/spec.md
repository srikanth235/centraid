# Backup decisions

[Owner decision #1243](https://github.com/srikanth235/centraid/issues/1243) chose one gateway and a clean pre-v0 format break. No member deployment required a compatibility reader. The format is owned by [sealed objects](../../crates/media/src/sealed.rs), [tree types](../../crates/vault/src/backup/tree.rs), and the [ledger schema](../../crates/vault/src/backup/state_ladder/001_founding.sql).

- Records and blob progress are separate because a large original must not delay a small vault edit or make media acknowledgements rewrite the records checkpoint. [Pipeline tests](../../crates/vault/tests/suite/backup_pipeline.rs) exercise preemption and bounded buffered bytes.
- Young-object protection exists because chunks can arrive before the records that reference them; collecting such an apparent orphan would race an in-flight upload. [Conformance cases](../../crates/gateway/src/rules/conformance.rs) and [recovery tests](../../crates/gateway/tests/suite/catalog_recovery.rs) own the lease and durable unholds.
- Catalog continuity and runtime incarnation answer different questions: a healthy restart must retain durable proof, while an in-flight reply from a departed runtime must be fenced. [Catalog tests](../../crates/gateway/tests/suite/catalog_recovery.rs) and [phone checks](../../crates/core/tests/suite/backup_check.rs) own those boundaries.
