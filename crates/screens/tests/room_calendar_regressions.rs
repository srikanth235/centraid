use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_domain::apps::{calendar as calendar_reads, entity as entity_reads};
use centraid_domain::read::{Args, Read, Reader};
use centraid_screens::room::{Done, Door, Refused, Rooms};
use centraid_vault::clock::{FixedClock, SeededIds};

#[path = "../../vault/tests/common/event_schema_fault.rs"]
mod event_schema_fault;

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_781_517_600_000;

fn phone(dir: &std::path::Path) -> Handle {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("the vector parses")
        .seed();
    let handle = Core::open(
        CoreConfig::new(dir.join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new("calendar-regressions")),
            ),
    )
    .expect("the core opens");
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("it founds");
    centraid_screens::attach(&handle);
    handle
}

fn reader(handle: &Handle) -> Reader {
    let path = handle
        .with_vault(|vault| Ok(vault.path().to_owned()))
        .expect("vault path");
    Reader::open(path).expect("registered read reader")
}

fn read_all<R>(reader: &Reader, read: &Read<R>, mut args: Args) -> Vec<R> {
    let mut rows = Vec::new();
    loop {
        let answer = reader.run(read, &args).expect("registered read succeeds");
        rows.extend(answer.rows);
        let Some(cursor) = answer.next else {
            break;
        };
        args = args.after(cursor);
    }
    rows
}

fn event_by_title(handle: &Handle, title: &str) -> calendar_reads::EventDetail {
    let reader = reader(handle);
    let id = read_all(
        &reader,
        &entity_reads::TITLES_BY_KIND_PAGE,
        Args::new().text("kind", "event"),
    )
    .into_iter()
    .find(|entity| entity.title == title)
    .expect("event title exists")
    .id;
    reader
        .run(&calendar_reads::BY_ID, &Args::new().text("id", id))
        .expect("event detail read")
        .rows
        .into_iter()
        .next()
        .expect("event detail exists")
}

fn occurrence_snapshot(row: &calendar_reads::OccurrenceOverride) -> serde_json::Value {
    serde_json::json!({
        "exists": true,
        "series_timing": row.series_timing,
        "cancelled": row.cancelled,
        "starts": row.starts,
        "ends": row.ends,
        "timing": row.timing,
        "zone": row.zone,
        "title": row.title,
        "description": row.description,
        "url": row.url,
        "conference_url": row.conference_url,
        "location": row.location,
        "lat": row.lat,
        "lon": row.lon,
        "place_id": row.place_id,
    })
}

fn recurring_named(handle: &Handle, title: &str) -> usize {
    let reader = reader(handle);
    read_all(
        &reader,
        &calendar_reads::RECURRING,
        Args::new().text("high", "2027-01-01T00:00:00.000Z"),
    )
    .iter()
    .filter(|event| event.title == title)
    .count()
}

fn room_call(handle: &Handle, kind: wire::room_request::Kind) -> Vec<wire::RoomShown> {
    let answer = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(kind),
            })),
        })
        .expect("room call answers")
        .kind
        .expect("an answer");
    match answer {
        wire::response::Kind::Room(response) => response.shown,
        other => panic!("not a room response: {other:?}"),
    }
}

fn open(handle: &Handle) -> wire::RoomShown {
    room_call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: "calendar".to_owned(),
            tab: "calendar".to_owned(),
            root: true,
            ..Default::default()
        }),
    )
    .remove(0)
}

fn send(handle: &Handle, instance: u64, kind: wire::room_event::Kind) -> wire::RoomShown {
    let event_name = format!("{kind:?}");
    let mut shown = room_call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent { kind: Some(kind) }),
        }),
    );
    assert!(
        !shown.is_empty(),
        "send event {event_name} for instance {instance} returned no shown room"
    );
    shown.remove(0)
}

fn tap(selector_id: &str) -> wire::room_event::Kind {
    wire::room_event::Kind::Tap(wire::RoomTap {
        selector_id: selector_id.to_owned(),
    })
}

fn command(handle: &Handle, name: &str, input: serde_json::Value, key: &str) {
    let outcome = handle.command(name, &input, key).expect("command runs");
    assert_eq!(
        outcome.status,
        centraid_vault::CommandStatus::Executed,
        "{name}: {:?}",
        outcome.reason
    );
}

struct CalendarRetryDoor {
    handle: Handle,
    path: PathBuf,
    invokes: AtomicUsize,
    undo_generation: AtomicU64,
}

impl Door for CalendarRetryDoor {
    fn undo_generation(&self) -> u64 {
        self.undo_generation.load(Ordering::SeqCst)
    }

    fn act(&self, act: &centraid_screens::room::Act) -> Result<Done, Refused> {
        let sequence = self.invokes.fetch_add(1, Ordering::SeqCst);
        let outcome = self
            .handle
            .command(&act.name, &act.input, &format!("calendar-retry-{sequence}"))
            .map_err(|error| Refused(error.to_string()))?;
        if outcome.status != centraid_vault::CommandStatus::Executed {
            return Err(Refused(
                outcome
                    .reason
                    .unwrap_or_else(|| "the command was not executed".to_owned()),
            ));
        }
        self.undo_generation.fetch_add(1, Ordering::SeqCst);
        Ok(Done {
            sentence: "Event saved".to_owned(),
            undo: false,
            supersedes_undo: true,
            output: Some(outcome.output),
        })
    }

    fn undo(&self) -> Result<Done, Refused> {
        Err(Refused("Undo is not part of this retry fixture".to_owned()))
    }

    fn now_ms(&self) -> i64 {
        NOW
    }

    fn time_zone(&self) -> Option<centraid_vault::time::FireZone> {
        centraid_vault::time::FireZone::named("Etc/UTC").ok()
    }

    fn reader(&self) -> Result<Reader, Refused> {
        Reader::open(&self.path).map_err(|error| Refused(error.to_string()))
    }
}

fn change_text(selector_id: &str, seq: u64, value: &str) -> wire::room_event::Kind {
    wire::room_event::Kind::Change(wire::RoomChange {
        selector_id: selector_id.to_owned(),
        seq,
        value: Some(wire::room_change::Value::Text(value.to_owned())),
    })
}

fn change_moment(selector_id: &str, seq: u64, value: &str) -> wire::room_event::Kind {
    wire::room_event::Kind::Change(wire::RoomChange {
        selector_id: selector_id.to_owned(),
        seq,
        value: Some(wire::room_change::Value::Moment(value.to_owned())),
    })
}

fn open_room(handle: &Handle, key: &str, time_zone: &str) -> wire::RoomShown {
    room_call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: "calendar".to_owned(),
            root: false,
            time_zone: time_zone.to_owned(),
            ..Default::default()
        }),
    )
    .remove(0)
}

fn device_get(handle: &Handle, key: &str) -> Option<String> {
    let answer = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Device(wire::DeviceRequest {
                kind: Some(wire::device_request::Kind::Get(wire::DeviceGet {
                    key: key.to_owned(),
                })),
            })),
        })
        .expect("device get answers");
    match answer.kind {
        Some(wire::response::Kind::Device(response)) if response.found => Some(response.value),
        Some(wire::response::Kind::Device(_)) => None,
        other => panic!("not a device response: {other:?}"),
    }
}

