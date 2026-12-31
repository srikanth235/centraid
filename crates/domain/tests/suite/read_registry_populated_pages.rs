//! Populated production reads must serve bounded, complete keyset pages across app domains.
//! The shared named year-three corpus supplies realistic hot rows. Additional valid scoped rows
//! cross more page boundaries where app-level filters could otherwise leave a one-page example.
//! Every registered PagedList declaration is compared to an independent full SQL walk.

use crate::common;

use centraid_domain::apps::{
    calendar, chat, docs, entity, health, locker, money, notes, people, photos, reminders, shared,
};
use centraid_domain::read::door::Bound;
use centraid_domain::read::{Args, Read, ReadDecl, Reader, Shape};
use common::{World, Year3Shape};
use rusqlite::types::Value;
use rusqlite::{Connection, OpenFlags};
use serde_json::json;
use std::collections::BTreeSet;

fn walk_ids<R: 'static>(
    reader: &Reader,
    read: &Read<R>,
    args: Args,
    expected: usize,
    id_of: impl Fn(&R) -> String,
) -> (Vec<String>, usize) {
    let page_limit = expected.div_ceil(read.decl.bound).max(1);
    let mut ids = Vec::with_capacity(expected);
    let mut unique_ids = BTreeSet::new();
    let mut cursors = BTreeSet::new();
    let mut after = None;
    let mut pages = 0;
    loop {
        let asked = after
            .as_ref()
            .map_or_else(|| args.clone(), |cursor| args.clone().after(cursor));
        let page = reader
            .run(read, &asked)
            .unwrap_or_else(|error| panic!("{}: {error}", read.decl.name));
        assert!(
            page.rows.len() <= read.decl.bound,
            "{} returned more than its declared page bound",
            read.decl.name
        );
        for row in &page.rows {
            let id = id_of(row);
            assert!(
                unique_ids.insert(id.clone()),
                "{} repeated row {id} before the walk ended",
                read.decl.name
            );
            ids.push(id);
        }
        pages += 1;
        after = page.next;
        if let Some(cursor) = &after {
            assert!(
                cursors.insert(cursor.clone()),
                "{} repeated a continuation cursor",
                read.decl.name
            );
            assert!(
                pages < page_limit,
                "{} returned more pages than its exact fixture row count allows",
                read.decl.name
            );
        } else {
            break;
        }
    }
    assert_eq!(
        ids.len(),
        expected,
        "{} covers the expected corpus",
        read.decl.name
    );
    assert_eq!(
        ids.iter().collect::<BTreeSet<_>>().len(),
        expected,
        "{} returns no row twice across pages",
        read.decl.name
    );
    assert_eq!(pages, page_limit, "{} page count", read.decl.name);
    (ids, pages)
}

fn cell_values(row: &rusqlite::Row<'_>) -> rusqlite::Result<Vec<Value>> {
    (0..row.as_ref().column_count())
        .map(|index| row.get(index))
        .collect()
}

fn id_for(world: &World, kind: &str) -> String {
    world
        .vault
        .read(|connection| {
            Ok(connection.query_row(
                "SELECT id FROM entity WHERE kind = ?1 AND deleted_at IS NULL ORDER BY id LIMIT 1",
                [kind],
                |row| centraid_vault::id::get_id(row, 0),
            )?)
        })
        .unwrap_or_else(|error| panic!("fixture has no live {kind}: {error}"))
}

fn id_at(world: &World, kind: &str, offset: usize) -> String {
    world
        .vault
        .read(|connection| {
            Ok(connection.query_row(
                "SELECT id FROM entity WHERE kind = ?1 AND deleted_at IS NULL ORDER BY id LIMIT 1 OFFSET ?2",
                (kind, offset as i64),
                |row| centraid_vault::id::get_id(row, 0),
            )?)
        })
        .unwrap_or_else(|error| panic!("fixture has no live {kind} at {offset}: {error}"))
}

fn seed_scoped_page_boundaries(
    world: &World,
    folder: &str,
    notebook: &str,
    people_list: &str,
    task_list: &str,
    album: &str,
) -> Vec<String> {
    // Exercise list-specific keysets beyond one page, not just broad library reads. The document
    // rows use the same valid schema-level setup as the year-three corpus; the test measures
    // read pagination and does not claim to exercise content-store writes.
    let path = world.vault.path();
    let connection = Connection::open(path).expect("open fixture writer for scoped documents");
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .expect("keep fixture foreign keys enabled");
    let tx = connection
        .unchecked_transaction()
        .expect("begin scoped document fixture rows");
    let folder_b = centraid_vault::id::parse_id_bytes(folder).expect("folder id");
    for index in 0..55 {
        let id = format!("02000000-0000-7000-8000-{index:012x}");
        let id_b = centraid_vault::id::parse_id_bytes(&id).expect("document id");
        let title = format!("Scoped document {index:02}");
        let timestamp =
            centraid_vault::clock::parse_iso_ms(&format!("2026-04-01T00:00:{index:02}.000Z"))
                .expect("iso");
        tx.execute(
            "INSERT INTO entity (id, kind, title, parent_id, parent_kind, created_at, updated_at, starred_at) \
             VALUES (?1, 'document', ?2, ?3, 'folder', ?4, ?4, ?4)",
            rusqlite::params![id_b.as_slice(), title, folder_b.as_slice(), timestamp],
        )
        .expect("valid scoped document entity");
        let expires_on = (index < 10).then_some("2028-06-15");
        tx.execute(
            "INSERT INTO document (id, blob, media_type, expires_on) VALUES (?1, ?2, 'application/pdf', ?3)",
            rusqlite::params![id_b.as_slice(), [0xaa_u8; 32].as_slice(), expires_on],
        )
        .expect("valid scoped document content reference");
    }
    tx.commit().expect("commit scoped document fixture rows");

    let mut scoped_notes = Vec::new();
    let mut bills = Vec::new();
    for index in 0..55 {
        let note = world.made(
            "note.add",
            json!({ "title": format!("Scoped note {index:02}"),
                    "body": "bounded audit note", "notebook_id": notebook }),
        );
        world.ok("tag.add", json!({ "id": note, "label": "audit-pages" }));
        scoped_notes.push(note);

        bills.push(world.made(
            "task.add",
            json!({ "title": format!("Scoped list task {index:02}"),
                    "parent_id": task_list }),
        ));
    }

    let people = world
        .vault
        .read(|connection| {
            let mut statement = connection.prepare(
                "SELECT id FROM entity WHERE kind = 'person' AND deleted_at IS NULL ORDER BY id LIMIT 60",
            )?;
            Ok(statement
                .query_map([], |row| centraid_vault::id::get_id(row, 0))?
                .collect::<rusqlite::Result<Vec<_>>>()?)
        })
        .expect("read fixture people through the founded vault");
    for (note, person) in scoped_notes.iter().zip(&people) {
        world.ok(
            "edge.add",
            json!({ "from": note, "rel": "about", "to": person }),
        );
    }
    for person in people.into_iter().skip(1) {
        world.ok(
            "edge.add",
            json!({ "from": people_list, "rel": "contains", "to": person }),
        );
    }

    let photos = world
        .vault
        .read(|connection| {
            let mut statement = connection.prepare(
                "SELECT id FROM entity WHERE kind = 'photo' AND deleted_at IS NULL ORDER BY id LIMIT 60",
            )?;
            Ok(statement
                .query_map([], |row| centraid_vault::id::get_id(row, 0))?
                .collect::<rusqlite::Result<Vec<_>>>()?)
        })
        .expect("read fixture photos through the founded vault");
    for photo in photos.into_iter().skip(1) {
        world.ok(
            "edge.add",
            json!({ "from": album, "rel": "contains", "to": photo }),
        );
    }
    bills
}

