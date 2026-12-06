#[path = "support/search.rs"]
mod search_support;
use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_domain::apps::{money as money_reads, notes as notes_reads};
use centraid_domain::read::{Args, Reader};
use centraid_screens::room::snapshot;
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::json;

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_795_687_200_000;

const CHECKING_ID: &str = "01900000-0000-7000-8000-000000000101";
const SAVINGS_ID: &str = "01900000-0000-7000-8000-000000000102";
const CAT_GROCERIES_ID: &str = "01900000-0000-7000-8000-000000000201";
const CAT_DINING_ID: &str = "01900000-0000-7000-8000-000000000202";
const CAT_DUP_ID: &str = "01900000-0000-7000-8000-000000000203";
const TXN_GROCERY_ID: &str = "01900000-0000-7000-8000-000000000301";
const TXN_SALARY_ID: &str = "01900000-0000-7000-8000-000000000302";
const TXN_SPLIT_ID: &str = "01900000-0000-7000-8000-000000000303";
const TXN_TR_OUT_ID: &str = "01900000-0000-7000-8000-000000000304";
const TXN_TR_IN_ID: &str = "01900000-0000-7000-8000-000000000305";
const TXN_COFFEE_ID: &str = "01900000-0000-7000-8000-000000000306";
const TXN_ONLY_OUT_ID: &str = "01900000-0000-7000-8000-000000000307";
const TXN_ONLY_IN_ID: &str = "01900000-0000-7000-8000-000000000308";
const RULE_ID: &str = "01900000-0000-7000-8000-000000000401";
const RULE_EDIT_ID: &str = "01900000-0000-7000-8000-000000000402";

fn phone(dir: &std::path::Path) -> Handle {
    phone_with_clock(dir).0
}

fn phone_with_clock(dir: &std::path::Path) -> (Handle, Arc<FixedClock>) {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("the vector parses")
        .seed();
    let clock = Arc::new(FixedClock::at(NOW));
    let handle = Core::open(
        CoreConfig::new(dir.join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(clock.clone(), Arc::new(SeededIds::new("money-rooms"))),
    )
    .expect("the core opens");
    handle
        .open_own_bytes(dir.join("bytes"))
        .expect("blob store opens");
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("it founds");
    centraid_screens::attach(&handle);
    (handle, clock)
}

fn room_call(handle: &Handle, kind: wire::room_request::Kind) -> Vec<wire::RoomShown> {
    room_response(handle, kind).shown
}

fn room_response(handle: &Handle, kind: wire::room_request::Kind) -> wire::RoomResponse {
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
        wire::response::Kind::Room(mut resp) => {
            resp.shown = resp
                .shown
                .into_iter()
                .map(|s| search_support::settle(handle, s))
                .collect();
            resp
        }
        other => panic!("not a room response: {other:?}"),
    }
}

fn stage_bytes(handle: &Handle, bytes: &[u8], media_type: &str) -> wire::StageHandle {
    let frame = |kind| {
        let answer = handle
            .call(&wire::Request {
                kind: Some(wire::request::Kind::Stage(wire::StageRequest {
                    kind: Some(kind),
                    owner_vault_id: String::new(),
                })),
            })
            .expect("staging call succeeds")
            .kind
            .expect("staging response has a kind");
        let wire::response::Kind::Stage(response) = answer else {
            panic!("expected Stage response")
        };
        response.kind.expect("staging result exists")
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
        panic!("staging did not begin")
    };
    let wire::stage_response::Kind::Chunked(_) =
        frame(wire::stage_request::Kind::Chunk(wire::StageChunk {
            staging_id: begun.staging_id.clone(),
            seq: 0,
            payload: bytes.to_vec(),
        }))
    else {
        panic!("staging did not accept CSV bytes")
    };
    let wire::stage_response::Kind::Handle(staged) =
        frame(wire::stage_request::Kind::End(wire::StageEnd {
            staging_id: begun.staging_id,
        }))
    else {
        panic!("staging did not return a handle")
    };
    staged
}

fn stage_csv(handle: &Handle, bytes: &[u8]) -> wire::StageHandle {
    stage_bytes(handle, bytes, "text/csv")
}

fn pick_staged_file(
    handle: &Handle,
    instance: u64,
    picker_selector: &str,
    name: &str,
    media_type: &str,
    staged: wire::StageHandle,
) -> wire::RoomShown {
    let requested = room_response(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent {
                kind: Some(tap(picker_selector)),
            }),
        }),
    );
    let picker = requested
        .effects
        .iter()
        .find(|effect| matches!(effect.kind, Some(wire::shell_effect::Kind::PickFile(_))))
        .expect("the import row opens the native picker");
    room_response(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::EffectResult(
                    wire::ShellEffectResult {
                        effect_id: picker.effect_id,
                        outcome: Some(wire::shell_effect_result::Outcome::Picked(
                            wire::ShellPicked {
                                items: vec![wire::ShellPickedItem {
                                    name: name.to_owned(),
                                    media_type: media_type.to_owned(),
                                    size: staged.byte_size,
                                    stage_handle: Some(staged),
                                    ..Default::default()
                                }],
                            },
                        )),
                    },
                )),
            }),
        }),
    )
    .shown
    .remove(0)
}

fn pick_staged_csv(handle: &Handle, instance: u64, name: &str, bytes: &[u8]) -> wire::RoomShown {
    let staged = stage_csv(handle, bytes);
    pick_staged_file(handle, instance, "csv/pick", name, "text/csv", staged)
}

fn open(handle: &Handle, key: &str, tab: &str, root: bool) -> wire::RoomShown {
    room_call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: tab.to_owned(),
            root,
            ..Default::default()
        }),
    )
    .remove(0)
}

fn send(handle: &Handle, instance: u64, kind: wire::room_event::Kind) -> Vec<wire::RoomShown> {
    room_call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent { kind: Some(kind) }),
        }),
    )
}

fn tap(id: &str) -> wire::room_event::Kind {
    wire::room_event::Kind::Tap(wire::RoomTap {
        selector_id: id.to_owned(),
    })
}

fn text_change(id: &str, seq: u64, value: &str) -> wire::room_event::Kind {
    wire::room_event::Kind::Change(wire::RoomChange {
        selector_id: id.to_owned(),
        seq,
        value: Some(wire::room_change::Value::Text(value.to_owned())),
    })
}

fn int_change(id: &str, seq: u64, value: i64) -> wire::room_event::Kind {
    wire::room_event::Kind::Change(wire::RoomChange {
        selector_id: id.to_owned(),
        seq,
        value: Some(wire::room_change::Value::Integer(value)),
    })
}

fn option_change(id: &str, seq: u64, value: &str) -> wire::room_event::Kind {
    wire::room_event::Kind::Change(wire::RoomChange {
        selector_id: id.to_owned(),
        seq,
        value: Some(wire::room_change::Value::Option(value.to_owned())),
    })
}

fn chart_scrub(id: &str, point_id: &str) -> wire::room_event::Kind {
    wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
        selector_id: id.to_owned(),
        kind: Some(wire::room_canvas_event::Kind::ChartScrub(
            wire::RoomChartScrubbed {
                point_id: point_id.to_owned(),
            },
        )),
    })
}

fn cmd(handle: &Handle, name: &str, input: serde_json::Value, key: &str) {
    let outcome = handle.command(name, &input, key).expect("command runs");
    assert_eq!(
        outcome.status,
        centraid_vault::CommandStatus::Executed,
        "{name}: {:?}",
        outcome.reason
    );
}

fn txn_row(handle: &Handle, id: &str) -> money_reads::TxnDetail {
    let path = handle
        .with_vault(|vault| Ok(vault.path().to_owned()))
        .expect("vault path");
    Reader::open(path)
        .expect("reader")
        .run(&money_reads::TXN_BY_ID, &Args::new().text("id", id))
        .expect("transaction read")
        .rows
        .into_iter()
        .next()
        .expect("transaction exists")
}

fn transaction_has_tag(handle: &Handle, id: &str, tag_id: &str) -> bool {
    let path = handle
        .with_vault(|vault| Ok(vault.path().to_owned()))
        .expect("vault path");
    Reader::open(path)
        .expect("reader")
        .run(&notes_reads::NOTE_TAGS, &Args::new().text("id", id))
        .expect("tag memberships read")
        .rows
        .iter()
        .any(|tag| tag.id == tag_id)
}

fn category_rows(handle: &Handle) -> Vec<money_reads::CategoryRow> {
    Reader::open(handle.path())
        .expect("reader")
        .run(&money_reads::CATEGORIES, &Args::new())
        .expect("categories read")
        .rows
}

fn rule_row(handle: &Handle, id: &str) -> money_reads::RuleRow {
    let reader = Reader::open(handle.path()).expect("reader");
    let categories = reader
        .run(&money_reads::CATEGORIES, &Args::new())
        .expect("categories read")
        .rows;
    categories
        .into_iter()
        .flat_map(|category| {
            reader
                .run(
                    &money_reads::RULES_BY_CATEGORY,
                    &Args::new().text("category", &category.id),
                )
                .expect("rules read")
                .rows
        })
        .find(|rule| rule.id == id)
        .expect("rule exists")
}

fn budget_rows(handle: &Handle) -> Vec<money_reads::BudgetRow> {
    let path = handle
        .with_vault(|vault| Ok(vault.path().to_owned()))
        .expect("vault path");
    Reader::open(path)
        .expect("reader")
        .run(
            &money_reads::BUDGETS_FOR_MONTH,
            &Args::new().text("month", "2026-11"),
        )
        .expect("budget read")
        .rows
}

fn seed_money(handle: &Handle) {
    cmd(
        handle,
        "account.add",
        json!({
            "id": CHECKING_ID,
            "title": "Checking",
            "type": "checking",
            "currency": "USD",
            "opening_minor": 250_000,
            "opening_on": "2026-01-01"
        }),
        "seed-checking",
    );
    cmd(
        handle,
        "account.add",
        json!({
            "id": SAVINGS_ID,
            "title": "Savings",
            "type": "savings",
            "currency": "USD",
            "opening_minor": 500_000,
            "opening_on": "2026-01-01"
        }),
        "seed-savings",
    );
    cmd(
        handle,
        "category.add",
        json!({ "id": CAT_GROCERIES_ID, "title": "Groceries" }),
        "seed-cat-groc",
    );
    cmd(
        handle,
        "category.add",
        json!({ "id": CAT_DINING_ID, "title": "Dining" }),
        "seed-cat-dine",
    );
    cmd(
        handle,
        "category.add",
        json!({ "id": CAT_DUP_ID, "title": "Food & Drink" }),
        "seed-cat-dup",
    );
    cmd(
        handle,
        "txn.add",
        json!({
            "id": TXN_GROCERY_ID,
            "account_id": CHECKING_ID,
            "posted_on": "2026-11-24",
            "amount_minor": -8450,
            "title": "Market Fresh",
            "category_id": CAT_GROCERIES_ID,
            "memo": "Weekly produce"
        }),
        "seed-txn-groc",
    );
    cmd(
        handle,
        "txn.add",
        json!({
            "id": TXN_SALARY_ID,
            "account_id": CHECKING_ID,
            "posted_on": "2026-11-15",
            "amount_minor": 420_000,
            "title": "Payroll"
        }),
        "seed-txn-sal",
    );
    cmd(
        handle,
        "txn.add",
        json!({
            "id": TXN_SPLIT_ID,
            "account_id": CHECKING_ID,
            "posted_on": "2026-11-20",
            "amount_minor": -6000,
            "title": "Corner Co-op",
            "splits": [
                { "category_id": CAT_GROCERIES_ID, "amount_minor": -4000 },
                { "category_id": CAT_DINING_ID, "amount_minor": -2000 }
            ]
        }),
        "seed-txn-split",
    );
    cmd(
        handle,
        "budget.set",
        json!({
            "category_id": CAT_GROCERIES_ID,
            "month": "2026-11",
            "amount_minor": 40_000,
            "carry": true
        }),
        "seed-budget-groc",
    );
    cmd(
        handle,
        "rule.add",
        json!({
            "id": RULE_ID,
            "match": "contains",
            "text": "MKT FRESH",
            "display_name": "Market Fresh",
            "category_id": CAT_GROCERIES_ID
        }),
        "seed-rule",
    );
}

