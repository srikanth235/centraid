use super::text::{self, Fields};
use crate::{error::Result, model::Kind};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::BTreeSet;

pub struct Entry {
    pub n: i64,
    pub id: String,
    pub kind: Kind,
    pub app: &'static str,
    pub flags: i64,
    pub sort_at: i64,
    pub touched_at: i64,
    pub title: String,
    pub scope: String,
    pub(super) fields: Fields,
}

pub fn app_of(kind: Kind) -> &'static str {
    match kind {
        Kind::Note | Kind::Notebook => "notes",
        Kind::Document | Kind::Folder => "docs",
        Kind::Event | Kind::Calendar => "calendar",
        Kind::Task | Kind::TaskList | Kind::TaskFilter => "reminders",
        Kind::Person | Kind::Touch | Kind::List => "people",
        Kind::Account | Kind::Transaction => "money",
        Kind::Workout => "health",
        Kind::Widget => "shared",
        Kind::Thread => "chat",
        Kind::LockerItem => "locker",
        _ => "photos",
    }
}

pub fn kind_mask(kind: Kind) -> i64 {
    1_i64 << kind as usize
}

pub fn entries_for(connection: &Connection, numbers: &[i64]) -> Result<Vec<Entry>> {
    let mut entries = Vec::new();
    for &n in numbers {
        let row = connection.prepare_cached("SELECT id,kind,title,updated_at,starred_at IS NOT NULL FROM entity WHERE n=?1 AND deleted_at IS NULL")?
            .query_row([n], |r| Ok((crate::id::get_id(r,0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,i64>(3)?,r.get::<_,bool>(4)?))).optional()?;
        let Some((id, kind, title, touched_at, starred)) = row else {
            continue;
        };
        let Some(kind) = Kind::parse(&kind).filter(|k| super::SEARCHABLE.contains(k)) else {
            continue;
        };
        let fields = text::fields(connection, &id, kind)?;
        let journal = kind == Kind::Note && !fields.date.is_empty();
        let flags = i64::from(Kind::CONTAINERS.contains(&kind))
            | (i64::from(journal) << 1)
            | (i64::from(starred) << 2)
            | (i64::from(kind == Kind::LockerItem) << 3)
            | (i64::from(kind.is_link_end() && kind != Kind::LockerItem) << 5);
        let title = if kind == Kind::Workout {
            text::workout_name(connection, &id, &title)?.unwrap_or(title)
        } else if title.trim().is_empty() {
            if kind == Kind::Note {
                text::cells(connection, "SELECT sort_title FROM note WHERE id=?1", &id)?
            } else if kind == Kind::Photo {
                super::untitled_label(connection, &id, kind)?.unwrap_or_default()
            } else if kind == Kind::Transaction {
                text::cells(
                    connection,
                    "SELECT stated_title FROM source WHERE entity_id=?1 LIMIT 1",
                    &id,
                )?
            } else {
                String::new()
            }
        } else {
            title
        };
        let title = if title.trim().is_empty() {
            centraid_ontology::strings::search::kind_label(kind.as_str()).to_owned()
        } else {
            title
        };
        let sort_at = crate::clock::parse_iso_ms(&format!("{}T00:00:00.000Z", fields.date))
            .unwrap_or(touched_at);
        let app = app_of(kind);
        let mut scope = format!("k_{} a_{app} e_{n}", kind.as_str());
        if flags & 1 != 0 {
            scope.push_str(" c_container");
        }
        if kind.is_link_end() && kind != Kind::LockerItem {
            scope.push_str(" s_mentionable");
        }
        if !journal && kind == Kind::Note {
            scope.push_str(" s_notes_main");
        }
        if journal {
            scope.push_str(" s_journal");
        }
        if let Some(year) = fields.date.get(..4) {
            scope.push_str(&format!(" y_{year}"));
        }
        let relation = match kind {
            Kind::Note => Some("about"),
            Kind::Touch => Some("with"),
            _ => None,
        };
        if let Some(relation) = relation {
            let bytes = crate::id::parse_id_bytes(&id)?;
            let mut stmt = connection.prepare_cached(
                "SELECT DISTINCT e.kind,e.n FROM edge l JOIN entity e ON e.id=l.to_id
                 WHERE l.from_id=?1 AND l.rel=?2 AND e.kind<>'locker_item' ORDER BY e.kind,e.n",
            )?;
            for target in stmt.query_map(params![bytes, relation], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            })? {
                let (kind, n) = target?;
                scope.push_str(&format!(" x_{kind} r_{n}"));
            }
        }
        entries.push(Entry {
            n,
            id,
            kind,
            app,
            flags,
            sort_at,
            touched_at,
            title,
            scope,
            fields,
        });
    }
    Ok(entries)
}

