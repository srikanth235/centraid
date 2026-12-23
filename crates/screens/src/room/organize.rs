//! Shared kind-aware Move and Tag destinations for lists that select records.

use std::collections::BTreeSet;

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::{cards, entity, notes};
use centraid_domain::read::Args;
use serde_json::json;

use super::blocks;
use super::form;
use super::frame::room;
use super::screen::{Build, Event, Input, Outcome, Registry, RoomScreen};
use super::selector::{Act, Handler, Sel};
use crate::strings::{Locale, shared};
use centraid_vault::model::fold_label;

const EN: Locale = Locale::En;
const MAX_IDS: usize = centraid_domain::action::MAX_TARGETS;

fn is_container(kind: &str) -> bool {
    centraid_vault::model::Kind::parse(kind).is_some_and(centraid_vault::model::Kind::is_container)
}

/// The one kind of container `kind` is filed in.
pub(super) fn container_of(kind: &str) -> Option<&'static str> {
    centraid_domain::KINDS
        .iter()
        .find(|decl| decl.id == kind)?
        .home
        .sits_in
        .iter()
        .copied()
        .find(|home| is_container(home))
}

/// Whether the Move to sheet has anywhere to offer this kind.
#[must_use]
pub fn can_move(kind: &str) -> bool {
    container_of(kind).is_some()
}

/// Whether this kind can wear a tag under the current `tagged('*', 'tag')` edge shape.
#[must_use]
pub fn can_tag(kind: &str) -> bool {
    centraid_vault::model::Kind::parse(kind).is_some_and(centraid_vault::model::Kind::is_link_end)
}

/// Whether either shared organize verb applies to this kind.
#[must_use]
pub fn can_organize(kind: &str) -> bool {
    can_move(kind) || can_tag(kind)
}

/// The shared organizer route for a non-empty set of selected item ids.
#[must_use]
pub fn route(ids: &[impl AsRef<str>]) -> String {
    format!(
        "organize/{}",
        ids.iter()
            .map(|id| id.as_ref())
            .collect::<Vec<_>>()
            .join(",")
    )
}

/// The sheet that puts the selected items in another container.
#[must_use]
pub fn move_route(ids: &[impl AsRef<str>]) -> String {
    format!(
        "move-to/{}",
        ids.iter()
            .map(|id| id.as_ref())
            .collect::<Vec<_>>()
            .join(",")
    )
}

/// The "Move to…" menu item for `ids`, for a kind with somewhere to go.
#[must_use]
pub fn move_item(
    sel: &mut Sel,
    key: &str,
    kind: &str,
    ids: &[impl AsRef<str>],
) -> Option<wire::RoomMenuItem> {
    can_move(kind).then(|| {
        blocks::iconed_item(
            blocks::menu_item(
                sel,
                key,
                &shared::move_to_menu(EN),
                Handler::Open(move_route(ids)),
            ),
            "Folder",
        )
    })
}

/// The "Move to…" item of one item's own menu.
#[must_use]
pub fn move_one(sel: &mut Sel, menu: &str, id: &str) -> wire::RoomMenuItem {
    blocks::iconed_item(
        blocks::menu_item(
            sel,
            &format!("{menu}/move"),
            &shared::move_to_menu(EN),
            Handler::Open(move_route(&[id])),
        ),
        "Folder",
    )
}

pub(super) fn parse_ids(path: &str) -> Option<Vec<String>> {
    let mut ids = Vec::new();
    let mut seen = BTreeSet::new();
    for id in path.split(',') {
        if id.is_empty()
            || id.len() > 64
            || !id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return None;
        }
        if seen.insert(id.to_owned()) {
            ids.push(id.to_owned());
        }
        if ids.len() > MAX_IDS {
            return None;
        }
    }
    (!ids.is_empty()).then_some(ids)
}

/// What the live ones among `ids` are and where they sit.
pub(super) fn metas(b: &mut Build<'_>, ids: &[String]) -> Result<Vec<entity::EntityMeta>, String> {
    let mut found = Vec::with_capacity(ids.len());
    for batch in ids.chunks(cards::BATCH) {
        let answer = b
            .run(&entity::METAS, &cards::args(batch))
            .map_err(|error| error.0)?;
        found.extend(answer.rows);
    }
    Ok(found)
}

/// "1 note" or "3 items", for `n` items that `metas` tells the kinds of.
pub(super) fn counted(metas: &[entity::EntityMeta], n: usize) -> String {
    let one = metas
        .first()
        .filter(|first| metas.iter().all(|meta| meta.kind == first.kind));
    let decl = one.and_then(|meta| {
        centraid_domain::KINDS
            .iter()
            .find(|decl| decl.id == meta.kind)
    });
    let noun = match (decl, n) {
        (Some(decl), 1) => decl.noun,
        (Some(decl), _) => decl.plural,
        (None, 1) => "item",
        (None, _) => "items",
    };
    format!("{n} {noun}")
}

