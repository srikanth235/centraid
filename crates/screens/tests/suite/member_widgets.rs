use super::promise_support::{call, command, phone};
use centraid_api_proto::core_v1::{self as wire, member_widget_request::Operation};
use centraid_core::Handle;
use serde_json::{Value, json};

fn request(h: &Handle, op: Operation) -> wire::MemberWidgetResult {
    call(
        h,
        wire::room_request::Kind::MemberWidgets(wire::MemberWidgetRequest {
            owner_vault_id: h.device_vault_id(),
            time_zone: "UTC".into(),
            operation: Some(op),
        }),
    )
    .member_widgets
    .expect("member widgets")
}

fn place(h: &Handle, ids: &[&str]) -> Vec<wire::MemberWidgetCard> {
    request(
        h,
        Operation::Replace(wire::MemberWidgetPlacements {
            ids: ids.iter().copied().map(String::from).collect(),
        }),
    )
    .snapshot
    .unwrap()
    .cards
}

fn tap(h: &Handle, id: &str, token: &str) -> wire::MemberWidgetResult {
    request(
        h,
        Operation::Tap(wire::MemberWidgetTap {
            id: id.into(),
            token: token.into(),
        }),
    )
}

fn create(h: &Handle, title: &str, part: Value) -> String {
    command(
        h,
        "vault.widget_create",
        json!({"title":title,"recipe":{"layout":"single","size":"small","parts":[part]}}),
        title,
    )["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn count(h: &Handle, sql: &str) -> i64 {
    h.with_vault(|v| Ok(v.read(|db| Ok(db.query_row(sql, [], |r| r.get(0))?))?))
        .unwrap()
}

#[test]
fn glass_is_once_even_when_delivered_again_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "widget-glass");
    let id = create(
        &h,
        "Water",
        json!({"source":"water","style":"number","button":"glass"}),
    );
    let _other = create(&h, "Never placed", json!({"source":"events","style":"row"}));
    let cards = place(&h, &[&id, &id]);
    assert_eq!(cards.len(), 1);
    let button = cards[0].lines[0].button.as_ref().unwrap();
    let result = tap(&h, &id, &button.token);
    assert!(result.committed, "{result:?}");
    assert!(result.snapshot.unwrap().cards[0].spoken.contains("0.25"));
    assert!(!tap(&h, &id, &button.token).committed);
    assert_eq!(
        count(&h, "SELECT count(*) FROM reading WHERE metric='water_ml'"),
        1
    );
    drop(h);
    let h = super::promise_support::bare_phone(dir.path(), "widget-reopen");
    centraid_screens::attach(&h);
    assert!(!tap(&h, &id, &button.token).committed);
    assert_eq!(
        count(&h, "SELECT count(*) FROM reading WHERE metric='water_ml'"),
        1
    );
    assert!(place(&h, &[]).is_empty());
    assert!(h.device().unwrap().get("widget.member").unwrap().is_none());
    assert!(
        tap(&h, &id, &button.token)
            .snapshot
            .unwrap()
            .cards
            .is_empty()
    );
}

#[test]
fn tick_replaces_the_row_and_quick_add_opens_the_right_list() {
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "widget-row");
    let list = command(
        &h,
        "container.create",
        json!({"kind":"task_list","title":"Errands"}),
        "list",
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    for text in ["Buy apples", "Get tea", "Pick up bread"] {
        command(&h, "task.add", json!({"title":text,"parent_id":list}), text);
    }
    let id = create(
        &h,
        "Errands",
        json!({"source":"list","item_id":list,"style":"list","button":"add","order":"name"}),
    );
    let cards = place(&h, &[&id]);
    let quick = tap(&h, &id, &cards[0].button.as_ref().unwrap().token);
    assert_eq!(quick.open_room, format!("reminders/list/{list}/new"));
    assert!(!quick.committed);
    let button = &cards[0].lines[0].button.as_ref().unwrap().token;
    let result = tap(&h, &id, button);
    assert!(result.committed, "{result:?}");
    let snapshot = result.snapshot.unwrap();
    assert!(!snapshot.cards[0].spoken.contains("Buy apples"));
    assert!(snapshot.cards[0].spoken.contains("Pick up bread"));
    assert!(!tap(&h, &id, button).committed);
    assert_eq!(
        count(&h, "SELECT count(*) FROM task WHERE status='open'"),
        2
    );
    command(&h, "entity.trash", json!({"id":list}), "trash");
    let gone = request(&h, Operation::Refresh(true)).snapshot.unwrap();
    assert!(!gone.cards[0].spoken.contains("Get tea"));
    assert_eq!(
        tap(&h, &id, &gone.cards[0].lines[0].open_token).open_room,
        format!("settings/widgets/edit/{id}")
    );
    command(&h, "entity.trash", json!({"id":id}), "gone");
    assert!(
        request(&h, Operation::Refresh(true))
            .snapshot
            .unwrap()
            .cards
            .is_empty()
    );
}