fn indexed(text: &str) -> String {
    centraid_ontology::text::search_text(text)
}

pub(super) fn write(connection: &Connection, entry: &Entry) -> Result<()> {
    let Entry {
        n,
        id,
        kind,
        app,
        flags,
        sort_at,
        touched_at,
        title,
        scope,
        fields,
    } = entry;
    let bytes = crate::id::parse_id_bytes(id)?;
    let same_fields = connection.prepare_cached(
        "SELECT scope=?2 AND display_title=?3 AND facets=?4 AND context_text=?5 AND body_text=?6
         FROM search_entry WHERE rowid=?1"
    )?.query_row(params![n,scope,title,fields.facets,fields.context,fields.body], |r| r.get::<_,bool>(0))
        .optional()?.unwrap_or(false);
    let unchanged = same_fields && (*kind != Kind::Thread || connection.prepare_cached(
        "SELECT NOT EXISTS(
             SELECT 1 FROM search_part p
              WHERE p.entity_n=?1 AND p.ordinal=(SELECT max(ordinal) FROM search_part WHERE entity_n=?1)
                AND NOT EXISTS(SELECT 1 FROM message m WHERE m.thread_id=?2 AND m.ordinal=p.ordinal AND m.role='user' AND m.text=p.body)
         )"
    )?.query_row(params![n,bytes], |r| r.get::<_,bool>(0))?);
    if unchanged {
        connection
            .prepare_cached(
                "UPDATE search_entry SET flags=?2,sort_at=?3,touched_at=?4,summary_json=?5 WHERE rowid=?1",
            )?
            .execute(params![n, flags, sort_at, touched_at, fields.summary.to_string()])?;
        return super::parts::sync(connection, entry, true);
    }
    forget_parts(connection, *n)?;
    forget_words(connection, *n)?;
    super::erase::live(connection, *n)?;
    super::erase::title(connection, *n)?;
    connection.prepare_cached(
        "INSERT INTO search_entry(rowid,id,kind,app,flags,sort_at,display_title,summary_json,body_text,context_text,facets,scope,touched_at,folded_title)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)
         ON CONFLICT(rowid) DO UPDATE SET id=excluded.id,kind=excluded.kind,app=excluded.app,
         flags=excluded.flags,sort_at=excluded.sort_at,display_title=excluded.display_title,summary_json=excluded.summary_json,
         body_text=excluded.body_text,context_text=excluded.context_text,facets=excluded.facets,scope=excluded.scope,
         touched_at=excluded.touched_at,folded_title=excluded.folded_title,document_digest=NULL"
    )?.execute(params![
        n, bytes, kind.as_str(), app, flags, sort_at, title, fields.summary.to_string(),
        fields.body, fields.context, fields.facets, scope, touched_at, centraid_ontology::text::fold_like_index(title)
    ])?;
    super::batch::put(
        connection,
        super::batch::Table::Live,
        *n,
        [
            scope,
            &indexed(title),
            &indexed(&fields.facets),
            &indexed(&fields.body),
            &indexed(&fields.context),
        ],
    )?;
    super::batch::put(
        connection,
        super::batch::Table::Gram,
        *n,
        [
            &centraid_ontology::text::fold_like_index(title),
            &format!("k_{}|", kind.as_str()),
            "",
            "",
            "",
        ],
    )?;
    update_words(
        connection,
        *n,
        *kind,
        "",
        &[
            title.as_str(),
            fields.facets.as_str(),
            fields.body.as_str(),
            fields.context.as_str(),
        ]
        .join("\n"),
    )?;
    super::parts::sync(connection, entry, false)
}

