use crate::civil::civil_day;
use crate::kind::{KindDecl, Trash};
use crate::read::{Args, ParamTy, Read, ReadDecl, ReadError, Reader, Shape, asc_id, param, read};
use centraid_vault::commands::widget::{Layout, Look, MY_DAY, Part, Recipe, Size, Source};
use centraid_vault::id::get_id;
use centraid_vault::time::FireZone;

mod batch;
mod card;
mod day;
mod draw;
mod facts;
mod schedule;

pub use card::{
    Action, Bar, Dose, DoseState, Drawing, Picture, Ribbon, Row, Sky, Target, Tone, Widget,
};

use batch::Batch;
use facts::{FEED, Fact, NEAR, Run, gather};

/// How long before it starts an event counts down.
const LAST_HOUR: i64 = 3_600_000;
/// The most cards made ahead for one widget: enough for today and tomorrow.
const MOST_AHEAD: usize = 32;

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
        bound: 12,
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
    DATES.decl,
    READY.decl,
    FEED.decl,
    NEAR.decl,
];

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
}

impl Saved {
    #[must_use]
    pub const fn preview(title: String, recipe: Recipe) -> Self {
        Self {
            id: String::new(),
            title,
            rev: 0,
            deleted: false,
            recipe,
        }
    }

    fn drawable(&self) -> bool {
        !self.deleted && (self.recipe.valid() || shipped(&self.id).is_some())
    }
}

const fn shows_numbers(recipe: &Recipe) -> bool {
    recipe.show_amounts
}

/// The member's name for a widget, without a figure they asked to keep off the Home Screen.
#[must_use]
pub fn display_title(saved: &Saved) -> String {
    let money = saved
        .recipe
        .parts
        .iter()
        .any(|p| matches!(p.source, Source::Goal | Source::Payments));
    draw::safe_name(
        &saved.title,
        "Widget",
        !money || shows_numbers(&saved.recipe),
    )
}

/// The widgets every phone offers without making one, by the key the phone asks for.
#[must_use]
pub fn shipped(key: &str) -> Option<Saved> {
    let single = |size, parts: Vec<Part>| Recipe {
        size,
        parts,
        ..Recipe::single(Part::new(Source::Events, None))
    };
    let one = |size, source| single(size, vec![Part::new(source, None)]);
    let (title, recipe) = match key {
        "today/small" => ("Today", one(Size::Small, Source::Events)),
        "today/medium" => ("Today", one(Size::Medium, Source::Events)),
        "today/large" => ("Today", my_day()),
        "reminders/small" => ("Reminders", one(Size::Small, Source::Reminders)),
        "reminders/medium" => ("Reminders", one(Size::Medium, Source::Reminders)),
        "health/small" => (
            "Health",
            single(
                Size::Small,
                [
                    Source::Medicines,
                    Source::Water,
                    Source::Sleep,
                    Source::Water,
                ]
                .map(|source| Part::new(source, None))
                .to_vec(),
            ),
        ),
        _ => return None,
    };
    Some(Saved {
        id: key.to_owned(),
        ..Saved::preview(title.to_owned(), recipe)
    })
}

#[must_use]
pub fn my_day() -> Recipe {
    Recipe {
        size: Size::Large,
        layout: Layout::MyDay,
        parts: MY_DAY
            .map(|source| Part {
                off: source == Source::Water,
                ..Part::new(source, None)
            })
            .to_vec(),
        ..Recipe::single(Part::new(Source::Events, None))
    }
}

#[must_use]
pub fn week() -> Recipe {
    Recipe {
        size: Size::Medium,
        layout: Layout::Week,
        parts: [Source::Events, Source::Birthdays]
            .map(|source| Part {
                button: false,
                ..Part::new(source, None)
            })
            .to_vec(),
        ..Recipe::single(Part::new(Source::Events, None))
    }
}

