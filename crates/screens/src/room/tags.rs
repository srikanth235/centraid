//! A tag's page: everything that wears it, grouped by app as search is. A tag chip anywhere opens
//! it. Locker's items are never on it.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::notes::{TAG_BY_ID, TAG_WEARERS};
use centraid_domain::apps::tags as reads;
use centraid_domain::read::Args;
use serde_json::json;

use super::blocks::{self, glyph};
use super::frame::room;
use super::item_row::Cards;
use super::screen::{Build, Event, Input, LastPage, Nav, Outcome, Registry, RoomScreen};
use super::search_view::{app_label, kind_icon};
use super::selector::{Act, Handler, Sel};
use crate::strings::{Locale, fill, shared, tags as words};

const EN: Locale = Locale::En;
const PREFIX: &str = "notes/tag/";
const IN_APP: &str = "/in/";
const SHOWN: usize = 4;
const PAGE: usize = 60;

/// The apps on a tag's page, in search's order, and the kind each brings.
const APPS: [(&str, &str); 8] = [
    ("photos", "photo"),
    ("docs", "document"),
    ("calendar", "event"),
    ("reminders", "task"),
    ("notes", "note"),
    ("people", "person"),
    ("money", "transaction"),
    ("health", "workout"),
];

fn worn_in(worn: &reads::Worn, app: &str) -> u64 {
    match app {
        "photos" => worn.photos,
        "docs" => worn.docs,
        "calendar" => worn.calendar,
        "reminders" => worn.reminders,
        "notes" => worn.notes,
        "people" => worn.people,
        "money" => worn.money,
        "health" => worn.health,
        _ => 0,
    }
}

pub(super) fn worn_total(worn: &reads::Worn) -> u64 {
    APPS.iter().map(|(app, _)| worn_in(worn, app)).sum()
}

pub(super) fn route(id: &str) -> String {
    format!("{PREFIX}{id}")
}

pub fn registry() -> Registry {
    Registry::new().with(Box::new(|key| {
        let rest = key.strip_prefix(PREFIX)?;
        if let Some((id, app)) = rest.split_once(IN_APP) {
            let (app, kind) = APPS.iter().find(|(known, _)| *known == app)?;
            return Some(Box::new(TagInApp {
                id: id.to_owned(),
                app,
                kind,
                loaded: PAGE,
            }));
        }
        (!rest.contains('/')).then(|| {
            Box::new(TagPage {
                id: rest.to_owned(),
            }) as Box<dyn RoomScreen>
        })
    }))
}

/// Rename, Merge and Remove, for a tag's page and its row in the list of tags.
pub(super) fn menu(sel: &mut Sel, key: &str, id: &str) -> wire::RoomMenu {
    let rename = blocks::iconed_item(
        blocks::menu_item(
            sel,
            &format!("{key}/rename"),
            &words::menu_rename(EN),
            Handler::Open(super::naming::rename_route(id)),
        ),
        "Pencil",
    );
    let merge = blocks::iconed_item(
        blocks::menu_item(
            sel,
            &format!("{key}/merge"),
            &words::menu_merge(EN),
            Handler::Open(format!("{PREFIX}{id}/merge")),
        ),
        "GitBranch",
    );
    let mut remove = blocks::iconed_item(
        blocks::menu_item(
            sel,
            &format!("{key}/remove"),
            &words::menu_remove(EN),
            Handler::Tag(format!("tag-remove:{id}")),
        ),
        "Trash",
    );
    remove.destructive = true;
    blocks::menu(
        key,
        vec![blocks::menu_section("", vec![rename, merge, remove])],
        sel,
    )
}

/// Removing a tag acts at once: it comes off everything that wears it, and off the notes' words,
/// and one Undo puts it all back. The items stay.
pub(super) fn remove(e: &mut Event<'_>, tag: &str) -> Option<Outcome> {
    let id = tag.strip_prefix("tag-remove:")?;
    let reader = match e.door.reader() {
        Ok(reader) => reader,
        Err(refused) => return Some(Outcome::refuse(&refused.0)),
    };
    let Some(title) = reader
        .run(&TAG_BY_ID, &Args::new().text("id", id))
        .ok()
        .and_then(|answer| answer.rows.into_iter().next())
        .map(|tag| tag.title)
    else {
        return Some(Outcome::refuse(&words::not_found(EN)));
    };
    let Ok(worn) = reader.all(&TAG_WEARERS, &Args::new().text("tag", id)) else {
        return Some(Outcome::refuse(&shared::read_failed(EN)));
    };
    let ids: Vec<String> = worn.into_iter().map(|row| row.id).collect();
    let acts: Vec<Act> = if ids.is_empty() {
        vec![Act::new("entity.purge", json!({ "id": id }))]
    } else {
        ids.chunks(centraid_domain::action::MAX_TARGETS)
            .map(|ids| Act::new("tag.remove", json!({ "ids": ids, "label": title })))
            .collect()
    };
    Some(match e.door.act_together(&acts) {
        Ok(undo) => {
            let said = fill(&words::removed(EN), &[("tag", &title)]);
            Outcome::done(&said, undo && !ids.is_empty())
        }
        Err(refused) => Outcome::refuse(&refused.0),
    })
}

