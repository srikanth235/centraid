use centraid_api_proto::core_v1 as wire;
use centraid_core::handle::Handle;
use centraid_core::rooms::RoomCtx as _;
use centraid_vault::commands::locker::field_id_of;
use serde_json::{Value, json};
use wire::room_block::Kind;
use wire::shell_effect::Kind as Effect;

use super::locker_form::{add_field, added};
use super::room_support::{
    change_flag, change_moment, change_text, command, first, open, phone, tap, text,
};

const ITEM: &str = "019a1111-1111-7111-8111-111111111111";
const DIGITS: &str = "4000123412341234";

fn sealed(handle: &Handle, key: &str, value: &str) -> Value {
    let id = field_id_of(ITEM, key);
    let (value, key_id) = handle.locker_seal_field(&id, value).expect("seal");
    json!({ "field_id": id, "field_key": key, "value": value, "key_id": key_id })
}

fn add(handle: &Handle, item_type: &str, fields: Vec<Value>) {
    command(
        handle,
        "locker.add_item",
        json!({ "item_id": ITEM, "type": item_type, "title": "Made up", "fields": fields }),
        "add",
    );
}

fn page(handle: &Handle) -> wire::RoomShown {
    open(handle, &format!("locker/item/{ITEM}"), false)
}

fn cards(shown: &wire::RoomShown) -> Vec<wire::RoomFacts> {
    let Some(wire::room::State::Ready(ready)) = &shown.room.as_ref().expect("room").state else {
        panic!("not ready: {}", text(shown));
    };
    ready
        .blocks
        .iter()
        .filter_map(|block| match &block.kind {
            Some(Kind::Facts(facts)) => Some(facts.clone()),
            _ => None,
        })
        .collect()
}

fn fact(shown: &wire::RoomShown, label: &str) -> wire::RoomFact {
    cards(shown)
        .into_iter()
        .flat_map(|card| card.facts)
        .find(|fact| fact.label == label)
        .unwrap_or_else(|| panic!("no {label}: {}", text(shown)))
}

#[test]
fn an_address_opens_without_the_name_and_password_typed_into_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "locker-address");
    handle.locker_unlock().expect("unlock");
    for (at, (typed, opens)) in [
        ("example.com/login", Some("https://example.com/login")),
        (
            "https://ada:made-up@example.com/a?next=@home",
            Some("https://example.com/a?next=@home"),
        ),
        ("HTTP://example.com", Some("http://example.com")),
        ("ftp://example.com", None),
        ("javascript:alert(1)", None),
        ("https://ada@", None),
        ("two words.com", None),
    ]
    .into_iter()
    .enumerate()
    {
        let item = format!("019a1111-1111-7111-8111-1111111111{at:02}");
        command(
            &handle,
            "locker.add_item",
            json!({ "item_id": item, "type": "login", "title": "Made up",
                    "fields": [{ "field_key": "url", "value": typed }] }),
            &format!("add-{at}"),
        );
        let shown = open(&handle, &format!("locker/item/{item}"), false);
        let address = fact(&shown, "Address");
        assert_eq!(address.value, typed);
        assert_eq!(
            !address.open_selector_id.is_empty(),
            opens.is_some(),
            "{typed}"
        );
        if let Some(opens) = opens {
            let answer = tap(&handle, shown.instance, &address.open_selector_id);
            let Some(Effect::OpenUrl(url)) = &answer.effects[0].kind else {
                panic!("no address opened for {typed}");
            };
            assert_eq!(url.url, opens);
        }
    }
}

#[test]
fn a_card_groups_its_digits_when_shown_copies_them_plain_and_says_its_reminder() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "locker-card-page");
    handle.locker_unlock().expect("unlock");
    add(
        &handle,
        "card",
        vec![
            sealed(&handle, "card_number", DIGITS),
            json!({ "field_key": "expiry", "value": "2028-08" }),
        ],
    );
    let shown = page(&handle);
    let expiry = fact(&shown, "Expiry");
    assert_eq!((expiry.value.as_str(), expiry.note.as_str()), ("08/28", ""));
    let copied = |id: &str| {
        let answer = tap(&handle, shown.instance, id);
        let Some(Effect::ClipboardCopy(copy)) = &answer.effects[0].kind else {
            panic!("nothing was copied");
        };
        assert!(copy.sealed && copy.lease_s > 0);
        copy.text.clone()
    };
    assert_eq!(copied(&expiry.copy_selector_id), "08/28");

    let number = fact(&shown, "Card number");
    assert!(!text(&shown).contains("4000"));
    let revealed = first(tap(&handle, shown.instance, &number.reveal_selector_id));
    let number = fact(&revealed, "Card number");
    assert_eq!(number.value, "4000 1234 1234 1234");
    assert_eq!(copied(&number.copy_selector_id), DIGITS);

    command(
        &handle,
        "reminder.add",
        json!({ "entity_id": ITEM, "field_id": field_id_of(ITEM, "expiry"), "offset_min": 0 }),
        "remind",
    );
    assert_eq!(fact(&page(&handle), "Expiry").note, "Reminder on");
}

#[test]
fn an_added_field_stands_with_the_others_and_its_code_wears_its_own_name() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "locker-added-field");
    handle.locker_unlock().expect("unlock");
    add(
        &handle,
        "login",
        vec![
            json!({ "field_key": "username", "value": "ada" }),
            sealed(&handle, "notes", "made-up note"),
        ],
    );
    let field = |label: &str, kind: &str, value: &str| {
        let form = open(&handle, &format!("locker/item/{ITEM}/edit"), false);
        let again = add_field(&handle, &form, label, kind);
        let row = added(&again, label);
        let entry = format!("field/{row}/value");
        if kind == "date" {
            change_moment(&handle, form.instance, &entry, value);
            let id = row.strip_prefix("added/").expect("its id");
            change_flag(&handle, form.instance, &format!("field/remind:{id}"), true);
        } else {
            change_text(&handle, form.instance, &entry, value);
        }
        tap(&handle, form.instance, "form/save");
    };
    field("Support PIN", "sealed", "made-up-pin");
    field("Renews", "date", "2027-01-05");
    field("Backup code", "otp", "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ");

    let shown = page(&handle);
    let said = text(&shown);
    assert!(
        !said.contains("made-up-pin") && !said.contains("GEZD"),
        "{said}"
    );
    let mut labels: Vec<Vec<String>> = cards(&shown)
        .iter()
        .map(|card| card.facts.iter().map(|fact| fact.label.clone()).collect())
        .collect();
    labels[1][..2].sort_unstable();
    assert_eq!(
        labels[..2],
        [
            vec!["Username".to_owned()],
            vec![
                "Renews".to_owned(),
                "Support PIN".to_owned(),
                "Notes".to_owned()
            ]
        ]
    );
    assert_eq!(labels.last().expect("dates"), &["Added", "Changed"]);
    assert!(cards(&shown).iter().take(2).all(|card| !card.inline));
    assert_eq!(fact(&shown, "Renews").note, "Reminder on");
    assert!(said.contains("locker_code \"Backup code\""), "{said}");
}
