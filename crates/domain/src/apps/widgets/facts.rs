use super::{Clock, batch::Batch};
use crate::read::{Args, ParamTy, Read, ReadDecl, Shape, param, read};
use centraid_vault::{
    commands::{medicine::Plan, widget::Source},
    contact_dates,
    id::{get_id, get_opt_id},
};

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Place {
    pub name: Option<String>,
    pub at: Option<(f64, f64)>,
}

#[derive(Debug)]
pub(super) struct Event {
    pub id: String,
    pub title: String,
    pub starts: String,
    pub ends: Option<String>,
    pub timing: String,
    pub rule: Option<String>,
    pub zone: Option<String>,
}

#[derive(Debug)]
pub(super) struct Exception {
    pub id: String,
    pub title: String,
    pub key: String,
    pub starts: Option<String>,
    pub ends: Option<String>,
    pub cancelled: bool,
    pub base: String,
    pub base_end: Option<String>,
    pub timing: String,
    pub place: Place,
}

#[derive(Debug)]
pub(super) struct Item {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub heading: Option<String>,
    pub text: Option<String>,
    pub date: Option<String>,
    pub currency: Option<String>,
    pub saved: Option<i64>,
    pub percent: Option<i64>,
}

#[derive(Debug)]
pub(super) struct Look {
    pub id: String,
    pub color: Option<String>,
    pub hash: Option<String>,
    pub media_type: Option<String>,
    pub photo: Option<String>,
    pub taken: Option<i64>,
    pub offset_min: Option<i64>,
    pub place: Option<String>,
}

#[derive(Debug)]
pub(super) struct Medicine {
    pub id: String,
    pub name: String,
    pub rev: i64,
    pub plan: Plan,
    pub recorded: String,
}

#[derive(Debug)]
pub(super) struct Payment {
    pub id: String,
    pub title: Option<String>,
    pub start: String,
    pub rule: String,
    pub effective: String,
    pub amount: Option<i64>,
    pub currency: Option<String>,
    pub decided: String,
    pub stopped: Option<String>,
    pub next: Option<String>,
}

#[derive(Debug)]
pub(super) struct Contact {
    pub id: String,
    pub name: String,
    pub cadence: i64,
    pub touched: Option<i64>,
    pub created: i64,
    pub event: Option<String>,
    pub zoned_event: Option<String>,
    pub payment: Option<String>,
    pub photo: Option<i64>,
    pub note: Option<i64>,
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Water {
    pub ml: f64,
    /// Every entry of the day, the deleted ones too: it only grows, so a glass added after an Undo
    /// is a new one.
    pub entries: i64,
    pub deleted: i64,
}

#[derive(Debug)]
pub(super) enum Fact {
    Item(Item),
    Look(Look),
    Dated(Event, bool),
    Water(Water),
    Medicine(Medicine),
    Birthday(String, String, String, Option<String>),
    Payment(Payment),
    Spent(String, String, i64),
    Slept(String, f64),
    Memory(String, Option<String>, i64),
    Event(Event),
    Exception(Exception),
    Ticked(i64),
    Contact(Contact),
    Task(Source, String, String, i64, Option<String>),
    Total(Source, i64),
    Place(String, Place, Option<i64>),
    Guest {
        event: String,
        name: String,
        id: String,
        avatar: Option<String>,
        birthday: Option<String>,
    },
    About(String, String, String, i64),
    Paper(String, String, String),
    Reach(String, Option<String>, Option<String>),
}

fn json<T: serde::de::DeserializeOwned>(r: &rusqlite::Row<'_>, pos: usize) -> rusqlite::Result<T> {
    serde_json::from_str(&r.get::<_, String>(pos)?).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(pos, rusqlite::types::Type::Text, Box::new(e))
    })
}

fn hash(r: &rusqlite::Row<'_>, pos: usize) -> rusqlite::Result<Option<String>> {
    Ok(r.get::<_, Option<Vec<u8>>>(pos)?
        .map(|b| centraid_vault::blob::encode_hash(&b)))
}

fn event(r: &rusqlite::Row<'_>) -> rusqlite::Result<Event> {
    Ok(Event {
        id: get_id(r, 1)?,
        title: r.get(2)?,
        starts: r.get(3)?,
        ends: r.get(4)?,
        timing: r.get(5)?,
        rule: r.get(6)?,
        zone: r.get(7)?,
    })
}

