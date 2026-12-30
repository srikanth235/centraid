//! The notification scheduler over a real vault: what it holds, what it masks, what it cancels,
//! what a replayed press does, and how the platform's cap is filled.

use crate::common;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::Mutex;

use centraid_api_proto::core_v1 as wire;
use centraid_core::device::{Checked, MemoryStore};
use centraid_core::notify::desired::{Extra, Inputs, Opens, desired};
use centraid_core::notify::snooze::{Choice, Choices};
use centraid_core::notify::{
    DeviceLedger, Ledger, MemoryLedger, PAYMENT_KIND, Ran, Runner, Scheduler, Words, categories,
    category_of, id_of, replay,
};
use centraid_core::{Core, CoreConfig, Handle};
use centraid_domain::apps::money::repeats::Repeat;
use centraid_vault::alerts::Notice;
use centraid_vault::alerts::places::PlaceAlert;
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::{Value, json};

/// 2026-11-26T10:00:00Z
const NOW: i64 = 1_795_687_200_000;
const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;

struct English;

impl centraid_core::device::widget::Words for English {
    fn title(&self) -> String {
        "Today".to_owned()
    }

    fn empty(&self) -> String {
        "Nothing today".to_owned()
    }

    fn stale_sentence(&self) -> String {
        "Open Centraid to update.".to_owned()
    }

    fn counts(&self, events: u64, tasks: u64) -> String {
        format!("{events} events, {tasks} tasks")
    }

    fn reminders(&self, count: u64) -> String {
        format!("{count} today")
    }

    fn overdue(&self, count: u64) -> String {
        format!("{count} overdue")
    }

    fn starred(&self, count: u64) -> String {
        format!("{count} starred")
    }

    fn health_nothing_yet(&self) -> String {
        "Nothing yet today".to_owned()
    }

    fn nothing_else(&self) -> String {
        "Nothing else today".to_owned()
    }

    fn tomorrow(&self) -> String {
        "Tomorrow".to_owned()
    }

    fn time(&self, hhmm: Option<&str>, _twelve: bool) -> String {
        hhmm.unwrap_or("All day").to_owned()
    }
}

impl Words for English {
    fn alert(
        &self,
        notice: &Notice,
        _zone: &str,
        _fire_ms: i64,
        _twelve: bool,
    ) -> (String, String) {
        (notice.title.clone(), notice.at.clone().unwrap_or_default())
    }

    fn at_place(&self, place: &PlaceAlert) -> (String, String) {
        let way = if place.leave { "left" } else { "reached" };
        let name = place.name.as_deref().unwrap_or("it");
        (place.title.clone(), format!("{way} {name}"))
    }

    fn private(&self, kind: &str) -> (String, String) {
        (format!("A {kind} is due"), String::new())
    }

    fn payment(&self, repeat: &Repeat) -> (String, String) {
        let payment = &repeat.term.payment;
        (payment.title.clone(), payment.amount_minor.to_string())
    }

    fn locker(&self) -> (String, String) {
        ("An item in Locker expires soon".to_owned(), String::new())
    }

    fn paused(&self) -> (String, String) {
        (
            "Reminders paused".to_owned(),
            "Open Centraid to keep reminders coming.".to_owned(),
        )
    }

    fn done_label(&self) -> String {
        "Done".to_owned()
    }

    fn taken_label(&self) -> String {
        "Taken".to_owned()
    }

    fn rest_over(&self) -> String {
        "Rest is over".to_owned()
    }

    fn skip_label(&self) -> String {
        "Skip".to_owned()
    }

    fn snooze(&self, choice: Choice) -> String {
        choice.id()
    }

    fn snooze_more(&self) -> String {
        "Snooze…".to_owned()
    }

    fn channel_name(&self) -> String {
        "Reminders".to_owned()
    }

    fn backup_channel_name(&self) -> String {
        "Backup".to_owned()
    }
}

fn id(n: u64) -> String {
    format!("01900000-0000-7000-8000-{n:012x}")
}

struct World {
    handle: Handle,
    clock: Arc<FixedClock>,
    _dir: tempfile::TempDir,
}

impl World {
    fn new() -> Self {
        Self::with_seed("notify")
    }

    fn with_seed(seed: &str) -> Self {
        Self::with_key_index(seed, 0)
    }

    fn with_key_index(seed: &str, key_index: u32) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let clock = Arc::new(FixedClock::at(NOW));
        let clock_for_core: Arc<dyn centraid_vault::Clock> = clock.clone();
        let handle = Core::open(
            CoreConfig::new(dir.path().join("vault.db"))
                .with_seed(common::seed(), key_index)
                .with_clock(clock_for_core, Arc::new(SeededIds::new(seed))),
        )
        .unwrap();
        handle
            .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
            .unwrap();
        Self {
            handle,
            clock,
            _dir: dir,
        }
    }

    fn run(&self, name: &str, input: serde_json::Value) -> serde_json::Value {
        common::command(&self.handle, name, &input, &format!("seed-{name}-{input}"))
    }

    fn event(&self, n: u64, starts: &str) -> String {
        let e = id(n);
        self.run(
            "event.propose",
            json!({ "id": e, "title": "Dentist", "starts": starts, "timing": "zoned", "zone": "UTC" }),
        );
        e
    }

    fn recurring_event(
        &self,
        n: u64,
        title: &str,
        starts: &str,
        timing: &str,
        zone: Option<&str>,
        rule: &str,
    ) -> String {
        let e = id(n);
        let mut input = json!({
            "id": e,
            "title": title,
            "starts": starts,
            "timing": timing,
            "rule": rule,
        });
        if let Some(zone) = zone {
            input["zone"] = json!(zone);
        }
        self.run("event.propose", input);
        e
    }

    fn occurrence(&self, event: &str, original_start: &str, action: &str, changes: Value) {
        let mut input = json!({
            "id": event,
            "original_start": original_start,
            "action": action,
            "expected_current": {
                "exists": false,
                "series_timing": null,
                "cancelled": null,
                "starts": null,
                "ends": null,
                "timing": null,
                "zone": null,
                "title": null,
                "description": null,
                "url": null,
                "location": null,
                "place_id": null,
                "conference_url": null,
                "lat": null,
                "lon": null,
            }
        });
        for (key, value) in changes
            .as_object()
            .expect("occurrence changes are an object")
        {
            input[key] = value.clone();
        }
        self.run("event.edit_occurrence", input);
    }

    fn task(&self, n: u64, due: &str) -> String {
        let t = id(n);
        self.run(
            "task.add",
            json!({ "id": t, "title": "Call mum", "due": due, "zone": "UTC" }),
        );
        t
    }

    fn remind(&self, entity: &str, offset: i64) -> String {
        let out = common::command(
            &self.handle,
            "reminder.add",
            &json!({ "entity_id": entity, "offset_min": offset }),
            &format!("remind-{entity}-{offset}"),
        );
        out["id"].as_str().unwrap().to_owned()
    }

    fn again(&self, scheduler: &Scheduler, now: i64) -> Option<wire::ScheduleNotifications> {
        self.handle
            .with_vault(|vault| {
                let owner_vault_id = self.handle.device_vault_id();
                vault
                    .read(|c| Ok(scheduler.refresh(c, &owner_vault_id, now, &English)))
                    .map_err(Into::into)
            })
            .unwrap()
            .unwrap()
    }

    fn vault_id(&self) -> String {
        self.handle.device_vault_id()
    }

    fn set(&self, scheduler: &Scheduler, now: i64) -> wire::ScheduleNotifications {
        self.again(scheduler, now).expect("the set moved")
    }

    fn set_in(&self, scheduler: &Scheduler, now: i64, zone: &str) -> wire::ScheduleNotifications {
        scheduler.launched(&wire::NotifyLaunched {
            zone: zone.into(),
            ..Default::default()
        });
        self.set(scheduler, now)
    }
}

#[test]
fn an_event_notice_carries_its_place_and_a_task_or_a_bare_event_carries_none() {
    let world = World::new();
    let place = id(90);
    world.run("place.add", json!({ "id": place, "title": "Home" }));
    let home = id(1);
    world.run(
        "event.propose",
        json!({ "id": home, "title": "Dinner", "starts": "2026-11-27T15:00:00.000Z",
                "timing": "zoned", "zone": "UTC", "place_id": place }),
    );
    let bare = world.event(2, "2026-11-27T16:00:00.000Z");
    let task = world.task(3, "2026-11-27T09:00");
    let reminders = [
        world.remind(&home, 30),
        world.remind(&bare, 30),
        world.remind(&task, 15),
    ];
    let ids: Vec<&str> = reminders.iter().map(String::as_str).collect();
    let notices = world
        .handle
        .with_vault(|vault| {
            vault
                .read(|c| centraid_vault::alerts::notices_for(c, &ids))
                .map_err(Into::into)
        })
        .unwrap();
    let place_of = |reminder: &String| {
        let (_, notice) = notices
            .iter()
            .find(|((id, _), _)| id == reminder)
            .expect("a notice");
        notice.place.as_deref()
    };
    assert_eq!(place_of(&reminders[0]), Some("Home"));
    assert_eq!(place_of(&reminders[1]), None);
    assert_eq!(place_of(&reminders[2]), None);
}

#[test]
fn an_event_alert_is_held_with_its_buttons_and_its_link() {
    let world = World::new();
    let event = world.event(1, "2026-11-27T15:00:00.000Z");
    world.remind(&event, 60);
    let set = world.set(&Scheduler::new(), NOW);
    assert_eq!(set.all.len(), 1);
    let held = &set.all[0];
    assert_eq!(held.fire_at_ms, NOW + DAY + 4 * HOUR);
    assert_eq!(held.title, "Dentist");
    assert_eq!(held.category_id, "alert.event");
    assert_eq!(
        held.open_url,
        centraid_core::device::open_url::link_owned("event", &event, &world.vault_id())
    );
    assert_eq!(held.entity_id, event);
    assert!(set.cancel_delivered_ids.is_empty());
}

#[test]
fn a_device_zone_change_moves_only_the_floating_alert() {
    use prost::Message as _;

    let world = World::new();
    let fixed = world.event(1, "2026-11-28T00:30:00.000Z");
    world.remind(&fixed, 60);
    let floating = id(2);
    world.run(
        "task.add",
        json!({ "id": floating, "title": "Call", "due": "2026-11-28T00:30", "reminders": [60] }),
    );
    let scheduler = Scheduler::new();
    let utc = world.set_in(&scheduler, NOW, "UTC");
    let bytes = utc.encode_to_vec();
    let utc = wire::ScheduleNotifications::decode(bytes.as_slice()).expect("schedule round trip");
    let away = world.set_in(&scheduler, NOW, "Asia/Kolkata");
    assert_eq!(utc.all.len(), 2);
    assert_eq!(away.all.len(), 2);
    for (entity, follows) in [(fixed, false), (floating, true)] {
        let before = utc
            .all
            .iter()
            .find(|item| item.entity_id == entity)
            .expect("the original alert");
        let after = away
            .all
            .iter()
            .find(|item| item.notification_id == before.notification_id)
            .expect("the same firing");
        assert_eq!(after.entity_id, before.entity_id);
        assert_eq!(before.fire_local, "2026-11-27T23:30");
        assert_eq!(before.follows_device_zone, follows);
        assert_eq!(after.follows_device_zone, follows);
        if follows {
            assert_eq!(after.fire_local, before.fire_local);
            assert_eq!(after.fire_at_ms, before.fire_at_ms - 11 * HOUR / 2);
        } else {
            assert_eq!(after.fire_local, "2026-11-28T05:00");
            assert_eq!(after.fire_at_ms, before.fire_at_ms);
        }
    }
}

