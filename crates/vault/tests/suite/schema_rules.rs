//! The rules of the kernel are also in the database (#1214, K1): each test writes the bad row with
//! raw SQL on a founded vault and the database itself refuses it, and a good row of the same shape
//! is taken, so a refusal is the rule's and not a typo's.
//!
//! The rules of the app tables (a task's due, a budget, a workout, an event's alerts...) are held by
//! the same file, each proved by the lane that owns the app. The last test is the one rule every
//! table shares: every instant column is an INTEGER epoch-ms timestamp.

use crate::common;

use std::fmt::Write as _;

const AT: i64 = 1_772_355_600_000;
const EARLIER: i64 = AT - 3_600_000;
const LATER: i64 = AT + 3_600_000;

/// A canonical 16-byte UUIDv7 SQL BLOB literal.
fn id(n: u64) -> String {
    format!("x'01900000000070008000{n:012x}'")
}

/// The raw 16 bytes for `id(n)`, for parameterized rusqlite queries.
fn id_bytes(n: u64) -> [u8; 16] {
    centraid_vault::id::parse_id_bytes(&format!("01900000-0000-7000-8000-{n:012x}"))
        .expect("canonical UUIDv7")
}

/// Format a seeded slug or UUID string as a SQL BLOB literal `x'...'`.
fn id_blob(slug: &str) -> String {
    let bytes = centraid_vault::id::parse_id_bytes(slug).expect("valid id or slug");
    let mut out = String::with_capacity(3 + bytes.len() * 2);
    out.push_str("x'");
    for b in bytes {
        let _ = write!(&mut out, "{b:02x}");
    }
    out.push('\'');
    out
}

/// Format a 32-byte blob hash SQL literal `x'...'`.
fn blob_hash(byte: u8) -> String {
    format!("x'{}'", format!("{byte:02x}").repeat(32))
}

struct World {
    scratch: common::Scratch,
}

impl World {
    fn new(seed: &str) -> Self {
        Self {
            scratch: common::Scratch::founded(seed).expect("a vault"),
        }
    }

    /// Raw SQL in a commit: `Ok` when the database took it.
    fn raw(&self, sql: &str) -> Result<(), String> {
        let run = || -> rusqlite::Result<()> {
            let mut db = rusqlite::Connection::open(self.scratch.vault.path())?;
            db.pragma_update(None, "foreign_keys", true)?;
            db.execute(
                "ATTACH ?1 AS idx",
                [self
                    .scratch
                    .vault
                    .path()
                    .with_extension("index.db")
                    .to_str()
                    .unwrap()],
            )?;
            let transaction = db.transaction()?;
            transaction.execute_batch(sql)?;
            transaction.commit()
        };
        run().map_err(|error| error.to_string())
    }

    fn takes(&self, sql: &str) {
        if let Err(why) = self.raw(sql) {
            panic!("the database refused a good row: {sql}\n{why}");
        }
    }

    /// The database refuses `sql` for a rule it holds. A statement that fails for another reason (a
    /// typo, a missing column, a STRICT type mismatch) is a broken test, not a held rule, and fails here.
    fn refuses(&self, sql: &str) -> String {
        match self.raw(sql) {
            Ok(()) => panic!("the database took what it should refuse: {sql}"),
            Err(why) => {
                for not_a_rule in [
                    "no such",
                    "syntax error",
                    "has no column",
                    "datatype mismatch",
                    "cannot store",
                ] {
                    assert!(
                        !why.contains(not_a_rule),
                        "`{sql}` failed for a reason that is not a held rule ({not_a_rule}): {why}"
                    );
                }
                why
            }
        }
    }

    fn refuses_with(&self, sql: &str, fragment: &str) {
        let why = self.refuses(sql);
        assert!(
            why.contains(fragment),
            "`{sql}` was refused, but not by the rule named `{fragment}`: {why}"
        );
    }

    /// The database refuses `sql` specifically for a SQLite STRICT column type mismatch.
    fn refuses_strict_type(&self, sql: &str) {
        match self.raw(sql) {
            Ok(()) => panic!("the database took a wrong STRICT type: {sql}"),
            Err(why) => assert!(
                why.contains("cannot store"),
                "`{sql}` failed, but not with a STRICT type refusal: {why}"
            ),
        }
    }

