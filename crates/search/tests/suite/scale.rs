use centraid_search::{Principal, Search, SearchRequest, SqliteDoor};
use centraid_vault::{model::Kind, words::Words};
use rusqlite::{
    Connection, params,
    trace::{TraceEvent, TraceEventCodes},
};
use std::sync::{
    Arc,
    atomic::{AtomicU64, AtomicUsize, Ordering},
};

const ENTITIES: i64 = 150_000;
const TERMS: i64 = 300_000;
const DOCUMENTS: i64 = 20_000;

fn fixture() -> Connection {
    let mut connection = Connection::open_in_memory().expect("database");
    connection
        .execute_batch(
            "ATTACH DATABASE ':memory:' AS ix;
        CREATE TABLE entity(n INTEGER PRIMARY KEY,id BLOB,kind TEXT,title TEXT);
        CREATE TABLE edge(from_id BLOB,to_id BLOB,rel TEXT);
        CREATE INDEX edge_from ON edge(from_id,rel,to_id);
        CREATE TABLE search_owed(n INTEGER PRIMARY KEY);",
        )
        .expect("source schema");
    let ddl = include_str!("../../../../contracts/migrations/index/001_index.sql")
        .replace("CREATE TABLE ", "CREATE TABLE ix.")
        .replace("CREATE VIRTUAL TABLE ", "CREATE VIRTUAL TABLE ix.")
        .replace("CREATE INDEX ", "CREATE INDEX ix.")
        .replace("CREATE VIEW ", "CREATE VIEW ix.");
    connection.execute_batch(&ddl).expect("index schema");
    let tx = connection.transaction().expect("transaction");
    {
        let mut entity = tx
            .prepare("INSERT INTO entity VALUES(?1,?2,?3,?4)")
            .expect("entity insert");
        let mut entry=tx.prepare("INSERT INTO search_entry(rowid,id,kind,app,flags,sort_at,display_title,folded_title,touched_at,summary_json,body_text,context_text,facets,scope) VALUES(?1,?2,?3,?4,32,?1,?5,lower(?5),?1,'{}',?6,'','',?7)").expect("entry insert");
        let mut fts=tx.prepare("INSERT INTO search(rowid,scope,title,facets,body,context) VALUES(?1,?2,?3,'',?4,'')").expect("fts insert");
        let mut part = tx
            .prepare(
                "INSERT INTO search_part(rowid,entity_n,ordinal,title,body) VALUES(?1,?2,0,?3,?4)",
            )
            .expect("part insert");
        let mut lexicon = tx
            .prepare("INSERT INTO search_lexicon(rowid,term,kind_mask,docs) VALUES(?1,?2,?3,1)")
            .expect("lexicon insert");
        let mut count = tx
            .prepare("INSERT INTO search_lexicon_kind(term,kind_mask,docs) VALUES(?1,?2,1)")
            .expect("counts insert");
        let mut gram = tx
            .prepare("INSERT INTO search_gram(rowid,text,kind) VALUES(?1,?2,?3)")
            .expect("gram insert");
        for n in 1..=ENTITIES {
            let kind = if n <= 90_000 {
                Kind::Photo
            } else if n <= 108_000 {
                Kind::Transaction
            } else if n <= 108_000 + DOCUMENTS {
                Kind::Document
            } else {
                Kind::Note
            };
            let id = (n as u128).to_be_bytes();
            let title = if n == ENTITIES {
                "Accommodation receipt"
            } else {
                "Archive"
            };
            let body = format!("common term{n:06} token{n:06}");
            let scope = format!(
                "k_{} a_{} e_{n}",
                kind.as_str(),
                centraid_vault::index::app_of(kind)
            );
            entity
                .execute(params![n, id, kind.as_str(), title])
                .expect("entity");
            entry
                .execute(params![
                    n,
                    id,
                    kind.as_str(),
                    centraid_vault::index::app_of(kind),
                    title,
                    if kind == Kind::Document { "" } else { &body },
                    scope
                ])
                .expect("entry");
            fts.execute(params![
                n,
                scope,
                centraid_ontology::text::search_text(title),
                if kind == Kind::Document { "" } else { &body }
            ])
            .expect("main posting");
            if kind == Kind::Document {
                part.execute(params![n, n, title, body])
                    .expect("document text");
                fts.execute(params![
                    -n,
                    scope,
                    centraid_ontology::text::search_text(title),
                    body
                ])
                .expect("document chunk");
            }
            for (offset, prefix) in [(0, "term"), (1, "token")] {
                let term = format!("{prefix}{n:06}");
                let rowid = 2 * n - offset;
                let mask = centraid_vault::index::kind_mask(kind);
                lexicon.execute(params![rowid, term, mask]).expect("word");
                count.execute(params![term, mask]).expect("kind count");
                gram.execute(params![-rowid, term, format!("k_{}|", kind.as_str())])
                    .expect("word grams");
            }
            gram.execute(params![n, title, format!("k_{}|", kind.as_str())])
                .expect("title grams");
        }
    }
    tx.commit().expect("committed");
    connection
}

