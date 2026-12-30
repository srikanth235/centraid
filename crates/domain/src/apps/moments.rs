//! When each of many found items is, so an answer can put them in order before it draws any.

use crate::read::{Args, Param, ParamTy, Read, ReadDecl, Shape, param, read};

use super::{id, opt_instant};

/// The most items one read answers for.
pub const BATCH: usize = 100;

macro_rules! names {
    ($($ten:literal)+) => {
        [$([
            concat!("m", $ten, "0"), concat!("m", $ten, "1"), concat!("m", $ten, "2"),
            concat!("m", $ten, "3"), concat!("m", $ten, "4"), concat!("m", $ten, "5"),
            concat!("m", $ten, "6"), concat!("m", $ten, "7"), concat!("m", $ten, "8"),
            concat!("m", $ten, "9"),
        ]),+]
    };
}

macro_rules! slots {
    ($($ten:literal)+) => {
        concat!("x''" $(,
            ", :m", $ten, "0, :m", $ten, "1, :m", $ten, "2, :m", $ten, "3, :m", $ten, "4, :m",
            $ten, "5, :m", $ten, "6, :m", $ten, "7, :m", $ten, "8, :m", $ten, "9"
        )+)
    };
}

const NAMES: [[&str; 10]; BATCH / 10] = names!(0 1 2 3 4 5 6 7 8 9);

const IDS: [Param; BATCH] = {
    let mut all = [param("", ParamTy::OptId); BATCH];
    let mut at = 0;
    while at < BATCH {
        all[at] = param(NAMES[at / 10][at % 10], ParamTy::OptId);
        at += 1;
    }
    all
};

/// The arguments for up to [`BATCH`] items.
#[must_use]
pub fn args(ids: &[String]) -> Args {
    NAMES
        .iter()
        .flatten()
        .enumerate()
        .fold(Args::new(), |args, (at, name)| {
            args.text(name, ids.get(at).map_or("", String::as_str))
        })
}

/// An item and its own day or time as written, or its instant in UTC.
pub type Moment = (String, Option<String>);

fn written(row: &rusqlite::Row<'_>, column: &str) -> rusqlite::Result<Option<String>> {
    row.get(column)
}

macro_rules! moments {
    ($name:literal, $table:literal, $column:literal, $at:expr) => {
        read(
            ReadDecl {
                name: $name,
                shape: Shape::BoundedChild,
                sql: concat!(
                    "SELECT i.id, i.",
                    $column,
                    " AS at FROM ",
                    $table,
                    " i WHERE i.id IN (",
                    slots!(0 1 2 3 4 5 6 7 8 9),
                    ") LIMIT 101"
                ),
                params: &IDS,
                reads: &[$table],
                across: &[],
                bound: BATCH,
                cursor: &[],
            },
            |row| Ok((id(row, "id")?, $at(row, "at")?)),
        )
    };
}

const TASKS: Read<Moment> = moments!("moments.tasks", "task", "due", written);
const EVENTS: Read<Moment> = moments!("moments.events", "event", "starts", written);
const PAYMENTS: Read<Moment> = moments!("moments.payments", "txn", "posted_on", written);
const PHOTOS: Read<Moment> = moments!("moments.photos", "photo", "effective_at", opt_instant);
const WORKOUTS: Read<Moment> = moments!("moments.workouts", "activity", "starts", opt_instant);

/// The read for a kind of item that has a moment of its own.
#[must_use]
pub fn of(kind: &str) -> Option<&'static Read<Moment>> {
    match kind {
        "task" => Some(&TASKS),
        "event" => Some(&EVENTS),
        "transaction" => Some(&PAYMENTS),
        "photo" => Some(&PHOTOS),
        "workout" => Some(&WORKOUTS),
        _ => None,
    }
}

pub const READS: &[ReadDecl] = &[
    TASKS.decl,
    EVENTS.decl,
    PAYMENTS.decl,
    PHOTOS.decl,
    WORKOUTS.decl,
];
