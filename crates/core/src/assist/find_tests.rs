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
        "event.add",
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
        "event.add",
        json!({"title": "Rent", "starts": "2026-09-24", "ends": "2026-09-24",
               "timing": "all-day", "rule": "FREQ=MONTHLY"}),
    );
    vault.made(
        "event.add",
        json!({"title": "New York sync", "starts": "2026-10-19T13:00:00.000Z",
               "ends": "2026-10-19T14:00:00.000Z", "timing": "zoned",
               "zone": "America/New_York", "rule": "FREQ=WEEKLY"}),
    );
    vault.made(
        "event.add",
        json!({"title": "Old class", "starts": "2026-10-19T07:00", "ends": "2026-10-19T08:00",
               "timing": "floating", "rule": "FREQ=DAILY;COUNT=3"}),
    );
    vault.made(
        "event.add",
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
fn chat_places_repeating_events_on_the_days_a_plain_walk_does() {
    let vault = Vaulted::new();
    a_calendar(&vault);
    let mut all = 0;
    for day in days() {
        let expected = by_hand(&day);
        all += expected.len();

        let listed = vault.ask(&read("event", &[("starts", &day)]));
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

        let count = vault.ask(&counted(read("event", &[("starts", &day)]), None));
        let said = match expected.len() {
            1 => "1 event".to_owned(),
            many => format!("{many} events"),
        };
        assert_eq!(count.summary.as_deref(), Some(said.as_str()), "{day}");
    }
    let whole = read("event", &[("starts", "2026-10-19..2026-11-10")]);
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
        let result = vault.ask(&read("event", &[("starts", window)]));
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
        &[("query", "Standup"), ("starts_from", "2026-10-28T10:30")],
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
            "event.add",
            json!({"title": format!("Call {hour}"), "starts": format!("2026-10-30T{hour}:00"),
                   "ends": format!("2026-10-30T{hour}:30"), "timing": "floating"}),
        );
    }
    let first = vault.ask(&read("event", &[("starts", "2026-10-30")]));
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
    let mut latest = read("event", &[("starts", "2026-10-30")]);
    latest.sort = Some("starts_desc".to_owned());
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
        "event.add",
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
        &[("query", "Fly to Lisbon"), ("starts", "2026-12-01")],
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
    let under = vault.ask(&read("task", &[("parent_id", &list)]));
    assert_eq!(titles(&under), ["Oat milk", "Coffee beans", "Lemons"]);
    assert_eq!(under.working_set.total_count, 3);
    let count = vault.ask(&counted(read("task", &[("parent_id", &list)]), None));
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
        "note.add",
        json!({"title": "Where things are",
               "body": "Passports are in the drawer.\n- The spare keys hang behind the [[Hall cupboard|cupboard]] door.\nBatteries are upstairs."}),
    );
    vault.made(
        "note.add",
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
               "opening": "1000.00", "opening_on": "2026-10-01"}),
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
    let render = |step| super::reply::change::test_row(&vault.core, ZONE, step);
    let spent = preview(
        "txn.add",
        &[
            ("title", "Coffee"),
            ("amount", "450.00"),
            ("flow", "in"),
            ("posted_on", "2026-10-28"),
        ],
    );
    let row = render(&spent.steps[0]);
    assert!(row.details.join(" ").ends_with("· HDFC Savings"), "{row:?}");
    assert!(row.details.join(" ").contains("₹450.00"), "{row:?}");
    assert!(!account.is_empty());

    let event = vault.made(
        "event.add",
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
    let row = render(&moved.steps[0]);
    assert!(row.before.contains("17:30–18:15"), "{row:?}");
    assert!(row.after.contains("Fri 30 Oct 16:00–16:45"), "{row:?}");
    assert!(row.details.is_empty(), "{row:?}");
    let cancelled = preview("event.cancel", &[("id", &event)]);
    let row = render(&cancelled.steps[0]);
    assert!(
        !format!("{row:?}").to_lowercase().contains("status"),
        "{row:?}"
    );
    let logged = preview(
        "measurement.add",
        &[
            ("day", "2026-10-28"),
            ("metric", "sleep_min"),
            ("value", "420"),
        ],
    );
    let row = render(&logged.steps[0]);
    assert_eq!(row.title, "Sleep");
    assert!(!format!("{row:?}").contains("sleep_min"), "{row:?}");
}

