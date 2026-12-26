//! What the inline add row holds beside its title: the icon toolbar on the keyboard (Date, Remind,
//! List, Star, `#`), the note line, and the day, time, list and star staged until Return adds the
//! reminder, a Link and a Photo shown as cards above the bar. Tags and links typed in the title are
//! written there (`#`, `@`). The staged choices live in the page's own fields, so they end with the
//! page.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::reminders as reads;
use centraid_domain::read::Args;
use serde_json::{Value, json};

use super::blocks;
use super::door::Door;
use super::form;
use super::reminders::QUICK;
use super::screen::{Build, Event, Input, Outcome};
use super::selector::{Act, Handler};
use crate::kit::civil;
use crate::strings::{Locale, fill, reminders as words, shared};

const EN: Locale = Locale::En;
const PREFIX: &str = "capture:staged:";
pub(super) const HASH_PICK: &str = "capture:hash:";
const STATE: &str = "capture.staged";
const NOTES: &str = "capture_notes";
const TIMES: [&str; 3] = ["09:00", "13:00", "18:00"];
const LIST_ROWS: usize = 4;
const LIST_MENU: &str = "capture_list";
const DAY: &str = "capture_day";
const TIME: &str = "capture_time";
const INBOX: &str = "inbox";
const DRAFT: &str = "quick_task";

#[derive(Default)]
struct Staged {
    panel: String,
    due: String,
    remind: String,
    list: String,
    list_name: String,
    star: bool,
    linking: bool,
    links: Vec<Link>,
    photo: Option<Photo>,
}

struct Link {
    id: String,
    title: String,
    kind: String,
}

struct Photo {
    blob: String,
    media_type: String,
    size: i64,
    name: String,
}

fn load(fields: &mut super::field::Fields) -> Staged {
    let held: Value = serde_json::from_str(fields.get_or(STATE, "").value()).unwrap_or_default();
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    Staged {
        panel: text(&held["panel"]),
        due: text(&held["due"]),
        remind: text(&held["remind"]),
        list: text(&held["list"]),
        list_name: text(&held["list_name"]),
        star: held["star"].as_bool().unwrap_or(false),
        linking: held["linking"].as_bool().unwrap_or(false),
        links: held["links"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|link| Link {
                id: text(&link["id"]),
                title: text(&link["title"]),
                kind: text(&link["kind"]),
            })
            .collect(),
        photo: held["photo"].is_object().then(|| Photo {
            blob: text(&held["photo"]["blob"]),
            media_type: text(&held["photo"]["media_type"]),
            size: held["photo"]["size"].as_i64().unwrap_or(0),
            name: text(&held["photo"]["name"]),
        }),
    }
}

fn save(fields: &mut super::field::Fields, staged: &Staged) {
    let links: Vec<Value> = staged
        .links
        .iter()
        .map(|link| json!({ "id": link.id, "title": link.title, "kind": link.kind }))
        .collect();
    let photo = staged.photo.as_ref().map(|photo| {
        json!({ "blob": photo.blob, "media_type": photo.media_type, "size": photo.size,
                "name": photo.name })
    });
    let held = json!({ "panel": staged.panel, "due": staged.due, "remind": staged.remind,
                       "list": staged.list, "list_name": staged.list_name, "star": staged.star,
                       "linking": staged.linking, "links": links, "photo": photo });
    fields.reset(STATE, held.to_string());
}

/// Whether `tag` is typing in the row.
pub(super) fn writes(tag: &str) -> bool {
    [QUICK, NOTES].contains(&tag)
}

pub(super) fn has_words(ui: &super::ui::Ui) -> bool {
    [QUICK, NOTES]
        .iter()
        .any(|name| ui.fields.value(name).is_some_and(|s| !s.trim().is_empty()))
}

pub(super) fn discard(door: &dyn Door) {
    super::draft::clear(door, DRAFT);
}

