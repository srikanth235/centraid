//! Shared text edits on an imported bank statement, a health record and a contact.
use centraid_api_proto::core_v1::{self as wire, RoomAutosavePhase as Phase, RoomShown};
use centraid_core::Handle;
use centraid_domain::apps::{entity, health, money, notes, people};
use centraid_domain::read::Args;
use serde_json::json;

use super::promise_support::{command, last, open, phone, read, send, tap, text_change};
use super::room_support::status_of;

fn transaction(h: &Handle) -> String {
    let account = command(
        h,
        "account.add",
        json!({"title":"Bank","type":"checking","currency":"USD"}),
        "checking",
    );
    let imported = command(
        h,
        "transaction.import",
        json!({
            "account_id":account["id"],
            "rows":[{
                "external_id":"csv:rent","source":"csv","description":"BANK RENT REF 092",
                "posted_on":"2026-03-05","value_date":"2026-03-03",
                "amount": "84.50", "flow": "out","check_number":"1042"
            }]
        }),
        "statement",
    );
    imported["created_ids"][0]
        .as_str()
        .expect("imported transaction")
        .to_owned()
}

fn rent_category(h: &Handle) -> String {
    command(h, "category.add", json!({"title":"Studio rent"}), "housing")["id"]
        .as_str()
        .expect("category")
        .to_owned()
}

fn split(h: &Handle, id: &str) {
    command(
        h,
        "transaction.split",
        json!({"id":id, "splits":[
            {"category_id":"category:food.groceries","amount": "60.00", "flow": "out","memo":"Food"},
            {"category_id":"category:health.care","amount": "24.50", "flow": "out","memo":"Supplies"}
        ]}),
        "split",
    );
}

fn workout(h: &Handle) -> String {
    command(
        h,
        "follow.health",
        json!({
            "origin":{"ref":"store:seed","label":"Health"},
            "records":[{"external_id":"store:run","fields":{
                "kind":"run","starts":"2026-11-26T14:00:00.000Z","ends":"2026-11-26T14:34:00.000Z",
                "moving_s":2040,"distance_m":5300.0
            }}],
        }),
        "provider",
    );
    read(h, &health::WORKOUTS, &Args::new()).remove(0).id
}

fn person(h: &Handle) -> String {
    let id = command(
        h,
        "person.add",
        json!({"title":"Ada Roy","given":"Ada","family":"Roy",
        "department":"Research","met":"Boston","cadence_days":14}),
        "person",
    )["id"]
        .as_str()
        .expect("person")
        .to_owned();
    command(
        h,
        "person.save_contact_point",
        json!({"id":id,"kind":"phone","value":"+44 20 7946 0000"}),
        "phone",
    );
    id
}

fn controls(page: &RoomShown) -> Vec<&wire::RoomInlineText> {
    let Some(wire::room::State::Ready(ready)) = &page.room.as_ref().expect("room").state else {
        panic!("expected details");
    };
    let mut edits = Vec::new();
    for block in &ready.blocks {
        match &block.kind {
            Some(wire::room_block::Kind::Facts(card)) => {
                edits.extend(card.facts.iter().filter_map(|f| f.edit.as_ref()));
            }
            Some(wire::room_block::Kind::Hero(hero)) => {
                assert!(hero.title_edit.is_none() && hero.body_edit.is_none());
            }
            _ => {}
        }
    }
    edits
}

fn edit<'a>(page: &'a RoomShown, key: &str) -> &'a wire::RoomInlineText {
    let prefix = format!("field/inline/{key}/");
    controls(page)
        .into_iter()
        .find(|e| {
            e.field
                .as_ref()
                .expect("field")
                .selector_id
                .starts_with(&prefix)
        })
        .expect("inline field")
}

fn words<'a>(page: &'a RoomShown, key: &str) -> &'a wire::RoomText {
    let Some(wire::room_field::Input::Text(text)) =
        &edit(page, key).field.as_ref().expect("field").input
    else {
        panic!("expected text")
    };
    text
}

fn typed(h: &Handle, page: &RoomShown, key: &str, text: &str) -> RoomShown {
    let field = edit(page, key).field.as_ref().expect("field");
    last(send(
        h,
        page,
        text_change(&field.selector_id, words(page, key).accepted_seq + 1, text),
    ))
}

fn finished(h: &Handle, page: &RoomShown, key: &str) -> RoomShown {
    last(send(h, page, tap(&edit(page, key).finish_selector_id)))
}