// Bind each detail read to a live parent after the audit has trashed part of the corpus.
fn seed_health_rows(world: &World) {
    world.ok("workout.add",json!({"id":world.vault.ids().next(),"starts":"2026-06-10T11:00:00Z","ends":"2026-06-10T12:00:00Z","exercises":[{"name":"Audit press","muscle":"Chest","rest_s":90,"sets":[{"reps":8,"done":true}]}]}));
    world.ok("workout.add",json!({"id":world.vault.ids().next(),"starts":"2026-06-15T11:00:00Z","exercises":[{"name":"Audit press","muscle":"Chest","rest_s":90,"sets":[{"done":false}]}]}));
    world.ok("medicine.add",json!({"id":world.vault.ids().next(),"title":"Audit tablets","plan":{"starts_on":"2026-01-01","dose":"1 tablet","rule":"FREQ=DAILY","times":["08:00"]}}));
    world.ok("cycle_day.add",json!({"id":world.vault.ids().next(),"day":"2026-06-15","bleeding":"light","note":"Audit marker"}));
    for day in ["2026-06-14", "2026-06-15"] {
        world.ok("food_entry.add", json!({"id":world.vault.ids().next(),"day":day,"meal":"lunch","title":"Audit rice","amount":"1 bowl","kcal":200}));
    }
    world.ok("water.add", json!({"id":world.vault.ids().next(),"at":"2026-06-15T11:00:00Z","offset_min":0,"size":"glass"}));
}

fn seed_detail_rows(world: &World) {
    let person = id_for(world, "person");
    let document = id_for(world, "document");
    let note = id_for(world, "note");
    let task = id_for(world, "task");
    world.ok(
        "edge.add",
        json!({"from":person,"rel":"attached","to":document}),
    );
    world.ok(
        "edge.add",
        json!({"from":document,"rel":"about","to":person}),
    );
    world.ok(
        "person.add_relationship",
        json!({"id":person,"name":"Audit colleague","kind":"report"}),
    );
    world.ok("tag.add", json!({"id":task,"label":"Audit checklist"}));
    world.ok("task.add", json!({"parent_id":task,"title":"Audit child"}));
    world.ok("note.edit", json!({"id":note,"body":"Audit revision"}));
    // This read-only corpus has no file store. Reuse its registered document blob
    // and cross a page boundary with tied positions to test the asset ID cursor.
    let conn = Connection::open(world.vault.path()).expect("open asset fixture writer");
    conn.pragma_update(None, "foreign_keys", "ON")
        .expect("foreign keys");
    let note_id = centraid_vault::id::parse_id_bytes(&note).expect("note id");
    let tx = conn.unchecked_transaction().expect("asset fixture");
    for index in 0..55 {
        let id = format!("03000000-0000-7000-8000-{index:012x}");
        let id = centraid_vault::id::parse_id_bytes(&id).expect("asset id");
        tx.execute(
            "INSERT INTO note_asset (id, note_id, blob, name, media_type, position)
             VALUES (?1, ?2, ?3, ?4, 'application/pdf', 1)",
            rusqlite::params![
                id.as_slice(),
                note_id.as_slice(),
                [0xaa_u8; 32].as_slice(),
                format!("Audit {index}.pdf")
            ],
        )
        .expect("note attachment");
    }
    tx.commit().expect("commit note attachments");
}

fn parameter_value(
    world: &World,
    ids: &common::Year3Ids,
    decl: &ReadDecl,
    name: &str,
    ty: centraid_domain::read::ParamTy,
) -> Bound {
    use centraid_domain::read::ParamTy;
    match ty {
        ParamTy::Day => Bound::Text(
            match name {
                "from_day" => "2026-03-01",
                "to_day" => "2026-06-30",
                "prev" => "2026-06-14",
                "next" | "tomorrow" => "2026-06-16",
                _ => "2026-06-15",
            }
            .to_owned(),
        ),
        ParamTy::Hash => Bound::Blob(vec![0; 32]),
        ParamTy::Real => Bound::RealBits(1_f64.to_bits()),
        ParamTy::Int => Bound::Int(match name {
            "first" if decl.name.starts_with("chat.") => 0,
            "before" if decl.name.starts_with("chat.") => i64::MAX,
            "year" => 2026,
            "now" => centraid_vault::clock::parse_iso_ms("2026-06-15T12:00:00.000Z").expect("now"),
            "days" => 90,
            "pending_only" | "uncategorized_only" | "transfers_only" | "starred_only"
            | "codes_only" | "offset_min" => 0,
            "from_iso" | "from" => {
                centraid_vault::clock::parse_iso_ms("2025-01-01T00:00:00.000Z").expect("from_iso")
            }
            "from_ms" => {
                centraid_vault::clock::parse_iso_ms("2020-01-01T00:00:00.000Z").expect("from_ms")
            }
            "to_ms" => {
                centraid_vault::clock::parse_iso_ms("2035-01-01T00:00:00.000Z").expect("to_ms")
            }
            "to_iso" | "to" => {
                centraid_vault::clock::parse_iso_ms("2027-01-01T00:00:00.000Z").expect("to_iso")
            }
            _ => 1,
        }),
        ParamTy::Id => {
            let entity_kind = match name {
                "thread_id" => Some("thread"),
                "person" => Some("person"),
                "folder" | "home" => Some("folder"),
                "notebook" => Some("notebook"),
                "list_id" => Some("task_list"),
                "list" if decl.name.starts_with("reminders.") => Some("task_list"),
                "list" => Some("list"),
                "task_id" => Some("task"),
                "series_id" => Some("event"),
                "account" => Some("account"),
                "txn" => Some("transaction"),
                "album" => Some("album"),
                "place" => Some("place"),
                "tag" => Some("tag"),
                "source" | "destination" | "category" => Some("category"),
                "id" if decl.name == "money.goal_entries" => Some("goal"),
                "id" if decl.name == "photos.photo_albums" => Some("photo"),
                "id" if matches!(
                    decl.name,
                    "notes.note_tags" | "notes.assets" | "entity.earlier_versions"
                ) =>
                {
                    Some("note")
                }
                "id" if decl.name == "entity.people_on" => Some("document"),
                "id" if decl.name == "entity.attachments" => Some("person"),
                "id" if decl.name == "locker.item_tags" => Some("locker_item"),
                _ => None,
            };
            if name == "person"
                && matches!(
                    decl.name,
                    "health.readings_by_metric" | "health.latest_reading"
                )
            {
                Bound::Text(ids.reading_person.clone())
            } else if name == "tag" && decl.name == "tags.wearers" {
                Bound::Text(
                    world
                        .vault
                        .read(|connection| {
                            Ok(connection.query_row(
                                "SELECT id FROM entity WHERE kind = 'tag' AND title = 'audit-pages'",
                                [],
                                |row| centraid_vault::id::get_id(row, 0),
                            )?)
                        })
                        .expect("a seeded overflow note tag"),
                )
            } else if decl.name == "shared.trashed_with" {
                Bound::Text(
                    world
                        .vault
                        .read(|connection| {
                            Ok(connection.query_row(
                                "SELECT id FROM entity WHERE title = 'Audit trashed shelf'",
                                [],
                                |row| centraid_vault::id::get_id(row, 0),
                            )?)
                        })
                        .expect("a trashed folder of folders"),
                )
            } else if decl.name == "people.touch_by_id" {
                Bound::Text(
                    world
                        .vault
                        .read(|connection| {
                            Ok(connection.query_row(
                                "SELECT x.from_id FROM edge x JOIN entity e ON e.id = x.from_id
                                  WHERE x.rel = 'with' AND e.kind = 'touch' AND e.deleted_at IS NULL
                                  GROUP BY x.from_id ORDER BY COUNT(*) DESC LIMIT 1",
                                [],
                                |row| centraid_vault::id::get_id(row, 0),
                            )?)
                        })
                        .expect("a touch with more people than a page"),
                )
            } else if name == "series_id" {
                Bound::Text(
                    world
                        .vault
                        .read(|connection| {
                            Ok(connection.query_row(
                                "SELECT id FROM entity WHERE title = 'Audit recurring event'",
                                [],
                                |row| centraid_vault::id::get_id(row, 0),
                            )?)
                        })
                        .expect("a seeded recurring event"),
                )
            } else if name == "source" {
                Bound::Text(id_at(world, "category", 0))
            } else if name == "destination" {
                Bound::Text(id_at(world, "category", 1))
            } else if let Some(kind) = entity_kind {
                Bound::Text(id_for(world, kind))
            } else {
                Bound::Text(id_for(world, "person"))
            }
        }
        ParamTy::OptId
            if name == "account_id" && decl.name == "money.account_activity_filtered" =>
        {
            Bound::Text(id_for(world, "account"))
        }
        ParamTy::OptId
            if name == "h1"
                && matches!(
                    decl.name,
                    "reminders.task_marks" | "reminders.list_subtasks"
                ) =>
        {
            Bound::Text(id_for(world, "task"))
        }
        ParamTy::OptId if name == "h1" && decl.name == "reminder_filters.picks" => {
            Bound::Text(id_for(world, "task_filter"))
        }
        ParamTy::OptId if decl.name == "money.report_category" && name == "category" => {
            Bound::Text(id_for(world, "category"))
        }
        ParamTy::OptId if decl.name == "photos.selection_people" && name == "i0" => {
            Bound::Text(id_at(world, "photo", 1))
        }
        ParamTy::OptId if decl.name == "photos.selection_people" && name == "i1" => {
            Bound::Text(id_at(world, "photo", 2))
        }
        ParamTy::OptId => Bound::Text(String::new()),
        ParamTy::Ids => Bound::Blob(Vec::new()),
        ParamTy::Text => {
            let value = match name {
                "day_end" => "2026-06-16T00:00:00.000Z".to_owned(),
                "now_text" => "2026-06-15T12:00".to_owned(),
                "now_utc" => "2026-06-15T12:00:00.000Z".to_owned(),
                "month" => "2026-06".to_owned(),
                "currency" => "USD".to_owned(),
                "kind" if decl.name.contains("container_matches") => "folder".to_owned(),
                "kind" if decl.name == "entity.in_home" => "document".to_owned(),
                "kind" if decl.name == "tags.wearers" => "note".to_owned(),
                "kind" if decl.name.contains("containers_by_kind") => "folder".to_owned(),
                "member" => "document".to_owned(),
                "rel" if decl.name == "entity.people_on" => "about".to_owned(),
                "kind" if decl.name == "people.labels" => "touch_kind".to_owned(),
                "kind" if decl.name.starts_with("locker.") => "login".to_owned(),
                "kind" => "person".to_owned(),
                "query" if decl.name.starts_with("health.") => "audit".to_owned(),
                "query" if decl.name.starts_with("notes.") => "year-three".to_owned(),
                "query" if decl.name.contains("container_matches") => "audit".to_owned(),
                "query" => "Person".to_owned(),
                "form" => "photo".to_owned(),
                "payee" => world
                    .vault
                    .read(|connection| {
                        Ok(connection.query_row(
                            "SELECT e.title FROM entity e JOIN txn t ON t.id = e.id
                              WHERE e.deleted_at IS NULL AND e.title <> ''
                                AND NOT EXISTS (SELECT 1 FROM txn_split s WHERE s.txn_id = t.id)
                                AND NOT EXISTS (SELECT 1 FROM transfer x
                                      WHERE t.id IN (x.outflow_id, x.inflow_id))
                              ORDER BY e.id LIMIT 1",
                            [],
                            |row| row.get::<_, String>(0),
                        )?)
                    })
                    .expect("a payee without a category"),
                "item_type" => world
                    .vault
                    .read(|connection| {
                        Ok(connection.query_row(
                            "SELECT type FROM locker_item ORDER BY id LIMIT 1",
                            [],
                            |row| row.get::<_, String>(0),
                        )?)
                    })
                    .expect("a seeded Locker type"),
                "source" if decl.name == "widgets.choices" => "note".to_owned(),
                "system" => "files".to_owned(),
                "metric" => ids.reading_metric.clone(),
                "low" | "from_day" => "2020-01-01".to_owned(),
                "high" | "to_day" => "2035-12-31".to_owned(),
                "from" | "floating_from" | "from_iso" => "2020-01-01T00:00".to_owned(),
                "to" | "floating_to" | "to_iso" => "2035-12-31T23:59".to_owned(),
                "md" => "06-15".to_owned(),
                "from_md" => "01-01".to_owned(),
                "to_md" => "12-31".to_owned(),
                "ref" if decl.name == "entity.file_source_ids" => "audit-files".to_owned(),
                "ref" if decl.name == "entity.calendar_source_ids" => "audit-calendar".to_owned(),
                "ref" => "camera-roll".to_owned(),
                "account_id" | "category_id" => String::new(),
                "d1" => "any".to_owned(),
                _ => String::new(),
            };
            Bound::Text(value)
        }
    }
}