#[test]
fn a_pending_snooze_stays_fixed_after_reopen_and_travel_while_local_alerts_move() {
    use wire::NotifyPressOutcome as O;

    let mut world = World::new();
    let owner = world.vault_id();
    let current = world.task(501, "2026-11-26T10:00:00.000Z");
    let done = world.task(502, "2026-11-26T10:00:00.000Z");
    let fixed = world.event(503, "2026-11-27T10:00:00.000Z");
    world.remind(&fixed, 0);
    let local = id(504);
    world.run(
        "task.add",
        json!({"id":local,"title":"Local pickup","due":"2026-11-27T10:00","reminders":[0]}),
    );
    let before = world.set_in(&Scheduler::new(), NOW - 1, "UTC");
    assert_eq!(before.all.len(), 4);
    let mut presses = [
        press(
            "delay",
            &owner,
            wire::NotificationVerb::Snooze,
            &current,
            NOW,
        ),
        press("finish", &owner, wire::NotificationVerb::Done, &done, NOW),
    ];
    presses[0].reminder_id = reminder_in(&before, &current);
    let ledger = MemoryLedger::default();
    let apply = |world: &World, now| {
        outcomes(&replay(
            &presses,
            &owner,
            now,
            "UTC",
            &Real(&world.handle),
            &ledger,
        ))
    };
    assert_eq!(apply(&world, NOW), [O::Applied as i32; 2]);
    let queued = world.set_in(&Scheduler::new(), NOW + 1, "UTC");
    assert_eq!(queued.all.len(), 3);

    world.handle.close();
    world.clock.advance_ms(HOUR / 2);
    world.handle = Core::open(
        CoreConfig::new(world._dir.path().join("vault.db"))
            .with_seed(common::seed(), 0)
            .with_clock(world.clock.clone(), Arc::new(SeededIds::new("return"))),
    )
    .expect("reopen after a zone change");
    assert_eq!(world.vault_id(), owner);
    assert_eq!(apply(&world, NOW + HOUR / 2), [O::Already as i32; 2]);
    let scheduler = Scheduler::new();
    for (zone, offset) in [
        ("Asia/Kolkata", 11 * HOUR / 2),
        ("America/New_York", -5 * HOUR),
    ] {
        let after = world.set_in(&scheduler, NOW + HOUR / 2, zone);
        assert_eq!(after.all.len(), 3);
        for (entity, at) in [
            (&current, NOW + HOUR),
            (&fixed, NOW + DAY),
            (&local, NOW + DAY - offset),
        ] {
            let notice = after
                .all
                .iter()
                .find(|n| &n.entity_id == entity)
                .expect("pending");
            assert_eq!(notice.fire_at_ms, at);
            assert_eq!(notice.follows_device_zone, entity == &local);
            assert!(
                queued
                    .all
                    .iter()
                    .any(|old| old.notification_id == notice.notification_id)
            );
        }
    }
    world.run("task.complete", json!({"id":current}));
    let remaining = world.set(&scheduler, NOW + HOUR / 2);
    assert_eq!(remaining.all.len(), 2);
    assert!(
        remaining
            .all
            .iter()
            .all(|n| n.entity_id == fixed || n.entity_id == local)
    );
}

#[test]
fn a_floating_alert_moves_forward_by_the_gap_and_fires_once_at_the_earlier_fold() {
    for (due, local, instant, earlier_by) in [
        (
            "2027-03-14T02:30",
            "2027-03-14T03:30",
            "2027-03-14T07:30:00.000Z",
            0,
        ),
        (
            "2027-11-07T01:30",
            "2027-11-07T01:30",
            "2027-11-07T05:30:00.000Z",
            HOUR,
        ),
    ] {
        let world = World::new();
        let fire = centraid_vault::time::recurrence::parse_instant_ms(instant).unwrap();
        let now = fire - DAY;
        world.clock.set_ms(now);
        world.run("task.add", json!({ "title": "Call", "due": due }));
        let scheduler = Scheduler::new();
        let origin = world.set_in(&scheduler, now, "America/Bogota");
        assert_eq!(origin.all.len(), 1);
        assert_eq!(origin.all[0].fire_local, due);
        assert_eq!(origin.all[0].fire_at_ms, fire + earlier_by);
        let destination = world.set_in(&scheduler, now, "America/New_York");
        assert_eq!(destination.all.len(), 1);
        let alert = &destination.all[0];
        assert_eq!(alert.notification_id, origin.all[0].notification_id);
        assert!(alert.follows_device_zone);
        assert_eq!(alert.fire_local, local);
        assert_eq!(alert.fire_at_ms, fire);
        let after = world.set(&scheduler, fire + HOUR / 2);
        assert!(after.all.is_empty());
        assert_eq!(after.live_ids.len(), 1);
        assert_eq!(after.live_ids[0], alert.notification_id);
    }
}

#[test]
fn done_is_on_a_task_and_a_dose_only_and_a_snooze_is_on_every_kind() {
    use wire::NotificationVerb as V;
    let shown = |kind: &str, buttons: usize| -> Vec<(i32, String)> {
        categories(&English, Choices::default(), buttons)
            .into_iter()
            .find(|c| c.category_id == format!("alert.{kind}"))
            .unwrap()
            .actions
            .into_iter()
            .map(|action| {
                let named = match V::try_from(action.verb) {
                    Ok(V::Snooze) => action.snooze,
                    _ => action.label,
                };
                (action.verb, named)
            })
            .collect()
    };
    let done = (V::Done as i32, "Done".to_owned());
    let snooze = |id: &str| (V::Snooze as i32, id.to_owned());
    let more = (V::SnoozeMore as i32, "Snooze…".to_owned());
    let three = [snooze("10m"), snooze("60m"), snooze("tomorrow")];
    assert_eq!(shown("task", 4)[0], done);
    assert_eq!(shown("task", 4)[1..], three);
    assert_eq!(shown("task", 3), [done, snooze("10m"), more.clone()]);
    let taken = (V::Done as i32, "Taken".to_owned());
    let skip = (V::Skip as i32, "Skip".to_owned());
    assert_eq!(
        shown("medicine", 4),
        [taken.clone(), skip.clone(), snooze("10m"), more.clone()]
    );
    assert_eq!(shown("medicine", 3), [taken, skip, more]);
    for kind in [
        "event",
        "person",
        "locker_item",
        "document",
        "medicine_supply",
    ] {
        assert_eq!(shown(kind, 4), three, "{kind}");
        assert_eq!(shown(kind, 3), three, "{kind}");
    }
}

#[test]
fn a_press_moves_the_alert_it_was_on_and_the_link_opens_that_alerts_sheet() {
    use wire::NotifyPressOutcome as O;
    let world = World::new();
    let event = world.event(61, "2026-11-28T09:00:00.000Z");
    world.remind(&event, 0);
    world.remind(&event, 60);
    let owner = world.vault_id();
    let scheduler = Scheduler::new();
    let before = world.set(&scheduler, NOW);
    let start = before
        .all
        .iter()
        .max_by_key(|each| each.fire_at_ms)
        .expect("two alerts")
        .clone();
    assert_eq!(
        start.snooze_url,
        format!(
            "centraid://open/event/{event}?owner_vault_id={owner}&snooze={}",
            start.reminder_id
        )
    );
    let mut tomorrow = press("p", &owner, wire::NotificationVerb::Snooze, &event, NOW);
    tomorrow.reminder_id.clone_from(&start.reminder_id);
    tomorrow.snooze = "tomorrow".to_owned();
    let mut unknown = tomorrow.clone();
    unknown.id = "q".to_owned();
    unknown.key = "key-q".to_owned();
    unknown.snooze = "someday".to_owned();
    let now = NOW + 1000;
    let ran = replay(
        &[tomorrow, unknown],
        &owner,
        now,
        "Asia/Kolkata",
        &Real(&world.handle),
        &MemoryLedger::default(),
    );
    assert_eq!(outcomes(&ran), [O::Applied as i32, O::Expired as i32]);
    let after = world.set(&scheduler, now);
    let fires = |set: &wire::ScheduleNotifications| -> BTreeMap<String, i64> {
        set.all
            .iter()
            .map(|each| (each.reminder_id.clone(), each.fire_at_ms))
            .collect()
    };
    let mut expected = fires(&before);
    expected.insert(
        start.reminder_id,
        centraid_vault::clock::parse_iso_ms("2026-11-27T03:30:00.000Z").unwrap(),
    );
    assert_eq!(
        fires(&after),
        expected,
        "09:00 the next day where the phone is"
    );
}

#[test]
fn a_press_on_a_dose_records_that_dose_however_late_it_runs() {
    use wire::NotifyPressOutcome as O;
    let world = World::new();
    let medicine = id(63);
    world.run(
        "medicine.add",
        json!({ "id": medicine, "name": "Metformin", "low_at": 1, "plan": {
            "starts_on": "2026-11-26", "dose": "1 tablet", "rule": "FREQ=DAILY",
            "times": ["23:30"], "supply": 2 } }),
    );
    let owner = world.vault_id();
    let scheduler = Scheduler::new();
    let before = world.set(&scheduler, NOW);
    let first = &before.all[0];
    assert_eq!(first.fire_local, "2026-11-26T23:30");
    assert_eq!(first.category_id, "alert.medicine");
    let mut taken = press(
        "t",
        &owner,
        wire::NotificationVerb::Done,
        &medicine,
        NOW + DAY,
    );
    taken.reminder_id.clone_from(&first.reminder_id);
    let mut skipped = taken.clone();
    skipped.verb = wire::NotificationVerb::Skip as i32;
    skipped.id = "s".to_owned();
    skipped.key = "key-s".to_owned();
    let run = |presses: &[wire::NotifyPress]| {
        outcomes(&replay(
            presses,
            &owner,
            NOW + DAY,
            "UTC",
            &Real(&world.handle),
            &MemoryLedger::default(),
        ))
    };
    assert_eq!(
        run(&[taken, skipped.clone()]),
        [O::Applied as i32, O::Expired as i32]
    );
    let after = world.set(&scheduler, NOW + DAY);
    let supply = &after.all[0];
    assert_eq!(supply.category_id, "alert.medicine_supply");
    assert_eq!(supply.fire_at_ms, NOW + DAY + 60_000);
    assert!(
        after.all[1..]
            .iter()
            .all(|each| each.fire_local.as_str() > "2026-11-27"),
        "the dose of the 26th is recorded, though the press ran on the 27th"
    );
    let next = &after.all[1];
    skipped.id = "n".to_owned();
    skipped.key = "key-n".to_owned();
    skipped.reminder_id.clone_from(&next.reminder_id);
    assert_eq!(run(&[skipped]), [O::Applied as i32]);
    let last = world.set(&scheduler, NOW + DAY);
    assert!(
        last.all
            .iter()
            .all(|each| each.reminder_id != next.reminder_id)
    );
}

#[test]
fn choosing_another_snooze_sends_the_buttons_again() {
    let world = World::new();
    let event = world.event(62, "2026-11-28T09:00:00.000Z");
    world.remind(&event, 0);
    let scheduler = Scheduler::new();
    let first = world.set(&scheduler, NOW);
    assert!(world.again(&scheduler, NOW).is_none());
    scheduler.set_snoozes(Choices::default().with(0, Choice::Minutes(5)));
    let second = world.set(&scheduler, NOW);
    assert_eq!(second.all, first.all);
    assert_ne!(second.categories, first.categories);
}

