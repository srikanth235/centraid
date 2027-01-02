//! The `@` sheet (#1219 D1): the items a mention may name, offered as the member types `@` or `[[`
//! in a note or in any text field that takes mentions. A pick writes `[[Title]]` and is pinned to
//! the item (`Fields::pick_mention`); the save carries the pins as `mentions`.

use std::collections::BTreeSet;

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::notes as reads;

use centraid_domain::read::Args;
use centraid_vault::model::fold_label;

use super::screen::Build;
use super::selector::Handler;
use crate::strings::{Locale, fill, shared};

pub fn candidates(b: &mut Build<'_>, query: &str) -> Result<Vec<reads::SuggestCandidate>, String> {
    candidates_of(b, query, 8)
}

pub(super) fn candidates_of(
    b: &mut Build<'_>,
    query: &str,
    limit: usize,
) -> Result<Vec<reads::SuggestCandidate>, String> {
    match b
        .door
        .search_page(&centraid_search::SearchRequest::mentions(query, limit))
    {
        Ok(centraid_search::Answer::Data { page, .. }) => Ok(page
            .rows
            .into_iter()
            .filter(|r| r.entity != "locker_item")
            .map(|r| reads::SuggestCandidate {
                id: r.id,
                kind: r.entity,
                title: r.title,
            })
            .collect()),
        _ => Err(super::search_view::unavailable()),
    }
}

/// The sheet of `field`, when the member is typing a trigger in it. `scope` names the shell
/// identity of its rows.
pub fn field_sheet(b: &mut Build<'_>, field: &str) -> Option<wire::RoomNoteMentionSuggest> {
    let (trigger, query) =
        b.ui.fields
            .mention_sheet(field)
            .map(|(t, q)| (t.to_owned(), q.to_owned()))?;
    Some(sheet(b, &format!("mention:{field}"), trigger, query))
}

/// Field `field` takes mentions: its sheet while one is being typed in it.
pub fn take(b: &mut Build<'_>, field: &str) -> Option<wire::RoomNoteMentionSuggest> {
    b.ui.fields.takes_mentions(field);
    field_sheet(b, field)
}

/// [`field_sheet`] for a room that keeps its own [`super::field::Fields`].
pub fn field_sheet_in(
    b: &mut Build<'_>,
    fields: &super::field::Fields,
    field: &str,
) -> Option<wire::RoomNoteMentionSuggest> {
    let (trigger, query) = fields
        .mention_sheet(field)
        .map(|(t, q)| (t.to_owned(), q.to_owned()))?;
    Some(sheet(b, &format!("mention:{field}"), trigger, query))
}

/// The suggestion list of a `#` being typed: the tags that start with, then contain, the query,
/// then `Create “query”` when no tag is the query itself. Each row taps `suggest-tag:{label}`.
/// `typing` is the word being typed into a text: a tag of that name that only this text wears is
/// the word's own half-saved copy, not an existing tag.
pub fn tag_sheet(
    b: &mut Build<'_>,
    query: String,
    pick: &str,
    skip: &[String],
    typing: Option<&str>,
) -> wire::RoomNoteMentionSuggest {
    let wanted = fold_label(&query);
    let typing = typing.map(fold_label);
    let skip: BTreeSet<_> = skip.iter().map(String::as_str).collect();
    let (tags, unavailable) = match b.all(&centraid_domain::apps::notes::TAGS, &Args::new()) {
        Ok(tags) => (
            tags.into_iter()
                .filter(|tag| tag.uses > 1 || Some(fold_label(&tag.title)) != typing)
                .collect(),
            String::new(),
        ),
        Err(_) => (Vec::new(), super::search_view::unavailable()),
    };
    let exact = tags.iter().any(|tag| fold_label(&tag.title) == wanted);
    let (mut starts, mut contains) = (Vec::new(), Vec::new());
    for tag in tags {
        let folded = fold_label(&tag.title);
        if skip.contains(folded.as_str()) {
            continue;
        }
        if folded.starts_with(&wanted) {
            starts.push(tag);
        } else if folded.contains(&wanted) {
            contains.push(tag);
        }
    }
    starts.extend(contains);
    starts.truncate(8);
    let mut candidates: Vec<wire::RoomNoteMentionCandidate> = starts
        .into_iter()
        .map(|tag| {
            let title = tag.title;
            // A tag chip binds to the selected identity. In a note the pick simply types a word.
            let action = if pick == super::organize::TAG_PICK {
                format!("tag-field:pick:{}:{title}", tag.id)
            } else {
                format!("{pick}{title}")
            };
            wire::RoomNoteMentionCandidate {
                selector_id: b.sel.on(action.clone(), Handler::Tag(action)),
                noun: String::new(),
                icon: "Tag".to_owned(),
                app_key: "graphite".to_owned(),
                title: format!("#{title}"),
            }
        })
        .collect();
    if !wanted.is_empty() && !exact {
        candidates.push(wire::RoomNoteMentionCandidate {
            selector_id: b.sel.on(
                format!("{pick}{query}"),
                Handler::Tag(format!("{pick}{query}")),
            ),
            noun: String::new(),
            icon: "Plus".to_owned(),
            app_key: "notes".to_owned(),
            title: fill(&shared::create_tag(Locale::En), &[("name", &query)]),
        });
    }
    wire::RoomNoteMentionSuggest {
        trigger: "#".to_owned(),
        query,
        candidates,
        unavailable,
    }
}

fn kind_rank(kind: &str) -> u8 {
    match kind {
        "person" => 0,
        "note" => 1,
        "document" => 2,
        "task" => 3,
        "event" => 4,
        _ => 5,
    }
}

/// A sheet whose rows tap `{tag_prefix}:{id}:{title}`: people first, then notes, documents,
/// reminders and events, each kind in the order the search ranked it.
pub fn sheet(
    b: &mut Build<'_>,
    tag_prefix: &str,
    trigger: String,
    query: String,
) -> wire::RoomNoteMentionSuggest {
    let (candidates, unavailable) = match candidates(b, &query) {
        Ok(rows) => (rows, String::new()),
        Err(message) => (Vec::new(), message),
    };
    let mut candidates = candidates;
    candidates.sort_by_key(|c| kind_rank(&c.kind));
    let candidates = candidates
        .into_iter()
        .map(|c| wire::RoomNoteMentionCandidate {
            selector_id: b.sel.on(
                format!("{tag_prefix}/{}", c.id),
                Handler::Tag(format!("{tag_prefix}:{}:{}", c.id, c.title)),
            ),
            noun: super::home::kind_label(&c.kind),
            icon: super::search_view::kind_icon(&c.kind).to_owned(),
            app_key: super::search_view::app_of(&c.kind).to_owned(),
            title: c.title,
        })
        .collect();
    wire::RoomNoteMentionSuggest {
        trigger,
        query,
        candidates,
        unavailable,
    }
}

/// A tap on a sheet row of any of `names`: `Some(true)` when it was a pick that changed a field.
pub fn pick_any(fields: &mut super::field::Fields, names: &[&str], tag: &str) -> Option<bool> {
    names.iter().find_map(|name| pick(fields, name, tag))
}

/// A tap on a sheet row of field `field`: `Some(true)` when it was a pick that changed the field.
pub fn pick(fields: &mut super::field::Fields, field: &str, tag: &str) -> Option<bool> {
    let rest = tag
        .strip_prefix("mention:")?
        .strip_prefix(field)?
        .strip_prefix(':')?;
    let (id, title) = rest.split_once(':')?;
    Some(fields.pick_mention(field, id, title))
}
