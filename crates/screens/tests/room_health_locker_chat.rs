use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::{chat as chat_reads, entity as entity_reads, health as health_reads};
use centraid_domain::read::{Args, Reader};
use centraid_screens::room::selector::Act;
use centraid_screens::room::shell::{self, UNITS_KEY};
use centraid_screens::room::{Done, Door, Refused, Rooms, snapshot};
use centraid_vault::bytes::{BlobStore, FsBlobStore};
use centraid_vault::clock::{Clock, FixedClock, SeededIds};
use centraid_vault::commands::Registry as VaultRegistry;
use centraid_vault::{Command, CommandStatus, Principal, Vault};
use serde_json::{Value, json};

const NOW: i64 = 1_795_687_200_000; // 2026-11-26T10:00:00Z

struct TestDoor {
    _dir: tempfile::TempDir,
    vault: Vault,
    blobs: FsBlobStore,
    vault_registry: VaultRegistry,
    clock: Arc<FixedClock>,
    device: Mutex<BTreeMap<String, String>>,
    drains: Mutex<usize>,
    locker_open: Mutex<bool>,
    health_enrolled: Mutex<bool>,
    undo_generation: AtomicU64,
    fail_next_reader: AtomicBool,
    actions: Mutex<Vec<(String, Value)>>,
}

impl TestDoor {
    fn new(seed: &str) -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let clock = Arc::new(FixedClock::at(NOW));
        let blobs = FsBlobStore::open(dir.path().join("blobs")).expect("blobs");
        let vault = Vault::create_with(
            dir.path().join("vault.db"),
            Box::new(Arc::clone(&clock)),
            Box::new(SeededIds::new(seed)),
        )
        .expect("vault")
        .with_blobs(Box::new(blobs.clone()));
        vault.found("My Vault", "Sara").expect("found");
        Self {
            _dir: dir,
            vault,
            blobs,
            vault_registry: VaultRegistry::with_system_commands().expect("registry"),
            clock,
            device: Mutex::new(BTreeMap::new()),
            drains: Mutex::new(0),
            locker_open: Mutex::new(false),
            health_enrolled: Mutex::new(false),
            undo_generation: AtomicU64::new(0),
            fail_next_reader: AtomicBool::new(false),
            actions: Mutex::new(Vec::new()),
        }
    }

    fn ok(&self, cmd: &str, input: Value) -> Value {
        self.clock.advance_ms(1_000);
        let outcome = self
            .vault
            .execute(
                &self.vault_registry,
                &Principal::owner("phone"),
                &Command::new(cmd, input),
            )
            .unwrap_or_else(|e| panic!("{cmd}: {e}"));
        assert_eq!(
            outcome.status,
            CommandStatus::Executed,
            "{cmd}: {:?}",
            outcome.reason
        );
        outcome.output
    }
}

impl Door for TestDoor {
    fn undo_generation(&self) -> u64 {
        self.undo_generation.load(Ordering::SeqCst)
    }

    fn act(&self, act: &Act) -> Result<Done, Refused> {
        self.actions
            .lock()
            .unwrap()
            .push((act.name.clone(), act.input.clone()));
        let command = act.name.split('/').next().unwrap_or(&act.name);
        self.clock.advance_ms(1_000);
        let outcome = self
            .vault
            .execute(
                &self.vault_registry,
                &Principal::owner("phone"),
                &Command::new(command, act.input.clone()),
            )
            .map_err(|e| Refused(e.to_string()))?;
        if outcome.status == CommandStatus::Executed {
            self.undo_generation.fetch_add(1, Ordering::SeqCst);
            Ok(Done {
                sentence: "Done".to_owned(),
                undo: false,
                supersedes_undo: true,
                output: Some(outcome.output),
            })
        } else {
            Err(Refused(
                outcome.reason.unwrap_or_else(|| "Refused".to_owned()),
            ))
        }
    }

    fn undo(&self) -> Result<Done, Refused> {
        Err(Refused("nothing to undo".to_owned()))
    }

    fn now_ms(&self) -> i64 {
        self.clock.now_ms()
    }

    fn call(&self, request: &wire::Request) -> Result<wire::Response, Refused> {
        match &request.kind {
            Some(wire::request::Kind::Follow(follow))
                if follow.verb == wire::FollowVerb::Status as i32 && follow.system == "health" =>
            {
                Ok(wire::Response {
                    kind: Some(wire::response::Kind::Follow(wire::FollowResponse {
                        status: Some(wire::FollowStatus {
                            enrolled: *self.health_enrolled.lock().unwrap(),
                            ..Default::default()
                        }),
                        ..Default::default()
                    })),
                })
            }
            Some(wire::request::Kind::Drain(_)) => {
                *self.drains.lock().unwrap() += 1;
                Ok(wire::Response::default())
            }
            Some(wire::request::Kind::BackupStatus(_)) => Ok(wire::Response {
                kind: Some(wire::response::Kind::BackupStatus(
                    wire::BackupStatusResponse {
                        acked_at_ms: Some(NOW - 5 * 60_000),
                        destinations: vec![wire::Destination {
                            gateway_id: "g1".into(),
                            label: "Kitchen laptop".into(),
                            last_seen_ms: NOW - 60_000,
                            last_ack_ms: NOW - 5 * 60_000,
                            ..wire::Destination::default()
                        }],
                        ..wire::BackupStatusResponse::default()
                    },
                )),
            }),
            _ => Err(Refused("unexpected".to_owned())),
        }
    }

    fn device_get(&self, key: &str) -> Option<String> {
        self.device.lock().unwrap().get(key).cloned()
    }

    fn device_put(&self, key: &str, value: &str) -> Result<(), Refused> {
        self.device
            .lock()
            .unwrap()
            .insert(key.to_owned(), value.to_owned());
        Ok(())
    }

    fn device_delete(&self, key: &str) -> Result<(), Refused> {
        self.device.lock().unwrap().remove(key);
        Ok(())
    }

    fn reader(&self) -> Result<Reader, Refused> {
        if self.fail_next_reader.swap(false, Ordering::SeqCst) {
            return Err(Refused("injected read failure".to_owned()));
        }
        Reader::open(self.vault.path()).map_err(|e| Refused(e.to_string()))
    }

    fn vault_id(&self) -> String {
        "v1".to_owned()
    }

    fn locker_unlocked(&self) -> bool {
        *self.locker_open.lock().unwrap()
    }

    fn locker_unlock(&self) -> Result<(u32, Option<String>), Refused> {
        self.ok("locker.mark_unlocked", json!({}));
        *self.locker_open.lock().unwrap() = true;
        Ok((0, None))
    }

    fn locker_unlock_failed(&self) -> Result<u32, Refused> {
        let result = self.ok("locker.mark_unlock_failed", json!({}));
        Ok(result["failed_unlocks"].as_u64().unwrap_or(0) as u32)
    }

    fn locker_failed_unlocks(&self) -> Result<(u32, Option<String>), Refused> {
        self.vault
            .locker_failed_unlocks()
            .map_err(|error| Refused(error.to_string()))
    }

    fn locker_lock(&self) -> Result<(), Refused> {
        *self.locker_open.lock().unwrap() = false;
        Ok(())
    }

    fn locker_reveal_field(
        &self,
        item_id: &str,
        field_id: &str,
    ) -> Result<zeroize::Zeroizing<String>, Refused> {
        if !*self.locker_open.lock().unwrap()
            || field_id != centraid_vault::commands::locker::field_id_of(item_id, "password")
        {
            return Err(Refused("Locker is locked".to_owned()));
        }
        self.ok("locker.mark_used", json!({ "item_id": item_id }));
        Ok(zeroize::Zeroizing::new(
            "chat-card-secret-sentinel".to_owned(),
        ))
    }
}

#[test]
fn health_today_distinguishes_no_entry_and_shows_typical_range_after_seven_days() {
    let door = TestDoor::new("health-today-metrics");
    *door.health_enrolled.lock().unwrap() = true;
    door.ok(
        "measurement.record",
        json!({
            "origin": { "system": "health", "ref": "apple-health", "device_id": "iphone-1", "cursor": "c1" },
            "days": [
                { "day": "2026-11-19", "metric": "steps", "value": 1000 },
                { "day": "2026-11-20", "metric": "steps", "value": 2000 },
                { "day": "2026-11-21", "metric": "steps", "value": 3000 },
                { "day": "2026-11-22", "metric": "steps", "value": 4000 },
                { "day": "2026-11-23", "metric": "steps", "value": 5000 },
                { "day": "2026-11-24", "metric": "steps", "value": 6000 },
                { "day": "2026-11-25", "metric": "steps", "value": 7000 }
            ]
        }),
    );

    let mut rooms = Rooms::new(shell::registry());
    let summary = rooms.open(&door, "health", "home", true).unwrap();
    let rendered = snapshot::render(&summary.room);
    assert!(
        rendered.contains("Nothing yet today"),
        "missing unknown-today state: {rendered}"
    );
    let metric = rooms
        .open(&door, "health/metric/steps", "home", true)
        .unwrap();
    let metric_text = snapshot::render(&metric.room);
    assert!(
        metric_text.contains("Days above typical"),
        "missing derived range: {metric_text}"
    );
    assert!(
        !rendered.contains("trailing=\"0 steps\""),
        "no reading must not become zero: {rendered}"
    );
}

#[test]
fn health_workout_next_uses_the_rendered_section_continuation() {
    let door = TestDoor::new("health-workout-pages");
    for index in 0..55 {
        door.ok(
            "workout.log",
            json!({
                "type": "run",
                "title": format!("Training {index:02}"),
                "starts": format!("2026-11-26T10:{index:02}:00Z")
            }),
        );
    }

    let mut rooms = Rooms::new(shell::registry());
    let first = rooms
        .open(&door, "health/workouts", "home", true)
        .expect("workouts opens");
    let first_text = snapshot::render(&first.room);
    assert!(!first_text.contains("Training 00"), "page one is bounded");
    assert!(first_text.contains("section/workouts/next"));

    let next = rooms
        .event(&door, first.instance, &tap("section/workouts/next"))
        .expect("the continuation selector dispatches")
        .expect("the room rebuilds after paging");
    let all_text = snapshot::render(&next.room);
    assert!(
        all_text.contains("Training 00"),
        "the next page is appended: {all_text}"
    );
    assert!(
        all_text.contains("Training 54"),
        "the newest page remains visible: {all_text}"
    );
}