#[test]
fn home_tile_opens_money_activity_and_list_flows_work() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);

    let home = open(&handle, "home", "home", true);
    let activity = send(&handle, home.instance, tap("tile/money")).remove(0);
    let room = activity.room.as_ref().unwrap();
    assert_eq!(room.key, "money");
    snapshot::assert_room("money_activity", room);

    // Search filters in place; Back from detail keeps search term.
    let searching = send(&handle, activity.instance, tap("band/search"))
        .pop()
        .expect("opening search rebuilds the activity");
    let search = searching.room.as_ref().unwrap().search.as_ref().unwrap();
    let search_selector = search.selector_id.clone();
    let search_seq = search.accepted_seq + 1;
    let searched = send(
        &handle,
        activity.instance,
        text_change(&search_selector, search_seq, "Market"),
    )
    .remove(0);
    let text = snapshot::render(searched.room.as_ref().unwrap());
    assert!(
        text.contains("Market Fresh"),
        "search must retain the seeded matching transaction: {text}"
    );
    assert!(!text.contains("Payroll"));

    let detail = send(
        &handle,
        activity.instance,
        tap(&format!("search/hit/{TXN_GROCERY_ID}")),
    )
    .remove(0);
    assert_eq!(
        detail.room.as_ref().unwrap().key,
        format!("money/txn/{TXN_GROCERY_ID}")
    );
    let back = send(&handle, detail.instance, tap("back")).remove(0);
    assert_eq!(
        back.room.as_ref().unwrap().search.as_ref().unwrap().term,
        "Market"
    );
    let close_selector = back
        .room
        .as_ref()
        .unwrap()
        .search
        .as_ref()
        .unwrap()
        .close_selector_id
        .clone();
    send(&handle, back.instance, tap(&close_selector));

    // Swipe to trash + Undo restores.
    let trashed = send(
        &handle,
        activity.instance,
        tap(&format!("row/{TXN_SALARY_ID}/trash")),
    )
    .remove(0);
    assert_eq!(
        trashed
            .room
            .as_ref()
            .unwrap()
            .status_line
            .as_ref()
            .unwrap()
            .action_label,
        "Undo"
    );
    assert!(
        !snapshot::render(&{
            let mut room = trashed.room.clone().unwrap();
            room.status_line = None;
            room
        })
        .contains("Payroll")
    );
    let undone = send(&handle, activity.instance, tap("status/undo")).remove(0);
    assert!(snapshot::render(undone.room.as_ref().unwrap()).contains("Payroll"));

    // Select two rows: one category action receives both ids and exposes one Undo.
    let selecting = send(
        &handle,
        activity.instance,
        tap(&format!("row/{TXN_SALARY_ID}/menu/select")),
    )
    .remove(0);
    assert!(selecting.room.as_ref().unwrap().band.is_none());
    send(
        &handle,
        activity.instance,
        tap(&format!("row/{TXN_SALARY_ID}")),
    );
    let selecting = send(
        &handle,
        activity.instance,
        tap(&format!("row/{TXN_GROCERY_ID}")),
    )
    .remove(0);
    assert!(snapshot::render(selecting.room.as_ref().unwrap()).contains("2 selected"));
    let bulk = send(&handle, activity.instance, tap("selection/categorize")).remove(0);
    let bulk_room = bulk.room.as_ref().unwrap();
    assert_eq!(
        bulk_room
            .status_line
            .as_ref()
            .map(|status| status.action_label.as_str()),
        Some("Undo"),
        "one batch category action has one Undo"
    );
    assert!(!bulk_room.selection.as_ref().is_some_and(|s| s.on));

    let salary = open(
        &handle,
        &format!("money/txn/{TXN_SALARY_ID}"),
        "home",
        false,
    );
    let salary_category = snapshot::render(salary.room.as_ref().unwrap());
    send(&handle, salary.instance, tap("back"));
    let grocery = open(
        &handle,
        &format!("money/txn/{TXN_GROCERY_ID}"),
        "home",
        false,
    );
    let grocery_category = snapshot::render(grocery.room.as_ref().unwrap());
    send(&handle, grocery.instance, tap("back"));
    let category = |rendered: &str| {
        rendered
            .lines()
            .find(|line| line.trim_start().starts_with("fact \"Category\""))
            .and_then(|line| line.split("\"Category\" \"").nth(1))
            .and_then(|rest| rest.split('"').next())
            .expect("transaction detail shows a category")
            .to_owned()
    };
    assert_eq!(category(&salary_category), category(&grocery_category));
    assert_ne!(category(&salary_category), "Uncategorized");

    let undone = send(&handle, activity.instance, tap("status/undo")).remove(0);
    assert!(
        !undone
            .room
            .as_ref()
            .unwrap()
            .status_line
            .as_ref()
            .unwrap()
            .refused
    );
    let salary = open(
        &handle,
        &format!("money/txn/{TXN_SALARY_ID}"),
        "home",
        false,
    );
    let salary_after_undo = snapshot::render(salary.room.as_ref().unwrap());
    assert!(
        salary_after_undo.contains("No category")
            && !salary_after_undo.contains("fact \"Category\""),
        "{salary_after_undo}"
    );
    let grocery = open(
        &handle,
        &format!("money/txn/{TXN_GROCERY_ID}"),
        "home",
        false,
    );
    let grocery_after_undo = snapshot::render(grocery.room.as_ref().unwrap());
    assert!(
        grocery_after_undo.contains("Groceries"),
        "{grocery_after_undo}"
    );
}

#[test]
fn selecting_transactions_organizes_tags_and_undo_preserves_existing_membership() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);
    cmd(
        &handle,
        "tag.add",
        json!({ "id": TXN_SALARY_ID, "label": "Reviewed" }),
        "seed-reviewed-tag",
    );
    let path = handle
        .with_vault(|vault| Ok(vault.path().to_owned()))
        .expect("vault path");
    let tag_id = Reader::open(path)
        .expect("reader")
        .run(&notes_reads::TAGS_PAGE, &Args::new())
        .expect("tag read")
        .rows
        .into_iter()
        .find(|tag| tag.title == "Reviewed")
        .expect("Reviewed tag exists")
        .id;
    assert!(transaction_has_tag(&handle, TXN_SALARY_ID, &tag_id));
    assert!(!transaction_has_tag(&handle, TXN_GROCERY_ID, &tag_id));

    let activity = open(&handle, "money", "home", true);
    send(
        &handle,
        activity.instance,
        tap(&format!("row/{TXN_SALARY_ID}/menu/select")),
    );
    send(
        &handle,
        activity.instance,
        tap(&format!("row/{TXN_SALARY_ID}")),
    );
    let selected = send(
        &handle,
        activity.instance,
        tap(&format!("row/{TXN_GROCERY_ID}")),
    )
    .remove(0);
    assert!(snapshot::render(selected.room.as_ref().unwrap()).contains("2 selected"));

    let organizer = send(&handle, activity.instance, tap("selection/organize"))
        .into_iter()
        .find(|shown| {
            shown
                .room
                .as_ref()
                .is_some_and(|room| room.key.starts_with("organize/"))
        })
        .expect("Money opens the shared Organize page");
    let organizer_room = organizer.room.as_ref().expect("organize room");
    let rendered = snapshot::render(organizer_room);
    assert!(rendered.contains("Reviewed"), "{rendered}");

    let added = send(
        &handle,
        organizer.instance,
        tap(&format!("organize/tag/{tag_id}")),
    )
    .into_iter()
    .find(|shown| {
        shown
            .room
            .as_ref()
            .is_some_and(|room| room.status_line.is_some())
    })
    .expect("tag action returns its real status");
    let status = added
        .room
        .as_ref()
        .unwrap()
        .status_line
        .as_ref()
        .expect("one batch status");
    assert_eq!(status.action_label, "Undo");
    assert!(transaction_has_tag(&handle, TXN_SALARY_ID, &tag_id));
    assert!(transaction_has_tag(&handle, TXN_GROCERY_ID, &tag_id));

    let undone = send(&handle, added.instance, tap(&status.action_selector_id));
    assert_eq!(undone.len(), 1);
    assert!(
        transaction_has_tag(&handle, TXN_SALARY_ID, &tag_id),
        "one Undo preserves the selected transaction's preexisting tag"
    );
    assert!(
        !transaction_has_tag(&handle, TXN_GROCERY_ID, &tag_id),
        "one Undo removes the newly added tag membership"
    );
}

#[test]
fn home_notes_tile_counts_past_one_recent_page() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    for index in 0..55 {
        cmd(
            &handle,
            "note.create",
            json!({
                "title": format!("Home count note {index:02}"),
                "body": "member note"
            }),
            &format!("seed-home-note-{index}"),
        );
    }

    let home = open(&handle, "home", "home", true);
    let rendered = snapshot::render(home.room.as_ref().unwrap());
    assert!(
        rendered.contains("widget notes \"Notes\"") && rendered.contains("count=\"55\""),
        "Home count comes from the live aggregate, not its 50-row recent page:\n{rendered}"
    );
    assert!(
        rendered.contains("say=\"Open Notes, 55 notes\""),
        "the spoken label names the same count:\n{rendered}"
    );
}

#[test]
fn home_notes_widget_shows_the_newest_title_and_when_it_was_edited() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    for (title, key) in [("First note", "seed-first"), ("Second note", "seed-second")] {
        cmd(
            &handle,
            "note.create",
            json!({ "title": title, "body": "member note" }),
            key,
        );
    }
    let home = open(&handle, "home", "home", true);
    let rendered = snapshot::render(home.room.as_ref().unwrap());
    assert!(
        rendered.contains("line \"Second note\" meta=\"Edited"),
        "the line face names the newest note and the edit day:\n{rendered}"
    );
    assert!(
        rendered.contains("widget notes \"Notes\" size=small state=content holds"),
        "{rendered}"
    );
}

#[test]
fn spending_refuses_a_currency_total_that_overflows_across_categories() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);
    for (category_id, title, key) in [
        (CAT_GROCERIES_ID, "Large grocery expense", "large-groceries"),
        (CAT_DINING_ID, "Large dining expense", "large-dining"),
    ] {
        cmd(
            &handle,
            "txn.add",
            json!({
                "account_id": CHECKING_ID,
                "posted_on": "2026-11-20",
                "amount_minor": -6_000_000_000_000_000_000_i64,
                "title": title,
                "category_id": category_id
            }),
            key,
        );
    }

    let spending = open(&handle, "money/spending", "home", true);
    let room = spending.room.as_ref().unwrap();
    assert!(
        matches!(room.state, Some(wire::room::State::Failed(_))),
        "overflow produces a failed/retry state instead of a saturated total: {}",
        snapshot::render(room)
    );
}

#[test]
fn exhausted_activity_filters_show_a_filtered_empty_state() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);
    let activity = open(&handle, "money", "home", true);

    send(&handle, activity.instance, tap("filter/pending"));
    let empty = send(&handle, activity.instance, tap("filter/uncategorized")).remove(0);
    let rendered = snapshot::render(empty.room.as_ref().unwrap());
    assert!(
        rendered.contains("No transactions match these filters."),
        "{rendered}"
    );
    assert!(
        !rendered.contains("Your money activity will appear here"),
        "{rendered}"
    );
}

#[test]
fn activity_day_totals_leave_both_halves_of_a_transfer_out() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);
    for (id, account, day, amount, title, key) in [
        (
            TXN_TR_OUT_ID,
            CHECKING_ID,
            "2026-11-10",
            -50_000,
            "Transfer to Savings",
            "tr-out",
        ),
        (
            TXN_TR_IN_ID,
            SAVINGS_ID,
            "2026-11-10",
            50_000,
            "Transfer from Checking",
            "tr-in",
        ),
        (
            TXN_COFFEE_ID,
            CHECKING_ID,
            "2026-11-10",
            -300,
            "Coffee",
            "coffee",
        ),
        (
            TXN_ONLY_OUT_ID,
            CHECKING_ID,
            "2026-11-09",
            -7_000,
            "Move to Savings",
            "only-out",
        ),
        (
            TXN_ONLY_IN_ID,
            SAVINGS_ID,
            "2026-11-09",
            7_000,
            "Move from Checking",
            "only-in",
        ),
    ] {
        cmd(
            &handle,
            "txn.add",
            json!({
                "id": id,
                "account_id": account,
                "posted_on": day,
                "amount_minor": amount,
                "title": title
            }),
            key,
        );
    }
    for (out, inn, key) in [
        (TXN_TR_OUT_ID, TXN_TR_IN_ID, "link-a"),
        (TXN_ONLY_OUT_ID, TXN_ONLY_IN_ID, "link-b"),
    ] {
        cmd(
            &handle,
            "txn.link_transfer",
            json!({ "id": out, "other_id": inn }),
            key,
        );
    }

    let activity = open(&handle, "money", "home", true);
    let rendered = snapshot::render(activity.room.as_ref().unwrap());
    let section = |day: &str| {
        rendered
            .lines()
            .find(|line| line.contains(&format!("section #section/activity/{day} ")))
            .unwrap_or_else(|| panic!("no section for {day}: {rendered}"))
            .to_owned()
    };
    let mixed = section("2026-11-10");
    assert!(mixed.contains("count=\"-$3.00\""), "{mixed}");
    let only = section("2026-11-09");
    assert!(!only.contains("count="), "{only}");
    assert!(rendered.contains("Transfer to Savings"), "{rendered}");
}

