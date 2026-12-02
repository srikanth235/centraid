//! A filtered title search has a fixed, finite result window even when the kind is large.

mod common;

use centraid_domain::apps::entity;
use centraid_domain::read::Args;
use common::World;
use rusqlite::{Connection, params};

#[test]
fn ten_thousand_nonmatching_notes_return_one_empty_bounded_search_page() {
    let world = World::new("title-match-bound");
    {
        let mut connection = Connection::open(world.vault.path()).expect("fixture writer");
        connection
            .pragma_update(None, "foreign_keys", "ON")
            .expect("foreign keys");
        let transaction = connection.transaction().expect("fixture transaction");
        for offset in 0..10_000_u64 {
            let id = format!("00000000-0000-7000-8000-{offset:012x}");
            let id_b = centraid_vault::id::parse_id_bytes(&id).expect("id bytes");
            transaction
                .execute(
                    "INSERT INTO entity(id, kind, title, created_at, updated_at)
                     VALUES (?1, 'note', ?2, 1773144000000, 1773144000000)",
                    params![id_b.as_slice(), format!("Archive {offset:05}")],
                )
                .expect("note entity");
            transaction
                .execute(
                    "INSERT INTO note(id, body) VALUES (?1, 'fixture body')",
                    [id_b.as_slice()],
                )
                .expect("note row");
        }
        transaction.commit().expect("fixture committed");
    }

    let reader = world.reader();
    let answer = reader
        .run(
            &entity::TITLE_MATCHES_BY_KIND_PAGE,
            &Args::new()
                .text("kind", "note")
                .text("query", "no-such-title-needle"),
        )
        .expect("one filtered page read");
    assert!(answer.rows.is_empty(), "no title contains the query");
    assert!(answer.next.is_none(), "there is no hidden page to fetch");
}
