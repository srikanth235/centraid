use std::collections::BTreeMap;

use centraid_domain::apps::cards::{self, EventCard};
use centraid_domain::apps::photos;
use centraid_domain::apps::reminders::{self, TaskSummary};
use centraid_domain::read::Args;

use super::say::{self, Context, Days};
use super::{
    Asked, Body, Button, HOME, ITEMS, Item, Page, Piece, Reads, State, Tap, Told, View, facts,
    phrase, repeats,
};
use crate::words::{self, fill};

pub(super) fn noun(of: &str, n: u64) -> &'static str {
    things(of, n, &Asked::default())
}

fn things(of: &str, n: u64, asked: &Asked) -> &'static str {
    let one = n == 1;
    match (of, asked.state) {
        ("task", Some(State::Open)) if one => words::reply_open_one(),
        ("task", Some(State::Open)) => words::reply_open_many(),
        ("task", Some(State::Done)) if one => words::reply_done_one(),
        ("task", Some(State::Done)) => words::reply_done_many(),
        ("task", _) if one => words::reply_task_one(),
        ("task", _) => words::reply_task_many(),
        ("event", _) if one => words::reply_event_one(),
        ("event", _) => words::reply_event_many(),
        ("note", _) if one => words::reply_note_one(),
        ("note", _) => words::reply_note_many(),
        ("document", _) if one => words::reply_document_one(),
        ("document", _) => words::reply_document_many(),
        ("photo", _) if one => words::reply_photo_one(),
        ("photo", _) => words::reply_photo_many(),
        ("person", _) if one => words::reply_person_one(),
        ("person", _) => words::reply_person_many(),
        ("transaction", _) if one => words::reply_payment_one(),
        ("transaction", _) => words::reply_payment_many(),
        ("category", _) if one => words::reply_category_one(),
        ("category", _) => words::reply_category_many(),
        ("workout", _) if one => words::reply_workout_one(),
        ("workout", _) => words::reply_workout_many(),
        _ if one => words::reply_item_one(),
        _ => words::reply_item_many(),
    }
}

fn when_of(cx: &Context, of: &str, asked: &Asked) -> Option<String> {
    if asked.state == Some(State::Overdue) {
        return Some(words::reply_overdue().to_owned());
    }
    let days = asked.days.as_ref()?;
    if asked.state == Some(State::Due) {
        return Some(fill(words::reply_due_by(), &[("when", &cx.day(&days.to))]));
    }
    let said = cx.during(days);
    Some(if of == "task" {
        fill(words::reply_due(), &[("when", &said)])
    } else {
        said
    })
}

fn listed(cx: &Context, of: &str, n: u64, asked: &Asked) -> String {
    let when = when_of(cx, of, asked);
    let about = about_of(of, asked);
    let is_due = of == "task" && asked.state != Some(State::Done);
    let template = match (&about, &when) {
        (None, Some(_)) if is_due && n == 1 => words::reply_is_when(),
        (None, Some(_)) if is_due => words::reply_are_when(),
        (Some(_), Some(_)) if is_due && n == 1 => words::reply_is_about_when(),
        (Some(_), Some(_)) if is_due => words::reply_are_about_when(),
        (None, None) => words::reply_listed(),
        (None, Some(_)) => words::reply_listed_when(),
        (Some(_), None) => words::reply_listed_about(),
        (Some(_), Some(_)) => words::reply_listed_about_when(),
    };
    fill(
        template,
        &[
            ("n", &say::opening(&counted(n))),
            ("things", things(of, n, asked)),
            ("about", about.as_deref().unwrap_or_default()),
            ("when", when.as_deref().unwrap_or_default()),
        ],
    )
}

fn about_of(of: &str, asked: &Asked) -> Option<String> {
    let what = asked.about.as_ref().filter(|what| !what.is_empty())?;
    let template = match of {
        "transaction" => words::reply_about_paid(),
        "photo" => words::reply_about_photo(),
        "person" => words::reply_about_named(),
        _ => words::reply_about(),
    };
    Some(fill(template, &[("what", what)]))
}

fn counted(n: u64) -> String {
    let cap = centraid_assist::state::WORKING_SET_ID_CAP as u64;
    if n > cap {
        fill(words::reply_more_than(), &[("n", &say::count(cap))])
    } else {
        say::count(n)
    }
}

pub(super) fn count(cx: &Context, of: &str, total: u64, asked: &Asked) -> Told {
    let mut told = Told::says(vec![Piece::text(listed(cx, of, total, asked))]);
    told.source = app_of(of).map(|app| (app.to_owned(), String::new(), Page::App(app.to_owned())));
    told
}

