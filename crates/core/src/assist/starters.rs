//! THE STARTERS CHAT OPENS WITH (#1294): up to four questions an empty chat offers, read from what
//! the vault holds today. Fixed reads, one bounded statement each, never the model, never a write
//! and never Locker: reminders due today or overdue, the next event today, sleep when the phone has
//! sleep data, and this month's spending when there is any. An app with nothing is skipped, and the
//! gaps are filled from the general questions, with the app's name for the line under them.

use centraid_assist::state::WORKING_SET_ID_CAP;
use centraid_domain::apps::{calendar, entity, health, money};
use centraid_domain::chat_query::{Filter, Predicate, matched};
use centraid_domain::read::{Args, door::run_on};
use centraid_vault::rusqlite::{Connection, params_from_iter};
use centraid_vault::time::zone::FireZone;
use std::collections::{BTreeMap, BTreeSet};

use crate::words;

/// How many starters an empty chat shows.
pub const STARTERS: usize = 4;

/// What one starter says and sends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Starter {
    /// What the card says.
    pub title: String,
    /// What a tap sends.
    pub question: String,
    /// The line under the title.
    pub meta: String,
    /// The app it asks about; never Locker.
    pub app: String,
}

pub(super) fn app_name(app: &str) -> &'static str {
    match app {
        "reminders" => words::starter_app_reminders(),
        "calendar" => words::starter_app_calendar(),
        "people" => words::starter_app_people(),
        "photos" => words::starter_app_photos(),
        "notes" => words::starter_app_notes(),
        "docs" => words::starter_app_docs(),
        "health" => words::starter_app_health(),
        "money" => words::starter_app_money(),
        _ => "",
    }
}

/// Counted by the statement that answers its question, so the card and the answer agree.
fn due(connection: &Connection, zone_name: &str, day: &str) -> Option<Starter> {
    let field = |name: &str, value: String| Filter {
        name: name.to_owned(),
        value,
        zone: zone_name.to_owned(),
    };
    let query = matched(&Predicate {
        kind: "task".to_owned(),
        fields: vec![
            field("status", "open".to_owned()),
            field("due_before", centraid_domain::civil::shift_day(day, 1)?),
        ],
        ..Predicate::default()
    })
    .ok()?
    .count(WORKING_SET_ID_CAP + 1);
    let count: i64 = connection
        .query_row(
            &query.sql,
            params_from_iter(super::query::values(&query.binds)),
            |row| row.get(0),
        )
        .ok()?;
    (count > 0).then(|| Starter {
        title: words::starter_due_title().to_owned(),
        question: words::starter_due_question().to_owned(),
        meta: if count == 1 {
            words::starter_due_one().to_owned()
        } else {
            words::starter_due_many().replace("{count}", &count.to_string())
        },
        app: "reminders".to_owned(),
    })
}

fn next_event(
    connection: &Connection,
    zone: &FireZone,
    day: &str,
    (from, to): (i64, i64),
    now_ms: i64,
    twelve: bool,
    hidden_calendars: &BTreeSet<String>,
) -> Option<Starter> {
    let from_text = centraid_vault::clock::format_iso_ms(from);
    let to_text = centraid_vault::clock::format_iso_ms(to);
    let low = centraid_domain::civil::shift_day(day, -7)?;
    let rows = run_on(
        connection,
        &calendar::TODAY_SHORT,
        &Args::new()
            .day("day", day)
            .text("from", from_text.clone())
            .text("to", to_text.clone())
            .text("floating_from", format!("{day}T00:00"))
            .text("floating_to", format!("{day}T23:59"))
            .text("low", low.as_str().min(from_text.as_str()))
            .text("high", to_text.as_str().max(&format!("{day}T23:59"))),
    )
    .ok()?
    .rows;
    let (at_ms, item) = rows
        .into_iter()
        .filter(|event| event.item.at.len() > 10)
        .filter(|event| {
            event
                .calendar_id
                .as_ref()
                .is_none_or(|id| !hidden_calendars.contains(id))
        })
        .filter_map(|event| {
            let item = event.item;
            let at = centraid_domain::glance::instant_ms(&item.at, zone).ok()?;
            (at >= now_ms && at < to).then_some((at, item))
        })
        .min_by_key(|(at, _)| *at)?;
    let wall = zone.zoned_parts(at_ms);
    Some(Starter {
        question: words::starter_event_question().replace("{title}", &item.title),
        title: item.title,
        meta: words::starter_event_meta().replace(
            "{time}",
            &words::clock(&format!("{:02}:{:02}", wall.hour, wall.minute), twelve),
        ),
        app: "calendar".to_owned(),
    })
}

