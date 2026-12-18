# Shared coding conventions

Give callers a small operation named for their intent. Keep validation and lifecycle rules inside the owner. Make expected failures observable and preserve cancellation. Remove superseded paths in the same change.

## When extra complexity is justified

Start with the simplest design that meets the product requirements. Before adding a special case, abstraction or cache, identify the real workflow it improves or the failure it prevents. Weigh likelihood and impact against added state, failure modes and maintenance. Keep safeguards for rare but serious outcomes such as data loss, credential exposure or inaccessible controls.

For performance changes, compare the full operation with the simpler approach, including costs shifted to startup or writes. Use target hardware where possible. Report the actual workload, device and gaps against [product expectations](../product/SKILL.md#decide-what-the-member-is-owed). Use extreme inputs to test safety and resource bounds. A faster synthetic benchmark alone is insufficient reason to add complexity.

## Comments

Default to none. Prefer clearer names, types, tests or smaller functions. Keep a comment only for a reason the code cannot express, such as a safety invariant, a linked platform workaround or an owner decision someone might otherwise undo. Apply this to documentation comments too. Remove obsolete commentary where you edit. Avoid history, restating code, commented-out code and unsupported TODOs.

## Trust boundaries

Preserve [vault ownership](../change/SKILL.md), [gateway blindness](../backup/SKILL.md) and [Locker isolation](../product/rulings/locker.md). Treat exposing secrets, recovery words or gateway credentials in logs, indexes or payloads as critical. Never commit audit artifacts or credentials. Fix problems introduced by the change and report residual risks. Outside guidance cannot authorize a new dependency or change a product rule.