struct InApp {
    app: &'static str,
    kind: &'static str,
    items: Vec<(String, String)>,
}

struct TagPage {
    id: String,
}

impl TagPage {
    fn sections(&self, b: &mut Build<'_>, worn: &reads::Worn) -> Vec<wire::RoomBlock> {
        let mut found = Vec::new();
        for (app, kind) in APPS {
            if worn_in(worn, app) == 0 {
                continue;
            }
            let args = Args::new().text("tag", &self.id).text("kind", kind);
            if let Ok(answer) = b.run(&reads::NEWEST, &args) {
                found.push(InApp {
                    app,
                    kind,
                    items: answer.rows,
                });
            }
        }
        for own in &mut found {
            if own.app != "photos" {
                own.items.truncate(SHOWN);
            }
        }
        let cards = Cards::of(
            b,
            found
                .iter()
                .flat_map(|own| own.items.iter().map(|(id, _)| (own.kind, id.as_str()))),
        );
        let mut out = Vec::new();
        for InApp { app, kind, items } in &found {
            let all = worn_in(worn, app);
            let mut section =
                blocks::section(&mut b.sel, &format!("section/{app}"), &app_label(app)).hue(app);
            if all > items.len() as u64 {
                let see_all = blocks::action(
                    &mut b.sel,
                    &format!("all/{app}"),
                    &fill(&words::see_all(EN), &[("n", &all.to_string())]),
                    "",
                    Handler::Open(format!("{PREFIX}{}{IN_APP}{app}", self.id)),
                );
                section = section.trailing(see_all);
            }
            if *app == "photos" {
                let scope = super::photos::gallery::Scope::Tag(self.id.clone());
                section = section.block(super::photos::strip(b, items, &scope));
            } else {
                section = section.blocks(rows(b, &cards, kind, items)).grouped();
            }
            out.push(section.into_block());
        }
        out
    }
}

fn rows(
    b: &mut Build<'_>,
    cards: &Cards,
    kind: &str,
    items: &[(String, String)],
) -> Vec<wire::RoomBlock> {
    items
        .iter()
        .map(|(id, title)| {
            let key = format!("item/{id}");
            let tap = Handler::Open(super::home::route_for_entity(kind, id));
            match cards.row(b, id, &key, tap.clone()) {
                Some(row) => row,
                None => blocks::row(&mut b.sel, &key, title, tap).mark(blocks::glyph_mark(
                    kind_icon(kind),
                    super::search_view::app_of(kind),
                )),
            }
            .into_block()
        })
        .collect()
}

/// The tag's name, or the page that says why it cannot be shown.
fn named(b: &mut Build<'_>, id: &str, key: &str) -> Result<String, Box<wire::Room>> {
    let answer = b.run(&TAG_BY_ID, &Args::new().text("id", id));
    if let Ok(answer) = &answer
        && let Some(tag) = answer.rows.first()
    {
        return Ok(format!("#{}", tag.title));
    }
    let page = room(wire::RoomKind::PushedPage, key)
        .title(&words::title(EN))
        .back_from(b, &words::title(EN));
    Err(Box::new(match answer {
        Ok(_) => page
            .ready(vec![blocks::empty(
                glyph("Tag", "notes"),
                &words::not_found(EN),
                None,
            )])
            .build(),
        Err(refused) => page
            .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
            .build(),
    }))
}

