use std::collections::BTreeMap;

use centraid_domain::apps::cards::{self, EventCard};
use centraid_domain::apps::health::{self, WorkoutSummary};
use centraid_domain::apps::money::TxnSummary;
use centraid_domain::apps::reminders::TaskSummary;
use centraid_domain::apps::{calendar, entity, people};
use centraid_domain::civil::{day_start, shift_day};
use centraid_domain::read::Args;
use centraid_domain::read::cursor::{self, Term};

use super::graph::away;
use super::repeats::{self, Series};
use super::say::{self, Context, Days, grouped};
use super::{Body, Button, Item, Page, Piece, Reads, Reply, Tap, Told, phrase};
use crate::words::{self, fill};

fn by_id<R: 'static>(
    reads: &mut impl Reads,
    read: &centraid_domain::read::Read<R>,
    id: &str,
) -> Option<R> {
    reads
        .rows(read, &cards::args(&[id.to_owned()]))
        .into_iter()
        .next()
}

pub(super) fn name_of(reads: &mut impl Reads, id: &str) -> Option<String> {
    by_id(reads, &entity::METAS, id).map(|meta| meta.title)
}

fn owner(reads: &mut impl Reads) -> Option<String> {
    reads
        .rows(&entity::VAULT_INFO, &Args::new())
        .into_iter()
        .next()
        .map(|vault| vault.self_id)
}

/// How many people are asked about by their faces; more are rows.
const FACES: usize = 4;

pub(super) fn which(
    reads: &mut impl Reads,
    cx: &Context,
    name: &str,
    picked: Option<usize>,
    items: &[Item],
) -> Told {
    if let Some(item) = picked.and_then(|at| items.get(at))
        && let Some(mut told) = one(reads, cx, item)
    {
        for (at, other) in items.iter().enumerate() {
            if told.buttons.len() >= super::BUTTONS {
                break;
            }
            if Some(at) != picked
                && let Some(title) = name_of(reads, &other.id)
            {
                told.buttons.push(Button::new(
                    fill(words::reply_instead(), &[("name", &title)]),
                    Tap::Keep(Reply::Which {
                        name: name.to_owned(),
                        picked: Some(at),
                    }),
                ));
            }
        }
        told.buttons.truncate(super::BUTTONS);
        return told;
    }
    let body = if items.len() <= FACES && items.iter().all(|item| item.kind == "person") {
        Body::Faces(items.to_vec())
    } else {
        Body::Rows {
            items: items.to_vec(),
            add_to: None,
            at: BTreeMap::new(),
        }
    };
    Told {
        body,
        ..Told::says(vec![Piece::text(fill(
            words::reply_which(),
            &[("name", name)],
        ))])
    }
}

pub(super) fn one(reads: &mut impl Reads, cx: &Context, item: &Item) -> Option<Told> {
    match item.kind.as_str() {
        "person" => person(reads, cx, &item.id),
        "event" => event(reads, cx, &item.id),
        "task" => by_id(reads, &cards::TASKS, &item.id).map(|card| Told::says(task(cx, &card.row))),
        "transaction" => {
            by_id(reads, &cards::PAYMENTS, &item.id).map(|card| Told::says(payment(cx, &card)))
        }
        "workout" => {
            by_id(reads, &cards::WORKOUTS, &item.id).map(|card| Told::says(workout(cx, &card)))
        }
        _ => None,
    }
}

fn person(reads: &mut impl Reads, cx: &Context, id: &str) -> Option<Told> {
    let known = reads
        .rows(
            &people::BY_ID,
            &Args::new().text("id", id).int("now", cx.now_ms),
        )
        .into_iter()
        .next()?;
    let args = Args::new().text("person", id);
    let birthday = reads
        .rows(&people::DATES, &args)
        .into_iter()
        .find(|date| date.kind == "birthday")
        .and_then(|date| turns(cx, &date.date));
    let phone = reads
        .rows(&people::CONTACT_POINTS, &args)
        .into_iter()
        .filter(|point| point.kind == "phone")
        .max_by_key(|point| point.preferred)
        .map(|point| point.value);
    let role = match (known.role.as_deref(), known.org.as_deref()) {
        (Some(role), Some(org)) if !role.is_empty() && !org.is_empty() => Some(fill(
            words::reply_role_org(),
            &[("role", &say::inside(role)), ("org", org)],
        )),
        (Some(role), _) if !role.is_empty() => Some(say::inside(role)),
        (_, Some(org)) if !org.is_empty() => Some(org.to_owned()),
        _ => None,
    };
    let (age, when) = birthday
        .as_ref()
        .map(|(age, when)| (age.map(|age| age.to_string()), when.clone()))
        .unwrap_or_default();
    let template = match (birthday.is_some(), age.is_some(), role.is_some()) {
        (true, true, true) => words::reply_person_turns_role(),
        (true, true, false) => words::reply_person_turns(),
        (true, false, true) => words::reply_person_birthday_role(),
        (true, false, false) => words::reply_person_birthday(),
        (false, _, true) => words::reply_person_role(),
        (false, _, false) => words::reply_person(),
    };
    let mut lead = phrase(
        template,
        &[
            ("name", Piece::link(&known.title, "person", id)),
            ("role", Piece::text(role.unwrap_or_default())),
            ("age", Piece::text(age.unwrap_or_default())),
            ("when", Piece::text(when)),
        ],
    );
    if let Some(day) = known.last_touch_at.as_deref().and_then(|at| cx.wall(at)) {
        lead.push(Piece::text(format!(
            " {}",
            fill(
                words::reply_you_spoke(),
                &[("when", &cx.on_day(day.get(..10).unwrap_or(&day)))]
            )
        )));
    }
    let mut told = Told::says(lead);
    if let Some(number) = phone {
        told.buttons.push(Button::new(
            number.clone(),
            Tap::Call {
                person: id.to_owned(),
                number,
            },
        ));
    }
    if birthday.is_some() {
        told.buttons.push(Button::new(
            "",
            Tap::BirthdayAlert {
                person: id.to_owned(),
            },
        ));
    }
    Some(told)
}

