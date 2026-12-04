//! The `@` sheet (#1219 D1): the items a mention may name, offered as the member types `@` or `[[`
//! in a note or in any text field that takes mentions. A pick writes `[[Title]]` and is pinned to
//! the item (`Fields::pick_mention`); the save carries the pins as `mentions`.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::notes as reads;
use centraid_domain::read::Args;

use super::screen::Build;
use super::selector::Handler;

const SHOWN: usize = 8;

fn prefix_upper(prefix: &str) -> String {
    let mut upper = prefix.to_owned();
    upper.push('\u{10FFFF}');
    upper
}

/// Items whose title starts with `query`, every kind a mention may name, by title.
pub fn candidates(b: &mut Build<'_>, query: &str) -> Vec<reads::SuggestCandidate> {
    let upper = prefix_upper(query);
    let mut found: Vec<reads::SuggestCandidate> = Vec::new();
    for kind in reads::MENTION_KINDS {
        if let Ok(answer) = b.run(
            &reads::MENTION_SUGGEST,
            &Args::new()
                .text("kind", *kind)
                .text("prefix", query)
                .text("upper", &upper),
        ) {
            found.extend(answer.rows);
        }
    }
    found.sort_by_key(|c| c.title.to_lowercase());
    found.truncate(SHOWN);
    found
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
    let candidates = candidates(b, &query)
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