fn fact(r: &rusqlite::Row<'_>) -> rusqlite::Result<Fact> {
    let tag = r.get::<_, String>(0)?;
    let id = || get_id(r, 1);
    let title = || r.get::<_, String>(2);
    Ok(match tag.as_str() {
        "item" => Fact::Item(Item {
            id: id()?,
            title: title()?,
            kind: r.get(3)?,
            heading: r.get(4)?,
            text: r.get(5)?,
            date: r.get(6)?,
            currency: r.get(7)?,
            saved: r.get(8)?,
            percent: r.get(9)?,
        }),
        "look" => Fact::Look(Look {
            id: id()?,
            color: r.get(2)?,
            hash: hash(r, 3)?,
            media_type: r.get(4)?,
            photo: get_opt_id(r, 5)?,
            taken: r.get(6)?,
            offset_min: r.get(7)?,
            place: r.get(8)?,
        }),
        "dated" => Fact::Dated(event(r)?, r.get(8)?),
        "water" => Fact::Water(Water {
            ml: r.get(3)?,
            entries: r.get(4)?,
            deleted: r.get(5)?,
        }),
        "medicine" => Fact::Medicine(Medicine {
            id: id()?,
            name: title()?,
            rev: r.get(3)?,
            plan: Plan {
                starts_on: r.get(4)?,
                rule: r.get(5)?,
                times: json(r, 6)?,
                note: None,
                supply: None,
                dose: String::new(),
            },
            recorded: r.get::<_, Option<String>>(7)?.unwrap_or_default(),
        }),
        "birthday" => Fact::Birthday(id()?, title()?, r.get(3)?, hash(r, 4)?),
        "payment" => Fact::Payment(Payment {
            id: id()?,
            title: r.get(2)?,
            start: r.get(3)?,
            rule: r.get(4)?,
            effective: r.get(5)?,
            amount: r.get(6)?,
            currency: r.get(7)?,
            decided: r.get::<_, Option<String>>(8)?.unwrap_or_default(),
            stopped: r.get(9)?,
            next: r.get(10)?,
        }),
        "spent" => Fact::Spent(title()?, r.get(3)?, r.get(4)?),
        "slept" => Fact::Slept(r.get(3)?, r.get(4)?),
        "memory" => Fact::Memory(id()?, r.get(2)?, r.get(3)?),
        "event" => Fact::Event(event(r)?),
        "exception" => {
            let place = r.get::<_, String>(10)?;
            let (name, at) = place.rsplit_once('|').unwrap_or_default();
            Fact::Exception(Exception {
                id: id()?,
                title: title()?,
                key: r.get(3)?,
                starts: r.get(4)?,
                ends: r.get(5)?,
                cancelled: r.get(6)?,
                base: r.get(7)?,
                base_end: r.get(8)?,
                timing: r.get(9)?,
                place: Place {
                    name: (!name.is_empty()).then(|| name.to_owned()),
                    at: at
                        .split_once(',')
                        .and_then(|(lat, lon)| lat.parse().ok().zip(lon.parse().ok())),
                },
            })
        }
        "ticked" => Fact::Ticked(r.get(3)?),
        "touch" => Fact::Contact(Contact {
            id: id()?,
            name: title()?,
            cadence: r.get(3)?,
            touched: r.get(4)?,
            created: r.get(5)?,
            event: r.get(6)?,
            zoned_event: r.get(7)?,
            payment: r.get(8)?,
            photo: r.get(9)?,
            note: r.get(10)?,
        }),
        "place" => Fact::Place(
            id()?,
            Place {
                name: r.get(2)?,
                at: r.get::<_, Option<f64>>(3)?.zip(r.get::<_, Option<f64>>(4)?),
            },
            r.get(5)?,
        ),
        "guest" => Fact::Guest {
            event: id()?,
            name: title()?,
            id: get_id(r, 3)?,
            avatar: hash(r, 4)?,
            birthday: r.get(5)?,
        },
        "about" => Fact::About(id()?, title()?, get_id(r, 3)?, r.get(4)?),
        "paper" => Fact::Paper(id()?, title()?, get_id(r, 3)?),
        "reach" => Fact::Reach(id()?, r.get(2)?, hash(r, 3)?),
        name => {
            let source = match name.trim_end_matches("_total") {
                "list" => Source::List,
                "filter" => Source::Filter,
                "reminders" => Source::Reminders,
                _ => return Err(rusqlite::Error::InvalidQuery),
            };
            if name.ends_with("_total") {
                Fact::Total(source, r.get(3)?)
            } else {
                Fact::Task(source, id()?, title()?, r.get(3)?, r.get(4)?)
            }
        }
    })
}