fn choose_view(handle: &Handle, shown: &wire::RoomShown, view: &str) -> wire::RoomShown {
    let room = shown.room.as_ref().expect("room");
    let header_menus = room
        .header
        .iter()
        .flat_map(|header| header.keys.iter())
        .filter_map(|key| key.menu.as_ref());
    let grid_menus = room
        .state
        .iter()
        .filter_map(|state| match state {
            wire::room::State::Ready(ready) => Some(&ready.blocks),
            _ => None,
        })
        .flatten()
        .filter_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::CalendarGrid(grid)) => grid.view_menu.as_ref(),
            _ => None,
        });
    let item = header_menus
        .chain(grid_menus)
        .flat_map(|menu| menu.sections.iter())
        .flat_map(|section| section.items.iter())
        .find(|item| item.selector_id.ends_with(&format!("/{view}")))
        .expect("the view menu offers the view")
        .selector_id
        .clone();
    send(handle, shown.instance, tap(&item))
}

fn select_day(handle: &Handle, shown: &wire::RoomShown, day: &str) -> wire::RoomShown {
    let room = shown.room.as_ref().expect("room");
    let grid = room
        .state
        .as_ref()
        .and_then(|state| match state {
            wire::room::State::Ready(ready) => Some(&ready.blocks),
            _ => None,
        })
        .and_then(|blocks| {
            blocks.iter().find_map(|block| match block.kind.as_ref() {
                Some(wire::room_block::Kind::CalendarGrid(grid)) => Some(grid),
                _ => None,
            })
        })
        .expect("calendar grid");
    send(
        handle,
        shown.instance,
        wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
            selector_id: grid.create_selector_id.clone(),
            kind: Some(wire::room_canvas_event::Kind::CalendarDay(
                wire::RoomCalendarPickDay {
                    day: day.to_owned(),
                },
            )),
        }),
    )
}

fn grid(shown: &wire::RoomShown) -> &wire::RoomCalendarGrid {
    shown
        .room
        .as_ref()
        .expect("room")
        .state
        .as_ref()
        .and_then(|state| match state {
            wire::room::State::Ready(ready) => Some(&ready.blocks),
            _ => None,
        })
        .and_then(|blocks| {
            blocks.iter().find_map(|block| match block.kind.as_ref() {
                Some(wire::room_block::Kind::CalendarGrid(grid)) => Some(grid),
                _ => None,
            })
        })
        .expect("calendar grid")
}

fn form_moment<'a>(shown: &'a wire::RoomShown, selector: &str) -> &'a wire::RoomMoment {
    let blocks = shown
        .room
        .as_ref()
        .and_then(|room| room.state.as_ref())
        .and_then(|state| match state {
            wire::room::State::Ready(ready) => Some(&ready.blocks),
            _ => None,
        })
        .expect("ready form blocks");
    blocks
        .iter()
        .filter_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Form(form)) => Some(&form.fields),
            _ => None,
        })
        .flatten()
        .find(|field| field.selector_id == selector)
        .and_then(|field| match field.input.as_ref() {
            Some(wire::room_field::Input::Moment(moment)) => Some(moment),
            _ => None,
        })
        .expect("moment field")
}

fn form_text(shown: &wire::RoomShown, selector: &str) -> String {
    let blocks = shown
        .room
        .as_ref()
        .and_then(|room| room.state.as_ref())
        .and_then(|state| match state {
            wire::room::State::Ready(ready) => Some(&ready.blocks),
            _ => None,
        })
        .expect("ready form blocks");
    blocks
        .iter()
        .filter_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Form(form)) => Some(&form.fields),
            _ => None,
        })
        .flatten()
        .find(|field| field.selector_id == selector)
        .and_then(|field| match field.input.as_ref() {
            Some(wire::room_field::Input::Text(text)) => Some(text.value.clone()),
            _ => None,
        })
        .expect("text field")
}

#[test]
fn month_navigation_keeps_the_selected_day_after_a_short_month() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    command(
        &handle,
        "event.propose",
        serde_json::json!({
            "id":"01900000-0000-7000-8000-000000000499",
            "title":"Standup",
            "starts":"2026-06-01T09:00",
            "ends":"2026-06-01T09:30",
            "timing":"floating"
        }),
        "seed-standup",
    );
    let root = open(&handle);
    let january = select_day(&handle, &root, "2026-01-31");
    let january = choose_view(&handle, &january, "month");
    let february = send(&handle, january.instance, tap("cal/next"));
    assert_eq!(grid(&february).anchor_day, "2026-02-28");
    let march = send(&handle, february.instance, tap("cal/next"));
    assert_eq!(grid(&march).anchor_day, "2026-03-31");
}

#[test]
fn week_navigation_displays_the_monday_first_civil_week() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    command(
        &handle,
        "event.propose",
        serde_json::json!({
            "id":"01900000-0000-7000-8000-000000000499",
            "title":"Standup",
            "starts":"2026-06-01T09:00",
            "ends":"2026-06-01T09:30",
            "timing":"floating"
        }),
        "seed-standup",
    );
    let root = open(&handle);
    let selected = select_day(&handle, &root, "2026-06-17");
    let week = choose_view(&handle, &selected, "week");
    let week_grid = grid(&week);
    assert_eq!(
        week_grid.days.first().map(|day| day.day.as_str()),
        Some("2026-06-15")
    );
    assert_eq!(
        week_grid.days.last().map(|day| day.day.as_str()),
        Some("2026-06-21")
    );
    assert_eq!(
        week_grid
            .days
            .iter()
            .filter(|day| day.selected)
            .map(|day| day.day.as_str())
            .collect::<Vec<_>>(),
        ["2026-06-17"]
    );
}

#[test]
fn weekly_series_expands_each_occurrence_in_the_visible_month() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    command(
        &handle,
        "event.propose",
        serde_json::json!({
            "id":"01900000-0000-7000-8000-000000000401",
            "title":"Weekly review",
            "starts":"2026-06-01T09:00",
            "ends":"2026-06-01T09:30",
            "timing":"floating",
            "rule":"FREQ=WEEKLY"
        }),
        "seed-weekly-review",
    );
    let root = open(&handle);
    let selected = select_day(&handle, &root, "2026-06-17");
    let month = choose_view(&handle, &selected, "month");
    let dates = [
        "2026-06-01",
        "2026-06-08",
        "2026-06-15",
        "2026-06-22",
        "2026-06-29",
    ];
    for date in dates {
        let day = grid(&month)
            .days
            .iter()
            .find(|day| day.day == date)
            .expect("date is in month");
        assert_eq!(
            day.items
                .iter()
                .filter(|item| item.title == "Weekly review")
                .count(),
            1,
            "series occurrence on {date}"
        );
    }
}