#[test]
fn a_time_keeps_only_what_is_on_then_and_free_time_is_told_apart() {
    let vault = Vaulted::new();
    a_calendar(&vault);
    vault.made(
        "event.add",
        json!({"title": "Lunch hold", "starts": "2026-10-28T13:00", "ends": "2026-10-28T14:00",
               "timing": "floating", "availability": "free"}),
    );
    vault.made(
        "event.add",
        json!({"title": "Holiday", "starts": "2026-10-28", "ends": "2026-10-28",
               "timing": "all-day"}),
    );
    vault.made(
        "event.add",
        json!({"title": "Called off", "starts": "2026-10-28T13:00", "ends": "2026-10-28T14:00",
               "timing": "floating", "status": "cancelled"}),
    );
    vault.made(
        "event.add",
        json!({"title": "Offsite", "starts": "2026-10-27", "ends": "2026-10-29",
               "timing": "all-day"}),
    );
    let at = |value: &str| {
        let mut plan = read("event", &[("starts", value)]);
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
        "event.add",
        json!({"title": "Brunch", "starts": "2026-10-25T11:00", "timing": "floating"}),
    );
    vault.made(
        "event.add",
        json!({"title": "Call", "starts": "2026-10-25T08:30:00.000Z", "timing": "zoned",
               "zone": "Asia/Kolkata"}),
    );
    let at = |value: &str| {
        let mut plan = read("event", &[("starts", value)]);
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
            .ask(&counted(read("event", &[("starts", value)]), None))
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
            "event.add",
            json!({"title": title, "starts": starts, "ends": ends, "timing": "floating"}),
        );
    }
    vault.made(
        "event.add",
        json!({"title": "Yoga", "starts": "2026-10-18T07:00", "ends": "2026-10-18T07:30",
               "timing": "floating", "rule": "FREQ=WEEKLY"}),
    );
    vault.made(
        "event.add",
        json!({"title": "Holiday", "starts": "2026-10-25", "timing": "all-day"}),
    );
    let on_the_day = |side: &str, time: &str| {
        let at = format!("2026-10-25T{time}");
        let plan = read("event", &[("starts", "2026-10-25"), (side, at.as_str())]);
        let result = vault.ask(&plan);
        let mut found: Vec<String> = result.cards.iter().map(|c| c.title.clone()).collect();
        found.sort();
        found
    };
    for side in ["starts_from", "starts_after"] {
        assert_eq!(on_the_day(side, "16:00"), ["Dinner", "Holiday"], "{side}");
        assert_eq!(
            on_the_day(side, "14:30"),
            ["Dinner", "Holiday", "Review"],
            "{side}"
        );
    }
    for side in ["starts_before", "starts_through"] {
        assert_eq!(
            on_the_day(side, "12:00"),
            ["Breakfast", "Holiday", "Yoga"],
            "{side}"
        );
    }
    let earlier = vault.ask(&read("event", &[("starts_before", "2026-10-25T12:00")]));
    assert!(!titles(&earlier).contains(&"Dinner"));
    assert!(titles(&earlier).contains(&"Breakfast"));
}

