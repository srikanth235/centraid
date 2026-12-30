use crate::civil::{civil_day, day_start, shift_day};
use crate::kind::{KindDecl, Trash};
use crate::read::{Args, ParamTy, Read, ReadDecl, Shape, asc_id, param, read};
use centraid_vault::commands::widget::{Order, Recipe, Source};
use centraid_vault::id::{get_id, get_opt_id};
use centraid_vault::time::FireZone;

#[derive(Debug, Clone)]
pub struct Saved {
    pub id: String,
    pub title: String,
    pub rev: i64,
    pub deleted: bool,
    pub recipe: Recipe,
}

fn decode(row: &rusqlite::Row<'_>, pos: usize) -> rusqlite::Result<Recipe> {
    serde_json::from_str(&row.get::<_, String>(pos)?).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(pos, rusqlite::types::Type::Text, Box::new(e))
    })
}

pub const SAVED: Read<Saved> = read(
    ReadDecl {
        name: "widgets.saved",
        shape: Shape::PagedList,
        sql: "SELECT e.id,e.title,e.edit_version,e.deleted_at IS NOT NULL,w.recipe,e.created_at
              FROM entity e INDEXED BY entity_by_created CROSS JOIN widget w ON w.id=e.id
              WHERE e.kind='widget' AND (e.created_at,e.id)>(:a,:b)
              ORDER BY e.created_at,e.id LIMIT :n",
        params: &[],
        reads: &["widget"],
        across: &["entity"],
        bound: 50,
        cursor: &[crate::read::asc_int("created_at", "a"), asc_id("id", "b")],
    },
    |r| {
        Ok(Saved {
            id: get_id(r, 0)?,
            title: r.get(1)?,
            rev: r.get(2)?,
            deleted: r.get(3)?,
            recipe: decode(r, 4)?,
        })
    },
);

pub const PLACED: Read<Saved> = read(
    ReadDecl {
        name: "widgets.placed",
        shape: Shape::BoundedChild,
        sql: "SELECT e.id,e.title,e.edit_version,e.deleted_at IS NOT NULL,w.recipe,e.created_at
              FROM entity e INDEXED BY entity_by_created CROSS JOIN widget w ON w.id=e.id
              WHERE e.kind='widget' AND e.deleted_at IS NULL AND instr(:ids,e.id)>0
              ORDER BY e.created_at,e.id LIMIT 33",
        params: &[param("ids", ParamTy::Ids)],
        reads: &["widget"],
        across: &["entity"],
        bound: 32,
        cursor: &[],
    },
    SAVED.row,
);

