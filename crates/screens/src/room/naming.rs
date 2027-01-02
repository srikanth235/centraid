//! A NAME THAT EXISTS. The line at the name field when another item of the kind has the name, the
//! one Rename sheet for what a member picks by name, and the one question before two become one.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::{entity, tags};
use centraid_domain::read::Args;
use serde_json::json;

use super::blocks;
use super::form::{self, Explicit, Field, Save};
use super::frame::room;
use super::screen::{Build, Event, Input, Nav, Outcome, Registry, RoomScreen};
use super::selector::{Act, Handler};
use crate::strings::{Locale::En as EN, fill, naming as words, shared};

const MAX_NAME_CHARS: usize = 200;
const NAME: &str = "name";

pub(super) struct ContainerEdit {
    title: String,
    color: String,
    icon: String,
    revision: i64,
}

impl ContainerEdit {
    pub(super) fn new(title: String, color: &str, icon: &str, revision: i64) -> Self {
        Self {
            title,
            color: color.to_owned(),
            icon: icon.to_owned(),
            revision,
        }
    }

    pub(super) fn changed(&self, title: &str, color: &str, icon: &str) -> bool {
        self.title != title || self.color != color || self.icon != icon
    }

    fn fields(
        saved: Option<&Self>,
        title: &str,
        color: &str,
        mark: &str,
    ) -> serde_json::Map<String, serde_json::Value> {
        let mut map = serde_json::Map::new();
        if saved.is_none_or(|old| old.title != title) {
            map.insert("title".into(), json!(title));
        }
        if saved.is_none_or(|old| old.color != color) {
            map.insert("color".into(), json!(color));
        }
        if saved.is_none_or(|old| old.icon != mark) {
            map.insert("icon".into(), json!((!mark.is_empty()).then_some(mark)));
        }
        map
    }

    pub(super) fn add(kind: &str, title: &str, color: &str, mark: &str) -> Act {
        let mut map = Self::fields(None, title, color, mark);
        map.insert("kind".into(), json!(kind));
        Act::new("container.add", map.into())
    }

    pub(super) fn edit(&self, id: &str, title: &str, color: &str, mark: &str) -> Option<Act> {
        let mut map = Self::fields(Some(self), title, color, mark);
        if map.is_empty() {
            return None;
        }
        map.insert("id".into(), json!(id));
        map.insert("expected_rev".into(), json!(self.revision));
        Some(Act::new("container.edit", map.into()))
    }
}

/// The live item of `kind` called `typed` where `own` sits (or at the top, for a new one).
pub fn taken(
    b: &mut Build<'_>,
    kind: &str,
    typed: &str,
    own: Option<&str>,
) -> Option<entity::Named> {
    let typed = typed.trim();
    if typed.is_empty() {
        return None;
    }
    let args = Args::new()
        .text("kind", kind)
        .text("title", typed)
        .text("own", own.unwrap_or_default());
    b.run(&entity::SAME_NAME, &args)
        .ok()?
        .rows
        .into_iter()
        .next()
}

/// The name field, and whether its name is free. One that is taken says so and offers the item that
/// has it: "Merge" while renaming, else "Use it", which sends `use:{id}`.
pub fn judged(
    b: &mut Build<'_>,
    kind: &str,
    typed: &str,
    own: Option<&str>,
    field: Field,
) -> (Field, bool) {
    if matches!(kind, "album" | "folder") {
        return (field, true);
    }
    let Some(other) = taken(b, kind, typed, own) else {
        return (field, true);
    };
    let (label, handler) = match own {
        Some(own) => (
            words::merge(EN),
            Handler::Open(merge_route(kind, own, &other.id)),
        ),
        None => (words::use_it(EN), Handler::Tag(format!("use:{}", other.id))),
    };
    let field = field
        .note(&fill(&words::exists(EN), &[("name", &other.title)]))
        .accessory(blocks::action(
            &mut b.sel,
            "name/exists",
            &label,
            "",
            handler,
        ));
    (field, false)
}