#[test]
fn activity_account_and_category_filters_compose() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);
    let activity = open(&handle, "money", "home", true);

    send(
        &handle,
        activity.instance,
        tap(&format!("filter/account/{CHECKING_ID}")),
    );
    let filtered = send(
        &handle,
        activity.instance,
        tap(&format!("filter/category/{CAT_GROCERIES_ID}")),
    )
    .remove(0);
    let rendered = snapshot::render(filtered.room.as_ref().unwrap());
    assert!(rendered.contains("Checking within Groceries"), "{rendered}");
    assert!(rendered.contains("Market Fresh"), "{rendered}");
    assert!(!rendered.contains("Payroll"), "{rendered}");
}

#[test]
fn activity_filters_are_applied_before_paging() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);
    for index in 0..51 {
        cmd(
            &handle,
            "txn.add",
            json!({
                "id": format!("01900000-0000-7000-8000-{:012x}", 0x1000 + index),
                "account_id": CHECKING_ID,
                "posted_on": "2026-11-28",
                "amount_minor": -100,
                "title": format!("Pending {index:02}"),
                "status": "pending"
            }),
            &format!("seed-pending-{index}"),
        );
    }

    let activity = open(&handle, "money", "home", true);
    send(&handle, activity.instance, tap("filter/pending"));
    let first_page = send(&handle, activity.instance, tap("filter/uncategorized")).remove(0);
    let first_text = snapshot::render(first_page.room.as_ref().unwrap());
    assert!(first_text.contains("Pending 50"), "{first_text}");
    assert!(!first_text.contains("Pending 00"), "{first_text}");
    assert!(first_text.contains("section/activity/next"), "{first_text}");

    let second_page = send(&handle, activity.instance, tap("section/activity/next")).remove(0);
    let second_text = snapshot::render(second_page.room.as_ref().unwrap());
    assert!(second_text.contains("Pending 00"), "{second_text}");
}

#[test]
fn spending_is_a_currency_card_with_spent_of_budget_and_a_flat_list() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);

    let spending = open(&handle, "money/spending", "home", true);
    let room = spending.room.as_ref().unwrap();
    let text = snapshot::render(room);
    assert!(
        !text.contains("chart "),
        "Spending is a list, not a chart: {text}"
    );
    assert!(
        !text.contains("key/prev") && !text.contains("key/next"),
        "{text}"
    );
    assert!(
        text.contains("choice link \"Month\" #month"),
        "the month is chosen inline: {text}"
    );
    assert!(
        text.contains("section #section/currency/USD \"USD\" count=\"Spent · budget\" style=card"),
        "{text}"
    );
    assert!(
        text.contains("figure \"$144.50 of $400.00\""),
        "spent of the month's budget, the budget a unit part: {text}"
    );
    let groceries = text
        .find("\"Groceries\" trailing=\"$124.50\"")
        .expect(&text);
    let dining = text.find("\"Dining\" trailing=\"$20.00\"").expect(&text);
    assert!(groceries < dining, "largest first: {text}");
    assert!(!text.contains("meta=\"Budget"), "{text}");
    snapshot::assert_room("money_spending", room);

    let earlier = send(
        &handle,
        spending.instance,
        option_change("month", 1, "2026-10"),
    )
    .remove(0);
    let earlier_text = snapshot::render(earlier.room.as_ref().unwrap());
    assert!(
        earlier_text.contains("option \"October 2026\" id=\"2026-10\" selected"),
        "{earlier_text}"
    );
    assert!(!earlier_text.contains("$124.50"), "{earlier_text}");
}

#[test]
fn a_spending_category_opens_its_target_with_average_spent_and_carry() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);
    cmd(
        &handle,
        "budget.set",
        json!({
            "category_id": CAT_GROCERIES_ID,
            "month": "2026-10",
            "amount_minor": 10_000,
            "carry": true
        }),
        "seed-budget-oct",
    );
    cmd(
        &handle,
        "txn.add",
        json!({
            "id": "01900000-0000-7000-8000-000000000951",
            "account_id": CHECKING_ID,
            "posted_on": "2026-10-12",
            "amount_minor": -7000,
            "title": "October shop",
            "category_id": CAT_GROCERIES_ID
        }),
        "seed-oct-groceries",
    );

    let spending = open(&handle, "money/spending", "home", true);
    let target = send(
        &handle,
        spending.instance,
        tap(&format!("spending/USD/{CAT_GROCERIES_ID}")),
    )
    .remove(0);
    let room = target.room.as_ref().unwrap();
    assert_eq!(room.key, format!("money/target/{CAT_GROCERIES_ID}/2026-11"));
    let text = snapshot::render(room);
    assert!(
        text.contains("title=\"Groceries target\" subtitle=\"November 2026\""),
        "{text}"
    );
    assert!(
        text.contains("column \"Six months averaged\" \"$12.00\""),
        "{text}"
    );
    assert!(
        text.contains("column \"Spent so far\" \"$124.50\""),
        "{text}"
    );
    assert!(text.contains("column \"Carried in\" \"$30.00\""), "{text}");
    assert!(
        text.contains("money #field/amount \"Each month\" \"$400.00\""),
        "{text}"
    );
    assert!(
        text.contains("toggle #field/carry \"Carry unused money\" on"),
        "{text}"
    );
    assert!(
        text.contains(
            "figure \"December 2026 target\" \"$705.50\" caption=\"Unused money carries over.\""
        ),
        "this month's target plus what is left of it: {text}"
    );
    snapshot::assert_room("money_target", room);

    let averaged = send(&handle, target.instance, tap("target/average")).remove(0);
    let averaged_text = snapshot::render(averaged.room.as_ref().unwrap());
    assert!(
        averaged_text.contains("money #field/amount \"Each month\" \"$12.00\""),
        "{averaged_text}"
    );
    let saved = send(&handle, target.instance, tap("form/save")).remove(0);
    let saved_line = saved.room.as_ref().unwrap().status_line.as_ref().unwrap();
    assert_eq!(saved_line.sentence, "Target saved");
    let november = budget_rows(&handle);
    assert_eq!(november.len(), 1);
    assert_eq!(november[0].amount_minor, 1200);
    assert!(november[0].carry);

    let again = open(
        &handle,
        &format!("money/target/{CAT_GROCERIES_ID}/2026-11"),
        "home",
        true,
    );
    send(&handle, again.instance, tap("target/remove"));
    assert!(budget_rows(&handle).is_empty(), "the target is removed");
}

#[test]
fn spending_folds_the_smaller_categories_into_other_categories() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);
    for (n, title, minor) in [
        (1, "Taxis", -3000),
        (2, "Stamps", -1000),
        (3, "Arcade", -500),
    ] {
        let category = format!("01900000-0000-7000-8000-00000000093{n}");
        cmd(
            &handle,
            "category.add",
            json!({ "id": category, "title": title }),
            &format!("seed-cat-{n}"),
        );
        cmd(
            &handle,
            "txn.add",
            json!({
                "id": format!("01900000-0000-7000-8000-00000000094{n}"),
                "account_id": CHECKING_ID,
                "posted_on": "2026-11-21",
                "amount_minor": minor,
                "title": title,
                "category_id": category
            }),
            &format!("seed-spend-{n}"),
        );
    }

    let spending = open(&handle, "money/spending", "home", true);
    let text = snapshot::render(spending.room.as_ref().unwrap());
    assert!(
        text.contains("\"Groceries\" trailing=\"$124.50\""),
        "{text}"
    );
    assert!(text.contains("\"Taxis\" trailing=\"$30.00\""), "{text}");
    assert!(text.contains("\"Dining\" trailing=\"$20.00\""), "{text}");
    assert!(
        text.contains("\"Other categories\" trailing=\"$15.00\""),
        "Stamps and Arcade fold together: {text}"
    );
    assert!(!text.contains("\"Stamps\""), "{text}");
}

fn chart_series(room: &wire::Room) -> Vec<wire::RoomChartSeries> {
    fn walk(blocks: &[wire::RoomBlock], out: &mut Vec<wire::RoomChartSeries>) {
        for block in blocks {
            match block.kind.as_ref() {
                Some(wire::room_block::Kind::Chart(chart)) => out.extend(chart.series.clone()),
                Some(wire::room_block::Kind::Section(section)) => walk(&section.blocks, out),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    if let Some(wire::room::State::Ready(ready)) = room.state.as_ref() {
        walk(&ready.blocks, &mut out);
    }
    out
}

#[test]
fn cashflow_draws_paired_in_and_out_bars_with_the_month_in_columns() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);

    let cashflow = open(&handle, "money/cashflow", "home", true);
    let room = cashflow.room.as_ref().unwrap();
    let text = snapshot::render(room);
    assert!(text.contains("chart #chart/cashflow/USD"), "{text}");
    assert!(
        text.contains("section #section/currency/USD \"USD\" count=\"Net · $4,055.50\""),
        "the currency card says the month's net at its trailing edge: {text}"
    );
    assert!(
        !text.contains("series line"),
        "no Net line on the board: {text}"
    );
    assert!(
        !text.contains("rule "),
        "no zero rule, so no stray $0.00: {text}"
    );
    assert!(!text.contains("y_tick"), "no y labels to truncate: {text}");
    assert!(
        text.contains("x_tick at=5 \"Nov\""),
        "short month ticks: {text}"
    );
    assert!(!text.contains("x_tick at=5 \"Nov 2026\""), "{text}");
    assert!(
        !text.contains("key/prev") && !text.contains("key/next"),
        "no stepper: {text}"
    );
    assert!(!text.contains("By month"), "{text}");
    assert!(text.contains("figure \"Nov\""), "{text}");
    assert!(text.contains("column \"In\" \"$4,200.00\""), "{text}");
    assert!(text.contains("column \"Out\" \"$144.50\""), "{text}");
    assert!(text.contains("column \"Net\" \"$4,055.50\""), "{text}");
    let hues: Vec<_> = chart_series(room)
        .iter()
        .map(|series| (series.hue_key.clone(), series.mark))
        .collect();
    assert_eq!(
        hues,
        vec![
            ("petrol".to_owned(), wire::RoomChartMark::Bar as i32),
            ("red".to_owned(), wire::RoomChartMark::Bar as i32),
        ],
        "In and Out as paired bars in the board's colours"
    );
    snapshot::assert_room("money_cashflow", room);

    let scrubbed = send(
        &handle,
        cashflow.instance,
        chart_scrub("chart/cashflow/USD", "out:2026-11"),
    )
    .remove(0);
    let scrubbed_text = snapshot::render(scrubbed.room.as_ref().unwrap());
    assert!(
        scrubbed_text.contains("readout=\"out:2026-11\""),
        "the USD chart keeps a currency-local point id: {scrubbed_text}"
    );
}

#[test]
fn spending_and_cashflow_keep_foreign_currencies_and_uncategorized_rows_separate() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);
    cmd(
        &handle,
        "account.add",
        json!({
            "id": "01900000-0000-7000-8000-000000000901",
            "title": "Euro account",
            "type": "checking",
            "currency": "EUR",
            "opening_minor": 0,
            "opening_on": "2026-01-01"
        }),
        "seed-euro-account",
    );
    cmd(
        &handle,
        "txn.add",
        json!({
            "id": "01900000-0000-7000-8000-000000000902",
            "account_id": "01900000-0000-7000-8000-000000000901",
            "posted_on": "2026-11-18",
            "amount_minor": -1500,
            "title": "Museum ticket"
        }),
        "seed-euro-spend",
    );
    cmd(
        &handle,
        "txn.add",
        json!({
            "id": "01900000-0000-7000-8000-000000000903",
            "account_id": CHECKING_ID,
            "posted_on": "2026-11-19",
            "amount_minor": -2300,
            "title": "Cash purchase"
        }),
        "seed-usd-uncategorized",
    );

    let spending = open(&handle, "money/spending", "home", true);
    let spending_text = snapshot::render(spending.room.as_ref().unwrap());
    assert!(
        spending_text.contains("section #section/currency/EUR \"EUR\""),
        "{spending_text}"
    );
    assert!(
        spending_text.contains("section #section/currency/USD \"USD\""),
        "{spending_text}"
    );
    assert!(spending_text.contains("€15.00"), "{spending_text}");
    assert!(spending_text.contains("$167.50"), "{spending_text}");
    assert!(
        spending_text.contains("\"No category\" trailing=\"$23.00\""),
        "{spending_text}"
    );
    assert!(
        !spending_text.contains("$182.50"),
        "currencies were combined: {spending_text}"
    );

    let cashflow = open(&handle, "money/cashflow", "home", true);
    let cashflow_text = snapshot::render(cashflow.room.as_ref().unwrap());
    assert!(
        cashflow_text.contains("section #section/currency/EUR \"EUR\""),
        "{cashflow_text}"
    );
    assert!(
        cashflow_text.contains("section #section/currency/USD \"USD\""),
        "{cashflow_text}"
    );
    assert!(cashflow_text.contains("€15.00"), "{cashflow_text}");

    let home = open(&handle, "home", "home", true);
    let home_text = snapshot::render(home.room.as_ref().unwrap());
    assert!(!home_text.contains("USD $"), "{home_text}");
    assert!(!home_text.contains("EUR €"), "{home_text}");
}

