//! THE FTS DOOR over the vault's one index, against a vault the product founds.
//!
//! Every entity here is written the way a command writes it (`CommitTx::
//! insert_entity` and a kind row, then the guard re-indexes at commit) and
//! changed through the shared verbs, so what is proved is the door over the
//! index the writer keeps, not over a fixture of the door's own.

use crate::common;

use centraid_search::sqlite::SqliteDoor;
use centraid_search::{Answer, EachRequest, Principal, Search, SearchError, SearchRequest, Target};
use centraid_vault::commands::Registry;
use centraid_vault::model::Kind;
use centraid_vault::{Command, CommandStatus, Principal as VaultPrincipal, Vault};

struct World {
    _dir: tempfile::TempDir,
    vault: Vault,
    registry: Registry,
}

impl World {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("a directory");
        let vault = Vault::create(dir.path().join("vault.db")).expect("a vault");
        vault.found("Search", "Ada").expect("founded");
        Self {
            _dir: dir,
            vault,
            registry: Registry::with_system_commands().expect("a registry"),
        }
    }

    fn note(&self, id: &str, title: &str, body: &str) {
        let now = self.vault.clock().now_text();
        self.vault
            .commit(|tx| {
                let id = common::reg("note", id);
                let id_b = centraid_vault::id::parse_id_bytes(&id)?;
                tx.insert_entity(&id, Kind::Note, title, &now)?;
                tx.connection().execute(
                    "INSERT INTO note (id, body) VALUES (?1, ?2)",
                    rusqlite::params![id_b.as_slice(), body],
                )?;
                Ok(())
            })
            .expect("the note lands");
    }

    /// Many notes in one commit, oldest first: `count` notes titled `title`
    /// with `body`, ids `{prefix}{index}`.
    fn notes(&self, prefix: &str, count: usize, title: &str, body: &str) {
        let now = self.vault.clock().now_text();
        self.vault
            .commit(|tx| {
                for index in 0..count {
                    let id = common::reg("note", &format!("{prefix}{index:04}"));
                    let id_b = centraid_vault::id::parse_id_bytes(&id)?;
                    tx.insert_entity(&id, Kind::Note, title, &now)?;
                    tx.connection().execute(
                        "INSERT INTO note (id, body) VALUES (?1, ?2)",
                        rusqlite::params![id_b.as_slice(), body],
                    )?;
                }
                Ok(())
            })
            .expect("the notes land");
    }

    fn person(&self, id: &str, name: &str, nickname: Option<&str>) {
        let now = self.vault.clock().now_text();
        self.vault
            .commit(|tx| {
                let id = common::reg("person", id);
                let id_b = centraid_vault::id::parse_id_bytes(&id)?;
                tx.insert_entity(&id, Kind::Person, name, &now)?;
                tx.connection().execute(
                    "INSERT INTO person (id, nickname) VALUES (?1, ?2)",
                    rusqlite::params![id_b.as_slice(), nickname],
                )?;
                Ok(())
            })
            .expect("the person lands");
    }

    fn run(&self, name: &str, input: serde_json::Value) -> serde_json::Value {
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
        outcome.output
    }

    fn ask(&self, kinds: &[&str], query: &str) -> Vec<(String, String)> {
        self.answer(&request(kinds, query, 50))
            .targets()
            .expect("data")
            .iter()
            .map(|target| (target.entity.clone(), common::strip(&target.id).to_owned()))
            .collect()
    }

    /// Every row of a search, window after window.
    fn walk(&self, mut asked: SearchRequest) -> Vec<(String, String)> {
        let mut rows = Vec::new();
        loop {
            let Answer::Data { page, .. } = self.answer(&asked) else {
                panic!("data");
            };
            rows.extend(
                page.rows
                    .iter()
                    .map(|t| (t.entity.clone(), common::strip(&t.id).to_owned())),
            );
            match page.next {
                Some(next) => asked.page.after = Some(next),
                None => return rows,
            }
        }
    }

    fn answer(&self, request: &SearchRequest) -> Answer {
        self.vault
            .read(|connection| {
                Ok(SqliteDoor::open(connection, self.vault.words())
                    .and_then(|door| door.query(&Principal::Owner, request))
                    .expect("the door answers"))
            })
            .expect("reads")
    }
}

fn request(kinds: &[&str], query: &str, limit: usize) -> SearchRequest {
    SearchRequest::across(kinds.iter().map(|kind| (*kind).to_owned()), query, limit)
}

fn ids(found: &[(String, String)]) -> Vec<&str> {
    found.iter().map(|(_, id)| id.as_str()).collect()
}

#[test]
fn title_fragment_work_tracks_matches_as_unrelated_notes_accumulate() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    let world = World::new();
    world.note("trip", "SummerItinerary", "Packing");
    let measure = || {
        let path = world._dir.path().join("vault.db");
        let mut connection = rusqlite::Connection::open_with_flags(
            &path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .expect("reader");
        let index = centraid_vault::index::index_file_for(&path);
        connection
            .execute("ATTACH ?1 AS ix", [index.to_str().expect("path")])
            .expect("attach index");
        let steps = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&steps);
        connection
            .progress_handler(
                1,
                Some(move || {
                    count.fetch_add(1, Ordering::Relaxed);
                    false
                }),
            )
            .expect("count instructions");
        let answer = SqliteDoor::open(&connection, world.vault.words())
            .and_then(|door| {
                door.query(
                    &Principal::Owner,
                    &request(&["note", "notebook"], "itinerary", 10),
                )
            })
            .expect("fragment search");
        assert_eq!(answer.targets().expect("results").len(), 1);
        steps.load(Ordering::Relaxed)
    };
    let before = measure();
    world.notes("unrelated", 200, "Recipes", "Bread");
    let after = measure();
    assert!(
        after < 2 * before,
        "one match took {before} steps before and {after} after"
    );
}

#[test]
fn a_title_and_a_body_are_both_found_and_a_title_outranks_a_body() {
    let world = World::new();
    world.note("body", "Packing", "the cabin is cold in winter");
    world.note("title", "Cabin", "keys under the mat");
    let found = world.ask(&["note"], "cabin");
    assert_eq!(ids(&found), ["title", "body"], "title weighs twice a body");
}

