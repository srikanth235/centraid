//! The six list rooms the boards draw (Notes, Reminders today, People, Money, Docs and Photos),
//! each seeded with a row of every variant its room code can draw, so a board check sees them all.

use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_screens::room::snapshot;
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::json;

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOVEMBER: i64 = 1_795_687_200_000;
const JUNE: i64 = 1_781_517_600_000;
const DAY_MS: i64 = 86_400_000;

fn phone(dir: &std::path::Path, label: &str, now: i64) -> (Handle, Arc<FixedClock>) {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("phrase")
        .seed();
    let clock = Arc::new(FixedClock::at(now));
    let handle = Core::open(
        CoreConfig::new(dir.join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(clock.clone(), Arc::new(SeededIds::new(label))),
    )
    .expect("core opens");
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("vault founded");
    handle
        .open_own_bytes(dir.join("vault.bytes"))
        .expect("byte store opens");
    centraid_screens::attach(&handle);
    (handle, clock)
}

fn cmd(handle: &Handle, name: &str, input: serde_json::Value) {
    let key = format!("lists-{name}-{input}");
    let out = handle
        .command(name, &input, &key)
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    assert_eq!(
        out.status,
        centraid_vault::CommandStatus::Executed,
        "{name}: {:?}",
        out.reason
    );
}

fn id(n: u32) -> String {
    format!("01900000-0000-7000-8000-{:012}", n)
}

fn root(handle: &Handle, key: &str, root: bool) -> wire::RoomShown {
    let answer = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(wire::room_request::Kind::Open(wire::RoomOpen {
                    key: key.to_owned(),
                    tab: key.split('/').next().unwrap_or(key).to_owned(),
                    root,
                    ..Default::default()
                })),
            })),
        })
        .expect("room call")
        .kind
        .expect("kind");
    let wire::response::Kind::Room(resp) = answer else {
        panic!("room response");
    };
    resp.shown.into_iter().next().expect("shown")
}

fn stage(handle: &Handle, media_type: &str, bytes: &[u8]) -> wire::StageHandle {
    let frame = |kind| {
        let answer = handle
            .call(&wire::Request {
                kind: Some(wire::request::Kind::Stage(wire::StageRequest {
                    kind: Some(kind),
                    owner_vault_id: String::new(),
                })),
            })
            .expect("stage frame");
        let wire::response::Kind::Stage(stage) = answer.kind.expect("stage answer") else {
            panic!("stage response");
        };
        stage.kind.expect("stage kind")
    };
    let wire::stage_response::Kind::Begun(begun) = frame(wire::stage_request::Kind::Begin(
        wire::StageBegin {
            media_type: media_type.to_owned(),
            byte_size: bytes.len() as u64,
            source: wire::StageSource::Owned as i32,
            ..Default::default()
        }
        .into(),
    )) else {
        panic!("stage begin");
    };
    frame(wire::stage_request::Kind::Chunk(wire::StageChunk {
        staging_id: begun.staging_id.clone(),
        seq: 0,
        payload: bytes.to_vec(),
    }));
    let wire::stage_response::Kind::Handle(staged) =
        frame(wire::stage_request::Kind::End(wire::StageEnd {
            staging_id: begun.staging_id,
        }))
    else {
        panic!("stage end");
    };
    staged
}

fn drawn(shown: &wire::RoomShown, name: &str, variants: &[&str]) {
    let room = shown.room.as_ref().expect("room");
    snapshot::assert_room(name, room);
    let text = snapshot::render(room);
    for variant in variants {
        assert!(text.contains(variant), "{name} draws no {variant}:\n{text}");
    }
}

