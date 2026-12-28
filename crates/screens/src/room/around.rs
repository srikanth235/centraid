//! "Around this": what the vault noticed near an item, one row for each app, and the page a row of
//! several opens. Nothing here is stored; the row's Link key makes a link like any other.

use std::collections::BTreeMap;

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::connected as reads;
use centraid_domain::read::Args;
use centraid_search::{Answer as SearchAnswer, SearchRequest};
use serde_json::json;

use super::blocks;
use super::frame::room;
use super::link_picker::{self, LINK_ADD, Shown};
use super::screen::{Build, Event, Input, Outcome, Registry, RoomScreen};
use super::selector::Handler;
use crate::kit::civil;
use crate::strings::{Locale, fill, shared};

const EN: Locale = Locale::En;
const SHOWN: usize = 3;
pub(super) const SHOW_ALL: &str = "around:all";
const PREFIX: &str = "around/";
const PHOTOS_PREFIX: &str = "linked-photos/";
const NAMING_KINDS: [&str; 6] = ["note", "event", "task", "touch", "workout", "txn"];

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Reason {
    With(String),
    At(String),
    Names,
    Time,
}

impl Reason {
    fn rank(&self) -> u8 {
        match self {
            Self::With(_) => 0,
            Self::At(_) => 1,
            Self::Names => 2,
            Self::Time => 3,
        }
    }
}

#[derive(Debug, Clone)]
struct Item {
    shown: Shown,
    reason: Reason,
    starts: Option<i64>,
    ends: Option<i64>,
    amount: Option<String>,
}

struct Group {
    app: &'static str,
    items: Vec<Item>,
    more: bool,
}

#[derive(Default)]
struct Found {
    day: Option<String>,
    groups: Vec<Group>,
}

/// The kinds whose page has the section: a person has "In your vault", a place has its own list,
/// and Locker never takes part.
fn has_around(kind: &str) -> bool {
    !matches!(kind, "person" | "place" | "locker_item")
}

/// A civil day's start and end in the vault's zone, in milliseconds.
pub(super) fn day_bounds(b: &Build<'_>, day: &str) -> Option<(i64, i64)> {
    use centraid_vault::time::zone::parse_wall_iso;
    let zone = b
        .door
        .time_zone()
        .or_else(|| centraid_vault::time::FireZone::named("UTC").ok())?;
    let start = |day: &str| -> Option<i64> {
        let wall = parse_wall_iso(&format!("{day}T00:00"))?;
        centraid_vault::time::recurrence::parse_instant_ms(
            &zone.resolve_wall_time_forward(wall).instant,
        )
    };
    let next = civil::plus_days(day, 1)?;
    Some((start(day)?, start(&next)?))
}

/// The local wall time of a stored moment: a day alone keeps no time.
fn wall(b: &Build<'_>, text: Option<&str>, at_ms: Option<i64>) -> Option<String> {
    match (text, at_ms) {
        (Some(text), _) if text.ends_with('Z') => b.door.wall_time(text),
        (Some(text), _) => Some(text.to_owned()),
        (None, Some(ms)) => {
            let iso = centraid_vault::clock::format_iso_ms(ms);
            Some(b.door.wall_time(&iso).unwrap_or(iso))
        }
        (None, None) => None,
    }
}

fn minutes(wall: &str) -> Option<i64> {
    let days = civil::epoch_day_of(wall.get(..10)?)?;
    let hours: i64 = wall.get(11..13)?.parse().ok()?;
    let minutes: i64 = wall.get(14..16)?.parse().ok()?;
    Some(days * 1440 + hours * 60 + minutes)
}

fn distance(item: &Item, at: Option<i64>) -> i64 {
    let (Some(at), Some(start)) = (at, item.starts) else {
        return i64::MAX;
    };
    let end = item.ends.unwrap_or(start).max(start);
    if at < start {
        start - at
    } else {
        (at - end).max(0)
    }
}

