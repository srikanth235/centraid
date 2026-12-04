use centraid_search::{Principal, Search, SearchRequest, SqliteDoor};
use centraid_vault::{model::Kind, words::Words};
use rusqlite::{Connection, params};
use serde::Deserialize;

#[derive(Deserialize)]
struct Judgement {
    n: i64,
    kind: String,
    title: String,
    body: String,
    facets: String,
    context: String,
    queries: Vec<String>,
    home_query: String,
}

#[test]
fn judged_queries_across_apps_and_scripts_keep_the_answer_in_the_top_three() {
    let judgements: Vec<Judgement> =
        serde_json::from_str(include_str!("data/relevance.json")).expect("judgements");
    assert!(judgements.iter().map(|j| j.queries.len()).sum::<usize>() >= 250);
    let connection = Connection::open_in_memory().expect("database");
    connection.execute_batch("ATTACH DATABASE ':memory:' AS ix; CREATE TABLE entity(n INTEGER PRIMARY KEY,id BLOB,kind TEXT,title TEXT); CREATE TABLE edge(from_id BLOB,to_id BLOB,rel TEXT); CREATE INDEX edge_from ON edge(from_id,rel,to_id); CREATE TABLE search_owed(n INTEGER PRIMARY KEY);").expect("main schema");
    let ddl = concat!(
        include_str!("../../../contracts/migrations/index/001_index.sql"),
        "\n",
        include_str!("../../../contracts/migrations/index/002_vault_search.sql")
    )
    .replace("CREATE TABLE ", "CREATE TABLE ix.")
    .replace("CREATE VIRTUAL TABLE ", "CREATE VIRTUAL TABLE ix.")
    .replace("CREATE INDEX ", "CREATE INDEX ix.")
    .replace("CREATE VIEW ", "CREATE VIEW ix.");
    connection.execute_batch(&ddl).expect("index schema");
    for j in &judgements {
        let id = (j.n as u128).to_be_bytes();
        let kind = Kind::parse(&j.kind).expect("kind");
        let app = centraid_vault::index::app_of(kind);
        let scope = format!("k_{} a_{app} e_{}", j.kind, j.n);
        connection.execute("INSERT INTO search_entry(rowid,id,kind,app,flags,sort_at,display_title,folded_title,touched_at,summary_json,body_text,context_text,facets,scope) VALUES(?1,?2,?3,?4,0,?1,?5,?10,?1,'{}',?6,?7,?8,?9)",params![j.n,id,j.kind,app,j.title,j.body,j.context,j.facets,scope,centraid_ontology::text::fold_like_index(&j.title)]).expect("metadata");
        let indexed = centraid_ontology::text::search_text;
        connection.execute("INSERT INTO search(rowid,scope,title,facets,body,context) VALUES(?1,?2,?3,?4,?5,?6)",params![j.n,scope,indexed(&j.title),indexed(&j.facets),indexed(&j.body),indexed(&j.context)]).expect("posting");
        connection
            .execute(
                "INSERT INTO search_gram(rowid,text,kind) VALUES(?1,?2,?3)",
                params![
                    j.n,
                    centraid_ontology::text::fold_like_index(&j.title),
                    format!("k_{}|", j.kind)
                ],
            )
            .expect("title grams");
    }
    let words = Words::default();
    let door = SqliteDoor::open(&connection, &words).expect("door");
    for j in &judgements {
        let answer = door
            .query(
                &Principal::Owner,
                &SearchRequest::across(Vec::<String>::new(), &j.home_query, 3),
            )
            .expect("Home answer");
        let expected = format!("00000000-0000-0000-0000-{:012x}", j.n);
        assert!(
            answer
                .targets()
                .expect("data")
                .iter()
                .any(|t| t.id == expected),
            "Home/{}: {:?}",
            j.home_query,
            answer.targets()
        );
        for query in &j.queries {
            let answer = door
                .query(&Principal::Owner, &SearchRequest::new(&j.kind, query, 3))
                .expect("answer");
            let expected = format!("00000000-0000-0000-0000-{:012x}", j.n);
            assert!(
                answer
                    .targets()
                    .expect("data")
                    .iter()
                    .any(|t| t.id == expected),
                "{}/{query}: expected {}, got {:?}",
                j.kind,
                j.title,
                answer.targets()
            );
        }
    }
}
