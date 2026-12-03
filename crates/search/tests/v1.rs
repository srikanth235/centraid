use centraid_search::runner::{Batch, Job, Runner, Status};
use centraid_search::{Answer, EachRequest, Principal, Search, SearchRequest, SqliteDoor, Target};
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
    for query in ["li", "Costa"] {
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
    let read = |query: &str| {
        f.vault
            .read(|c| {
                Ok(centraid_search::runner::load(
                    &SqliteDoor::open(c, f.vault.words()).expect("door"),
                    &Job {
                        channel: 0,
                        request: SearchRequest::across(Vec::<String>::new(), query, 3),
                        home: true,
                    },
                    false,
                )
                .expect("batch"))
            })
            .expect("read")
    };
    let scoped = read("notes lisbon");
    assert_eq!(scoped.scope, "notes");
    assert!(scoped.page.rows.iter().any(|t| t.id == literal));
    let fallback_id = f.note("Photos notes from Lisbon", "journey");
    let fallback = read("photos notes from lisbon");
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
        request: SearchRequest::new("note", "missing", 10),
        home: false,
    };
    let latest = Job {
        channel: 2,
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
