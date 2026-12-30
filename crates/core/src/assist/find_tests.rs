use std::collections::{BTreeMap, BTreeSet};

use centraid_assist::exec::{ActCall, Handle, ReadPlan, SlotValue};
use centraid_assist::state::SessionState;
use centraid_assist::turn::{QueryResult, VaultDoor as _};
use centraid_vault::time::FireZone;
use serde_json::{Value, json};

const ZONE: &str = "Asia/Kolkata";
const NOW: &str = "2026-10-28T05:00:00.000Z";

struct Vaulted {
    _dir: tempfile::TempDir,
    core: crate::Handle,
}

impl Vaulted {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let core = crate::Core::open(crate::CoreConfig::new(dir.path().join("vault.db")))
            .expect("core opens");
        core.with_vault(|vault| Ok(vault.found("Test", "Owner")?))
            .expect("founded");
        Self { _dir: dir, core }
    }

    fn made(&self, command: &str, input: Value) -> String {
        let key = format!("{command}{input}");
        self.core
            .command(command, &input, &key)
            .unwrap_or_else(|e| panic!("{command}: {e}"))
            .output["id"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }

    fn run(&self, query: &ReadPlan, state: &SessionState) -> QueryResult {
        let now = centraid_vault::clock::parse_iso_ms(NOW).unwrap();
        self.core
            .with_vault(|v| {
                Ok(v.read(|conn| Ok(super::query::run(conn, query, state, ZONE, false, now)))?)
            })
            .unwrap()
            .unwrap()
    }

    fn ask(&self, query: &ReadPlan) -> QueryResult {
        self.run(query, &SessionState::default())
    }
}

fn read(kind: &str, filters: &[(&str, &str)]) -> ReadPlan {
    ReadPlan {
        kind: kind.to_owned(),
        filters: filters
            .iter()
            .map(|(k, v)| ((*k).to_owned(), SlotValue::Text((*v).to_owned())))
            .collect(),
        ..Default::default()
    }
}

fn counted(mut query: ReadPlan, group: Option<&str>) -> ReadPlan {
    query.aggregate = Some("count".to_owned());
    query.group_by = group.map(str::to_owned);
    query
}

fn titles(result: &QueryResult) -> Vec<&str> {
    result.cards.iter().map(|c| c.title.as_str()).collect()
}

/// `HH:MM` in the member's zone, or empty for a whole day.
fn local_time(starts: &str) -> String {
    if starts.ends_with('Z') {
        let zone = FireZone::named(ZONE).unwrap();
        let ms = centraid_vault::clock::parse_iso_ms(starts).unwrap();
        let wall = zone.zoned_parts(ms);
        format!("{:02}:{:02}", wall.hour, wall.minute)
    } else {
        starts.get(11..16).unwrap_or_default().to_owned()
    }
}

fn a_calendar(vault: &Vaulted) {
    let standup = vault.made(
        "event.propose",
        json!({"title": "Standup", "starts": "2026-10-05T09:30", "ends": "2026-10-05T10:15",
               "timing": "floating", "rule": "FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR"}),
    );
    vault.made(
        "event.edit_occurrence",
        json!({"id": standup, "original_start": "2026-10-29T09:30", "action": "skip"}),
    );
    vault.made(
        "event.edit_occurrence",
        json!({"id": standup, "original_start": "2026-11-04T09:30", "action": "override",
               "starts": "2026-11-07T11:00", "ends": "2026-11-07T11:30"}),
    );
    vault.made(
        "event.propose",
        json!({"title": "Rent", "starts": "2026-09-24", "ends": "2026-09-24",
               "timing": "all-day", "rule": "FREQ=MONTHLY"}),
    );
    vault.made(
        "event.propose",
        json!({"title": "New York sync", "starts": "2026-10-19T13:00:00.000Z",
               "ends": "2026-10-19T14:00:00.000Z", "timing": "zoned",
               "zone": "America/New_York", "rule": "FREQ=WEEKLY"}),
    );
    vault.made(
        "event.propose",
        json!({"title": "Old class", "starts": "2026-10-19T07:00", "ends": "2026-10-19T08:00",
               "timing": "floating", "rule": "FREQ=DAILY;COUNT=3"}),
    );
    vault.made(
        "event.propose",
        json!({"title": "Dentist", "starts": "2026-10-28T17:30", "ends": "2026-10-28T18:15",
               "timing": "floating"}),
    );
}

