use centraid_api_proto::core_v1 as wire;
use centraid_core::handle::Handle;
use centraid_core::rooms::RoomCtx as _;
use centraid_domain::apps::locker as reads;
use centraid_domain::read::Args;
use centraid_vault::commands::locker::{ITEM_TYPES, field_id_of};
use serde_json::json;
use wire::room_block::Kind;
use wire::room_field::Input;

use super::room_support::{
    add_login, change_flag, change_moment, change_option, change_text, command, first, key_of,
    open, phone, reader, tap, text,
};

const ITEM: &str = "019a1111-1111-7111-8111-111111111111";
const SECRET: &str = "made-up-secret";
const SEED: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";

pub(super) fn form_of(shown: &wire::RoomShown) -> &wire::RoomForm {
    let Some(wire::room::State::Ready(ready)) = &shown.room.as_ref().expect("room").state else {
        panic!("not ready: {shown:?}");
    };
    ready
        .blocks
        .iter()
        .find_map(|block| match &block.kind {
            Some(Kind::Form(form)) => Some(form),
            _ => None,
        })
        .expect("a form")
}

pub(super) fn labels(shown: &wire::RoomShown) -> Vec<&str> {
    form_of(shown)
        .fields
        .iter()
        .map(|field| field.label.as_str())
        .collect()
}

pub(super) fn field<'a>(shown: &'a wire::RoomShown, selector: &str) -> &'a wire::RoomField {
    let form = form_of(shown);
    let rows = form.repeats.iter().flat_map(|repeat| &repeat.rows);
    form.fields
        .iter()
        .chain(rows.flat_map(|row| &row.fields))
        .find(|field| field.selector_id == selector)
        .unwrap_or_else(|| panic!("no {selector} in {}", text(shown)))
}

pub(super) fn secret<'a>(shown: &'a wire::RoomShown, selector: &str) -> &'a wire::RoomSecret {
    match &field(shown, selector).input {
        Some(Input::Secret(secret)) => secret,
        other => panic!("not a secret: {other:?}"),
    }
}

pub(super) fn added(shown: &wire::RoomShown, name: &str) -> String {
    form_of(shown)
        .repeats
        .iter()
        .flat_map(|repeat| &repeat.rows)
        .find(|row| matches!(&row.fields[0].input, Some(Input::Text(text)) if text.value == name))
        .unwrap_or_else(|| panic!("no {name} in {}", text(shown)))
        .selector_id
        .clone()
}

pub(super) fn add_field(
    handle: &Handle,
    form: &wire::RoomShown,
    name: &str,
    kind: &str,
) -> wire::RoomShown {
    let sheet = first(tap(handle, form.instance, "added/add"));
    assert_eq!(
        sheet.room.as_ref().unwrap().kind,
        wire::RoomKind::Sheet as i32
    );
    change_option(handle, sheet.instance, "field/kind", kind);
    change_text(handle, sheet.instance, "field/name", name);
    first(tap(handle, sheet.instance, "form/save"))
}

fn pick_type(handle: &Handle, form: &wire::RoomShown, code: &str) -> wire::RoomShown {
    let sheet = first(tap(handle, form.instance, "field/type"));
    first(tap(handle, sheet.instance, &format!("type/{code}")))
}

fn stored(handle: &Handle, item: &str) -> Vec<(String, String, Option<String>)> {
    reader(handle)
        .run(&reads::FIELDS_OF_ITEM, &Args::new().text("item_id", item))
        .expect("fields")
        .rows
        .into_iter()
        .map(|field| (field.label, field.kind, field.value_text))
        .collect()
}

pub(super) fn only_item(handle: &Handle) -> String {
    let args = Args::new().text("item_type", "").int("codes_only", 0);
    let rows = reader(handle)
        .run(&reads::ITEMS, &args)
        .expect("items")
        .rows;
    assert_eq!(rows.len(), 1);
    rows[0].id.clone()
}

pub(super) fn unlocked(dir: &std::path::Path, name: &str) -> Handle {
    let handle = phone(dir, name);
    handle.locker_unlock().expect("unlock");
    handle
}

#[test]
fn a_new_login_starts_short_and_keeps_the_rest_under_more() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = unlocked(dir.path(), "locker-new-login");
    let form = open(&handle, "locker/new", true);
    assert_eq!(
        labels(&form),
        [
            "Type",
            "Title",
            "Username",
            "Password",
            "Address",
            "Notes",
            "More details"
        ]
    );
    assert!(!text(&form).contains("Type to replace"), "{}", text(&form));
    let open_more = first(change_flag(&handle, form.instance, "field/more", true));
    assert_eq!(
        labels(&open_more)[7..],
        [
            "One-time code",
            "Recovery codes",
            "Website matching",
            "Ask before showing",
            "Tags",
            "Mark as compromised"
        ]
    );
}