#[test]
fn txn_detail_shows_splits_statement_says_and_footers() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);

    // Import a statement line through follow.statement, then edit it and split it so "Statement says" appears.
    cmd(
        &handle,
        "follow.statement",
        json!({
            "origin": { "ref": CHECKING_ID, "label": "Checking CSV", "fills": CHECKING_ID },
            "records": [{
                "external_id": "csv:stmt-1",
                "fields": {
                    "title": "CORNER COOP #44",
                    "posted_on": "2026-11-19",
                    "amount_minor": -6200,
                    "line": { "memo": "bank memo", "imported_from": "csv" }
                }
            }]
        }),
        "seed-stmt",
    );
    let activity = open(&handle, "money", "home", true);
    let stmt_id = snapshot::render(activity.room.as_ref().unwrap())
        .lines()
        .find(|l| l.contains("CORNER COOP #44"))
        .and_then(|l| l.split("#row/").nth(1))
        .and_then(|s| s.split_whitespace().next())
        .expect("statement row id")
        .to_owned();
    cmd(
        &handle,
        "entity.retitle",
        json!({ "id": stmt_id, "title": "Corner Co-op" }),
        "edit-stmt-title",
    );
    cmd(
        &handle,
        "txn.edit",
        json!({ "id": stmt_id, "amount_minor": -6000, "posted_on": "2026-11-20" }),
        "edit-stmt-amt",
    );
    cmd(
        &handle,
        "txn.split",
        json!({
            "id": stmt_id,
            "parts": [
                { "category_id": CAT_GROCERIES_ID, "amount_minor": -4000 },
                { "category_id": CAT_DINING_ID, "amount_minor": -2000 }
            ]
        }),
        "split-stmt",
    );

    let detail = open(&handle, &format!("money/txn/{stmt_id}"), "home", true);
    let text = snapshot::render(detail.room.as_ref().unwrap());
    assert!(text.contains("Corner Co-op"));
    assert!(text.contains("Statement says"));
    assert!(text.contains("CORNER COOP #44"));
    assert!(text.contains("Groceries"));
    assert!(text.contains("Dining"));
    snapshot::assert_room("money_txn_detail", detail.room.as_ref().unwrap());

    let versions = open(
        &handle,
        &format!("money/txn/{stmt_id}/versions"),
        "home",
        false,
    );
    assert!(snapshot::render(versions.room.as_ref().unwrap()).contains("Restore"));
    let preview = send(&handle, versions.instance, tap("version/1")).remove(0);
    let restored = send(&handle, preview.instance, tap("version/restore")).remove(0);
    let status = restored
        .room
        .as_ref()
        .unwrap()
        .status_line
        .as_ref()
        .unwrap();
    assert!(status.refused);
    assert_eq!(
        status.sentence,
        "The bank stated this line, so its day, amount and account stay the bank's."
    );
    let restored_detail = open(&handle, &format!("money/txn/{stmt_id}"), "home", false);
    let restored_text = snapshot::render(restored_detail.room.as_ref().unwrap());
    assert!(restored_text.contains("title=\"Corner Co-op\""));
    assert!(restored_text.contains("unit \"Money out\""));

    // Hand-entered transactions can restore an earlier version, then undo that restore once.
    cmd(
        &handle,
        "entity.retitle",
        json!({ "id": TXN_SALARY_ID, "title": "Payroll revised" }),
        "edit-payroll-title",
    );
    cmd(
        &handle,
        "txn.edit",
        json!({ "id": TXN_SALARY_ID, "amount_minor": 410_000 }),
        "edit-payroll-amount",
    );
    let versions = open(
        &handle,
        &format!("money/txn/{TXN_SALARY_ID}/versions"),
        "home",
        false,
    );
    let preview = send(&handle, versions.instance, tap("version/1")).remove(0);
    let restored = send(&handle, preview.instance, tap("version/restore")).remove(0);
    let status = restored
        .room
        .as_ref()
        .unwrap()
        .status_line
        .as_ref()
        .unwrap();
    assert!(!status.refused);
    assert_eq!(status.action_label, "Undo");
    let salary = open(
        &handle,
        &format!("money/txn/{TXN_SALARY_ID}"),
        "home",
        false,
    );
    let restored_text = snapshot::render(salary.room.as_ref().unwrap());
    assert!(
        restored_text.contains("title=\"Payroll\""),
        "{restored_text}"
    );
    assert!(restored_text.contains("$4,200.00"), "{restored_text}");
    send(&handle, salary.instance, tap("back"));

    let undone = send(&handle, restored.instance, tap("status/undo")).remove(0);
    assert!(
        !undone
            .room
            .as_ref()
            .unwrap()
            .status_line
            .as_ref()
            .unwrap()
            .refused
    );
    let salary = open(
        &handle,
        &format!("money/txn/{TXN_SALARY_ID}"),
        "home",
        false,
    );
    let edited_text = snapshot::render(salary.room.as_ref().unwrap());
    assert!(
        edited_text.contains("title=\"Payroll revised\""),
        "{edited_text}"
    );
    assert!(edited_text.contains("$4,100.00"), "{edited_text}");
}

#[test]
fn transaction_split_editor_clears_all_parts_and_one_undo_restores_them() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);
    let read_splits = || {
        Reader::open(handle.path())
            .unwrap()
            .run(
                &money_reads::TXN_SPLITS,
                &Args::new().text("txn", TXN_SPLIT_ID),
            )
            .unwrap()
            .rows
    };
    let before = read_splits();
    assert_eq!(before.len(), 2);

    let untouched = open(
        &handle,
        &format!("money/txn/{TXN_SPLIT_ID}/edit"),
        "home",
        true,
    );
    let saved_untouched = send(&handle, untouched.instance, tap("form/save")).remove(0);
    assert_eq!(
        read_splits(),
        before,
        "an untouched split collection is omitted"
    );
    let untouched_status = saved_untouched
        .room
        .as_ref()
        .unwrap()
        .status_line
        .as_ref()
        .unwrap();
    assert!(untouched_status.action_label.is_empty());
    assert!(untouched_status.action_selector_id.is_empty());

    let form = open(
        &handle,
        &format!("money/txn/{TXN_SPLIT_ID}/edit"),
        "home",
        true,
    );
    let removed_last = send(&handle, form.instance, tap("split/1/remove")).remove(0);
    let removed_first = send(&handle, removed_last.instance, tap("split/0/remove")).remove(0);
    let saved = send(&handle, removed_first.instance, tap("form/save")).remove(0);
    assert!(
        read_splits().is_empty(),
        "an intentional empty collection clears all parts"
    );
    let status = saved.room.as_ref().unwrap().status_line.as_ref().unwrap();
    assert_eq!(status.action_label, "Undo");

    send(&handle, saved.instance, tap(&status.action_selector_id));
    assert_eq!(
        read_splits(),
        before,
        "one Undo restores the exact prior parts"
    );
}

#[test]
fn transaction_editor_preserves_i64_min_and_refuses_an_unrepresentable_input() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);
    const TXN_MIN_ID: &str = "01900000-0000-7000-8000-000000000399";
    cmd(
        &handle,
        "txn.add",
        json!({
            "id": TXN_MIN_ID,
            "account_id": CHECKING_ID,
            "posted_on": "2026-11-23",
            "amount_minor": i64::MIN,
            "title": "Minimum amount",
            "splits": [{
                "category_id": CAT_GROCERIES_ID,
                "amount_minor": i64::MIN
            }]
        }),
        "seed-minimum-txn",
    );
    let before = txn_row(&handle, TXN_MIN_ID);
    assert_eq!(before.amount_minor, i64::MIN);
    let read_splits = || {
        Reader::open(handle.path())
            .unwrap()
            .run(
                &money_reads::TXN_SPLITS,
                &Args::new().text("txn", TXN_MIN_ID),
            )
            .unwrap()
            .rows
    };
    let before_splits = read_splits();
    assert_eq!(before_splits.len(), 1);
    assert_eq!(before_splits[0].amount_minor, i64::MIN);

    let edit = open(
        &handle,
        &format!("money/txn/{TXN_MIN_ID}/edit"),
        "money",
        true,
    );
    let edit_text = snapshot::render(edit.room.as_ref().unwrap());
    assert!(edit_text.contains("Minimum amount"));
    assert_eq!(
        edit_text.matches("minor=-9223372036854775808").count(),
        2,
        "both the transaction and split money fields expose their actual signed minimum"
    );
    send(&handle, edit.instance, tap("form/save"));
    assert_eq!(txn_row(&handle, TXN_MIN_ID).amount_minor, i64::MIN);
    assert_eq!(
        read_splits(),
        before_splits,
        "unchanged Save preserves both signed minima"
    );

    let edit = open(
        &handle,
        &format!("money/txn/{TXN_MIN_ID}/edit"),
        "money",
        true,
    );
    let changed = send(
        &handle,
        edit.instance,
        int_change("field/amount", 1, i64::MIN),
    )
    .remove(0);
    assert!(snapshot::render(changed.room.as_ref().unwrap()).contains("Enter a smaller amount."));
    send(&handle, changed.instance, tap("form/save"));
    assert_eq!(txn_row(&handle, TXN_MIN_ID).amount_minor, i64::MIN);
    assert_eq!(
        read_splits(),
        before_splits,
        "unrepresentable input writes nothing"
    );
}

#[test]
fn transaction_split_editor_saves_exact_parts_and_one_undo_restores_them() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);
    let read_splits = || {
        Reader::open(handle.path())
            .unwrap()
            .run(
                &money_reads::TXN_SPLITS,
                &Args::new().text("txn", TXN_SPLIT_ID),
            )
            .unwrap()
            .rows
    };
    let before = read_splits();
    assert_eq!(before.len(), 2);
    assert_eq!(before[0].category_id, CAT_GROCERIES_ID);
    assert_eq!(before[0].amount_minor, -4_000);
    assert_eq!(before[1].category_id, CAT_DINING_ID);
    assert_eq!(before[1].amount_minor, -2_000);

    let form = open(
        &handle,
        &format!("money/txn/{TXN_SPLIT_ID}/edit"),
        "home",
        true,
    );
    let changed = send(
        &handle,
        form.instance,
        option_change("field/split_cat_0/choice", 1, CAT_DUP_ID),
    )
    .remove(0);
    let preview = snapshot::render(changed.room.as_ref().unwrap());
    assert!(preview.contains("Food & Drink\" selected"), "{preview}");

    let saved = send(&handle, changed.instance, tap("form/save")).remove(0);
    let after = read_splits();
    assert_eq!(after.len(), 2);
    assert_eq!(after[0].category_id, CAT_DUP_ID);
    assert_eq!(after[0].amount_minor, -4_000);
    assert_eq!(after[1].category_id, CAT_DINING_ID);
    assert_eq!(after[1].amount_minor, -2_000);
    let status = saved.room.as_ref().unwrap().status_line.as_ref().unwrap();
    assert_eq!(status.action_label, "Undo");

    send(&handle, saved.instance, tap(&status.action_selector_id));
    let undone = read_splits();
    assert_eq!(
        undone, before,
        "one Undo restores the exact prior ordered parts"
    );
}

#[test]
fn transaction_form_refuses_stale_save_and_commits_title_with_one_undo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path());
    seed_money(&handle);

    let stale = open(
        &handle,
        &format!("money/txn/{TXN_SALARY_ID}/edit"),
        "home",
        true,
    );
    send(
        &handle,
        stale.instance,
        text_change("field/title", 1, "My draft title"),
    );
    send(
        &handle,
        stale.instance,
        int_change("field/amount", 1, 430_000),
    );
    cmd(
        &handle,
        "entity.retitle",
        json!({"id":TXN_SALARY_ID, "title":"Concurrent title"}),
        "concurrent-title-edit",
    );
    let refused = send(&handle, stale.instance, tap("form/save"))
        .into_iter()
        .next()
        .expect("stale form stays visible");
    let status = refused
        .room
        .as_ref()
        .and_then(|room| room.status_line.as_ref())
        .expect("stale save is explained");
    assert!(status.refused);
    let unchanged = txn_row(&handle, TXN_SALARY_ID);
    assert_eq!(unchanged.title, "Concurrent title");
    assert_eq!(unchanged.amount_minor, 420_000);

    let fresh = open(
        &handle,
        &format!("money/txn/{TXN_SALARY_ID}/edit"),
        "home",
        true,
    );
    send(
        &handle,
        fresh.instance,
        text_change("field/title", 1, "Saved title"),
    );
    send(
        &handle,
        fresh.instance,
        int_change("field/amount", 1, 430_000),
    );
    let saved = send(&handle, fresh.instance, tap("form/save"))
        .into_iter()
        .next()
        .expect("successful save returns the parent");
    let status = saved
        .room
        .as_ref()
        .and_then(|room| room.status_line.as_ref())
        .expect("save status");
    assert!(!status.refused);
    assert_eq!(status.action_label, "Undo");
    let changed = txn_row(&handle, TXN_SALARY_ID);
    assert_eq!(changed.title, "Saved title");
    assert_eq!(changed.amount_minor, 430_000);

    let undone = send(&handle, saved.instance, tap(&status.action_selector_id))
        .into_iter()
        .next()
        .expect("undo returns the parent");
    let reverted = txn_row(&handle, TXN_SALARY_ID);
    assert_eq!(reverted.title, "Concurrent title");
    assert_eq!(reverted.amount_minor, 420_000);
    assert!(undone.room.as_ref().unwrap().status_line.is_some());
}