/// The same calendar walked a day at a time, by hand.
fn by_hand(day: &str) -> BTreeSet<(String, String)> {
    let date: jiff::civil::Date = day.parse().unwrap();
    let weekday = date.weekday().to_monday_one_offset();
    let mut held = BTreeSet::new();
    let mut put = |title: &str, time: &str| {
        held.insert((title.to_owned(), time.to_owned()));
    };
    if weekday <= 5 && day != "2026-10-29" && day != "2026-11-04" {
        put("Standup", "09:30");
    }
    if day == "2026-11-07" {
        put("Standup", "11:00");
    }
    if date.day() == 24 {
        put("Rent", "");
    }
    if weekday == 1 && day >= "2026-10-19" {
        put(
            "New York sync",
            if day < "2026-11-01" { "18:30" } else { "19:30" },
        );
    }
    if ("2026-10-19"..="2026-10-21").contains(&day) {
        put("Old class", "07:00");
    }
    if day == "2026-10-28" {
        put("Dentist", "17:30");
    }
    held
}

fn days() -> Vec<String> {
    let mut day: jiff::civil::Date = "2026-10-19".parse().unwrap();
    let mut out = Vec::new();
    while out.len() < 23 {
        out.push(day.to_string());
        day = day.tomorrow().unwrap();
    }
    out
}

#[test]
fn today_and_chat_place_repeating_events_on_the_days_a_plain_walk_does() {
    let vault = Vaulted::new();
    a_calendar(&vault);
    let zone = FireZone::named(ZONE).unwrap();
    let mut all = 0;
    for day in days() {
        let expected = by_hand(&day);
        all += expected.len();

        let next = centraid_domain::civil::shift_day(&day, 1).unwrap();
        let from = centraid_domain::civil::day_start(&zone, &day).unwrap();
        let to = centraid_domain::civil::day_start(&zone, &next).unwrap();
        let today = vault
            .core
            .with_vault(|v| {
                Ok(v.read(|conn| {
                    Ok(centraid_domain::glance::today(
                        conn,
                        &centraid_domain::glance::Day {
                            day: &day,
                            from: &from,
                            to: &to,
                            floating_from: &format!("{day}T00:00"),
                            floating_to: &format!("{day}T23:59"),
                            zone: &zone,
                            hidden_calendars: &BTreeSet::new(),
                        },
                    )?)
                })?)
            })
            .unwrap();
        let glanced: BTreeSet<(String, String)> = today
            .events
            .iter()
            .map(|item| (item.title.clone(), local_time(&item.at)))
            .collect();
        assert_eq!(glanced, expected, "Today on {day}");

        let listed = vault.ask(&read("event", &[("start", &day)]));
        let chat: BTreeSet<(String, String)> = listed
            .cards
            .iter()
            .map(|card| {
                let starts = card.subtitle.split([' ', '–']).next().unwrap();
                (card.title.clone(), local_time(starts))
            })
            .collect();
        assert_eq!(chat, expected, "Chat on {day}");
        assert_eq!(listed.working_set.total_count, expected.len() as u64);

        let count = vault.ask(&counted(read("event", &[("start", &day)]), None));
        let said = match expected.len() {
            1 => "1 event".to_owned(),
            many => format!("{many} events"),
        };
        assert_eq!(count.summary.as_deref(), Some(said.as_str()), "{day}");
    }
    let whole = read("event", &[("start", "2026-10-19..2026-11-10")]);
    let count = vault.ask(&counted(whole.clone(), None));
    assert_eq!(
        count.summary.as_deref(),
        Some(format!("{all} events").as_str())
    );
    let listed = vault.ask(&whole);
    let distinct: BTreeSet<&str> = titles(&listed).into_iter().collect();
    assert_eq!(distinct.len(), listed.cards.len(), "one row per series");
    assert_eq!(listed.working_set.total_count, 5);
    let by_day = vault.ask(&counted(whole, Some("day")));
    let grouped = by_day.summary.unwrap();
    assert!(
        grouped.lines().any(|line| line == "today: 2 events"),
        "{grouped}"
    );
}