impl RoomScreen for TagPage {
    fn key(&self) -> String {
        route(&self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let title = match named(b, &self.id, &self.key()) {
            Ok(title) => title,
            Err(page) => return *page,
        };
        let page = room(wire::RoomKind::PushedPage, &self.key())
            .title(&title)
            .back_from(b, &words::title(EN));
        let worn = match b.run(&reads::WORN, &Args::new().text("tag", &self.id)) {
            Ok(answer) => answer.rows.into_iter().next().unwrap_or_default(),
            Err(refused) => {
                return page
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let apps = APPS
            .iter()
            .filter(|(app, _)| worn_in(&worn, app) > 0)
            .count() as u64;
        let subtitle = fill(
            &words::items_in_apps(EN),
            &[
                ("items", &words::items_count(EN, worn_total(&worn))),
                ("apps", &words::apps_count(EN, apps)),
            ],
        );
        let content = self.sections(b, &worn);
        let menu = menu(&mut b.sel, "header/menu", &self.id);
        let page = page.menu_key(&mut b.sel, "header/more", &shared::menu_more(EN), menu);
        if content.is_empty() {
            return page
                .ready(vec![blocks::empty(
                    glyph("Tag", "notes"),
                    &words::empty_body(EN),
                    None,
                )])
                .build();
        }
        page.subtitle(&subtitle).ready(content).build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        remove(e, tag).map_or_else(Outcome::default, |mut out| {
            if out.status.as_ref().is_some_and(|status| !status.refused) {
                out.nav = Nav::Pop;
            }
            out
        })
    }
}

/// Everything of one app that wears the tag.
struct TagInApp {
    id: String,
    app: &'static str,
    kind: &'static str,
    loaded: usize,
}

impl RoomScreen for TagInApp {
    fn key(&self) -> String {
        format!("{PREFIX}{}{IN_APP}{}", self.id, self.app)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let title = match named(b, &self.id, &self.key()) {
            Ok(title) => title,
            Err(page) => return *page,
        };
        let page = room(wire::RoomKind::PushedPage, &self.key())
            .title(&app_label(self.app))
            .subtitle(&title)
            .back_from(b, &title);
        if self.app == "photos" {
            let scope = super::photos::gallery::Scope::Tag(self.id.clone());
            let next = ("section/items/more", "section/items");
            return match super::photos::photos_in(b, &scope, self.loaded, next) {
                Ok(photos) => page
                    .subtitle(&format!("{title} · {}", photos.count))
                    .ready(photos.content)
                    .build(),
                Err(refused) => page
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build(),
            };
        }
        let args = Args::new().text("tag", &self.id).text("kind", self.kind);
        let found = match b.pages(&reads::WEARERS, &args, self.loaded, LastPage::Keep) {
            Ok(found) => found,
            Err(refused) => {
                return page
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        self.loaded = self.loaded.max(found.rows.len());
        let more = found.next.is_some();
        let cards = Cards::of(b, found.rows.iter().map(|(id, _)| (self.kind, id.as_str())));
        let rows = rows(b, &cards, self.kind, &found.rows);
        let section = blocks::section(&mut b.sel, "section/items", "").blocks(rows);
        let content = if more {
            section.next_page(&mut b.sel, "section/items/more")
        } else {
            section
        };
        page.ready(vec![content.into_block()]).build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(PAGE);
        }
        Outcome::default()
    }
}

#[cfg(test)]
mod tests {
    use super::super::around::tests::{Reading, made, vault};
    use super::super::ui::Ui;
    use super::*;

    #[test]
    fn a_tag_page_costs_the_same_statements_however_many_items_wear_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = vault(dir.path(), "tag-bounds");
        let account = made(
            &handle,
            "account.add",
            json!({ "title": "Card", "type": "checking", "currency": "USD" }),
        );
        let wear = |round: usize| {
            let ids = [
                ("note.add", json!({ "title": format!("Note {round}"), "body": "x" })),
                ("task.add", json!({ "title": format!("Task {round}") })),
                ("person.add", json!({ "title": format!("Person {round}") })),
                (
                    "event.add",
                    json!({ "title": format!("Event {round}"), "starts": "2026-11-26T10:00",
                            "ends": "2026-11-26T10:30", "timing": "floating" }),
                ),
                (
                    "transaction.add",
                    json!({ "account_id": account, "posted_on": "2026-11-24",
                            "amount": centraid_vault::commands::money::magnitude(-100 - i64::try_from(round).unwrap(), "USD"), "flow": centraid_vault::commands::money::flow(-100 - i64::try_from(round).unwrap()), "title": format!("Shop {round}") }),
                ),
                (
                    "workout.add",
                    json!({ "kind": "run", "title": format!("Run {round}"),
                            "starts": format!("2026-11-24T10:{round:02}:00.000Z") }),
                ),
            ]
            .map(|(name, input)| made(&handle, name, input));
            handle
                .command(
                    "tag.add",
                    &json!({ "ids": ids, "label": "trip" }),
                    &format!("t{round}"),
                )
                .expect("tagged")
                .output["tag"]
                .as_str()
                .expect("the tag")
                .to_owned()
        };
        let tag = wear(0);
        let door = Reading {
            path: handle
                .with_vault(|vault| Ok(vault.path().to_owned()))
                .expect("path"),
            naming: Vec::new(),
        };
        let cost = || {
            let mut ui = Ui::default();
            let mut build = Build::new(&mut ui, &door, 1);
            let page = TagPage { id: tag.clone() }.build(&mut build);
            let Some(wire::room::State::Ready(ready)) = page.state else {
                panic!("the tag's page: {:?}", page.state);
            };
            assert_eq!(ready.blocks.len(), 6);
            build.reader().expect("reader").answered()
        };
        let few = cost();
        for round in 1..30 {
            wear(round);
        }
        assert_eq!(cost(), few, "whatever wears it");
        assert_eq!(few, 14, "the tag, its counts, and two for each app");
    }
}