#[test]
fn a_snoozed_birthday_is_held_again_at_its_snooze() {
    let world = World::new();
    let person = id(10);
    world.run("person.add", json!({ "id": person, "title": "Ana" }));
    let date = world.run(
        "person.add_date",
        json!({ "id": person, "date": "--11-27", "kind": "birthday" }),
    )["date_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let reminder = common::command(
        &world.handle,
        "reminder.add",
        &json!({ "entity_id": person, "date_id": date, "offset_min": 0 }),
        "r1",
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let scheduler = Scheduler::new();
    let first = world.set(&scheduler, NOW);
    assert_eq!(first.all.len(), 1);
    assert_eq!(
        first.all[0].fire_at_ms,
        NOW + 23 * HOUR,
        "09:00 the next day"
    );
    assert!(first.all[0].notification_id.contains(&reminder));
    assert!(first.all[0].follows_device_zone);

    let until = NOW + 2 * DAY + 3 * HOUR;
    common::command(
        &world.handle,
        "alert.snooze",
        &json!({ "entity_id": person, "reminder_id": reminder, "until": centraid_vault::clock::format_iso_ms(until) }),
        "s1",
    );
    let second = world.set(&scheduler, NOW);
    assert_eq!(second.all.len(), 1, "one alert per target");
    assert_eq!(second.all[0].fire_at_ms, until);
    assert!(!second.all[0].follows_device_zone);
    assert_ne!(second.all[0].notification_id, first.all[0].notification_id);
    assert!(
        second
            .cancel_delivered_ids
            .contains(&first.all[0].notification_id),
        "the old firing's banner is withdrawn"
    );
}

#[test]
fn a_trashed_event_has_its_pending_and_delivered_entries_cancelled() {
    let world = World::new();
    let event = world.event(2, "2026-11-26T12:00:00.000Z");
    world.remind(&event, 0);
    world.remind(&event, 120);
    let scheduler = Scheduler::new();
    let before = world.set(&scheduler, NOW - 1);
    assert_eq!(before.all.len(), 2, "two leads, two alerts");
    let (early, at_start) = (
        before.all[0].notification_id.clone(),
        before.all[1].notification_id.clone(),
    );

    let fired = world.set(&scheduler, NOW + 1);
    assert!(fired.live_ids.contains(&early), "the 10:00 lead has fired");
    scheduler.scheduled(
        &wire::NotificationsScheduled {
            permission: wire::NotificationPermission::Granted as i32,
            delivered: vec![wire::DeliveredNotification {
                notification_id: early.clone(),
                owner_vault_id: world.vault_id(),
                source_fingerprint: String::new(),
            }],
            ..wire::NotificationsScheduled::default()
        },
        &world.vault_id(),
    );

    common::command(
        &world.handle,
        "entity.trash",
        &json!({ "ids": [event] }),
        "t1",
    );
    let after = world.set(&scheduler, NOW + 1);
    assert!(after.all.is_empty(), "the pending alert is gone");
    assert!(!after.live_ids.contains(&early));
    assert!(
        after.cancel_delivered_ids.contains(&early),
        "the delivered banner is removed"
    );
    assert!(
        after.cancel_delivered_ids.contains(&at_start),
        "and the one still pending"
    );
}

#[test]
fn a_purged_event_cannot_keep_a_pending_or_delivered_alert() {
    let world = World::new();
    let event = world.event(3, "2026-11-27T12:00:00.000Z");
    world.remind(&event, 0);
    let scheduler = Scheduler::new();
    let before = world.set(&scheduler, NOW - 1);
    let id = before.all[0].notification_id.clone();
    scheduler.scheduled(
        &wire::NotificationsScheduled {
            permission: wire::NotificationPermission::Granted as i32,
            delivered: vec![wire::DeliveredNotification {
                notification_id: id.clone(),
                owner_vault_id: world.vault_id(),
                source_fingerprint: String::new(),
            }],
            ..wire::NotificationsScheduled::default()
        },
        &world.vault_id(),
    );

    common::command(
        &world.handle,
        "entity.trash",
        &json!({ "id": event }),
        "trash-for-purge",
    );
    common::command(
        &world.handle,
        "entity.purge",
        &json!({ "id": event }),
        "purge-event",
    );
    let after = world.set(&scheduler, NOW + 1);
    assert!(after.all.is_empty());
    assert!(!after.live_ids.contains(&id));
    assert!(after.cancel_delivered_ids.contains(&id));
}

#[test]
fn a_payment_that_asks_sounds_on_its_day_until_it_is_answered_and_can_be_snoozed() {
    let world = World::new();
    let owner = world.vault_id();
    let (account, repeat, added) = (id(810), id(811), id(812));
    world.run(
        "account.add",
        json!({"id": account, "title": "Everyday", "type": "checking", "currency": "INR"}),
    );
    let term = |mode: &str, title: &str| {
        json!({"starts_on": "2026-11-27", "rrule": "FREQ=MONTHLY", "mode": mode,
               "payment": {"title": title, "amount_minor": -3_200_000}})
    };
    for (id, mode, title) in [(&repeat, "ask", "Rent"), (&added, "auto", "Gym")] {
        world.run(
            "txn.add_repeat",
            json!({"id": id, "account_id": account, "term": term(mode, title)}),
        );
    }
    let scheduler = Scheduler::new();
    let set = world.set(&scheduler, NOW);
    let days: Vec<&str> = set
        .all
        .iter()
        .map(|held| held.reminder_id.as_str())
        .collect();
    assert_eq!(days, ["2026-11-27", "2026-12-27", "2027-01-27"]);
    let held = &set.all[0];
    assert_eq!(
        (held.title.as_str(), held.fire_local.as_str()),
        ("Rent", "2026-11-27T09:00")
    );
    assert!(held.follows_device_zone);
    assert_eq!(held.category_id, category_of(PAYMENT_KIND));
    let actions = &set
        .categories
        .iter()
        .find(|category| category.category_id == held.category_id)
        .expect("its buttons")
        .actions;
    assert!(
        actions
            .iter()
            .all(|action| action.verb == wire::NotificationVerb::Snooze as i32)
    );
    let route = |url: &str| {
        centraid_core::device::open_url::parse(url)
            .unwrap()
            .route_key()
    };
    assert_eq!(route(&held.open_url), Ok("money/due".to_owned()));
    assert_eq!(
        route(&held.snooze_url),
        Ok(format!("snooze/{repeat}/2026-11-27"))
    );

    scheduler.set_details(false);
    let masked = world.set(&scheduler, NOW);
    assert_eq!(masked.all[0].title, format!("A {PAYMENT_KIND} is due"));
    scheduler.set_details(true);

    let rang = NOW + DAY;
    world.clock.set_ms(rang);
    let live = world.set(&scheduler, rang).live_ids;
    assert_eq!(live, [id_of(&owner, &repeat, "2026-11-27T09:00")]);
    let mut later = press(
        "later",
        &owner,
        wire::NotificationVerb::Snooze,
        &repeat,
        rang,
    );
    later.reminder_id = "2026-11-27".to_owned();
    let runner = Real(&world.handle);
    let ledger = MemoryLedger::default();
    let ran = replay(&[later], &owner, rang, "UTC", &runner, &ledger);
    assert_eq!(ran[0].outcome, wire::NotifyPressOutcome::Applied as i32);
    let snoozed = world.set(&scheduler, rang);
    assert_eq!(snoozed.all[0].reminder_id, "2026-11-27");
    assert_eq!(snoozed.all[0].fire_at_ms, rang + HOUR);

    let answer = |day: &str, rev: i64| json!({"id": repeat, "expected_rev": rev, "day": day, "decision": "skip"});
    world.run("txn.respond_repeat", answer("2026-11-27", 1));
    let answered = world.set(&scheduler, rang);
    assert_eq!(answered.all[0].reminder_id, "2026-12-27");
    assert!(answered.live_ids.is_empty());
}

#[test]
fn a_locker_expiry_says_only_that_something_expires_and_names_nothing() {
    let world = World::new();
    let item = id(20);
    let added = world.run(
        "locker.add_item",
        json!({
            "item_id": item, "type": "passport", "title": "Passport",
            "fields": [{ "label": "Expiry", "kind": "date", "value": "2026-12-10" }]
        }),
    );
    let first = &added["fields"][0];
    let field = first
        .as_str()
        .map_or_else(|| first["id"].as_str().unwrap().to_owned(), str::to_owned);
    common::command(
        &world.handle,
        "reminder.add",
        &json!({ "entity_id": item, "field_id": field, "offset_min": 0 }),
        "r1",
    );
    let set = world.set(&Scheduler::new(), NOW);
    assert_eq!(set.all.len(), 1);
    let held = &set.all[0];
    assert_eq!(held.title, "An item in Locker expires soon");
    assert!(held.body.is_empty());
    for text in [&held.title, &held.body] {
        assert!(!text.contains("Passport") && !text.contains("Expiry"));
    }
    assert_eq!(held.category_id, "alert.locker_item");
}

#[test]
fn details_off_says_only_that_one_is_due() {
    let world = World::new();
    let event = world.event(3, "2026-11-27T15:00:00.000Z");
    world.remind(&event, 0);
    let scheduler = Scheduler::new();
    scheduler.set_details(false);
    let set = world.set(&scheduler, NOW);
    assert_eq!(set.all[0].title, "A event is due");
}

#[test]
fn production_notify_launch_advances_a_repeating_alert_before_reading_it() {
    let world = World::new();
    world.handle.attach_notify(Arc::new(English));
    let event = id(300);
    world.run(
        "event.propose",
        json!({
            "id": event,
            "title": "Weekly",
            "starts": "2026-11-20T10:00:00.000Z",
            "timing": "zoned",
            "zone": "UTC",
            "rule": "FREQ=WEEKLY"
        }),
    );
    world.remind(&event, 0);

    let launched = common::ask(
        &world.handle,
        wire::request::Kind::Notify(wire::NotifyRequest {
            kind: Some(wire::notify_request::Kind::Launched(wire::NotifyLaunched {
                pending_cap: 64,
                button_cap: 4,
                zone: "UTC".to_owned(),
                locale: "en".to_owned(),
                ..Default::default()
            })),
        }),
    );
    let wire::response::Kind::Notify(launched) = launched else {
        panic!("Notify Launched answered with NotifyResponse");
    };
    let first = launched.schedule.expect("launch returns the whole set");
    assert_eq!(first.all.len(), 1);
    assert!(!first.owner_vault_id.is_empty());
    assert_eq!(first.all[0].owner_vault_id, first.owner_vault_id);
    let first_id = first.all[0].notification_id.clone();

    // Cross the first firing without calling Vault::advance_alerts from the test.
    world.clock.advance_days(8);
    let refreshed = common::ask(
        &world.handle,
        wire::request::Kind::Notify(wire::NotifyRequest { kind: None }),
    );
    let wire::response::Kind::Notify(refreshed) = refreshed else {
        panic!("Notify refresh answered with NotifyResponse");
    };
    let next = refreshed
        .schedule
        .expect("the next weekly firing changes the desired set");
    assert_eq!(next.all.len(), 1);
    assert_ne!(next.all[0].notification_id, first_id);
    assert!(next.all[0].fire_at_ms > first.all[0].fire_at_ms);
}

#[test]
fn device_details_setting_masks_on_launch_and_unmasks_after_a_put() {
    let world = World::new();
    world.handle.attach_notify(Arc::new(English));
    let event = world.event(301, "2026-11-27T15:00:00.000Z");
    world.remind(&event, 0);

    let put_details = |value: &str| {
        centraid_core::rooms::RoomCtx::device_core_write(
            &*world.handle,
            "settings.details",
            Some(&json!({"v": 1, "value": value}).to_string()),
        )
        .expect("trusted Room setting write applies registered side effects");
    };
    put_details("off");

    let launched = common::ask(
        &world.handle,
        wire::request::Kind::Notify(wire::NotifyRequest {
            kind: Some(wire::notify_request::Kind::Launched(wire::NotifyLaunched {
                pending_cap: 64,
                button_cap: 4,
                zone: "UTC".to_owned(),
                locale: "en".to_owned(),
                ..Default::default()
            })),
        }),
    );
    let wire::response::Kind::Notify(launched) = launched else {
        panic!("Notify Launched answered with NotifyResponse");
    };
    let masked = launched.schedule.expect("launch returns the whole set");
    assert_eq!(masked.all[0].title, "A event is due");

    put_details("on");
    let mut visible = None;
    for _ in 0..100 {
        let event = world
            .handle
            .next_event(std::time::Duration::from_millis(20))
            .expect("event queue remains open");
        if let Some(wire::event::Kind::Notify(set)) = event.and_then(|event| event.kind)
            && set.all.first().is_some_and(|item| item.title == "Dentist")
        {
            visible = Some(set);
            break;
        }
    }
    let visible = visible.expect("settings change pushes the visible set");
    assert_eq!(visible.all[0].title, "Dentist");

    let device_dir = world.handle.path().with_file_name("vault.db.device");
    std::fs::write(device_dir.join("settings.details"), "not json")
        .expect("the test corrupts the stored preference");
    let corrupt = common::ask(
        &world.handle,
        wire::request::Kind::Notify(wire::NotifyRequest { kind: None }),
    );
    let wire::response::Kind::Notify(corrupt) = corrupt else {
        panic!("Notify refresh answered with NotifyResponse");
    };
    let masked = corrupt
        .schedule
        .expect("corrupt preference masks the next set");
    assert_eq!(masked.all[0].title, "A event is due");
}

#[test]
fn screen_notify_bridge_offers_asks_and_reads_os_facts_from_core_scheduler() {
    let world = World::new();
    world.handle.attach_notify(Arc::new(English));
    let owner = world.handle.device_vault_id();
    let offer = centraid_core::notify::Offer {
        notices: vec![Extra {
            id: "backup-stale:bridge-test".to_owned(),
            backup: true,
            fire_at_ms: NOW + HOUR,
            title: "Backup is behind".to_owned(),
            body: "Open Backup".to_owned(),
            opens: Opens::Backup,
        }],
        wanted: vec!["backup-stale:bridge-test".to_owned()],
    };
    let queue = world.handle.events();
    while queue.depth() < centraid_core::events::EVENT_QUEUE_CAP {
        assert!(queue.push(wire::Event::default()));
    }
    centraid_core::screens::ScreenCtx::notify_offer(&*world.handle, "backup", offer)
        .expect("screen producer reaches the Core scheduler");

    let scheduled = (0..=centraid_core::events::EVENT_QUEUE_CAP)
        .find_map(|_| {
            world
                .handle
                .next_event(std::time::Duration::ZERO)
                .expect("event queue remains open")
                .and_then(|event| match event.kind {
                    Some(wire::event::Kind::Notify(schedule)) => Some(*schedule),
                    _ => None,
                })
        })
        .expect("offer immediately reconciles through Notify event");
    assert_eq!(scheduled.all.len(), 1);
    assert_eq!(scheduled.all[0].owner_vault_id, owner);
    assert_eq!(
        scheduled.all[0].open_url,
        format!("centraid://open/backup?owner_vault_id={owner}")
    );

    centraid_core::screens::ScreenCtx::notify_ask_permission(&*world.handle)
        .expect("screen permission ask reaches the Core scheduler");
    let asked = (0..100)
        .find_map(|_| {
            world
                .handle
                .next_event(std::time::Duration::from_millis(10))
                .expect("event queue remains open")
                .and_then(|event| match event.kind {
                    Some(wire::event::Kind::Notify(schedule)) => Some(*schedule),
                    _ => None,
                })
        })
        .expect("permission ask reconciles through Notify event");
    assert!(asked.ask_permission);

    let facts = wire::NotificationsScheduled {
        permission: wire::NotificationPermission::Denied as i32,
        backup_channel_off: true,
        backup_channel_shown: "Backup alerts".to_owned(),
        held: 1,
        delivered: vec![wire::DeliveredNotification {
            notification_id: "private-item-id".to_owned(),
            source_fingerprint: "launch-fingerprint".to_owned(),
            owner_vault_id: owner,
        }],
        ..Default::default()
    };
    let _ = common::ask(
        &world.handle,
        wire::request::Kind::Notify(wire::NotifyRequest {
            kind: Some(wire::notify_request::Kind::Scheduled(facts.clone())),
        }),
    );
    assert_eq!(
        centraid_core::screens::ScreenCtx::notify_facts(&*world.handle),
        Some(wire::NotificationsScheduled {
            held: 0,
            delivered: Vec::new(),
            ..facts
        })
    );
}

#[test]
fn owner_bound_backup_link_opens_the_registered_room_and_rejects_a_foreign_owner() {
    #[derive(Clone)]
    struct Rooms(Arc<Mutex<Vec<wire::RoomOpen>>>);

    impl centraid_core::rooms::RoomHost for Rooms {
        fn call(
            &self,
            _ctx: &dyn centraid_core::rooms::RoomCtx,
            request: &wire::RoomRequest,
        ) -> centraid_core::Result<wire::RoomResponse> {
            let Some(wire::room_request::Kind::Open(open)) = request.kind.as_ref() else {
                panic!("test expects RoomOpen")
            };
            self.0.lock().unwrap().push(open.clone());
            Ok(wire::RoomResponse::default())
        }

        fn changed(&self, _ctx: &dyn centraid_core::rooms::RoomCtx, _tables: &[String]) {}

        fn fill(
            &self,
            _ctx: &dyn centraid_core::rooms::RoomCtx,
            _request: &wire::LockerFillRequest,
        ) -> centraid_core::Result<wire::LockerFillResponse> {
            panic!("test expects RoomOpen")
        }
    }

    let world = World::new();
    let opens = Arc::new(Mutex::new(Vec::new()));
    world.handle.attach_rooms(Arc::new(Rooms(opens.clone())));
    let owner = world.handle.device_vault_id();
    let request = |url: String| wire::Request {
        kind: Some(wire::request::Kind::Room(wire::RoomRequest {
            kind: Some(wire::room_request::Kind::Open(wire::RoomOpen {
                deep_link: url,
                ..Default::default()
            })),
        })),
    };
    world
        .handle
        .call(&request(
            centraid_core::device::open_url::backup_home_owned(&owner),
        ))
        .expect("matching owner-bound backup link opens");
    let opened = opens.lock().unwrap();
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0].key, "backup");
    assert_eq!(opened[0].owner_vault_id, owner);
    assert!(opened[0].deep_link.is_empty());
    drop(opened);

    let error = world
        .handle
        .call(&request(
            centraid_core::device::open_url::backup_home_owned("another-vault"),
        ))
        .expect_err("foreign owner is refused before RoomHost routing");
    assert!(error.to_string().contains("different vault"));
    assert_eq!(opens.lock().unwrap().len(), 1);
}

