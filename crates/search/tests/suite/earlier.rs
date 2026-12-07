//! WHAT AN ITEM SAID BEFORE, THROUGH THE DOOR (#1185): the result is the live item, once; the
//! hit says "in an earlier version" only when nothing matches now. Counts and values only.

use crate::common;

use centraid_search::sqlite::SqliteDoor;
use centraid_search::{Answer, EachRequest, Principal, Search, SearchRequest, Target};
use std::sync::Arc;

use centraid_vault::clock::{FixedClock, SeededIds};
use centraid_vault::commands::Registry;
use centraid_vault::model::Kind;
use centraid_vault::{Command, CommandStatus, Principal as VaultPrincipal, Vault};
use serde_json::json;

struct World {
    _dir: tempfile::TempDir,
    vault: Vault,
    registry: Registry,
    clock: Arc<FixedClock>,
}

impl World {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("a directory");
        let clock = Arc::new(FixedClock::frozen());
        let vault = Vault::create_with(
            dir.path().join("vault.db"),
            Box::new(Arc::clone(&clock)),
            Box::new(SeededIds::new("earlier")),
        )
        .expect("a vault");
        vault.found("Search", "Ada").expect("founded");
        Self {
            _dir: dir,
            vault,
            registry: Registry::with_system_commands().expect("a registry"),
            clock,
        }
    }

    fn run(&self, name: &str, input: serde_json::Value) {
        self.clock.advance_ms(1_000);
        let outcome = self
            .vault
            .execute(
                &self.registry,
                &VaultPrincipal::owner("phone"),
                &Command::new(name, common::mapped(&input)),
            )
            .unwrap_or_else(|error| panic!("`{name}`: {error}"));
        assert_eq!(
            outcome.status,
            CommandStatus::Executed,
            "{name}: {:?}",
            outcome.reason
        );
    }

    fn note(&self, id: &str, title: &str, body: &str) {
        let id = common::reg_uuid("note", id);
        self.run(
            "note.create",
            json!({"id": id, "title": title, "body": body}),
        );
    }

    fn edit(&self, id: &str, body: &str) {
        self.run("note.edit", json!({"id": id, "body": body}));
    }

    fn ask(&self, kinds: &[&str], query: &str) -> Vec<Target> {
        let request = SearchRequest::across(kinds.iter().map(|k| (*k).to_owned()), query, 50);
        self.vault
            .read(|connection| {
                let door = SqliteDoor::open(connection, self.vault.words()).expect("opens");
                match door.query(&Principal::Owner, &request).expect("answers") {
                    Answer::Data { page, .. } => Ok(page.rows),
                    Answer::Denied(_) => panic!("denied"),
                }
            })
            .expect("reads")
    }

    fn each(&self, kinds: &[&str], query: &str) -> Vec<Target> {
        let request = EachRequest::new(kinds.iter().map(|k| (*k).to_owned()), query, 8);
        self.vault
            .read(|connection| {
                let door = SqliteDoor::open(connection, self.vault.words()).expect("opens");
                Ok(door
                    .query_each(&Principal::Owner, &request)
                    .expect("answers"))
            })
            .expect("reads")
    }
}

/// `(id, in_earlier_version)` of each hit.
fn flags(found: &[Target]) -> Vec<(&str, bool)> {
    found
        .iter()
        .map(|t| (common::strip(&t.id), t.in_earlier_version))
        .collect()
}

#[test]
fn an_edited_note_is_one_row_flagged_only_when_nothing_matches_now() {
    let world = World::new();
    world.note("n", "Plan", "alpha shared");
    world.edit("n", "beta shared");
    assert_eq!(flags(&world.ask(&["note"], "alpha")), [("n", true)]);
    assert_eq!(flags(&world.ask(&["note"], "beta")), [("n", false)]);
    assert_eq!(
        flags(&world.ask(&["note"], "shared")),
        [("n", false)],
        "a word in both is the live item, once, not flagged"
    );
    // The same through the per-kind statement Home reads.
    assert_eq!(flags(&world.each(&["note"], "alpha")), [("n", true)]);
    assert_eq!(flags(&world.each(&["note"], "shared")), [("n", false)]);
    // A prefix of an earlier word finds it too.
    assert_eq!(flags(&world.ask(&["note"], "alp")), [("n", true)]);
}