pub const HAS_MORNING: Read<bool> = read(
    ReadDecl {
        name: "widgets.has_morning",
        shape: Shape::Aggregate,
        sql: "SELECT count(*) > 0 FROM widget w INDEXED BY widget_by_layout
              CROSS JOIN entity e ON e.id=w.id WHERE w.layout='morning' AND e.deleted_at IS NULL",
        params: &[],
        reads: &["widget"],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    |r| r.get(0),
);

#[derive(Debug)]
pub(crate) struct Event {
    pub id: String,
    pub title: String,
    pub starts: String,
    pub ends: Option<String>,
    pub timing: String,
    pub rule: Option<String>,
    pub zone: Option<String>,
}

#[derive(Debug)]
pub(crate) enum Fact {
    State(Option<String>, i64, i64, Option<Recipe>),
    Item {
        id: String,
        title: String,
        kind: String,
        heading: Option<String>,
        text: Option<String>,
        birthday: Option<String>,
        currency: Option<String>,
        target: Option<i64>,
        saved: Option<i64>,
        photo: Option<String>,
    },
    Water(f64, i64),
    Medicine(
        String,
        String,
        i64,
        centraid_vault::commands::medicine::Plan,
        String,
    ),
    Birthday(String, String, String),
    Payment {
        id: String,
        title: Option<String>,
        start: String,
        rule: String,
        effective: String,
        amount: Option<i64>,
        currency: Option<String>,
        decided: String,
        stopped: Option<String>,
        next: Option<String>,
    },
    Event(Event),
    Exception(
        String,
        String,
        String,
        Option<String>,
        Option<String>,
        bool,
        String,
        Option<String>,
        String,
    ),
    Task(Source, String, String, i64, Option<String>),
    Total(Source, i64),
}

fn fact(r: &rusqlite::Row<'_>) -> rusqlite::Result<Fact> {
    let tag = r.get::<_, String>(0)?;
    let id = || get_id(r, 1);
    let title = || r.get::<_, String>(2);
    Ok(match tag.as_str() {
        "state" => Fact::State(
            get_opt_id(r, 1)?,
            r.get::<_, Option<i64>>(3)?.unwrap_or_default(),
            r.get(4)?,
            r.get::<_, Option<String>>(5)?
                .map(|_| decode(r, 5))
                .transpose()?,
        ),
        "source" => Fact::Item {
            id: id()?,
            title: title()?,
            kind: r.get(3)?,
            heading: r.get(4)?,
            text: r.get(5)?,
            birthday: r.get(6)?,
            currency: r.get(7)?,
            target: r.get(8)?,
            saved: r.get(9)?,
            photo: get_opt_id(r, 10)?,
        },
        "water" => Fact::Water(r.get(3)?, r.get(4)?),
        "medicine" => Fact::Medicine(
            id()?,
            title()?,
            r.get(3)?,
            centraid_vault::commands::medicine::Plan {
                starts_on: r.get(4)?,
                rule: r.get(5)?,
                times: serde_json::from_str(&r.get::<_, String>(6)?).map_err(|e| {
                    rusqlite::Error::FromSqlConversionFailure(
                        6,
                        rusqlite::types::Type::Text,
                        Box::new(e),
                    )
                })?,
                note: None,
                supply: None,
                dose: String::new(),
            },
            r.get::<_, Option<String>>(7)?.unwrap_or_default(),
        ),
        "birthday" => Fact::Birthday(id()?, title()?, r.get(3)?),
        "payment" => Fact::Payment {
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
        },
        "event" => Fact::Event(Event {
            id: id()?,
            title: title()?,
            starts: r.get(3)?,
            ends: r.get(4)?,
            timing: r.get(5)?,
            rule: r.get(6)?,
            zone: r.get(7)?,
        }),
        "exception" => Fact::Exception(
            id()?,
            title()?,
            r.get(3)?,
            r.get(4)?,
            r.get(5)?,
            r.get(6)?,
            r.get(7)?,
            r.get(8)?,
            r.get(9)?,
        ),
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
        " task t INDEXED BY task_open_by_date CROSS JOIN entity e ON e.id=t.id LEFT JOIN entity p ON p.id=e.parent_id WHERE t.due_order>='' AND t.status='open' AND e.deleted_at IS NULL AND ",$order,"='date' AND ",$test," ORDER BY t.due_order,t.id LIMIT 7)",
        " UNION ALL SELECT * FROM (SELECT '",$name,"',e.id,e.title,e.edit_version,t.due,NULL,NULL,NULL,NULL,NULL,NULL FROM ",$from,
        " task t INDEXED BY task_open_by_priority CROSS JOIN entity e ON e.id=t.id LEFT JOIN entity p ON p.id=e.parent_id WHERE t.priority_order>=0 AND t.status='open' AND e.deleted_at IS NULL AND ",$order,"='priority' AND ",$test," ORDER BY t.priority_order,t.due_order,t.id LIMIT 7)",
        " UNION ALL SELECT * FROM (SELECT '",$name,"',e.id,e.title,e.edit_version,t.due,NULL,NULL,NULL,NULL,NULL,NULL FROM ",$from,
        " entity e INDEXED BY entity_by_title_nocase CROSS JOIN task t ON t.id=e.id LEFT JOIN entity p ON p.id=e.parent_id WHERE e.kind='task' AND e.deleted_at IS NULL AND t.status='open' AND ",$order,"='name' AND ",$test," ORDER BY e.title COLLATE NOCASE,e.created_at,e.id LIMIT 7)")
    };
}

pub(crate) const FEED: Read<Fact> = read(
    ReadDecl {
        name: "widgets.feed",
        shape: Shape::Aggregate,
        sql: concat!(
            include_str!("feed.sql"),
            tasks!(
                "list",
                "",
                "entity_by_home",
                " :list<>x'' AND e.parent_id=:list",
                ":list_order"
            ),
            " UNION ALL SELECT * FROM (SELECT 'list',e.id,e.title,e.edit_version,t.due,NULL,NULL,NULL,NULL,NULL,NULL FROM entity e INDEXED BY entity_by_home CROSS JOIN task t ON t.id=e.id WHERE :list<>x'' AND :list_order='' AND e.parent_id=:list AND e.kind='task' AND e.deleted_at IS NULL AND t.status='open' ORDER BY e.updated_at DESC,e.id DESC LIMIT 7)",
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
                " :reminders AND ((t.due>=iif(t.due_timing='zoned',:start,:day) AND t.due<iif(t.due_timing='zoned',:end,:tomorrow)) OR (t.due IS NULL AND t.scheduled_on=:day))",
                ":reminder_order"
            ),
            " LIMIT 430"
        ),
        params: &[
            param("widget", ParamTy::OptId),
            param("slot0", ParamTy::OptId),
            param("slot1", ParamTy::OptId),
            param("slot2", ParamTy::OptId),
            param("slot3", ParamTy::OptId),
            param("slot4", ParamTy::OptId),
            param("slot5", ParamTy::OptId),
            param("day", ParamTy::Day),
            param("tomorrow", ParamTy::Day),
            param("until", ParamTy::Day),
            param("week_day", ParamTy::Day),
            param("month_day", ParamTy::Day),
            param("start", ParamTy::Text),
            param("end", ParamTy::Text),
            param("week_end", ParamTy::Text),
            param("month_end", ParamTy::Text),
            param("amounts", ParamTy::Int),
            param("water", ParamTy::Int),
            param("medicines", ParamTy::Int),
            param("payments", ParamTy::Int),
            param("events", ParamTy::Int),
            param("birthdays", ParamTy::Int),
            param("hidden", ParamTy::Ids),
            param("list", ParamTy::OptId),
            param("filter", ParamTy::OptId),
            param("list_order", ParamTy::Text),
            param("filter_order", ParamTy::Text),
            param("reminders", ParamTy::Int),
            param("reminder_order", ParamTy::Text),
        ],
        reads: &["widget"],
        across: &[
            "entity",
            "vault",
            "note",
            "goal",
            "goal_entry",
            "account",
            "photo",
            "person_date",
            "edge",
            "reading",
            "medicine_plan",
            "medicine_dose",
            "money_repeat",
            "money_repeat_term",
            "money_repeat_day",
            "event",
            "occurrence",
            "task",
            "task_filter",
            "task_filter_pick",
        ],
        bound: 430,
        cursor: &[],
    },
    fact,
);