#[test]
fn a_kind_filter_narrows_and_none_means_every_searchable_kind() {
    let world = World::new();
    world.note("n1", "Cabin plans", "");
    world.person("p1", "Cabin Crew", None);
    assert_eq!(ids(&world.ask(&["note"], "cabin")), ["n1"]);
    assert_eq!(ids(&world.ask(&["person"], "cabin")), ["p1"]);
    let both = world.ask(&[], "cabin");
    assert_eq!(both.len(), 2);
    assert!(both.iter().any(|(kind, _)| kind == "note"));
    assert!(both.iter().any(|(kind, _)| kind == "person"));
}

#[test]
fn a_trashed_entity_is_not_found_and_comes_back_with_its_restore() {
    let world = World::new();
    world.note("n1", "Lighthouse", "a tall light");
    assert_eq!(ids(&world.ask(&["note"], "lighthouse")), ["n1"]);
    world.run("entity.trash", serde_json::json!({"id": "n1"}));
    assert!(world.ask(&["note"], "lighthouse").is_empty());
    world.run("entity.restore", serde_json::json!({"id": "n1"}));
    assert_eq!(ids(&world.ask(&["note"], "lighthouse")), ["n1"]);
    world.run("entity.trash", serde_json::json!({"id": "n1"}));
    world.run("entity.purge", serde_json::json!({"id": "n1"}));
    assert!(world.ask(&["note"], "lighthouse").is_empty());
}

#[test]
fn a_person_is_found_by_the_notes_written_about_them_and_loses_them_with_the_edge() {
    let world = World::new();
    world.person("mum", "Mum", None);
    world.note("n1", "Birthday", "she loves ranunculus flowers");
    assert!(world.ask(&["person"], "ranunculus").is_empty());
    world.run(
        "edge.add",
        serde_json::json!({"from": "n1", "rel": "about", "to": "mum"}),
    );
    assert_eq!(ids(&world.ask(&["person"], "ranunculus")), ["mum"]);
    // The note's own words move the person's text with them.
    world
        .vault
        .commit(|tx| {
            let note_b = centraid_vault::id::parse_id_bytes("note:n1")?;
            tx.connection().execute(
                "UPDATE note SET body = 'she loves tulips' WHERE id = ?1",
                [note_b.as_slice()],
            )?;
            tx.touch("note:n1", "2026-01-02T00:00:00.000Z")?;
            Ok(())
        })
        .expect("the note changes");
    assert!(world.ask(&["person"], "ranunculus").is_empty());
    assert_eq!(ids(&world.ask(&["person"], "tulips")), ["mum"]);
    // A trashed note is not "live": the person forgets it.
    world.run("entity.trash", serde_json::json!({"id": "n1"}));
    assert!(world.ask(&["person"], "tulips").is_empty());
    world.run("entity.restore", serde_json::json!({"id": "n1"}));
    assert_eq!(ids(&world.ask(&["person"], "tulips")), ["mum"]);
    world.run(
        "edge.remove",
        serde_json::json!({"from": "n1", "rel": "about", "to": "mum"}),
    );
    assert!(world.ask(&["person"], "tulips").is_empty());
}

#[test]
fn a_person_is_found_by_a_nickname_and_by_a_contact_point() {
    let world = World::new();
    world.person("p1", "Margaret", Some("Peggy"));
    world
        .vault
        .commit(|tx| {
            let cp_b = centraid_vault::id::parse_id_bytes("c1")?;
            let person_b = centraid_vault::id::parse_id_bytes("person:p1")?;
            tx.connection().execute(
                "INSERT INTO contact_point (id, person_id, kind, value, normalized, position)
                 VALUES (?1, ?2, 'email', 'peggy@orchard.example', 'peggy@orchard.example', 1)",
                rusqlite::params![cp_b.as_slice(), person_b.as_slice()],
            )?;
            tx.touch("person:p1", "2026-01-02T00:00:00.000Z")?;
            Ok(())
        })
        .expect("the contact point lands");
    assert_eq!(ids(&world.ask(&["person"], "peggy")), ["p1"]);
    assert_eq!(ids(&world.ask(&["person"], "orchard")), ["p1"]);
}

#[test]
fn a_window_continues_by_keyset_without_repeating_or_dropping_a_row() {
    let world = World::new();
    for index in 0..5 {
        world.note(&format!("n{index}"), "Garden", "");
    }
    let mut seen = Vec::new();
    let mut after = None;
    loop {
        let mut asked = request(&["note"], "garden", 2);
        asked.page.after = after.take();
        let Answer::Data { page, window } = world.answer(&asked) else {
            panic!("data");
        };
        assert_eq!(window, 2);
        seen.extend(
            page.rows
                .iter()
                .map(|target| common::strip(&target.id).to_owned()),
        );
        match page.next {
            Some(next) => after = Some(next),
            None => break,
        }
    }
    seen.sort();
    assert_eq!(seen, ["n0", "n1", "n2", "n3", "n4"]);
}

#[test]
fn the_door_reports_the_window_it_applied() {
    let world = World::new();
    world.note("n1", "Garden", "");
    let Answer::Data { window, .. } = world.answer(&request(&["note"], "garden", 5_000)) else {
        panic!("data");
    };
    assert_eq!(window, centraid_search::MAX_MATCH_ROWS);
}

#[test]
fn excluded_ids_and_unlabelled_entities_are_predicates_not_a_post_filter() {
    let world = World::new();
    world.note("keep", "Garden", "");
    world.note("skip", "Garden", "");
    let found = world
        .answer(&request(&["note"], "garden", 1).excluding(vec![common::map("skip")]))
        .targets()
        .expect("data")
        .iter()
        .map(|target| common::strip(&target.id).to_owned())
        .collect::<Vec<_>>();
    assert_eq!(found, ["keep"], "the excluded id is a predicate");
}

#[test]
fn a_snippet_marks_the_words_that_matched() {
    let world = World::new();
    world.note("n1", "Plans", "we drive to the cabin by the lake on friday");
    let Answer::Data { page, .. } = world.answer(&request(&["note"], "cabin", 5)) else {
        panic!("data");
    };
    assert_eq!(
        page.rows[0].snippet,
        "we drive to the cabin by the lake on friday"
    );
    assert_eq!(
        page.rows[0].snippet_highlights,
        [centraid_search::Highlight {
            start: 16,
            length: 5
        }]
    );
    // A hit on the title alone has no body words to mark.
    let Answer::Data { page, .. } = world.answer(&request(&["note"], "plans", 5)) else {
        panic!("data");
    };
    assert_eq!(page.rows[0].snippet, "");
}

