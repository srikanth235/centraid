//! What a page is connected to, and how a connection comes off. A connection is made by `@` in
//! a text field (`room::mention`); a page has no Add link. The one other way is the quick-add
//! row's Link key (`reminders_staged`), which stages a link before the reminder exists.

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
    /// "Around this": what else is dated the same day, read-only.
    pub around: Option<wire::RoomBlock>,
}

/// How many items "Around this" shows.
const AROUND_SHOWN: usize = 8;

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
            .mark(blocks::glyph_mark(
                super::search_view::kind_icon(&target.kind),
                super::search_view::app_of(&target.kind),
            ))
            .remove_key(
                &mut b.sel,
                &format!("linked/{}/remove", target.id),
                &label,
                Handler::Tag(format!("link:remove:{}", target.id)),
            )
            .build(),
        );
    }
    let linked = (!rows.is_empty()).then(|| blocks::linked(rows));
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
    let around = around(b, id)?;
    Ok(Connected {
        linked,
        mentioned,
        unlinked,
        around,
    })
}

/// A civil day's start and end in the vault's zone, in milliseconds.
fn day_bounds(b: &Build<'_>, day: &str) -> Option<(i64, i64)> {
    use centraid_vault::time::zone::parse_wall_iso;
    let zone = b
        .door
        .time_zone()
        .or_else(|| centraid_vault::time::FireZone::named("UTC").ok())?;
    let start = |day: &str| -> Option<i64> {
        let wall = parse_wall_iso(&format!("{day}T00:00"))?;
        centraid_vault::time::recurrence::parse_instant_ms(
            &zone.resolve_wall_time_forward(wall).instant,
        )
    };
    let next = crate::kit::civil::plus_days(day, 1)?;
    Some((start(day)?, start(&next)?))
}

/// "Around this": what else is dated on the page's own day (the same day only), read-only: a tap
/// opens the item and nothing links by itself. Capped by the read's own bound and by [`AROUND_SHOWN`].
fn around(b: &mut Build<'_>, id: &str) -> Result<Option<wire::RoomBlock>, String> {
    let page = Args::new().text("id", id);
    let Some(meta) = b
        .run(&entity_reads::META_BY_ID, &page)
        .map_err(|refused| refused.0)?
        .rows
        .into_iter()
        .next()
    else {
        return Ok(None);
    };
    // A Locker item is never suggested and has no suggestions: what it holds stays where it is.
    if meta.kind == "locker_item" {
        return Ok(None);
    }
    let anchor = b
        .run(&entity_reads::AROUND_ANCHOR, &page)
        .map_err(|refused| refused.0)?
        .rows
        .into_iter()
        .next();
    let local = |b: &Build<'_>, iso: &str| {
        let wall = b.door.wall_time(iso).unwrap_or_else(|| iso.to_owned());
        wall.get(..10).map(str::to_owned)
    };
    let day = match anchor {
        Some(entity_reads::AroundAnchor {
            text: Some(text), ..
        }) => text.get(..10).map(str::to_owned),
        Some(entity_reads::AroundAnchor { ms: Some(ms), .. }) => {
            local(b, &centraid_vault::clock::format_iso_ms(ms))
        }
        _ => local(b, &meta.created_at),
    };
    let Some(day) = day else {
        return Ok(None);
    };
    let (Some((from, to)), Some(prev), Some(next)) = (
        day_bounds(b, &day),
        crate::kit::civil::plus_days(&day, -1),
        crate::kit::civil::plus_days(&day, 1),
    ) else {
        return Ok(None);
    };
    let found = b
        .run(
            &entity_reads::AROUND_DAY,
            &Args::new()
                .text("id", id)
                .day("prev", &prev)
                .day("day", &day)
                .day("next", &next)
                .int("from_ms", from)
                .int("to_ms", to),
        )
        .map_err(|refused| refused.0)?
        .rows;
    let mut rows = Vec::new();
    for candidate in found.into_iter().take(AROUND_SHOWN) {
        let Some(target) = b
            .run(
                &entity_reads::META_BY_ID,
                &Args::new().text("id", &candidate.id),
            )
            .map_err(|refused| refused.0)?
            .rows
            .into_iter()
            .next()
        else {
            continue;
        };
        rows.push(
            blocks::row(
                &mut b.sel,
                &format!("around/{}", target.id),
                &target.title,
                Handler::Open(super::home::route_for_entity(&target.kind, &target.id)),
            )
            .trailing(&kind_word(&target.kind), wire::RoomTone::Neutral)
            .build(),
        );
    }
    Ok((!rows.is_empty()).then(|| blocks::mentioned_in(&shared::around_heading(EN), rows)))
}

pub(super) fn kind_word(kind: &str) -> String {
    match kind {
        "document" => shared::link_kind_document(EN),
        "note" => shared::link_kind_note(EN),
        "person" => shared::link_kind_person(EN),
        "account" => shared::link_kind_account(EN),
        "place" => shared::link_kind_place(EN),
        "event" => shared::link_kind_event(EN),
        "photo" => shared::link_kind_photo(EN),
        "task" => shared::link_kind_task(EN),
        "transaction" | "txn" => shared::link_kind_transaction(EN),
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

const UNLINKED_KINDS: [&str; 6] = ["note", "event", "task", "touch", "workout", "txn"];
const UNLINKED_SEARCH: usize = 12;
const UNLINKED_SHOWN: usize = 5;

fn unlinked_search(id: &str, title: &str) -> SearchRequest {
    SearchRequest::across(
        UNLINKED_KINDS.iter().map(|kind| (*kind).to_owned()),
        title,
        UNLINKED_SEARCH,
    )
    .direct()
    .excluding(vec![id.to_owned()])
}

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
    let request = unlinked_search(id, &title);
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
        let name = if source.title.trim().is_empty() {
            shared::trash_untitled(EN)
        } else {
            source.title
        };
        rows.push(
            blocks::row(
                &mut b.sel,
                &format!("unlinked/{}", source.id),
                &name,
                Handler::Tag(format!("mention:add:{}", source.id)),
            )
            .trailing(&shared::link_it(EN), wire::RoomTone::Accent)
            .build(),
        );
    }
    (!rows.is_empty()).then(|| blocks::mentioned_in(&shared::footer_unlinked(EN), rows))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unlinked_mentions_search_only_text_sources_and_exclude_the_target() {
        let request = unlinked_search("photo-1", "Morning walk");
        assert_eq!(request.kinds.len(), UNLINKED_KINDS.len());
        assert_eq!(request.kinds, UNLINKED_KINDS.map(str::to_owned));
        assert_eq!(request.page.limit, UNLINKED_SEARCH);
        assert_eq!(request.excluded_ids, vec!["photo-1".to_owned()]);
        assert!(!request.include_related);
    }
}