#[test]
fn new_account_form_draft_survives_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);
    let form = open(&handle, "money/account/new", "money", true);
    send(
        &handle,
        form.instance,
        text_change("field/title", 1, "Rainy day"),
    );
    send(
        &handle,
        form.instance,
        text_change("field/currency", 1, "EUR"),
    );

    let reopened = open(&handle, "money/account/new", "money", true);
    let text = snapshot::render(reopened.room.as_ref().unwrap());
    assert!(text.contains("Rainy day"), "{text}");
    assert!(text.contains("EUR"), "{text}");
    assert!(text.contains("drafted"), "{text}");
}

#[test]
fn checkpoint_form_draft_survives_reopen_for_its_account() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);
    let route = format!("money/account/{CHECKING_ID}/checkpoint");
    let form = open(&handle, &route, "money", true);
    send(
        &handle,
        form.instance,
        int_change("field/balance", 1, 98_765),
    );

    let reopened = open(&handle, &route, "money", true);
    let text = snapshot::render(reopened.room.as_ref().unwrap());
    assert!(text.contains("$987.65"), "{text}");
    assert!(text.contains("drafted"), "{text}");
}

#[test]
fn category_create_draft_survives_reopen_without_writing_a_category() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);
    let existing = Reader::open(handle.path())
        .unwrap()
        .run(&money_reads::CATEGORIES, &Args::new())
        .unwrap()
        .rows
        .len();

    let form = open(&handle, "money/categories/new", "money", true);
    send(
        &handle,
        form.instance,
        text_change("field/name", 1, "Travel draft"),
    );
    assert_eq!(
        Reader::open(handle.path())
            .unwrap()
            .run(&money_reads::CATEGORIES, &Args::new())
            .unwrap()
            .rows
            .len(),
        existing,
        "typing a draft does not create a Vault category"
    );

    let reopened = open(&handle, "money/categories/new", "money", true);
    let text = snapshot::render(reopened.room.as_ref().unwrap());
    assert!(text.contains("Travel draft"), "{text}");
    assert!(text.contains("drafted"), "{text}");
}

#[test]
fn rules_list_reads_the_bank_text_and_adds_from_the_header() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);

    let rules = open(&handle, "money/rules", "home", true);
    let text = snapshot::render(rules.room.as_ref().unwrap());
    assert!(
        text.contains("subtitle=\"1 rule\""),
        "the count is the scope line: {text}"
    );
    assert!(
        text.contains(&format!(
            "row #rule/{RULE_ID} \"MKT FRESH\" meta=\"contains · files under Groceries · shown as Market Fresh\""
        )),
        "the bank's words lead and the rule is said in words: {text}"
    );
    assert!(
        !text.contains("section #section/add"),
        "no inline form: {text}"
    );
    assert!(text.contains("\"Apply to earlier rows\""), "{text}");
    let sheet = send(&handle, rules.instance, tap("key/add")).remove(0);
    let sheet_room = sheet.room.as_ref().unwrap();
    assert_eq!(sheet_room.key, "money/rules/new");
    let sheet_text = snapshot::render(sheet_room);
    assert!(
        sheet_text.contains("text #field/text \"Bank text\""),
        "{sheet_text}"
    );
}

#[test]
fn rule_create_draft_survives_reopen_without_writing_a_rule() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);
    let query = Args::new().text("category", CAT_GROCERIES_ID);
    let existing = Reader::open(handle.path())
        .unwrap()
        .run(&money_reads::RULES_BY_CATEGORY, &query)
        .unwrap()
        .rows
        .len();

    let form = open(&handle, "money/rules/new", "money", true);
    send(
        &handle,
        form.instance,
        text_change("field/text", 1, "market draft"),
    );
    send(
        &handle,
        form.instance,
        text_change("field/display", 1, "Market draft"),
    );
    assert_eq!(
        Reader::open(handle.path())
            .unwrap()
            .run(&money_reads::RULES_BY_CATEGORY, &query)
            .unwrap()
            .rows
            .len(),
        existing,
        "typing a draft does not create a Vault rule"
    );

    let reopened = open(&handle, "money/rules/new", "money", true);
    let text = snapshot::render(reopened.room.as_ref().unwrap());
    assert!(text.contains("market draft"), "{text}");
    assert!(text.contains("Market draft"), "{text}");
    assert!(text.contains("drafted"), "{text}");
}

#[test]
fn category_editor_refuses_a_stale_title_and_undoes_a_fresh_rename() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);

    let categories = open(&handle, "money/categories", "money", true);
    let edit = send(
        &handle,
        categories.instance,
        tap(&format!("cat/{CAT_GROCERIES_ID}/edit")),
    )
    .remove(0);
    assert_eq!(
        edit.room.as_ref().unwrap().key,
        format!("money/category/{CAT_GROCERIES_ID}/edit")
    );
    assert!(snapshot::render(edit.room.as_ref().unwrap()).contains("Groceries"));
    let local = send(
        &handle,
        edit.instance,
        text_change("field/category-name", 1, "Local groceries"),
    )
    .remove(0);

    cmd(
        &handle,
        "entity.retitle",
        json!({"id": CAT_GROCERIES_ID, "title": "Remote groceries"}),
        "concurrent-category-rename",
    );
    let refused = send(&handle, local.instance, tap("form/save")).remove(0);
    let refused_room = refused.room.as_ref().unwrap();
    let status = refused_room
        .status_line
        .as_ref()
        .expect("stale save is visible");
    assert!(status.refused);
    assert!(status.sentence.contains("changed somewhere else"));
    assert!(snapshot::render(refused_room).contains("Local groceries"));
    assert_eq!(
        category_rows(&handle)
            .into_iter()
            .find(|category| category.id == CAT_GROCERIES_ID)
            .unwrap()
            .title,
        "Remote groceries",
        "stale form does not overwrite the concurrent rename"
    );

    let fresh = open(
        &handle,
        &format!("money/category/{CAT_GROCERIES_ID}/edit"),
        "money",
        true,
    );
    let edited = send(
        &handle,
        fresh.instance,
        text_change("field/category-name", 1, "Groceries renamed"),
    )
    .remove(0);
    let saved = send(&handle, edited.instance, tap("form/save")).remove(0);
    let status = saved.room.as_ref().unwrap().status_line.as_ref().unwrap();
    assert_eq!(status.action_label, "Undo");
    let undo = status.action_selector_id.clone();
    assert_eq!(
        category_rows(&handle)
            .into_iter()
            .find(|category| category.id == CAT_GROCERIES_ID)
            .unwrap()
            .title,
        "Groceries renamed"
    );
    send(&handle, saved.instance, tap(&undo));
    assert_eq!(
        category_rows(&handle)
            .into_iter()
            .find(|category| category.id == CAT_GROCERIES_ID)
            .unwrap()
            .title,
        "Remote groceries",
        "one Undo restores the value observed when the fresh form opened"
    );
}

#[test]
fn rule_editor_refuses_stale_save_and_preserves_hidden_filters_on_edit_and_undo() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);
    cmd(
        &handle,
        "rule.add",
        json!({
            "id": RULE_EDIT_ID,
            "match": "contains",
            "text": "SPECIAL MERCHANT",
            "display_name": "Special store",
            "category_id": CAT_DINING_ID,
            "min": 125,
            "max": 899,
            "account_id": CHECKING_ID,
            "position": 2.5
        }),
        "seed-rule-edit",
    );

    let list = open(&handle, "money/rules", "money", true);
    let opened = send(
        &handle,
        list.instance,
        tap(&format!("rule/{RULE_EDIT_ID}/edit")),
    )
    .remove(0);
    assert_eq!(
        opened.room.as_ref().unwrap().key,
        format!("money/rule/{RULE_EDIT_ID}/edit")
    );
    assert!(snapshot::render(opened.room.as_ref().unwrap()).contains("2.5"));
    let before_cancel = rule_row(&handle, RULE_EDIT_ID);
    send(&handle, opened.instance, tap("form/cancel"));
    assert_eq!(
        rule_row(&handle, RULE_EDIT_ID),
        before_cancel,
        "Cancel writes nothing"
    );
    let opened = open(
        &handle,
        &format!("money/rule/{RULE_EDIT_ID}/edit"),
        "money",
        true,
    );
    assert_eq!(
        opened.room.as_ref().unwrap().key,
        format!("money/rule/{RULE_EDIT_ID}/edit")
    );
    let local = send(
        &handle,
        opened.instance,
        text_change("field/rule-text", 1, "Local merchant"),
    )
    .remove(0);

    cmd(
        &handle,
        "rule.edit",
        json!({"id": RULE_EDIT_ID, "text": "Remote merchant"}),
        "concurrent-rule-edit",
    );
    let refused = send(&handle, local.instance, tap("form/save")).remove(0);
    let refused_room = refused.room.as_ref().unwrap();
    let status = refused_room
        .status_line
        .as_ref()
        .expect("stale rule save is visible");
    assert!(status.refused);
    assert!(status.sentence.contains("changed somewhere else"));
    assert!(snapshot::render(refused_room).contains("Local merchant"));
    let remote = rule_row(&handle, RULE_EDIT_ID);
    assert_eq!(remote.match_text, "Remote merchant");
    assert_eq!(remote.category_id.as_deref(), Some(CAT_DINING_ID));
    assert_eq!(remote.position, 2.5);
    assert_eq!(remote.min_minor, Some(125));
    assert_eq!(remote.max_minor, Some(899));

    let fresh = open(
        &handle,
        &format!("money/rule/{RULE_EDIT_ID}/edit"),
        "money",
        true,
    );
    let changed = send(
        &handle,
        fresh.instance,
        text_change("field/rule-text", 1, "Fresh merchant"),
    )
    .remove(0);
    let changed = send(
        &handle,
        changed.instance,
        text_change("field/rule-display", 1, ""),
    )
    .remove(0);
    let changed = send(
        &handle,
        changed.instance,
        option_change("field/rule-category/choice", 1, CAT_GROCERIES_ID),
    )
    .remove(0);
    let changed = send(&handle, changed.instance, tap("rule/position-up")).remove(0);
    let saved = send(&handle, changed.instance, tap("form/save")).remove(0);
    let after = rule_row(&handle, RULE_EDIT_ID);
    assert_eq!(after.match_text, "Fresh merchant");
    assert_eq!(after.category_id.as_deref(), Some(CAT_GROCERIES_ID));
    assert_eq!(
        after.display_name, None,
        "blank Payee name clears via explicit null"
    );
    assert_eq!(
        after.position, 1.5,
        "fractional ordering is preserved by move"
    );
    assert_eq!(after.min_minor, Some(125));
    assert_eq!(after.max_minor, Some(899));
    let status = saved.room.as_ref().unwrap().status_line.as_ref().unwrap();
    assert_eq!(status.action_label, "Undo");
    let undo = status.action_selector_id.clone();

    send(&handle, saved.instance, tap(&undo));
    let undone = rule_row(&handle, RULE_EDIT_ID);
    assert_eq!(undone.match_text, "Remote merchant");
    assert_eq!(undone.category_id.as_deref(), Some(CAT_DINING_ID));
    assert_eq!(undone.display_name.as_deref(), Some("Special store"));
    assert_eq!(undone.position, 2.5);
    assert_eq!(undone.min_minor, Some(125));
    assert_eq!(undone.max_minor, Some(899));
}

#[test]
fn rules_after_the_first_read_page_still_open_their_editor() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);
    let mut target_id = String::new();
    for index in 0..55_u32 {
        let id = format!("01900000-0000-7000-8000-{:012}", 700 + index);
        let text = if index == 54 {
            "late-page-visible"
        } else {
            "page-rule"
        };
        cmd(
            &handle,
            "rule.add",
            json!({
                "id": id,
                "match": "contains",
                "text": format!("{text}-{index}"),
                "category_id": CAT_GROCERIES_ID,
                "position": index + 1
            }),
            &format!("seed-page-rule-{index}"),
        );
        if index == 54 {
            target_id = id;
        }
    }

    let list = open(&handle, "money/rules", "money", true);
    let text = snapshot::render(list.room.as_ref().unwrap());
    assert!(text.contains("late-page-visible-54"), "{text}");
    let editor = send(
        &handle,
        list.instance,
        tap(&format!("rule/{target_id}/edit")),
    )
    .remove(0);
    assert_eq!(
        editor.room.as_ref().unwrap().key,
        format!("money/rule/{target_id}/edit")
    );
    assert!(snapshot::render(editor.room.as_ref().unwrap()).contains("late-page-visible-54"));
    let before = rule_row(&handle, &target_id);
    send(&handle, editor.instance, tap("form/cancel"));
    assert_eq!(
        rule_row(&handle, &target_id),
        before,
        "cancel writes nothing"
    );
}