#[test]
fn an_item_with_many_matching_versions_is_one_row() {
    let world = World::new();
    world.note("n", "Plan", "heron one");
    for body in ["heron two", "heron three", "heron four", "finally gone"] {
        world.edit("n", body);
    }
    assert_eq!(flags(&world.ask(&["note"], "heron")), [("n", true)]);
    assert_eq!(flags(&world.each(&["note"], "heron")), [("n", true)]);
}

#[test]
fn all_earlier_words_belong_to_one_kept_revision() {
    let world = World::new();
    world.note("n", "Orchard", "familiar bluebird");
    world.edit("n", "familiar redwing");
    world.run("entity.retitle", json!({"id": "n", "title": "Amber"}));
    world.run("entity.retitle", json!({"id": "n", "title": "Modern"}));
    assert_eq!(flags(&world.ask(&["note"], "amber redwing")), [("n", true)]);
    world.edit("n", "present words");

    let check = || {
        for query in ["familiar redwing", "amber fami redw", "orchard bluebird"] {
            let found = world.ask(&["note"], query);
            assert_eq!(flags(&found), [("n", true)], "{query}");
            assert_eq!(
                flags(&world.each(&["note"], query)),
                [("n", true)],
                "{query}"
            );
            assert!(world.ask(&["task"], query).is_empty());
        }
        for query in ["bluebird redwing", "amber bluebird", "amber present"] {
            assert!(world.ask(&["note"], query).is_empty(), "{query}");
            assert!(world.each(&["note"], query).is_empty(), "{query}");
        }
        let found = world.ask(&["note"], "familiar redwing");
        assert!(found[0].snippet.contains("familiar redwing"), "{found:?}");
    };
    check();
    world.vault.rebuild_index().expect("index rebuilt");
    check();
    world.run("entity.trash", json!({"id": "n"}));
    assert!(world.ask(&["note"], "familiar redwing").is_empty());
    world.run("entity.restore", json!({"id": "n"}));
    check();
    world.run("entity.trash", json!({"id": "n"}));
    world.run("entity.purge", json!({"id": "n"}));
    assert!(world.each(&["note"], "familiar redwing").is_empty());
}

#[test]
fn a_live_match_comes_before_an_earlier_one_and_each_item_is_once() {
    let world = World::new();
    world.note("old", "Old", "otter");
    world.edit("old", "something else");
    world.note("live", "Live", "otter today");
    world.note("both", "Both", "otter");
    world.edit("both", "otter again");
    let found = world.ask(&["note"], "otter");
    assert_eq!(
        flags(&found),
        [("both", false), ("live", false), ("old", true)],
        "{found:?}"
    );
}

#[test]
fn a_window_continues_across_the_live_and_earlier_stages() {
    let world = World::new();
    world.note("a", "Live one", "pelican");
    world.note("b", "Gone one", "pelican");
    world.edit("b", "nothing");
    world.note("c", "Gone two", "pelican");
    world.edit("c", "nothing");
    let mut asked = SearchRequest::across(["note".to_owned()], "pelican", 1);
    let mut seen = Vec::new();
    loop {
        let Answer::Data { page, .. } = world
            .vault
            .read(|connection| {
                let door = SqliteDoor::open(connection, world.vault.words()).expect("opens");
                Ok(door.query(&Principal::Owner, &asked).expect("answers"))
            })
            .expect("reads")
        else {
            panic!("data")
        };
        seen.extend(
            page.rows
                .iter()
                .map(|t| (common::strip(&t.id).to_owned(), t.in_earlier_version)),
        );
        match page.next {
            Some(next) => asked.page.after = Some(next),
            None => break,
        }
    }
    assert_eq!(
        seen,
        [
            ("a".to_owned(), false),
            ("c".to_owned(), true),
            ("b".to_owned(), true)
        ]
    );
}

