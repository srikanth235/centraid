//! Money's Activity, Accounts, Categories and Transaction rooms as their boards draw them (#1214).

use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_domain::apps::people;
use centraid_domain::read::{Args, Reader};
use centraid_screens::room::snapshot;
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::json;

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_795_687_200_000;

const HDFC: &str = "01900000-0000-7000-8000-000000000101";
const AMEX: &str = "01900000-0000-7000-8000-000000000102";
const WISE: &str = "01900000-0000-7000-8000-000000000103";
const OLD: &str = "01900000-0000-7000-8000-000000000104";
const GROCERY: &str = "01900000-0000-7000-8000-000000000301";
const SALARY: &str = "01900000-0000-7000-8000-000000000302";
const UNSORTED: &str = "01900000-0000-7000-8000-000000000303";
const OWN_CAT: &str = "01900000-0000-7000-8000-000000000201";
const PERSON: &str = "01900000-0000-7000-8000-000000000501";

fn phone(dir: &std::path::Path) -> Handle {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("the vector parses")
        .seed();
    let handle = Core::open(
        CoreConfig::new(dir.join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new("money-boards")),
            ),
    )
    .expect("the core opens");
    handle
        .open_own_bytes(dir.join("bytes"))
        .expect("blob store opens");
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("it founds");
    centraid_screens::attach(&handle);
    handle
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
        wire::response::Kind::Room(resp) => resp.shown,
        other => panic!("not a room response: {other:?}"),
    }
}

fn open(handle: &Handle, key: &str) -> wire::RoomShown {
    room_call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: "home".to_owned(),
            root: true,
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

fn cmd(handle: &Handle, name: &str, input: serde_json::Value, key: &str) {
    let outcome = handle.command(name, &input, key).expect("command runs");
    assert_eq!(
        outcome.status,
        centraid_vault::CommandStatus::Executed,
        "{name}: {:?}",
        outcome.reason
    );
}

fn text(shown: &wire::RoomShown) -> String {
    snapshot::render(shown.room.as_ref().expect("a room"))
}

fn line_with<'a>(text: &'a str, needle: &str) -> &'a str {
    text.lines()
        .find(|line| line.contains(needle))
        .unwrap_or_else(|| panic!("no line with {needle:?} in\n{text}"))
}

fn account(handle: &Handle, id: &str, title: &str, kind: &str, currency: &str, on_budget: bool) {
    cmd(
        handle,
        "account.add",
        json!({
            "id": id,
            "title": title,
            "type": kind,
            "currency": currency,
            "opening_minor": 100_000,
            "opening_on": "2026-01-01",
            "on_budget": on_budget
        }),
        &format!("seed-{id}"),
    );
}

fn seed(handle: &Handle) {
    account(handle, HDFC, "HDFC Savings", "savings", "INR", true);
    account(handle, AMEX, "Amex Gold", "credit_card", "INR", true);
    account(handle, WISE, "Wise USD", "checking", "USD", false);
    account(handle, OLD, "Old SBI Salary", "savings", "INR", false);
    cmd(
        handle,
        "flag.set",
        json!({ "flag": "archived", "ids": [OLD] }),
        "seed-old-closed",
    );
    cmd(
        handle,
        "category.add",
        json!({ "id": OWN_CAT, "title": "Gifts" }),
        "seed-own-cat",
    );
    cmd(
        handle,
        "txn.add",
        json!({
            "id": GROCERY,
            "account_id": HDFC,
            "posted_on": "2026-11-24",
            "amount_minor": -184_000,
            "title": "Nature's Basket",
            "category_id": "category:food.groceries"
        }),
        "seed-grocery",
    );
    cmd(
        handle,
        "txn.add",
        json!({
            "id": SALARY,
            "account_id": HDFC,
            "posted_on": "2026-11-23",
            "amount_minor": 14_200_000,
            "title": "Salary",
            "category_id": "category:income.pay"
        }),
        "seed-salary",
    );
    cmd(
        handle,
        "txn.add",
        json!({
            "id": UNSORTED,
            "account_id": AMEX,
            "posted_on": "2026-11-22",
            "amount_minor": -59_900,
            "title": "AMZN Mktp IN*2K4"
        }),
        "seed-unsorted",
    );
}