fn gather(b: &mut Build<'_>, id: &str, subject: &reads::Subject) -> Result<Found, String> {
    if !has_around(&subject.kind) {
        return Ok(Found::default());
    }
    let told = |refused: super::door::Refused| refused.0;
    let moment = wall(b, subject.starts.as_deref(), subject.at_ms);
    let at = moment.as_deref().and_then(minutes);
    let day = moment.and_then(|wall| wall.get(..10).map(str::to_owned));
    let ties = b
        .run(&reads::TIES, &Args::new().text("id", id))
        .map_err(told)?
        .rows;
    let mut people: Vec<&reads::Tie> = Vec::new();
    for tie in ties.iter().filter(|tie| tie.kind == "person") {
        if tie.id != subject.owner
            && people.len() < reads::PEOPLE
            && people.iter().all(|known| known.id != tie.id)
        {
            people.push(tie);
        }
    }
    let place = ties.iter().find(|tie| tie.kind == "place");
    let mut shared_args = Args::new().text("id", id);
    for (at, name) in ["p1", "p2", "p3"].into_iter().enumerate() {
        shared_args = shared_args.text(name, people.get(at).map_or("", |tie| &tie.id));
    }
    shared_args = shared_args.text("place", place.map_or("", |tie| &tie.id));
    let tied = !people.is_empty() || place.is_some();

    let mut near = Vec::new();
    if let Some(day) = &day
        && let Some((from, to)) = day_bounds(b, day)
    {
        let away = |days| civil::plus_days(day, days).unwrap_or_else(|| day.clone());
        let spot = place.map_or_else(
            || subject.place_text.clone().unwrap_or_default(),
            |tie| tie.title.clone(),
        );
        let args = shared_args
            .clone()
            .day("day", day)
            .day("next", away(1))
            .day("week", away(-8))
            .day("after", away(2))
            .int("from_ms", from)
            .int("to_ms", to)
            .text("from_text", centraid_vault::clock::format_iso_ms(from))
            .text("to_text", centraid_vault::clock::format_iso_ms(to))
            .text("spot", &spot);
        near.extend(b.run(&reads::ON_DAY, &args).map_err(told)?.rows);
        if tied {
            near.extend(
                b.run(&reads::UNDATED_SHARING, &shared_args)
                    .map_err(told)?
                    .rows,
            );
        }
    } else if tied {
        near.extend(b.run(&reads::SHARING, &shared_args).map_err(told)?.rows);
    }
    let naming = naming(b, id, &subject.title)?;

    let mut items: BTreeMap<String, (Item, bool)> = BTreeMap::new();
    let name_of = |tie: &str| {
        ties.iter()
            .find(|known| known.id == tie)
            .map(|known| known.title.clone())
            .unwrap_or_default()
    };
    for row in near {
        let reason = match (&row.person, &row.place) {
            (Some(person), _) => Reason::With(name_of(person)),
            (None, Some(_)) => Reason::At(place.map_or_else(
                || subject.place_text.clone().unwrap_or_default(),
                |tie| tie.title.clone(),
            )),
            (None, None) => Reason::Time,
        };
        let timed = row.timing.as_deref() != Some("all-day");
        let moment = |text: Option<&str>, ms: Option<i64>| {
            wall(b, text, ms)
                .filter(|_| timed)
                .as_deref()
                .and_then(minutes)
        };
        let item = Item {
            starts: moment(row.starts.as_deref(), row.at_ms),
            ends: moment(row.ends.as_deref(), None),
            amount: row
                .amount_minor
                .zip(row.currency.as_deref())
                .map(|(minor, currency)| super::money::fmt_minor(minor.saturating_abs(), currency)),
            reason,
            shown: Shown {
                id: row.id.clone(),
                kind: row.kind,
                title: row.title,
                who: row.who,
                who_id: row.who_id,
            },
        };
        let more = row.more;
        items
            .entry(row.id)
            .and_modify(|(held, held_more)| {
                *held_more |= more;
                if item.reason.rank() < held.reason.rank() {
                    held.reason = item.reason.clone();
                }
            })
            .or_insert((item, more));
    }
    for source in naming {
        items
            .entry(source.id.clone())
            .and_modify(|(held, _)| {
                if held.reason == Reason::Time {
                    held.reason = Reason::Names;
                }
            })
            .or_insert_with(|| {
                (
                    Item {
                        shown: Shown {
                            id: source.id,
                            kind: source.kind,
                            title: source.title,
                            who: None,
                            who_id: None,
                        },
                        reason: Reason::Names,
                        starts: None,
                        ends: None,
                        amount: None,
                    },
                    false,
                )
            });
    }

    let mut groups: Vec<Group> = Vec::new();
    for (item, more) in items.into_values() {
        let app = super::search_view::app_of(&item.shown.kind);
        match groups.iter_mut().find(|group| group.app == app) {
            Some(group) => {
                group.items.push(item);
                group.more |= more;
            }
            None => groups.push(Group {
                app,
                items: vec![item],
                more,
            }),
        }
    }
    let order = |item: &Item| (item.reason.rank(), distance(item, at), item.starts);
    for group in &mut groups {
        group.items.sort_by_key(|item| order(item));
        group.more &= group.items.len() > 1;
    }
    groups.sort_by_key(|group| {
        let (rank, distance, _) = order(&group.items[0]);
        (rank, distance, super::search_view::app_place(group.app))
    });
    Ok(Found { day, groups })
}

