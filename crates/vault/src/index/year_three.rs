use crate::{Vault, model::Kind};
use rusqlite::{
    params,
    trace::{TraceEvent, TraceEventCodes},
};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

fn setup() -> (tempfile::TempDir, Vault) {
    let dir = tempfile::tempdir().expect("directory");
    let vault = Vault::create(dir.path().join("vault.db")).expect("vault");
    vault.found("Search", "Owner").expect("founded");
    (dir, vault)
}

#[test]
fn replacing_a_word_does_not_walk_unrelated_search_terms() {
    fn steps(unrelated: i64) -> (usize, usize) {
        let (_dir, vault) = setup();
        vault
            .with_exclusive_connection(|c| {
                c.execute(
                    "WITH RECURSIVE words(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM words WHERE i<?1)
                     INSERT INTO search_lexicon(term,kind_mask,docs) SELECT 'unrelated'||i,1,1 FROM words",
                    [unrelated],
                )?;
                c.execute_batch(
                    "INSERT INTO search_lexicon_kind(term,kind_mask,docs)
                        SELECT term,kind_mask,docs FROM search_lexicon WHERE term LIKE 'unrelated%';
                     INSERT INTO search_word(entity_n,term,kind_mask)
                        SELECT -rowid,term,kind_mask FROM search_lexicon WHERE term LIKE 'unrelated%';
                     INSERT INTO search_lexicon(term,kind_mask,docs) VALUES('harbour',1,1);
                     INSERT INTO search_lexicon_kind(term,kind_mask,docs) VALUES('harbour',1,1);
                     INSERT INTO search_word(entity_n,term,kind_mask) VALUES(999999,'harbour',1);",
                )?;
                let work = Arc::new(AtomicUsize::new(0));
                let observed = Arc::clone(&work);
                c.progress_handler(1, Some(move || {
                    observed.fetch_add(1, Ordering::Relaxed);
                    false
                }))?;
                super::projection::forget_words(c, 999999).expect("replace one indexed word");
                let edited = work.swap(0, Ordering::Relaxed);
                super::projection::forget_words(c, 999999).expect("no previous words");
                let fresh = work.load(Ordering::Relaxed);
                c.progress_handler(0, None::<fn() -> bool>)?;
                let left: i64 = c.query_row(
                    "SELECT count(*) FROM search_lexicon WHERE term='harbour' OR term LIKE 'unrelated%'",
                    [],
                    |r| r.get(0),
                )?;
                assert_eq!(left, unrelated);
                Ok((edited, fresh))
            })
            .expect("measure index work")
    }

    let small = steps(32);
    let large = steps(4096);
    assert!(large.0 < small.0 * 2, "edit: {small:?} to {large:?}");
    assert!(large.1 < small.1 * 2, "new: {small:?} to {large:?}");
}

