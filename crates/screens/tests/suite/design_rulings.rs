//! Rulings of the #1284 round that a snapshot can hold: no section heading repeats its page's
//! title, and a structured form opens with Save off.

use centraid_api_proto::core_v1 as wire;
use serde_json::json;

use super::room_support::{command, open, phone, text};

fn header_title(rendered: &str) -> Option<String> {
    rendered
        .lines()
        .find(|line| line.trim_start().starts_with("header "))
        .and_then(|line| line.split("title=\"").nth(1))
        .and_then(|rest| rest.split('"').next())
        .map(str::to_owned)
}

fn section_headings(rendered: &str) -> Vec<String> {
    rendered
        .lines()
        .filter(|line| line.trim_start().starts_with("section #section/"))
        .filter_map(|line| {
            let rest = line.trim_start().strip_prefix("section ")?;
            rest.split('"').nth(1).map(str::to_owned)
        })
        .collect()
}

fn seeded_keys(handle: &centraid_core::Handle) -> Vec<String> {
    let person = command(
        handle,
        "person.add",
        json!({ "title": "Ada Lovelace" }),
        "p1",
    )["id"]
        .as_str()
        .expect("person id")
        .to_owned();
    let note = command(
        handle,
        "note.create",
        json!({ "title": "Architecture memo", "body": "Keep it short.", "format": "plain" }),
        "n1",
    )["id"]
        .as_str()
        .expect("note id")
        .to_owned();
    let event = command(
        handle,
        "event.propose",
        json!({
            "title": "Design review",
            "starts": "2026-11-26T10:00",
            "ends": "2026-11-26T11:00",
            "timing": "floating"
        }),
        "e1",
    )["id"]
        .as_str()
        .expect("event id")
        .to_owned();
    let mut keys: Vec<String> = [
        "home",
        "settings",
        "docs",
        "people",
        "money",
        "health",
        "calendar",
        "reminders",
        "notes",
        "photos",
        "reminders/smart/today",
    ]
    .iter()
    .map(|key| (*key).to_owned())
    .collect();
    keys.push(format!("person/{person}"));
    keys.push(format!("person/{person}/edit"));
    keys.push(format!("notes/note/{note}"));
    keys.push(format!("calendar/event/{event}"));
    keys
}

const FORMS: &[&str] = &["people/new", "money/new", "calendar/new", "docs/new-text"];

#[test]
fn no_section_heading_repeats_its_page_title() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "design-rulings-headings");
    let mut repeats = Vec::new();
    let mut checked = 0;
    for key in seeded_keys(&handle)
        .iter()
        .map(String::as_str)
        .chain(FORMS.iter().copied())
    {
        let shown = open(&handle, key, false);
        let rendered = text(&shown);
        let Some(title) = header_title(&rendered) else {
            continue;
        };
        checked += 1;
        for heading in section_headings(&rendered) {
            if heading.trim().eq_ignore_ascii_case(title.trim()) {
                repeats.push(format!(
                    "{key}: the heading \"{heading}\" repeats the page title"
                ));
            }
        }
    }
    assert!(checked >= 10, "only {checked} screens had a title");
    assert!(repeats.is_empty(), "{}", repeats.join("\n"));
}

#[test]
fn a_structured_form_opens_with_save_off() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "design-rulings-forms");
    let keys = seeded_keys(&handle);
    let person_edit = keys
        .iter()
        .find(|key| key.ends_with("/edit"))
        .expect("an edit form")
        .clone();
    let mut open_saves = Vec::new();
    let mut forms = 0;
    for key in FORMS.iter().copied().chain([person_edit.as_str()]) {
        let shown = open(&handle, key, false);
        let rendered = text(&shown);
        let Some(room) = shown.room.as_ref() else {
            continue;
        };
        if room.kind != wire::RoomKind::Editor as i32 {
            continue;
        }
        for line in rendered
            .lines()
            .filter(|line| line.trim_start().starts_with("explicit "))
        {
            forms += 1;
            if !line.contains("save_disabled") {
                open_saves.push(format!("{key}: {}", line.trim()));
            }
        }
    }
    assert!(forms >= 3, "only {forms} forms were found");
    assert!(
        open_saves.is_empty(),
        "Save is on before any change:\n{}",
        open_saves.join("\n")
    );
}
