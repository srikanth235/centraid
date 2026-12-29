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
use super::reminders::{Landing, QUICK};
use super::reminders_typed::{self as typed, Kind, TypedWhen};
use super::screen::{Build, Event, Input, Outcome};
use super::selector::Handler;
use crate::kit::civil;
use crate::strings::{Locale, fill, reminders as words, shared};

const EN: Locale = Locale::En;
const PREFIX: &str = "capture:staged:";
pub(super) const HASH_PICK: &str = "capture:hash:";
const STATE: &str = "capture.staged";
const TYPED_DAY: &str = "capture.typed_day";
const TYPED_TIME: &str = "capture.typed_time";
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
    inline: std::collections::BTreeMap<String, String>,
    photo: Option<Photo>,
    /// Phrases of the line that stay words, though they name a day, a time or a repeat.
    kept: Vec<String>,
}

struct Link {
    id: String,
    title: String,
    kind: String,
}

#[derive(serde::Serialize)]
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
        inline: serde_json::from_value(held["inline"].clone()).unwrap_or_default(),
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
        kept: serde_json::from_value(held["kept"].clone()).unwrap_or_default(),
    }
}

/// The phrases of the line its member keeps as words.
pub(super) fn kept(ui: &super::ui::Ui) -> Vec<String> {
    kept_in(&ui.fields)
}

fn kept_in(fields: &super::field::Fields) -> Vec<String> {
    serde_json::from_str::<Value>(fields.value(STATE).unwrap_or_default())
        .ok()
        .and_then(|mut held| serde_json::from_value(held["kept"].take()).ok())
        .unwrap_or_default()
}

