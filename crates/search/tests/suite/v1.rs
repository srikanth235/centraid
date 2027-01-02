use centraid_search::runner::{Batch, Job, Runner, Status};
use centraid_search::{
    Answer, EachRequest, MatchedIn, Principal, Search, SearchRequest, SqliteDoor, Target,
};
use centraid_vault::{Vault, model::Kind};
use rusqlite::{Connection, params};
use std::collections::HashSet;
use std::sync::{Arc, atomic::AtomicU64};

struct Fixture {
    _dir: tempfile::TempDir,
    vault: Vault,
}
impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("directory");
        let vault = Vault::create(dir.path().join("vault.db")).expect("vault");
        vault.found("Search", "Owner").expect("founded");
        Self { _dir: dir, vault }
    }
    fn note(&self, title: &str, body: &str) -> String {
        let id = self.vault.ids().next();
        let bytes = centraid_vault::id::parse_id_bytes(&id).expect("id");
        self.vault
            .commit(|tx| {
                tx.insert_entity(&id, Kind::Note, title, &self.vault.clock().now_text())?;
                tx.connection().execute(
                    "INSERT INTO note(id,body) VALUES(?1,?2)",
                    params![bytes, body],
                )?;
                Ok(())
            })
            .expect("note");
        id
    }
    fn person(&self, title: &str) -> String {
        let id = self.vault.ids().next();
        let bytes = centraid_vault::id::parse_id_bytes(&id).expect("id");
        self.vault
            .commit(|tx| {
                tx.insert_entity(&id, Kind::Person, title, &self.vault.clock().now_text())?;
                tx.connection()
                    .execute("INSERT INTO person(id) VALUES(?1)", [bytes])?;
                Ok(())
            })
            .expect("person");
        id
    }
    fn search(&self, request: &SearchRequest) -> Vec<Target> {
        self.vault
            .read(|c| {
                Ok(SqliteDoor::open(c, self.vault.words())
                    .expect("door")
                    .query(&Principal::Owner, request)
                    .expect("search")
                    .targets()
                    .expect("data")
                    .to_vec())
            })
            .expect("read")
    }
    fn home(&self, query: &str) -> Batch {
        self.vault
            .read(|c| {
                Ok(centraid_search::runner::load(
                    &SqliteDoor::open(c, self.vault.words()).expect("door"),
                    &Job {
                        channel: 0,
                        run: 1,
                        refresh: false,
                        request: SearchRequest::across(Vec::<String>::new(), query, 4),
                        home: true,
                    },
                    false,
                )
                .expect("Home batch"))
            })
            .expect("read")
    }
    fn edit(&self, id: &str, body: &str) {
        let bytes = centraid_vault::id::parse_id_bytes(id).expect("id");
        self.vault
            .commit(|tx| {
                tx.connection()
                    .execute("UPDATE note SET body=?2 WHERE id=?1", params![bytes, body])?;
                Ok(())
            })
            .expect("edit");
    }
}

#[test]
fn latin_accents_cjk_thai_and_camel_case_use_the_same_projection() {
    let f = Fixture::new();
    for (title, body, query) in [
        ("Café", "Coffee", "cafe"),
        ("Tokyo", "我们在东京开会", "东京"),
        ("Japan", "明日は京都へ行きます", "京都"),
        ("Korea", "서울에서회의", "서울"),
        ("Thai", "ประชุมที่กรุงเทพ", "กรุงเทพ"),
        ("Bank", "HDFCBank ₹1,212", "hdfc bank 1212"),
        ("Slides", "PowerPoint", "powerpoint"),
    ] {
        let id = f.note(title, body);
        assert!(
            f.search(&SearchRequest::new("note", query, 10))
                .iter()
                .any(|t| t.id == id),
            "{query}"
        );
    }
    let row = f.search(&SearchRequest::new("note", "东", 10));
    assert_eq!(row.len(), 1);
    assert!(!row[0].snippet_highlights.is_empty());
}

#[test]
fn a_mood_survives_rebuild_and_notes_search_excludes_journals() {
    let f = Fixture::new();
    let id = f.note("Diary", "mountains");
    let bytes = centraid_vault::id::parse_id_bytes(&id).expect("id");
    f.vault
        .commit(|tx| {
            tx.connection().execute(
                "UPDATE note SET journal_on='2024-03-12',mood='hopeful' WHERE id=?1",
                [bytes],
            )?;
            Ok(())
        })
        .expect("journal");
    assert_eq!(
        f.search(&SearchRequest::new("note", "hopeful", 10)).len(),
        1
    );
    assert!(
        f.search(&SearchRequest::across(
            ["note".into(), "notebook".into()],
            "hopeful",
            10
        ))
        .is_empty()
    );
    f.vault.rebuild_index().expect("rebuild");
    assert_eq!(
        f.search(&SearchRequest::new("note", "hopeful", 10)).len(),
        1
    );
}