    /// An entity of `kind` in the first home its kind's `home_shape` allows, made first when it
    /// has to be (a kind with `may_be_top = 0`); an empty title for a kind that takes none.
    fn entity_in(&self, n: u64, kind: &str) -> String {
        let (needs_home, named): (bool, bool) = self
            .scratch
            .vault
            .read(|c| {
                Ok(c.query_row(
                    "SELECT may_be_top = 0, may_be_named FROM entity_kind WHERE code = ?1",
                    [kind],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?)
            })
            .expect("a kind");
        let eid = id(n);
        let title = if named { "x" } else { "" };
        if needs_home {
            let home_kind: String = self
                .scratch
                .vault
                .read(|c| {
                    Ok(c.query_row(
                        "SELECT home_kind FROM home_shape WHERE kind = ?1 ORDER BY home_kind LIMIT 1",
                        [kind],
                        |r| r.get(0),
                    )?)
                })
                .expect("a home kind");
            let home = self.entity_in(n + 5_000, &home_kind);
            self.takes(&format!(
                "INSERT INTO entity (id, kind, title, parent_id, parent_kind, created_at, updated_at)
                 VALUES ({eid}, '{kind}', '{title}', {home}, '{home_kind}', {AT}, {AT})"
            ));
        } else {
            self.takes(&format!(
                "INSERT INTO entity (id, kind, title, created_at, updated_at)
                 VALUES ({eid}, '{kind}', '{title}', {AT}, {AT})"
            ));
        }
        eid
    }

    fn entity(&self, n: u64, kind: &str, title: &str) -> String {
        let eid = id(n);
        self.takes(&format!(
            "INSERT INTO entity (id, kind, title, created_at, updated_at)
             VALUES ({eid}, '{kind}', '{title}', {AT}, {AT})"
        ));
        eid
    }
}

// ---------------------------------------------------------------------------------------------
// A17: an entity id is a 16-byte BLOB (UUIDv7 or seeded UUIDv8 slug)
// ---------------------------------------------------------------------------------------------

#[test]
fn an_entity_id_is_a_lowercase_uuidv7_or_a_slug_of_its_own_kind() {
    let w = World::new("rules_ids");
    w.entity(1, "note", "good");
    // Wrong-length blobs (0, 15, 17 bytes) are refused by CHECK (length(id) = 16).
    for bad_blob in [
        "x''",
        "x'019000000000700080000000000001'",
        "x'0190000000007000800000000000000001'",
    ] {
        w.refuses(&format!(
            "INSERT INTO entity (id, kind, title, created_at, updated_at)
             VALUES ({bad_blob}, 'note', 'x', {AT}, {AT})"
        ));
    }
    // Non-BLOB values are refused by STRICT typing.
    for bad_non_blob in ["'n1'", "'01900000-0000-7000-8000-000000000002'", "123"] {
        w.refuses_strict_type(&format!(
            "INSERT INTO entity (id, kind, title, created_at, updated_at)
             VALUES ({bad_non_blob}, 'note', 'x', {AT}, {AT})"
        ));
    }
    // A seeded UUIDv8 slug is a valid 16-byte BLOB.
    let holiday = id_blob("tag:holiday");
    w.takes(&format!(
        "INSERT INTO entity (id, kind, title, created_at, updated_at)
         VALUES ({holiday}, 'tag', 'Holiday', {AT}, {AT})"
    ));
}

// ---------------------------------------------------------------------------------------------
// A2: one exact format per time
// ---------------------------------------------------------------------------------------------

#[test]
fn a_floating_time_has_no_seconds_and_a_zoned_one_is_an_instant() {
    let w = World::new("rules_times");
    let ev = id(2);
    let cal_default = id_blob("calendar:default");
    w.takes(&format!(
        "INSERT INTO entity (id, kind, title, parent_id, parent_kind, created_at, updated_at)
         VALUES ({ev}, 'event', 'Lunch', {cal_default}, 'calendar', {AT}, {AT})"
    ));
    w.refuses(&format!(
        "INSERT INTO event (id, starts, timing) VALUES ({ev}, '2026-03-02T09:00:30', 'floating')"
    ));
    w.refuses(&format!(
        "INSERT INTO event (id, starts, timing, zone) VALUES ({ev}, '2026-03-02T09:00', 'zoned', 'UTC')"
    ));
    w.refuses(&format!(
        "INSERT INTO event (id, starts, timing) VALUES ({ev}, '2026-03-02 09:00', 'floating')"
    ));
    w.takes(&format!(
        "INSERT INTO event (id, starts, timing) VALUES ({ev}, '2026-03-02T09:00', 'floating')"
    ));
}

// ---------------------------------------------------------------------------------------------
// A19: one home column, a shape for it, one loop check
// ---------------------------------------------------------------------------------------------

#[test]
fn a_home_is_of_a_kind_the_shape_allows_and_never_a_loop() {
    let w = World::new("rules_homes");
    let book = w.entity(3, "notebook", "Book");
    let inner = w.entity(4, "notebook", "Inner");
    let folder = w.entity(5, "folder", "Folder");
    w.takes(&format!(
        "UPDATE entity SET parent_id = {book}, parent_kind = 'notebook' WHERE id = {inner}"
    ));
    // A note sits in a notebook, not in a folder; a document in a folder, not a notebook.
    let note = w.entity(6, "note", "N");
    let doc = w.entity(7, "document", "D");
    w.refuses(&format!(
        "UPDATE entity SET parent_id = {folder}, parent_kind = 'folder' WHERE id = {note}"
    ));
    w.refuses(&format!(
        "UPDATE entity SET parent_id = {book}, parent_kind = 'notebook' WHERE id = {doc}"
    ));
    // The home's kind is the home's: a lie about it is refused.
    w.refuses(&format!(
        "UPDATE entity SET parent_id = {book}, parent_kind = 'folder' WHERE id = {note}"
    ));
    w.takes(&format!(
        "UPDATE entity SET parent_id = {book}, parent_kind = 'notebook' WHERE id = {note}"
    ));
    // A home with a loop in it, and a thing in itself.
    w.refuses_with(
        &format!(
            "UPDATE entity SET parent_id = {inner}, parent_kind = 'notebook' WHERE id = {book}"
        ),
        "no loops",
    );
    w.refuses(&format!(
        "UPDATE entity SET parent_id = {book}, parent_kind = 'notebook' WHERE id = {book}"
    ));
    // An event needs a home (a calendar).
    w.refuses(&format!(
        "INSERT INTO entity (id, kind, title, created_at, updated_at)
         VALUES ({}, 'event', 'orphan', {AT}, {AT})",
        id(8)
    ));
}

// ---------------------------------------------------------------------------------------------
// A13, A14, A10: trash, shelves and arrival are columns with their own rules
// ---------------------------------------------------------------------------------------------

#[test]
fn a_trashed_by_names_a_trash_and_an_arrival_has_both_its_words() {
    let w = World::new("rules_trash");
    let note = w.entity(9, "note", "N");
    let book = w.entity(10, "notebook", "B");
    w.refuses(&format!(
        "UPDATE entity SET trashed_by = {book} WHERE id = {note}"
    ));
    w.takes(&format!(
        "UPDATE entity SET deleted_at = {AT}, purge_at = {AT}, trashed_by = {book} WHERE id = {note}"
    ));
    w.refuses(&format!(
        "UPDATE entity SET deleted_at = {AT} WHERE id = {book}"
    ));
    w.refuses(&format!(
        "UPDATE entity SET arrived_via = 'vcard' WHERE id = {book}"
    ));
    w.refuses(&format!(
        "UPDATE entity SET arrived_via = 'telepathy', arrived_label = 'x' WHERE id = {book}"
    ));
    // A way in brings in only the kinds `arrival_via_kind` says: a vCard a person, not a notebook.
    w.refuses_with(
        &format!(
            "UPDATE entity SET arrived_via = 'vcard', arrived_label = 'contacts.vcf' WHERE id = {book}"
        ),
        "FOREIGN KEY",
    );
    let person = w.entity(70, "person", "P");
    w.refuses_with(
        &format!(
            "UPDATE entity SET arrived_via = 'markdown', arrived_label = 'a.md' WHERE id = {person}"
        ),
        "FOREIGN KEY",
    );
    w.takes(&format!(
        "UPDATE entity SET arrived_via = 'vcard', arrived_label = 'contacts.vcf' WHERE id = {person}"
    ));
    // The pairs are rows too: a pair names a way in and a kind, and a way in is brought to a kind once.
    w.refuses("INSERT INTO arrival_via_kind (via, entity_kind) VALUES ('telepathy', 'person')");
    w.refuses("INSERT INTO arrival_via_kind (via, entity_kind) VALUES ('vcard', 'unicorn')");
    w.refuses(&format!(
        "UPDATE entity SET starred_at = -1 WHERE id = {book}"
    ));
    w.takes(&format!(
        "UPDATE entity SET starred_at = {AT} WHERE id = {book}"
    ));
}

// ---------------------------------------------------------------------------------------------
// A4: a `linked` edge joins only linkable kinds, is unique per pair, and its ends never change
// ---------------------------------------------------------------------------------------------

#[test]
fn a_link_joins_only_linkable_kinds_and_never_links_an_item_to_itself() {
    let w = World::new("rules_links");
    let a = w.entity(11, "note", "A");
    let b = w.entity(12, "person", "B");
    let reading = w.entity(13, "reading", "");
    w.takes(&format!("INSERT INTO person (id) VALUES ({b})"));
    w.refuses(&format!(
        "INSERT INTO edge (from_id, rel, to_id, created_at) VALUES ({a}, 'linked', {a}, {AT})"
    ));
    w.refuses_with(
        &format!(
            "INSERT INTO edge (from_id, rel, to_id, created_at) VALUES ({a}, 'linked', {reading}, {AT})"
        ),
        "no edge of this relation",
    );
    w.takes(&format!(
        "INSERT INTO edge (from_id, rel, to_id, created_at) VALUES ({a}, 'linked', {b}, {AT})"
    ));
}

#[test]
fn a_link_pair_is_one_row_and_its_ends_never_change() {
    let w = World::new("rules_k5_link");
    let a = w.entity(100, "note", "A");
    let b = w.entity(101, "person", "B");
    let c = w.entity(102, "task", "C");
    w.takes(&format!(
        "INSERT INTO edge (from_id, rel, to_id, created_at) VALUES ({a}, 'linked', {b}, {AT})"
    ));
    w.refuses_with(
        &format!(
            "INSERT INTO edge (from_id, rel, to_id, created_at) VALUES ({a}, 'linked', {b}, {AT})"
        ),
        "UNIQUE",
    );
    w.refuses_with(
        &format!("UPDATE edge SET to_id = {c} WHERE from_id = {a} AND rel = 'linked'"),
        "never change",
    );
    w.refuses_with(
        &format!("UPDATE edge SET from_id = {c} WHERE from_id = {a} AND rel = 'linked'"),
        "never change",
    );
    // Purging an end takes the edge (ON DELETE CASCADE).
    w.takes(&format!("DELETE FROM entity WHERE id = {b}"));
    assert_eq!(
        w.scratch
            .vault
            .read(|c| Ok(c.query_row(
                "SELECT COUNT(*) FROM edge WHERE rel = 'linked'",
                [],
                |r| r.get::<_, i64>(0)
            )?))
            .expect("reads"),
        0
    );
}

#[test]
fn a_mention_names_a_linkable_item_or_waits_and_belongs_to_an_existing_source() {
    let w = World::new("rules_k5_mention");
    let note = w.entity(103, "note", "N");
    let item = w.entity(104, "person", "P");
    let tag = w.entity(105, "tag", "T");
    let reading = w.entity(106, "reading", "");
    w.takes(&format!("INSERT INTO note (id) VALUES ({note})"));
    w.takes(&format!(
        "INSERT INTO mention (token_id, source_id, token_index, wikilink) VALUES (randomblob(16), {note}, 0, 'waits')"
    ));
    let bind = |id: &str| {
        format!(
            "INSERT INTO mention_match SELECT token_id, source_id, {id}, 0 FROM mention WHERE source_id = {note}"
        )
    };
    for bad in [&tag, &reading, &note] {
        w.refuses_with(&bind(bad), "cannot mention");
    }
    w.takes(&bind(&item));
    w.refuses(&format!(
        "UPDATE mention_match SET target_id = {tag} WHERE source_id = {note}"
    ));
    w.refuses(&format!(
        "UPDATE mention SET source_id = {item} WHERE source_id = {note}"
    ));
    w.takes(&format!(
        "INSERT INTO mention (token_id, source_id, token_index, wikilink) VALUES (randomblob(16), {item}, 1, 'x')"
    ));
    w.refuses("INSERT INTO mention (token_id, source_id, token_index, wikilink) VALUES (randomblob(16), x'00000000000000000000000000000000', 0, 'x')");
    w.refuses(&format!(
        "INSERT INTO mention (token_id, source_id, token_index, wikilink) VALUES (randomblob(16), {note}, 2, '  ')"
    ));
}

#[test]
fn an_edge_joins_the_kinds_a_shape_names_and_wears_what_the_shape_allows() {
    let w = World::new("rules_k5_edge");
    let note = w.entity(107, "note", "N");
    let person = w.entity(108, "person", "P");
    let other = w.entity(109, "person", "Q");
    let album = w.entity(110, "album", "A");
    let photo = w.entity(111, "photo", "F");
    let task = w.entity(112, "task", "T");
    let relation = w.entity(113, "relation", "Friend");
    let tag = w.entity(114, "tag", "t");
    let insert = |from: &str, rel: &str, to: &str, extra_cols: &str, extra_vals: &str| {
        format!(
            "INSERT INTO edge (from_id, rel, to_id, created_at{extra_cols}) VALUES ({from}, '{rel}', {to}, {AT}{extra_vals})"
        )
    };
    // The rows a shape says, and one of each way to be refused.
    w.takes(&insert(&note, "about", &person, "", ""));
    w.refuses_with(
        &insert(&person, "about", &note, "", ""),
        "no edge of this relation",
    );
    w.refuses_with(
        &insert(&note, "about", &tag, "", ""),
        "no edge of this relation",
    );
    w.refuses_with(
        &insert(&note, "nonsense", &person, "", ""),
        "no edge of this relation",
    );
    w.refuses(&insert(&note, "about", &note, "", ""));
    // A duplicate is refused, with or without a label.
    w.refuses_with(&insert(&note, "about", &person, "", ""), "UNIQUE");
    // A label exactly where the shape names a label kind, and of that kind.
    w.refuses_with(
        &insert(&person, "related", &other, "", ""),
        "no edge of this relation",
    );
    w.refuses_with(
        &insert(
            &person,
            "related",
            &other,
            ", label_key",
            &format!(", {tag}"),
        ),
        "no edge of this relation",
    );
    w.takes(&insert(
        &person,
        "related",
        &other,
        ", label_key",
        &format!(", {relation}"),
    ));
    w.refuses_with(
        &insert(
            &note,
            "about",
            &other,
            ", label_key",
            &format!(", {relation}"),
        ),
        "no edge of this relation",
    );
    w.refuses_with(
        &format!("UPDATE edge SET label_key = x'' WHERE from_id = {person}"),
        "never change",
    );
    // A nullable label cascades independently of both ends and unrelated edges.
    w.takes(&format!("DELETE FROM entity WHERE id = {relation}"));
    let db = rusqlite::Connection::open(w.scratch.vault.path()).unwrap();
    let remaining: (i64, i64) = db
        .query_row(
            &format!(
                "SELECT count(*), count(label_id) FROM edge WHERE from_id IN ({person}, {note})"
            ),
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(remaining, (1, 0));
    // A place only where the relation is ordered, on insert and on update.
    w.refuses_with(
        &insert(&task, "about", &person, ", position", ", 1.0"),
        "no edge of this relation",
    );
    w.takes(&insert(&album, "contains", &photo, ", position", ", 1.0"));
    w.takes(&format!(
        "UPDATE edge SET position = 0.5 WHERE from_id = {album}"
    ));
    w.refuses_with(
        &format!("UPDATE edge SET position = 3.0 WHERE from_id = {note}"),
        "keep a place",
    );
    // An anchor only where the shape is anchored, an object, with its version.
    w.refuses_with(
        &insert(&task, "about", &person, ", anchor", ", '{\"v\":1}'"),
        "no edge of this relation",
    );
    w.refuses(&insert(
        &note,
        "about",
        &other,
        ", anchor",
        ", '{\"from\":1}'",
    ));
    w.refuses(&insert(&note, "about", &other, ", anchor", ", '[1]'"));
    w.refuses(&insert(&note, "about", &other, ", anchor", ", 'nope'"));
    w.takes(&insert(
        &note,
        "about",
        &other,
        ", anchor",
        ", '{\"v\":1,\"from\":1}'",
    ));
    w.takes(&format!(
        "UPDATE edge SET anchor = '{{\"v\":1}}' WHERE from_id = {note} AND to_id = {person}"
    ));
    w.refuses(&format!(
        "UPDATE edge SET anchor = '{{\"from\":1}}' WHERE from_id = {note} AND to_id = {person}"
    ));
    w.takes(&insert(&task, "about", &person, "", ""));
    w.refuses_with(
        &format!("UPDATE edge SET anchor = '{{\"v\":1}}' WHERE from_id = {task}"),
        "cannot carry an anchor",
    );
    // An edge's ends never change.
    w.refuses_with(
        &format!("UPDATE edge SET to_id = {other} WHERE from_id = {note} AND to_id = {person}"),
        "never change",
    );
    w.refuses_with(
        &format!("UPDATE edge SET rel = 'with' WHERE from_id = {note} AND to_id = {person}"),
        "never change",
    );
}

#[test]
fn the_edge_trigger_joins_exactly_the_pairs_edge_shape_says_over_every_pair_of_kinds() {
    let w = World::new("rules_k5_matrix");
    let kinds: Vec<(String, bool)> = w
        .scratch
        .vault
        .read(|c| {
            let mut s = c.prepare("SELECT code, linkable FROM entity_kind ORDER BY code")?;
            Ok(s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<Vec<(String, bool)>>>()?)
        })
        .expect("kinds");
    let rels: Vec<String> = w
        .scratch
        .vault
        .read(|c| {
            let mut s = c.prepare("SELECT DISTINCT rel FROM edge_shape")?;
            Ok(s.query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<Vec<String>>>()?)
        })
        .expect("rels");
    let mut n = 200u64;
    let ends: Vec<(String, [u8; 16], bool)> = kinds
        .iter()
        .map(|(kind, linkable)| {
            n += 1;
            let _ = w.entity_in(n, kind);
            (kind.clone(), id_bytes(n), *linkable)
        })
        .collect();
    let seconds: Vec<(String, [u8; 16], bool)> = kinds
        .iter()
        .map(|(kind, linkable)| {
            n += 1;
            let _ = w.entity_in(n, kind);
            (kind.clone(), id_bytes(n), *linkable)
        })
        .collect();
    // (rel, from kind, to kind, label kind) as the table has them.
    let shapes: Vec<(String, String, String, Option<String>)> = w
        .scratch
        .vault
        .read(|c| {
            let mut s = c.prepare("SELECT rel, from_kind, to_kind, label_kind FROM edge_shape")?;
            Ok(
                s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                    .collect::<rusqlite::Result<Vec<_>>>()?,
            )
        })
        .expect("shapes");
    let _ = w.entity_in(n + 1, "relation");
    let label_bytes = id_bytes(n + 1);
    let empty_label: &[u8] = &[];
    let (mut took, mut refused) = (0, 0);
    w.scratch
        .vault
        .commit(|tx| {
            let c = tx.connection();
            for rel in &rels {
                for (fk, fid, flink) in &ends {
                    for (tk, tid, tlink) in &seconds {
                        let shape = shapes.iter().find(|(r, f, t, _)| {
                            r == rel
                                && (f == fk || (f == "*" && *flink))
                                && (t == tk || (t == "*" && *tlink))
                        });
                        let label_slice: &[u8] = if shape.and_then(|s| s.3.as_ref()).is_some() {
                            &label_bytes[..]
                        } else {
                            empty_label
                        };
                        c.execute_batch("SAVEPOINT pair")?;
                        let done = c
                            .prepare_cached(
                                "INSERT INTO edge (from_id, rel, to_id, label_key, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                            )?
                            .execute(rusqlite::params![&fid[..], rel, &tid[..], label_slice, AT]);
                        c.execute_batch("ROLLBACK TO pair; RELEASE pair")?;
                        assert_eq!(done.is_ok(), shape.is_some(), "{rel}: {fk} -> {tk}: {done:?}");
                        if done.is_ok() { took += 1 } else { refused += 1 }
                    }
                }
            }
            Ok(())
        })
        .expect("the matrix commits");
    assert!(took > 40 && refused > 3_000, "{took} {refused}");
}

// ---------------------------------------------------------------------------------------------
// A1, J1: a column that depends on a lookup row's attribute is held by a key, not a list
// ---------------------------------------------------------------------------------------------

#[test]
fn a_collection_colour_is_a_palette_key_and_a_label_wears_none() {
    let w = World::new("rules_colours");
    let tag = w.entity(14, "tag", "t");
    let list = w.entity(16, "list", "l");
    w.refuses(&format!(
        "INSERT INTO grouping (is_label, id, kind) VALUES (1, {tag}, 'tag')"
    ));
    w.refuses(&format!(
        "INSERT INTO grouping (is_label, id, kind, key) VALUES (0, {list}, 'list', 't')"
    ));
    w.refuses(&format!(
        "INSERT INTO grouping (is_label, id, kind, key, color) VALUES (1, {tag}, 'tag', 't', 'blue')"
    ));
    w.takes(&format!(
        "INSERT INTO grouping (is_label, id, kind, key) VALUES (1, {tag}, 'tag', 't')"
    ));
    w.refuses(&format!(
        "INSERT INTO grouping (id, kind, color) VALUES ({list}, 'list', 'chartreuse')"
    ));
    w.takes(&format!(
        "INSERT INTO grouping (id, kind, color) VALUES ({list}, 'list', 'rose')"
    ));
}

#[test]
fn a_derivative_is_a_file_or_text_as_its_variant_says() {
    let w = World::new("rules_derivatives");
    let hash = blob_hash(0xaa);
    w.takes(&format!("INSERT INTO blob (hash, size) VALUES ({hash}, 1)"));
    let row = |variant: &str, out: &str, media: &str, text: &str| {
        format!(
            "INSERT INTO derivative (blob, variant, out, media_type, text, created_at)
             VALUES ({hash}, '{variant}', {out}, {media}, {text}, {AT})"
        )
    };
    w.refuses(&row("thumb", "NULL", "NULL", "'x'"));
    w.refuses(&row("text", &hash, "'image/png'", "NULL"));
    w.refuses(&row("hologram", "NULL", "NULL", "'x'"));
    w.takes(&row("thumb", &hash, "'image/png'", "NULL"));
    w.takes(&row("text", "NULL", "NULL", "'words'"));
}

#[test]
fn an_origin_fills_the_kind_its_system_says_and_only_a_phone_store_retires_or_names_a_device() {
    let w = World::new("rules_origins");
    let book = w.entity(17, "notebook", "B");
    let account = w.entity(18, "account", "A");
    let origin = |n: u64, sys: &str, extra: &str| {
        format!(
            "INSERT INTO origin (id, system, ref, label, created_at {}) VALUES ({}, '{sys}', '{sys}-{n}', 'l', {AT} {})",
            extra.split('|').next().unwrap_or(""),
            id(n),
            extra.split('|').nth(1).unwrap_or("")
        )
    };
    w.refuses(&origin(1001, "telepathy", ""));
    w.refuses(&origin(1002, "statement", ", device_id|, 'phone-1'"));
    w.refuses(&origin(1003, "statement", &format!(", retired_at|, {AT}")));
    w.refuses(&origin(
        1004,
        "calendar",
        &format!(", fills, fills_kind|, {book}, 'notebook'"),
    ));
    w.takes(&origin(1005, "calendar", ", device_id|, 'phone-1'"));
    w.takes(&format!(
        "INSERT INTO origin (id, system, ref, label, created_at, fills, fills_kind)
         VALUES ({}, 'statement', 's', 'l', {AT}, {account}, 'account')",
        id(1006)
    ));
}

// ---------------------------------------------------------------------------------------------
// K9: following. What the engine says of a store, the database refuses of any writer
// ---------------------------------------------------------------------------------------------

#[test]
fn a_source_is_of_a_kind_its_system_yields_and_names_a_device_only_where_its_system_does() {
    let w = World::new("rules_sources");
    let person = w.entity(30, "person", "Ada");
    let event_home = w.entity(31, "calendar", "C");
    let reading = w.entity(32, "reading", "");
    let o_contacts = id(1010);
    let o_health = id(1011);
    let o_bank = id(1012);
    w.takes(&format!(
        "INSERT INTO origin (id, system, ref, label, device_id, created_at)
         VALUES ({o_contacts}, 'contacts', 'icloud', 'iCloud', 'phone-1', {AT}),
                ({o_health}, 'health', 'Health', 'Health', 'phone-1', {AT})"
    ));
    w.takes(&format!(
        "INSERT INTO origin (id, system, ref, label, created_at, fills, fills_kind)
         VALUES ({o_bank}, 'statement', 'bank', 'Bank', {AT}, {}, 'account')",
        w.entity(33, "account", "A")
    ));
    let source = |n: u64,
                  ext: &str,
                  origin: &str,
                  system: &str,
                  device: &str,
                  entity: &str,
                  kind: &str| {
        format!(
            "INSERT INTO source (stated_shape, id, origin_id, system, external_id, device_id, entity_id, entity_kind, stated, seen_at)
             VALUES (1, {}, {origin}, '{system}', '{ext}', {device}, {entity}, '{kind}', '{{}}', {AT})",
            id(n)
        )
    };
    // `source_shape` says which kinds a system yields: contacts yield a person, not a calendar or reading.
    w.refuses(&source(
        1020,
        "s1",
        &o_contacts,
        "contacts",
        "'phone-1'",
        &event_home,
        "calendar",
    ));
    w.refuses(&source(
        1021,
        "s2",
        &o_contacts,
        "contacts",
        "'phone-1'",
        &reading,
        "reading",
    ));
    w.takes(&source(
        1022,
        "s3",
        &o_contacts,
        "contacts",
        "'phone-1'",
        &person,
        "person",
    ));
    // `health` yields a reading (and a workout): both rows are in the shape table.
    w.takes(&source(
        1023,
        "s4",
        &o_health,
        "health",
        "'phone-1'",
        &reading,
        "reading",
    ));
    // A source's system is its origin's.
    w.refuses(&source(
        1024,
        "s5",
        &o_health,
        "contacts",
        "'phone-1'",
        &person,
        "person",
    ));
    // Only a system that names a device may name one on a source.
    let txn = w.entity(34, "txn", "T");
    w.refuses(&source(
        1025,
        "s6",
        &o_bank,
        "statement",
        "'phone-1'",
        &txn,
        "txn",
    ));
    w.takes(&source(
        1026,
        "s6",
        &o_bank,
        "statement",
        "NULL",
        &txn,
        "txn",
    ));
    // A record is one source of an origin: the key is the record's id and the install.
    w.refuses(&source(
        1027,
        "s3",
        &o_contacts,
        "contacts",
        "'phone-1'",
        &person,
        "person",
    ));
}

#[test]
fn a_cursor_is_one_installs_and_a_retired_origin_holds_none() {
    let w = World::new("rules_cursors");
    let origin = |n: u64, system: &str, extra_columns: &str, extra_values: &str| {
        format!(
            "INSERT INTO origin (id, system, ref, label, created_at {extra_columns})
             VALUES ({}, '{system}', 'ref-{n}', 'l', {AT} {extra_values})",
            id(n)
        )
    };
    // A cursor without the install that read it, or on a store that names no device.
    w.refuses(&origin(1030, "health", ", cursor", ", 'token'"));
    w.refuses(&origin(1031, "statement", ", cursor", ", 'token'"));
    w.takes(&origin(
        1032,
        "health",
        ", cursor, device_id",
        ", 'token', 'phone-1'",
    ));
    // A retired origin keeps its row but not its position.
    w.refuses(&origin(
        1033,
        "health",
        ", cursor, device_id, retired_at",
        &format!(", 'token', 'phone-1', {AT}"),
    ));
    w.takes(&origin(
        1034,
        "health",
        ", device_id, retired_at",
        &format!(", 'phone-1', {AT}"),
    ));
    w.refuses(&format!(
        "UPDATE origin SET cursor = 'token' WHERE id = {}",
        id(1034)
    ));
    w.takes(&format!(
        "UPDATE origin SET retired_at = {AT}, cursor = NULL WHERE id = {}",
        id(1032)
    ));
    w.refuses(&format!(
        "UPDATE origin SET cursor = 'token' WHERE id = {}",
        id(1032)
    ));
    w.takes(&format!(
        "UPDATE origin SET retired_at = NULL, cursor = 'token' WHERE id = {}",
        id(1032)
    ));
}

#[test]
fn the_owner_is_nobodys_record_and_a_purged_rows_source_never_takes_a_row_again() {
    let w = World::new("rules_owner_tombstone");
    let owner_str = w
        .scratch
        .vault
        .self_id()
        .expect("a read")
        .expect("an owner");
    let owner = id_blob(&owner_str);
    let ada = w.entity(40, "person", "Ada");
    let grace = w.entity(41, "person", "Grace");
    let orig = id(1040);
    w.takes(&format!(
        "INSERT INTO origin (id, system, ref, label, device_id, created_at)
         VALUES ({orig}, 'contacts', 'icloud', 'iCloud', 'phone-1', {AT})"
    ));
    let source = |n: u64, ext: &str, entity: &str| {
        format!(
            "INSERT INTO source (stated_shape, id, origin_id, system, external_id, device_id, entity_id, entity_kind, stated, seen_at)
             VALUES (1, {}, {orig}, 'contacts', '{ext}', 'phone-1', {entity}, 'person', '{{}}', {AT})",
            id(n)
        )
    };
    w.refuses_with(&source(1041, "s0", &owner), "never names the vault's owner");
    let s1 = id(1042);
    w.takes(&source(1042, "s1", &ada));
    w.refuses_with(
        &format!("UPDATE source SET entity_id = {owner} WHERE id = {s1}"),
        "never names the vault's owner",
    );
    // Turning the source into a tombstone clears entity_id, entity_kind, stated, stated_title, gone_at.
    w.takes(&format!(
        "UPDATE source SET entity_id = NULL, entity_kind = NULL, stated_shape = NULL, stated = NULL, stated_title = NULL, gone_at = NULL WHERE id = {s1}"
    ));
    w.takes(&format!("DELETE FROM entity WHERE id = {ada}"));
    // A tombstone cannot carry `stated` and never takes a row again.
    w.refuses(&format!(
        "UPDATE source SET stated = '{{\"title\":\"Ada\"}}' WHERE id = {s1}"
    ));
    w.refuses_with(
        &format!(
            "UPDATE source SET entity_id = {grace}, entity_kind = 'person', stated = '{{}}' WHERE id = {s1}"
        ),
        "never takes a row again",
    );
    // A source that still has a row is another matter: a merge moves it to another row.
    let s2 = id(1043);
    w.takes(&source(1043, "s2", &grace));
    let alan = w.entity(42, "person", "Alan");
    w.takes(&format!(
        "UPDATE source SET entity_id = {alan} WHERE id = {s2}"
    ));
}

// ---------------------------------------------------------------------------------------------
// E3, F1, I2: money, readings and Locker fields are held by their own rules
// ---------------------------------------------------------------------------------------------

#[test]
fn a_split_goes_to_a_category_and_a_reading_is_one_of_its_metric() {
    let w = World::new("rules_money_health");
    let account = w.entity(19, "account", "A");
    let txn = w.entity(20, "txn", "T");
    let person = w.entity(21, "person", "P");
    let note = w.entity(22, "note", "N");
    let food_dining = id_blob("category:food.dining");
    w.takes(&format!(
        "INSERT INTO account (id, type, currency) VALUES ({account}, 'checking', 'USD')"
    ));
    w.takes(&format!(
        "INSERT INTO txn (id, account_id, posted_on, amount_minor) VALUES ({txn}, {account}, '2026-03-01', -300)"
    ));
    w.takes(&format!("INSERT INTO person (id) VALUES ({person})"));
    w.refuses(&format!(
        "INSERT INTO txn_split (txn_id, position, category_id, amount_minor) VALUES ({txn}, 1, {note}, -300)"
    ));
    w.takes(&format!(
        "INSERT INTO txn_split (txn_id, position, category_id, amount_minor) VALUES ({txn}, 1, {food_dining}, -300)"
    ));
    w.refuses(&format!(
        "INSERT INTO txn (id, account_id, posted_on, amount_minor, status) VALUES ({}, {account}, '2026-03-01', 1, 'void')",
        id(23)
    ));
    // A reading has no title, belongs to a reading metric and carries a second figure exactly when it says.
    let reading = |n: u64, title: &str, metric: &str, v2: &str| {
        let rid = id(n);
        format!(
            "INSERT INTO entity (id, kind, title, created_at, updated_at) VALUES ({rid}, 'reading', '{title}', {AT}, {AT});
             INSERT INTO reading (id, person_id, metric, at, value, value2) VALUES ({rid}, {person}, '{metric}', {AT}, 120, {v2});"
        )
    };
    w.refuses(&reading(24, "120/80", "blood_pressure", "80"));
    w.refuses(&reading(25, "", "blood_pressure", "NULL"));
    w.refuses(&reading(26, "", "steps", "NULL"));
    w.takes(&reading(27, "", "blood_pressure", "80"));
}

#[test]
fn an_account_a_line_a_transfer_a_budget_and_a_rule_hold_the_rules_money_states() {
    let w = World::new("rules_money");
    let (a1, a2) = (w.entity(40, "account", "A"), w.entity(41, "account", "B"));
    let cat_food = id_blob("category:food");
    let acct = |a: &str, extra: &str| {
        format!(
            "INSERT INTO account (id, type, currency{extra}) VALUES ({a}, 'checking', 'USD'{})",
            if extra.is_empty() {
                ""
            } else {
                ", 5, '2026-01-01'"
            }
        )
    };
    // A type is a row of the lookup; an opening balance that is not nothing has its day; a currency is three capitals.
    w.refuses_with(
        &format!("INSERT INTO account (id, type, currency) VALUES ({a1}, 'mortgage', 'USD')"),
        "FOREIGN KEY",
    );
    w.refuses(&format!(
        "INSERT INTO account (id, type, currency, opening_minor) VALUES ({a1}, 'checking', 'USD', 5)"
    ));
    w.refuses(&format!(
        "INSERT INTO account (id, type, currency) VALUES ({a1}, 'checking', 'usd')"
    ));
    for kind in ["loan", "investment", "asset"] {
        w.takes(&format!(
            "INSERT INTO account (id, type, currency) VALUES ({}, '{kind}', 'USD')",
            w.entity(100 + kind.len() as u64, "account", kind)
        ));
    }
    w.takes(&acct(&a1, ", opening_minor, opening_on"));
    w.takes(&acct(&a2, ""));
    // A line: a day, the closed sets of status and origin, both halves of what was charged or neither.
    let line = |n: u64, a: &str, cols: &str, vals: &str| {
        let t = w.entity(n, "txn", "T");
        format!(
            "INSERT INTO txn (id, account_id, posted_on, amount_minor{cols}) VALUES ({t}, {a}, '2026-03-01', -300{vals})"
        )
    };
    w.refuses(&line(42, &a1, ", status", ", 'void'"));
    w.refuses(&line(43, &a1, ", entered", ", 'robot'"));
    w.refuses(&line(44, &a1, ", original_amount_minor", ", 5"));
    w.refuses(&line(
        45,
        &a1,
        ", original_amount_minor, original_currency",
        ", 5, 'eur'",
    ));
    w.takes(&line(
        46,
        &a1,
        ", original_amount_minor, original_currency, entered",
        ", 5, 'EUR', 'hand'",
    ));
    let (h1, h2, h3) = (id(46), w.entity(47, "txn", "T2"), w.entity(48, "txn", "T3"));
    w.takes(&format!(
        "INSERT INTO txn (id, account_id, posted_on, amount_minor, entered) VALUES ({h2}, {a2}, '2026-03-01', 300, 'hand')"
    ));
    w.takes(&format!(
        "INSERT INTO txn (id, account_id, posted_on, amount_minor, entered) VALUES ({h3}, {a2}, '2026-03-01', -9, 'hand')"
    ));
    // A hand line is edited and may become a statement line; nothing else ever changes `entered`.
    w.takes(&format!(
        "UPDATE txn SET amount_minor = -250, posted_on = '2026-03-02' WHERE id = {h2}; UPDATE txn SET amount_minor = 300 WHERE id = {h2}"
    ));
    w.refuses_with(
        &format!(
            "UPDATE txn SET entered = 'statement' WHERE id = {h3}; UPDATE txn SET entered = 'hand' WHERE id = {h3}"
        ),
        "origin never changes",
    );
    let stated = w.entity(49, "txn", "T4");
    w.takes(&format!(
        "INSERT INTO txn (id, account_id, posted_on, amount_minor) VALUES ({stated}, {a2}, '2026-03-01', -4)"
    ));
    w.takes(&format!(
        "UPDATE txn SET amount_minor = 1, posted_on = '2026-03-02' WHERE id = {stated}; UPDATE txn SET amount_minor = -4 WHERE id = {stated}"
    ));
    // A dismissed match is a hand line against a statement line of one account, once, never against
    // itself, and goes with either line.
    let dismiss = |hand: &str, statement: &str| {
        format!(
            "INSERT INTO txn_match_dismissal (hand_id, statement_id) VALUES ({hand}, {statement})"
        )
    };
    w.refuses_with(
        &dismiss(&stated, &h3),
        "a hand line against a statement line",
    );
    w.refuses_with(&dismiss(&h2, &h3), "a hand line against a statement line");
    w.refuses_with(&dismiss(&h1, &stated), "of one account");
    w.refuses(&dismiss(&h3, &h3));
    w.refuses_with(
        &dismiss(&h3, &id(999)),
        "a hand line against a statement line",
    );
    w.takes(&dismiss(&h3, &stated));
    w.refuses(&dismiss(&h3, &stated));
    let dismissals = || -> i64 {
        w.scratch
            .vault
            .read(
                |c| Ok(c.query_row("SELECT COUNT(*) FROM txn_match_dismissal", [], |r| r.get(0))?),
            )
            .expect("a count")
    };
    assert_eq!(dismissals(), 1);
    w.takes(&format!("DELETE FROM txn WHERE id = {stated}"));
    assert_eq!(
        dismissals(),
        0,
        "the dismissal goes with the statement line"
    );
    w.takes(&format!(
        "INSERT INTO txn (id, account_id, posted_on, amount_minor) VALUES ({stated}, {a2}, '2026-03-01', -4)"
    ));
    w.takes(&dismiss(&h3, &stated));
    w.takes(&format!("DELETE FROM txn WHERE id = {h3}"));
    assert_eq!(dismissals(), 0, "and with the hand line");
    w.takes(&format!(
        "INSERT INTO txn (id, account_id, posted_on, amount_minor, entered) VALUES ({h3}, {a2}, '2026-03-01', -9, 'hand')"
    ));
    // Transfer(outflow_id, inflow_id): negative outflow on one account, positive inflow on another.
    w.takes(&format!(
        "UPDATE txn SET amount_minor = -300 WHERE id = {h1}; UPDATE txn SET amount_minor = 300 WHERE id = {h2}"
    ));
    w.refuses(&format!(
        "INSERT INTO transfer (outflow_id, inflow_id) VALUES ({h3}, {h3})"
    ));
    w.refuses_with(
        &format!("INSERT INTO transfer (outflow_id, inflow_id) VALUES ({h2}, {h1})"),
        "negative outflow and a positive inflow",
    );
    w.refuses_with(
        &format!("INSERT INTO transfer (outflow_id, inflow_id) VALUES ({h3}, {h2})"),
        "distinct accounts",
    );
    w.takes(&format!(
        "INSERT INTO transfer (outflow_id, inflow_id) VALUES ({h1}, {h2})"
    ));
    // Reusing either leg (in same or opposite role) is refused.
    let extra_in = w.entity(50, "txn", "T5");
    w.takes(&format!(
        "INSERT INTO txn (id, account_id, posted_on, amount_minor, entered) VALUES ({extra_in}, {a2}, '2026-03-01', 300, 'hand')"
    ));
    w.refuses_with(
        &format!("INSERT INTO transfer (outflow_id, inflow_id) VALUES ({h1}, {extra_in})"),
        "UNIQUE",
    );
    let extra_out = w.entity(51, "txn", "T6");
    w.takes(&format!(
        "INSERT INTO txn (id, account_id, posted_on, amount_minor, entered) VALUES ({extra_out}, {a1}, '2026-03-01', -300, 'hand')"
    ));
    w.refuses_with(
        &format!("INSERT INTO transfer (outflow_id, inflow_id) VALUES ({extra_out}, {h2})"),
        "UNIQUE",
    );
    w.refuses_with(
        &format!("UPDATE txn SET amount_minor = -5 WHERE id = {h2}"),
        "keeps its account",
    );
    w.refuses_with(
        &format!("UPDATE txn SET account_id = {a1} WHERE id = {h2}"),
        "keeps its account",
    );
    w.takes(&format!(
        "UPDATE txn SET amount_minor = 400 WHERE id = {h2}"
    ));
    // A budget has a real month, an ISO currency, and a non-negative amount; one row per (category_id, month, currency).
    w.refuses(&format!(
        "INSERT INTO budget (category_id, month, amount_minor) VALUES ({cat_food}, '2026-13', 5)"
    ));
    w.refuses(&format!(
        "INSERT INTO budget (category_id, month, amount_minor) VALUES ({cat_food}, '2026-03', -5)"
    ));
    w.refuses(&format!(
        "INSERT INTO budget (category_id, month, currency, amount_minor) VALUES ({cat_food}, '2026-03', 'usd', 5)"
    ));
    w.takes(&format!(
        "INSERT INTO budget (category_id, month, amount_minor) VALUES ({cat_food}, '2026-03', 5)"
    ));
    w.takes(&format!(
        "INSERT INTO budget (category_id, month, currency, amount_minor) VALUES ({cat_food}, '2026-03', 'EUR', 12)"
    ));
    // A rule has a valid scope, match_mode, non-blank match_text, sane bounds, and either category_id or action_json.
    let rule = |n: u64, mode: &str, text: &str, min: &str, max: &str, name: &str| {
        format!(
            "INSERT INTO rule (id, match_mode, match_text, min_minor, max_minor, amount_currency, display_name, category_id, position, created_at)
             VALUES ({}, '{mode}', '{text}', {min}, {max}, CASE WHEN {min} IS NOT NULL OR {max} IS NOT NULL THEN 'USD' END, {name}, {cat_food}, 1, {AT})",
            id(n)
        )
    };
    w.refuses(&rule(61, "fuzzy", "x", "NULL", "NULL", "NULL"));
    w.refuses(&rule(62, "is", "  ", "NULL", "NULL", "NULL"));
    w.refuses(&rule(63, "is", "x", "-1", "NULL", "NULL"));
    w.refuses(&rule(64, "is", "x", "9", "3", "NULL"));
    w.refuses(&rule(65, "is", "x", "NULL", "NULL", "' '"));
    w.takes(&rule(66, "contains", "x", "3", "9", "'Payee'"));
    w.refuses(&format!(
        "INSERT INTO rule (id, scope, match_mode, match_text, category_id, action_json, position, created_at)
         VALUES ({}, 'note', 'contains', 'receipt', NULL, NULL, 2, {AT})",
        id(67)
    ));
    w.refuses(&format!(
        "INSERT INTO rule (id, scope, match_mode, match_text, category_id, action_json, position, created_at)
         VALUES ({}, 'email', 'contains', 'receipt', NULL, '{{\"tag\":\"work\"}}', 2, {AT})",
        id(68)
    ));
    w.takes(&format!(
        "INSERT INTO rule (id, scope, match_mode, match_text, category_id, action_json, position, created_at)
         VALUES ({}, 'note', 'contains', 'receipt', NULL, '{{\"tag\":\"work\"}}', 2, {AT})",
        id(69)
    ));
    // A checkpoint is a real day.
    w.refuses(&format!(
        "INSERT INTO checkpoint (account_id, day, balance_minor) VALUES ({a1}, '2026-02-30', 1)"
    ));
    w.takes(&format!(
        "INSERT INTO checkpoint (account_id, day, balance_minor) VALUES ({a1}, '2026-02-28', 1)"
    ));
}

#[test]
fn a_locker_field_holds_the_columns_its_kind_says() {
    let w = World::new("rules_locker");
    let item = w.entity(28, "locker_item", "Bank");
    w.takes(&format!(
        "INSERT INTO locker_item (id, type) VALUES ({item}, 'login')"
    ));
    w.takes(&format!(
        "INSERT INTO locker_key (key_id, created_at) VALUES ('k1', {AT})"
    ));
    let blob = blob_hash(0xbb);
    w.takes(&format!("INSERT INTO blob (hash, size) VALUES ({blob}, 1)"));
    let field = |n: u64, kind: &str, cols: &str, vals: &str| {
        format!(
            "INSERT INTO locker_item_field (id, item_id, item_type, label, kind, created_at, updated_at {cols})
             VALUES ({}, {item}, 'login', 'L', '{kind}', {AT}, {AT} {vals})",
            id(n)
        )
    };
    let sealed = ", value_sealed, key_id, value_set_at";
    let sealed_vals = format!(", 'lk1:x', 'k1', {AT}");
    w.refuses(&field(1101, "file", sealed, &sealed_vals));
    w.refuses(&field(1102, "sealed", ", value_text", ", 'plain'"));
    w.refuses(&field(1103, "text", ", value_blob", &format!(", {blob}")));
    w.refuses(&field(1104, "date", ", value_text", ", 'next week'"));
    w.refuses(&field(1105, "sealed", "", ""));
    let f6 = id(1106);
    let f7 = id(1107);
    w.takes(&field(
        1106,
        "file",
        ", value_sealed, key_id, value_set_at, value_blob",
        &format!(", 'lk1:x', 'k1', {AT}, {blob}"),
    ));
    w.takes(&field(1107, "date", ", value_text", ", '2030-01-31'"));
    // A reminder goes where there is a time to fire at: a date field, not a sealed one.
    w.refuses(&format!(
        "INSERT INTO reminder (id, entity_id, entity_kind, field_id, offset_min) VALUES ({}, {item}, 'locker_item', {f6}, 0)",
        id(1108)
    ));
    w.takes(&format!(
        "INSERT INTO reminder (id, entity_id, entity_kind, field_id, offset_min) VALUES ({}, {item}, 'locker_item', {f7}, 0)",
        id(1109)
    ));
}

// ---------------------------------------------------------------------------------------------
// K4: the rules the shared verbs state in a sentence (`tests/shared_verbs.rs`) are the database's too
// ---------------------------------------------------------------------------------------------

#[test]
fn a_kind_that_needs_a_home_has_one_and_a_reading_has_no_name() {
    let w = World::new("rules_k4_homes");
    // An event needs a calendar: `entity_kind.may_be_top = 0`.
    w.refuses(&format!(
        "INSERT INTO entity (id, kind, title, created_at, updated_at)
         VALUES ({}, 'event', 'E', {AT}, {AT})",
        id(20)
    ));
    // A task sits in a task list or under a task, and one level only: a subtask has no subtasks, and
    // a task that has subtasks does not become one.
    let list = w.entity(21, "task_list", "L");
    let task_in = |n: u64, home: &str, kind: &str| {
        format!(
            "INSERT INTO entity (id, kind, title, parent_id, parent_kind, created_at, updated_at)
             VALUES ({}, 'task', 'T', {home}, '{kind}', {AT}, {AT})",
            id(n)
        )
    };
    w.takes(&task_in(22, &list, "task_list"));
    w.takes(&task_in(230, &list, "task_list"));
    w.takes(&task_in(231, &id(22), "task"));
    w.refuses(&task_in(232, &id(231), "task"));
    w.refuses(&format!(
        "UPDATE entity SET parent_id = {}, parent_kind = 'task' WHERE id = {}",
        id(230),
        id(22)
    ));
    w.takes(&format!(
        "UPDATE entity SET parent_id = {}, parent_kind = 'task' WHERE id = {}",
        id(22),
        id(230)
    ));
    // Taking a task out of its list is a move to the top, which it may make.
    w.takes(&format!(
        "UPDATE entity SET parent_id = NULL, parent_kind = NULL WHERE id = {}",
        id(22)
    ));
    // A reading's title is empty (`may_be_named = 0`); a note may carry one.
    w.refuses(&format!(
        "INSERT INTO entity (id, kind, title, created_at, updated_at)
         VALUES ({}, 'reading', 'x', {AT}, {AT})",
        id(23)
    ));
    w.takes(&format!(
        "INSERT INTO entity (id, kind, title, created_at, updated_at)
         VALUES ({}, 'reading', '', {AT}, {AT})",
        id(24)
    ));
}

#[test]
fn a_concept_sits_in_a_concept_of_its_own_kind_and_never_in_itself() {
    let w = World::new("rules_k4_concepts");
    let food = w.entity(25, "tag", "Food");
    let soup = w.entity(26, "tag", "Soup");
    let cat = w.entity(27, "category", "Cat");
    w.takes(&format!(
        "UPDATE entity SET parent_id = {food}, parent_kind = 'tag' WHERE id = {soup}"
    ));
    w.refuses(&format!(
        "UPDATE entity SET parent_id = {cat}, parent_kind = 'category' WHERE id = {soup}"
    ));
    w.refuses_with(
        &format!("UPDATE entity SET parent_id = {soup}, parent_kind = 'tag' WHERE id = {food}"),
        "no loops",
    );
    w.refuses(&format!(
        "UPDATE entity SET parent_id = {food}, parent_kind = 'tag' WHERE id = {food}"
    ));
    // A holder is not deleted from under what it holds.
    w.refuses(&format!("DELETE FROM entity WHERE id = {food}"));
}

#[test]
fn a_tag_goes_only_on_a_linkable_kind() {
    let w = World::new("rules_k4_tagged");
    let tag = w.entity(28, "tag", "t");
    let note = w.entity(29, "note", "n");
    let book = w.entity(30, "notebook", "b");
    let chat = w.entity(31, "thread", "c");
    let reading = w.entity(32, "reading", "");
    let cat = w.entity(33, "category", "k");
    let edge = |from: &str| {
        format!(
            "INSERT INTO edge (from_id, rel, to_id, created_at) VALUES ({from}, 'tagged', {tag}, {AT})"
        )
    };
    for bad in [&book, &chat, &reading, &cat, &tag] {
        w.refuses_with(&edge(bad), "no edge of this relation");
    }
    w.takes(&edge(&note));
}

#[test]
fn nothing_live_is_made_moved_or_restored_inside_a_trash() {
    let w = World::new("rules_k4_trash");
    let book = w.entity(34, "notebook", "b");
    let note = w.entity(35, "note", "n");
    let other = w.entity(36, "note", "o");
    w.takes(&format!(
        "UPDATE entity SET parent_id = {book}, parent_kind = 'notebook' WHERE id = {note}"
    ));
    // The holder's trash takes its member: both deleted, the member naming the holder.
    w.takes(&format!(
        "UPDATE entity SET deleted_at = {AT}, purge_at = {AT} WHERE id = {book}"
    ));
    w.takes(&format!(
        "UPDATE entity SET deleted_at = {AT}, purge_at = {AT}, trashed_by = {book} WHERE id = {note}"
    ));
    // Not born in it, not moved into it, not restored out from under it.
    w.refuses_with(
        &format!(
            "INSERT INTO entity (id, kind, title, parent_id, parent_kind, created_at, updated_at)
             VALUES ({}, 'note', 'x', {book}, 'notebook', {AT}, {AT})",
            id(37)
        ),
        "in the trash",
    );
    w.refuses_with(
        &format!(
            "UPDATE entity SET parent_id = {book}, parent_kind = 'notebook' WHERE id = {other}"
        ),
        "in the trash",
    );
    w.refuses_with(
        &format!(
            "UPDATE entity SET deleted_at = NULL, purge_at = NULL, trashed_by = NULL WHERE id = {note}"
        ),
        "in the trash",
    );
    // A row trashed by a holder that is not its home has no home to be inside: it may come out.
    w.takes(&format!(
        "UPDATE entity SET deleted_at = {AT}, purge_at = {AT}, trashed_by = {book} WHERE id = {other}"
    ));
    w.takes(&format!(
        "UPDATE entity SET deleted_at = NULL, purge_at = NULL, trashed_by = NULL WHERE id = {other}"
    ));
    // Out of a trashed home means leaving it first: to the top level.
    w.takes(&format!(
        "UPDATE entity SET parent_id = NULL, parent_kind = NULL WHERE id = {note}"
    ));
    w.takes(&format!(
        "UPDATE entity SET deleted_at = NULL, purge_at = NULL, trashed_by = NULL WHERE id = {note}"
    ));
    w.takes(&format!(
        "UPDATE entity SET deleted_at = {AT}, purge_at = {AT}, trashed_by = {book} WHERE id = {note}"
    ));
    w.takes(&format!(
        "UPDATE entity SET parent_id = {book}, parent_kind = 'notebook' WHERE id = {note}"
    ));
    // The holder first, then what it took.
    w.takes(&format!(
        "UPDATE entity SET deleted_at = NULL, purge_at = NULL WHERE id = {book}"
    ));
    w.takes(&format!(
        "UPDATE entity SET deleted_at = NULL, purge_at = NULL, trashed_by = NULL WHERE id IN ({note}, {other})"
    ));
    // A row is not trashed by itself.
    w.refuses(&format!(
        "UPDATE entity SET deleted_at = {AT}, purge_at = {AT}, trashed_by = {note} WHERE id = {note}"
    ));
}

// ---------------------------------------------------------------------------------------------
// B2-B4: a version says who made it, which grammar it is in, and which blobs it names (K6)
// ---------------------------------------------------------------------------------------------

#[test]
fn a_revision_names_its_actor_and_only_a_store_names_an_origin() {
    let w = World::new("rules_k6_actor");
    let note = w.entity(40, "note", "n");
    let o1 = id(1150);
    w.takes(&format!(
        "INSERT INTO origin (id, system, ref, label, created_at)
         VALUES ({o1}, 'contacts', 'r1', 'Phone', {AT})"
    ));
    let row = |seq: u32, actor: &str, origin: &str, shape: u32, state: &str| {
        format!(
            "INSERT INTO revision (entity_id, seq, at, actor, origin_id, shape, state)
             VALUES ({note}, {seq}, {AT}, '{actor}', {origin}, {shape}, '{state}')"
        )
    };
    w.takes(&row(1, "member", "NULL", 1, "{}"));
    w.takes(&row(2, "assistant", "NULL", 1, "{}"));
    w.takes(&row(3, "store", &o1, 1, "{}"));
    // The actor is one of three, and only a store has an origin; a store always does.
    w.refuses(&row(4, "robot", "NULL", 1, "{}"));
    w.refuses(&row(4, "member", &o1, 1, "{}"));
    w.refuses(&row(4, "assistant", &o1, 1, "{}"));
    w.refuses(&row(4, "store", "NULL", 1, "{}"));
    // The origin is a real one.
    w.refuses_with(&row(4, "store", &id(1151), 1, "{}"), "FOREIGN KEY");
    // The grammar is a version, the state is JSON, the number counts from one.
    w.refuses(&row(4, "member", "NULL", 0, "{}"));
    w.refuses(&row(4, "member", "NULL", 1, "not json"));
    w.refuses(&row(0, "member", "NULL", 1, "{}"));
    w.refuses(&row(2, "member", "NULL", 1, "{}"));
    // An origin that a version names is not dropped from under it.
    w.refuses_with(
        &format!("DELETE FROM origin WHERE id = {o1}"),
        "FOREIGN KEY",
    );
}

#[test]
fn a_revision_is_history_and_a_version_names_only_blobs_the_vault_holds() {
    let w = World::new("rules_k6_blob");
    let note = w.entity(41, "note", "n");
    let hash = blob_hash(0xaa);
    let other_hash = blob_hash(0xbb);
    w.takes(&format!("INSERT INTO blob (hash, size) VALUES ({hash}, 3)"));
    w.takes(&format!(
        "INSERT INTO revision (entity_id, seq, at, actor, shape) VALUES ({note}, 1, {AT}, 'member', 1)"
    ));
    let claim = |seq: u32, slot: &str, blob: &str, media: &str| {
        format!(
            "INSERT INTO revision_blob (entity_id, seq, slot, blob, media_type)
             VALUES ({note}, {seq}, '{slot}', {blob}, {media})"
        )
    };
    w.takes(&claim(1, "blob", &hash, "'text/plain'"));
    // One claim per slot of a version, on a version that exists, of bytes that exist.
    w.refuses(&claim(1, "blob", &hash, "NULL"));
    w.refuses_with(&claim(2, "avatar", &hash, "NULL"), "FOREIGN KEY");
    w.refuses_with(&claim(1, "avatar", &other_hash, "NULL"), "FOREIGN KEY");
    w.refuses(&claim(1, " ", &hash, "NULL"));
    w.refuses(&claim(1, "cover", &hash, "' '"));
    // The bytes a version names are not dropped from under it.
    w.refuses_with(
        &format!("DELETE FROM blob WHERE hash = {hash}"),
        "FOREIGN KEY",
    );
    // A version never changes, but for the instant its session last folded another save in.
    w.refuses_with(
        &format!("UPDATE revision SET state = '{{\"x\":1}}' WHERE entity_id = {note}"),
        "a revision is history",
    );
    w.refuses_with(
        &format!("UPDATE revision SET actor = 'assistant' WHERE entity_id = {note}"),
        "a revision is history",
    );
    w.refuses_with(
        &format!("UPDATE revision_blob SET slot = 'cover' WHERE entity_id = {note}"),
        "a revision is history",
    );
    w.takes(&format!(
        "UPDATE revision SET touched_at = {AT} WHERE entity_id = {note}"
    ));
    // It goes with its entity, and its claims with it.
    w.takes(&format!("DELETE FROM entity WHERE id = {note}"));
    w.takes(&format!("DELETE FROM blob WHERE hash = {hash}"));
}

// ---------------------------------------------------------------------------------------------
// K11: a note's day, format, mentions and assets
// ---------------------------------------------------------------------------------------------

#[test]
fn a_note_has_a_real_day_a_known_format_and_assets_that_name_held_bytes_and_go_with_it() {
    let w = World::new("rules_k11_note");
    let note = w.entity(201, "note", "N");
    let hash = blob_hash(0xcc);
    // A journal day is a date, and only a date.
    for bad in ["yesterday", "2026-02-30", "2026-3-1", "2026-03-01T09:00"] {
        w.refuses_with(
            &format!("INSERT INTO note (id, journal_on) VALUES ({note}, '{bad}')"),
            "CHECK",
        );
    }
    w.refuses_with(
        &format!("INSERT INTO note (id, format) VALUES ({note}, 'rtf')"),
        "FOREIGN KEY",
    );
    // Notes may be body-only, so blank titles fit the kind rule.
    for (offset, blank) in ["", "  "].into_iter().enumerate() {
        w.takes(&format!(
            "INSERT INTO entity (id, kind, title, created_at, updated_at)
             VALUES ({}, 'note', '{blank}', {AT}, {AT})",
            id(203 + u64::try_from(offset).expect("two fixture rows"))
        ));
    }
    w.entity(205, "photo", "");
    w.takes(&format!("INSERT INTO note (id) VALUES ({note})"));
    w.takes(&format!("UPDATE entity SET title = ' ' WHERE id = {note}"));
    w.takes(&format!(
        "UPDATE note SET journal_on = '2026-03-01' WHERE id = {note}"
    ));
    w.takes(&format!(
        "UPDATE note SET journal_on = NULL WHERE id = {note}"
    ));
    w.refuses_with(
        &format!("UPDATE note SET journal_on = 'soon' WHERE id = {note}"),
        "CHECK",
    );
    // An asset names bytes the vault holds, has a name and a type, and belongs to a note.
    let asset = |aid: u64, name: &str, media: &str, blob: &str, owner: &str| {
        format!(
            "INSERT INTO note_asset (id, note_id, blob, name, media_type)
             VALUES ({}, {owner}, {blob}, '{name}', '{media}')",
            id(aid)
        )
    };
    w.refuses_with(
        &asset(1201, "a.png", "image/png", &hash, &note),
        "FOREIGN KEY",
    );
    w.takes(&format!("INSERT INTO blob (hash, size) VALUES ({hash}, 3)"));
    w.refuses_with(&asset(1202, "  ", "image/png", &hash, &note), "CHECK");
    w.refuses_with(&asset(1203, "a.png", " ", &hash, &note), "CHECK");
    let person = w.entity(202, "person", "P");
    w.refuses_with(
        &asset(1204, "a.png", "image/png", &hash, &person),
        "FOREIGN KEY",
    );
    w.takes(&asset(1205, "a.png", "image/png", &hash, &note));
    // The bytes are not dropped from under the asset; the asset goes with its note.
    w.refuses_with(
        &format!("DELETE FROM blob WHERE hash = {hash}"),
        "FOREIGN KEY",
    );
    w.takes(&format!("DELETE FROM entity WHERE id = {note}"));
    w.takes(&format!("DELETE FROM blob WHERE hash = {hash}"));
}

#[test]
fn a_mention_is_one_row_of_its_note_by_ordinal_and_goes_with_it() {
    let w = World::new("rules_k11_mention");
    let note = w.entity(211, "note", "N");
    w.takes(&format!("INSERT INTO note (id) VALUES ({note})"));
    let mention = |ordinal: i64, words: &str| {
        format!(
            "INSERT INTO mention (token_id, source_id, token_index, wikilink) VALUES (randomblob(16), {note}, {ordinal}, '{words}')"
        )
    };
    // The same words twice are two rows; one ordinal is one row.
    w.takes(&mention(0, "Alex"));
    w.takes(&mention(1, "Alex"));
    w.refuses_with(&mention(1, "Other"), "UNIQUE");
    w.refuses_with(&mention(-1, "Alex"), "CHECK");
    w.takes(&format!("DELETE FROM entity WHERE id = {note}"));
    assert_eq!(
        w.scratch
            .vault
            .read(|c| Ok(c.query_row("SELECT COUNT(*) FROM mention", [], |r| r.get::<_, i64>(0))?))
            .expect("counts"),
        0,
        "a note's mentions go with it"
    );
}

// ---------------------------------------------------------------------------------------------
// K8: THE ONE NOTIFICATION RULE (D2): the sentences of `reminder.add` are the database's too
// ---------------------------------------------------------------------------------------------

#[test]
fn a_reminder_goes_only_where_there_is_a_time_to_fire_at() {
    let w = World::new("rules_reminder");
    let ev = id(60);
    let cal_default = id_blob("calendar:default");
    w.takes(&format!(
        "INSERT INTO entity (id, kind, title, parent_id, parent_kind, created_at, updated_at)
         VALUES ({ev}, 'event', 'E', {cal_default}, 'calendar', {AT}, {AT});
         INSERT INTO event (id, starts, timing) VALUES ({ev}, '2030-03-02T09:00', 'floating');"
    ));
    let note = w.entity(61, "note", "N");
    let ada = w.entity(62, "person", "Ada");
    let bob = w.entity(63, "person", "Bob");
    let d1 = id(1210);
    let d2 = id(1211);
    w.takes(&format!(
        "INSERT INTO person (id) VALUES ({ada}); INSERT INTO person (id) VALUES ({bob});
         INSERT INTO person_date (id, person_id, kind, date) VALUES ({d1}, {ada}, 'birthday', '1990-03-14');
         INSERT INTO person_date (id, person_id, kind, date) VALUES ({d2}, {ada}, 'anniversary', '--06-01');"
    ));
    let rem = |rid: u64, entity: &str, kind: &str, date: &str, offset: &str| {
        format!(
            "INSERT INTO reminder (id, entity_id, entity_kind, date_id, offset_min)
             VALUES ({}, {entity}, '{kind}', {date}, {offset})",
            id(rid)
        )
    };
    // An event takes one directly; signed offsets (e.g. post-start) are allowed.
    w.takes(&rem(1220, &ev, "event", "NULL", "10"));
    w.takes(&rem(1221, &ev, "event", "NULL", "-15"));
    // The same lead twice on one target is one reminder.
    w.refuses(&rem(1222, &ev, "event", "NULL", "10"));
    // A kind with no time to fire at has none.
    w.refuses(&rem(1223, &note, "note", "NULL", "10"));
    // An event names no child; a person must name a date, and one of their own.
    w.refuses(&rem(1224, &ev, "event", &d1, "10"));
    w.refuses(&rem(1225, &ada, "person", "NULL", "10"));
    w.refuses(&rem(1226, &bob, "person", &d1, "10"));
    w.takes(&rem(1227, &ada, "person", &d1, "1440"));
    // The same lead on two dates of one person is two reminders.
    w.takes(&rem(1228, &ada, "person", &d2, "1440"));
    // A reminder names a date or a field, never both, and carries its entity's real kind.
    let f1 = id(1230);
    w.refuses_with(
        &format!(
            "INSERT INTO reminder (id, entity_id, entity_kind, date_id, field_id, offset_min)
             VALUES ({}, {ada}, 'person', {d1}, {f1}, 5)",
            id(1229)
        ),
        "CHECK",
    );
    w.refuses(&rem(1231, &ada, "task", "NULL", "10"));
    // A Locker reminder names a date field of its own item, not another's or a text one.
    let item = w.entity(64, "locker_item", "Bank");
    let other = w.entity(65, "locker_item", "Other");
    let fd = id(1232);
    let ft = id(1233);
    w.takes(&format!(
        "INSERT INTO locker_item (id, type) VALUES ({item}, 'login'); INSERT INTO locker_item (id, type) VALUES ({other}, 'login');
         INSERT INTO locker_item_field (id, item_id, item_type, label, kind, value_text, created_at, updated_at)
           VALUES ({fd}, {item}, 'login', 'Expiry', 'date', '2030-01-31', {AT}, {AT});
         INSERT INTO locker_item_field (id, item_id, item_type, label, kind, value_text, created_at, updated_at)
           VALUES ({ft}, {item}, 'login', 'Note', 'text', 'x', {AT}, {AT});"
    ));
    let field = |rid: u64, entity: &str, field_ref: &str| {
        format!(
            "INSERT INTO reminder (id, entity_id, entity_kind, field_id, offset_min)
             VALUES ({}, {entity}, 'locker_item', {field_ref}, 0)",
            id(rid)
        )
    };
    w.refuses(&field(1234, &item, "NULL"));
    w.refuses(&field(1235, &item, &ft));
    w.refuses(&field(1236, &other, &fd));
    w.takes(&field(1237, &item, &fd));
}

#[test]
fn an_alert_row_is_a_key_in_a_timing_it_says() {
    let w = World::new("rules_alert");
    let rid = id(70);
    let row = |timing: &str, key: &str| {
        format!(
            "INSERT INTO alert (reminder_id, n, timing, fire_key, repeats) VALUES ({rid}, 1, '{timing}', '{key}', 0)"
        )
    };
    w.refuses(&row("fixed", "2026-03-01T09:00"));
    w.refuses(&row("floating", "2026-03-01T09:00:00.000Z"));
    w.refuses(&row("local", "2026-03-01T09:00"));
    w.takes(&row("fixed", "2026-03-01T09:00:00.000Z"));
    w.refuses(&row("fixed", "2026-03-01T09:00:00.000Z"));
    w.takes(&row("fixed", "2026-03-02T09:00:00.000Z"));
    w.takes(&row("floating", "2026-03-01T09:00"));
}

// ---------------------------------------------------------------------------------------------
// People (G1-G3, L1): the sentences of `person.*`, `touch.*` are the database's too
// ---------------------------------------------------------------------------------------------

#[test]
fn a_person_needs_a_name_and_a_form_the_lookup_holds() {
    let w = World::new("rules_person");
    let blank = id(80);
    w.refuses(&format!(
        "INSERT INTO entity (id, kind, title, created_at, updated_at) VALUES ({blank}, 'person', '  ', {AT}, {AT})"
    ));
    let ada = w.entity(81, "person", "Ada");
    w.takes(&format!(
        "INSERT INTO person (id, given, family, org, cadence_days) VALUES ({ada}, 'Ada', 'L', 'Engines', 7)"
    ));
    let bob = w.entity(82, "person", "Bob");
    w.refuses(&format!(
        "INSERT INTO person (id, form) VALUES ({bob}, 'robot')"
    ));
    w.refuses(&format!(
        "INSERT INTO person (id, cadence_days) VALUES ({bob}, 0)"
    ));
    w.takes(&format!(
        "INSERT INTO person (id, form) VALUES ({bob}, 'pet')"
    ));
}

#[test]
fn a_person_date_is_a_day_of_a_kind_the_lookup_holds_and_a_single_kind_is_held_once() {
    let w = World::new("rules_person_date");
    let ada = w.entity(83, "person", "Ada");
    w.takes(&format!("INSERT INTO person (id) VALUES ({ada})"));
    let row = |rid: u64, kind: &str, date: &str| {
        format!(
            "INSERT INTO person_date (id, person_id, kind, date) VALUES ({}, {ada}, '{kind}', '{date}')",
            id(rid)
        )
    };
    w.takes(&row(1250, "birthday", "1990-03-14"));
    // A second birthday, whatever its day, is refused by the trigger.
    w.refuses_with(
        &row(1251, "birthday", "--03-15"),
        "at most one date of this kind",
    );
    // A kind the lookup does not hold.
    w.refuses(&row(1252, "feast", "--03-15"));
    // A yearless day, a leap day with no year; and what is not a day.
    w.takes(&row(1253, "anniversary", "--02-29"));
    w.takes(&row(1254, "other", "2024-02-29"));
    for (idx, bad) in [
        "soon",
        "--02-30",
        "2023-02-29",
        "03-14",
        "--13-01",
        "1990-3-14",
    ]
    .into_iter()
    .enumerate()
    {
        w.refuses(&row(1260 + idx as u64, "other", bad));
    }
    w.refuses(&format!(
        "INSERT INTO person_date (id, person_id, kind, label, date) VALUES ({}, {ada}, 'other', '  ', '--01-01')",
        id(1270)
    ));
}

#[test]
fn a_contact_point_is_one_per_spelling_and_one_is_preferred_per_kind() {
    let w = World::new("rules_contact_point");
    let ada = w.entity(84, "person", "Ada");
    w.takes(&format!("INSERT INTO person (id) VALUES ({ada})"));
    let row = |rid: u64, kind: &str, normalized: &str, preferred: u8| {
        format!(
            "INSERT INTO contact_point (id, person_id, kind, value, normalized, preferred, position)
             VALUES ({}, {ada}, '{kind}', '{normalized}', '{normalized}', {preferred}, 1)",
            id(rid)
        )
    };
    w.takes(&row(1280, "phone", "+15550100", 1));
    w.refuses(&row(1281, "phone", "+15550100", 0));
    // The same normalized number under distinct labels is allowed; the same label collides.
    w.takes(&format!(
        "INSERT INTO contact_point (id, person_id, kind, value, normalized, label, preferred, position)
         VALUES ({}, {ada}, 'phone', '+15550100', '+15550100', 'Work', 0, 2)",
        id(1287)
    ));
    w.refuses(&format!(
        "INSERT INTO contact_point (id, person_id, kind, value, normalized, label, preferred, position)
         VALUES ({}, {ada}, 'phone', '+15550100', '+15550100', 'Work', 0, 3)",
        id(1288)
    ));
    w.refuses(&row(1282, "phone", "+15550101", 1));
    w.takes(&row(1283, "phone", "+15550101", 0));
    w.takes(&row(1284, "email", "a@b.c", 1));
    w.refuses(&row(1285, "fax", "1", 0));
    w.refuses(&format!(
        "INSERT INTO contact_point (id, person_id, kind, value, normalized, position) VALUES ({}, {ada}, 'url', '  ', 'x', 1)",
        id(1286)
    ));
}

#[test]
fn a_touch_has_a_touch_kind_and_does_not_end_before_it_starts() {
    let w = World::new("rules_touch");
    let kind = w.entity(85, "touch_kind", "Call");
    w.takes(&format!(
        "INSERT INTO grouping (is_label, id, kind, key) VALUES (1, {kind}, 'touch_kind', 'postcard')"
    ));
    let tag = w.entity(86, "tag", "Tag");
    w.takes(&format!(
        "INSERT INTO grouping (is_label, id, kind, key) VALUES (1, {tag}, 'tag', 'tag')"
    ));
    let touch = |n: u64, type_id: &str, starts: i64, ends: &str| {
        let t = w.entity(n, "touch", "Call");
        format!(
            "INSERT INTO activity (kind, id, type_id, starts, ends) VALUES ('touch', {t}, {type_id}, {starts}, {ends})"
        )
    };
    w.takes(&touch(87, &kind, AT, &LATER.to_string()));
    w.takes(&touch(88, &kind, AT, "NULL"));
    w.refuses("UPDATE activity SET moving_s = 10 WHERE kind = 'touch'");
    w.refuses("UPDATE activity SET is_exercise = 1 WHERE kind = 'touch'");
    w.refuses(&touch(89, &kind, AT, &EARLIER.to_string()));
    // A tag is not a touch kind; pre-1970 touch starts are allowed and offset_min stays bounded.
    w.refuses(&touch(90, &tag, AT, "NULL"));
    w.takes(&touch(91, &kind, -86_400_000, "NULL"));
    let t92 = w.entity(92, "touch", "Call");
    w.refuses(&format!(
        "INSERT INTO activity (kind, id, type_id, starts, offset_min) VALUES ('touch', {t92}, {kind}, {AT}, -1500)"
    ));
    w.takes(&format!(
        "INSERT INTO activity (kind, id, type_id, starts, offset_min) VALUES ('touch', {t92}, {kind}, {AT}, -300)"
    ));
}

// ---------------------------------------------------------------------------------------------
// Calendar lane (#1214): an event, its guests and the one-day overrides of a series
// ---------------------------------------------------------------------------------------------

fn event_in_default_calendar(w: &World, n: u64, title: &str) -> String {
    let ev = id(n);
    let cal_default = id_blob("calendar:default");
    w.takes(&format!(
        "INSERT INTO entity (id, kind, title, parent_id, parent_kind, created_at, updated_at)
         VALUES ({ev}, 'event', '{title}', {cal_default}, 'calendar', {AT}, {AT})"
    ));
    ev
}

#[test]
fn an_event_reads_its_times_in_the_form_its_timing_says_and_needs_a_calendar() {
    let w = World::new("rules_event");
    let ev = event_in_default_calendar(&w, 100, "E");
    let kind = |starts: &str, ends: &str, timing: &str, zone: &str| {
        format!(
            "INSERT INTO event (id, starts, ends, timing, zone) VALUES ({ev}, '{starts}', {ends}, '{timing}', {zone})"
        )
    };
    // All-day is a date, floating a wall clock to the minute, zoned an instant with its zone.
    w.refuses(&kind("2026-03-02T09:00", "NULL", "all-day", "NULL"));
    w.refuses(&kind("2026-03-02", "NULL", "floating", "NULL"));
    w.refuses(&kind("2026-03-02T09:00:00Z", "NULL", "zoned", "'UTC'"));
    w.refuses(&kind("2026-03-02T09:00:00.000Z", "NULL", "zoned", "NULL"));
    w.refuses(&kind("2026-03-02T09:00", "NULL", "floating", "'UTC'"));
    w.refuses(&kind("2026-03-02T09:00:00.000Z", "NULL", "zoned", "' '"));
    // The end is in the same form and not before the start.
    w.refuses(&kind(
        "2026-03-02T09:00",
        "'2026-03-02T08:00'",
        "floating",
        "NULL",
    ));
    w.refuses(&kind(
        "2026-03-02T09:00",
        "'2026-03-02'",
        "floating",
        "NULL",
    ));
    w.refuses(&kind("2026-03-02", "'2026-03-01'", "all-day", "NULL"));
    w.takes(&kind("2026-03-02", "'2026-03-02'", "all-day", "NULL"));
    // The other columns say what they hold: closed status & availability vocab, a travel allowance
    // of minutes, a location with something in it. `busy` is virtual from `availability`.
    for (column, value) in [
        ("status", "'maybe'"),
        ("availability", "'unavailable'"),
        ("travel_min", "-5"),
        ("location", "'  '"),
        ("rule_supported", "3"),
    ] {
        w.refuses(&format!(
            "UPDATE event SET {column} = {value} WHERE id = {ev}"
        ));
    }
    w.takes(&format!(
        "UPDATE event SET status = 'tentative', availability = 'free', travel_min = 20, location = 'Room 4' WHERE id = {ev}"
    ));
    w.takes(&format!(
        "UPDATE event SET availability = 'tentative' WHERE id = {ev}"
    ));
    // `long` is 1 exactly when the event runs past a week, whichever form its times are in.
    let long = |n: u64| -> Option<i64> {
        let bytes = id_bytes(n);
        w.scratch
            .vault
            .read(|c| {
                Ok(
                    c.query_row("SELECT long FROM event WHERE id = ?1", [&bytes[..]], |r| {
                        r.get(0)
                    })?,
                )
            })
            .expect("a row")
    };
    assert_eq!(long(100), None);
    w.takes(&format!(
        "UPDATE event SET ends = '2026-03-10' WHERE id = {ev}"
    ));
    assert_eq!(long(100), Some(1));
    let floating = event_in_default_calendar(&w, 101, "F");
    w.takes(&format!(
        "INSERT INTO event (id, starts, ends, timing) VALUES ({floating}, '2026-03-02T09:00', '2026-03-09T09:00', 'floating')"
    ));
    assert_eq!(long(101), None, "a week to the minute is not past a week");
    let zoned = event_in_default_calendar(&w, 102, "Z");
    w.takes(&format!(
        "INSERT INTO event (id, starts, ends, timing, zone) VALUES ({zoned}, '2026-03-02T09:00:00.000Z', '2026-03-12T09:00:00.000Z', 'zoned', 'UTC')"
    ));
    assert_eq!(long(102), Some(1));
    // An event has a calendar for a home, and no other kind of holder will do.
    w.refuses(&format!(
        "INSERT INTO entity (id, kind, title, created_at, updated_at) VALUES ({}, 'event', 'Homeless', {AT}, {AT})",
        id(103)
    ));
    let list = w.entity_in(104, "task_list");
    w.refuses(&format!(
        "INSERT INTO entity (id, kind, title, parent_id, parent_kind, created_at, updated_at)
         VALUES ({}, 'event', 'In a task list', {list}, 'task_list', {AT}, {AT})",
        id(105)
    ));
}

#[test]
fn a_guest_is_one_address_of_an_event_with_one_organizer_and_outlives_its_person() {
    let w = World::new("rules_guest");
    let ev = event_in_default_calendar(&w, 110, "E");
    w.takes(&format!(
        "INSERT INTO event (id, starts, timing) VALUES ({ev}, '2026-03-02T09:00', 'floating')"
    ));
    let made = std::cell::Cell::new(1300u64);
    let with = |address: &str, column: &str, value: &str| {
        made.set(made.get() + 1);
        format!(
            "INSERT INTO event_guest (id, event_id, address, {column})
             VALUES ({}, {ev}, '{address}', {value})",
            id(made.get())
        )
    };
    w.refuses(&with(" ", "role", "'required'"));
    w.refuses(&with("a@example.com", "role", "'chair'"));
    w.refuses(&with("a@example.com", "status", "'maybe'"));
    w.refuses(&with("a@example.com", "name", "' '"));
    w.refuses(&with("a@example.com", "organizer", "2"));
    w.takes(&with("a@example.com", "organizer", "1"));
    // An address is one guest (case-insensitively), and an event has one organizer.
    w.refuses(&with("a@example.com", "status", "'accepted'"));
    w.refuses(&with("A@Example.com", "status", "'accepted'"));
    w.refuses(&with("b@example.com", "organizer", "1"));
    w.takes(&with("b@example.com", "status", "'declined'"));
    // The person an address resolves to is a person; purging them leaves the guest.
    let ada = w.entity(111, "person", "Ada");
    w.takes(&format!("INSERT INTO person (id) VALUES ({ada})"));
    let bea = w.entity(112, "person", "Bea");
    w.takes(&format!("INSERT INTO person (id) VALUES ({bea})"));
    let by_person = |gid: u64, person: &str| {
        format!(
            "INSERT INTO event_guest (id, event_id, person_id) VALUES ({}, {ev}, {person})",
            id(gid)
        )
    };
    w.refuses(&format!(
        "INSERT INTO event_guest (id, event_id) VALUES ({}, {ev})",
        id(1320)
    ));
    w.takes(&by_person(1321, &bea));
    w.refuses(&by_person(1322, &bea));
    w.takes(&format!("DELETE FROM event_guest WHERE id = {}", id(1321)));
    w.refuses(&format!(
        "UPDATE event_guest SET person_id = {ev} WHERE address = 'b@example.com'"
    ));
    w.takes(&format!(
        "UPDATE event_guest SET person_id = {ada} WHERE address = 'b@example.com'"
    ));
    w.takes(&format!("DELETE FROM entity WHERE id = {ada}"));
    let ev_bytes = id_bytes(110);
    let held: (i64, Option<Vec<u8>>) = w
        .scratch
        .vault
        .read(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*), max(person_id) FROM event_guest WHERE event_id = ?1 AND address = 'b@example.com'",
                [&ev_bytes[..]],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .expect("a row");
    assert_eq!(
        held,
        (1, None),
        "the guest is still there, with nobody behind the address"
    );
    // The guests go with their event.
    w.takes(&format!("DELETE FROM entity WHERE id = {ev}"));
    assert_eq!(
        w.scratch
            .vault
            .read(
                |c| Ok(c.query_row("SELECT COUNT(*) FROM event_guest", [], |r| r
                    .get::<_, i64>(0))?)
            )
            .expect("a count"),
        0
    );
}

#[test]
fn a_one_day_override_is_keyed_in_its_series_form_and_belongs_to_its_timing() {
    let w = World::new("rules_occurrence");
    let zoned = event_in_default_calendar(&w, 120, "Z");
    let floating = event_in_default_calendar(&w, 121, "F");
    let all_day = event_in_default_calendar(&w, 122, "A");
    w.takes(&format!(
        "INSERT INTO event (id, starts, timing, zone, rule) VALUES ({zoned}, '2026-03-02T08:00:00.000Z', 'zoned', 'Europe/Paris', 'FREQ=WEEKLY');
         INSERT INTO event (id, starts, timing, rule) VALUES ({floating}, '2026-03-02T09:00', 'floating', 'FREQ=WEEKLY');
         INSERT INTO event (id, starts, timing, rule) VALUES ({all_day}, '2026-03-02', 'all-day', 'FREQ=WEEKLY');"
    ));
    let day = |series: &str, key: &str| {
        format!("INSERT INTO occurrence (series_id, original_start) VALUES ({series}, '{key}')")
    };
    let day2 = |series: &str, key: &str, columns: &str, values: &str| {
        format!(
            "INSERT INTO occurrence (series_id, original_start, {columns}) VALUES ({series}, '{key}', {values})"
        )
    };
    // The key is in the wall-clock form the series reads in (zoned & floating use wall-clock date-time, all-day uses date).
    w.refuses(&day(&zoned, "2026-03-09T08:00:00.000Z"));
    w.refuses(&day(&zoned, "2026-03-09"));
    w.refuses(&day(&floating, "2026-03-09T09:00:00.000Z"));
    w.refuses(&day(&all_day, "2026-03-09T09:00"));
    w.takes(&day(&zoned, "2026-03-09T09:00:00"));
    w.takes(&day(&floating, "2026-03-09T09:00"));
    w.takes(&day(&all_day, "2026-03-09"));
    // One row a day.
    w.refuses(&day(&all_day, "2026-03-09"));
    // A moved day reads in the series' timing unless it names its own, and only a zoned one has a zone.
    w.refuses(&day2(
        &all_day,
        "2026-03-16",
        "starts",
        "'2026-03-16T10:00'",
    ));
    w.takes(&day2(
        &all_day,
        "2026-03-16",
        "starts, timing",
        "'2026-03-16T10:00', 'floating'",
    ));
    w.refuses(&day2(
        &all_day,
        "2026-03-23",
        "starts, timing, zone",
        "'2026-03-23T10:00', 'floating', 'UTC'",
    ));
    w.refuses(&day2(
        &all_day,
        "2026-03-23",
        "starts, timing",
        "'2026-03-23T10:00:00.000Z', 'zoned'",
    ));
    w.takes(&day2(
        &all_day,
        "2026-03-23",
        "starts, timing, zone",
        "'2026-03-23T10:00:00.000Z', 'zoned', 'UTC'",
    ));
    // Occurrence location allows empty string to clear a series location explicitly.
    w.takes(&day2(&floating, "2026-03-16T09:00", "location", "''"));
    // A series cannot change timing under its days; deleting it takes them.
    w.refuses(&format!(
        "UPDATE event SET timing = 'floating', zone = NULL, starts = '2026-03-02T09:00' WHERE id = {zoned}"
    ));
    w.takes(&format!("DELETE FROM entity WHERE id = {zoned}"));
    let zoned_bytes = id_bytes(120);
    assert_eq!(
        w.scratch
            .vault
            .read(|c| Ok(c.query_row(
                "SELECT COUNT(*) FROM occurrence WHERE series_id = ?1",
                [&zoned_bytes[..]],
                |r| r.get::<_, i64>(0)
            )?))
            .expect("a count"),
        0
    );
}

// ---------------------------------------------------------------------------------------------
// Tasks lane (#1214): a task's due, its day, its series and its alerts
// ---------------------------------------------------------------------------------------------

fn task_row(w: &World, n: u64, title: &str) -> String {
    let t = id(n);
    w.takes(&format!(
        "INSERT INTO entity (id, kind, title, created_at, updated_at) VALUES ({t}, 'task', '{title}', {AT}, {AT})"
    ));
    t
}

#[test]
fn a_task_has_a_title_a_due_in_the_form_its_timing_says_and_a_day_of_its_own() {
    let w = World::new("rules_task");
    // A task is named: a blank title is refused.
    w.refuses(&format!(
        "INSERT INTO entity (id, kind, title, created_at, updated_at) VALUES ({}, 'task', ' ', {AT}, {AT})",
        id(130)
    ));
    let t = task_row(&w, 131, "Call");
    let ins = |columns: &str, values: &str| {
        format!("INSERT INTO task (id, {columns}) VALUES ({t}, {values})")
    };
    // The due and its timing are set together, the zone exactly when zoned.
    w.refuses(&ins("due", "'2026-03-02'"));
    w.refuses(&ins("due_timing", "'all-day'"));
    w.refuses(&ins("due, due_timing", "'2026-03-02T09:00', 'all-day'"));
    w.refuses(&ins("due, due_timing", "'2026-03-02', 'floating'"));
    w.refuses(&ins("due, due_timing", "'2026-03-02T09:00:30', 'floating'"));
    w.refuses(&ins("due, due_timing", "'2026-03-02T09:00:00Z', 'zoned'"));
    w.refuses(&ins(
        "due, due_timing, zone",
        "'2026-03-02T09:00:00.000Z', 'zoned', NULL",
    ));
    w.refuses(&ins(
        "due, due_timing, zone",
        "'2026-03-02T09:00', 'floating', 'UTC'",
    ));
    w.refuses(&ins("due, due_timing", "'2026-03-02', 'noon'"));
    // The planned day is a date, and not the due.
    w.refuses(&ins("scheduled_on", "'2026-03-02T09:00'"));
    w.refuses(&ins("scheduled_on", "'2026-02-30'"));
    // The columns say what they hold: a priority of 0 to 9, a link with an
    // address, a closed status and anchor.
    for (column, value) in [
        ("priority", "10"),
        ("url", "' '"),
        ("status", "'later'"),
        ("anchor", "'whenever'"),
    ] {
        w.refuses(&ins(column, value));
    }
    w.takes(&ins(
        "due, due_timing, zone, scheduled_on, priority, url",
        "'2026-03-02T08:00:00.000Z', 'zoned', 'Europe/Paris', '2026-03-01', 9, 'https://example.com'",
    ));
    // Done requires done_at; cancelled requires cancelled_at; done_at can survive reopening or cancelling.
    w.refuses(&format!("UPDATE task SET status = 'done' WHERE id = {t}"));
    w.refuses(&format!(
        "UPDATE task SET status = 'cancelled' WHERE id = {t}"
    ));
    w.refuses(&format!(
        "UPDATE task SET cancelled_at = {AT} WHERE id = {t}"
    ));
    w.refuses(&format!(
        "UPDATE task SET status = 'done', done_at = -1 WHERE id = {t}"
    ));
    w.takes(&format!(
        "UPDATE task SET status = 'done', done_at = {AT} WHERE id = {t}"
    ));
    w.takes(&format!(
        "UPDATE task SET status = 'cancelled', cancelled_at = {AT} WHERE id = {t}"
    ));
    w.takes(&format!(
        "UPDATE task SET status = 'open', cancelled_at = NULL WHERE id = {t}"
    ));
}

#[test]
fn a_repeat_needs_a_due_and_its_series_is_a_minted_id_that_points_at_no_row() {
    let w = World::new("rules_task_series");
    let t = task_row(&w, 140, "Water");
    let series = id(0xaa);
    let ins = |columns: &str, values: &str| {
        format!("INSERT INTO task (id, {columns}) VALUES ({t}, {values})")
    };
    w.refuses(&ins("rule", "'FREQ=DAILY'"));
    w.refuses(&ins("series_id", "x'0102'"));
    // A series id names no entity: purging whatever it was minted beside cuts nothing.
    w.takes(&ins(
        "due, due_timing, rule, series_id",
        &format!("'2026-03-02', 'all-day', 'FREQ=DAILY', {series}"),
    ));
    let next = task_row(&w, 141, "Water");
    w.takes(&format!(
        "INSERT INTO task (id, due, due_timing, rule, series_id)
         VALUES ({next}, '2026-03-03', 'all-day', 'FREQ=DAILY', {series})"
    ));
    w.takes(&format!("DELETE FROM entity WHERE id = {t}"));
    let series_bytes = id_bytes(0xaa);
    let held: i64 = w
        .scratch
        .vault
        .read(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM task WHERE series_id = ?1",
                [&series_bytes[..]],
                |r| r.get(0),
            )?)
        })
        .expect("a count");
    assert_eq!(held, 1, "the series outlives its first task");
    // A task that repeats keeps a due: it cannot lose it and keep the rule.
    w.refuses(&format!(
        "UPDATE task SET due = NULL, due_timing = NULL WHERE id = {next}"
    ));
}