#[test]
fn health_vitals_and_trash_next_reach_the_sixtieth_row() {
    let door = TestDoor::new("health-vitals-trash-pages");
    let mut reading_ids = Vec::new();
    for index in 0..80 {
        let output = door.ok(
            "reading.add",
            json!({
                "metric": "weight_kg",
                "at": format!(
                    "{}T06:00:00Z",
                    centraid_domain::civil::shift_day("2026-10-01", i64::from(index))
                        .expect("valid reading date")
                ),
                "value": 60.0 + f64::from(index),
                "context": format!("sample {index:02}")
            }),
        );
        reading_ids.push(output["id"].as_str().expect("reading id").to_owned());
    }

    let mut rooms = Rooms::new(shell::registry());
    let vitals = rooms
        .open(&door, "health/vitals", "home", true)
        .expect("vitals opens");
    let first = snapshot::render(&vitals.room);
    assert!(first.contains("section/readings/next"), "{first}");
    assert!(!first.contains("sample 00"), "page one is bounded: {first}");
    let later = rooms
        .event(&door, vitals.instance, &tap("section/readings/next"))
        .expect("reading page event")
        .expect("room refreshes");
    let later_text = snapshot::render(&later.room);
    assert!(
        later_text.contains("sample 00"),
        "oldest reading is reachable: {later_text}"
    );

    door.ok("entity.trash", json!({ "ids": reading_ids }));
    let trash = rooms
        .open(&door, "health/trash", "home", true)
        .expect("Health trash opens");
    let first = snapshot::render(&trash.room);
    assert!(first.contains("trash/next"), "{first}");
    let oldest_id = format!("#trash/{}", reading_ids[0]);
    assert!(
        !first.contains(&oldest_id),
        "trash page one is bounded: {first}"
    );
    let later = rooms
        .event(&door, trash.instance, &tap("trash/next"))
        .expect("trash page event")
        .expect("trash room refreshes");
    let later_text = snapshot::render(&later.room);
    assert!(
        later_text.contains(&oldest_id),
        "oldest trashed reading is reachable: {later_text}"
    );
}

#[test]
fn health_reading_purge_uses_the_reading_noun() {
    let door = TestDoor::new("health-reading-purge-noun");
    let reading = door.ok(
        "reading.add",
        json!({
            "metric": "weight_kg",
            "at": "2026-11-26T06:00:00Z",
            "value": 68.0
        }),
    );
    let id = reading["id"].as_str().expect("reading id");
    let mut rooms = Rooms::new(shell::registry());
    let purge = rooms
        .open(
            &door,
            &format!("health/trash/purge/{id}/reading"),
            "home",
            true,
        )
        .expect("reading purge confirmation opens");
    let text = snapshot::render(&purge.room);
    assert!(text.contains("Delete this reading forever?"), "{text}");
}

#[test]
fn health_summary_is_today_and_figures_are_edited_from_the_metric_page() {
    let door = TestDoor::new("health-edit-from-metric");
    *door.health_enrolled.lock().unwrap() = true;
    door.ok(
        "measurement.record",
        json!({
            "origin": { "system": "health", "ref": "phone", "device_id": "phone-1", "cursor": "c1" },
            "days": (18..=24).map(|day| json!({
                "day": format!("2026-11-{day:02}"), "metric": "steps", "value": 2000
            })).collect::<Vec<_>>()
        }),
    );

    let mut rooms = Rooms::new(shell::registry());
    let summary = rooms
        .open(&door, "health", "home", true)
        .expect("Health opens");
    let text = snapshot::render(&summary.room);
    assert!(
        !text.contains("key/prev") && !text.contains("key/next") && !text.contains("key/edit"),
        "Summary is today, with no day keys: {text}"
    );
    let metric = rooms
        .open(&door, "health/metric/steps", "health", false)
        .expect("Steps opens");
    let scrubbed = rooms
        .event(
            &door,
            metric.instance,
            &wire::RoomEvent {
                kind: Some(wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
                    selector_id: "chart/metric".to_owned(),
                    kind: Some(wire::room_canvas_event::Kind::ChartScrub(
                        wire::RoomChartScrubbed {
                            point_id: "day:2026-11-20".to_owned(),
                        },
                    )),
                })),
            },
        )
        .expect("scrub")
        .expect("metric rebuilds");
    let text = snapshot::render(&scrubbed.room);
    assert!(text.contains("\"Edit figures\""), "{text}");
    let edit = rooms
        .event(&door, scrubbed.instance, &tap("menu/edit"))
        .expect("edit tap")
        .expect("day form opens");
    assert_eq!(edit.room.key, "health/day/2026-11-20/edit");
}

#[test]
fn reminder_snooze_uses_tap_time_not_room_build_time() {
    let door = TestDoor::new("reminder-snooze-at-tap");
    let task = door.ok(
        "task.add",
        json!({ "title": "Call Alex", "due": "2026-12-01" }),
    );
    let id = task["id"].as_str().expect("task id").to_owned();
    door.ok("reminder.add", json!({ "entity_id": id, "offset_min": 15 }));

    let mut rooms = Rooms::new(shell::registry());
    let detail = rooms
        .open(&door, &format!("reminders/task/{id}"), "home", true)
        .expect("task detail opens");
    let built_at = door.clock.now_ms();
    door.clock.advance_ms(2 * 60 * 60 * 1_000);
    let tapped_at = door.clock.now_ms();
    rooms
        .event(&door, detail.instance, &tap("menu/snooze"))
        .expect("snooze action dispatches");
    let answer = door
        .reader()
        .expect("reader")
        .run(
            &centraid_domain::apps::reminders::SNOOZE,
            &Args::new().text("id", &id),
        )
        .expect("snooze is stored");
    let snooze = answer.rows.first().expect("snooze row");
    assert_eq!(
        snooze.until,
        centraid_vault::clock::format_iso_ms(tapped_at + 3_600_000)
    );
    assert!(
        centraid_vault::time::recurrence::parse_instant_ms(&snooze.until)
            > centraid_vault::time::recurrence::parse_instant_ms(
                &centraid_vault::clock::format_iso_ms(built_at + 3_600_000)
            ),
        "target is one hour after tap, not the earlier room build"
    );
}

#[test]
fn reminders_lists_task_rows_and_trash_continue_past_the_first_page() {
    let door = TestDoor::new("reminders-paged-surfaces");
    let list = door.ok(
        "container.create",
        json!({ "kind": "task_list", "title": "Long list" }),
    );
    let list_id = list["id"].as_str().expect("list id").to_owned();
    for index in 0..60 {
        door.ok(
            "container.create",
            json!({ "kind": "task_list", "title": format!("List {index:02}") }),
        );
    }
    let mut task_ids = Vec::new();
    for index in 0..60 {
        let task = door.ok(
            "task.add",
            json!({
                "title": format!("List item {index:02}"),
                "parent_id": list_id
            }),
        );
        task_ids.push(task["id"].as_str().expect("task id").to_owned());
    }

    let mut rooms = Rooms::new(shell::registry());
    let root = rooms
        .open(&door, "reminders", "home", true)
        .expect("Reminders opens");
    let root_text = snapshot::render(&root.room);
    assert!(
        root_text.contains("lists/more"),
        "root list continuation: {root_text}"
    );
    let root_more = rooms
        .event(&door, root.instance, &tap("lists/more"))
        .expect("list page event")
        .expect("root refreshes");
    assert!(
        snapshot::render(&root_more.room).contains(&list_id),
        "list stays visible after loading another page"
    );

    let detail = rooms
        .open(&door, &format!("reminders/list/{list_id}"), "root", true)
        .expect("list detail opens");
    let first = snapshot::render(&detail.room);
    assert!(
        first.contains("list-tasks/more"),
        "task continuation: {first}"
    );
    let oldest = format!("#list-task/{}", task_ids[0]);
    let later = rooms
        .event(&door, detail.instance, &tap("list-tasks/more"))
        .expect("task page event")
        .expect("list refreshes");
    assert!(
        snapshot::render(&later.room).contains(&oldest),
        "oldest task is reachable after page continuation"
    );

    door.ok("entity.trash", json!({ "ids": task_ids }));
    let trash = rooms
        .open(&door, "reminders/trash", "root", true)
        .expect("Reminders trash opens");
    let first = snapshot::render(&trash.room);
    assert!(first.contains("trash/more"), "trash continuation: {first}");
    let oldest_trash = format!("#trash/{}", task_ids[0]);
    let later = rooms
        .event(&door, trash.instance, &tap("trash/more"))
        .expect("trash page event")
        .expect("trash refreshes");
    let later_text = snapshot::render(&later.room);
    assert!(
        later_text.contains(&oldest_trash),
        "oldest task reaches the second loaded page: {later_text}"
    );
}

#[test]
fn task_form_parent_list_chooser_pages_past_five_hundred_lists() {
    let door = TestDoor::new("reminders-parent-list-keyset");
    for index in 0..501 {
        door.ok(
            "container.create",
            json!({ "kind": "task_list", "title": format!("Parent {index:03}") }),
        );
    }
    let reader = door.reader().expect("reader");
    let mut args = Args::new();
    let mut all_lists = Vec::new();
    loop {
        let page = reader
            .run(&centraid_domain::apps::reminders::LISTS, &args)
            .expect("all list pages read");
        all_lists.extend(page.rows);
        let Some(cursor) = page.next else { break };
        args = Args::new().after(cursor);
    }
    assert_eq!(all_lists.len(), 501);
    let target = all_lists.last().expect("last ordered list");
    let target_id = target.id.clone();
    let target_title = target.title.clone();

    let mut rooms = Rooms::new(shell::registry());
    let form = rooms
        .open(&door, "reminders/new", "home", true)
        .expect("new task form opens");
    let initial = snapshot::render(&form.room);
    assert!(initial.contains("option "), "first page options: {initial}");
    assert!(!initial.contains(&target_title));
    assert!(
        initial.contains("parent-lists:next"),
        "page control: {initial}"
    );

    let mut shown = initial;
    let mut pages = 0;
    while !shown.contains(&target_title) {
        let next = rooms
            .event(&door, form.instance, &tap("parent-lists:next"))
            .expect("parent list page event")
            .expect("form rebuilds");
        shown = snapshot::render(&next.room);
        pages += 1;
        assert!(pages < 20, "last parent list was not reachable: {shown}");
    }
    assert!(pages > 1, "the test must exercise multiple keyset pages");

    let selected = wire::RoomEvent {
        kind: Some(wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: "field/parent_id/choice".to_owned(),
            seq: 1,
            value: Some(wire::room_change::Value::Option(target_id.clone())),
        })),
    };
    let selected_room = rooms
        .event(&door, form.instance, &selected)
        .expect("parent choice is accepted")
        .expect("parent choice rebuilds form");
    let selected_render = snapshot::render(&selected_room.room);
    assert!(
        selected_render.contains(&format!("option \"{target_title}\" selected")),
        "selected parent is retained: {selected_render}"
    );
    rooms
        .event(
            &door,
            form.instance,
            &text_change("field/title", 1, "Reachable parent"),
        )
        .expect("task title is accepted");
    // A successful save pops the editor; the persisted parent query below proves it reached the
    // selected row on the final chooser page.
    let save_result = rooms
        .event(&door, form.instance, &tap("form/save"))
        .expect("task save dispatches");
    assert!(
        save_result.is_some(),
        "successful save returns the parent room"
    );
    let saved_input = door
        .actions
        .lock()
        .unwrap()
        .last()
        .cloned()
        .expect("task.add action recorded");
    assert_eq!(saved_input.0, "task.add");
    assert_eq!(
        saved_input.1["parent_id"].as_str(),
        Some(target_id.as_str())
    );

    let tasks = door
        .reader()
        .expect("reader")
        .run(
            &centraid_domain::apps::reminders::IN_LIST,
            &Args::new().text("list_id", &target_id),
        )
        .expect("selected parent list reads");
    assert!(
        tasks
            .rows
            .iter()
            .any(|task| task.title == "Reachable parent"),
        "task should be filed under the selected page's list"
    );
}