/// Items whose own words write this item's title: the vault's search finds them, and one read says
/// which of them hold the name as it is written.
fn naming(b: &mut Build<'_>, id: &str, title: &str) -> Result<Vec<reads::Named>, String> {
    if title.trim().is_empty() {
        return Ok(Vec::new());
    }
    let request = naming_request(id, title);
    let Ok(SearchAnswer::Data { page, .. }) = b.door.search_page(&request) else {
        return Ok(Vec::new());
    };
    if page.rows.is_empty() {
        return Ok(Vec::new());
    }
    let mut args = Args::new().text("id", id).text("title", title.trim());
    for (at, name) in ["h1", "h2", "h3", "h4", "h5", "h6", "h7", "h8"]
        .into_iter()
        .enumerate()
    {
        args = args.text(name, page.rows.get(at).map_or("", |hit| &hit.id));
    }
    b.run(&reads::NAMING, &args)
        .map(|answer| answer.rows)
        .map_err(|refused| refused.0)
}

fn naming_request(id: &str, title: &str) -> SearchRequest {
    SearchRequest::across(
        NAMING_KINDS.iter().map(|kind| (*kind).to_owned()),
        title,
        reads::NAMED,
    )
    .direct()
    .excluding(vec![id.to_owned()])
}

fn noun(app: &str) -> String {
    match app {
        "photos" => shared::around_photos(EN),
        "calendar" => shared::around_events(EN),
        "money" => shared::around_payments(EN),
        "health" => shared::around_workouts(EN),
        "people" => shared::around_touches(EN),
        "notes" => shared::around_notes(EN),
        "docs" => shared::around_documents(EN),
        _ => shared::around_reminders(EN),
    }
}

impl Group {
    fn title(&self) -> String {
        let [only] = self.items.as_slice() else {
            let count = self.items.len();
            let said = if self.more {
                format!("{count}+")
            } else {
                count.to_string()
            };
            return fill(&noun(self.app), &[("n", &said)]);
        };
        only.title()
    }

    fn reason(&self, b: &Build<'_>) -> String {
        let first = &self.items[0].reason;
        let alike = self
            .items
            .iter()
            .filter(|item| item.reason == *first)
            .count();
        if *first == Reason::Time {
            let times: Vec<i64> = self.items.iter().filter_map(|item| item.starts).collect();
            return match (times.iter().min(), times.iter().max()) {
                (Some(from), Some(to)) if times.len() == self.items.len() => {
                    let (from, to) = (clock(b, *from), clock(b, *to));
                    if from == to {
                        from
                    } else {
                        format!("{from} – {to}")
                    }
                }
                _ if self.app == "calendar" && times.is_empty() => shared::all_day(EN),
                _ => shared::around_same_day(EN),
            };
        }
        if alike == self.items.len() {
            return worded(first);
        }
        let count = alike.to_string();
        match first {
            Reason::With(name) => fill(
                &shared::around_some_with(EN),
                &[("n", &count), ("name", name)],
            ),
            Reason::At(place) => fill(
                &shared::around_some_at(EN),
                &[("n", &count), ("place", place)],
            ),
            _ => fill(&shared::around_some_named(EN), &[("n", &count)]),
        }
    }
}

impl Item {
    fn title(&self) -> String {
        let title = if self.shown.kind == "touch" && matches!(self.reason, Reason::With(_)) {
            Shown {
                who: None,
                ..self.shown.clone()
            }
            .title()
        } else {
            self.shown.title()
        };
        match &self.amount {
            Some(amount) => format!("{title} · {amount}"),
            None => title,
        }
    }

    fn reason(&self, b: &Build<'_>) -> String {
        match (&self.reason, self.starts) {
            (Reason::Time, Some(at)) => clock(b, at),
            (Reason::Time, None) if self.shown.kind == "event" => shared::all_day(EN),
            (Reason::Time, None) => shared::around_same_day(EN),
            (reason, _) => worded(reason),
        }
    }
}