#[test]
fn notes_docs_and_photos_draw_every_variant() {
    let dir = tempfile::tempdir().expect("dir");
    let (handle, _) = phone(dir.path(), "lists-notes", NOVEMBER);

    cmd(
        &handle,
        "person.add",
        json!({ "id": id(1050), "title": "Priya Nair" }),
    );
    cmd(
        &handle,
        "container.add",
        json!({ "id": id(1010), "kind": "notebook", "title": "Field Notes" }),
    );
    cmd(
        &handle,
        "note.add",
        json!({ "id": id(1020), "title": "Trip Plan", "body": "Pack boots, map, and call [[Priya Nair]].", "notebook_id": id(1010) }),
    );
    cmd(
        &handle,
        "flag.set",
        json!({ "flag": "starred", "ids": [id(1020)] }),
    );
    cmd(
        &handle,
        "note.add",
        json!({ "id": id(1030), "title": "Reading List", "body": "See [[Trip Plan]] for travel books.", "notebook_id": id(1010) }),
    );
    cmd(
        &handle,
        "note.add",
        json!({ "id": id(1031), "title": "Packing", "body": "- [x] Boots\n- [ ] Map\n- [ ] Torch" }),
    );
    cmd(
        &handle,
        "note.add",
        json!({ "id": id(1032), "title": "Call about the lease", "body": "Ask about the renewal." }),
    );
    cmd(
        &handle,
        "edge.add",
        json!({ "from": id(1032), "rel": "about", "to": id(1050) }),
    );
    drawn(
        &root(&handle, "notes", true),
        "notes_list",
        &[
            "chips=\"About",
            "trailing=\"1 of 3 done\"",
            "starred",
            "Field Notes",
        ],
    );

    let text_a = stage(&handle, "text/plain", &[b'A'; 1_024]);
    let image = stage(&handle, "image/jpeg", &[0x43; 120_000]);
    let sheet = stage(
        &handle,
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        &[0x53; 2_048],
    );
    let song = stage(&handle, "audio/mpeg", &[0x41; 4_096]);
    cmd(
        &handle,
        "container.add",
        json!({ "id": id(2010), "kind": "folder", "title": "Tax 2026" }),
    );
    for (n, title, blob, media_type, folder) in [
        (2030, "Lease Summary", &text_a, "text/plain", None),
        (
            2040,
            "W-2 Form.pdf",
            &text_a,
            "application/pdf",
            Some(id(2010)),
        ),
        (2041, "Boundary photo", &image, "image/jpeg", None),
        (
            2042,
            "Budget.xlsx",
            &sheet,
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            None,
        ),
        (2043, "Voice memo", &song, "audio/mpeg", None),
    ] {
        cmd(
            &handle,
            "document.add",
            json!({
                "id": id(n), "title": title, "blob": blob.content_hash.as_str(),
                "size": blob.byte_size, "media_type": media_type, "folder_id": folder,
            }),
        );
    }
    drawn(
        &root(&handle, "docs", true),
        "docs_list",
        &[
            "badge=\"PDF\"",
            "badge=\"TXT\"",
            "badge=\"JPG\"",
            "badge=\"XLSX\"",
            "badge=\"MP3\"",
            "sym=\"Image\"",
            "sym=\"Table\"",
            "sym=\"Music\"",
        ],
    );

    let photo = stage(&handle, "image/jpeg", &[0x43; 120_000]);
    let video = stage(&handle, "video/mp4", &[0x44; 520_000]);
    cmd(
        &handle,
        "photo.add",
        json!({ "id": id(3010), "title": "Golden Gate Fog", "blob": photo.content_hash.as_str(), "size": photo.byte_size, "media_type": "image/jpeg", "form": "photo", "taken_at": "2026-11-26T10:15:00.000Z", "width": 4000, "height": 3000 }),
    );
    cmd(
        &handle,
        "flag.set",
        json!({ "flag": "starred", "ids": [id(3010)] }),
    );
    cmd(
        &handle,
        "photo.add",
        json!({ "id": id(3011), "title": "Harbour Steps", "blob": photo.content_hash.as_str(), "size": photo.byte_size, "media_type": "image/jpeg", "form": "photo", "taken_at": "2026-11-26T09:00:00.000Z", "width": 3000, "height": 4000 }),
    );
    cmd(
        &handle,
        "photo.add",
        json!({ "id": id(3020), "title": "Harbour Waves", "blob": video.content_hash.as_str(), "size": video.byte_size, "media_type": "video/mp4", "form": "video", "taken_at": "2026-10-12T16:00:00.000Z", "width": 1920, "height": 1080, "duration_s": 14.0 }),
    );
    drawn(
        &root(&handle, "photos", true),
        "photos_library",
        &["kind=photo", "kind=video", "duration=\"0:14\"", "starred"],
    );
}