#[test]
fn task_draft_cold_resume_keeps_its_parent_list_route() {
    let door = TestDoor::new("reminders-scoped-task-draft");
    let created = door.ok(
        "container.create",
        json!({ "kind": "task_list", "title": "Project list" }),
    );
    let list_id = created["id"].as_str().expect("created list id").to_owned();
    let route = format!("reminders/new/list/{list_id}");

    let mut rooms = Rooms::new(shell::registry());
    let form = rooms.open(&door, &route, "home", true).unwrap();
    rooms
        .event(
            &door,
            form.instance,
            &text_change("field/title", 1, "Review build"),
        )
        .unwrap();
    let draft: Value = serde_json::from_str(
        &door
            .device_get("draft.v1.task")
            .expect("task draft is stored"),
    )
    .unwrap();
    assert_eq!(draft["v"], 1);
    assert_eq!(draft["kind"], "task");
    assert_eq!(draft["fields"]["route"], route);
    assert_eq!(draft["fields"]["parent_id"], list_id);
    assert!(
        door.actions
            .lock()
            .unwrap()
            .iter()
            .all(|(name, _)| name != "task.add")
    );

    let mut resumed_rooms = Rooms::new(shell::registry());
    let resumed = resumed_rooms.open(&door, &route, "home", true).unwrap();
    let rendered = snapshot::render(&resumed.room);
    assert!(
        rendered.contains("option \"Project list\" selected"),
        "the parent list remains selected after resume: {rendered}"
    );
    resumed_rooms
        .event(&door, resumed.instance, &tap("form/save"))
        .unwrap();
    assert!(door.device_get("draft.v1.task").is_none());
    let saved = door
        .actions
        .lock()
        .unwrap()
        .last()
        .cloned()
        .expect("explicit Save dispatched task.add");
    assert_eq!(saved.0, "task.add");
    assert_eq!(saved.1["parent_id"].as_str(), Some(list_id.as_str()));
}

#[test]
fn primary_reminder_and_health_picker_read_failures_render_retry_state() {
    let door = TestDoor::new("primary-picker-read-failure");
    let database = door.vault.path().to_owned();
    let held = database.with_extension("held");
    std::fs::rename(&database, &held).expect("hold the populated database away from Reader");

    let mut rooms = Rooms::new(shell::registry());
    let reminder_form = rooms
        .open(&door, "reminders/new", "home", true)
        .expect("new reminder route still opens its failure state");
    assert!(matches!(
        reminder_form.room.state,
        Some(wire::room::State::Failed(_))
    ));

    let workout_form = rooms
        .open(&door, "health/workouts/new", "home", true)
        .expect("new workout route still opens its failure state");
    assert!(matches!(
        workout_form.room.state,
        Some(wire::room::State::Failed(_))
    ));
}

#[test]
fn workout_form_refuses_non_finite_distance_without_logging() {
    let door = TestDoor::new("health-workout-finite");
    let mut rooms = Rooms::new(shell::registry());
    let form = rooms
        .open(&door, "health/workouts/new", "home", true)
        .expect("workout form opens");
    rooms
        .event(
            &door,
            form.instance,
            &text_change("field/distance", 1, "NaN"),
        )
        .expect("distance edit is handled");
    let refused = rooms
        .event(&door, form.instance, &tap("form/save"))
        .expect("save event is handled")
        .expect("refusal is shown");
    assert!(
        refused
            .room
            .status_line
            .as_ref()
            .is_some_and(|status| status.refused),
        "non-finite distance must be refused"
    );
    let workouts = rooms
        .open(&door, "health/workouts", "home", true)
        .expect("workouts reopen");
    assert!(!snapshot::render(&workouts.room).contains("NaN"));
}

#[test]
fn workout_edit_preserves_unmodified_precision_and_clears_notes() {
    let door = TestDoor::new("workout-edit-precision");
    let id = door.ok(
        "workout.log",
        json!({
            "type": "run",
            "title": "Morning loop",
            "starts": "2026-11-26T07:00:00.000Z",
            "moving_s": 3630,
            "distance_m": 5234.0,
            "energy_kcal": 340.26,
            "heart_bpm": 148,
            "notes": "Easy pace"
        }),
    )["id"]
        .as_str()
        .expect("workout id")
        .to_owned();
    door.device_put(UNITS_KEY, r#"{"v":1,"value":"imperial"}"#)
        .expect("imperial preference");
    let mut rooms = Rooms::new(shell::registry());
    let form = rooms
        .open(&door, &format!("health/workout/{id}/edit"), "home", true)
        .expect("editor opens");
    let rendered = snapshot::render(&form.room);
    assert!(
        rendered.contains("3.3"),
        "distance is rounded for display: {rendered}"
    );
    rooms
        .event(
            &door,
            form.instance,
            &text_change("field/title", 1, "Evening loop"),
        )
        .expect("title edit");
    rooms
        .event(&door, form.instance, &text_change("field/notes", 1, ""))
        .expect("notes clear");
    rooms
        .event(&door, form.instance, &tap("form/save"))
        .expect("save event");

    let row = door
        .reader()
        .expect("reader")
        .run(&health_reads::WORKOUT_BY_ID, &Args::new().text("id", &id))
        .expect("workout read")
        .rows
        .into_iter()
        .next()
        .expect("workout row");
    assert_eq!(row.title, "Evening loop");
    assert_eq!(row.moving_s, Some(3630));
    assert_eq!(row.distance_m, Some(5234.0));
    assert_eq!(row.energy_kcal, Some(340.26));
    assert_eq!(row.heart_bpm, Some(148));
    assert_eq!(row.notes, None);
}

#[test]
fn a_late_event_from_a_saved_editor_is_not_a_second_failure() {
    let door = TestDoor::new("workout-edit-late-event");
    let id = door.ok(
        "workout.log",
        json!({ "type": "run", "title": "Morning loop", "starts": "2026-11-26T07:00:00.000Z" }),
    )["id"]
        .as_str()
        .expect("workout id")
        .to_owned();
    let mut rooms = Rooms::new(shell::registry());
    rooms
        .open(&door, &format!("health/workout/{id}"), "home", true)
        .expect("detail opens");
    let form = rooms
        .open(&door, &format!("health/workout/{id}/edit"), "home", false)
        .expect("editor opens");
    rooms
        .event(
            &door,
            form.instance,
            &text_change("field/title", 1, "Evening loop"),
        )
        .expect("title edit");
    let saved = rooms
        .event(&door, form.instance, &tap("form/save"))
        .expect("save event")
        .expect("the detail is shown again");
    assert!(saved.room.status_line.as_ref().is_some_and(|s| !s.refused));
    // The phone's field sends its last edit as the editor leaves the screen: the page is closed,
    // so the edit has nothing to change and is not a refusal the member sees.
    assert!(
        rooms
            .event(
                &door,
                form.instance,
                &text_change("field/title", 2, "Evening loop")
            )
            .expect("a late event to a closed page is not refused")
            .is_none()
    );
}

#[test]
fn reading_edit_preserves_unmodified_imperial_conversion() {
    let door = TestDoor::new("reading-edit-precision");
    let id = door.ok(
        "reading.add",
        json!({
            "metric": "weight_kg",
            "at": "2026-11-26T06:30:00.000Z",
            "value": 72.5,
            "context": "morning"
        }),
    )["id"]
        .as_str()
        .expect("reading id")
        .to_owned();
    door.device_put(UNITS_KEY, r#"{"v":1,"value":"imperial"}"#)
        .expect("imperial preference");
    let mut rooms = Rooms::new(shell::registry());
    let form = rooms
        .open(&door, &format!("health/reading/{id}/edit"), "home", true)
        .expect("reading editor");
    let rendered = snapshot::render(&form.room);
    assert!(
        rendered.contains("159.8"),
        "display uses rounded pounds: {rendered}"
    );
    rooms
        .event(
            &door,
            form.instance,
            &text_change("field/context", 1, "after walk"),
        )
        .expect("context edit");
    rooms
        .event(&door, form.instance, &tap("form/save"))
        .expect("save event");

    let row = door
        .reader()
        .expect("reader")
        .run(&health_reads::READING_BY_ID, &Args::new().text("id", &id))
        .expect("reading read")
        .rows
        .into_iter()
        .next()
        .expect("reading row");
    assert_eq!(row.value, 72.5);
    assert_eq!(row.context.as_deref(), Some("after walk"));
}

fn tap(id: &str) -> wire::RoomEvent {
    wire::RoomEvent {
        kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
            selector_id: id.to_owned(),
        })),
    }
}