pub(in crate::assist) fn app_of(of: &str) -> Option<&'static str> {
    Some(match of {
        "task" | "task_list" => "reminders",
        "event" => "calendar",
        "note" | "notebook" => "notes",
        "document" | "folder" => "docs",
        "photo" | "album" => "photos",
        "person" => "people",
        "transaction" | "account" | "category" | "budget" | "rule" => "money",
        "workout" | "measurement" => "health",
        _ => return None,
    })
}

pub(super) fn items(
    reads: &mut impl Reads,
    cx: &Context,
    of: &str,
    total: u64,
    asked: &Asked,
    items: &[Item],
    view: &View,
) -> Told {
    let home = items.iter().find(|item| item.qualifier == HOME);
    let mut held: Vec<Item> = items
        .iter()
        .filter(|item| item.qualifier != HOME)
        .cloned()
        .collect();
    if of == "photo" {
        return grid(reads, cx, total, asked, &held, home, view);
    }
    if home.is_none()
        && let [only] = held.as_slice()
        && total == 1
        && let Some(told) = facts::one(reads, cx, only)
    {
        return told;
    }
    if of == "task" {
        return tasks(reads, cx, total, asked, held, home);
    }
    let mut at = BTreeMap::new();
    let mut lead = match held.as_slice() {
        [only] if total == 1 => match facts::name_of(reads, &only.id) {
            Some(title) => phrase(
                words::reply_found(),
                &[("title", Piece::link(&title, &only.kind, &only.id))],
            ),
            None => vec![Piece::text(listed(cx, of, total, asked))],
        },
        _ => vec![Piece::text(listed(cx, of, total, asked))],
    };
    if held.len() > 1 {
        match of {
            "event" => {
                let placed = repeats::placed(reads, cx, &held, asked.days.as_ref());
                lead.extend(first_event(cx, asked, &placed));
                held = placed
                    .iter()
                    .map(|(_, event)| Item {
                        kind: "event".to_owned(),
                        id: event.id.clone(),
                        qualifier: String::new(),
                    })
                    .collect();
                at = placed
                    .into_iter()
                    .map(|(_, event)| (event.id, event.starts))
                    .collect();
            }
            "transaction" if usize::try_from(total).is_ok_and(|n| n == held.len()) => {
                if let Some(paid) = paid_in_all(reads, cx, total, asked, &held) {
                    lead = vec![Piece::text(paid)];
                }
            }
            _ => {}
        }
    }
    let mut told = Told::says(lead);
    told.body = Body::Rows {
        items: held,
        add_to: None,
        at,
    };
    told.source = more_in(of, total);
    told
}

fn more_in(of: &str, total: u64) -> Option<(String, String, Page)> {
    let app = app_of(of).filter(|_| total > ITEMS as u64)?;
    Some((app.to_owned(), String::new(), Page::App(app.to_owned())))
}

fn first_event(cx: &Context, asked: &Asked, placed: &[(String, EventCard)]) -> Vec<Piece> {
    let one_day = asked.days.as_ref().is_some_and(|days| days.from == days.to);
    let now = cx.now();
    let next = placed.iter().find(|(start, _)| {
        if start.len() > 10 {
            *start >= now
        } else {
            !one_day && *start >= cx.today
        }
    });
    let Some((start, event)) = next else {
        return Vec::new();
    };
    let day = cx.on_day(start.get(..10).unwrap_or(start));
    let when = match cx.clock(start) {
        Some(time) if one_day => fill(words::reply_at(), &[("time", &time)]),
        Some(time) => fill(words::reply_at_time(), &[("day", &day), ("time", &time)]),
        None => day,
    };
    let mut lead = vec![Piece::next()];
    lead.extend(phrase(
        words::reply_first(),
        &[
            ("title", Piece::link(&event.title, "event", &event.id)),
            ("when", Piece::text(when)),
        ],
    ));
    lead
}

fn paid_in_all(
    reads: &mut impl Reads,
    cx: &Context,
    total: u64,
    asked: &Asked,
    held: &[Item],
) -> Option<String> {
    let when = when_of(cx, "transaction", asked)?;
    let mut sums: BTreeMap<String, i64> = BTreeMap::new();
    for batch in held.chunks(cards::BATCH) {
        let ids: Vec<String> = batch.iter().map(|item| item.id.clone()).collect();
        for card in reads.rows(&cards::PAYMENTS, &cards::args(&ids)) {
            if card.transfer || card.amount_minor >= 0 {
                return None;
            }
            let sum = sums.entry(card.currency).or_default();
            *sum = sum.saturating_sub(card.amount_minor);
        }
    }
    let (currency, minor) = sums.pop_first().filter(|_| sums.is_empty())?;
    Some(fill(
        words::reply_total_paid(),
        &[
            ("n", &say::opening(&say::count(total))),
            ("things", things("transaction", total, asked)),
            ("when", &when),
            ("amount", &say::money(minor, &currency)),
        ],
    ))
}

