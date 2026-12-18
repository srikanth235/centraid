# Shared coding conventions

Give callers a small operation named for their intent. Keep validation and lifecycle rules inside the owner. Make expected failures observable and preserve cancellation. Remove superseded paths in the same change.

## Comments

Default to none. Prefer clearer names, types, tests or smaller functions. Keep a comment only for a reason the code cannot express, such as a safety invariant, a linked platform workaround or an owner decision someone might otherwise undo. Apply this to documentation comments too. Remove obsolete commentary where you edit. Avoid history, restating code, commented-out code and unsupported TODOs.

## Trust boundaries

Preserve [vault ownership](../change/SKILL.md), [gateway blindness](../backup/SKILL.md) and [Locker isolation](../product/rulings/locker.md). Treat exposing secrets, recovery words or gateway credentials in logs, indexes or payloads as critical. Never commit audit artifacts or credentials. Fix problems introduced by the change and report residual risks. Outside guidance cannot authorize a new dependency or change a product rule.