#[test]
fn the_platform_cap_is_filled_with_the_soonest_and_refilled_as_they_pass() {
    let world = World::new();
    for n in 0..5_i64 {
        let event = world.event(
            u64::try_from(30 + n).unwrap(),
            &centraid_vault::clock::format_iso_ms(NOW + (n + 1) * DAY),
        );
        world.remind(&event, 0);
    }
    let scheduler = Scheduler::new();
    scheduler.launched(&wire::NotifyLaunched {
        pending_cap: 3,
        button_cap: 4,
        zone: "UTC".into(),
        locale: "en".into(),
        ..Default::default()
    });
    let first = world.set(&scheduler, NOW);
    let fires: Vec<i64> = first.all.iter().map(|each| each.fire_at_ms).collect();
    assert_eq!(
        fires,
        [NOW + DAY, NOW + 2 * DAY, NOW + 2 * DAY],
        "two alerts held, the last slot says reminders are paused"
    );
    assert!(
        world.again(&scheduler, NOW).is_none(),
        "nothing moved, nothing is said"
    );
    let refilled = world.set(&scheduler, NOW + DAY + 1);
    let fires: Vec<i64> = refilled.all.iter().map(|each| each.fire_at_ms).collect();
    assert_eq!(
        fires,
        [NOW + 2 * DAY, NOW + 3 * DAY, NOW + 3 * DAY],
        "a refresh refills the cap"
    );
    let drained = world.set(&scheduler, NOW + 2 * DAY + 1);
    let fires: Vec<i64> = drained.all.iter().map(|each| each.fire_at_ms).collect();
    assert_eq!(
        fires,
        [NOW + 3 * DAY, NOW + 4 * DAY, NOW + 5 * DAY],
        "once every alert fits, nothing is paused"
    );
}

fn at_a_place(world: &World, n: u64, name: &str, due: Option<&str>) -> String {
    let task = id(n);
    let mut input = json!({
        "id": task, "title": "Buy milk", "location_name": name, "location_lat": 12.97,
        "location_lon": 77.59, "location_radius_m": 300, "location_proximity": "enter",
    });
    if let Some(due) = due {
        input["due"] = json!(due);
    }
    world.run("task.add", input);
    task
}

fn places_in(set: &wire::ScheduleNotifications) -> Vec<&str> {
    set.all
        .iter()
        .filter(|each| each.place.is_some())
        .map(|each| each.entity_id.as_str())
        .collect()
}

#[test]
fn a_place_alert_carries_its_place_and_no_moment_and_leaves_with_its_reminder() {
    let world = World::new();
    let task = at_a_place(&world, 70, "Corner Market", None);
    let scheduler = Scheduler::new();
    let first = world.set(&scheduler, NOW);
    let [held] = first.all.as_slice() else {
        panic!("one alert: {:?}", first.all);
    };
    assert_eq!(
        held.place,
        Some(wire::PendingPlace {
            lat: 12.97,
            lon: 77.59,
            radius_m: 300.0,
            leave: false,
        })
    );
    assert_eq!((held.fire_at_ms, held.fire_local.as_str()), (0, ""));
    assert_eq!(
        (held.title.as_str(), held.body.as_str()),
        ("Buy milk", "reached Corner Market")
    );
    assert_eq!(held.category_id, "alert.task");
    assert_eq!(
        (&held.entity_id, &held.reminder_id),
        (&task, &task),
        "Done and Snooze name the reminder itself"
    );
    let year = NOW + 365 * DAY;
    assert!(
        world
            .again(&scheduler, year)
            .is_none_or(|set| set.all == first.all && set.cancel_delivered_ids.is_empty()),
        "nothing ends it but the member"
    );

    world.run(
        "task.edit",
        json!({ "id": task, "location_name": "Corner Market", "location_lat": 12.97,
                "location_lon": 77.59, "location_radius_m": 300, "location_proximity": "leave" }),
    );
    let second = world.set(&scheduler, year);
    assert_eq!(second.all[0].body, "left Corner Market");
    assert_eq!(
        second.cancel_delivered_ids,
        std::slice::from_ref(&held.notification_id),
        "the arrival that rang comes down"
    );
    world.run("task.complete", json!({ "id": task }));
    let third = world.set(&scheduler, year);
    assert!(third.all.is_empty());
    assert_eq!(
        third.cancel_delivered_ids,
        [second.all[0].notification_id.clone()]
    );
}

#[test]
fn a_phone_that_watches_few_places_takes_the_soonest_due_and_then_the_newest() {
    let world = World::new();
    let undated = at_a_place(&world, 71, "Library", None);
    let newer = at_a_place(&world, 72, "Bank", None);
    let later = at_a_place(&world, 73, "Market", Some("2026-12-04"));
    let sooner = at_a_place(&world, 74, "Pharmacy", Some("2026-12-01"));
    let event = world.event(75, "2026-11-28T09:00:00.000Z");
    world.remind(&event, 0);
    let scheduler = Scheduler::new();
    let launch = |places: u32| {
        scheduler.launched(&wire::NotifyLaunched {
            zone: "UTC".into(),
            place_cap: places,
            ..Default::default()
        });
        world.set(&scheduler, NOW)
    };
    let set = launch(3);
    let mut watched = [later.as_str(), sooner.as_str(), newer.as_str()];
    watched.sort_unstable();
    let mut held = places_in(&set);
    held.sort_unstable();
    assert_eq!(held, watched);
    assert_eq!(set.all.len(), 4, "a timed alert keeps its own slot");
    let two = launch(1);
    assert_eq!(places_in(&two), [sooner.as_str()]);
    assert!(places_in(&launch(4)).contains(&undated.as_str()));
}