#[test]
fn a_reminder_counts_back_from_a_due_so_a_task_without_one_holds_none() {
    let w = World::new("rules_task_reminder");
    let t = task_row(&w, 150, "Call");
    w.takes(&format!("INSERT INTO task (id) VALUES ({t})"));
    let remind = |rid: u64| {
        format!(
            "INSERT INTO reminder (id, entity_id, entity_kind, offset_min) VALUES ({}, {t}, 'task', 10)",
            id(rid)
        )
    };
    w.refuses_with(&remind(1350), "counts back from a due date");
    w.takes(&format!(
        "UPDATE task SET due = '2026-03-02', due_timing = 'all-day' WHERE id = {t}"
    ));
    w.takes(&remind(1350));
    // Clearing the due takes the task's reminders with it.
    w.takes(&format!(
        "UPDATE task SET due = NULL, due_timing = NULL WHERE id = {t}"
    ));
    let t_bytes = id_bytes(150);
    let held: i64 = w
        .scratch
        .vault
        .read(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM reminder WHERE entity_id = ?1",
                [&t_bytes[..]],
                |r| r.get(0),
            )?)
        })
        .expect("a count");
    assert_eq!(held, 0);
}

// ---------------------------------------------------------------------------------------------
// F1, L1, L6: a workout, a day's total and a reading are held by their own rules
// ---------------------------------------------------------------------------------------------