fn tasks(
    reads: &mut impl Reads,
    cx: &Context,
    total: u64,
    asked: &Asked,
    mut held: Vec<Item>,
    home: Option<&Item>,
) -> Told {
    let list =
        home.and_then(|home| facts::name_of(reads, &home.id).map(|title| (home.id.clone(), title)));
    if let Some((id, _)) = &list {
        for row in reads.rows(&reminders::IN_LIST, &Args::new().text("list_id", id)) {
            if !held.iter().any(|item| item.id == row.id) {
                held.push(Item {
                    kind: "task".to_owned(),
                    id: row.id,
                    qualifier: String::new(),
                });
            }
        }
    }
    let mut rows: Vec<TaskSummary> = Vec::new();
    let mut homes: Vec<Option<String>> = Vec::new();
    for batch in held.chunks(cards::BATCH) {
        let ids: Vec<String> = batch.iter().map(|item| item.id.clone()).collect();
        for card in reads.rows(&cards::TASKS, &cards::args(&ids)) {
            homes.push(card.row.parent_id.clone());
            rows.push(card.row);
        }
    }
    let open = || rows.iter().filter(|row| row.status == "open");
    let mut lead = if let Some((id, title)) = &list {
        let left = open().count() as u64;
        let link = Piece::link(title, "task_list", id);
        match left {
            0 => phrase(words::reply_nothing_on(), &[("list", link)]),
            1 => phrase(words::reply_thing_on(), &[("list", link)]),
            _ => phrase(
                words::reply_things_on(),
                &[
                    ("n", Piece::text(say::opening(&say::count(left)))),
                    ("list", link),
                ],
            ),
        }
    } else {
        vec![Piece::text(listed(cx, "task", total, asked))]
    };
    let soonest = open()
        .filter_map(|row| facts::due_wall(cx, row).map(|due| (due, row)))
        .filter(|(due, _)| {
            asked
                .days
                .as_ref()
                .is_none_or(|days| due.get(..10) <= Some(days.to.as_str()))
        })
        .min_by(|a, b| a.0.cmp(&b.0));
    if rows.len() > 1
        && let Some((due, row)) = soonest
    {
        let late = facts::is_late(cx, &due);
        let date = due.get(..10).unwrap_or(&due);
        let day = cx.day(date);
        let when = match cx.clock(&due).filter(|_| !late || date == cx.today) {
            Some(time) => fill(words::reply_at_time(), &[("day", &day), ("time", &time)]),
            None => day,
        };
        lead.push(Piece::next());
        lead.extend(phrase(
            if late {
                words::reply_oldest()
            } else {
                words::reply_is_for()
            },
            &[
                ("title", Piece::link(&row.title, "task", &row.id)),
                ("when", Piece::text(when)),
            ],
        ));
    }
    let shared = homes
        .first()
        .cloned()
        .flatten()
        .filter(|first| homes.iter().all(|home| home.as_ref() == Some(first)));
    let mut told = Told::says(lead);
    told.body = if held.is_empty() && list.is_none() {
        Body::None
    } else {
        Body::Rows {
            items: held,
            add_to: list.map(|(id, _)| id).or(shared),
            at: BTreeMap::new(),
        }
    };
    told.source = more_in("task", total);
    told
}