#[test]
fn a_place_alert_that_is_snoozed_rings_again_at_its_time_and_still_watches() {
    use wire::NotifyPressOutcome as O;
    let world = World::new();
    let task = at_a_place(&world, 76, "Corner Market", None);
    let owner = world.vault_id();
    let scheduler = Scheduler::new();
    let first = world.set(&scheduler, NOW);
    let mut snooze = press("p", &owner, wire::NotificationVerb::Snooze, &task, NOW);
    snooze.reminder_id.clone_from(&first.all[0].reminder_id);
    let ran = replay(
        &[snooze],
        &owner,
        NOW,
        "UTC",
        &Real(&world.handle),
        &MemoryLedger::default(),
    );
    assert_eq!(outcomes(&ran), [O::Applied as i32]);
    let second = world.set(&scheduler, NOW);
    assert_eq!(places_in(&second), [task.as_str()]);
    let timed = second.all.iter().find(|each| each.place.is_none());
    assert_eq!(timed.expect("the snooze").fire_at_ms, NOW + HOUR);
    assert!(
        second
            .cancel_delivered_ids
            .contains(&first.all[0].notification_id),
        "the one that rang comes down"
    );
    let crossing = world
        .handle
        .with_vault(|vault| {
            vault
                .read(|c| centraid_vault::alerts::notices_for(c, &[task.as_str()]))
                .map_err(Into::into)
        })
        .unwrap();
    let notice = crossing.values().next().expect("the snooze's words");
    assert_eq!(
        (notice.place.as_deref(), notice.crossing.as_deref()),
        (Some("Corner Market"), Some("enter"))
    );
    world.run("task.complete", json!({ "id": task }));
    assert!(world.set(&scheduler, NOW).all.is_empty());
}

#[test]
fn a_place_alert_with_details_off_names_no_reminder_and_no_place() {
    let world = World::new();
    at_a_place(&world, 77, "Corner Market", None);
    let scheduler = Scheduler::new();
    scheduler.set_details(false);
    let set = world.set(&scheduler, NOW);
    assert_eq!(set.all[0].title, "A task is due");
    assert!(set.all[0].body.is_empty());
}

#[test]
fn a_full_cap_ends_with_reminders_paused_at_the_last_alert_held() {
    let world = World::new();
    for n in 0..4_i64 {
        let event = world.event(
            u64::try_from(40 + n).unwrap(),
            &centraid_vault::clock::format_iso_ms(NOW + (n + 1) * DAY),
        );
        world.remind(&event, 0);
    }
    let scheduler = Scheduler::new();
    scheduler.launched(&wire::NotifyLaunched {
        pending_cap: 3,
        button_cap: 4,
        zone: "UTC".into(),
        locale: "en".into(),
        ..Default::default()
    });
    let set = world.set(&scheduler, NOW);
    assert_eq!(set.all.len(), 3);
    let paused = &set.all[2];
    assert_eq!(
        paused.notification_id,
        centraid_core::notify::desired::paused_id(&world.vault_id())
    );
    assert_eq!(paused.title, "Reminders paused");
    assert!(!paused.follows_device_zone);
    assert_eq!(paused.body, "Open Centraid to keep reminders coming.");
    assert_eq!(
        paused.fire_at_ms, set.all[1].fire_at_ms,
        "it sounds with the last alert held, before the first one dropped"
    );
    assert!(paused.category_id.is_empty(), "no buttons");
    assert_eq!(paused.thread_id, "reminders");
}

#[test]
fn past_floating_alerts_do_not_consume_the_future_pending_cap() {
    let world = World::new();
    for (n, time, ends) in [
        (70, "2026-11-26T09:00", "2026-11-26T10:00"),
        (71, "2026-11-26T09:30", "2026-11-26T10:30"),
        (72, "2026-11-26T11:00", "2026-11-26T12:00"),
        (73, "2026-11-26T12:00", "2026-11-26T13:00"),
        (74, "2026-11-26T13:00", "2026-11-26T14:00"),
    ] {
        let event = id(n);
        world.run(
            "event.propose",
            json!({
                "id": event,
                "title": format!("Floating {n}"),
                "starts": time,
                "ends": ends,
                "timing": "floating"
            }),
        );
        world.remind(&event, 0);
    }
    let scheduler = Scheduler::new();
    scheduler.launched(&wire::NotifyLaunched {
        pending_cap: 3,
        button_cap: 4,
        zone: "UTC".into(),
        locale: "en".into(),
        ..Default::default()
    });

    let set = world.set(&scheduler, NOW);
    let fires: Vec<i64> = set.all.iter().map(|notice| notice.fire_at_ms).collect();
    assert!(set.all.iter().all(|notice| notice.follows_device_zone));
    assert_eq!(fires, [NOW + HOUR, NOW + 2 * HOUR, NOW + 3 * HOUR]);
}

#[test]
fn the_first_bill_requests_permission_on_opt_in_even_before_the_scheduling_window() {
    let world = World::new();
    let bill = id(81);
    world.run(
        "task.add",
        json!({
            "id": bill, "title": "Pay power", "due": "2027-03-26",
            "reminders": [1440], "capture": {"tags": ["bill"]}
        }),
    );
    let scheduler = Scheduler::new();
    let passive = world.set(&scheduler, NOW);
    assert!(passive.all.is_empty());
    assert!(!passive.ask_permission);
    scheduler.scheduled(
        &wire::NotificationsScheduled {
            permission: wire::NotificationPermission::NotAsked as i32,
            ..Default::default()
        },
        &world.vault_id(),
    );
    scheduler.ask_permission();
    let prompt = world.set(&scheduler, NOW);
    assert!(prompt.ask_permission);
    assert!(prompt.all.is_empty());
    scheduler.scheduled(
        &wire::NotificationsScheduled {
            permission: wire::NotificationPermission::Granted as i32,
            ..Default::default()
        },
        &world.vault_id(),
    );
    scheduler.ask_permission();
    assert!(!world.set(&scheduler, NOW).ask_permission);
    let after_restart = world.set(&Scheduler::new(), NOW + 40 * DAY);
    assert!(!after_restart.ask_permission);
    assert_eq!(after_restart.all.len(), 1);
    assert_eq!(after_restart.all[0].entity_id, bill);
    assert_eq!(after_restart.all[0].fire_local, "2027-03-25T09:00");
}

#[test]
fn a_long_contact_cadence_asks_only_on_opt_in_and_respects_a_refusal() {
    let world = World::new();
    let person = id(82);
    world.run(
        "person.add",
        json!({"id": person, "title": "Rosa", "cadence_days": 180}),
    );
    world.run(
        "reminder.add",
        json!({"entity_id": person, "cadence": true, "offset_min": 0}),
    );
    let scheduler = Scheduler::new();
    assert!(!world.set(&scheduler, NOW).ask_permission);
    scheduler.ask_permission();
    let prompt = world.set(&scheduler, NOW);
    assert!(prompt.ask_permission);
    assert!(prompt.all.is_empty());
    let denied = wire::NotificationsScheduled {
        permission: wire::NotificationPermission::Denied as i32,
        ..Default::default()
    };
    scheduler.scheduled(&denied, &world.vault_id());
    assert!(!world.set(&scheduler, NOW).ask_permission);
    scheduler.ask_permission();
    assert!(world.again(&scheduler, NOW).is_none());
    let later = world.set(&scheduler, NOW + 100 * DAY);
    assert!(!later.ask_permission);
    assert_eq!(later.all.len(), 1);
    assert_eq!(later.all[0].entity_id, person);
    let reopened = Scheduler::new();
    reopened.scheduled(&denied, &world.vault_id());
    reopened.ask_permission();
    assert!(!world.set(&reopened, NOW).ask_permission);
}

fn born(world: &World, n: u64, title: &str, date: &str) -> (String, String) {
    let person = id(n);
    world.run("person.add", json!({ "id": person, "title": title }));
    let date = world.run(
        "person.add_date",
        json!({ "id": person, "date": date, "kind": "birthday" }),
    )["date_id"]
        .as_str()
        .unwrap()
        .to_owned();
    (person, date)
}

fn birthdays(world: &World, input: &Value) {
    let key = format!("birthdays-{input}");
    common::command(&world.handle, "person.set_birthday_alerts", input, &key);
}

fn held(set: &wire::ScheduleNotifications) -> Vec<(&str, &str)> {
    set.all
        .iter()
        .map(|each| (each.fire_local.as_str(), each.entity_id.as_str()))
        .collect()
}

#[test]
fn one_choice_alerts_for_every_birthday_and_a_reminder_set_by_hand_stands_in_for_it() {
    let world = World::new();
    let (ana, _) = born(&world, 10, "Ana", "1992-11-27");
    let (ravi, ravi_date) = born(&world, 11, "Ravi", "--12-10");
    let (mia, _) = born(&world, 12, "Mia", "2000-02-29");
    let (tom, _) = born(&world, 13, "Tom", "--07-01");
    let scheduler = Scheduler::new();
    assert!(
        world.set(&scheduler, NOW).all.is_empty(),
        "off until chosen"
    );

    birthdays(
        &world,
        &json!({ "on": true, "minute": 480, "before_days": 7, "people": [] }),
    );
    scheduler.ask_permission();
    let set = world.set(&scheduler, NOW);
    assert!(set.ask_permission);
    assert_eq!(
        held(&set),
        [
            ("2026-11-27T08:00", ana.as_str()),
            ("2026-12-03T08:00", &ravi),
            ("2026-12-10T08:00", &ravi),
            ("2027-02-21T08:00", &mia),
        ],
        "Mia's is kept on 28 February, past the 90 days; Tom's is further still"
    );
    assert!(set.all.iter().all(|each| each.follows_device_zone));
    let in_spring = world.set(&scheduler, NOW + 90 * DAY);
    assert_eq!(held(&in_spring)[0], ("2027-02-28T08:00", mia.as_str()));
    assert!(!held(&in_spring).iter().any(|(_, who)| *who == tom));

    world.run(
        "reminder.add",
        json!({ "entity_id": ravi, "date_id": ravi_date, "offset_min": 1440 }),
    );
    birthdays(
        &world,
        &json!({ "on": true, "minute": 480, "before_days": 7,
                 "people": [{ "id": ana, "remind": false }] }),
    );
    let set = world.set(&scheduler, NOW);
    assert_eq!(
        held(&set),
        [
            ("2026-12-09T09:00", ravi.as_str()),
            ("2027-02-21T08:00", &mia)
        ]
    );
}

#[test]
fn a_birthday_alert_that_rang_stays_and_a_snooze_moves_it_alone() {
    let world = World::new();
    let (ana, date) = born(&world, 10, "Ana", "--11-27");
    born(&world, 11, "Ravi", "--11-27");
    birthdays(
        &world,
        &json!({ "on": true, "minute": 540, "before_days": null, "people": [] }),
    );
    let scheduler = Scheduler::new();
    let first = world.set(&scheduler, NOW);
    let rang = first
        .all
        .iter()
        .find(|each| each.entity_id == ana)
        .unwrap()
        .notification_id
        .clone();
    let later = NOW + DAY;
    world.clock.set_ms(later);
    assert!(world.set(&scheduler, later).live_ids.contains(&rang));

    let until = later + 3 * HOUR;
    let result = press_snooze(&world, &ana, &date, until, "s1");
    assert!(result, "a birthday the choice covers can be snoozed");
    let moved = world.set(&scheduler, later);
    assert_eq!(moved.all.len(), 1);
    assert_eq!(moved.all[0].fire_at_ms, until);
    assert_eq!(moved.all[0].entity_id, ana);
    assert!(moved.cancel_delivered_ids.contains(&rang));
    assert_eq!(moved.live_ids.len(), 1, "Ravi's banner stays");

    world.run(
        "person.edit_date",
        json!({ "date_id": date, "date": "--12-20" }),
    );
    let edited = world.set(&scheduler, later);
    assert_eq!(held(&edited), [("2026-12-20T09:00", ana.as_str())]);
}

fn press_snooze(world: &World, person: &str, date: &str, until: i64, key: &str) -> bool {
    world
        .handle
        .command(
            "alert.snooze",
            &json!({ "entity_id": person, "reminder_id": date,
                     "until": centraid_vault::clock::format_iso_ms(until) }),
            key,
        )
        .is_ok_and(|outcome| outcome.status == centraid_vault::CommandStatus::Executed)
}

