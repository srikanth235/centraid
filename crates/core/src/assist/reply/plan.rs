use centraid_assist::result::Reduced;
use centraid_assist::state::WorkingSet;
use centraid_domain::apps::{cards, money, photos, reminders};
use centraid_domain::chat_query;
use centraid_domain::civil::shift_day;
use centraid_domain::read::Args;
use centraid_vault::rusqlite::{self, Connection};
use centraid_vault::time::zone::parse_wall_iso;

use super::graph::{self, DRAWN};
use super::say::{Context, Days, last_of_month};
use super::{Asked, HOME, ITEMS, Item, On, Reads, Reply, State, facts};
use crate::assist::query::{Filter, read_predicate};
use crate::words::{self, fill};

pub(in crate::assist) struct Read<'a> {
    pub question: &'a str,
    pub set: &'a WorkingSet,
    pub reduced: Option<&'a Reduced>,
    pub shared_name: Option<&'a str>,
    pub summary: &'a str,
    pub apps: &'a [String],
}

pub(in crate::assist) fn plan(
    conn: &Connection,
    cx: &Context,
    read: &Read<'_>,
) -> Option<(Reply, Vec<Item>)> {
    let kind = chat_query::kind(&read.set.kind).ok()?;
    let fields = read_predicate(read.set).ok()?.fields;
    let filters = Filters(&fields);
    let total = read.set.total_count;
    let of = kind.entity.to_owned();
    if kind.id == "daily_figure" {
        return figures(conn, cx, &filters, read).map(|reply| (reply, Vec::new()));
    }
    let mut asked = filters.asked(cx, kind.date.map_or("", |(name, _)| name), read.question);
    let nothing = || Reply::Nothing {
        of: of.clone(),
        asked: Asked {
            about: asked
                .about
                .as_ref()
                .map(|words| with_article(read.question, words, false)),
            ..asked.clone()
        },
        apps: read.apps.to_vec(),
    };
    if kind.id == "transaction"
        && read.reduced.is_some_and(|reduced| reduced.op != "count")
        && let Some(answer) = spending(conn, cx, &filters, &asked)
        && (answer.is_some() || total == 0)
    {
        return Some(answer.unwrap_or_else(|| (nothing(), Vec::new())));
    }
    if total == 0 || read.reduced.is_some() && !read.summary.contains(|c: char| c.is_ascii_digit())
    {
        return Some((nothing(), Vec::new()));
    }
    if read.reduced.is_some_and(|reduced| reduced.op == "count") {
        return Some((Reply::Count { of, total, asked }, Vec::new()));
    }
    if read.reduced.is_some() {
        return None;
    }
    let ids: Vec<String> = read
        .set
        .entity_ids
        .iter()
        .filter_map(|id| centraid_vault::id::format_id_bytes(id).ok())
        .collect();
    if ids.is_empty() {
        return None;
    }
    if let ([only], true) = (ids.as_slice(), total == 1)
        && let Some(held) = inside(conn, &of, only)
    {
        return Some(held);
    }
    let ids = in_order(conn, cx, kind.id, ids);
    let items: Vec<Item> = ids
        .into_iter()
        .take(ITEMS)
        .map(|id| Item {
            kind: of.clone(),
            id,
            qualifier: String::new(),
        })
        .collect();
    asked.about = asked
        .about
        .map(|words| with_article(read.question, &words, true));
    if total > 1
        && let Some(name) = one_name(conn, &of, &filters, &items, read.shared_name)
    {
        return Some((Reply::Which { name, picked: None }, items));
    }
    Some((Reply::Items { of, total, asked }, items))
}

fn one_name(
    conn: &Connection,
    of: &str,
    filters: &Filters<'_>,
    items: &[Item],
    shared: Option<&str>,
) -> Option<String> {
    if !matches!(of, "person" | "event" | "task") {
        return None;
    }
    if let Some(name) = shared {
        return Some(super::say::opening(name));
    }
    let asked = filters.words().filter(|_| of == "person")?.to_lowercase();
    let mut reads = On(conn);
    let mut named = None;
    for batch in items.chunks(cards::BATCH) {
        let ids: Vec<String> = batch.iter().map(|item| item.id.clone()).collect();
        for person in reads.rows(&cards::PEOPLE, &cards::args(&ids)) {
            let part = person
                .title
                .split_whitespace()
                .find(|part| part.to_lowercase() == asked)?;
            named = Some(part.to_owned());
        }
    }
    named
}