#[test]
fn mention_names_are_folded_anywhere_in_the_title_and_never_include_locker() {
    let f = Fixture::new();
    let id = f.person("Lídia Costa");
    for query in ["L", "li", "Costa"] {
        assert!(
            f.search(&SearchRequest::mentions(query, 8))
                .iter()
                .any(|t| t.id == id)
        );
    }
    Connection::open(f.vault.path())
        .expect("queue writer")
        .execute(
            "INSERT INTO search_owed(n) SELECT n FROM entity WHERE id=?1",
            [centraid_vault::id::parse_id_bytes(&id).expect("person id")],
        )
        .expect("queue a changed projection");
    for query in ["", "Costa"] {
        assert!(
            !f.search(&SearchRequest::mentions(query, 8))
                .iter()
                .any(|t| t.id == id)
        );
    }
    f.vault.reindex_owed().expect("refresh the projection");
    assert!(
        f.search(&SearchRequest::mentions("Costa", 8))
            .iter()
            .any(|t| t.id == id)
    );
    let recent = f.search(&SearchRequest::mentions("", 8));
    assert!(recent.len() <= 8);
    assert!(
        recent
            .iter()
            .all(|t| t.entity != "locker_item" && t.entity != "metric")
    );
}

#[test]
fn every_page_of_three_prose_slabs_is_reachable_once() {
    let f = Fixture::new();
    f.vault
        .commit(|tx| {
            for i in 0..925 {
                let id = f.vault.ids().next();
                let bytes = centraid_vault::id::parse_id_bytes(&id)?;
                tx.insert_entity(
                    &id,
                    Kind::Note,
                    &format!("Archive {i}"),
                    &f.vault.clock().now_text(),
                )?;
                tx.connection()
                    .execute("INSERT INTO note(id,body) VALUES(?1,'pelican')", [bytes])?;
            }
            Ok(())
        })
        .expect("corpus");
    while f.vault.index_owed().expect("owed") {
        f.vault.reindex_owed().expect("drain");
    }
    let mut request = SearchRequest::new("note", "pelican", 10);
    let mut ids = HashSet::new();
    let mut pages = 0;
    loop {
        let answer = f
            .vault
            .read(|c| {
                Ok(SqliteDoor::open(c, f.vault.words())
                    .expect("door")
                    .query(&Principal::Owner, &request)
                    .expect("page"))
            })
            .expect("read");
        let Answer::Data { page, .. } = answer else {
            panic!("data")
        };
        pages += 1;
        for row in page.rows {
            assert!(ids.insert(row.id), "repeated result");
        }
        request.page.after = page.next;
        if request.page.after.is_none() {
            break;
        }
        assert!(pages < 110, "paging must advance");
    }
    assert_eq!(ids.len(), 925);
}

