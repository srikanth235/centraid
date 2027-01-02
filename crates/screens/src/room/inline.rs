use std::collections::BTreeMap;

use centraid_api_proto::core_v1::{self as wire, RoomAutosavePhase as Phase};
use serde_json::{Value, json};

use super::door::Door;
use super::field::{Taken, TextField};
use super::screen::{Build, Event, Input, Outcome};
use super::selector::{Act, Handler, Sel};
use super::ui::Ui;
use crate::strings::{Locale, shared};

const EN: Locale = Locale::En;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Title,
    Line,
    Words,
}

#[derive(Clone, Debug)]
struct Field {
    command: &'static str,
    id: String,
    key: &'static str,
    kind: Kind,
    token: i64,
    was_empty: bool,
    committed: TextField,
    phase: Phase,
}

impl Field {
    fn mentions(&self) -> bool {
        self.kind != Kind::Title && self.command != "person.edit"
    }

    fn name(&self) -> String {
        format!("inline/{}", self.key)
    }

    fn action(&self, sel: &mut Sel, action: &str) -> String {
        sel.on(
            format!("inline/{action}/{}/{}", self.key, self.token),
            Handler::Tag(format!("inline:{action}:{}:{}", self.key, self.token)),
        )
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct Editor {
    fields: BTreeMap<&'static str, Field>,
    active: Option<&'static str>,
    revision: Option<i64>,
}

impl Editor {
    fn current(&self) -> Option<&Field> {
        self.fields.get(self.active?)
    }

    pub(super) fn active(&self) -> bool {
        self.active.is_some()
    }

    pub(super) fn refused(&self) -> bool {
        self.current()
            .is_some_and(|field| field.phase == Phase::Refused)
    }

    pub(super) fn active_name(&self) -> Option<String> {
        self.current().map(Field::name)
    }

    pub(super) fn initial_revision(&self) -> Option<i64> {
        self.current().map(|field| field.token)
    }

    pub(super) fn revision(&self) -> Option<i64> {
        self.revision
    }

    pub(super) fn was_empty(&self, key: &str, value: &str) -> bool {
        self.current()
            .filter(|field| field.key == key)
            .map_or_else(|| value.trim().is_empty(), |field| field.was_empty)
    }

    pub(super) fn continues(&self, selector: &str) -> bool {
        let Some(field) = self.current() else {
            return false;
        };
        let (key, token) = (field.key, field.token);
        selector == format!("field/inline/{key}/{token}")
            || selector.starts_with(&format!("mention:inline/{key}/"))
            || ["autosave", "finish", "retry"]
                .iter()
                .any(|action| selector == format!("inline/{action}/{key}/{token}"))
    }
}

#[derive(Clone, Copy)]
pub(super) struct Edit<'a> {
    command: &'static str,
    id: &'a str,
    rev: i64,
    hint: &'a str,
}

impl<'a> Edit<'a> {
    pub(super) fn new(command: &'static str, id: &'a str, rev: i64) -> Self {
        Self {
            command,
            id,
            rev,
            hint: "",
        }
    }

    pub(super) fn hint(mut self, hint: &'a str) -> Self {
        self.hint = hint;
        self
    }

    pub(super) fn line(
        self,
        b: &mut Build<'_>,
        key: &'static str,
        value: &str,
        label: &str,
        max: usize,
    ) -> wire::RoomInlineText {
        let kind = if key == "title" {
            Kind::Title
        } else {
            Kind::Line
        };
        self.control(b, key, value, label, max, kind)
    }

    pub(super) fn words(
        self,
        b: &mut Build<'_>,
        key: &'static str,
        value: &str,
        label: &str,
        max: usize,
    ) -> wire::RoomInlineText {
        self.control(b, key, value, label, max, Kind::Words)
    }