fn worded(reason: &Reason) -> String {
    match reason {
        Reason::With(name) => fill(&shared::around_with(EN), &[("name", name)]),
        Reason::At(place) => fill(&shared::around_at(EN), &[("place", place)]),
        Reason::Names => shared::around_names(EN),
        Reason::Time => String::new(),
    }
}

fn clock(b: &Build<'_>, at: i64) -> String {
    let of_day = at.rem_euclid(1440);
    civil::time_for(
        EN,
        &format!("{:02}:{:02}", of_day / 60, of_day % 60),
        b.door.hour_cycle(),
    )
}

fn linking(
    row: blocks::Row,
    b: &mut Build<'_>,
    name: &str,
    said: &str,
    ids: &[&str],
) -> blocks::Row {
    row.link_key(
        &mut b.sel,
        &format!("{name}/link"),
        &fill(&shared::link_named(EN), &[("title", said)]),
        Handler::Tag(format!("{LINK_ADD}{}", ids.join(","))),
    )
}

pub(super) fn section(
    b: &mut Build<'_>,
    id: &str,
    subject: &reads::Subject,
) -> Result<Option<wire::RoomBlock>, String> {
    let found = gather(b, id, subject)?;
    if found.groups.is_empty() {
        return Ok(None);
    }
    let every = b.ui.around_all || found.groups.len() <= SHOWN;
    let shown = if every { found.groups.len() } else { SHOWN };
    let mut rows = Vec::new();
    for group in &found.groups[..shown] {
        let title = group.title();
        let (name, open) = match group.items.as_slice() {
            [only] => (format!("around/{}", only.shown.id), only.shown.route(id)),
            _ => (
                format!("around/{}", group.app),
                format!("{PREFIX}{id}/{}", group.app),
            ),
        };
        let ids: Vec<&str> = group
            .items
            .iter()
            .map(|item| item.shown.id.as_str())
            .collect();
        let reason = group.reason(b);
        let row = blocks::row(&mut b.sel, &name, &title, Handler::Open(open))
            .meta(&reason)
            .mark(blocks::glyph_mark(
                super::search_view::kind_icon(&group.items[0].shown.kind),
                group.app,
            ));
        rows.push(linking(row, b, &name, &title, &ids).into_block());
    }
    if !every {
        rows.push(
            blocks::row(
                &mut b.sel,
                SHOW_ALL,
                &shared::show_all(EN),
                Handler::Tag(SHOW_ALL.to_owned()),
            )
            .into_block(),
        );
    }
    let mut section = blocks::section(&mut b.sel, "section/around", &shared::around_heading(EN));
    if let Some(day) = &found.day {
        section = section.count_label(&civil::short(EN, day, &b.door.today()));
    }
    Ok(Some(section.blocks(rows).into_block()))
}

pub fn registry() -> Registry {
    Registry::new().with(Box::new(|key| {
        if let Some(id) = key.strip_prefix(PHOTOS_PREFIX) {
            return Some(Box::new(LinkedPhotos { id: id.to_owned() }));
        }
        let (id, app) = key.strip_prefix(PREFIX)?.split_once('/')?;
        Some(Box::new(Folded {
            id: id.to_owned(),
            app: app.to_owned(),
        }))
    }))
}

struct Folded {
    id: String,
    app: String,
}

impl Folded {
    fn group(&self, b: &mut Build<'_>) -> Result<Option<Group>, String> {
        let Some(subject) = link_picker::subject(b, &self.id)? else {
            return Ok(None);
        };
        Ok(gather(b, &self.id, &subject)?
            .groups
            .into_iter()
            .find(|group| group.app == self.app))
    }
}