/// The form of a sheet that only asks for a name. Save sends `save`, and a name that is taken
/// keeps it off.
pub fn name_form(
    b: &mut Build<'_>,
    kind: &str,
    own: Option<&str>,
    was: &str,
    cancel: Handler,
) -> wire::RoomBlock {
    let field = form::text(
        &mut b.sel,
        &mut b.ui.fields,
        NAME,
        &words::field_name(EN),
        wire::RoomTextKind::Line,
        was,
        MAX_NAME_CHARS,
    )
    .required();
    let field = if own.is_none() {
        field.focused()
    } else {
        field
    };
    let typed = b.ui.fields.value(NAME).unwrap_or_default().to_owned();
    let (field, free) = judged(b, kind, &typed, own, field);
    let save = form::explicit(
        &mut b.sel,
        Explicit {
            save_label: &shared::kit_save(EN),
            save: Handler::Tag("save".to_owned()),
            cancel_label: &shared::kit_cancel(EN),
            cancel,
            save_enabled: !typed.trim().is_empty() && free,
            dirty: typed != was,
            drafted: false,
        },
    );
    form::form(vec![field.build()], Vec::new(), Save::Explicit(save))
}

/// The name typed in [`name_form`], or nothing after saying that one is needed.
pub fn typed_name(e: &mut Event<'_>) -> Option<String> {
    let name =
        e.ui.fields
            .value(NAME)
            .unwrap_or_default()
            .trim()
            .to_owned();
    if name.is_empty() {
        e.ui.fields.refuse(NAME, &words::name_required(EN));
        return None;
    }
    Some(name)
}

/// Empty the name field, for a sheet that asks for a name more than once.
pub fn forget(e: &mut Event<'_>) {
    e.ui.fields.reset(NAME, "");
}

/// What the live item `id` is called.
pub fn title_of(e: &Event<'_>, id: &str) -> String {
    e.door
        .reader()
        .ok()
        .and_then(|reader| {
            reader
                .run(&entity::META_BY_ID, &Args::new().text("id", id))
                .ok()
        })
        .and_then(|answer| answer.rows.into_iter().next())
        .map_or_else(String::new, |meta| meta.title)
}

#[must_use]
pub fn rename_route(id: &str) -> String {
    format!("rename/{id}")
}

/// What an item of `kind` is called where its name stands in a sentence or a title.
#[must_use]
pub fn shown(kind: &str, title: &str) -> String {
    if kind == "tag" {
        format!("#{title}")
    } else {
        title.to_owned()
    }
}

/// The title of a page that lists what `title` can be merged into.
#[must_use]
pub fn merge_pick_title(kind: &str, title: &str) -> String {
    fill(&words::merge_into(EN), &[("from", &shown(kind, title))])
}

/// The question before `from` becomes part of `into`.
#[must_use]
pub fn merge_route(kind: &str, from: &str, into: &str) -> String {
    match kind {
        "category" => format!("money/category/{from}/merge/{into}"),
        _ => format!("merge/{from}/{into}"),
    }
}

#[must_use]
pub fn registry() -> Registry {
    Registry::new().with(Box::new(|key| {
        if let Some(id) = key.strip_prefix("rename/") {
            return Some(Box::new(Rename {
                id: id.to_owned(),
                was: None,
            }));
        }
        let (from, into) = key.strip_prefix("merge/")?.split_once('/')?;
        Some(Box::new(Merge {
            from: from.to_owned(),
            into: into.to_owned(),
        }))
    }))
}

struct Rename {
    id: String,
    was: Option<entity::EntityMeta>,
}

fn meta(b: &mut Build<'_>, id: &str) -> Result<entity::EntityMeta, String> {
    b.run(&entity::META_BY_ID, &Args::new().text("id", id))
        .map_err(|error| error.0)?
        .rows
        .into_iter()
        .next()
        .ok_or_else(|| shared::read_failed(EN))
}