fn turns(cx: &Context, date: &str) -> Option<(Option<i64>, String)> {
    let month_day = date.get(date.len().checked_sub(5)?..)?;
    let year: i64 = cx.today.get(..4)?.parse().ok()?;
    let (year, day) = (year..=year + 4)
        .map(|year| (year, format!("{year:04}-{month_day}")))
        .find(|(_, day)| *day >= cx.today && shift_day(day, 0).as_deref() == Some(day))?;
    let born: Option<i64> = date
        .get(..4)
        .filter(|_| date.len() == 10)
        .and_then(|born| born.parse().ok());
    let when = cx.on_day(&day);
    let when = match away(cx, &day) {
        Some(days @ 2..) => fill(
            words::reply_in_days(),
            &[("when", &when), ("n", &days.to_string())],
        ),
        _ => when,
    };
    Some((born.map(|born| year - born).filter(|age| *age > 0), when))
}

fn event_when(cx: &Context, starts: &str, ends: Option<&str>, timing: &str) -> Option<String> {
    let start = cx.wall(starts)?;
    let day = start.get(..10)?;
    let end = ends.and_then(|ends| cx.wall(ends));
    let last = end.as_deref().and_then(|end| end.get(..10)).unwrap_or(day);
    if timing == "all-day" {
        return Some(if last > day {
            fill(
                words::reply_from(),
                &[("range", &cx.range(&Days::new(day, last)))],
            )
        } else {
            cx.on_day(day)
        });
    }
    let from = cx.clock(&start)?;
    let time = match end.as_deref().and_then(|end| cx.clock(end)) {
        Some(to) if last == day && to != from => {
            fill(words::reply_times(), &[("from", &from), ("to", &to)])
        }
        _ => from,
    };
    Some(format!("{}, {time}", cx.on_day(day)))
}

fn event(reads: &mut impl Reads, cx: &Context, id: &str) -> Option<Told> {
    let card: EventCard = by_id(reads, &cards::EVENTS, id)?;
    let detail = reads
        .rows(&calendar::BY_ID, &Args::new().text("id", id))
        .into_iter()
        .next()?;
    let title = Piece::link(&card.title, "event", id);
    let mut told = if let Some(rule) = detail.rule.as_deref() {
        let series = Series {
            id,
            rule,
            starts: &detail.starts,
            ends: detail.ends.as_deref(),
            timing: &detail.timing,
            zone: detail.zone.as_deref(),
        };
        let next = repeats::next(reads, cx, &series, None);
        match next.and_then(|(starts, ends)| event_when(cx, &starts, ends.as_deref(), &card.timing))
        {
            Some(when) => Told::says(phrase(
                words::reply_event_repeats(),
                &[("title", title), ("when", Piece::text(when))],
            )),
            None => Told::says(phrase(
                words::reply_event_repeats_over(),
                &[("title", title)],
            )),
        }
    } else {
        let when = event_when(cx, &card.starts, card.ends.as_deref(), &card.timing)?;
        let end = card.ends.as_deref().unwrap_or(&card.starts);
        let past = if card.timing == "all-day" {
            end < cx.today.as_str()
        } else {
            cx.wall(end)? < cx.now()
        };
        let place = card.place.as_deref().map(str::trim).unwrap_or_default();
        let template = match (past, place.is_empty()) {
            (false, true) => words::reply_event(),
            (true, true) => words::reply_event_past(),
            (false, false) => words::reply_event_place(),
            (true, false) => words::reply_event_place_past(),
        };
        Told::says(phrase(
            template,
            &[
                ("title", title),
                ("when", Piece::text(when)),
                ("place", Piece::text(place)),
            ],
        ))
    };
    if detail.location.is_some() || detail.lat.is_some() {
        told.buttons.push(Button::new(
            "",
            Tap::Directions {
                event: id.to_owned(),
            },
        ));
    }
    Some(told)
}