#[test]
fn a_workout_is_of_a_workout_kind_in_a_span_and_a_place_that_is_one() {
    let w = World::new("rules_workout");
    let person = w.entity(130, "person", "P");
    w.takes(&format!("INSERT INTO person (id) VALUES ({person})"));
    let note = w.entity(131, "note", "N");
    let place = w.entity(132, "place", "Park");
    w.takes(&format!("INSERT INTO place (id) VALUES ({place})"));
    let run_kind = id_blob("workout_kind:run");
    let workout = |n: u64, columns: &str, values: &str| {
        let wid = id(n);
        format!(
            "INSERT INTO entity (id, kind, title, created_at, updated_at) VALUES ({wid}, 'workout', 'Run', {AT}, {AT});
             INSERT INTO activity (is_exercise, kind, id, starts{columns}) VALUES (1, 'workout', {wid}, {AT}{values});"
        )
    };
    let with = |n: u64, columns: &str, values: &str| {
        workout(
            n,
            &format!(", type_id{columns}"),
            &format!(", {run_kind}{values}"),
        )
    };
    // the kind of workout is a workout kind, not any entity; the row has one
    w.refuses(&workout(133, "", ""));
    w.refuses(&workout(134, ", type_id", &format!(", {person}")));
    w.refuses(&workout(135, ", type_id", &format!(", {note}")));
    w.takes(&with(136, "", ""));
    // Even with no metrics, a workout belongs to the exercise vocabulary.
    w.refuses("UPDATE activity SET is_exercise = 0 WHERE kind = 'workout'");
    // a span ends at or after its start; the figures are not negative or empty
    w.refuses_with(&with(137, ", ends", &format!(", {EARLIER}")), "CHECK");
    w.takes(&with(138, ", ends", &format!(", {AT}")));
    w.refuses(&with(139, ", distance_m", ", -1"));
    w.refuses(&with(140, ", moving_s", ", 0"));
    w.refuses(&with(141, ", heart_bpm", ", 0"));
    w.takes(&with(
        142,
        ", distance_m, moving_s, heart_bpm, energy_kcal, climb_m",
        ", 5000, 1800, 140, 300, 10",
    ));
    // a place is a place
    w.refuses(&with(143, ", place_id", &format!(", {note}")));
    w.takes(&with(
        144,
        ", place_id, notes",
        &format!(", {place}, 'felt good'"),
    ));
    // Pre-1970 workout starts are allowed (`offset_min` stays bounded to real timezones).
    w.takes(&format!(
        "INSERT INTO entity (id, kind, title, created_at, updated_at) VALUES ({}, 'workout', 'Old Run', {AT}, {AT});
         INSERT INTO activity (is_exercise, kind, id, type_id, starts, offset_min) VALUES (1, 'workout', {}, {run_kind}, -86400000, -300);",
        id(145),
        id(145),
    ));
    w.refuses(&with(146, ", offset_min", ", 1500"));
    // a workout is `with` people and nothing else
    let wid = id(138);
    w.refuses(&format!(
        "INSERT INTO edge (from_id, rel, to_id, created_at) VALUES ({wid}, 'with', {note}, {AT})"
    ));
    w.takes(&format!(
        "INSERT INTO edge (from_id, rel, to_id, created_at) VALUES ({wid}, 'with', {person}, {AT})"
    ));
}