#[test]
fn taken_marks_one_named_dose_and_a_forged_or_stale_token_cannot_act() {
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "widget-medicine");
    for name in ["First", "Second"] {
        let med = h.with_vault(|v| Ok(v.ids().next())).unwrap();
        command(
            &h,
            "medicine.add",
            json!({"id":med,"name":name,"plan":{"dose":"one","starts_on":"2025-01-01","times":["00:00"],"rule":"FREQ=DAILY"}}),
            name,
        );
    }
    let id = create(
        &h,
        "Medicines",
        json!({"source":"medicines","style":"row","button":"taken"}),
    );
    let cards = place(&h, &[&id]);
    let token = &cards[0].lines[0].button.as_ref().unwrap().token;
    let stale = tap(&h, &id, "anything");
    assert!(!stale.committed);
    assert!(stale.snapshot.unwrap().cards[0].spoken.contains("First"));
    let result = tap(&h, &id, token);
    assert!(result.committed, "{result:?}");
    assert!(result.snapshot.unwrap().cards[0].spoken.contains("Second"));
    assert!(!tap(&h, &id, token).committed);
    assert_eq!(count(&h, "SELECT count(*) FROM medicine_dose"), 1);
}

#[test]
fn failed_write_returns_the_original_row_and_the_button_can_retry() {
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "widget-refused");
    let id = create(
        &h,
        "Water",
        json!({"source":"water","style":"number","button":"glass"}),
    );
    let fail = |sql: &str| {
        h.with_vault(|v| {
            v.commit(|tx| {
                tx.connection().execute_batch(sql)?;
                Ok(())
            })?;
            Ok(())
        })
        .unwrap()
    };
    fail(
        "CREATE TEMP TRIGGER refuse_drink BEFORE INSERT ON reading BEGIN SELECT RAISE(ABORT,'Full'); END;",
    );
    let cards = place(&h, &[&id]);
    let token = &cards[0].lines[0].button.as_ref().unwrap().token;
    let answer = tap(&h, &id, token);
    assert!(!answer.committed);
    assert!(!answer.message.is_empty());
    assert_eq!(answer.snapshot.unwrap().cards[0].spoken, cards[0].spoken);
    assert_eq!(
        count(&h, "SELECT count(*) FROM reading WHERE metric='water_ml'"),
        0
    );
    fail("DROP TRIGGER refuse_drink;");
    let fresh = place(&h, &[&id]);
    assert!(tap(&h, &id, &fresh[0].lines[0].button.as_ref().unwrap().token).committed);
}

#[test]
fn trash_refreshes_the_device_copy_and_wrong_vault_cannot_request_it() {
    use base64::Engine as _;
    use prost::Message;
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "widget-trash");
    let note = command(
        &h,
        "note.create",
        json!({"title":"Sensitive","body":"Offline payload"}),
        "note",
    );
    let id = create(
        &h,
        "Sensitive",
        json!({"source":"note","style":"text","item_id":note["id"]}),
    );
    let cards = place(&h, &[&id]);
    assert!(cards[0].spoken.contains("Offline payload"));
    let query = wire::Request {
        kind: Some(wire::request::Kind::Room(wire::RoomRequest {
            kind: Some(wire::room_request::Kind::MemberWidgets(
                wire::MemberWidgetRequest {
                    owner_vault_id: "someone else".into(),
                    time_zone: "UTC".into(),
                    operation: Some(Operation::Refresh(true)),
                },
            )),
        })),
    };
    assert!(h.call(&query).is_err());
    command(&h, "entity.trash", json!({"id":note["id"]}), "trash");
    while h.next_event(std::time::Duration::ZERO).unwrap().is_some() {}
    let raw = h.device().unwrap().get("widget.member").unwrap().unwrap();
    let payload = serde_json::from_str::<Value>(&raw).unwrap();
    let data = base64::engine::general_purpose::STANDARD
        .decode(payload["snapshot"].as_str().unwrap())
        .unwrap();
    let snapshot = wire::MemberWidgetSnapshot::decode(data.as_slice()).unwrap();
    assert_eq!(snapshot.cards[0].lines[0].text, "This item was deleted.");
    assert!(!snapshot.cards[0].spoken.contains("Sensitive"));
}