#[test]
fn reminders_today_draws_every_variant() {
    let dir = tempfile::tempdir().expect("dir");
    let (handle, _) = phone(dir.path(), "lists-reminders", JUNE);
    cmd(
        &handle,
        "person.add",
        json!({ "id": id(301), "title": "Priya Nair" }),
    );
    cmd(
        &handle,
        "container.add",
        json!({ "id": id(201), "kind": "task_list", "title": "Work" }),
    );
    cmd(
        &handle,
        "task.add",
        json!({ "id": id(202), "title": "Send invoice", "due": "2026-06-15", "parent_id": id(201), "priority": 1 }),
    );
    cmd(
        &handle,
        "flag.set",
        json!({ "flag": "starred", "ids": [id(202)] }),
    );
    cmd(
        &handle,
        "task.add",
        json!({ "id": id(203), "title": "Renew passport", "due": "2026-06-10", "parent_id": id(201) }),
    );
    cmd(
        &handle,
        "task.add",
        json!({ "id": id(204), "title": "Water the ferns", "due": "2026-06-15", "rule": "FREQ=WEEKLY" }),
    );
    cmd(
        &handle,
        "task.add",
        json!({ "id": id(205), "title": "Call about the quote", "due": "2026-06-15" }),
    );
    cmd(
        &handle,
        "edge.add",
        json!({ "from": id(205), "rel": "about", "to": id(301) }),
    );
    cmd(
        &handle,
        "task.add",
        json!({ "id": id(206), "title": "Book flights", "due": "2026-06-15", "done_at": "2026-06-15T08:00:00.000Z" }),
    );
    drawn(
        &root(&handle, "reminders/smart/today", false),
        "reminders_today",
        &[
            "Overdue",
            "starred",
            "Weekly",
            "@ Priya Nair",
            "high priority",
            "dimmed",
        ],
    );
}

#[test]
fn first_use_menus_keep_list_controls_but_hide_select_until_there_are_items() {
    let dir = tempfile::tempdir().expect("dir");
    let (handle, _) = phone(dir.path(), "empty-menus", NOVEMBER);
    for app in ["people", "docs"] {
        let shown = root(&handle, app, true);
        let header = shown.room.expect("list").header.expect("header");
        let options = header.filter.expect("list controls");
        assert!(options.filters.is_some());
        assert!(!options.accessibility_label.contains("Select"));
        let menu = options.menu.expect("view and sort");
        let items: Vec<_> = menu.sections.iter().flat_map(|s| &s.items).collect();
        assert!(items.iter().any(|item| item.opens_filters));
        assert!(items.iter().all(|item| item.selector_id != "filter/select"));
    }
}

#[test]
fn people_draws_every_variant() {
    let dir = tempfile::tempdir().expect("dir");
    let (handle, clock) = phone(dir.path(), "lists-people", NOVEMBER - 40 * DAY_MS);
    cmd(
        &handle,
        "person.add",
        json!({ "id": id(10), "title": "Priya Nair", "role": "Architect", "cadence_days": 14 }),
    );
    cmd(
        &handle,
        "person.add_date",
        json!({ "id": id(10), "kind": "birthday", "date": "1990-12-01", "reminders": [0] }),
    );
    cmd(
        &handle,
        "flag.set",
        json!({ "flag": "starred", "ids": [id(10)] }),
    );
    cmd(
        &handle,
        "person.add",
        json!({ "id": id(20), "title": "Rohan Patel", "role": "Designer" }),
    );
    cmd(
        &handle,
        "person.add",
        json!({ "id": id(30), "title": "Sam Okafor" }),
    );
    clock.set_ms(NOVEMBER);
    cmd(
        &handle,
        "touch.add",
        json!({ "id": id(80), "kind": "Call", "people": [id(20)], "notes": "Caught up" }),
    );
    drawn(
        &root(&handle, "people", true),
        "people_list",
        &["starred", "Overdue", "Birthday", "My card", "Designer · "],
    );
}