#[test]
fn locker_item_edit_retries_required_reads_before_accepting_a_save() {
    let door = TestDoor::new("locker-item-edit-read-retry");
    let item_id = "019a1111-1111-7111-8111-111111111121";
    door.ok(
        "locker.add_item",
        json!({
            "item_id": item_id,
            "type": "login",
            "title": "Original title",
            "fields": [{
                "field_key": "password",
                "label": "Password",
                "kind": "sealed",
                "value": "lk1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
                "key_id": door.vault.locker_generation().expect("Locker key")
            }]
        }),
    );
    let item_id = item_id.to_owned();
    let original_rev = door
        .reader()
        .expect("reader")
        .run(
            &entity_reads::REVISION_HEAD,
            &Args::new().text("id", &item_id),
        )
        .expect("read original revision")
        .rows
        .first()
        .expect("revision head")
        .seq;
    door.locker_unlock().expect("unlock Locker");

    // The first required read fails, while the revision-head read can still succeed.
    // A competing edit advances the head before the member retries.
    door.fail_next_reader.store(true, Ordering::SeqCst);
    let mut rooms = Rooms::new(shell::registry());
    let failed = rooms
        .open(
            &door,
            &format!("locker/item/{item_id}/edit"),
            "locker",
            true,
        )
        .expect("edit route opens fail-closed");
    let retry_id = match failed.room.state.as_ref() {
        Some(wire::room::State::Failed(state)) => state.retry_selector_id.clone(),
        other => panic!("expected failed read state, got {other:?}"),
    };
    assert!(!retry_id.is_empty());

    door.ok(
        "locker.edit_item",
        json!({
            "item_id": item_id,
            "expected_rev": original_rev,
            "type": "login",
            "title": "Concurrent title"
        }),
    );
    let retried = rooms
        .event(&door, failed.instance, &tap(&retry_id))
        .expect("retry event")
        .expect("retry rebuild");
    let text = snapshot::render(&retried.room);
    assert!(text.contains("Concurrent title"), "{text}");

    rooms
        .event(
            &door,
            retried.instance,
            &text_change("field/title", 1, "Saved after retry"),
        )
        .expect("edit title after retry");
    rooms
        .event(&door, retried.instance, &tap("form/save"))
        .expect("save after retry");
    let saved = door
        .reader()
        .expect("reader")
        .run(
            &centraid_domain::apps::locker::ITEM_BY_ID,
            &Args::new().text("id", &item_id),
        )
        .expect("read saved item")
        .rows
        .into_iter()
        .next()
        .expect("saved row");
    assert_eq!(saved.title, "Saved after retry");
}

fn owner_result(effect_id: u64, passed: bool) -> wire::RoomEvent {
    wire::RoomEvent {
        kind: Some(wire::room_event::Kind::EffectResult(
            wire::ShellEffectResult {
                effect_id,
                outcome: Some(wire::shell_effect_result::Outcome::Owner(
                    wire::ShellOwner {
                        passed,
                        ..wire::ShellOwner::default()
                    },
                )),
            },
        )),
    }
}

fn secret_fact(room: &wire::Room) -> Option<&wire::RoomFact> {
    fn in_blocks(blocks: &[wire::RoomBlock]) -> Option<&wire::RoomFact> {
        for block in blocks {
            let Some(kind) = block.kind.as_ref() else {
                continue;
            };
            match kind {
                wire::room_block::Kind::Facts(facts) => {
                    if let Some(fact) = facts
                        .facts
                        .iter()
                        .find(|fact| fact.kind == wire::RoomFactKind::Secret as i32)
                    {
                        return Some(fact);
                    }
                }
                wire::room_block::Kind::Section(section) => {
                    if let Some(fact) = in_blocks(&section.blocks) {
                        return Some(fact);
                    }
                }
                wire::room_block::Kind::ChatThread(thread) => {
                    if let Some(fact) = thread
                        .messages
                        .iter()
                        .flat_map(|message| message.items.iter())
                        .find_map(|item| item.secret.as_ref())
                    {
                        return Some(fact);
                    }
                }
                _ => {}
            }
        }
        None
    }
    match room.state.as_ref()? {
        wire::room::State::Ready(ready) => in_blocks(&ready.blocks),
        _ => None,
    }
}

fn room_blocks(room: &wire::Room) -> &[wire::RoomBlock] {
    match room.state.as_ref() {
        Some(wire::room::State::Ready(ready)) => &ready.blocks,
        other => panic!("expected a ready room state, received {other:?}"),
    }
}

fn text_change(id: &str, seq: u64, text: &str) -> wire::RoomEvent {
    wire::RoomEvent {
        kind: Some(wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: id.to_owned(),
            seq,
            value: Some(wire::room_change::Value::Text(text.to_owned())),
        })),
    }
}

#[test]
fn health_summary_phone_says_workouts_vitals_and_kinds_merge() {
    let door = TestDoor::new("health-room");

    // Seed followed daily totals from Apple Health, then override steps by hand (S5/N3).
    door.ok(
        "measurement.record",
        json!({
            "origin": { "system": "health", "ref": "apple-health", "device_id": "iphone-1", "cursor": "c1" },
            "days": [
                { "day": "2026-11-19", "metric": "steps", "value": 1000 },
                { "day": "2026-11-20", "metric": "steps", "value": 2000 },
                { "day": "2026-11-21", "metric": "steps", "value": 3000 },
                { "day": "2026-11-22", "metric": "steps", "value": 4000 },
                { "day": "2026-11-23", "metric": "steps", "value": 5000 },
                { "day": "2026-11-24", "metric": "steps", "value": 6000 },
                { "day": "2026-11-25", "metric": "steps", "value": 7000 },
                { "day": "2026-11-26", "metric": "steps", "value": 8100 },
                { "day": "2026-11-26", "metric": "sleep_min", "value": 450 }
            ]
        }),
    );
    door.ok(
        "measurement.log",
        json!({ "day": "2026-11-26", "metric": "steps", "value": 9000 }),
    );

    // Seed a workout and discrete readings.
    let w_out = door.ok(
        "workout.log",
        json!({
            "type": "run",
            "title": "Morning loop",
            "starts": "2026-11-26T07:00:00.000Z",
            "moving_s": 3630,
            "distance_m": 5234.0,
            "energy_kcal": 340.26,
            "heart_bpm": 148,
            "notes": "Easy pace"
        }),
    );
    let workout_id = w_out["id"].as_str().expect("workout id").to_owned();

    door.ok(
        "reading.add",
        json!({
            "metric": "weight_kg",
            "at": "2026-11-26T06:30:00.000Z",
            "value": 72.4,
            "context": "morning"
        }),
    );
    door.ok(
        "reading.add",
        json!({
            "metric": "blood_pressure",
            "at": "2026-11-26T06:35:00.000Z",
            "value": 118.0,
            "value2": 76.0
        }),
    );

    let mut rooms = Rooms::new(shell::registry());
    let summary = rooms.open(&door, "health", "home", true).unwrap();
    let rendered = snapshot::render(&summary.room);
    assert!(
        rendered.contains("Apple Health says"),
        "missing Apple Health says: {rendered}"
    );
    assert!(
        rendered.contains("8,100 steps"),
        "missing stated value: {rendered}"
    );
    assert!(
        rendered.contains("9,000 steps"),
        "missing override value: {rendered}"
    );
    let mut metric_rooms = Rooms::new(shell::registry());
    let metric = metric_rooms
        .open(&door, "health/metric/steps", "home", true)
        .unwrap();
    let chart = room_blocks(&metric.room)
        .iter()
        .find_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Chart(chart)) => Some(chart),
            _ => None,
        })
        .expect("the metric chart exists");
    let comparison = chart
        .series
        .first()
        .and_then(|series| series.points.first())
        .expect("the week carries the typical band");
    assert_eq!((comparison.y_low, comparison.y_high), (2500.0, 5500.0));
    snapshot::assert_room("health_summary", &summary.room);

    // Clear override restores Phone's stated value (8,100 steps) and removes Phone says.
    let restored = rooms
        .event(&door, summary.instance, &tap("says/clear/steps"))
        .unwrap()
        .unwrap();
    let restored_text = snapshot::render(&restored.room);
    assert!(
        !restored_text.contains("Apple Health says"),
        "Phone says should disappear after clear: {restored_text}"
    );
    assert!(restored_text.contains("8,100"), "{restored_text}");

    // Imperial units formatting on Vitals & Workouts.
    door.device_put(UNITS_KEY, r#"{"v":1,"value":"imperial"}"#)
        .unwrap();
    let vitals = rooms.open(&door, "health/vitals", "home", true).unwrap();
    let vitals_text = snapshot::render(&vitals.room);
    assert!(
        vitals_text.contains("lb"),
        "expected lb in imperial vitals: {vitals_text}"
    );
    snapshot::assert_room("health_vitals", &vitals.room);

    let workouts = rooms.open(&door, "health/workouts", "home", true).unwrap();
    let workouts_text = snapshot::render(&workouts.room);
    assert!(
        workouts_text.contains("mi"),
        "expected mi in imperial workouts: {workouts_text}"
    );
    snapshot::assert_room("health_workouts", &workouts.room);

    // Workout detail opens cleanly.
    let detail = rooms
        .open(&door, &format!("health/workout/{workout_id}"), "home", true)
        .unwrap();
    assert!(snapshot::render(&detail.room).contains("Morning loop"));

    let edit = rooms
        .open(
            &door,
            &format!("health/workout/{workout_id}/edit"),
            "home",
            false,
        )
        .expect("workout editor opens");
    assert!(
        snapshot::render(&edit.room).contains("Morning loop"),
        "{}",
        snapshot::render(&edit.room)
    );
    rooms
        .event(
            &door,
            edit.instance,
            &text_change("field/title", 1, "Evening loop"),
        )
        .expect("title edit is handled");
    rooms
        .event(&door, edit.instance, &text_change("field/notes", 1, ""))
        .expect("notes clear is handled");
    let saved = rooms
        .event(&door, edit.instance, &tap("form/save"))
        .expect("workout save is handled")
        .expect("editor returns to detail");
    assert!(
        saved
            .room
            .status_line
            .as_ref()
            .is_some_and(|status| !status.refused),
        "title-only workout edit saves while clearing notes: {}",
        snapshot::render(&saved.room)
    );
    let updated = door
        .reader()
        .expect("reader")
        .run(
            &health_reads::WORKOUT_BY_ID,
            &Args::new().text("id", &workout_id),
        )
        .expect("updated workout read");
    let workout = updated.rows.first().expect("workout row");
    assert_eq!(workout.moving_s, Some(3630));
    assert_eq!(workout.distance_m, Some(5234.0));
    assert_eq!(workout.energy_kcal, Some(340.26));
    assert_eq!(workout.heart_bpm, Some(148));
    assert_eq!(workout.notes, None);
    let versions = rooms
        .open(
            &door,
            &format!("health/workout/{workout_id}/versions"),
            "home",
            false,
        )
        .unwrap();
    assert!(snapshot::render(&versions.room).contains("Restore"));
    let preview = rooms
        .event(&door, versions.instance, &tap("version/1"))
        .unwrap()
        .expect("a version opens read only");
    rooms
        .event(&door, preview.instance, &tap("version/restore"))
        .unwrap();
    let restored = rooms
        .open(&door, &format!("health/workout/{workout_id}"), "home", true)
        .unwrap();
    let restored_text = snapshot::render(&restored.room);
    assert!(restored_text.contains("Morning loop"));
    assert!(!restored_text.contains("Evening loop"));

    // New workout form writes a D1 draft on edit and asks before discarding it.
    let new_w = rooms
        .open(&door, "health/workouts/new", "home", true)
        .unwrap();
    rooms
        .event(
            &door,
            new_w.instance,
            &text_change("field/title", 1, "Tempo"),
        )
        .unwrap();
    assert!(door.device_get("draft.v1.workout").is_some());
    let discard = rooms
        .event(&door, new_w.instance, &tap("form/cancel"))
        .unwrap()
        .unwrap();
    assert!(snapshot::render(&discard.room).contains("confirm outlined"));
    assert!(door.device_get("draft.v1.workout").is_some());
    rooms
        .event(&door, new_w.instance, &tap("confirm/yes"))
        .unwrap();
    assert!(door.device_get("draft.v1.workout").is_none());

    // Workout kinds page + concept.merge (V4/N17).
    let kinds = rooms.open(&door, "health/kinds", "home", true).unwrap();
    snapshot::assert_room("health_kinds", &kinds.room);
    let merge_confirm = rooms
        .open(
            &door,
            "health/kind/workout_kind:walk/merge/workout_kind:run",
            "home",
            true,
        )
        .unwrap();
    rooms
        .event(&door, merge_confirm.instance, &tap("confirm/yes"))
        .unwrap();
    let kinds_after = rooms.open(&door, "health/kinds", "home", true).unwrap();
    assert!(!snapshot::render(&kinds_after.room).contains("Walk"));
}