fn save(fields: &mut super::field::Fields, staged: &Staged) {
    let links: Vec<Value> = staged
        .links
        .iter()
        .map(|link| json!({ "id": link.id, "title": link.title, "kind": link.kind }))
        .collect();
    let held = json!({ "panel": staged.panel, "due": staged.due, "remind": staged.remind,
                       "list": staged.list, "list_name": staged.list_name, "star": staged.star,
                       "linking": staged.linking, "links": links, "inline": staged.inline,
                       "photo": staged.photo, "kept": staged.kept });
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

fn has_line(ui: &super::ui::Ui) -> bool {
    ui.fields
        .value(QUICK)
        .is_some_and(|line| !line.trim().is_empty())
}

pub(super) fn discard(door: &dyn Door) {
    super::draft::clear(door, DRAFT);
}

/// Keep the row's words and choices on this phone until they are added. A photo is not kept: its
/// bytes are not the vault's yet.
pub(super) fn keep(door: &dyn Door, ui: &super::ui::Ui) {
    if !has_words(ui) {
        discard(door);
        return;
    }
    let [typed, note] = [QUICK, NOTES].map(|name| ui.fields.value(name).unwrap_or(""));
    let mut state: Value =
        serde_json::from_str(ui.fields.value(STATE).unwrap_or("")).unwrap_or_default();
    if let Some(state) = state.as_object_mut() {
        for part in ["photo", "panel", "linking"] {
            state.remove(part);
        }
    }
    super::draft::write(
        door,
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
    track_when(door, &mut ui.fields, false);
}

/// A newly typed day or time replaces the corresponding earlier picker choice.
/// Remember the parsed words on restore so renaming a draft, or editing a tag,
/// does not undo a deliberate choice made after those words were typed.
fn track_when(door: &dyn Door, fields: &mut super::field::Fields, edited: bool) {
    let title = without_marks(fields.value(QUICK).unwrap_or_default());
    let parsed = typed::read_when(&title, &door.now_local(), &kept_in(fields));
    let day = parsed
        .phrase(Kind::Repeat)
        .or_else(|| parsed.phrase(Kind::Day))
        .map(str::to_owned);
    let time = parsed.time;
    let new_day = day.is_some() && day.as_deref() != fields.value(TYPED_DAY);
    let new_time = time.is_some() && time.as_deref() != fields.value(TYPED_TIME);
    if edited && (new_day || new_time) {
        let mut staged = load(fields);
        if new_day {
            staged.due.clear();
        }
        if new_time {
            staged.remind.clear();
        }
        save(fields, &staged);
    }
    fields.reset(TYPED_DAY, day.unwrap_or_default());
    fields.reset(TYPED_TIME, time.unwrap_or_default());
}

/// The line the reader reads: no `#tags`, and a link as its bare title.
pub(super) fn without_marks(line: &str) -> String {
    split_tags(line).0.replace("[[", "").replace("]]", "")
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

pub(super) fn select_list(b: &mut Build<'_>, id: &str) {
    if let Ok(found) = b.run(&reads::LIST_BY_ID, &Args::new().text("id", id))
        && let Some(list) = found.rows.into_iter().next()
    {
        let mut staged = load(&mut b.ui.fields);
        staged.list = list.id;
        staged.list_name = list.title;
        staged.panel.clear();
        save(&mut b.ui.fields, &staged);
        keep(b.door, b.ui);
    }
}

impl Staged {
    fn schedule(&self, today: &str, read: &TypedWhen, due_today: bool) -> Option<String> {
        let picked = (!self.due.is_empty()).then_some(self.due.as_str());
        let day = picked.or(read.date.as_deref());
        let remind = (!self.remind.is_empty()).then_some(self.remind.as_str());
        match (day, remind.or(read.time.as_deref())) {
            (Some(day), Some(time)) => Some(format!("{day}T{time}")),
            (None, Some(_)) if remind.is_none() => read.due(None, today),
            (None, Some(time)) => Some(format!("{today}T{time}")),
            (day, None) => day
                .or_else(|| due_today.then_some(today))
                .map(str::to_owned),
        }
    }
}

/// What Return would add, and what the row says of it beside the chips of what was read.
pub(super) struct Preview {
    pub due: Option<String>,
    pub line: Option<String>,
}

fn preview(
    door: &dyn Door,
    staged: &Staged,
    due: Option<&str>,
    read: &TypedWhen,
) -> Option<String> {
    let today = door.today();
    let mut said = Vec::new();
    let mut parts = Vec::new();
    if !read.parts.is_empty() {
        said.push(fill(
            &words::capture_saved_as(EN),
            &[("title", &read.words)],
        ));
    }
    if let Some(due) = due {
        let day = due.get(..10).unwrap_or(due);
        let time = due.get(11..16);
        let timed_as_typed = time.is_some() && time == read.time.as_deref();
        if read.rule.is_some() {
            let first = civil::long(EN, day, &today);
            said.push(fill(&words::capture_first_on(EN), &[("day", &first)]));
        } else if read.date.as_deref() != Some(day) {
            parts.push(civil::short(EN, day, &today));
        }
        match time {
            Some(_) if timed_as_typed && read.rule.is_some() => {}
            Some(_) if timed_as_typed => parts.push(words::capture_due_alert(EN)),
            Some(time) => parts.push(fill(
                &words::capture_remind_at(EN),
                &[("time", &door.time_at(time))],
            )),
            None => parts.push(words::capture_no_alert(EN)),
        }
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
    if !parts.is_empty() {
        said.push(parts.join(" · "));
    }
    (!said.is_empty()).then(|| said.join(" "))
}

fn day_named(door: &dyn Door, name: &str) -> String {
    let today = door.today();
    match name {
        "tomorrow" => door.shift_day(&today, 1),
        "week" => door.shift_day(&today, 7),
        _ => today,
    }
}

pub(super) fn keys(
    b: &mut Build<'_>,
    read: &TypedWhen,
    landing: Landing<'_>,
) -> (wire::RoomBlock, Preview) {
    let home = match landing {
        Landing::Under(id) | Landing::Section(id, _) => Some(id),
        Landing::Subtask(_) => None,
        _ => Some(INBOX),
    };
    let mut staged = load(&mut b.ui.fields);
    if staged.linking && b.ui.fields.mention_sheet(QUICK).is_none() {
        staged.linking = false;
        save(&mut b.ui.fields, &staged);
    }
    let lists = if home.is_some() && staged.panel == "list" {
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
    let today = b.door.today();
    let due = staged.schedule(&today, read, matches!(landing, Landing::Today));
    let day = due
        .as_deref()
        .and_then(|due| due.get(..10))
        .unwrap_or(&today);
    let time = due.as_deref().and_then(|due| due.get(11..16));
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
                let on = due.is_some() && day == day_named(b.door, name);
                key(b, &format!("due:{name}"), label, "", on)
            });
            out.push(blocks::pick_pills(days.to_vec()));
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
            let now = b.door.now_local();
            let offer_tomorrow = day <= today.as_str();
            let heading = if offer_tomorrow {
                words::capture_remind_me(EN)
            } else {
                fill(
                    &words::capture_remind_on(EN),
                    &[("day", &civil::short_in_line(EN, day, &today))],
                )
            };
            out.push(blocks::footnote(&heading));
            let mut choices = Vec::new();
            let mut first = None;
            for slot in TIMES {
                if format!("{day}T{slot}") > now {
                    first.get_or_insert(slot);
                    choices.push(key(
                        b,
                        &format!("remind:{slot}"),
                        b.door.time_at(slot),
                        "",
                        time == Some(slot),
                    ));
                }
            }
            if offer_tomorrow {
                let label = fill(
                    &words::capture_tomorrow_at(EN),
                    &[("time", &b.door.time_at(TIMES[0]))],
                );
                choices.push(key(b, "tomorrow-am", label, "", false));
            }
            out.push(blocks::pick_pills(choices));
            let time = time.or(first).unwrap_or("23:59");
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
        "list" if home.is_some() => {
            let home = home.unwrap_or_default();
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
            let mut pills: Vec<_> = choices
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
            pills.push(blocks::action(
                &mut b.sel,
                "capture/list/new",
                &words::add_list(EN),
                "",
                Handler::Open(super::reminders::PICK_NEW_LIST.to_owned()),
            ));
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
    let mut keys = vec![
        key(
            b,
            "date",
            words::capture_date(EN),
            "Calendar",
            due.is_some(),
        ),
        key(
            b,
            "remind",
            words::capture_remind(EN),
            "Bell",
            time.is_some(),
        ),
    ];
    if home.is_some() {
        keys.push(key(
            b,
            "list",
            words::capture_list(EN),
            "List",
            !staged.list.is_empty(),
        ));
    }
    keys.extend([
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
    ]);
    out.extend(cards(b, &staged));
    out.push(blocks::toolbar(keys));
    let keys = blocks::section(&mut b.sel, "section/capture-keys", "")
        .pinned()
        .blocks(out)
        .into_block();
    let line = preview(b.door, &staged, due.as_deref(), read);
    (keys, Preview { due, line })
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
    if tag == QUICK {
        if !has_line(e.ui) && !kept(e.ui).is_empty() {
            let mut staged = load(&mut e.ui.fields);
            staged.kept.clear();
            save(&mut e.ui.fields, &staged);
        }
        track_when(e.door, &mut e.ui.fields, true);
        return None;
    }
    if let Some(phrase) = typed::kept_phrase(tag) {
        let mut staged = load(&mut e.ui.fields);
        staged.kept.push(phrase.to_owned());
        save(&mut e.ui.fields, &staged);
        return Some(Outcome::default());
    }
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
        "tomorrow-am" => {
            staged.due = day_named(e.door, "tomorrow");
            TIMES[0].clone_into(&mut staged.remind);
            staged.panel.clear();
        }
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
    let Some((id, title)) = tag
        .strip_prefix("mention:")
        .and_then(|rest| rest.strip_prefix(QUICK))
        .and_then(|rest| rest.strip_prefix(':'))
        .and_then(|rest| rest.split_once(':'))
    else {
        return;
    };
    let mut staged = load(&mut e.ui.fields);
    let Some(before) =
        e.ui.fields
            .value(QUICK)
            .and_then(|typed| typed.strip_suffix(&format!("[[{title}]]")))
    else {
        return;
    };
    // The picker just appended this marker. Only earlier markers can still own earlier picks.
    staged
        .inline
        .retain(|_, name| before.contains(&format!("[[{name}]]")));
    // Two identical markers cannot say which one was deleted. Give the other item a remove key.
    let same_title = staged
        .inline
        .iter()
        .any(|(other, name)| other != id && name == title);
    if staged.linking || same_title {
        staged.linking = false;
        if !staged.links.iter().any(|link| link.id == id) {
            staged.links.push(Link {
                id: id.to_owned(),
                title: title.to_owned(),
                kind: kind_of(e, id),
            });
        }
        e.ui.fields.reset(QUICK, before.trim_end().to_owned());
    } else {
        // Keep the chosen ID with the draft. A later card pick clears the field's pins.
        staged.inline.insert(id.to_owned(), title.to_owned());
    }
    e.ui.fields.clear_pins(QUICK);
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

pub(super) fn into_add(
    e: &mut Event<'_>,
    add: &mut Value,
    read: &TypedWhen,
    tags: &[String],
    landing: Landing<'_>,
) {
    let staged = load(&mut e.ui.fields);
    let starred = matches!(landing, Landing::Starred);
    if let Some(due) = staged.schedule(&e.door.today(), read, matches!(landing, Landing::Today)) {
        add["due"] = json!(due);
    }
    if !matches!(landing, Landing::Subtask(_)) && !staged.list.is_empty() {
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
    let typed = e.ui.fields.value(QUICK).unwrap_or_default();
    let mut links: Vec<&str> = staged.links.iter().map(|link| link.id.as_str()).collect();
    for (id, title) in &staged.inline {
        if typed.contains(&format!("[[{title}]]")) && !links.contains(&id.as_str()) {
            links.push(id);
        }
    }
    if starred || staged.star || !tags.is_empty() || !links.is_empty() || staged.photo.is_some() {
        add["capture"] = json!({ "starred": starred || staged.star, "tags": tags, "links": links });
        if let Some(photo) = staged.photo {
            add["capture"]["photo"] = json!(photo);
        }
    }
}

/// A refused save keeps the entire row available for correction and retry.
pub(super) fn clear(e: &mut Event<'_>) {
    for name in [QUICK, STATE, NOTES, TYPED_DAY, TYPED_TIME] {
        e.ui.fields.reset(name, "");
    }
}
