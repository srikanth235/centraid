use super::projection::{Entry, update_words};
use crate::{error::Result, model::Kind};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::BTreeSet;

struct Part {
    ordinal: i64,
    title: String,
    body: String,
    page: i64,
}

pub(super) fn sync(connection: &Connection, entry: &Entry, existing: bool) -> Result<()> {
    match entry.kind {
        Kind::Thread => {
            let last: i64 = connection
                .prepare_cached(
                    "SELECT coalesce(max(ordinal),-1) FROM search_part WHERE entity_n=?1",
                )?
                .query_row([entry.n], |r| r.get(0))?;
            let id = crate::id::parse_id_bytes(&entry.id)?;
            let mut stmt = connection.prepare_cached(
                "SELECT ordinal,text FROM message WHERE thread_id=?1 AND ordinal>=?2 AND role='user' ORDER BY ordinal"
            )?;
            for row in stmt.query_map(params![id, last], |r| {
                Ok(Part {
                    ordinal: r.get(0)?,
                    title: entry.title.clone(),
                    body: r.get(1)?,
                    page: 0,
                })
            })? {
                write(connection, entry, row?, existing)?;
            }
            let removed = connection.prepare_cached(
                "SELECT ordinal FROM search_part p WHERE entity_n=?1 AND ordinal>=?2 AND NOT EXISTS(SELECT 1 FROM message m WHERE m.thread_id=?3 AND m.ordinal=p.ordinal AND m.role='user')"
            )?.query_map(params![entry.n,last,id], |r| r.get(0))?.collect::<rusqlite::Result<Vec<i64>>>()?;
            for ordinal in removed {
                remove(connection, entry, ordinal)?;
            }
        }
        Kind::Document => document(connection, entry, existing)?,
        Kind::Event => event(connection, entry, existing)?,
        _ => {}
    }
    Ok(())
}

fn document(connection: &Connection, entry: &Entry, existing: bool) -> Result<()> {
    let source = super::text::cells(
        connection,
        "SELECT d.text FROM document c JOIN derivative d ON d.blob=c.blob WHERE c.id=?1 AND d.variant='text'",
        &entry.id,
    )?;
    let digest = blake3::hash(source.as_bytes());
    if existing
        && connection
            .prepare_cached("SELECT document_digest IS ?2 FROM search_entry WHERE rowid=?1")?
            .query_row(params![entry.n, digest.as_bytes()], |r| r.get::<_, bool>(0))?
    {
        return Ok(());
    }
    let mut ordinal = 0;
    let paged = source.contains('\u{000c}');
    for (page, words) in source.split('\u{000c}').enumerate() {
        let mut words = words.split_whitespace();
        loop {
            let chunk: Vec<_> = words.by_ref().take(2_000).collect();
            if chunk.is_empty() {
                break;
            }
            write(
                connection,
                entry,
                Part {
                    ordinal,
                    title: entry.title.clone(),
                    body: chunk.join(" "),
                    page: if paged { page as i64 + 1 } else { 0 },
                },
                existing,
            )?;
            ordinal += 1;
        }
    }
    if existing {
        let excess = connection
            .prepare_cached("SELECT ordinal FROM search_part WHERE entity_n=?1 AND ordinal>=?2")?
            .query_map(params![entry.n, ordinal], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for ordinal in excess {
            remove(connection, entry, ordinal)?;
        }
    }
    connection
        .prepare_cached("UPDATE search_entry SET document_digest=?2 WHERE rowid=?1")?
        .execute(params![entry.n, digest.as_bytes()])?;
    Ok(())
}

fn event(connection: &Connection, entry: &Entry, existing: bool) -> Result<()> {
    let id = crate::id::parse_id_bytes(&entry.id)?;
    // Within a series original_start has one canonical timing format. Its millisecond
    // key survives inserts, cancellations, deletion of an earlier override and rebuild.
    const ORDINAL: &str = "unixepoch(k.start)*1000+CAST(substr(k.start,21,3) AS INTEGER)";
    let hinted = existing
        && connection
            .prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM temp.centraid_index_occurrence WHERE n=?1)",
            )?
            .query_row([entry.n], |r| r.get::<_, bool>(0))?;
    let keys = if hinted {
        "SELECT original_start AS start FROM temp.centraid_index_occurrence WHERE n=?2"
    } else {
        "SELECT original_start AS start FROM occurrence WHERE series_id=?1"
    };
    let sql = format!(
        "SELECT {ORDINAL},o.title,o.description,o.url,o.conference_url,o.location, o.series_id IS NOT NULL FROM ({keys}) k
         LEFT JOIN occurrence o ON o.series_id=?1 AND o.original_start=k.start
         AND (o.title IS NOT NULL OR o.description IS NOT NULL OR o.url IS NOT NULL OR o.conference_url IS NOT NULL OR o.location IS NOT NULL)"
    );
    let mut statement = connection.prepare_cached(&sql)?;
    let mut rows = if hinted {
        statement.query(params![id, entry.n])?
    } else {
        statement.query([id])?
    };
    let mut remaining = if existing && !hinted {
        connection
            .prepare_cached("SELECT ordinal FROM search_part WHERE entity_n=?1")?
            .query_map([entry.n], |r| r.get(0))?
            .collect::<rusqlite::Result<BTreeSet<i64>>>()?
    } else {
        BTreeSet::new()
    };
    while let Some(row) = rows.next()? {
        let ordinal = row.get(0)?;
        if row.get::<_, bool>(6)? {
            let title = row
                .get::<_, Option<String>>(1)?
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| entry.title.clone());
            let body = [
                row.get::<_, Option<String>>(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");
            write(
                connection,
                entry,
                Part {
                    ordinal,
                    title,
                    body,
                    page: 0,
                },
                existing,
            )?;
            remaining.remove(&ordinal);
        } else if hinted {
            remove(connection, entry, ordinal)?;
        }
    }
    for ordinal in remaining {
        remove(connection, entry, ordinal)?;
    }
    Ok(())
}