#[test]
fn one_day_time_edit_preserves_occurrence_fields_and_undo_restores_exact_row() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    const EVENT: &str = "01900000-0000-7000-8000-000000000499";
    const DAY: &str = "2026-06-22T09:00";
    command(
        &handle,
        "event.propose",
        serde_json::json!({
            "id": EVENT,
            "title": "Weekly review",
            "starts": "2026-06-01T09:00",
            "ends": "2026-06-01T09:30",
            "timing": "floating",
            "rule": "FREQ=WEEKLY",
            "reminders": [15]
        }),
        "seed-occurrence-edit",
    );
    command(
        &handle,
        "event.edit_occurrence",
        serde_json::json!({
            "id": EVENT,
            "original_start": DAY,
            "action": "override",
            "starts": DAY,
            "ends": "2026-06-22T09:30",
            "timing": "floating",
            "title": "",
            "description": "",
            "url": "",
            "location": "Meeting room"
        }),
        "seed-occurrence-override",
    );
    let reader = reader(&handle);
    let mut before = reader
        .run(
            &calendar_reads::OCCURRENCE_BY_KEY,
            &Args::new()
                .text("series_id", EVENT)
                .text("original_start", DAY),
        )
        .expect("occurrence read")
        .rows
        .into_iter()
        .next()
        .expect("stored override");
    let expected_rev = reader
        .run(&entity_reads::REVISION_HEAD, &Args::new().text("id", EVENT))
        .expect("event revision read")
        .rows
        .first()
        .expect("event revision exists")
        .seq;
    command(
        &handle,
        "event.edit_occurrence",
        serde_json::json!({
            "id": EVENT,
            "original_start": DAY,
            "action": "override",
            "expected_rev": expected_rev,
            "expected_current": occurrence_snapshot(&before),
            "preserve_exact": true,
            "starts": before.starts.clone(),
            "ends": before.ends.clone(),
            "timing": before.timing.clone(),
            "zone": before.zone.clone(),
            "title": before.title.clone(),
            "description": before.description.clone(),
            "url": before.url.clone(),
            "location": "  Meeting room  ",
            "place_id": before.place_id.clone(),
        }),
        "seed-occurrence-legacy-whitespace",
    );
    before.location = Some("  Meeting room  ".to_owned());

    let detail = open_room(
        &handle,
        &format!("calendar/event/{EVENT}/occurrence/{DAY}"),
        "Etc/UTC",
    );
    let editor = send(&handle, detail.instance, tap("menu/edit"));
    let editor_text =
        centraid_screens::room::snapshot::render(editor.room.as_ref().expect("editor room"));
    assert!(editor_text.contains("Edit this day"), "{editor_text}");
    assert!(editor_text.contains("Guests, reminders, links, and calendar stay with the series"));
    let _ = send(
        &handle,
        editor.instance,
        change_moment("field/starts", 1, "2026-06-22T10:00"),
    );
    let _ = send(
        &handle,
        editor.instance,
        change_moment("field/ends", 1, "2026-06-22T10:30"),
    );
    let saved = send(&handle, editor.instance, tap("form/save"));
    let status = saved
        .room
        .as_ref()
        .and_then(|room| room.status_line.as_ref())
        .expect("save status");
    assert!(!status.refused, "{}", status.sentence);
    assert_eq!(status.action_label, "Undo");
    let saved_seq = status.seq;
    assert!(saved_seq > 0, "a drawn line carries its sequence number");
    let changed = reader
        .run(
            &calendar_reads::OCCURRENCE_BY_KEY,
            &Args::new()
                .text("series_id", EVENT)
                .text("original_start", DAY),
        )
        .expect("changed occurrence read")
        .rows
        .into_iter()
        .next()
        .expect("override remains");
    assert_eq!(changed.starts.as_deref(), Some("2026-06-22T10:00"));
    assert_eq!(changed.ends.as_deref(), Some("2026-06-22T10:30"));
    assert_eq!(changed.title.as_deref(), Some(""));
    assert_eq!(changed.description.as_deref(), Some(""));
    assert_eq!(changed.url.as_deref(), Some(""));
    assert_eq!(changed.location.as_deref(), Some("  Meeting room  "));
    assert_eq!(changed.series_timing, "floating");
    assert!(
        reader
            .run(
                &calendar_reads::OCCURRENCE_BY_KEY,
                &Args::new()
                    .text("series_id", EVENT)
                    .text("original_start", "2026-06-29T09:00"),
            )
            .expect("adjacent occurrence read")
            .rows
            .is_empty(),
        "the edit does not alter another day"
    );
    let undone = send(&handle, saved.instance, tap("status/undo"));
    let undo_status = undone
        .room
        .as_ref()
        .and_then(|room| room.status_line.as_ref())
        .expect("undo status");
    assert!(!undo_status.refused, "{}", undo_status.sentence);
    assert!(
        undo_status.seq > saved_seq,
        "the next line has a later sequence number"
    );
    let restored = reader
        .run(
            &calendar_reads::OCCURRENCE_BY_KEY,
            &Args::new()
                .text("series_id", EVENT)
                .text("original_start", DAY),
        )
        .expect("restored occurrence read")
        .rows
        .into_iter()
        .next()
        .expect("override restored");
    assert_eq!(restored, before);
    assert_eq!(
        reader
            .run(
                &calendar_reads::REMINDERS,
                &Args::new().text("event_id", EVENT)
            )
            .expect("series reminder remains")
            .rows
            .len(),
        1
    );
}

#[test]
fn one_day_edit_guards_same_occurrence_changes_and_undo_restores_the_external_override() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    const EVENT: &str = "01900000-0000-7000-8000-000000000498";
    const DAY: &str = "2026-06-22T09:00";
    command(
        &handle,
        "event.propose",
        serde_json::json!({
            "id": EVENT,
            "title": "Weekly review",
            "starts": "2026-06-01T09:00",
            "ends": "2026-06-01T09:30",
            "timing": "floating",
            "rule": "FREQ=WEEKLY"
        }),
        "seed-occurrence-stale",
    );
    let occurrence_read = || {
        reader(&handle)
            .run(
                &calendar_reads::OCCURRENCE_BY_KEY,
                &Args::new()
                    .text("series_id", EVENT)
                    .text("original_start", DAY),
            )
            .expect("occurrence read")
            .rows
    };
    assert!(
        occurrence_read().is_empty(),
        "initial day inherits the series"
    );

    let detail = open_room(
        &handle,
        &format!("calendar/event/{EVENT}/occurrence/{DAY}"),
        "Etc/UTC",
    );
    let editor = send(&handle, detail.instance, tap("menu/edit"));
    let _ = send(
        &handle,
        editor.instance,
        change_moment("field/starts", 1, "2026-06-22T10:00"),
    );
    command(
        &handle,
        "event.edit_occurrence",
        serde_json::json!({
            "id": EVENT,
            "original_start": DAY,
            "action": "override",
            "starts": "2026-06-22T11:00",
            "ends": "2026-06-22T11:30",
            "timing": "floating"
        }),
        "external-occurrence-edit",
    );
    let refused = send(&handle, editor.instance, tap("form/save"));
    let refused_line = refused
        .room
        .as_ref()
        .and_then(|room| room.status_line.as_ref())
        .expect("stale save status");
    assert!(refused_line.refused, "{refused_line:?}");
    assert!(
        refused_line.sentence.contains("changed somewhere else"),
        "{}",
        refused_line.sentence
    );
    assert_eq!(
        form_moment(&refused, "field/starts").value,
        "2026-06-22T10:00",
        "stale refusal keeps the local edit visible"
    );
    let external = occurrence_read().pop().expect("external row remains");
    assert_eq!(external.starts.as_deref(), Some("2026-06-22T11:00"));

    let fresh_detail = open_room(
        &handle,
        &format!("calendar/event/{EVENT}/occurrence/{DAY}"),
        "Etc/UTC",
    );
    let fresh_editor = send(&handle, fresh_detail.instance, tap("menu/edit"));
    let _ = send(
        &handle,
        fresh_editor.instance,
        change_moment("field/starts", 1, "2026-06-22T10:00"),
    );
    let saved = send(&handle, fresh_editor.instance, tap("form/save"));
    let status = saved
        .room
        .as_ref()
        .and_then(|room| room.status_line.as_ref())
        .expect("save status");
    assert!(!status.refused, "{status:?}");
    let undo = send(&handle, saved.instance, tap("status/undo"));
    let undo_line = undo
        .room
        .as_ref()
        .and_then(|room| room.status_line.as_ref())
        .expect("undo status");
    assert!(!undo_line.refused, "{undo_line:?}");
    let restored = occurrence_read()
        .pop()
        .expect("Undo restores the external row");
    assert_eq!(restored.starts.as_deref(), Some("2026-06-22T11:00"));
    assert_eq!(restored.ends.as_deref(), Some("2026-06-22T11:30"));
}