impl RoomScreen for Folded {
    fn key(&self) -> String {
        format!("{PREFIX}{}/{}", self.id, self.app)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let page = room(wire::RoomKind::PushedPage, &self.key());
        let group = match self.group(b) {
            Ok(group) => group,
            Err(sentence) => {
                return page
                    .title(&shared::around_heading(EN))
                    .back_from(b, &shared::around_heading(EN))
                    .failed(&mut b.sel, &sentence, &shared::kit_retry(EN))
                    .build();
            }
        };
        let Some(group) = group else {
            return page
                .title(&shared::around_heading(EN))
                .back_from(b, &shared::around_heading(EN))
                .ready(vec![blocks::empty(
                    blocks::glyph("Link", ""),
                    &shared::around_none(EN),
                    None,
                )])
                .build();
        };
        let title = group.title();
        let content = if group.app == "photos" {
            let photos: Vec<(String, String)> = group
                .items
                .iter()
                .map(|item| (item.shown.id.clone(), item.shown.title()))
                .collect();
            super::photos::plain_grid(b, &photos, String::new())
        } else {
            let rows = group
                .items
                .iter()
                .map(|item| {
                    let name = format!("around/{}", item.shown.id);
                    let title = item.title();
                    let reason = item.reason(b);
                    let row = blocks::row(
                        &mut b.sel,
                        &name,
                        &title,
                        Handler::Open(item.shown.route(&self.id)),
                    )
                    .meta(&reason)
                    .mark(blocks::glyph_mark(
                        super::search_view::kind_icon(&item.shown.kind),
                        group.app,
                    ));
                    linking(row, b, &name, &title, &[&item.shown.id]).into_block()
                })
                .collect::<Vec<_>>();
            blocks::section(&mut b.sel, "section/around", "")
                .blocks(rows)
                .into_block()
        };
        page.title(&title)
            .back_from(b, &shared::around_heading(EN))
            .ready(vec![content])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        link_picker::handle(e, tag, &self.id).unwrap_or_default()
    }
}

pub(super) fn linked_photos_route(id: &str) -> String {
    format!("{PHOTOS_PREFIX}{id}")
}

struct LinkedPhotos {
    id: String,
}

impl RoomScreen for LinkedPhotos {
    fn key(&self) -> String {
        linked_photos_route(&self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let page = room(wire::RoomKind::PushedPage, &self.key());
        let answer = b.reload(
            &reads::LINKED_PHOTOS,
            &Args::new().text("id", &self.id),
            b.ui.linked_loaded,
        );
        match answer {
            Ok(photos) => {
                // The photo read can return a larger first page than ordinary links.
                // Advance from the number already drawn on the next More request.
                b.ui.linked_loaded = b.ui.linked_loaded.max(photos.rows.len());
                let title = fill(
                    &shared::around_photos(EN),
                    &[(
                        "n",
                        &link_picker::counted(photos.rows.len(), photos.next.is_some()),
                    )],
                );
                let tiles: Vec<(String, String)> = photos
                    .rows
                    .into_iter()
                    .map(|(id, title)| {
                        let title = if title.is_empty() {
                            shared::link_kind_photo(EN)
                        } else {
                            title
                        };
                        (id, title)
                    })
                    .collect();
                let next = if photos.next.is_some() {
                    b.sel.next_page("linked/more", link_picker::LINKED_SECTION)
                } else {
                    String::new()
                };
                let grid = super::photos::plain_grid(b, &tiles, next);
                page.title(&title)
                    .back_from(b, &shared::footer_linked_to(EN))
                    .ready(vec![grid])
                    .build()
            }
            Err(refused) => page
                .title(&shared::footer_linked_to(EN))
                .back_from(b, &shared::footer_linked_to(EN))
                .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                .build(),
        }
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        link_picker::handle(e, tag, &self.id).unwrap_or_default()
    }
}

/// What the row's Link key asks for: every item of the row, joined to the page's own in one step.
pub(super) fn link_input(source: &str, targets: &str) -> serde_json::Value {
    let mut ids = targets.split(',');
    let first = ids.next().unwrap_or_default();
    json!({ "a": source, "b": first, "more": ids.collect::<Vec<_>>() })
}

#[cfg(test)]
pub(super) mod tests {
    use std::sync::Arc;

    use centraid_search::Target;
    use centraid_search::page::Page;

    use super::super::door::{Done, Door, Refused};
    use super::super::selector::Act;
    use super::super::ui::Ui;
    use super::*;

    pub(in crate::room) struct Reading {
        pub path: std::path::PathBuf,
        pub naming: Vec<String>,
    }