fn rename_title(kind: &str) -> String {
    match kind {
        "category" => words::rename(EN),
        "tag" => words::rename_tag(EN),
        "notebook" => words::rename_notebook(EN),
        "place" => words::rename_place(EN),
        "album" => words::rename_album(EN),
        "folder" => words::rename_folder(EN),
        "workout_kind" => words::rename_workout_kind(EN),
        "touch_kind" => words::rename_touch_kind(EN),
        _ => words::rename_relation(EN),
    }
}

impl RoomScreen for Rename {
    fn key(&self) -> String {
        rename_route(&self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let was = match self.was.clone().map_or_else(|| meta(b, &self.id), Ok) {
            Ok(was) => was,
            Err(sentence) => {
                return room(wire::RoomKind::Sheet, &self.key())
                    .title(&words::rename(EN))
                    .failed(&mut b.sel, &sentence, &shared::kit_retry(EN))
                    .build();
            }
        };
        let form = name_form(b, &was.kind, Some(&self.id), &was.title, Handler::Back);
        let title = rename_title(&was.kind);
        self.was = Some(was);
        room(wire::RoomKind::Sheet, &self.key())
            .title(&title)
            .ready(vec![form])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag != "save" {
            return Outcome::default();
        }
        let Some(name) = typed_name(e) else {
            return Outcome::default();
        };
        let retitle = Act::new("entity.retitle", json!({ "id": self.id, "title": name }));
        match e.door.act(&retitle) {
            Ok(done) if done.supersedes_undo => Outcome {
                nav: Nav::Pop,
                ..Outcome::done(&done.sentence, done.undo)
            },
            Ok(_) => Outcome::pop(),
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

struct Merge {
    from: String,
    into: String,
}

impl RoomScreen for Merge {
    fn key(&self) -> String {
        merge_route("", &self.from, &self.into)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let read = meta(b, &self.from).and_then(|from| Ok((from, meta(b, &self.into)?)));
        let (from, into) = match read {
            Ok(both) => both,
            Err(sentence) => {
                return room(wire::RoomKind::Sheet, &self.key())
                    .title(&words::merge(EN))
                    .failed(&mut b.sel, &sentence, &shared::kit_retry(EN))
                    .build();
            }
        };
        let (gone, kept) = (
            shown(&from.kind, &from.title),
            shown(&into.kind, &into.title),
        );
        let names = [("from", gone.as_str()), ("into", kept.as_str())];
        let (title, body) = if from.kind == "tag" {
            let worn = b
                .run(&tags::WORN, &Args::new().text("tag", &self.from))
                .ok()
                .and_then(|answer| answer.rows.into_iter().next())
                .unwrap_or_default();
            let total = super::tags::worn_total(&worn);
            let only_notes = total > 0 && worn.notes == total;
            let body = fill(&words::merge_tag_body(EN), &names);
            let items = if only_notes {
                crate::strings::notes::notes_count(EN, total)
            } else {
                crate::strings::tags::items_count(EN, total)
            };
            (
                fill(&words::merge_tag_title(EN), &names),
                fill(&body, &[("items", &items)]),
            )
        } else {
            (
                fill(&words::merge_title(EN), &names),
                fill(&words::merge_body(EN), &names),
            )
        };
        let confirm = blocks::confirm(
            &mut b.sel,
            blocks::Confirm {
                class: wire::RoomConfirmClass::Outlined,
                title: &title,
                body: &body,
                warning: "",
                confirm_label: &words::merge(EN),
                confirm: Handler::Tag(format!("merge:{}", from.kind)),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
            },
        );
        room(wire::RoomKind::Sheet, &self.key())
            .title(&title)
            .ready(vec![confirm])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        let Some(kind) = tag.strip_prefix("merge:") else {
            return Outcome::default();
        };
        let command = if kind == "place" {
            "place.merge"
        } else {
            "concept.merge"
        };
        let merge = Act::new(command, json!({ "from": self.from, "into": self.into }));
        let into = shown(kind, &title_of(e, &self.into));
        match e.door.act(&merge) {
            Ok(done) => Outcome {
                nav: Nav::Leave(self.from.clone()),
                ..Outcome::done(&fill(&words::merged(EN), &[("into", &into)]), done.undo)
            },
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}