#[test]
fn a_note_of_widening_is_only_for_words_that_carried_meaning() {
    let vault = Vaulted::new();
    vault.made(
        "event.add",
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

#[test]
fn title_pages_keep_their_order_and_return_across_ties() {
    let vault = Vaulted::new();
    for (i, name) in [
        "Zoe", "eve", "Ana", "Daniel", "Chloe", "Bea", "Eve", "eve", "eve",
    ]
    .iter()
    .enumerate()
    {
        vault.made(
            "person.add",
            json!({"title": name, "role": format!("Role {i}")}),
        );
    }
    for direction in ["asc", "desc"] {
        let mut query = read("person", &[("role", "Role")]);
        query.sort = Some(format!("title_{direction}"));
        let first = vault.ask(&query);
        assert!(first.has_more);
        let mut state = SessionState::default();
        let set = state.register_working_set(first.working_set.clone());
        let page = |dir: &str, state: &SessionState| {
            let mut query = read("page", &[("dir", dir)]);
            query.within = Some(Handle::Set(set.clone()));
            vault.run(&query, state)
        };
        let second = page("next", &state);
        assert!(!second.has_more);
        let all: Vec<_> = first.cards.iter().chain(&second.cards).collect();
        let mut expected = vec![
            "ana", "bea", "chloe", "daniel", "eve", "eve", "eve", "eve", "zoe",
        ];
        if direction == "desc" {
            expected.reverse();
        }
        assert_eq!(
            all.iter()
                .map(|c| c.title.to_ascii_lowercase())
                .collect::<Vec<_>>(),
            expected
        );
        assert_eq!(
            all.iter().map(|c| &c.id).collect::<BTreeSet<_>>().len(),
            expected.len()
        );
        state.working_sets.last_mut().unwrap().cursor = second.working_set.cursor;
        assert_eq!(page("prev", &state).cards, first.cards);
    }
}

#[test]
fn task_breakdown_counts_each_status_and_refuses_unknown_operations() {
    let vault = Vaulted::new();
    let done = vault.made("task.add", json!({"title":"Bank"}));
    vault.made("task.add", json!({"title":"Dentist"}));
    vault.made("task.add", json!({"title":"Repair"}));
    vault.made("task.complete", json!({"id":done}));
    let mut query = counted(read("task", &[]), Some("status"));
    assert_eq!(
        vault.ask(&query).summary.as_deref(),
        Some("open: 2\ndone: 1")
    );
    query.sort = Some("count_asc".into());
    query.limit = Some(1);
    assert_eq!(vault.ask(&query).summary.as_deref(), Some("done: 1"));
    for bad in [
        counted(read("task", &[]), Some("title")),
        ReadPlan {
            sort: Some("title_bad".into()),
            ..read("person", &[])
        },
        ReadPlan {
            sort: Some("due_asc".into()),
            ..read("person", &[])
        },
        ReadPlan {
            group_by: Some("status".into()),
            ..read("task", &[])
        },
        ReadPlan {
            aggregate: Some("min".into()),
            agg_field: Some("due".into()),
            ..read("task", &[])
        },
        ReadPlan {
            aggregate: Some("sum".into()),
            agg_field: Some("position".into()),
            ..read("rule", &[])
        },
    ] {
        assert!(
            vault.core.assist_door().execute_query(&bad, ZONE).is_err(),
            "{bad:?}"
        );
    }
}

#[test]
fn numeric_order_and_due_dates_keep_missing_values_last_in_both_directions() {
    let vault = Vaulted::new();
    for (title, priority, due) in [
        ("Middle", 5, Some("2026-10-31")),
        ("Early", 1, Some("2026-10-29")),
        ("Late", 9, Some("2026-11-02")),
        ("Missing", 0, None),
    ] {
        let mut task = json!({"title":title, "priority":priority});
        if let Some(date) = due {
            task["due"] = json!(date);
        }
        vault.made("task.add", task);
    }
    for field in ["due", "priority"] {
        let mut query = read("task", &[]);
        query.sort = Some(format!("{field}_asc"));
        assert_eq!(
            titles(&vault.ask(&query)),
            ["Early", "Middle", "Late", "Missing"]
        );
        query.sort = Some(format!("{field}_desc"));
        assert_eq!(
            titles(&vault.ask(&query)),
            ["Late", "Middle", "Early", "Missing"]
        );
    }
}

#[test]
fn rule_reads_mentions_and_writes_stay_with_money_categories() {
    let vault = Vaulted::new();
    let hidden = vault.made(
        "rule.add",
        json!({
            "scope":"note","match_mode":"contains","match_text":"invoice",
            "action_json":{"star":true}
        }),
    );
    let visible = vault.made(
        "rule.add",
        json!({
            "match_mode":"contains","match_text":"market","category_id":"category:food.groceries",
            "display_name":"Grocer","enabled":false
        }),
    );
    let found = vault.ask(&read(
        "rule",
        &[("match_mode", "contains"), ("enabled", "false")],
    ));
    assert_eq!(titles(&found), ["market"]);
    assert_eq!(found.cards[0].id, visible);
    assert_eq!(titles(&vault.ask(&read("rule", &[]))), ["market"]);
    assert!(
        vault
            .ask(&read("rule", &[("enabled", "true")]))
            .cards
            .is_empty()
    );
    let door = vault.core.assist_door();
    let state = SessionState::default();
    assert!(
        door.resolve_mention("invoice", &["rule"], &state)
            .is_empty()
    );
    assert_eq!(door.resolve_mention("market", &["rule"], &state).len(), 1);
    for id in [hidden, visible.clone()] {
        let call = ActCall {
            op: "rule.delete".to_owned(),
            slots: BTreeMap::from([("id".to_owned(), SlotValue::Text(id.clone()))]),
        };
        assert_eq!(
            door.dry_run_savepoint_detailed(&[call], ZONE).is_ok(),
            id == visible
        );
    }
}

#[test]
fn read_back_uses_the_written_mood_location_and_memo() {
    let vault = Vaulted::new();
    let note = vault.made(
        "note.add",
        json!({"title":"Journal", "body":"Lunch","journal_on":"2026-10-28","mood":"calm"}),
    );
    let event = vault.made(
        "event.add",
        json!({"title":"Picnic","starts":"2026-10-28","timing":"all-day","location":"Riverside"}),
    );
    let bank = vault.made(
        "account.add",
        json!({"title":"Bank","type":"checking","currency":"INR"}),
    );
    let transaction = vault.made("txn.add",json!({"title":"Cafe","amount":"3.00","flow":"out","account_id":bank,"posted_on":"2026-10-28","memo":"Sandwich"}));
    let door = vault.core.assist_door();
    for (kind, id, key, val) in [
        ("note", note, "mood", "calm"),
        ("event", event, "location", "Riverside"),
        ("txn", transaction, "memo", "Sandwich"),
    ] {
        let found = vault.ask(&read(kind, &[(key, val)]));
        assert_eq!(found.cards.len(), 1, "{kind}");
        assert_eq!(found.cards[0].id, id);
        assert!(vault.ask(&read(kind, &[(key, "Unknown")])).cards.is_empty());
        assert!(
            door.full_record_text(kind, &id).unwrap().contains(val),
            "{kind}"
        );
    }
}

#[test]
fn opening_and_current_amounts_have_distinct_totals_and_rankings() {
    let vault = Vaulted::new();
    let mut ids = Vec::new();
    for (title, opening) in [("One", "1000.00"), ("Two", "750.00")] {
        ids.push(vault.made("account.add",json!({"title":title,"type":"checking","currency":"INR","opening":opening,"opening_on":"2026-10-01"})));
    }
    vault.made("txn.add",json!({"title":"Train","account_id":ids[0],"amount":"500.00","flow":"out","posted_on":"2026-10-28"}));
    for (field, names, total) in [
        ("opening", ["One", "Two"], "1,750"),
        ("balance", ["Two", "One"], "1,250"),
    ] {
        let mut q = read("account", &[("type", "checking")]);
        q.sort = Some(format!("{field}_desc"));
        assert_eq!(titles(&vault.ask(&q)), names);
        q.sort = None;
        q.aggregate = Some("sum".into());
        q.agg_field = Some(field.into());
        let summary = vault.ask(&q).summary.unwrap();
        assert!(summary.contains(total), "{summary}");
        q.aggregate = Some("max".into());
        assert_eq!(titles(&vault.ask(&q)), [names[0]]);
    }
    let other = vault.made("account.add",json!({"title":"Abroad","type":"checking","currency":"USD","opening":"50.00","opening_on":"2026-10-01"}));
    vault.made("txn.add",json!({"title":"Bus","account_id":other,"amount":"2.00","flow":"out","posted_on":"2026-10-28"}));
    for (kind, field) in [
        ("txn", "amount"),
        ("account", "opening"),
        ("account", "balance"),
    ] {
        let mut q = read(kind, &[]);
        q.sort = Some(format!("{field}_desc"));
        let door = vault.core.assist_door();
        assert!(door.execute_query(&q, ZONE).is_err(), "{q:?}");
        q.sort = None;
        q.aggregate = Some("min".into());
        q.agg_field = Some(field.into());
        assert!(door.execute_query(&q, ZONE).is_err(), "{q:?}");
    }
}

#[test]
fn empty_about_person_falls_back_to_task_and_note_title_mentions() {
    let vault = Vaulted::new();
    let dana = vault.made("person.add", json!({"title": "Dana Park", "given": "Dana"}));
    let linked = vault.made(
        "task.add",
        json!({"title": "Prepare agenda", "due": "2026-10-20"}),
    );
    vault.made("edge.add", json!({"from": linked, "to": dana, "rel": "about"}));
    let mention_only_person = vault.made("person.add", json!({"title": "Eli Vance", "given": "Eli"}));
    let mention_task = vault.made(
        "task.add",
        json!({"title": "Ask Eli about the parcel", "due": "2026-10-30"}),
    );
    let mention_note = vault.made(
        "note.add",
        json!({"title": "Eli coffee notes", "body": "follow up"}),
    );
    let trashed_person = vault.made("person.add", json!({"title": "Ghost User"}));
    vault.made(
        "task.add",
        json!({"title": "Ask Ghost User", "due": "2026-10-30"}),
    );
    vault.made("entity.trash", json!({"ids": [trashed_person]}));

    let linked_hit = vault.ask(&read("task", &[("about_person", &dana)]));
    assert_eq!(linked_hit.cards.len(), 1);
    assert_eq!(linked_hit.cards[0].id, linked);

    let date_emptied = vault.ask(&read(
        "task",
        &[("about_person", &dana), ("due_after", "2026-11-01")],
    ));
    assert!(date_emptied.cards.is_empty());

    let fallback_task = vault.ask(&read("task", &[("about_person", &mention_only_person)]));
    assert_eq!(fallback_task.cards.len(), 1);
    assert_eq!(fallback_task.cards[0].id, mention_task);

    let mut count_q = read("task", &[("about_person", &mention_only_person)]);
    count_q.aggregate = Some("count".into());
    let counted = vault.ask(&count_q);
    assert!(counted.summary.unwrap_or_default().contains('1'));

    let fallback_note = vault.ask(&read("note", &[("about_person", &mention_only_person)]));
    assert_eq!(fallback_note.cards.len(), 1);
    assert_eq!(fallback_note.cards[0].id, mention_note);

    let trashed_hit = vault.ask(&read("task", &[("about_person", &trashed_person)]));
    assert!(trashed_hit.cards.is_empty());
}