    pub(in crate::room) fn vault(dir: &std::path::Path, ids: &str) -> centraid_core::Handle {
        use centraid_core::{Core, CoreConfig};
        use centraid_vault::clock::{FixedClock, SeededIds};
        let words = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
        let now = centraid_vault::clock::parse_iso_ms("2026-11-26T00:00:00.000Z").unwrap();
        let seed = centraid_identity::RecoveryPhrase::parse(words)
            .expect("phrase")
            .seed();
        let handle = Core::open(
            CoreConfig::new(dir.join("vault.db"))
                .for_fast_test()
                .with_seed(seed, 0)
                .with_clock(Arc::new(FixedClock::at(now)), Arc::new(SeededIds::new(ids))),
        )
        .expect("core opens");
        handle
            .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
            .expect("founded");
        handle
    }

    pub(in crate::room) fn made(
        handle: &centraid_core::Handle,
        name: &str,
        input: serde_json::Value,
    ) -> String {
        let key = format!("{name}-{input}");
        let outcome = handle.command(name, &input, &key).expect(name);
        outcome.output["id"]
            .as_str()
            .unwrap_or_else(|| panic!("{name}: {outcome:?}"))
            .to_owned()
    }

    impl Door for Reading {
        fn undo_generation(&self) -> u64 {
            0
        }

        fn act(&self, _: &Act) -> Result<Done, Refused> {
            unreachable!("a read does not act")
        }

        fn undo(&self) -> Result<Done, Refused> {
            unreachable!("a read does not undo")
        }

        fn now_ms(&self) -> i64 {
            0
        }

        fn reader(&self) -> Result<centraid_domain::read::Reader, Refused> {
            centraid_domain::read::Reader::open(&self.path).map_err(Refused::unread)
        }

        fn search_page(&self, _: &SearchRequest) -> Result<SearchAnswer, Refused> {
            Ok(SearchAnswer::Data {
                page: Page {
                    rows: self
                        .naming
                        .iter()
                        .map(|id| Target {
                            entity: "note".to_owned(),
                            id: id.clone(),
                            ..Target::default()
                        })
                        .collect(),
                    next: None,
                },
                window: 1,
            })
        }
    }

    #[test]
    fn a_full_day_costs_nine_statements_and_so_does_a_day_of_hundreds() {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = vault(dir.path(), "around-bounds");
        let made = |name: &str, input: serde_json::Value| made(&handle, name, input);
        let ana = made("person.add", json!({ "title": "Ana" }));
        let here = made(
            "event.propose",
            json!({ "title": "Board review", "starts": "2026-11-26T10:00",
                    "ends": "2026-11-26T10:30", "timing": "floating", "guests": [{ "person_id": ana }] }),
        );
        let note = made(
            "note.create",
            json!({ "title": "Plans", "body": "After Board review we eat." }),
        );
        let door = Reading {
            path: handle
                .with_vault(|vault| Ok(vault.path().to_owned()))
                .expect("path"),
            naming: vec![note],
        };
        let cost = || {
            let mut ui = Ui::default();
            let mut build = Build::new(&mut ui, &door, 1);
            let page = link_picker::connected(&mut build, &here).expect("connected");
            assert!(page.around.is_some());
            build.reader().expect("reader").answered()
        };
        let few = cost();
        for index in 0..150 {
            let at = format!("2026-11-26T{:02}:{:02}", index % 24, index % 60);
            made(
                "touch.log",
                json!({ "people": [ana], "kind": "call", "starts": format!("{at}:00.000Z") }),
            );
            made(
                "event.propose",
                json!({ "title": format!("Event {index}"), "starts": at, "ends": "2026-11-27T01:00",
                        "timing": "floating", "guests": [{ "person_id": ana }] }),
            );
            made(
                "task.add",
                json!({ "title": format!("Errand {index}"), "due": "2026-11-26" }),
            );
        }
        assert_eq!(few, 9, "the page's own nine, below the fifteen it had");
        assert_eq!(cost(), few, "whatever the day holds");
    }

    #[test]
    fn the_name_search_reads_only_kinds_with_text_and_leaves_the_page_itself_out() {
        let request = naming_request("photo-1", "Morning walk");
        assert_eq!(request.kinds, NAMING_KINDS.map(str::to_owned));
        assert_eq!(request.page.limit, reads::NAMED);
        assert_eq!(request.excluded_ids, vec!["photo-1".to_owned()]);
        assert!(!request.include_related);
    }

    #[test]
    fn a_link_key_joins_every_item_of_its_row_in_one_step() {
        assert_eq!(
            link_input("here", "one,two,three"),
            json!({ "a": "here", "b": "one", "more": ["two", "three"] })
        );
    }
}