#[test]
fn explicit_new_list_and_reading_forms_resume_drafts_without_writing_before_save() {
    let door = TestDoor::new("explicit-form-drafts");

    // New reminder lists are persisted as device drafts only. Reconstructing the
    // room registry simulates process recreation before the member presses Save.
    let people_list_draft = r#"{"v":1,"kind":"list","fields":{"title":"Personal"}}"#;
    door.device_put("draft.v1.list", people_list_draft).unwrap();
    let mut rooms = Rooms::new(shell::registry());
    let list = rooms
        .open(&door, "reminders/lists/new", "home", true)
        .unwrap();
    rooms
        .event(
            &door,
            list.instance,
            &text_change("field/title", 1, "Weekend"),
        )
        .unwrap();
    let list_draft = r#"draft.v1.task_list"#;
    assert!(door.device_get(list_draft).is_some());
    assert_eq!(
        door.device_get("draft.v1.list").as_deref(),
        Some(people_list_draft)
    );
    assert!(
        door.actions.lock().unwrap().is_empty(),
        "typing must not create a list"
    );

    let mut resumed_rooms = Rooms::new(shell::registry());
    let resumed_list = resumed_rooms
        .open(&door, "reminders/lists/new", "home", true)
        .unwrap();
    assert!(snapshot::render(&resumed_list.room).contains("Weekend"));
    assert!(snapshot::render(&resumed_list.room).contains("drafted"));
    resumed_rooms
        .event(&door, resumed_list.instance, &tap("form/save"))
        .unwrap();
    assert!(door.device_get(list_draft).is_none());
    assert!(
        door.actions
            .lock()
            .unwrap()
            .iter()
            .any(|(name, _)| name == "container.create")
    );

    // Reading type and fields share the same explicit-save boundary. A fresh
    // Rooms instance restores them from the versioned, vault-scoped device row.
    let mut rooms = Rooms::new(shell::registry());
    let reading = rooms
        .open(&door, "health/reading/new", "home", true)
        .unwrap();
    rooms
        .event(
            &door,
            reading.instance,
            &text_change("field/value", 1, "72.5"),
        )
        .unwrap();
    let reading_draft = r#"draft.v1.reading"#;
    assert!(door.device_get(reading_draft).is_some());
    assert!(
        door.actions
            .lock()
            .unwrap()
            .iter()
            .all(|(name, _)| name != "reading.add"),
        "typing must not write a health reading"
    );

    let mut resumed_rooms = Rooms::new(shell::registry());
    let resumed_reading = resumed_rooms
        .open(&door, "health/reading/new", "home", true)
        .unwrap();
    let resumed_text = snapshot::render(&resumed_reading.room);
    assert!(resumed_text.contains("72.5"), "{resumed_text}");
    assert!(resumed_text.contains("drafted"), "{resumed_text}");
    let discard = resumed_rooms
        .event(&door, resumed_reading.instance, &tap("form/cancel"))
        .unwrap()
        .expect("dirty reading asks before discard");
    assert!(snapshot::render(&discard.room).contains("confirm outlined"));
    assert!(door.device_get(reading_draft).is_some());
    resumed_rooms
        .event(&door, resumed_reading.instance, &tap("confirm/yes"))
        .unwrap();
    assert!(door.device_get(reading_draft).is_none());
    assert!(
        door.actions
            .lock()
            .unwrap()
            .iter()
            .all(|(name, _)| name != "reading.add")
    );

    let fresh_reading = resumed_rooms
        .open(&door, "health/reading/new", "home", true)
        .unwrap();
    resumed_rooms
        .event(
            &door,
            fresh_reading.instance,
            &text_change("field/value", 1, "73.0"),
        )
        .unwrap();
    let after_save = resumed_rooms
        .event(&door, fresh_reading.instance, &tap("form/save"))
        .unwrap();
    assert!(
        door.device_get(reading_draft).is_none(),
        "draft should clear after save; action log: {:?}; result: {:?}",
        *door.actions.lock().unwrap(),
        after_save
            .as_ref()
            .map(|shown| snapshot::render(&shown.room))
    );
    assert!(
        door.actions
            .lock()
            .unwrap()
            .iter()
            .any(|(name, _)| name == "reading.add")
    );
}

#[test]
fn health_metric_chart_keeps_elapsed_day_gaps() {
    let door = TestDoor::new("health-summary-gap-day");
    door.ok(
        "measurement.record",
        json!({
            "origin": { "system": "health", "ref": "apple-health", "device_id": "iphone-1", "cursor": "gap" },
            "days": [
                { "day": "2026-11-19", "metric": "steps", "value": 1000 },
                { "day": "2026-11-21", "metric": "steps", "value": 3000 }
            ]
        }),
    );
    let mut rooms = Rooms::new(shell::registry());
    let metric = rooms
        .open(&door, "health/metric/steps", "home", true)
        .unwrap();
    let month = rooms
        .event(
            &door,
            metric.instance,
            &wire::RoomEvent {
                kind: Some(wire::room_event::Kind::Change(wire::RoomChange {
                    selector_id: "range".to_owned(),
                    seq: 1,
                    value: Some(wire::room_change::Value::Option("month".to_owned())),
                })),
            },
        )
        .unwrap()
        .unwrap();
    let chart = room_blocks(&month.room)
        .iter()
        .find_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Chart(chart)) => Some(chart),
            _ => None,
        })
        .expect("the metric chart exists");
    let points = &chart.series.first().expect("the chart has a series").points;
    let xs: Vec<f64> = points.iter().map(|point| point.x).collect();
    assert_eq!(xs.len(), 2, "{xs:?}");
    assert_eq!(
        xs[1] - xs[0],
        2.0,
        "Nov 20 has no reading, so Nov 21 must remain two elapsed days after Nov 19"
    );
}

#[test]
fn reminders_task_edit_refuses_stale_revision_and_keeps_local_draft() {
    const ID: &str = "019a1111-1111-7111-8111-444444444444";
    let door = TestDoor::new("reminders-stale-task-edit");
    door.ok(
        "task.add",
        json!({"id": ID, "title": "Original task", "description": "Original note"}),
    );
    let mut rooms = Rooms::new(shell::registry());
    let form = rooms
        .open(&door, &format!("reminders/task/{ID}/edit"), "home", true)
        .expect("edit form opens");
    let changed = rooms
        .event(
            &door,
            form.instance,
            &text_change("field/title", 1, "My local edit"),
        )
        .expect("local edit event")
        .expect("local edit is retained");

    let path = door.vault.path().to_owned();
    let head = Reader::open(path)
        .expect("reader")
        .run(&entity_reads::REVISION_HEAD, &Args::new().text("id", ID))
        .expect("revision head");
    let expected_rev = head.rows.first().expect("revision exists").seq;
    door.ok(
        "task.edit",
        json!({
            "id": ID,
            "expected_rev": expected_rev,
            "title": "Concurrent server edit"
        }),
    );

    let response = rooms
        .event(&door, form.instance, &tap("form/save"))
        .expect("stale save event")
        .expect("stale save returns the editor");
    let status = response
        .room
        .status_line
        .as_ref()
        .expect("refusal is surfaced");
    assert!(status.refused, "{}", status.sentence);
    assert!(
        snapshot::render(&response.room).contains("My local edit"),
        "the typed draft remains visible after refusal: {}",
        snapshot::render(&response.room)
    );
    assert!(snapshot::render(&changed.room).contains("My local edit"));
}