fn grid(
    reads: &mut impl Reads,
    cx: &Context,
    total: u64,
    asked: &Asked,
    held: &[Item],
    home: Option<&Item>,
    view: &View,
) -> Told {
    let ids: Vec<String> = held.iter().map(|item| item.id.clone()).collect();
    let mut people: BTreeMap<String, Vec<String>> = BTreeMap::new();
    if !ids.is_empty() {
        for (photo, person) in reads.every(&photos::SELECTION_PEOPLE, &photos::tiles_of(&ids)) {
            people.entry(person).or_default().push(photo);
        }
    }
    let narrowed = view
        .only
        .as_ref()
        .and_then(|person| Some((person, people.get(person)?)));
    let shown: Vec<String> = match narrowed {
        Some((_, with)) => ids.iter().filter(|id| with.contains(id)).cloned().collect(),
        None => ids.clone(),
    };
    let count = if narrowed.is_some() {
        shown.len() as u64
    } else {
        total
    };
    let days = (shown.len() as u64 == count)
        .then(|| taken(reads, cx, &shown))
        .flatten();
    let album =
        home.and_then(|home| facts::name_of(reads, &home.id).map(|title| (home.id.clone(), title)));
    let n = Piece::text(say::opening(&counted(count)));
    let noun = Piece::text(things("photo", count, asked));
    let range = days.as_ref().map(|days| cx.range(days));
    let lead = match (&album, &range) {
        (Some((id, title)), Some(range)) => phrase(
            words::reply_photos_from(),
            &[
                ("n", n),
                ("things", noun),
                ("title", Piece::link(title, "album", id)),
                ("range", Piece::text(range)),
            ],
        ),
        (Some((id, title)), None) => phrase(
            words::reply_photos_from_plain(),
            &[
                ("n", n),
                ("things", noun),
                ("title", Piece::link(title, "album", id)),
            ],
        ),
        (None, Some(range)) if asked.days.is_none() && asked.about.is_none() => phrase(
            words::reply_photos_when(),
            &[("n", n), ("things", noun), ("range", Piece::text(range))],
        ),
        _ => vec![Piece::text(listed(cx, "photo", count, asked))],
    };
    let mut told = Told::says(lead);
    if let Some((person, _)) = narrowed {
        if let Some(name) = facts::name_of(reads, person) {
            told.buttons.push(Button {
                label: fill(words::reply_with(), &[("name", first_name(&name))]),
                tap: Tap::View(View::default()),
                on: true,
            });
        }
    } else if let Some((person, _)) = people
        .iter()
        .filter(|(_, with)| with.len() > 1 && with.len() < ids.len())
        .max_by_key(|(_, with)| with.len())
        && let Some(name) = facts::name_of(reads, person)
    {
        told.buttons.push(Button::new(
            fill(words::reply_only_with(), &[("name", first_name(&name))]),
            Tap::View(View {
                only: Some(person.clone()),
                ..View::default()
            }),
        ));
    }
    told.body = Body::Photos {
        photos: shown,
        total: count,
        album: album.map(|(id, _)| id),
    };
    told
}

fn first_name(name: &str) -> &str {
    name.split_whitespace().next().unwrap_or(name)
}

fn taken(reads: &mut impl Reads, cx: &Context, ids: &[String]) -> Option<Days> {
    let mut days: Vec<String> = reads
        .rows(&photos::TILES, &photos::tiles_of(ids))
        .into_iter()
        .filter_map(|tile| cx.wall(&tile.at)?.get(..10).map(str::to_owned))
        .collect();
    days.sort();
    Some(Days::new(days.first()?, days.last()?))
}

pub(super) fn nothing(cx: &Context, of: &str, asked: &Asked, apps: &[String]) -> Told {
    let plain = Asked {
        about: None,
        ..asked.clone()
    };
    let sentence = match (&asked.about, when_of(cx, of, &plain)) {
        (Some(what), _) if what.is_empty() => words::reply_nothing_plain().to_owned(),
        (Some(_), Some(when)) => fill(
            words::reply_nothing_about_when(),
            &[
                ("things", things(of, 2, asked)),
                ("about", about_of(of, asked).as_deref().unwrap_or_default()),
                ("when", &when),
            ],
        ),
        (Some(what), None) => fill(words::reply_nothing(), &[("what", what)]),
        (None, Some(when)) => fill(
            words::reply_nothing_when(),
            &[("things", things(of, 2, asked)), ("when", &when)],
        ),
        (None, None) => fill(
            words::reply_nothing_at_all(),
            &[("things", things(of, 2, asked))],
        ),
    };
    let mut told = Told::says(vec![Piece::text(sentence)]);
    let own = app_of(of).map(str::to_owned);
    let apps = if apps.is_empty() {
        own.as_slice()
    } else {
        apps
    };
    if let Some(app) = apps.first() {
        let names: Vec<&str> = apps
            .iter()
            .map(|app| crate::assist::starters::app_name(app))
            .filter(|name| !name.is_empty())
            .collect();
        let said = match names.as_slice() {
            [] => String::new(),
            [one] => (*one).to_owned(),
            [first @ .., last] => {
                fill(words::reply_and(), &[("a", &first.join(", ")), ("b", last)])
            }
        };
        told.source = Some((
            app.clone(),
            fill(words::reply_looked(), &[("apps", &said)]),
            Page::App(app.clone()),
        ));
    }
    told
}