fn args_for(world: &World, ids: &common::Year3Ids, decl: &ReadDecl) -> (Args, Vec<Bound>) {
    let mut args = Args::new();
    let mut values = Vec::with_capacity(decl.params.len());
    for parameter in decl.params {
        let value = parameter_value(world, ids, decl, parameter.name, parameter.ty);
        args = match &value {
            Bound::Text(text) => args.text(parameter.name, text.clone()),
            Bound::Int(number) => args.int(parameter.name, *number),
            Bound::RealBits(bits) => args.real(parameter.name, f64::from_bits(*bits)),
            Bound::Blob(_) if parameter.ty == centraid_domain::read::ParamTy::Ids => {
                args.ids(parameter.name, &[])
            }
            Bound::Blob(bytes) => args.text(
                parameter.name,
                centraid_vault::id::format_label_id_bytes(bytes).expect("blob id"),
            ),
        };
        values.push(value);
    }
    (args, values)
}

fn bind_raw(
    statement: &mut rusqlite::Statement<'_>,
    name: &str,
    value: &Bound,
) -> rusqlite::Result<()> {
    if let Some(index) = statement.parameter_index(&format!(":{name}"))? {
        match value {
            Bound::Text(text) => statement.raw_bind_parameter(index, text)?,
            Bound::Int(number) => statement.raw_bind_parameter(index, number)?,
            Bound::RealBits(bits) => statement.raw_bind_parameter(index, f64::from_bits(*bits))?,
            Bound::Blob(bytes) => statement.raw_bind_parameter(index, bytes.as_slice())?,
        }
    }
    Ok(())
}

fn independent_rows(
    connection: &Connection,
    decl: &ReadDecl,
    params: &[Bound],
) -> rusqlite::Result<Vec<Vec<Value>>> {
    use centraid_domain::read::ParamTy;
    let mut statement = connection.prepare(decl.sql)?;
    for (parameter, value) in decl.params.iter().zip(params) {
        let bound = match (parameter.ty, value) {
            (ParamTy::Id, Bound::Text(text)) => Bound::Blob(
                centraid_vault::id::parse_id_bytes(text)
                    .expect("valid id")
                    .to_vec(),
            ),
            (ParamTy::OptId, Bound::Text(text)) => {
                Bound::Blob(centraid_vault::id::parse_label_id_bytes(text).expect("valid opt id"))
            }
            _ => value.clone(),
        };
        bind_raw(&mut statement, parameter.name, &bound)?;
    }
    for (key, term) in decl
        .cursor
        .iter()
        .zip(centraid_domain::read::cursor::first_page(decl))
    {
        let value = match term {
            centraid_domain::read::cursor::Term::Text(text) => Bound::Text(text),
            centraid_domain::read::cursor::Term::Int(number) => Bound::Int(number),
            centraid_domain::read::cursor::Term::RealBits(bits) => Bound::RealBits(bits),
            centraid_domain::read::cursor::Term::Blob(bytes) => Bound::Blob(bytes),
        };
        bind_raw(&mut statement, key.param, &value)?;
    }
    bind_raw(&mut statement, "n", &Bound::Int(i64::MAX))?;
    let mut rows = statement.raw_query();
    let mut result = Vec::new();
    while let Some(row) = rows.next()? {
        result.push(cell_values(row)?);
    }
    Ok(result)
}