fn remove(connection: &Connection, entry: &Entry, ordinal: i64) -> Result<()> {
    if let Some((rowid, old)) = connection
        .prepare_cached(
            "SELECT rowid,title||char(10)||body FROM search_part WHERE entity_n=?1 AND ordinal=?2",
        )?
        .query_row(params![entry.n, ordinal], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })
        .optional()?
    {
        super::erase::live(connection, -rowid)?;
        update_words(connection, entry.n, entry.kind, &old, "")?;
        connection
            .prepare_cached("DELETE FROM search_part WHERE rowid=?1")?
            .execute([rowid])?;
    }
    Ok(())
}

fn write(connection: &Connection, entry: &Entry, part: Part, existing: bool) -> Result<()> {
    let Part {
        ordinal,
        title,
        body,
        page,
    } = part;
    let mut old_terms = String::new();
    if existing
        && let Some((rowid, old_title, old_body, old_page)) = connection
            .prepare_cached(
                "SELECT rowid,title,body,page FROM search_part WHERE entity_n=?1 AND ordinal=?2",
            )?
            .query_row(params![entry.n, ordinal], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            })
            .optional()?
    {
        if old_title == title && old_body == body {
            if old_page != page {
                connection
                    .prepare_cached("UPDATE search_part SET page=?2 WHERE rowid=?1")?
                    .execute(params![rowid, page])?;
            }
            return Ok(());
        }
        super::erase::live(connection, -rowid)?;
        old_terms = format!("{old_title}\n{old_body}");
    }
    let rowid: i64 = connection.prepare_cached(
        "INSERT INTO search_part(entity_n,ordinal,title,body,page) VALUES(?1,?2,?3,?4,?5)
         ON CONFLICT(entity_n,ordinal) DO UPDATE SET title=excluded.title,body=excluded.body,page=excluded.page RETURNING rowid"
    )?.query_row(params![entry.n,ordinal,title,body,page], |r|r.get(0))?;
    let scope = if title == entry.title {
        format!("{} c_inherited", entry.scope)
    } else {
        entry.scope.clone()
    };
    let indexed = centraid_ontology::text::search_text;
    super::batch::put(
        connection,
        super::batch::Table::Live,
        -rowid,
        [
            &scope,
            &indexed(&title),
            &indexed(&entry.fields.facets),
            &indexed(&body),
            &indexed(&entry.fields.context),
        ],
    )?;
    update_words(
        connection,
        entry.n,
        entry.kind,
        &old_terms,
        &format!("{title}\n{body}"),
    )
}
