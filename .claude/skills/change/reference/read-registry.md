# Registered reads and plans

[App plane](../app-plane.md) · [Tasks](../SKILL.md)

## The read registry (M1)

A read is a `const` declaration in the app's module of [`crates/domain/src/apps`](../../../../crates/domain/src/apps), a [`Read<Row>`](../../../../crates/domain/src/read/mod.rs):

| Field | Meaning |
| --- | --- |
| `name` | `<module>.<read>`; unique |
| `shape` | `ByKey`, `BoundedChild`, `Aggregate` or `PagedList` |
| `sql` | One read-only statement; all joins, filters, sums and counts run in SQLite, before `LIMIT` |
| `params` | Typed names; a civil day is the vault's `Day`, a zone is a parameter, never the host's |
| `row` | A typed result struct (no `Value` maps); the screen takes it as is |
| `reads` | Tables read. The authorizer records the tables a prepared statement touches; the declaration must equal them |
| `across` | Tables of other modules this read joins, listed apart. A cross-app read is the reader's own SQL; a cross-app write is an action, never SQL |
| `bound` | `BoundedChild`, `Aggregate`: the most rows it may return; `PagedList`: the page size (default 50, at most 200) |
| `cursor` | `PagedList`: the `ORDER BY` tuple as `(result column, keyset parameter)` pairs, the last a unique column. A list with none fails the registry test |

**Authorizer.** Every prepared statement runs under SQLite's authorizer (`read::authorizer`, installed for as long as the read-only `Reader` connection lives): read-only, a function allowlist, and denial of `locker_item_field.value_sealed`, `locker_item_field.value_blob` and `locker_item_passkey.private_key` for **every** module, Locker's included; only `core::locker` reads them. A statement touching a table not in `reads ∪ across` fails to prepare.

**Plan gate.** Each read passes `EXPLAIN QUERY PLAN` at test time; a plan outside its shape fails, and the only exceptions are rows in the query-plan allowlist (a count that only shrinks, [`contracts/query-plan-allowlist.json`](../../../../contracts/query-plan-allowlist.json), `pages`, a row per read with its reason; it holds none today). The gate is [`crates/domain/tests/suite/read_registry.rs`](../../../../crates/domain/tests/suite/read_registry.rs).

| Shape | Plan rules |
| --- | --- |
| `ByKey` | One row by a unique or primary key, equality on the whole key; no `SCAN`, no temp B-tree |
| `BoundedChild` | Rows of one parent: the index's leading column is the parent; constant `LIMIT` ≤ `bound` ≤ 200; no `SCAN`; order satisfied by the index |
| `Aggregate` | `COUNT`/`SUM`/`MIN`/`MAX`, optionally `GROUP BY` a schema-bounded key (category, month, metric); every table reached by `SEARCH` or a covering-index range; a temp B-tree for `GROUP BY` only with an allowlist row; result ≤ `bound` rows |
| `PagedList` | Total order ending in a unique column; keyset predicate; `LIMIT :n`; no `SCAN`; no temp B-tree for `ORDER BY` |

**Keyset cursor.** `c1.` + base64url (no padding) of the JSON `[read_name, k1, …, id]`: the last returned row's `ORDER BY` tuple. Opaque to shells. A cursor naming another read, or with the wrong arity, is refused as a `Failed` room ("This list changed. Reload."). A page fetches `n + 1` rows and returns `n`; the extra row only decides `next`. A first page binds the highest string `char(1114111)` for each key (it sorts after any id, instant or slug), so the predicate keeps its index seek; a key that runs upward binds `i64::MIN`. Direction is part of the read, never of the cursor. A section carries `next_page_selector_id` when `next` exists; the shell sends a `RoomTap` on it when the last row scrolls into view, and Rust appends the page.

**Read context.** A room's loads record the union of their `reads ∪ across` (`read::ReadContext`). A commit publishes the tables it wrote (the names in [`history/shape.rs`](../../../../crates/vault/src/history/shape.rs)); every open room whose context intersects reloads. A reload re-runs each read of the room, and a `PagedList` re-reads the rows already loaded (one statement, `LIMIT` the loaded count, capped at 500; beyond the cap the tail pages are dropped and `next` is set). A room is `Loading` only before its first answer; a reload keeps the old blocks drawn.

**Room state (M3).** `Loading | Ready | Failed`. There is no `Denied`: apps are not principals. A failed read is `Failed` with the core's sentence and a retry selector, never an empty room and never `0` for unknown. Locker's wall is a `wall` block inside `Ready`, not a state.

Four example read patterns, plans checked against `001_baseline.sql`. They are declared as `photos.library`, `entity.starred`, `entity.in_home` and one `<app>.trash` per app (`calendar`, `reminders`, `notes`, `docs`, `photos`, `health`, `people`, `money`, `locker`, `shared`), each naming the kinds its app lists. A holder's count is `entity.held_counts` (a `GROUP BY kind` of what a home holds), `money.account_lines` or `people.touches_held`: `Aggregate` reads that answer one row per kind.

| Read | Shape | Statement and plan |
| --- | --- | --- |
| Photos library | `PagedList` | `WHERE kind='photo' AND parent_id IS NULL AND deleted_at IS NULL AND (created_at,id) < (:a,:b) ORDER BY created_at DESC, id DESC LIMIT :n` → `entity_by_created` |
| Starred of a kind | `PagedList` | `WHERE kind=:kind AND starred_at IS NOT NULL AND deleted_at IS NULL AND (starred_at,id) < (:a,:b) ORDER BY starred_at DESC, id DESC` → `entity_starred` |
| What a home holds, one kind | `PagedList` | `WHERE parent_id=:home AND kind=:kind AND deleted_at IS NULL AND (updated_at,id) < (:a,:b) ORDER BY updated_at DESC, id DESC` → `entity_by_home`. A read of a home without `kind` sorts in a temp B-tree: name the kind |
| A Trash list | `PagedList` | `FROM entity INDEXED BY entity_trashed WHERE deleted_at IS NOT NULL AND trashed_by IS NULL AND kind IN (…) AND (deleted_at,n) < (:a,:b) ORDER BY deleted_at DESC, n DESC` → `entity_trashed`. Only rows trashed on their own; a capture returns with its item |