pub const TRASH: Read<super::Trashed> = super::trash!("widgets.trash", "'widget'");

pub const KINDS: &[KindDecl] = &[KindDecl::new(
    "widget",
    "shared",
    "widget",
    "widgets",
    Trash::Listed("widgets.trash"),
)];

pub const READS: &[ReadDecl] = &[
    TRASH.decl,
    SAVED.decl,
    PLACED.decl,
    CHOICES.decl,
    HAS_MORNING.decl,
    FEED.decl,
];

mod draw;
mod schedule;
pub use draw::{Action, Line, Target, Widget, display_title};

pub struct Clock<'a> {
    pub now: i64,
    pub zone: &'a FireZone,
    pub twelve: bool,
    pub hidden: &'a [String],
}

impl Clock<'_> {
    fn day(&self) -> String {
        civil_day(self.zone.zoned_parts(self.now))
    }
    fn args(&self, saved: &Saved) -> Option<Args> {
        let recipe = &saved.recipe;
        let day = self.day();
        let tomorrow = shift_day(&day, 1)?;
        let week = shift_day(&day, 8)?;
        let month = shift_day(&day, 31)?;
        let start = |date: &str| day_start(self.zone, date);
        let part = |source| recipe.parts.iter().find(|p| p.source == source && !p.off);
        let on = |source| i64::from(part(source).is_some());
        let item = |source| {
            part(source)
                .and_then(|p| p.item_id.as_deref())
                .unwrap_or_default()
        };
        let sort = |source| match part(source).and_then(|p| p.order) {
            Some(Order::Name) => "name",
            Some(Order::Priority) => "priority",
            Some(Order::Date) => "date",
            None if source == Source::Reminders => "date",
            None => "",
        };
        let mut args = Args::new()
            .text("widget", &saved.id)
            .day("day", &day)
            .day("tomorrow", &tomorrow)
            .day(
                "until",
                shift_day(
                    &day,
                    match recipe.layout {
                        centraid_vault::commands::widget::Layout::Week => 7,
                        _ => 2,
                    },
                )?,
            )
            .day("week_day", &week)
            .day("month_day", &month)
            .text("start", start(&day)?)
            .text("end", start(&tomorrow)?)
            .text("week_end", start(&week)?)
            .text("month_end", start(&month)?)
            .int("amounts", i64::from(recipe.show_amounts))
            .int("water", on(Source::Water))
            .int("medicines", on(Source::Medicines))
            .int("events", on(Source::Events))
            .int("birthdays", on(Source::Birthdays))
            .int("payments", on(Source::Payments))
            .text("list", item(Source::List))
            .text("filter", item(Source::Filter))
            .text("list_order", sort(Source::List))
            .text("filter_order", sort(Source::Filter))
            .text("reminder_order", sort(Source::Reminders))
            .int("reminders", on(Source::Reminders))
            .ids("hidden", self.hidden);
        for (i, key) in ["slot0", "slot1", "slot2", "slot3", "slot4", "slot5"]
            .into_iter()
            .enumerate()
        {
            args = args.text(
                key,
                recipe
                    .parts
                    .get(i)
                    .filter(|p| !p.off)
                    .and_then(|p| p.item_id.as_deref())
                    .unwrap_or_default(),
            );
        }
        Some(args)
    }
}