#[test]
fn a_day_has_one_total_of_a_daily_metric_and_never_a_negative_one() {
    let w = World::new("rules_measurement");
    let person = w.entity(150, "person", "P");
    w.takes(&format!("INSERT INTO person (id) VALUES ({person})"));
    let total = |day: &str, metric: &str, value: &str| {
        format!(
            "INSERT INTO measurement (person_id, day, metric, value) VALUES ({person}, '{day}', '{metric}', {value})"
        )
    };
    w.takes(&total("2026-03-01", "steps", "8000"));
    // one figure per person, day and metric
    w.refuses(&total("2026-03-01", "steps", "9000"));
    w.takes(&total("2026-03-02", "steps", "9000"));
    // a day is a date; a total is not negative; a reading's metric is not a total's
    w.refuses(&total("2026-02-30", "steps", "1"));
    w.refuses(&total("2026-03-03", "steps", "-1"));
    w.refuses(&total("2026-03-03", "weight_kg", "70"));
    w.refuses(&total("2026-03-03", "blood_pressure", "120"));
    w.refuses(&total("2026-03-03", "mood", "1"));
    // the store it came from is an origin
    let nobody = id(1360);
    w.refuses(&format!(
        "INSERT INTO measurement (person_id, day, metric, value, stated_value, origin_id) VALUES ({person}, '2026-03-04', 'steps', 1, 1, {nobody})"
    ));
    // what the store stated comes with the store, and is not negative
    w.refuses(&format!(
        "INSERT INTO measurement (person_id, day, metric, value, stated_value) VALUES ({person}, '2026-03-04', 'steps', 1, 1)"
    ));
    w.refuses(&format!(
        "INSERT INTO measurement (person_id, day, metric, value, origin_id) VALUES ({person}, '2026-03-04', 'steps', 1, {nobody})"
    ));
}