#[test]
fn every_kind_nobody_searches_is_refused_by_name() {
    let world = World::new();
    for kind in ["locker.item", "flag", "reading", "category"] {
        let refused = world
            .vault
            .read(|connection| {
                Ok(SqliteDoor::open(connection, world.vault.words())
                    .and_then(|door| door.query(&Principal::Owner, &request(&[kind], "x", 5))))
            })
            .expect("reads");
        assert!(
            matches!(refused, Err(SearchError::NotSearchable { .. })),
            "{kind}: {refused:?}"
        );
    }
    // And a vault with no Locker item has none in the index.
    let rows: i64 = world
        .vault
        .read(|connection| {
            Ok(connection.query_row(
                "SELECT COUNT(*) FROM search_entry WHERE kind='locker_item'",
                [],
                |row| row.get(0),
            )?)
        })
        .expect("counts");
    assert_eq!(rows, 0, "a founded vault has no Locker entries");
}

#[test]
fn a_query_with_no_searchable_word_is_a_typed_refusal() {
    let world = World::new();
    let refused = world
        .vault
        .read(|connection| {
            Ok(SqliteDoor::open(connection, world.vault.words())
                .and_then(|door| door.query(&Principal::Owner, &request(&["note"], "?! ..", 5))))
        })
        .expect("reads");
    assert!(matches!(
        refused,
        Err(SearchError::NoSearchableWords { .. })
    ));
}

#[test]
fn a_typo_is_corrected_to_a_word_the_vault_holds_and_a_held_word_is_left_alone() {
    let world = World::new();
    world.note("n1", "Budget", "the spring budget");
    let correct = |query: &str| {
        world
            .vault
            .read(|connection| {
                Ok(SqliteDoor::open(connection, world.vault.words())
                    .and_then(|door| door.correct(&Principal::Owner, &["note"], query))
                    .expect("corrects"))
            })
            .expect("reads")
    };
    assert_eq!(correct("budegt").as_deref(), Some("budget"));
    assert_eq!(correct("budget"), None, "a held word is kept as typed");
    assert_eq!(
        correct("zzzzzz"),
        None,
        "a word near nothing is not invented"
    );
    // Locker has no vocabulary to ask.
    let refused = world
        .vault
        .read(|connection| {
            Ok(SqliteDoor::open(connection, world.vault.words())
                .and_then(|door| door.correct(&Principal::Owner, &["locker.item"], "budegt")))
        })
        .expect("reads");
    assert!(matches!(refused, Err(SearchError::NotSearchable { .. })));
}

#[test]
fn a_file_without_the_index_does_not_open() {
    let connection = rusqlite::Connection::open_in_memory().expect("a connection");
    assert!(matches!(
        SqliteDoor::open(&connection, &centraid_vault::words::Words::default()),
        Err(SearchError::IndexUnusable { .. })
    ));
}

// -- the two tiers --------------------------------------------------------------

#[test]
fn a_title_match_is_answered_before_a_body_match_whatever_the_score_and_the_age() {
    let world = World::new();
    // The title match is the OLDEST row and the body match repeats the word, which
    // is what a bm25 score alone would put first.
    world.note("title", "Orchard", "");
    world.note(
        "body",
        "Planting",
        "orchard orchard orchard orchard orchard orchard",
    );
    assert_eq!(ids(&world.ask(&["note"], "orchard")), ["title", "body"]);
    // A title match and a body match of ANOTHER word are not both title matches.
    world.note("split", "Orchard", "keys");
    let found = world.ask(&["note"], "orchard keys");
    assert_eq!(
        ids(&found),
        ["split"],
        "all the words are in the title or not at all"
    );
}

#[test]
fn the_tail_pages_newest_first_in_slabs_of_five_hundred_after_the_title_matches() {
    let world = World::new();
    world.note("old-title", "Garden", "");
    world.notes(
        "n",
        centraid_search::TAIL_ROWS + 20,
        "Plain",
        "garden garden",
    );
    let found = world.walk(request(&["note"], "garden", 200));
    // The title match first, then every body match: the first slab is the newest
    // 500, and the 20 oldest follow it on a later page.
    assert_eq!(found.len(), 1 + centraid_search::TAIL_ROWS + 20);
    assert_eq!(found[0].1, "old-title");
    let position = |id: &str| found.iter().position(|(_, held)| held == id).expect(id);
    assert!(position("n0019") > position("n0020"));
    assert!(position("n0000") > centraid_search::TAIL_ROWS);
    // The first page alone reads only the first slab.
    let first = world.answer(&request(&["note"], "garden", 200));
    assert!(
        first
            .targets()
            .expect("data")
            .iter()
            .all(|t| t.id != "n0000")
    );
}

#[test]
fn a_one_kind_search_is_not_starved_by_newer_matches_of_other_kinds() {
    let world = World::new();
    // The only person that matches only in a body is OLDER than more than the cap
    // of newer notes that match too.
    world.person("p1", "Margaret", Some("Orchardkeeper"));
    world.notes(
        "n",
        centraid_search::TAIL_ROWS + 20,
        "Plain",
        "orchardkeeper",
    );
    assert_eq!(ids(&world.ask(&["person"], "orchardkeeper")), ["p1"]);
    // The kind, trash and excluded-id filters sit inside the cap, so excluding
    // the newest notes lets older ones fill it.
    let excluded: Vec<String> = (centraid_search::TAIL_ROWS..centraid_search::TAIL_ROWS + 20)
        .map(|index| common::map(&format!("n{index:04}")))
        .collect();
    let found = world.walk(request(&["note"], "orchardkeeper", 200).excluding(excluded));
    assert_eq!(found.len(), centraid_search::TAIL_ROWS);
}