/// Keep the row's words and choices on this phone until they are added. A photo is not kept: its
/// bytes are not the vault's yet.
pub(super) fn keep(e: &mut Event<'_>) {
    if !has_words(e.ui) {
        discard(e.door);
        return;
    }
    let [typed, note] = [QUICK, NOTES].map(|name| e.ui.fields.value(name).unwrap_or(""));
    let mut state: Value =
        serde_json::from_str(e.ui.fields.value(STATE).unwrap_or("")).unwrap_or_default();
    if let Some(state) = state.as_object_mut() {
        for part in ["photo", "panel", "linking"] {
            state.remove(part);
        }
    }
    super::draft::write(
        e.door,
        DRAFT,
        &json!({ "typed": typed, "note": note, "state": state.to_string() }),
    );
}

/// Put back what an earlier row was left holding.
pub(super) fn restore(door: &dyn Door, ui: &mut super::ui::Ui) {
    if has_words(ui) {
        return;
    }
    let Some(held) = super::draft::read(door, DRAFT) else {
        return;
    };
    for (name, part) in [(QUICK, "typed"), (NOTES, "note"), (STATE, "state")] {
        let text = held.get(part).and_then(Value::as_str).unwrap_or_default();
        ui.fields.reset(name, text);
    }
}

/// The title with its `#tags` taken out, and the tags: a `#` opening a word, then letters, digits,
/// `-` or `_`.
pub(super) fn split_tags(typed: &str) -> (String, Vec<String>) {
    let mut words_kept = Vec::new();
    let mut tags = Vec::new();
    for word in typed.split_whitespace() {
        match word.strip_prefix('#') {
            Some(label)
                if !label.is_empty()
                    && label
                        .chars()
                        .all(|c| c.is_alphanumeric() || c == '-' || c == '_') =>
            {
                tags.push(label.to_owned());
            }
            _ => words_kept.push(word),
        }
    }
    (words_kept.join(" "), tags)
}

/// The `#word` being typed at the end of the title, without its `#`.
pub(super) fn hash_query(typed: &str) -> Option<String> {
    let last = typed.rsplit(char::is_whitespace).next()?;
    let label = last.strip_prefix('#')?;
    label
        .chars()
        .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
        .then(|| label.to_owned())
}

/// The note line under the title: a faint "Add note" until it is tapped and written in.
pub(super) fn fields(b: &mut Build<'_>) -> Vec<wire::RoomField> {
    vec![
        form::text(
            &mut b.sel,
            &mut b.ui.fields,
            NOTES,
            "",
            wire::RoomTextKind::Line,
            "",
            500,
        )
        .hint(&words::capture_notes(EN))
        .build(),
    ]
}

