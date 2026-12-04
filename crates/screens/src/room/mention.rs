//! The `@` sheet (#1219 D1): the items a mention may name, offered as the member types `@` or `[[`
//! in a note or in any text field that takes mentions. A pick writes `[[Title]]` and is pinned to
//! the item (`Fields::pick_mention`); the save carries the pins as `mentions`.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::notes as reads;

use super::screen::Build;
use super::selector::Handler;

pub fn candidates(b: &mut Build<'_>, query: &str) -> Result<Vec<reads::SuggestCandidate>, String> {
    match b
        .door
        .search_page(&centraid_search::SearchRequest::mentions(query, 8))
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

/// A sheet whose rows tap `{tag_prefix}:{id}:{title}`.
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