const TAG_FIELD: &str = "tag-field";
const TAG_OPEN: &str = "tag-open";
const TAG_PICK: &str = "tag-field:add:";

/// The tags `ids` all wear as chips, then either the dashed add chip or, while the member is adding,
/// the inline field with its suggestion list. `always_open` keeps the field up (a page that exists
/// to organise); otherwise the add chip opens it and a blur closes it.
pub fn tag_block(
    b: &mut Build<'_>,
    ids: &[String],
    always_open: bool,
) -> Result<wire::RoomBlock, String> {
    let mut worn: Option<Vec<(String, String)>> = None;
    let mut some: Vec<(String, String)> = Vec::new();
    for id in ids {
        let rows = b
            .run(&notes::NOTE_TAGS, &Args::new().text("id", id))
            .map_err(|error| error.0)?
            .rows;
        let mine: Vec<(String, String)> = rows.into_iter().map(|tag| (tag.id, tag.title)).collect();
        for tag in &mine {
            if !some.contains(tag) {
                some.push(tag.clone());
            }
        }
        worn = Some(match worn {
            None => mine,
            Some(kept) => kept
                .into_iter()
                .filter(|(tag, _)| mine.iter().any(|(other, _)| other == tag))
                .collect(),
        });
    }
    let worn = worn.unwrap_or_default();
    let partial: Vec<(String, String)> =
        some.into_iter().filter(|tag| !worn.contains(tag)).collect();
    let mut chips: Vec<wire::RoomChip> = worn
        .iter()
        .map(|(tag, title)| {
            let mut chip = blocks::chip(&format!("#{title}"), wire::RoomTone::Neutral);
            chip.selector_id = b.sel.on(
                format!("tag-field/{tag}"),
                Handler::Open(super::tags::route(tag)),
            );
            chip.remove_selector_id = b.sel.on(
                format!("tag-field/{tag}/remove"),
                Handler::Tag(format!("tag-field:remove:{title}")),
            );
            chip
        })
        .collect();
    for (tag, title) in &partial {
        let mut chip = blocks::chip(&format!("#{title}"), wire::RoomTone::Neutral);
        chip.selector_id = b.sel.on(
            format!("tag-field/{tag}/all"),
            Handler::Tag(format!("tag-field:add:{title}")),
        );
        chip.icon = "Plus".to_owned();
        chips.push(chip);
    }
    let open = always_open || b.ui.fields.value(TAG_OPEN) == Some("1");
    if !open {
        let add = blocks::action(
            &mut b.sel,
            "tag-field/open",
            &shared::add_tag(EN),
            "Plus",
            Handler::Tag("tag-field:open".to_owned()),
        );
        return Ok(blocks::tags(
            &mut b.sel,
            "tag-field",
            chips,
            Some(add),
            &shared::add_tag(EN),
        ));
    }
    let typed = typed_label(b.ui.fields.value(TAG_FIELD));
    let skip: Vec<String> = worn.iter().map(|(_, title)| fold_label(title)).collect();
    let sheet = super::mention::tag_sheet(b, typed, TAG_PICK, &skip, None);
    let mut field = form::text(
        &mut b.sel,
        &mut b.ui.fields,
        TAG_FIELD,
        "",
        wire::RoomTextKind::Line,
        "",
        120,
    )
    .hint(&shared::find_or_create_tag(EN))
    .on_return(
        &mut b.sel,
        "tag-field/return",
        Handler::Tag("tag-field:return".to_owned()),
    )
    .mentions(Some(sheet));
    if !always_open {
        field = field.focused();
    }
    let close = b.sel.on(
        "tag-field/close",
        Handler::Tag("tag-field:close".to_owned()),
    );
    Ok(blocks::tags_open(
        &mut b.sel,
        "tag-field",
        chips,
        field.build(),
        if always_open { "" } else { &close },
        &shared::add_tag(EN),
    ))
}

/// The tags an item wears, each opening its page, for a page that only reads; none when it has none.
pub(super) fn worn_tags(b: &mut Build<'_>, id: &str) -> Option<wire::RoomBlock> {
    let worn = b
        .run(&notes::NOTE_TAGS, &Args::new().text("id", id))
        .ok()?
        .rows;
    if worn.is_empty() {
        return None;
    }
    let chips = worn
        .iter()
        .map(|tag| {
            let mut chip = blocks::chip(&format!("#{}", tag.title), wire::RoomTone::Neutral);
            chip.selector_id = b.sel.on(
                format!("tag-field/{}", tag.id),
                Handler::Open(super::tags::route(&tag.id)),
            );
            chip
        })
        .collect();
    Some(blocks::tags(
        &mut b.sel,
        "tag-field",
        chips,
        None,
        &crate::strings::tags::title(EN),
    ))
}

