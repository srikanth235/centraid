use std::collections::BTreeMap;

use super::mint_uuid_v7;
use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::people as reads;
use centraid_domain::apps::{chat as chat_reads, entity as entity_reads};
use centraid_domain::read::{Args, Read};
use serde_json::{Map, Value, json};

use super::blocks::{self, Confirm, glyph};
use super::door::Door;
use super::first;
use super::form::{self, Explicit, Save};
use super::frame::{self, room};
use super::screen::{Build, Event, Input, LastPage, Outcome, Registry, RoomScreen, Status};
use super::search_view;
use super::selector::{Act, Handler, Sel};
use crate::strings::{
    Locale, fill, follow as follow_words, home as home_words, people as words, shared,
};

fn people_first_card(b: &mut Build<'_>) -> wire::RoomBlock {
    people_card(b, home_words::first_open_people(EN))
}

fn people_card(b: &mut Build<'_>, sentence: String) -> wire::RoomBlock {
    let status = super::follow::status(b.door, "contacts");
    if status
        .as_ref()
        .is_some_and(|s| s.enrolled && !super::follow::uncertain(s))
    {
        return first::connected_empty(
            b,
            "people",
            glyph("User", "people"),
            &words::connected_title(EN),
            &words::connected_empty(EN),
            home_words::first_open_or_add(EN),
        );
    }
    let refused = status
        .as_ref()
        .is_some_and(first::permission_refused)
        .then(|| {
            (
                home_words::refused_contacts_title(EN),
                home_words::refused_contacts_body(EN),
            )
        });
    first::first_open(
        b,
        first::FirstOpen {
            app: "people",
            icon: "User",
            hue: "people",
            sentence,
            action: Some((
                first::import("people"),
                home_words::first_open_import_contacts(EN),
            )),
            tail: first::Tail::OrAdd,
            refused,
        },
    )
}

pub const PEOPLE: &str = "people";
pub const LISTS: &str = "people/lists";
pub const NEW_PERSON: &str = "people/new";
pub const NEW_LIST: &str = "people/lists/new";
pub const TRASH: &str = "people/trash";

const EN: Locale = Locale::En;
const MAX_PERSON_CHILDREN: usize = 500;
const MAX_ROSTER_PEOPLE: usize = 10_000;

fn read_person_pages_up_to<R: 'static>(
    b: &mut Build<'_>,
    read: &Read<R>,
    base: Args,
    limit: usize,
) -> Result<Vec<R>, super::door::Refused> {
    let answer = b.pages(read, &base, limit + 1, LastPage::Keep)?;
    if answer.rows.len() > limit {
        return Err(super::door::Refused(shared::read_failed(EN)));
    }
    Ok(answer.rows)
}

fn read_person_pages<R: 'static>(
    b: &mut Build<'_>,
    read: &Read<R>,
    base: Args,
) -> Result<Vec<R>, super::door::Refused> {
    read_person_pages_up_to(b, read, base, MAX_PERSON_CHILDREN)
}

const PREVIEW_LIMIT: usize = 3;
/// How many of each source the person page's timeline draws from, and how many rows it shows.
const TIMELINE_PER_SOURCE: usize = 4;
const TIMELINE_SHOWN: usize = 12;
const MAX_NAME_CHARS: usize = 200;
const MAX_META_CHARS: usize = 200;
const MAX_TOUCH_NOTE_CHARS: usize = 4_000;
const MAX_VALUE_CHARS: usize = 300;
const FILTER_STARRED: &str = "filter/starred";
const FILTER_OVERDUE: &str = "filter/overdue";
pub const TOUCH: &str = "people/touch";
/// How far ahead a date with a reminder on is "coming up" (main's `REMINDER_CHIP_DAYS`).
const UPCOMING_DAYS: i64 = 30;
const SORT_NAME: &str = "sort/name";
const SORT_RECENT: &str = "sort/recent";
const CADENCE_NEVER: &str = "never";
const TOP_FIELDS: [&str; 4] = ["role", "org", "nickname", "met"];
const CADENCE_CHOICES: [u32; 5] = [14, 30, 90, 180, 365];

fn cadence_words(days: u64) -> String {
    match days {
        14 => words::cadence_fortnight(EN),
        30 => words::cadence_month(EN),
        90 => words::cadence_quarter(EN),
        180 => words::cadence_half_year(EN),
        365 => words::cadence_year(EN),
        n => words::cadence_days(EN, n),
    }
}

const CONTACT_LABELS: [&str; 4] = ["mobile", "work", "home", "other"];

fn contact_label_words(label: &str) -> String {
    match label {
        "mobile" => words::label_mobile(EN),
        "work" => words::label_work(EN),
        "home" => words::label_home(EN),
        "other" => words::label_other(EN),
        custom => custom.to_owned(),
    }
}

/// What a value is, read from the value: an address with `@` is email, a link starts like one,
/// digits and phone punctuation are a phone, words with a number are an address.
fn contact_kind_of(value: &str) -> &'static str {
    let value = value.trim();
    let lower = value.to_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("www.") {
        "url"
    } else if value.contains('@') && !value.starts_with('@') && !value.contains(' ') {
        "email"
    } else if value.chars().filter(char::is_ascii_digit).count() >= 3
        && value
            .chars()
            .all(|c| c.is_ascii_digit() || " +-().".contains(c))
    {
        "phone"
    } else if value.contains(' ') && value.chars().any(|c| c.is_ascii_digit()) {
        "address"
    } else {
        "handle"
    }
}

fn import_file_name(name: &str) -> String {
    let leaf = name.rsplit(['/', '\\']).next().unwrap_or_default().trim();
    if leaf.is_empty() || leaf.chars().any(char::is_control) {
        shared::trash_untitled(EN).to_owned()
    } else {
        leaf.chars().take(200).collect()
    }
}

#[must_use]
pub fn registry() -> Registry {
    Registry::new()
        .exact(PEOPLE, || Box::new(PeopleList::default()))
        .exact(LISTS, || Box::new(ListsPage::default()))
        .exact(TOUCH, || Box::new(TouchPage::default()))
        .exact(NEW_PERSON, || Box::new(PersonForm::new_person()))
        .exact(NEW_LIST, || Box::new(NewListForm::default()))
        .exact(TRASH, || Box::new(PeopleTrash::default()))
        .exact("people/trash/empty", || Box::new(EmptyTrashConfirm))
        .with(Box::new(|key| {
            if let Some(id) = key.strip_prefix("people/trash/purge/") {
                return Some(Box::new(PurgeConfirm { id: id.to_owned() }));
            }
            if let Some(rest) = key
                .strip_prefix(TOUCH)
                .and_then(|rest| rest.strip_prefix('/'))
            {
                if let Some(id) = rest.strip_suffix("/person") {
                    return Some(Box::new(PersonDetail {
                        id: String::new(),
                        touch: Some(id.to_owned()),
                    }));
                }
                return Some(Box::new(TouchForm {
                    id: rest.to_owned(),
                    ..TouchForm::default()
                }));
            }
            if let Some(rest) = key.strip_prefix("people/list/") {
                if let Some(id) = rest.strip_suffix("/rename") {
                    return Some(Box::new(NewListForm {
                        renaming: Some(id.to_owned()),
                        ..NewListForm::default()
                    }));
                }
                if let Some(id) = rest.strip_suffix("/add") {
                    return Some(Box::new(AddToList {
                        id: id.to_owned(),
                        loaded: reads::LIST_CANDIDATES.decl.bound,
                    }));
                }
                return Some(Box::new(ListDetail {
                    id: rest.to_owned(),
                    loaded: 50,
                }));
            }
            if let Some(rest) = key.strip_prefix("person/") {
                if let Some(page) = super::versions::resolve("person", rest, &words::title(EN)) {
                    return Some(page);
                }
                if let Some(id) = rest.strip_suffix("/edit") {
                    return Some(Box::new(PersonForm::edit_person(id.to_owned())));
                }
                if let Some(id) = rest.strip_suffix("/trash-confirm") {
                    return Some(Box::new(TrashPersonConfirm { id: id.to_owned() }));
                }
                if let Some(id) = rest.strip_suffix("/touch-kind") {
                    return Some(Box::new(TouchKindSheet {
                        person_id: id.to_owned(),
                        kinds: Vec::new(),
                        loaded: 50,
                    }));
                }
                if let Some((id, source)) = rest.split_once("/with/") {
                    return Some(Box::new(WithSection {
                        id: id.to_owned(),
                        source: source.to_owned(),
                        loaded: 50,
                    }));
                }
                if let Some((id, target)) = rest.split_once("/merge/") {
                    return Some(Box::new(MergeConfirm {
                        from: id.to_owned(),
                        into: target.to_owned(),
                    }));
                }
                if let Some(id) = rest.strip_suffix("/merge") {
                    return Some(Box::new(MergePick {
                        id: id.to_owned(),
                        loaded: reads::LIST.decl.bound,
                    }));
                }
                return Some(Box::new(PersonDetail {
                    id: rest.to_owned(),
                    touch: None,
                }));
            }
            None
        }))
}

fn draft_key_for(door: &dyn Door, kind: &str) -> Option<String> {
    let vault = door.vault_id();
    if vault.is_empty() {
        None
    } else {
        Some(format!("draft.{vault}.{kind}"))
    }
}

fn draft_key(door: &dyn Door) -> Option<String> {
    draft_key_for(door, "person")
}

fn people_band(b: &mut Build<'_>, active_tab: &str) -> wire::RoomBand {
    let follow_rows = super::follow::items(b, "contacts");
    let sel = &mut b.sel;
    let tabs = vec![
        frame::tab(
            sel,
            "tab/people",
            &words::tab_people(EN),
            "Users",
            active_tab == PEOPLE,
        ),
        frame::tab(
            sel,
            "tab/touch",
            &words::tab_touch(EN),
            "Activity",
            active_tab == TOUCH,
        ),
    ];
    let more_items = vec![
        super::more::row(
            sel,
            "more/lists",
            &words::more_lists(EN),
            "",
            "List",
            Handler::Open(LISTS.to_owned()),
        ),
        super::more::row(
            sel,
            "more/import",
            &words::more_import(EN),
            &words::more_import_meta(EN),
            "Download",
            Handler::Tag("more:import".to_owned()),
        ),
        super::more::row(
            sel,
            "more/export",
            &words::more_export(EN),
            &words::more_export_meta(EN),
            "Upload",
            Handler::Tag("more:export".to_owned()),
        ),
        super::more::trash(sel, Handler::Open(TRASH.to_owned())),
    ];
    let more_menu = super::more::sheet(sel, &words::title(EN), follow_rows, more_items);
    let mut band = frame::band(
        tabs,
        Some(Handler::Tag("nav:home".to_owned())),
        Some(Handler::SearchOpen),
        sel,
    );
    band.more_selector_id = sel.anchor("band/more");
    band.more = Some(more_menu);
    band
}

fn handle_more_or_nav(e: &mut Event<'_>, tag: &str) -> Option<Outcome> {
    if let Some(outcome) = super::follow::handle(e, tag) {
        return Some(outcome);
    }
    match tag {
        "nav:home" => Some(Outcome::replace(super::shell::HOME)),
        "tab:tab/people" => Some(Outcome::replace(PEOPLE)),
        "tab:tab/touch" => Some(Outcome::replace(TOUCH)),
        "more:import" => Some(Outcome::effect(
            "import:people:result",
            wire::shell_effect::Kind::PickFile(wire::ShellPickFile {
                types: vec![
                    "text/vcard".to_owned(),
                    "text/x-vcard".to_owned(),
                    "text/csv".to_owned(),
                ],
                multiple: false,
            }),
        )),
        "more:export" => Some(super::export::ask(
            "person.export_vcf",
            json!({}),
            &shared::owner_reason_export(EN),
        )),
        _ => None,
    }
}

fn summary_meta(person: &reads::PersonSummary, is_self: bool) -> String {
    if is_self {
        return words::my_card(EN);
    }
    let mut parts = Vec::new();
    if let Some(role) = person.role.as_deref().filter(|s| !s.is_empty()) {
        parts.push(role.to_owned());
    }
    if let Some(org) = person.org.as_deref().filter(|s| !s.is_empty()) {
        parts.push(org.to_owned());
    }
    if let Some(days) = person.cadence_days
        && let Ok(n) = u64::try_from(days)
    {
        parts.push(words::cadence_days(EN, n));
    }
    parts.join(" · ")
}

fn person_row_menu(sel: &mut Sel, id: &str, starred: bool) -> wire::RoomMenu {
    let star_act = if starred {
        Act::new(
            "flag.clear/starred",
            json!({ "flag": "starred", "ids": [id] }),
        )
    } else {
        Act::new(
            "flag.set/starred",
            json!({ "flag": "starred", "ids": [id] }),
        )
    };
    let mut trash = blocks::menu_item(
        sel,
        &format!("row/{id}/menu/trash"),
        &shared::trash_move(EN),
        Handler::Act(Act::new("entity.trash", json!({ "ids": [id] }))),
    );
    trash.destructive = true;
    let items = vec![
        blocks::menu_item(
            sel,
            &format!("row/{id}/menu/open"),
            &shared::kit_open(EN),
            Handler::Open(format!("person/{id}")),
        ),
        blocks::menu_item(
            sel,
            &format!("row/{id}/menu/edit"),
            &words::menu_edit(EN),
            Handler::Open(format!("person/{id}/edit")),
        ),
        blocks::menu_item(
            sel,
            &format!("row/{id}/menu/star"),
            &if starred {
                words::menu_unstar(EN)
            } else {
                words::menu_star(EN)
            },
            Handler::Act(star_act),
        ),
        blocks::menu_item(
            sel,
            &format!("row/{id}/menu/share"),
            &words::menu_share(EN),
            Handler::Tag(format!("share:{id}")),
        ),
        blocks::menu_item(
            sel,
            &format!("row/{id}/menu/merge"),
            &words::menu_merge(EN),
            Handler::Open(format!("person/{id}/merge")),
        ),
        blocks::menu_item(
            sel,
            &format!("row/{id}/menu/select"),
            &words::menu_select(EN),
            Handler::SelectWith(id.to_owned()),
        ),
        trash,
    ];
    blocks::menu(
        &format!("row/{id}/menu"),
        vec![blocks::menu_section("", items)],
        sel,
    )
}

/// A person in the roster window with what the roster and Touch say about them.
struct Folded {
    person: reads::RosterPerson,
    /// Days since the last touch (or since the person was added), in local days.
    since: i64,
    touched: bool,
    /// Days past the cadence, when strictly over it (main's `is_overdue`).
    overdue_by: Option<i64>,
    /// The nearest date with a reminder on within `UPCOMING_DAYS`: label and days until it.
    upcoming: Option<(String, i64)>,
}

/// The circle: the roster window folded once for the roster and for Touch.
struct Circle {
    people: Vec<Folded>,
    upcoming: Vec<(centraid_domain::apps::calendar::PersonDateOnDay, i64)>,
}

/// Days from `from` to `to`, two civil days, or none when either is not one.
fn days_between(from: &str, to: &str) -> Option<i64> {
    Some(crate::kit::civil::epoch_day_of(to)? - crate::kit::civil::epoch_day_of(from)?)
}

/// Days until the next `MM-DD` on or after `today`; 29 February counts as the 28th in a year that
/// has none.
fn days_until_month_day(md: &str, today: &str) -> Option<i64> {
    let year: i64 = today.get(..4)?.parse().ok()?;
    for y in [year, year + 1] {
        let day = format!("{y:04}-{md}");
        let day = if crate::kit::civil::epoch_day_of(&day).is_some() {
            day
        } else if md == "02-29" {
            format!("{y:04}-02-28")
        } else {
            return None;
        };
        let n = days_between(today, &day)?;
        if n >= 0 {
            return Some(n);
        }
    }
    None
}

/// Home's People figure, so the tile, this footer and Touch never disagree.
fn counted_people(b: &mut Build<'_>, circle: &Circle) -> usize {
    first::counts(b).map_or(circle.people.len(), |counts| {
        counts.get("person").copied().unwrap_or_default()
    })
}

fn contact_args(b: &Build<'_>) -> Args {
    let now = b.door.now_ms();
    let today = b.door.today();
    let now_text = b
        .door
        .wall_time(&centraid_vault::clock::format_iso_ms(now))
        .unwrap_or_default();
    Args::new()
        .int("now", now)
        .text(
            "now_text",
            now_text.get(..16).unwrap_or(&now_text).replace(' ', "T"),
        )
        .day("today", &today)
}

/// Fold each person's newer contact into the roster: a past event they were a guest at, a payment
/// with them or a photograph they are in beats an older logged touch (R6, #1219), and the row
/// names which. A failed read leaves the logged touches as they were.
fn with_derived_contacts(b: &mut Build<'_>, people: &mut [reads::RosterPerson]) {
    let args = contact_args(b);
    let rows = match people {
        [] => return,
        [person] => b
            .run(&reads::DERIVED_CONTACT, &args.text("person", &person.id))
            .map(|answer| answer.rows),
        _ => read_person_pages_up_to(b, &reads::DERIVED_CONTACTS, args, MAX_ROSTER_PEOPLE),
    };
    let Ok(rows) = rows else { return };
    let derived: BTreeMap<_, _> = rows.iter().map(|row| (row.id.as_str(), row)).collect();
    for person in people {
        let Some(found) = derived.get(person.id.as_str()) else {
            continue;
        };
        for (via, at) in [
            ("event", &found.event),
            ("payment", &found.payment),
            ("photo", &found.photo),
            ("note", &found.note),
        ] {
            if let Some(at) = at
                && person.last_touch.as_ref().is_none_or(|held| at > held)
            {
                person.last_touch = Some(at.clone());
                person.contact_via = Some(via);
            }
        }
    }
}

pub(super) fn reconnect_count(b: &mut Build<'_>) -> Option<usize> {
    let today = b.door.today();
    let base = contact_args(b);
    let mut cadence = 0;
    let mut count = 0_usize;
    loop {
        let cutoff = b.door.day_start(&b.door.shift_day(&today, -cadence));
        let millis = centraid_vault::time::recurrence::parse_instant_ms(&cutoff)?;
        // A date or a floating minute exactly at the cutoff must compare equal.
        let text = cutoff
            .strip_suffix("T00:00:00.000Z")
            .or_else(|| cutoff.strip_suffix(":00.000Z"))
            .unwrap_or(&cutoff);
        let args = base
            .clone()
            .int("cadence", cadence)
            .int("cutoff", millis)
            .text("cutoff_text", text);
        let answer = b.run(&reads::RECONNECT_COUNT, &args).ok()?;
        let row = answer.rows.first()?;
        count = count.checked_add(usize::try_from(row.due).ok()?)?;
        let Some(next) = row.next_cadence else {
            return Some(count);
        };
        cadence = next;
    }
}

