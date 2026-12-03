//! What a page is connected to, and how a connection comes off. A connection is made by `@` in
//! a text field (`room::mention`); there is no other way to add one.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::entity as entity_reads;
use centraid_domain::read::Args;
use serde_json::json;

use super::blocks;
use super::screen::{Build, Event, Outcome};
use super::selector::{Act, Handler};
use crate::strings::{Locale, fill, shared};
use centraid_search::{Answer as SearchAnswer, SearchRequest};

const EN: Locale = Locale::En;

/// What a page is connected to: the links made by hand (each with a trailing ✕) and the notes that
/// name it in their words ("Mentioned in", each with a "Remove mention" ✕). The one builder every
/// app's detail page uses, so a link comes off the same way everywhere.
pub struct Connected {
    pub linked: Option<wire::RoomBlock>,
    pub mentioned: Option<wire::RoomBlock>,
    /// Words that write this item's exact name without linking it: a suggestion, one tap to link.
    pub unlinked: Option<wire::RoomBlock>,
}

/// # Errors
/// The sentence of the read that failed.
pub fn connected(b: &mut super::screen::Build<'_>, id: &str) -> Result<Connected, String> {
    let links = b
        .run(&entity_reads::LINKED, &Args::new().text("id", id))
        .map_err(|refused| refused.0)?;
    let mut rows = Vec::new();
    for target_id in links.rows {
        let Some(target) = b
            .run(
                &entity_reads::META_BY_ID,
                &Args::new().text("id", &target_id),
            )
            .map_err(|refused| refused.0)?
            .rows
            .into_iter()
            .next()
        else {
            continue;
        };
        let label = fill(&shared::link_remove_named(EN), &[("title", &target.title)]);
        rows.push(
            blocks::row(
                &mut b.sel,
                &format!("linked/{}", target.id),
                &target.title,
                Handler::Open(super::home::route_for_entity(&target.kind, &target.id)),
            )
            .meta(&kind_word(&target.kind))
            .remove_key(
                &mut b.sel,
                &format!("linked/{}/remove", target.id),
                &label,
                Handler::Tag(format!("link:remove:{}", target.id)),
            )
            .build(),
        );
    }
    let linked = (!rows.is_empty()).then(|| blocks::linked(rows, None));
    let mentions = b
        .run(&entity_reads::MENTIONED_IN, &Args::new().text("id", id))
        .map_err(|refused| refused.0)?;
    let mentioned = (!mentions.rows.is_empty()).then(|| {
        let rows = mentions
            .rows
            .iter()
            .map(|note| {
                let label = fill(&shared::mention_remove_named(EN), &[("title", &note.title)]);
                blocks::row(
                    &mut b.sel,
                    &format!("backlink/{}", note.id),
                    &note.title,
                    Handler::Open(format!("notes/note/{}", note.id)),
                )
                .remove_key(
                    &mut b.sel,
                    &format!("backlink/{}/remove", note.id),
                    &label,
                    Handler::Tag(format!("mention:remove:{}", note.id)),
                )
                .build()
            })
            .collect();
        blocks::mentioned_in(&shared::footer_mentioned(EN), rows)
    });
    let unlinked = unlinked_mentions(b, id);
    Ok(Connected {
        linked,
        mentioned,
        unlinked,
    })
}

fn kind_word(kind: &str) -> String {
    match kind {
        "document" => shared::link_kind_document(EN),
        "note" => shared::link_kind_note(EN),
        "person" => shared::link_kind_person(EN),
        "event" => shared::link_kind_event(EN),
        "photo" => shared::link_kind_photo(EN),
        "task" => shared::link_kind_task(EN),
        "transaction" => shared::link_kind_transaction(EN),
        "workout" => shared::link_kind_workout(EN),
        "locker_item" => shared::link_kind_locker_item(EN),
        _ => shared::link_kind_item(EN),
    }
}

pub fn handle_unlink(e: &mut Event<'_>, tag: &str, source: &str) -> Option<Outcome> {
    let act = if let Some(note) = tag.strip_prefix("mention:add:") {
        Act::new(
            "link.add_mention",
            json!({"source": note, "target": source}),
        )
    } else if let Some(target) = tag.strip_prefix("link:remove:") {
        Act::new("link.remove", json!({"a": source, "b": target}))
    } else {
        let note = tag.strip_prefix("mention:remove:")?;
        Act::new(
            "link.remove_mention",
            json!({"source": note, "target": source}),
        )
    };
    Some(match e.door.act(&act) {
        Ok(done) => Outcome::done(&done.sentence, done.undo),
        Err(_) => Outcome::refuse(&shared::link_unavailable(EN)),
    })
}

const UNLINKED_SEARCH: usize = 12;
const UNLINKED_SHOWN: usize = 5;

/// Items whose own words write this item's exact title plain: the vault's search finds the
/// candidates, and the words themselves say whether the name is there (`entity.names_plainly`).
fn unlinked_mentions(b: &mut Build<'_>, id: &str) -> Option<wire::RoomBlock> {
    let title = b
        .run(&entity_reads::META_BY_ID, &Args::new().text("id", id))
        .ok()?
        .rows
        .into_iter()
        .next()?
        .title;
    if title.trim().is_empty() {
        return None;
    }
    let request = SearchRequest::across(Vec::<String>::new(), title.clone(), UNLINKED_SEARCH)
        .excluding(vec![id.to_owned()]);
    let SearchAnswer::Data { page, .. } = b.door.search_page(&request).ok()? else {
        return None;
    };
    let mut rows = Vec::new();
    for hit in page.rows {
        if rows.len() >= UNLINKED_SHOWN {
            break;
        }
        let names = b.run(
            &entity_reads::NAMES_PLAINLY,
            &Args::new()
                .text("id", &hit.id)
                .text("title", &title)
                .text("target", id),
        );
        let Some(source) = names.ok().and_then(|answer| answer.rows.into_iter().next()) else {
            continue;
        };
        rows.push(
            blocks::row(
                &mut b.sel,
                &format!("unlinked/{}", source.id),
                &source.title,
                Handler::Tag(format!("mention:add:{}", source.id)),
            )
            .meta(&kind_word(&hit.entity))
            .trailing(&shared::link_it(EN), wire::RoomTone::Accent)
            .build(),
        );
    }
    (!rows.is_empty()).then(|| blocks::mentioned_in(&shared::footer_unlinked(EN), rows))
}
