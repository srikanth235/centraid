# Plan the work

Start from the [owner's question](owner.md). Map each acceptance condition to a change, an owner, a dependency and an observable check. Use the [task recipes](../change/SKILL.md) to find cross-layer work.

| Row | Responsible session | Needs | Done when | Evidence |
| --- | --- | --- | --- | --- |
| New field | Vault | Approved meaning | Schema and constraints agree | Digest, raw rejection, exports |
| Detail view | Rooms | Board and field contract | Both states render | Room snapshots |
| Platform binding | Native | Stable wire | Both consumers read the field | JVM plus platform checks |

For each shared schema, generated output or fixture, name one writer. Settle the shared shape first. Hand its revision to consumers. Identify which tasks can run independently, which require that revision and which changes will delete earlier work. Include these boundaries in the [brief](brief.md).

On a changed interface, notify every dependent session, refresh its brief and repeat affected checks. Escalate product disagreements with alternatives and costs. Preserve unrelated work while waiting.