#[test]
fn a_time_of_day_window_holds_only_what_overlaps_it() {
    let vault = Vaulted::new();
    a_calendar(&vault);
    let during = |window: &str| {
        let result = vault.ask(&read("event", &[("start", window)]));
        titles(&result)
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert_eq!(during("2026-10-30T09:45..2026-10-30T09:50"), ["Standup"]);
    assert!(during("2026-10-30T11:00..2026-10-30T12:00").is_empty());
    assert_eq!(
        during("2026-11-02T19:00..2026-11-02T21:00"),
        ["New York sync"]
    );
}

#[test]
fn a_repeating_event_outside_a_date_window_shows_its_next_day_or_its_last() {
    let vault = Vaulted::new();
    a_calendar(&vault);
    for (title, starts) in [
        ("Standup", "2026-10-30T09:30"),
        ("Rent", "2026-11-24"),
        ("Old class", "2026-10-21T07:00"),
    ] {
        let result = vault.ask(&read("event", &[("query", title)]));
        let held = result.cards[0].subtitle.split([' ', '–']).next().unwrap();
        assert!(held.starts_with(starts), "{title}: {held}");
        assert!(
            result.cards[0].said.contains("repeats"),
            "{:?}",
            result.cards
        );
    }
    let upcoming = vault.ask(&read(
        "event",
        &[("query", "Standup"), ("start_from", "2026-10-28T10:30")],
    ));
    assert!(
        upcoming.cards[0].subtitle.starts_with("2026-10-30T09:30"),
        "{:?}",
        upcoming.cards
    );
}

#[test]
fn a_merged_list_pages_forward_and_back_and_keeps_its_ids() {
    let vault = Vaulted::new();
    a_calendar(&vault);
    for hour in 10..17 {
        vault.made(
            "event.propose",
            json!({"title": format!("Call {hour}"), "starts": format!("2026-10-30T{hour}:00"),
                   "ends": format!("2026-10-30T{hour}:30"), "timing": "floating"}),
        );
    }
    let first = vault.ask(&read("event", &[("start", "2026-10-30")]));
    assert_eq!(first.working_set.total_count, 8);
    assert_eq!(first.working_set.entity_ids.len(), 8);
    assert_eq!(first.next_page_count, Some(2));
    assert_eq!(first.cards[0].title, "Standup");
    let mut state = SessionState::default();
    let set = state.register_working_set(first.working_set);
    let page = |dir: &str, state: &SessionState| {
        let mut query = read("page", &[("dir", dir)]);
        query.within = Some(Handle::Set(set.clone()));
        vault.run(&query, state)
    };
    let second = page("next", &state);
    assert_eq!(titles(&second), ["Call 15", "Call 16"]);
    state.working_sets.last_mut().unwrap().cursor = second.working_set.cursor.clone();
    let back = page("prev", &state);
    assert_eq!(titles(&back), titles_of(&first.cards));
    let mut latest = read("event", &[("start", "2026-10-30")]);
    latest.sort = Some("newest".to_owned());
    latest.limit = Some(2);
    assert_eq!(titles(&vault.ask(&latest)), ["Call 16", "Call 15"]);
}

fn titles_of(cards: &[centraid_assist::result::Card]) -> Vec<&str> {
    cards.iter().map(|c| c.title.as_str()).collect()
}

#[test]
fn a_search_that_finds_nothing_tries_the_words_that_do() {
    let vault = Vaulted::new();
    vault.made(
        "event.propose",
        json!({"title": "Lisbon trip", "starts": "2026-11-05", "timing": "all-day"}),
    );
    vault.made("task.add", json!({"title": "Book the dentist"}));
    let near = vault.ask(&read("event", &[("query", "Fly to Lisbon")]));
    assert_eq!(titles(&near), ["Lisbon trip"]);
    assert_eq!(
        near.summary.as_deref(),
        Some("Nothing matches \"Fly to Lisbon\". This is for \"Lisbon\".")
    );
    assert!(
        vault
            .ask(&read("event", &[("query", "train to Tokyo")]))
            .cards
            .is_empty()
    );
    let dated = vault.ask(&read(
        "event",
        &[("query", "Fly to Lisbon"), ("start", "2026-12-01")],
    ));
    assert!(dated.cards.is_empty(), "{:?}", dated.cards);
    let count = vault.ask(&counted(read("event", &[("query", "Fly to Lisbon")]), None));
    assert_eq!(count.summary.as_deref(), Some("0 events"));
    let task = vault.ask(&read("task", &[("query", "ring my dentist")]));
    assert_eq!(titles(&task), ["Book the dentist"]);
}

#[test]
fn the_items_under_one_are_listed_by_position() {
    let vault = Vaulted::new();
    let list = vault.made("task.add", json!({"title": "Groceries"}));
    for title in ["Oat milk", "Coffee beans", "Lemons"] {
        vault.made("task.add", json!({"title": title, "parent_id": list}));
    }
    vault.made("task.add", json!({"title": "Elsewhere"}));
    let under = vault.ask(&read("task", &[("parent", &list)]));
    assert_eq!(titles(&under), ["Oat milk", "Coffee beans", "Lemons"]);
    assert_eq!(under.working_set.total_count, 3);
    let count = vault.ask(&counted(read("task", &[("parent", &list)]), None));
    assert_eq!(count.summary.as_deref(), Some("3 tasks"));
}

#[test]
fn a_photo_of_a_person_is_found_by_their_name_and_a_search_by_an_items_words() {
    let vault = Vaulted::new();
    let ada = vault.made("person.add", json!({"title": "Ada Lindel"}));
    let hash = "c".repeat(64);
    vault.made("blob.stage", json!({"hash": hash, "size": 3}));
    let photo = vault.made(
        "photo.add",
        json!({"title": "Picnic", "blob": hash, "media_type": "image/jpeg"}),
    );
    vault.made(
        "edge.add",
        json!({"from": photo, "rel": "depicts", "to": ada}),
    );
    assert_eq!(
        titles(&vault.ask(&read("photo", &[("query", "Ada")]))),
        ["Picnic"]
    );

    vault.made(
        "note.create",
        json!({"title": "Where things are",
               "body": "Passports are in the drawer.\n- The spare keys hang behind the [[Hall cupboard|cupboard]] door.\nBatteries are upstairs."}),
    );
    vault.made(
        "note.create",
        json!({"title": "Car", "body": "Spare wheel under the boot."}),
    );
    let door = vault.core.assist_door();
    let state = SessionState::default();
    let hits = door.resolve_mention("spare keys", &[], &state);
    let lines: BTreeMap<&str, Option<&str>> = hits
        .iter()
        .map(|h| (h.title.as_str(), h.line.as_deref()))
        .collect();
    assert_eq!(
        lines,
        BTreeMap::from([(
            "Where things are",
            Some("The spare keys hang behind the cupboard door.")
        )])
    );
    let titled = door.resolve_mention("Where things are", &[], &state);
    assert!(titled[0].line.is_none() && titled[0].exact, "{titled:?}");
}

#[test]
fn cards_name_balances_accounts_and_changes_in_words() {
    let vault = Vaulted::new();
    let account = vault.made(
        "account.add",
        json!({"title": "HDFC Savings", "type": "checking", "currency": "INR",
               "opening_minor": 100_000, "opening_on": "2026-10-01"}),
    );
    let listed = vault.ask(&read("account", &[("query", "HDFC")]));
    assert_eq!(listed.cards[0].said, "₹1,000.00, checking");

    let door = vault.core.assist_door();
    let preview = |op: &str, slots: &[(&str, &str)]| {
        let calls = vec![ActCall {
            op: op.to_owned(),
            slots: slots
                .iter()
                .map(|(k, v)| ((*k).to_owned(), SlotValue::Text((*v).to_owned())))
                .collect(),
        }];
        door.dry_run_savepoint_detailed(&calls, ZONE).unwrap()
    };
    let spent = preview(
        "txn.add",
        &[
            ("title", "Coffee"),
            ("amount_minor", "450.00 INR"),
            ("posted_on", "2026-10-28"),
        ],
    );
    assert!(
        spent.steps[0].when.ends_with("· HDFC Savings"),
        "{}",
        spent.steps[0].when
    );
    assert!(!account.is_empty());

    let event = vault.made(
        "event.propose",
        json!({"title": "Dentist", "starts": "2026-10-29T17:30", "ends": "2026-10-29T18:15",
               "timing": "floating"}),
    );
    let moved = preview(
        "event.edit",
        &[
            ("id", &event),
            ("starts", "2026-10-30T16:00"),
            ("ends", "2026-10-30T16:45"),
        ],
    );
    let lines: Vec<&str> = moved.steps[0].changes.lines().skip(1).collect();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(
        lines[0].starts_with("When: ") && lines[0].contains("17:30–18:15 → Fri 30 Oct"),
        "{lines:?}"
    );
    let cancelled = preview("event.cancel", &[("id", &event)]);
    assert!(
        !cancelled.steps[0].changes.to_lowercase().contains("status"),
        "{}",
        cancelled.steps[0].changes
    );
    let logged = preview(
        "measurement.log",
        &[
            ("day", "2026-10-28"),
            ("metric", "sleep_min"),
            ("value", "420"),
        ],
    );
    let step = &logged.steps[0];
    assert!(
        !format!("{} {} {}", step.summary, step.title, step.changes).contains("sleep_min"),
        "{step:?}"
    );
}

#[test]
fn a_time_keeps_only_what_is_on_then_and_free_time_is_told_apart() {
    let vault = Vaulted::new();
    a_calendar(&vault);
    vault.made(
        "event.propose",
        json!({"title": "Lunch hold", "starts": "2026-10-28T13:00", "ends": "2026-10-28T14:00",
               "timing": "floating", "availability": "free"}),
    );
    vault.made(
        "event.propose",
        json!({"title": "Holiday", "starts": "2026-10-28", "ends": "2026-10-28",
               "timing": "all-day"}),
    );
    vault.made(
        "event.propose",
        json!({"title": "Called off", "starts": "2026-10-28T13:00", "ends": "2026-10-28T14:00",
               "timing": "floating", "status": "cancelled"}),
    );
    vault.made(
        "event.propose",
        json!({"title": "Offsite", "starts": "2026-10-27", "ends": "2026-10-29",
               "timing": "all-day"}),
    );
    let at = |value: &str| {
        let mut plan = read("event", &[("start", value)]);
        plan.marks_free_time = true;
        let result = vault.ask(&plan);
        result
            .cards
            .iter()
            .map(|card| (card.title.clone(), card.qualifier == "free_time"))
            .collect::<BTreeMap<_, _>>()
    };
    let named = |rows: &[(&str, bool)]| {
        rows.iter()
            .map(|(title, open)| ((*title).to_owned(), *open))
            .collect::<BTreeMap<_, _>>()
    };
    assert_eq!(
        at("2026-10-28T17:45"),
        named(&[("Dentist", false), ("Holiday", true), ("Offsite", false)])
    );
    assert_eq!(
        at("2026-10-28T13:30..2026-10-28T13:31"),
        named(&[
            ("Called off", true),
            ("Holiday", true),
            ("Lunch hold", true),
            ("Offsite", false)
        ])
    );
    assert_eq!(
        at("2026-10-31T17:45"),
        named(&[]),
        "nothing is at that time"
    );
}

#[test]
fn an_event_with_no_end_keeps_its_hour_busy() {
    let vault = Vaulted::new();
    vault.made(
        "event.propose",
        json!({"title": "Brunch", "starts": "2026-10-25T11:00", "timing": "floating"}),
    );
    vault.made(
        "event.propose",
        json!({"title": "Call", "starts": "2026-10-25T08:30:00.000Z", "timing": "zoned",
               "zone": "Asia/Kolkata"}),
    );
    let at = |value: &str| {
        let mut plan = read("event", &[("start", value)]);
        plan.marks_free_time = true;
        vault
            .ask(&plan)
            .cards
            .iter()
            .map(|c| c.title.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(at("2026-10-25T11:15"), ["Brunch"]);
    assert_eq!(at("2026-10-25T11:15..2026-10-25T11:16"), ["Brunch"]);
    assert_eq!(at("2026-10-25T14:59"), ["Call"]);
    for free in ["2026-10-25T10:59", "2026-10-25T12:00", "2026-10-25T15:00"] {
        assert!(at(free).is_empty(), "{free}");
    }
    let count = |value: &str| {
        vault
            .ask(&counted(read("event", &[("start", value)]), None))
            .summary
            .unwrap()
    };
    assert_eq!(count("2026-10-25T11:15"), "1 event");
    assert_eq!(count("2026-10-25T12:00"), "0 events");
}

#[test]
fn before_and_after_a_time_keep_the_rest_of_the_day() {
    let vault = Vaulted::new();
    for (title, starts, ends) in [
        ("Breakfast", "2026-10-25T08:00", "2026-10-25T09:00"),
        ("Review", "2026-10-25T14:00", "2026-10-25T15:00"),
        ("Dinner", "2026-10-25T19:00", "2026-10-25T21:00"),
    ] {
        vault.made(
            "event.propose",
            json!({"title": title, "starts": starts, "ends": ends, "timing": "floating"}),
        );
    }
    vault.made(
        "event.propose",
        json!({"title": "Yoga", "starts": "2026-10-18T07:00", "ends": "2026-10-18T07:30",
               "timing": "floating", "rule": "FREQ=WEEKLY"}),
    );
    vault.made(
        "event.propose",
        json!({"title": "Holiday", "starts": "2026-10-25", "timing": "all-day"}),
    );
    let on_the_day = |side: &str, time: &str| {
        let at = format!("2026-10-25T{time}");
        let plan = read("event", &[("start", "2026-10-25"), (side, at.as_str())]);
        let result = vault.ask(&plan);
        let mut found: Vec<String> = result.cards.iter().map(|c| c.title.clone()).collect();
        found.sort();
        found
    };
    for side in ["start_from", "start_after"] {
        assert_eq!(on_the_day(side, "16:00"), ["Dinner", "Holiday"], "{side}");
        assert_eq!(
            on_the_day(side, "14:30"),
            ["Dinner", "Holiday", "Review"],
            "{side}"
        );
    }
    for side in ["start_before", "start_through"] {
        assert_eq!(
            on_the_day(side, "12:00"),
            ["Breakfast", "Holiday", "Yoga"],
            "{side}"
        );
    }
    let earlier = vault.ask(&read("event", &[("start_before", "2026-10-25T12:00")]));
    assert!(!titles(&earlier).contains(&"Dinner"));
    assert!(titles(&earlier).contains(&"Breakfast"));
}

#[test]
fn a_note_of_widening_is_only_for_words_that_carried_meaning() {
    let vault = Vaulted::new();
    vault.made(
        "event.propose",
        json!({"title": "Lisbon trip", "starts": "2026-11-05", "timing": "all-day"}),
    );
    let quiet = vault.ask(&read("event", &[("query", "the trip to Lisbon")]));
    assert_eq!(titles(&quiet), ["Lisbon trip"]);
    assert_eq!(quiet.summary, None);
}

#[test]
fn trashing_a_list_and_what_it_holds_is_one_change_that_undoes_whole() {
    let vault = Vaulted::new();
    let list = vault.made("task.add", json!({"title": "Groceries"}));
    let item = vault.made("task.add", json!({"title": "Lemons", "parent_id": list}));
    let door = vault.core.assist_door();
    let calls: Vec<ActCall> = [&list, &item]
        .into_iter()
        .map(|id| ActCall {
            op: "entity.trash".to_owned(),
            slots: BTreeMap::from([("id".to_owned(), SlotValue::Text(id.clone()))]),
        })
        .collect();
    let preview = door.dry_run_savepoint_detailed(&calls, ZONE).unwrap();
    let steps: Vec<&str> = preview.steps.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(steps, ["Groceries", "Lemons"]);

    let open = || vault.ask(&read("task", &[])).working_set.total_count;
    let committed = door
        .commit_pending_detailed(&preview.preview.proposal, ZONE)
        .unwrap();
    assert!(matches!(
        committed.outcome,
        centraid_assist::turn::CommitOutcome::Applied { .. }
    ));
    assert_eq!(open(), 0);
    for undo in committed.undo {
        let input = undo
            .input
            .into_iter()
            .filter_map(|(key, value)| match value.kind {
                Some(centraid_api_proto::core_v1::value::Kind::Text(text)) => Some((key, text)),
                _ => None,
            })
            .collect::<BTreeMap<_, _>>();
        vault.made(&undo.action, json!(input));
    }
    assert_eq!(open(), 2);
}