#[test]
fn every_kind_of_item_is_offered_once_and_asks_only_for_its_own_fields() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = unlocked(dir.path(), "locker-kinds");
    let form = open(&handle, "locker/new", true);
    let sheet = first(tap(&handle, form.instance, "field/type"));
    let said = text(&sheet);
    for code in ITEM_TYPES {
        assert_eq!(said.matches(&format!("type/{code} ")).count(), 1, "{said}");
    }
    for (code, addressed) in [
        ("card", false),
        ("wifi", false),
        ("passport", false),
        ("membership", true),
    ] {
        let form = open(&handle, &format!("locker/new/{code}"), true);
        assert_eq!(labels(&form).contains(&"Address"), addressed, "{code}");
        let more = first(change_flag(&handle, form.instance, "field/more", true));
        assert!(!labels(&more).contains(&"Website matching"), "{code}");
    }
}

#[test]
fn a_kind_chosen_later_loses_nothing_that_was_typed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = unlocked(dir.path(), "locker-retype");
    open(&handle, "locker", true);
    let form = open(&handle, "locker/new", false);
    let same = pick_type(&handle, &form, "login");
    let Some(wire::room_form::Save::Explicit(save)) = &form_of(&same).save else {
        panic!("no save");
    };
    assert!(!save.dirty, "the kind it already had changes nothing");

    change_text(&handle, form.instance, "field/title", "Made up");
    change_text(&handle, form.instance, "field/username", "ada");
    change_text(&handle, form.instance, "field/password", SECRET);
    let card = pick_type(&handle, &form, "card");
    assert!(labels(&card).contains(&"Card number"));
    let username = added(&card, "Username");
    let password = added(&card, "Password");
    assert_eq!(text(&card).matches("\"ada\"").count(), 1);
    let given = secret(&card, &format!("field/{password}/value"));
    assert_eq!((given.value.as_str(), given.shown), (SECRET, false));
    change_text(&handle, form.instance, "field/expiry", "08/27");

    let login = pick_type(&handle, &form, "login");
    assert!(!text(&login).contains(&username));
    assert_eq!(secret(&login, "field/password").value, SECRET);
    added(&login, "Expiry");
    let saved = tap(&handle, form.instance, "form/save");
    assert!(!format!("{saved:?}").contains(SECRET));
    assert_eq!(
        stored(&handle, &only_item(&handle)),
        [
            (
                "Username".to_owned(),
                "text".to_owned(),
                Some("ada".to_owned())
            ),
            ("Password".to_owned(), "sealed".to_owned(), None),
            (
                "Expiry".to_owned(),
                "text".to_owned(),
                Some("08/27".to_owned())
            ),
        ]
    );
}

#[test]
fn added_fields_are_made_changed_and_removed_in_the_one_form() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = unlocked(dir.path(), "locker-added");
    add_login(
        &handle,
        ITEM,
        "GitHub",
        &field_id_of(ITEM, "password"),
        SECRET,
    );
    let form = open(&handle, &format!("locker/item/{ITEM}/edit"), true);
    let again = add_field(&handle, &form, "Support PIN", "sealed");
    let pin = format!("field/{}/value", added(&again, "Support PIN"));
    let again = add_field(&handle, &form, "Renews", "date");
    let renews = format!("field/{}/value", added(&again, "Renews"));
    let refused = first(tap(&handle, form.instance, "form/save"));
    assert_eq!(field(&refused, &pin).error, "Enter a value.");
    change_text(&handle, form.instance, &pin, "made-up-pin");
    let picked = first(change_moment(&handle, form.instance, &renews, "2027-01-05"));
    assert!(text(&picked).contains("5 Jan 2027"), "{}", text(&picked));
    tap(&handle, form.instance, "form/save");
    assert_eq!(
        stored(&handle, ITEM)
            .iter()
            .map(|(label, ..)| label.as_str())
            .collect::<Vec<_>>(),
        ["Password", "Support PIN", "Renews"]
    );

    let form = open(&handle, &format!("locker/item/{ITEM}/edit"), true);
    assert!(!text(&form).contains("made-up-pin"));
    let pin = added(&form, "Support PIN");
    let renews = added(&form, "Renews");
    change_text(
        &handle,
        form.instance,
        &format!("field/{pin}/name"),
        "Door code",
    );
    tap(&handle, form.instance, &format!("{renews}/remove"));
    tap(&handle, form.instance, "form/save");
    let names = |handle: &Handle| {
        stored(handle, ITEM)
            .into_iter()
            .map(|(label, ..)| label)
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&handle), ["Password", "Door code"]);
    let history = open(&handle, &format!("locker/item/{ITEM}/versions"), true);
    assert!(text(&history).contains("removed"), "{}", text(&history));
}

