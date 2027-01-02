use crate::apps::{id, instant};
use crate::read::{DEFAULT_PAGE, ParamTy, Read, ReadDecl, Shape, desc_id, desc_int, param, read};
use centraid_vault::commands::water::{SIZES_SQL, Sizes};

pub const SIZES: Read<Sizes> = read(
    ReadDecl {
        name: "health.water_sizes",
        shape: Shape::BoundedChild,
        sql: SIZES_SQL,
        params: &[],
        reads: &["reading"],
        across: &["entity", "vault"],
        bound: 1,
        cursor: &[],
    },
    Sizes::of,
);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drink {
    pub id: String,
    pub rev: i64,
    pub at: String,
    pub offset_min: i64,
    pub size: String,
    pub ml: i64,
}

pub const DAY: Read<Drink> = read(
    ReadDecl {
        name: "health.water_day",
        shape: Shape::PagedList,
        sql: "SELECT r.id,e.edit_version,r.at,r.offset_min,r.context,CAST(r.value AS INTEGER) AS ml
              FROM reading r INDEXED BY water_by_day CROSS JOIN entity e ON e.id=r.id
              WHERE r.person_id=(SELECT self_id FROM vault WHERE id=1)
                AND r.metric='water_ml' AND r.water_day=:day AND e.deleted_at IS NULL
                AND (r.at,r.id)<(:a,:b) ORDER BY r.at DESC,r.id DESC LIMIT :n",
        params: &[param("day", ParamTy::Day)],
        reads: &["reading"],
        across: &["entity", "vault"],
        bound: DEFAULT_PAGE,
        cursor: &[desc_int("at", "a"), desc_id("id", "b")],
    },
    |row| {
        Ok(Drink {
            id: id(row, "id")?,
            rev: row.get("edit_version")?,
            at: instant(row, "at")?,
            offset_min: row.get("offset_min")?,
            size: row.get("context")?,
            ml: row.get("ml")?,
        })
    },
);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Day {
    pub day: String,
    pub drinks: i64,
    pub ml: i64,
}

pub const WEEK: Read<Day> = read(
    ReadDecl {
        name: "health.water_week",
        shape: Shape::Aggregate,
        sql: "SELECT r.water_day,count(*) AS drinks,sum(CAST(r.value AS INTEGER)) AS ml
              FROM reading r INDEXED BY water_by_day CROSS JOIN entity e ON e.id=r.id
              WHERE r.person_id=(SELECT self_id FROM vault WHERE id=1)
                AND r.metric='water_ml' AND e.deleted_at IS NULL
                AND r.water_day BETWEEN date(:day,'-6 days') AND :day
              GROUP BY r.water_day ORDER BY r.water_day",
        params: &[param("day", ParamTy::Day)],
        reads: &["reading"],
        across: &["entity", "vault"],
        bound: 7,
        cursor: &[],
    },
    |row| {
        Ok(Day {
            day: row.get("water_day")?,
            drinks: row.get("drinks")?,
            ml: row.get("ml")?,
        })
    },
);
