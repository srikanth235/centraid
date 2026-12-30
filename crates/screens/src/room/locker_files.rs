//! Files on a Locker item (#1301): the item page's own section, what adds one and what renames one.
//! Adding is not a Locker page, for the reason [`super::locker_import`] gives: the phone's picker can lock
//! Locker, and the choice has to outlive that. It names nothing Locker holds.

use centraid_api_proto::core_v1 as wire;
use centraid_core::locker_files::{FileNote, MOST_NAME};
use centraid_domain::apps::locker::LockerFieldMeta;
use serde_json::json;
use wire::ShellPreviewKind as Shown;
use wire::shell_effect::Kind as Ask;
use wire::shell_effect_result::Outcome as Answer;

use super::attachments::camera_refused;
use super::blocks;
use super::doc_kind;
use super::form::{self, Explicit, Save};
use super::frame::room;
use super::locker::ask_to_unlock_as;
use super::locker_import::{Chosen, UNLOCK, opened_for};
use super::screen::{Build, Event, Input, Nav, Outcome, RoomScreen};
use super::selector::{Act, Handler};
use crate::strings::{Locale, locker as words, shared};

const EN: Locale = Locale::En;
/// Then the item's id.
pub(super) const ADD: &str = "import/locker-file/";
pub(super) const OPEN: &str = "file:open:";
pub(super) const SHOWN: &str = "file:shown";
const PICKED: &str = "file:picked";

fn kind_of(media_type: &str) -> (Shown, String) {
    match media_type {
        "application/pdf" => (Shown::Pdf, words::file_pdf(EN)),
        "text/plain" => (Shown::Text, words::file_text(EN)),
        _ => (Shown::Image, words::file_photo(EN)),
    }
}

fn sized(note: &FileNote) -> String {
    let (_, kind) = kind_of(&note.media_type);
    super::docs::sized(&kind, i64::try_from(note.bytes).unwrap_or(i64::MAX))
}

/// The files `fields` holds, each opening here alone.
pub(super) fn section(
    b: &mut Build<'_>,
    item_id: &str,
    fields: &[&LockerFieldMeta],
) -> Vec<wire::RoomBlock> {
    let mut rows = Vec::new();
    for field in fields {
        let id = &field.id;
        let note = b.door.locker_file_note(item_id, id).ok();
        let mut remove = blocks::menu_item(
            &mut b.sel,
            &format!("file/{id}/remove"),
            &words::file_remove(EN),
            Handler::Act(Act::new(
                "locker.remove_field",
                json!({ "item_id": item_id, "field_id": id }),
            )),
        );
        remove.destructive = true;
        let mut items = vec![remove];
        let row = if let Some(note) = &note {
            items.insert(
                0,
                blocks::menu_item(
                    &mut b.sel,
                    &format!("file/{id}/rename"),
                    &words::file_rename(EN),
                    Handler::Open(rename_key(item_id, id)),
                ),
            );
            blocks::row(
                &mut b.sel,
                &format!("file/{id}"),
                doc_kind::name_of(&note.name),
                Handler::Tag(format!("{OPEN}{id}")),
            )
            .meta(&sized(note))
            .mark(blocks::glyph_mark(
                super::docs::kind_icon(doc_kind::kind_of(&note.media_type, &note.name)),
                "locker",
            ))
        } else {
            blocks::still_row(
                &mut b.sel,
                &format!("file/{id}"),
                &words::item_file_hidden(EN),
            )
            .meta(&words::file_name_unread(EN))
        };
        let menu = blocks::menu(
            &format!("file/{id}/menu"),
            vec![blocks::menu_section("", items)],
            &mut b.sel,
        );
        rows.push(row.menu_key(menu).into_block());
    }
    rows.push(
        blocks::row(
            &mut b.sel,
            "file/add",
            &words::file_add(EN),
            Handler::Open(format!("{ADD}{item_id}")),
        )
        .mark(blocks::glyph_mark("Plus", "locker"))
        .into_block(),
    );
    vec![
        blocks::section(&mut b.sel, "section/files", &words::files_heading(EN))
            .count_label(&fields.len().to_string())
            .blocks(rows)
            .into_block(),
        blocks::footnote(&words::files_note(EN)),
    ]
}