#[test]
fn event_editor_retries_after_by_id_read_failure_and_uses_fresh_revision_and_fields() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    const EVENT: &str = "01900000-0000-7000-8000-000000000497";
    command(
        &handle,
        "event.propose",
        serde_json::json!({
            "id": EVENT,
            "title": "Before failure",
            "starts": "2026-06-17T09:00",
            "ends": "2026-06-17T09:30",
            "timing": "floating"
        }),
        "seed-calendar-retry",
    );

    let path = handle.path().to_path_buf();
    let door = CalendarRetryDoor {
        handle: handle.clone(),
        path: path.clone(),
        invokes: AtomicUsize::new(0),
        undo_generation: AtomicU64::new(0),
    };
    let mut rooms = Rooms::new(centraid_screens::room::calendar::registry());
    let detail = rooms
        .open(&door, &format!("calendar/event/{EVENT}"), "calendar", true)
        .expect("event detail opens");
    assert_eq!(detail.room.key, format!("calendar/event/{EVENT}"));

    // Keep the database otherwise healthy: Calendars and REVISION_HEAD can read, while the
    // editor's later BY_ID query fails because its required table is temporarily unavailable.
    let hidden_event_table = event_schema_fault::HiddenEventTable::hide(&path)
        .expect("temporarily hide only the event read table");
    let reader_with_event_missing = Reader::open(&path).expect("reader opens despite event rename");
    assert!(
        !reader_with_event_missing
            .run(&calendar_reads::CALENDARS, &Args::new())
            .expect("calendar list remains readable")
            .rows
            .is_empty()
    );
    assert!(
        !reader_with_event_missing
            .run(&entity_reads::REVISION_HEAD, &Args::new().text("id", EVENT))
            .expect("revision head remains readable")
            .rows
            .is_empty()
    );
    let by_id_error = reader_with_event_missing
        .run(&calendar_reads::BY_ID, &Args::new().text("id", EVENT))
        .expect_err("BY_ID depends on the hidden event table");
    assert!(
        by_id_error
            .to_string()
            .to_ascii_lowercase()
            .contains("event")
    );
    drop(reader_with_event_missing);
    let failed = rooms
        .open(
            &door,
            &format!("calendar/event/{EVENT}/edit"),
            "calendar",
            false,
        )
        .expect("editor opens into retry state");
    let Some(wire::room::State::Failed(failure)) = failed.room.state.as_ref() else {
        panic!("the unavailable BY_ID table should fail the editor's required read")
    };
    let retry_selector = failure.retry_selector_id.clone();
    assert_eq!(failure.sentence, "Couldn't read this. Try again.");
    hidden_event_table
        .restore()
        .expect("restore the event table after the failed build");

    // Advance the actual event after the failed form build. A retry must hydrate both its
    // current field values and current revision before the next Save.
    command(
        &handle,
        "event.edit",
        serde_json::json!({ "id": EVENT, "title": "Between retries" }),
        "event-changed-between-retries",
    );
    let retried = rooms
        .event(
            &door,
            failed.instance,
            &wire::RoomEvent {
                kind: Some(tap(&retry_selector)),
            },
        )
        .expect("retry event is accepted")
        .expect("retry rebuilds the editor");
    let form_text = centraid_screens::room::snapshot::render(&retried.room);
    assert!(form_text.contains("Between retries"), "{form_text}");

    let changed = rooms
        .event(
            &door,
            retried.instance,
            &wire::RoomEvent {
                kind: Some(change_text("field/title", 1, "After retry")),
            },
        )
        .expect("title edit event is accepted")
        .expect("edited form rebuilds");
    let saved = rooms
        .event(
            &door,
            changed.instance,
            &wire::RoomEvent {
                kind: Some(tap("form/save")),
            },
        )
        .expect("save event is accepted")
        .expect("save returns the detail room");
    assert!(
        !saved
            .room
            .status_line
            .as_ref()
            .expect("saved status")
            .refused,
        "the refreshed revision should allow the save"
    );
    let persisted = reader(&handle)
        .run(&calendar_reads::BY_ID, &Args::new().text("id", EVENT))
        .expect("event remains readable")
        .rows
        .into_iter()
        .next()
        .expect("event remains present");
    assert_eq!(persisted.title, "After retry");
}

#[test]
fn floating_series_skip_and_move_overrides_match_their_canonical_wall_keys() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let id = "01900000-0000-7000-8000-000000000434";
    command(
        &handle,
        "event.propose",
        serde_json::json!({
            "id": id,
            "title": "Weekly review",
            "starts": "2026-06-01T09:00",
            "ends": "2026-06-01T09:30",
            "timing": "floating",
            "rule": "FREQ=WEEKLY"
        }),
        "seed-series-overrides",
    );
    command(
        &handle,
        "event.edit_occurrence",
        serde_json::json!({
            "id": id,
            "original_start": "2026-06-08T09:00",
            "action": "skip"
        }),
        "skip-second-week",
    );
    command(
        &handle,
        "event.edit_occurrence",
        serde_json::json!({
            "id": id,
            "original_start": "2026-06-15T09:00",
            "action": "override",
            "starts": "2026-06-16T10:00",
            "title": "Moved review"
        }),
        "move-third-week",
    );

    let root = open(&handle);
    let selected = select_day(&handle, &root, "2026-06-15");
    let month = choose_view(&handle, &selected, "month");
    let calendar = grid(&month);
    let event_titles = |day: &str| {
        calendar
            .days
            .iter()
            .find(|entry| entry.day == day)
            .expect("month day is present")
            .items
            .iter()
            .map(|item| item.title.as_str())
            .collect::<Vec<_>>()
    };
    assert!(!event_titles("2026-06-08").contains(&"Weekly review"));
    assert!(!event_titles("2026-06-15").contains(&"Weekly review"));
    assert!(event_titles("2026-06-16").contains(&"Moved review"));
}

#[test]
fn split_this_and_following_uses_the_selected_series_occurrence() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    command(
        &handle,
        "event.propose",
        serde_json::json!({
            "id":"01900000-0000-7000-8000-000000000421",
            "title":"Weekly review",
            "starts":"2026-06-01T09:00",
            "ends":"2026-06-01T09:30",
            "timing":"floating",
            "rule":"FREQ=WEEKLY"
        }),
        "seed-split-weekly-review",
    );
    let root = open(&handle);
    let selected = select_day(&handle, &root, "2026-06-17");
    let month = choose_view(&handle, &selected, "month");
    let occurrence = grid(&month)
        .days
        .iter()
        .find(|day| day.day == "2026-06-15")
        .and_then(|day| day.items.iter().find(|item| item.title == "Weekly review"))
        .expect("third weekly occurrence");
    let detail = send(&handle, month.instance, tap(&occurrence.selector_id));
    let split = send(&handle, detail.instance, tap("menu/split"));
    let split_status = split
        .room
        .as_ref()
        .and_then(|room| room.status_line.as_ref())
        .expect("split status");
    assert!(!split_status.refused, "{}", split_status.sentence);

    let count = recurring_named(&handle, "Weekly review");
    assert_eq!(
        count, 2,
        "the selected third occurrence starts the new series"
    );

    let undone = send(&handle, split.instance, tap("status/undo"));
    let undo_status = undone
        .room
        .as_ref()
        .and_then(|room| room.status_line.as_ref())
        .expect("split Undo status");
    assert!(!undo_status.refused, "{}", undo_status.sentence);
    let restored_count = recurring_named(&handle, "Weekly review");
    assert_eq!(restored_count, 1, "Undo removes the new series half");
}