#[test]
fn a_trashed_note_is_found_by_neither_word_and_a_restored_one_by_both() {
    let world = World::new();
    world.note("n", "Plan", "alpha");
    world.edit("n", "beta");
    world.run("entity.trash", json!({"id": "n"}));
    assert!(world.ask(&["note"], "alpha").is_empty());
    assert!(world.ask(&["note"], "beta").is_empty());
    world.run("entity.restore", json!({"id": "n"}));
    assert_eq!(flags(&world.ask(&["note"], "alpha")), [("n", true)]);
    assert_eq!(flags(&world.ask(&["note"], "beta")), [("n", false)]);
}

#[test]
fn a_task_a_person_and_a_renamed_title_are_found_the_same_way() {
    let world = World::new();
    let t = common::reg_uuid("task", "t");
    let p = common::reg_uuid("person", "p");
    world
        .vault
        .commit(|tx| {
            tx.insert_entity(
                &t,
                Kind::Task,
                "Call the plumber",
                "2026-03-01T09:00:00.000Z",
            )?;
            let t_b = centraid_vault::id::parse_id_bytes(&t)?;
            tx.connection().execute(
                "INSERT INTO task (id, description) VALUES (?1, 'copper')",
                [t_b.as_slice()],
            )?;
            tx.insert_entity(&p, Kind::Person, "Ada Lovelace", "2026-03-01T09:00:00.000Z")?;
            let p_b = centraid_vault::id::parse_id_bytes(&p)?;
            tx.connection().execute(
                "INSERT INTO person (id, nickname) VALUES (?1, 'Countess')",
                [p_b.as_slice()],
            )?;
            Ok(())
        })
        .expect("seeds");
    world.run("task.edit", json!({"id": "t", "description": "plastic"}));
    world.run("person.edit", json!({"id": "p", "nickname": "Enchantress"}));
    world.run(
        "entity.retitle",
        json!({"id": "t", "title": "Call the roofer"}),
    );
    assert_eq!(flags(&world.ask(&["task"], "copper")), [("t", true)]);
    assert_eq!(flags(&world.ask(&["task"], "plumber")), [("t", true)]);
    assert_eq!(flags(&world.ask(&["task"], "roofer")), [("t", false)]);
    assert_eq!(flags(&world.ask(&["person"], "countess")), [("p", true)]);
    assert_eq!(
        flags(&world.ask(&["person"], "enchantress")),
        [("p", false)]
    );
}

#[test]
fn a_snippet_of_an_earlier_hit_is_the_words_it_said() {
    let world = World::new();
    world.note("n", "Plan", "the quick falcon dives");
    world.edit("n", "nothing of the sort");
    let found = world.ask(&["note"], "falcon");
    assert_eq!(found.len(), 1);
    assert!(
        found[0].snippet.contains("falcon") && !found[0].snippet_highlights.is_empty(),
        "the snippet marks the earlier words: {:?}",
        found[0].snippet
    );
}

#[test]
fn a_locker_items_earlier_plain_text_is_found_as_an_earlier_version() {
    let world = World::new();
    let lk = common::reg_uuid("locker_item", "lk");
    world.run(
        "locker.add_item",
        json!({"item_id": lk, "type": "login", "title": "Bank",
               "fields": [{"field_key": "username", "value": "quokkaold"}]}),
    );
    world.run(
        "locker.set_field",
        json!({"item_id": lk, "field_key": "username", "value": "quokkanew"}),
    );
    assert_eq!(
        flags(&world.ask(&["locker_item"], "quokkaold")),
        [("lk", true)]
    );
    assert_eq!(
        flags(&world.ask(&["locker_item"], "quokkanew")),
        [("lk", false)]
    );
}

#[test]
fn the_earlier_stage_is_bounded_by_the_cap_and_not_by_the_matching_items() {
    // Many items that match now AND before: the earlier leg must not turn them into rows, and
    // an item found only before is still answered.
    let world = World::new();
    for index in 0..40 {
        let id = format!("n{index:02}");
        world.note(&id, "Common", "kestrel");
        world.edit(&id, "kestrel again");
    }
    world.note("lost", "Lost", "kestrel");
    world.edit("lost", "something else");
    let found = world.ask(&["note"], "kestrel");
    assert_eq!(found.len(), 41);
    assert_eq!(found.iter().filter(|t| t.in_earlier_version).count(), 1);
    assert_eq!(found.last().map(|t| common::strip(&t.id)), Some("lost"));
}