#[test]
fn a_reading_may_be_negative_has_a_context_when_it_says_so_and_is_a_person_s() {
    let w = World::new("rules_reading_more");
    let person = w.entity(160, "person", "P");
    w.takes(&format!("INSERT INTO person (id) VALUES ({person})"));
    let note = w.entity(161, "note", "N");
    let reading = |n: u64, extra_columns: &str, extra_values: &str, holder: &str, at: i64| {
        let rid = id(n);
        format!(
            "INSERT INTO entity (id, kind, title, created_at, updated_at) VALUES ({rid}, 'reading', '', {AT}, {AT});
             INSERT INTO reading (id, person_id, metric, at, value{extra_columns}) VALUES ({rid}, {holder}, 'glucose_mmol', {at}, -1.5{extra_values});"
        )
    };
    // a reading may be negative and pre-1970; sleep_on is a real day and offset_min is bounded
    w.takes(&reading(162, "", "", &person, AT));
    w.takes(&reading(163, "", "", &person, -86_400_000));
    w.refuses(&reading(164, ", offset_min", ", -1200", &person, AT));
    w.refuses(&reading(169, ", sleep_on", ", '2026-02-30'", &person, AT));
    w.takes(&reading(
        170,
        ", offset_min, sleep_on",
        ", -300, '2026-03-01'",
        &person,
        AT,
    ));
    // a context is words or absent, never blank
    w.takes(&reading(165, ", context", ", 'fasting'", &person, AT));
    w.refuses(&reading(166, ", context", ", '  '", &person, AT));
    // a reading is a person's, not any entity's
    w.refuses(&reading(167, "", "", &note, AT));
    // not a `[[title]]` target and not a link end
    let rid = id(162);
    w.refuses_with(
        &format!(
            "INSERT INTO mention_match(token_id, source_id, target_id, binding) VALUES ({note}, {note}, {rid}, 0)"
        ),
        "cannot mention",
    );
    // takes no tag
    let tag = w.entity(168, "tag", "walk");
    w.refuses(&format!(
        "INSERT INTO edge (from_id, rel, to_id, created_at) VALUES ({rid}, 'tagged', {tag}, {AT})"
    ));
}

// ---------------------------------------------------------------------------------------------
// Docs, Photos and Places (#1214): C2, A11, H1, H3, D5
// ---------------------------------------------------------------------------------------------

#[test]
fn a_document_a_folder_an_album_and_a_place_need_a_name_and_a_photograph_does_not() {
    let w = World::new("rules_docs_names");
    for (n, kind) in [
        (402, "document"),
        (404, "folder"),
        (406, "album"),
        (408, "place"),
    ] {
        for blank in ["", "  "] {
            w.refuses_with(
                &format!(
                    "INSERT INTO entity (id, kind, title, created_at, updated_at)
                     VALUES ({}, '{kind}', '{blank}', {AT}, {AT})",
                    id(401)
                ),
                "this kind needs a name",
            );
        }
        w.entity(n, kind, "Named");
    }
    w.entity(403, "photo", "");
}

#[test]
fn a_document_sits_in_a_folder_and_a_folder_in_a_folder_and_nothing_else_is_a_home_for_one() {
    let w = World::new("rules_docs_home");
    let (outer, inner) = (
        w.entity(410, "folder", "Outer"),
        w.entity(411, "folder", "Inner"),
    );
    let book = w.entity(412, "notebook", "Book");
    let insert = |n: u64, kind: &str, parent: &str, parent_kind: &str| {
        format!(
            "INSERT INTO entity (id, kind, title, parent_id, parent_kind, created_at, updated_at)
             VALUES ({}, '{kind}', 'x', {parent}, '{parent_kind}', {AT}, {AT})",
            id(n)
        )
    };
    w.takes(&insert(413, "document", &outer, "folder"));
    w.refuses_with(&insert(414, "document", &book, "notebook"), "FOREIGN KEY");
    w.takes(&format!(
        "UPDATE entity SET parent_id = {outer}, parent_kind = 'folder' WHERE id = {inner}"
    ));
    // A folder never ends up inside itself, however deep.
    w.refuses_with(
        &format!(
            "UPDATE entity SET parent_id = {inner}, parent_kind = 'folder' WHERE id = {outer}"
        ),
        "no loops",
    );
    // Two siblings may repeat a name.
    w.takes(&insert(415, "folder", &outer, "folder").replace("'x'", "'Inner'"));
    // A document is one column's home: it has no second one.
    w.takes(&format!(
        "UPDATE entity SET parent_id = NULL, parent_kind = NULL WHERE id = {}",
        id(413)
    ));
}

#[test]
fn a_photograph_is_a_picture_with_a_kept_clip_whole_coordinates_and_a_lineage_without_loops() {
    let w = World::new("rules_photo");
    let hash = blob_hash(0xdd);
    let clip = blob_hash(0xee);
    w.takes(&format!(
        "INSERT INTO blob (hash, size) VALUES ({hash}, 3), ({clip}, 4)"
    ));
    let one = w.entity(420, "photo", "");
    let row = |pid: &str, extra_cols: &str, extra_vals: &str, media: &str| {
        format!(
            "INSERT INTO photo (id, blob, media_type, form, effective_at{extra_cols})
             VALUES ({pid}, {hash}, '{media}', 'photo', {AT}{extra_vals})"
        )
    };
    // Sound is kept in Docs.
    w.refuses_with(&row(&one, "", "", "audio/mpeg"), "CHECK");
    w.refuses_with(&row(&one, "", "", "AUDIO/ogg"), "CHECK");
    // `form` is a lookup row.
    w.refuses_with(
        &format!(
            "INSERT INTO photo (id, blob, media_type, form, effective_at) VALUES ({one}, {hash}, 'image/png', 'hologram', {AT})"
        ),
        "FOREIGN KEY",
    );
    // A latitude and a longitude go together and stay on the globe.
    w.refuses_with(&row(&one, ", lat", ", 1.0", "image/png"), "CHECK");
    w.refuses_with(
        &row(&one, ", lat, lon", ", 91.0, 0.0", "image/png"),
        "CHECK",
    );
    w.refuses_with(
        &row(&one, ", lat, lon", ", 0.0, 181.0", "image/png"),
        "CHECK",
    );
    // A clip's length needs the clip.
    w.refuses_with(
        &row(&one, ", motion_duration_s", ", 1.5", "image/png"),
        "CHECK",
    );
    w.takes(&row(
        &one,
        ", lat, lon, motion_blob, motion_duration_s",
        &format!(", 48.0, 2.0, {clip}, 1.5"),
        "image/png",
    ));
    // The same bytes may be a second photograph: the blob is not unique.
    let two = w.entity(421, "photo", "");
    w.takes(&row(&two, "", "", "image/png"));
    // A photograph is never an edit of itself or of its own edit.
    w.refuses_with(
        &format!("UPDATE photo SET edited_from = {one} WHERE id = {one}"),
        "no loops",
    );
    w.takes(&format!(
        "UPDATE photo SET edited_from = {one} WHERE id = {two}"
    ));
    w.refuses_with(
        &format!("UPDATE photo SET edited_from = {two} WHERE id = {one}"),
        "no loops",
    );
    // A place is a named place the member has; a photograph's `place_id` is a place's id.
    let note = w.entity(422, "note", "N");
    w.refuses_with(
        &format!("UPDATE photo SET place_id = {note} WHERE id = {one}"),
        "FOREIGN KEY",
    );
    let place = w.entity(423, "place", "Cabin");
    w.takes(&format!(
        "INSERT INTO place (id, lat, lon) VALUES ({place}, 61.0, 7.0)"
    ));
    w.refuses_with(
        &format!("UPDATE place SET lat = NULL WHERE id = {place}"),
        "CHECK",
    );
    w.takes(&format!(
        "UPDATE photo SET place_id = {place} WHERE id = {one}"
    ));
}

#[test]
fn an_album_holds_photographs_in_an_order_and_a_photograph_may_be_in_two() {
    let w = World::new("rules_album");
    let (a, b) = (w.entity(430, "album", "A"), w.entity(431, "album", "B"));
    let photo = w.entity(432, "photo", "");
    let note = w.entity(433, "note", "N");
    let edge = |from: &str, to: &str, position: &str| {
        format!(
            "INSERT INTO edge (from_id, rel, to_id, position, created_at)
             VALUES ({from}, 'contains', {to}, {position}, {AT})"
        )
    };
    w.takes(&edge(&a, &photo, "1.0"));
    w.takes(&edge(&b, &photo, "1.0"));
    w.refuses_with(&edge(&a, &note, "2.0"), "no edge of this relation");
    w.refuses_with(&edge(&photo, &a, "2.0"), "no edge of this relation");
}

// ---------------------------------------------------------------------------------------------
// Chat (L5, A1, A3): a chat is an ordinary entity; a message is a closed state machine
// ---------------------------------------------------------------------------------------------