#[test]
fn health_workout_and_reading_edits_refuse_stale_revisions() {
    let door = TestDoor::new("health-stale-edits");
    let workout_id = door.ok(
        "workout.log",
        json!({
            "type": "run",
            "title": "Morning run",
            "starts": "2026-11-26T07:00:00.000Z",
            "moving_s": 1800
        }),
    )["id"]
        .as_str()
        .expect("workout id")
        .to_owned();
    let reading_id = door.ok(
        "reading.add",
        json!({
            "metric": "weight_kg",
            "at": "2026-11-26T08:00:00.000Z",
            "value": 72.5,
            "context": "before"
        }),
    )["id"]
        .as_str()
        .expect("reading id")
        .to_owned();

    let mut rooms = Rooms::new(shell::registry());
    let workout = rooms
        .open(
            &door,
            &format!("health/workout/{workout_id}/edit"),
            "home",
            true,
        )
        .expect("workout editor opens");
    assert!(snapshot::render(&workout.room).contains("Morning run"));
    rooms
        .event(
            &door,
            workout.instance,
            &text_change("field/title", 1, "Local workout title"),
        )
        .expect("workout title event");
    let head = Reader::open(door.vault.path())
        .expect("reader")
        .run(
            &entity_reads::REVISION_HEAD,
            &Args::new().text("id", &workout_id),
        )
        .expect("workout revision head");
    let revision = head.rows.first().expect("workout revision row").seq;
    door.ok(
        "workout.edit",
        json!({
            "id": workout_id,
            "expected_rev": revision,
            "title": "Concurrent workout title"
        }),
    );
    let response = rooms
        .event(&door, workout.instance, &tap("form/save"))
        .expect("workout save event")
        .expect("stale workout refusal returns form");
    assert!(
        response
            .room
            .status_line
            .as_ref()
            .is_some_and(|status| status.refused)
    );
    assert!(snapshot::render(&response.room).contains("Local workout title"));

    let reading = rooms
        .open(
            &door,
            &format!("health/reading/{reading_id}/edit"),
            "home",
            true,
        )
        .expect("reading editor opens");
    rooms
        .event(
            &door,
            reading.instance,
            &text_change("field/context", 1, "Local reading context"),
        )
        .expect("reading context event");
    let head = Reader::open(door.vault.path())
        .expect("reader")
        .run(
            &entity_reads::REVISION_HEAD,
            &Args::new().text("id", &reading_id),
        )
        .expect("reading revision head");
    let revision = head.rows.first().expect("reading revision row").seq;
    door.ok(
        "reading.edit",
        json!({
            "id": reading_id,
            "expected_rev": revision,
            "context": "Concurrent reading context"
        }),
    );
    let response = rooms
        .event(&door, reading.instance, &tap("form/save"))
        .expect("reading save event")
        .expect("stale reading refusal returns form");
    assert!(
        response
            .room
            .status_line
            .as_ref()
            .is_some_and(|status| status.refused)
    );
    assert!(snapshot::render(&response.room).contains("Local reading context"));
}

#[test]
fn reminders_common_date_words_do_not_block_save_or_clear_explicit_due() {
    const ID: &str = "019a1111-1111-7111-8111-555555555555";
    let door = TestDoor::new("reminders-common-date-words");
    door.ok(
        "task.add",
        json!({"id": ID, "title": "Call clinic", "due": "2026-12-02"}),
    );
    let mut rooms = Rooms::new(shell::registry());
    let edit = rooms
        .open(&door, &format!("reminders/task/{ID}/edit"), "home", true)
        .expect("edit form opens");
    let edited = rooms
        .event(
            &door,
            edit.instance,
            &text_change("field/title", 1, "Call May"),
        )
        .expect("title event")
        .expect("title change rebuilds form");
    let edited_snapshot = snapshot::render(&edited.room);
    assert!(
        !edited_snapshot.contains("date wording is unclear"),
        "a month name alone is ordinary title text: {edited_snapshot}"
    );
    assert!(
        !edited_snapshot.contains("save_disabled"),
        "the existing explicit due date leaves Save enabled: {edited_snapshot}"
    );
    let saved = rooms
        .event(&door, edit.instance, &tap("form/save"))
        .expect("save event")
        .expect("save response");
    let row = Reader::open(door.vault.path())
        .expect("reader")
        .run(
            &centraid_domain::apps::reminders::BY_ID,
            &Args::new().text("id", ID),
        )
        .expect("read saved task");
    assert!(
        saved
            .room
            .status_line
            .as_ref()
            .is_some_and(|status| !status.refused),
        "common words should not block save; movement={:?}, room_key={}, room={}, task={:?}",
        saved.movement,
        saved.room.key,
        snapshot::render(&saved.room),
        row.rows.first()
    );
    assert_eq!(
        row.rows.first().and_then(|task| task.due.as_deref()),
        Some("2026-12-02")
    );
    assert_eq!(
        row.rows.first().map(|task| task.title.as_str()),
        Some("Call May"),
        "Save persists the title while preserving the explicit existing due date"
    );

    let new = rooms
        .open(&door, "reminders/new", "home", true)
        .expect("new task form opens");
    rooms
        .event(
            &door,
            new.instance,
            &text_change("field/title", 1, "Plan next sprint"),
        )
        .expect("title event")
        .expect("title change rebuilds form");
    let saved = rooms
        .event(&door, new.instance, &tap("form/save"))
        .expect("save event")
        .expect("save response");
    assert!(
        saved
            .room
            .status_line
            .as_ref()
            .is_some_and(|status| !status.refused),
        "ordinary natural-language words do not block quick-add"
    );

    for (title, query) in [
        ("Choose Monday or Tuesday", "Choose Monday or Tuesday"),
        ("Plan next May", "Plan next May"),
    ] {
        let ambiguous = rooms
            .open(&door, "reminders/new", "home", true)
            .expect("ambiguous quick-add form opens");
        let changed = rooms
            .event(
                &door,
                ambiguous.instance,
                &text_change("field/title", 1, title),
            )
            .expect("ambiguous title input")
            .expect("ambiguous title rebuilds the form");
        assert!(
            snapshot::render(&changed.room).contains("date wording is unclear"),
            "ambiguous alternatives need an explicit due date before save: {}",
            snapshot::render(&changed.room)
        );
        let refused = rooms
            .event(&door, ambiguous.instance, &tap("form/save"))
            .expect("ambiguous save event")
            .expect("save remains in the editor");
        assert!(
            refused
                .room
                .status_line
                .as_ref()
                .is_some_and(|status| status.refused),
            "ambiguous title cannot silently commit: {}",
            snapshot::render(&refused.room)
        );
        let persisted = Reader::open(door.vault.path())
            .expect("typed reader opens")
            .run(
                &centraid_domain::apps::entity::TITLES_BY_KIND_PAGE,
                &Args::new().text("kind", "task"),
            )
            .expect("typed task lookup after refused save");
        assert!(
            !persisted
                .rows
                .iter()
                .any(|r| r.title.to_lowercase().contains(query)),
            "refused ambiguity leaves no task in Vault: {persisted:?}"
        );
    }

    let invalid = rooms
        .open(&door, "reminders/new", "home", true)
        .expect("invalid-date task form opens");
    rooms
        .event(
            &door,
            invalid.instance,
            &text_change("field/title", 1, "Submit report 2026-02-31"),
        )
        .expect("invalid-date title event");
    let refused = rooms
        .event(&door, invalid.instance, &tap("form/save"))
        .expect("invalid-date save event")
        .expect("invalid explicit date remains in editor");
    assert!(
        refused
            .room
            .status_line
            .as_ref()
            .is_some_and(|status| status.refused),
        "an impossible explicit date still asks for correction"
    );
    assert!(snapshot::render(&refused.room).contains("date wording is unclear"));
}

#[test]
fn locker_secure_wall_masked_facts_type_change_alerts_and_no_drafts() {
    let door = TestDoor::new("locker-room");

    // Seed a Locker login item with plaintext username, sealed password, date field + expiry reminder,
    // and a sealed capture file (kind = "file", I7).
    let item_id = "019a1111-1111-7111-8111-111111111111";
    let date_field_id = "019a1111-1111-7111-8111-222222222222";
    let key_id = door.vault.locker_generation().expect("locker key");
    let sealed_secret = "lk1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    let sealed_file = "lk1:BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB";
    let mut file_bytes = Vec::new();
    file_bytes.extend_from_slice(b"lkf1");
    file_bytes.extend_from_slice(&65_536u32.to_be_bytes());
    file_bytes.extend_from_slice(&[0x55u8; 32]);
    let blob_hash = door
        .vault
        .blobs()
        .expect("blobs")
        .put(&file_bytes)
        .expect("put blob");
    door.ok(
        "blob.stage",
        json!({ "hash": blob_hash, "size": file_bytes.len() }),
    );
    door.ok(
        "locker.add_item",
        json!({
            "item_id": item_id,
            "type": "login",
            "title": "GitHub",
            "fields": [
                { "field_key": "username", "label": "Username", "kind": "text", "value": "srikanth" },
                { "field_key": "password", "label": "Password", "kind": "sealed", "value": sealed_secret, "key_id": key_id },
                { "field_id": date_field_id, "label": "Passport renewal", "kind": "date", "value": "2027-01-15" },
                { "field_id": "019a1111-1111-7111-8111-333333333333", "label": "Recovery PDF", "kind": "file", "value": sealed_file, "blob": blob_hash, "key_id": key_id }
            ]
        }),
    );
    door.ok(
        "reminder.add",
        json!({ "entity_id": item_id, "field_id": date_field_id, "offset_min": 1440 }),
    );

    let mut rooms = Rooms::new(shell::registry());

    // Locked state: secure = true, wall block inside Ready, no search.
    let locked = rooms.open(&door, "locker", "home", true).unwrap();
    assert!(
        locked.room.secure,
        "Locker locked room must set secure = true"
    );
    assert!(locked.room.search.is_none(), "No search while locked");
    snapshot::assert_room("locker_locked", &locked.room);

    let deep_link = rooms
        .open(&door, &format!("locker/item/{item_id}"), "deep-link", true)
        .expect("locked deep link is gated");
    assert_eq!(deep_link.room.key, "locker");
    assert!(deep_link.room.secure);
    assert!(deep_link.room.search.is_none());

    // Unlock via wall/unlock.
    let unlock_request = rooms
        .event(&door, locked.instance, &tap("wall/unlock"))
        .unwrap()
        .unwrap();
    let effect = rooms
        .take_effects()
        .into_iter()
        .find(|effect| matches!(effect.kind, Some(wire::shell_effect::Kind::OwnerCheck(_))))
        .expect("unlock requires owner check");
    let unlocked = rooms
        .event(
            &door,
            unlock_request.instance,
            &wire::RoomEvent {
                kind: Some(wire::room_event::Kind::EffectResult(
                    wire::ShellEffectResult {
                        effect_id: effect.effect_id,
                        outcome: Some(wire::shell_effect_result::Outcome::Owner(
                            wire::ShellOwner {
                                passed: true,
                                ..Default::default()
                            },
                        )),
                    },
                )),
            },
        )
        .unwrap()
        .unwrap();
    assert!(unlocked.room.secure);
    snapshot::assert_room("locker_unlocked", &unlocked.room);
    let every_item = rooms
        .event(&door, unlocked.instance, &tap("tile/all"))
        .unwrap()
        .unwrap();
    let unlocked_text = snapshot::render(&every_item.room);
    assert!(unlocked_text.contains("GitHub"));
    assert!(
        !unlocked_text.contains("Share"),
        "P4/N13: no Share in Locker"
    );

    // Detail room: masked secret + sealed file, no plaintext ciphertext, no Share.
    let detail = rooms
        .open(&door, &format!("locker/item/{item_id}"), "home", true)
        .unwrap();
    assert!(detail.room.secure);
    let detail_text = snapshot::render(&detail.room);
    assert!(detail_text.contains("srikanth"));
    assert!(detail_text.contains("sealed"));
    assert!(
        !detail_text.contains(sealed_secret),
        "sealed value never renders"
    );
    assert!(
        !detail_text.contains(sealed_file),
        "sealed file key never renders"
    );
    assert!(
        !detail_text.contains(&blob_hash),
        "blob identity never renders on Locker wall"
    );
    assert!(!detail_text.contains("Share"));
    snapshot::assert_room("locker_detail", &detail.room);

    // Type change from login -> card keeps extra fields (N4/V3).
    let change_type = rooms
        .open(&door, &format!("locker/item/{item_id}/type"), "home", true)
        .unwrap();
    assert!(change_type.room.secure);
    rooms
        .event(&door, change_type.instance, &tap("type/card"))
        .unwrap();
    let after_retype = rooms
        .open(&door, &format!("locker/item/{item_id}"), "home", true)
        .unwrap();
    let retype_text = snapshot::render(&after_retype.room);
    assert!(retype_text.contains("Card"));
    assert!(
        retype_text.contains("srikanth"),
        "extra field must survive type change"
    );

    // Masked expiry alerts: never name the item or field, Snooze only (S9/N19).
    let alerts = rooms.open(&door, "locker/alerts", "home", true).unwrap();
    assert!(alerts.room.secure);
    let alerts_text = snapshot::render(&alerts.room);
    assert!(alerts_text.contains("An item in Locker expires soon"));
    assert!(
        !alerts_text.contains("GitHub"),
        "S9/N19: alert must not name item"
    );
    assert!(
        !alerts_text.contains("Passport renewal"),
        "S9/N19: alert must not name field"
    );
    snapshot::assert_room("locker_alerts", &alerts.room);

    // New item form: M9 — NO drafts on disk!
    let new_item = rooms.open(&door, "locker/new", "home", true).unwrap();
    assert!(new_item.room.secure);
    rooms
        .event(
            &door,
            new_item.instance,
            &text_change("field/title", 1, "Secret"),
        )
        .unwrap();
    assert!(
        door.device_get("draft.v1.locker_item").is_none(),
        "M9: Locker must never write drafts to disk"
    );

    // Unsupported export is not a Locker route or claim.
    assert!(matches!(
        rooms.open(&door, "locker/export", "home", true),
        Err(centraid_screens::room::Refusal::NoRoom(_))
    ));
}

