---
name: change
description: Use when changing an app, screen, field, command, query, setting, notification, phone store or the native boundary.
---

# Change

Start with the [member promise](../product/promises.md) at risk. Trace one comparable working feature from its source to the member’s action and back. Read the actual declarations and tests at each affected boundary. A nearby feature is evidence of the current mechanism, never authorization for a new product choice.

## Is the change justified?

Before adding lasting complexity, test the assumption most likely to reverse the decision. Use the cheapest reliable comparison with the current behaviour. For a costly or irreversible choice, state the risk, simpler option and deciding evidence briefly.

Remove the cause at the boundary that owns it before adding a workaround. Share logic when it enforces the same rule and changes for the same reason. Keep different lifetimes separate. Wait for a concrete second use before adding a general extension point.

A refactor preserves who can act, what survives and what happens on failure. Call out any difference as a behaviour change and follow [Product](../product/SKILL.md) for unresolved decisions.

## Where does the decision belong?

- **Durable fact or relationship.** Keep one [vault model](vault-model.md). Identify who owns the data, what happens on trash and restore, and what must be searchable, exportable or sealed.
- **Write.** Reuse a typed [domain action](../../../crates/domain/src/catalogue.rs). Share validation across callers. Express the intended state and reject stale or invalid input before commit. A reply can be lost after commit. Check durable state or identity before retrying and test that interruption leaves one effect. Distinguish Undo from [assistant confirmation](../assistant/SKILL.md).
- **Bulk actions.** Verify the set and inverse in the [action census](../../../contracts/assist/catalog-census.csv). One atomic commit, one Undo. Before trashing a [holder](../product/rulings/change-safely.md#what-goes-to-trash), confirm how many items go with it. Undo restores only what moved.
- **Read.** Reuse a [registered read](../../../crates/domain/src/read). Derive from authoritative facts. Bound work at year-three volume. Prove page continuity, including ties, missing values and the last page, with the [query checks](../../../crates/domain/tests/suite/read_registry.rs).
- **Screen or native effect.** Begin with [Design](../design/SKILL.md), then follow the [app boundary](app-plane.md). A new app needs an owner ruling and coverage of every shared promise.
- **Setting.** Decide what should follow the vault and what belongs only to this installation. Use the [device registry](../../../crates/core/src/device/registry.rs) for local choices and secure storage for credentials. Prove the consumer, restart and isolation.
- **Notification or connected store.** Keep the [notification plan](../../../crates/core/src/notify) and [merge policy](following.md) in Rust. Verify refusal, cancellation and replay.

## What else could break?

Trace affected readers beyond the edited screen, including search, Home, [Chat](../assistant/SKILL.md), [backup](../backup/SKILL.md) and deletion. Regenerate affected contracts from their sources. Prove a real success and the most consequential failure. Use [Land](../land/SKILL.md) to distinguish what the tests show from what still needs a phone.