fn autosave(h: &Handle, page: &RoomShown, key: &str) -> RoomShown {
    let saved = last(send(h, page, tap(&edit(page, key).autosave_selector_id)));
    assert_eq!(
        edit(&saved, key).autosave.as_ref().expect("status").phase,
        Phase::Saved as i32
    );
    saved
}

fn check_prose(h: &Handle, route: &str, id: &str, key: &str, verify: impl Fn(Option<String>)) {
    let note = command(
        h,
        "note.add",
        json!({"title":"Receipt","body":"Archive"}),
        "note",
    )["id"]
        .as_str()
        .expect("note")
        .to_owned();
    let args = Args::new().text("id", id);
    let page = open(h, route);
    assert_eq!(controls(&page).len(), 1);
    assert!(words(&page, key).value.is_empty());
    assert!(
        !edit(&page, key)
            .field
            .as_ref()
            .expect("field")
            .hint
            .is_empty()
    );
    let entered = typed(h, &page, key, "Keep @Rec");
    let selector = format!("mention:inline/{key}/{note}");
    let picked = last(send(h, &entered, tap(&selector)));
    assert_eq!(words(&picked, key).value, "Keep [[Receipt]]");
    verify(None);
    let saved = autosave(h, &picked, key);
    verify(Some("Keep [[Receipt]]".into()));
    assert_eq!(
        read(h, &notes::MENTIONS, &args)[0].to_id.as_ref(),
        Some(&note)
    );
    let more = typed(h, &saved, key, "Keep [[Receipt]]\nSecond line");
    let closed = finished(h, &more, key);
    verify(Some("Keep [[Receipt]]\nSecond line".into()));
    let cleared = typed(h, &closed, key, "");
    let saved = autosave(h, &cleared, key);
    verify(None);
    assert!(read(h, &notes::MENTIONS, &args).is_empty());
    let closed = finished(h, &saved, key);
    assert!(words(&closed, key).value.is_empty());
}

#[test]
fn editing_a_memo_never_changes_the_banks_words_or_the_amount() {
    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "memo");
    let id = transaction(&h);
    let args = Args::new().text("id", &id);
    split(&h, &id);
    let txn = Args::new().text("txn", &id);
    let before = read(&h, &money::TXN_BY_ID, &args).remove(0);
    let statement = read(&h, &money::TXN_SOURCES, &txn);
    assert!(!statement.is_empty());
    let splits = read(&h, &money::TXN_SPLITS, &txn);
    assert_eq!(splits.len(), 2);
    check_prose(&h, &format!("money/txn/{id}"), &id, "memo", |memo| {
        let mut expected = before.clone();
        expected.memo = memo;
        assert_eq!(read(&h, &money::TXN_BY_ID, &args)[0], expected);
        assert_eq!(read(&h, &money::TXN_SOURCES, &txn), statement);
        assert_eq!(read(&h, &money::TXN_SPLITS, &txn), splits);
    });
}

#[test]
fn editing_workout_notes_never_changes_the_providers_times_or_measurements() {
    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "workout-notes");
    let id = workout(&h);
    let args = Args::new().text("id", &id);
    let before = read(&h, &health::WORKOUT_BY_ID, &args).remove(0);
    check_prose(&h, &format!("health/workout/{id}"), &id, "notes", |notes| {
        let mut expected = before.clone();
        expected.notes = notes;
        assert_eq!(read(&h, &health::WORKOUT_BY_ID, &args)[0], expected);
    });
}