/// The file on the phone's screen, from memory.
pub(super) fn show(e: &Event<'_>, item_id: &str, field_id: &str) -> Outcome {
    match e.door.locker_file_opened(item_id, field_id) {
        Ok(mut opened) => Outcome::effect(
            SHOWN,
            Ask::ShowSealedFile(wire::ShellShowSealedFile {
                name: doc_kind::name_of(&opened.note.name).to_owned(),
                kind: kind_of(&opened.note.media_type).0 as i32,
                media_type: opened.note.media_type.clone(),
                data: std::mem::take(&mut *opened.data),
            }),
        ),
        Err(refused) => Outcome::refuse(&refused.0),
    }
}

pub(super) fn shown(input: &Input) -> Outcome {
    match input {
        Input::Effect(result) => match &result.outcome {
            Some(Answer::Failed(failed)) if !failed.cancelled => {
                Outcome::refuse(&shared::preview_unavailable(EN))
            }
            _ => Outcome::default(),
        },
        _ => Outcome::default(),
    }
}

pub(super) struct AddFile {
    item_id: String,
    /// What a photo or a scan is called: the phone knows neither by a name of its own.
    called: Option<String>,
    from_photos: bool,
    waiting: Option<Chosen>,
}

/// A photo picker may give a number in place of the photo's name.
fn numbered(chosen: &Chosen) -> bool {
    doc_kind::name_of(&chosen.name)
        .bytes()
        .all(|byte| byte.is_ascii_digit())
}

impl AddFile {
    pub(super) fn to(item_id: &str) -> Self {
        Self {
            item_id: item_id.to_owned(),
            called: None,
            from_photos: false,
            waiting: None,
        }
    }

