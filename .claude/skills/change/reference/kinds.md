# Kinds and promises

[App plane](../app-plane.md) · [Tasks](../SKILL.md)

## The kind registry and the promise charter

Each kind declares in `crates/domain` one `KINDS` row ([`kind.rs`](../../../../crates/domain/src/kind.rs), the rows in each app's module); the registry test (L7, [`kind_action_registry.rs`](../../../../crates/domain/tests/suite/kind_action_registry.rs)) took the place of `promises.rs` and fails a kind missing any of them, or whose row differs from the vault's own `entity_kind`, `home_shape` and `source_shape`. A promise that does not apply to a kind says so, with its reason (`Trash::Purged`, `Share::Never`, `Export::Within`):

| Declared | Keeps promise |
| --- | --- |
| Noun for trash and Undo ("note", "transaction") | P9 |
| Holder: which kinds it holds, and the held-count read (`Aggregate`) | P9 (N11) |
| Earlier-versions formatter | P1 |
| Export formatter and share formatter (portable file; the OS share payload) | P4 |
| Home shape (where it may sit; whether a capture may be homed in it) | P8 (S12) |
| Footers it takes (`attachments`, `linked`, `mentioned_in`, `origin`; `says` where followed) | P8, P3 |
| Trash read | P9 |

The charter is [promises](../../product/promises.md); `crates/domain/tests/suite/kind_behaviour.rs` runs trash, restore, delete forever and empty-trash for every kind. The registry tests also fail: a read with a full scan or a temp B-tree outside the allowlist; a read touching a sealed column; a `PagedList` with no cursor; an action with no inverse and no `outlined`/`owner` class; an action neither `Direct` nor `Handoff`; a screen-only action; a room whose selectors repeat (held by `Sel::finish`, which refuses the room, exercised across the room snapshot suites in `crates/screens/tests/suite/`).