    /// A saved description is either under the title or in the last Add notes
    /// row. Keep its place while typing even if an autosave fills or clears it.
    pub(super) fn description(
        self,
        b: &mut Build<'_>,
        hero: super::blocks::Hero,
        notes: &str,
        label: &str,
        max: usize,
    ) -> (super::blocks::Hero, Option<wire::RoomFact>) {
        let hint = shared::field_notes_hint(EN);
        let edit = Edit {
            hint: &hint,
            ..self
        };
        if b.ui.inline.was_empty("description", notes) {
            (
                hero,
                Some(edit.paragraph(b, "description", notes, label, max)),
            )
        } else {
            (
                hero.body_edit(edit.words(b, "description", notes, label, max)),
                None,
            )
        }
    }

    /// A missing value is tappable. The placeholder must never become a draft.
    pub(super) fn optional_line(
        self,
        b: &mut Build<'_>,
        key: &'static str,
        value: Option<&str>,
        label: &str,
        max: usize,
    ) -> wire::RoomFact {
        let value = value.unwrap_or_default();
        let empty = shared::phone_value_none(EN);
        let mut fact = super::blocks::fact(
            label,
            if value.is_empty() { &empty } else { value },
            wire::RoomFactKind::Text,
        );
        let hint = if self.hint.is_empty() {
            &empty
        } else {
            self.hint
        };
        fact.edit = Some(Edit { hint, ..self }.line(b, key, value, label, max));
        fact
    }

    /// An optional paragraph stays in the same row while its editor holds focus.
    pub(super) fn paragraph(
        self,
        b: &mut Build<'_>,
        key: &'static str,
        value: &str,
        label: &str,
        max: usize,
    ) -> wire::RoomFact {
        let empty = b.ui.inline.was_empty(key, value);
        // An Add row occupies the whole width until focus leaves it. Saving while
        // typing must not insert the label next to the field and move the caret.
        let mut fact = super::blocks::fact(
            if empty { self.hint } else { label },
            if empty { "" } else { value },
            wire::RoomFactKind::Text,
        );
        fact.edit = Some(self.words(b, key, value, label, max));
        fact
    }