#[test]
fn a_window_continues_across_the_tiers_without_repeating_or_dropping_a_row() {
    let world = World::new();
    for index in 0..3 {
        world.note(&format!("t{index}"), "Garden", "");
    }
    for index in 0..4 {
        world.note(&format!("b{index}"), "Plain", "garden");
    }
    let mut seen = Vec::new();
    let mut after = None;
    let mut pages = 0;
    loop {
        let mut asked = request(&["note"], "garden", 2);
        asked.page.after = after.take();
        let Answer::Data { page, .. } = world.answer(&asked) else {
            panic!("data");
        };
        pages += 1;
        seen.extend(
            page.rows
                .iter()
                .map(|target| common::strip(&target.id).to_owned()),
        );
        match page.next {
            Some(next) => {
                assert!(next.sort_key.contains(':'), "a tier and a rank: {next:?}");
                after = Some(next);
            }
            None => break,
        }
    }
    assert_eq!(pages, 4);
    assert_eq!(seen.len(), 7);
    // Tier 0 first (the three titles), then the bodies.
    assert!(seen[..3].iter().all(|id| id.starts_with('t')), "{seen:?}");
    assert!(seen[3..].iter().all(|id| id.starts_with('b')), "{seen:?}");
    let mut unique = seen.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), 7);
}

#[test]
fn a_cursor_that_is_not_a_valid_tier_and_finite_rank_is_refused() {
    let world = World::new();
    world.note("n1", "Garden", "");
    for sort_key in ["-1:-2.5", "2:-2.5", "1000000:-2.5", "1:NaN", "1:inf"] {
        let mut asked = request(&["note"], "garden", 2);
        asked.page.after = Some(centraid_search::PageCursor {
            sort_key: sort_key.to_owned(),
            pk: "n1".to_owned(),
        });
        let refused = world
            .vault
            .read(|connection| {
                Ok(SqliteDoor::open(connection, world.vault.words())
                    .and_then(|door| door.query(&Principal::Owner, &asked)))
            })
            .expect("reads");
        assert!(
            matches!(refused, Err(SearchError::Sqlite(_))),
            "{sort_key}: {refused:?}"
        );
    }
}

#[test]
fn one_letter_finds_the_titles_and_names_that_start_with_it_in_order() {
    let world = World::new();
    world.note("zebra", "Zebra", "apple");
    world.note("ark", "Ark plans", "");
    world.note("apple", "Apple", "a b c");
    world.note("aa", "Äpfel", "");
    world.person("bea", "Bea Lima", None);
    world.person("lia", "Lia Moreno", Some("Ann"));
    assert_eq!(ids(&world.ask(&["note"], "a")), ["aa", "apple", "ark"]);
    assert_eq!(ids(&world.ask(&["note"], " A ")), ["aa", "apple", "ark"]);
    assert_eq!(ids(&world.ask(&["person", "list"], "b")), ["bea"]);
    let paged = world.walk(request(&["note", "task"], "a", 1));
    assert_eq!(ids(&paged), ["aa", "apple", "ark"]);
    let found = world.answer(&request(&["person"], "b", 5));
    let found = &found.targets().expect("data")[0];
    assert_eq!(
        (
            found.title_highlights.len(),
            found.title_highlights[0].start,
            found.title_highlights[0].length
        ),
        (1, 0, 1)
    );
    let grouped = world
        .each(&each(&["event", "note"], "a", 2).excluding(vec![common::map("apple")]))
        .expect("answers");
    assert_eq!(
        grouped
            .iter()
            .map(|t| common::strip(&t.id))
            .collect::<Vec<_>>(),
        ["aa", "ark"]
    );
    world.run("entity.trash", serde_json::json!({"id": "ark"}));
    assert_eq!(ids(&world.ask(&["note"], "a")), ["aa", "apple"]);
    for query in ["a b", "?", "x y z"] {
        let refused = world
            .vault
            .read(|connection| {
                Ok(SqliteDoor::open(connection, world.vault.words())
                    .and_then(|door| door.query(&Principal::Owner, &request(&["note"], query, 5))))
            })
            .expect("reads");
        assert!(
            matches!(refused, Err(SearchError::NoSearchableWords { .. })),
            "{query:?}: {refused:?}"
        );
    }
}

#[test]
fn one_letter_is_answered_by_the_title_index_and_never_scans() {
    let world = World::new();
    world.note("n1", "Apple", "");
    let plan = world
        .vault
        .read(|connection| {
            let mut statement = connection
                .prepare(&format!(
                    "EXPLAIN QUERY PLAN {}",
                    centraid_search::sqlite::STARTS_WITH
                ))
                .expect("the statement");
            let parameters = rusqlite::params!["note", "a", -1, "b", 5, 0];
            Ok(statement
                .query_map(parameters, |row| row.get::<_, String>(3))
                .expect("explain")
                .collect::<rusqlite::Result<Vec<_>>>()
                .expect("plan rows"))
        })
        .expect("reads");
    assert!(
        plan[0].starts_with("SEARCH e USING INDEX search_entry_title (kind=? AND"),
        "{plan:?}"
    );
    assert!(
        plan.iter()
            .all(|step| !step.contains("SCAN") && !step.contains("TEMP B-TREE")),
        "{plan:?}"
    );
}

// -- several kinds, one statement ------------------------------------------------

impl World {
    fn each(&self, request: &EachRequest) -> Result<Vec<Target>, SearchError> {
        self.vault
            .read(|connection| {
                Ok(SqliteDoor::open(connection, self.vault.words())
                    .and_then(|door| door.query_each(&Principal::Owner, request)))
            })
            .expect("reads")
    }
}

fn each(kinds: &[&str], query: &str, per_kind: usize) -> EachRequest {
    EachRequest::new(kinds.iter().map(|kind| (*kind).to_owned()), query, per_kind)
}