macro_rules! tasks {
    ($name:literal,$from:expr,$index:literal,$test:expr,$order:expr) => {
        concat!(" UNION ALL SELECT '",$name,"_total',NULL,NULL,count(*),NULL,NULL,NULL,NULL,NULL,NULL,NULL FROM ",$from,
        " entity e INDEXED BY ",$index," CROSS JOIN task t ON t.id=e.id LEFT JOIN entity p ON p.id=e.parent_id WHERE e.kind='task' AND e.deleted_at IS NULL AND t.status='open' AND ",$test,
        " UNION ALL SELECT * FROM (SELECT '",$name,"',e.id,e.title,e.edit_version,t.due,NULL,NULL,NULL,NULL,NULL,NULL FROM ",$from,
        " task t INDEXED BY task_open_by_date CROSS JOIN entity e ON e.id=t.id LEFT JOIN entity p ON p.id=e.parent_id WHERE t.due_order>='' AND t.status='open' AND e.deleted_at IS NULL AND ",$order,"='date' AND ",$test," ORDER BY t.due_order,t.id LIMIT 4)",
        " UNION ALL SELECT * FROM (SELECT '",$name,"',e.id,e.title,e.edit_version,t.due,NULL,NULL,NULL,NULL,NULL,NULL FROM ",$from,
        " task t INDEXED BY task_open_by_priority CROSS JOIN entity e ON e.id=t.id LEFT JOIN entity p ON p.id=e.parent_id WHERE t.priority_order>=0 AND t.status='open' AND e.deleted_at IS NULL AND ",$order,"='priority' AND ",$test," ORDER BY t.priority_order,t.due_order,t.id LIMIT 4)",
        " UNION ALL SELECT * FROM (SELECT '",$name,"',e.id,e.title,e.edit_version,t.due,NULL,NULL,NULL,NULL,NULL,NULL FROM ",$from,
        " entity e INDEXED BY entity_by_title_nocase CROSS JOIN task t ON t.id=e.id LEFT JOIN entity p ON p.id=e.parent_id WHERE e.kind='task' AND e.deleted_at IS NULL AND t.status='open' AND ",$order,"='name' AND ",$test," ORDER BY e.title COLLATE NOCASE,e.created_at,e.id LIMIT 4)")
    };
}

