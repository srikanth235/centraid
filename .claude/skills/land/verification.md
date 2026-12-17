# Verify by changed layer

Choose all applicable rows. Run the matching [gate profile](gate.md) and name any missing evidence in the [report](report.md). Use [shared fixtures](tests.md) for a fact both shells consume.

| Change | Focused verification | Additional evidence |
| --- | --- | --- |
| Skills or internal links | `cargo xtask doc-links`, [selection cases](../../../scripts/skill-evals/README.md) | Exercise the affected tasks and review changed rulings |
| Schema or command | [Digest and exports](../change/vault-model.md#how-to-check-it), `cargo xtask lists --check` | Raw SQL rejection, commitment, reopen, history and restore tests |
| Read or action | `cargo test -p centraid-domain` | Registry, plans and year-three walks, inverse or confirmation, [census](../change/reference/chat.md) |
| Chat or bundle | [Protocol tests](../assistant/contract.md), [adapter checks](../assistant/model.md) | [Runtime](../assistant/runtime.md), [evaluation](../assistant/eval.md) if changing the model |
| Backup | [Contract tests](../../../contracts/backup/tests.md), [harness](../backup/harness.md) | Named failure and recovery, both conformance paths when the wire changes, nightly volume and drills |
| Design or room | `cargo xtask design --check`, `cargo test -p centraid-screens` | State snapshots and light/dark [visual evidence](report.md) |
| ABI or shell | [ABI checks](../change/ffi-diagnostics.md), [mobile checks](mobile.md) | Rebuild linked core. Test the actual platform for native behaviour |
| Static site | [Site commands](../stack/typescript/centraid.md) | Build and smoke the affected output |
| Release | [Promotion and release](release.md) | Check candidate revision and outstanding device evidence |

Read [CI](ci.md) before treating a green job as evidence for a path it may have skipped.