#[test]
fn tag_prefix_pages_are_disjoint_across_labels_kinds_and_omitted_rows() {
    let world = World::new();
    for id in ["path", "bag", "train", "map", "travel"] {
        world.note(id, "Travel", "Train");
    }
    world.person("guide", "Trip", None);
    world.run(
        "tag.add",
        serde_json::json!({"label":"Tráíl","ids":["bag","path","guide"]}),
    );
    world.run(
        "tag.add",
        serde_json::json!({"label":"Travel","ids":["map","bag","train","guide"]}),
    );
    let mut found = world.walk(request(&["note"], "#Tr", 1));
    found.sort();
    assert_eq!(ids(&found), ["bag", "map", "path", "train"]);
    let mut found = world.walk(request(&["note"], "#t", 2).excluding(vec![common::map("bag")]));
    found.sort();
    assert_eq!(ids(&found), ["map", "path", "train"]);
    let hits = world
        .each(&each(&["person", "note"], "#tr", 1).excluding(vec![common::map("path")]))
        .expect("each kind");
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].id, common::map("guide"));
    assert_eq!(hits[1].id, common::map("bag"));
    assert!(
        hits.iter()
            .all(|hit| hit.snippet == "Tráíl" && hit.matched_in == centraid_search::MatchedIn::Tag)
    );
    assert!(world.ask(&["note"], "#travl").is_empty());
    assert_eq!(world.ask(&["note"], "Travel").len(), 5);
}

#[test]
fn one_statement_answers_a_few_rows_of_each_kind_in_the_order_the_kinds_were_named() {
    let world = World::new();
    for index in 0..4 {
        world.note(&format!("n{index}"), "Garden", "");
    }
    world.note("body", "Plain", "garden");
    world.person("p1", "Garden Gus", None);
    world.person("p2", "Margaret", Some("Gardener"));
    let found = world
        .each(&each(&["person", "note"], "garden", 2))
        .expect("answers");
    let kinds: Vec<&str> = found.iter().map(|t| t.entity.as_str()).collect();
    assert_eq!(kinds, ["person", "person", "note", "note"], "{found:?}");
    // Best first inside a kind: a title match before a body match.
    assert_eq!(common::strip(&found[0].id), "p1");
    assert_eq!(common::strip(&found[1].id), "p2");
    // Fewer than the cap is all there is.
    let one = world
        .each(&each(&["person"], "garden", 8))
        .expect("answers");
    assert_eq!(one.len(), 2);
    // A kind with no match is no rows, and the other kinds still answer.
    let none = world
        .each(&each(&["event", "person"], "garden", 8))
        .expect("answers");
    assert_eq!(none.len(), 2);
}

#[test]
fn the_per_kind_door_honours_the_filters_the_window_door_does() {
    let world = World::new();
    world.note("keep", "Garden", "");
    world.note("skip", "Garden", "");
    world.note("gone", "Garden", "");
    world.run("entity.trash", serde_json::json!({"id": "gone"}));
    let found = world
        .each(&each(&["note"], "garden", 8).excluding(vec![common::map("skip")]))
        .expect("answers");
    assert_eq!(
        found
            .iter()
            .map(|t| common::strip(&t.id))
            .collect::<Vec<_>>(),
        ["keep"]
    );
    assert!(matches!(
        world.each(&each(&["locker.item"], "garden", 8)),
        Err(SearchError::NotSearchable { .. })
    ));
    assert!(matches!(
        world.each(&each(&["note"], "g h", 8)),
        Err(SearchError::NoSearchableWords { .. })
    ));
}

/// A door that only knows `query` still answers `query_each`, by asking once
/// per kind: a test double or a recorder that forgot to forward is slow, not wrong.
#[test]
fn the_default_asks_once_per_kind_and_agrees_with_the_one_statement() {
    struct OnlyQuery<'a>(SqliteDoor<'a>);
    impl Search for OnlyQuery<'_> {
        fn query(
            &self,
            principal: &Principal,
            request: &SearchRequest,
        ) -> Result<Answer, SearchError> {
            self.0.query(principal, request)
        }
    }
    let world = World::new();
    world.note("n1", "Garden", "");
    world.person("p1", "Garden Gus", None);
    let request = each(&["person", "note"], "garden", 4);
    let direct = world.each(&request).expect("answers");
    let by_default = world
        .vault
        .read(|connection| {
            let door = OnlyQuery(SqliteDoor::open(connection, world.vault.words()).expect("opens"));
            Ok(door.query_each(&Principal::Owner, &request))
        })
        .expect("reads")
        .expect("answers");
    assert_eq!(direct, by_default);
}

// -- correction over the word list -------------------------------------------------

impl World {
    fn correct(&self, query: &str) -> Option<String> {
        self.vault
            .read(|connection| {
                Ok(SqliteDoor::open(connection, self.vault.words())
                    .and_then(|door| door.correct(&Principal::Owner, &[], query))
                    .expect("corrects"))
            })
            .expect("reads")
    }
}

#[test]
fn a_slip_anywhere_in_a_word_is_corrected_to_a_whole_word_the_vault_holds() {
    let world = World::new();
    world.note("n1", "Plans", "the spring budget and a sunscreen list");
    assert_eq!(world.correct("budegt").as_deref(), Some("budget")); // a swap
    assert_eq!(world.correct("bidget").as_deref(), Some("budget")); // mid-word
    assert_eq!(world.correct("budgt").as_deref(), Some("budget")); // a letter fewer
    assert_eq!(world.correct("budeg").as_deref(), Some("budget")); // typed so far
    assert_eq!(
        world.correct("sunscren budegt").as_deref(),
        Some("sunscreen budget")
    );
    // The corrected words find the note, which the typed ones did not.
    assert!(world.ask(&["note"], "bidget").is_empty());
    assert_eq!(ids(&world.ask(&["note"], "budget")), ["n1"]);
}

#[test]
fn a_word_the_list_holds_or_starts_is_kept_as_typed() {
    let world = World::new();
    world.note("n1", "Plans", "the spring budget");
    assert_eq!(world.correct("budget"), None);
    assert_eq!(world.correct("budg"), None, "a prefix is a hit as typed");
    assert_eq!(world.correct("BUDGET"), None);
    assert_eq!(world.correct("abc"), None, "under four letters");
    assert_eq!(world.correct("2026"), None, "no digit is a typo");
    assert_eq!(
        world.correct("zzzzzz"),
        None,
        "a word near nothing is not invented"
    );
}

#[test]
fn a_first_letter_slip_is_corrected_only_when_no_word_keeps_the_first_letter() {
    let world = World::new();
    world.note("n1", "Plans", "the spring budget");
    // Nothing near `gudget` starts with g: the one that changes the first letter.
    assert_eq!(world.correct("gudget").as_deref(), Some("budget"));
    // With a word that keeps it, that word is the correction and `budget` is not.
    world.note("n2", "More", "a gudgex arrives");
    assert_eq!(world.correct("gudget").as_deref(), Some("gudgex"));
}

