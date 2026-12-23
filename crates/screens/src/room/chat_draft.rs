//! What is typed in a chat's box and not sent yet, kept on this phone for each chat.

use centraid_domain::apps::chat as reads;
use centraid_domain::read::Args;
use serde_json::{Map, Value, json};

use super::door::Door;
use super::draft;

const KIND: &str = "chat";
/// The place a new chat's words are kept: it has no thread yet.
const NEW: &str = "";

fn texts(door: &dyn Door) -> Map<String, Value> {
    draft::read(door, KIND)
        .and_then(|held| held.get("texts").and_then(Value::as_object).cloned())
        .unwrap_or_default()
}

pub(super) fn text(door: &dyn Door, thread: Option<&str>) -> String {
    texts(door)
        .get(thread.unwrap_or(NEW))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// Keep `typed` for `thread`, or forget what was kept once the box is empty.
pub(super) fn keep(door: &dyn Door, thread: Option<&str>, typed: &str) {
    let mut texts = texts(door);
    let thread = thread.unwrap_or(NEW);
    if typed.trim().is_empty() {
        texts.remove(thread);
    } else {
        texts.insert(thread.to_owned(), json!(typed));
    }
    store(
        door,
        &texts,
        typed.trim().is_empty().then_some("").unwrap_or(thread),
    );
}

fn store(door: &dyn Door, texts: &Map<String, Value>, latest: &str) {
    if texts.is_empty() {
        draft::clear(door, KIND);
    } else {
        draft::write(door, KIND, &json!({ "texts": texts, "latest": latest }));
    }
}

/// The saved chat whose box was typed in last and not sent: Chat opens on it. The words of a chat
/// that is gone are forgotten here.
pub(super) fn thread(door: &dyn Door) -> Option<String> {
    let held = draft::read(door, KIND)?;
    let latest = held
        .get("latest")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let reader = door.reader().ok()?;
    let mut texts = texts(door);
    let before = texts.len();
    texts.retain(|thread, _| {
        thread == NEW
            || reader
                .run(&reads::THREAD_BY_ID, &Args::new().text("id", thread))
                .is_ok_and(|page| !page.rows.is_empty())
    });
    if texts.len() != before {
        store(door, &texts, latest);
    }
    (latest != NEW && texts.contains_key(latest)).then(|| format!("chat/{latest}"))
}