struct Filters<'a>(&'a [Filter]);

impl Filters<'_> {
    fn of(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .rev()
            .find(|filter| filter.name == name)
            .map(|filter| filter.value.as_str())
    }

    fn words(&self) -> Option<&str> {
        ["title", "query", "text", "tag", "description"]
            .into_iter()
            .find_map(|name| self.of(name))
            .map(str::trim)
            .filter(|words| !words.is_empty())
    }

    fn days(&self, cx: &Context, name: &str) -> Option<Days> {
        let named = |suffix: &str| {
            [name, "date"]
                .into_iter()
                .find_map(|name| self.of(&format!("{}{suffix}", name.replace(' ', "_"))))
                .and_then(period)
        };
        if let Some(days) = named("") {
            return Some(days);
        }
        let after = named("_after").and_then(|days| shift_day(&days.to, 1));
        let before = named("_before").and_then(|days| shift_day(&days.from, -1));
        match (after, before) {
            (None, None) => None,
            (Some(from), Some(to)) => (from <= to).then(|| Days::new(from, to)),
            (Some(from), None) => (from <= cx.today).then(|| Days::new(from, &cx.today)),
            (None, Some(_)) => None,
        }
    }

    fn asked(&self, cx: &Context, date: &str, question: &str) -> Asked {
        let done = self.of("status") == Some("completed");
        let by = self
            .of("due_before")
            .and_then(period)
            .and_then(|days| shift_day(&days.from, -1));
        let state = match (self.of("status"), &by) {
            (Some("open"), Some(by)) if *by < cx.today => Some(State::Overdue),
            (Some("open"), Some(_)) => Some(State::Due),
            (Some("open"), None) => Some(State::Open),
            _ => done.then_some(State::Done),
        };
        let days = match (state, by) {
            (Some(State::Due), Some(by)) => Some(Days::new(by.clone(), by)),
            _ => self.days(cx, date),
        };
        Asked {
            about: self.words().or_else(|| self.of("category")).map(|words| {
                typed(question, words)
                    .map_or(words, |(_, typed)| typed)
                    .to_owned()
            }),
            days,
            state,
        }
    }
}

fn period(value: &str) -> Option<Days> {
    let day = |text: &str| parse_wall_iso(text).is_some() && text.len() == 10;
    if let Some((from, to)) = value.split_once("..") {
        return (day(from) && day(to)).then(|| Days::new(from, to));
    }
    if day(value) {
        return Some(Days::new(value, value));
    }
    let first = format!("{value}-01");
    (value.len() == 7 && day(&first))
        .then(|| last_of_month(&first))
        .flatten()
        .map(|last| Days::new(first, last))
}

/// Past this many words, what was searched for is the question itself, not a thing's name.
const LONGEST_NAME: usize = 4;

fn typed<'a>(question: &'a str, words: &str) -> Option<(&'a str, &'a str)> {
    let (lower, wanted) = (question.to_lowercase(), words.to_lowercase());
    let at = lower
        .find(&wanted)
        .filter(|_| lower.len() == question.len())?;
    Some((question.get(..at)?, question.get(at..at + wanted.len())?))
}

/// `the plumber` was asked for, so nothing was found about `a plumber`; what was found keeps `the`.
/// A name stands as typed.
fn with_article(question: &str, words: &str, found: bool) -> String {
    if words.contains('_') {
        return String::new();
    }
    let Some((before, typed)) = typed(question, words) else {
        return words.to_owned();
    };
    if typed.split_whitespace().count() > LONGEST_NAME {
        return String::new();
    }
    let rest = question
        .get(before.len() + typed.len()..)
        .unwrap_or_default();
    let before = before.to_lowercase();
    if rest.trim_start().starts_with(char::is_alphanumeric) {
        return typed.to_owned();
    }
    let plural = typed.ends_with('s') && !typed.ends_with("ss");
    let template = match before.split_whitespace().next_back() {
        Some("my") => words::reply_your(),
        Some("the") if found => words::reply_the(),
        Some("a" | "an" | "the") if !plural && typed.starts_with(char::is_lowercase) => {
            if typed.starts_with(['a', 'e', 'i', 'o', 'u']) {
                words::reply_an()
            } else {
                words::reply_a()
            }
        }
        _ => return typed.to_owned(),
    };
    fill(template, &[("what", typed)])
}