#[test]
fn a_fragment_inside_a_longer_word_is_found_from_four_letters_and_not_from_three() {
    let world = World::new();
    world.note("n1", "Beach", "pack the sunscreen");
    // `cree` starts no word and is a letters-only fragment of four.
    assert_eq!(world.correct("cree").as_deref(), Some("sunscreen"));
    assert_eq!(world.correct("screen").as_deref(), Some("sunscreen"));
    // Three letters is below the typo floor, in-word or not.
    assert_eq!(world.correct("cre"), None);
    // A word one edit away beats a longer word that contains the fragment.
    world.note("n2", "Cinema", "the big screen");
    assert_eq!(world.correct("creen").as_deref(), Some("screen"));
}

#[test]
fn the_word_the_most_documents_hold_wins_then_the_shorter_then_the_first() {
    let world = World::new();
    world.note("a1", "One", "budget");
    world.note("a2", "Two", "budgit");
    world.note("a3", "Three", "budgit");
    world.note("a4", "Four", "budgit budgit budgit");
    assert_eq!(
        world.correct("budgat").as_deref(),
        Some("budgit"),
        "3 documents beat 1"
    );
    // Equal documents: the shorter word.
    let tie = World::new();
    tie.note("b1", "One", "budgets");
    tie.note("b2", "Two", "budget");
    assert_eq!(tie.correct("budgat").as_deref(), Some("budget"));
    // Equal and equally long: the one that sorts first.
    let sorted = World::new();
    sorted.note("c1", "One", "budgit");
    sorted.note("c2", "Two", "budget");
    assert_eq!(sorted.correct("budgat").as_deref(), Some("budget"));
}

#[test]
fn a_word_no_document_holds_any_more_is_not_a_correction() {
    let world = World::new();
    world.note("n1", "Plans", "the spring budget");
    world.run("entity.trash", serde_json::json!({"id": "n1"}));
    // The word list keeps `budget` after its only document left the index.
    assert_eq!(world.correct("budegt"), None);
}

// -- the filled pass ---------------------------------------------------------------

impl World {
    fn correct_thin(&self, query: &str) -> Option<String> {
        self.vault
            .read(|connection| {
                Ok(SqliteDoor::open(connection, self.vault.words())
                    .and_then(|door| door.correct_thin(&Principal::Owner, &[], query))
                    .expect("corrects"))
            })
            .expect("reads")
    }
}

#[test]
fn a_rare_whole_word_is_corrected_on_a_filled_pass_when_a_neighbour_holds_more() {
    let world = World::new();
    world.note("own", "Odd", "the budegt is late");
    world.notes("n", 5, "Plan", "the budget is fine");
    assert_eq!(
        world.correct("budegt"),
        None,
        "the empty pass keeps a held word"
    );
    assert_eq!(world.correct_thin("budegt").as_deref(), Some("budget"));
    // The word that most documents hold is never the one corrected.
    assert_eq!(world.correct_thin("budget"), None);
    // Still being typed: held only as the start of `budget`.
    assert_eq!(world.correct_thin("budg"), None);
}

#[test]
fn a_filled_pass_needs_fewer_than_three_documents_and_a_neighbour_with_more() {
    let world = World::new();
    world.notes("a", 3, "One", "budegt");
    world.notes("b", 5, "Two", "budget");
    assert_eq!(
        world.correct_thin("budegt"),
        None,
        "three documents is not rare"
    );
    let even = World::new();
    even.note("c1", "One", "budegt");
    even.note("c2", "Two", "budget");
    assert_eq!(
        even.correct_thin("budegt"),
        None,
        "one is not more than one"
    );
    // A word the vault does not hold is corrected as on any pass.
    assert_eq!(even.correct_thin("bidget").as_deref(), Some("budget"));
}

#[test]
fn a_one_character_word_beside_longer_words_is_a_whole_word() {
    let world = World::new();
    world.note("whole", "Plan", "a big tree");
    world.note("prefix", "Plan", "apple tree");
    assert_eq!(ids(&world.ask(&["note"], "a tree")), ["whole"]);
    assert_eq!(ids(&world.ask(&["note"], "tree a")), ["whole"]);
    let mut both = ids(&world.ask(&["note"], "tree"))
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    both.sort();
    assert_eq!(both, ["prefix", "whole"]);
}

// -- Locker ------------------------------------------------------------------------

impl World {
    fn locker_item(&self, id: &str, title: &str, username: &str) {
        let id = common::reg_uuid("locker_item", id);
        self.run(
            "locker.add_item",
            serde_json::json!({"id": id, "type": "login", "title": title, "fields": [{"field_key": "username", "value": username}]}),
        );
    }
}

#[test]
fn a_locker_item_is_found_by_its_plain_text_whether_or_not_its_kind_is_named() {
    let world = World::new();
    world.locker_item("lk", "Vaultbank", "quokkaname");
    world.note("n1", "Vaultbank plans", "a note that says vaultbank");
    assert_eq!(ids(&world.ask(&["locker_item"], "vaultbank")), ["lk"]);
    assert_eq!(ids(&world.ask(&["locker_item"], "quokkaname")), ["lk"]);
    assert_eq!(ids(&world.ask(&["note"], "vaultbank")), ["n1"]);
    assert!(world.ask(&["note"], "quokkaname").is_empty());
    // One list for everyone: no kind named finds the item too.
    let found = world.ask(&[], "vaultbank");
    let mut both = ids(&found);
    both.sort();
    assert_eq!(both, ["lk", "n1"]);
    // Home's per-kind statement answers for both kinds.
    let each = world
        .each(&each(&["note", "locker_item"], "vaultbank", 8))
        .expect("answers");
    assert_eq!(each.len(), 2);
}