#[test]
fn chat_live_cards_attachments_tombstones_clear_and_concepts() {
    let door = TestDoor::new("chat-room");

    // Create two entities: one stays live, one gets purged so its card & attachment render tombstones!
    let live_person = door.ok("person.add", json!({ "title": "Ana Diaz" }))["id"]
        .as_str()
        .expect("id")
        .to_owned();
    let doomed_doc = door.ok(
        "document.create_text",
        json!({ "title": "Secret draft", "body_text": "ephemeral" }),
    )["id"]
        .as_str()
        .expect("id")
        .to_owned();

    let saved = door.ok(
        "thread.save_turn",
        json!({
            "turn": {
                "question": {
                    "text": "Who am I meeting?",
                    "attachments": [
                        { "form": "document", "entity_id": doomed_doc }
                    ]
                },
                "answer": {
                    "outcome": "answered",
                    "text": "You are meeting Ana Diaz.",
                    "cards": [
                        { "entity_id": live_person, "qualifier": "person" },
                        { "entity_id": doomed_doc, "qualifier": "doc" }
                    ]
                }
            }
        }),
    );
    let thread_id = saved["thread_id"].as_str().expect("thread_id").to_owned();

    // Trash & purge the doomed doc -> message_card.entity_id & message_attachment.entity_id become NULL.
    door.ok("entity.trash", json!({ "id": doomed_doc }));
    door.ok("entity.purge", json!({ "id": doomed_doc }));

    let mut rooms = Rooms::new(shell::registry());
    let root = rooms.open(&door, "chat", "chat", true).unwrap();
    snapshot::assert_room("chat_root", &root.room);

    let thread = rooms
        .open(&door, &format!("chat/{thread_id}"), "chat", true)
        .unwrap();
    let thread_text = snapshot::render(&thread.room);
    assert!(
        thread_text.contains("Ana Diaz"),
        "live card must resolve live title"
    );
    assert!(
        thread_text.contains("An item you deleted"),
        "S1/S2: purged card must render tombstone: {thread_text}"
    );
    assert!(
        thread_text.contains("[A deleted item]"),
        "S1b: purged attachment must render tombstone: {thread_text}"
    );
    assert!(
        !thread_text.contains("Secret draft"),
        "purged title must never appear"
    );
    snapshot::assert_room("chat_thread", &thread.room);

    // Concepts (touch_kind & relation) rename & merge (V4).
    let concepts = rooms.open(&door, "chat/concepts", "chat", true).unwrap();
    snapshot::assert_room("chat_concepts", &concepts.room);

    // Clear chats trashes every chat, undoably.
    let list = rooms.open(&door, "chat/threads", "chat", true).unwrap();
    let cleared = rooms
        .event(&door, list.instance, &tap("menu/clear"))
        .unwrap()
        .expect("list redraws");
    let text = snapshot::render(&cleared.room);
    assert!(!text.contains("Who am I meeting?"), "{text}");
    assert!(!text.contains("wasn't valid"), "{text}");
    let root_after = rooms.open(&door, "chat", "chat", true).unwrap();
    assert!(snapshot::render(&root_after.room).contains("Checking this phone"));
}

#[test]
fn chat_locker_reveal_is_owner_gated_and_wiped_on_cover_background_and_reopen() {
    let door = TestDoor::new("chat-locker-reveal");
    let item_id = door.ok(
        "locker.add_item",
        json!({
            "item_id": "019a1111-1111-7111-8111-111111111111",
            "type": "login",
            "title": "Bank login",
            "fields": [{
                "field_key": "password",
                "label": "Password",
                "kind": "sealed",
                "value": "lk1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
                "key_id": door.vault.locker_generation().expect("Locker key")
            }]
        }),
    )["id"]
        .as_str()
        .unwrap_or("019a1111-1111-7111-8111-111111111111")
        .to_owned();
    let locker_fields = door
        .reader()
        .expect("reader")
        .run(
            &centraid_domain::apps::locker::FIELDS_OF_ITEM,
            &Args::new().text("item_id", &item_id),
        )
        .expect("Locker metadata")
        .rows;
    let thread_id = door.ok(
        "thread.save_turn",
        json!({
            "turn": {
                "question": { "text": "Show my saved password." },
                "answer": {
                    "outcome": "answered",
                    "text": "This stays in the member's Locker view.",
                    "cards": [{ "entity_id": item_id, "qualifier": "reveal_password" }]
                }
            }
        }),
    )["thread_id"]
        .as_str()
        .expect("thread id")
        .to_owned();

    let mut rooms = Rooms::new(shell::registry());
    let opened = rooms
        .open(&door, &format!("chat/{thread_id}"), "chat", true)
        .expect("thread opens");
    let fact = secret_fact(&opened.room).unwrap_or_else(|| {
        panic!(
            "masked sealed card fact missing; fields={locker_fields:?}, room={}",
            snapshot::render(&opened.room)
        )
    });
    assert!(fact.sealed);
    assert!(fact.value.is_empty());
    assert!(!snapshot::render(&opened.room).contains("chat-card-secret-sentinel"));

    let prompted = rooms
        .event(&door, opened.instance, &tap(&fact.reveal_selector_id))
        .expect("tap asks owner check")
        .expect("prompt rebuild");
    let request = rooms
        .take_effects()
        .into_iter()
        .find(|effect| {
            matches!(effect.kind.as_ref(), Some(wire::shell_effect::Kind::OwnerCheck(check)) if !check.cancel)
        })
        .expect("owner check request");

    let covered = rooms
        .open(&door, "chat/threads", "chat", false)
        .expect("cover thread with another page");
    assert_eq!(covered.depth, prompted.depth + 1);
    assert!(rooms.take_effects().iter().any(|effect| {
        matches!(effect.kind.as_ref(), Some(wire::shell_effect::Kind::OwnerCheck(check)) if check.cancel)
    }));
    assert!(
        rooms
            .event(
                &door,
                opened.instance,
                &owner_result(request.effect_id, true)
            )
            .expect("late covered result is ignored")
            .is_none()
    );
    let returned = rooms
        .event(&door, covered.instance, &tap("back"))
        .expect("return to thread")
        .expect("thread is rebuilt");
    let fact = secret_fact(&returned.room).expect("masked after return");
    assert!(fact.sealed);
    assert!(fact.value.is_empty());

    let prompted = rooms
        .event(&door, returned.instance, &tap(&fact.reveal_selector_id))
        .expect("owner refusal prompt")
        .expect("prompt shown");
    let request = rooms
        .take_effects()
        .into_iter()
        .find(|effect| {
            matches!(effect.kind.as_ref(), Some(wire::shell_effect::Kind::OwnerCheck(check)) if !check.cancel)
        })
        .expect("owner check request");
    let refused = rooms
        .event(
            &door,
            prompted.instance,
            &owner_result(request.effect_id, false),
        )
        .expect("owner refusal")
        .expect("masked refusal room");
    assert!(
        refused
            .room
            .status_line
            .as_ref()
            .is_some_and(|status| status.refused)
    );
    assert!(!snapshot::render(&refused.room).contains("chat-card-secret-sentinel"));
    assert!(secret_fact(&refused.room).is_some_and(|fact| fact.sealed && fact.value.is_empty()));

    let prompted = rooms
        .event(
            &door,
            refused.instance,
            &tap(&secret_fact(&refused.room)
                .expect("still masked")
                .reveal_selector_id),
        )
        .expect("second owner prompt")
        .expect("prompt shown");
    let request = rooms
        .take_effects()
        .into_iter()
        .find(|effect| {
            matches!(effect.kind.as_ref(), Some(wire::shell_effect::Kind::OwnerCheck(check)) if !check.cancel)
        })
        .expect("second owner check request");
    let revealed = rooms
        .event(
            &door,
            prompted.instance,
            &owner_result(request.effect_id, true),
        )
        .expect("owner approval")
        .expect("revealed room");
    assert!(revealed.room.secure);
    let fact = secret_fact(&revealed.room).expect("revealed fact");
    assert!(!fact.sealed);
    assert_eq!(fact.value, "chat-card-secret-sentinel");
    let stored_messages = Reader::open(door.vault.path())
        .expect("thread reader")
        .run(
            &chat_reads::MESSAGES,
            &Args::new().text("thread_id", &thread_id),
        )
        .expect("read saved transcript");
    assert!(
        stored_messages
            .rows
            .iter()
            .all(|message| !message.text.contains("chat-card-secret-sentinel"))
    );

    // A successful reveal stamps last_used_at, but does not change sealed field contents.
    assert!(rooms.changed(&door, ["locker_item"]).is_empty());
    let after_use = rooms.top("chat").expect("revealed thread remains top");
    assert_eq!(
        secret_fact(&after_use.room).map(|fact| fact.value.as_str()),
        Some("chat-card-secret-sentinel")
    );

    // A sealed-field source event clears the value and rebuilds the card masked.
    let changed_field = rooms.changed(&door, ["locker_item_field"]);
    assert_eq!(changed_field.len(), 1);
    let fact = secret_fact(&changed_field[0].room).expect("field-change masks reveal");
    assert!(fact.sealed && fact.value.is_empty());
    assert!(!snapshot::render(&changed_field[0].room).contains("chat-card-secret-sentinel"));

    rooms
        .open(&door, "home", "home", true)
        .expect("switch away to Home tab");
    let tab_return = rooms
        .open(&door, &format!("chat/{thread_id}"), "chat", false)
        .expect("return to chat tab");
    assert!(!snapshot::render(&tab_return.room).contains("chat-card-secret-sentinel"));
    assert!(secret_fact(&tab_return.room).is_some_and(|fact| fact.sealed));

    let background = rooms.background_lock_locker(&door, || door.locker_lock());
    assert!(background.is_empty());
    let foreground = rooms.foreground(&door);
    let chat = foreground
        .iter()
        .find(|shown| shown.tab == "chat")
        .expect("chat re-rendered after foreground");
    assert!(!snapshot::render(&chat.room).contains("chat-card-secret-sentinel"));
    assert!(secret_fact(&chat.room).is_some_and(|fact| fact.sealed && fact.value.is_empty()));
    let reopened = rooms
        .open(&door, &format!("chat/{thread_id}"), "chat", true)
        .expect("stored thread reopens");
    assert!(!reopened.room.secure);
    assert!(!snapshot::render(&reopened.room).contains("chat-card-secret-sentinel"));
    assert!(secret_fact(&reopened.room).is_some_and(|fact| fact.sealed));
}