fn walk_rows(
    reader: &Reader,
    read: &Read<Vec<Value>>,
    args: &Args,
    reference: &[Vec<Value>],
) -> Vec<Vec<Value>> {
    let maximum_pages = reference.len().div_ceil(read.decl.bound).max(1);
    let mut rows = Vec::with_capacity(reference.len());
    let mut seen_rows = BTreeSet::new();
    let mut seen_cursors = BTreeSet::new();
    let mut after = None;
    let mut pages = 0;
    loop {
        let asked = after
            .as_ref()
            .map_or_else(|| args.clone(), |cursor| args.clone().after(cursor));
        let page = reader
            .run(read, &asked)
            .unwrap_or_else(|error| panic!("{}: {error}", read.decl.name));
        assert!(
            page.rows.len() <= read.decl.bound,
            "{} bound",
            read.decl.name
        );
        for row in page.rows {
            let key = format!("{row:?}");
            assert!(seen_rows.insert(key), "{} repeated a row", read.decl.name);
            rows.push(row);
        }
        pages += 1;
        after = page.next;
        if let Some(cursor) = &after {
            assert!(
                seen_cursors.insert(cursor.clone()),
                "{} repeated cursor",
                read.decl.name
            );
            assert!(
                pages <= maximum_pages,
                "{} exceeded count-derived page bound",
                read.decl.name
            );
        } else {
            break;
        }
    }
    assert_eq!(
        rows, reference,
        "{} equals independent full query",
        read.decl.name
    );
    rows
}

