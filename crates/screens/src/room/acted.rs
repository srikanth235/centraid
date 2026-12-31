//! What a finished action says: the thing by name, then what happened to it.

use centraid_domain::action::ActionDecl;
use centraid_domain::apps::{Held, entity, shared};
use centraid_domain::read::Args;
use serde_json::Value;

use super::door::Door;
use super::trash;
use crate::strings::{Locale, fill, pdf, reminders, room as words};

const EN: Locale = Locale::En;
const LONGEST: usize = 28;

pub(super) struct Subject {
    title: String,
    kind: String,
    ids: Vec<String>,
}

fn text(input: &Value, field: &str) -> Option<String> {
    input
        .get(field)
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .map(str::to_owned)
}

fn named_ids(command: &str, input: &Value) -> Vec<String> {
    if let Some(ids) = input.get("ids").and_then(Value::as_array) {
        return ids
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
    }
    let fields: &[&str] = match command {
        "link.add" | "link.remove" => &["b"],
        "edge.add" | "edge.remove" if text(input, "rel").as_deref() == Some("contains") => {
            &["from"]
        }
        "edge.add" | "edge.remove" => &["to"],
        "concept.merge" | "person.merge" | "place.merge" => &["into"],
        _ => &["id", "entity_id"],
    };
    fields
        .iter()
        .find_map(|field| text(input, field))
        .into_iter()
        .collect()
}

impl Subject {
    pub(super) fn told(decl: &ActionDecl, input: &Value) -> Self {
        Self {
            title: text(input, "title").unwrap_or_default(),
            kind: decl.kind.to_owned(),
            ids: named_ids(decl.command, input),
        }
    }

    /// Read before the action: what it is about may be gone, or renamed, after it.
    pub(super) fn read(door: &dyn Door, decl: &ActionDecl, input: &Value) -> Self {
        let mut subject = Self::told(decl, input);
        if !subject.title.is_empty() {
            return subject;
        }
        let Ok(reader) = door.reader() else {
            return subject;
        };
        let subjects = subject.ids.iter().map_while(|id| {
            let found = reader.run(&entity::ACTION_SUBJECT, &Args::new().text("id", id));
            found.ok()?.rows.into_iter().next()
        });
        let mut kinds = Vec::new();
        if let ("purge", [id]) = (decl.verb, subject.ids.as_slice())
            && let Ok(found) = reader.run(&shared::TRASHED, &Args::new().text("id", id))
            && let Some(gone) = found.rows.into_iter().next()
        {
            subject.title = gone.title;
            kinds.push(if gone.is_video {
                "video".to_owned()
            } else {
                gone.kind
            });
        }
        for (kind, title) in subjects {
            if kinds.is_empty() {
                subject.title = title;
            }
            if !kinds.contains(&kind) {
                kinds.push(kind);
            }
            if kinds.len() > 1 {
                break;
            }
        }
        if let [kind] = kinds.as_slice() {
            subject.kind.clone_from(kind);
        }
        if let ([id], "workout") = (subject.ids.as_slice(), subject.kind.as_str())
            && let Some(name) = super::health::name_of(door, id)
        {
            subject.title = name;
        }
        subject
    }

    /// Where something went: a plain name, since only the thing itself is quoted.
    fn place(&self) -> String {
        if self.title.trim().is_empty() {
            trash::noun(&self.kind)
        } else {
            shortened(&self.title)
        }
    }

    fn what(&self) -> String {
        named(&self.title, &self.kind, self.ids.len())
    }
}

/// “Rent”, "3 reminders", or what an untitled thing is.
pub(super) fn named(title: &str, kind: &str, count: usize) -> String {
    if count > 1 {
        trash::counted(&Held {
            kind: kind.to_owned(),
            count: i64::try_from(count).unwrap_or(i64::MAX),
        })
    } else if title.trim().is_empty() {
        capital(&trash::noun(kind))
    } else {
        quoted(title)
    }
}