#[test]
fn year_three_queries_bound_rows_statements_steps_and_deletion_work() {
    let mut connection = fixture();
    assert_eq!(
        connection
            .query_row("SELECT count(*) FROM entity", [], |r| r.get::<_, i64>(0))
            .expect("entities"),
        ENTITIES
    );
    assert_eq!(
        connection
            .query_row("SELECT count(*) FROM search_lexicon", [], |r| r
                .get::<_, i64>(0))
            .expect("terms"),
        TERMS
    );
    assert_eq!(
        connection
            .query_row("SELECT count(*) FROM search_part", [], |r| r
                .get::<_, i64>(0))
            .expect("documents"),
        DOCUMENTS
    );
    let statements = Arc::new(AtomicUsize::new(0));
    let observed = Arc::clone(&statements);
    connection
        .trace_v2(
            TraceEventCodes::SQLITE_TRACE_STMT,
            Some(move |event: TraceEvent<'_>| {
                if matches!(event,TraceEvent::Stmt(_,text) if !text.starts_with("--")) {
                    observed.fetch_add(1, Ordering::Relaxed);
                }
            }),
        )
        .expect("statement trace");
    let steps = Arc::new(AtomicU64::new(0));
    let observed = Arc::clone(&steps);
    connection
        .progress_handler(
            1,
            Some(move || {
                observed.fetch_add(1, Ordering::Relaxed);
                false
            }),
        )
        .expect("step counter");
    let words = Words::default();
    for (kind, query) in [
        ("note", "accommodation"),
        ("document", "token108001"),
        ("note", "ar"),
        ("photo", "common"),
        ("note", "no-such-needle"),
    ] {
        statements.store(0, Ordering::Relaxed);
        steps.store(0, Ordering::Relaxed);
        let door = SqliteDoor::open(&connection, &words).expect("door");
        let answer = door
            .query(&Principal::Owner, &SearchRequest::new(kind, query, 10))
            .expect("answer");
        let stats = door.stats();
        assert!(stats.identity_rows <= 200, "{query}: {stats:?}");
        assert!(stats.prose_rows <= 300, "{query}: {stats:?}");
        assert!(stats.past_rows <= 500, "{query}: {stats:?}");
        assert!(stats.reranked_rows <= 500, "{query}: {stats:?}");
        assert!(answer.targets().expect("data").len() <= 10);
        let statement_count = statements.load(Ordering::Relaxed);
        let vm_steps = steps.load(Ordering::Relaxed);
        eprintln!(
            "year-three {kind}/{query}: statements={statement_count}, steps={vm_steps}, {stats:?}"
        );
        assert!(statement_count <= 6);
        assert!(vm_steps <= centraid_search::sqlite::VM_STEP_BUDGET);
    }
    statements.store(0, Ordering::Relaxed);
    steps.store(0, Ordering::Relaxed);
    let home = SqliteDoor::open(&connection, &words)
        .expect("Home door")
        .query_each(
            &Principal::Owner,
            &centraid_search::EachRequest::new(Vec::<String>::new(), "common", 4),
        )
        .expect("Home groups");
    for kind in ["note", "photo", "transaction", "document"] {
        assert_eq!(home.iter().filter(|hit| hit.entity == kind).count(), 4);
    }
    assert_eq!(home.len(), 16);
    let home_statements = statements.load(Ordering::Relaxed);
    let home_steps = steps.load(Ordering::Relaxed);
    assert!(home_statements <= 6);
    assert!(home_steps <= centraid_search::sqlite::VM_STEP_BUDGET);
    eprintln!(
        "year-three Home: statements={home_statements}, steps={home_steps}, rows={}",
        home.len()
    );
    statements.store(0, Ordering::Relaxed);
    steps.store(0, Ordering::Relaxed);
    let candidates = words
        .candidates(
            &connection,
            "tokne108001",
            centraid_vault::index::kind_mask(Kind::Document),
        )
        .expect("trigram candidates");
    assert!(candidates.len() <= centraid_vault::words::CANDIDATE_LIMIT);
    let trigram_steps = steps.load(Ordering::Relaxed);
    assert!(trigram_steps <= centraid_search::sqlite::VM_STEP_BUDGET);
    steps.store(0, Ordering::Relaxed);
    connection
        .execute("INSERT INTO search(search,rowid,scope,title,facets,body,context) VALUES('delete',1,'k_photo a_photos e_1','archive','','common term000001 token000001','')", [])
        .expect("secure delete");
    let deletion_steps = steps.load(Ordering::Relaxed);
    assert!(
        deletion_steps < 10_000,
        "single-row deletion did {deletion_steps} VM steps"
    );
    eprintln!(
        "year-three correction: candidates={}, steps={trigram_steps}; one-row secure deletion: steps={deletion_steps}",
        candidates.len()
    );
    connection
        .progress_handler(0, None::<fn() -> bool>)
        .expect("remove counter");
    for query in ["ar", "Archive", "common"] {
        centraid_search::sqlite::install_budget(
            &mut connection,
            centraid_search::sqlite::QueryControl {
                generation: Arc::new(AtomicU64::new(1)),
                expected: 1,
                steps: centraid_search::sqlite::VM_STEP_BUDGET,
            },
        )
        .expect("production search budget");
        let door = SqliteDoor::open(&connection, &words).expect("Home door");
        let home = centraid_search::runner::load(
            &door,
            &centraid_search::runner::Job {
                channel: 1,
                run: 1,
                refresh: false,
                home: true,
                request: SearchRequest::across(vec![], query, 3),
            },
            door.indexing().expect("index state"),
        )
        .expect("complete Home search within its budget");
        for kind in ["note", "photo", "transaction", "document"] {
            assert_eq!(
                home.page
                    .rows
                    .iter()
                    .filter(|hit| hit.entity == kind)
                    .count(),
                centraid_search::runner::HOME_ROWS_PER_APP,
                "{query}/{kind}"
            );
        }
    }
    connection
        .progress_handler(0, None::<fn() -> bool>)
        .expect("remove production budget");
    for ordering in ["rank", "rowid DESC"] {
        let plan=connection.prepare(&format!("EXPLAIN QUERY PLAN SELECT rowid FROM search WHERE search MATCH ?1 ORDER BY {ordering} LIMIT 200")).expect("plan").query_map(["{scope}:k_note AND {title}:ar*"],|r|r.get::<_,String>(3)).expect("explain").collect::<rusqlite::Result<Vec<_>>>().expect("plan rows").join("\n");
        assert!(!plan.contains("TEMP B-TREE"), "{ordering}: {plan}");
    }
}