#[test]
fn historical_short_fields_combine_with_new_body_words_without_repeating_long_bodies() {
    let f = Fixture::new();
    let id = f.note("Orchard", &format!("{} bluebird", "familiar ".repeat(400)));
    f.edit(&id, &format!("{} redwing", "familiar ".repeat(400)));
    f.edit(&id, "present words");
    let found = f.search(&SearchRequest::new("note", "orchard redwing", 10));
    assert_eq!(found.len(), 1);
    assert!(found[0].in_earlier_version);
    f.vault
        .read(|c| {
            let copies: i64 = c.query_row(
                "SELECT count(*) FROM search_history_word WHERE term='familiar'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(copies, 1);
            Ok(())
        })
        .expect("history words");
}

#[test]
fn home_scopes_app_nouns_with_literal_fallback_and_groups_older_apps() {
    let f = Fixture::new();
    let literal = f.note("Notes from Lisbon", "journey");
    let person = f.person("Lisbon friend");
    for incomplete in ["a", "..."] {
        assert!(f.home(incomplete).page.rows.is_empty());
    }
    let scoped = f.home("notes lisbon");
    assert_eq!(scoped.scope, "notes");
    assert!(scoped.page.rows.iter().any(|t| t.id == literal));
    let fallback_id = f.note("Photos notes from Lisbon", "journey");
    let fallback = f.home("photos notes from lisbon");
    assert!(fallback.scope.is_empty());
    assert!(fallback.page.rows.iter().any(|t| t.id == fallback_id));
    let rows = f
        .vault
        .read(|c| {
            Ok(SqliteDoor::open(c, f.vault.words())
                .expect("door")
                .query_each(
                    &Principal::Owner,
                    &EachRequest::new(Vec::<String>::new(), "lisbon", 4),
                )
                .expect("groups"))
        })
        .expect("read");
    assert!(rows.iter().any(|t| t.id == literal));
    assert!(rows.iter().any(|t| t.id == person));
}

#[test]
fn a_rare_whole_word_is_not_replaced_by_a_similar_prefix_of_a_common_title() {
    let f = Fixture::new();
    let willow = f.note("Willowfield Hill", "");
    for place in ["Tree", "Aqua", "Bell", "Lane"] {
        f.note(&format!("Willowfield {place}"), "");
    }
    let river = f.note("River Hill", "");
    f.note("River Willowfield", "");
    for (query, id) in [
        ("Willowfield Hill", &willow),
        ("River Hill", &river),
        ("notes River Hill", &river),
        ("WILLOWFIELD HÍLL", &willow),
    ] {
        let batch = f.home(query);
        assert_eq!(batch.corrected, "", "{query}");
        assert_eq!(batch.page.rows.len(), 1, "{query}");
        assert_eq!(&batch.page.rows[0].id, id, "{query}");
    }
}

#[test]
fn a_rare_whole_word_is_not_expanded_to_a_common_word_containing_it() {
    let f = Fixture::new();
    let screen = f.note("Desk screen", "");
    for title in ["Desk supplies", "Travel supplies"] {
        f.note(title, "sunscreen");
    }
    let batch = f.home("Desk screen");
    assert_eq!(batch.corrected, "");
    assert_eq!(batch.page.rows.len(), 1);
    assert_eq!(batch.page.rows[0].id, screen);
}

#[test]
fn corrected_home_groups_rank_literal_hits_first_and_share_each_apps_slots() {
    let f = Fixture::new();
    let literal = f.note("Satrun", "Travel");
    for _ in 0..centraid_search::runner::HOME_ROWS_PER_APP {
        f.note("Saturn", "Space");
    }
    let notebook = f.vault.ids().next();
    f.vault
        .commit(|tx| {
            tx.insert_entity(
                &notebook,
                Kind::Notebook,
                "Saturn",
                &f.vault.clock().now_text(),
            )?;
            tx.connection().execute(
                "INSERT INTO grouping(id,kind) VALUES(?1,'notebook')",
                [centraid_vault::id::parse_id_bytes(&notebook)?],
            )?;
            Ok(())
        })
        .expect("notebook");
    let corrected = f.home("satrun");
    assert_eq!(corrected.corrected, "saturn");
    let first = &corrected.page.rows[0];
    assert_eq!(first.id, literal);
    let extra: Vec<_> = corrected
        .page
        .rows
        .iter()
        .filter(|row| row.title == "Saturn")
        .collect();
    assert_eq!(extra.len(), centraid_search::runner::HOME_ROWS_PER_APP - 1);
    assert!(extra.iter().any(|row| row.id == notebook));
    assert!(extra.iter().all(|row| row.score < first.score));
}

#[test]
fn a_vm_step_budget_and_a_stale_generation_interrupt_sqlite() {
    let mut connection = Connection::open_in_memory().expect("connection");
    let generation = Arc::new(AtomicU64::new(2));
    centraid_search::sqlite::install_budget(
        &mut connection,
        centraid_search::sqlite::QueryControl {
            generation: Arc::clone(&generation),
            expected: 1,
            steps: 10_000,
        },
    )
    .expect("budget");
    let result=connection.query_row("WITH RECURSIVE n(x) AS(VALUES(0) UNION ALL SELECT x+1 FROM n WHERE x<100000) SELECT sum(x) FROM n",[],|r|r.get::<_,i64>(0));
    assert!(
        matches!(result,Err(rusqlite::Error::SqliteFailure(e,_)) if e.code==rusqlite::ErrorCode::OperationInterrupted)
    );
    centraid_search::sqlite::install_budget(
        &mut connection,
        centraid_search::sqlite::QueryControl {
            generation,
            expected: 2,
            steps: 1_000,
        },
    )
    .expect("independent step budget");
    let over_budget=connection.query_row("WITH RECURSIVE n(x) AS(VALUES(0) UNION ALL SELECT x+1 FROM n WHERE x<100000) SELECT sum(x) FROM n",[],|r|r.get::<_,i64>(0));
    assert!(
        matches!(over_budget,Err(rusqlite::Error::SqliteFailure(e,_)) if e.code==rusqlite::ErrorCode::OperationInterrupted)
    );
}

#[test]
fn latest_worker_wins_and_invalidation_allows_a_new_query() {
    let f = Fixture::new();
    let id = f.note("Cabin", "lake");
    let runner = Arc::new(Runner::default());
    let (send, receive) = std::sync::mpsc::channel();
    let first = Job {
        channel: 1,
        run: 1,
        refresh: false,
        request: SearchRequest::new("note", "missing", 10),
        home: false,
    };
    let latest = Job {
        channel: 2,
        run: 1,
        refresh: false,
        request: SearchRequest::new("note", "cabin", 10),
        home: false,
    };
    runner.submit(f.vault.path(), &first, {
        let send = send.clone();
        move |channel| {
            send.send(channel).expect("notify");
        }
    });
    runner.submit(f.vault.path(), &latest, {
        let send = send.clone();
        move |channel| {
            send.send(channel).expect("notify");
        }
    });
    loop {
        let completed = receive.recv().expect("worker completion");
        if completed != latest.channel {
            continue;
        }
        if let Status::Ready(Ok(Batch { page, .. })) =
            runner.submit(f.vault.path(), &latest, |_| {})
        {
            assert!(page.rows.iter().any(|t| t.id == id));
            break;
        }
    }
    assert_eq!(runner.ready_channel(), Some(latest.channel));
    runner.invalidate();
    assert_eq!(runner.ready_channel(), None);
    let (fresh_send, fresh_receive) = std::sync::mpsc::channel();
    runner.submit(f.vault.path(), &latest, move |_| {
        fresh_send.send(()).expect("notify");
    });
    fresh_receive.recv().expect("fresh worker completion");
    assert!(matches!(
        runner.submit(f.vault.path(), &latest, |_| {}),
        Status::Ready(Ok(_))
    ));
}

#[test]
fn short_typos_long_typos_and_in_word_titles_use_scoped_candidates() {
    let f = Fixture::new();
    let rent = f.note("Rent receipt", "rent rent");
    let accommodation = f.note("Accommodation", "hotel");
    let bank = f.note("HDFCBank", "statement");
    f.vault
        .read(|c| {
            let door = SqliteDoor::open(c, f.vault.words()).expect("door");
            assert_eq!(
                door.correct(&Principal::Owner, &["note"], "rnet")
                    .expect("correct"),
                Some("rent".into())
            );
            assert_eq!(
                door.correct(&Principal::Owner, &["note"], "accomodtion")
                    .expect("correct"),
                Some("accommodation".into())
            );
            assert!(
                door.correct(&Principal::Owner, &["person"], "rnet")
                    .expect("scoped")
                    .is_none()
            );
            let groups = door
                .query_each(
                    &Principal::Owner,
                    &EachRequest::new(["note".to_owned()], "dfc", 4),
                )
                .expect("groups");
            assert!(groups.iter().any(|t| t.id == bank));
            Ok(())
        })
        .expect("read");
    assert_eq!(f.search(&SearchRequest::new("note", "dfc", 10))[0].id, bank);
    assert_eq!(
        f.search(&SearchRequest::new("note", "rent", 10))[0].id,
        rent
    );
    assert_eq!(
        f.search(&SearchRequest::new("note", "accommodation", 10))[0].id,
        accommodation
    );
}

#[test]
fn one_notes_five_hundred_targets_remain_reachable_and_do_not_receive_copied_prose() {
    let f = Fixture::new();
    let note = f.note("Lunch at Lisbon", "pelican exhibition");
    let note_bytes = centraid_vault::id::parse_id_bytes(&note).expect("id");
    let mut expected = HashSet::new();
    f.vault
        .commit(|tx| {
            for i in 0..500 {
                let id = f.vault.ids().next();
                let bytes = centraid_vault::id::parse_id_bytes(&id)?;
                tx.insert_entity(
                    &id,
                    Kind::Person,
                    &format!("Guest {i}"),
                    &f.vault.clock().now_text(),
                )?;
                tx.connection()
                    .execute("INSERT INTO person(id) VALUES(?1)", [bytes])?;
                tx.connection().execute(
                    "INSERT INTO edge(from_id,rel,to_id,created_at) VALUES(?1,'about',?2,1)",
                    params![note_bytes, bytes],
                )?;
                expected.insert(id);
            }
            tx.mark_for_index(&note);
            Ok(())
        })
        .expect("relations");
    let mut request = SearchRequest::new("person", "pelican", 50);
    let mut got = HashSet::new();
    for _ in 0..20 {
        let Answer::Data { page, .. } = f
            .vault
            .read(|c| {
                Ok(SqliteDoor::open(c, f.vault.words())
                    .expect("door")
                    .query(&Principal::Owner, &request)
                    .expect("query"))
            })
            .expect("read")
        else {
            panic!("data")
        };
        for row in page.rows {
            assert_eq!(row.source, "Lunch at Lisbon");
            assert!(got.insert(row.id));
        }
        request.page.after = page.next;
        if request.page.after.is_none() {
            break;
        }
    }
    assert_eq!(got, expected);
    f.edit(&note, "otter exhibition");
    f.vault.read(|c|{
        assert_eq!(c.query_row("SELECT count(*) FROM search_entry WHERE kind='person' AND body_text LIKE '%exhibition%'",[],|r|r.get::<_,i64>(0))?,0);
        Ok(())
    }).expect("own text");
    assert!(
        f.search(&SearchRequest::new("person", "pelican", 10))
            .is_empty()
    );
}

#[test]
fn document_chunks_keep_real_page_numbers_and_find_the_attachment_itself() {
    let f = Fixture::new();
    let parent = f.note("Trip plan", "packing");
    let id = f.vault.ids().next();
    let bytes = centraid_vault::id::parse_id_bytes(&id).expect("id");
    let body = format!("{}\u{000c}dolphin reservation", "ordinary ".repeat(4100));
    f.vault
        .commit(|tx| {
            tx.connection()
                .execute("INSERT INTO blob(hash,size) VALUES(?1,0)", [[42u8; 32]])?;
            tx.insert_entity(
                &id,
                Kind::Document,
                "Hotel receipt",
                &f.vault.clock().now_text(),
            )?;
            tx.connection().execute(
                "INSERT INTO document(id,blob,media_type) VALUES(?1,?2,'application/pdf')",
                params![bytes, [42u8; 32]],
            )?;
            tx.connection().execute(
                "INSERT INTO derivative(blob,variant,text,created_at) VALUES(?1,'text',?2,1)",
                params![[42u8; 32], body],
            )?;
            tx.connection().execute(
                "INSERT INTO edge(from_id,rel,to_id,created_at) VALUES(?1,'attached',?2,1)",
                params![centraid_vault::id::parse_id_bytes(&parent)?, bytes],
            )?;
            tx.mark_for_index(&id);
            Ok(())
        })
        .expect("attachment");
    let hits = f.search(&SearchRequest::across(Vec::<String>::new(), "dolphin", 10));
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, id);
    let summary: serde_json::Value = serde_json::from_str(&hits[0].summary).expect("summary");
    assert_eq!(summary["page"], 2);
    assert_eq!(summary["context"], "Trip plan");
    assert!(hits[0].snippet.contains("dolphin"));
    assert!(
        f.search(&SearchRequest::new("note", "dolphin", 10))
            .is_empty()
    );
    f.vault.read(|c|{
        let parts=c.prepare("SELECT body FROM search_part WHERE entity_n=(SELECT n FROM entity WHERE id=?1)")?.query_map([bytes],|r|r.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        assert_eq!(parts.len(),4);assert!(parts.iter().all(|body|body.split_whitespace().count()<=2000));
        Ok(())
    }).expect("bounded chunks");
}

#[test]
fn many_matching_notes_yield_their_person_once_across_slabs() {
    let f = Fixture::new();
    let person = f.person("Priya");
    let person_bytes = centraid_vault::id::parse_id_bytes(&person).expect("id");
    f.vault
        .commit(|tx| {
            for n in 0..500 {
                let id = f.vault.ids().next();
                let bytes = centraid_vault::id::parse_id_bytes(&id)?;
                tx.insert_entity(
                    &id,
                    Kind::Note,
                    &format!("Lunch {n}"),
                    &f.vault.clock().now_text(),
                )?;
                tx.connection().execute(
                    "INSERT INTO note(id,body) VALUES(?1,'pelican exhibition')",
                    [bytes],
                )?;
                tx.connection().execute(
                    "INSERT INTO edge(from_id,rel,to_id,created_at) VALUES(?1,'about',?2,1)",
                    params![bytes, person_bytes],
                )?;
            }
            Ok(())
        })
        .expect("notes");
    let mut request = SearchRequest::new("person", "pelican", 1);
    let mut ids = Vec::new();
    for _ in 0..10 {
        let Answer::Data { page, .. } = f
            .vault
            .read(|c| {
                Ok(SqliteDoor::open(c, f.vault.words())
                    .expect("door")
                    .query(&Principal::Owner, &request)
                    .expect("page"))
            })
            .expect("read")
        else {
            panic!("data")
        };
        ids.extend(page.rows.into_iter().map(|r| r.id));
        request.page.after = page.next;
        if request.page.after.is_none() {
            break;
        }
    }
    assert_eq!(ids, [person]);
}

#[test]
fn related_notes_and_touches_supply_context_in_their_target_scope() {
    let f = Fixture::new();
    let log = f.note("Trail journal", "stargazing");
    let packing = f.note("Packing list", "blanket");
    let person = f.person("Priya");
    let touch = f.vault.ids().next();
    f.vault
        .commit(|tx| {
            tx.insert_entity(&touch, Kind::Touch, "Lunch", &f.vault.clock().now_text())?;
            tx.connection().execute(
                "INSERT INTO activity (kind, id,type_id,starts,notes)
                 SELECT 'touch', ?1,id,1,'exhibition' FROM entity WHERE kind='touch_kind' LIMIT 1",
                [centraid_vault::id::parse_id_bytes(&touch)?],
            )?;
            for (source, relation, target) in [(&log, "about", &packing), (&touch, "with", &person)]
            {
                tx.connection().execute(
                    "INSERT INTO edge(from_id,rel,to_id,created_at) VALUES(?1,?2,?3,1)",
                    params![
                        centraid_vault::id::parse_id_bytes(source)?,
                        relation,
                        centraid_vault::id::parse_id_bytes(target)?
                    ],
                )?;
            }
            Ok(())
        })
        .expect("link related records");
    for (kinds, term, target, source) in [
        (
            vec!["note".into(), "notebook".into()],
            "stargazing",
            packing,
            "Trail journal",
        ),
        (vec!["person".into()], "exhibition", person, "Lunch"),
    ] {
        let rows = f.search(&SearchRequest::across(kinds.clone(), term, 4));
        let grouped = f
            .vault
            .read(|c| {
                Ok(SqliteDoor::open(c, f.vault.words())
                    .expect("door")
                    .query_each(&Principal::Owner, &EachRequest::new(kinds, term, 4))
                    .expect("groups"))
            })
            .expect("grouped results");
        for matches in [rows, grouped] {
            let linked = matches
                .iter()
                .find(|row| row.id == target)
                .expect("linked result");
            assert_eq!(linked.source, source);
            assert!(linked.snippet.contains(term));
        }
    }
}

#[test]
fn a_match_says_whether_it_was_a_tag_a_linked_title_or_other_words() {
    let f = Fixture::new();
    let tagged = f.note("Plans", "");
    let linked = f.note("Recipes", "");
    let kitchen = f.note("Kitchen", "");
    let person = f.person("Annabel");
    let tag = f.vault.ids().next();
    f.vault
        .commit(|tx| {
            let now = f.vault.clock().now_text();
            tx.insert_entity(&tag, Kind::Tag, "holiday", &now)?;
            tx.connection().execute(
                "INSERT INTO grouping(is_label,id,kind,key) VALUES(1,?1,'tag','holiday')",
                [centraid_vault::id::parse_id_bytes(&tag)?],
            )?;
            tx.connection().execute(
                "INSERT INTO edge(from_id,rel,to_id,created_at) VALUES(?1,'tagged',?2,1),(?3,'about',?4,1)",
                params![
                    centraid_vault::id::parse_id_bytes(&tagged)?,
                    centraid_vault::id::parse_id_bytes(&tag)?,
                    centraid_vault::id::parse_id_bytes(&linked)?,
                    centraid_vault::id::parse_id_bytes(&kitchen)?
                ],
            )?;
            tx.connection().execute(
                "UPDATE person SET nickname='Annie' WHERE id=?1",
                [centraid_vault::id::parse_id_bytes(&person)?],
            )?;
            for id in [&tagged, &linked, &person] {
                tx.mark_for_index(id);
            }
            Ok(())
        })
        .expect("records");
    for (kind, term, id, matched_in) in [
        ("note", "holiday", &tagged, MatchedIn::Tag),
        ("note", "kitchen", &linked, MatchedIn::Context),
        ("person", "annie", &person, MatchedIn::Text),
    ] {
        let rows = f.search(&SearchRequest::new(kind, term, 4));
        let found = rows.iter().find(|row| &row.id == id).expect("a match");
        assert_eq!(found.matched_in, matched_in, "{term}: {found:?}");
        assert_eq!(found.snippet.to_lowercase(), term);
    }
}

#[test]
fn exact_title_is_present_before_a_slab_of_prefix_matches() {
    let f = Fixture::new();
    let exact = f.note("Cat", &"garden ".repeat(800));
    f.vault
        .commit(|tx| {
            for n in 0..230 {
                let id = f.vault.ids().next();
                let bytes = centraid_vault::id::parse_id_bytes(&id)?;
                tx.insert_entity(
                    &id,
                    Kind::Note,
                    &format!("Category {n}"),
                    &f.vault.clock().now_text(),
                )?;
                tx.connection()
                    .execute("INSERT INTO note(id,body) VALUES(?1,'')", [bytes])?;
            }
            Ok(())
        })
        .expect("prefix matches");
    let request = SearchRequest::new("note", "cat", 10);
    assert_eq!(f.search(&request)[0].id, exact);
    f.vault
        .read(|connection| {
            let door = SqliteDoor::open(connection, f.vault.words()).expect("door");
            let rows = door
                .query_each(&Principal::Owner, &EachRequest::new(vec![], "cat", 4))
                .expect("Home groups");
            assert_eq!(
                rows.iter().find(|t| t.entity == "note").expect("note").id,
                exact
            );
            let mut request = SearchRequest::new("note", "cat", 50);
            let mut distinct = HashSet::new();
            loop {
                let Answer::Data { page, .. } =
                    door.query(&Principal::Owner, &request).expect("page")
                else {
                    panic!("data")
                };
                for row in page.rows {
                    assert!(distinct.insert(row.id));
                }
                request.page.after = page.next;
                if request.page.after.is_none() {
                    break;
                }
            }
            assert_eq!(distinct.len(), 231);
            Ok(())
        })
        .expect("ranked results");
}

#[test]
fn home_counts_threads_once_when_many_messages_match() {
    let f = Fixture::new();
    f.vault
        .commit(|tx| {
            for (n, message_count) in [305, 1, 1, 1, 1].into_iter().enumerate() {
                let id = f.vault.ids().next();
                let bytes = centraid_vault::id::parse_id_bytes(&id)?;
                tx.insert_entity(
                    &id,
                    Kind::Thread,
                    &format!("Conversation {n}"),
                    &f.vault.clock().now_text(),
                )?;
                tx.connection().execute("INSERT INTO thread(id) VALUES(?1)", [bytes])?;
                for ordinal in 0..message_count {
                    tx.connection().execute(
                        "INSERT INTO message(thread_id,ordinal,role,text,outcome,created_at,updated_at)
                         VALUES(?1,?2,'user','garden','sent',1,1)",
                        params![bytes, ordinal],
                    )?;
                }
            }
            Ok(())
        })
        .expect("five conversations");
    f.vault
        .read(|connection| {
            let door = SqliteDoor::open(connection, f.vault.words()).expect("door");
            let rows = door
                .query_each(
                    &Principal::Owner,
                    &EachRequest::new(vec!["thread".into()], "garden", 4),
                )
                .expect("thread group");
            assert_eq!(
                rows.iter().map(|row| &row.id).collect::<HashSet<_>>().len(),
                4
            );
            Ok(())
        })
        .expect("distinct conversations");
}

#[test]
fn empty_mentions_order_by_the_last_edit_independently_of_item_date() {
    let f = Fixture::new();
    let diary = f.note("Distant day", "Plans");
    let id = centraid_vault::id::parse_id_bytes(&diary).expect("journal id");
    f.vault
        .commit(|tx| {
            tx.connection()
                .execute("UPDATE note SET journal_on='2099-03-12' WHERE id=?1", [id])?;
            Ok(())
        })
        .expect("date the note");
    let edited = f.person("Lídia");
    f.vault
        .commit(|tx| tx.touch(&edited, "2080-01-01T00:00:00.000Z"))
        .expect("edit person");
    assert_eq!(f.search(&SearchRequest::mentions("", 8))[0].id, edited);
}

#[test]
fn linked_queries_combine_the_target_name_and_source_words() {
    let f = Fixture::new();
    let p = f.person("Priya");
    let n = f.note("Trip plan", "orchard");
    f.vault
        .commit(|tx| {
            tx.connection().execute(
                "INSERT INTO edge(from_id,rel,to_id,created_at) VALUES(?1,'about',?2,1)",
                params![
                    centraid_vault::id::parse_id_bytes(&n)?,
                    centraid_vault::id::parse_id_bytes(&p)?
                ],
            )?;
            Ok(())
        })
        .unwrap();
    for word in ["priya", "orchard", "priya orchard"] {
        let rows = f.search(&SearchRequest::new("person", word, 10));
        eprintln!(
            "People query {word:?}: {:?}",
            rows.iter().map(|t| &t.title).collect::<Vec<_>>()
        );
        assert!(rows.iter().any(|r| r.id == p), "{word:?} lost Priya");
    }
}

#[test]
fn scoped_home_search_keeps_four_results_per_app() {
    let f = Fixture::new();
    for n in 0..4 {
        f.note(&format!("Lisbon {n}"), "trip");
    }
    let ordinary = f.home("lisbon");
    let scoped = f.home("notes lisbon");
    eprintln!(
        "Notes home group sizes: unscoped {} scoped {}",
        ordinary.page.rows.len(),
        scoped.page.rows.len()
    );
    assert_eq!(ordinary.page.rows.len(), 4);
    assert_eq!(scoped.page.rows.len(), 4);
}

#[test]
fn thread_regeneration_replaces_searchable_words_at_the_same_ordinal() {
    let f = Fixture::new();
    let id = f.vault.ids().next();
    let bytes = centraid_vault::id::parse_id_bytes(&id).expect("id");
    f.vault.commit(|tx| {
        tx.insert_entity(&id, Kind::Thread, "Conversation", &f.vault.clock().now_text())?;
        tx.connection().execute("INSERT INTO thread(id) VALUES(?1)", [bytes])?;
        tx.connection().execute("INSERT INTO message(thread_id,ordinal,role,text,outcome,created_at,updated_at) VALUES(?1,0,'user','quartz','sent',1,1)",[bytes])?;
        Ok(())
    }).expect("turn");
    assert_eq!(
        f.search(&SearchRequest::new("thread", "quartz", 10)).len(),
        1
    );
    f.vault.commit(|tx| {
        tx.mark_for_index(&id);
        tx.connection().execute("DELETE FROM message WHERE thread_id=?1", [bytes])?;
        tx.connection().execute("INSERT INTO message(thread_id,ordinal,role,text,outcome,created_at,updated_at) VALUES(?1,0,'user','zircon','sent',1,1)",[bytes])?;
        Ok(())
    }).expect("replacement");
    assert!(
        f.search(&SearchRequest::new("thread", "quartz", 10))
            .is_empty()
    );
    assert_eq!(
        f.search(&SearchRequest::new("thread", "zircon", 10)).len(),
        1
    );
}

#[test]
fn short_prefix_transpositions_find_complete_words() {
    let f = Fixture::new();
    let id = f.note("Budget", "planning");
    f.note("планета", "astronomy");
    f.vault
        .read(|c| {
            let door = SqliteDoor::open(c, f.vault.words()).expect("door");
            assert_eq!(
                door.correct(&Principal::Owner, &["note"], "bdug")
                    .expect("correction"),
                Some("budget".to_owned())
            );
            assert_eq!(
                door.correct(&Principal::Owner, &["note"], "плзн")
                    .expect("Unicode correction"),
                Some("планета".to_owned())
            );
            Ok(())
        })
        .expect("read");
    assert_eq!(
        f.search(&SearchRequest::new("note", "budget", 10))[0].id,
        id
    );
}

#[test]
fn snippets_remove_link_syntax_before_calculating_utf16_offsets() {
    let f = Fixture::new();
    f.note("Garden", "🌿 see [[Priya]] near [[Lisbon]]");
    let rows = f.search(&SearchRequest::new("note", "priya", 10));
    assert!(!rows[0].snippet.contains("[["));
    let range = &rows[0].snippet_highlights[0];
    let text: Vec<_> = rows[0].snippet.encode_utf16().collect();
    assert_eq!(
        String::from_utf16(&text[range.start as usize..(range.start + range.length) as usize])
            .expect("highlight"),
        "Priya"
    );
}

#[test]
fn continuation_uses_the_ranked_slab_without_repeating_sql_work() {
    let f = Fixture::new();
    for n in 0..25 {
        f.note(&format!("Garden {n:02}"), "orchard");
    }
    f.vault
        .read(|connection| {
            let door = SqliteDoor::open(connection, f.vault.words()).expect("door");
            let mut request = SearchRequest::new("note", "garden", 10);
            let Answer::Data { page, .. } =
                door.query(&Principal::Owner, &request).expect("first page")
            else {
                panic!("data")
            };
            assert!(door.stats().reranked_rows >= 25);
            request.page.after = Some(page.next.expect("continuation"));
            let Answer::Data { page, .. } =
                door.query(&Principal::Owner, &request).expect("next page")
            else {
                panic!("data")
            };
            assert_eq!(page.rows.len(), 10);
            assert_eq!(door.stats().reranked_rows, 0);
            assert_eq!(door.stats().identity_rows, 0);
            assert_eq!(door.stats().prose_rows, 0);
            Ok(())
        })
        .expect("read");
}

#[test]
fn a_large_thread_does_not_leave_other_literal_or_corrected_threads_unreachable() {
    let f = Fixture::new();
    let mut wanted = HashSet::new();
    for (n, (count, term)) in [
        (405, "budegt"),
        (1, "budegt"),
        (1, "budget"),
        (1, "budget"),
        (1, "budget"),
    ]
    .into_iter()
    .enumerate()
    {
        let id = f.vault.ids().next();
        let bytes = centraid_vault::id::parse_id_bytes(&id).expect("id");
        f.vault.commit(|tx| {
            tx.insert_entity(&id, Kind::Thread, &format!("Conversation {n}"), &f.vault.clock().now_text())?;
            tx.connection().execute("INSERT INTO thread(id) VALUES(?1)", [bytes])?;
            for ordinal in 0..count {
                tx.connection().execute("INSERT INTO message(thread_id,ordinal,role,text,outcome,created_at,updated_at) VALUES(?1,?2,'user',?3,'sent',1,1)", params![bytes,ordinal,term])?;
            }
            Ok(())
        }).expect("thread");
        wanted.insert(id);
    }
    f.vault
        .read(|connection| {
            let door = SqliteDoor::open(connection, f.vault.words()).expect("door");
            let mut job = Job {
                channel: 1,
                run: 1,
                refresh: false,
                home: false,
                request: SearchRequest::new("thread", "budegt", 3),
            };
            let mut found = HashSet::new();
            for _ in 0..16 {
                let batch = centraid_search::runner::load(&door, &job, false).expect("batch");
                for row in batch.page.rows {
                    assert!(found.insert(row.id), "a thread appears once");
                }
                job.request.page.after = batch.page.next;
                if job.request.page.after.is_none() {
                    break;
                }
            }
            assert_eq!(found, wanted);
            Ok(())
        })
        .expect("read");
}

#[test]
fn notebook_title_fragments_cannot_fill_the_notes_candidate_budget() {
    let f = Fixture::new();
    let id = f.note("Accommodation", "journey");
    f.vault
        .commit(|tx| {
            for n in 0..220 {
                let id = f.vault.ids().next();
                tx.insert_entity(
                    &id,
                    Kind::Notebook,
                    &format!("Accommodation {n}"),
                    &f.vault.clock().now_text(),
                )?;
                tx.connection().execute(
                    "INSERT INTO grouping(id,kind) VALUES(?1,'notebook')",
                    [centraid_vault::id::parse_id_bytes(&id)?],
                )?;
            }
            Ok(())
        })
        .expect("notebooks");
    assert!(
        f.home("commodation")
            .page
            .rows
            .iter()
            .any(|row| row.id == id)
    );
}

#[test]
fn background_worker_reads_a_protected_vault_and_its_index() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("vault #1%");
    std::fs::create_dir(&home).unwrap();
    let _guard = centraid_vault::file::protection::Protection::mount(dir.path(), [3; 32]).unwrap();
    let vault = Vault::create(home.join("vault.db")).unwrap();
    vault.found("Search", "Owner").unwrap();
    let fixture = Fixture { _dir: dir, vault };
    let id = fixture.note("Cabin", "Lakeside");
    let runner = Arc::new(Runner::default());
    let job = Job {
        channel: 1,
        run: 1,
        refresh: false,
        request: SearchRequest::new("note", "lakeside", 10),
        home: false,
    };
    let (send, receive) = std::sync::mpsc::channel();
    runner.submit(fixture.vault.path(), &job, move |channel| {
        send.send(channel).unwrap()
    });
    assert_eq!(receive.recv().unwrap(), job.channel);
    let Status::Ready(result) = runner.submit(fixture.vault.path(), &job, |_| {}) else {
        panic!("worker did not return its batch")
    };
    assert!(result.unwrap().page.rows.iter().any(|t| t.id == id));
}