fn each<T>(
    saved: &[Saved],
    missing: impl Fn(&Saved) -> T,
    mut drawn: impl FnMut(&Batch<'_>, &[&Saved]) -> Result<Vec<T>, ReadError>,
) -> Result<Vec<T>, ReadError> {
    let live = saved.iter().filter(|s| s.drawable()).collect::<Vec<_>>();
    let mut made = Vec::new();
    let mut from = 0;
    for batch in Batch::split(live.iter().map(|s| &s.recipe)) {
        let to = from + batch.0.len();
        made.extend(drawn(&batch, &live[from..to])?);
        from = to;
    }
    let mut made = made.into_iter();
    Ok(saved
        .iter()
        .map(|s| {
            s.drawable()
                .then(|| made.next())
                .flatten()
                .unwrap_or_else(|| missing(s))
        })
        .collect())
}

fn draw_all(run: Run<'_>, clock: &Clock<'_>, saved: &[Saved]) -> Result<Vec<Widget>, ReadError> {
    each(saved, Widget::missing, |batch, live| {
        let facts = gather(run, clock, batch)?;
        Ok(live.iter().map(|s| draw::draw(&facts, clock, s)).collect())
    })
}

/// A card and the moment it starts to be true: 0 for the one that is true now, so that the same card stays equal.
pub type Timed = (i64, Widget);

fn cards(facts: &[Fact], clock: &Clock<'_>, saved: &Saved, made: &mut Vec<Timed>, until: i64) {
    let mut now = clock.now;
    while made.len() < MOST_AHEAD && now < until {
        let view = draw::draw(facts, &Clock { now, ..*clock }, saved);
        let next = view.refresh.first().copied().unwrap_or(until);
        if made.last().is_none_or(|(_, held)| !held.same(&view)) {
            made.push((if made.is_empty() { 0 } else { now }, view));
        }
        now = next;
    }
}

/// Every card of each widget from now to the end of tomorrow, for a phone that draws them while
/// Centraid is not running. A last card that a new day leaves as it was never needs another look.
fn draw_ahead(
    run: Run<'_>,
    clock: &Clock<'_>,
    saved: &[Saved],
) -> Result<Vec<Vec<Timed>>, ReadError> {
    let midnight = |clock: &Clock<'_>| {
        schedule::Times::new(clock)
            .and_then(|times| times.changes.last().copied())
            .ok_or(ReadError::StaleCursor)
    };
    let tonight = midnight(clock)?;
    let later = Clock {
        now: tonight,
        ..*clock
    };
    let end = midnight(&later)?;
    each(
        saved,
        |s| vec![(0, Widget::missing(s))],
        |batch, live| {
            let mut made = live.iter().map(|_| Vec::new()).collect::<Vec<_>>();
            for (clock, until) in [(clock, tonight), (&later, end)] {
                let facts = gather(run, clock, batch)?;
                for (cards_of, saved) in made.iter_mut().zip(live) {
                    cards(&facts, clock, saved, cards_of, until);
                }
            }
            for (from, view) in made.iter_mut().filter_map(|cards_of| cards_of.last_mut()) {
                if *from < tonight {
                    view.refresh.clear();
                }
            }
            Ok(made)
        },
    )
}

/// What the phone puts on its Home Screen: each widget now, and with `ahead` its later cards too.
pub fn render_on(
    connection: &rusqlite::Connection,
    clock: &Clock<'_>,
    saved: &[Saved],
    ahead: bool,
) -> Result<Vec<Vec<Timed>>, ReadError> {
    let run = |read: &Read<Fact>, args: &Args| {
        Ok(crate::read::door::run_on(connection, read, args)?.rows)
    };
    if ahead {
        return draw_ahead(&run, clock, saved);
    }
    Ok(draw_all(&run, clock, saved)?
        .into_iter()
        .map(|view| vec![(0, view)])
        .collect())
}

pub fn render(
    reader: &Reader,
    clock: &Clock<'_>,
    saved: &[Saved],
) -> Result<Vec<Widget>, ReadError> {
    let run = |read: &Read<Fact>, args: &Args| Ok(reader.run(read, args)?.rows);
    draw_all(&run, clock, saved)
}

/// One widget as it is being made.
pub struct Preview {
    pub card: Widget,
    /// The ground it has when the member picks no color: “day” for one that changes with the day.
    pub own: &'static str,
    /// The names of the items it holds.
    pub names: Vec<Choice>,
}

