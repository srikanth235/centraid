//! What wears a tag, in every app but Locker.

use rusqlite::Row;

use crate::read::{ParamTy, Read, ReadDecl, Shape, desc_id, param, read};

use super::id;

/// How many live items of each app wear a tag. Locker's are never counted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Worn {
    pub photos: u64,
    pub docs: u64,
    pub calendar: u64,
    pub reminders: u64,
    pub notes: u64,
    pub people: u64,
    pub money: u64,
    pub health: u64,
}

pub const WORN: Read<Worn> = read(
    ReadDecl {
        name: "tags.worn",
        shape: Shape::Aggregate,
        sql: "SELECT count(*) FILTER (WHERE e.kind = 'photo') AS photos, \
                     count(*) FILTER (WHERE e.kind = 'document') AS docs, \
                     count(*) FILTER (WHERE e.kind = 'event') AS calendar, \
                     count(*) FILTER (WHERE e.kind = 'task') AS reminders, \
                     count(*) FILTER (WHERE e.kind = 'note') AS notes, \
                     count(*) FILTER (WHERE e.kind = 'person') AS people, \
                     count(*) FILTER (WHERE e.kind = 'transaction') AS money, \
                     count(*) FILTER (WHERE e.kind = 'workout') AS health \
                FROM edge x CROSS JOIN entity e ON e.id = x.from_id \
               WHERE x.to_id = :tag AND x.rel = 'tagged' AND e.deleted_at IS NULL",
        params: &[param("tag", ParamTy::Id)],
        reads: &["edge", "entity"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row: &Row<'_>| {
        let count = |name: &str| -> rusqlite::Result<u64> {
            Ok(u64::try_from(row.get::<_, i64>(name)?).unwrap_or_default())
        };
        Ok(Worn {
            photos: count("photos")?,
            docs: count("docs")?,
            calendar: count("calendar")?,
            reminders: count("reminders")?,
            notes: count("notes")?,
            people: count("people")?,
            money: count("money")?,
            health: count("health")?,
        })
    },
);

/// The live items of one kind that wear a tag, newest item first.
pub const WEARERS: Read<(String, String)> = read(
    ReadDecl {
        name: "tags.wearers",
        shape: Shape::PagedList,
        sql: "SELECT x.from_id AS id, e.title AS title \
                FROM edge x CROSS JOIN entity e ON e.id = x.from_id \
               WHERE x.to_id = :tag AND x.rel = 'tagged' AND x.from_id < :before_id \
                 AND e.deleted_at IS NULL AND e.kind = :kind AND e.kind <> 'locker_item' \
               ORDER BY x.from_id DESC LIMIT :n",
        params: &[param("tag", ParamTy::Id), param("kind", ParamTy::Text)],
        reads: &["edge", "entity"],
        across: &[],
        bound: 100,
        cursor: &[desc_id("id", "before_id")],
    },
    |row| Ok((id(row, "id")?, row.get("title")?)),
);

/// The most items of one app the tag's own page shows.
pub const FIRST: usize = 5;

/// The few newest items of one kind that wear a tag.
pub const NEWEST: Read<(String, String)> = read(
    ReadDecl {
        name: "tags.newest",
        shape: Shape::BoundedChild,
        sql: "SELECT id, title FROM ( \
                SELECT x.from_id AS id, e.title AS title \
                  FROM edge x CROSS JOIN entity e ON e.id = x.from_id \
                 WHERE x.to_id = :tag AND x.rel = 'tagged' AND e.deleted_at IS NULL \
                   AND e.kind = :kind AND e.kind <> 'locker_item' \
                 ORDER BY x.from_id DESC LIMIT 5) \
              LIMIT 6",
        params: &[param("tag", ParamTy::Id), param("kind", ParamTy::Text)],
        reads: &["edge", "entity"],
        across: &[],
        bound: FIRST,
        cursor: &[],
    },
    |row| Ok((id(row, "id")?, row.get("title")?)),
);

pub const READS: &[ReadDecl] = &[WORN.decl, WEARERS.decl, NEWEST.decl];