#[test]
fn new_txn_form_uses_d3_last_account_and_d1_draft() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);

    let new_form = open(&handle, "money/new", "home", true);
    snapshot::assert_room("money_new_txn", new_form.room.as_ref().unwrap());

    // Enter amount and payee: D1 draft persists.
    send(
        &handle,
        new_form.instance,
        int_change("field/amount", 1, 1550),
    );
    send(
        &handle,
        new_form.instance,
        text_change("field/title", 1, "Coffee"),
    );
    send(
        &handle,
        new_form.instance,
        option_change("field/account/choice", 1, SAVINGS_ID),
    );

    let reopened = open(&handle, "money/new", "home", true);
    let reopened_text = snapshot::render(reopened.room.as_ref().unwrap());
    assert!(reopened_text.contains("Coffee"));
    assert!(reopened_text.contains("-$15.50"));
    assert!(reopened_text.contains("drafted"));

    // Save writes transaction, clears draft, and remembers D3 last-used account (Savings).
    send(&handle, reopened.instance, tap("form/save"));

    let next_new = open(&handle, "money/new", "home", true);
    let next_text = snapshot::render(next_new.room.as_ref().unwrap());
    assert!(!next_text.contains("Coffee"));
    assert!(next_text.contains("option \"Savings\" selected"));
}

#[test]
fn import_starts_on_a_file_card_and_previews_the_statement_in_summary() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);

    let csv = open(&handle, "money/import-csv", "home", true);
    let start = snapshot::render(csv.room.as_ref().unwrap());
    assert!(
        start.contains("title=\"Choose a statement file\""),
        "{start}"
    );
    assert!(start.contains("\"Import from a file\""), "{start}");
    assert!(start.contains("\"Choose statement file\""), "{start}");
    assert!(
        start.contains("Nothing is saved to your transactions until you import."),
        "{start}"
    );
    assert!(start.contains("\"What happens next\""), "{start}");
    assert!(!start.contains("field/csv"), "no paste box: {start}");
    assert!(
        !start.contains("form/save"),
        "nothing to import yet: {start}"
    );

    let preview = pick_staged_csv(
        &handle,
        csv.instance,
        "HDFC_Nov2026.csv",
        b"Date,Description,Amount\n2026-11-01,Bakery,-12.50\n2026-11-01,Bakery,-12.50\n2026-11-02,Refund,5.00\n,Broken,-1.00",
    );
    let text = snapshot::render(preview.room.as_ref().unwrap());
    assert!(text.contains("title=\"Import statement\""), "{text}");
    assert!(
        text.contains("\"HDFC_Nov2026.csv\" meta=\"CSV, OFX or QFX from your bank.\""),
        "{text}"
    );
    assert!(text.contains("trailing \"Choose another file\""), "{text}");
    assert!(text.contains("choice menu \"Into\""), "{text}");
    assert!(text.contains("figure \"Checking\""), "{text}");
    assert!(text.contains("trailing=\"1 Nov – 2 Nov\""), "{text}");
    assert!(text.contains("column \"In\" \"$5.00\""), "{text}");
    assert!(text.contains("column \"Out\" \"$25.00\""), "{text}");
    assert!(text.contains("column \"Rows\" \"3\""), "{text}");
    assert!(text.contains("column \"Twice in file\" \"1\""), "{text}");
    assert!(text.contains("column \"Can’t read\" \"1\""), "{text}");
    assert!(text.contains("\"Row 5\" meta=\"No date.\""), "{text}");
    assert!(text.contains("explicit save=\"Import 3 rows\""), "{text}");
    assert!(text.contains("cancel=\"Start over\""), "{text}");
    assert!(
        text.contains("Nothing is saved until you import."),
        "{text}"
    );

    let over = send(&handle, csv.instance, tap("form/cancel")).remove(0);
    let over_text = snapshot::render(over.room.as_ref().unwrap());
    assert!(
        over_text.contains("title=\"Choose a statement file\""),
        "{over_text}"
    );
}

#[test]
fn csv_import_maps_columns_previews_three_rows_and_imports() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);

    let csv = open(&handle, "money/import-csv", "home", true);
    let mapped = pick_staged_csv(&handle, csv.instance, "statement.csv", "Date,Description,Amount\n2026-11-01,Bakery,-12.50\n2026-11-02,Refund,5.00\n2026-11-03,Transit,-3.25".as_bytes());
    let mapped_text = snapshot::render(mapped.room.as_ref().unwrap());
    assert!(mapped_text.contains("Bakery"));
    assert!(mapped_text.contains("-$12.50"));
    assert!(mapped_text.contains("+$5.00"));
    snapshot::assert_room("money_import_csv", mapped.room.as_ref().unwrap());

    send(&handle, csv.instance, tap("form/save"));
    let activity = open(&handle, "money", "home", true);
    assert!(snapshot::render(activity.room.as_ref().unwrap()).contains("Bakery"));
}

#[test]
fn transaction_receipt_picker_stages_and_undoes_a_real_photo_attachment() {
    const PNG: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f,
        0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60,
        0x60, 0x60, 0xf8, 0x0f, 0x00, 0x01, 0x04, 0x01, 0x00, 0x5f, 0xe5, 0xc3, 0x4b, 0x00, 0x00,
        0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);

    let detail = open(
        &handle,
        &format!("money/txn/{TXN_GROCERY_ID}"),
        "home",
        true,
    );
    let requested = room_response(
        &handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: detail.instance,
            event: Some(wire::RoomEvent {
                kind: Some(tap("attach/add/photo")),
            }),
        }),
    );
    let picker = requested
        .effects
        .iter()
        .find(|effect| matches!(effect.kind, Some(wire::shell_effect::Kind::PickPhoto(_))))
        .expect("transaction Attach photo asks the OS picker");
    let staged = stage_bytes(&handle, PNG, "image/png");
    let attached = room_response(
        &handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: detail.instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::EffectResult(
                    wire::ShellEffectResult {
                        effect_id: picker.effect_id,
                        outcome: Some(wire::shell_effect_result::Outcome::Picked(
                            wire::ShellPicked {
                                items: vec![wire::ShellPickedItem {
                                    name: "receipt.png".to_owned(),
                                    media_type: "image/png".to_owned(),
                                    size: staged.byte_size,
                                    stage_handle: Some(staged),
                                    ..Default::default()
                                }],
                            },
                        )),
                    },
                )),
            }),
        }),
    )
    .shown
    .remove(0);
    let status = attached
        .room
        .as_ref()
        .unwrap()
        .status_line
        .as_ref()
        .expect("the attachment command returns a success status");
    assert_eq!(status.action_label, "Undo");
    let undo = status.action_selector_id.clone();
    let receipts = Reader::open(handle.path())
        .unwrap()
        .run(
            &centraid_domain::apps::entity::ATTACHMENTS,
            &Args::new().text("id", TXN_GROCERY_ID),
        )
        .unwrap()
        .rows;
    assert_eq!(receipts.len(), 1);
    assert_eq!(receipts[0].title, "receipt.png");
    let rendered = snapshot::render(attached.room.as_ref().unwrap());
    assert!(rendered.contains("receipt.png"), "{rendered}");

    // A separately-existing library photograph remains an explicit edge attachment. The
    // reader returns both storage forms once; removing the edge is its inverse and keeps the
    // library photo alive.
    let library_bytes = stage_bytes(&handle, PNG, "image/png");
    let library_photo = handle
        .command(
            "photo.add",
            &json!({
                "blob": library_bytes.content_hash,
                "media_type": "image/png",
                "size": library_bytes.byte_size as i64,
                "arrived_label": "Library receipt",
                "arrived_via": "picker",
                "title": "Library receipt"
            }),
            "add-library-receipt",
        )
        .expect("library photo is added");
    assert_eq!(
        library_photo.status,
        centraid_vault::CommandStatus::Executed
    );
    let library_photo_id = library_photo.output["id"].as_str().unwrap().to_owned();
    let attached_edge = json!({
        "from": TXN_GROCERY_ID,
        "to": library_photo_id,
        "rel": "attached"
    });
    cmd(
        &handle,
        "edge.add",
        attached_edge.clone(),
        "attach-library-photo",
    );
    let both = Reader::open(handle.path())
        .unwrap()
        .run(
            &centraid_domain::apps::entity::ATTACHMENTS,
            &Args::new().text("id", TXN_GROCERY_ID),
        )
        .unwrap()
        .rows;
    assert_eq!(both.len(), 2);
    assert_eq!(
        both.iter()
            .filter(|item| item.id == library_photo_id)
            .count(),
        1,
        "parent-owned captures and explicit attachment edges are deduplicated"
    );
    cmd(
        &handle,
        "edge.remove",
        attached_edge,
        "undo-library-attachment",
    );
    let after_edge_undo = Reader::open(handle.path())
        .unwrap()
        .run(
            &centraid_domain::apps::entity::ATTACHMENTS,
            &Args::new().text("id", TXN_GROCERY_ID),
        )
        .unwrap()
        .rows;
    assert_eq!(after_edge_undo.len(), 1);
    assert_eq!(after_edge_undo[0].title, "receipt.png");
    assert_eq!(
        Reader::open(handle.path())
            .unwrap()
            .run(
                &money_reads::ENTITY_REF,
                &Args::new().text("id", &library_photo_id),
            )
            .unwrap()
            .rows
            .len(),
        1,
        "removing the explicit relation does not trash the library photo"
    );

    send(&handle, attached.instance, tap(&undo));
    assert!(
        Reader::open(handle.path())
            .unwrap()
            .run(
                &centraid_domain::apps::entity::ATTACHMENTS,
                &Args::new().text("id", TXN_GROCERY_ID)
            )
            .unwrap()
            .rows
            .is_empty()
    );
    assert_eq!(txn_row(&handle, TXN_GROCERY_ID).title, "Market Fresh");
}

#[test]
fn staged_csv_picker_content_is_previewed_and_imported() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);
    let csv = open(&handle, "money/import-csv", "home", true);
    let bytes = b"Date,Description,Amount\n2026-11-21,Picker Market,-14.75";
    let picked = pick_staged_csv(&handle, csv.instance, "checking.csv", bytes);
    let preview = snapshot::render(picked.room.as_ref().unwrap());
    assert!(preview.contains("checking.csv"), "{preview}");
    assert!(preview.contains("Picker Market"), "{preview}");
    assert!(preview.contains("-$14.75"), "{preview}");

    send(&handle, picked.instance, tap("form/save"));
    let activity = open(&handle, "money", "home", true);
    let activity_text = snapshot::render(activity.room.as_ref().unwrap());
    assert!(activity_text.contains("Picker Market"), "{activity_text}");
}

#[test]
fn ofx_account_choice_imports_rows_and_checkpoint_with_one_undo() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);
    let account_a = "01900000-0000-7000-8000-000000000601";
    let account_b = "01900000-0000-7000-8000-000000000602";
    for (id, title, external_ref) in [
        (account_a, "OFX checking A", "BANK-1111"),
        (account_b, "OFX checking B", "BANK-2222"),
    ] {
        cmd(
            &handle,
            "account.add",
            json!({
                "id": id,
                "title": title,
                "type": "checking",
                "currency": "USD",
                "external_ref": external_ref
            }),
            &format!("seed-{id}"),
        );
    }
    let ofx = br#"OFXHEADER:100
DATA:OFXSGML
VERSION:102
SECURITY:NONE
ENCODING:USASCII
CHARSET:1252
COMPRESSION:NONE
OLDFILEUID:NONE
NEWFILEUID:NONE