#[test]
fn money_activity_draws_every_variant() {
    let dir = tempfile::tempdir().expect("dir");
    let (handle, _) = phone(dir.path(), "lists-money", NOVEMBER);
    cmd(
        &handle,
        "account.add",
        json!({ "id": id(101), "title": "Checking", "type": "checking", "currency": "USD", "opening": "2500.00", "opening_on": "2026-01-01" }),
    );
    cmd(
        &handle,
        "account.add",
        json!({ "id": id(102), "title": "Savings", "type": "savings", "currency": "USD", "opening": "5000.00", "opening_on": "2026-01-01" }),
    );
    cmd(
        &handle,
        "category.add",
        json!({ "id": id(201), "title": "Groceries" }),
    );
    cmd(
        &handle,
        "transaction.add",
        json!({ "id": id(301), "account_id": id(101), "posted_on": "2026-11-24", "amount": "84.50", "flow": "out", "title": "Market Fresh", "category_id": id(201) }),
    );
    cmd(
        &handle,
        "transaction.add",
        json!({ "id": id(302), "account_id": id(101), "posted_on": "2026-11-15", "amount": "4200.00", "flow": "in", "title": "Payroll" }),
    );
    cmd(
        &handle,
        "transaction.add",
        json!({ "id": id(303), "account_id": id(101), "posted_on": "2026-11-20", "amount": "24.00", "flow": "out", "title": "Corner Cafe", "status": "pending" }),
    );
    cmd(
        &handle,
        "transaction.add",
        json!({ "id": id(304), "account_id": id(101), "posted_on": "2026-11-10", "amount": "500.00", "flow": "out", "title": "Transfer to Savings" }),
    );
    cmd(
        &handle,
        "transaction.add",
        json!({ "id": id(305), "account_id": id(102), "posted_on": "2026-11-10", "amount": "500.00", "flow": "in", "title": "Transfer from Checking" }),
    );
    cmd(
        &handle,
        "transaction.link_transfer",
        json!({ "id": id(304), "other_id": id(305) }),
    );
    drawn(
        &root(&handle, "money", true),
        "money_activity",
        &[
            "No category",
            "Pending",
            "dimmed",
            "mark=initials",
            "mark=glyph:Transfer",
            "trailing=\"+$4,200.00\":net",
        ],
    );
}

fn ready(room: &wire::Room) -> &[wire::RoomBlock] {
    match room.state.as_ref() {
        Some(wire::room::State::Ready(ready)) => &ready.blocks,
        other => panic!("not ready: {other:?}"),
    }
}

fn rows(room: &wire::Room) -> Vec<wire::RoomRow> {
    fn walk(blocks: &[wire::RoomBlock], out: &mut Vec<wire::RoomRow>) {
        for block in blocks {
            match block.kind.as_ref() {
                Some(wire::room_block::Kind::Section(section)) => walk(&section.blocks, out),
                Some(wire::room_block::Kind::Row(row)) => out.push((**row).clone()),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(ready(room), &mut out);
    out
}

#[test]
fn a_list_of_the_members_items_has_square_marks_no_chevron_and_ink_day_headings() {
    let dir = tempfile::tempdir().expect("dir");
    let (handle, _) = phone(dir.path(), "lists-marks", NOVEMBER);
    cmd(
        &handle,
        "account.add",
        json!({ "id": id(101), "title": "Checking", "type": "checking", "currency": "USD", "opening": "2500.00", "opening_on": "2026-01-01" }),
    );
    cmd(
        &handle,
        "transaction.add",
        json!({ "id": id(301), "account_id": id(101), "posted_on": "2026-11-24", "amount": "84.50", "flow": "out", "title": "Market Fresh" }),
    );
    for (n, kind) in ["Running", "Lap swim", "Rowing"].into_iter().enumerate() {
        cmd(
            &handle,
            "workout.add",
            json!({ "type": kind, "starts": format!("2026-11-2{n}T07:00:00.000Z"), "ends": format!("2026-11-2{n}T07:30:00.000Z"), "title": format!("{kind} session") }),
        );
    }
    cmd(
        &handle,
        "container.add",
        json!({ "id": id(201), "kind": "task_list", "title": "Work" }),
    );

    let money = root(&handle, "money", true).room.expect("money");
    let merchant = rows(&money)
        .into_iter()
        .find(|row| row.title == "Market Fresh")
        .expect("the transaction");
    assert!(!merchant.chevron);
    let Some(wire::room_mark::Kind::Initials(initials)) = merchant.mark.and_then(|mark| mark.kind)
    else {
        panic!("a merchant has its initial");
    };
    assert!(!initials.round, "a circle is a person");
    assert!(
        ready(&money).iter().all(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Section(section)) =>
                section.tone != wire::RoomTone::Accent as i32,
            _ => true,
        }),
        "a day heading is ink"
    );

    let health = root(&handle, "health/workouts", false)
        .room
        .expect("health");
    let icons: Vec<String> = rows(&health)
        .into_iter()
        .filter(|row| row.title.ends_with("session"))
        .map(|row| {
            assert!(!row.chevron, "{}", row.title);
            match row.mark.and_then(|mark| mark.kind) {
                Some(wire::room_mark::Kind::Glyph(glyph)) => glyph.icon,
                other => panic!("a workout has its kind's icon: {other:?}"),
            }
        })
        .collect();
    assert_eq!(icons, ["Activity", "Water", "Run"]);

    let list = rows(&root(&handle, "reminders", true).room.expect("reminders"))
        .into_iter()
        .find(|row| row.title == "Work")
        .expect("the list");
    assert!(!list.chevron);
}