#[test]
fn profile_lines_commit_once_and_undo_without_changing_names_or_contact_methods() {
    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "profile-lines");
    let id = person(&h);
    let args = Args::new().text("id", &id);
    let points = Args::new().text("person", &id);
    let methods = read(&h, &people::CONTACT_POINTS, &points);
    assert_eq!(methods.len(), 1);
    let before = read(&h, &people::BY_ID, &args.clone().int("now", 0)).remove(0);
    let mut page = open(&h, &format!("person/{id}"));
    assert_eq!(controls(&page).len(), 4);
    for (key, new) in [
        ("nickname", "Ace"),
        ("role", "Designer"),
        ("org", "Workshop"),
    ] {
        let mut expected = before.clone();
        let target = match key {
            "nickname" => &mut expected.nickname,
            "role" => &mut expected.role,
            _ => &mut expected.org,
        };
        *target = Some(new.to_owned());
        let pending = typed(&h, &page, key, new);
        assert!(edit(&pending, key).autosave_selector_id.is_empty());
        assert_eq!(
            read(&h, &people::BY_ID, &args.clone().int("now", 0))[0],
            before
        );
        let saved = finished(&h, &pending, key);
        assert_eq!(
            read(&h, &people::BY_ID, &args.clone().int("now", 0))[0],
            expected
        );
        assert_eq!(
            status_of(&saved).expect("updated").action_selector_id,
            "status/undo"
        );
        let undone = last(send(&h, &saved, tap("status/undo")));
        assert_eq!(
            read(&h, &people::BY_ID, &args.clone().int("now", 0))[0],
            before
        );
        let reentered = typed(&h, &undone, key, new);
        let saved = finished(&h, &reentered, key);
        let clear = typed(&h, &saved, key, "  ");
        page = finished(&h, &clear, key);
        assert!(words(&page, key).value.is_empty());
        assert_eq!(
            read(&h, &people::BY_ID, &args.clone().int("now", 0))[0],
            before
        );
        assert_eq!(read(&h, &people::CONTACT_POINTS, &points), methods);
    }
    let note = "Coffee with @Ada\nMay";
    let draft = typed(&h, &page, "notes", note);
    let saved = autosave(&h, &draft, "notes");
    let mut expected = before.clone();
    expected.notes = Some(note.to_owned());
    assert_eq!(
        read(&h, &people::BY_ID, &args.clone().int("now", 0))[0],
        expected
    );
    let clear = typed(&h, &saved, "notes", "");
    finished(&h, &clear, "notes");
    assert_eq!(
        read(&h, &people::BY_ID, &args.clone().int("now", 0))[0],
        before
    );
    assert_eq!(read(&h, &people::CONTACT_POINTS, &points), methods);
}

#[test]
fn newer_words_are_never_overwritten_or_reported_as_saved() {
    for (route, action, key) in [
        ("person", "person.edit", "role"),
        ("person", "person.edit", "notes"),
        ("money/txn", "transaction.edit", "memo"),
        ("health/workout", "workout.edit", "notes"),
    ] {
        let dir = tempfile::tempdir().expect("dir");
        let h = phone(dir.path(), "stale");
        let id = match action {
            "transaction.edit" => transaction(&h),
            "workout.edit" => workout(&h),
            _ => person(&h),
        };
        let args = Args::new().text("id", &id);
        let page = open(&h, &format!("{route}/{id}"));
        let draft = typed(&h, &page, key, "Mine");
        command(&h, action, json!({"id":id,(key):"Newer"}), "updated");
        let revision = read(&h, &entity::REVISION_HEAD, &args)[0].seq;
        let refused = finished(&h, &draft, key);
        let status = edit(&refused, key).autosave.as_ref().expect("retry");
        assert_eq!(status.phase, Phase::Refused as i32);
        let retry = last(send(&h, &refused, tap(&status.reload_selector_id)));
        assert!(status_of(&retry).expect("refused").refused);
        assert_eq!(
            edit(&retry, key).autosave.as_ref().expect("status").phase,
            Phase::Refused as i32
        );
        assert_eq!(words(&retry, key).value, "Mine");
        assert_eq!(read(&h, &entity::REVISION_HEAD, &args)[0].seq, revision);
        let stored = match action {
            "transaction.edit" => read(&h, &money::TXN_BY_ID, &args).remove(0).memo,
            "workout.edit" => read(&h, &health::WORKOUT_BY_ID, &args).remove(0).notes,
            _ if key == "role" => {
                read(&h, &people::BY_ID, &args.clone().int("now", 0))
                    .remove(0)
                    .role
            }
            _ => {
                read(&h, &people::BY_ID, &args.clone().int("now", 0))
                    .remove(0)
                    .notes
            }
        };
        assert_eq!(stored.as_deref(), Some("Newer"));
    }
}

#[test]
fn choosing_a_category_after_a_memo_flush_undoes_only_the_category() {
    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "memo-category");
    let id = transaction(&h);
    let category = rent_category(&h);
    let pick = format!("pick/{category}");
    let args = Args::new().text("id", &id);
    let txn = Args::new().text("txn", &id);
    let before = read(&h, &money::TXN_SPLITS, &txn);
    let page = open(&h, &format!("money/txn/{id}"));
    let draft = typed(&h, &page, "memo", "March rent");
    let sheet = last(send(&h, &draft, tap("category/set")));
    let picked = last(send(&h, &sheet, tap(&pick)));
    assert_eq!(picked.instance, page.instance);
    assert_eq!(
        read(&h, &money::TXN_BY_ID, &args)[0].memo.as_deref(),
        Some("March rent")
    );
    assert_eq!(read(&h, &money::TXN_SPLITS, &txn)[0].category_id, category);
    assert_eq!(
        status_of(&picked)
            .expect("category updated")
            .action_selector_id,
        "status/undo"
    );
    last(send(&h, &picked, tap("status/undo")));
    assert_eq!(
        read(&h, &money::TXN_BY_ID, &args)[0].memo.as_deref(),
        Some("March rent")
    );
    assert_eq!(read(&h, &money::TXN_SPLITS, &txn), before);
}