#[test]
fn only_the_link_picker_searches_live_note_text() {
    let f = Fixture::new();
    let id = f.note("Ruby Journal", "DeepQuartz");
    let other = f.note("Ruby Journal", "Café");
    let links = |query: &str| f.search(&SearchRequest::link_picker(query, 20));
    for query in ["R", "Ruby Jour", "Jour"] {
        assert_eq!(links(query).len(), 2);
    }
    for query in ["DeepQuartz", "deepqu", "Ruby DeepQuartz", "quartz"] {
        let found = links(query);
        assert_eq!(found.len(), 1, "{query}");
        assert_eq!(found[0].id, id);
        assert!(f.search(&SearchRequest::mentions(query, 8)).is_empty());
    }
    assert_eq!(links("cafe")[0].id, other);
    f.edit(&id, "Turquoise");
    assert!(links("DeepQuartz").is_empty());
    assert_eq!(links("turq")[0].id, id);
    Connection::open(f.vault.path())
        .expect("writer")
        .execute(
            "INSERT INTO search_owed(n) SELECT n FROM entity WHERE id=?1",
            [centraid_vault::id::parse_id_bytes(&id).expect("note id")],
        )
        .expect("pending");
    for query in ["", "R", "Ruby", "turq"] {
        assert!(links(query).iter().all(|row| row.id != id));
    }
}