fn slept(connection: &Connection, day: &str) -> Option<Starter> {
    let person = run_on(connection, &entity::VAULT_INFO, &Args::new())
        .ok()?
        .rows
        .into_iter()
        .next()?
        .self_id;
    if person.is_empty() {
        return None;
    }
    let from = centraid_domain::civil::shift_day(day, -6)?;
    let span = run_on(
        connection,
        &health::METRIC_SPAN,
        &Args::new()
            .text("metric", "sleep_min")
            .text("person", person)
            .day("from_day", from)
            .day("to_day", day),
    )
    .ok()?
    .rows
    .into_iter()
    .next()?;
    (span.days > 0).then(|| Starter {
        title: words::starter_sleep_title().to_owned(),
        question: words::starter_sleep_question().to_owned(),
        meta: words::starter_sleep_meta().to_owned(),
        app: "health".to_owned(),
    })
}

fn spent(connection: &Connection, day: &str) -> Option<Starter> {
    let rows = run_on(
        connection,
        &money::CATEGORY_AMOUNTS,
        &Args::new()
            .text("account", "")
            .text("from_day", format!("{}-01", day.get(..7)?))
            .text("to_day", day),
    )
    .ok()?
    .rows;
    let mut spending: BTreeMap<String, i64> = BTreeMap::new();
    for row in rows.into_iter().filter(|row| row.total_minor < 0) {
        *spending.entry(row.category).or_default() += -row.total_minor;
    }
    let (top, _) = spending.into_iter().max_by_key(|(_, total)| *total)?;
    let category = run_on(
        connection,
        &money::CATEGORY_BY_ID,
        &Args::new().text("id", &top),
    )
    .ok()?
    .rows
    .into_iter()
    .next()?;
    Some(Starter {
        question: words::starter_spent_question().replace("{category}", &category.title),
        title: category.title,
        meta: words::starter_spent_meta().to_owned(),
        app: "money".to_owned(),
    })
}

/// The starters for today, `zone_name` being the member's zone: the ones the vault earns, then the
/// general questions up to [`STARTERS`].
#[must_use]
pub fn starters(
    connection: &Connection,
    now_ms: i64,
    zone_name: &str,
    twelve: bool,
    hidden_calendars: &BTreeSet<String>,
) -> Vec<Starter> {
    let mut out = Vec::new();
    if let Ok(zone) = FireZone::named(zone_name).or_else(|_| FireZone::named("UTC")) {
        let (day, from, to) = super::super::device::widget::day_parts(&zone, now_ms);
        out.extend(due(connection, zone_name, &day));
        out.extend(next_event(
            connection,
            &zone,
            &day,
            (from, to),
            now_ms,
            twelve,
            hidden_calendars,
        ));
        out.extend(slept(connection, &day));
        out.extend(spent(connection, &day));
    }
    for general in centraid_assist::suggest::general(STARTERS * 2) {
        if out.len() >= STARTERS {
            break;
        }
        if out.iter().all(|held| held.question != general.text) {
            out.push(Starter {
                title: general.text.clone(),
                question: general.text,
                meta: app_name(&general.app).to_owned(),
                app: general.app,
            });
        }
    }
    out.truncate(STARTERS);
    out
}