#[test]
fn a_full_cap_of_birthdays_ends_with_reminders_paused() {
    let world = World::new();
    for n in 0..6 {
        born(
            &world,
            20 + n,
            &format!("P{n}"),
            &format!("--12-0{}", n + 1),
        );
    }
    birthdays(
        &world,
        &json!({ "on": true, "minute": 540, "before_days": 1, "people": [] }),
    );
    let scheduler = Scheduler::new();
    scheduler.launched(&wire::NotifyLaunched {
        pending_cap: 5,
        zone: "UTC".to_owned(),
        ..Default::default()
    });
    let set = world.set(&scheduler, NOW);
    assert_eq!(set.all.len(), 5);
    assert!(
        set.all
            .iter()
            .any(|each| each.notification_id.starts_with("paused|"))
    );
}

#[test]
fn asking_without_a_future_alert_does_not_prompt() {
    let world = World::new();
    let scheduler = Scheduler::new();
    scheduler.ask_permission();
    let empty = world.set(&scheduler, NOW);
    assert!(!empty.ask_permission);
    assert!(empty.all.is_empty());
}

#[test]
fn the_backups_stale_notice_rides_its_own_channel_and_the_permission_is_asked_once() {
    let world = World::new();
    let event = world.event(40, "2026-11-27T15:00:00.000Z");
    world.remind(&event, 0);
    let scheduler = Scheduler::new();
    scheduler.offer(
        "backup",
        centraid_core::notify::Offer {
            notices: vec![Extra {
                id: "backup|stale|g1".into(),
                backup: true,
                fire_at_ms: NOW + 3 * DAY,
                title: "Your backup is a week old".into(),
                body: "Open Centraid to back up.".into(),
                opens: Opens::Backup,
            }],
            wanted: vec!["backup|stale|g0".into()],
        },
    );
    scheduler.ask_permission();
    let set = world.set(&scheduler, NOW);
    let stale = set
        .all
        .iter()
        .find(|each| each.notification_id.ends_with("|backup|stale|g1"))
        .unwrap();
    assert_eq!(stale.channel_id, "backup");
    assert!(!stale.follows_device_zone);
    assert_eq!(stale.thread_id, "backup");
    assert!(set.ask_permission, "a set that holds something asks the OS");
    scheduler.scheduled(
        &wire::NotificationsScheduled {
            permission: wire::NotificationPermission::Granted as i32,
            ..wire::NotificationsScheduled::default()
        },
        &world.vault_id(),
    );
    world.remind(&event, 5);
    let later = world.set(&scheduler, NOW + 1);
    assert!(!later.ask_permission, "granted: it does not ask again");
}

struct Real<'a>(&'a Handle);

impl Runner for Real<'_> {
    fn run(&self, name: &str, input: &Value, key: &str) -> Result<Ran, String> {
        match self.0.command(name, input, key) {
            Ok(outcome) if outcome.status == centraid_vault::CommandStatus::Executed => {
                Ok(Ran::Done)
            }
            Ok(outcome) => Ok(Ran::Declined(outcome.reason.unwrap_or_default())),
            Err(error) => Err(error.to_string()),
        }
    }

    fn snooze_cycle(&self, _until_ms: i64) -> Result<Ran, String> {
        Ok(Ran::Declined(String::new()))
    }
}

fn press(
    id: &str,
    owner_vault_id: &str,
    verb: wire::NotificationVerb,
    entity: &str,
    at_ms: i64,
) -> wire::NotifyPress {
    wire::NotifyPress {
        id: id.to_owned(),
        verb: verb as i32,
        entity_id: entity.to_owned(),
        reminder_id: String::new(),
        snooze: "60m".to_owned(),
        at_ms,
        key: format!("key-{id}"),
        owner_vault_id: owner_vault_id.to_owned(),
    }
}

fn reminder_in(set: &wire::ScheduleNotifications, entity: &str) -> String {
    let held = set.all.iter().find(|each| each.entity_id == entity);
    held.expect("its alert").reminder_id.clone()
}

fn outcomes(results: &[wire::NotifyPressResult]) -> Vec<i32> {
    results.iter().map(|each| each.outcome).collect()
}

#[test]
fn replaying_the_outbox_is_idempotent() {
    use wire::NotifyPressOutcome as O;
    let world = World::new();
    let task = world.task(50, "2026-11-27T09:00:00.000Z");
    let event = world.event(51, "2026-11-28T09:00:00.000Z");
    world.remind(&event, 0);
    let owner_vault_id = world.vault_id();
    let mut presses = vec![
        press(
            "p1",
            &owner_vault_id,
            wire::NotificationVerb::Done,
            &task,
            NOW,
        ),
        press(
            "p2",
            &owner_vault_id,
            wire::NotificationVerb::Snooze,
            &event,
            NOW,
        ),
    ];
    let device = Checked::new(MemoryStore::default());
    let runner = Real(&world.handle);

    let scheduler = Scheduler::new();
    let before = world.set(&scheduler, NOW);
    assert_eq!(before.all.len(), 2, "the task's alert and the event's");
    presses[1].reminder_id = reminder_in(&before, &event);

    for invalid in [r#"{"v":2,"ids":["prior"]}"#, r#"{"v":1,"ids":[1]}"#] {
        let raw = MemoryStore::default();
        centraid_core::device::DeviceStore::put(&raw, "notify.applied", invalid)
            .expect("fixture ledger");
        let device = Checked::new(raw);
        let refused = replay(
            &presses,
            &owner_vault_id,
            NOW,
            "UTC",
            &runner,
            &DeviceLedger(&device),
        );
        assert_eq!(outcomes(&refused), [O::Refused as i32; 2]);
        assert_eq!(
            device.get("notify.applied").expect("ledger").as_deref(),
            Some(invalid)
        );
        assert!(world.again(&scheduler, NOW).is_none());
    }
    let first = replay(
        &presses,
        &owner_vault_id,
        NOW + 1000,
        "UTC",
        &runner,
        &DeviceLedger(&device),
    );
    assert_eq!(outcomes(&first), [O::Applied as i32, O::Applied as i32]);
    let held = world.set(&scheduler, NOW + 1000);
    assert_eq!(held.all.len(), 1, "a done task has no alert left");
    assert_eq!(held.all[0].entity_id, event);
    assert_eq!(
        held.all[0].fire_at_ms,
        NOW + HOUR,
        "the event's alert moved an hour on"
    );

    // A new ledger adapter models a restarted Service; the registered Device value survives.
    let second = replay(
        &presses,
        &owner_vault_id,
        NOW + 2000,
        "UTC",
        &runner,
        &DeviceLedger(&device),
    );
    assert_eq!(outcomes(&second), [O::Already as i32, O::Already as i32]);

    let lost = replay(
        &presses,
        &owner_vault_id,
        NOW + 3000,
        "UTC",
        &runner,
        &MemoryLedger::default(),
    );
    assert_eq!(
        outcomes(&lost),
        [O::Applied as i32, O::Applied as i32],
        "a lost local ledger retries the durable command keys without changing the vault"
    );
    let after = world.again(&scheduler, NOW + 3000);
    assert!(
        after.is_none(),
        "running the presses again under their keys changed nothing: {after:?}"
    );
    assert!(
        DeviceLedger(&device)
            .has("p1")
            .expect("read applied ledger")
    );
}

#[test]
fn a_late_press_from_another_vault_is_settled_without_running_after_restart() {
    use wire::NotifyPressOutcome as O;
    let vault_a = World::with_key_index("notify-vault-a", 0);
    let vault_b = World::with_key_index("notify-vault-b", 1);
    let same_task_id = id(880);
    vault_a.task(880, "2026-11-27T09:00:00.000Z");
    vault_b.task(880, "2026-11-27T09:00:00.000Z");
    let owner_a = vault_a.vault_id();
    let owner_b = vault_b.vault_id();
    assert_ne!(owner_a, owner_b);

    let path_b = vault_b.handle.path().to_path_buf();
    vault_b.handle.close();
    vault_b
        .handle
        .close_file()
        .expect("the old handle releases its file");
    let reopened_b = Core::open(CoreConfig::new(&path_b).with_seed(common::seed(), 1))
        .expect("vault B reopens after the shell restart");
    reopened_b.attach_notify(Arc::new(English));
    let stale = press(
        "press-from-a",
        &owner_a,
        wire::NotificationVerb::Done,
        &same_task_id,
        NOW,
    );
    let response = common::ask(
        &reopened_b,
        wire::request::Kind::Notify(wire::NotifyRequest {
            kind: Some(wire::notify_request::Kind::Presses(wire::NotifyPresses {
                items: vec![stale],
            })),
        }),
    );
    let wire::response::Kind::Notify(response) = response else {
        panic!("notification press returns NotifyResponse");
    };
    assert_eq!(response.results.len(), 1);
    assert_eq!(response.results[0].owner_vault_id, owner_a);
    assert_eq!(response.results[0].outcome, O::WrongVault as i32);

    let still_open = reopened_b
        .command(
            "task.complete",
            &json!({"id": same_task_id}),
            "prove-not-completed",
        )
        .expect("the task was not completed by the stale press");
    assert_eq!(still_open.status, centraid_vault::CommandStatus::Executed);
}

#[test]
fn a_launch_is_answered_with_the_whole_set_even_when_the_event_stream_gave_it_first() {
    let world = World::new();
    world.handle.attach_notify(Arc::new(English));
    world.task(883, "2026-11-27T09:00:00.000Z");
    for _ in 0..2 {
        let response = common::ask(
            &world.handle,
            wire::request::Kind::Notify(wire::NotifyRequest {
                kind: Some(wire::notify_request::Kind::Launched(
                    wire::NotifyLaunched::default(),
                )),
            }),
        );
        let wire::response::Kind::Notify(response) = response else {
            panic!("a launch returns NotifyResponse");
        };
        let schedule = response.schedule.expect("the whole set");
        assert_eq!(schedule.owner_vault_id, world.vault_id());
        assert_eq!(schedule.all.len(), 1);
    }
}

#[test]
fn a_press_is_answered_with_the_whole_set_even_when_another_reader_heard_it_first() {
    use wire::NotifyPressOutcome as O;
    let world = World::new();
    world.handle.attach_notify(Arc::new(English));
    world.task(881, "2026-11-27T09:00:00.000Z");
    world.task(882, "2026-11-27T10:00:00.000Z");
    let done = press(
        "press-done",
        &world.vault_id(),
        wire::NotificationVerb::Done,
        &id(881),
        NOW,
    );
    for outcome in [O::Applied, O::Already] {
        let response = common::ask(
            &world.handle,
            wire::request::Kind::Notify(wire::NotifyRequest {
                kind: Some(wire::notify_request::Kind::Presses(wire::NotifyPresses {
                    items: vec![done.clone()],
                })),
            }),
        );
        let wire::response::Kind::Notify(response) = response else {
            panic!("notification press returns NotifyResponse");
        };
        assert_eq!(response.results[0].outcome, outcome as i32);
        let schedule = response.schedule.expect("the whole set");
        assert_eq!(schedule.all.len(), 1);
        assert!(schedule.all[0].open_url.contains(&id(882)));
    }
}

#[test]
fn a_snooze_pressed_long_ago_has_expired_and_a_press_on_a_missing_item_is_declined() {
    use wire::NotifyPressOutcome as O;
    let world = World::new();
    let runner = Real(&world.handle);
    let ledger = MemoryLedger::default();
    let owner_vault_id = world.vault_id();
    let old = press(
        "p1",
        &owner_vault_id,
        wire::NotificationVerb::Snooze,
        &id(99),
        NOW - 3 * HOUR,
    );
    let gone = press(
        "p2",
        &owner_vault_id,
        wire::NotificationVerb::Done,
        &id(98),
        NOW,
    );
    let out = replay(&[old, gone], &owner_vault_id, NOW, "UTC", &runner, &ledger);
    assert_eq!(out[0].outcome, O::Expired as i32);
    assert_eq!(out[1].outcome, O::Expired as i32);
    assert!(
        !out[1].sentence.is_empty(),
        "the vault's own sentence comes back"
    );
}