pub(super) fn due_wall(cx: &Context, task: &TaskSummary) -> Option<String> {
    cx.wall(task.due.as_deref()?)
}

pub(super) fn is_late(cx: &Context, wall: &str) -> bool {
    if wall.len() > 10 {
        wall < cx.now().as_str()
    } else {
        wall < cx.today.as_str()
    }
}

fn task(cx: &Context, task: &TaskSummary) -> Vec<Piece> {
    let title = Piece::link(&task.title, "task", &task.id);
    let when = |at: &str| {
        let wall = cx.wall(at)?;
        let day = cx.on_day(wall.get(..10)?);
        Some(match cx.clock(&wall) {
            Some(time) => fill(words::reply_at_time(), &[("day", &day), ("time", &time)]),
            None => day,
        })
    };
    let (template, when) = match task.status.as_str() {
        "done" => (
            words::reply_task_done(),
            task.done_at
                .as_deref()
                .and_then(|at| cx.wall(at))
                .and_then(|wall| wall.get(..10).map(|day| cx.on_day(day)))
                .unwrap_or_default(),
        ),
        "cancelled" => (words::reply_task_cancelled(), String::new()),
        _ => match task.due.as_deref().and_then(when) {
            Some(when) => {
                let late = due_wall(cx, task).is_some_and(|due| is_late(cx, &due));
                let template = if late {
                    words::reply_task_overdue()
                } else {
                    words::reply_task_due()
                };
                (template, when)
            }
            None => (words::reply_task_open(), String::new()),
        },
    };
    phrase(template, &[("title", title), ("when", Piece::text(when))])
}

fn payment(cx: &Context, row: &TxnSummary) -> Vec<Piece> {
    let template = if row.amount_minor > 0 {
        words::reply_came_in()
    } else {
        words::reply_paid()
    };
    phrase(
        template,
        &[
            ("title", Piece::link(&row.title, "transaction", &row.id)),
            (
                "amount",
                Piece::text(say::money(row.amount_minor.saturating_abs(), &row.currency)),
            ),
            ("when", Piece::text(cx.on_day(&row.posted_on))),
        ],
    )
}

fn workout(cx: &Context, row: &WorkoutSummary) -> Vec<Piece> {
    let when = cx
        .wall(&row.starts)
        .and_then(|wall| {
            let day = cx.on_day(wall.get(..10)?);
            Some(match cx.clock(&wall) {
                Some(time) => fill(words::reply_at_time(), &[("day", &day), ("time", &time)]),
                None => day,
            })
        })
        .unwrap_or_default();
    #[expect(clippy::cast_precision_loss, reason = "the seconds of one workout")]
    let time = row
        .moving_s
        .filter(|seconds| *seconds >= 60)
        .map(|seconds| say::hours(seconds as f64 / 60.0));
    let far = row.distance_m.filter(|metres| *metres > 0.0).map(|metres| {
        let (far, unit) = if cx.imperial {
            (metres / 1609.344, words::reply_mi())
        } else {
            (metres / 1000.0, words::reply_km())
        };
        fill(unit, &[("n", &one_decimal(far))])
    });
    let template = match (&time, &far) {
        (Some(_), Some(_)) => words::reply_workout_far(),
        (Some(_), None) => words::reply_workout(),
        _ => words::reply_workout_plain(),
    };
    phrase(
        template,
        &[
            ("title", Piece::link(&row.title, "workout", &row.id)),
            ("when", Piece::text(when)),
            ("n", Piece::text(time.unwrap_or_default())),
            ("far", Piece::text(far.unwrap_or_default())),
        ],
    )
}

fn one_decimal(value: f64) -> String {
    let text = format!("{value:.1}");
    text.strip_suffix(".0").unwrap_or(&text).to_owned()
}

fn day_value(
    reads: &mut impl Reads,
    person: &str,
    metric: &str,
    from: &str,
    to: &str,
) -> Option<(String, f64)> {
    reads
        .rows(
            &health::METRIC_TREND,
            &Args::new()
                .text("metric", metric)
                .text("person", person)
                .day("from_day", from)
                .day("to_day", to),
        )
        .into_iter()
        .last()
        .map(|row| (row.day, row.value))
}