#[test]
fn an_old_category_sheet_must_not_replace_new_splits() {
    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "split-category");
    let id = transaction(&h);
    let pick = format!("pick/{}", rent_category(&h));
    let txn = Args::new().text("txn", &id);
    let page = open(&h, &format!("money/txn/{id}"));
    let sheet = last(send(&h, &page, tap("category/set")));
    split(&h, &id);
    let expected = read(&h, &money::TXN_SPLITS, &txn);
    assert_eq!(expected.len(), 2);
    let answer = last(send(&h, &sheet, tap(&pick)));
    assert_eq!(read(&h, &money::TXN_SPLITS, &txn), expected);
    assert!(status_of(&answer).is_some_and(|s| s.refused));
    send(&h, &answer, tap("status/undo"));
    assert_eq!(read(&h, &money::TXN_SPLITS, &txn), expected);
}

#[test]
fn opening_the_full_form_or_going_back_saves_the_last_words_on_any_page() {
    for (route, key) in [
        ("person", "notes"),
        ("money/txn", "memo"),
        ("health/workout", "notes"),
    ] {
        let dir = tempfile::tempdir().expect("dir");
        let h = phone(dir.path(), "full-to-back");
        let id = match route {
            "person" => person(&h),
            "money/txn" => transaction(&h),
            _ => workout(&h),
        };
        let path = format!("{route}/{id}");
        let root = open(&h, "home");
        let page = super::promise_support::push(&h, &path);
        let draft = typed(&h, &page, key, "May appointment");
        let form = last(send(&h, &draft, tap("key/edit")));
        assert_eq!(super::room_support::key_of(&form), format!("{path}/edit"));
        let text = super::promise_support::rendered(&form);
        assert!(
            text.contains("May appointment"),
            "{route} missing notes on full form \n{text}"
        );
        let returned = last(send(&h, &form, tap("form/cancel")));
        assert_eq!(returned.instance, page.instance);
        assert_eq!(words(&returned, key).value, "May appointment");
        let more = typed(&h, &returned, key, "May appointment updated");
        let left = last(send(&h, &more, tap("back")));
        assert_eq!(left.instance, root.instance);
        let reopened = super::promise_support::push(&h, &path);
        assert_eq!(words(&reopened, key).value, "May appointment updated");
    }
}

#[test]
fn an_old_category_undo_cannot_replace_new_splits() {
    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "split-undo");
    let id = transaction(&h);
    let pick = format!("pick/{}", rent_category(&h));
    let txn = Args::new().text("txn", &id);
    let page = open(&h, &format!("money/txn/{id}"));
    let sheet = last(send(&h, &page, tap("category/set")));
    let picked = last(send(&h, &sheet, tap(&pick)));
    let undo = &status_of(&picked)
        .expect("category updated")
        .action_selector_id;
    assert_eq!(undo, "status/undo");
    split(&h, &id);
    let expected = read(&h, &money::TXN_SPLITS, &txn);
    assert_eq!(expected.len(), 2);
    let answer = last(send(&h, &picked, tap(undo)));
    assert_eq!(read(&h, &money::TXN_SPLITS, &txn), expected);
    assert!(status_of(&answer).is_some_and(|s| s.refused));
}

#[test]
fn a_stale_detail_cannot_replace_splits_created_before_the_category_picker_opens() {
    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "split-before-picker");
    let id = transaction(&h);
    let pick = format!("pick/{}", rent_category(&h));
    let txn = Args::new().text("txn", &id);
    let page = open(&h, &format!("money/txn/{id}"));
    split(&h, &id);
    let expected = read(&h, &money::TXN_SPLITS, &txn);
    assert_eq!(expected.len(), 2);
    if let Some(sheet) = send(&h, &page, tap("category/set")).shown.last() {
        send(&h, sheet, tap(&pick));
    }
    assert_eq!(read(&h, &money::TXN_SPLITS, &txn), expected);
}

