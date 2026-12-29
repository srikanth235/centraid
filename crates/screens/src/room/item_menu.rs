use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::entity;
use centraid_domain::read::Args;
use serde_json::json;

use super::screen::{Event, Outcome};
use super::selector::{Act, Handler, Sel};
use super::{blocks, link_picker, organize};
use crate::strings::{Locale, shared as words};

const EN: Locale = Locale::En;
const SHARE: &str = "item:share:";
const DOWNLOAD: &str = "item:download:";
const SNOOZE: &str = "item:snooze:";
const TRASH_PERSON: &str = "item:trash-person:";
const TRASH_THIS_PERSON: &str = "item:trash-this-person:";

#[must_use]
pub fn star(id: &str, starred: bool) -> Handler {
    let verb = if starred {
        "flag.clear/starred"
    } else {
        "flag.set/starred"
    };
    Handler::Act(Act::new(verb, json!({ "flag": "starred", "ids": [id] })))
}

#[must_use]
pub fn star_label(starred: bool) -> String {
    if starred {
        words::menu_unstar(EN)
    } else {
        words::menu_star(EN)
    }
}

#[must_use]
pub fn share(id: &str) -> Handler {
    Handler::Tag(format!("{SHARE}{id}"))
}

#[must_use]
pub fn download(id: &str) -> Handler {
    Handler::Tag(format!("{DOWNLOAD}{id}"))
}

pub fn handle(e: &mut Event<'_>, tag: &str) -> Option<Outcome> {
    if let Some(id) = tag.strip_prefix(SHARE) {
        return Some(hand_over(e, id));
    }
    if let Some(id) = tag.strip_prefix(SNOOZE) {
        return Some(an_hour_later(e, id));
    }
    if let Some(id) = tag.strip_prefix(TRASH_PERSON) {
        return Some(super::people::trash(e, id, false));
    }
    if let Some(id) = tag.strip_prefix(TRASH_THIS_PERSON) {
        return Some(super::people::trash(e, id, true));
    }
    tag.strip_prefix(DOWNLOAD).map(|id| original(e, id))
}

fn an_hour_later(e: &mut Event<'_>, id: &str) -> Outcome {
    let until = centraid_vault::clock::format_iso_ms(e.door.now_ms().saturating_add(3_600_000));
    match e.door.act(&Act::new(
        "alert.snooze",
        json!({ "entity_id": id, "until": until }),
    )) {
        Ok(done) => Outcome::done(&done.sentence, done.undo),
        Err(refused) => Outcome::refuse(&refused.0),
    }
}

/// An occurrence is named `<event>/<its start>`.
fn kind_of(e: &Event<'_>, id: &str) -> Option<String> {
    let id = id.split_once('/').map_or(id, |(event, _)| event);
    let reader = e.door.reader().ok()?;
    let meta = reader
        .run(&entity::META_BY_ID, &Args::new().text("id", id))
        .ok()?;
    meta.rows.into_iter().next().map(|meta| meta.kind)
}

fn hand_over(e: &mut Event<'_>, id: &str) -> Outcome {
    match kind_of(e, id).as_deref() {
        Some("document") => super::docs::share(e, id),
        Some("event") => super::calendar::share(e, id),
        Some("note") => super::notes::share(e, id),
        Some("person") => super::people::share(e, id),
        Some("photo") => super::photos::share(e, id),
        Some("task") => super::reminders::share(e, id),
        Some("txn") => super::money::share(e, id),
        Some("workout") => super::health::share(e, id),
        _ => Outcome::refuse(&words::share_failed(EN)),
    }
}

fn original(e: &mut Event<'_>, id: &str) -> Outcome {
    match kind_of(e, id).as_deref() {
        Some("document") => super::docs::original(e, id),
        Some("photo") => super::photos::original(e, id),
        _ => Outcome::refuse(&words::read_failed(EN)),
    }
}

#[must_use]
pub fn snooze(id: &str) -> Handler {
    Handler::Tag(format!("{SNOOZE}{id}"))
}

/// The menu of one thing, the same from its row and from its page: Share, Star, Tag, Link to…, its
/// own actions, History, then Move to trash apart.
pub struct ItemMenu<'a> {
    sel: &'a mut Sel,
    at: String,
    id: String,
    share: Vec<wire::RoomMenuItem>,
    star: Vec<wire::RoomMenuItem>,
    tag: Vec<wire::RoomMenuItem>,
    link: Vec<wire::RoomMenuItem>,
    moves: Vec<wire::RoomMenuItem>,
    own: Vec<wire::RoomMenuItem>,
    history: Vec<wire::RoomMenuItem>,
    select: Vec<wire::RoomMenuItem>,
    trash: Vec<wire::RoomMenuItem>,
}