pub(super) fn figure(
    reads: &mut impl Reads,
    cx: &Context,
    metric: &str,
    days: Option<&Days>,
) -> Option<Told> {
    let person = owner(reads)?;
    let spec = centraid_domain::chat::chat_metric(metric)?;
    let (day, value) = if spec.timed {
        let mut args = Args::new().text("person", &person).text("metric", metric);
        if let Some(days) = days {
            let end = day_start(&cx.zone, &shift_day(&days.to, 1)?)?;
            let until = centraid_vault::clock::parse_iso_ms(&end)?;
            let before = cursor::encode(
                &health::LATEST_READING.decl,
                &[Term::Int(until), Term::Blob(Vec::new())],
            )
            .ok()?;
            args = args.after(before);
        }
        let row = reads
            .rows(&health::LATEST_READING, &args)
            .into_iter()
            .next()?;
        let wall = cx.wall(&row.at)?;
        let day = wall.get(..10)?;
        if days.is_some_and(|days| day < days.from.as_str() || day > days.to.as_str()) {
            return None;
        }
        (day.to_owned(), row.value)
    } else {
        let range = days.cloned().or_else(|| Days::ending(&cx.today, 90))?;
        day_value(reads, &person, metric, &range.from, &range.to)?
    };
    let when = cx.on_day(&day);
    let so_far = cx.so_far(&Days::new(&day, &day));
    let sentence = match metric {
        "sleep_min" => {
            let d = say::hours(value);
            if day == cx.today {
                fill(words::reply_slept_only(), &[("d", &d)])
            } else {
                fill(words::reply_slept_day(), &[("d", &d), ("when", &when)])
            }
        }
        "steps" => fill(
            words::reply_steps(),
            &[("n", &grouped(value)), ("when", &so_far)],
        ),
        "active_energy_kcal" => fill(
            words::reply_energy(),
            &[("n", &grouped(value)), ("when", &so_far)],
        ),
        "exercise_min" => fill(
            words::reply_exercise(),
            &[("n", &say::hours(value)), ("when", &so_far)],
        ),
        "resting_hr_bpm" => fill(
            words::reply_resting(),
            &[("n", &grouped(value)), ("when", &when)],
        ),
        "weight_kg" => {
            let weight = if cx.imperial {
                fill(
                    words::reply_lb(),
                    &[("n", &one_decimal(value * 2.204_622_6))],
                )
            } else {
                fill(words::reply_kg(), &[("n", &one_decimal(value))])
            };
            fill(words::reply_weight(), &[("n", &weight), ("when", &when)])
        }
        _ => {
            let title = super::super::said::Said::human_metric_title(metric);
            let figure = if cx.imperial && spec.unit == "m" {
                centraid_vault::commands::measurement::Units::Imperial.distance(value)
            } else {
                super::super::said::Said::figure(metric, value)
            };
            format!("{title} · {figure} {when}.")
        }
    };
    let page = Page::Health {
        metric: metric.to_owned(),
        days: Days::new(&day, &day),
    };
    let mut told = Told::says(vec![Piece::text(sentence)]);
    told.source = Some(("health".to_owned(), String::new(), page));
    Some(told)
}

pub(super) fn totals(reads: &mut impl Reads, cx: &Context, days: &Days) -> Option<Told> {
    let person = owner(reads)?;
    let mut span = |metric: &str| {
        reads
            .rows(
                &health::METRIC_SPAN,
                &Args::new()
                    .text("metric", metric)
                    .text("person", &person)
                    .day("from_day", &days.from)
                    .day("to_day", &days.to),
            )
            .into_iter()
            .next()
            .filter(|span| span.days > 0)
    };
    let (sleep, steps) = (span("sleep_min"), span("steps"));
    #[expect(clippy::cast_precision_loss, reason = "the days of a period")]
    let night = sleep.map(|sleep| say::hours(sleep.total / sleep.days as f64));
    let when = cx.during(days);
    let sentence = match (night, steps) {
        (Some(d), Some(steps)) => fill(
            if days.from == days.to {
                words::reply_day_totals_one()
            } else {
                words::reply_day_totals()
            },
            &[("d", &d), ("n", &grouped(steps.total)), ("when", &when)],
        ),
        (Some(d), None) if days.from == days.to => {
            fill(words::reply_slept_day(), &[("d", &d), ("when", &when)])
        }
        (Some(d), None) => fill(words::reply_slept_average(), &[("d", &d), ("when", &when)]),
        (None, Some(steps)) => fill(
            words::reply_steps(),
            &[("n", &grouped(steps.total)), ("when", &cx.so_far(days))],
        ),
        (None, None) => return None,
    };
    let mut told = Told::says(vec![Piece::text(sentence)]);
    told.source = Some((
        "health".to_owned(),
        String::new(),
        Page::App("health".to_owned()),
    ));
    Some(told)
}
