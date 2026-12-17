---
name: backup
description: >-
  Use for backup status, pairing, snapshot and transfer policy, gateway storage and protocol, restore, deletion, backup checks and failure drills. Start with the member guarantee, then follow the affected path.
---

# Backup

The phone makes the decisions. A blind gateway holds sealed data. A claim on screen needs evidence for the current data under the same verified gateway history.

Start with [the relevant promise](product.md) and the [v0 contract](../../../contracts/backup/spec.md). The contract owns cardinality, formats and protocol. A new product trade-off goes to the [owner](../product/decisions.md).

| Change or symptom | Follow |
| --- | --- |
| Snapshot, page ranges, incremental work, local ledger | [Phone storage](phone.md) |
| Slow or missing upload, cellular rule, Live Photo, discovery | [Transfer](transfer.md) → [scheduler](conductor.md) |
| Pairing, takeover, authentication or signed operation | [Protocol](protocol.md) and [pairing](pairing.md) |
| Gateway storage, operator commands or protocol change | [Gateway](gateway.md) and [operations](operations.md) |
| Lost phone, recovery key, retention or failed check | [Recovery](recovery.md) → [recovery screens](custody.md) |
| Status line, class totals, notices or refusal | [Status](screens.md) → [device states](states.md) |
| Reproduce a failure or a restore board | [Harness](harness.md) → [board scenarios](scenarios.md) |
| Schema change affecting the census | [Vault change](../change/vault-model.md) |

For a changed status, identify the observation that permits it and the event that withdraws it. Exercise both, including missing evidence. For protocol changes, run conformance in memory and over the wire. Find the matching [proofs](../../../contracts/backup/tests.md) and [verification steps](../land/verification.md). Keep unbuilt behaviour marked (target).