pub fn preview(reader: &Reader, clock: &Clock<'_>, saved: &Saved) -> Result<Preview, ReadError> {
    if !saved.drawable() {
        let card = Widget::missing(saved);
        return Ok(Preview {
            own: card.ground,
            card,
            names: Vec::new(),
        });
    }
    let run = |read: &Read<Fact>, args: &Args| Ok(reader.run(read, args)?.rows);
    let facts = gather(&run, clock, &Batch(vec![&saved.recipe]))?;
    let names = facts
        .iter()
        .filter_map(|fact| match fact {
            Fact::Item(item) => Some(Choice {
                id: item.id.clone(),
                title: if item.title.is_empty() {
                    item.heading.clone().unwrap_or_default()
                } else {
                    item.title.clone()
                },
            }),
            _ => None,
        })
        .collect();
    let mut plain = saved.clone();
    plain.recipe.look = Look::Own;
    Ok(Preview {
        card: draw::draw(&facts, clock, saved),
        own: match saved.recipe.layout {
            Layout::MyDay => "day",
            _ => draw::draw(&facts, clock, &plain).ground,
        },
        names,
    })
}

/// The widgets the member's own data can fill now, each with its card.
pub fn ready(reader: &Reader, clock: &Clock<'_>) -> Result<Vec<(Recipe, Widget)>, ReadError> {
    let found = reader
        .run(&READY, &Args::new().day("day", clock.day()))?
        .rows;
    let item = |source: Source| {
        let kind = source.kind()?.as_str();
        let id = found.iter().find(|(held, _)| held == kind)?.1.clone();
        Some(Recipe::single(Part::new(source, Some(id))))
    };
    let own = |source| Some(Recipe::single(Part::new(source, None)));
    let saved = [
        own(Source::Events),
        Some(my_day()),
        own(Source::Medicines),
        own(Source::Water),
        item(Source::List),
        own(Source::Reminders),
        own(Source::Birthdays),
        own(Source::Touch),
        item(Source::Event),
        item(Source::Note),
        item(Source::Goal),
        own(Source::Sleep),
        own(Source::Memories),
        item(Source::Document),
        own(Source::Spending),
        item(Source::Album),
        Some(week()),
    ]
    .into_iter()
    .flatten()
    .map(|recipe| {
        let title = match recipe.layout {
            Layout::Week => "This week",
            _ => "",
        };
        Saved::preview(title.into(), recipe)
    })
    .collect::<Vec<_>>();
    let views = render(reader, clock, &saved)?;
    Ok(saved
        .into_iter()
        .map(|saved| saved.recipe)
        .zip(views)
        .filter(|(_, view)| !view.empty)
        .collect())
}

#[must_use]
pub fn watches(table: &str) -> bool {
    dependencies()
        .iter()
        .any(|read| read.tables().any(|t| t == table))
}

#[must_use]
pub const fn dependencies() -> [&'static ReadDecl; 2] {
    [&FEED.decl, &NEAR.decl]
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
             WHERE e.kind=:source AND e.kind IN ('task_list','task_filter','person','note','goal','album','document','photo')
             AND e.deleted_at IS NULL AND (e.title,e.id)>(:a,:b)
             ORDER BY e.title,e.id LIMIT :n",
        params: &[param("source", ParamTy::Text)],
        reads: &["entity", "note"],
        across: &[],
        bound: 50,
        cursor: &[crate::read::asc("title", "a"), asc_id("id", "b")],
    },
    |row| {
        Ok(Choice {
            id: get_id(row, 0)?,
            title: row.get(2)?,
        })
    },
);

/// The events a countdown can run to: the ones still ahead, the nearest first.
pub const DATES: Read<Choice> = read(
    ReadDecl {
        name: "widgets.dates",
        shape: Shape::PagedList,
        sql: "SELECT e.id,e.title,t.starts
             FROM event t INDEXED BY event_by_start CROSS JOIN entity e ON e.id=t.id
             WHERE t.starts>=:day AND (t.starts,t.id)>(:a,:b)
             AND t.status<>'cancelled' AND e.deleted_at IS NULL
             ORDER BY t.starts,t.id LIMIT :n",
        params: &[param("day", ParamTy::Day)],
        reads: &["event"],
        across: &["entity"],
        bound: 50,
        cursor: &[crate::read::asc("starts", "a"), asc_id("id", "b")],
    },
    |row| {
        Ok(Choice {
            id: get_id(row, 0)?,
            title: row.get(1)?,
        })
    },
);

const READY: Read<(String, String)> = read(
    ReadDecl {
        name: "widgets.ready",
        shape: Shape::BoundedChild,
        sql: include_str!("ready.sql"),
        params: &[param("day", ParamTy::Day)],
        reads: &["entity"],
        across: &["event", "task", "edge", "photo", "document"],
        bound: 6,
        cursor: &[],
    },
    |row| Ok((row.get(0)?, get_id(row, 1)?)),
);
