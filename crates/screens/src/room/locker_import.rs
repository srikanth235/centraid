//! Passwords from another app's file. Choosing the file is not a Locker page: the system's picker
//! can take the app out of front, which locks Locker, and the choice has to outlive that. It shows
//! nothing Locker holds, and asks for the unlock again when it has to. Everything read from the
//! file is on Locker's own pages.

use std::path::{Path, PathBuf};

use centraid_api_proto::core_v1 as wire;
use wire::shell_effect_result::Outcome as Answer;

use super::blocks;
use super::frame::room;
use super::locker::{LOCKER, ask_to_unlock_as, item_mark, type_label};
use super::screen::{Build, Event, Input, Outcome, RoomScreen};
use super::selector::Handler;
use crate::strings::{Locale, fill, locker as words, shared};

const EN: Locale = Locale::En;
pub(super) const CHOOSE: &str = "import/locker";
pub(super) const REVIEW: &str = "locker/import";
pub(super) const ALL: &str = "locker/import/all";
pub(super) const CHANGES: &str = "locker/import/changes";
pub(super) const UNLOCK: &str = "import:unlock";
const SHOWN_FIRST: usize = 3;
const PAGE: usize = 50;

/// The app's own temporary copy of the chosen file, deleted when this goes.
pub(super) struct Chosen {
    pub path: PathBuf,
    pub name: String,
    pub media_type: String,
}

impl Chosen {
    pub(super) fn of(file: &wire::ShellPickedItem) -> Self {
        Self {
            path: PathBuf::from(&file.path),
            name: file.name.clone(),
            media_type: file.media_type.clone(),
        }
    }
}

