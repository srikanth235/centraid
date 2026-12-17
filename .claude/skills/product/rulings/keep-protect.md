# Keep and protect

The vault, Locker, who may open what, and what never leaves the phone.

## The vault

- **A first-party app is the owner's own screen, not a principal.** It declares what it reads and invokes at build time and a tripwire fails the build when it strays. Do not add grants, scopes a member can revoke, or an "app permissions" plane.
- **Every writer goes through the same domain operations.** Commands, imports, the assistant, a phone follower: one door, one set of invariants. If a rule lives only in one screen, it is not a rule.
- **A mechanism with no producer and no consumer leaves the schema.** Intent belongs in an issue, not in dormant DDL, a reserved column or a flag nothing reads. A wire field no table can fill is reserved or deleted.
- **Identity is never taken from a value.** Two documents with identical bytes are two documents with independent histories. A drive row is the document wrapper, never the content hash. A merchant is not a person.
- **The vault keeps no record of what the member asked for.** No activity feed, no journal of typed words that survives "Delete forever". It keeps only what it needs to avoid doing a thing twice and to tell which copy is ahead.
- **Page-hash stability (`auto_vacuum = NONE`, never `VACUUM`).** Backup snapshots divide `vault.db` into 64 KiB page ranges named by their byte hashes; `VACUUM` or `auto_vacuum` would renumber every page and turn an incremental backup into a full re-upload. `auto_vacuum = NONE` stays fixed at founding and `VACUUM` never runs; deleted cells are zeroed in place under `secure_delete = ON`, and bounded keyframe revision compaction (`history::compact_step`) reclaims redundant intermediate history rows and unreferenced `revision_blob` hashes without moving pages.
- **Health metric bounds live in the database, and timestamps accept pre-1970 instants.** `health_metric` stores `min_value` and `max_value` per metric and SQLite triggers (`measurement_bounds_on_insert`, `measurement_bounds_on_update`) enforce them at the engine rather than duplicating bounds in code. Event/media/health instants (`photo.taken_at`, `workout.starts`, `touch.starts`, `reading.at`) store signed `i64` UTC milliseconds without a `>= 0` floor so pre-1970 historical records and photos stay exact.

[Locker and locked-state exceptions](locker.md) · [Identity and enrollment](identity.md) · [Organize](links.md)