#[test]
fn a_locker_word_corrects_only_inside_its_scope_and_leaves_with_its_item() {
    let world = World::new();
    world.locker_item("lk", "Bank", "quokkaname");
    world.note("n1", "Plans", "the spring budget");
    assert_eq!(
        world
            .vault
            .read(|connection| {
                Ok(SqliteDoor::open(connection, world.vault.words())
                    .and_then(|door| door.correct(&Principal::Owner, &["note"], "quokkanme"))
                    .expect("corrects"))
            })
            .expect("reads")
            .as_deref(),
        None
    );
    assert_eq!(
        world
            .vault
            .read(
                |connection| Ok(SqliteDoor::open(connection, world.vault.words())
                    .and_then(|door| door.correct(&Principal::Owner, &["locker_item"], "quokkanme"))
                    .expect("corrects"))
            )
            .expect("reads")
            .as_deref(),
        Some("quokkaname")
    );
    world.run("entity.trash", serde_json::json!({"id": "lk"}));
    world.run("entity.purge", serde_json::json!({"id": "lk"}));
    assert_eq!(
        world
            .vault
            .read(|connection| {
                Ok(SqliteDoor::open(connection, world.vault.words())
                    .and_then(|door| door.correct(&Principal::Owner, &["note"], "quokkanme"))
                    .expect("corrects"))
            })
            .expect("reads"),
        None
    );
}

impl World {
    /// A photograph with no title, taken at `taken_at` (the way the phone's
    /// importer writes one: a title only when the member gave it one).
    fn photo(&self, id: &str, title: &str, taken_at: &str) {
        let now = self.vault.clock().now_text();
        let id = common::reg("photo", id);
        let id = id.as_str();
        let hash = centraid_vault::blob::content_digest(id.as_bytes());
        let hash_bytes = centraid_vault::blob::decode_hash(&hash).expect("32-byte hash");
        let taken_ms = centraid_vault::clock::parse_iso_ms(taken_at).expect("iso");
        self.vault
            .commit(|tx| {
                let id_b = centraid_vault::id::parse_id_bytes(id)?;
                tx.connection().execute(
                    "INSERT INTO blob (hash, size) VALUES (?1, 1)",
                    [hash_bytes.as_slice()],
                )?;
                tx.insert_entity(id, Kind::Photo, title, &now)?;
                tx.connection().execute(
                    "INSERT INTO photo (id, blob, media_type, form, taken_at, effective_at)
                     VALUES (?1, ?2, 'image/jpeg', 'photo', ?3, ?3)",
                    rusqlite::params![id_b.as_slice(), hash_bytes.as_slice(), taken_ms],
                )?;
                Ok(())
            })
            .expect("the photo lands");
    }

    fn titles(&self, kinds: &[&str], query: &str) -> Vec<String> {
        self.answer(&request(kinds, query, 50))
            .targets()
            .expect("data")
            .iter()
            .map(|target| target.title.clone())
            .collect()
    }
}

#[test]
fn an_untitled_photo_is_found_by_its_date_and_answered_under_a_date_label() {
    let world = World::new();
    world.photo("p1", "", "2026-03-12T10:30:00.000Z");
    world.photo("p2", "Sunset", "2025-07-01T09:00:00.000Z");
    assert_eq!(ids(&world.ask(&["photo"], "march 2026")), ["p1"]);
    assert_eq!(world.titles(&["photo"], "march"), ["Photo · 12 Mar 2026"]);
    // A titled photo keeps its own title and is not answered under a date.
    assert_eq!(world.titles(&["photo"], "sunset"), ["Sunset"]);
    // The per-kind door answers the same label.
    let each = world
        .vault
        .read(|connection| {
            Ok(SqliteDoor::open(connection, world.vault.words())
                .and_then(|door| door.query_each(&Principal::Owner, &each(&["photo"], "march", 5)))
                .expect("answers"))
        })
        .expect("reads");
    assert_eq!(each[0].title, "Photo · 12 Mar 2026");
}

#[test]
fn a_match_older_than_the_newest_five_hundred_is_reached_by_paging() {
    let world = World::new();
    world.notes(
        "n",
        centraid_search::TAIL_ROWS + 20,
        "Plain",
        "garden garden",
    );
    let found = world.walk(request(&["note"], "garden", 200));
    assert_eq!(found.len(), centraid_search::TAIL_ROWS + 20, "every match");
    let mut unique = ids(&found);
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), found.len(), "no row repeats");
    assert!(found.iter().any(|(_, id)| id == "n0000"));
}

#[test]
fn a_trashed_label_stops_finding_its_members_and_a_restored_one_finds_them_again() {
    let world = World::new();
    world.photo("ph", "Sunset", "2026-03-12T10:30:00.000Z");
    let now = world.vault.clock().now_text();
    world
        .vault
        .commit(|tx| {
            let album = common::reg("album", "al");
            let album_b = centraid_vault::id::parse_id_bytes(&album)?;
            tx.insert_entity(&album, Kind::Album, "Zebrafish", &now)?;
            tx.connection().execute(
                "INSERT INTO grouping (id, kind) VALUES (?1, 'album')",
                [album_b.as_slice()],
            )?;
            Ok(())
        })
        .expect("the album lands");
    world.run(
        "edge.add",
        serde_json::json!({"from": "al", "rel": "contains", "to": "ph"}),
    );
    assert_eq!(ids(&world.ask(&["photo"], "zebrafish")), ["ph"]);
    world.run("entity.trash", serde_json::json!({"id": "al"}));
    assert!(world.ask(&["photo"], "zebrafish").is_empty());
    world.run("entity.restore", serde_json::json!({"id": "al"}));
    assert_eq!(ids(&world.ask(&["photo"], "zebrafish")), ["ph"]);
}

#[test]
fn a_phone_number_is_found_without_its_punctuation() {
    let world = World::new();
    world.person("p1", "Margaret", None);
    world
        .vault
        .commit(|tx| {
            let cp_b = centraid_vault::id::parse_id_bytes("c1")?;
            let person_b = centraid_vault::id::parse_id_bytes("person:p1")?;
            tx.connection().execute(
                "INSERT INTO contact_point (id, person_id, kind, value, normalized, position)
                 VALUES (?1, ?2, 'phone', '+1 (555) 123-4567', '+15551234567', 1)",
                rusqlite::params![cp_b.as_slice(), person_b.as_slice()],
            )?;
            tx.touch("person:p1", "2026-01-02T00:00:00.000Z")?;
            Ok(())
        })
        .expect("the contact point lands");
    for query in [
        "5551234",
        "555 1234",
        "555-1234",
        "15551234567",
        "(555) 123",
    ] {
        assert_eq!(ids(&world.ask(&["person"], query)), ["p1"], "{query}");
    }
    assert!(world.ask(&["person"], "5559999").is_empty());
}

