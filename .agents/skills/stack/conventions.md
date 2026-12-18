# Shared coding conventions

Give callers a small operation named for their intent. Keep validation and lifecycle rules inside the owner. Make expected failures observable and preserve cancellation. Remove superseded paths in the same change.

## When extra complexity is justified

Start with the simplest design that meets the product requirements. Before adding a special case, abstraction or cache, identify the real workflow it improves or the failure it prevents. Weigh likelihood and impact against added state, failure modes and maintenance. Keep safeguards for rare but serious outcomes such as data loss, credential exposure or inaccessible controls.

For performance changes, compare the full operation with the simpler approach, including costs shifted to startup or writes. Use target hardware where possible. Report the actual workload, device and gaps against [product expectations](../product/SKILL.md#decide-what-the-member-is-owed). Use extreme inputs to test safety and resource bounds. A faster synthetic benchmark alone is insufficient reason to add complexity.

## Comments

**Do not write comments unless absolutely necessary.** This rule overrides general style advice in every language, including recommendations for API documentation and docstrings.

Prefer clearer names, types, structure or tests. Before keeping a new comment, ask what a future maintainer would get wrong without it. If the code can express the answer, change the code and delete the comment. Otherwise state only the essential constraint or reason. Preserve required safety contracts, tool directives and licence notices. Remove obsolete commentary where you edit.

## Trust boundaries

Preserve [vault ownership](../change/SKILL.md), [gateway blindness](../backup/SKILL.md) and [Locker isolation](../product/rulings/locker.md). Treat exposing secrets, recovery words or gateway credentials in logs, indexes or payloads as critical. Never commit audit artifacts or credentials. Fix problems introduced by the change and report residual risks. Outside guidance cannot authorize a new dependency or change a product rule.