impl Saved {
    #[must_use]
    pub fn preview(title: String, recipe: Recipe) -> Self {
        Self {
            id: String::new(),
            title,
            rev: 0,
            deleted: false,
            recipe,
        }
    }
}

pub fn render(
    reader: &crate::read::Reader,
    clock: &Clock<'_>,
    saved: &Saved,
) -> Result<Widget, crate::read::ReadError> {
    preview(reader, clock, saved).map(|(card, _)| card)
}

pub fn preview(
    reader: &crate::read::Reader,
    clock: &Clock<'_>,
    saved: &Saved,
) -> Result<(Widget, Vec<Choice>), crate::read::ReadError> {
    if !saved.recipe.valid() || saved.deleted {
        return Ok((Widget::missing(saved), Vec::new()));
    }
    let args = clock
        .args(saved)
        .ok_or(crate::read::ReadError::StaleCursor)?;
    let facts = reader.run(&FEED, &args)?.rows;
    let choices = facts
        .iter()
        .filter_map(|fact| {
            let Fact::Item {
                id,
                kind,
                title,
                heading,
                ..
            } = fact
            else {
                return None;
            };
            saved
                .recipe
                .parts
                .iter()
                .any(|part| {
                    part.item_id.as_ref() == Some(id)
                        && part.source.kind().is_some_and(|k| k.as_str() == kind)
                })
                .then(|| Choice {
                    id: id.clone(),
                    title: if title.is_empty() {
                        heading.clone().unwrap_or_default()
                    } else {
                        title.clone()
                    },
                })
        })
        .collect();
    Ok((draw::draw(&facts, clock, saved), choices))
}

#[must_use]
pub fn watches(table: &str) -> bool {
    FEED.decl.tables().any(|t| t == table)
}

pub fn render_on(
    connection: &rusqlite::Connection,
    clock: &Clock<'_>,
    saved: &Saved,
) -> Result<Widget, crate::read::ReadError> {
    if !saved.recipe.valid() || saved.deleted {
        return Ok(Widget::missing(saved));
    }
    let args = clock
        .args(saved)
        .ok_or(crate::read::ReadError::StaleCursor)?;
    let facts = crate::read::door::run_on(connection, &FEED, &args)?.rows;
    Ok(draw::draw(&facts, clock, saved))
}

#[derive(Debug)]
pub struct Choice {
    pub id: String,
    pub title: String,
}

pub const CHOICES: Read<Choice> = read(
    ReadDecl {
        name: "widgets.choices",
        shape: Shape::PagedList,
        sql: "SELECT e.id,e.title,coalesce(nullif(e.title,''),n.sort_title,'') AS label
             FROM entity e INDEXED BY entity_by_title LEFT JOIN note n ON n.id=e.id
             WHERE e.kind=:source AND e.kind IN ('task_list','task_filter','person','note','goal','album')
             AND e.deleted_at IS NULL AND (e.title,e.id)>(:a,:b)
             ORDER BY e.title,e.id LIMIT :n",
        params: &[param("source", ParamTy::Text)],
        reads: &["entity", "note"],
        across: &[],
        bound: 50,
        cursor: &[crate::read::asc("title","a"),asc_id("id","b")],
    },
    |row| Ok(Choice { id:get_id(row,0)?, title:row.get(2)? })
);

#[must_use]
pub const fn dependencies() -> &'static ReadDecl {
    &FEED.decl
}
