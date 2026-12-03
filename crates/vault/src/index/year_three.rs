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
fn count_writes(vault: &Vault, prefix: &'static str) -> Arc<AtomicUsize> {
    let writes = Arc::new(AtomicUsize::new(0));
    let observed = Arc::clone(&writes);
    vault
        .with_exclusive_connection(|c| {
            c.trace_v2(
                TraceEventCodes::SQLITE_TRACE_STMT,
                Some(move |event: TraceEvent<'_>| {
                    if matches!(event,TraceEvent::Stmt(_,sql) if sql.starts_with(prefix)) {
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
    let writes = count_writes(&vault, "INSERT INTO search_part(");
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
    let writes = count_writes(&vault, "INSERT INTO search_entry(");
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
