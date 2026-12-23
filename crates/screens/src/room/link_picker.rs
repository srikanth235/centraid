//! What a page is connected to, and how a connection comes off. A connection is made by `@` in
//! a text field (`room::mention`); a page has no Add link. The one other way is the quick-add
//! row's Link key (`reminders_staged`), which stages a link before the reminder exists.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::entity as entity_reads;
use centraid_domain::read::Args;
use serde_json::json;

use super::blocks;
use super::door::Door;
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

const AROUND_SHOWN: usize = 3;
const AROUND_PAGE: usize = 25;
const AROUND_ALL: &str = "around:all";
const AROUND_SECTION: &str = "around";
const AROUND_NEXT: &str = "next:around";
const MENTIONED_SECTION: &str = "mentioned";
const MENTIONED_NEXT: &str = "next:mentioned";

/// # Errors
/// The sentence of the read that failed.
pub fn connected(b: &mut super::screen::Build<'_>, id: &str) -> Result<Connected, String> {
    let links = b
        .all(&entity_reads::LINKED, &Args::new().text("id", id))
        .map_err(|refused| refused.0)?;
    let mut rows = Vec::new();
    for target_id in links {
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
        let route = route_from(b, id, &target.kind, &target.id);
        rows.push(
            blocks::row(
                &mut b.sel,
                &format!("linked/{}", target.id),
                &target.title,
                Handler::Open(route),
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
        .pages(
            &entity_reads::MENTIONED_IN,
            &Args::new().text("id", id),
            entity_reads::MENTIONED_IN.decl.bound + b.ui.mentions_loaded,
            super::screen::LastPage::Keep,
        )
        .map_err(|refused| refused.0)?;
    let mentioned = (!mentions.rows.is_empty()).then(|| {
        let rows = mentions
            .rows
            .iter()
            .map(|source| {
                let title = if source.title.is_empty() {
                    kind_word(&source.kind)
                } else {
                    source.title.clone()
                };
                let label = fill(&shared::mention_remove_named(EN), &[("title", &title)]);
                let route = route_from(b, id, &source.kind, &source.id);
                blocks::row(
                    &mut b.sel,
                    &format!("backlink/{}", source.id),
                    &title,
                    Handler::Open(route),
                )
                .remove_key(
                    &mut b.sel,
                    &format!("backlink/{}/remove", source.id),
                    &label,
                    Handler::Tag(format!("mention:remove:{}", source.id)),
                )
                .build()
            })
            .collect();
        let next_page_selector_id = if mentions.next.is_some() {
            b.sel.next_page("mentioned/more", MENTIONED_SECTION)
        } else {
            String::new()
        };
        blocks::block(wire::room_block::Kind::MentionedIn(wire::RoomMentionedIn {
            heading: shared::footer_mentioned(EN),
            items: rows,
            next_page_selector_id,
            ..Default::default()
        }))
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

/// "Around this": the three items nearest in time to the page's own moment, read-only.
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
    if meta.kind == "locker_item" {
        return Ok(None);
    }
    let anchor = b
        .run(&entity_reads::AROUND_ANCHOR, &page)
        .map_err(|refused| refused.0)?
        .rows
        .into_iter()
        .next();
    let (stored, written_day) = match anchor {
        Some(entity_reads::AroundAnchor {
            text: Some(text), ..
        }) => (text.clone(), text.get(..10).map(str::to_owned)),
        Some(entity_reads::AroundAnchor { ms: Some(ms), .. }) => {
            let iso = centraid_vault::clock::format_iso_ms(ms);
            (iso.clone(), local_day(b, &iso))
        }
        _ => (meta.created_at.clone(), local_day(b, &meta.created_at)),
    };
    let Some(day) = written_day else {
        return Ok(None);
    };
    let (Some((from, to)), Some(prev), Some(next)) = (
        day_bounds(b, &day),
        crate::kit::civil::plus_days(&day, -1),
        crate::kit::civil::plus_days(&day, 1),
    ) else {
        return Ok(None);
    };
    let day = Day {
        prev,
        day,
        next,
        from,
        to,
    };
    let minutes = wall_minutes(b.door, &stored);
    let moment = Moment {
        minutes,
        seek: seek_ms(&day, &stored, minutes),
    };
    let (found, more) = if b.ui.around_loaded == 0 {
        let found = collapsed(b, id, &day, &moment)?.found;
        let more = found.len() > AROUND_SHOWN;
        let shown = if more {
            closest(b.door, &found, moment.minutes)
                .into_iter()
                .map(|at| found[at].clone())
                .collect()
        } else {
            found
        };
        (shown, more)
    } else {
        let loaded = b.ui.around_loaded;
        let mut found = walk(b, id, &day, loaded + 1)?;
        let more = found.len() > loaded;
        found.truncate(loaded);
        (found, more)
    };
    let mut rows = Vec::new();
    for item in found {
        let Some(target) = b
            .run(&entity_reads::META_BY_ID, &Args::new().text("id", &item.id))
            .map_err(|refused| refused.0)?
            .rows
            .into_iter()
            .next()
        else {
            continue;
        };
        let route = route_from(b, id, &target.kind, &target.id);
        rows.push(
            blocks::row(
                &mut b.sel,
                &format!("around/{}", target.id),
                &target.title,
                Handler::Open(route),
            )
            .trailing(&kind_word(&target.kind), wire::RoomTone::Neutral)
            .build(),
        );
    }
    if rows.is_empty() {
        return Ok(None);
    }
    let mut next_page_selector_id = String::new();
    if more && b.ui.around_loaded == 0 {
        rows.push(
            blocks::row(
                &mut b.sel,
                AROUND_ALL,
                &shared::show_all(EN),
                Handler::Tag(AROUND_ALL.to_owned()),
            )
            .build(),
        );
    } else if more {
        next_page_selector_id = b.sel.next_page("around/more", AROUND_SECTION);
    }
    Ok(Some(blocks::block(wire::room_block::Kind::MentionedIn(
        wire::RoomMentionedIn {
            heading: shared::around_heading(EN),
            items: rows,
            next_page_selector_id,
            ..Default::default()
        },
    ))))
}

/// Where `target` opens from the page of `page_id`.
fn route_from(b: &mut super::screen::Build<'_>, page_id: &str, kind: &str, target: &str) -> String {
    if kind == "touch" {
        super::people::touch_route(b, target, page_id)
    } else {
        super::home::route_for_entity(kind, target)
    }
}

struct Day {
    prev: String,
    day: String,
    next: String,
    from: i64,
    to: i64,
}

struct Moment {
    minutes: Option<i64>,
    seek: i64,
}

struct Gathered {
    found: Vec<entity_reads::SameDay>,
    statements: usize,
}

/// Where to seek in the day: the page's own instant, or the day's start when it has no moment.
fn seek_ms(day: &Day, stored: &str, minutes: Option<i64>) -> i64 {
    let seek = match minutes {
        Some(_) if stored.ends_with('Z') => {
            centraid_vault::clock::parse_iso_ms(stored).unwrap_or(day.from)
        }
        Some(minutes) => day.from + minutes_into(day, minutes),
        None => day.from,
    };
    seek.clamp(day.from, day.to - 1)
}

fn local_day(b: &Build<'_>, iso: &str) -> Option<String> {
    let wall = b.door.wall_time(iso).unwrap_or_else(|| iso.to_owned());
    wall.get(..10).map(str::to_owned)
}

fn minutes_into(day: &Day, minutes: i64) -> i64 {
    let start = crate::kit::civil::epoch_day_of(&day.day).map_or(0, |days| days * 1440);
    (minutes - start) * 60_000
}

/// The few items of each kind nearest the moment: a fixed number of statements, each returning at
/// most a handful of rows, whatever the day holds. Four on each side of the moment always hold
/// the three nearest.
fn collapsed(b: &mut Build<'_>, id: &str, day: &Day, moment: &Moment) -> Result<Gathered, String> {
    let base = Args::new().text("id", id);
    let on_day = base.clone().day("day", &day.day);
    let with_next = on_day.clone().day("next", &day.next);
    let with_prev = base.clone().day("prev", &day.prev).day("day", &day.day);
    let after = base.clone().int("at", moment.seek).int("to_ms", day.to);
    let before = base.clone().int("from_ms", day.from).int("at", moment.seek);
    let mut gathered = Gathered {
        found: Vec::new(),
        statements: 0,
    };
    macro_rules! once {
        ($read:expr, $args:expr) => {{
            gathered.statements += 1;
            b.run(&$read, &$args).map_err(|refused| refused.0)?.rows
        }};
    }
    macro_rules! seek {
        ($before:expr, $after:expr) => {{
            let mut near = once!($before, before);
            near.reverse();
            near.extend(once!($after, after));
            near
        }};
    }
    let rows = once!(entity_reads::AROUND_FIRST_TASK, on_day);
    gathered.found.extend(rows);
    let rows = once!(entity_reads::AROUND_EVENT, with_next);
    gathered.found.extend(rows);
    let rows = once!(entity_reads::AROUND_EVENT_FROM_PREV, with_prev);
    gathered.found.extend(rows);
    let rows = once!(entity_reads::AROUND_EVENT_LONG, with_prev);
    gathered.found.extend(rows);
    let rows = once!(entity_reads::AROUND_FIRST_TXN, on_day);
    gathered.found.extend(rows);
    let rows = seek!(
        entity_reads::AROUND_BEFORE_PHOTO,
        entity_reads::AROUND_AFTER_PHOTO
    );
    gathered.found.extend(rows);
    let rows = seek!(
        entity_reads::AROUND_BEFORE_WORKOUT,
        entity_reads::AROUND_AFTER_WORKOUT
    );
    gathered.found.extend(rows);
    let rows = seek!(
        entity_reads::AROUND_BEFORE_TOUCH,
        entity_reads::AROUND_AFTER_TOUCH
    );
    gathered.found.extend(rows);
    let rows = seek!(
        entity_reads::AROUND_BEFORE_NOTE,
        entity_reads::AROUND_AFTER_NOTE
    );
    gathered.found.extend(rows);
    let rows = seek!(
        entity_reads::AROUND_BEFORE_DOCUMENT,
        entity_reads::AROUND_AFTER_DOCUMENT
    );
    gathered.found.extend(rows);
    Ok(gathered)
}

/// The first `want` items of the day in the section's order: kind by kind, each in its index's,
/// reading only the pages it needs.
fn walk(
    b: &mut Build<'_>,
    id: &str,
    day: &Day,
    want: usize,
) -> Result<Vec<entity_reads::SameDay>, String> {
    use super::screen::LastPage;
    let base = Args::new().text("id", id);
    let on_day = base.clone().day("day", &day.day);
    let with_next = on_day.clone().day("next", &day.next);
    let with_prev = base.clone().day("prev", &day.prev).day("day", &day.day);
    let span = base.clone().int("from_ms", day.from).int("to_ms", day.to);
    let mut found = Vec::new();
    macro_rules! take {
        ($read:expr, $args:expr) => {
            if found.len() < want {
                let rows = b
                    .pages(&$read, &$args, want - found.len(), LastPage::Trim)
                    .map_err(|refused| refused.0)?
                    .rows;
                found.extend(rows);
            }
        };
    }
    take!(entity_reads::AROUND_TASK, on_day);
    take!(entity_reads::AROUND_EVENT, with_next);
    take!(entity_reads::AROUND_EVENT_FROM_PREV, with_prev);
    take!(entity_reads::AROUND_EVENT_LONG, with_prev);
    take!(entity_reads::AROUND_TXN, with_next);
    take!(entity_reads::AROUND_PHOTO, span);
    take!(entity_reads::AROUND_WORKOUT, span);
    take!(entity_reads::AROUND_TOUCH, span);
    take!(entity_reads::AROUND_NOTE, span);
    take!(entity_reads::AROUND_DOCUMENT, span);
    Ok(found)
}

/// Minutes on the local clock for a stored moment: an instant is read in the vault's zone, a wall
/// time as it is. A day alone has no moment.
fn wall_minutes(door: &dyn Door, stored: &str) -> Option<i64> {
    if stored.len() < 16 {
        return None;
    }
    let instant = stored.ends_with('Z')
        || stored
            .get(19..)
            .is_some_and(|tail| tail.contains(['+', '-']));
    let wall = if instant {
        door.wall_time(stored)?
    } else {
        stored.to_owned()
    };
    let days = crate::kit::civil::epoch_day_of(wall.get(..10)?)?;
    let hours: i64 = wall.get(11..13)?.parse().ok()?;
    let minutes: i64 = wall.get(14..16)?.parse().ok()?;
    Some(days * 1440 + hours * 60 + minutes)
}

/// The indexes of the [`AROUND_SHOWN`] items nearest `at`, in the order they were found. An item
/// that spans `at` is at distance zero; one with only a date ranks after any with a moment; ties
/// keep the order found. With no moment to measure from, the first ones found.
fn closest(door: &dyn Door, found: &[entity_reads::SameDay], at: Option<i64>) -> Vec<usize> {
    let Some(at) = at else {
        return (0..AROUND_SHOWN).collect();
    };
    let distance = |item: &entity_reads::SameDay| -> i64 {
        let (start, end) = match (&item.at_text, item.at_ms) {
            (Some(text), _) if item.timing.as_deref() != Some("all-day") => (
                wall_minutes(door, text),
                item.until_text
                    .as_deref()
                    .and_then(|until| wall_minutes(door, until)),
            ),
            (None, Some(ms)) => (
                wall_minutes(door, &centraid_vault::clock::format_iso_ms(ms)),
                None,
            ),
            _ => (None, None),
        };
        let Some(start) = start else {
            return i64::MAX;
        };
        let end = end.unwrap_or(start).max(start);
        if at < start {
            start - at
        } else {
            (at - end).max(0)
        }
    };
    let mut ranked: Vec<(i64, usize)> = found
        .iter()
        .enumerate()
        .map(|(index, item)| (distance(item), index))
        .collect();
    ranked.sort();
    let mut chosen: Vec<usize> = ranked
        .into_iter()
        .take(AROUND_SHOWN)
        .map(|(_, index)| index)
        .collect();
    chosen.sort_unstable();
    chosen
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
        "touch" => shared::link_kind_touch(EN),
        "thread" => shared::link_kind_chat(EN),
        "notebook" => shared::link_kind_notebook(EN),
        "folder" => shared::link_kind_folder(EN),
        "album" => shared::link_kind_album(EN),
        "calendar" => shared::link_kind_calendar(EN),
        "list" | "task_list" => shared::link_kind_list(EN),
        _ => String::new(),
    }
}

pub fn handle_unlink(e: &mut Event<'_>, tag: &str, source: &str) -> Option<Outcome> {
    if tag == AROUND_ALL || tag == AROUND_NEXT {
        e.ui.around_loaded += AROUND_PAGE;
        return Some(Outcome::default());
    }
    if tag == MENTIONED_NEXT {
        e.ui.mentions_loaded += entity_reads::MENTIONED_IN.decl.bound;
        return Some(Outcome::default());
    }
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

    struct Reading(std::path::PathBuf);

    impl Door for Reading {
        fn undo_generation(&self) -> u64 {
            0
        }

        fn act(&self, _: &Act) -> Result<super::super::door::Done, super::super::door::Refused> {
            unreachable!("a read does not act")
        }

        fn undo(&self) -> Result<super::super::door::Done, super::super::door::Refused> {
            unreachable!("a read does not undo")
        }

        fn now_ms(&self) -> i64 {
            0
        }

        fn reader(&self) -> Result<centraid_domain::read::Reader, super::super::door::Refused> {
            centraid_domain::read::Reader::open(&self.0)
                .map_err(super::super::door::Refused::unread)
        }
    }

    #[test]
    fn a_day_of_five_hundred_notes_costs_a_fixed_number_of_small_reads() {
        use centraid_core::{Core, CoreConfig};
        use centraid_vault::clock::{FixedClock, SeededIds};
        use std::sync::Arc;
        let dir = tempfile::tempdir().expect("tempdir");
        let words = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
        let day_start = centraid_vault::clock::parse_iso_ms("2026-11-26T00:00:00.000Z").unwrap();
        let clock = Arc::new(FixedClock::at(day_start));
        let seed = centraid_identity::RecoveryPhrase::parse(words)
            .expect("phrase")
            .seed();
        let handle = Core::open(
            CoreConfig::new(dir.path().join("vault.db"))
                .for_fast_test()
                .with_seed(seed, 0)
                .with_clock(clock.clone(), Arc::new(SeededIds::new("around-bounds"))),
        )
        .expect("core opens");
        handle
            .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
            .expect("founded");
        for index in 0..500 {
            handle
                .command(
                    "note.create",
                    &json!({ "title": format!("Note {index}"), "body": "a day of notes" }),
                    &format!("note-{index}"),
                )
                .expect("note");
            clock.advance_ms(2 * 60_000);
        }
        let here = handle
            .command(
                "event.propose",
                &json!({ "title": "Here", "starts": "2026-11-26T10:00",
                         "ends": "2026-11-26T10:30", "timing": "floating" }),
                "here",
            )
            .expect("event")
            .output["id"]
            .as_str()
            .expect("id")
            .to_owned();
        let path = handle
            .with_vault(|vault| Ok(vault.path().to_owned()))
            .expect("path");
        let door = Reading(path);
        let mut ui = super::super::ui::Ui::default();
        let mut build = Build::new(&mut ui, &door, 1);
        let from = day_start;
        let day = Day {
            prev: "2026-11-25".to_owned(),
            day: "2026-11-26".to_owned(),
            next: "2026-11-27".to_owned(),
            from,
            to: from + 86_400_000,
        };
        let moment = Moment {
            minutes: wall_minutes(&door, "2026-11-26T10:00"),
            seek: from + 600 * 60_000,
        };
        let gathered = collapsed(&mut build, &here, &day, &moment).expect("gathered");
        assert_eq!(
            gathered.statements, 15,
            "one statement per read, whatever the day holds"
        );
        assert_eq!(
            gathered.found.len(),
            8,
            "four notes on each side of the moment"
        );
    }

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