#[test]
fn activity_rows_wear_category_icons_and_money_in_is_signed() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed(&handle);

    let activity = text(&open(&handle, "money"));
    let grocery = line_with(&activity, &format!("#row/{GROCERY} "));
    assert!(grocery.contains("mark=glyph:Cart"), "{grocery}");
    let salary = line_with(&activity, &format!("#row/{SALARY} "));
    assert!(salary.contains("mark=glyph:ArrowUp"), "{salary}");
    assert!(salary.contains("trailing=\"+₹1,42,000\""), "{salary}");
    let unsorted = line_with(&activity, &format!("#row/{UNSORTED} "));
    assert!(unsorted.contains("mark=initials:A"), "{unsorted}");
}

#[test]
fn accounts_show_net_worth_budget_groups_and_statement_lines() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed(&handle);
    // HDFC: 1,000 opening + 1,42,000 - 1,840 = 1,41,160 on 24 Nov.
    cmd(
        &handle,
        "checkpoint.record",
        json!({ "account_id": HDFC, "day": "2026-11-25", "balance_minor": 14_116_000 }),
        "cp-hdfc",
    );
    cmd(
        &handle,
        "checkpoint.record",
        json!({ "account_id": AMEX, "day": "2026-11-25", "balance_minor": 72_100 }),
        "cp-amex",
    );

    let accounts = text(&open(&handle, "money/accounts"));
    assert!(accounts.contains("\"Net worth\""), "{accounts}");
    assert!(
        accounts.contains("Each currency stands alone. Nothing is converted."),
        "{accounts}"
    );
    let on = accounts.find("\"On budget\"").expect("On budget");
    let off = accounts.find("\"Off budget\"").expect("Off budget");
    assert!(on < off);
    let hdfc = line_with(&accounts, &format!("#account/{HDFC} "));
    assert!(hdfc.contains("Matches 25 Nov statement"), "{hdfc}");
    let amex = line_with(&accounts, &format!("#account/{AMEX} "));
    assert!(amex.contains("Off from the 25 Nov statement"), "{amex}");
    assert!(amex.contains("Credit card · INR"), "{amex}");
    let wise = line_with(&accounts, &format!("#account/{WISE} "));
    assert!(wise.contains("No statement balance yet"), "{wise}");
    let old = line_with(&accounts, &format!("#account/{OLD} "));
    assert!(old.contains("Savings · INR · closed"), "{old}");
    assert!(accounts[off..].contains(&format!("#account/{OLD} ")));
    assert!(!accounts.contains("\"Active\""), "{accounts}");
}

#[test]
fn categories_group_under_their_parent_and_add_from_the_header() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed(&handle);

    let shown = open(&handle, "money/categories");
    let categories = text(&shown);
    let food = categories.find("\"Food\"").expect("a Food group");
    let groceries = categories
        .find("#cat/category:food.groceries ")
        .expect("Groceries");
    let no_group = categories.find("\"No group\"").expect("No group");
    assert!(food < groceries && groceries < no_group, "{categories}");
    assert!(categories[no_group..].contains(&format!("#cat/{OWN_CAT} ")));
    assert!(!categories.contains("#cat/category:food "), "{categories}");
    assert!(categories.contains("key add"), "{categories}");
    assert!(!categories.contains("#field/name"), "{categories}");

    let adding = send(&handle, shown.instance, tap("key/add")).remove(0);
    assert!(text(&adding).contains("#field/name"));
}

#[test]
fn transaction_detail_reads_like_its_board() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed(&handle);
    cmd(
        &handle,
        "follow.statement",
        json!({
            "origin": { "ref": AMEX, "label": "Amex Gold", "fills": AMEX },
            "records": [{
                "external_id": "stmt:coffee",
                "fields": {
                    "title": "Third Wave Coffee",
                    "posted_on": "2026-11-04",
                    "amount_minor": -61_000,
                    "line": { "description": "THIRD WAVE COFFEE BLR 4412", "imported_from": "ofx" }
                }
            }]
        }),
        "seed-stmt",
    );
    let activity = text(&open(&handle, "money"));
    let id = line_with(&activity, "Third Wave Coffee")
        .split("#row/")
        .nth(1)
        .and_then(|s| s.split_whitespace().next())
        .expect("a row id")
        .to_owned();

    let detail = text(&open(&handle, &format!("money/txn/{id}")));
    assert!(detail.contains("title=\"Third Wave Coffee\""), "{detail}");
    assert!(detail.contains("figure \"-₹610 Money out\""), "{detail}");
    assert!(
        detail.contains("fact \"Account\" \"Amex Gold\""),
        "{detail}"
    );
    assert!(detail.contains("fact \"Posted\" \"4 Nov\""), "{detail}");
    assert!(
        detail.contains("fact \"Bank wrote\" \"THIRD WAVE COFFEE BLR 4412\""),
        "{detail}"
    );
    assert!(!detail.contains("fact \"Status\""), "{detail}");
    assert!(
        detail.contains("fact \"Bank wrote\" \"THIRD WAVE COFFEE BLR 4412\" kind=mono"),
        "{detail}"
    );
    assert!(detail.contains("actions stacked"), "{detail}");
    for item in [
        "Set a category",
        "Rename",
        "Set who it was with",
        "Share",
        "Move to trash",
    ] {
        assert!(
            detail.contains(&format!("pill \"{item}\"")),
            "{item}: {detail}"
        );
    }
}