fn figures(
    conn: &Connection,
    cx: &Context,
    filters: &Filters<'_>,
    read: &Read<'_>,
) -> Option<Reply> {
    let days = filters.days(cx, "day");
    let one_day = days
        .as_ref()
        .filter(|days| days.from == days.to)
        .map(|days| days.from.clone());
    let nothing = |days: Option<Days>| Reply::Nothing {
        of: "measurement".to_owned(),
        asked: Asked {
            days,
            ..Asked::default()
        },
        apps: read.apps.to_vec(),
    };
    let mut reads = On(conn);
    let Some(metric) = filters.of("metric") else {
        let days = days.unwrap_or_else(|| Days::new(&cx.today, &cx.today));
        return Some(match facts::totals(&mut reads, cx, &days) {
            Some(_) => Reply::Totals { days },
            None => nothing(Some(days)),
        });
    };
    if DRAWN.contains(&metric) && one_day.is_none() {
        let days = graph::health_days(cx, metric, days)?;
        return Some(match graph::health(&mut reads, cx, metric, &days) {
            Some(told) if !told.empty => Reply::Health {
                metric: metric.to_owned(),
                days,
            },
            _ => nothing(Some(days)),
        });
    }
    Some(
        match facts::figure(&mut reads, cx, metric, one_day.as_deref()) {
            Some(_) => Reply::Figure {
                metric: metric.to_owned(),
                day: one_day,
            },
            None => nothing(days),
        },
    )
}

/// Spending over a period. `None` when the question filtered on something the figures of spending
/// do not know, and an empty answer when there is no spending to show.
#[expect(
    clippy::option_option,
    reason = "not a question of spending, or nothing spent"
)]
fn spending(
    conn: &Connection,
    cx: &Context,
    filters: &Filters<'_>,
    asked: &Asked,
) -> Option<Option<(Reply, Vec<Item>)>> {
    if filters.0.iter().any(|filter| {
        !matches!(
            filter.name.as_str(),
            "category" | "title" | "query" | "text" | "field"
        ) && !filter.name.starts_with("posted")
            && !filter.name.starts_with("date")
    }) {
        return None;
    }
    let mut reads = On(conn);
    let category = match filters.of("category") {
        Some(name) => {
            let wanted = name.trim().to_lowercase();
            let rows = reads.every(&money::CATEGORIES, &Args::new());
            let Some(row) = rows
                .iter()
                .find(|row| row.title.to_lowercase() == wanted)
                .or_else(|| {
                    rows.iter()
                        .find(|row| row.title.to_lowercase().contains(&wanted))
                })
            else {
                return Some(None);
            };
            Some((row.id.clone(), row.title.clone()))
        }
        None => None,
    };
    let days = graph::spending_days(cx, asked.days.clone())?;
    let title = filters.words().map(str::to_owned);
    let about = graph::About {
        category: category
            .as_ref()
            .map(|(id, name)| (id.as_str(), name.as_str())),
        title: title.as_deref(),
    };
    let told = graph::spending(&mut reads, cx, &days, &about);
    if told.is_none_or(|told| told.measured.empty) {
        return Some(None);
    }
    let items = category
        .map(|(id, _)| Item {
            kind: "category".to_owned(),
            id,
            qualifier: HOME.to_owned(),
        })
        .into_iter()
        .collect();
    Some(Some((Reply::Spending { days, title }, items)))
}