#[test]
fn the_desired_function_reads_the_same_set_as_the_scheduler() {
    let world = World::new();
    let event = world.event(60, "2026-11-27T15:00:00.000Z");
    world.remind(&event, 0);
    let owner_vault_id = world.vault_id();
    let direct = world
        .handle
        .with_vault(|vault| {
            vault
                .read(|c| {
                    Ok(desired(
                        c,
                        &Inputs {
                            now_ms: NOW,
                            owner_vault_id: &owner_vault_id,
                            zone: "UTC",
                            twelve: false,
                            cap: 64,
                            place_cap: 20,
                            details: true,
                            words: &English,
                            extras: &[],
                        },
                    ))
                })
                .map_err(Into::into)
        })
        .unwrap()
        .unwrap();
    let via = world.set(&Scheduler::new(), NOW);
    assert_eq!(direct.all, via.all);
}

fn widget(world: &World) -> serde_json::Value {
    let store = world.handle.device().unwrap();
    serde_json::from_str(&store.get("widget.today").unwrap().expect("a snapshot")).unwrap()
}

fn refresh_widget(world: &World) -> bool {
    refresh_widget_at(world, NOW, "UTC")
}

fn refresh_widget_at(world: &World, now: i64, zone: &str) -> bool {
    let store = world.handle.device().unwrap();
    world
        .handle
        .with_vault(|vault| {
            let owner_vault_id = world.handle.device_vault_id();
            vault
                .read(|c| {
                    Ok(centraid_core::device::widget::refresh(
                        c,
                        &store,
                        now,
                        zone,
                        &owner_vault_id,
                        &English,
                        false,
                    ))
                })
                .map_err(Into::into)
        })
        .unwrap()
        .unwrap()
}