<OFX><BANKMSGSRSV1>
<STMTTRNRS><STMTRS><CURDEF>USD<BANKACCTFROM><BANKID>0001<ACCTID>BANK-1111</BANKACCTFROM><BANKTRANLIST><STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20261120<TRNAMT>-12.50<FITID>ofx-a-1<NAME>First account purchase</STMTTRN></BANKTRANLIST><LEDGERBAL><BALAMT>100.00<DTASOF>20261120</LEDGERBAL></STMTRS></STMTTRNRS>
<STMTTRNRS><STMTRS><CURDEF>USD<BANKACCTFROM><BANKID>0001<ACCTID>BANK-2222</BANKACCTFROM><BANKTRANLIST><STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20261121<TRNAMT>-23.75<FITID>ofx-b-1<NAME>Second account purchase</STMTTRN></BANKTRANLIST><LEDGERBAL><BALAMT>200.00<DTASOF>20261121</LEDGERBAL></STMTRS></STMTTRNRS>
</BANKMSGSRSV1></OFX>"#;

    let form = open(&handle, "money/import-csv", "home", true);
    let picked = pick_staged_file(
        &handle,
        form.instance,
        "csv/pick",
        "two-accounts.ofx",
        "application/x-ofx",
        stage_bytes(&handle, ofx, "application/x-ofx"),
    );
    let choices = snapshot::render(picked.room.as_ref().unwrap());
    assert!(choices.contains("OFX checking A"), "{choices}");
    assert!(choices.contains("OFX checking B"), "{choices}");
    assert!(choices.contains("Choose an account"), "{choices}");
    assert!(!choices.contains("First account purchase"), "{choices}");

    let selected = send(
        &handle,
        picked.instance,
        option_change("csv/ofx_statement", 1, "1"),
    )
    .remove(0);
    let preview = snapshot::render(selected.room.as_ref().unwrap());
    assert!(preview.contains("OFX checking B"), "{preview}");
    assert!(preview.contains("Second account purchase"), "{preview}");
    assert!(!preview.contains("First account purchase"), "{preview}");

    let saved = send(&handle, selected.instance, tap("form/save")).remove(0);
    let status = saved
        .room
        .as_ref()
        .unwrap()
        .status_line
        .as_ref()
        .expect("one import status carries the combined Undo");
    assert_eq!(status.action_label, "Undo");
    let undo = status.action_selector_id.clone();
    let account_b_txns = Reader::open(handle.path())
        .unwrap()
        .run(
            &money_reads::TXN_BY_ACCOUNT,
            &Args::new().text("account", account_b),
        )
        .unwrap()
        .rows;
    assert_eq!(account_b_txns.len(), 1);
    assert_eq!(account_b_txns[0].title, "Second account purchase");
    assert!(
        Reader::open(handle.path())
            .unwrap()
            .run(
                &money_reads::TXN_BY_ACCOUNT,
                &Args::new().text("account", account_a)
            )
            .unwrap()
            .rows
            .is_empty()
    );
    let checkpoints = Reader::open(handle.path())
        .unwrap()
        .run(
            &money_reads::CHECKPOINTS,
            &Args::new().text("account", account_b),
        )
        .unwrap()
        .rows;
    assert_eq!(checkpoints.len(), 1);
    assert_eq!(checkpoints[0].day, "2026-11-21");
    assert_eq!(checkpoints[0].balance_minor, 20_000);
    assert!(
        Reader::open(handle.path())
            .unwrap()
            .run(
                &money_reads::CHECKPOINTS,
                &Args::new().text("account", account_a)
            )
            .unwrap()
            .rows
            .is_empty()
    );

    send(&handle, saved.instance, tap(&undo));
    assert!(
        Reader::open(handle.path())
            .unwrap()
            .run(
                &money_reads::TXN_BY_ACCOUNT,
                &Args::new().text("account", account_b)
            )
            .unwrap()
            .rows
            .is_empty()
    );
    assert!(
        Reader::open(handle.path())
            .unwrap()
            .run(
                &money_reads::CHECKPOINTS,
                &Args::new().text("account", account_b)
            )
            .unwrap()
            .rows
            .is_empty()
    );
}

#[test]
fn reimporting_the_same_statement_updates_no_duplicate_transaction() {
    let dir = tempfile::tempdir().unwrap();
    let (handle, clock) = phone_with_clock(dir.path());
    seed_money(&handle);
    let bytes = b"Date,Description,Amount\n2026-11-21,Repeat Market,-14.75";

    let first_import = open(&handle, "money/import-csv", "home", true);
    let first_preview = pick_staged_csv(&handle, first_import.instance, "repeat.csv", bytes);
    assert!(snapshot::render(first_preview.room.as_ref().unwrap()).contains("Repeat Market"));
    let first_done = send(&handle, first_preview.instance, tap("form/save")).remove(0);
    let first_status = first_done
        .room
        .as_ref()
        .unwrap()
        .status_line
        .as_ref()
        .expect("first import reports a result");
    assert_eq!(first_status.action_label, "Undo");
    let first_undo = first_status.action_selector_id.clone();

    // Re-import updates source-seen bookkeeping, but changes no imported entity or statement
    // metadata. Such maintenance must not replace the preceding real Undo.
    clock.advance_days(1);

    // Keep the existing root instance on the stack so its Undo remains a
    // visible, valid action when the no-op reimport closes.
    let second_import = open(&handle, "money/import-csv", "home", false);
    let second_preview = pick_staged_csv(&handle, second_import.instance, "repeat.csv", bytes);
    let second_done = send(&handle, second_preview.instance, tap("form/save")).remove(0);
    let no_op_text = snapshot::render(second_done.room.as_ref().unwrap());
    assert!(
        no_op_text.contains("No transactions changed"),
        "{no_op_text}"
    );
    assert!(no_op_text.contains("0 added"), "{no_op_text}");
    assert!(no_op_text.contains("0 matched"), "{no_op_text}");
    assert!(no_op_text.contains("1 unchanged"), "{no_op_text}");
    assert!(
        second_done.room.as_ref().unwrap().status_line.is_none(),
        "no-op import does not claim a new success or Undo"
    );

    let parent = send(&handle, second_done.instance, tap("back")).remove(0);
    let parent_status = parent
        .room
        .as_ref()
        .unwrap()
        .status_line
        .as_ref()
        .expect("the earlier import Undo remains visible on the parent");
    assert_eq!(parent_status.action_selector_id, first_undo);

    let undone = send(&handle, parent.instance, tap(&first_undo));
    assert!(
        !undone.is_empty(),
        "the prior Undo remains eligible after a no-op reimport"
    );

    let activity = open(&handle, "money", "home", true);
    let activity_text = snapshot::render(activity.room.as_ref().unwrap());
    assert!(!activity_text.contains("Repeat Market"), "{activity_text}");
}

#[test]
fn csv_import_preserves_quoted_commas_quotes_and_embedded_newlines() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);

    let csv = open(&handle, "money/import-csv", "home", true);
    let preview = pick_staged_csv(
        &handle,
        csv.instance,
        "statement.csv",
        r#"Date,Description,Amount,Memo
2026-11-01,"Coffee, ""dark"" roast",-12.50,"bag,
medium roast""#
            .as_bytes(),
    );
    let preview_text = snapshot::render(preview.room.as_ref().unwrap());
    assert!(
        preview_text.contains("Coffee, \\\"dark\\\" roast"),
        "{preview_text}"
    );
    send(&handle, csv.instance, tap("form/save"));

    let activity = open(&handle, "money", "home", true);
    let activity_text = snapshot::render(activity.room.as_ref().unwrap());
    assert!(
        activity_text.contains("Coffee, \\\"dark\\\" roast"),
        "{activity_text}"
    );
}

#[test]
fn ambiguous_slash_dates_are_not_importable_until_member_chooses_order() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);

    let csv = open(&handle, "money/import-csv", "home", true);
    let before_choice = pick_staged_csv(
        &handle,
        csv.instance,
        "statement.csv",
        "Date,Description,Amount\n03/04/2026,Bakery,-12.50\n04/03/2026,Transit,-3.25".as_bytes(),
    );
    let before_text = snapshot::render(before_choice.room.as_ref().unwrap());
    assert!(before_text.contains("03/04/2026 could mean March 4 or April 3"));
    assert!(
        !before_text.contains("section #section/preview"),
        "{before_text}"
    );
    assert!(before_text.contains("Import"));

    // Even a direct tap while the selector is disabled cannot get past the parse guard.
    let refused = send(&handle, csv.instance, tap("form/save")).remove(0);
    let current = refused.room.as_ref().unwrap();
    assert!(
        current
            .status_line
            .as_ref()
            .is_none_or(|status| status.refused || !status.sentence.contains("imported")),
        "no import success is reported before the choice"
    );
    let csv = send(
        &handle,
        csv.instance,
        option_change("csv/date_order", 1, "mdy"),
    )
    .remove(0);
    let chosen_text = snapshot::render(csv.room.as_ref().unwrap());
    assert!(chosen_text.contains("meta=\"4 Mar\""), "{chosen_text}");
    assert!(chosen_text.contains("meta=\"3 Apr\""), "{chosen_text}");
    send(&handle, csv.instance, tap("form/save"));
    let activity = open(&handle, "money", "home", true);
    let march = send(
        &handle,
        activity.instance,
        option_change("month", 1, "2026-03"),
    )
    .remove(0);
    let activity_text = snapshot::render(march.room.as_ref().unwrap());
    assert!(activity_text.contains("Bakery"), "{activity_text}");
}

#[test]
fn accounts_currency_confirm_budgets_rules_categories_and_trash_work() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);

    // Link a transfer pair so Transfers room has data.
    cmd(
        &handle,
        "txn.add",
        json!({
            "id": TXN_TR_OUT_ID,
            "account_id": CHECKING_ID,
            "posted_on": "2026-11-10",
            "amount_minor": -50_000,
            "title": "Transfer to Savings"
        }),
        "seed-tr-out",
    );
    cmd(
        &handle,
        "txn.add",
        json!({
            "id": TXN_TR_IN_ID,
            "account_id": SAVINGS_ID,
            "posted_on": "2026-11-10",
            "amount_minor": 50_000,
            "title": "Transfer from Checking"
        }),
        "seed-tr-in",
    );
    cmd(
        &handle,
        "txn.link_transfer",
        json!({ "id": TXN_TR_OUT_ID, "other_id": TXN_TR_IN_ID }),
        "seed-tr-link",
    );

    let accounts = open(&handle, "money/accounts", "home", true);
    snapshot::assert_room("money_accounts", accounts.room.as_ref().unwrap());

    let currency = open(
        &handle,
        &format!("money/account/{SAVINGS_ID}/currency"),
        "home",
        true,
    );
    send(
        &handle,
        currency.instance,
        text_change("field/currency", 1, "EUR"),
    );
    let confirm = send(&handle, currency.instance, tap("form/save")).remove(0);
    snapshot::assert_room("money_currency_confirm", confirm.room.as_ref().unwrap());

    let budgets = open(&handle, "money/budgets", "home", true);
    snapshot::assert_room("money_budgets", budgets.room.as_ref().unwrap());

    let rules = open(&handle, "money/rules", "home", true);
    snapshot::assert_room("money_rules", rules.room.as_ref().unwrap());

    let categories = open(&handle, "money/categories", "home", true);
    snapshot::assert_room("money_categories", categories.room.as_ref().unwrap());

    // Trash a transaction and inspect Money Trash.
    cmd(
        &handle,
        "entity.trash",
        json!({ "ids": [TXN_GROCERY_ID] }),
        "trash-groc",
    );
    let trash = open(&handle, "money/trash", "home", true);
    snapshot::assert_room("money_trash", trash.room.as_ref().unwrap());
}

#[test]
fn money_trash_continues_past_the_first_registered_page() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);
    let ids: Vec<String> = (0..55)
        .map(|index| format!("01900000-0000-7000-8000-{index:012x}"))
        .collect();
    for (index, id) in ids.iter().enumerate() {
        cmd(
            &handle,
            "txn.add",
            json!({
                "id": id,
                "account_id": CHECKING_ID,
                "posted_on": format!("2026-11-{:02}", index % 28 + 1),
                "amount_minor": -100,
                "title": format!("Trash item {index}")
            }),
            &format!("trash-seed-{index}"),
        );
    }
    cmd(&handle, "entity.trash", json!({ "ids": ids }), "trash-many");

    let shown = open(&handle, "money/trash", "home", true);
    let first = money_trash(&shown);
    assert_eq!(first.rows.len(), 50);
    assert!(!first.next_page_selector_id.is_empty());
    let next = send(&handle, shown.instance, tap(&first.next_page_selector_id)).remove(0);
    let second = money_trash(&next);
    assert_eq!(second.rows.len(), 55);
    assert!(second.next_page_selector_id.is_empty());
}

#[test]
fn account_and_category_screens_render_rows_from_later_read_pages() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);
    for index in 0..55 {
        cmd(
            &handle,
            "account.add",
            json!({
                "id": format!("01900000-0000-7000-8000-{:012x}", 0x2000 + index),
                "title": format!("Paged account {index:03}"),
                "type": "checking",
                "currency": "USD",
                "opening_minor": 0,
                "opening_on": "2026-01-01"
            }),
            &format!("account-page-{index}"),
        );
        cmd(
            &handle,
            "category.add",
            json!({
                "id": format!("01900000-0000-7000-8000-{index:012x}"),
                "title": format!("Paged category {index:03}")
            }),
            &format!("category-page-{index}"),
        );
    }
    let accounts = open(&handle, "money/accounts", "home", true);
    let accounts_text = snapshot::render(accounts.room.as_ref().unwrap());
    assert!(
        accounts_text.contains("Paged account 054"),
        "{accounts_text}"
    );
    let categories = open(&handle, "money/categories", "home", true);
    let categories_text = snapshot::render(categories.room.as_ref().unwrap());
    assert!(
        categories_text.contains("Paged category 054"),
        "{categories_text}"
    );
}