fn inside(conn: &Connection, of: &str, id: &str) -> Option<(Reply, Vec<Item>)> {
    let mut reads = On(conn);
    let (of, ids, total) = match of {
        "task_list" => {
            let mut rows = reads.every(&reminders::IN_LIST, &Args::new().text("list_id", id));
            rows.sort_by(|a, b| a.position.total_cmp(&b.position));
            let ids: Vec<String> = rows.into_iter().map(|row| row.id).collect();
            ("task", ids.clone(), ids.len())
        }
        "album" => {
            let held = reads
                .rows(&photos::ALBUM_ORDER, &Args::new().text("album", id))
                .into_iter()
                .next()?;
            let total = held.ids.len();
            ("photo", held.ids, total)
        }
        _ => return None,
    };
    let home = Item {
        kind: match of {
            "task" => "task_list",
            _ => "album",
        }
        .to_owned(),
        id: id.to_owned(),
        qualifier: HOME.to_owned(),
    };
    let items = std::iter::once(home)
        .chain(ids.into_iter().take(ITEMS - 1).map(|id| Item {
            kind: of.to_owned(),
            id,
            qualifier: String::new(),
        }))
        .collect();
    Some((
        Reply::Items {
            of: of.to_owned(),
            total: u64::try_from(total).ok()?,
            asked: Asked::default(),
        },
        items,
    ))
}

fn in_order(conn: &Connection, cx: &Context, kind: &str, ids: Vec<String>) -> Vec<String> {
    let statement = match kind {
        "task" => "SELECT id, due FROM task WHERE id IN (SELECT unhex(value) FROM json_each(?1))",
        "event" => {
            "SELECT id, starts FROM event WHERE id IN (SELECT unhex(value) FROM json_each(?1))"
        }
        "transaction" => {
            "SELECT id, posted_on FROM txn WHERE id IN (SELECT unhex(value) FROM json_each(?1))"
        }
        "photo" => {
            "SELECT id, strftime('%Y-%m-%dT%H:%M:%SZ', effective_at / 1000.0, 'unixepoch') FROM photo \
             WHERE id IN (SELECT unhex(value) FROM json_each(?1))"
        }
        "workout" => {
            "SELECT id, strftime('%Y-%m-%dT%H:%M:%SZ', starts / 1000.0, 'unixepoch') FROM activity \
             WHERE id IN (SELECT unhex(value) FROM json_each(?1))"
        }
        _ => return ids,
    };
    let wanted: Vec<String> = ids
        .iter()
        .filter_map(|id| centraid_vault::id::parse_id_bytes(id).ok())
        .map(hex::encode)
        .collect();
    let rows = (|| -> rusqlite::Result<Vec<(String, Option<String>)>> {
        let list = serde_json::to_string(&wanted).unwrap_or_default();
        conn.prepare_cached(statement)?
            .query_map([list], |row| {
                Ok((
                    centraid_vault::id::format_id_bytes(&row.get::<_, Vec<u8>>(0)?)
                        .unwrap_or_default(),
                    row.get::<_, Option<String>>(1)?,
                ))
            })?
            .collect()
    })();
    let Ok(rows) = rows else {
        return ids;
    };
    let now = cx.now();
    let mut dated: Vec<(String, Option<String>)> = rows
        .into_iter()
        .map(|(id, at)| (id, at.and_then(|at| cx.wall(&at))))
        .collect();
    dated.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    let ids_of = |rows: Vec<(String, Option<String>)>| rows.into_iter().map(|(id, _)| id).collect();
    match kind {
        "task" => {
            let (undated, mut due): (Vec<_>, Vec<_>) =
                dated.into_iter().partition(|(_, at)| at.is_none());
            due.extend(undated);
            ids_of(due)
        }
        "event" => {
            let (mut coming, mut past): (Vec<_>, Vec<_>) =
                dated.into_iter().partition(|(_, at)| {
                    at.as_deref().is_some_and(|at| {
                        at >= if at.len() > 10 {
                            now.as_str()
                        } else {
                            cx.today.as_str()
                        }
                    })
                });
            past.reverse();
            coming.extend(past);
            ids_of(coming)
        }
        _ => {
            dated.reverse();
            ids_of(dated)
        }
    }
}