impl<'a> ItemMenu<'a> {
    pub fn new(sel: &'a mut Sel, at: &str, id: &str) -> Self {
        Self {
            sel,
            at: at.to_owned(),
            id: id.to_owned(),
            share: Vec::new(),
            star: Vec::new(),
            tag: Vec::new(),
            link: Vec::new(),
            moves: Vec::new(),
            own: Vec::new(),
            history: Vec::new(),
            select: Vec::new(),
            trash: Vec::new(),
        }
    }

    fn item(
        &mut self,
        name: &str,
        label: &str,
        icon: &str,
        handler: Handler,
    ) -> wire::RoomMenuItem {
        let id = format!("{}/{name}", self.at);
        blocks::iconed_item(blocks::menu_item(self.sel, &id, label, handler), icon)
    }

    #[must_use]
    pub fn share(self) -> Self {
        let handler = share(&self.id);
        self.share_by(handler)
    }

    #[must_use]
    pub fn share_by(mut self, handler: Handler) -> Self {
        self.share = vec![self.item("share", &words::kit_share(EN), "Share", handler)];
        self
    }

    #[must_use]
    pub fn star(mut self, starred: bool) -> Self {
        let handler = star(&self.id, starred);
        self.star = vec![self.item("star", &star_label(starred), "Star", handler)];
        self
    }

    #[must_use]
    pub fn tag(self) -> Self {
        let handler = Handler::Open(organize::route(&[&self.id]));
        self.tag_by(handler)
    }

    #[must_use]
    pub fn tag_by(mut self, handler: Handler) -> Self {
        self.tag = vec![self.item("tag", &words::organize(EN), "Tag", handler)];
        self
    }

    #[must_use]
    pub fn link(mut self) -> Self {
        self.link = vec![link_picker::menu_item(self.sel, &self.at, &self.id)];
        self
    }

    #[must_use]
    pub fn moves(mut self) -> Self {
        self.moves = vec![organize::move_one(self.sel, &self.at, &self.id)];
        self
    }

    #[must_use]
    pub fn own(mut self, name: &str, label: &str, icon: &str, handler: Handler) -> Self {
        let item = self.item(name, label, icon, handler);
        self.own.push(item);
        self
    }

    #[must_use]
    pub fn own_items(mut self, items: impl IntoIterator<Item = wire::RoomMenuItem>) -> Self {
        self.own.extend(items);
        self
    }

    #[must_use]
    pub(super) fn location(self, recorded: bool) -> Self {
        if !recorded {
            return self;
        }
        let open = super::location::page(&self.id);
        self.own(
            "location",
            &crate::strings::follow::location_saved(EN),
            "MapPin",
            open,
        )
    }

    #[must_use]
    pub fn history(mut self, page: &str) -> Self {
        let handler = Handler::Open(format!("{page}/versions"));
        self.history = vec![self.item("versions", &words::history_title(EN), "History", handler)];
        self
    }

    /// A list's own way into its selection, so only a row has it.
    #[must_use]
    pub fn select(mut self, row: &str) -> Self {
        let handler = Handler::SelectWith(row.to_owned());
        self.select = vec![self.item("select", &words::menu_select(EN), "CheckCircle", handler)];
        self
    }

    #[must_use]
    pub fn trash(mut self, handler: Handler) -> Self {
        let mut trash = self.item("trash", &words::trash_move(EN), "Trash", handler);
        trash.destructive = true;
        self.trash = vec![trash];
        self
    }

    /// What erases at once stands where Move to trash does, and in its red.
    #[must_use]
    pub fn delete(mut self, handler: Handler) -> Self {
        let mut delete = self.item("delete", &words::kit_delete(EN), "Trash", handler);
        delete.destructive = true;
        self.trash = vec![delete];
        self
    }

    #[must_use]
    pub fn build(self) -> wire::RoomMenu {
        let Self {
            sel,
            at,
            id: _,
            share,
            star,
            tag,
            link,
            moves,
            own,
            history,
            select,
            trash,
        } = self;
        let items = [share, star, tag, link, moves, own, history, select].concat();
        let sections = [items, trash]
            .into_iter()
            .filter(|items| !items.is_empty())
            .map(|items| blocks::menu_section("", items))
            .collect();
        blocks::menu(&at, sections, sel)
    }
}

/// Moves one ordinary thing to trash. From its own page, that page closes.
#[must_use]
pub fn to_trash(id: &str, on_page: bool) -> Handler {
    let act = Act::new("entity.trash", json!({ "ids": [id] }));
    Handler::Act(if on_page { act.then_back() } else { act })
}

#[must_use]
pub fn person_to_trash(id: &str, on_page: bool) -> Handler {
    let tag = if on_page {
        TRASH_THIS_PERSON
    } else {
        TRASH_PERSON
    };
    Handler::Tag(format!("{tag}{id}"))
}
