use super::batch::{self, Table};
use crate::error::Result;
use rusqlite::{Connection, OptionalExtension};

pub(super) fn live(connection: &Connection, rowid: i64) -> Result<()> {
    let row = if rowid > 0 {
        connection.prepare_cached("SELECT scope,display_title,facets,body_text,context_text FROM search_entry WHERE rowid=?1")?.query_row([rowid],fields).optional()?
    } else {
        connection.prepare_cached("SELECT s.scope||CASE WHEN p.title=s.display_title THEN ' c_inherited' ELSE '' END,p.title,s.facets,p.body,s.context_text FROM search_part p JOIN search_entry s ON s.rowid=p.entity_n WHERE p.rowid=-?1")?.query_row([rowid],fields).optional()?
    };
    let indexed = centraid_ontology::text::search_text;
    let values = row.map(|[scope, title, facets, body, context]| {
        [
            scope,
            indexed(&title),
            indexed(&facets),
            indexed(&body),
            indexed(&context),
        ]
    });
    batch::erase(connection, Table::Live, rowid, values.as_ref().map(borrow))?;
    Ok(())
}
fn fields(row: &rusqlite::Row<'_>) -> rusqlite::Result<[String; 5]> {
    Ok([
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
    ])
}
pub(super) fn title(connection: &Connection, n: i64) -> Result<()> {
    let row = connection
        .prepare_cached("SELECT display_title,kind FROM search_entry WHERE rowid=?1")?
        .query_row([n], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })
        .optional()?;
    let values = row.map(|(title, kind)| {
        [
            centraid_ontology::text::fold_like_index(&title),
            format!("k_{}", if kind == "metric" { "workout" } else { &kind }),
            String::new(),
            String::new(),
            String::new(),
        ]
    });
    batch::erase(connection, Table::Gram, n, values.as_ref().map(borrow))?;
    Ok(())
}
pub(super) fn past(connection: &Connection, rowid: i64) -> Result<()> {
    let row = connection
        .prepare_cached("SELECT scope,title,facets,body FROM search_past_doc WHERE rowid=?1")?
        .query_row([rowid], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })
        .optional()?;
    let indexed = centraid_ontology::text::search_text;
    let values = row.map(|(scope, title, facets, body)| {
        [
            scope,
            indexed(&title),
            indexed(&facets),
            indexed(&body),
            String::new(),
        ]
    });
    batch::erase(connection, Table::Past, rowid, values.as_ref().map(borrow))?;
    Ok(())
}

fn borrow(values: &[String; 5]) -> [&str; 5] {
    [&values[0], &values[1], &values[2], &values[3], &values[4]]
}
