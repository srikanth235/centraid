use super::reading::Destination;
use crate::kit::read::Page;
use crate::strings::{Locale, backup, backup_home as words, fill};
use centraid_api_proto::core_v1 as wire;
use centraid_vault::time::FireZone;
use prost::Message;
use wire::{CheckpointNotesRequest as Request, CheckpointNotesResponse as Answer};

#[derive(Default)]
pub(super) struct History {
    revision: u32,
    page: Option<Page<Step>>,
    request: Request,
    answer: Answer,
    when: String,
}

#[derive(Clone, Copy)]
enum Step {
    Devices,
    Backups,
    Notes,
    Preview(usize),
    Saved,
}

fn ready(data: Step) -> Page<Step> {
    Page::Ready { data, note: None }
}

enum Action {
    Open,
    Device(String),
    Backups,
    Pick(usize, String),
    More,
    Preview(usize),
    Notes,
    Save(usize),
    Close,
}

fn title(locale: Locale, note: &wire::RetainedNote) -> String {
    let name = if note.title.trim().is_empty() {
        words::history_untitled(locale)
    } else {
        note.title.clone()
    };
    if note.trashed {
        fill(&words::history_trash(locale), &[("title", &name)])
    } else {
        name
    }
}

impl History {
    pub fn close(&mut self) {
        *self = Self {
            revision: self.revision.wrapping_add(1),
            ..Self::default()
        };
    }

    pub fn view(&self, locale: Locale, zone: &str, devices: &[Destination]) -> wire::BackupHistory {
        self.menu(locale, zone, devices).0
    }

    fn menu(
        &self,
        l: Locale,
        zone: &str,
        devices: &[Destination],
    ) -> (wire::BackupHistory, Vec<Action>) {
        let mut view = wire::BackupHistory::default();
        let mut actions = Vec::new();
        let mut add = |label, action| {
            actions.push(action);
            view.choices.push(wire::backup_history::Choice {
                label,
                action: (u64::from(self.revision) << 32) | actions.len() as u64,
            });
        };
        let Some(page) = &self.page else {
            add(words::history_title(l), Action::Open);
            return (view, actions);
        };
        view.title = words::history_title(l);
        match page {
            Page::Ready {
                data: Step::Devices,
                ..
            } => {
                view.message = words::history_pick(l);
                for d in devices {
                    add(
                        if d.label.trim().is_empty() {
                            backup::backup_unnamed(l)
                        } else {
                            d.label.clone()
                        },
                        Action::Device(d.gateway_id.clone()),
                    );
                }
            }
            Page::Loading => {
                view.message = if self.request.save_note_id.is_empty() {
                    words::history_loading(l)
                } else {
                    words::history_saving(l)
                }
            }
            Page::Ready {
                data: Step::Backups,
                ..
            } => {
                view.message = if self.answer.checkpoints.is_empty() {
                    words::history_empty_backups(l)
                } else {
                    words::history_help(l)
                };
                let zone = FireZone::named(zone)
                    .or_else(|_| FireZone::named("UTC"))
                    .expect("UTC");
                for (i, checkpoint) in self.answer.checkpoints.iter().enumerate() {
                    let ms = checkpoint.taken_at_ms;
                    let w = zone.wall_clock(i64::try_from(ms).unwrap_or(i64::MAX));
                    let date = format!("{:04}-{:02}-{:02}", w.year, w.month, w.day);
                    let label = format!(
                        "{} · {} {:02}:{:02}:{:02}",
                        i + 1,
                        date,
                        w.hour,
                        w.minute,
                        ms / 1000 % 60
                    );
                    add(label.clone(), Action::Pick(i, label));
                }
            }
            Page::Ready {
                data: Step::Notes, ..
            } => {
                view.message = self.when.clone();
                if self.answer.notes.is_empty() {
                    view.message
                        .push_str(&format!("\n{}", words::history_empty(l)));
                }
                for (i, n) in self.answer.notes.iter().enumerate() {
                    add(title(l, n), Action::Preview(i));
                }
                if !self.answer.next_after_note_id.is_empty() {
                    add(words::history_more(l), Action::More);
                }
            }
            Page::Ready {
                data: Step::Preview(i),
                ..
            } => {
                let note = &self.answer.notes[*i];
                view.message = format!("{}\n\n{}\n\n{}", self.when, title(l, note), note.body);
                add(words::history_save(l), Action::Save(*i));
                add(words::history_notes(l), Action::Notes);
            }
            Page::Ready {
                data: Step::Saved, ..
            } => view.message = words::history_saved(l),
            Page::Failed | Page::Refused(_) | Page::Empty => view.message = words::history_error(l),
        }
        if !matches!(
            page,
            Page::Loading
                | Page::Ready {
                    data: Step::Devices | Step::Backups,
                    ..
                }
        ) {
            add(words::history_back(l), Action::Backups);
        }
        if !matches!(page, Page::Loading) || self.request.save_note_id.is_empty() {
            add(words::history_close(l), Action::Close);
        }
        (view, actions)
    }

    fn tag(&self) -> String {
        format!("backup.history.{}", self.revision)
    }