pub(super) const FEED: Read<Fact> = read(
    ReadDecl {
        name: "widgets.feed",
        shape: Shape::Aggregate,
        sql: concat!(
            include_str!("feed.sql"),
            " UNION ALL SELECT * FROM (SELECT 'touch',e.id,e.title,p.cadence_days,p.last_touch_at,e.created_at,",
            contact_dates!(),
            " FROM person p INDEXED BY person_by_cadence CROSS JOIN entity e ON e.id=p.id WHERE :touch AND p.cadence_days IS NOT NULL AND e.deleted_at IS NULL AND e.id<>(SELECT self_id FROM vault WHERE id=1) LIMIT 200)",
            tasks!(
                "list",
                "",
                "entity_by_home",
                " :list<>x'' AND e.parent_id=:list",
                ":list_order"
            ),
            " UNION ALL SELECT * FROM (SELECT 'list',e.id,e.title,e.edit_version,t.due,NULL,NULL,NULL,NULL,NULL,NULL FROM entity e INDEXED BY entity_by_home CROSS JOIN task t ON t.id=e.id WHERE :list<>x'' AND :list_order='' AND e.parent_id=:list AND e.kind='task' AND e.deleted_at IS NULL AND t.status='open' ORDER BY e.updated_at DESC,e.id DESC LIMIT 4)",
            tasks!(
                "filter",
                "task_filter f CROSS JOIN ",
                "entity_by_title",
                concat!("f.id=:filter ", include_str!("filter.sql")),
                "coalesce(nullif(:filter_order,''),f.sort)"
            ),
            tasks!(
                "reminders",
                "",
                "entity_by_title",
                " :reminders AND (t.due<iif(t.due_timing='zoned',:end,:tomorrow) OR t.scheduled_on=:day)",
                ":reminder_order"
            ),
            " LIMIT 900"
        ),
        params: &[
            param("slot0", ParamTy::OptId),
            param("slot1", ParamTy::OptId),
            param("slot2", ParamTy::OptId),
            param("slot3", ParamTy::OptId),
            param("slot4", ParamTy::OptId),
            param("slot5", ParamTy::OptId),
            param("day", ParamTy::Day),
            param("today", ParamTy::Day),
            param("tomorrow", ParamTy::Day),
            param("until", ParamTy::Day),
            param("week_day", ParamTy::Day),
            param("month_day", ParamTy::Day),
            param("start", ParamTy::Text),
            param("end", ParamTy::Text),
            param("week_end", ParamTy::Text),
            param("month_end", ParamTy::Text),
            param("start_ms", ParamTy::Int),
            param("end_ms", ParamTy::Int),
            param("now", ParamTy::Int),
            param("now_utc", ParamTy::Text),
            param("now_text", ParamTy::Text),
            param("years", ParamTy::Text),
            param("epoch_day", ParamTy::Int),
            param("offset", ParamTy::Int),
            param("amounts", ParamTy::Int),
            param("water", ParamTy::Int),
            param("medicines", ParamTy::Int),
            param("payments", ParamTy::Int),
            param("events", ParamTy::Int),
            param("birthdays", ParamTy::Int),
            param("next_birthday", ParamTy::Int),
            param("spending", ParamTy::Int),
            param("sleep", ParamTy::Int),
            param("touch", ParamTy::Int),
            param("memories", ParamTy::Int),
            param("hidden", ParamTy::Ids),
            param("list", ParamTy::OptId),
            param("filter", ParamTy::OptId),
            param("list_order", ParamTy::Text),
            param("filter_order", ParamTy::Text),
            param("reminders", ParamTy::Int),
            param("reminder_order", ParamTy::Text),
        ],
        reads: &["entity"],
        across: &[
            "vault",
            "note",
            "goal",
            "goal_entry",
            "account",
            "grouping",
            "photo",
            "place",
            "document",
            "person",
            "person_date",
            "edge",
            "reading",
            "measurement",
            "medicine_plan",
            "medicine_dose",
            "money_repeat",
            "money_repeat_term",
            "money_repeat_day",
            "txn",
            "transfer",
            "event",
            "event_guest",
            "occurrence",
            "task",
            "task_filter",
            "task_filter_pick",
        ],
        bound: 900,
        cursor: &[],
    },
    fact,
);

pub(super) const NEAR: Read<Fact> = read(
    ReadDecl {
        name: "widgets.near",
        shape: Shape::BoundedChild,
        sql: include_str!("near.sql"),
        params: &[
            param("near0", ParamTy::OptId),
            param("near1", ParamTy::OptId),
            param("near2", ParamTy::OptId),
            param("near3", ParamTy::OptId),
            param("near4", ParamTy::OptId),
            param("near5", ParamTy::OptId),
            param("near6", ParamTy::OptId),
            param("near7", ParamTy::OptId),
            param("person", ParamTy::OptId),
        ],
        reads: &["event", "event_guest", "person", "contact_point"],
        across: &["entity", "vault", "person_date", "edge", "task", "document"],
        bound: 160,
        cursor: &[],
    },
    fact,
);

pub(super) const NEAR_SLOTS: [&str; 8] = [
    "near0", "near1", "near2", "near3", "near4", "near5", "near6", "near7",
];

pub(super) type Run<'a> =
    &'a dyn Fn(&Read<Fact>, &Args) -> Result<Vec<Fact>, crate::read::ReadError>;

pub(super) fn gather(
    run: Run<'_>,
    clock: &Clock<'_>,
    batch: &Batch<'_>,
) -> Result<Vec<Fact>, crate::read::ReadError> {
    let args = batch
        .args(clock)
        .ok_or(crate::read::ReadError::StaleCursor)?;
    let mut facts = run(&FEED, &args)?;
    if let Some(args) = batch.near(clock, &facts) {
        facts.extend(run(&NEAR, &args)?);
    }
    Ok(facts)
}