#[test]
fn a_split_transaction_offers_no_one_tap_category() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed(&handle);
    let split = "01900000-0000-7000-8000-000000000304";
    cmd(
        &handle,
        "txn.add",
        json!({
            "id": split,
            "account_id": HDFC,
            "posted_on": "2026-11-20",
            "amount_minor": -6000,
            "title": "Corner Co-op",
            "splits": [
                { "category_id": "category:food.groceries", "amount_minor": -4000 },
                { "category_id": "category:food.dining", "amount_minor": -2000 }
            ]
        }),
        "seed-split",
    );
    let detail = text(&open(&handle, &format!("money/txn/{split}")));
    assert!(!detail.contains("item \"Set a category\""), "{detail}");
    assert!(detail.contains("item \"Edit\""), "{detail}");
}

#[test]
fn set_a_category_rename_and_set_who_write_through_their_sheets() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed(&handle);
    cmd(
        &handle,
        "person.save",
        json!({ "id": PERSON, "create": true, "title": "Rohan Mehta", "given": "Rohan", "contacts": [], "dates": [] }),
        "seed-person",
    );

    let sheet = open(&handle, &format!("money/txn/{UNSORTED}/category"));
    let words = text(&sheet);
    let no_cat = words.find("\"No category\"").expect("No category first");
    let food = words.find("\"Food\"").expect("a Food group");
    assert!(no_cat < food, "{words}");
    send(&handle, sheet.instance, tap("pick/category:food.groceries"));
    let activity = text(&open(&handle, "money"));
    let row = line_with(&activity, &format!("#row/{UNSORTED} "));
    assert!(row.contains("Groceries"), "{row}");

    let rename = open(&handle, &format!("money/txn/{UNSORTED}/rename"));
    send(
        &handle,
        rename.instance,
        text_change("field/title", 1, "Amazon"),
    );
    send(&handle, rename.instance, tap("form/save"));
    let detail = text(&open(&handle, &format!("money/txn/{UNSORTED}")));
    assert!(detail.contains("title=\"Amazon\""), "{detail}");

    let with = open(&handle, &format!("money/txn/{UNSORTED}/with"));
    assert!(text(&with).contains("Rohan Mehta"));
    send(&handle, with.instance, tap(&format!("pick/{PERSON}")));
    let paid = Reader::open(handle.path())
        .expect("reader")
        .run(&people::PAYMENTS, &Args::new().text("person", PERSON))
        .expect("payments read")
        .rows;
    assert!(paid.iter().any(|row| row.id == UNSORTED), "{paid:?}");
}

#[test]
fn the_header_plus_opens_new_transaction_with_import_statement_as_its_first_row() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    seed(&handle);

    let activity = open(&handle, "money");
    let shown = text(&activity);
    assert!(shown.contains("key add"), "{shown}");
    assert!(shown.contains("Add transaction"), "{shown}");

    let adding = send(&handle, activity.instance, tap("key/add")).remove(0);
    let form = text(&adding);
    assert!(form.contains("New transaction"), "{form}");
    let amount = form.find("#field/amount").expect("the amount field");
    assert!(
        form[..amount].contains("focused")
            || form[amount..]
                .lines()
                .next()
                .unwrap_or("")
                .contains("focused"),
        "{form}"
    );
    let import = form
        .find("Import statement")
        .expect("an Import statement row");
    assert!(import < amount, "Import statement comes first: {form}");
}
