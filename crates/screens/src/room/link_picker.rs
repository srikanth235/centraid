//! What an item's page is connected to: "Linked", what the member joined to it by hand or by naming
//! it in a text, and "Around this" ([`super::around`]), what the vault noticed near it. The one
//! builder every app's page uses, so a link is made and comes off the same way everywhere.

use std::collections::BTreeSet;

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::connected as reads;
use centraid_domain::read::{Args, DEFAULT_PAGE};
use serde_json::json;

use super::blocks;
use super::screen::{Build, Event, Outcome};
use super::selector::{Act, Handler, Sel};
use crate::strings::{Locale, fill, shared};

const EN: Locale = Locale::En;
pub(super) const LINK_ADD: &str = "link:add:";
const NAMED_HERE_REMOVE: &str = "named-here:remove:";
pub(super) const LINKED_SECTION: &str = "section/linked";
const LINKED_NEXT: &str = "next:section/linked";

pub struct Connected {
    pub linked: Option<wire::RoomBlock>,
    pub around: Option<wire::RoomBlock>,
}

/// One item as a connection's row shows it.
#[derive(Debug, Clone)]
pub(super) struct Shown {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub who: Option<String>,
    pub who_id: Option<String>,
}

impl From<reads::Connection> for Shown {
    fn from(row: reads::Connection) -> Self {
        Self {
            id: row.id,
            kind: row.kind,
            title: row.title,
            who: row.who,
            who_id: row.who_id,
        }
    }
}

impl Shown {
    pub(super) fn title(&self) -> String {
        let title = if self.title.trim().is_empty() {
            kind_word(&self.kind)
        } else {
            super::doc_kind::shown_name(&self.kind, &self.title).to_owned()
        };
        match &self.who {
            Some(name) => fill(&shared::touch_with(EN), &[("kind", &title), ("name", name)]),
            None => title,
        }
    }

    /// Where the item opens from the page of `page_id`: a touch opens on its person, and as its
    /// own sheet on the page of that person.
    pub(super) fn route(&self, page_id: &str) -> String {
        if self.kind == "touch" && self.who_id.as_deref() == Some(page_id) {
            super::people::touch_sheet_route(&self.id)
        } else {
            super::home::route_for_entity(&self.kind, &self.id)
        }
    }
}

pub(super) fn counted(count: usize, more: bool) -> String {
    if more {
        format!("{count}+")
    } else {
        count.to_string()
    }
}

pub(super) fn subject(b: &mut Build<'_>, id: &str) -> Result<Option<reads::Subject>, String> {
    b.run(&reads::SUBJECT, &Args::new().text("id", id))
        .map(|answer| answer.rows.into_iter().next())
        .map_err(|refused| refused.0)
}

/// # Errors
/// The sentence of the read that failed.
pub fn connected(b: &mut Build<'_>, id: &str) -> Result<Connected, String> {
    let Some(subject) = subject(b, id)? else {
        return Ok(Connected {
            linked: None,
            around: None,
        });
    };
    let linked = Some(linked(b, id)?);
    let around = super::around::section(b, id, &subject)?;
    Ok(Connected { linked, around })
}

struct Removable<'a> {
    name: &'a str,
    label: String,
    tag: String,
}

fn linked_row(
    sel: &mut Sel,
    shown: &Shown,
    page_id: &str,
    reason: &str,
    remove: &Removable<'_>,
) -> wire::RoomBlock {
    let title = shown.title();
    let mut said = vec![title.clone(), kind_word(&shown.kind)];
    if !reason.is_empty() {
        said.push(reason.to_owned());
    }
    blocks::row(
        sel,
        &format!("{}/{}", remove.name, shown.id),
        &title,
        Handler::Open(shown.route(page_id)),
    )
    .meta(reason)
    .mark(super::search_view::mark_of(&shown.kind, &shown.id, &title))
    .a11y(&said.join(", "))
    .remove_key(
        sel,
        &format!("{}/{}/remove", remove.name, shown.id),
        &fill(&remove.label, &[("title", &title)]),
        Handler::Tag(remove.tag.clone()),
    )
    .into_block()
}