#[test]
fn transaction_form_can_select_accounts_and_categories_after_page_one() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);
    let mut last_account = String::new();
    let mut last_category = String::new();
    for index in 0..55 {
        last_account = format!("01900000-0000-7000-8000-{:012x}", 0x3000 + index);
        last_category = format!("01900000-0000-7000-8000-{:012x}", 0x4000 + index);
        cmd(
            &handle,
            "account.add",
            json!({
                "id": last_account,
                "title": format!("Picker account {index:03}"),
                "type": "checking",
                "currency": "USD",
                "opening_minor": 0,
                "opening_on": "2026-01-01"
            }),
            &format!("picker-account-{index}"),
        );
        cmd(
            &handle,
            "category.add",
            json!({"id": last_category, "title": format!("Picker category {index:03}")}),
            &format!("picker-category-{index}"),
        );
    }

    let form = open(&handle, "money/new", "home", true);
    let changed = send(
        &handle,
        form.instance,
        option_change("field/account/choice", 1, &last_account),
    )
    .remove(0);
    let account_text = snapshot::render(changed.room.as_ref().unwrap());
    assert!(
        account_text.contains("Picker account 054\" selected"),
        "the account choice must include and select the later page: {account_text}"
    );

    let split = send(&handle, changed.instance, tap("repeat/splits/add")).remove(0);
    let category = send(
        &handle,
        split.instance,
        option_change("field/split_cat_0/choice", 1, &last_category),
    )
    .remove(0);
    let category_text = snapshot::render(category.room.as_ref().unwrap());
    assert!(
        category_text.contains("Picker category 054\" selected"),
        "the split category choice must include and select the later page: {category_text}"
    );
}

fn money_trash(shown: &wire::RoomShown) -> &wire::RoomTrash {
    shown
        .room
        .as_ref()
        .and_then(|room| match room.state.as_ref() {
            Some(wire::room::State::Ready(ready)) => {
                ready
                    .blocks
                    .iter()
                    .find_map(|block| match block.kind.as_ref() {
                        Some(wire::room_block::Kind::Trash(trash)) => Some(trash),
                        _ => None,
                    })
            }
            _ => None,
        })
        .expect("Money Trash block is rendered")
}

#[test]
fn category_merge_requires_every_budget_choice_and_preserves_resolved_amounts() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);
    cmd(
        &handle,
        "budget.set",
        json!({
            "category_id": CAT_DINING_ID,
            "month": "2026-11",
            "amount_minor": 22_000,
            "carry": false
        }),
        "seed-budget-dining",
    );
    let budgets_before = budget_rows(&handle);

    let picker = open(
        &handle,
        &format!("money/category/{CAT_GROCERIES_ID}/merge"),
        "home",
        true,
    );
    let conflict = send(
        &handle,
        picker.instance,
        tap(&format!("merge/{CAT_DINING_ID}")),
    )
    .remove(0);
    let text = snapshot::render(conflict.room.as_ref().unwrap());
    assert!(text.contains("Choose budget changes"), "{text}");
    assert!(text.contains("Nov 2026"), "{text}");
    assert!(text.contains("USD"), "{text}");
    assert!(text.contains("Keep source"), "{text}");
    assert!(text.contains("Keep destination"), "{text}");
    assert!(text.contains("Combine as"), "{text}");

    // No commit control is offered until every overlapping month is resolved.
    assert!(!text.contains("This merge cannot be undone."), "{text}");
    assert!(send(&handle, conflict.instance, tap("merge:yes")).is_empty());

    // Canceling this confirmation is also read-only.
    let cancelled = send(&handle, conflict.instance, tap("back")).remove(0);
    let picker_text = snapshot::render(cancelled.room.as_ref().unwrap());
    assert!(picker_text.contains("Groceries"), "{picker_text}");
    assert!(picker_text.contains("Dining"), "{picker_text}");
    assert_eq!(
        budget_rows(&handle),
        budgets_before,
        "Cancel must not write budgets"
    );
    let conflict = send(
        &handle,
        cancelled.instance,
        tap(&format!("merge/{CAT_DINING_ID}")),
    )
    .remove(0);
    let conflict_text = snapshot::render(conflict.room.as_ref().unwrap());
    assert!(conflict_text.contains("$400.00"), "{conflict_text}");
    assert!(conflict_text.contains("$220.00"), "{conflict_text}");

    let keep_source = send(
        &handle,
        conflict.instance,
        option_change("budget/2026-11/choice", 1, "source"),
    )
    .remove(0);
    let keep_source_text = snapshot::render(keep_source.room.as_ref().unwrap());
    assert!(
        keep_source_text.contains("This merge cannot be undone."),
        "{keep_source_text}"
    );
    assert!(
        !keep_source_text.contains("budget/2026-11/carry"),
        "{keep_source_text}"
    );
    let picker = send(&handle, keep_source.instance, tap("back")).remove(0);
    let conflict = send(
        &handle,
        picker.instance,
        tap(&format!("merge/{CAT_DINING_ID}")),
    )
    .remove(0);
    let keep_destination = send(
        &handle,
        conflict.instance,
        option_change("budget/2026-11/choice", 1, "destination"),
    )
    .remove(0);
    let keep_destination_text = snapshot::render(keep_destination.room.as_ref().unwrap());
    assert!(
        keep_destination_text.contains("This merge cannot be undone."),
        "{keep_destination_text}"
    );
    assert!(
        !keep_destination_text.contains("budget/2026-11/carry"),
        "{keep_destination_text}"
    );
    let picker = send(&handle, keep_destination.instance, tap("back")).remove(0);
    let conflict = send(
        &handle,
        picker.instance,
        tap(&format!("merge/{CAT_DINING_ID}")),
    )
    .remove(0);

    let selected = send(
        &handle,
        conflict.instance,
        option_change("budget/2026-11/choice", 1, "combine"),
    )
    .remove(0);
    let selected_text = snapshot::render(selected.room.as_ref().unwrap());
    assert!(selected_text.contains("Carry forward"), "{selected_text}");
    let carried = send(
        &handle,
        selected.instance,
        option_change("budget/2026-11/carry", 1, "on"),
    )
    .remove(0);
    let resolved_text = snapshot::render(carried.room.as_ref().unwrap());
    assert!(
        resolved_text.contains("This merge cannot be undone."),
        "{resolved_text}"
    );
    let merged = send(&handle, carried.instance, tap("confirm/yes")).remove(0);
    let merged_room = merged.room.as_ref().unwrap();
    let status = merged_room.status_line.as_ref().expect("merge status");
    assert!(status.action_selector_id.is_empty(), "{merged_room:#?}");
    assert_eq!(status.sentence, "Done");
    let merged_text = snapshot::render(merged_room);
    assert!(
        !merged_text.contains(&format!("cat/{CAT_GROCERIES_ID}")),
        "source category remains visible: {merged_text}"
    );
    let budgets = open(&handle, "money/budgets", "home", true);
    let budgets_text = snapshot::render(budgets.room.as_ref().unwrap());
    assert!(budgets_text.contains("Dining"), "{budgets_text}");
    assert!(budgets_text.contains("$620.00"), "{budgets_text}");
    assert!(budgets_text.contains("Carry over"), "{budgets_text}");
}

#[test]
fn moving_a_transaction_to_the_trash_from_its_page_returns_to_the_list_with_undo() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);
    let activity = open(&handle, "money", "home", true);
    let detail = open(
        &handle,
        &format!("money/txn/{TXN_GROCERY_ID}"),
        "home",
        false,
    );
    let shown = send(&handle, detail.instance, tap("footer/trash"))
        .pop()
        .expect("the trash shows a page");
    assert_eq!(shown.instance, activity.instance, "the list is shown again");
    let status = shown
        .room
        .as_ref()
        .and_then(|room| room.status_line.as_ref())
        .expect("a status line");
    assert!(!status.refused);
    assert_eq!(status.action_label, "Undo");
    assert!(
        !snapshot::render(&{
            let mut room = shown.room.clone().unwrap();
            room.status_line = None;
            room
        })
        .contains("Market Fresh")
    );
}

#[test]
fn a_version_opens_read_only_and_only_restore_this_version_restores_it() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);
    let before = txn_row(&handle, TXN_GROCERY_ID).title;
    cmd(
        &handle,
        "entity.retitle",
        serde_json::json!({ "id": TXN_GROCERY_ID, "title": "Corner shop" }),
        "retitle-grocery",
    );
    let list = open(
        &handle,
        &format!("money/txn/{TXN_GROCERY_ID}/versions"),
        "home",
        false,
    );
    let listed = snapshot::render(list.room.as_ref().unwrap());
    assert!(listed.contains("Current"), "{listed}");
    assert!(!listed.contains("member"), "{listed}");

    let preview = send(&handle, list.instance, tap("version/1")).remove(0);
    let room = preview.room.as_ref().unwrap();
    assert_eq!(room.key, format!("money/txn/{TXN_GROCERY_ID}/versions/1"));
    let shown = snapshot::render(room);
    assert!(shown.contains(&before), "{shown}");
    assert!(shown.contains("Restore this version"), "{shown}");
    assert_eq!(
        txn_row(&handle, TXN_GROCERY_ID).title,
        "Corner shop",
        "a tap restores nothing"
    );

    let restored = send(&handle, preview.instance, tap("version/restore"))
        .pop()
        .expect("the list again");
    assert_eq!(restored.instance, list.instance);
    assert_eq!(txn_row(&handle, TXN_GROCERY_ID).title, before);
}

#[test]
fn a_budget_row_tap_opens_the_budget_and_leaves_carry_over_alone() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);
    let before = budget_rows(&handle);
    assert!(before.iter().all(|row| row.carry), "seeded with carry on");

    let budgets = open(&handle, "money/budgets", "home", true);
    let shown = send(
        &handle,
        budgets.instance,
        tap(&format!("budget/{CAT_GROCERIES_ID}")),
    )
    .remove(0);

    assert_eq!(budget_rows(&handle), before, "a row tap must not write");
    let text = snapshot::render(shown.room.as_ref().unwrap());
    assert!(
        text.contains("money #field/amount \"Amount\" \"$400.00\""),
        "the tapped budget opens in the form: {text}"
    );
    assert!(
        text.contains("toggle #field/carry \"Carry over\" on"),
        "{text}"
    );
}

#[test]
fn txn_form_and_detail_surface_check_number_and_value_date() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed_money(&handle);

    let new_form = open(&handle, "money/new", "money", false);
    let drawn = snapshot::render(new_form.room.as_ref().unwrap());
    assert!(drawn.contains("#field/check_number"), "{drawn}");
    assert!(drawn.contains("#field/value_date"), "{drawn}");

    send(&handle, new_form.instance, int_change("field/amount", 1, 5000));
    send(
        &handle,
        new_form.instance,
        text_change("field/title", 2, "City Water"),
    );
    send(
        &handle,
        new_form.instance,
        text_change("field/check_number", 3, "1042"),
    );
    send(
        &handle,
        new_form.instance,
        wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: "field/value_date".to_owned(),
            seq: 4,
            value: Some(wire::room_change::Value::Moment("2026-11-28".to_owned())),
        }),
    );
    let saved = send(&handle, new_form.instance, tap("form/save"));
    let _ = saved;

    let created = Reader::open(handle.path())
        .unwrap()
        .run(
            &money_reads::TXN_BY_ACCOUNT,
            &Args::new().text("account", CHECKING_ID),
        )
        .unwrap()
        .rows
        .into_iter()
        .find(|row| row.title == "City Water")
        .expect("saved transaction");
    let detail = open(
        &handle,
        &format!("money/txn/{}", created.id),
        "money",
        false,
    );
    let detail_text = snapshot::render(detail.room.as_ref().unwrap());
    assert!(
        detail_text.contains("fact \"Check number\" \"1042\""),
        "{detail_text}"
    );
    assert!(
        detail_text.contains("fact \"Value date\" \"Sat 28 Nov\"")
            || detail_text.contains("fact \"Value date\" \"28 Nov\""),
        "{detail_text}"
    );

    let edit = open(
        &handle,
        &format!("money/txn/{TXN_GROCERY_ID}/edit"),
        "money",
        false,
    );
    send(
        &handle,
        edit.instance,
        text_change("field/check_number", 1, "999"),
    );
    send(&handle, edit.instance, tap("form/save"));
    assert_eq!(
        txn_row(&handle, TXN_GROCERY_ID).check_number.as_deref(),
        Some("999")
    );
}