fn capital(word: &str) -> String {
    let mut letters = word.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

/// A long title gives way so that what happened stays in view.
pub(super) fn shortened(title: &str) -> String {
    let title = title.trim();
    if title.chars().count() > LONGEST {
        let head: String = title.chars().take(LONGEST).collect();
        let whole = head
            .rsplit_once(' ')
            .map_or(head.as_str(), |(words, _)| words);
        format!("{}…", whole.trim_end())
    } else {
        title.to_owned()
    }
}

fn quoted(title: &str) -> String {
    fill(&words::acted_title(EN), &[("title", &shortened(title))])
}

pub(super) fn sentence(
    door: &dyn Door,
    decl: &ActionDecl,
    subject: Subject,
    input: &Value,
    output: &Value,
) -> String {
    if decl.command == "entity.empty_trash"
        && let Some(n) = output.get("purged").and_then(Value::as_u64)
    {
        return if n == 0 {
            crate::strings::shared::trash_none_deleted(EN)
        } else {
            crate::strings::shared::trash_deleted(EN, n)
        };
    }
    if output.get("kept_next") == Some(&Value::Bool(true)) {
        return reminders::status_next_kept(EN);
    }
    if decl.command == "photo.add"
        && output.get("deduped") == Some(&Value::Bool(true))
        && input.get("attach_to").is_none()
        && input.get("home").is_none()
    {
        return if output.get("trashed") == Some(&Value::Bool(true)) {
            crate::strings::photos::already_trashed(EN)
        } else {
            crate::strings::photos::already_saved(EN)
        };
    }
    let subject = if decl.verb == "restore" {
        Subject::read(door, decl, input)
    } else {
        subject
    };
    let status = input.get("status").and_then(Value::as_str);
    let flag = input.get("flag").and_then(Value::as_str);
    let filed = text(input, "rel").as_deref() == Some("contains");
    let template = match (decl.command, decl.verb) {
        ("alert.snooze", _) => words::acted_snoozed(EN),
        ("person.set_birthday_alerts", _) => crate::strings::people::birthdays_saved(EN),
        ("event.set_new_alerts", _) => crate::strings::calendar::new_alerts_saved(EN),
        ("event.edit", _) if status == Some("confirmed") => words::acted_brought_back(EN),
        ("flag.set", _) if flag == Some("archived") => words::acted_archived(EN),
        ("flag.clear", _) if flag == Some("archived") => words::acted_unarchived(EN),
        ("flag.set", _) => words::acted_starred(EN),
        ("flag.clear", _) => words::acted_unstarred(EN),
        ("edge.add", _) if filed => words::acted_added_to(EN),
        ("edge.remove", _) if filed => words::acted_removed_from(EN),
        ("edge.add" | "link.add", _) => words::acted_linked(EN),
        ("edge.remove" | "link.remove", _) => words::acted_unlinked(EN),
        ("task_list.section_add", _) => reminders::section_added(EN),
        ("task_list.section_edit", _) => reminders::section_renamed(EN),
        ("task_list.section_remove", _) => reminders::section_removed(EN),
        ("document.set_signature", _) if input["sealed"].is_null() => pdf::signature_gone(EN),
        ("document.set_signature", _) => pdf::signature_kept(EN),
        (_, "restore_version") => crate::strings::shared::version_restored(EN),
        ("transaction.respond_repeat", _) if text(input, "decision").as_deref() == Some("skip") => {
            crate::strings::money::repeat_skipped(EN)
        }
        ("transaction.respond_repeat", _) => crate::strings::money::due_added(EN),
        ("transaction.stop_repeat", _) => crate::strings::money::repeat_stopped(EN),
        (_, "unlink_transfer") => crate::strings::money::transfer_unlinked(EN),
        (_, "trash") => words::acted_trashed(EN),
        (_, "purge" | "delete") => words::acted_deleted(EN),
        (_, "restore") => words::acted_restored(EN),
        (_, "move") => words::acted_moved(EN),
        (_, "retitle" | "rename") => words::acted_renamed(EN),
        (_, "merge") => words::acted_merged(EN),
        (_, "complete") => words::acted_completed(EN),
        (_, "reopen") => words::acted_reopened(EN),
        (_, "cancel") => words::acted_canceled(EN),
        (_, "add" | "create" | "create_text" | "create_pdf" | "log" | "propose") => {
            words::acted_added(EN)
        }
        _ => words::acted_saved(EN),
    };
    let when = if decl.command == "alert.snooze" {
        super::snooze::at(door, &text(input, "until").unwrap_or_default())
    } else {
        String::new()
    };
    fill(
        &template,
        &[
            ("what", &subject.what()),
            ("place", &subject.place()),
            ("when", &when),
        ],
    )
}