#[test]
fn the_today_widget_projects_recurrences_and_their_occurrence_exceptions() {
    let world = World::new();
    let daily = world.recurring_event(
        700,
        "Daily",
        "2026-11-24T10:00:00.000Z",
        "zoned",
        Some("UTC"),
        "FREQ=DAILY",
    );
    world.occurrence(
        &daily,
        "2026-11-26T10:00:00",
        "override",
        json!({ "title": "Daily title override" }),
    );
    let skipped = world.recurring_event(
        701,
        "Skipped",
        "2026-11-24T12:00:00.000Z",
        "zoned",
        Some("UTC"),
        "FREQ=DAILY",
    );
    world.occurrence(&skipped, "2026-11-26T12:00:00", "skip", json!({}));
    let moved = world.recurring_event(
        702,
        "Moved",
        "2026-11-20T14:00:00.000Z",
        "zoned",
        Some("UTC"),
        "FREQ=WEEKLY",
    );
    world.occurrence(
        &moved,
        "2026-11-20T14:00:00",
        "override",
        json!({
            "starts": "2026-11-26T15:00:00.000Z",
            "ends": "2026-11-26T15:30:00.000Z",
            "timing": "zoned",
            "title": "Moved into today"
        }),
    );

    assert!(refresh_widget(&world));
    let snapshot = widget(&world);
    assert_eq!(snapshot["summary"], "2 events, 0 tasks");
    let titles: Vec<&str> = snapshot["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| line["text"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["Daily title override", "Moved into today"]);
    assert!(
        snapshot["lines"]
            .as_array()
            .unwrap()
            .iter()
            .all(|line| line["url"].as_str().unwrap().contains(&world.vault_id()))
    );
}

#[test]
fn the_today_widget_uses_member_day_dst_and_multiday_occurrence_ranges() {
    let world = World::new();
    let zoned = world.recurring_event(
        710,
        "Zoned after DST",
        "2026-10-31T09:00",
        "zoned",
        Some("America/Los_Angeles"),
        "FREQ=DAILY",
    );
    let floating = world.recurring_event(
        711,
        "Floating",
        "2026-11-01T08:00",
        "floating",
        None,
        "FREQ=DAILY",
    );
    let all_day = id(712);
    world.run(
        "event.propose",
        json!({
            "id": all_day,
            "title": "Multi-day all day",
            "starts": "2026-10-31",
            "ends": "2026-11-02",
            "timing": "all-day",
            "rule": "FREQ=DAILY"
        }),
    );

    let now =
        centraid_vault::time::recurrence::parse_instant_ms("2026-11-01T16:30:00.000Z").unwrap();
    assert!(refresh_widget_at(&world, now, "America/Los_Angeles"));
    let snapshot = widget(&world);
    assert_eq!(snapshot["day"], "2026-11-01");
    assert_eq!(snapshot["summary"], "4 events, 0 tasks");
    let titles: Vec<&str> = snapshot["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| line["text"].as_str().unwrap())
        .collect();
    assert!(titles.contains(&"Floating"));
    assert!(titles.contains(&"Multi-day all day"));
    let zone = centraid_vault::time::FireZone::named("America/Los_Angeles").unwrap();
    let from = centraid_domain::civil::day_start(&zone, "2026-11-01").unwrap();
    let to = centraid_domain::civil::day_start(&zone, "2026-11-02").unwrap();
    let direct = world
        .handle
        .with_vault(|vault| {
            vault
                .read(|connection| {
                    Ok(centraid_domain::glance::today(
                        connection,
                        &centraid_domain::glance::Day {
                            day: "2026-11-01",
                            from: &from,
                            to: &to,
                            floating_from: "2026-11-01T00:00",
                            floating_to: "2026-11-01T23:59",
                            hidden_calendars: &std::collections::BTreeSet::new(),
                            zone: &zone,
                        },
                    )?)
                })
                .map_err(Into::into)
        })
        .unwrap();
    assert_eq!(direct.events.len(), 4);
    assert!(
        direct
            .events
            .iter()
            .any(|item| { item.id == zoned && item.at == "2026-11-01T17:00:00.000Z" })
    );
    assert!(direct.events.iter().any(|item| item.id == floating));
    assert_eq!(
        direct
            .events
            .iter()
            .filter(|item| item.id == all_day)
            .count(),
        2,
        "both overlapping occurrences of the multi-day all-day series are counted"
    );
}

#[test]
fn today_includes_late_member_day_floating_and_future_anchor_moved_occurrences() {
    let world = World::new();
    let late_floating = world.recurring_event(
        720,
        "Late floating occurrence",
        "2026-11-27T23:59",
        "floating",
        None,
        "FREQ=DAILY",
    );
    let future_anchor = world.recurring_event(
        721,
        "Future anchor",
        "2026-11-30T09:00",
        "floating",
        None,
        "FREQ=DAILY",
    );
    world.occurrence(
        &future_anchor,
        "2026-11-30T09:00",
        "override",
        json!({
            "starts": "2026-11-27T23:59",
            "ends": "2026-11-28T00:30",
            "timing": "floating",
            "title": "Moved from future anchor"
        }),
    );

    let now =
        centraid_vault::time::recurrence::parse_instant_ms("2026-11-26T12:00:00.000Z").unwrap();
    assert!(refresh_widget_at(&world, now, "Pacific/Kiritimati"));
    let snapshot = widget(&world);
    assert_eq!(snapshot["day"], "2026-11-27");
    assert_eq!(snapshot["summary"], "2 events, 0 tasks");
    let titles: Vec<&str> = snapshot["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| line["text"].as_str().unwrap())
        .collect();
    assert!(titles.contains(&"Late floating occurrence"));
    assert!(titles.contains(&"Moved from future anchor"));
    let lines = snapshot["lines"].as_array().unwrap();
    for (title, id) in [
        ("Late floating occurrence", &late_floating),
        ("Moved from future anchor", &future_anchor),
    ] {
        let line = lines
            .iter()
            .find(|line| line["text"] == title)
            .expect("each occurrence has a titled widget line");
        assert_eq!(
            line["url"],
            centraid_core::device::open_url::link_owned("event", id, &world.vault_id())
        );
    }
}

#[test]
fn widget_orders_floating_and_zoned_events_by_member_instant_with_id_ties() {
    let world = World::new();
    let zoned_late = id(730);
    let floating_early = id(731);
    let zoned_tie = id(732);
    world.run(
        "event.propose",
        json!({
            "id": zoned_late,
            "title": "Zoned 09Z",
            "starts": "2026-11-01T09:00:00.000Z",
            "timing": "zoned",
            "zone": "UTC"
        }),
    );
    world.run(
        "event.propose",
        json!({
            "id": floating_early,
            "title": "Floating 10",
            "starts": "2026-11-01T10:00",
            "timing": "floating"
        }),
    );
    world.run(
        "event.propose",
        json!({
            "id": zoned_tie,
            "title": "Zoned 01Z",
            "starts": "2026-11-01T01:00:00.000Z",
            "timing": "zoned",
            "zone": "UTC"
        }),
    );

    let now =
        centraid_vault::time::recurrence::parse_instant_ms("2026-11-01T04:00:00.000Z").unwrap();
    assert!(refresh_widget_at(&world, now, "Asia/Tokyo"));
    let snapshot = widget(&world);
    let titles: Vec<&str> = snapshot["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| line["text"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["Floating 10", "Zoned 01Z", "Zoned 09Z"]);
    let urls: Vec<&str> = snapshot["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| line["url"].as_str().unwrap())
        .collect();
    assert_eq!(
        urls,
        [
            centraid_core::device::open_url::link_owned(
                "event",
                &floating_early,
                &world.vault_id()
            ),
            centraid_core::device::open_url::link_owned("event", &zoned_tie, &world.vault_id()),
            centraid_core::device::open_url::link_owned("event", &zoned_late, &world.vault_id())
        ]
    );
}

#[test]
fn the_widget_snapshot_names_todays_items_with_their_links_and_a_trash_clears_it_at_once() {
    let world = World::new();
    let event = world.event(70, "2026-11-26T15:00:00.000Z");
    let task = world.task(71, "2026-11-26T18:00:00.000Z");
    world.event(72, "2026-11-27T09:00:00.000Z");
    assert!(refresh_widget(&world));
    let snapshot = widget(&world);
    assert_eq!(snapshot["v"], 1);
    assert_eq!(snapshot["day"], "2026-11-26");
    assert_eq!(snapshot["summary"], "1 events, 1 tasks");
    let urls: Vec<&str> = snapshot["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| line["url"].as_str().unwrap())
        .collect();
    assert_eq!(
        urls,
        [
            centraid_core::device::open_url::link_owned("event", &event, &world.vault_id()),
            centraid_core::device::open_url::link_owned("task", &task, &world.vault_id())
        ]
    );
    assert!(
        !refresh_widget(&world),
        "an unchanged snapshot is not written again"
    );

    common::command(
        &world.handle,
        "entity.trash",
        &json!({ "ids": [event] }),
        "t1",
    );
    assert!(refresh_widget(&world));
    let after = widget(&world);
    assert_eq!(after["summary"], "0 events, 1 tasks");
    assert_eq!(
        after["lines"].as_array().unwrap().len(),
        1,
        "the trashed event is gone"
    );
}

#[test]
fn changing_visible_calendars_updates_both_widget_days_without_an_event_edit() {
    let world = World::new();
    world.event(820, "2026-11-26T13:00:00.000Z");
    world.task(821, "2026-11-26T18:00:00.000Z");
    world.recurring_event(
        822,
        "Daily",
        "2026-11-25T17:30",
        "floating",
        None,
        "FREQ=DAILY",
    );
    world.run(
        "event.propose",
        json!({
            "id": id(823), "title": "Leave", "starts": "2026-11-01",
            "ends": "2026-11-30", "timing": "all-day"
        }),
    );
    let future = world.recurring_event(
        824,
        "Future",
        "2026-11-30T12:00",
        "floating",
        None,
        "FREQ=DAILY",
    );
    world.occurrence(
        &future,
        "2026-11-30T12:00",
        "override",
        json!({
            "starts": "2026-11-27T12:00", "ends": "2026-11-27T13:00",
            "timing": "floating", "title": "Rescheduled"
        }),
    );
    world.handle.attach_notify(Arc::new(English));
    refresh_widget(&world);
    let before = widget(&world);
    assert_eq!(before["summary"], "3 events, 1 tasks");
    assert_eq!(before["tomorrow"].as_array().unwrap().len(), 3);
    let set_hidden = |hidden: &[&str]| {
        centraid_core::rooms::RoomCtx::device_core_write(
            &*world.handle,
            "view.calendar.hidden",
            Some(&json!({"v": 1, "hidden": hidden}).to_string()),
        )
        .unwrap();
    };
    set_hidden(&[centraid_vault::model::DEFAULT_CALENDAR_ID]);
    let hidden = widget(&world);
    assert_eq!(hidden["summary"], "0 events, 1 tasks");
    assert_eq!(hidden["lines"], before["reminders"]);
    assert_eq!(hidden["tomorrow"], json!([]));
    assert!(!refresh_widget(&world));
    set_hidden(&[]);
    assert_eq!(widget(&world), before);
}

#[test]
fn notify_launch_refreshes_widget_for_a_new_day_without_a_vault_commit() {
    let world = World::new();
    world.handle.attach_notify(Arc::new(English));
    world.event(75, "2026-11-26T15:00:00.000Z");
    let launched = || {
        common::ask(
            &world.handle,
            wire::request::Kind::Notify(wire::NotifyRequest {
                kind: Some(wire::notify_request::Kind::Launched(wire::NotifyLaunched {
                    pending_cap: 64,
                    button_cap: 4,
                    zone: "UTC".to_owned(),
                    locale: "en".to_owned(),
                    ..Default::default()
                })),
            }),
        )
    };

    let first = launched();
    assert!(matches!(first, wire::response::Kind::Notify(_)));
    assert_eq!(widget(&world)["day"], "2026-11-26");
    world.clock.advance_days(1);

    // No event/task commit occurs between these launches. The wall clock alone changes Today.
    let next_day = launched();
    assert!(matches!(next_day, wire::response::Kind::Notify(_)));
    assert_eq!(widget(&world)["day"], "2026-11-27");
    assert_eq!(widget(&world)["summary"], "Nothing today");
}

#[test]
fn notify_launch_writes_both_widget_snapshots_with_no_commit() {
    let world = World::new();
    world.handle.attach_notify(Arc::new(English));
    let store = world.handle.device().unwrap();
    assert_eq!(store.get("widget.health").unwrap(), None);
    assert_eq!(store.get("widget.today").unwrap(), None);

    let launched = common::ask(
        &world.handle,
        wire::request::Kind::Notify(wire::NotifyRequest {
            kind: Some(wire::notify_request::Kind::Launched(wire::NotifyLaunched {
                pending_cap: 64,
                button_cap: 4,
                zone: "UTC".to_owned(),
                locale: "en".to_owned(),
                ..Default::default()
            })),
        }),
    );
    assert!(matches!(launched, wire::response::Kind::Notify(_)));
    let health: serde_json::Value = serde_json::from_str(
        &store
            .get("widget.health")
            .unwrap()
            .expect("a Health snapshot"),
    )
    .unwrap();
    assert_eq!(health["title"], "Health");
    assert!(store.get("widget.today").unwrap().is_some());
    let mut wakes = 0;
    while let Some(event) = world.handle.next_event(std::time::Duration::ZERO).unwrap() {
        if let Some(wire::event::Kind::Change(change)) = event.kind
            && change.table == "widget.snapshots"
        {
            wakes += 1;
        }
    }
    assert_eq!(wakes, 1);
}

fn widget_wakes(world: &World) -> usize {
    std::iter::from_fn(|| world.handle.next_event(std::time::Duration::ZERO).unwrap())
        .filter(|event| {
            matches!(&event.kind, Some(wire::event::Kind::Change(change)) if change.table == "widget.snapshots")
        })
        .count()
}

#[test]
fn asking_again_for_placed_widgets_changes_nothing_and_wakes_nobody() {
    let world = World::new();
    world.handle.attach_notify(Arc::new(English));
    world.event(76, "2026-11-26T15:00:00.000Z");
    world.run(
        "medicine.add",
        json!({"id": id(77), "name": "Vitamin D", "plan": {
            "starts_on": "2026-01-01", "dose": "1 tablet", "rule": "FREQ=DAILY", "times": ["08:00", "21:00"]}}),
    );
    for ahead in [false, true] {
        let placed = || {
            world.clock.advance_ms(1_000);
            let request = wire::MemberWidgetRequest {
                owner_vault_id: world.vault_id(),
                time_zone: "UTC".into(),
                operation: Some(wire::member_widget_request::Operation::Replace(
                    wire::MemberWidgetPlacements {
                        ids: [
                            "today/small",
                            "today/large",
                            "reminders/small",
                            "health/small",
                        ]
                        .map(str::to_owned)
                        .to_vec(),
                        ahead,
                    },
                )),
                ..Default::default()
            };
            let asked = wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(wire::room_request::Kind::MemberWidgets(request)),
            });
            match common::ask(&world.handle, asked) {
                wire::response::Kind::Room(answer) => {
                    answer.member_widgets.unwrap().snapshot.unwrap()
                }
                other => panic!("{other:?}"),
            }
        };
        let first = placed();
        widget_wakes(&world);
        for _ in 0..3 {
            assert_eq!(placed(), first);
        }
        assert_eq!(widget_wakes(&world), 0);

        world.run(
            "task.add",
            json!({"id": id(78 + u64::from(ahead)), "title": "Oat milk", "due": "2026-11-26"}),
        );
        assert_eq!(widget_wakes(&world), 1);
        assert_ne!(placed(), first);
        assert_eq!(widget_wakes(&world), 0);
    }
}

#[test]
fn refreshing_a_new_owner_discards_the_old_placed_widget_snapshot() {
    use base64::Engine as _;
    use prost::Message as _;
    let world = World::new();
    let store = world.handle.device().unwrap();
    let previous = wire::MemberWidgetSnapshot {
        owner_vault_id: "other".into(),
        cards: vec![wire::MemberWidgetCard {
            label: "Private".into(),
            ..Default::default()
        }],
        ahead: false,
    };
    let encoded = base64::engine::general_purpose::STANDARD.encode(previous.encode_to_vec());
    let old = serde_json::json!({"v":1,"owner_vault_id":"other","snapshot":encoded});
    store
        .put_core_owned("widget.member", &old.to_string())
        .unwrap();
    assert!(refresh_widget(&world));
    assert!(store.get("widget.member").unwrap().is_none());
}

#[test]
fn notify_launch_on_a_core_without_a_vault_returns_rebootstrap_required() {
    let dir = tempfile::tempdir().unwrap();
    let handle = Core::open(CoreConfig::new(dir.path().join("unpaired.db"))).unwrap();
    handle.attach_notify(Arc::new(English));
    let device = handle.device().unwrap();
    device
        .put_core_owned("widget.today", r#"{"v":1,"owner_vault_id":"old"}"#)
        .unwrap();
    device
        .put_core_owned("widget.health", r#"{"v":1,"owner_vault_id":"old"}"#)
        .unwrap();

    device
        .put_core_owned("widget.member", r#"{"v":1,"owner_vault_id":"old"}"#)
        .unwrap();
    let error = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Notify(wire::NotifyRequest {
                kind: Some(wire::notify_request::Kind::Launched(wire::NotifyLaunched {
                    pending_cap: 64,
                    button_cap: 4,
                    zone: "UTC".to_owned(),
                    locale: "en".to_owned(),
                    ..Default::default()
                })),
            })),
        })
        .expect_err("a launched schedule cannot be read without a vault");
    assert!(matches!(error, centraid_core::CoreError::Unpaired));
    assert_eq!(
        error.code(),
        wire::ErrorCode::NoVault,
        "the shell can distinguish this authoritative no-vault refusal from an empty schedule"
    );
    assert_eq!(device.get("widget.today").unwrap(), None);
    assert_eq!(device.get("widget.member").unwrap(), None);
    assert_eq!(device.get("widget.health").unwrap(), None);
}

#[test]
fn desired_batches_multiple_alerts_in_order() {
    let world = World::new();
    for i in 0..20_u64 {
        let day = 27 + (i / 10);
        let hour = 10 + (i % 10);
        let event = world.event(100 + i, &format!("2026-11-{day:02}T{hour:02}:00:00.000Z"));
        world.remind(&event, 15);
    }

    let result = world
        .handle
        .with_vault(|vault| {
            let owner = vault.vault_id().unwrap().unwrap();
            vault
                .read(|connection| {
                    Ok(desired(
                        connection,
                        &Inputs {
                            now_ms: NOW,
                            owner_vault_id: &owner,
                            zone: "UTC",
                            twelve: false,
                            cap: 64,
                            place_cap: 20,
                            details: true,
                            words: &English,
                            extras: &[],
                        },
                    ))
                })
                .map_err(Into::into)
        })
        .unwrap()
        .unwrap();

    assert_eq!(result.all.len(), 20);
    assert!(
        result
            .all
            .windows(2)
            .all(|pair| pair[0].fire_at_ms <= pair[1].fire_at_ms),
        "batched alerts remain ordered soonest-first"
    );
    assert!(
        result
            .all
            .iter()
            .all(|item| item.category_id == "alert.event")
    );
}

#[test]
fn the_up_next_widget_carries_times_and_tomorrow() {
    let world = World::new();
    world.event(710, "2026-11-26T15:30:00.000Z");
    world.event(711, "2026-11-27T09:30:00.000Z");
    world.run(
        "event.propose",
        json!({ "id": id(712), "title": "Holiday", "starts": "2026-11-27", "timing": "all-day" }),
    );

    assert!(refresh_widget(&world));
    let snapshot = widget(&world);
    assert_eq!(snapshot["nothing_else"], "Nothing else today");
    assert_eq!(snapshot["tomorrow_label"], "Tomorrow");
    let today = snapshot["lines"].as_array().unwrap();
    assert_eq!(today.len(), 1);
    assert_eq!(today[0]["time"], "15:30");
    assert_eq!(today[0]["all_day"], false);
    assert_eq!(today[0]["at_ms"], NOW + 5 * HOUR + 30 * 60_000);
    let tomorrow: Vec<(&str, &str)> = snapshot["tomorrow"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| {
            (
                line["time"].as_str().unwrap(),
                line["text"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(tomorrow, [("09:30", "Dentist"), ("All day", "Holiday")]);
}

#[test]
fn reminders_are_counted_independently_of_up_next_and_quick_add_belongs_to_the_vault() {
    use centraid_core::device::open_url;
    let world = World::new();
    for n in 0..6 {
        world.event(720 + n, "2026-11-26T11:00:00.000Z");
        world.task(730 + n, "2026-11-26T12:00:00.000Z");
    }
    assert!(refresh_widget(&world));
    let snapshot = widget(&world);
    assert!(
        snapshot["lines"]
            .as_array()
            .unwrap()
            .iter()
            .all(|line| line["kind"] == "event")
    );
    assert_eq!(snapshot["reminder_count"], 6);
    assert_eq!(snapshot["reminder_summary"], "6 today");
    let rows = snapshot["reminders"].as_array().unwrap();
    assert_eq!(rows.len(), 4);
    assert!(
        rows.iter()
            .all(|line| line["kind"] == "task" && line["time"] == "12:00")
    );
    let target = open_url::parse(snapshot["quick_add_url"].as_str().unwrap()).unwrap();
    assert_eq!(
        target.owner_vault_id.as_deref(),
        snapshot["owner_vault_id"].as_str()
    );
    assert_eq!(target.route_key().unwrap(), "reminders/inbox/new");
    let unowned = open_url::parse("centraid://open/task/new").unwrap();
    assert_eq!(unowned.route_key(), Err(open_url::Refused::BadOwner));
}