impl Circle {
    fn fold(b: &mut Build<'_>, window: Vec<reads::RosterPerson>, today: &str) -> Self {
        let upcoming = upcoming_dates(b, today);
        let mut nearest: BTreeMap<String, (String, i64)> = BTreeMap::new();
        for (date, days) in &upcoming {
            let label = date
                .label
                .clone()
                .unwrap_or_else(|| date_kind_label(&date.kind));
            nearest
                .entry(date.person_id.clone())
                .and_modify(|held| {
                    if *days < held.1 {
                        *held = (label.clone(), *days);
                    }
                })
                .or_insert((label, *days));
        }
        let people = window
            .into_iter()
            .map(|person| {
                let touched = person.last_touch.is_some();
                let at = person.last_touch.as_deref().unwrap_or(&person.created_at);
                let local = b.door.wall_time(at).unwrap_or_else(|| at.to_owned());
                let since = days_between(local.get(..10).unwrap_or(&local), today)
                    .unwrap_or(0)
                    .max(0);
                let overdue_by = person
                    .cadence_days
                    .filter(|cadence| *cadence > 0 && since > *cadence)
                    .map(|cadence| since - cadence);
                let upcoming = nearest.get(&person.id).cloned();
                Folded {
                    person,
                    since,
                    touched,
                    overdue_by,
                    upcoming,
                }
            })
            .collect();
        Self { people, upcoming }
    }

    fn overdue(&self) -> Vec<&Folded> {
        let mut due: Vec<&Folded> = self
            .people
            .iter()
            .filter(|p| p.overdue_by.is_some())
            .collect();
        due.sort_by(|a, b| {
            b.overdue_by
                .cmp(&a.overdue_by)
                .then(a.person.id.cmp(&b.person.id))
        });
        due
    }

    fn starred(&self) -> usize {
        self.people
            .iter()
            .filter(|p| p.person.starred_at.is_some())
            .count()
    }

    /// "3 to reconnect · Dana is 26 days over", with Touch at its trailing edge.
    fn reconnect_line(&self, sel: &mut Sel) -> Option<wire::RoomBlock> {
        let due = self.overdue();
        let worst = due.first()?;
        let count = words::to_reconnect(EN, due.len() as u64);
        let over = words::days_over(EN, worst.overdue_by.unwrap_or(0).unsigned_abs());
        let line = format!("{count} · {} {over}", fill_is(&worst.person.title));
        Some(
            blocks::row(
                sel,
                "reconnect",
                &line,
                Handler::Tag("tab:tab/touch".to_owned()),
            )
            .trailing(&words::tab_touch(EN), wire::RoomTone::Accent)
            .mark(blocks::glyph_mark("Activity", "people"))
            .boxed("people")
            .into_block(),
        )
    }

    /// "12 people · 3 to reconnect · 2 starred".
    fn footer(&self, people: usize) -> String {
        [
            words::people_count(EN, people as u64),
            words::to_reconnect(EN, self.overdue().len() as u64),
            words::starred_count(EN, self.starred() as u64),
        ]
        .join(" · ")
    }
}

/// "Dana is": the person named in the reconnect line.
fn fill_is(name: &str) -> String {
    format!("{name} is")
}

/// The dates with a reminder on in the next `UPCOMING_DAYS`, nearest first; a window across the
/// new year is read as two ranges.
fn upcoming_dates(
    b: &mut Build<'_>,
    today: &str,
) -> Vec<(centraid_domain::apps::calendar::PersonDateOnDay, i64)> {
    let Some(from) = today.get(5..10) else {
        return Vec::new();
    };
    let Some(end) = crate::kit::civil::plus_days(today, UPCOMING_DAYS) else {
        return Vec::new();
    };
    let to = end.get(5..10).unwrap_or("12-31").to_owned();
    let ranges = if to.as_str() >= from {
        vec![(from.to_owned(), to)]
    } else {
        vec![
            (from.to_owned(), "12-31".to_owned()),
            ("01-01".to_owned(), to),
        ]
    };
    let mut out = Vec::new();
    for (from_md, to_md) in ranges {
        let args = Args::new().text("from_md", &from_md).text("to_md", &to_md);
        if let Ok(answer) = b.run(&reads::UPCOMING_DATES, &args) {
            for date in answer.rows {
                let md = date
                    .date
                    .get(date.date.len().saturating_sub(5)..)
                    .unwrap_or("");
                if let Some(days) = days_until_month_day(md, today)
                    && days <= UPCOMING_DAYS
                {
                    out.push((date, days));
                }
            }
        }
    }
    out.sort_by(|a, b| a.1.cmp(&b.1).then(a.0.person_id.cmp(&b.0.person_id)));
    out
}

/// "Birthday in 5 days", "Birthday today".
fn upcoming_words(label: &str, days: i64) -> String {
    let template = match days {
        0 => words::date_today(EN),
        1 => words::date_tomorrow(EN),
        n => words::date_in_days(EN, n.unsigned_abs()),
    };
    fill(&template, &[("label", label)])
}

/// "Today", "Tomorrow", "In 5 days".
fn when_words(days: i64) -> String {
    match days {
        0 => words::when_today(EN),
        1 => words::when_tomorrow(EN),
        n => words::when_in_days(EN, n.unsigned_abs()),
    }
}

/// "last touch 12 days ago", or "No touch logged yet".
fn last_touch_words(person: &Folded) -> String {
    match person.person.contact_via {
        Some(via) => last_contact_line(via, person.since),
        None => last_touch_line(person.touched, person.since),
    }
}

/// "last contact 3 days ago · an event": a contact the member did not log, and what it was.
fn last_contact_line(via: &str, since: i64) -> String {
    let when = match since {
        0 => words::last_contact_today(EN),
        1 => words::last_contact_yesterday(EN),
        n => words::last_contact_days(EN, n.unsigned_abs()),
    };
    let what = match via {
        "event" => words::contact_via_event(EN),
        "payment" => words::contact_via_payment(EN),
        "note" => words::contact_via_note(EN),
        _ => words::contact_via_photo(EN),
    };
    format!("{when} · {what}")
}

fn last_touch_line(touched: bool, since: i64) -> String {
    if !touched {
        return words::last_touch_never(EN);
    }
    match since {
        0 => words::last_touch_today(EN),
        1 => words::last_touch_yesterday(EN),
        n => words::last_touch_days(EN, n.unsigned_abs()),
    }
}

/// The roster's letter for a name: its first letter folded to A–Z, or `#`.
fn letter_of(name: &str) -> String {
    let first = name.chars().find(|c| !c.is_whitespace()).unwrap_or('#');
    let folded: String = first.to_uppercase().collect();
    let base = match folded.as_str() {
        "À" | "Á" | "Â" | "Ã" | "Ä" | "Å" => "A",
        "Ç" => "C",
        "È" | "É" | "Ê" | "Ë" => "E",
        "Ì" | "Í" | "Î" | "Ï" => "I",
        "Ñ" => "N",
        "Ò" | "Ó" | "Ô" | "Õ" | "Ö" | "Ø" => "O",
        "Ù" | "Ú" | "Û" | "Ü" => "U",
        "Ý" => "Y",
        other => other,
    };
    if base.len() == 1 && base.chars().all(|c| c.is_ascii_uppercase()) {
        base.to_owned()
    } else {
        "#".to_owned()
    }
}

/// A roster row: the avatar, the name, "Friend · last touch 12 days ago · Birthday in 5 days",
/// and Overdue when the person is past their cadence. My card says so instead.
fn roster_row(
    b: &mut Build<'_>,
    folded: &Folded,
    my_card: bool,
    selecting: bool,
) -> wire::RoomBlock {
    let person = &folded.person;
    let tap = if selecting {
        Handler::Pick(person.id.clone())
    } else {
        Handler::Open(format!("person/{}", person.id))
    };
    let mut accent_run = String::new();
    let meta = if my_card {
        words::my_card(EN)
    } else {
        let mut parts = Vec::new();
        if let Some(role) = person.role.as_deref().filter(|s| !s.is_empty()) {
            parts.push(role.to_owned());
        }
        let touch = last_touch_words(folded);
        parts.push(if parts.is_empty() {
            capitalised(&touch)
        } else {
            touch
        });
        if let Some((label, days)) = &folded.upcoming {
            accent_run = upcoming_words(label, *days);
        }
        parts.join(" · ")
    };
    let mut row = blocks::row(
        &mut b.sel,
        &format!("row/{}", person.id),
        &person.title,
        tap,
    )
    .selected(selecting && b.ui.is_picked(&person.id))
    .mark(avatar(&person.title, &person.id))
    .meta(&meta)
    .meta_accent(&accent_run);
    if my_card {
        row = row.boxed("neutral");
    }
    if person.starred_at.is_some() {
        let mut said = [person.title.as_str(), &meta, &accent_run]
            .into_iter()
            .filter(|part| !part.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>();
        if folded.overdue_by.is_some() && !my_card {
            said.push(words::overdue_chip(EN));
        }
        said.push(words::starred_chip(EN));
        row = row.starred().a11y(&said.join(", "));
    }
    if folded.overdue_by.is_some() && !my_card {
        row = row.chip(blocks::chip(
            &words::overdue_chip(EN),
            wire::RoomTone::Alert,
        ));
    }
    if !selecting {
        let menu = person_row_menu(&mut b.sel, &person.id, person.starred_at.is_some());
        row = row.menu(menu).swipe(
            &mut b.sel,
            &format!("row/{}/trash", person.id),
            &shared::trash_move(EN),
            Handler::Act(Act::new("entity.trash", json!({ "ids": [person.id] }))),
        );
    }
    row.into_block()
}

/// A person's "with" source as its page heads it: Events, Notes, Photos.
fn with_heading(source: &str) -> String {
    match source {
        "events" => words::section_events(EN),
        "notes" => words::section_notes(EN),
        "photos" => words::section_photos(EN),
        "payments" => words::section_payments(EN),
        "workouts" => words::section_workouts(EN),
        "catch_ups" => words::section_catch_ups(EN),
        "docs" => words::section_docs(EN),
        _ => words::title(EN),
    }
}

fn lowered(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_lowercase().chain(chars).collect())
        .unwrap_or_default()
}

pub(super) fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// Touch: who to reconnect with, what is coming up and what was logged lately.
#[derive(Default)]
struct TouchPage {
    pending_import: Option<PendingPeopleImport>,
}