#[test]
fn changing_a_start_shifts_its_untouched_end_and_keeps_a_non_utc_zone() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let form = open_room(&handle, "calendar/new/2026-06-17", "Asia/Tokyo");
    let _ = send(
        &handle,
        form.instance,
        change_text("field/title", 1, "Tokyo appointment"),
    );
    let _ = send(
        &handle,
        form.instance,
        wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: "field/starts".to_owned(),
            seq: 1,
            value: Some(wire::room_change::Value::Moment(
                "2026-06-17T11:00".to_owned(),
            )),
        }),
    );
    let saved = send(&handle, form.instance, tap("form/save"));
    let status = saved
        .room
        .as_ref()
        .and_then(|room| room.status_line.as_ref())
        .expect("save status");
    assert!(!status.refused, "{status:?}");
    let event = event_by_title(&handle, "Tokyo appointment");
    assert_eq!(event.timing, "zoned");
    assert_eq!(event.zone.as_deref(), Some("Asia/Tokyo"));
    let start_ms =
        centraid_vault::time::recurrence::parse_instant_ms(&event.starts).expect("start instant");
    let end_ms = event
        .ends
        .as_deref()
        .and_then(centraid_vault::time::recurrence::parse_instant_ms)
        .expect("end instant");
    assert_eq!(
        end_ms - start_ms,
        60 * 60 * 1000,
        "default one-hour duration follows the moved start"
    );
}

#[test]
fn title_edit_preserves_complex_rrule_and_zone_and_never_clears_it_explicitly() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let id = "01900000-0000-7000-8000-000000000431";
    command(
        &handle,
        "event.propose",
        serde_json::json!({
            "id":id,
            "title":"Series title",
            "starts":"2026-06-01T07:00:00.000Z",
            "ends":"2026-06-01T07:30:00.000Z",
            "timing":"zoned",
            "zone":"Europe/Paris",
            "rule":"FREQ=WEEKLY;BYDAY=MO,WE;COUNT=10",
            "location":"Old room"
        }),
        "seed-complex-calendar-series",
    );
    let edit = open_room(&handle, &format!("calendar/event/{id}/edit"), "Asia/Tokyo");
    let _ = send(
        &handle,
        edit.instance,
        change_text("field/title", 1, "Renamed series"),
    );
    let saved = send(&handle, edit.instance, tap("form/save"));
    assert!(
        !saved
            .room
            .as_ref()
            .and_then(|r| r.status_line.as_ref())
            .expect("status")
            .refused
    );
    let updated = reader(&handle)
        .run(&calendar_reads::BY_ID, &Args::new().text("id", id))
        .expect("updated series is readable")
        .rows
        .into_iter()
        .next()
        .expect("event remains present");
    assert_eq!(
        updated.rule.as_deref(),
        Some("FREQ=WEEKLY;BYDAY=MO,WE;COUNT=10")
    );
    assert_eq!(updated.zone.as_deref(), Some("Europe/Paris"));

    let edit = open_room(&handle, &format!("calendar/event/{id}/edit"), "Asia/Tokyo");
    let _ = send(
        &handle,
        edit.instance,
        wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: "field/repeat".to_owned(),
            seq: 2,
            value: Some(wire::room_change::Value::Option("none".to_owned())),
        }),
    );
    let cleared = send(&handle, edit.instance, tap("form/save"));
    assert!(
        !cleared
            .room
            .as_ref()
            .and_then(|r| r.status_line.as_ref())
            .expect("status")
            .refused
    );
    let cleared = reader(&handle)
        .run(&calendar_reads::BY_ID, &Args::new().text("id", id))
        .expect("updated series is readable")
        .rows
        .into_iter()
        .next()
        .expect("event remains present");
    assert!(
        cleared.rule.is_none(),
        "choosing Never clears the recurrence rule"
    );
}

#[test]
fn concurrent_event_edit_refuses_stale_save_and_keeps_local_draft() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let id = "01900000-0000-7000-8000-000000000433";
    command(
        &handle,
        "event.propose",
        serde_json::json!({
            "id":id,
            "title":"Original title",
            "starts":"2026-06-01T07:00:00.000Z",
            "ends":"2026-06-01T07:30:00.000Z",
            "timing":"zoned",
            "zone":"Europe/Paris"
        }),
        "seed-concurrent-calendar-edit",
    );
    let editor = open_room(&handle, &format!("calendar/event/{id}/edit"), "UTC");
    let _ = send(
        &handle,
        editor.instance,
        change_text("field/title", 1, "Local draft"),
    );
    let revision = reader(&handle)
        .run(&entity_reads::REVISION_HEAD, &Args::new().text("id", id))
        .expect("revision head is readable")
        .rows
        .first()
        .expect("revision head exists")
        .seq;
    command(
        &handle,
        "event.edit",
        serde_json::json!({"id":id,"title":"Concurrent title","expected_rev":revision}),
        "concurrent-calendar-edit",
    );

    let refused = send(&handle, editor.instance, tap("form/save"));
    let status = refused
        .room
        .as_ref()
        .and_then(|room| room.status_line.as_ref())
        .expect("stale save refusal is visible");
    assert!(status.refused, "{}", status.sentence);
    assert_eq!(form_text(&refused, "field/title"), "Local draft");
    let current = reader(&handle)
        .run(&calendar_reads::BY_ID, &Args::new().text("id", id))
        .expect("current event is readable")
        .rows
        .into_iter()
        .next()
        .expect("event remains present");
    assert_eq!(current.title, "Concurrent title");
}

#[test]
fn event_form_invites_by_email_without_asking_for_a_person_id() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let person_id = "01900000-0000-7000-8000-000000000451";
    command(
        &handle,
        "person.add",
        serde_json::json!({"id":person_id,"title":"Priya Nair"}),
        "seed-guest-person",
    );
    command(
        &handle,
        "person.save_contact_point",
        serde_json::json!({
            "id":person_id,"kind":"email","value":"priya@example.test","label":"Work"
        }),
        "seed-guest-email",
    );
    let form = open_room(&handle, centraid_screens::room::calendar::NEW_EVENT, "UTC");
    let text =
        centraid_screens::room::snapshot::render(form.room.as_ref().expect("event form room"));
    assert!(text.contains("Invite by email address"), "{text}");
    assert!(!text.contains("person id"), "{text}");
    let _ = send(
        &handle,
        form.instance,
        change_text("field/title", 1, "Guest invite"),
    );
    let _ = send(
        &handle,
        form.instance,
        change_text("field/guest", 1, "priya@example.test"),
    );
    let saved = send(&handle, form.instance, tap("form/save"));
    assert!(
        !saved
            .room
            .as_ref()
            .and_then(|room| room.status_line.as_ref())
            .expect("save status")
            .refused
    );
    let event = event_by_title(&handle, "Guest invite");
    let guests = reader(&handle)
        .run(
            &calendar_reads::GUESTS,
            &Args::new().text("event_id", event.id),
        )
        .expect("saved invitation is readable");
    assert_eq!(
        guests
            .rows
            .first()
            .and_then(|guest| guest.person_id.as_deref()),
        Some(person_id)
    );
}