    /// Adds the chosen file, then `after`.
    fn keep(&mut self, e: &Event<'_>, after: Nav) -> Outcome {
        let Some(chosen) = self.waiting.take() else {
            return Outcome::default();
        };
        let input = match e.door.locker_file_sealed(
            &self.item_id,
            &chosen.path,
            self.called.as_ref().unwrap_or(&chosen.name),
            &chosen.media_type,
        ) {
            Ok(input) => input,
            Err(refused) => return Outcome::refuse(&refused.0),
        };
        match e.door.act(&Act::new("locker.set_field", input)) {
            Ok(done) => Outcome {
                nav: after,
                ..Outcome::done(&words::file_added(EN), done.undo)
            },
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }

    fn picked(&mut self, e: &Event<'_>, answer: Option<&Answer>) -> Outcome {
        match answer {
            Some(Answer::Picked(picked)) => {
                let mut files = picked.items.iter().map(Chosen::of);
                self.waiting = files.next();
                drop(files.collect::<Vec<_>>());
                if self.from_photos && self.waiting.as_ref().is_some_and(numbered) {
                    self.called = Some(words::file_photo(EN));
                }
                if self.waiting.is_none() {
                    Outcome::default()
                } else if e.door.locker_unlocked() {
                    self.keep(e, Nav::Pop)
                } else {
                    ask_to_unlock_as(UNLOCK)
                }
            }
            Some(Answer::Failed(failed)) if failed.cancelled => Outcome::default(),
            Some(Answer::Failed(failed)) => Outcome::refuse(
                &camera_refused(failed).unwrap_or_else(|| words::file_not_taken(EN)),
            ),
            _ => Outcome::refuse(&words::file_not_taken(EN)),
        }
    }
}

impl RoomScreen for AddFile {
    fn key(&self) -> String {
        format!("{ADD}{}", self.item_id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let camera = b.door.has_camera();
        let items = [
            ("photo", words::file_choose_photo(EN), "Image", true),
            ("camera", words::file_take_photo(EN), "Camera", camera),
            ("scan", words::file_scan(EN), "FileText", camera),
            ("file", words::file_choose(EN), "Folder", true),
        ]
        .into_iter()
        .filter(|(.., offered)| *offered)
        .map(|(from, label, icon, _)| {
            blocks::iconed_item(
                blocks::menu_item(
                    &mut b.sel,
                    &format!("add/{from}"),
                    &label,
                    Handler::Tag(from.to_owned()),
                ),
                icon,
            )
        })
        .collect();
        let menu = blocks::menu(
            "add/menu",
            vec![blocks::menu_section("", items)],
            &mut b.sel,
        );
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::file_add(EN))
            .ready(vec![
                blocks::menu_block(menu),
                blocks::footnote(&words::file_limit(EN)),
            ])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        let photo = |camera| {
            Ask::PickPhoto(wire::ShellPickPhoto {
                camera,
                temporary: true,
                ..Default::default()
            })
        };
        let ask = match (tag, input) {
            ("photo", _) => photo(false),
            ("camera", _) => photo(true),
            ("scan", _) => Ask::ScanDocument(wire::ShellScanDocument { temporary: true }),
            ("file", _) => Ask::PickFile(wire::ShellPickFile {
                types: ["application/pdf", "image/*", "text/*"]
                    .map(str::to_owned)
                    .to_vec(),
                multiple: false,
                temporary: true,
            }),
            (PICKED, Input::Effect(result)) => return self.picked(e, result.outcome.as_ref()),
            (UNLOCK, Input::Effect(result)) => {
                return match opened_for(e, result.outcome.as_ref()) {
                    Ok(true) => self.keep(e, Nav::Swap(format!("locker/item/{}", self.item_id))),
                    Ok(false) => {
                        self.waiting = None;
                        Outcome::default()
                    }
                    Err(refused) => {
                        self.waiting = None;
                        Outcome::refuse(&refused)
                    }
                };
            }
            _ => return Outcome::default(),
        };
        self.called = match tag {
            "camera" => Some(words::file_photo(EN)),
            "scan" => Some(words::file_scanned(EN)),
            _ => None,
        };
        self.from_photos = tag == "photo";
        self.waiting = None;
        Outcome::effect(PICKED, ask)
    }
}

fn rename_key(item_id: &str, field_id: &str) -> String {
    format!("locker/item/{item_id}/file/{field_id}/rename")
}

pub(super) struct RenameFile {
    item_id: String,
    field_id: String,
    dirty: bool,
}

impl RenameFile {
    /// From what follows `locker/item/`.
    pub(super) fn of(rest: &str) -> Option<Self> {
        let (item_id, field) = rest.split_once("/file/")?;
        Some(Self {
            item_id: item_id.to_owned(),
            field_id: field.strip_suffix("/rename")?.to_owned(),
            dirty: false,
        })
    }
}

impl RoomScreen for RenameFile {
    fn key(&self) -> String {
        rename_key(&self.item_id, &self.field_id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let sheet = room(wire::RoomKind::Sheet, &self.key())
            .title(&words::file_rename(EN))
            .secure();
        let note = match b.door.locker_file_note(&self.item_id, &self.field_id) {
            Ok(note) => note,
            Err(refused) => {
                return sheet
                    .back_from(b, &words::title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let name = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "name",
            &words::file_name(EN),
            wire::RoomTextKind::Line,
            doc_kind::name_of(&note.name),
            MOST_NAME,
        )
        .build();
        let save = Save::Explicit(form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_save(EN),
                save: Handler::Tag("file:rename".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
                save_enabled: true,
                dirty: self.dirty,
                drafted: false,
            },
        ));
        sheet
            .ready(vec![form::form(vec![name], Vec::new(), save)])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if matches!(input, Input::Text(_)) {
            self.dirty = true;
            return Outcome::default();
        }
        if tag != "file:rename" {
            return Outcome::default();
        }
        let name = e.ui.fields.value("name").unwrap_or_default().to_owned();
        if name.trim().is_empty() {
            e.ui.fields.refuse("name", &words::file_name_empty(EN));
            return Outcome::default();
        }
        match e
            .door
            .locker_file_renamed(&self.item_id, &self.field_id, &name)
            .and_then(|input| e.door.act(&Act::new("locker.set_field", input)))
        {
            Ok(_) => Outcome::pop(),
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}