impl Drop for Chosen {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[derive(Default)]
pub(super) struct ChooseFile {
    waiting: Option<Chosen>,
}

impl ChooseFile {
    fn read(&mut self, e: &Event<'_>) -> Outcome {
        let Some(chosen) = self.waiting.take() else {
            return Outcome::default();
        };
        match e
            .door
            .locker_import_read(Path::new(&chosen.path), &chosen.name)
        {
            Ok(()) => Outcome::push(REVIEW),
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }

    fn unlocked(&mut self, e: &Event<'_>, answer: Option<&Answer>) -> Outcome {
        let refused = match opened_for(e, answer) {
            Ok(true) => return self.read(e),
            Ok(false) => None,
            Err(refused) => Some(refused),
        };
        self.waiting = None;
        refused.map_or_else(Outcome::default, |refused| Outcome::refuse(&refused))
    }
}

/// Opens Locker again for a file that waits: `false` when the member closed the check.
pub(super) fn opened_for(e: &Event<'_>, answer: Option<&Answer>) -> Result<bool, String> {
    match answer {
        Some(Answer::Owner(owner)) if owner.passed => e
            .door
            .locker_unlock()
            .map(|_| true)
            .map_err(|_| words::wall_unlock_failed(EN)),
        Some(Answer::Owner(owner)) if owner.no_passcode => Err(words::wall_no_passcode(EN)),
        Some(Answer::Owner(owner)) if !owner.cancelled => {
            let _ = e.door.locker_unlock_failed();
            Err(words::wall_unlock_failed(EN))
        }
        _ => Ok(false),
    }
}

impl RoomScreen for ChooseFile {
    fn key(&self) -> String {
        CHOOSE.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let choose = wire::RoomAction {
            primary: true,
            ..blocks::action(
                &mut b.sel,
                "import/choose",
                &words::import_choose(EN),
                "",
                Handler::Tag("import:choose".to_owned()),
            )
        };
        let mut glyph = blocks::glyph("Download", "app.locker");
        glyph.tinted = true;
        room(wire::RoomKind::PushedPage, CHOOSE)
            .title(&words::import_title(EN))
            .back(&mut b.sel, &words::title(EN))
            .ready(vec![
                blocks::explained(
                    glyph,
                    &words::import_intro(EN),
                    &words::import_how(EN),
                    Some(choose),
                ),
                blocks::footnote(&words::import_here(EN)),
            ])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match (tag, input) {
            ("import:choose", _) => {
                self.waiting = None;
                Outcome::effect(
                    "import:chosen",
                    wire::shell_effect::Kind::PickFile(wire::ShellPickFile {
                        types: [
                            "text/csv",
                            ".csv",
                            "application/json",
                            ".json",
                            "text/plain",
                        ]
                        .map(str::to_owned)
                        .to_vec(),
                        multiple: false,
                        temporary: true,
                    }),
                )
            }
            ("import:chosen", Input::Effect(result)) => match result.outcome.as_ref() {
                Some(Answer::Picked(picked)) => {
                    let mut files = picked.items.iter().map(Chosen::of);
                    self.waiting = files.next();
                    if e.door.locker_unlocked() {
                        self.read(e)
                    } else {
                        ask_to_unlock_as(UNLOCK)
                    }
                }
                Some(Answer::Failed(failed)) if failed.cancelled => Outcome::default(),
                _ => Outcome::refuse(&words::import_unread(EN)),
            },
            (UNLOCK, Input::Effect(result)) => self.unlocked(e, result.outcome.as_ref()),
            _ => Outcome::default(),
        }
    }
}

/// The file is closed: the member left, or Locker locked and opened again.
fn closed(b: &mut Build<'_>, key: &str) -> wire::Room {
    let back = blocks::action(
        &mut b.sel,
        "import/again",
        &words::import_choose(EN),
        "",
        Handler::Back,
    );
    room(wire::RoomKind::PushedPage, key)
        .title(&words::import_title(EN))
        .back(&mut b.sel, &words::title(EN))
        .secure()
        .ready(vec![blocks::empty(
            blocks::glyph("Download", "app.locker"),
            &words::import_closed(EN),
            Some(back),
        )])
        .build()
}

fn item_rows(
    b: &mut Build<'_>,
    rows: &[centraid_core::locker_import::ImportRow],
) -> Vec<wire::RoomBlock> {
    rows.iter()
        .enumerate()
        .map(|(at, item)| {
            let meta = if item.username.is_empty() {
                type_label(&item.item_type)
            } else {
                item.username.clone()
            };
            blocks::still_row(&mut b.sel, &format!("import/item/{at}"), &item.title)
                .mark(item_mark(&item.title))
                .meta(&meta)
                .into_block()
        })
        .collect()
}

fn only_logins(preview: &centraid_core::locker_import::ImportPreview) -> bool {
    preview.items.iter().all(|item| item.item_type == "login")
}

pub(super) struct ReviewImport;

impl RoomScreen for ReviewImport {
    fn key(&self) -> String {
        REVIEW.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let Some(preview) = b.door.locker_import_preview() else {
            return closed(b, REVIEW);
        };
        let new = preview.items.len() as u64;
        let logins = only_logins(&preview);
        let counted = |of_logins: fn(Locale, u64) -> String,
                       of_items: fn(Locale, u64) -> String| {
            if logins {
                of_logins(EN, new)
            } else {
                of_items(EN, new)
            }
        };
        let title = if new == 0 {
            words::import_nothing_new(EN)
        } else {
            counted(words::import_new_logins, words::import_new_items)
        };
        let mut content = Vec::new();
        if new > 0 {
            let first = &preview.items[..preview.items.len().min(SHOWN_FIRST)];
            let mut rows = item_rows(b, first);
            if preview.items.len() > SHOWN_FIRST {
                rows.push(
                    blocks::row(
                        &mut b.sel,
                        "import/all",
                        &counted(words::import_all_logins, words::import_all_items),
                        Handler::Open(ALL.to_owned()),
                    )
                    .chevron()
                    .into_block(),
                );
            }
            content.push(
                blocks::section(&mut b.sel, "section/import", "")
                    .blocks(rows)
                    .into_block(),
            );
        }
        if !preview.warnings.is_empty() {
            let row = blocks::row(
                &mut b.sel,
                "import/changes",
                &words::import_changes(EN, preview.warnings.len() as u64),
                Handler::Open(CHANGES.to_owned()),
            )
            .chevron()
            .into_block();
            content.push(
                blocks::section(&mut b.sel, "section/changes", "")
                    .blocks(vec![row])
                    .into_block(),
            );
        }
        if preview.already > 0 {
            content.push(blocks::footnote(&words::import_already(
                EN,
                preview.already as u64,
            )));
        }
        if preview.repeated > 0 {
            content.push(blocks::footnote(&words::import_repeated(
                EN,
                preview.repeated as u64,
            )));
        }
        content.push(blocks::warning("AlertCircle", &words::import_delete(EN)));
        content.push(blocks::action_stack(if new == 0 {
            vec![wire::RoomAction {
                primary: true,
                ..blocks::action(
                    &mut b.sel,
                    "import/done",
                    &shared::kit_done(EN),
                    "",
                    Handler::Tag("import:done".to_owned()),
                )
            }]
        } else {
            let add = wire::RoomAction {
                primary: true,
                ..blocks::action(
                    &mut b.sel,
                    "import/add",
                    &counted(words::import_add_logins, words::import_add_items),
                    "",
                    Handler::Tag("import:add".to_owned()),
                )
            };
            let mut cancel = blocks::action(
                &mut b.sel,
                "import/cancel",
                &shared::kit_cancel(EN),
                "",
                Handler::Tag("import:done".to_owned()),
            );
            cancel.link = true;
            vec![add, cancel]
        }));
        room(wire::RoomKind::PushedPage, REVIEW)
            .title(&title)
            .subtitle(&fill(&words::import_from(EN), &[("file", &preview.label)]))
            .back(&mut b.sel, &words::import_title(EN))
            .secure()
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        match tag {
            "import:done" => Outcome::replace(LOCKER),
            "import:add" => {
                let logins = e
                    .door
                    .locker_import_preview()
                    .is_some_and(|preview| only_logins(&preview));
                match e.door.locker_import_add() {
                    Ok(done) => {
                        let listed = |name: &str| {
                            done.output
                                .as_ref()
                                .and_then(|output| output.get(name)?.as_array())
                                .map_or(0, Vec::len) as u64
                        };
                        let (added, left) = (listed("created_ids"), listed("left_out"));
                        let mut sentence = if logins {
                            words::import_added_logins(EN, added)
                        } else {
                            words::import_added_items(EN, added)
                        };
                        if left > 0 {
                            sentence = format!("{sentence} {}", words::import_not_added(EN, left));
                        }
                        Outcome {
                            nav: super::screen::Nav::Replace(LOCKER.to_owned()),
                            ..Outcome::done(&sentence, done.undo)
                        }
                    }
                    Err(refused) => Outcome::refuse(&refused.0),
                }
            }
            _ => Outcome::default(),
        }
    }
}

/// Every new item in the file, or everything in it that is left out or changed.
pub(super) struct ImportList {
    changes: bool,
    loaded: usize,
}

impl ImportList {
    pub(super) const fn items() -> Self {
        Self {
            changes: false,
            loaded: PAGE,
        }
    }

