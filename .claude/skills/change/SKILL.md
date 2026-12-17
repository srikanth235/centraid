---
name: change
description: Use when changing an app, screen, field, command, query, setting, notification, phone store or the native boundary.
---

# Change

Start with the [member promise](../product/promises.md) at risk. Trace one comparable working feature from its source to the member’s action and back. Read the actual declarations and tests at each affected boundary. A nearby feature is evidence of the current mechanism, never authorization for a new product choice.

## Where does the decision belong?

- **Durable fact or relationship.** Keep one [vault model](vault-model.md). Identify who owns the data, what happens on trash and restore, and what must be searchable, exportable or sealed.
- **Write.** Reuse a typed [domain action](../../../crates/domain/src/catalogue.rs). All callers share the same validation. Express the intended state. Check stale input and failure before committing. Bulk work is atomic with one inverse. Distinguish ordinary Undo from [assistant confirmation](../assistant/SKILL.md).
- **Read.** Reuse a [registered read](../../../crates/domain/src/read). Derive from authoritative facts. Bound work at year-three volume. Prove page continuity, including ties, missing values and the last page, with the [query checks](../../../crates/domain/tests/suite/read_registry.rs).
- **Screen or native effect.** Begin with [Design](../design/SKILL.md), then follow the [app boundary](app-plane.md). A new app needs an owner ruling and coverage of every shared promise.
- **Setting.** Decide what should follow the vault and what belongs only to this installation. Use the [device registry](../../../crates/core/src/device/registry.rs) for local choices and secure storage for credentials. Prove the consumer, restart and isolation.
- **Notification or connected store.** Keep the [notification plan](../../../crates/core/src/notify) and [merge policy](following.md) in Rust. Verify refusal, cancellation and replay.

## What else could break?

Trace affected readers beyond the edited screen, including search, Home, [Chat](../assistant/SKILL.md), [backup](../backup/SKILL.md) and deletion. Regenerate affected contracts from their sources. Prove a real success and the most consequential failure. Use [Land](../land/SKILL.md) to distinguish what the tests show from what still needs a phone.