#[test]
fn event_form_can_invite_a_known_person_without_an_email_address() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let person_id = "01900000-0000-7000-8000-000000000452";
    command(
        &handle,
        "person.add",
        serde_json::json!({"id":person_id,"title":"Ravi Sen"}),
        "seed-guest-person-no-email",
    );
    let form = open_room(&handle, centraid_screens::room::calendar::NEW_EVENT, "UTC");
    let _ = send(
        &handle,
        form.instance,
        change_text("field/title", 1, "Person guest"),
    );
    let results = send(
        &handle,
        form.instance,
        change_text("field/guest_query", 1, "Ravi"),
    );
    let snapshot =
        centraid_screens::room::snapshot::render(results.room.as_ref().expect("guest search room"));
    assert!(snapshot.contains("Ravi Sen"), "{snapshot}");
    let selected = send(
        &handle,
        form.instance,
        tap(&format!("guest/person/{person_id}")),
    );
    assert!(
        centraid_screens::room::snapshot::render(selected.room.as_ref().expect("selected room"))
            .contains("Ravi Sen"),
        "selected person remains visible"
    );
    let saved = send(&handle, form.instance, tap("form/save"));
    assert!(
        !saved
            .room
            .as_ref()
            .and_then(|room| room.status_line.as_ref())
            .expect("save status")
            .refused
    );
    let event = event_by_title(&handle, "Person guest");
    let guests = reader(&handle)
        .run(
            &calendar_reads::GUESTS,
            &Args::new().text("event_id", event.id),
        )
        .expect("saved guest is readable");
    let guest = guests.rows.first().expect("person guest exists");
    assert_eq!(guest.person_id.as_deref(), Some(person_id));
    assert_eq!(guest.address, None);
}

#[test]
fn tapping_new_event_day_overrides_an_abandoned_draft_day() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let abandoned = open_room(&handle, "calendar/new/2026-11-12", "UTC");
    let _ = send(
        &handle,
        abandoned.instance,
        change_text("field/title", 1, "Abandoned draft"),
    );
    let draft_key = format!("draft.{}.event", handle.device_vault_id());
    let draft: serde_json::Value =
        serde_json::from_str(&device_get(&handle, &draft_key).expect("event draft saved"))
            .expect("draft JSON parses");
    assert_eq!(draft["fields"]["route"], "calendar/new/2026-11-12");

    let tapped = open_room(&handle, "calendar/new/2026-12-05", "UTC");
    assert_eq!(
        form_moment(&tapped, "field/starts").value,
        "2026-12-05T09:00"
    );
    assert_eq!(form_moment(&tapped, "field/ends").value, "2026-12-05T10:00");
}

#[test]
fn new_calendar_name_is_saved_as_a_resumable_draft() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let form = open_room(&handle, "calendar/calendars/new", "UTC");

    let _ = send(
        &handle,
        form.instance,
        change_text("field/title", 1, "Travel"),
    );
    let key = format!("draft.{}.calendar", handle.device_vault_id());
    let draft: serde_json::Value = serde_json::from_str(
        &device_get(&handle, &key).expect("calendar draft saved on field change"),
    )
    .expect("draft JSON parses");
    assert_eq!(draft["v"], 1);
    assert_eq!(draft["kind"], "calendar");
    assert_eq!(draft["fields"]["route"], "calendar/calendars/new");
    assert_eq!(draft["fields"]["title"], "Travel");
    assert_eq!(draft["fields"]["color"], "blue");
}

#[test]
fn calendar_trash_includes_all_sixty_rows() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let ids: Vec<String> = (0..60)
        .map(|n| format!("01900000-0000-7000-8000-{n:012x}"))
        .collect();
    for (n, id) in ids.iter().enumerate() {
        command(
            &handle,
            "event.propose",
            serde_json::json!({
                "id":id,
                "title":format!("Trashed event {n}"),
                "starts":"2026-06-17T09:00",
                "ends":"2026-06-17T10:00",
                "timing":"floating"
            }),
            &format!("seed-trash-event-{n}"),
        );
    }
    command(
        &handle,
        "entity.trash",
        serde_json::json!({"ids":ids}),
        "trash-sixty-calendar-events",
    );

    let shown = open_room(&handle, "calendar/trash", "UTC");
    let blocks = shown
        .room
        .as_ref()
        .and_then(|room| room.state.as_ref())
        .and_then(|state| match state {
            wire::room::State::Ready(ready) => Some(&ready.blocks),
            _ => None,
        })
        .expect("ready trash room");
    let trash = blocks
        .iter()
        .find_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Trash(trash)) => Some(trash),
            _ => None,
        })
        .expect("trash block");
    assert_eq!(trash.rows.len(), 60);
    assert!(trash.heading.contains("60"), "{}", trash.heading);
}

#[test]
fn month_range_reads_continue_past_the_first_page() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    for index in 0..60 {
        let id = format!("01900000-0000-7000-8000-{index:012}");
        command(
            &handle,
            "event.propose",
            serde_json::json!({
                "id":id,
                "title":format!("Busy event {index}"),
                "starts":"2026-06-17T09:00",
                "ends":"2026-06-17T09:30",
                "timing":"floating"
            }),
            &format!("seed-busy-{index}"),
        );
    }
    let root = open(&handle);
    let selected = select_day(&handle, &root, "2026-06-17");
    let month = choose_view(&handle, &selected, "month");
    let day = grid(&month)
        .days
        .iter()
        .find(|day| day.day == "2026-06-17")
        .expect("selected day is in month");
    assert_eq!(day.items.len(), 60);
}

#[test]
fn overnight_multiday_and_midnight_events_are_clipped_per_civil_day() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    for (id, title, starts, ends) in [
        (
            "01900000-0000-7000-8000-000000000411",
            "Overnight",
            "2026-06-10T22:00",
            "2026-06-11T02:00",
        ),
        (
            "01900000-0000-7000-8000-000000000412",
            "Three days",
            "2026-06-12T08:00",
            "2026-06-14T18:00",
        ),
        (
            "01900000-0000-7000-8000-000000000413",
            "Midnight finish",
            "2026-06-15T23:30",
            "2026-06-16T00:00",
        ),
    ] {
        command(
            &handle,
            "event.propose",
            serde_json::json!({
                "id":id,
                "title":title,
                "starts":starts,
                "ends":ends,
                "timing":"floating"
            }),
            &format!("seed-{title}"),
        );
    }
    let root = open(&handle);
    let selected = select_day(&handle, &root, "2026-06-10");
    let month = choose_view(&handle, &selected, "month");
    let item = |day: &str, title: &str| {
        grid(&month)
            .days
            .iter()
            .find(|candidate| candidate.day == day)
            .expect("date is in month")
            .items
            .iter()
            .find(|item| item.title == title)
            .cloned()
    };
    let overnight_first = item("2026-06-10", "Overnight").expect("first segment");
    assert_eq!(
        (overnight_first.start_minute, overnight_first.end_minute),
        (1320, 1440)
    );
    let overnight_last = item("2026-06-11", "Overnight").expect("last segment");
    assert_eq!(
        (overnight_last.start_minute, overnight_last.end_minute),
        (0, 120)
    );
    assert!(item("2026-06-12", "Overnight").is_none());

    let middle = item("2026-06-13", "Three days").expect("middle segment");
    assert_eq!((middle.start_minute, middle.end_minute), (0, 1440));
    let last = item("2026-06-14", "Three days").expect("last segment");
    assert_eq!((last.start_minute, last.end_minute), (0, 1080));
    assert!(item("2026-06-16", "Midnight finish").is_none());
}

