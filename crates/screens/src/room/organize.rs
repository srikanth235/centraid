//! Shared kind-aware Move and Tag destinations for lists that select records.

use std::collections::BTreeSet;

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::{entity, notes};
use centraid_domain::read::Args;
use serde_json::json;

use super::blocks;
use super::form;
use super::frame::room;
use super::screen::{Build, Event, Input, LastPage, Outcome, Registry, RoomScreen};
use super::selector::{Act, Handler, Sel};
use crate::strings::{Locale, shared};
use centraid_vault::model::fold_label;

const EN: Locale = Locale::En;
const MAX_IDS: usize = centraid_domain::action::MAX_TARGETS;

fn is_container(kind: &str) -> bool {
    centraid_vault::model::Kind::parse(kind).is_some_and(centraid_vault::model::Kind::is_container)
}

/// Whether the Move page has anywhere to offer this kind: a container home, or the top level of a
/// home.
#[must_use]
pub fn can_move(kind: &str) -> bool {
    centraid_domain::KINDS
        .iter()
        .find(|decl| decl.id == kind)
        .is_some_and(|decl| {
            decl.home.sits_in.iter().any(|home| is_container(home))
                || (decl.home.top && !decl.home.sits_in.is_empty())
        })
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

/// The page that moves the selected items into a container.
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
    if !can_move(kind) {
        return None;
    }
    let mut item = blocks::menu_item(
        sel,
        key,
        &shared::move_to_menu(EN),
        Handler::Open(move_route(ids)),
    );
    item.icon = "Folder".to_owned();
    Some(item)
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
            Some(Box::new(MoveTo {
                ids: parse_ids(route)?,
                loaded: PAGE,
                expanded: false,
            }))
        }))
}

struct MoveTo {
    ids: Vec<String>,
    loaded: usize,
    expanded: bool,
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
        let mut nouns = BTreeSet::new();
        for id in &self.ids {
            if let Ok(answer) = b.run(&entity::META_BY_ID, &Args::new().text("id", id))
                && let Some(meta) = answer.rows.into_iter().next()
            {
                nouns.insert(meta.kind);
            }
        }
        let n = u64::try_from(self.ids.len()).unwrap_or(u64::MAX);
        let plural = match nouns.iter().next() {
            Some(kind) if nouns.len() == 1 => centraid_domain::KINDS
                .iter()
                .find(|decl| decl.id == kind)
                .map(|decl| if n == 1 { decl.noun } else { decl.plural }),
            _ => None,
        };
        self.what = format!(
            "{n} {}",
            plural.unwrap_or(if n == 1 { "item" } else { "items" })
        );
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

const FIRST_SHOWN: usize = 2;
const PAGE: usize = entity::CONTAINERS_BY_KIND.decl.bound;
const CONTAINERS: &str = "organize/move";

impl RoomScreen for MoveTo {
    fn key(&self) -> String {
        move_route(&self.ids)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let mut kinds = Vec::with_capacity(self.ids.len());
        for id in &self.ids {
            let meta = match b.run(&entity::META_BY_ID, &Args::new().text("id", id)) {
                Ok(answer) => answer.rows.into_iter().next(),
                Err(error) => {
                    return room(wire::RoomKind::PushedPage, &self.key())
                        .title(&shared::organize(EN))
                        .back_from(b, &shared::back(EN))
                        .failed(&mut b.sel, &error.0, &shared::kit_retry(EN))
                        .build();
                }
            };
            let Some(meta) = meta else {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&shared::organize(EN))
                    .back_from(b, &shared::back(EN))
                    .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                    .build();
            };
            kinds.push(meta.kind);
        }

        let declarations: Vec<_> = kinds
            .iter()
            .filter_map(|kind| centraid_domain::KINDS.iter().find(|decl| decl.id == kind))
            .collect();
        let mut content = Vec::new();

        if declarations.len() == self.ids.len() {
            let mut common_homes: BTreeSet<&str> =
                declarations[0].home.sits_in.iter().copied().collect();
            for declaration in declarations.iter().skip(1) {
                common_homes.retain(|home| declaration.home.sits_in.contains(home));
            }

            let mut move_rows = Vec::new();
            // Only containers are destinations; a record that sits under another record (a photo
            // on a note, a subtask) is attached from that record, never moved to it from here.
            let container = common_homes.into_iter().find(|home| is_container(home));
            if declarations
                .iter()
                .all(|declaration| declaration.home.top && !declaration.home.sits_in.is_empty())
            {
                move_rows.push(
                    blocks::row(
                        &mut b.sel,
                        "organize/move/top",
                        &shared::move_to_top(EN),
                        Handler::Act(Act::new("entity.move", json!({ "ids": &self.ids }))),
                    )
                    .chevron()
                    .into_block(),
                );
            }
            let mut more = false;
            if let Some(kind) = container {
                let args = Args::new().text("kind", kind);
                let answer = match b.pages(
                    &entity::CONTAINERS_BY_KIND,
                    &args,
                    self.loaded,
                    LastPage::Keep,
                ) {
                    Ok(answer) => answer,
                    Err(error) => {
                        return room(wire::RoomKind::PushedPage, &self.key())
                            .title(&shared::organize(EN))
                            .back_from(b, &shared::back(EN))
                            .failed(&mut b.sel, &error.0, &shared::kit_retry(EN))
                            .build();
                    }
                };
                let mut containers = answer.rows;
                containers.retain(|container| !self.ids.contains(&container.id));
                let folded =
                    !self.expanded && (containers.len() > FIRST_SHOWN || answer.next.is_some());
                if folded {
                    containers.truncate(FIRST_SHOWN);
                }
                more = answer.next.is_some() && !folded;
                move_rows.extend(containers.into_iter().map(|container| {
                    let initial: String = container
                        .title
                        .chars()
                        .take(1)
                        .flat_map(char::to_uppercase)
                        .collect();
                    blocks::row(
                        &mut b.sel,
                        &format!("organize/move/{}", container.id),
                        &container.title,
                        Handler::Act(Act::new(
                            "entity.move",
                            json!({ "ids": &self.ids, "parent": container.id }),
                        )),
                    )
                    .mark(blocks::initials_mark(
                        &initial,
                        centraid_design::identity_hue_key(&container.id),
                        false,
                    ))
                    .chevron()
                    .into_block()
                }));
                if folded {
                    move_rows.push(
                        blocks::row(
                            &mut b.sel,
                            "organize/show-all",
                            &shared::show_all(EN),
                            Handler::Tag("show-all".to_owned()),
                        )
                        .into_block(),
                    );
                }
            }
            if !move_rows.is_empty() {
                let mut section = blocks::section(&mut b.sel, CONTAINERS, &shared::move_to(EN))
                    .style(wire::RoomSectionStyle::Eyebrow)
                    .blocks(move_rows);
                if more {
                    section = section.next_page(&mut b.sel, "organize/more");
                }
                content.push(section.into_block());
            }
        }

        let title = if self.ids.len() == 1 {
            shared::move_to_menu(EN)
        } else {
            shared::selected_count(EN, u64::try_from(self.ids.len()).unwrap_or(u64::MAX))
        };
        room(wire::RoomKind::PushedPage, &self.key())
            .title(&title)
            .back_from(b, &shared::back(EN))
            .ready(content)
            .build()
    }

    fn on(&mut self, _e: &mut Event<'_>, tag: &str, _input: &Input) -> Outcome {
        if tag == "show-all" {
            self.expanded = true;
        } else if tag.strip_prefix("next:") == Some(CONTAINERS) {
            self.loaded = self.loaded.saturating_add(PAGE);
        }
        Outcome::default()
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