#[test]
fn direct_text_search_skips_repeated_fts_checks_over_relationship_edges() {
    let mut connection = fixture();
    connection
        .execute(
            "INSERT INTO edge SELECT source.id, target.id, 'about' \
             FROM entity source JOIN entity target \
             WHERE source.n BETWEEN 149981 AND 150000 \
               AND target.n BETWEEN 149881 AND 149980",
            [],
        )
        .expect("relationships");
    let steps = Arc::new(AtomicU64::new(0));
    let observed = Arc::clone(&steps);
    connection
        .progress_handler(
            1,
            Some(move || {
                observed.fetch_add(1, Ordering::Relaxed);
                false
            }),
        )
        .expect("step counter");
    let words = Words::default();

    steps.store(0, Ordering::Relaxed);
    let related = SqliteDoor::open(&connection, &words)
        .expect("related door")
        .query(&Principal::Owner, &SearchRequest::new("note", "common", 12))
        .expect("related results");
    assert_eq!(related.targets().expect("data").len(), 12);
    let related_steps = steps.load(Ordering::Relaxed);

    steps.store(0, Ordering::Relaxed);
    let direct = SqliteDoor::open(&connection, &words)
        .expect("direct door")
        .query(
            &Principal::Owner,
            &SearchRequest::new("note", "common", 12).direct(),
        )
        .expect("direct results");
    assert_eq!(direct.targets().expect("data").len(), 12);
    let direct_steps = steps.load(Ordering::Relaxed);

    assert!(
        direct_steps < related_steps,
        "direct search used {direct_steps} VM steps, related search used {related_steps}"
    );
}