    pub(super) const fn changes() -> Self {
        Self {
            changes: true,
            loaded: PAGE,
        }
    }
}

impl RoomScreen for ImportList {
    fn key(&self) -> String {
        if self.changes { CHANGES } else { ALL }.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let key = self.key();
        let Some(preview) = b.door.locker_import_preview() else {
            return closed(b, &key);
        };
        let (title, held, rows) = if self.changes {
            let held = preview.warnings.len();
            let rows = preview.warnings[..held.min(self.loaded)]
                .iter()
                .enumerate()
                .map(|(at, warning)| {
                    blocks::still_row(&mut b.sel, &format!("import/change/{at}"), &warning.title)
                        .meta(&warning.reason)
                        .into_block()
                })
                .collect();
            (words::import_changes_title(EN), held, rows)
        } else {
            let held = preview.items.len();
            let title = if only_logins(&preview) {
                words::import_new_logins(EN, held as u64)
            } else {
                words::import_new_items(EN, held as u64)
            };
            (
                title,
                held,
                item_rows(b, &preview.items[..held.min(self.loaded)]),
            )
        };
        let mut section = blocks::section(&mut b.sel, "section/import", "").blocks(rows);
        if held > self.loaded {
            section = section.next_page(&mut b.sel, "section/import/next");
        }
        room(wire::RoomKind::PushedPage, &key)
            .title(&title)
            .back(&mut b.sel, &words::import_title(EN))
            .secure()
            .ready(vec![section.into_block()])
            .build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(PAGE);
        }
        Outcome::default()
    }
}