/// What the toolbar has set, as one line under the title: `typed` is the line for a date read
/// from the title, which the day then leaves to.
pub(super) fn preview(b: &mut Build<'_>, typed: Option<String>) -> Option<String> {
    let staged = load(&mut b.ui.fields);
    let today = b.door.today();
    let mut parts = Vec::new();
    let typed_date = typed.is_some();
    if let Some(line) = typed {
        parts.push(line);
    } else if !staged.due.is_empty() {
        parts.push(civil::short(EN, &staged.due, &today));
    }
    if !staged.remind.is_empty() && !typed_date {
        parts.push(fill(
            &words::capture_remind_at(EN),
            &[("time", &b.door.time_at(&staged.remind))],
        ));
    }
    if !staged.list.is_empty() {
        parts.push(fill(
            &words::capture_in_list(EN),
            &[("list", &staged.list_name)],
        ));
    }
    if staged.star {
        parts.push(words::capture_starred(EN));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

fn day_named(door: &dyn Door, name: &str) -> String {
    let today = door.today();
    match name {
        "tomorrow" => door.shift_day(&today, 1),
        "week" => door.shift_day(&today, 7),
        _ => today,
    }
}

/// The toolbar docked on the keyboard, and the panel of the key that is open above it, as the
/// page's own pinned section so both shells float it above the keyboard. `home` is the list the
/// row files into; `understood` is the date read from the typed title, which lights Date.
pub(super) fn keys(b: &mut Build<'_>, understood: Option<&str>, home: &str) -> wire::RoomBlock {
    let mut staged = load(&mut b.ui.fields);
    if staged.linking && b.ui.fields.mention_sheet(QUICK).is_none() {
        staged.linking = false;
        save(&mut b.ui.fields, &staged);
    }
    let lists = if staged.panel == "list" {
        b.all(&reads::LISTS, &Args::new()).unwrap_or_default()
    } else {
        Vec::new()
    };
    if let Some(field) = b.ui.fields.get_mut(LIST_MENU)
        && let Some(list) = lists.iter().find(|list| list.id == field.value())
    {
        staged.list = list.id.clone();
        staged.list_name = list.title.clone();
        staged.panel.clear();
        field.set(String::new());
        save(&mut b.ui.fields, &staged);
    }
    let typed = b.ui.fields.value(QUICK).unwrap_or("").to_owned();
    let mut out = Vec::new();
    let key = |b: &mut Build<'_>, name: &str, label: String, icon: &str, on: bool| {
        let mut action = blocks::action(
            &mut b.sel,
            &format!("capture/key/{name}"),
            &label,
            icon,
            Handler::Tag(format!("{PREFIX}{name}")),
        );
        action.primary = on;
        action
    };
    match staged.panel.as_str() {
        "date" => {
            let days = [
                ("today", shared::today(EN)),
                ("tomorrow", shared::tomorrow(EN)),
                ("week", words::capture_next_week(EN)),
            ]
            .map(|(name, label)| {
                let on = staged.due == day_named(b.door, name);
                key(b, &format!("due:{name}"), label, "", on)
            });
            out.push(blocks::pick_pills(days.to_vec()));
            let today = b.door.today();
            let day = if staged.due.is_empty() {
                &today
            } else {
                &staged.due
            };
            let other = form::moment(
                &mut b.sel,
                b.door,
                DAY,
                &shared::pick_date(EN),
                form::When::Day(day),
            );
            out.push(form::form(
                vec![other.build()],
                Vec::new(),
                form::Save::None,
            ));
        }
        "remind" => {
            let today = b.door.today();
            let day = match understood {
                Some(typed) => typed.get(..10).unwrap_or(&today),
                None if staged.due.is_empty() => &today,
                None => &staged.due,
            };
            out.push(blocks::footnote(&fill(
                &words::capture_remind_on(EN),
                &[("day", &civil::short_in_line(EN, day, &today))],
            )));
            let times = TIMES.map(|time| {
                let on = staged.remind == time;
                key(b, &format!("remind:{time}"), b.door.time_at(time), "", on)
            });
            out.push(blocks::pick_pills(times.to_vec()));
            let time = if staged.remind.is_empty() {
                TIMES[0]
            } else {
                &staged.remind
            };
            let other = form::moment(
                &mut b.sel,
                b.door,
                TIME,
                &shared::pick_time(EN),
                form::When::Time(time),
            );
            out.push(form::form(
                vec![other.build()],
                Vec::new(),
                form::Save::None,
            ));
        }
        "list" => {
            let chosen = if staged.list.is_empty() {
                home.to_owned()
            } else {
                staged.list.clone()
            };
            let mut choices = vec![(INBOX.to_owned(), crate::strings::reminders::inbox_title(EN))];
            choices.extend(
                lists
                    .iter()
                    .take(LIST_ROWS)
                    .map(|list| (list.id.clone(), list.title.clone())),
            );
            let pills = choices
                .into_iter()
                .map(|(id, title)| {
                    let selected = chosen == id || (chosen.is_empty() && id == INBOX);
                    let mut pill = blocks::action(
                        &mut b.sel,
                        &format!("capture/list/{id}"),
                        &title,
                        "",
                        Handler::Tag(format!("{PREFIX}list:{id}:{title}")),
                    );
                    pill.primary = selected;
                    pill
                })
                .collect();
            out.push(blocks::pick_pills(pills));
            if lists.len() > LIST_ROWS {
                let options = lists
                    .iter()
                    .map(|list| blocks::option(&list.id, &list.title, chosen == list.id))
                    .collect();
                let every = form::choice(
                    &mut b.sel,
                    LIST_MENU,
                    &words::field_list(EN),
                    wire::RoomChoiceStyle::Menu,
                    options,
                );
                out.push(form::form(
                    vec![every.build()],
                    Vec::new(),
                    form::Save::None,
                ));
            }
        }
        _ => {}
    }
    let keys = vec![
        key(
            b,
            "date",
            words::capture_date(EN),
            "Calendar",
            understood.is_some() || !staged.due.is_empty(),
        ),
        key(
            b,
            "remind",
            words::capture_remind(EN),
            "Bell",
            !staged.remind.is_empty(),
        ),
        key(
            b,
            "list",
            words::capture_list(EN),
            "List",
            !staged.list.is_empty(),
        ),
        key(b, "star", words::capture_star(EN), "Star", staged.star),
        key(
            b,
            "hash",
            words::capture_tag(EN),
            "Hash",
            !split_tags(&typed).1.is_empty() || hash_query(&typed).is_some(),
        ),
        key(
            b,
            "link",
            words::capture_link(EN),
            "AtSign",
            !staged.links.is_empty() || staged.linking,
        ),
        key(
            b,
            "photo",
            words::capture_photo(EN),
            "Camera",
            staged.photo.is_some(),
        ),
    ];
    out.extend(cards(b, &staged));
    out.push(blocks::toolbar(keys));
    blocks::section(&mut b.sel, "section/capture-keys", "")
        .pinned()
        .blocks(out)
        .into_block()
}

/// What the Link and Photo keys have staged, one card each with its own remove cross.
fn cards(b: &mut Build<'_>, staged: &Staged) -> Vec<wire::RoomBlock> {
    let mut rows = Vec::new();
    for link in &staged.links {
        let kind = fill(
            &words::capture_link_kicker(EN),
            &[("kind", &super::link_picker::kind_word(&link.kind))],
        );
        rows.push(
            blocks::row(
                &mut b.sel,
                &format!("capture/link/{}", link.id),
                &link.title,
                Handler::Tag(format!("{PREFIX}noop")),
            )
            .meta(&kind)
            .mark(blocks::glyph_mark(
                super::search_view::kind_icon(&link.kind),
                super::search_view::app_of(&link.kind),
            ))
            .remove_key(
                &mut b.sel,
                &format!("capture/link/{}/remove", link.id),
                &fill(&shared::link_remove_named(EN), &[("title", &link.title)]),
                Handler::Tag(format!("{PREFIX}unlink:{}", link.id)),
            )
            .into_block(),
        );
    }
    if staged.photo.is_some() {
        rows.push(
            blocks::row(
                &mut b.sel,
                "capture/photo",
                &shared::footer_photo(EN),
                Handler::Tag(format!("{PREFIX}noop")),
            )
            .meta(&words::capture_photo_one(EN))
            .mark(blocks::glyph_mark("Camera", ""))
            .remove_key(
                &mut b.sel,
                "capture/photo/remove",
                &words::capture_photo_remove(EN),
                Handler::Tag(format!("{PREFIX}unphoto")),
            )
            .into_block(),
        );
    }
    if rows.is_empty() {
        return Vec::new();
    }
    vec![
        blocks::section(&mut b.sel, "section/capture-staged", "")
            .blocks(rows)
            .into_block(),
    ]
}

/// Answers the bar's own tags; `None` for any other tag.
pub(super) fn on(e: &mut Event<'_>, tag: &str, input: &Input) -> Option<Outcome> {
    if [DAY, TIME].contains(&tag) {
        let mut staged = load(&mut e.ui.fields);
        if let Input::Moment(picked) = input {
            picked.clone_into(if tag == DAY {
                &mut staged.due
            } else {
                &mut staged.remind
            });
            save(&mut e.ui.fields, &staged);
        }
        return Some(Outcome::default());
    }
    let name = tag.strip_prefix(PREFIX)?;
    if name == "photo" {
        let mut staged = load(&mut e.ui.fields);
        staged.panel.clear();
        save(&mut e.ui.fields, &staged);
        return Some(Outcome::effect(
            PHOTO_PICK,
            wire::shell_effect::Kind::PickPhoto(wire::ShellPickPhoto::default()),
        ));
    }
    let mut staged = load(&mut e.ui.fields);
    let toggle = |panel: &mut String, name: &str| {
        *panel = if panel == name {
            String::new()
        } else {
            name.to_owned()
        };
    };
    match name {
        "date" | "remind" | "list" => toggle(&mut staged.panel, name),
        "star" => staged.star = !staged.star,
        "noop" => {}
        "unphoto" => staged.photo = None,
        "link" => {
            staged.panel.clear();
            staged.linking = true;
            let typed = e.ui.fields.value(QUICK).unwrap_or("").to_owned();
            if super::field::trailing_trigger(&typed).is_none() {
                let gap = if typed.is_empty() || typed.ends_with(char::is_whitespace) {
                    ""
                } else {
                    " "
                };
                if let Some(field) = e.ui.fields.get_mut(QUICK) {
                    field.set(format!("{typed}{gap}@"));
                }
                e.ui.fields.read_trigger(QUICK);
            }
        }
        "hash" => {
            staged.panel.clear();
            let typed = e.ui.fields.value(QUICK).unwrap_or("").to_owned();
            if hash_query(&typed).is_none() {
                let gap = if typed.is_empty() || typed.ends_with(char::is_whitespace) {
                    ""
                } else {
                    " "
                };
                if let Some(field) = e.ui.fields.get_mut(QUICK) {
                    field.set(format!("{typed}{gap}#"));
                }
            }
        }
        _ => {
            if let Some(id) = name.strip_prefix("unlink:") {
                staged.links.retain(|link| link.id != id);
            } else if let Some(name) = name.strip_prefix("due:") {
                let due = day_named(e.door, name);
                staged.due = if staged.due == due {
                    String::new()
                } else {
                    due
                };
                staged.panel.clear();
            } else if let Some(time) = name.strip_prefix("remind:") {
                staged.remind = if staged.remind == time {
                    String::new()
                } else {
                    time.to_owned()
                };
                staged.panel.clear();
            } else if let Some(rest) = name.strip_prefix("list:") {
                let (id, title) = rest.split_once(':').unwrap_or((rest, ""));
                if staged.list == id {
                    staged.list.clear();
                    staged.list_name.clear();
                } else {
                    staged.list = id.to_owned();
                    staged.list_name = title.to_owned();
                }
                staged.panel.clear();
            }
        }
    }
    save(&mut e.ui.fields, &staged);
    Some(Outcome::default())
}

pub(super) const PHOTO_PICK: &str = "capture:photo";

/// A photo the Photo key's picker answered with: staged until Return adds the reminder.
pub(super) fn photo_picked(e: &mut Event<'_>, tag: &str, input: &Input) -> Option<Outcome> {
    if tag != PHOTO_PICK {
        return None;
    }
    let Input::Effect(result) = input else {
        return Some(Outcome::default());
    };
    let unavailable = || Some(Outcome::refuse(&shared::attachment_unavailable(EN)));
    let Some(outcome) = result.outcome.as_ref() else {
        return unavailable();
    };
    match outcome {
        wire::shell_effect_result::Outcome::Failed(failed) if failed.cancelled => {
            Some(Outcome::default())
        }
        wire::shell_effect_result::Outcome::Picked(picked) => {
            let Some(item) = picked.items.first() else {
                return Some(Outcome::default());
            };
            let Some(handle) = item.stage_handle.as_ref() else {
                return unavailable();
            };
            let media_type = item.media_type.trim();
            let Ok(size) = i64::try_from(handle.byte_size) else {
                return unavailable();
            };
            if handle.content_hash.len() != 64 || !media_type.starts_with("image/") {
                return unavailable();
            }
            let mut staged = load(&mut e.ui.fields);
            staged.photo = Some(Photo {
                blob: handle.content_hash.clone(),
                media_type: media_type.to_owned(),
                size,
                name: item.name.clone(),
            });
            save(&mut e.ui.fields, &staged);
            Some(Outcome::default())
        }
        _ => unavailable(),
    }
}

/// A link picked from the sheet the Link key opened: its `[[title]]` leaves the title and it
/// stands as a card instead. A link picked from an `@` the member typed stays in the words.
pub(super) fn link_picked(e: &mut Event<'_>, tag: &str) {
    let mut staged = load(&mut e.ui.fields);
    if !staged.linking {
        return;
    }
    staged.linking = false;
    let rest = tag
        .strip_prefix("mention:")
        .and_then(|rest| rest.strip_prefix(QUICK))
        .and_then(|rest| rest.strip_prefix(':'));
    if let Some((id, title)) = rest.and_then(|rest| rest.split_once(':')) {
        let kind = kind_of(e, id);
        if !staged.links.iter().any(|link| link.id == id) {
            staged.links.push(Link {
                id: id.to_owned(),
                title: title.to_owned(),
                kind,
            });
        }
        let typed = e.ui.fields.value(QUICK).unwrap_or("").to_owned();
        let kept = typed
            .replacen(&format!("[[{title}]]"), "", 1)
            .trim_end()
            .to_owned();
        if let Some(field) = e.ui.fields.get_mut(QUICK) {
            field.set(kept);
        }
        e.ui.fields.clear_pins(QUICK);
    }
    save(&mut e.ui.fields, &staged);
}

fn kind_of(e: &Event<'_>, id: &str) -> String {
    e.door
        .reader()
        .ok()
        .and_then(|reader| {
            reader
                .run(
                    &centraid_domain::apps::entity::META_BY_ID,
                    &centraid_domain::read::Args::new().text("id", id),
                )
                .ok()
        })
        .and_then(|answer| answer.rows.into_iter().next())
        .map(|row| row.kind)
        .unwrap_or_default()
}

/// A picked `#tag` suggestion: the `#word` being typed becomes the whole tag and a space.
pub(super) fn pick_hash(e: &mut Event<'_>, tag: &str) -> Option<Outcome> {
    let label = tag.strip_prefix(HASH_PICK)?;
    let typed = e.ui.fields.value(QUICK).unwrap_or("").to_owned();
    if let Some(query) = hash_query(&typed)
        && let Some(field) = e.ui.fields.get_mut(QUICK)
    {
        let kept = &typed[..typed.len() - query.len() - 1];
        field.set(format!("{kept}#{label} "));
    }
    Some(Outcome::default())
}

/// The staged day and time as `task.add` takes them; a date typed into the title wins.
pub(super) fn into_add(e: &mut Event<'_>, add: &mut Value) {
    let staged = load(&mut e.ui.fields);
    let today = e.door.today();
    let day = (!staged.due.is_empty()).then(|| staged.due.clone());
    let held = add["due"].as_str().map(str::to_owned);
    match held {
        None => {
            if !staged.remind.is_empty() {
                let day = day.unwrap_or(today);
                add["due"] = json!(format!("{day}T{}", staged.remind));
            } else if let Some(day) = day {
                add["due"] = json!(day);
            }
        }
        Some(typed) if typed.len() == 10 && !staged.remind.is_empty() => {
            add["due"] = json!(format!("{typed}T{}", staged.remind));
        }
        Some(_) => {}
    }
    if !staged.list.is_empty() {
        add["parent_id"] = if staged.list == INBOX {
            Value::Null
        } else {
            json!(staged.list)
        };
    }
    let notes = e.ui.fields.value(NOTES).unwrap_or("").trim().to_owned();
    if !notes.is_empty() {
        add["description"] = json!(notes);
    }
}

/// The star, the title's `#tags` and the `@` links, put on the reminder just added; then the bar
/// is empty again.
pub(super) fn after_add(e: &mut Event<'_>, id: &str, tags: &[String]) -> Result<(), String> {
    let staged = load(&mut e.ui.fields);
    let mut acts = Vec::new();
    if staged.star {
        acts.push(Act::new(
            "flag.set/starred",
            json!({ "flag": "starred", "ids": [id] }),
        ));
    }
    for label in tags {
        acts.push(Act::new("tag.add", json!({ "ids": [id], "label": label })));
    }
    for link in &staged.links {
        acts.push(Act::new("link.add", json!({ "a": id, "b": link.id })));
    }
    if let Some(photo) = &staged.photo {
        acts.push(Act::new(
            "photo.add",
            json!({
                "arrived_label": photo.name,
                "arrived_via": "picker",
                "blob": photo.blob,
                "media_type": photo.media_type,
                "size": photo.size,
                "home": id,
                "title": photo.name,
            }),
        ));
    }
    if let Some(pins) = e.ui.fields.pins(QUICK).as_array() {
        for pin in pins {
            if let Some(linked) = pin["id"].as_str() {
                acts.push(Act::new("link.add", json!({ "a": id, "b": linked })));
            }
        }
    }
    for name in [STATE, NOTES] {
        e.ui.fields.reset(name, "");
    }
    for act in acts {
        e.door.act(&act).map_err(|refused| refused.0)?;
    }
    Ok(())
}