pub(super) fn forget_parts(connection: &Connection, n: i64) -> Result<()> {
    let rows = connection
        .prepare_cached("SELECT rowid FROM search_part WHERE entity_n=?1")?
        .query_map([n], |r| r.get::<_, i64>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for row in rows {
        super::erase::live(connection, -row)?;
    }
    connection
        .prepare_cached("DELETE FROM search_part WHERE entity_n=?1")?
        .execute([n])?;
    Ok(())
}

fn refresh_word(connection: &Connection, term: &str) -> Result<()> {
    let (docs,mask):(i64,i64)=connection.prepare_cached("SELECT coalesce(sum(docs),0),coalesce(sum(kind_mask),0) FROM search_lexicon_kind WHERE term=?1")?.query_row([term],|r|Ok((r.get(0)?,r.get(1)?)))?;
    let old_mask = connection
        .prepare_cached("SELECT kind_mask FROM search_lexicon WHERE term=?1")?
        .query_row([term], |r| r.get::<_, i64>(0))
        .optional()?
        .unwrap_or(0);
    let old_kinds = super::SEARCHABLE
        .iter()
        .filter(|k| kind_mask(**k) & old_mask != 0)
        .map(|k| format!("k_{}|", k.as_str()))
        .collect::<Vec<_>>()
        .join(" ");
    connection.prepare_cached("INSERT OR IGNORE INTO temp.centraid_index_fts_delete(tab,rowid,c0,c1) SELECT 2,-rowid,term,?5 FROM search_lexicon l WHERE term=?1 AND (?2=0 OR ?3<>?4) AND ?3<>0 AND NOT EXISTS(SELECT 1 FROM temp.centraid_index_fts_insert q WHERE q.tab=2 AND q.rowid=-l.rowid)")?.execute(params![term,docs,old_mask,mask,old_kinds])?;
    connection.prepare_cached("DELETE FROM temp.centraid_index_fts_insert WHERE tab=2 AND rowid=(SELECT -rowid FROM search_lexicon WHERE term=?1) AND (?2=0 OR ?3<>?4)")?.execute(params![term,docs,old_mask,mask])?;
    connection
        .prepare_cached("DELETE FROM search_lexicon WHERE term=?1 AND ?2=0")?
        .execute(params![term, docs])?;
    connection.prepare_cached("INSERT INTO search_lexicon(term,kind_mask,docs) SELECT ?1,?2,?3 WHERE ?3>0 ON CONFLICT(term) DO UPDATE SET kind_mask=excluded.kind_mask,docs=excluded.docs")?.execute(params![term,mask,docs])?;
    let kinds = super::SEARCHABLE
        .iter()
        .filter(|k| kind_mask(**k) & mask != 0)
        .map(|k| format!("k_{}|", k.as_str()))
        .collect::<Vec<_>>()
        .join(" ");
    connection.prepare_cached("INSERT INTO temp.centraid_index_fts_insert(tab,rowid,c0,c1) SELECT 2,-rowid,term,?2 FROM search_lexicon WHERE term=?1 AND ?3<>?4 ON CONFLICT(tab,rowid) DO UPDATE SET c0=excluded.c0,c1=excluded.c1")?.execute(params![term,kinds,old_mask,mask])?;
    Ok(())
}

pub(super) fn update_words(
    connection: &Connection,
    n: i64,
    kind: Kind,
    old: &str,
    new: &str,
) -> Result<()> {
    let terms = |text| {
        centraid_ontology::text::search_index_words(text)
            .into_iter()
            .collect::<BTreeSet<_>>()
    };
    let (old, new) = (terms(old), terms(new));
    let mask = kind_mask(kind);
    for word in old.difference(&new) {
        let removed = connection
            .prepare_cached("DELETE FROM search_word WHERE entity_n=?1 AND term=?2 AND sources=1")?
            .execute(params![n, word])?;
        if removed == 0 {
            connection
                .prepare_cached(
                    "UPDATE search_word SET sources=sources-1 WHERE entity_n=?1 AND term=?2",
                )?
                .execute(params![n, word])?;
        } else {
            connection
                .prepare_cached(
                    "UPDATE search_lexicon_kind SET docs=docs-1 WHERE term=?1 AND kind_mask=?2",
                )?
                .execute(params![word, mask])?;
            connection
                .prepare_cached(
                    "DELETE FROM search_lexicon_kind WHERE term=?1 AND kind_mask=?2 AND docs=0",
                )?
                .execute(params![word, mask])?;
            refresh_word(connection, word)?;
        }
    }
    for word in new.difference(&old) {
        let sources: i64 = connection
            .prepare_cached(
                "INSERT INTO search_word(entity_n,term,kind_mask) VALUES(?1,?2,?3)
             ON CONFLICT(entity_n,term) DO UPDATE SET sources=sources+1 RETURNING sources",
            )?
            .query_row(params![n, word, mask], |r| r.get(0))?;
        if sources == 1 {
            connection.prepare_cached("INSERT INTO search_lexicon_kind(term,kind_mask,docs) VALUES(?1,?2,1) ON CONFLICT(term,kind_mask) DO UPDATE SET docs=docs+1")?.execute(params![word,mask])?;
            refresh_word(connection, word)?;
        }
    }
    Ok(())
}

pub(super) fn forget_words(connection: &Connection, n: i64) -> Result<()> {
    if !connection
        .prepare_cached("SELECT 1 FROM search_word WHERE entity_n=?1")?
        .exists([n])?
    {
        return Ok(());
    }
    connection.execute_batch("CREATE TEMP TABLE IF NOT EXISTS centraid_index_word_delta(term TEXT PRIMARY KEY,old_mask INTEGER NOT NULL,new_mask INTEGER NOT NULL DEFAULT 0,docs INTEGER NOT NULL DEFAULT 0) WITHOUT ROWID; DELETE FROM centraid_index_word_delta;")?;
    connection.prepare_cached("INSERT INTO centraid_index_word_delta(term,old_mask) SELECT w.term,l.kind_mask FROM search_word w CROSS JOIN search_lexicon l ON l.term=w.term WHERE w.entity_n=?1")?.execute([n])?;
    connection.prepare_cached("UPDATE search_lexicon_kind SET docs=docs-1 WHERE (term,kind_mask) IN (SELECT term,kind_mask FROM search_word WHERE entity_n=?1)")?.execute([n])?;
    connection.execute("DELETE FROM search_lexicon_kind WHERE docs=0 AND term IN(SELECT term FROM centraid_index_word_delta)",[])?;
    connection.execute("UPDATE centraid_index_word_delta SET docs=(SELECT coalesce(sum(docs),0) FROM search_lexicon_kind k WHERE k.term=centraid_index_word_delta.term),new_mask=(SELECT coalesce(sum(kind_mask),0) FROM search_lexicon_kind k WHERE k.term=centraid_index_word_delta.term)",[])?;
    // Drive each lookup from the affected words. SQLite can otherwise scan the whole
    // lexicon and probe the pending FTS changes for every unrelated term.
    let kind_rows = super::SEARCHABLE
        .iter()
        .map(|k| format!("({},'k_{}|')", kind_mask(*k), k.as_str()))
        .collect::<Vec<_>>()
        .join(",");
    connection.execute(&format!("WITH kinds(mask,token) AS(VALUES {kind_rows}) INSERT OR IGNORE INTO temp.centraid_index_fts_delete(tab,rowid,c0,c1) SELECT 2,-l.rowid,l.term,(SELECT group_concat(token,' ') FROM kinds WHERE mask & d.old_mask != 0) FROM centraid_index_word_delta d CROSS JOIN search_lexicon l ON l.term=d.term WHERE (d.docs=0 OR d.old_mask<>d.new_mask) AND NOT EXISTS(SELECT 1 FROM temp.centraid_index_fts_insert q WHERE q.tab=2 AND q.rowid=-l.rowid)"),[])?;
    connection.execute("DELETE FROM temp.centraid_index_fts_insert WHERE tab=2 AND rowid IN(SELECT -l.rowid FROM centraid_index_word_delta d CROSS JOIN search_lexicon l ON l.term=d.term WHERE d.docs=0 OR d.old_mask<>d.new_mask)",[])?;
    // Even an IN subquery can scan every lexicon row when index statistics are stale.
    // Apply the small delta through unique keys, without copying the words into a Rust buffer.
    {
        let mut changes = connection
            .prepare_cached("SELECT term,docs,new_mask FROM centraid_index_word_delta")?;
        let mut delete = connection.prepare_cached("DELETE FROM search_lexicon WHERE term=?1")?;
        let mut update = connection
            .prepare_cached("UPDATE search_lexicon SET docs=?2,kind_mask=?3 WHERE term=?1")?;
        let mut rows = changes.query([])?;
        while let Some(row) = rows.next()? {
            let term = rusqlite::types::ToSqlOutput::Borrowed(row.get_ref(0)?);
            let docs: i64 = row.get(1)?;
            if docs == 0 {
                delete.execute([term])?;
            } else {
                update.execute(params![term, docs, row.get::<_, i64>(2)?])?;
            }
        }
    }
    connection.execute(&format!("WITH kinds(mask,token) AS(VALUES {kind_rows}) INSERT INTO temp.centraid_index_fts_insert(tab,rowid,c0,c1) SELECT 2,-l.rowid,l.term,(SELECT group_concat(token,' ') FROM kinds WHERE mask & d.new_mask != 0) FROM centraid_index_word_delta d CROSS JOIN search_lexicon l ON l.term=d.term WHERE d.old_mask<>d.new_mask ON CONFLICT(tab,rowid) DO UPDATE SET c0=excluded.c0,c1=excluded.c1"),[])?;
    connection
        .prepare_cached("DELETE FROM search_word WHERE entity_n=?1")?
        .execute([n])?;
    connection.execute("DELETE FROM centraid_index_word_delta", [])?;
    Ok(())
}

pub(super) fn seed_catalog(connection: &Connection) -> Result<()> {
    for (index, (code, title)) in centraid_ontology::strings::search::HEALTH_METRICS
        .iter()
        .enumerate()
    {
        // Derived catalogue rows occupy a namespace above member entity rowids (#1244).
        let n = (1_i64 << 62) + index as i64;
        let id = format!("ffffffff-ffff-7fff-8000-{index:012x}");
        let entry = Entry {
            n,
            id,
            kind: Kind::Workout,
            app: "health",
            flags: 16,
            sort_at: 0,
            touched_at: 0,
            title: (*title).to_owned(),
            scope: format!("a_health k_metric e_{n}"),
            fields: Fields {
                summary: serde_json::json!({"metric":code}),
                ..Fields::default()
            },
        };
        write(connection, &entry)?;
        connection
            .prepare_cached("UPDATE search_entry SET kind='metric' WHERE rowid=?1")?
            .execute([n])?;
    }
    Ok(())
}