#[test]
fn one_off_event_cancel_requires_confirmation_and_undo_restores_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    const EVENT: &str = "01900000-0000-7000-8000-000000000460";
    command(
        &handle,
        "event.propose",
        serde_json::json!({
            "id": EVENT,
            "title": "Planning check-in",
            "starts": "2026-06-18T09:00",
            "ends": "2026-06-18T09:30",
            "timing": "floating"
        }),
        "seed-cancel-one-off",
    );
    let revision = || {
        reader(&handle)
            .run(&entity_reads::REVISION_HEAD, &Args::new().text("id", EVENT))
            .expect("event revision is readable")
            .rows
            .first()
            .expect("event revision exists")
            .seq
    };
    let revision_before = revision();
    let detail = open_room(&handle, &format!("calendar/event/{EVENT}"), "Etc/UTC");
    let review = send(&handle, detail.instance, tap("menu/cancel"));
    let review_room = review.room.as_ref().expect("confirmation room is shown");
    assert_eq!(
        review_room.key,
        format!("calendar/event/{EVENT}/cancel-confirm")
    );
    let text = centraid_screens::room::snapshot::render(review_room);
    assert!(text.contains("Cancel event?"), "{text}");
    assert!(text.contains("Planning check-in"), "{text}");
    assert!(
        text.contains("Cancel event"),
        "confirm label is visible: {text}"
    );
    assert!(
        text.contains("Keep event"),
        "dismiss label is visible: {text}"
    );
    assert!(
        event_by_title(&handle, "Planning check-in").status != "cancelled",
        "opening the review does not cancel the event"
    );
    assert_eq!(revision(), revision_before, "opening review writes nothing");

    let dismissed = send(&handle, review.instance, tap("confirm/no"));
    assert_eq!(
        dismissed.room.as_ref().expect("detail returns").key,
        format!("calendar/event/{EVENT}")
    );
    assert!(event_by_title(&handle, "Planning check-in").status != "cancelled");
    assert_eq!(
        revision(),
        revision_before,
        "dismissing review writes nothing"
    );

    let review = send(&handle, dismissed.instance, tap("menu/cancel"));
    let confirmed = send(&handle, review.instance, tap("confirm/yes"));
    assert!(event_by_title(&handle, "Planning check-in").status == "cancelled");
    let status = confirmed
        .room
        .as_ref()
        .expect("event detail returns after confirm")
        .status_line
        .as_ref()
        .expect("confirmation reports cancellation");
    assert_eq!(status.action_label, "Undo");
    let restored = send(&handle, confirmed.instance, tap(&status.action_selector_id));
    assert!(event_by_title(&handle, "Planning check-in").status != "cancelled");
    assert_eq!(
        restored.room.as_ref().expect("restored detail").key,
        format!("calendar/event/{EVENT}")
    );
}

#[test]
fn one_off_cancel_confirmation_refuses_when_event_becomes_recurring() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    const EVENT: &str = "01900000-0000-7000-8000-000000000462";
    command(
        &handle,
        "event.propose",
        serde_json::json!({
            "id": EVENT,
            "title": "Single planning review",
            "starts": "2026-06-18T09:00",
            "ends": "2026-06-18T09:30",
            "timing": "floating"
        }),
        "seed-cancel-scope-race",
    );
    let opened_rev = reader(&handle)
        .run(&entity_reads::REVISION_HEAD, &Args::new().text("id", EVENT))
        .expect("opened revision reads")
        .rows
        .first()
        .expect("event revision exists")
        .seq;

    let detail = open_room(&handle, &format!("calendar/event/{EVENT}"), "Etc/UTC");
    let review = send(&handle, detail.instance, tap("menu/cancel"));
    let review_room = review.room.as_ref().expect("cancel confirmation is shown");
    assert_eq!(
        review_room.key,
        format!("calendar/event/{EVENT}/cancel-confirm")
    );
    let initial_copy = centraid_screens::room::snapshot::render(review_room);
    assert!(
        initial_copy.contains("Single planning review"),
        "{initial_copy}"
    );
    assert!(initial_copy.contains("Cancel event"), "{initial_copy}");
    assert!(!initial_copy.contains("entire"), "{initial_copy}");
    assert!(!initial_copy.contains("series"), "{initial_copy}");

    command(
        &handle,
        "event.edit",
        serde_json::json!({
            "id": EVENT,
            "expected_rev": opened_rev,
            "rule": "FREQ=WEEKLY"
        }),
        "external-change-cancel-scope",
    );
    let result = send(&handle, review.instance, tap("confirm/yes"));
    let refused_room = result.room.as_ref().expect("confirmation remains visible");
    assert_eq!(
        refused_room.key,
        format!("calendar/event/{EVENT}/cancel-confirm")
    );
    let refusal = refused_room
        .status_line
        .as_ref()
        .expect("scope change is refused");
    assert!(refusal.refused, "{refusal:?}");
    assert!(
        refusal.sentence.contains("changed somewhere else"),
        "{refusal:?}"
    );
    let retained_copy = centraid_screens::room::snapshot::render(refused_room);
    assert!(retained_copy.contains("Cancel event"), "{retained_copy}");
    assert!(!retained_copy.contains("Cancel series"), "{retained_copy}");

    let event = event_by_title(&handle, "Single planning review");
    assert_eq!(event.rule.as_deref(), Some("FREQ=WEEKLY"));
    assert_ne!(
        event.status, "cancelled",
        "a stale one-off prompt cannot cancel the series"
    );
}

#[test]
fn recurring_event_cancel_confirmation_names_the_entire_series_and_undoes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    const EVENT: &str = "01900000-0000-7000-8000-000000000461";
    command(
        &handle,
        "event.propose",
        serde_json::json!({
            "id": EVENT,
            "title": "Weekly planning",
            "starts": "2026-06-01T09:00",
            "ends": "2026-06-01T09:30",
            "timing": "floating",
            "rule": "FREQ=WEEKLY"
        }),
        "seed-cancel-recurring",
    );
    let detail = open_room(&handle, &format!("calendar/event/{EVENT}"), "Etc/UTC");
    let detail_text =
        centraid_screens::room::snapshot::render(detail.room.as_ref().expect("series detail room"));
    assert!(
        detail_text.contains("Cancel series"),
        "series menu label: {detail_text}"
    );
    let review = send(&handle, detail.instance, tap("menu/cancel"));
    let text = centraid_screens::room::snapshot::render(
        review.room.as_ref().expect("series confirmation is shown"),
    );
    assert!(text.contains("Weekly planning"), "{text}");
    assert!(
        text.contains("entire"),
        "series scope must be explicit: {text}"
    );
    assert!(
        text.contains("series"),
        "series scope must be explicit: {text}"
    );
    assert!(
        text.contains("Cancel series"),
        "confirm label is visible: {text}"
    );
    assert!(
        text.contains("Keep event"),
        "dismiss label is visible: {text}"
    );
    assert!(
        event_by_title(&handle, "Weekly planning").status != "cancelled",
        "opening the review leaves the series unchanged"
    );

    let confirmed = send(&handle, review.instance, tap("confirm/yes"));
    assert!(event_by_title(&handle, "Weekly planning").status == "cancelled");
    let status = confirmed
        .room
        .as_ref()
        .expect("series detail returns after confirm")
        .status_line
        .as_ref()
        .expect("series cancellation reports completion");
    assert_eq!(status.action_label, "Undo");
    send(&handle, confirmed.instance, tap(&status.action_selector_id));
    assert!(
        event_by_title(&handle, "Weekly planning").status != "cancelled",
        "Undo restores the series"
    );
}