fn count_statements(vault: &Vault, prefixes: &'static [&'static str]) -> Arc<AtomicUsize> {
    let writes = Arc::new(AtomicUsize::new(0));
    let observed = Arc::clone(&writes);
    vault
        .with_exclusive_connection(|c| {
            c.trace_v2(
                TraceEventCodes::SQLITE_TRACE_STMT,
                Some(move |event: TraceEvent<'_>| {
                    if matches!(event,TraceEvent::Stmt(_,sql) if prefixes.iter().any(|prefix| sql.starts_with(prefix))) {
                        observed.fetch_add(1, Ordering::Relaxed);
                    }
                }),
            )
        })
        .expect("trace");
    writes
}
fn stop_trace(vault: &Vault) {
    vault
        .with_exclusive_connection(|c| {
            c.trace_v2(TraceEventCodes::empty(), None::<fn(TraceEvent<'_>)>)
        })
        .expect("remove trace");
}

#[test]
fn two_thousand_message_thread_appends_one_part_without_rewriting_earlier_parts() {
    let (_dir, vault) = setup();
    let id = vault.ids().next();
    let bytes = crate::id::parse_id_bytes(&id).expect("id");
    vault.commit(|tx|{
        tx.insert_entity(&id,Kind::Thread,"Travel chat",&vault.clock().now_text())?;
        tx.connection().execute("INSERT INTO thread(id) VALUES(?1)",[bytes])?;
        for ordinal in 0..2_000 {
            tx.connection().execute("INSERT INTO message(thread_id,ordinal,role,text,outcome,created_at,updated_at) VALUES(?1,?2,'user',?3,'sent',1,1)",params![bytes,ordinal,format!("garden itinerary message{ordinal}")])?;
        }
        Ok(())
    }).expect("chat");
    let writes = count_statements(&vault, &["INSERT INTO search_part("]);
    vault.commit(|tx|{
        tx.connection().execute("INSERT INTO message(thread_id,ordinal,role,text,outcome,created_at,updated_at) VALUES(?1,2000,'user','dolphin tickets','sent',2,2)",[bytes])?;
        tx.touch(&id,&vault.clock().now_text())?;
        Ok(())
    }).expect("append");
    stop_trace(&vault);
    assert_eq!(writes.load(Ordering::Relaxed), 1);
    vault.read(|c|{
        assert_eq!(c.query_row("SELECT count(*) FROM search_part WHERE entity_n=(SELECT n FROM entity WHERE id=?1)",[bytes],|r|r.get::<_,i64>(0))?,2001);
        assert_eq!(c.query_row("SELECT count(*) FROM search WHERE search MATCH 'dolphin'",[],|r|r.get::<_,i64>(0))?,1);
        Ok(())
    }).expect("indexed append");
}

#[test]
fn editing_one_of_five_hundred_notes_about_a_person_projects_only_that_note() {
    let (_dir, vault) = setup();
    let person = vault.ids().next();
    let person_bytes = crate::id::parse_id_bytes(&person).expect("id");
    let mut first = String::new();
    vault
        .commit(|tx| {
            tx.insert_entity(&person, Kind::Person, "Priya", &vault.clock().now_text())?;
            tx.connection()
                .execute("INSERT INTO person(id) VALUES(?1)", [person_bytes])?;
            for n in 0..500 {
                let id = vault.ids().next();
                let bytes = crate::id::parse_id_bytes(&id)?;
                tx.insert_entity(&id, Kind::Note, "Lunch", &vault.clock().now_text())?;
                tx.connection().execute(
                    "INSERT INTO note(id,body) VALUES(?1,'pelican exhibition')",
                    [bytes],
                )?;
                tx.connection().execute(
                    "INSERT INTO edge(from_id,rel,to_id,created_at) VALUES(?1,'about',?2,1)",
                    params![bytes, person_bytes],
                )?;
                if n == 0 {
                    first = id;
                }
            }
            Ok(())
        })
        .expect("notes");
    let writes = count_statements(&vault, &["INSERT INTO search_entry("]);
    vault
        .commit(|tx| {
            tx.connection().execute(
                "UPDATE note SET body='otter exhibition' WHERE id=?1",
                [crate::id::parse_id_bytes(&first)?],
            )?;
            Ok(())
        })
        .expect("edit");
    stop_trace(&vault);
    assert_eq!(writes.load(Ordering::Relaxed), 1);
    vault
        .read(|c| {
            assert_eq!(
                c.query_row(
                    "SELECT body_text FROM search_entry WHERE id=?1",
                    [person_bytes],
                    |r| r.get::<_, String>(0)
                )?,
                ""
            );
            assert_eq!(
                c.query_row(
                    "SELECT count(*) FROM search WHERE search MATCH 'otter'",
                    [],
                    |r| r.get::<_, i64>(0)
                )?,
                1
            );
            Ok(())
        })
        .expect("own prose only");
}

#[test]
fn changing_one_occurrence_updates_its_posting_and_missing_hints_recover_after_reopen() {
    use crate::{Command, CommandStatus, Principal, commands::Registry};
    use serde_json::json;

    let (dir, vault) = setup();
    let registry = Registry::with_system_commands().expect("registry");
    let command = |vault: &Vault, name, input| {
        let out = vault
            .execute(
                &registry,
                &Principal::owner("phone"),
                &Command::new(name, input),
            )
            .expect("command runs");
        assert_eq!(
            out.status,
            CommandStatus::Executed,
            "{name}: {:?}",
            out.detail
        );
        out.output
    };
    let id = command(
        &vault,
        "event.propose",
        json!({
            "title":"Botany", "starts":"2026-01-01", "rule":"FREQ=DAILY"
        }),
    )["id"]
        .as_str()
        .expect("series")
        .to_owned();
    let bytes = crate::id::parse_id_bytes(&id).expect("series id");
    vault.commit(|tx| {
        tx.connection().execute(
            "WITH RECURSIVE days(i) AS (VALUES(0) UNION ALL SELECT i+1 FROM days WHERE i<127)
             INSERT INTO occurrence(series_id,original_start,description)
             SELECT ?1,date('2026-01-01','+'||i||' days'),CASE i WHEN 9 THEN 'shared marzipan' ELSE 'shared' END FROM days",
            [bytes]
        )?;
        Ok(())
    }).expect("128 overrides");
    let work = count_statements(
        &vault,
        &[
            "SELECT rowid,title,body,page FROM search_part",
            "INSERT INTO search_part(",
        ],
    );
    command(
        &vault,
        "event.edit_occurrence",
        json!({
            "id":id,"original_start":"2026-01-10","action":"override","description":"shared saffron"
        }),
    );
    stop_trace(&vault);
    assert_eq!(
        work.load(Ordering::Relaxed),
        2,
        "one part read and one upsert"
    );
    let postings = |v: &Vault, term: &str| {
        v.read(|c| {
            Ok(c.query_row(
                "SELECT count(*) FROM search WHERE search MATCH ?1",
                [term],
                |r| r.get::<_, i64>(0),
            )?)
        })
        .expect("postings")
    };
    assert_eq!(postings(&vault, "marzipan"), 0);
    assert_eq!(postings(&vault, "saffron"), 1);
    assert_eq!(postings(&vault, "shared"), 128);
    let deletes = count_statements(
        &vault,
        &[
            "SELECT rowid,title,body,page FROM search_part",
            "DELETE FROM search_part WHERE rowid=",
        ],
    );
    command(
        &vault,
        "event.edit_occurrence",
        json!({"id":id,"original_start":"2026-01-10","action":"restore"}),
    );
    stop_trace(&vault);
    assert_eq!(deletes.load(Ordering::Relaxed), 1);
    assert_eq!(postings(&vault, "saffron"), 0);
    assert_eq!(postings(&vault, "shared"), 127);
    drop(vault);

    // The vault committed the change and its durable debt before the index pass ran.
    let path = dir.path().join("vault.db");
    let main = rusqlite::Connection::open(&path).expect("main database");
    main.pragma_update(None, "wal_autocheckpoint", 0)
        .expect("vault owns its checkpoints");
    main.execute_batch("BEGIN IMMEDIATE").expect("transaction");
    main.execute("UPDATE occurrence SET description='thyme' WHERE series_id=?1 AND original_start='2026-01-11'", [bytes]).expect("committed edit");
    main.execute(
        "INSERT INTO search_owed(n) SELECT n FROM entity WHERE id=?1",
        [bytes],
    )
    .expect("durable debt");
    main.execute_batch("COMMIT").expect("commit");
    drop(main);
    let vault = Vault::open(&path).expect("reopen");
    assert_eq!(vault.reindex_owed().expect("drain"), 0);
    for rebuild in [false, true] {
        if rebuild {
            vault.rebuild_index().expect("rebuild");
        }
        assert_eq!(postings(&vault, "thyme"), 1);
        assert_eq!(postings(&vault, "shared"), 126);
        let sources = vault.read(|c| Ok(c.query_row(
            "SELECT sources FROM search_word WHERE entity_n=(SELECT n FROM entity WHERE id=?1) AND term='shared'",
            [bytes],|r|r.get::<_,i64>(0)
        )?)).expect("remaining sources");
        assert_eq!(sources, 126);
    }
}