fn typed_label(value: Option<&str>) -> String {
    value
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The inline tag field's own events: open, Return, a picked suggestion, and close, which keeps the typed word.
pub fn tag_on(e: &mut Event<'_>, ids: &[String], tag: &str) -> Option<Outcome> {
    let rest = tag.strip_prefix("tag-field:")?;
    let label = match rest {
        "open" => {
            e.ui.fields.reset(TAG_OPEN, "1");
            e.ui.fields.reset(TAG_FIELD, "");
            return Some(Outcome::default());
        }
        "close" => {
            e.ui.fields.reset(TAG_OPEN, "0");
            typed_label(e.ui.fields.value(TAG_FIELD))
        }
        "return" => typed_label(e.ui.fields.value(TAG_FIELD)),
        other => {
            if let Some(label) = other.strip_prefix("remove:") {
                let act = Act::new("tag.remove", json!({ "ids": ids, "label": label }));
                return Some(match e.door.act(&act) {
                    Ok(done) => Outcome::done(&shared::tag_removed(EN), done.undo),
                    Err(refused) => Outcome::refuse(&refused.0),
                });
            }
            other.strip_prefix("add:")?.to_owned()
        }
    };
    if label.is_empty() {
        return Some(Outcome::default());
    }
    let act = Act::new("tag.add", json!({ "ids": ids, "label": label }));
    Some(match e.door.act(&act) {
        Ok(done) => {
            if let Some(field) = e.ui.fields.get_mut(TAG_FIELD) {
                field.set("");
            }
            if done.output.is_some_and(|output| output["added"] == false) {
                return Some(Outcome::default());
            }
            Outcome::done(&done.sentence, done.undo)
        }
        Err(refused) => {
            e.ui.fields.reset(TAG_OPEN, "1");
            Outcome::refuse(&refused.0)
        }
    })
}

pub fn registry() -> Registry {
    Registry::new()
        .with(Box::new(|key| {
            let route = key.strip_prefix("organize/")?;
            Some(Box::new(TagSheet {
                ids: parse_ids(route)?,
                touched: false,
                what: String::new(),
            }))
        }))
        .with(Box::new(|key| {
            let route = key.strip_prefix("move-to/")?;
            Some(Box::new(super::moving::MoveTo::new(parse_ids(route)?)))
        }))
}

struct TagSheet {
    ids: Vec<String>,
    touched: bool,
    what: String,
}

impl RoomScreen for TagSheet {
    fn key(&self) -> String {
        route(&self.ids)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        self.what = counted(&metas(b, &self.ids).unwrap_or_default(), self.ids.len());
        let title = crate::strings::fill(&shared::tag_sheet_title(EN), &[("what", &self.what)]);
        let mut content = Vec::new();
        match tag_block(b, &self.ids, true) {
            Ok(block) => content.push(block),
            Err(error) => {
                return room(wire::RoomKind::Sheet, &self.key())
                    .title(&title)
                    .failed(&mut b.sel, &error, &shared::kit_retry(EN))
                    .build();
            }
        }
        let done = shared::kit_done(EN);
        let save = form::done(
            &mut b.sel,
            form::Explicit {
                save_label: &done,
                cancel_label: "",
                save_enabled: true,
                dirty: false,
                drafted: false,
                save: Handler::Tag("tag-sheet:done".to_owned()),
                cancel: Handler::Tag("tag-sheet:done".to_owned()),
            },
        );
        content.push(form::form(
            Vec::new(),
            Vec::new(),
            form::Save::Explicit(save),
        ));
        room(wire::RoomKind::Sheet, &self.key())
            .title(&title)
            .back_to(
                &mut b.sel,
                &shared::kit_done(EN),
                Handler::Tag("tag-sheet:done".to_owned()),
            )
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        let done = tag == "tag-sheet:done";
        let tag = if done { "tag-field:return" } else { tag };
        let Some(mut outcome) = tag_on(e, &self.ids, tag) else {
            return Outcome::default();
        };
        match &outcome.status {
            Some(status) if status.refused => return outcome,
            Some(_) => self.touched = true,
            None => {}
        }
        if done {
            outcome.nav = super::screen::Nav::Pop;
            if self.touched {
                let said = crate::strings::fill(&shared::tagged_what(EN), &[("what", &self.what)]);
                outcome.status = Outcome::done(&said, true).status;
            }
        }
        outcome
    }

    fn quiet_status(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{can_move, can_organize, can_tag, is_container};

    #[test]
    fn every_kind_moves_into_one_kind_of_container() {
        for decl in centraid_domain::KINDS {
            let homes = decl.home.sits_in.iter().filter(|home| is_container(home));
            assert!(homes.count() <= 1, "{}", decl.id);
        }
    }

    #[test]
    fn move_and_tag_options_follow_kind_and_home_capabilities() {
        assert!(can_move("event"));
        assert!(!can_move("workout"));
        assert!(can_tag("event"));
        assert!(can_tag("workout"));
        assert!(can_tag("locker_item"));
        assert!(!can_tag("reading"));
        assert!(!can_organize("reading"));
    }
}