#[test]
fn every_registered_paged_read_matches_an_independent_full_sql_walk() {
    let world = World::new("registered-paged-read-audit");
    // The year-three corpus has hot rows for each app but intentionally omits empty user-owned
    // containers. Add a small set of real containers so scoped reads exercise their joins too.
    let folder = world.made(
        "container.add",
        json!({ "kind": "folder", "title": "Audit folder" }),
    );
    let notebook = world.made(
        "container.add",
        json!({ "kind": "notebook", "title": "Audit notebook" }),
    );
    let people_list = world.made(
        "container.add",
        json!({ "kind": "list", "title": "Audit list" }),
    );
    let task_list = world.made(
        "container.add",
        json!({ "kind": "task_list", "title": "Audit tasks" }),
    );
    let album = world.made(
        "container.add",
        json!({ "kind": "album", "title": "Audit photos" }),
    );
    world.ok(
        "task_filter.add",
        json!({ "title": "Audit filter", "lists": [task_list] }),
    );
    for n in 0..51 {
        let id = world.made(
            "vault.add_item",
            json!({"title":format!("Glass {n}"),"recipe":{"size":"small","layout":"single","look":"own","parts":[{"source":"water"}]}}),
        );
        if n == 0 {
            world.ok("entity.trash", json!({"id":id}));
        }
    }
    let ids = world.seed_year3();
    let mut bills =
        seed_scoped_page_boundaries(&world, &folder, &notebook, &people_list, &task_list, &album);
    let person = ids.first_person.clone();
    world.ok("person.edit", json!({ "id": person, "cadence_days": 30 }));
    let document = id_for(&world, "document");
    let second_document = world
        .vault
        .read(|connection| {
            Ok(connection.query_row(
                "SELECT id FROM entity WHERE kind = 'document' ORDER BY id LIMIT 1 OFFSET 1",
                [],
                |row| centraid_vault::id::get_id(row, 0),
            )?)
        })
        .expect("a second document for the person's links");
    let photo = id_for(&world, "photo");
    let locker_item = id_for(&world, "locker_item");
    let workout = id_for(&world, "workout");
    let account = id_for(&world, "account");
    let category = id_for(&world, "category");

    // Give scoped/filtered reads concrete rows from each relevant family. All commands are the
    // same registered production commands exercised by the app; no SQL-only fake row is used.
    world.ok(
        "entity.move",
        json!({ "id": document, "parent_id": folder }),
    );
    world.ok("flag.set", json!({ "id": document, "flag": "starred" }));
    world.ok("flag.set", json!({ "id": photo, "flag": "starred" }));
    // An archived photo leaves the Starred shelf, so the shelf gets a photo of its own.
    world.ok(
        "flag.set",
        json!({ "id": id_at(&world, "photo", 2), "flag": "starred" }),
    );
    world.ok("flag.set", json!({ "id": photo, "flag": "archived" }));
    world.ok("flag.set", json!({ "id": locker_item, "flag": "starred" }));
    world.ok("locker.mark_used", json!({ "id": locker_item }));
    world.ok(
        "edge.add",
        json!({ "from": album, "rel": "contains", "to": photo }),
    );
    let place = world.made(
        "place.add",
        json!({ "title": "Audit place", "lat": 12.97, "lon": 77.59 }),
    );
    world.ok("photo.edit", json!({ "id": photo, "place_id": place }));
    world.ok(
        "edge.add",
        json!({ "from": people_list, "rel": "contains", "to": person }),
    );
    world.ok(
        "edge.add",
        json!({ "from": second_document, "rel": "about", "to": person }),
    );
    world.ok(
        "edge.add",
        json!({ "from": photo, "rel": "depicts", "to": person }),
    );
    world.ok(
        "edge.add",
        json!({ "from": workout, "rel": "with", "to": person }),
    );
    let body_note = world.made(
        "note.add",
        json!({
            "title": "",
            "body": "Year-three body-only audit note",
            "notebook_id": notebook,
            "journal_on": "2026-06-15"
        }),
    );
    world.ok("tag.add", json!({ "id": body_note, "label": "audit" }));
    world.ok("flag.set", json!({ "id": body_note, "flag": "starred" }));
    world.ok(
        "edge.add",
        json!({ "from": body_note, "rel": "about", "to": person }),
    );
    let due_task = world.made(
        "task.add",
        json!({ "title": "Audit due task", "parent_id": task_list,
                "due": "2026-06-15", "scheduled_on": "2026-06-15" }),
    );
    world.ok("flag.set", json!({ "id": due_task, "flag": "starred" }));
    world.ok(
        "task.add",
        json!({"title":"Weekly audit", "due":"2026-05-12","rule":"FREQ=WEEKLY"}),
    );
    let done_task = world.made(
        "task.add",
        json!({ "title": "Audit completed task", "due":"2026-05-12" }),
    );
    world.ok("task.complete", json!({ "id": done_task }));
    bills.push(done_task);
    let done_in_list = world.made(
        "task.add",
        json!({ "title": "Audit completed list task", "parent_id": task_list }),
    );
    world.ok("task.complete", json!({ "id": done_in_list }));
    let timed_event = world.made(
        "event.add",
        json!({ "title": "Audit recurring event", "starts": "2026-06-15T10:00",
                "ends": "2026-06-15T10:30", "timing": "floating", "rule": "FREQ=WEEKLY",
                "guests": [{ "person_id": person }] }),
    );
    let spanning_event = world.made(
        "event.add",
        json!({ "title": "Audit spanning event", "starts": "2026-06-10",
                "ends": "2026-06-18", "timing": "all-day" }),
    );
    world.made(
        "event.add",
        json!({ "title": "Audit overnight event", "starts": "2026-06-14T22:00",
                "ends": "2026-06-15T02:00", "timing": "floating" }),
    );
    world.ok(
        "event.edit_occurrence",
        json!({ "id": timed_event, "original_start": "2026-06-22T10:00",
                "action": "override", "starts": "2026-06-22T11:00" }),
    );
    world.ok(
        "person.add_date",
        json!({ "id": person, "kind": "anniversary", "date": "06-15", "reminders": [1440] }),
    );
    world.ok(
        "person.add_date",
        json!({ "id": person, "kind": "other", "date": "--02-29" }),
    );
    world.made("person.add", json!({ "title": "Person 0000" }));
    let trashed_event = id_for(&world, "event");
    world.ok("entity.trash", json!({ "id": trashed_event }));
    world.ok(
        "transaction.add_repeat",
        json!({"id":world.vault.ids().next(),"account_id":account,
            "term":{"mode":"ask","starts_on":"2026-03-17","rrule":"FREQ=MONTHLY",
                    "payment":{"title":"Rent","amount": "1200.00", "flow": "out"}}}),
    );
    let txn = world.made(
        "transaction.add",
        json!({ "account_id": account, "posted_on": "2026-06-15",
                "amount": "5.00", "flow": "out", "title": "Audit category line" }),
    );
    world.ok(
        "transaction.split",
        json!({ "id": txn, "splits": [{ "category_id": category, "amount": "5.00", "flow": "out"}] }),
    );
    world.ok(
        "edge.add",
        json!({ "from": txn, "rel": "with", "to": person }),
    );
    let second_account = world
        .vault
        .read(|connection| {
            Ok(connection.query_row(
                "SELECT id FROM account ORDER BY id LIMIT 1 OFFSET 1",
                [],
                |row| centraid_vault::id::get_id(row, 0),
            )?)
        })
        .expect("a second account for the transfer pair");
    let transfer_out = world.made(
        "transaction.add",
        json!({ "account_id": account, "posted_on": "2026-06-14",
                "amount": "2.00", "flow": "out", "title": "Audit transfer out" }),
    );
    let transfer_in = world.made(
        "transaction.add",
        json!({ "account_id": second_account, "posted_on": "2026-06-14",
                "amount": "2.00", "flow": "in", "title": "Audit transfer in" }),
    );
    world.ok(
        "transaction.link_transfer",
        json!({ "id": transfer_out, "other_id": transfer_in }),
    );
    let (owner, minor): (String, i64) = world
        .vault
        .read(|connection| {
            Ok(connection.query_row(
                "SELECT t.account_id, t.amount_minor FROM txn t WHERE t.id = ?1",
                [centraid_vault::id::parse_id_bytes(&id_for(&world, "transaction"))?.as_slice()],
                |row| Ok((centraid_vault::id::get_id(row, 0)?, row.get(1)?)),
            )?)
        })
        .expect("the transaction every read asks about");
    world.made(
        "transaction.add",
        json!({ "account_id": if owner == account { &second_account } else { &account },
                "posted_on": "2026-06-14", "amount": centraid_vault::commands::money::magnitude(-minor, "USD"), "flow": centraid_vault::commands::money::flow(-minor), "title": "Audit other side" }),
    );
    let audit_thread = ids.first_thread.clone();
    world.ok("entity.trash", json!({ "id": audit_thread }));
    assert!(!spanning_event.is_empty());
    for (kind, offset) in [
        ("document", 2),
        ("workout", 1),
        ("locker_item", 1),
        ("note", 1),
        ("photo", 1),
        ("task", 0),
    ] {
        world.ok("entity.trash", json!({ "id": id_at(&world, kind, offset) }));
    }
    let journal = world.made(
        "note.add",
        json!({ "title": "Audit journal", "body": "Journal title audit",
                "journal_on": "2026-06-15" }),
    );
    assert!(!journal.is_empty());
    world.ok("flag.set", json!({ "id": account, "flag": "archived" }));
    let source_category = id_at(&world, "category", 0);
    let destination_category = id_at(&world, "category", 1);
    for category_id in [&source_category, &destination_category] {
        world.ok(
            "budget.set",
            json!({ "month": "2026-06", "category_id": category_id,
                    "amount": "10.00"}),
        );
    }
    let statement_records = [
        ("audit-rec-1", "2026-04-01", -1000, "Phone plan"),
        ("audit-rec-2", "2026-04-08", -1000, "Phone plan"),
        ("audit-rec-3", "2026-04-15", -1000, "Phone plan"),
        ("audit-match-1", "2026-06-15", -500, "Audit match"),
        ("audit-match-2", "2026-06-15", -500, "Audit match"),
    ];
    let records: Vec<_> = statement_records
        .iter()
        .map(|(external_id, posted_on, amount_minor, title)| {
            json!({
                "external_id": external_id,
                "fields": {
                    "title": title,
                    "posted_on": posted_on,
                    "amount": centraid_vault::commands::money::magnitude(*amount_minor, "USD"), "flow": centraid_vault::commands::money::flow(*amount_minor),
                    "line": { "memo": "Audit fixture", "imported_from": "csv" }
                }
            })
        })
        .collect();
    world.ok(
        "follow.statement",
        json!({ "origin": { "ref": account, "label": "Audit statement", "fills": account },
                "records": records }),
    );
    let current = world.made(
        "account.add",
        json!({ "title": "Audit current", "type": "checking", "currency": "USD" }),
    );
    world.made(
        "account.add",
        json!({ "title": "Audit loan", "type": "loan", "currency": "USD" }),
    );
    world.ok(
        "follow.statement",
        json!({ "origin": { "ref": current, "label": "Audit current", "fills": current },
                "records": [{ "external_id": "audit-current", "fields": {
                    "title": "Audit current", "posted_on": "2026-06-14", "amount": "7.00", "flow": "out"} }] }),
    );
    let goal = world.made("goal.add",json!({"id":world.vault.ids().next(),"account_id":current,"title":"Family trip","currency":"USD","target": "240.00","starting": "5.00"}));
    world.ok("goal.record",json!({"id":goal,"entry_id":world.vault.ids().next(),"amount": "15.00", "flow": "in","day":"2026-06-11"}));
    let match_hand = world.made(
        "transaction.add",
        json!({ "account_id": account, "posted_on": "2026-06-15",
                "amount": "5.00", "flow": "out", "title": "Audit match" }),
    );
    let match_statement = world
        .vault
        .read(|connection| {
            Ok(connection.query_row(
                "SELECT entity_id FROM source WHERE external_id = 'audit-match-1'",
                [],
                |row| centraid_vault::id::get_opt_id(row, 0),
            )?)
        })
        .expect("the imported match source row")
        .expect("a created statement transaction");
    world.ok(
        "transaction.dismiss_match",
        json!({ "hand_id": match_hand, "statement_id": match_statement }),
    );
    let someone = id_for(&world, "person");
    let named = world
        .vault
        .read(|connection| {
            Ok(connection.query_row(
                "SELECT title FROM entity WHERE id = ?1",
                [centraid_vault::id::parse_id_bytes(&someone).expect("person id")],
                |row| row.get::<_, String>(0),
            )?)
        })
        .expect("the person's name");
    let shelf = id_for(&world, "folder");
    let list = id_for(&world, "task_list");
    for offset in 3..5 {
        world.ok(
            "link.add",
            json!({ "a": someone, "b": id_at(&world, "photo", offset) }),
        );
    }
    for index in 0..55 {
        let note = world.made(
            "note.add",
            json!({ "title": format!("Audit tied {index:02}"), "body": format!("[[{named}]]") }),
        );
        world.ok("link.add", json!({ "a": someone, "b": note }));
        world.made(
            "container.add",
            json!({ "kind": "folder", "id": format!("ff000000-0000-7000-8000-{index:012x}"), "title": format!("Audit shelf {index:02}"), "parent_id": shelf }),
        );
        world.ok(
            "task_list.section_add",
            json!({ "id": list, "title": format!("Audit section {index:02}") }),
        );
    }
    // Put the page boundary inside one touch with more participants than a page.
    let participants: Vec<_> = (0..55)
        .map(|offset| id_at(&world, "person", offset))
        .collect();
    let catch_up = world.made(
        "touch.add",
        json!({ "people": participants, "kind": "Met up", "starts": "2026-06-14T10:00:00Z" }),
    );
    assert!(!catch_up.is_empty());
    let trashed_person = world.made("person.add", json!({ "title": "Audit archived person" }));
    world.ok("entity.trash", json!({ "id": trashed_person }));
    let trashed_txn = world.made(
        "transaction.add",
        json!({ "account_id": account, "posted_on": "2026-06-20",
                "amount": "0.17", "flow": "out", "title": "Audit trashed transaction" }),
    );
    world.ok("entity.trash", json!({ "id": trashed_txn }));
    let trashed_reading = world.made(
        "reading.add",
        json!({ "metric": "weight_kg", "at": "2026-06-20T08:00:00.000Z", "value": 61.0 }),
    );
    world.ok("entity.trash", json!({ "id": trashed_reading }));
    let trashed_shelf = world.made(
        "container.add",
        json!({ "kind": "folder", "title": "Audit trashed shelf" }),
    );
    for index in 0..55 {
        world.made(
            "container.add",
            json!({ "kind": "folder", "title": format!("Audit trashed {index:02}"), "parent_id": trashed_shelf }),
        );
    }
    world.ok("entity.trash", json!({ "id": trashed_shelf }));
    // File follower rows are source facts, not a user command. Seed one correctly shaped source
    // directly so the source-id listing is tested without pretending a native Files import ran.
    let fixture_db = Connection::open(world.vault.path()).expect("open fixture for source row");
    fixture_db
        .pragma_update(None, "foreign_keys", "ON")
        .expect("keep founding foreign keys enabled");
    let origin_at_ms =
        centraid_vault::clock::parse_iso_ms("2026-03-10T12:00:00.000Z").expect("iso");
    let thread = centraid_vault::id::parse_id_bytes(&id_for(&world, "thread")).expect("thread id");
    let document = centraid_vault::id::parse_id_bytes(&id_for(&world, "document")).expect("doc id");
    fixture_db.execute_batch(
        "BEGIN;
         UPDATE entity SET starred_at = updated_at WHERE id IN (SELECT id FROM entity WHERE kind = 'thread' AND deleted_at IS NULL ORDER BY id LIMIT 51);
         UPDATE entity SET archived_at = updated_at WHERE id IN (SELECT id FROM entity WHERE kind = 'thread' AND deleted_at IS NULL ORDER BY id LIMIT 51 OFFSET 51);"
    ).expect("seed pinned and archived chats");
    for i in 0..202 {
        for (offset, role, outcome) in [(0, "user", "sent"), (1, "assistant", "answered")] {
            fixture_db.execute(
                "INSERT INTO message(thread_id, ordinal, role, text, outcome, created_at, updated_at)
                 VALUES (?1, ?2, ?3, 'Page boundary', ?4, ?5, ?5)",
                (thread.as_slice(), 100 + 2*i + offset, role, outcome, origin_at_ms),
            ).expect("chat message");
        }
        fixture_db
            .execute(
                "INSERT INTO message_part(thread_id, ordinal, part, position, form, entity_id)
                 VALUES (?1, ?2, 'attachment', 0, 'document', ?3)",
                (thread.as_slice(), 100 + 2 * i, document.as_slice()),
            )
            .expect("chat attachment");
        for slot in 0..3 {
            fixture_db
                .execute(
                    "INSERT INTO message_part(thread_id, ordinal, part, position, entity_id)
                     VALUES (?1, ?2, 'card', ?3, ?4)",
                    (
                        thread.as_slice(),
                        101 + 2 * i,
                        f64::from(slot) / 4.0,
                        document.as_slice(),
                    ),
                )
                .expect("chat card");
        }
    }
    fixture_db.execute_batch("COMMIT").expect("chat fixture");
    let origin_b = centraid_vault::id::parse_id_bytes("origin:audit-files").expect("origin id");
    let source_b = centraid_vault::id::parse_id_bytes("source:audit-file").expect("source id");
    fixture_db
        .execute(
            "INSERT INTO origin (id, system, ref, label, device_id, fills, fills_kind, config, created_at) \
             VALUES (?1, 'files', 'audit-files', 'Audit files', 'review-phone', NULL, NULL, NULL, ?2)",
            rusqlite::params![origin_b.as_slice(), origin_at_ms],
        )
        .expect("found an enrolled Files origin");
    fixture_db
        .execute(
            "INSERT INTO source (stated_shape, id, origin_id, system, external_id, device_id, entity_id, entity_kind, stated, seen_at) \
             VALUES (NULL, ?1, ?2, 'files', '/audit/report.pdf', 'review-phone', NULL, NULL, NULL, ?3)",
            rusqlite::params![source_b.as_slice(), origin_b.as_slice(), origin_at_ms],
        )
        .expect("seed a valid Files source record with the origin device binding");
    let calendar_origin =
        centraid_vault::id::parse_id_bytes("origin:audit-calendar").expect("origin id");
    let calendar_source =
        centraid_vault::id::parse_id_bytes("source:audit-event").expect("source id");
    fixture_db
        .execute(
            "INSERT INTO origin (id, system, ref, label, device_id, fills, fills_kind, config, created_at) \
             VALUES (?1, 'calendar', 'audit-calendar', 'Audit calendar', 'review-phone', NULL, NULL, NULL, ?2)",
            rusqlite::params![calendar_origin.as_slice(), origin_at_ms],
        )
        .expect("found an enrolled calendar origin");
    fixture_db
        .execute(
            "INSERT INTO source (stated_shape, id, origin_id, system, external_id, device_id, entity_id, entity_kind, stated, seen_at) \
             SELECT 1, ?1, ?2, 'calendar', 'uid:audit', 'review-phone', v.id, 'event', '{}', ?3 \
               FROM event v JOIN entity e ON e.id = v.id WHERE e.deleted_at IS NULL LIMIT 1",
            rusqlite::params![
                calendar_source.as_slice(),
                calendar_origin.as_slice(),
                origin_at_ms
            ],
        )
        .expect("seed a followed event with the origin device binding");
    let roll_origin = centraid_vault::id::parse_id_bytes("origin:audit-roll").expect("origin id");
    let roll_source = centraid_vault::id::parse_id_bytes("source:audit-roll").expect("source id");
    fixture_db
        .execute(
            "INSERT INTO txn_split(txn_id, position, category_id, amount_minor)
         SELECT id, 0, ?1, amount_minor FROM txn WHERE posted_on = '2026-03-01'
           AND NOT EXISTS(SELECT 1 FROM txn_split WHERE txn_id=txn.id)",
            [centraid_vault::id::parse_id_bytes(&category).expect("category")],
        )
        .expect("monthly spending across a page boundary");
    let (roll_photo, roll_kind): (Vec<u8>, String) = fixture_db
        .query_row(
            "SELECT p.id, 'photo' FROM photo p JOIN entity e ON e.id = p.id \
              WHERE e.deleted_at IS NULL LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("a live photo to mark gone from the roll");
    fixture_db
        .execute(
            "INSERT INTO origin (id, system, ref, label, device_id, fills, fills_kind, config, created_at) \
             VALUES (?1, 'camera_roll', 'camera-roll', 'Camera roll', 'review-phone', NULL, NULL, NULL, ?2)",
            rusqlite::params![roll_origin.as_slice(), origin_at_ms],
        )
        .expect("found an enrolled camera roll origin");
    fixture_db
        .execute(
            "INSERT INTO source (stated_shape, id, origin_id, system, external_id, device_id, entity_id, entity_kind, stated, seen_at, gone_at) \
             VALUES (1, ?1, ?2, 'camera_roll', 'roll-gone-1', 'review-phone', ?3, ?4, '{}', ?5, ?5)",
            rusqlite::params![
                roll_source.as_slice(),
                roll_origin.as_slice(),
                roll_photo,
                roll_kind,
                origin_at_ms
            ],
        )
        .expect("seed a camera roll source the phone no longer holds");
    drop(fixture_db);
    seed_detail_rows(&world);
    seed_health_rows(&world);
    world.ok(
        "task.add",
        json!({ "title": "Plan today for tomorrow", "scheduled_on": "2026-06-15", "due": "2026-06-16" }),
    );
    assert!(!timed_event.is_empty());
    world.ok("tag.add", json!({ "ids": bills, "label": "bill" }));
    let selected = [id_at(&world, "photo", 1), id_at(&world, "photo", 2)];
    for (index, person) in participants.iter().enumerate() {
        world.ok(
            "edge.add",
            json!({ "from": selected[index % 2], "rel": "depicts", "to": person }),
        );
    }
    let tagged_note = id_for(&world, "note");
    for index in 0..55 {
        world.ok(
            "tag.add",
            json!({ "ids": [tagged_note, locker_item], "label": format!("Audit label {index:02}") }),
        );
    }
    let reader = world.reader();
    let path = world.vault.path();
    let connection = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .expect("independent read-only reference connection");
    let declarations: Vec<_> = centraid_domain::READS
        .iter()
        .filter(|decl| decl.shape == Shape::PagedList)
        .collect();
    assert!(
        !declarations.is_empty(),
        "the registry declares paged reads"
    );
    let mut empty_reads = Vec::new();
    let mut crossed_reads = Vec::new();
    for decl in declarations {
        let (args, values) = args_for(&world, &ids, decl);
        let reference = independent_rows(&connection, decl, &values)
            .unwrap_or_else(|error| panic!("reference {}: {error}", decl.name));
        let read = centraid_domain::read::read(*decl, cell_values);
        let rows = walk_rows(&reader, &read, &args, &reference);
        if matches!(
            decl.name,
            "photos.selection_people" | "reminders.open_bills"
        ) {
            assert_eq!(rows.len(), 55, "{} fixture membership", decl.name);
        }
        if rows.is_empty() {
            empty_reads.push(decl.name);
        }
        if rows.len() > decl.bound {
            crossed_reads.push(decl.name);
        }
        eprintln!(
            "{} rows={} pages_bound={}",
            decl.name,
            rows.len(),
            decl.bound
        );
    }
    assert!(
        empty_reads.is_empty(),
        "empty positive-fixture reads: {empty_reads:?}"
    );
    assert!(
        crossed_reads
            == [
                "calendar.range_short",
                "chat.threads",
                "chat.pinned",
                "chat.recent",
                "chat.messages",
                "chat.message_cards",
                "chat.message_attachments",
                "connected.linked",
                "connected.named_in",
                "docs.top_level",
                "docs.library",
                "docs.library_oldest",
                "docs.library_by_title",
                "docs.library_by_title_desc",
                "docs.library_by_kind",
                "docs.library_by_size",
                "docs.in_folder",
                "docs.starred",
                "docs.subfolders",
                "entity.in_home",
                "entity.linked",
                "entity.by_kind_recent",
                "entity.containers_by_kind",
                "entity.titles_by_kind_page",
                "health.workouts",
                "health.workouts_filtered",
                "health.workouts_in_range",
                "health.readings_by_metric",
                "health.latest_reading",
                "locker.item_tags",
                "money.txn_activity",
                "money.txn_activity_filtered",
                "money.txn_by_category",
                "money.category_amounts",
                "money.report_category",
                "notes.list",
                "notes.newest_own",
                "notes.list_by_title",
                "notes.in_notebook",
                "notes.assets",
                "notes.tags",
                "notes.note_tags",
                "notes.about_kind",
                "people.roster",
                "people.derived_contacts",
                "people.birthdays",
                "people.recent_touches",
                "people.touch_by_id",
                "people.contact_points",
                "people.list_members",
                "people.picks",
                "people.with_notes",
                "photos.selection_people",
                "photos.library",
                "photos.library_grid",
                "photos.library_window",
                "photos.by_taken",
                "photos.taken_between",
                "reminder_filters.by_date",
                "reminder_filters.by_priority",
                "reminder_filters.by_name",
                "reminders.open_bills",
                "reminders.open_undated",
                "reminders.inbox",
                "reminders.in_list",
                "reminders.sections",
                "shared.trashed_with",
                "widgets.saved",
                "widgets.choices",
            ],
        "expected the known high-volume or scoped walks to cross at least one page bound; remaining reads are smaller for these selected fixtures: {crossed_reads:?}"
    );
}

#[test]
fn library_windows_seek_from_the_nearer_end_only_with_a_current_count() {
    use centraid_domain::read::door::run_on;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::Relaxed},
    };

    let world = World::new("photo-windows");
    world.made("note.add", json!({"title":"With an attachment"}));
    let mut db = Connection::open(world.vault.path()).expect("fixture");
    db.execute_batch(
        "PRAGMA foreign_keys=ON;
         INSERT INTO blob(hash,size) VALUES(zeroblob(32),1);
         WITH RECURSIVE photos(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM photos WHERE n<4000)
         INSERT INTO entity(id,kind,title,created_at,updated_at)
           SELECT CAST(printf('%016d',n) AS BLOB),'photo','Tied',1,1 FROM photos;
         INSERT INTO photo(id,blob,media_type,form,taken_at,effective_at)
           SELECT id,zeroblob(32),'image/jpeg','photo',1,1 FROM entity WHERE kind='photo';",
    )
    .expect("tied photos");
    let reader = world.reader();
    let tally = || {
        let stamp = reader
            .run(&photos::STAMP, &Args::new())
            .expect("stamp")
            .rows
            .remove(0);
        let count = reader
            .run(&photos::LIBRARY_COUNT, &Args::new())
            .expect("count")
            .rows
            .remove(0);
        (stamp, count)
    };
    let old = tally();
    db.execute_batch(
        "UPDATE entity SET parent_id=(SELECT id FROM note LIMIT 1), parent_kind='note'
           WHERE id=CAST('0000000000000002' AS BLOB);
         UPDATE entity SET archived_at=1 WHERE id=CAST('0000000000000003' AS BLOB);",
    )
    .expect("hide an attachment and an archived photo");
    let rows = run_on(&db, &photos::LIBRARY_GRID, &Args::new()).expect("top");
    world.ok("entity.trash", json!({"id": rows.rows[0].id}));
    let current = tally();
    let (ids, _) = walk_ids(&reader, &photos::LIBRARY_GRID, Args::new(), 3997, |p| {
        p.id.clone()
    });
    let width = photos::LIBRARY_WINDOW.decl.bound;
    let steps = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&steps);
    db.progress_handler(
        100,
        Some(move || {
            counter.fetch_add(1, Relaxed);
            false
        }),
    )
    .expect("count work");
    let window = |start: usize, hint| {
        steps.store(0, Relaxed);
        let page = run_on(
            &db,
            &photos::LIBRARY_WINDOW,
            &photos::window_args(start, hint),
        )
        .expect("window");
        assert_eq!(
            page.rows
                .into_iter()
                .map(|tile| tile.id)
                .collect::<Vec<_>>(),
            ids[start..(start + width).min(ids.len())]
        );
        steps.load(Relaxed)
    };
    let tail = ids.len() - width;
    for start in [0, ids.len() / 2, tail, ids.len() - 1, ids.len()] {
        window(start, Some(&current));
        window(start, Some(&old));
    }
    let mut other = old.clone();
    other.0.writes = current.0.writes;
    other.0.owner.clone_from(&ids[0]);
    window(tail, Some(&other));
    assert!(window(tail, Some(&current)) * 2 < window(tail, None));
}

