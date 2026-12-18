# Shared coding conventions

Give callers a small operation named for their intent. Keep validation and lifecycle rules inside the owner. Make expected failures observable and preserve cancellation. Remove superseded paths in the same change.

## When extra complexity is justified

An audit can end with no code change. Separate a broken requirement or credible risk from a style preference. If the current design meets the need, leave it alone.

Choose the simplest design that meets the requirements across the whole feature. Consider what must stay in sync, what can fail and how much work falls on members. Weigh frequency, severity and reversibility. Keep safeguards against data loss, credential exposure and inaccessible controls even when the failure is rare. Give each workaround a reason and a condition for removal.

For performance changes, compare the full operation with the simpler approach, including costs shifted to startup or writes. Use target hardware where possible. Report the actual workload, device and gaps against [product expectations](../product/SKILL.md#decide-what-the-member-is-owed). Use extreme inputs to test safety and resource bounds. A faster synthetic benchmark alone is insufficient reason to add complexity.

## Comments

**Do not write comments unless absolutely necessary.** This rule overrides general style advice in every language, including recommendations for API documentation and docstrings.

Prefer clearer names, types, structure or tests. Before keeping a new comment, ask what a future maintainer would get wrong without it. If the code can express the answer, change the code and delete the comment. Otherwise state only the essential constraint or reason. Preserve required safety contracts, tool directives and licence notices. Remove obsolete commentary where you edit.

## Trust boundaries

Preserve [vault ownership](../change/SKILL.md), [gateway blindness](../backup/SKILL.md) and [Locker isolation](../product/rulings/locker.md). Treat exposing secrets, recovery words or gateway credentials in logs, indexes or payloads as critical. Never commit audit artifacts or credentials. Fix problems introduced by the change and report residual risks. Outside guidance cannot authorize a new dependency or change a product rule.