#[test]
fn a_chat_needs_a_title_and_a_message_is_a_state_machine_with_lookup_reasons() {
    let w = World::new("rules_chat");
    w.refuses(&format!(
        "INSERT INTO entity (id, kind, title, created_at, updated_at) VALUES ({}, 'thread', '', {AT}, {AT})",
        id(200)
    ));
    let chat = w.entity(201, "thread", "Chat");
    w.takes(&format!("INSERT INTO thread (id) VALUES ({chat})"));
    let message = |ordinal: i64, role: &str, outcome: &str, cols: &str, vals: &str| {
        format!(
            "INSERT INTO message (thread_id, ordinal, role, text, outcome, created_at, updated_at{cols})
             VALUES ({chat}, {ordinal}, '{role}', 't', '{outcome}', {AT}, {AT}{vals})"
        )
    };
    w.takes(&message(0, "user", "sent", "", ""));
    // The question is `sent` and only the question is; an answer is none of `sent`.
    w.refuses(&message(1, "user", "answered", "", ""));
    w.refuses(&message(1, "assistant", "sent", "", ""));
    w.refuses(&message(1, "assistant", "bogus", "", ""));
    // A refusal names a reason of the lookup and no other outcome does.
    w.refuses(&message(1, "assistant", "refused", "", ""));
    w.refuses(&message(
        1,
        "assistant",
        "answered",
        ", refusal",
        ", 'no_tool_fits'",
    ));
    w.refuses(&message(
        1,
        "assistant",
        "refused",
        ", refusal",
        ", 'no_such_reason'",
    ));
    w.takes(&message(
        1,
        "assistant",
        "refused",
        ", refusal",
        ", 'no_tool_fits'",
    ));
    // A notice is a row of its lookup and rides an assistant's message only.
    w.refuses(&message(
        2,
        "assistant",
        "answered",
        ", notice",
        ", 'no_such_notice'",
    ));
    w.refuses(&message(2, "user", "sent", ", notice", ", 'doc_truncated'"));
    w.takes(&message(
        2,
        "assistant",
        "answered",
        ", notice",
        ", 'doc_truncated'",
    ));
    // A lookup row a message uses is not taken away.
    w.refuses("DELETE FROM vocab WHERE domain = 'message_refusal' AND code = 'no_tool_fits'");
    // A message holds no routing record and no card snapshot: a card is a row of its own.
    let columns: Vec<String> = w
        .scratch
        .vault
        .read(|c| {
            Ok(c.prepare("SELECT name FROM pragma_table_info('message')")?
                .query_map([], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?)
        })
        .unwrap();
    assert!(
        !columns
            .iter()
            .any(|name| name == "record" || name == "cards")
    );
    // A message is never born settled, and a thread holds one proposal waiting.
    for settled in ["applied", "dismissed", "stale", "failed"] {
        w.refuses_with(
            &message(5, "assistant", settled, "", ""),
            "proposed before it is settled",
        );
    }
    w.takes(&message(5, "assistant", "proposed", "", ""));
    w.refuses(&message(6, "assistant", "proposed", "", ""));
    // A proposal settles once; a told answer never changes.
    let set = |ordinal: i64, to: &str| {
        format!(
            "UPDATE message SET outcome = '{to}' WHERE thread_id = {chat} AND ordinal = {ordinal}"
        )
    };
    w.refuses_with(&set(2, "dismissed"), "only a proposal settles");
    w.refuses_with(&set(5, "answered"), "settles as applied");
    w.takes(&set(5, "stale"));
    w.refuses_with(&set(5, "applied"), "only a proposal settles");
    // With the first settled another may wait.
    w.takes(&message(6, "assistant", "proposed", "", ""));
    // The same ordinal is one message.
    w.refuses(&message(6, "assistant", "answered", "", ""));
    // Deleting the chat takes its messages.
    w.takes(&format!("DELETE FROM entity WHERE id = {chat}"));
    assert_eq!(
        w.scratch
            .vault
            .read(|c| Ok(c.query_row("SELECT count(*) FROM message", [], |r| r.get::<_, i64>(0))?))
            .unwrap(),
        0
    );
}

#[test]
fn an_attachment_is_a_photo_a_document_or_an_image_and_a_purged_item_leaves_its_label() {
    let w = World::new("rules_attachment");
    let chat = w.entity(210, "thread", "Chat");
    let photo = w.entity(211, "photo", "");
    let doc = w.entity(212, "document", "d");
    let hash = blob_hash(0xab);
    let missing_hash = blob_hash(0xcd);
    w.takes(&format!(
        "INSERT INTO thread (id) VALUES ({chat});
         INSERT INTO blob (hash, size) VALUES ({hash}, 4);
         INSERT INTO message (thread_id, ordinal, role, text, outcome, created_at, updated_at)
           VALUES ({chat}, 0, 'user', 'q', 'sent', {AT}, {AT});"
    ));
    let attach = |position: i64, form: &str, label: &str, entity: &str, thumb: &str| {
        format!(
            "INSERT INTO message_part (part, thread_id, ordinal, position, form, label, entity_id, thumb)
             VALUES ('attachment', {chat}, 0, {position}, '{form}', {label}, {entity}, {thumb})"
        )
    };
    let label = "'l'";
    // An image is its thumbnail and its label and no vault item; a photo or a document holds no
    // thumbnail and no label (its title is read live).
    w.refuses(&attach(0, "image", label, "NULL", "NULL"));
    w.refuses(&attach(0, "image", "NULL", "NULL", &hash));
    w.refuses(&attach(0, "image", label, &photo, &hash));
    w.refuses(&attach(0, "photo", "NULL", "NULL", &hash));
    w.refuses(&attach(0, "photo", label, &photo, "NULL"));
    w.refuses(&attach(0, "document", "NULL", &doc, &hash));
    w.refuses(&attach(0, "video", "NULL", &doc, "NULL"));
    w.refuses(&attach(0, "image", label, "NULL", &missing_hash));
    w.refuses(&attach(-1, "photo", "NULL", &photo, "NULL"));
    w.takes(&attach(0, "image", label, "NULL", &hash));
    w.takes(&attach(1, "photo", "NULL", &photo, "NULL"));
    w.takes(&attach(2, "document", "NULL", &doc, "NULL"));
    w.refuses(&attach(2, "document", "NULL", &doc, "NULL"));
    // A thumbnail is rented: the blob is not deleted from under it.
    w.refuses(&format!("DELETE FROM blob WHERE hash = {hash}"));
    // The item is purged and the attachment points at nothing, holding no word of it; the image
    // keeps its own label.
    w.takes(&format!("DELETE FROM entity WHERE id = {doc}"));
    assert_eq!(
        w.scratch
            .vault
            .read(|c| Ok(c.query_row(
                "SELECT count(*) FROM message_part WHERE part = 'attachment' AND form = 'document' AND label IS NULL AND entity_id IS NULL",
                [],
                |r| r.get::<_, i64>(0)
            )?))
            .unwrap(),
        1
    );
    assert_eq!(
        w.scratch
            .vault
            .read(|c| Ok(c.query_row(
                "SELECT count(*) FROM message_part WHERE part = 'attachment' AND form = 'image' AND label = 'l'",
                [],
                |r| r.get::<_, i64>(0)
            )?))
            .unwrap(),
        1
    );
}

#[test]
fn a_card_is_an_item_and_a_closed_code_and_a_purged_item_leaves_a_tombstone() {
    let w = World::new("rules_card");
    let chat = w.entity(215, "thread", "Chat");
    let note = w.entity(216, "note", "Zanzibar");
    w.takes(&format!(
        "INSERT INTO thread (id) VALUES ({chat});
         INSERT INTO message (thread_id, ordinal, role, text, outcome, created_at, updated_at)
           VALUES ({chat}, 0, 'assistant', 'a', 'answered', {AT}, {AT});"
    ));
    let card = |position: i64, entity: &str, qualifier: &str| {
        format!(
            "INSERT INTO message_part (part, thread_id, ordinal, position, entity_id, qualifier)
             VALUES ('card', {chat}, 0, {position}, {entity}, {qualifier})"
        )
    };
    w.refuses(&card(0, &id(9999), "NULL"));
    for bad in [
        "'Due'",
        "'due date'",
        "'reveal:password'",
        "'1due'",
        "''",
        "'due______________________'",
    ] {
        w.refuses(&card(0, &note, bad));
    }
    w.refuses(&card(-1, &note, "NULL"));
    w.refuses(&format!(
        "INSERT INTO message_part (part, thread_id, ordinal, position) VALUES ('card', {chat}, 7, 0)"
    ));
    w.takes(&card(0, &note, "NULL"));
    // Each list starts at zero. A second attachment at the same position is ambiguous.
    let attachment = format!(
        "INSERT INTO message_part (thread_id, ordinal, part, position, form)
         VALUES ({chat}, 0, 'attachment', 0, 'document')"
    );
    w.takes(&attachment);
    w.refuses(&attachment);
    w.takes(&card(1, &note, "'edit_secret'"));
    w.refuses(&card(1, &note, "'due'"));
    // The item is purged: the card stays, pointing at nothing.
    w.takes(&format!("DELETE FROM entity WHERE id = {note}"));
    assert_eq!(
        w.scratch
            .vault
            .read(|c| Ok(c.query_row(
                "SELECT count(*) FROM message_part WHERE part = 'card' AND entity_id IS NULL",
                [],
                |r| r.get::<_, i64>(0)
            )?))
            .unwrap(),
        2
    );
    // The chat is deleted: its cards go with its messages.
    w.takes(&format!("DELETE FROM entity WHERE id = {chat}"));
    assert_eq!(
        w.scratch
            .vault
            .read(|c| Ok(c.query_row(
                "SELECT count(*) FROM message_part WHERE part = 'card'",
                [],
                |r| r.get::<_, i64>(0)
            )?))
            .unwrap(),
        0
    );
}

#[test]
fn a_reminder_snooze_clears_on_edits_and_goes_with_its_item() {
    let w = World::new("rules_snooze");
    let snoozed_count = |w: &World| -> i64 {
        w.scratch
            .vault
            .read(|c| {
                Ok(c.query_row(
                    "SELECT count(*) FROM reminder WHERE snoozed_until IS NOT NULL",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap()
    };
    let event = event_in_default_calendar(&w, 220, "Standup");
    let task = w.entity(221, "task", "Call");
    let person = w.entity(223, "person", "Ada");
    let item = w.entity(224, "locker_item", "Bank");
    let date_id = id(225);
    let expiry_id = id(226);
    w.takes(&format!(
        "INSERT INTO event (id, starts, timing) VALUES ({event}, '2030-03-01T10:00', 'floating');
         INSERT INTO task (id, due, due_timing) VALUES ({task}, '2030-03-01', 'all-day');
         INSERT INTO person (id) VALUES ({person});
         INSERT INTO person_date (id, person_id, kind, date)
           VALUES ({date_id}, {person}, 'birthday', '1990-03-14');
         INSERT INTO locker_item (id, type) VALUES ({item}, 'login');
         INSERT INTO locker_item_field (id, item_id, item_type, label, kind, value_text, created_at, updated_at)
           VALUES ({expiry_id}, {item}, 'login', 'Expiry', 'date', '2030-01-31', {AT}, {AT});"
    ));
    let (r_ev, r_task, r_person, r_item) = (id(1401), id(1402), id(1403), id(1404));
    // Negative snoozed_until is refused.
    w.refuses(&format!(
        "INSERT INTO reminder (id, entity_id, entity_kind, offset_min, snoozed_until)
         VALUES ({r_ev}, {event}, 'event', 10, -1)"
    ));
    w.takes(&format!(
        "INSERT INTO reminder (id, entity_id, entity_kind, offset_min)
           VALUES ({r_ev}, {event}, 'event', 10);
         INSERT INTO reminder (id, entity_id, entity_kind, offset_min)
           VALUES ({r_task}, {task}, 'task', 10);
         INSERT INTO reminder (id, entity_id, entity_kind, date_id, offset_min)
           VALUES ({r_person}, {person}, 'person', {date_id}, 1440);
         INSERT INTO reminder (id, entity_id, entity_kind, field_id, offset_min)
           VALUES ({r_item}, {item}, 'locker_item', {expiry_id}, 0);
         UPDATE reminder SET snoozed_until = {LATER} WHERE id IN ({r_ev}, {r_task}, {r_person}, {r_item});"
    ));
    assert_eq!(snoozed_count(&w), 4);
    // Editing the event clears its snooze.
    w.takes(&format!(
        "UPDATE event SET starts = '2030-03-01T11:00' WHERE id = {event}"
    ));
    assert_eq!(snoozed_count(&w), 3);
    // Deleting the person_date or locker_item_field cascades its reminder.
    w.takes(&format!("DELETE FROM person_date WHERE id = {date_id}"));
    assert_eq!(snoozed_count(&w), 2);
    w.takes(&format!(
        "DELETE FROM locker_item_field WHERE id = {expiry_id}"
    ));
    assert_eq!(snoozed_count(&w), 1);
    w.takes(&format!("DELETE FROM entity WHERE id = {task}"));
    assert_eq!(snoozed_count(&w), 0);
}

// ---------------------------------------------------------------------------------------------
// A2: every instant column is an INTEGER epoch-ms timestamp
// ---------------------------------------------------------------------------------------------

#[test]
fn every_instant_column_carries_the_clocks_form_and_the_database_refuses_the_rest() {
    let w = World::new("rules_instants");
    let missing: Vec<String> = w
        .scratch
        .vault
        .read(|c| {
            let mut missing = Vec::new();
            let mut looked_at = 0;
            let tables: Vec<(String, String)> = c
                .prepare("SELECT name, sql FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\'")?
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            for (table, sql) in tables {
                let sql = sql.split_whitespace().collect::<Vec<_>>().join(" ");
                let columns: Vec<(String, String)> = c
                    .prepare("SELECT name, type FROM pragma_table_info(?1)")?
                    .query_map([&table], |row| Ok((row.get(0)?, row.get(1)?)))?
                    .collect::<rusqlite::Result<_>>()?;
                for (column, col_type) in columns {
                    let moment = column == "at"
                        || column.ends_with("_at")
                        || column.ends_with("_until")
                        || (matches!(column.as_str(), "starts" | "ends")
                            && matches!(table.as_str(), "workout" | "touch"));
                    if !moment {
                        continue;
                    }
                    looked_at += 1;
                    if !col_type.eq_ignore_ascii_case("INTEGER") {
                        missing.push(format!("{table}.{column} (type={col_type})"));
                        continue;
                    }
                    // Historical media (`photo`), `workout`, `touch`, and `reading` allow pre-1970 epoch-ms;
                    // `workout.ends` and `touch.ends` are bounded by `ends >= starts`.
                    let allows_pre_epoch = (table == "photo"
                        && matches!(column.as_str(), "taken_at" | "effective_at"))
                        || (matches!(table.as_str(), "workout" | "touch") && column == "starts")
                        || (table == "reading" && column == "at");
                    let bounded_by_starts = matches!(table.as_str(), "workout" | "touch")
                        && column == "ends";
                    if !allows_pre_epoch
                        && !bounded_by_starts
                        && !sql.contains(&format!("{column} >= 0"))
                    {
                        missing.push(format!("{table}.{column} (missing >= 0)"));
                    }
                }
            }
            assert!(looked_at > 20, "the reading found the moments of the file");
            Ok(missing)
        })
        .expect("reads the schema");
    assert!(
        missing.is_empty(),
        "an instant column is not INTEGER >= 0: {missing:?}"
    );

    // Negative integers are refused by CHECK, and text timestamps are refused by STRICT typing.
    w.refuses(&format!(
        "INSERT INTO entity (id, kind, title, created_at, updated_at)
         VALUES ({}, 'note', 'x', -1, {AT})",
        id(900)
    ));
    w.refuses_strict_type(&format!(
        "INSERT INTO entity (id, kind, title, created_at, updated_at)
         VALUES ({}, 'note', 'x', '2026-03-01T09:00:00.000Z', {AT})",
        id(900)
    ));
    w.refuses(&format!(
        "INSERT INTO entity (id, kind, title, created_at, updated_at, deleted_at, purge_at)
         VALUES ({}, 'note', 'x', {AT}, {AT}, -1, {AT})",
        id(901)
    ));
    w.refuses("UPDATE vault SET written_at = -1");
    w.refuses("INSERT INTO action_key (key, asked, at) VALUES ('k', 'a', -1)");
    let orig = id(1450);
    w.refuses(&format!(
        "INSERT INTO origin (id, system, ref, label, created_at)
         VALUES ({orig}, 'files', 'r', 'r', -1)"
    ));
    w.takes(&format!(
        "INSERT INTO origin (id, system, ref, label, created_at)
         VALUES ({orig}, 'files', 'r', 'r', {AT})"
    ));
    w.refuses(&format!(
        "INSERT INTO source (id, origin_id, system, external_id, seen_at)
         VALUES ({}, {orig}, 'files', 'x', -1)",
        id(1451)
    ));
    w.refuses(&format!(
        "UPDATE origin SET retired_at = -1 WHERE id = {orig}"
    ));
    let note = w.entity(902, "note", "n");
    w.refuses_with(
        &format!(
            "INSERT INTO revision (entity_id, seq, at, actor, shape)
             VALUES ({note}, 1, -1, 'member', 1)"
        ),
        "CHECK",
    );
    w.takes(&format!(
        "INSERT INTO revision (entity_id, seq, at, actor, shape)
         VALUES ({note}, 1, {AT}, 'member', 1)"
    ));
    let thread = w.entity(903, "thread", "t");
    w.takes(&format!("INSERT INTO thread (id) VALUES ({thread})"));
    w.refuses(&format!(
        "INSERT INTO message (thread_id, ordinal, role, text, outcome, created_at, updated_at)
         VALUES ({thread}, 0, 'user', 'hi', 'sent', {AT}, -1)"
    ));
}

// ---------------------------------------------------------------------------------------------
// O-13, O-18: a task's section is its list's; a mood is a journal entry's
// ---------------------------------------------------------------------------------------------

#[test]
fn a_tasks_section_is_one_of_the_list_it_sits_in_and_leaving_the_list_leaves_it() {
    let w = World::new("rules_task_section");
    let errands = w.entity(301, "task_list", "Errands");
    let home = w.entity(302, "task_list", "Home");
    let produce = id(1460);
    let garden = id(1461);
    let section = |sid: &str, list: &str, title: &str| {
        format!(
            "INSERT INTO task_section (id, list_id, title, created_at, updated_at)
             VALUES ({sid}, {list}, '{title}', {AT}, {AT})"
        )
    };
    w.takes(&section(&produce, &errands, "Produce"));
    w.takes(&section(&garden, &home, "Garden"));
    w.refuses_with(&section(&id(1462), &errands, " "), "CHECK");
    // A section belongs to a task list, not any entity.
    let note = w.entity(303, "note", "N");
    w.refuses_with(&section(&id(1463), &note, "Odd"), "FOREIGN KEY");
    let task = id(304);
    w.takes(&format!(
        "INSERT INTO entity (id, kind, title, parent_id, parent_kind, created_at, updated_at)
         VALUES ({task}, 'task', 'Bananas', {errands}, 'task_list', {AT}, {AT})"
    ));
    w.refuses_with(
        &format!("INSERT INTO task (id, section_id) VALUES ({task}, {garden})"),
        "not in the list this task is in",
    );
    w.takes(&format!(
        "INSERT INTO task (id, section_id) VALUES ({task}, {produce})"
    ));
    w.refuses_with(
        &format!("UPDATE task SET section_id = {garden} WHERE id = {task}"),
        "not in the list this task is in",
    );
    // Moving to another list leaves the section.
    w.takes(&format!(
        "UPDATE entity SET parent_id = {home} WHERE id = {task}"
    ));
    let task_bytes = id_bytes(304);
    let held: Option<Vec<u8>> = w
        .scratch
        .vault
        .read(|c| {
            Ok(c.query_row(
                "SELECT section_id FROM task WHERE id = ?1",
                [&task_bytes[..]],
                |r| r.get(0),
            )?)
        })
        .expect("the task");
    assert_eq!(held, None, "a task that left its list left its section");
    w.takes(&format!(
        "UPDATE task SET section_id = {garden} WHERE id = {task}"
    ));
    // Removing a section leaves its tasks in the list with none.
    w.takes(&format!("DELETE FROM task_section WHERE id = {garden}"));
    let held: Option<Vec<u8>> = w
        .scratch
        .vault
        .read(|c| {
            Ok(c.query_row(
                "SELECT section_id FROM task WHERE id = ?1",
                [&task_bytes[..]],
                |r| r.get(0),
            )?)
        })
        .expect("the task");
    assert_eq!(held, None);
}

#[test]
fn only_a_journal_entry_has_a_mood_and_a_mood_is_a_word() {
    let w = World::new("rules_note_mood");
    let note = w.entity(311, "note", "N");
    w.refuses_with(
        &format!("INSERT INTO note (id, mood) VALUES ({note}, 'calm')"),
        "CHECK",
    );
    w.refuses_with(
        &format!("INSERT INTO note (id, journal_on, mood) VALUES ({note}, '2026-03-01', ' ')"),
        "CHECK",
    );
    w.takes(&format!(
        "INSERT INTO note (id, journal_on, mood) VALUES ({note}, '2026-03-01', 'calm')"
    ));
    w.refuses_with(
        &format!("UPDATE note SET journal_on = NULL WHERE id = {note}"),
        "CHECK",
    );
    w.takes(&format!(
        "UPDATE note SET journal_on = NULL, mood = NULL WHERE id = {note}"
    ));
}

// ---------------------------------------------------------------------------------------------
// Phase 1.3 & Phase 3 schema rules
// ---------------------------------------------------------------------------------------------

#[test]
fn edge_anchor_and_origin_config_require_versioned_json_objects() {
    let w = World::new("rules_phase13_json_envelope");
    let note = w.entity(500, "note", "N");
    let person = w.entity(501, "person", "P");
    let bad_payloads = ["{}", "[]", "123", r#"{"v":0}"#, r#"{"v":"1"}"#];
    for bad in bad_payloads {
        w.refuses(&format!(
            "INSERT INTO edge (from_id, rel, to_id, anchor, created_at)
             VALUES ({note}, 'about', {person}, '{bad}', {AT})"
        ));
        w.refuses(&format!(
            "INSERT INTO origin (id, system, ref, label, config, created_at)
             VALUES ({}, 'contacts', 'r-bad', 'Bad', '{bad}', {AT})",
            id(1500)
        ));
    }
    w.takes(&format!(
        "INSERT INTO edge (from_id, rel, to_id, anchor, created_at)
         VALUES ({note}, 'about', {person}, '{{\"v\":1}}', {AT})"
    ));
    w.takes(&format!(
        "INSERT INTO origin (id, system, ref, label, config, created_at)
         VALUES ({}, 'contacts', 'r-good', 'Good', '{{\"v\":1}}', {AT})",
        id(1501)
    ));
}

#[test]
fn entity_kind_triggers_enforce_top_named_and_unnamed_rules_on_insert_and_update() {
    let w = World::new("rules_phase3_entity_kind");
    let cal_default = id_blob("calendar:default");

    // may_be_top = 0 (event): refused on insert without home and on update clearing parent_id.
    w.refuses_with(
        &format!(
            "INSERT INTO entity (id, kind, title, created_at, updated_at)
             VALUES ({}, 'event', 'Orphan', {AT}, {AT})",
            id(510)
        ),
        "this kind needs a home",
    );
    let ev = id(511);
    w.takes(&format!(
        "INSERT INTO entity (id, kind, title, parent_id, parent_kind, created_at, updated_at)
         VALUES ({ev}, 'event', 'Standup', {cal_default}, 'calendar', {AT}, {AT})"
    ));
    w.refuses_with(
        &format!("UPDATE entity SET parent_id = NULL, parent_kind = NULL WHERE id = {ev}"),
        "this kind needs a home",
    );

    // may_be_named = 0 (reading): refused on insert with name and on update adding a name.
    w.refuses_with(
        &format!(
            "INSERT INTO entity (id, kind, title, created_at, updated_at)
             VALUES ({}, 'reading', 'Weight', {AT}, {AT})",
            id(512)
        ),
        "this kind carries no name",
    );
    let reading = w.entity(513, "reading", "");
    w.refuses_with(
        &format!("UPDATE entity SET title = 'Weight' WHERE id = {reading}"),
        "this kind carries no name",
    );

    // may_be_unnamed = 0 (person): refused on insert with blank name and on update clearing name.
    w.refuses_with(
        &format!(
            "INSERT INTO entity (id, kind, title, created_at, updated_at)
             VALUES ({}, 'person', '  ', {AT}, {AT})",
            id(514)
        ),
        "this kind needs a name",
    );
    let person = w.entity(515, "person", "Ada");
    w.refuses_with(
        &format!("UPDATE entity SET title = '' WHERE id = {person}"),
        "this kind needs a name",
    );
}

#[test]
fn source_tombstone_and_live_stated_invariants_are_enforced() {
    let w = World::new("rules_phase3_source_tombstone");
    let person = w.entity(520, "person", "Ada");
    let orig = id(1520);
    w.takes(&format!(
        "INSERT INTO origin (id, system, ref, label, device_id, created_at)
         VALUES ({orig}, 'contacts', 'icloud', 'iCloud', 'phone-1', {AT})"
    ));
    // Tombstone (entity_id IS NULL) carrying stated, stated_title, or gone_at is refused.
    w.refuses(&format!(
        "INSERT INTO source (stated_shape, id, origin_id, system, external_id, device_id, stated, seen_at)
         VALUES (1, {}, {orig}, 'contacts', 't1', 'phone-1', '{{}}', {AT})",
        id(1521)
    ));
    w.refuses(&format!(
        "INSERT INTO source (id, origin_id, system, external_id, device_id, stated_title, seen_at)
         VALUES ({}, {orig}, 'contacts', 't2', 'phone-1', 'Ada', {AT})",
        id(1522)
    ));
    w.refuses(&format!(
        "INSERT INTO source (id, origin_id, system, external_id, device_id, gone_at, seen_at)
         VALUES ({}, {orig}, 'contacts', 't3', 'phone-1', {AT}, {AT})",
        id(1523)
    ));
    // Clean tombstone (entity_id, entity_kind, stated, stated_title, gone_at all NULL) is accepted.
    w.takes(&format!(
        "INSERT INTO source (id, origin_id, system, external_id, device_id, seen_at)
         VALUES ({}, {orig}, 'contacts', 't4', 'phone-1', {AT})",
        id(1524)
    ));
    // Live source (entity_id IS NOT NULL) with stated IS NULL is refused.
    w.refuses(&format!(
        "INSERT INTO source (stated_shape, id, origin_id, system, external_id, device_id, entity_id, entity_kind, stated, seen_at)
         VALUES (1, {}, {orig}, 'contacts', 'l1', 'phone-1', {person}, 'person', NULL, {AT})",
        id(1525)
    ));
    // Live source with stated JSON is accepted.
    w.takes(&format!(
        "INSERT INTO source (stated_shape, id, origin_id, system, external_id, device_id, entity_id, entity_kind, stated, seen_at)
         VALUES (1, {}, {orig}, 'contacts', 'l2', 'phone-1', {person}, 'person', '{{}}', {AT})",
        id(1526)
    ));
}

#[test]
fn container_cover_photo_requires_album_membership_and_clears_on_edge_delete() {
    let w = World::new("rules_phase3_album_cover");
    let hash = blob_hash(0x55);
    w.takes(&format!(
        "INSERT INTO blob (hash, size) VALUES ({hash}, 10)"
    ));
    let album = w.entity(530, "album", "Trips");
    let folder = w.entity(531, "folder", "Docs");
    let photo_in = w.entity(532, "photo", "");
    let photo_out = w.entity(533, "photo", "");
    w.takes(&format!(
        "INSERT INTO photo (id, blob, media_type, form, effective_at) VALUES ({photo_in}, {hash}, 'image/jpeg', 'photo', {AT});
         INSERT INTO photo (id, blob, media_type, form, effective_at) VALUES ({photo_out}, {hash}, 'image/jpeg', 'photo', {AT});"
    ));
    // Setting cover_photo_id on a non-album container is refused.
    w.refuses(&format!(
        "INSERT INTO grouping (id, kind, cover_photo_id) VALUES ({folder}, 'folder', {photo_in})"
    ));
    // Setting cover_photo_id on an album for a photo not in the album is refused on insert.
    w.refuses_with(
        &format!(
            "INSERT INTO grouping (id, kind, cover_photo_id) VALUES ({album}, 'album', {photo_out})"
        ),
        "album cover must be a photograph in that album",
    );
    // Link `photo_in` into `album` via `contains` edge, then set it as cover.
    w.takes(&format!(
        "INSERT INTO edge (from_id, rel, to_id, position, created_at) VALUES ({album}, 'contains', {photo_in}, 1.0, {AT})"
    ));
    w.takes(&format!(
        "INSERT INTO grouping (id, kind, cover_photo_id) VALUES ({album}, 'album', {photo_in})"
    ));
    // Updating cover_photo_id to a photo not in the album is refused.
    w.refuses_with(
        &format!("UPDATE grouping SET cover_photo_id = {photo_out} WHERE id = {album}"),
        "album cover must be a photograph in that album",
    );
    // Deleting the `contains` edge clears `cover_photo_id` automatically.
    w.takes(&format!(
        "DELETE FROM edge WHERE from_id = {album} AND rel = 'contains' AND to_id = {photo_in}"
    ));
    let album_bytes = id_bytes(530);
    let cover: Option<Vec<u8>> = w
        .scratch
        .vault
        .read(|c| {
            Ok(c.query_row(
                "SELECT cover_photo_id FROM grouping WHERE id = ?1",
                [&album_bytes[..]],
                |r| r.get(0),
            )?)
        })
        .expect("album cover");
    assert_eq!(
        cover, None,
        "removing the photo from the album clears its cover"
    );
}

#[test]
fn transfer_enforces_distinct_accounts_signs_uniqueness_and_immutability_of_linked_legs() {
    let w = World::new("rules_phase3_transfer");
    let checking = w.entity(540, "account", "Checking");
    let savings = w.entity(541, "account", "Savings");
    w.takes(&format!(
        "INSERT INTO account (id, type, currency) VALUES ({checking}, 'checking', 'USD');
         INSERT INTO account (id, type, currency) VALUES ({savings}, 'savings', 'USD');"
    ));
    let out_chk = w.entity(542, "txn", "Out");
    let in_sav = w.entity(543, "txn", "In");
    let in_chk = w.entity(544, "txn", "InChk");
    let out_sav = w.entity(545, "txn", "OutSav");
    w.takes(&format!(
        "INSERT INTO txn (id, account_id, posted_on, amount_minor) VALUES ({out_chk}, {checking}, '2026-03-01', -500);
         INSERT INTO txn (id, account_id, posted_on, amount_minor) VALUES ({in_sav}, {savings}, '2026-03-01', 500);
         INSERT INTO txn (id, account_id, posted_on, amount_minor) VALUES ({in_chk}, {checking}, '2026-03-01', 500);
         INSERT INTO txn (id, account_id, posted_on, amount_minor) VALUES ({out_sav}, {savings}, '2026-03-01', -500);"
    ));
    // Same-account transfer is refused.
    w.refuses_with(
        &format!("INSERT INTO transfer (outflow_id, inflow_id) VALUES ({out_chk}, {in_chk})"),
        "distinct accounts",
    );
    // Wrong signs (reversed legs, both negative, both positive) are refused.
    w.refuses_with(
        &format!("INSERT INTO transfer (outflow_id, inflow_id) VALUES ({in_sav}, {out_chk})"),
        "negative outflow and a positive inflow",
    );
    w.refuses_with(
        &format!("INSERT INTO transfer (outflow_id, inflow_id) VALUES ({out_chk}, {out_sav})"),
        "negative outflow and a positive inflow",
    );
    // Valid transfer across distinct accounts with outflow < 0 and inflow > 0 is accepted.
    w.takes(&format!(
        "INSERT INTO transfer (outflow_id, inflow_id) VALUES ({out_chk}, {in_sav})"
    ));
    // Reusing either leg is refused.
    let extra_in_sav = w.entity(546, "txn", "ExtraIn");
    let extra_out_chk = w.entity(547, "txn", "ExtraOut");
    w.takes(&format!(
        "INSERT INTO txn (id, account_id, posted_on, amount_minor) VALUES ({extra_in_sav}, {savings}, '2026-03-01', 200);
         INSERT INTO txn (id, account_id, posted_on, amount_minor) VALUES ({extra_out_chk}, {checking}, '2026-03-01', -200);"
    ));
    w.refuses_with(
        &format!("INSERT INTO transfer (outflow_id, inflow_id) VALUES ({out_chk}, {extra_in_sav})"),
        "UNIQUE",
    );
    w.refuses_with(
        &format!("INSERT INTO transfer (outflow_id, inflow_id) VALUES ({extra_out_chk}, {in_sav})"),
        "UNIQUE",
    );
    // Updating a linked txn's account_id or flipping its sign (or zeroing it) is refused.
    w.refuses_with(
        &format!("UPDATE txn SET account_id = {savings} WHERE id = {out_chk}"),
        "keeps its account and its direction",
    );
    w.refuses_with(
        &format!("UPDATE txn SET amount_minor = 500 WHERE id = {out_chk}"),
        "keeps its account and its direction",
    );
    w.refuses_with(
        &format!("UPDATE txn SET amount_minor = 0 WHERE id = {in_sav}"),
        "keeps its account and its direction",
    );
}

#[test]
fn measurement_requires_a_value_and_pairs_the_source_with_its_report() {
    let w = World::new("rules_phase3_measurement");
    let person = w.entity(550, "person", "Ada");
    w.takes(&format!("INSERT INTO person (id) VALUES ({person})"));
    let orig = id(1550);
    w.takes(&format!(
        "INSERT INTO origin (id, system, ref, label, device_id, created_at)
         VALUES ({orig}, 'health', 'Health', 'Health', 'phone-1', {AT})"
    ));
    w.refuses(&format!(
        "INSERT INTO measurement (person_id, day, metric) VALUES ({person}, '2026-03-01', 'steps')"
    ));
    // stated_value without origin_id, or origin_id without stated_value, is refused.
    w.refuses(&format!(
        "INSERT INTO measurement (person_id, day, metric, value, stated_value) VALUES ({person}, '2026-03-01', 'steps', 5000, 5000)"
    ));
    w.refuses(&format!(
        "INSERT INTO measurement (person_id, day, metric, value, origin_id) VALUES ({person}, '2026-03-01', 'steps', 5000, {orig})"
    ));
    // Negative values are refused.
    w.refuses(&format!(
        "INSERT INTO measurement (person_id, day, metric, value) VALUES ({person}, '2026-03-01', 'steps', -1)"
    ));
    w.refuses(&format!(
        "INSERT INTO measurement (person_id, day, metric, value, stated_value, origin_id) VALUES ({person}, '2026-03-01', 'steps', 1234, -1, {orig})"
    ));
    w.refuses(&format!(
        "INSERT INTO measurement (person_id, day, metric, stated_value, origin_id) VALUES ({person}, '2026-03-01', 'steps', 4000, {orig})"
    ));
    w.takes(&format!(
        "INSERT INTO measurement (person_id, day, metric, value, stated_value, origin_id) VALUES ({person}, '2026-03-01', 'steps', 4000, 4000, {orig});
         INSERT INTO measurement (person_id, day, metric, value, stated_value, origin_id) VALUES ({person}, '2026-03-02', 'steps', 7500, 4000, {orig});
         INSERT INTO measurement (person_id, day, metric, value, stated_value, origin_id) VALUES ({person}, '2026-03-03', 'steps', 4000, 4000, {orig});"
    ));
    for invalid in [
        "value = NULL",
        "value = -1",
        "stated_value = -1",
        "stated_value = NULL",
        "origin_id = NULL",
    ] {
        w.refuses(&format!(
            "UPDATE measurement SET {invalid} WHERE person_id = {person}"
        ));
    }
    let person_bytes = id_bytes(550);
    let values: Vec<(String, f64)> = w
        .scratch
        .vault
        .read(|c| {
            let mut s =
                c.prepare("SELECT day, value FROM measurement WHERE person_id = ?1 ORDER BY day")?;
            Ok(
                s.query_map([&person_bytes[..]], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<rusqlite::Result<_>>()?,
            )
        })
        .expect("measurement values");
    assert_eq!(
        values,
        vec![
            ("2026-03-01".to_owned(), 4000.0),
            ("2026-03-02".to_owned(), 7500.0),
            ("2026-03-03".to_owned(), 4000.0),
        ]
    );
}

#[test]
fn occurrence_requires_repeating_event_valid_interval_and_keeps_rule_on_event() {
    let w = World::new("rules_phase3_occurrence");
    let single = event_in_default_calendar(&w, 560, "One-off");
    let series = event_in_default_calendar(&w, 561, "Weekly");
    w.takes(&format!(
        "INSERT INTO event (id, starts, timing) VALUES ({single}, '2026-03-02T09:00', 'floating');
         INSERT INTO event (id, starts, timing, rule) VALUES ({series}, '2026-03-02T09:00', 'floating', 'FREQ=WEEKLY');"
    ));
    // Non-recurring event (rule IS NULL) cannot have occurrences.
    w.refuses_with(
        &format!("INSERT INTO occurrence (series_id, original_start) VALUES ({single}, '2026-03-02T09:00')"),
        "belongs to a repeating event",
    );
    // `ends` preceding effective start is refused.
    w.refuses_with(
        &format!(
            "INSERT INTO occurrence (series_id, original_start, starts, ends)
             VALUES ({series}, '2026-03-09T09:00', '2026-03-09T10:00', '2026-03-09T09:30')"
        ),
        "cannot precede its effective start",
    );
    // Valid occurrence is accepted.
    w.takes(&format!(
        "INSERT INTO occurrence (series_id, original_start, starts, ends)
         VALUES ({series}, '2026-03-09T09:00', '2026-03-09T10:00', '2026-03-09T11:00')"
    ));
    // Clearing `rule` on an event that has occurrences is refused.
    w.refuses_with(
        &format!("UPDATE event SET rule = NULL WHERE id = {series}"),
        "cannot drop its repeat rule",
    );
}

#[test]
fn locker_builtin_field_enforces_secret_kinds_and_allows_custom_fields() {
    let w = World::new("rules_phase3_locker_builtin");
    let item = w.entity(570, "locker_item", "Email");
    w.takes(&format!(
        "INSERT INTO locker_item (id, type) VALUES ({item}, 'login');
         INSERT INTO locker_key (key_id, created_at) VALUES ('k1', {AT});"
    ));
    // Built-in secret field (`login`, `password`) cannot be stored as plaintext `text`.
    w.refuses_with(
        &format!(
            "INSERT INTO locker_item_field (id, item_id, item_type, field_key, single, label, kind, value_text, created_at, updated_at)
             VALUES ({}, {item}, 'login', 'password', 1, 'Password', 'text', 'hunter2', {AT}, {AT})",
            id(1570)
        ),
        "a built-in Locker field must match",
    );
    // Unknown `(item_type, field_key)` pair is refused.
    w.refuses_with(
        &format!(
            "INSERT INTO locker_item_field (id, item_id, item_type, field_key, single, label, kind, value_text, created_at, updated_at)
             VALUES ({}, {item}, 'login', 'not_a_builtin_key', 1, 'Bogus', 'text', 'x', {AT}, {AT})",
            id(1571)
        ),
        "a built-in Locker field must match",
    );
    // Valid built-in sealed field (`login`, `password`, `sealed`, `single = 1`) is accepted.
    w.takes(&format!(
        "INSERT INTO locker_item_field (id, item_id, item_type, field_key, single, label, kind, value_sealed, key_id, value_set_at, created_at, updated_at)
         VALUES ({}, {item}, 'login', 'password', 1, 'Password', 'sealed', 'lk1:secret', 'k1', {AT}, {AT}, {AT})",
        id(1572)
    ));
    // Custom field (`field_key IS NULL`, `single = 0`) is accepted.
    w.takes(&format!(
        "INSERT INTO locker_item_field (id, item_id, item_type, field_key, single, label, kind, value_text, created_at, updated_at)
         VALUES ({}, {item}, 'login', NULL, 0, 'Recovery hint', 'text', 'first pet', {AT}, {AT})",
        id(1573)
    ));
}