#[test]
fn populated_hot_reads_walk_complete_pages_across_every_domain_app() {
    let shape = Year3Shape::YEAR_3;
    assert_eq!(shape.rows(), 27_600);
    let world = World::new("populated-read-pages");
    let ids = world.seed_year3();
    let reader = world.reader();

    let (people_rows, people_pages) =
        walk_ids(&reader, &people::PICKS, Args::new(), shape.people, |row| {
            row.id.clone()
        });
    assert!(people_rows.contains(&ids.first_person));
    assert!(people_pages > 1);
    assert_eq!(
        walk_ids(
            &reader,
            &entity::STARRED,
            Args::new().text("kind", "person"),
            1,
            |row| row.id.clone()
        )
        .0
        .len(),
        1
    );

    let (photo_rows, photo_pages) = walk_ids(
        &reader,
        &photos::LIBRARY_GRID,
        Args::new(),
        shape.photos,
        |row| row.id.clone(),
    );
    assert_eq!(photo_rows.len(), shape.photos);
    assert!(photo_pages > 1);

    let window = photos::LIBRARY_WINDOW.decl.bound;
    for offset in [
        0,
        1,
        window / 2,
        window,
        photo_rows.len() / 2,
        photo_rows.len() - 1,
        photo_rows.len(),
    ] {
        let start = offset.min(photo_rows.len());
        let page = reader
            .run(&photos::LIBRARY_WINDOW, &photos::window_args(start, None))
            .expect("window at known rank");
        assert_eq!(
            page.rows.into_iter().map(|row| row.id).collect::<Vec<_>>(),
            photo_rows[start..(start + window).min(photo_rows.len())]
        );
    }

    // This corpus gives every photo the same timestamp. The id breaks every tie.
    let at = photo_rows.len() / 2;
    let strip = |rank: Option<&photos::LibraryRank>| {
        Args::new()
            .text("id", &photo_rows[at])
            .text("owner", rank.map_or("", |r| r.owner.as_str()))
            .int("writes", rank.map_or(-1, |r| r.writes))
            .int("newer", rank.map_or(0, |r| r.newer))
            .int("older", rank.map_or(0, |r| r.older))
            .text("first", rank.map_or("", |r| r.first.as_str()))
    };
    let mut cold = reader
        .run(&photos::LIBRARY_STRIP, &strip(None))
        .expect("viewer strip")
        .rows;
    let by_key = |a: &photos::StripPhoto, b: &photos::StripPhoto| b.id.cmp(&a.id);
    cold.sort_unstable_by(by_key);
    assert_eq!(
        cold.iter().map(|photo| &photo.id).collect::<Vec<_>>(),
        photo_rows[at - 7..=at + 7].iter().collect::<Vec<_>>()
    );
    let rank = cold[7].rank.as_ref().expect("anchor rank");
    assert_eq!(
        (rank.newer, rank.older),
        (at as i64, (photo_rows.len() - at - 1) as i64)
    );
    assert_eq!(rank.first, photo_rows[photo_rows.len() - 1]);
    let jump = |rank: &photos::LibraryRank| {
        Args::new()
            .text("current", &photo_rows[at])
            .text("owner", &rank.owner)
            .int("writes", rank.writes)
            .text("candidate", &rank.first)
            .int("target", 0)
    };
    let deep = Args::new()
        .text("current", &photo_rows[at])
        .text("owner", "")
        .int("writes", -1)
        .text("candidate", "")
        .int("target", (photo_rows.len() - 1 - at - 50) as i64);
    let next = reader
        .run(&photos::LIBRARY_JUMP, &deep)
        .expect("direct jump");
    assert_eq!(next.rows[0].as_ref(), Some(&photo_rows[at + 50]));

    // A real write must invalidate both the rank and the slideshow wrap target.
    let hidden = 500;
    world.ok(
        "flag.set",
        json!({ "flag": "archived", "ids": &photo_rows[..hidden] }),
    );
    let fixture = Connection::open(world.vault.path()).expect("photo fixture");
    fixture
        .pragma_update(None, "foreign_keys", "ON")
        .expect("foreign keys");
    let photo = |i: usize| centraid_vault::id::parse_id_bytes(&photo_rows[i]).expect("photo id");
    assert_eq!(
        fixture
            .execute(
                "UPDATE entity SET parent_id=(SELECT id FROM note LIMIT 1), parent_kind='note'
          WHERE id IN (?1, ?2)",
                [photo(0), photo(at + 1)],
            )
            .expect("attach two photos"),
        2
    );
    drop(fixture);
    world.ok("entity.trash", json!({ "id": photo_rows[at + 2] }));
    let mut changed = reader
        .run(&photos::LIBRARY_STRIP, &strip(Some(rank)))
        .expect("recount")
        .rows;
    changed.sort_unstable_by(by_key);
    let updated = changed[7].rank.as_ref().expect("new anchor rank");
    assert_eq!(updated.newer, (at - hidden) as i64);
    assert_eq!(updated.older, rank.older - 2);
    assert_eq!(changed[8].id, photo_rows[at + 3]);
    assert_eq!(updated.first, rank.first);
    let past = Args::new()
        .text("current", &photo_rows[at])
        .text("owner", "")
        .int("writes", -1)
        .text("candidate", "")
        .int("target", updated.older + 1);
    let shifted = reader
        .run(&photos::LIBRARY_JUMP, &past)
        .expect("jump past hidden photos");
    assert_eq!(shifted.rows[0].as_ref(), Some(&photo_rows[at - 1]));
    let wrap = reader
        .run(&photos::LIBRARY_JUMP, &jump(rank))
        .expect("stale wrap");
    assert_eq!(wrap.rows[0].as_ref(), Some(&updated.first));

    // Even a seek to the latest visible photo would exceed this budget.
    let mut connection =
        Connection::open_with_flags(world.vault.path(), OpenFlags::SQLITE_OPEN_READ_ONLY)
            .expect("photo reader");
    connection
        .progress_handler(5000, Some(|| true))
        .expect("reject a recount on a warm view");
    let mut warm = centraid_domain::read::door::run_on(
        &connection,
        &photos::LIBRARY_STRIP,
        &strip(Some(updated)),
    )
    .expect("two indexed seeks")
    .rows;
    warm.sort_unstable_by(by_key);
    assert_eq!(changed, warm);
    let wrapped =
        centraid_domain::read::door::run_on(&connection, &photos::LIBRARY_JUMP, &jump(updated))
            .expect("cached wrap");
    assert_eq!(wrapped.rows, wrap.rows);

    world.ok(
        "flag.set",
        json!({ "id": photo_rows[at], "flag": "archived" }),
    );
    assert!(
        reader
            .run(&photos::LIBRARY_STRIP, &strip(Some(updated)))
            .expect("hidden anchor")
            .rows
            .is_empty()
    );
    assert!(
        reader
            .run(&photos::LIBRARY_JUMP, &jump(updated))
            .expect("hidden current")
            .rows
            .is_empty()
    );

    let (_, chat_pages) = walk_ids(&reader, &chat::THREADS, Args::new(), shape.threads, |row| {
        row.id.clone()
    });
    assert!(chat_pages > 1);

    let (note_rows, note_pages) =
        walk_ids(&reader, &notes::LIST, Args::new(), shape.notes, |row| {
            row.id.clone()
        });
    assert!(note_pages > 1);
    assert!(
        !note_rows[..notes::LIST.decl.bound].contains(&ids.special_note),
        "the special note is beyond the first ordinary page"
    );
    assert_eq!(
        walk_ids(&reader, &notes::STARRED, Args::new(), 1, |row| row
            .id
            .clone())
        .0,
        vec![ids.special_note.clone()]
    );

    assert_eq!(
        walk_ids(
            &reader,
            &docs::TOP_LEVEL,
            Args::new(),
            shape.documents,
            |row| { row.id.clone() }
        )
        .0
        .len(),
        shape.documents
    );
    assert_eq!(
        walk_ids(
            &reader,
            &calendar::RANGE_SHORT,
            Args::new()
                .text("low", "2025-01-01")
                .text("high", "2027-01-01"),
            shape.events,
            |row| row.id.clone()
        )
        .0
        .len(),
        shape.events
    );
    assert_eq!(
        walk_ids(
            &reader,
            &reminders::INBOX,
            Args::new(),
            shape.tasks,
            |row| { row.id.clone() }
        )
        .0
        .len(),
        shape.tasks
    );
    assert_eq!(
        walk_ids(
            &reader,
            &money::TXN_ACTIVITY,
            Args::new(),
            shape.transactions,
            |row| { row.id.clone() }
        )
        .0
        .len(),
        shape.transactions
    );
    assert_eq!(
        walk_ids(
            &reader,
            &health::WORKOUTS,
            Args::new(),
            shape.workouts,
            |row| { row.id.clone() }
        )
        .0
        .len(),
        shape.workouts
    );
    assert_eq!(
        walk_ids(
            &reader,
            &health::READINGS_BY_METRIC,
            Args::new()
                .text("person", &ids.reading_person)
                .text("metric", &ids.reading_metric),
            shape.readings,
            |row| row.id.clone()
        )
        .0
        .len(),
        shape.readings
    );
    assert_eq!(
        walk_ids(
            &reader,
            &locker::ITEMS,
            Args::new().text("item_type", "").int("codes_only", 0),
            shape.locker_items,
            |row| { row.id.clone() }
        )
        .0
        .len(),
        shape.locker_items
    );

    let thread = world.ok(
        "thread.save_turn",
        json!({
            "turn": {
                "question": { "text": "A populated trash fixture" },
                "answer": { "outcome": "answered", "text": "saved" }
            }
        }),
    )["thread_id"]
        .as_str()
        .expect("thread id")
        .to_owned();
    world.ok("entity.trash", json!({ "id": thread }));
    assert_eq!(
        walk_ids(&reader, &shared::TRASH, Args::new(), 1, |row| row
            .id
            .clone())
        .0,
        vec![thread]
    );
}