#[test]
fn chat_cards_open_every_supported_app_entity_kind() {
    let door = TestDoor::new("chat-card-routes");
    let note = door.ok("note.create", json!({"title":"Card note","body":"text"}))["id"]
        .as_str()
        .expect("note id")
        .to_owned();
    let document = door.ok(
        "document.create_text",
        json!({"title":"Card document","body_text":"text"}),
    )["id"]
        .as_str()
        .expect("document id")
        .to_owned();
    let photo_bytes = b"photo bytes";
    let photo_blob = door.blobs.put(photo_bytes).expect("photo blob is staged");
    let photo = door.ok(
        "photo.add",
        json!({
            "title":"Card photo",
            "blob":photo_blob,
            "media_type":"image/jpeg",
            "size":photo_bytes.len(),
            "form":"photo"
        }),
    )["id"]
        .as_str()
        .expect("photo id")
        .to_owned();
    let event = door.ok(
        "event.propose",
        json!({
            "title":"Card event",
            "starts":"2026-11-28T13:00",
            "ends":"2026-11-28T14:00",
            "timing":"floating"
        }),
    )["id"]
        .as_str()
        .expect("event id")
        .to_owned();
    let task = door.ok("task.add", json!({"title":"Card task"}))["id"]
        .as_str()
        .expect("task id")
        .to_owned();
    let saved = door.ok(
        "thread.save_turn",
        json!({
            "turn": {
                "question": {"text":"Open these cards"},
                "answer": {
                    "outcome":"answered",
                    "text":"Here are the items.",
                    "cards":[
                        {"entity_id":note,"qualifier":"note"},
                        {"entity_id":document,"qualifier":"document"},
                        {"entity_id":photo,"qualifier":"photo"},
                        {"entity_id":event,"qualifier":"event"},
                        {"entity_id":task,"qualifier":"task"}
                    ]
                }
            }
        }),
    );
    let thread_id = saved["thread_id"].as_str().expect("thread id");
    let expected = [
        format!("notes/note/{note}"),
        format!("docs/doc/{document}"),
        format!("photos/photo/{photo}"),
        format!("calendar/event/{event}"),
        format!("reminders/task/{task}"),
    ];
    let mut rooms = Rooms::new(shell::registry());
    for (index, key) in expected.iter().enumerate() {
        let thread = rooms
            .open(&door, &format!("chat/{thread_id}"), "chat", true)
            .expect("thread opens");
        let selector = format!("msg/1/card/{index}");
        let rendered = snapshot::render(&thread.room);
        assert!(
            rendered.contains(&format!("#{selector}")),
            "missing {selector} for {key}: {rendered}"
        );
        let shown = rooms
            .event(&door, thread.instance, &tap(&selector))
            .unwrap_or_else(|_| panic!("card selector {selector} was not dispatched"))
            .unwrap_or_else(|| panic!("card destination failed to rebuild: {key} (index {index})"));
        assert_eq!(shown.room.key, *key, "card index {index}");
    }
}

#[test]
fn deferred_core_reads_and_shell_backup_settings_actions() {
    let door = TestDoor::new("core-reads");
    door.ok(
        "measurement.record",
        json!({
            "origin": { "system": "health", "ref": "apple-health", "device_id": "iphone-1", "cursor": "cur-42" },
            "days": [{ "day": "2026-11-27", "metric": "steps", "value": 5000 }]
        }),
    );

    let reader = door.reader().unwrap();
    let stores = reader
        .run(
            &entity_reads::FOLLOWED_STORES,
            &Args::new().text("system", "health"),
        )
        .unwrap();
    assert_eq!(stores.rows.len(), 1);
    assert_eq!(stores.rows[0].cursor.as_deref(), Some("cur-42"));

    let cursor = reader
        .run(
            &entity_reads::ORIGIN_CURSOR,
            &Args::new()
                .text("system", "health")
                .text("ref", "apple-health"),
        )
        .unwrap();
    assert_eq!(cursor.rows.len(), 1);
    assert_eq!(cursor.rows[0].cursor.as_deref(), Some("cur-42"));

    let files = reader
        .run(&entity_reads::FILES_FOLLOWED, &Args::new())
        .unwrap();
    assert!(files.rows.is_empty());

    let person_id = door.ok("person.add", json!({ "title": "Priya" }))["id"]
        .as_str()
        .expect("id")
        .to_owned();
    door.ok(
        "person.edit",
        json!({ "id": person_id, "role": "Engineer" }),
    );
    let versions = reader
        .run(
            &entity_reads::EARLIER_VERSIONS,
            &Args::new().text("id", &person_id),
        )
        .unwrap();
    assert!(!versions.rows.is_empty());

    let diffs = reader
        .run(
            &entity_reads::PHONE_DIFFERENCES,
            &Args::new().text("id", &person_id),
        )
        .unwrap();
    assert!(diffs.rows.is_empty());

    // Settings' Backup row opens the native Backup page; the recovery key is an owner-check sheet.
    let mut rooms = Rooms::new(shell::registry());
    let settings = rooms.open(&door, "settings", "home", true).unwrap();
    rooms
        .event(&door, settings.instance, &tap("row/backup"))
        .unwrap();
    assert!(
        rooms.take_effects().iter().any(|effect| matches!(
            &effect.kind,
            Some(wire::shell_effect::Kind::OpenScreen(open))
                if open.route.as_ref().is_some_and(|route| route.screen == "backup.home")
        )),
        "Settings' Backup row opens backup.home"
    );
    let settings = rooms.open(&door, "settings", "home", true).unwrap();
    let rec = rooms
        .event(&door, settings.instance, &tap("row/recovery-key"))
        .unwrap()
        .unwrap();
    assert!(snapshot::render(&rec.room).contains("owner"));
}

#[test]
fn moving_a_workout_to_the_trash_from_its_page_returns_to_the_list() {
    let door = TestDoor::new("workout-trash-pops");
    let id = door.ok(
        "workout.log",
        json!({ "type": "run", "title": "Morning loop", "starts": "2026-11-26T07:00:00.000Z" }),
    )["id"]
        .as_str()
        .expect("workout id")
        .to_owned();
    let mut rooms = Rooms::new(shell::registry());
    let list = rooms
        .open(&door, "health/workouts", "home", true)
        .expect("workouts open");
    let detail = rooms
        .open(&door, &format!("health/workout/{id}"), "home", false)
        .expect("detail opens");
    let shown = rooms
        .event(&door, detail.instance, &tap("footer/trash"))
        .expect("trash is handled")
        .expect("a page is shown");
    assert_eq!(shown.instance, list.instance, "the list is shown again");
    assert!(shown.room.status_line.as_ref().is_some_and(|s| !s.refused));
    assert_eq!(rooms.depth("home"), 1);
}

#[test]
fn health_connect_says_what_it_reads_and_connects_from_one_action() {
    let door = TestDoor::new("health-connect");
    let mut rooms = Rooms::new(shell::registry());
    let connect = rooms
        .open(&door, "health/connect", "health", false)
        .expect("Connect opens");
    let text = snapshot::render(&connect.room);
    for words in [
        "Your daily totals, kept with you",
        "Active energy and exercise",
        "Each one: kind, time, distance",
        "Connect to Apple Health",
    ] {
        assert!(text.contains(words), "missing {words}: {text}");
    }
    assert!(text.contains("#connect/primary"), "{text}");
}