    pub fn press(
        &mut self,
        id: u64,
        l: Locale,
        zone: &str,
        devices: &[Destination],
    ) -> Option<(String, Request)> {
        let (view, actions) = self.menu(l, zone, devices);
        let action = actions
            .into_iter()
            .zip(view.choices)
            .find(|(_, c)| c.action == id)?
            .0;
        self.revision = self.revision.wrapping_add(1);
        match action {
            Action::Close => {
                self.close();
                return None;
            }
            Action::Open if devices.len() != 1 => {
                self.page = Some(ready(Step::Devices));
                return None;
            }
            Action::Open => self.request.gateway_id.clone_from(&devices[0].gateway_id),
            Action::Device(id) => self.request.gateway_id = id,
            Action::Backups => {
                self.request = Request {
                    gateway_id: self.request.gateway_id.clone(),
                    ..Request::default()
                }
            }
            Action::Pick(i, label) => {
                self.when = label;
                self.request
                    .checkpoint
                    .clone_from(&self.answer.checkpoints[i].checkpoint);
            }
            Action::More => self
                .request
                .after_note_id
                .clone_from(&self.answer.next_after_note_id),
            Action::Preview(i) => {
                self.page = Some(ready(Step::Preview(i)));
                return None;
            }
            Action::Notes => {
                self.page = Some(ready(Step::Notes));
                return None;
            }
            Action::Save(i) => self
                .request
                .save_note_id
                .clone_from(&self.answer.notes[i].id),
        }
        self.answer = Answer::default();
        self.page = Some(Page::loading());
        Some((self.tag(), self.request.clone()))
    }

    pub fn finish(&mut self, done: &wire::OffThreadDone) {
        if !matches!(self.page, Some(Page::Loading)) || done.tag != self.tag() {
            return;
        }
        self.revision = self.revision.wrapping_add(1);
        self.page = Some(Page::Failed);
        let Some(wire::response::Kind::CheckpointNotes(answer)) =
            wire::VaultCalled::decode(done.bytes.as_slice())
                .ok()
                .filter(|c| c.error.is_none())
                .and_then(|c| wire::Response::decode(c.response.as_slice()).ok())
                .and_then(|r| r.kind)
        else {
            return;
        };
        let step = if !self.request.save_note_id.is_empty() {
            if answer.saved_note_id.is_empty() {
                return;
            }
            Step::Saved
        } else if self.request.checkpoint.is_empty() {
            Step::Backups
        } else {
            Step::Notes
        };
        self.page = Some(ready(step));
        self.answer = answer;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(tag: String, page: Answer) -> wire::OffThreadDone {
        wire::OffThreadDone {
            tag,
            bytes: wire::VaultCalled {
                response: wire::Response {
                    kind: Some(wire::response::Kind::CheckpointNotes(page)),
                }
                .encode_to_vec(),
                ..Default::default()
            }
            .encode_to_vec(),
        }
    }

    #[test]
    fn only_the_preview_can_copy_and_late_answers_cannot_reopen_it() {
        let mut history = History::default();
        let devices = [Destination {
            gateway_id: "desk".into(),
            ..Default::default()
        }];
        let first = |h: &History| h.view(Locale::En, "UTC", &devices).choices[0].action;
        let press = |h: &mut History, id| h.press(id, Locale::En, "UTC", &devices);
        let open = first(&history);
        let (tag, request) = press(&mut history, open).unwrap();
        assert_eq!(request.gateway_id, "desk");
        history.finish(&answer(
            tag,
            Answer {
                checkpoints: vec![wire::RetainedCheckpoint {
                    checkpoint: vec![1; 32],
                    ..Default::default()
                }],
                ..Default::default()
            },
        ));
        let pick = first(&history);
        let (tag, request) = press(&mut history, pick).unwrap();
        assert_eq!(request.checkpoint, vec![1; 32]);
        let notes = answer(
            tag,
            Answer {
                notes: vec![wire::RetainedNote {
                    id: "old".into(),
                    trashed: true,
                    title: "recipe".into(),
                    body: "private".into(),
                    ..Default::default()
                }],
                ..Default::default()
            },
        );
        history.finish(&notes);
        assert!(
            history.view(Locale::En, "UTC", &devices).choices[0]
                .label
                .contains("Trash")
        );
        let preview = first(&history);
        assert!(press(&mut history, preview).is_none());
        assert!(
            history
                .view(Locale::En, "UTC", &devices)
                .message
                .contains("private")
        );
        let save = first(&history);
        let (tag, request) = press(&mut history, save).unwrap();
        assert_eq!(request.save_note_id, "old");
        assert!(press(&mut history, save).is_none());
        history.finish(&answer(
            tag,
            Answer {
                saved_note_id: "new".into(),
                ..Default::default()
            },
        ));
        assert!(matches!(
            history.page,
            Some(Page::Ready {
                data: Step::Saved,
                ..
            })
        ));
        history.close();
        history.finish(&notes);
        assert!(history.answer.notes.is_empty());
        assert!(history.view(Locale::En, "UTC", &devices).message.is_empty());
    }
}