#[test]
fn a_saved_secret_can_be_taken_away_and_typing_keeps_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = unlocked(dir.path(), "locker-clear");
    let password = field_id_of(ITEM, "password");
    add_login(&handle, ITEM, "GitHub", &password, SECRET);
    let form = open(&handle, &format!("locker/item/{ITEM}/edit"), true);
    let clear = secret(&form, "field/password").clear_selector_id.clone();
    let cleared = first(tap(&handle, form.instance, &clear));
    assert_eq!(
        field(&cleared, "field/password").hint,
        "Removed when you save."
    );
    assert!(
        secret(&cleared, "field/password")
            .clear_selector_id
            .is_empty()
    );
    tap(&handle, form.instance, "form/save");
    assert!(stored(&handle, ITEM).is_empty());
}

#[test]
fn a_drawn_password_is_shown_in_its_field_until_the_member_types() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = unlocked(dir.path(), "locker-generate");
    let form = open(&handle, "locker/new", true);
    assert!(!labels(&form).contains(&"Length"));
    let drawn = first(tap(&handle, form.instance, "gen/make"));
    let value = secret(&drawn, "field/password").clone();
    assert!(value.shown);
    assert_eq!(value.value.chars().count(), 20);
    let longer = first(change_option(
        &handle,
        form.instance,
        "field/gen_length",
        "32",
    ));
    let longer = secret(&longer, "field/password").clone();
    assert_eq!(longer.value.chars().count(), 32);
    assert!(longer.rev > value.rev);
    let plain = first(change_flag(
        &handle,
        form.instance,
        "field/gen_symbols",
        false,
    ));
    let plain = secret(&plain, "field/password").value.clone();
    assert!(plain.chars().all(char::is_alphanumeric), "{}", plain.len());
    change_text(&handle, form.instance, "field/password", SECRET);
    let typed = first(change_flag(&handle, form.instance, "field/more", true));
    assert!(secret(&typed, "field/password").value.is_empty());
}

#[test]
fn each_mistake_is_said_at_its_field() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = unlocked(dir.path(), "locker-mistakes");
    let form = open(&handle, "locker/new", true);
    let save = || first(tap(&handle, form.instance, "form/save"));
    assert_eq!(field(&save(), "field/title").error, "Enter a title.");
    let long = "a".repeat(300);
    let cut = first(change_text(&handle, form.instance, "field/title", &long));
    assert_eq!(
        field(&cut, "field/title").error,
        "Cut to 200 characters, the most this holds."
    );
    change_text(&handle, form.instance, "field/title", "Made up");

    change_flag(&handle, form.instance, "field/more", true);
    change_text(&handle, form.instance, "field/otp_seed", "ABCD EFGH");
    change_flag(&handle, form.instance, "field/more", false);
    let short = save();
    assert_eq!(
        field(&short, "field/otp_seed").error,
        "That key is too short."
    );
    assert_eq!(secret(&short, "field/otp_seed").value, "ABCD EFGH");
    change_text(&handle, form.instance, "field/otp_seed", SEED);

    pick_type(&handle, &form, "card");
    change_text(&handle, form.instance, "field/expiry", "13/27");
    assert_eq!(
        field(&save(), "field/expiry").error,
        "Enter a month and year, like 08/27."
    );
    change_text(&handle, form.instance, "field/expiry", "12/27");
    let sheet = first(tap(&handle, form.instance, "added/add"));
    let unnamed = first(tap(&handle, sheet.instance, "form/save"));
    assert_eq!(field(&unnamed, "field/name").error, "Enter a name.");
}

#[test]
fn a_saved_item_changes_kind_in_the_same_sheet() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = unlocked(dir.path(), "locker-change-kind");
    command(
        &handle,
        "locker.add_item",
        json!({ "item_id": ITEM, "type": "login", "title": "Made up",
                "fields": [{ "field_key": "username", "value": "ada" }] }),
        "add",
    );
    open(&handle, &format!("locker/item/{ITEM}"), true);
    let sheet = open(&handle, &format!("locker/item/{ITEM}/type"), false);
    let back = first(tap(&handle, sheet.instance, "type/identity"));
    assert_eq!(key_of(&back), format!("locker/item/{ITEM}"));
    assert!(text(&back).contains("Identity"), "{}", text(&back));
}