impl RoomScreen for TouchPage {
    fn key(&self) -> String {
        TOUCH.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if let Some(pending) = &self.pending_import {
            return import_page(b, TOUCH, pending);
        }
        let mut frame = room(wire::RoomKind::AppPlace, TOUCH)
            .title(&words::title(EN))
            .key(
                &mut b.sel,
                "key/add",
                wire::RoomKeyRole::Add,
                "Plus",
                &words::add_person(EN),
                Handler::Open(NEW_PERSON.to_owned()),
            );
        frame = frame.band(people_band(b, TOUCH));
        let read = read_person_pages_up_to(b, &reads::ROSTER, Args::new(), MAX_ROSTER_PEOPLE)
            .and_then(|roster| {
                let recent = b.run(&reads::RECENT_TOUCHES, &Args::new())?;
                Ok((roster, recent.rows))
            });
        let (mut window, recent) = match read {
            Ok(read) => read,
            Err(refused) => {
                return frame
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let starred_only = b.ui.is_filtered(FILTER_STARRED);
        let mut item = blocks::menu_item(
            &mut b.sel,
            FILTER_STARRED,
            &words::filter_starred(EN),
            Handler::Filter(FILTER_STARRED.to_owned()),
        );
        item.checked = starred_only;
        let shows = blocks::menu_section(&words::filter_section_show(EN), vec![item]);
        let funnel = blocks::menu("filter", vec![shows], &mut b.sel);
        let (funnel, filters) = super::frame::split_filters(funnel, usize::MAX);
        frame = frame.filter(&mut b.sel, funnel, filters, b.ui);
        if window.is_empty() || !first::holds(b, "person") {
            let card = people_card(b, home_words::first_open_touch(EN));
            return frame.ready(vec![card]).build();
        }
        window.retain(|person| !starred_only || person.starred_at.is_some());
        with_derived_contacts(b, &mut window);
        let today = b.door.today();
        let circle = Circle::fold(b, window, &today);
        let due = circle.overdue();
        let figures = [
            (
                "tile/people",
                words::tile_people(EN),
                counted_people(b, &circle),
                wire::RoomGlyph::default(),
                true,
            ),
            (
                "tile/reconnect",
                words::tile_reconnect(EN),
                due.len(),
                wire::RoomGlyph::default(),
                false,
            ),
            (
                "tile/upcoming",
                words::tile_upcoming(EN),
                circle.upcoming.len(),
                wire::RoomGlyph::default(),
                false,
            ),
            (
                "tile/starred",
                words::tile_starred(EN),
                circle.starred(),
                wire::RoomGlyph::default(),
                false,
            ),
        ];
        let tiles = figures
            .into_iter()
            .map(|(id, label, count, mark, opens_roster)| {
                let handler = if opens_roster {
                    Handler::Tag("tab:tab/people".to_owned())
                } else {
                    Handler::Tag("noop".to_owned())
                };
                blocks::tile(&mut b.sel, id, &count.to_string(), &label, mark, handler)
            })
            .collect();
        let mut out = vec![blocks::compact_tiles(tiles)];

        let reconnect_rows: Vec<wire::RoomBlock> = due
            .iter()
            .map(|folded| {
                let person = &folded.person;
                let over = words::days_over(EN, folded.overdue_by.unwrap_or(0).unsigned_abs());
                let meta = match person.role.as_deref().filter(|r| !r.is_empty()) {
                    Some(role) => format!("{role} · {over}"),
                    None => over,
                };
                blocks::row(
                    &mut b.sel,
                    &format!("reconnect/{}", person.id),
                    &person.title,
                    Handler::Open(format!("person/{}", person.id)),
                )
                .meta(&meta)
                .mark(avatar(&person.title, &person.id))
                .into_block()
            })
            .collect();
        out.push(touch_section(
            b,
            "section/reconnect",
            &words::section_reconnect(EN),
            due.len(),
            reconnect_rows,
            &words::touch_none_overdue(EN),
        ));

        let upcoming_rows: Vec<wire::RoomBlock> = circle
            .upcoming
            .iter()
            .map(|(date, days)| {
                let label = date
                    .label
                    .clone()
                    .unwrap_or_else(|| date_kind_label(&date.kind));
                let meta = format!("{label} · {}", person_date(&date.date));
                blocks::row(
                    &mut b.sel,
                    &format!("upcoming/{}", date.id),
                    &date.person_name,
                    Handler::Open(format!("person/{}", date.person_id)),
                )
                .meta(&meta)
                .trailing(&when_words(*days), wire::RoomTone::Neutral)
                .mark(avatar(&date.person_name, &date.person_id))
                .into_block()
            })
            .collect();
        out.push(touch_section(
            b,
            "section/upcoming",
            &words::section_upcoming(EN),
            circle.upcoming.len(),
            upcoming_rows,
            &words::touch_no_dates(EN),
        ));

        let recent_rows: Vec<wire::RoomBlock> = recent
            .iter()
            .take(30)
            .map(|touch| {
                let kind = touch
                    .kind_title
                    .clone()
                    .unwrap_or_else(|| words::touch_kind(EN));
                let meta = match touch.notes.as_deref().filter(|n| !n.is_empty()) {
                    Some(notes) => format!("{kind} · {notes}"),
                    None => kind,
                };
                let local = b
                    .door
                    .wall_time(&touch.starts)
                    .unwrap_or_else(|| touch.starts.clone());
                let when =
                    crate::kit::civil::relative_day(EN, local.get(..10).unwrap_or(&local), &today);
                blocks::row(
                    &mut b.sel,
                    &format!("recent/{}/{}", touch.id, touch.person_id),
                    &touch.person_name,
                    Handler::Open(format!("person/{}", touch.person_id)),
                )
                .meta(&meta)
                .trailing(&when, wire::RoomTone::Neutral)
                .mark(avatar(&touch.person_name, &touch.person_id))
                .into_block()
            })
            .collect();
        out.push(touch_section(
            b,
            "section/recent",
            &words::section_recent(EN),
            0,
            recent_rows,
            &words::touch_nothing_logged(EN),
        ));
        frame.ready(out).build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = handle_people_import(e, tag, input, &mut self.pending_import) {
            return outcome;
        }
        if let Some(outcome) = super::export::handle(e, tag, input) {
            return outcome;
        }
        handle_more_or_nav(e, tag).unwrap_or_default()
    }
}

fn touch_section(
    b: &mut Build<'_>,
    id: &str,
    heading: &str,
    count: usize,
    rows: Vec<wire::RoomBlock>,
    empty: &str,
) -> wire::RoomBlock {
    let mut section =
        blocks::section(&mut b.sel, id, heading).style(wire::RoomSectionStyle::Eyebrow);
    if count > 0 {
        section = section.count_label(&count.to_string());
    }
    let blocks = if rows.is_empty() {
        vec![blocks::prose(empty)]
    } else {
        rows
    };
    section.blocks(blocks).into_block()
}

#[derive(Default)]
struct PeopleList {
    pending_import: Option<PendingPeopleImport>,
}

struct PendingPeopleImport {
    command: &'static str,
    input: serde_json::Value,
    counts: Vec<(String, String)>,
    merges: Vec<String>,
    notes: Vec<String>,
    merged: u64,
    total: u64,
}

/// The import review as its own page: what the file holds against the circle, then the ways on.
fn import_page(b: &mut Build<'_>, key: &str, pending: &PendingPeopleImport) -> wire::Room {
    let mut rows: Vec<wire::RoomBlock> = pending
        .counts
        .iter()
        .enumerate()
        .map(|(at, (label, count))| {
            blocks::still_row(&mut b.sel, &format!("import/count/{at}"), label)
                .trailing(count, wire::RoomTone::Neutral)
                .into_block()
        })
        .collect();
    for (at, name) in pending.merges.iter().enumerate() {
        rows.push(
            blocks::still_row(
                &mut b.sel,
                &format!("import/merge/{at}"),
                &fill(&words::import_merges(EN), &[("name", name)]),
            )
            .into_block(),
        );
    }
    let mut content = vec![
        blocks::prose(&words::import_intro(EN)),
        blocks::section(&mut b.sel, "section/import", &words::import_ready(EN))
            .blocks(rows)
            .into_block(),
    ];
    if !pending.notes.is_empty() {
        content.push(blocks::prose(&pending.notes.join("\n")));
    }
    let mut confirm = blocks::action(
        &mut b.sel,
        "import/confirm",
        &words::import_review_confirm(EN, pending.total),
        "",
        Handler::Tag("import:confirm".to_owned()),
    );
    confirm.primary = true;
    let mut actions = vec![confirm];
    if pending.merged > 0 {
        let mut new_only = blocks::action(
            &mut b.sel,
            "import/new-only",
            &words::import_new_only(EN),
            "",
            Handler::Tag("import:new-only".to_owned()),
        );
        new_only.link = true;
        actions.push(new_only);
    }
    let mut again = blocks::action(
        &mut b.sel,
        "import/again",
        &words::import_choose_again(EN),
        "",
        Handler::Tag("import:again".to_owned()),
    );
    again.link = true;
    actions.push(again);
    content.push(blocks::action_stack(actions));
    room(wire::RoomKind::PushedPage, &format!("{key}/import"))
        .title(&words::import_review_title(EN))
        .back_to(
            &mut b.sel,
            &words::title(EN),
            Handler::Tag("import:cancel".to_owned()),
        )
        .ready(content)
        .build()
}

fn handle_people_import(
    e: &mut Event<'_>,
    tag: &str,
    input: &Input,
    pending_import: &mut Option<PendingPeopleImport>,
) -> Option<Outcome> {
    if tag == "import:people:result" {
        let Input::Effect(result) = input else {
            return Some(Outcome::default());
        };
        match result.outcome.as_ref() {
            Some(wire::shell_effect_result::Outcome::Failed(failed)) if failed.cancelled => {
                Some(Outcome::default())
            }
            Some(wire::shell_effect_result::Outcome::Picked(picked)) => {
                let Some(file) = picked.items.first() else {
                    return Some(Outcome::default());
                };
                let Some(staged) = file.stage_handle.as_ref() else {
                    return Some(Outcome::refuse(&words::import_failed(EN)));
                };
                let bytes = match e.door.held_bytes(&staged.content_hash, 1_048_576) {
                    Ok(bytes) => bytes,
                    Err(_) => return Some(Outcome::refuse(&words::import_failed(EN))),
                };
                let text = match String::from_utf8(bytes) {
                    Ok(text) if !text.trim().is_empty() => text,
                    _ => return Some(Outcome::refuse(&words::import_failed(EN))),
                };
                let name = import_file_name(&file.name);
                let is_csv = file.media_type.eq_ignore_ascii_case("text/csv")
                    || name.to_ascii_lowercase().ends_with(".csv");
                let (command, arrived_via, payload_key) = if is_csv {
                    ("person.import_csv", "csv", "csv")
                } else {
                    ("person.import_vcf", "vcard", "cards")
                };
                let mut command_input = json!({
                    "arrived_label": name,
                    "arrived_via": arrived_via,
                    "dry_run": true,
                    "merge": true,
                });
                command_input[payload_key] = json!(text);
                Some(match e.door.command_result(command, &command_input) {
                    Ok(preview_result) => {
                        let count = |key: &str| {
                            preview_result
                                .get(key)
                                .and_then(serde_json::Value::as_u64)
                                .unwrap_or(0)
                                .to_string()
                        };
                        let n = |key: &str| {
                            preview_result
                                .get(key)
                                .and_then(serde_json::Value::as_u64)
                                .unwrap_or(0)
                        };
                        let mut counts = vec![
                            (words::import_new_people(EN), count("added")),
                            (words::import_merge_into(EN), count("merged")),
                            (words::import_already_here(EN), count("unchanged")),
                        ];
                        if n("declined") > 0 {
                            counts.push((words::import_skipped(EN), count("declined")));
                        }
                        let merges: Vec<String> = preview_result
                            .get("proposals")
                            .and_then(serde_json::Value::as_array)
                            .into_iter()
                            .flatten()
                            .filter_map(serde_json::Value::as_str)
                            .map(str::to_owned)
                            .collect();
                        let mut notes: Vec<String> = Vec::new();
                        if n("truncated") > 0 {
                            notes.push(words::import_truncated(EN, n("truncated")));
                        }
                        *pending_import = Some(PendingPeopleImport {
                            command,
                            input: command_input,
                            counts,
                            merges,
                            notes,
                            merged: n("merged"),
                            total: n("added") + n("merged"),
                        });
                        Outcome::default()
                    }
                    Err(_) => Outcome::refuse(&words::import_failed(EN)),
                })
            }
            _ => Some(Outcome::refuse(&words::import_failed(EN))),
        }
    } else if tag == "import:cancel" {
        *pending_import = None;
        Some(Outcome::default())
    } else if tag == "import:again" {
        *pending_import = None;
        handle_more_or_nav(e, "more:import")
    } else if tag == "import:confirm" || tag == "import:new-only" {
        let Some(mut pending) = pending_import.take() else {
            return Some(Outcome::refuse(&words::import_failed(EN)));
        };
        pending.input["dry_run"] = json!(false);
        pending.input["merge"] = json!(tag == "import:confirm");
        Some(
            match e
                .door
                .act(&Act::new(pending.command, pending.input.clone()))
            {
                Ok(done) => Outcome::done(&done.sentence, done.undo),
                Err(_) => {
                    *pending_import = Some(pending);
                    Outcome::refuse(&words::import_failed(EN))
                }
            },
        )
    } else {
        None
    }
}

impl RoomScreen for PeopleList {
    fn key(&self) -> String {
        PEOPLE.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if let Some(pending) = &self.pending_import {
            return import_page(b, PEOPLE, pending);
        }
        let starred_only = b.ui.is_filtered(FILTER_STARRED);
        let sort_recent = b.ui.lens() == Some(SORT_RECENT);

        let overdue_only = b.ui.is_filtered(FILTER_OVERDUE);
        let answer = read_person_pages_up_to(b, &reads::ROSTER, Args::new(), MAX_ROSTER_PEOPLE);
        let self_id = b
            .run(&reads::SELF_ID, &Args::new())
            .ok()
            .and_then(|a| a.rows.into_iter().next())
            .map(|row| row.0);

        let mut frame = room(wire::RoomKind::AppPlace, PEOPLE).title(&words::title(EN));

        let mut starred_item = blocks::menu_item(
            &mut b.sel,
            FILTER_STARRED,
            &words::filter_starred(EN),
            Handler::Filter(FILTER_STARRED.to_owned()),
        );
        starred_item.checked = starred_only;
        let mut overdue_item = blocks::menu_item(
            &mut b.sel,
            FILTER_OVERDUE,
            &words::filter_overdue(EN),
            Handler::Filter(FILTER_OVERDUE.to_owned()),
        );
        overdue_item.checked = overdue_only;

        let mut sort_name_item = blocks::menu_item(
            &mut b.sel,
            SORT_NAME,
            &words::sort_name(EN),
            Handler::Lens(SORT_NAME.to_owned()),
        );
        sort_name_item.checked = !sort_recent;

        let mut sort_recent_item = blocks::menu_item(
            &mut b.sel,
            SORT_RECENT,
            &words::sort_recent(EN),
            Handler::Lens(SORT_RECENT.to_owned()),
        );
        sort_recent_item.checked = sort_recent;

        let funnel = blocks::menu(
            "filter",
            vec![
                blocks::menu_section(
                    &words::filter_section_show(EN),
                    vec![starred_item, overdue_item],
                ),
                blocks::menu_section(
                    &words::filter_section_sort(EN),
                    vec![sort_name_item, sort_recent_item],
                ),
            ],
            &mut b.sel,
        );
        let (funnel, filters) = super::frame::split_filters(funnel, 1);
        frame = frame
            .filter_select(&mut b.sel, funnel, filters, b.ui)
            .key(
                &mut b.sel,
                "key/add",
                wire::RoomKeyRole::Add,
                "Plus",
                &words::add_person(EN),
                Handler::Open(NEW_PERSON.to_owned()),
            )
            .search(&mut b.sel, b.ui, &words::search_placeholder(EN));

        if !b.ui.selecting() {
            frame = frame.band(people_band(b, PEOPLE));
        }

        let mut window = match answer {
            Ok(rows) => rows,
            Err(refused) => {
                return frame
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };

        let term = b.ui.search_term().trim().to_owned();
        if !term.is_empty()
            && let Err(sentence) = search_view::load(b.ui, b.door, &["person", "list"], &term)
        {
            return frame
                .failed(&mut b.sel, &sentence, &shared::kit_retry(EN))
                .build();
        }
        let today = b.door.today();
        with_derived_contacts(b, &mut window);
        let circle = Circle::fold(b, window, &today);
        let mut visible: Vec<&Folded> = if term.is_empty() {
            circle
                .people
                .iter()
                .filter(|p| !starred_only || p.person.starred_at.is_some())
                .filter(|p| !overdue_only || p.overdue_by.is_some())
                .collect()
        } else {
            Vec::new()
        };
        if sort_recent {
            visible.sort_by(|a, b| b.person.created_at.cmp(&a.person.created_at));
        }

        let ids: Vec<String> = if term.is_empty() {
            visible.iter().map(|p| p.person.id.clone()).collect()
        } else {
            b.ui.search_hits().iter().map(|p| p.id.clone()).collect()
        };
        b.ui.list(ids);

        if b.ui.selecting() {
            let picked: Vec<String> = b.ui.picked().map(str::to_owned).collect();
            let count = u64::try_from(picked.len()).unwrap_or(u64::MAX);
            let mut bulk_actions = Vec::new();
            if !picked.is_empty() {
                bulk_actions.push(blocks::menu_item(
                    &mut b.sel,
                    "selection/organize",
                    &shared::organize(EN),
                    Handler::Open(super::organize::route(&picked)),
                ));
                bulk_actions.push(blocks::menu_item(
                    &mut b.sel,
                    "selection/star",
                    &words::menu_star(EN),
                    Handler::Tag("bulk:star".to_owned()),
                ));
                let mut bulk_trash = blocks::menu_item(
                    &mut b.sel,
                    "selection/trash",
                    &shared::trash_move(EN),
                    Handler::Tag("bulk:trash".to_owned()),
                );
                bulk_trash.destructive = true;
                bulk_actions.push(bulk_trash);
            }
            frame = frame.selection(
                &mut b.sel,
                b.ui,
                &words::selected_count(EN, count),
                bulk_actions,
            );
        }

        let blocks_out = if !term.is_empty() {
            let results = search_view::rows(&mut b.sel, b.ui, b.ui.selecting());
            if results.is_empty()
                && b.ui.search_hits().is_empty()
                && !b.ui.search_pending
                && !b.ui.search_indexing
            {
                vec![blocks::empty(
                    glyph("Users", ""),
                    &words::empty_search_title(EN),
                    &fill(&words::empty_search_body(EN), &[("term", &term)]),
                    None,
                )]
            } else {
                results
            }
        } else if circle.people.is_empty() {
            vec![people_first_card(b)]
        } else if visible.is_empty() {
            vec![blocks::empty(
                glyph("Users", ""),
                &words::empty_search_title(EN),
                "",
                None,
            )]
        } else {
            let selecting = b.ui.selecting();
            let filtered = starred_only || overdue_only || sort_recent;
            let mut out = Vec::new();
            if !filtered {
                if let Some(me) = visible
                    .iter()
                    .find(|p| self_id.as_deref() == Some(p.person.id.as_str()))
                {
                    out.push(roster_row(b, me, true, selecting));
                }
                if let Some(line) = circle.reconnect_line(&mut b.sel) {
                    out.push(line);
                }
            }
            let rest: Vec<&&Folded> = visible
                .iter()
                .filter(|p| filtered || self_id.as_deref() != Some(p.person.id.as_str()))
                .collect();
            if sort_recent {
                let rows: Vec<wire::RoomBlock> = rest
                    .iter()
                    .map(|p| roster_row(b, p, false, selecting))
                    .collect();
                out.push(
                    blocks::section(&mut b.sel, "section/people", &words::title(EN))
                        .blocks(rows)
                        .into_block(),
                );
            } else {
                let mut letters: Vec<(String, Vec<wire::RoomBlock>)> = Vec::new();
                for person in rest {
                    let letter = letter_of(&person.person.title);
                    let row = roster_row(b, person, false, selecting);
                    match letters.last_mut() {
                        Some((last, rows)) if *last == letter => rows.push(row),
                        _ => letters.push((letter, vec![row])),
                    }
                }
                letters.sort_by(|a, b| (a.0 == "#").cmp(&(b.0 == "#")).then(a.0.cmp(&b.0)));
                for (letter, rows) in letters {
                    out.push(
                        blocks::section(&mut b.sel, &format!("section/letter/{letter}"), &letter)
                            .tone(wire::RoomTone::Accent)
                            .rail()
                            .blocks(rows)
                            .into_block(),
                    );
                }
            }
            let counted = counted_people(b, &circle);
            if counted > 0 {
                out.push(blocks::footer(&circle.footer(counted)));
            }
            out
        };

        let mut blocks_out = blocks_out;
        if !visible.is_empty() && term.is_empty() && !first::holds(b, "person") {
            blocks_out = vec![people_first_card(b)];
        }
        frame.ready(blocks_out).build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = handle_people_import(e, tag, input, &mut self.pending_import) {
            return outcome;
        }
        if let Some(outcome) = super::export::handle(e, tag, input) {
            return outcome;
        }
        if let Some(outcome) = handle_more_or_nav(e, tag) {
            return outcome;
        }
        if let Some(id) = tag.strip_prefix("share:") {
            let reader = match e.door.reader() {
                Ok(reader) => reader,
                Err(_) => return Outcome::refuse(&shared::read_failed(EN)),
            };
            let detail = match reader.run(&reads::BY_ID, &Args::new().text("id", id)) {
                Ok(answer) => answer.rows.into_iter().next(),
                Err(_) => return Outcome::refuse(&shared::read_failed(EN)),
            };
            let Some(person) = detail else {
                return Outcome::refuse(&words::not_found(EN));
            };
            return super::export::share(&person.title, "person", None, &words::shared(EN));
        }
        if tag == "bulk:star" || tag == "bulk:trash" {
            let ids: Vec<String> = e.ui.picked().map(str::to_owned).collect();
            if ids.is_empty() {
                return Outcome::default();
            }
            let act = if tag == "bulk:star" {
                Act::new("flag.set/starred", json!({ "flag": "starred", "ids": ids }))
            } else {
                Act::new("entity.trash", json!({ "ids": ids }))
            };
            return match e.door.act(&act) {
                Ok(done) => {
                    e.ui.select_mode(false);
                    Outcome::done(&done.sentence, done.undo)
                }
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        Outcome::default()
    }
}

#[cfg(test)]
mod person_date_tests {
    use super::valid_person_date;

    #[test]
    fn full_and_yearless_dates_are_validated_without_guessing_a_year() {
        assert!(valid_person_date("2024-02-29"));
        assert!(!valid_person_date("2025-02-29"));
        assert!(valid_person_date("--02-29"));
        assert!(!valid_person_date("--02-30"));
    }
}

/// Message, Call and Mail, each from the person's first point of that kind.
fn reach_actions(
    sel: &mut super::selector::Sel,
    points: &[&reads::ContactPoint],
) -> Vec<wire::RoomAction> {
    let first = |kind: &str| points.iter().find(|point| point.kind == kind);
    let dial = |value: &str| {
        value
            .chars()
            .filter(|c| c.is_ascii_digit() || *c == '+')
            .collect::<String>()
    };
    let phone = first("phone").map(|point| dial(&point.value));
    let mail = first("email").map(|point| point.value.trim().to_owned());
    [
        (
            "message",
            words::reach_message(EN),
            "MessageCircle",
            phone.as_ref().map(|number| format!("sms:{number}")),
        ),
        (
            "call",
            words::reach_call(EN),
            "Phone",
            phone.as_ref().map(|number| format!("tel:{number}")),
        ),
        (
            "mail",
            words::reach_mail(EN),
            "EnvelopeSimple",
            mail.map(|address| format!("mailto:{address}")),
        ),
    ]
    .into_iter()
    .filter_map(|(id, label, icon, url)| {
        url.map(|url| {
            let mut action = blocks::action(
                sel,
                &format!("reach/{id}"),
                &label,
                icon,
                Handler::Tag(format!("reach:{url}")),
            );
            action.tonal = true;
            action
        })
    })
    .collect()
}

fn contact_kind_label(kind: &str) -> String {
    match kind {
        "phone" => words::kind_phone(EN),
        "email" => words::kind_email(EN),
        "address" => words::kind_address(EN),
        "url" => words::kind_url(EN),
        "handle" => words::kind_handle(EN),
        other => other.to_owned(),
    }
}

fn fact_kind(kind: &str) -> wire::RoomFactKind {
    match kind {
        "phone" => wire::RoomFactKind::Phone,
        "email" => wire::RoomFactKind::Email,
        "address" => wire::RoomFactKind::Address,
        "url" => wire::RoomFactKind::Link,
        _ => wire::RoomFactKind::Text,
    }
}

fn date_kind_label(kind: &str) -> String {
    use centraid_vault::lookups::PersonDateKind;
    match PersonDateKind::parse(kind) {
        Some(PersonDateKind::Birthday) => words::date_birthday(EN),
        Some(PersonDateKind::Anniversary) => words::date_anniversary(EN),
        Some(PersonDateKind::Other) | None => words::date_other(EN),
    }
}

/// Where a touch on the page of `page_id` opens: its own sheet on the page of someone it was with,
/// that person's page anywhere else.
pub(super) fn touch_route(b: &mut Build<'_>, touch_id: &str, page_id: &str) -> String {
    let with_them = b
        .run(&reads::TOUCH_BY_ID, &Args::new().text("id", touch_id))
        .is_ok_and(|touch| touch.rows.iter().any(|row| row.person_id == page_id));
    if with_them {
        format!("{TOUCH}/{touch_id}")
    } else {
        super::home::route_for_entity("touch", touch_id)
    }
}

/// `touch` names the page's person until the first build has read who that is.
struct PersonDetail {
    id: String,
    touch: Option<String>,
}

impl PersonDetail {
    /// The row that opens a whole source when the timeline shows only its first items.
    fn more_row(b: &mut Build<'_>, out: &mut Vec<wire::RoomBlock>, person_id: &str, source: &str) {
        out.push(
            blocks::row(
                &mut b.sel,
                &format!("with/{source}/all"),
                &with_heading(source),
                Handler::Open(format!("person/{person_id}/with/{source}")),
            )
            .trailing(&words::show_all(EN), wire::RoomTone::Accent)
            .into_block(),
        );
    }

    /// When an item is dated, as a sortable local `YYYY-MM-DDTHH:MM`: its own date where its kind
    /// has one, else when it was made.
    fn dated(b: &mut Build<'_>, id: &str) -> Option<String> {
        let anchor = b
            .run(&entity_reads::AROUND_ANCHOR, &Args::new().text("id", id))
            .ok()
            .and_then(|answer| answer.rows.into_iter().next());
        let wall = |b: &Build<'_>, iso: &str| b.door.wall_time(iso);
        match anchor {
            Some(entity_reads::AroundAnchor {
                text: Some(text), ..
            }) => Some(match text.get(..16) {
                Some(minute) => minute.to_owned(),
                None => format!("{}T00:00", text.get(..10)?),
            }),
            Some(entity_reads::AroundAnchor { ms: Some(ms), .. }) => {
                wall(b, &centraid_vault::clock::format_iso_ms(ms))
            }
            _ => {
                let made = b
                    .run(&entity_reads::META_BY_ID, &Args::new().text("id", id))
                    .ok()?
                    .rows
                    .into_iter()
                    .next()?
                    .created_at;
                wall(b, &made)
            }
        }
    }
}

impl RoomScreen for PersonDetail {
    fn key(&self) -> String {
        match &self.touch {
            Some(touch) => super::home::route_for_entity("touch", touch),
            None => format!("person/{}", self.id),
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if let Some(touch) = &self.touch {
            match b.run(&reads::TOUCH_BY_ID, &Args::new().text("id", touch)) {
                Ok(answer) => {
                    if let Some(row) = answer.rows.into_iter().next() {
                        self.id = row.person_id;
                        self.touch = None;
                    }
                }
                Err(refused) => {
                    return room(wire::RoomKind::PushedPage, &self.key())
                        .title(&words::title(EN))
                        .back_from(b, &words::title(EN))
                        .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                        .build();
                }
            }
        }
        let person_arg = Args::new().text("person", &self.id);
        let id_arg = Args::new().text("id", &self.id);

        let detail = match b.run(&reads::BY_ID, &id_arg) {
            Ok(answer) => answer.rows.into_iter().next(),
            Err(refused) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::title(EN))
                    .back_from(b, &words::title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let Some(person) = detail else {
            return room(wire::RoomKind::PushedPage, &self.key())
                .title(&words::title(EN))
                .back_from(b, &words::title(EN))
                .ready(vec![blocks::empty(
                    glyph("User", ""),
                    &words::not_found(EN),
                    "",
                    None,
                )])
                .build();
        };

        let self_id = b
            .run(&reads::SELF_ID, &Args::new())
            .ok()
            .and_then(|a| a.rows.into_iter().next())
            .map(|r| r.0);
        let is_self = self_id.as_deref() == Some(person.id.as_str());

        let starred = person.starred_at.is_some();
        let star_act = if starred {
            Act::new(
                "flag.clear/starred",
                json!({ "flag": "starred", "ids": [&self.id] }),
            )
        } else {
            Act::new(
                "flag.set/starred",
                json!({ "flag": "starred", "ids": [&self.id] }),
            )
        };
        let mut trash_item = blocks::menu_item(
            &mut b.sel,
            "menu/trash",
            &shared::trash_move(EN),
            Handler::Tag("trash".to_owned()),
        );
        trash_item.destructive = true;
        trash_item.icon = "Trash".to_owned();
        let icon = |mut item: wire::RoomMenuItem, icon: &str| {
            item.icon = icon.to_owned();
            item
        };
        let mut overflow = blocks::menu(
            "menu/more",
            vec![blocks::menu_section(
                "",
                vec![
                    icon(
                        blocks::menu_item(
                            &mut b.sel,
                            "menu/star",
                            &if starred {
                                words::menu_unstar(EN)
                            } else {
                                words::menu_star(EN)
                            },
                            Handler::Act(star_act),
                        ),
                        "Star",
                    ),
                    icon(
                        blocks::menu_item(
                            &mut b.sel,
                            "here/note",
                            &words::here_note(EN),
                            Handler::Tag("here_note".to_owned()),
                        ),
                        "FileText",
                    ),
                    icon(
                        blocks::menu_item(
                            &mut b.sel,
                            "menu/share",
                            &words::menu_share(EN),
                            Handler::Tag("share".to_owned()),
                        ),
                        "Share",
                    ),
                    icon(
                        blocks::menu_item(
                            &mut b.sel,
                            "menu/merge",
                            &words::menu_merge(EN),
                            Handler::Open(format!("person/{}/merge", self.id)),
                        ),
                        "Copy",
                    ),
                    trash_item,
                ],
            )],
            &mut b.sel,
        );
        overflow.title = shared::menu_more(EN);
        overflow.sheet = true;

        let noun = if is_self {
            words::my_card(EN)
        } else {
            String::new()
        };
        let mark = person
            .avatar
            .as_deref()
            .filter(|s| !s.is_empty())
            .map_or_else(
                || blocks::initials_mark(&initials(&person.title), "people", true),
                |blob| blocks::thumb_mark(blob, &person.title, "people"),
            );
        let mut hero = blocks::hero(&person.title).mark(mark).noun(&noun);
        let role_org: Vec<&str> = [
            person.role.as_deref(),
            person.department.as_deref(),
            person.org.as_deref(),
        ]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .collect();
        if !role_org.is_empty() {
            hero = hero.line(&role_org.join(" · "));
        }
        if let Some(nick) = person.nickname.as_deref().filter(|s| !s.is_empty()) {
            hero = hero.line(nick);
        }
        let mut contact = [reads::RosterPerson {
            id: person.id.clone(),
            title: person.title.clone(),
            role: None,
            starred_at: None,
            cadence_days: None,
            created_at: person.updated_at.clone(),
            last_touch: person.last_touch.clone(),
            contact_via: None,
        }];
        with_derived_contacts(b, &mut contact);
        let [contact] = contact;
        let touch = match contact.last_touch.as_deref() {
            Some(at) => {
                let local = b.door.wall_time(at).unwrap_or_else(|| at.to_owned());
                days_between(local.get(..10).unwrap_or(&local), &b.door.today()).map(|since| {
                    match contact.contact_via {
                        Some(via) => last_contact_line(via, since.max(0)),
                        None => last_touch_line(true, since.max(0)),
                    }
                })
            }
            None => None,
        };
        let cadence = person
            .cadence_days
            .and_then(|days| u64::try_from(days).ok())
            .map(cadence_words);
        let rhythm: Vec<String> = [cadence, touch].into_iter().flatten().collect();
        if !rhythm.is_empty() {
            hero = hero.line(&capitalised(&rhythm.join(" · ")));
        }
        if starred {
            hero = hero.chip(blocks::chip(
                &words::starred_chip(EN),
                wire::RoomTone::Neutral,
            ));
        }

        let mut blocks_out = vec![hero.block()];

        let mut actions = Vec::new();
        let points = read_person_pages(b, &reads::CONTACT_POINTS, person_arg.clone()).ok();
        let mut sorted: Vec<_> = points.iter().flatten().collect();
        sorted.sort_by(|a, c| {
            c.preferred
                .cmp(&a.preferred)
                .then_with(|| a.position.total_cmp(&c.position))
                .then_with(|| a.id.cmp(&c.id))
        });
        if !is_self {
            actions = reach_actions(&mut b.sel, &sorted);
        }
        let mut log = blocks::action(
            &mut b.sel,
            "reach/log",
            &words::catch_up(EN),
            "Activity",
            Handler::Tag("catch_up".to_owned()),
        );
        log.primary = true;
        actions.push(log);
        blocks_out.push(blocks::round_actions(actions));

        if !sorted.is_empty() {
            let facts: Vec<wire::RoomFact> = sorted
                .iter()
                .map(|point| {
                    let label = point
                        .label
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .map_or_else(|| contact_kind_label(&point.kind), str::to_owned);
                    let label = if point.preferred {
                        format!("{label} · {}", words::preferred(EN))
                    } else {
                        label
                    };
                    let base = blocks::fact(&label, &point.value, fact_kind(&point.kind));
                    blocks::fact_actions(
                        &mut b.sel,
                        base,
                        &format!("cp/{}", point.id),
                        None,
                        Some(Handler::Tag(format!("copy:cp:{}", point.id))),
                    )
                })
                .collect();
            blocks_out.push(
                blocks::section(&mut b.sel, "section/contact", "")
                    .block(blocks::facts(facts))
                    .into_block(),
            );
        }

        let contact_end = blocks_out.len();

        let mut about_rows = Vec::new();
        let dates = read_person_pages(b, &reads::DATES, person_arg.clone()).ok();
        if let Some(dates) = dates.as_ref().filter(|dates| !dates.is_empty()) {
            let reminder_by_date = read_person_pages(b, &reads::DATE_REMINDERS, person_arg.clone())
                .unwrap_or_default()
                .into_iter()
                .map(|reminder| (reminder.date_id, reminder.reminder_id))
                .collect::<BTreeMap<String, String>>();
            let today = b.door.today();
            for date in dates {
                let mut label = date
                    .label
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map_or_else(|| date_kind_label(&date.kind), str::to_owned);
                let md = date
                    .date
                    .get(date.date.len().saturating_sub(5)..)
                    .unwrap_or("");
                if let Some(days) = days_until_month_day(md, &today).filter(|d| *d <= UPCOMING_DAYS)
                {
                    label = format!("{label} · {}", lowered(&when_words(days)));
                }
                let (trailing, handler) = match reminder_by_date.get(&date.id) {
                    Some(rem_id) => (
                        words::reminder_on(EN),
                        Handler::Tag(format!("rem:off:{rem_id}")),
                    ),
                    None => (
                        words::remind_me(EN),
                        Handler::Tag(format!("rem:on:{}", date.id)),
                    ),
                };
                about_rows.push(
                    blocks::row(&mut b.sel, &format!("date/{}", date.id), &label, handler)
                        .meta(&person_date(&date.date))
                        .trailing(&trailing, wire::RoomTone::Neutral)
                        .into_block(),
                );
            }
        }
        if [
            person.prefix.as_deref(),
            person.middle.as_deref(),
            person.suffix.as_deref(),
        ]
        .into_iter()
        .flatten()
        .any(|s| !s.trim().is_empty())
        {
            let parts: Vec<&str> = if person
                .given
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
                || person
                    .family
                    .as_deref()
                    .is_some_and(|s| !s.trim().is_empty())
            {
                [
                    person.prefix.as_deref(),
                    person.given.as_deref(),
                    person.middle.as_deref(),
                    person.family.as_deref(),
                    person.suffix.as_deref(),
                ]
                .into_iter()
                .flatten()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect()
            } else {
                [
                    person.prefix.as_deref(),
                    Some(person.title.as_str()),
                    person.middle.as_deref(),
                    person.suffix.as_deref(),
                ]
                .into_iter()
                .flatten()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect()
            };
            if !parts.is_empty() {
                about_rows.push(
                    blocks::still_row(&mut b.sel, "about/full_name", &words::field_full_name(EN))
                        .meta(&parts.join(" "))
                        .into_block(),
                );
            }
        }
        if let Some(dept) = person
            .department
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            about_rows.push(
                blocks::still_row(&mut b.sel, "about/department", &words::field_department(EN))
                    .meta(dept)
                    .into_block(),
            );
        }
        if let Some(met) = person.met.as_deref().filter(|s| !s.is_empty()) {
            about_rows.push(
                blocks::still_row(&mut b.sel, "about/met", &words::field_met(EN))
                    .meta(met)
                    .into_block(),
            );
        }
        if let Ok(relations) = b.run(&reads::RELATIONS, &person_arg) {
            for rel in &relations.rows {
                let value = if rel.relation.is_empty() {
                    rel.name.clone()
                } else {
                    format!("{} · {}", rel.name, rel.relation)
                };
                about_rows.push(
                    blocks::row(
                        &mut b.sel,
                        &format!("rel/{}", rel.id),
                        &words::related(EN),
                        Handler::Open(format!("person/{}", rel.id)),
                    )
                    .meta(&value)
                    .into_block(),
                );
            }
        }
        if !about_rows.is_empty() {
            blocks_out.push(
                blocks::section(&mut b.sel, "section/about", "")
                    .blocks(about_rows)
                    .into_block(),
            );
        }
        if let Ok(orgs) = b.run(&reads::ORGS, &person_arg)
            && !orgs.rows.is_empty()
        {
            let org_rows: Vec<wire::RoomBlock> = orgs
                .rows
                .iter()
                .map(|org| {
                    let meta: Vec<&str> = [org.role.as_deref(), org.department.as_deref()]
                        .into_iter()
                        .flatten()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .collect();
                    let mut row =
                        blocks::still_row(&mut b.sel, &format!("org/{}", org.id), &org.org);
                    if !meta.is_empty() {
                        row = row.meta(&meta.join(" · "));
                    }
                    row.into_block()
                })
                .collect();
            blocks_out.push(
                blocks::section(&mut b.sel, "section/orgs", &words::section_orgs(EN))
                    .blocks(org_rows)
                    .into_block(),
            );
        }

        // EVERYTHING LINKED TO THEM, as one timeline by date, newest first: the events they are a guest
        // at, photographs, payments, workouts, catch-ups and documents, each from the read that
        // already answers it, each dated by its own kind. A source with more than the first few
        // keeps its row that opens all of it.
        let mut timeline: Vec<(String, String, String, String)> = Vec::new();
        let mut more_sources: Vec<&str> = Vec::new();
        if let Ok(events) = b.run(&reads::EVENTS, &person_arg) {
            if events.rows.len() > TIMELINE_PER_SOURCE || events.next.is_some() {
                more_sources.push("events");
            }
            for ev in events.rows.into_iter().take(TIMELINE_PER_SOURCE) {
                timeline.push((
                    ev.starts.chars().take(16).collect(),
                    "event".to_owned(),
                    ev.id,
                    ev.title,
                ));
            }
        }
        for (source, kind, read) in [
            ("photos", "photo", &reads::PHOTOS),
            ("payments", "txn", &reads::PAYMENTS),
            ("workouts", "workout", &reads::WORKOUTS),
            ("catch_ups", "touch", &reads::CATCH_UPS),
            ("docs", "document", &reads::DOCS),
        ] {
            let Ok(answer) = b.run(read, &person_arg) else {
                continue;
            };
            if answer.rows.len() > TIMELINE_PER_SOURCE || answer.next.is_some() {
                more_sources.push(source);
            }
            for row in answer.rows.into_iter().take(TIMELINE_PER_SOURCE) {
                let at = Self::dated(b, &row.id).unwrap_or_default();
                timeline.push((at, kind.to_owned(), row.id, row.title));
            }
        }
        timeline.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.2.cmp(&b.2)));
        let mut vault_rows = Vec::new();
        for (at, kind, item_id, title) in timeline.iter().take(TIMELINE_SHOWN) {
            let kind_word = if kind == "touch" {
                words::touch_kind(EN)
            } else {
                super::home::kind_label(kind)
            };
            let meta = if at.is_empty() {
                kind_word
            } else {
                format!("{kind_word} · {}", day_words(at))
            };
            vault_rows.push(
                item_row(&mut b.sel, &format!("with/{item_id}"), title, kind, item_id)
                    .meta(&meta)
                    .into_block(),
            );
        }
        for source in more_sources {
            Self::more_row(b, &mut vault_rows, &self.id, source);
        }
        if !vault_rows.is_empty() {
            blocks_out.push(
                blocks::section(
                    &mut b.sel,
                    "section/vault",
                    &words::section_in_your_vault(EN),
                )
                .blocks(vault_rows)
                .into_block(),
            );
        }

        let mut notes_section =
            blocks::section(&mut b.sel, "with/notes", &words::section_notes(EN))
                .style(wire::RoomSectionStyle::Eyebrow)
                .grouped();
        let mut note_rows = Vec::new();
        if let Some(notes_text) = person
            .notes
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            note_rows.push(blocks::prose(notes_text));
        }
        if let Ok(notes) = b.run(&reads::NOTES, &person_arg) {
            if notes.rows.len() > PREVIEW_LIMIT || notes.next.is_some() {
                notes_section = notes_section.trailing(blocks::action(
                    &mut b.sel,
                    "with/notes/all",
                    &words::show_all(EN),
                    "",
                    Handler::Open(format!("person/{}/with/notes", self.id)),
                ));
            }
            for note in notes.rows.iter().take(PREVIEW_LIMIT) {
                note_rows.push(
                    item_row(
                        &mut b.sel,
                        &format!("with/notes/{}", note.id),
                        &note.title,
                        "note",
                        &note.id,
                    )
                    .into_block(),
                );
            }
        }
        if note_rows.is_empty() {
            note_rows.push(blocks::quiet(&words::no_notes(EN)));
        }
        let notes_block = notes_section.blocks(note_rows).into_block();

        let attach_items: Vec<wire::RoomRow> = b
            .run(
                &entity_reads::ATTACHMENTS,
                &Args::new().text("id", &self.id),
            )
            .map(|a| a.rows)
            .unwrap_or_default()
            .iter()
            .map(|att| {
                let mut row = super::attachments::item(
                    &mut b.sel,
                    att,
                    Handler::Tag(format!("open:{}:{}", att.kind, att.id)),
                    "people",
                );
                row.remove_selector_id = b.sel.on(
                    format!("att/{}/remove", att.id),
                    Handler::Act(Act::new("entity.trash", json!({ "ids": [att.id] }))),
                );
                row.remove_label = fill(&shared::trash_move_named(EN), &[("title", &att.title)]);
                row
            })
            .collect();
        let attach_menu = super::attachments::add_menu(&mut b.sel);
        blocks_out.push(blocks::attachments(attach_items, Some(attach_menu)));

        if let Ok(connected) = super::link_picker::connected(b, &self.id) {
            blocks_out.extend(connected.linked);
            blocks_out.extend(connected.mentioned);
            blocks_out.extend(connected.unlinked);
            blocks_out.extend(connected.around);
        }

        blocks_out.push(notes_block);

        if let Ok(rev) = b.run(&reads::REVISIONS_COUNT, &person_arg)
            && let Some(count) = rev.rows.first().map(|c| c.0).filter(|&n| n > 0)
        {
            let n32 = u32::try_from(count).unwrap_or(u32::MAX);
            blocks_out.push(blocks::earlier_versions(
                &mut b.sel,
                n32,
                Handler::Open(format!("person/{}/versions", self.id)),
            ));
        }

        if let Some(label) = person.arrived_label.as_deref().filter(|s| !s.is_empty()) {
            blocks_out.push(blocks::origin(
                &mut b.sel,
                &fill(&shared::origin_line(EN), &[("label", label)]),
                None,
            ));
        }

        if let Ok(differences) = b.run(
            &entity_reads::PHONE_DIFFERENCES,
            &Args::new().text("id", &person.id),
        ) {
            let point_values = points.map(|points| {
                Value::Array(
                    points
                        .into_iter()
                        .map(|point| {
                            let mut value = json!({ "kind": point.kind, "value": point.value });
                            if let Some(label) = point.label.filter(|label| !label.is_empty()) {
                                value["label"] = Value::String(label);
                            }
                            value
                        })
                        .collect(),
                )
            });
            let date_values = dates.map(|dates| {
                Value::Array(
                    dates
                        .into_iter()
                        .map(|date| {
                            let mut value = json!({ "kind": date.kind, "date": date.date });
                            if let Some(label) = date.label.filter(|label| !label.is_empty()) {
                                value["label"] = Value::String(label);
                            }
                            value
                        })
                        .collect(),
                )
            });
            for source in differences
                .rows
                .iter()
                .filter(|source| source.system == "contacts")
            {
                let mut current = vec![
                    (
                        "title",
                        words::field_name(EN),
                        Value::String(person.title.clone()),
                    ),
                    (
                        "given",
                        words::field_given(EN),
                        person
                            .given
                            .clone()
                            .map(Value::String)
                            .unwrap_or(Value::Null),
                    ),
                    (
                        "family",
                        words::field_family(EN),
                        person
                            .family
                            .clone()
                            .map(Value::String)
                            .unwrap_or(Value::Null),
                    ),
                    (
                        "form",
                        words::field_form(EN),
                        Value::String(person.form.clone()),
                    ),
                    (
                        "nickname",
                        words::field_nickname(EN),
                        person
                            .nickname
                            .clone()
                            .map(Value::String)
                            .unwrap_or(Value::Null),
                    ),
                    (
                        "role",
                        words::field_role(EN),
                        person
                            .role
                            .clone()
                            .map(Value::String)
                            .unwrap_or(Value::Null),
                    ),
                    (
                        "org",
                        words::field_org(EN),
                        person.org.clone().map(Value::String).unwrap_or(Value::Null),
                    ),
                ];
                if let Some(back) = point_values.as_ref().and_then(|points| {
                    super::follow::still_has(&mut b.sel, &person.id, source, points)
                }) {
                    blocks_out.insert(contact_end, back);
                }
                if let Some(dates) = &date_values {
                    current.push(("dates", words::section_dates(EN), dates.clone()));
                }
                if let Some(says) =
                    super::follow::phone_says(&mut b.sel, b.door, &person.id, source, &current)
                {
                    blocks_out.push(says);
                }
            }
        }

        if let Ok(differences) = b.run(
            &entity_reads::PHONE_DIFFERENCES,
            &Args::new().text("id", &person.id),
        ) && differences
            .rows
            .iter()
            .any(|source| source.system == "contacts")
            && super::follow::unchecked(b.door, "contacts")
        {
            blocks_out.insert(0, blocks::quiet(&follow_words::phone_unchecked(EN)));
        }

        // Also watch touches_held so a trash check stays fresh.
        b.read(&reads::TOUCHES_HELD.decl);

        room(wire::RoomKind::PushedPage, &self.key())
            .title(&person.title)
            .back_from(b, &words::title(EN))
            .menu_key(&mut b.sel, "key/more", &shared::menu_more(EN), overflow)
            .key(
                &mut b.sel,
                "key/edit",
                wire::RoomKeyRole::Word,
                "",
                &words::menu_edit(EN),
                Handler::Open(format!("person/{}/edit", self.id)),
            )
            .ready(blocks_out)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = super::link_picker::handle_unlink(e, tag, &self.id) {
            return outcome;
        }
        if let Some(outcome) = super::export::handle(e, tag, input) {
            return outcome;
        }
        if let Some(outcome) = super::attachments::on(e, tag, input, &self.id) {
            return outcome;
        }
        if let Some(url) = tag.strip_prefix("reach:") {
            return Outcome::effect(
                "reached",
                wire::shell_effect::Kind::OpenUrl(wire::ShellOpenUrl {
                    url: url.to_owned(),
                }),
            );
        }
        if tag == "catch_up" {
            return Outcome::push(&format!("person/{}/touch-kind", self.id));
        }
        if tag == "here_note" {
            let act = Act::new(
                "person.add_note",
                json!({
                    "id": &self.id,
                    "title": words::here_note(EN),
                    "body": "",
                }),
            );
            return match e.door.act(&act) {
                Ok(done) => Outcome::done(&done.sentence, done.undo),
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        if tag == "share" {
            let reader = match e.door.reader() {
                Ok(reader) => reader,
                Err(_) => return Outcome::refuse(&shared::read_failed(EN)),
            };
            let detail = match reader.run(&reads::BY_ID, &Args::new().text("id", &self.id)) {
                Ok(answer) => answer.rows.into_iter().next(),
                Err(_) => return Outcome::refuse(&shared::read_failed(EN)),
            };
            let Some(person) = detail else {
                return Outcome::refuse(&words::not_found(EN));
            };
            return super::export::share(&person.title, "person", None, &words::shared(EN));
        }
        if let Some(point_id) = tag.strip_prefix("copy:cp:") {
            let reader = match e.door.reader() {
                Ok(reader) => reader,
                Err(_) => return Outcome::refuse(&shared::read_failed(EN)),
            };
            let args = Args::new().text("person", &self.id).text("point", point_id);
            let Ok(answer) = reader.run(&reads::CONTACT_VALUE, &args) else {
                return Outcome::refuse(&shared::read_failed(EN));
            };
            let Some(value) = answer.rows.first() else {
                return Outcome::refuse(&words::not_found(EN));
            };
            return super::export::copy(value, &words::copied(EN));
        }
        if let Some(date_id) = tag.strip_prefix("rem:on:") {
            let act = Act::new(
                "reminder.add",
                json!({
                    "entity_id": &self.id,
                    "date_id": date_id,
                    "offset_min": 0,
                }),
            );
            return match e.door.act(&act) {
                Ok(done) => Outcome::done(&words::reminder_added(EN), done.undo),
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        if let Some(rem_id) = tag.strip_prefix("rem:off:") {
            let act = Act::new("reminder.remove", json!({ "id": rem_id }));
            return match e.door.act(&act) {
                Ok(done) => Outcome::done(&words::reminder_removed(EN), done.undo),
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        if tag == "trash" {
            let held = e
                .door
                .reader()
                .ok()
                .and_then(|r| {
                    r.run(&reads::TOUCHES_HELD, &Args::new().text("person", &self.id))
                        .ok()
                })
                .and_then(|a| a.rows.into_iter().next())
                .map_or(0, |h| h.count);
            if held > 0 {
                return Outcome::push(&format!("person/{}/trash-confirm", self.id));
            }
            let act = Act::new("entity.trash", json!({ "ids": [&self.id] })).then_back();
            return match e.door.act(&act) {
                Ok(done) if done.supersedes_undo => {
                    let mut outcome = Outcome::done(&done.sentence, done.undo);
                    outcome.nav = super::screen::Nav::Pop;
                    outcome
                }
                Ok(_) => Outcome::pop(),
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        Outcome::default()
    }
}

struct TouchKindSheet {
    person_id: String,
    kinds: Vec<chat_reads::ConceptRow>,
    loaded: usize,
}

impl RoomScreen for TouchKindSheet {
    fn key(&self) -> String {
        format!("person/{}/touch-kind", self.person_id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let person = match b.run(&reads::BY_ID, &Args::new().text("id", &self.person_id)) {
            Ok(answer) => answer.rows.into_iter().next(),
            Err(refused) => {
                return room(wire::RoomKind::Sheet, &self.key())
                    .title(&words::catch_up(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let Some(person) = person else {
            return room(wire::RoomKind::Sheet, &self.key())
                .title(&words::catch_up(EN))
                .ready(vec![blocks::empty(
                    glyph("User", ""),
                    &words::not_found(EN),
                    "",
                    None,
                )])
                .build();
        };
        let kinds = match b.pages(
            &chat_reads::CONCEPTS_BY_KIND,
            &Args::new().text("kind", "touch_kind"),
            self.loaded,
            LastPage::Keep,
        ) {
            Ok(kinds) => kinds,
            Err(refused) => {
                return room(wire::RoomKind::Sheet, &self.key())
                    .title(&words::catch_up(EN))
                    .back(&mut b.sel, &person.title)
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let more = kinds.next.is_some();
        self.kinds = kinds.rows;
        let rows: Vec<wire::RoomBlock> = self
            .kinds
            .iter()
            .map(|kind| {
                blocks::row(
                    &mut b.sel,
                    &format!("kind/{}", kind.id),
                    &kind.title,
                    Handler::Tag(format!("touch-kind:{}", kind.id)),
                )
                .chevron()
                .into_block()
            })
            .collect();
        let mut sec = blocks::section(&mut b.sel, "section/kinds", "").blocks(rows);
        if more {
            sec = sec.next_page(&mut b.sel, "section/kinds/more");
        }
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::catch_up(EN))
            .back(&mut b.sel, &person.title)
            .ready(vec![sec.into_block()])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(50);
            return Outcome::default();
        }
        let Some(id) = tag.strip_prefix("touch-kind:") else {
            return Outcome::default();
        };
        let Some(kind) = self.kinds.iter().find(|kind| kind.id == id) else {
            return Outcome::refuse(&shared::read_failed(EN));
        };
        match e.door.act(&Act::new(
            "touch.log",
            json!({ "kind": kind.title.as_str(), "people": [&self.person_id] }),
        )) {
            Ok(done) => {
                let sentence = fill(&words::catch_up_logged(EN), &[("kind", &kind.title)]);
                let mut outcome = Outcome::done(&sentence, done.undo);
                outcome.nav = super::screen::Nav::Pop;
                outcome
            }
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

#[derive(Default)]
struct TouchForm {
    id: String,
    loaded: bool,
    dirty: bool,
    expected_rev: i64,
    kinds: Vec<chat_reads::ConceptRow>,
    kind: String,
    was_kind: String,
    was_when: String,
    was_note: String,
}

impl TouchForm {
    /// What the touch holds now, read once. The sentence of the read that failed otherwise.
    fn load(&mut self, b: &mut Build<'_>) -> Result<(), String> {
        let by_id = Args::new().text("id", &self.id);
        let touch = b
            .run(&reads::TOUCH_BY_ID, &by_id)
            .map_err(|refused| refused.0)?
            .rows
            .into_iter()
            .next()
            .ok_or_else(|| words::touch_gone(EN))?;
        self.expected_rev = b
            .run(&entity_reads::REVISION_HEAD, &by_id)
            .map_err(|refused| refused.0)?
            .rows
            .first()
            .map_or(0, |head| head.seq);
        self.was_kind = touch.kind_title.unwrap_or_default();
        self.kind.clone_from(&self.was_kind);
        self.was_when =
            crate::kit::civil::editor_wall(&touch.starts, "zoned", None, b.door.time_zone())
                .unwrap_or(touch.starts);
        self.was_note = touch.notes.unwrap_or_default();
        b.ui.fields.get_or("when", &self.was_when);
        b.ui.fields.get_or("note", &self.was_note);
        self.loaded = true;
        Ok(())
    }

    fn save(&self, e: &mut Event<'_>) -> Outcome {
        let value = |name: &str| {
            e.ui.fields
                .value(name)
                .unwrap_or_default()
                .trim()
                .to_owned()
        };
        let mut input = Map::new();
        if self.kind != self.was_kind {
            input.insert("kind".to_owned(), json!(self.kind));
        }
        let when = value("when");
        if when != self.was_when {
            let instant = crate::kit::civil::editor_instant(&when, None, e.door.time_zone());
            input.insert("starts".to_owned(), json!(instant.unwrap_or(when)));
        }
        let note = value("note");
        if note != self.was_note.trim() {
            input.insert("notes".to_owned(), json!(note));
            input.insert("mentions".to_owned(), e.ui.fields.pins("note"));
        }
        if input.is_empty() {
            return Outcome::pop();
        }
        input.insert("id".to_owned(), json!(self.id));
        input.insert("expected_rev".to_owned(), json!(self.expected_rev));
        match e.door.act(&Act::new("touch.edit", Value::Object(input))) {
            Ok(done) => Outcome {
                nav: super::screen::Nav::Pop,
                ..Outcome::done(&done.sentence, done.undo)
            },
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

impl RoomScreen for TouchForm {
    fn key(&self) -> String {
        format!("{TOUCH}/{}", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if !self.loaded
            && let Err(sentence) = self.load(b)
        {
            return room(wire::RoomKind::Sheet, &self.key())
                .title(&words::touch_edit(EN))
                .failed(&mut b.sel, &sentence, &shared::kit_retry(EN))
                .build();
        }
        match b.all(
            &chat_reads::CONCEPTS_BY_KIND,
            &Args::new().text("kind", "touch_kind"),
        ) {
            Ok(kinds) => self.kinds = kinds,
            Err(refused) => {
                return room(wire::RoomKind::Sheet, &self.key())
                    .title(&words::touch_edit(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        }
        let options = self
            .kinds
            .iter()
            .map(|kind| blocks::option(&kind.id, &kind.title, kind.title == self.kind))
            .collect();
        let kind = blocks::choice_block(blocks::choice(
            &mut b.sel,
            "choice/kind",
            &words::touch_type(EN),
            wire::RoomChoiceStyle::Menu,
            false,
            options,
            "touch:kind",
        ));
        let when = b.ui.fields.value("when").unwrap_or_default().to_owned();
        let display = crate::kit::civil::editor_instant(&when, None, b.door.time_zone())
            .map_or_else(|| when.clone(), |at| super::said::moment(EN, b.door, &at));
        b.ui.fields.takes_mentions("note");
        let people = super::mention::field_sheet(b, "note");
        let fields = vec![
            form::moment(
                &mut b.sel,
                b.door.hour_cycle(),
                "when",
                &words::touch_when(EN),
                wire::RoomMoment {
                    kind: wire::RoomMomentKind::DayTime as i32,
                    value: when,
                    display,
                    ..wire::RoomMoment::default()
                },
            )
            .build(),
            form::text(
                &mut b.sel,
                &mut b.ui.fields,
                "note",
                &words::touch_note(EN),
                wire::RoomTextKind::Paragraph,
                "",
                MAX_TOUCH_NOTE_CHARS,
            )
            .mentions(people)
            .build(),
        ];
        let save = form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_save(EN),
                save: Handler::Tag("touch:save".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
                save_enabled: true,
                dirty: self.dirty,
                drafted: false,
            },
        );
        let remove = blocks::row(
            &mut b.sel,
            "touch/remove",
            &words::touch_remove(EN),
            Handler::Tag("touch:remove".to_owned()),
        )
        .mark(blocks::glyph_mark("Trash", ""))
        .into_block();
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::touch_edit(EN))
            .ready(vec![
                kind,
                form::form(fields, Vec::new(), Save::Explicit(save)),
                remove,
            ])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(picked) = super::mention::pick(&mut e.ui.fields, "note", tag) {
            self.dirty |= picked;
            return Outcome::default();
        }
        match (tag, input) {
            ("touch:save", _) => return self.save(e),
            ("touch:remove", _) => {
                return match e
                    .door
                    .act(&Act::new("entity.trash", json!({ "ids": [&self.id] })))
                {
                    Ok(done) => Outcome {
                        nav: super::screen::Nav::Pop,
                        ..Outcome::done(&done.sentence, done.undo)
                    },
                    Err(refused) => Outcome::refuse(&refused.0),
                };
            }
            ("touch:kind", Input::Option(id)) => {
                if let Some(kind) = self.kinds.iter().find(|kind| kind.id == *id) {
                    self.kind.clone_from(&kind.title);
                    self.dirty = true;
                }
            }
            (_, Input::Text(_)) => self.dirty = true,
            _ => {}
        }
        Outcome::default()
    }
}

struct WithSection {
    id: String,
    source: String,
    loaded: usize,
}

impl RoomScreen for WithSection {
    fn key(&self) -> String {
        format!("person/{}/with/{}", self.id, self.source)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let heading = with_heading(&self.source);
        let person_name = b
            .run(&reads::BY_ID, &Args::new().text("id", &self.id))
            .ok()
            .and_then(|a| a.rows.into_iter().next())
            .map_or_else(|| words::title(EN), |p| p.title);

        let args = Args::new().text("person", &self.id);
        let (items, has_more): (Vec<(String, String, String)>, bool) = match self.source.as_str() {
            "events" => match b.reload(&reads::EVENTS, &args, self.loaded) {
                Ok(a) => (
                    a.rows
                        .into_iter()
                        .map(|r| (r.id, r.title, day_words(&r.starts)))
                        .collect(),
                    a.next.is_some(),
                ),
                Err(e) => {
                    return room(wire::RoomKind::PushedPage, &self.key())
                        .title(&heading)
                        .back(&mut b.sel, &person_name)
                        .failed(&mut b.sel, &e.0, &shared::kit_retry(EN))
                        .build();
                }
            },
            "notes" | "photos" | "payments" | "workouts" | "catch_ups" | "docs" => {
                let read = match self.source.as_str() {
                    "notes" => &reads::NOTES,
                    "photos" => &reads::PHOTOS,
                    "payments" => &reads::PAYMENTS,
                    "workouts" => &reads::WORKOUTS,
                    "catch_ups" => &reads::CATCH_UPS,
                    _ => &reads::DOCS,
                };
                match b.reload(read, &args, self.loaded) {
                    Ok(a) => (
                        a.rows
                            .into_iter()
                            .map(|r| (r.id, r.title, String::new()))
                            .collect(),
                        a.next.is_some(),
                    ),
                    Err(e) => {
                        return room(wire::RoomKind::PushedPage, &self.key())
                            .title(&heading)
                            .back(&mut b.sel, &person_name)
                            .failed(&mut b.sel, &e.0, &shared::kit_retry(EN))
                            .build();
                    }
                }
            }
            _ => (Vec::new(), false),
        };

        let mut sec = blocks::section(&mut b.sel, "section/with", &heading);
        let kind = match self.source.as_str() {
            "events" => "event",
            "notes" => "note",
            "photos" => "photo",
            "payments" => "txn",
            "workouts" => "workout",
            "catch_ups" => "touch",
            _ => "document",
        };
        for (item_id, title, meta) in items {
            let mut row = item_row(
                &mut b.sel,
                &format!("row/{item_id}"),
                &title,
                kind,
                &item_id,
            );
            if !meta.is_empty() {
                row = row.meta(&meta);
            }
            sec = sec.block(row.into_block());
        }
        if has_more {
            sec = sec.next_page(&mut b.sel, "section/with/next");
        }

        room(wire::RoomKind::PushedPage, &self.key())
            .title(&heading)
            .back(&mut b.sel, &person_name)
            .ready(vec![sec.into_block()])
            .build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag == "next:section/with" {
            self.loaded = self.loaded.saturating_add(50);
        }
        Outcome::default()
    }
}

#[derive(Clone)]
struct ContactDraft {
    slot: usize,
    point_id: Option<String>,
    value: String,
    label: String,
}

#[derive(Clone)]
struct DateDraft {
    slot: usize,
    date_id: Option<String>,
    kind: String,
    date: String,
    yearless: bool,
    label: String,
}

fn valid_person_date(value: &str) -> bool {
    if let Some(month_day) = value.strip_prefix("--") {
        let candidate = format!("2000-{month_day}");
        crate::kit::civil::epoch_day_of(&candidate).is_some()
    } else {
        crate::kit::civil::epoch_day_of(value).is_some()
    }
}

/// The person's fields that take `@` mentions: prose, never the name.
const PROSE: [&str; 6] = ["role", "org", "department", "nickname", "met", "notes"];
const MAX_PERSON_NOTES_CHARS: usize = 2000;

struct PersonForm {
    editing: Option<String>,
    expected_rev: Option<i64>,
    initialized: bool,
    top: std::collections::BTreeSet<String>,
    more: bool,
    loaded_values: Vec<String>,
    drafted: bool,
    name_error: String,
    contact_errors: std::collections::BTreeMap<usize, String>,
    date_errors: std::collections::BTreeMap<usize, String>,
    contacts: Vec<ContactDraft>,
    dates: Vec<DateDraft>,
    next_slot: usize,
}

impl PersonForm {
    fn new_person() -> Self {
        Self {
            editing: None,
            expected_rev: None,
            initialized: false,
            top: std::collections::BTreeSet::new(),
            more: false,
            loaded_values: Vec::new(),
            drafted: false,
            name_error: String::new(),
            contact_errors: std::collections::BTreeMap::new(),
            date_errors: std::collections::BTreeMap::new(),
            contacts: Vec::new(),
            dates: Vec::new(),
            next_slot: 1,
        }
    }

    fn edit_person(id: String) -> Self {
        Self {
            editing: Some(id),
            expected_rev: None,
            initialized: false,
            top: std::collections::BTreeSet::new(),
            more: false,
            loaded_values: Vec::new(),
            drafted: false,
            name_error: String::new(),
            contact_errors: std::collections::BTreeMap::new(),
            date_errors: std::collections::BTreeMap::new(),
            contacts: Vec::new(),
            dates: Vec::new(),
            next_slot: 1,
        }
    }

    fn load_initial(&mut self, b: &mut Build<'_>) {
        if self.initialized {
            return;
        }
        self.initialized = true;
        if let Some(id) = self.editing.clone() {
            let head = match b.run(&entity_reads::REVISION_HEAD, &Args::new().text("id", &id)) {
                Ok(answer) => answer.rows.into_iter().next(),
                Err(_) => {
                    self.initialized = false;
                    return;
                }
            };
            let Some(head) = head else {
                return;
            };
            let person = match b.run(&reads::BY_ID, &Args::new().text("id", &id)) {
                Ok(answer) => answer.rows.into_iter().next(),
                Err(_) => {
                    self.initialized = false;
                    return;
                }
            };
            let Some(p) = person else {
                return;
            };
            // Stage both lists before touching the draft. A failed page can then be retried safely.
            let children = Args::new().text("person", &id);
            let Ok(points) = read_person_pages(b, &reads::CONTACT_POINTS, children.clone()) else {
                self.initialized = false;
                return;
            };
            let Ok(dates) = read_person_pages(b, &reads::DATES, children) else {
                self.initialized = false;
                return;
            };
            self.expected_rev = Some(head.seq);
            {
                b.ui.fields.get_or("name", &p.title);
                b.ui.fields
                    .get_or("prefix", p.prefix.as_deref().unwrap_or(""));
                b.ui.fields
                    .get_or("middle", p.middle.as_deref().unwrap_or(""));
                b.ui.fields
                    .get_or("suffix", p.suffix.as_deref().unwrap_or(""));
                b.ui.fields.get_or("role", p.role.as_deref().unwrap_or(""));
                b.ui.fields
                    .get_or("department", p.department.as_deref().unwrap_or(""));
                b.ui.fields.get_or("org", p.org.as_deref().unwrap_or(""));
                b.ui.fields
                    .get_or("nickname", p.nickname.as_deref().unwrap_or(""));
                b.ui.fields.get_or("met", p.met.as_deref().unwrap_or(""));
                b.ui.fields
                    .get_or("notes", p.notes.as_deref().unwrap_or(""));
                let cadence = p.cadence_days.map_or_else(String::new, |d| d.to_string());
                b.ui.fields.get_or("cadence", &cadence);
                self.more = [
                    p.prefix.as_deref(),
                    p.middle.as_deref(),
                    p.suffix.as_deref(),
                    p.department.as_deref(),
                    p.notes.as_deref(),
                ]
                .into_iter()
                .flatten()
                .any(|s| !s.is_empty());
            }
            for pt in points {
                let slot = self.next_slot;
                self.next_slot += 1;
                b.ui.fields.get_or(&format!("cp_{slot}_val"), &pt.value);
                b.ui.fields.get_or(
                    &format!("cp_{slot}_label"),
                    pt.label.as_deref().unwrap_or(""),
                );
                self.contacts.push(ContactDraft {
                    slot,
                    point_id: Some(pt.id),
                    value: pt.value,
                    label: pt.label.unwrap_or_default(),
                });
            }
            for dt in dates {
                let slot = self.next_slot;
                self.next_slot += 1;
                b.ui.fields.get_or(&format!("dt_{slot}_val"), &dt.date);
                b.ui.fields.get_or(
                    &format!("dt_{slot}_label"),
                    dt.label.as_deref().unwrap_or(""),
                );
                self.dates.push(DateDraft {
                    slot,
                    date_id: Some(dt.id),
                    kind: dt.kind,
                    yearless: dt.date.starts_with("--"),
                    date: dt.date,
                    label: dt.label.unwrap_or_default(),
                });
            }
            self.loaded_values = self.values(&b.ui.fields);
            return;
        }
        // D1 draft restore for new person form.
        if let Some(key) = draft_key(b.door)
            && let Some(raw) = b.door.device_get(&key)
            && let Ok(Value::Object(mut obj)) = serde_json::from_str::<Value>(&raw)
            && let Some(Value::Object(fields)) = obj.remove("fields")
        {
            for name in [
                "name",
                "prefix",
                "middle",
                "suffix",
                "role",
                "department",
                "org",
                "nickname",
                "met",
                "notes",
                "cadence",
            ] {
                if let Some(val) = fields.get(name).and_then(Value::as_str) {
                    b.ui.fields.get_or(name, val);
                    if !val.is_empty() {
                        self.drafted = true;
                        self.more |= matches!(
                            name,
                            "prefix" | "middle" | "suffix" | "department" | "notes"
                        );
                    }
                }
            }
        }
        self.loaded_values = self.values(&b.ui.fields);
    }

    fn values(&self, fields: &super::field::Fields) -> Vec<String> {
        let field = |name: String, held: &str| {
            fields
                .value(&name)
                .map_or_else(|| held.to_owned(), str::to_owned)
        };
        let mut values = fields.values(&[
            "name",
            "prefix",
            "middle",
            "suffix",
            "role",
            "department",
            "org",
            "nickname",
            "met",
            "notes",
            "cadence",
        ]);
        for cp in &self.contacts {
            values.extend([
                field(format!("cp_{}_val", cp.slot), &cp.value),
                field(format!("cp_{}_label", cp.slot), &cp.label),
            ]);
        }
        for dt in &self.dates {
            values.extend([
                dt.kind.clone(),
                dt.yearless.to_string(),
                field(format!("dt_{}_val", dt.slot), &dt.date),
                field(format!("dt_{}_label", dt.slot), &dt.label),
            ]);
        }
        values
    }

    fn is_dirty(&self, fields: &super::field::Fields) -> bool {
        self.drafted || self.values(fields) != self.loaded_values
    }

    fn commit(&mut self, e: &mut Event<'_>) -> Result<super::door::Done, Box<Outcome>> {
        let name =
            e.ui.fields
                .get("name")
                .map_or("", |f| f.value())
                .trim()
                .to_owned();
        if name.is_empty() {
            self.name_error = words::field_name_required(EN);
            return Err(Box::default());
        }
        self.name_error.clear();
        self.contact_errors.clear();
        self.date_errors.clear();
        let cadence =
            e.ui.fields
                .get("cadence")
                .and_then(|f| f.value().trim().parse::<i64>().ok())
                .filter(|days| *days > 0)
                .map_or(Value::Null, Value::from);

        let mut contacts = Vec::new();
        for cp in &self.contacts {
            let val =
                e.ui.fields
                    .get(&format!("cp_{}_val", cp.slot))
                    .map_or(cp.value.as_str(), |f| f.value())
                    .trim()
                    .to_owned();
            if val.is_empty() {
                if cp.point_id.is_some() {
                    self.contact_errors
                        .insert(cp.slot, words::field_contact_value_required(EN));
                    return Err(Box::default());
                }
                continue;
            }
            let label =
                e.ui.fields
                    .get(&format!("cp_{}_label", cp.slot))
                    .map_or(cp.label.as_str(), |f| f.value())
                    .trim()
                    .to_owned();
            let mut item = Map::new();
            if let Some(id) = &cp.point_id {
                item.insert("point_id".to_owned(), Value::String(id.clone()));
            }
            item.insert(
                "kind".to_owned(),
                Value::String(contact_kind_of(&val).to_owned()),
            );
            item.insert("value".to_owned(), Value::String(val));
            if !label.is_empty() {
                item.insert("label".to_owned(), Value::String(label));
            }
            contacts.push(Value::Object(item));
        }

        let mut dates = Vec::new();
        for dt in &self.dates {
            let val =
                e.ui.fields
                    .get(&format!("dt_{}_val", dt.slot))
                    .map_or(dt.date.as_str(), |f| f.value())
                    .trim()
                    .to_owned();
            if val.is_empty() {
                if dt.date_id.is_some() {
                    self.date_errors.insert(dt.slot, shared::date_invalid(EN));
                    return Err(Box::default());
                }
                continue;
            }
            if !valid_person_date(&val) {
                self.date_errors.insert(dt.slot, shared::date_invalid(EN));
                return Err(Box::default());
            }
            let label =
                e.ui.fields
                    .get(&format!("dt_{}_label", dt.slot))
                    .map_or(dt.label.as_str(), |f| f.value())
                    .trim()
                    .to_owned();
            let mut item = Map::new();
            if let Some(id) = &dt.date_id {
                item.insert("date_id".to_owned(), Value::String(id.clone()));
            }
            item.insert("kind".to_owned(), Value::String(dt.kind.clone()));
            item.insert("date".to_owned(), Value::String(val));
            if !label.is_empty() {
                item.insert("label".to_owned(), Value::String(label));
            }
            dates.push(Value::Object(item));
        }

        let create = self.editing.is_none();
        let person_id = self
            .editing
            .clone()
            .unwrap_or_else(|| mint_uuid_v7(e.door.now_ms()));
        if !create && self.expected_rev.is_none() {
            return Err(Box::new(Outcome::refuse(&shared::read_failed(EN))));
        }
        let mut payload = Map::new();
        payload.insert("create".to_owned(), Value::Bool(create));
        payload.insert("id".to_owned(), Value::String(person_id));
        payload.insert("title".to_owned(), Value::String(name));
        if let Some(expected_rev) = self.expected_rev {
            payload.insert("expected_rev".to_owned(), Value::from(expected_rev));
        }
        for (field, key) in [
            ("prefix", "prefix"),
            ("middle", "middle"),
            ("suffix", "suffix"),
            ("role", "role"),
            ("department", "department"),
            ("org", "org"),
            ("nickname", "nickname"),
            ("met", "met"),
            ("notes", "notes"),
        ] {
            let value = e.ui.fields.get(field).map_or("", |f| f.value()).trim();
            payload.insert(
                key.to_owned(),
                if value.is_empty() {
                    Value::Null
                } else {
                    Value::String(value.to_owned())
                },
            );
        }
        payload.insert("cadence_days".to_owned(), cadence);
        payload.insert("mentions".to_owned(), e.ui.fields.pins_of(&PROSE));
        payload.insert("contacts".to_owned(), Value::Array(contacts));
        payload.insert("dates".to_owned(), Value::Array(dates));
        let act = Act::new("person.save", Value::Object(payload));
        let done = match e.door.act(&act) {
            Ok(done) => done,
            Err(refused) => return Err(Box::new(Outcome::refuse(&refused.0))),
        };
        Ok(done)
    }

    fn persist_draft(&mut self, e: &Event<'_>) {
        if self.editing.is_some() {
            return;
        }
        let Some(key) = draft_key(e.door) else {
            return;
        };
        let mut fields = Map::new();
        for name in [
            "name",
            "prefix",
            "middle",
            "suffix",
            "role",
            "department",
            "org",
            "nickname",
            "met",
            "notes",
            "cadence",
        ] {
            let val = e.ui.fields.get(name).map_or("", |f| f.value());
            if !val.is_empty() {
                fields.insert(name.to_owned(), Value::String(val.to_owned()));
            }
        }
        if fields.is_empty() {
            self.clear_draft(e.door);
            return;
        }
        fields.insert("route".to_owned(), Value::String(NEW_PERSON.to_owned()));
        let record = json!({
            "v": 1,
            "kind": "person",
            "fields": fields,
            "saved_at": e.door.now_ms(),
        });
        if e.door.device_put(&key, &record.to_string()).is_ok() {
            self.drafted = !fields.is_empty();
        }
    }

    fn clear_draft(&mut self, door: &dyn Door) {
        if self.editing.is_some() {
            return;
        }
        if let Some(key) = draft_key(door) {
            let _ = door.device_delete(&key);
        }
        self.drafted = false;
    }
}

impl RoomScreen for PersonForm {
    fn key(&self) -> String {
        match &self.editing {
            Some(id) => format!("person/{id}/edit"),
            None => NEW_PERSON.to_owned(),
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        self.load_initial(b);
        let title = if self.editing.is_some() {
            words::edit_person_title(EN)
        } else {
            words::new_person_title(EN)
        };

        if !self.initialized {
            return room(wire::RoomKind::Sheet, &self.key())
                .title(&title)
                .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                .build();
        }

        let mut name_field = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "name",
            &words::field_name(EN),
            wire::RoomTextKind::Line,
            "",
            MAX_NAME_CHARS,
        )
        .required();
        if !self.name_error.is_empty() {
            name_field = name_field.error(&self.name_error);
        }

        for name in TOP_FIELDS {
            if b.ui
                .fields
                .get(name)
                .is_some_and(|f| !f.value().trim().is_empty())
            {
                self.top.insert(name.to_owned());
            }
        }
        let text = |b: &mut Build<'_>, name: &str, label: String, max: usize| {
            let sheet = super::mention::take(b, name);
            form::text(
                &mut b.sel,
                &mut b.ui.fields,
                name,
                &label,
                wire::RoomTextKind::Line,
                "",
                max,
            )
            .mentions(sheet)
            .build()
        };
        let top_label = |name: &str| match name {
            "role" => words::field_role(EN),
            "org" => words::field_org(EN),
            "nickname" => words::field_nickname(EN),
            _ => words::field_met(EN),
        };
        let mut fields = vec![name_field.build()];
        for name in TOP_FIELDS {
            if self.top.contains(name) {
                fields.push(text(b, name, top_label(name), MAX_META_CHARS));
            }
        }
        let lead = fields.len();

        let current = b.ui.fields.get_or("cadence", "").value().trim().to_owned();
        let mut every: Vec<String> = CADENCE_CHOICES.iter().map(ToString::to_string).collect();
        if !current.is_empty() && !every.contains(&current) {
            every.push(current.clone());
        }
        let mut options = vec![blocks::option(
            CADENCE_NEVER,
            &words::cadence_never(EN),
            current.is_empty(),
        )];
        options.extend(every.iter().map(|days| {
            let n = days.parse::<u64>().unwrap_or_default();
            blocks::option(days, &cadence_words(n), *days == current)
        }));
        fields.push(
            form::choice(
                &mut b.sel,
                "cadence_every",
                &words::field_cadence(EN),
                wire::RoomChoiceStyle::Menu,
                options,
            )
            .build(),
        );
        fields
            .push(form::disclosure(&mut b.sel, "more", &words::field_more(EN), self.more).build());
        if self.more {
            let hint = words::field_add_value(EN);
            let rows: [(&str, String, usize); 9] = [
                ("org", top_label("org"), MAX_META_CHARS),
                ("role", top_label("role"), MAX_META_CHARS),
                ("department", words::field_department(EN), MAX_META_CHARS),
                ("notes", words::field_notes(EN), MAX_PERSON_NOTES_CHARS),
                ("nickname", top_label("nickname"), MAX_META_CHARS),
                ("prefix", words::field_prefix(EN), MAX_META_CHARS),
                ("middle", words::field_middle(EN), MAX_META_CHARS),
                ("suffix", words::field_suffix(EN), MAX_META_CHARS),
                ("met", top_label("met"), MAX_META_CHARS),
            ];
            for (name, label, max) in rows {
                if self.top.contains(name) {
                    continue;
                }
                let sheet = super::mention::take(b, name);
                let kind = if name == "notes" {
                    wire::RoomTextKind::Paragraph
                } else {
                    wire::RoomTextKind::Line
                };
                fields.push(
                    form::text(&mut b.sel, &mut b.ui.fields, name, &label, kind, "", max)
                        .mentions(sheet)
                        .row(&hint)
                        .build(),
                );
            }
        }

        let mut contact_groups = Vec::new();
        for cp in &self.contacts {
            let slot = cp.slot;
            let label_now =
                b.ui.fields
                    .get_or(&format!("cp_{slot}_label"), &cp.label)
                    .value()
                    .to_owned();
            let mut labels: Vec<String> = CONTACT_LABELS.iter().map(ToString::to_string).collect();
            if !label_now.is_empty() && !labels.contains(&label_now) {
                labels.push(label_now.clone());
            }
            let label_field = form::choice(
                &mut b.sel,
                &format!("cp_{slot}_label"),
                &words::field_contact_label(EN),
                wire::RoomChoiceStyle::Link,
                {
                    let value_now =
                        b.ui.fields
                            .get(&format!("cp_{slot}_val"))
                            .map_or(cp.value.as_str(), |f| f.value())
                            .to_owned();
                    let mut options = Vec::new();
                    if label_now.is_empty() {
                        options.push(blocks::option(
                            "",
                            &contact_kind_label(contact_kind_of(&value_now)),
                            true,
                        ));
                    }
                    options.extend(labels.iter().map(|label| {
                        blocks::option(label, &contact_label_words(label), *label == label_now)
                    }));
                    options
                },
            )
            .build();
            let val_field = form::text(
                &mut b.sel,
                &mut b.ui.fields,
                &format!("cp_{slot}_val"),
                &words::field_contact_value(EN),
                wire::RoomTextKind::Line,
                &cp.value,
                MAX_VALUE_CHARS,
            );
            let val_field = val_field.hint(&words::field_contact_value(EN));
            let val_field = if let Some(err) = self.contact_errors.get(&slot) {
                val_field.error(err)
            } else {
                val_field
            }
            .build();
            contact_groups.push(form::row_group(
                &format!("repeat/cp/{slot}"),
                vec![label_field, val_field],
                Handler::Tag(format!("cp:rm:{slot}")),
                &mut b.sel,
            ));
        }

        let mut date_groups = Vec::new();
        for dt in &self.dates {
            let slot = dt.slot;
            let kind_opts = centraid_vault::lookups::PersonDateKind::CODES
                .into_iter()
                .map(|k| blocks::option(k, &date_kind_label(k), dt.kind == k))
                .collect();
            let kind_field = form::choice(
                &mut b.sel,
                &format!("dt_{slot}_kind"),
                &words::field_date_kind(EN),
                wire::RoomChoiceStyle::Link,
                kind_opts,
            )
            .build();
            let date_field_name = format!("dt_{slot}_val");
            let date_value =
                b.ui.fields
                    .get_or(&date_field_name, &dt.date)
                    .value()
                    .to_owned();
            let yearless = dt.yearless;
            let yearless_field = form::toggle(
                &mut b.sel,
                &format!("dt_{slot}_yearless"),
                &words::field_yearless(EN),
                yearless,
            )
            .build();
            let val_field = if yearless {
                form::text(
                    &mut b.sel,
                    &mut b.ui.fields,
                    &date_field_name,
                    &words::field_month_day(EN),
                    wire::RoomTextKind::Line,
                    &date_value,
                    32,
                )
                .hint(&words::yearless_date_hint(EN))
            } else {
                form::moment(
                    &mut b.sel,
                    b.door.hour_cycle(),
                    &date_field_name,
                    &words::field_date_value(EN),
                    wire::RoomMoment {
                        kind: wire::RoomMomentKind::Day as i32,
                        value: date_value.clone(),
                        display: if date_value.is_empty() {
                            String::new()
                        } else {
                            crate::kit::civil::short_day(EN, &date_value)
                        },
                        ..wire::RoomMoment::default()
                    },
                )
            };
            let val_field = if let Some(err) = self.date_errors.get(&slot) {
                val_field.error(err)
            } else {
                val_field
            }
            .build();
            let mut group = vec![kind_field, val_field, yearless_field];
            if dt.kind == "other" {
                group.push(
                    form::text(
                        &mut b.sel,
                        &mut b.ui.fields,
                        &format!("dt_{slot}_label"),
                        &words::field_date_label(EN),
                        wire::RoomTextKind::Line,
                        &dt.label,
                        MAX_META_CHARS,
                    )
                    .build(),
                );
            }
            date_groups.push(form::row_group(
                &format!("repeat/dt/{slot}"),
                group,
                Handler::Tag(format!("dt:rm:{slot}")),
                &mut b.sel,
            ));
        }

        let repeats = vec![
            form::repeat(
                &mut b.sel,
                "repeat/contacts",
                "",
                contact_groups,
                &words::add_contact(EN),
                Handler::Tag("cp:add".to_owned()),
            ),
            form::repeat(
                &mut b.sel,
                "repeat/dates",
                "",
                date_groups,
                &words::add_date(EN),
                Handler::Tag("dt:add".to_owned()),
            ),
        ];

        let save_enabled = (self.editing.is_none() || self.expected_rev.is_some())
            && b.ui
                .fields
                .get("name")
                .is_some_and(|f| !f.value().trim().is_empty());
        let dirty = self.is_dirty(&b.ui.fields);
        let explicit = form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_save(EN),
                save: Handler::Tag("save".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Tag("cancel".to_owned()),
                save_enabled: save_enabled && (self.editing.is_none() || dirty),
                dirty,
                drafted: self.drafted,
            },
        );
        let form_block = form::lead(form::form(fields, repeats, Save::Explicit(explicit)), lead);

        room(wire::RoomKind::Editor, &self.key())
            .title(&title)
            .ready(vec![form_block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if super::mention::pick_any(&mut e.ui.fields, &PROSE, tag).is_some() {
            self.persist_draft(e);
            return Outcome::default();
        }
        match tag {
            "cp:add" => {
                let slot = self.next_slot;
                self.next_slot += 1;
                self.contacts.push(ContactDraft {
                    slot,
                    point_id: None,
                    value: String::new(),
                    label: CONTACT_LABELS[0].to_owned(),
                });
                e.ui.fields
                    .get_or(&format!("cp_{slot}_label"), CONTACT_LABELS[0]);
                return Outcome::default();
            }
            "dt:add" => {
                let slot = self.next_slot;
                self.next_slot += 1;
                self.dates.push(DateDraft {
                    slot,
                    date_id: None,
                    kind: "birthday".to_owned(),
                    date: String::new(),
                    yearless: false,
                    label: String::new(),
                });
                return Outcome::default();
            }
            "cancel" => {
                self.clear_draft(e.door);
                return Outcome::pop();
            }
            "save" => {
                let done = match self.commit(e) {
                    Ok(done) => done,
                    Err(outcome) => return *outcome,
                };
                self.clear_draft(e.door);
                return Outcome {
                    nav: super::screen::Nav::Pop,
                    status: Some(Status {
                        sentence: if self.editing.is_none() {
                            words::person_added(EN)
                        } else {
                            words::person_saved(EN)
                        },
                        undo: done.undo,
                        refused: false,
                        seq: 0,
                    }),
                    effect: None,
                };
            }
            _ => {}
        }

        if let Some(slot_str) = tag.strip_prefix("cp:rm:")
            && let Ok(slot) = slot_str.parse::<usize>()
        {
            if let Some(pos) = self.contacts.iter().position(|c| c.slot == slot) {
                self.contacts.remove(pos);
                self.contact_errors.remove(&slot);
            }
            return Outcome::default();
        }
        if let Some(slot_str) = tag.strip_prefix("dt:rm:")
            && let Ok(slot) = slot_str.parse::<usize>()
        {
            if let Some(pos) = self.dates.iter().position(|d| d.slot == slot) {
                self.dates.remove(pos);
                self.date_errors.remove(&slot);
            }
            return Outcome::default();
        }

        if let Input::Option(choice) = input {
            if tag == "cadence_every" {
                let days = if choice == CADENCE_NEVER {
                    ""
                } else {
                    choice.as_str()
                };
                if let Some(field) = e.ui.fields.get_mut("cadence") {
                    field.set(days);
                } else {
                    e.ui.fields.get_or("cadence", days);
                }
                self.persist_draft(e);
            }
            if let Some(rest) = tag.strip_prefix("cp_")
                && let Some(slot_str) = rest.strip_suffix("_label")
                && let Ok(slot) = slot_str.parse::<usize>()
                && let Some(cp) = self.contacts.iter_mut().find(|c| c.slot == slot)
            {
                cp.label.clone_from(choice);
                if let Some(field) = e.ui.fields.get_mut(tag) {
                    field.set(choice);
                } else {
                    e.ui.fields.get_or(tag, choice);
                }
                self.persist_draft(e);
            }
            if let Some(rest) = tag.strip_prefix("dt_")
                && let Some(slot_str) = rest.strip_suffix("_kind")
                && let Ok(slot) = slot_str.parse::<usize>()
                && let Some(dt) = self.dates.iter_mut().find(|d| d.slot == slot)
            {
                dt.kind.clone_from(choice);
            }
            return Outcome::default();
        }

        if let Input::Flag(flag) = input {
            if tag == "more" {
                self.more = *flag;
                return Outcome::default();
            }
            let yearless = flag;
            if let Some(rest) = tag.strip_prefix("dt_")
                && let Some(slot_str) = rest.strip_suffix("_yearless")
                && let Ok(slot) = slot_str.parse::<usize>()
                && let Some(date) = self.dates.iter_mut().find(|date| date.slot == slot)
            {
                let field_name = format!("dt_{slot}_val");
                let current =
                    e.ui.fields
                        .get(&field_name)
                        .map_or(date.date.as_str(), |field| field.value())
                        .to_owned();
                date.date = if *yearless {
                    current
                        .get(5..)
                        .filter(|suffix| current.len() == 10 && suffix.contains('-'))
                        .map_or_else(
                            || {
                                current
                                    .strip_prefix("--")
                                    .map_or(String::new(), |md| format!("--{md}"))
                            },
                            |month_day| format!("--{month_day}"),
                        )
                } else {
                    String::new()
                };
                date.yearless = *yearless;
                self.date_errors.remove(&slot);
                if let Some(field) = e.ui.fields.get_mut(&field_name) {
                    field.set(&date.date);
                }
                self.persist_draft(e);
            }
            return Outcome::default();
        }

        if let Some(value) = match input {
            Input::Text(value) | Input::Moment(value) => Some(value.as_str()),
            _ => None,
        } {
            if let Some(rest) = tag.strip_prefix("dt_")
                && let Some(slot_str) = rest.strip_suffix("_val")
                && let Ok(slot) = slot_str.parse::<usize>()
            {
                if value.is_empty() || valid_person_date(value) {
                    self.date_errors.remove(&slot);
                } else {
                    self.date_errors.insert(slot, shared::date_invalid(EN));
                }
                if let Some(date) = self.dates.iter_mut().find(|date| date.slot == slot) {
                    date.date.clear();
                    date.date.push_str(value);
                    date.yearless = value.starts_with("--");
                }
            }
            if tag == "name" {
                self.name_error.clear();
            }
            if let Some(field) = e.ui.fields.get_mut(tag) {
                field.set(value);
            }
            self.persist_draft(e);
        }
        Outcome::default()
    }
}

struct MergePick {
    id: String,
    loaded: usize,
}

impl RoomScreen for MergePick {
    fn key(&self) -> String {
        format!("person/{}/merge", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let from_name = b
            .run(&reads::BY_ID, &Args::new().text("id", &self.id))
            .ok()
            .and_then(|a| a.rows.into_iter().next())
            .map_or_else(|| words::title(EN), |p| p.title);
        let mut people = match b.reload(&reads::LIST, &Args::new(), self.loaded) {
            Ok(a) => a,
            Err(refused) => {
                return room(wire::RoomKind::Sheet, &self.key())
                    .title(&words::merge_title(EN))
                    .back(&mut b.sel, &from_name)
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        people.rows.retain(|p| p.id != self.id);
        let blocks_out = if people.rows.is_empty() {
            vec![blocks::empty(
                glyph("Users", ""),
                &words::merge_empty_title(EN),
                &words::merge_empty_body(EN),
                None,
            )]
        } else {
            let rows: Vec<wire::RoomBlock> = people
                .rows
                .iter()
                .map(|p| {
                    blocks::row(
                        &mut b.sel,
                        &format!("merge/{}", p.id),
                        &p.title,
                        Handler::Open(format!("person/{}/merge/{}", self.id, p.id)),
                    )
                    .meta(&summary_meta(p, false))
                    .into_block()
                })
                .collect();
            let heading = fill(&words::merge_pick_heading(EN), &[("name", &from_name)]);
            let mut section =
                blocks::section(&mut b.sel, "section/candidates", &heading).blocks(rows);
            if people.next.is_some() {
                section = section.next_page(&mut b.sel, "section/candidates/next");
            }
            vec![section.into_block()]
        };
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::merge_title(EN))
            .back(&mut b.sel, &from_name)
            .ready(blocks_out)
            .build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag == "next:section/candidates" {
            self.loaded = self.loaded.saturating_add(reads::LIST.decl.bound);
        }
        Outcome::default()
    }
}

struct MergeConfirm {
    from: String,
    into: String,
}

impl RoomScreen for MergeConfirm {
    fn key(&self) -> String {
        format!("person/{}/merge/{}", self.from, self.into)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let from_name = b
            .run(&reads::BY_ID, &Args::new().text("id", &self.from))
            .ok()
            .and_then(|a| a.rows.into_iter().next())
            .map_or_else(|| shared::trash_untitled(EN), |p| p.title);
        let into_name = b
            .run(&reads::BY_ID, &Args::new().text("id", &self.into))
            .ok()
            .and_then(|a| a.rows.into_iter().next())
            .map_or_else(|| shared::trash_untitled(EN), |p| p.title);
        let title = fill(
            &words::merge_confirm_title(EN),
            &[("from", &from_name), ("into", &into_name)],
        );
        let body = fill(
            &words::merge_confirm_body(EN),
            &[("from", &from_name), ("into", &into_name)],
        );
        let confirm = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Outlined,
                title: &title,
                body: &body,
                warning: "",
                confirm_label: &words::merge_confirm_action(EN),
                confirm: Handler::Tag("merge:confirm".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
            },
        );
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::merge_title(EN))
            .ready(vec![confirm])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag == "merge:confirm" {
            let act = Act::new(
                "person.merge",
                json!({ "from": &self.from, "into": &self.into }),
            );
            return match e.door.act(&act) {
                Ok(_) => Outcome::replace(&format!("person/{}", self.into)),
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        Outcome::default()
    }
}

struct TrashPersonConfirm {
    id: String,
}

impl RoomScreen for TrashPersonConfirm {
    fn key(&self) -> String {
        format!("person/{}/trash-confirm", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let name = b
            .run(&reads::BY_ID, &Args::new().text("id", &self.id))
            .ok()
            .and_then(|a| a.rows.into_iter().next())
            .map_or_else(|| shared::trash_untitled(EN), |p| p.title);
        let held = b
            .run(&reads::TOUCHES_HELD, &Args::new().text("person", &self.id))
            .ok()
            .and_then(|a| a.rows.into_iter().next())
            .map_or(0, |h| h.count);
        let count = u64::try_from(held.max(0)).unwrap_or(0);
        let title = fill(&words::trash_person_title(EN), &[("name", &name)]);
        let body = fill(&words::trash_person_body(EN, count), &[("name", &name)]);
        let confirm = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Outlined,
                title: &title,
                body: &body,
                warning: "",
                confirm_label: &shared::trash_move(EN),
                confirm: Handler::Tag("trash:confirm".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
            },
        );
        room(wire::RoomKind::Sheet, &self.key())
            .title(&shared::trash_move(EN))
            .ready(vec![confirm])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag == "trash:confirm" {
            let act = Act::new("entity.trash", json!({ "ids": [&self.id] })).then_back();
            return match e.door.act(&act) {
                Ok(done) => Outcome {
                    nav: super::screen::Nav::Replace(PEOPLE.to_owned()),
                    ..Outcome::done(&done.sentence, done.undo)
                },
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        Outcome::default()
    }
}

struct ListsPage {
    loaded: usize,
}

impl Default for ListsPage {
    fn default() -> Self {
        Self { loaded: 50 }
    }
}

impl RoomScreen for ListsPage {
    fn key(&self) -> String {
        LISTS.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let mut frame = room(wire::RoomKind::PushedPage, LISTS)
            .title(&words::lists_title(EN))
            .back(&mut b.sel, &words::title(EN))
            .key(
                &mut b.sel,
                "key/add",
                wire::RoomKeyRole::Add,
                "Plus",
                &words::new_list(EN),
                Handler::Open(NEW_LIST.to_owned()),
            );

        let answer = match b.reload(&reads::LISTS, &Args::new(), self.loaded) {
            Ok(a) => a,
            Err(refused) => {
                return frame
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };

        let blocks_out = if answer.rows.is_empty() {
            vec![blocks::empty(
                glyph("User", ""),
                &words::empty_lists_title(EN),
                &words::empty_lists_body(EN),
                None,
            )]
        } else {
            let mut rows = Vec::with_capacity(answer.rows.len());
            for list in &answer.rows {
                let count = b
                    .run(
                        &reads::LIST_MEMBER_COUNT,
                        &Args::new().text("list", &list.id),
                    )
                    .ok()
                    .and_then(|a| a.rows.into_iter().next())
                    .map_or(0, |c| c.0);
                let n = u64::try_from(count.max(0)).unwrap_or(0);
                let mut del = blocks::menu_item(
                    &mut b.sel,
                    &format!("list/{}/trash", list.id),
                    &words::menu_delete_list(EN),
                    Handler::Act(Act::new("entity.trash", json!({ "ids": [list.id] }))),
                );
                del.destructive = true;
                let menu = blocks::menu(
                    &format!("list/{}/menu", list.id),
                    vec![blocks::menu_section(
                        "",
                        vec![
                            blocks::menu_item(
                                &mut b.sel,
                                &format!("list/{}/open", list.id),
                                &shared::kit_open(EN),
                                Handler::Open(format!("people/list/{}", list.id)),
                            ),
                            blocks::menu_item(
                                &mut b.sel,
                                &format!("list/{}/rename", list.id),
                                &words::menu_rename(EN),
                                Handler::Open(format!("people/list/{}/rename", list.id)),
                            ),
                            del,
                        ],
                    )],
                    &mut b.sel,
                );
                // Lists never take their members on delete (N12).
                let row = blocks::row(
                    &mut b.sel,
                    &format!("row/{}", list.id),
                    &list.title,
                    Handler::Open(format!("people/list/{}", list.id)),
                )
                .meta(&words::people_count(EN, n))
                .mark(blocks::glyph_mark("List", "people"))
                .chevron()
                .menu(menu)
                .swipe(
                    &mut b.sel,
                    &format!("row/{}/trash", list.id),
                    &shared::trash_move(EN),
                    Handler::Act(Act::new("entity.trash", json!({ "ids": [list.id] }))),
                );
                rows.push(row.into_block());
            }
            let mut sec =
                blocks::section(&mut b.sel, "section/lists", &words::lists_title(EN)).blocks(rows);
            if answer.next.is_some() {
                sec = sec.next_page(&mut b.sel, "section/lists/next");
            }
            vec![sec.into_block()]
        };

        frame = frame.ready(blocks_out);
        frame.build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = super::export::handle(e, tag, input) {
            return outcome;
        }
        if let Some(outcome) = handle_more_or_nav(e, tag) {
            return outcome;
        }
        if tag == "next:section/lists" {
            self.loaded = self.loaded.saturating_add(50);
        }
        Outcome::default()
    }
}

#[derive(Default)]
struct NewListForm {
    renaming: Option<String>,
    was_title: String,
    loaded: bool,
    dirty: bool,
    drafted: bool,
    error: String,
}

impl RoomScreen for NewListForm {
    fn key(&self) -> String {
        match &self.renaming {
            Some(id) => format!("people/list/{id}/rename"),
            None => NEW_LIST.to_owned(),
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if !self.loaded
            && let Some(id) = self.renaming.clone()
        {
            match b.run(&reads::LIST_BY_ID, &Args::new().text("id", &id)) {
                Ok(answer) => {
                    self.loaded = true;
                    if let Some(list) = answer.rows.into_iter().next() {
                        b.ui.fields.get_or("title", &list.title);
                        self.was_title = list.title;
                    }
                }
                Err(refused) => {
                    return room(wire::RoomKind::Sheet, &self.key())
                        .title(&words::rename_list_title(EN))
                        .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                        .build();
                }
            }
        }
        if !self.loaded {
            self.loaded = true;
            if let Some(key) = draft_key_for(b.door, "list")
                && let Some(raw) = b.door.device_get(&key)
                && let Ok(value) = serde_json::from_str::<Value>(&raw)
                && value.get("v").and_then(Value::as_i64) == Some(1)
                && value.get("kind").and_then(Value::as_str) == Some("list")
                && let Some(fields) = value.get("fields").and_then(Value::as_object)
                && let Some(title) = fields.get("title").and_then(Value::as_str)
                && !title.trim().is_empty()
            {
                b.ui.fields.get_or("title", title);
                self.dirty = true;
                self.drafted = true;
            }
        }
        let mut field = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "title",
            &words::field_list_name(EN),
            wire::RoomTextKind::Line,
            "",
            MAX_NAME_CHARS,
        )
        .required();
        if !self.error.is_empty() {
            field = field.error(&self.error);
        }
        let save_enabled = b.ui.fields.get("title").is_some_and(|f| {
            let title = f.value().trim();
            !title.is_empty() && title != self.was_title
        });
        let explicit = form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_save(EN),
                save: Handler::Tag("save".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Tag("cancel".to_owned()),
                save_enabled,
                dirty: self.dirty,
                drafted: self.drafted,
            },
        );
        let form_block = form::form(vec![field.build()], Vec::new(), Save::Explicit(explicit));
        let title = if self.renaming.is_some() {
            words::rename_list_title(EN)
        } else {
            words::new_list_title(EN)
        };
        let mut content = vec![form_block];
        if self.renaming.is_some() {
            content.push(
                blocks::row(
                    &mut b.sel,
                    "list/trash",
                    &shared::trash_move(EN),
                    Handler::Tag("trash_list".to_owned()),
                )
                .mark(blocks::glyph_mark("Trash", ""))
                .into_block(),
            );
        }
        room(wire::RoomKind::Sheet, &self.key())
            .title(&title)
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if tag == "trash_list"
            && let Some(id) = &self.renaming
        {
            let act = Act::new("entity.trash", json!({ "ids": [id] })).then_back();
            return match e.door.act(&act) {
                Ok(done) => Outcome {
                    nav: super::screen::Nav::Replace(LISTS.to_owned()),
                    ..Outcome::done(&done.sentence, done.undo)
                },
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        if tag == "cancel" && self.renaming.is_some() {
            return Outcome::pop();
        }
        if tag == "cancel" {
            if let Some(key) = draft_key_for(e.door, "list") {
                let _ = e.door.device_delete(&key);
            }
            return Outcome::pop();
        }
        if tag == "title" && self.renaming.is_some() {
            self.dirty = true;
            self.error.clear();
            if let (Input::Text(text), Some(field)) = (input, e.ui.fields.get_mut("title")) {
                field.set(text);
            }
            return Outcome::default();
        }
        if tag == "title" {
            self.dirty = true;
            self.error.clear();
            let title = match input {
                Input::Text(text) => text.trim().to_owned(),
                _ => return Outcome::default(),
            };
            let Some(key) = draft_key_for(e.door, "list") else {
                return Outcome::default();
            };
            if title.is_empty() {
                let _ = e.door.device_delete(&key);
                self.drafted = false;
            } else {
                let record = json!({
                    "v": 1,
                    "kind": "list",
                    "fields": {"route": NEW_LIST, "title": title},
                    "saved_at": e.door.now_ms(),
                });
                self.drafted = e.door.device_put(&key, &record.to_string()).is_ok();
            }
            return Outcome::default();
        }
        if tag == "save" {
            let title =
                e.ui.fields
                    .get("title")
                    .map_or("", |f| f.value())
                    .trim()
                    .to_owned();
            if title.is_empty() {
                self.error = words::field_name_required(EN);
                return Outcome::default();
            }
            if let Some(id) = &self.renaming {
                return match e.door.act(&Act::new(
                    "entity.retitle",
                    json!({ "id": id, "title": title }),
                )) {
                    Ok(done) => Outcome {
                        nav: super::screen::Nav::Pop,
                        status: Some(super::screen::Status {
                            sentence: words::list_renamed(EN),
                            undo: done.undo,
                            refused: false,
                            seq: 0,
                        }),
                        ..Outcome::default()
                    },
                    Err(refused) => Outcome::refuse(&refused.0),
                };
            }
            let act = Act::new(
                "container.create",
                json!({
                    "kind": "list",
                    "title": title,
                }),
            );
            return match e.door.act(&act) {
                Ok(done) => {
                    if let Some(key) = draft_key_for(e.door, "list") {
                        let _ = e.door.device_delete(&key);
                    }
                    Outcome {
                        nav: super::screen::Nav::Pop,
                        status: Some(super::screen::Status {
                            sentence: words::list_saved(EN),
                            undo: done.undo,
                            refused: false,
                            seq: 0,
                        }),
                        ..Outcome::default()
                    }
                }
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        Outcome::default()
    }
}

struct ListDetail {
    id: String,
    loaded: usize,
}

impl RoomScreen for ListDetail {
    fn key(&self) -> String {
        format!("people/list/{}", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let list = match b.run(&reads::LIST_BY_ID, &Args::new().text("id", &self.id)) {
            Ok(a) => a.rows.into_iter().next(),
            Err(refused) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::lists_title(EN))
                    .back(&mut b.sel, &words::lists_title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let Some(list) = list else {
            return room(wire::RoomKind::PushedPage, &self.key())
                .title(&words::lists_title(EN))
                .back(&mut b.sel, &words::lists_title(EN))
                .ready(vec![blocks::empty(
                    glyph("List", ""),
                    &words::list_not_found(EN),
                    "",
                    None,
                )])
                .build();
        };

        let members = match b.reload(
            &reads::LIST_MEMBERS,
            &Args::new().text("list", &self.id),
            self.loaded,
        ) {
            Ok(a) => a,
            Err(refused) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&list.title)
                    .back(&mut b.sel, &words::lists_title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };

        let mut trash_list = blocks::menu_item(
            &mut b.sel,
            "menu/trash_list",
            &words::menu_delete_list(EN),
            Handler::Tag("trash_list".to_owned()),
        );
        trash_list.destructive = true;
        let overflow = blocks::menu(
            "menu/more",
            vec![blocks::menu_section(
                "",
                vec![
                    blocks::menu_item(
                        &mut b.sel,
                        "menu/add_member",
                        &words::menu_add_member(EN),
                        Handler::Open(format!("people/list/{}/add", self.id)),
                    ),
                    blocks::menu_item(
                        &mut b.sel,
                        "menu/rename",
                        &words::menu_rename(EN),
                        Handler::Open(format!("people/list/{}/rename", self.id)),
                    ),
                    trash_list,
                ],
            )],
            &mut b.sel,
        );

        let blocks_out = if members.rows.is_empty() {
            let add = blocks::action(
                &mut b.sel,
                "empty/add",
                &words::menu_add_member(EN),
                "Plus",
                Handler::Open(format!("people/list/{}/add", self.id)),
            );
            vec![blocks::empty(
                glyph("Users", ""),
                &words::empty_list_members_title(EN),
                &words::empty_list_members_body(EN),
                Some(add),
            )]
        } else {
            let rows: Vec<wire::RoomBlock> = members
                .rows
                .iter()
                .map(|p| {
                    let remove_act = Act::new(
                        "edge.remove",
                        json!({ "from": &self.id, "rel": "contains", "to": &p.id }),
                    );
                    let mut rm_item = blocks::menu_item(
                        &mut b.sel,
                        &format!("row/{}/remove", p.id),
                        &words::menu_remove_member(EN),
                        Handler::Act(remove_act.clone()),
                    );
                    rm_item.destructive = true;
                    let menu = blocks::menu(
                        &format!("row/{}/menu", p.id),
                        vec![blocks::menu_section("", vec![rm_item])],
                        &mut b.sel,
                    );
                    let mut row = blocks::row(
                        &mut b.sel,
                        &format!("row/{}", p.id),
                        &p.title,
                        Handler::Open(format!("person/{}", p.id)),
                    )
                    .menu(menu)
                    .swipe(
                        &mut b.sel,
                        &format!("row/{}/swipe", p.id),
                        &words::menu_remove_member(EN),
                        Handler::Act(remove_act),
                    );
                    let meta = summary_meta(p, false);
                    if !meta.is_empty() {
                        row = row.meta(&meta);
                    }
                    row.into_block()
                })
                .collect();
            let mut sec = blocks::section(&mut b.sel, "section/members", &list.title).blocks(rows);
            if members.next.is_some() {
                sec = sec.next_page(&mut b.sel, "section/members/next");
            }
            vec![sec.into_block()]
        };

        room(wire::RoomKind::PushedPage, &self.key())
            .title(&list.title)
            .back(&mut b.sel, &words::lists_title(EN))
            .menu_key(&mut b.sel, "key/more", &shared::menu_more(EN), overflow)
            .ready(blocks_out)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag == "next:section/members" {
            self.loaded = self.loaded.saturating_add(50);
            return Outcome::default();
        }
        if tag == "trash_list" {
            let act = Act::new("entity.trash", json!({ "ids": [&self.id] })).then_back();
            return match e.door.act(&act) {
                Ok(done) => Outcome {
                    nav: super::screen::Nav::Pop,
                    ..Outcome::done(&done.sentence, done.undo)
                },
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        Outcome::default()
    }
}

struct AddToList {
    id: String,
    loaded: usize,
}

impl RoomScreen for AddToList {
    fn key(&self) -> String {
        format!("people/list/{}/add", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let list_name = b
            .run(&reads::LIST_BY_ID, &Args::new().text("id", &self.id))
            .ok()
            .and_then(|a| a.rows.into_iter().next())
            .map_or_else(|| words::lists_title(EN), |l| l.title);
        let title = fill(&words::add_member_title(EN), &[("list", &list_name)]);

        let available = match b.reload(
            &reads::LIST_CANDIDATES,
            &Args::new().text("list", &self.id),
            self.loaded,
        ) {
            Ok(answer) => answer,
            Err(refused) => {
                return room(wire::RoomKind::Sheet, &self.key())
                    .title(&title)
                    .back(&mut b.sel, &list_name)
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let blocks_out = if available.rows.is_empty() {
            vec![blocks::empty(
                glyph("Users", ""),
                &words::add_member_empty(EN),
                "",
                None,
            )]
        } else {
            let rows: Vec<wire::RoomBlock> = available
                .rows
                .iter()
                .map(|p| {
                    blocks::row(
                        &mut b.sel,
                        &format!("pick/{}", p.id),
                        &p.title,
                        Handler::Tag(format!("add:{}", p.id)),
                    )
                    .into_block()
                })
                .collect();
            let mut section = blocks::section(&mut b.sel, "section/pick", &title).blocks(rows);
            if available.next.is_some() {
                section = section.next_page(&mut b.sel, "section/pick/next");
            }
            vec![section.into_block()]
        };
        room(wire::RoomKind::Sheet, &self.key())
            .title(&title)
            .back(&mut b.sel, &list_name)
            .ready(blocks_out)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag == "next:section/pick" {
            self.loaded = self
                .loaded
                .saturating_add(reads::LIST_CANDIDATES.decl.bound);
            return Outcome::default();
        }
        if let Some(person_id) = tag.strip_prefix("add:") {
            let act = Act::new(
                "edge.add",
                json!({ "from": &self.id, "rel": "contains", "to": person_id }),
            );
            return match e.door.act(&act) {
                Ok(done) if done.supersedes_undo => {
                    let mut outcome = Outcome::done(&words::member_added(EN), done.undo);
                    outcome.nav = super::screen::Nav::Pop;
                    outcome
                }
                Ok(_) => Outcome::pop(),
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        Outcome::default()
    }
}

struct PeopleTrash {
    loaded: usize,
}

impl Default for PeopleTrash {
    fn default() -> Self {
        Self { loaded: 50 }
    }
}

fn short_day(iso: &str) -> &str {
    iso.get(..10).unwrap_or(iso)
}

fn item_row(sel: &mut Sel, id: &str, title: &str, kind: &str, item_id: &str) -> blocks::Row {
    let route = if kind == "touch" {
        format!("{TOUCH}/{item_id}")
    } else {
        super::home::route_for_entity(kind, item_id)
    };
    blocks::row(sel, id, title, Handler::Open(route))
}

/// A person's avatar: their initials on the identity hue of their id, so a person keeps one colour.
pub(super) fn avatar(name: &str, id: &str) -> wire::RoomMark {
    blocks::initials_mark(&initials(name), centraid_design::identity_hue_key(id), true)
}

/// A person's avatar letters: the first letter of the first two words, `?` for none.
fn initials(name: &str) -> String {
    let letters: String = name
        .split_whitespace()
        .filter_map(|word| word.chars().find(|c| c.is_alphanumeric()))
        .take(2)
        .flat_map(char::to_uppercase)
        .collect();
    if letters.is_empty() {
        "?".to_owned()
    } else {
        letters
    }
}

/// `Wed 4 November` out of a stamp.
fn day_words(iso: &str) -> String {
    crate::kit::civil::day_month(EN, short_day(iso))
}

/// A stored person date as a member reads it, day and month: `14 August` for `--08-14` and for
/// `1990-08-14`, the stored text otherwise.
fn person_date(stored: &str) -> String {
    let rest = match stored.strip_prefix("--") {
        Some(rest) => rest,
        None => match stored.split_once('-') {
            Some((_, rest)) => rest,
            None => return stored.to_owned(),
        },
    };
    let Some((month, day)) = rest.split_once('-') else {
        return stored.to_owned();
    };
    let (Ok(month), Ok(day)) = (month.parse::<u32>(), day.parse::<u32>()) else {
        return stored.to_owned();
    };
    let name = crate::kit::civil::month_name(EN, month);
    if name.is_empty() {
        return stored.to_owned();
    }
    format!("{day} {name}")
}

impl RoomScreen for PeopleTrash {
    fn key(&self) -> String {
        TRASH.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let answer = match b.reload(&reads::TRASH, &Args::new(), self.loaded) {
            Ok(a) => a,
            Err(refused) => {
                return room(wire::RoomKind::PushedPage, TRASH)
                    .title(&shared::trash_title(EN))
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };

        let blocks_out = if answer.rows.is_empty() {
            vec![blocks::empty(
                glyph("Trash", ""),
                &shared::trash_empty_headline(EN),
                &shared::trash_empty_state_body(EN),
                None,
            )]
        } else {
            let rows: Vec<wire::RoomTrashRow> = answer
                .rows
                .iter()
                .map(|row| {
                    let meta = super::said::trash_line(EN, b.door, &row.purge_at);
                    let title = if row.title.is_empty() {
                        shared::trash_untitled(EN)
                    } else {
                        row.title.clone()
                    };
                    let mut drawn = blocks::trash_row(
                        &mut b.sel,
                        &format!("trash/{}", row.id),
                        &title,
                        &meta,
                        Handler::Act(Act::new("entity.restore", json!({ "ids": [row.id] }))),
                        Handler::Open(format!("people/trash/purge/{}", row.id)),
                    );
                    if row.kind == "list" {
                        drawn.mark = Some(blocks::glyph_mark("List", "people"));
                    }
                    drawn
                })
                .collect();
            let empty_action = blocks::destructive(
                &mut b.sel,
                "trash/empty",
                &shared::trash_empty_action(EN),
                "Trash",
                Handler::Open("people/trash/empty".to_owned()),
            );
            let mut trash =
                blocks::trash(blocks::glyph("User", "people"), rows, Some(empty_action));
            if answer.next.is_some() {
                trash.next_page_selector_id = b.sel.next_page("trash/next", "trash");
            }
            vec![blocks::trash_block(trash)]
        };

        room(wire::RoomKind::PushedPage, TRASH)
            .title(&shared::trash_title(EN))
            .back(&mut b.sel, &words::title(EN))
            .ready(blocks_out)
            .build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag == "next:trash" {
            self.loaded = self.loaded.saturating_add(50);
        }
        Outcome::default()
    }
}

struct PurgeConfirm {
    id: String,
}

impl RoomScreen for PurgeConfirm {
    fn key(&self) -> String {
        format!("people/trash/purge/{}", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let title = fill(
            &shared::trash_purge_title(EN),
            &[("noun", &shared::trash_noun_person(EN))],
        );
        let confirm = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Outlined,
                title: &title,
                body: &words::purge_person_body(EN),
                warning: "",
                confirm_label: &shared::trash_purge(EN),
                confirm: Handler::Tag("purge:yes".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
            },
        );
        room(wire::RoomKind::Sheet, &self.key())
            .title(&shared::trash_purge(EN))
            .ready(vec![confirm])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag == "purge:yes" {
            let act = Act::new("entity.purge", json!({ "id": &self.id }));
            return match e.door.act(&act) {
                Ok(_) => Outcome::pop(),
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        Outcome::default()
    }
}

struct EmptyTrashConfirm;

impl RoomScreen for EmptyTrashConfirm {
    fn key(&self) -> String {
        "people/trash/empty".to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let confirm = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Outlined,
                title: &shared::trash_empty_title(EN),
                body: &shared::trash_empty_body(EN),
                warning: "",
                confirm_label: &shared::trash_empty_action(EN),
                confirm: Handler::Tag("empty:yes".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
            },
        );
        room(wire::RoomKind::Sheet, &self.key())
            .title(&shared::trash_empty_action(EN))
            .ready(vec![confirm])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag == "empty:yes" {
            let act = Act::new(
                "entity.empty_trash",
                json!({ "kinds": ["person", "touch", "list"] }),
            );
            return match e.door.act(&act) {
                Ok(_) => Outcome::pop(),
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        Outcome::default()
    }
}

#[cfg(test)]
mod contact_kind_tests {
    use super::contact_kind_of;

    #[test]
    fn a_contact_points_type_is_read_from_its_value() {
        assert_eq!(contact_kind_of("ada@example.com"), "email");
        assert_eq!(contact_kind_of("+1 (555) 010-0100"), "phone");
        assert_eq!(contact_kind_of("https://ada.example"), "url");
        assert_eq!(contact_kind_of("www.ada.example"), "url");
        assert_eq!(contact_kind_of("12 Crescent Road London"), "address");
        assert_eq!(contact_kind_of("@ada"), "handle");
    }
}