    fn control(
        self,
        b: &mut Build<'_>,
        key: &'static str,
        value: &str,
        label: &str,
        max: usize,
        kind: Kind,
    ) -> wire::RoomInlineText {
        let active = b.ui.inline.active == Some(key);
        if !b.ui.inline.active() {
            b.ui.inline.revision = Some(self.rev);
        }
        let name = format!("inline/{key}");
        if !active {
            let fields = &mut b.ui.fields;
            if fields.get_or(&name, value).value() != value {
                fields.reset(&name, value);
            }
            b.ui.inline.fields.insert(
                key,
                Field {
                    command: self.command,
                    id: self.id.to_owned(),
                    key,
                    kind,
                    token: self.rev,
                    was_empty: value.trim().is_empty(),
                    committed: TextField::new(value),
                    phase: Phase::Clean,
                },
            );
        }
        let binding = &b.ui.inline.fields[key];
        let token = binding.token;
        let phase = binding.phase;
        let takes_mentions = binding.mentions();
        let finish_selector_id = binding.action(&mut b.sel, "finish");
        let autosave_selector_id = if kind == Kind::Words {
            binding.action(&mut b.sel, "autosave")
        } else {
            String::new()
        };
        let autosave = if kind == Kind::Words || phase == Phase::Refused {
            let mut save = super::form::autosave(
                phase,
                &match phase {
                    Phase::Dirty => shared::autosave_edited(EN),
                    Phase::Saved => shared::autosave_saved(EN),
                    Phase::Refused => shared::autosave_not_saved(EN),
                    _ => String::new(),
                },
            );
            if phase == Phase::Refused {
                save.reload_label = shared::kit_retry(EN);
                save.reload_selector_id = binding.action(&mut b.sel, "retry");
            }
            Some(save)
        } else {
            None
        };
        // Imported values can exceed a form's entry limit. Never truncate them on
        // the first keystroke. Android counts UTF-16 units, the tighter bound here.
        let max = if binding.committed.value().encode_utf16().take(max).count() == max {
            0
        } else {
            max
        };
        b.ui.fields.limit(&name, max);
        let suggest = if takes_mentions {
            b.ui.fields.takes_mentions(&name);
            if active {
                super::mention::field_sheet(b, &name)
            } else {
                None
            }
        } else {
            None
        };
        let held = b.ui.fields.get_or(&name, value);
        let text = wire::RoomText {
            kind: if kind == Kind::Words {
                wire::RoomTextKind::Paragraph
            } else {
                wire::RoomTextKind::Line
            } as i32,
            value: held.value().to_owned(),
            rev: held.rev(),
            accepted_seq: held.seq(),
            max_chars: u32::try_from(max).unwrap_or(u32::MAX),
            suggest,
            ..Default::default()
        };
        wire::RoomInlineText {
            field: Some(wire::RoomField {
                selector_id: b.sel.on(
                    format!("field/{name}/{token}"),
                    Handler::Field(name.clone()),
                ),
                label: label.to_owned(),
                hint: self.hint.to_owned(),
                error: b.ui.fields.error(&name).to_owned(),
                input: Some(wire::room_field::Input::Text(text)),
                title: kind == Kind::Title,
                ..Default::default()
            }),
            finish_selector_id,
            autosave_selector_id,
            autosave,
        }
    }
}

pub(super) fn on(e: &mut Event<'_>, tag: &str, input: &Input) -> Option<Outcome> {
    if let Some(action) = tag.strip_prefix("inline:") {
        let (verb, rest) = action.split_once(':')?;
        let (key, token) = rest.rsplit_once(':')?;
        let current = e.ui.inline.current()?;
        if current.key != key || Some(current.token) != token.parse().ok() {
            return None;
        }
        return match verb {
            "autosave" if current.kind == Kind::Words => save(e.ui, e.door, false),
            "finish" | "retry" => finish(e.ui, e.door),
            _ => None,
        };
    }
    let key = if let (Some(key), Input::Text(_)) = (tag.strip_prefix("inline/"), input) {
        key
    } else {
        let current = e.ui.inline.current()?;
        if !super::mention::pick(&mut e.ui.fields, &current.name(), tag)? {
            return Some(Outcome::default());
        }
        current.key
    };
    let field = e.ui.inline.fields.get_mut(key)?;
    e.ui.inline.active = Some(field.key);
    field.phase = if e.ui.fields.value(&field.name()) == Some(field.committed.value()) {
        Phase::Clean
    } else {
        Phase::Dirty
    };
    Some(Outcome::default())
}

pub(super) fn stale_text(ui: &mut Ui, change: &wire::RoomChange) -> Option<Outcome> {
    let wire::room_change::Value::Text(text) = change.value.as_ref()? else {
        return None;
    };
    let (key, token) = change
        .selector_id
        .strip_prefix("field/inline/")?
        .rsplit_once('/')?;
    let token = token.parse::<i64>().ok()?;
    if ui.inline.active() || !(0..ui.inline.revision?).contains(&token) {
        return None;
    }
    let field = ui.inline.fields.get_mut(key)?;
    let name = field.name();
    if ui.fields.change(&name, change.seq, text) == Taken::Stale {
        return None;
    }
    ui.inline.active = Some(field.key);
    ui.inline.revision = Some(token);
    field.token = token;
    field.phase = Phase::Refused;
    let message = shared::write_refused(EN);
    ui.fields.refuse(&name, &message);
    Some(Outcome::refuse(&message))
}

pub(super) fn finish(ui: &mut Ui, door: &dyn Door) -> Option<Outcome> {
    save(ui, door, true)
}

fn save(ui: &mut Ui, door: &dyn Door, finish: bool) -> Option<Outcome> {
    let field = ui.inline.fields.get_mut(ui.inline.active?)?;
    let name = field.name();
    let raw = ui.fields.value(&name)?;
    let value = if field.kind == Kind::Words && !raw.trim().is_empty() {
        raw
    } else {
        raw.trim()
    };
    let mut result = Outcome::default();
    if (value.is_empty() && field.kind == Kind::Title) || value == field.committed.value() {
        if finish {
            ui.fields.reset(&name, field.committed.value());
        }
    } else {
        let mut input = json!({"id": field.id, "expected_rev": ui.inline.revision?, (field.key): if value.is_empty() {Value::Null} else {json!(value)}});
        if field.command == "event.edit" {
            input["inline"] = json!(true);
        }
        if field.mentions() {
            input["mentions"] = ui.fields.pins(&name);
        }
        let act = Act::new(field.command, input);
        let prose = field.kind == Kind::Words;
        let act = if prose { act.quiet() } else { act };
        match door.act(&act) {
            Ok(done) => {
                // Only the result of this write can advance the draft's guard.
                if let Some(rev) = done.output.as_ref().and_then(|out| out["rev"].as_i64()) {
                    ui.inline.revision = Some(rev);
                }
                field.committed.set(value);
                field.phase = Phase::Saved;
                if finish {
                    ui.fields.reset(&name, field.committed.value());
                }
                if !prose {
                    result = Outcome::done(&done.sentence, done.undo);
                }
            }
            Err(refused) => {
                field.phase = Phase::Refused;
                ui.fields.refuse(&name, &refused.0);
                return Some(Outcome::refuse(&refused.0));
            }
        }
    }
    if finish {
        ui.inline.active = None;
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::super::door::{Done, Refused};
    use super::*;

    #[derive(Default)]
    struct Flaky(Cell<u8>);

    impl Door for Flaky {
        fn undo_generation(&self) -> u64 {
            0
        }
        fn undo(&self) -> Result<Done, Refused> {
            unreachable!()
        }
        fn now_ms(&self) -> i64 {
            0
        }

        fn act(&self, act: &Act) -> Result<Done, Refused> {
            assert_eq!(
                act,
                &Act::new(
                    "task.edit",
                    json!({
                        "id":"item", "expected_rev":6, "description":"Kept", "mentions":[]
                    })
                )
                .quiet()
            );
            self.0.set(self.0.get() + 1);
            if self.0.get() == 1 {
                Err(Refused("Busy".into()))
            } else {
                Ok(Done {
                    sentence: String::new(),
                    undo: false,
                    supersedes_undo: true,
                    output: Some(json!({"rev":7})),
                })
            }
        }
    }

    #[test]
    fn retry_after_a_temporary_failure_resubmits_only_the_original_guarded_field() {
        let door = Flaky::default();
        let mut ui = Ui::default();
        let edit = Edit::new("task.edit", "item", 6);
        let control = |ui: &mut Ui| {
            edit.words(
                &mut Build::new(ui, &door, 1),
                "description",
                "Old",
                "Notes",
                4000,
            )
        };
        control(&mut ui);
        ui.fields.change("inline/description", 1, "Kept");
        on(
            &mut Event {
                ui: &mut ui,
                door: &door,
            },
            "inline/description",
            &Input::Text("Kept".to_owned()),
        );
        let refused = save(&mut ui, &door, false).expect("save");
        assert!(refused.status.expect("status").refused);
        let failed = control(&mut ui);
        assert_eq!(failed.field.expect("field").error, "Busy");
        assert_eq!(
            failed.autosave.expect("retry").reload_selector_id,
            "inline/retry/description/6"
        );
        assert_eq!(ui.fields.value("inline/description"), Some("Kept"));
        let retried = on(
            &mut Event {
                ui: &mut ui,
                door: &door,
            },
            "inline:retry:description:6",
            &Input::Tap,
        )
        .expect("retry");
        assert!(retried.status.is_none());
        assert!(!ui.inline.active());
        assert_eq!(ui.inline.revision(), Some(7));
        assert_eq!(door.0.get(), 2);
    }
}