fn linked(b: &mut Build<'_>, id: &str) -> Result<wire::RoomBlock, String> {
    let told = |refused: super::door::Refused| refused.0;
    let args = Args::new().text("id", id);
    let loaded = b.ui.linked_loaded;
    let by_hand = b.reload(&reads::LINKED, &args, loaded).map_err(told)?;
    // A group can span several photo pages. Its remove action must include all the
    // photos it names, up to the number that can be undone in one command.
    let photos = b
        .pages(
            &reads::LINKED_PHOTOS,
            &args,
            centraid_domain::action::MAX_TARGETS,
            super::screen::LastPage::Trim,
        )
        .map_err(told)?;
    let named = b.reload(&reads::NAMED_IN, &args, loaded).map_err(told)?;
    let mut held: BTreeSet<String> = by_hand
        .rows
        .iter()
        .map(|row| row.id.clone())
        .chain(photos.rows.iter().map(|(id, _)| id.clone()))
        .collect();
    let mut fresh = |rows: Vec<reads::Connection>| -> Vec<Shown> {
        rows.into_iter()
            .filter(|row| held.insert(row.id.clone()))
            .map(Shown::from)
            .collect()
    };
    let named_rows = fresh(named.rows);
    let here = b.run(&reads::NAMED_HERE, &args).map_err(told)?.rows;
    let here_rows = fresh(here);
    let added = if named_rows.is_empty() && here_rows.is_empty() {
        String::new()
    } else {
        shared::link_by_hand(EN)
    };
    let mut rows = Vec::new();
    for row in by_hand.rows {
        let shown = Shown::from(row);
        let remove = Removable {
            name: "linked",
            label: shared::link_remove_named(EN),
            tag: format!("link:remove:{}", shown.id),
        };
        rows.push(linked_row(&mut b.sel, &shown, id, &added, &remove));
    }
    let more_photos = photos.next.is_some();
    match photos.rows.as_slice() {
        [] => {}
        [(photo, title)] => {
            let shown = Shown {
                id: photo.clone(),
                kind: "photo".to_owned(),
                title: title.clone(),
                who: None,
                who_id: None,
            };
            let remove = Removable {
                name: "linked",
                label: shared::link_remove_named(EN),
                tag: format!("link:remove:{photo}"),
            };
            rows.push(linked_row(&mut b.sel, &shown, id, &added, &remove));
        }
        several => {
            let title = fill(
                &shared::around_photos(EN),
                &[("n", &counted(several.len(), more_photos))],
            );
            let ids: Vec<&str> = several.iter().map(|(id, _)| id.as_str()).collect();
            let removing = fill(&shared::around_photos(EN), &[("n", &ids.len().to_string())]);
            rows.push(
                blocks::row(
                    &mut b.sel,
                    "linked/photos",
                    &title,
                    Handler::Open(super::around::linked_photos_route(id)),
                )
                .meta(&added)
                .mark(blocks::glyph_mark("Image", "photos"))
                .remove_key(
                    &mut b.sel,
                    "linked/photos/remove",
                    &fill(&shared::link_remove_named(EN), &[("title", &removing)]),
                    Handler::Tag(format!("link:remove:{}", ids.join(","))),
                )
                .into_block(),
            );
        }
    }
    for shown in named_rows {
        let remove = Removable {
            name: "backlink",
            label: shared::mention_remove_named(EN),
            tag: format!("mention:remove:{}", shown.id),
        };
        let reason = named_in(&shown.kind);
        rows.push(linked_row(&mut b.sel, &shown, id, &reason, &remove));
    }
    for shown in here_rows {
        let remove = Removable {
            name: "linked",
            label: shared::mention_remove_named(EN),
            tag: format!("{NAMED_HERE_REMOVE}{}", shown.id),
        };
        rows.push(linked_row(
            &mut b.sel,
            &shown,
            id,
            &shared::link_named_here(EN),
            &remove,
        ));
    }
    rows.push(
        blocks::row(
            &mut b.sel,
            "link/add",
            &shared::link_add_row(EN),
            Handler::Open(super::person_links::link_route(id)),
        )
        .mark(blocks::glyph_mark("Plus", ""))
        .into_block(),
    );
    let mut section =
        blocks::section(&mut b.sel, LINKED_SECTION, &shared::footer_linked_to(EN)).blocks(rows);
    if by_hand.next.is_some() || named.next.is_some() {
        section = section.next_page(&mut b.sel, "linked/more");
    }
    Ok(section.into_block())
}

/// The "Link to…" entry of an item's menu: the same picker as the section's last row.
pub(super) fn menu_item(sel: &mut Sel, menu: &str, id: &str) -> wire::RoomMenuItem {
    blocks::iconed_item(
        blocks::menu_item(
            sel,
            &format!("{menu}/link-to"),
            &shared::link_add_row(EN),
            Handler::Open(super::person_links::link_route(id)),
        ),
        "Link",
    )
}

fn named_in(kind: &str) -> String {
    match kind {
        "event" => shared::link_in_event(EN),
        "task" => shared::link_in_reminder(EN),
        "touch" => shared::link_in_touch(EN),
        "workout" => shared::link_in_workout(EN),
        "transaction" => shared::link_in_payment(EN),
        "document" => shared::link_in_document(EN),
        _ => shared::link_in_note(EN),
    }
}

pub(super) fn kind_word(kind: &str) -> String {
    match kind {
        "document" => shared::link_kind_document(EN),
        "note" => shared::link_kind_note(EN),
        "person" => shared::link_kind_person(EN),
        "account" => shared::link_kind_account(EN),
        "goal" => shared::link_kind_goal(EN),
        "place" => shared::link_kind_place(EN),
        "event" => shared::link_kind_event(EN),
        "photo" => shared::link_kind_photo(EN),
        "task" => shared::link_kind_task(EN),
        "transaction" => shared::link_kind_transaction(EN),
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

pub fn handle(e: &mut Event<'_>, tag: &str, source: &str) -> Option<Outcome> {
    if tag == super::around::SHOW_ALL {
        e.ui.around_all = true;
        return Some(Outcome::default());
    }
    if tag == LINKED_NEXT {
        e.ui.linked_loaded = e.ui.linked_loaded.max(DEFAULT_PAGE) + DEFAULT_PAGE;
        return Some(Outcome::default());
    }
    let act = if let Some(targets) = tag.strip_prefix(LINK_ADD) {
        Act::new("link.add", super::around::link_input(source, targets))
    } else if let Some(targets) = tag.strip_prefix("link:remove:") {
        Act::new("link.remove", super::around::link_input(source, targets))
    } else if let Some(named) = tag.strip_prefix(NAMED_HERE_REMOVE) {
        Act::new(
            "link.remove_mention",
            json!({ "source": source, "target": named }),
        )
    } else {
        let named_in = tag.strip_prefix("mention:remove:")?;
        Act::new(
            "link.remove_mention",
            json!({ "source": named_in, "target": source }),
        )
    };
    Some(match e.door.act(&act) {
        Ok(done) => Outcome::done(&done.sentence, done.undo),
        Err(_) => Outcome::refuse(&shared::link_unavailable(EN)),
    })
}