fn event_editor(handle: &Handle, id: &str, zone: &str) -> wire::RoomShown {
    open_room(handle, &format!("calendar/event/{id}/edit"), zone)
}

#[test]
fn event_editor_shows_the_stored_wall_time_in_a_non_utc_zone() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let floating = "01900000-0000-7000-8000-000000000601";
    let zoned = "01900000-0000-7000-8000-000000000602";
    command(
        &handle,
        "event.propose",
        serde_json::json!({
            "id": floating, "title": "Dentist", "timing": "floating",
            "starts": "2026-12-01T17:30", "ends": "2026-12-01T18:15"
        }),
        "seed-floating-ist",
    );
    command(
        &handle,
        "event.propose",
        serde_json::json!({
            "id": zoned, "title": "Planning", "timing": "zoned", "zone": "Asia/Kolkata",
            "starts": "2026-12-01T05:45:00.000Z", "ends": "2026-12-01T07:00:00.000Z"
        }),
        "seed-zoned-ist",
    );

    let form = event_editor(&handle, floating, "Asia/Kolkata");
    assert_eq!(form_moment(&form, "field/starts").value, "2026-12-01T17:30");
    assert_eq!(form_moment(&form, "field/ends").value, "2026-12-01T18:15");

    let form = event_editor(&handle, zoned, "Asia/Kolkata");
    let starts = form_moment(&form, "field/starts").value.clone();
    let ends = form_moment(&form, "field/ends").value.clone();
    assert_eq!(starts, "2026-12-01T11:15");
    assert_eq!(ends, "2026-12-01T12:30");
    let _ = send(
        &handle,
        form.instance,
        change_moment("field/starts", 1, &starts),
    );
    let _ = send(
        &handle,
        form.instance,
        change_moment("field/ends", 1, &ends),
    );
    let saved = send(&handle, form.instance, tap("form/save"));
    let status = saved
        .room
        .as_ref()
        .and_then(|room| room.status_line.as_ref())
        .expect("save status");
    assert!(!status.refused, "{status:?}");
    let event = event_by_title(&handle, "Planning");
    let start_ms = centraid_vault::time::recurrence::parse_instant_ms(&event.starts);
    let end_ms = event
        .ends
        .as_deref()
        .and_then(centraid_vault::time::recurrence::parse_instant_ms);
    assert_eq!(
        (start_ms, end_ms),
        (
            centraid_vault::time::recurrence::parse_instant_ms("2026-12-01T05:45:00.000Z"),
            centraid_vault::time::recurrence::parse_instant_ms("2026-12-01T07:00:00.000Z"),
        ),
        "echoing the shown times back saves the same instants"
    );
}

#[test]
fn event_editor_shows_a_winter_event_at_its_winter_wall_time_in_a_dst_zone() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let id = "01900000-0000-7000-8000-000000000603";
    command(
        &handle,
        "event.propose",
        serde_json::json!({
            "id": id, "title": "Winter call", "timing": "zoned", "zone": "America/New_York",
            "starts": "2027-01-12T15:00:00.000Z", "ends": "2027-01-12T16:00:00.000Z"
        }),
        "seed-zoned-new-york",
    );
    let form = event_editor(&handle, id, "America/New_York");
    assert_eq!(form_moment(&form, "field/starts").value, "2027-01-12T10:00");
    assert_eq!(form_moment(&form, "field/ends").value, "2027-01-12T11:00");
}

#[test]
fn edit_this_day_loads_the_occurrence_start_and_end() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    let floating = "01900000-0000-7000-8000-000000000604";
    let zoned = "01900000-0000-7000-8000-000000000605";
    command(
        &handle,
        "event.propose",
        serde_json::json!({
            "id": floating, "title": "Team standup", "timing": "floating",
            "starts": "2026-11-30T09:30", "ends": "2026-11-30T10:15",
            "rule": "FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR"
        }),
        "seed-standup",
    );
    command(
        &handle,
        "event.propose",
        serde_json::json!({
            "id": zoned, "title": "Zoned standup", "timing": "zoned", "zone": "Asia/Kolkata",
            "starts": "2026-11-30T04:00:00.000Z", "ends": "2026-11-30T04:45:00.000Z",
            "rule": "FREQ=DAILY"
        }),
        "seed-zoned-standup",
    );

    let detail = open_room(
        &handle,
        &format!("calendar/event/{floating}/occurrence/2026-12-02T09:30"),
        "Asia/Kolkata",
    );
    let editor = send(&handle, detail.instance, tap("menu/edit"));
    assert_eq!(
        form_moment(&editor, "field/starts").value,
        "2026-12-02T09:30"
    );
    assert_eq!(form_moment(&editor, "field/ends").value, "2026-12-02T10:15");

    let detail = open_room(
        &handle,
        &format!("calendar/event/{zoned}/occurrence/2026-12-02T09:30:00"),
        "Asia/Kolkata",
    );
    let editor = send(&handle, detail.instance, tap("menu/edit"));
    assert_eq!(
        form_moment(&editor, "field/starts").value,
        "2026-12-02T09:30"
    );
    assert_eq!(form_moment(&editor, "field/ends").value, "2026-12-02T10:15");
}

#[test]
fn a_calendar_opens_from_the_calendars_tab_and_saves_its_name_and_colour() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    const WORK: &str = "01900000-0000-7000-8000-00000000c0a1";
    command(
        &handle,
        "container.create",
        serde_json::json!({ "id": WORK, "kind": "calendar", "title": "Work", "color": "blue" }),
        "work",
    );

    let calendars = open_room(&handle, "calendar/calendars", "UTC");
    let editor = send(
        &handle,
        calendars.instance,
        tap(&format!("cal/{WORK}/info")),
    );
    let room = editor.room.as_ref().expect("the calendar opens");
    assert_eq!(room.key, format!("calendar/calendar/{WORK}/edit"));
    assert_eq!(form_text(&editor, "field/title"), "Work");

    send(
        &handle,
        editor.instance,
        change_text("field/title", 1, "Office"),
    );
    send(
        &handle,
        editor.instance,
        wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: "field/color".to_owned(),
            seq: 2,
            value: Some(wire::room_change::Value::Option("petrol".to_owned())),
        }),
    );
    send(&handle, editor.instance, tap("form/save"));

    let calendar = reader(&handle)
        .run(&calendar_reads::CALENDARS, &Args::new())
        .expect("calendars read")
        .rows
        .into_iter()
        .find(|row| row.id == WORK)
        .expect("the calendar is still there");
    assert_eq!(calendar.title, "Office");
    assert_eq!(calendar.color.as_deref(), Some("petrol"));
}