fn same_payee_offer(h: &Handle) -> (String, String, RoomShown) {
    let id = transaction(h);
    let item = read(h, &money::TXN_BY_ID, &Args::new().text("id", &id)).remove(0);
    let other = command(
        h,
        "transaction.add",
        json!({
            "account_id":item.account_id,"title":item.title,
            "posted_on":"2026-04-04","amount": "84.50", "flow": "out"
        }),
        "other",
    );
    let other = other["id"].as_str().expect("another payment");
    let category = rent_category(h);
    let first = Args::new().text("txn", &id);
    let second = Args::new().text("txn", other);
    let page = open(h, &format!("money/txn/{id}"));
    let sheet = last(send(h, &page, tap("category/set")));
    let picked = last(send(h, &sheet, tap(&format!("pick/{category}"))));
    let offer = status_of(&picked).expect("same payee offer");
    assert!(offer.action_label.starts_with("Do the same"));
    let filed = read(h, &money::TXN_SPLITS, &first);
    assert_eq!(filed.len(), 1);
    assert_eq!(filed[0].category_id, category);
    assert!(read(h, &money::TXN_SPLITS, &second).is_empty());
    (id, other.to_owned(), picked)
}

#[test]
fn a_stale_same_payee_offer_preserves_the_first_filing_and_later_changes() {
    for case in [
        "split",
        "recategorized",
        "renamed",
        "trashed",
        "original edited",
    ] {
        let dir = tempfile::tempdir().expect("dir");
        let h = phone(dir.path(), "split-before-offer");
        let (id, other, picked) = same_payee_offer(&h);
        let other = other.as_str();
        let first = Args::new().text("txn", &id);
        let second = Args::new().text("txn", other);
        let offer = status_of(&picked).expect("offer");
        let filed = read(&h, &money::TXN_SPLITS, &first);
        match case {
            "split" => split(&h, other),
            "recategorized" => {
                command(
                    &h,
                    "transaction.categorize",
                    json!({"ids":[other],"category_id":"category:food.groceries"}),
                    case,
                );
            }
            "renamed" => {
                command(
                    &h,
                    "transaction.edit",
                    json!({"id":other,"title":"Another shop"}),
                    case,
                );
            }
            "trashed" => {
                command(&h, "entity.trash", json!({"ids":[other]}), case);
            }
            _ => {
                command(
                    &h,
                    "transaction.edit",
                    json!({"id":id,"memo":"Later memo"}),
                    case,
                );
            }
        }
        let detail = || read(&h, &money::TXN_BY_ID, &Args::new().text("id", &id));
        let original = detail();
        let expected = read(&h, &money::TXN_SPLITS, &second);
        let response = last(send(&h, &picked, tap(&offer.action_selector_id)));
        assert_eq!(read(&h, &money::TXN_SPLITS, &first), filed, "{case}");
        assert_eq!(detail(), original, "{case}");
        assert_eq!(read(&h, &money::TXN_SPLITS, &second), expected, "{case}");
        assert!(
            status_of(&response).is_some_and(|status| status.refused),
            "{case}"
        );
    }
}

#[test]
fn undoing_an_accepted_offer_never_reverses_just_one_payment() {
    for changed in ["neither", "peer", "first"] {
        let dir = tempfile::tempdir().expect("dir");
        let h = phone(dir.path(), "filing-undo");
        let (id, other, picked) = same_payee_offer(&h);
        let first = Args::new().text("txn", &id);
        let second = Args::new().text("txn", &other);
        let offer = status_of(&picked).expect("offer");
        let accepted = last(send(&h, &picked, tap(&offer.action_selector_id)));
        let undo = &status_of(&accepted).expect("accepted").action_selector_id;
        assert_eq!(undo, "status/undo");
        let before = read(&h, &money::TXN_SPLITS, &first);
        let peer = read(&h, &money::TXN_SPLITS, &second);
        assert_eq!(before[0].category_id, peer[0].category_id);
        if changed == "neither" {
            last(send(&h, &accepted, tap(undo)));
            assert!(read(&h, &money::TXN_SPLITS, &first).is_empty());
            assert!(read(&h, &money::TXN_SPLITS, &second).is_empty());
            continue;
        }
        let target = if changed == "first" { &id } else { &other };
        command(
            &h,
            "transaction.edit",
            json!({"id":target,"memo":"Later memo"}),
            "changed",
        );
        let result = last(send(&h, &accepted, tap(undo)));
        assert!(
            status_of(&result).is_some_and(|line| line.refused),
            "{changed}"
        );
        assert_eq!(read(&h, &money::TXN_SPLITS, &first), before, "{changed}");
        assert_eq!(read(&h, &money::TXN_SPLITS, &second), peer, "{changed}");
        assert_eq!(
            read(&h, &money::TXN_BY_ID, &Args::new().text("id", target))[0]
                .memo
                .as_deref(),
            Some("Later memo")
        );
    }
}
