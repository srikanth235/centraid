//! What the inline add row holds beside its title: the icon toolbar on the keyboard (Date, Remind,
//! List, Star, `#`), the note line, and the day, time, list and star staged until Return adds the
//! reminder. Links and tags are written in the title (`@`, `[[`, `#`). The staged choices live in
//! the page's own fields, so they end with the page.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::reminders as reads;
use centraid_domain::read::Args;
use serde_json::{Value, json};

use super::blocks;
use super::form;
use super::reminders::QUICK;
use super::screen::{Build, Event, Outcome};
use super::selector::{Act, Handler};
use crate::kit::civil::{self, HourCycle};
use crate::strings::{Locale, fill, reminders as words, shared};

const EN: Locale = Locale::En;
const PREFIX: &str = "capture:staged:";
pub(super) const HASH_PICK: &str = "capture:hash:";
const STATE: &str = "capture.staged";
const NOTES: &str = "capture_notes";
const TIMES: [&str; 3] = ["09:00", "13:00", "18:00"];
const LIST_ROWS: usize = 4;
const INBOX: &str = "inbox";

#[derive(Default)]
struct Staged {
    panel: String,
    due: String,
    remind: String,
    list: String,
    list_name: String,
    star: bool,
    notes: bool,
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
        notes: held["notes"].as_bool().unwrap_or(false),
    }
}

fn save(fields: &mut super::field::Fields, staged: &Staged) {
    let held = json!({ "panel": staged.panel, "due": staged.due, "remind": staged.remind,
                       "list": staged.list, "list_name": staged.list_name, "star": staged.star,
                       "notes": staged.notes });
    fields.reset(STATE, held.to_string());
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

/// The note line, once the member has opened it.
pub(super) fn fields(b: &mut Build<'_>) -> Vec<wire::RoomField> {
    if !load(&mut b.ui.fields).notes {
        return Vec::new();
    }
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
        .focused()
        .build(),
    ]
}

/// Under the title: the faint "Add note" line while the note is closed.
pub(super) fn under(b: &mut Build<'_>) -> Vec<wire::RoomBlock> {
    if load(&mut b.ui.fields).notes {
        return Vec::new();
    }
    vec![
        blocks::row(
            &mut b.sel,
            "capture/add-note",
            &words::capture_notes(EN),
            Handler::Tag(format!("{PREFIX}notes")),
        )
        .dimmed()
        .indent()
        .into_block(),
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
    } else if let Some(day) = day_of(b, &staged.due) {
        parts.push(civil::relative_day(EN, &day, &today));
    }
    if !staged.remind.is_empty() && !typed_date {
        parts.push(fill(
            &words::capture_remind_at(EN),
            &[("time", &civil::time_for(EN, &staged.remind, HourCycle::H24))],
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

fn day_of(b: &Build<'_>, due: &str) -> Option<String> {
    let today = b.door.today();
    match due {
        "today" => Some(today),
        "tomorrow" => Some(b.door.shift_day(&today, 1)),
        "week" => Some(b.door.shift_day(&today, 7)),
        _ => None,
    }
}

/// The toolbar docked on the keyboard, and the panel of the key that is open above it, as the
/// page's own pinned section so both shells float it above the keyboard. `home` is the list the
/// row files into; `understood` lights Date for a date read from the typed title.
pub(super) fn keys(b: &mut Build<'_>, understood: bool, home: &str) -> wire::RoomBlock {
    let staged = load(&mut b.ui.fields);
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
                let on = staged.due == name;
                key(b, &format!("due:{name}"), label, "", on)
            });
            out.push(blocks::action_pills(days.to_vec()));
        }
        "remind" => {
            let times = TIMES.map(|time| {
                let on = staged.remind == time;
                key(
                    b,
                    &format!("remind:{time}"),
                    civil::time_for(EN, time, HourCycle::H24),
                    "",
                    on,
                )
            });
            out.push(blocks::action_pills(times.to_vec()));
        }
        "list" => {
            let chosen = if staged.list.is_empty() {
                home.to_owned()
            } else {
                staged.list.clone()
            };
            let mut choices = vec![(INBOX.to_owned(), crate::strings::reminders::inbox_title(EN))];
            if let Ok(answer) = b.run(&reads::LISTS, &Args::new()) {
                choices.extend(
                    answer
                        .rows
                        .into_iter()
                        .take(LIST_ROWS)
                        .map(|list| (list.id, list.title)),
                );
            }
            for (id, title) in choices {
                let selected = chosen == id || (chosen.is_empty() && id == INBOX);
                out.push(
                    blocks::row(
                        &mut b.sel,
                        &format!("capture/list/{id}"),
                        &title,
                        Handler::Tag(format!("{PREFIX}list:{id}:{title}")),
                    )
                    .picking(selected)
                    .into_block(),
                );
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
            understood || !staged.due.is_empty(),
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
    ];
    out.push(blocks::toolbar(keys));
    blocks::section(&mut b.sel, "section/capture-keys", "")
        .pinned()
        .blocks(out)
        .into_block()
}

/// Answers the bar's own tags; `None` for any other tag.
pub(super) fn on(e: &mut Event<'_>, tag: &str) -> Option<Outcome> {
    let name = tag.strip_prefix(PREFIX)?;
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
        "notes" => staged.notes = true,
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
            if let Some(due) = name.strip_prefix("due:") {
                staged.due = if staged.due == due {
                    String::new()
                } else {
                    due.to_owned()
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
    let day = match staged.due.as_str() {
        "today" => Some(today.clone()),
        "tomorrow" => Some(e.door.shift_day(&today, 1)),
        "week" => Some(e.door.shift_day(&today, 7)),
        _ => None,
    };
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