#[test]
fn an_unnamed_transaction_is_searchable_by_its_memo() {
    let world = World::new();
    let account = world.run(
        "account.add",
        serde_json::json!({"title": "Everyday", "type": "checking", "currency": "USD"}),
    )["id"]
        .as_str()
        .expect("account id")
        .to_owned();
    let txn = world.run(
        "transaction.add",
        serde_json::json!({
            "account_id": account, "posted_on": "2026-03-10", "amount": "1.25", "flow": "out",
            "memo": "rare receipt phrase"
        }),
    )["id"]
        .as_str()
        .expect("transaction id")
        .to_owned();
    let response = world.answer(&request(&["transaction"], "rare receipt phrase", 10));
    let found = response.targets().expect("search result");
    assert!(found.iter().any(|target| target.id == txn), "{found:?}");
}

#[test]
fn missing_attached_index_is_a_sqlite_error_not_an_empty_or_unusable_index() {
    let world = World::new();
    let connection = rusqlite::Connection::open(world.vault.path()).expect("main vault connection");
    assert!(matches!(
        SqliteDoor::open(&connection, world.vault.words()),
        Err(SearchError::Sqlite(_))
    ));
}

#[test]
fn money_facets_and_card_facts_include_amounts_dates_names_and_stated_text() {
    let world = World::new();
    let account = world.run(
        "account.add",
        serde_json::json!({"title":"HDFCBank","type":"checking","currency":"INR"}),
    )["id"]
        .as_str()
        .expect("id")
        .to_owned();
    let txn=world.run("transaction.add",serde_json::json!({"account_id":account,"posted_on":"2024-03-12","amount": "1212.00", "flow": "out","memo":"lunch"}))["id"].as_str().expect("id").to_owned();
    let origin = world.vault.ids().next();
    let source = world.vault.ids().next();
    world.vault.commit(|tx|{
        let origin=centraid_vault::id::parse_id_bytes(&origin)?;
        let account=centraid_vault::id::parse_id_bytes(&account)?;
        tx.connection().execute("INSERT INTO origin(id,system,ref,label,fills,fills_kind,created_at) VALUES(?1,'statement','bank','Bank',?2,'account',1)",rusqlite::params![origin,account])?;
        tx.connection().execute("INSERT INTO source(id,origin_id,system,external_id,entity_id,entity_kind,stated,stated_title,seen_at,stated_shape) VALUES(?1,?2,'statement','line',?3,'transaction','{}','SWIGGY*BLR 8841',1,1)",rusqlite::params![centraid_vault::id::parse_id_bytes(&source)?,origin,centraid_vault::id::parse_id_bytes(&txn)?])?;
        Ok(())
    }).expect("bank text");
    for query in [
        "₹1,212",
        "1212.00",
        "march 2024",
        "hdfc bank",
        "hdfcbank",
        "swiggy",
        "8841",
    ] {
        let answer = world.answer(&request(&["transaction"], query, 10));
        let target = answer
            .targets()
            .expect("data")
            .iter()
            .find(|t| t.id == txn)
            .unwrap_or_else(|| panic!("{query}: {answer:?}"));
        assert!(!target.title.is_empty());
        let summary: serde_json::Value = serde_json::from_str(&target.summary).expect("facts");
        assert_eq!(summary["amount_minor"], -121200);
        assert_eq!(summary["account"], "HDFCBank");
        assert_eq!(summary["stated_title"], "SWIGGY*BLR 8841");
    }
    world
        .vault
        .commit(|tx| {
            tx.connection().execute(
                "UPDATE source SET stated_title='Zomato delivery' WHERE id=?1",
                [centraid_vault::id::parse_id_bytes(&source)?],
            )?;
            Ok(())
        })
        .expect("change bank text only");
    assert!(world.ask(&["transaction"], "swiggy").is_empty());
    assert!(
        world
            .answer(&request(&["transaction"], "zomato", 10))
            .targets()
            .expect("data")
            .iter()
            .any(|t| t.id == txn)
    );
    world.run(
        "transaction.edit",
        serde_json::json!({"id":txn,"amount": "333.00", "flow": "out","posted_on":"2026-07-22"}),
    );
    let old = world.answer(&request(&["transaction"], "1212 march 2024", 10));
    let old = old.targets().expect("earlier amount");
    assert_eq!(old.len(), 1);
    assert_eq!(old[0].id, txn);
    assert!(old[0].in_earlier_version);
    world.vault.rebuild_index().expect("rebuild");
    assert_eq!(
        world
            .answer(&request(&["transaction"], "1212 march 2024", 10))
            .targets()
            .expect("after rebuild")
            .len(),
        1
    );
}

#[test]
fn a_titled_photo_matches_people_and_dates_and_refreshes_after_a_person_rename() {
    let world = World::new();
    world.photo("p", "Yellow tram", "2024-03-12T10:30:00.000Z");
    world.person("priya", "Priya Shah", None);
    world
        .vault
        .commit(|tx| {
            let photo = centraid_vault::id::parse_id_bytes(&common::map("p"))?;
            let person = centraid_vault::id::parse_id_bytes(&common::map("priya"))?;
            tx.connection().execute(
                "INSERT INTO edge(from_id,rel,to_id,created_at) VALUES(?1,'depicts',?2,1)",
                rusqlite::params![photo, person],
            )?;
            tx.mark_for_index(&common::map("p"));
            Ok(())
        })
        .expect("depicts");
    let answer = world.answer(&request(&["photo"], "priya march 2024", 10));
    let target = &answer.targets().expect("data")[0];
    let summary: serde_json::Value = serde_json::from_str(&target.summary).expect("facts");
    assert_eq!(summary["people"], "Priya Shah");
    world.run(
        "entity.retitle",
        serde_json::json!({"id":common::map("priya"),"title":"Meera Shah"}),
    );
    assert!(world.ask(&["photo"], "priya").is_empty());
    assert_eq!(ids(&world.ask(&["photo"], "meera march")), ["p"]);
}
