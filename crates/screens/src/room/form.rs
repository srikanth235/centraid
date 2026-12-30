//! Forms, repeatable rows, and save behavior. Prose autosaves; a
//! structured form has Cancel and Save and one "Discard changes?" confirm when dismissed dirty.
//! Text is the shared text field: its value and `rev` live in [`super::field::Fields`].

use centraid_api_proto::core_v1 as wire;
use wire::room_field::Input as I;

use super::blocks::block;
use super::door::Door;
use super::field::Fields;
use super::selector::{Handler, Sel};
use crate::kit::civil;
use crate::strings::{Locale, fill, shared};

const EN: Locale = Locale::En;

pub struct Field(wire::RoomField);

fn field(sel: &mut Sel, name: &str, label: &str, input: I) -> Field {
    Field(wire::RoomField {
        selector_id: sel.on(format!("field/{name}"), Handler::Field(name.to_owned())),
        label: label.to_owned(),
        input: Some(input),
        ..wire::RoomField::default()
    })
}

/// A text field: `initial` is its value only until the member or Rust changes it.
pub fn text(
    sel: &mut Sel,
    fields: &mut Fields,
    name: &str,
    label: &str,
    kind: wire::RoomTextKind,
    initial: &str,
    max_chars: usize,
) -> Field {
    fields.limit(name, max_chars);
    let error = fields.error(name).to_owned();
    let state = fields.get_or(name, initial);
    let full = state.value().chars().count() >= max_chars;
    let text = field(
        sel,
        name,
        label,
        I::Text(wire::RoomText {
            kind: kind as i32,
            value: state.value().to_owned(),
            rev: state.rev(),
            accepted_seq: state.seq(),
            max_chars: u32::try_from(max_chars).unwrap_or(u32::MAX),
            chips: Vec::new(),
            suggest: None,
            submit_selector_id: String::new(),
            row: false,
            compact: false,
            lines: 0,
            read_words: Vec::new(),
        }),
    );
    let text = text.error(&error);
    if full {
        let letters = crate::kit::quantity::grouped(i64::try_from(max_chars).unwrap_or(i64::MAX));
        text.note(&fill(&shared::field_full(EN), &[("n", &letters)]))
    } else {
        text
    }
}

fn amount_entry(minor: i64, exponent: u32) -> String {
    if minor == 0 {
        return String::new();
    }
    let text = centraid_domain::money::amount_text(minor, exponent);
    match text.split_once('.') {
        Some((whole, fraction)) if fraction.bytes().all(|b| b == b'0') => whole.to_owned(),
        _ => text,
    }
}

pub fn money(
    sel: &mut Sel,
    name: &str,
    label: &str,
    minor: i64,
    currency: &str,
    exponent: u32,
    display: &str,
) -> Field {
    field(
        sel,
        name,
        label,
        I::Money(wire::RoomMoney {
            minor,
            currency: currency.to_owned(),
            exponent,
            display: display.to_owned(),
            entry: amount_entry(minor, exponent),
        }),
    )
}

/// A clock in a different zone needs a calendar date because “today” can differ.
#[derive(Debug, Clone, Copy)]
pub enum When<'a> {
    Day(&'a str),
    DayTime(&'a str),
    DatedTime(&'a str),
    Time(&'a str),
}

pub fn moment(sel: &mut Sel, door: &dyn Door, name: &str, label: &str, when: When<'_>) -> Field {
    field(sel, name, label, I::Moment(moment_value(door, when)))
}

pub(super) fn moment_value(door: &dyn Door, when: When<'_>) -> wire::RoomMoment {
    let (kind, value) = match when {
        When::Day(value) => (wire::RoomMomentKind::Day, value.get(..10).unwrap_or(value)),
        When::DayTime(value) | When::DatedTime(value) => (wire::RoomMomentKind::DayTime, value),
        When::Time(value) => (wire::RoomMomentKind::Time, value),
    };
    let mut moment = wire::RoomMoment {
        kind: kind as i32,
        value: value.to_owned(),
        ..wire::RoomMoment::default()
    };
    if let Some(day) = value.get(..10) {
        moment.day_label = if matches!(when, When::DatedTime(_)) {
            civil::calendar_date(EN, day, &door.today())
        } else {
            civil::short(EN, day, &door.today())
        };
        moment.time_label = door.clock_at(value);
        moment.display =
            super::said::with_time(EN, moment.day_label.clone(), moment.time_label.clone());
    } else if matches!(when, When::Time(_)) {
        moment.time_label = door.time_at(value);
        moment.display.clone_from(&moment.time_label);
    }
    moment
}

pub fn toggle(sel: &mut Sel, name: &str, label: &str, on: bool) -> Field {
    field(
        sel,
        name,
        label,
        I::Toggle(wire::RoomToggle {
            on,
            disclosure: false,
        }),
    )
}

/// A whole number between two ends.
pub fn slider(
    sel: &mut Sel,
    name: &str,
    label: &str,
    value: u32,
    range: &std::ops::RangeInclusive<u32>,
) -> Field {
    field(
        sel,
        name,
        label,
        I::Slider(wire::RoomSlider {
            value: value.into(),
            least: (*range.start()).into(),
            most: (*range.end()).into(),
        }),
    )
}

/// A row with a chevron that opens (`on`) the fields after it in place.
pub fn disclosure(sel: &mut Sel, name: &str, label: &str, on: bool) -> Field {
    field(
        sel,
        name,
        label,
        I::Toggle(wire::RoomToggle {
            on,
            disclosure: true,
        }),
    )
}

pub fn choice(
    sel: &mut Sel,
    name: &str,
    label: &str,
    style: wire::RoomChoiceStyle,
    options: Vec<wire::RoomOption>,
) -> Field {
    let own = sel.on(
        format!("field/{name}/choice"),
        Handler::Field(name.to_owned()),
    );
    field(
        sel,
        name,
        label,
        I::Choice(wire::RoomChoice {
            selector_id: own,
            label: label.to_owned(),
            style: style as i32,
            multiple: false,
            options,
            mark: None,
            carded: false,
            tinted: false,
            label_hidden: false,
        }),
    )
}

pub fn item_pick(sel: &mut Sel, name: &str, label: &str, display: &str, noun: &str) -> Field {
    field(
        sel,
        name,
        label,
        I::Item(wire::RoomItemPick {
            display: display.to_owned(),
            noun: noun.to_owned(),
            clear_selector_id: String::new(),
            value_at_end: false,
        }),
    )
}

pub fn file_pick(sel: &mut Sel, name: &str, label: &str, display: &str) -> Field {
    field(
        sel,
        name,
        label,
        I::File(wire::RoomFilePick {
            display: display.to_owned(),
            clear_selector_id: String::new(),
        }),
    )
}

/// What a secret field holds for the shell: nothing, or text Rust put there itself.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Given {
    Nothing,
    Hidden,
    Shown,
}

/// A secret being entered. The text typed lives in the room's zeroizing form state and is never
/// sent back; `given` sends the shell a value the room put in the field itself.
pub fn secret_entry(
    sel: &mut Sel,
    fields: &mut Fields,
    name: &str,
    label: &str,
    given: Given,
) -> Field {
    fields.limit(name, 0);
    let error = fields.error(name).to_owned();
    let state = fields.get_or(name, "");
    field(
        sel,
        name,
        label,
        I::Secret(wire::RoomSecret {
            value: if given == Given::Nothing {
                String::new()
            } else {
                state.value().to_owned()
            },
            accepted_seq: state.seq(),
            rev: state.rev(),
            shown: given == Given::Shown,
            lines: false,
            clear_selector_id: String::new(),
        }),
    )
    .error(&error)
}

impl Field {
    /// What a date row says while it holds nothing.
    #[must_use]
    pub fn when_empty(mut self, words: &str) -> Self {
        if let Some(I::Moment(moment)) = &mut self.0.input
            && moment.value.is_empty()
        {
            words.clone_into(&mut moment.display);
        }
        self
    }

    #[must_use]
    pub fn suggest_moment(mut self, value: Option<String>) -> Self {
        if let Some(I::Moment(moment)) = &mut self.0.input
            && moment.value.is_empty()
            && let Some(value) = value
        {
            moment.suggested_value = value;
        }
        self
    }

    /// The month of its day stands open under the row.
    #[must_use]
    pub fn month_open(mut self) -> Self {
        if let Some(I::Moment(moment)) = &mut self.0.input {
            moment.month_open = true;
        }
        self
    }

    /// Let the member take a date away again.
    #[must_use]
    pub fn removable(mut self) -> Self {
        if let Some(I::Moment(moment)) = &mut self.0.input {
            moment.clearable = true;
        }
        self
    }

    #[must_use]
    pub fn suffix(mut self, unit: &str) -> Self {
        self.0.suffix = unit.to_owned();
        self
    }

    #[must_use]
    pub fn inline_with_previous(mut self) -> Self {
        self.0.inline_with_previous = true;
        self
    }

    #[must_use]
    pub fn preview(mut self, glyph: wire::RoomGlyph) -> Self {
        self.0.preview = Some(glyph);
        self
    }

    #[must_use]
    pub fn accessory(mut self, action: wire::RoomAction) -> Self {
        self.0.accessory = Some(action);
        self
    }

    #[must_use]
    pub fn hint(mut self, hint: &str) -> Self {
        self.0.hint = hint.to_owned();
        self
    }

    #[must_use]
    pub fn note(mut self, note: &str) -> Self {
        self.0.note = note.to_owned();
        self
    }

    #[must_use]
    pub fn money_entry(mut self, entry: &str) -> Self {
        if let Some(I::Money(money)) = &mut self.0.input {
            entry.clone_into(&mut money.entry);
        }
        self
    }

    #[must_use]
    pub fn error(mut self, error: &str) -> Self {
        self.0.error = error.to_owned();
        self
    }

    #[must_use]
    pub fn required(mut self) -> Self {
        self.0.required = true;
        if !matches!(self.0.input, Some(I::Choice(_))) {
            self.0.hint = shared::field_required(EN);
        }
        self
    }

    /// The field holds the record's own title, drawn larger and bold.
    #[must_use]
    pub fn title(mut self) -> Self {
        self.0.title = true;
        self
    }

    /// Return taps `handler` and leaves the keyboard up.
    #[must_use]
    pub fn on_return(mut self, sel: &mut Sel, id: &str, handler: Handler) -> Self {
        if let Some(I::Text(text)) = &mut self.0.input {
            text.submit_selector_id = sel.on(id, handler);
        }
        self
    }

    /// A trailing (i) that opens what the field holds in full; `label` is what a screen reader says.
    #[must_use]
    pub fn info_key(mut self, sel: &mut Sel, id: &str, label: &str, handler: Handler) -> Self {
        self.0.info_selector_id = sel.on(id, handler);
        self.0.info_label = label.to_owned();
        self
    }

    /// A segmented choice's label is only what a screen reader says.
    #[must_use]
    pub fn label_hidden(mut self) -> Self {
        if let Some(I::Choice(choice)) = &mut self.0.input {
            choice.label_hidden = true;
        }
        self
    }

    /// Takes focus when the room appears.
    #[must_use]
    pub fn focused(mut self) -> Self {
        self.0.focused = true;
        self
    }

    /// The `@` sheet of a text field that takes mentions, while one is being typed.
    #[must_use]
    pub fn mentions(mut self, sheet: Option<wire::RoomNoteMentionSuggest>) -> Self {
        if let Some(I::Text(text)) = &mut self.0.input {
            text.suggest = sheet;
        }
        self
    }

    /// More than one option may be chosen.
    #[must_use]
    pub fn several(mut self) -> Self {
        if let Some(I::Choice(choice)) = &mut self.0.input {
            choice.multiple = true;
        }
        self
    }

    /// The value picked ends the label's line, as in a list of settings.
    #[must_use]
    pub fn value_at_end(mut self) -> Self {
        if let Some(I::Item(pick)) = &mut self.0.input {
            pick.value_at_end = true;
        }
        self
    }

    /// A card row: the label leads and the value (or `hint`) follows on its line.
    #[must_use]
    pub fn row(mut self, hint: &str) -> Self {
        if let Some(I::Text(text)) = &mut self.0.input {
            text.row = true;
        }
        self.0.hint = hint.to_owned();
        self
    }

    #[must_use]
    pub fn several_lines(mut self) -> Self {
        if let Some(I::Secret(secret)) = &mut self.0.input {
            secret.lines = true;
        }
        self
    }

    /// A paragraph that starts as one line and grows.
    #[must_use]
    pub fn lines(mut self, lines: u32) -> Self {
        if let Some(I::Text(text)) = &mut self.0.input {
            text.lines = lines;
        }
        self
    }

    #[must_use]
    pub fn compact(mut self) -> Self {
        if let Some(I::Text(text)) = &mut self.0.input {
            text.compact = true;
        }
        self
    }

    #[must_use]
    pub fn chip(mut self, chip: wire::RoomChip) -> Self {
        if let Some(I::Text(text)) = &mut self.0.input {
            text.chips.push(chip);
        }
        self
    }

    #[must_use]
    pub fn read_word(mut self, typed: &str) -> Self {
        if let Some(I::Text(text)) = &mut self.0.input {
            text.read_words.push(typed.to_owned());
        }
        self
    }

    /// Clear control of an item or file pick, or of a secret that holds a saved value.
    #[must_use]
    pub fn clearable(mut self, sel: &mut Sel, name: &str) -> Self {
        let id = sel.on(
            format!("field/{name}/clear"),
            Handler::Tag(format!("clear:{name}")),
        );
        match &mut self.0.input {
            Some(I::Item(pick)) => pick.clear_selector_id = id,
            Some(I::File(pick)) => pick.clear_selector_id = id,
            Some(I::Secret(secret)) => secret.clear_selector_id = id,
            _ => {}
        }
        self
    }

    #[must_use]
    pub fn build(self) -> wire::RoomField {
        self.0
    }
}

/// One row of a repeat: its fields and its remove control.
pub fn group(
    id: &str,
    fields: Vec<wire::RoomField>,
    remove: Handler,
    sel: &mut Sel,
) -> wire::RoomFieldGroup {
    wire::RoomFieldGroup {
        selector_id: sel.anchor(id),
        fields,
        remove_selector_id: sel.on(format!("{id}/remove"), remove),
        row: false,
    }
}

/// A group whose fields stand side by side in one row (a label menu, then its value).
pub fn row_group(
    id: &str,
    fields: Vec<wire::RoomField>,
    remove: Handler,
    sel: &mut Sel,
) -> wire::RoomFieldGroup {
    wire::RoomFieldGroup {
        row: true,
        ..group(id, fields, remove, sel)
    }
}

pub fn repeat(
    sel: &mut Sel,
    id: &str,
    label: &str,
    rows: Vec<wire::RoomFieldGroup>,
    add_label: &str,
    add: Handler,
) -> wire::RoomRepeat {
    wire::RoomRepeat {
        selector_id: sel.anchor(id),
        label: label.to_owned(),
        rows,
        add: Some(super::blocks::action(
            sel,
            &format!("{id}/add"),
            add_label,
            "Plus",
            add,
        )),
        ..wire::RoomRepeat::default()
    }
}

#[must_use]
pub fn autosave(phase: wire::RoomAutosavePhase, label: &str) -> wire::RoomAutosave {
    wire::RoomAutosave {
        phase: phase as i32,
        label: label.to_owned(),
        refused: phase == wire::RoomAutosavePhase::Refused,
        ..wire::RoomAutosave::default()
    }
}

/// A stale save: the vault's sentence and a reload, and the words stay.
pub fn conflict(
    sel: &mut Sel,
    label: &str,
    reload_label: &str,
    reload: Handler,
) -> wire::RoomAutosave {
    wire::RoomAutosave {
        phase: wire::RoomAutosavePhase::Conflict as i32,
        label: label.to_owned(),
        refused: true,
        reload_label: reload_label.to_owned(),
        reload_selector_id: sel.on("autosave/reload", reload),
    }
}

/// What a structured form's Cancel and Save say and do.
pub struct Explicit<'a> {
    pub save_label: &'a str,
    pub save: Handler,
    pub cancel_label: &'a str,
    pub cancel: Handler,
    pub save_enabled: bool,
    pub dirty: bool,
    pub drafted: bool,
}

/// Cancel and Save. Save stays off until a field has changed (`dirty`).
pub fn explicit(sel: &mut Sel, spec: Explicit<'_>) -> wire::RoomExplicitSave {
    let dirty = spec.dirty || spec.drafted;
    let save_enabled = spec.save_enabled && dirty;
    done(
        sel,
        Explicit {
            save_enabled,
            dirty,
            ..spec
        },
    )
}

/// A sheet's Done, or Add on a filled copy: on whenever the screen says so, changed or not.
pub fn done(sel: &mut Sel, spec: Explicit<'_>) -> wire::RoomExplicitSave {
    wire::RoomExplicitSave {
        save_label: spec.save_label.to_owned(),
        save_selector_id: sel.on("form/save", spec.save),
        cancel_label: spec.cancel_label.to_owned(),
        cancel_selector_id: sel.on("form/cancel", spec.cancel),
        save_enabled: spec.save_enabled,
        dirty: spec.dirty,
        drafted: spec.drafted,
        saved_label: String::new(),
    }
}

pub enum Save {
    None,
    Autosave(wire::RoomAutosave),
    Explicit(wire::RoomExplicitSave),
}

/// Dresses an icon-card editor: each named field gets its glyph tile, and a name in `cards`
/// opens a new card.
pub fn iconed(fields: &mut [wire::RoomField], hue: &str, icons: &[(&str, &str)], cards: &[&str]) {
    for field in fields {
        let named = |name: &str| {
            field
                .selector_id
                .strip_prefix("field/")
                .is_some_and(|rest| rest.split('/').next() == Some(name))
        };
        if let Some((_, icon)) = icons.iter().find(|(name, _)| named(name)) {
            field.icon = Some(super::blocks::glyph(icon, hue));
        }
        field.starts_group = cards.iter().any(|name| named(name));
    }
}

/// Opens a new card at each field named, with no glyph tile added.
pub fn cards(fields: &mut [wire::RoomField], starts: &[&str]) {
    for field in fields {
        let name = field
            .selector_id
            .strip_prefix("field/")
            .and_then(|rest| rest.split('/').next());
        field.starts_group = name.is_some_and(|name| starts.contains(&name));
    }
}

#[must_use]
pub fn form(
    fields: Vec<wire::RoomField>,
    repeats: Vec<wire::RoomRepeat>,
    save: Save,
) -> wire::RoomBlock {
    block(wire::room_block::Kind::Form(wire::RoomForm {
        fields,
        repeats,
        save: match save {
            Save::None => None,
            Save::Autosave(save) => Some(wire::room_form::Save::Autosave(save)),
            Save::Explicit(save) => Some(wire::room_form::Save::Explicit(save)),
        },
        lead: 0,
        stacked: false,
    }))
}

/// The form with every value under its label and its amount drawn large.
#[must_use]
pub fn stacked(mut block: wire::RoomBlock) -> wire::RoomBlock {
    if let Some(wire::room_block::Kind::Form(form)) = &mut block.kind {
        form.stacked = true;
    }
    block
}

/// A form for something new opens ready to type in its first text field; one that edits does not.
#[must_use]
pub fn ready_to_type(mut form: wire::RoomBlock, new: bool) -> wire::RoomBlock {
    if new
        && let Some(wire::room_block::Kind::Form(held)) = form.kind.as_mut()
        && let Some(first) = held
            .fields
            .iter_mut()
            .find(|field| matches!(field.input, Some(I::Text(_) | I::Money(_))))
    {
        first.focused = true;
    }
    form
}

/// `form` with its first `lead` fields before the repeats.
#[must_use]
pub fn lead(mut form: wire::RoomBlock, lead: usize) -> wire::RoomBlock {
    if let Some(wire::room_block::Kind::Form(held)) = form.kind.as_mut() {
        held.lead = u32::try_from(lead).unwrap_or(u32::MAX);
    }
    form
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(save_enabled: bool, dirty: bool) -> Explicit<'static> {
        Explicit {
            save_label: "Save",
            save: Handler::Back,
            cancel_label: "Cancel",
            cancel: Handler::Back,
            save_enabled,
            dirty,
            drafted: false,
        }
    }

    #[test]
    fn save_stays_off_until_a_field_changes_in_every_structured_form() {
        let mut sel = Sel::new();
        assert!(!explicit(&mut sel, spec(true, false)).save_enabled);
        assert!(explicit(&mut sel, spec(true, true)).save_enabled);
        assert!(!explicit(&mut sel, spec(false, true)).save_enabled);
        assert!(done(&mut sel, spec(true, false)).save_enabled);
    }

    #[test]
    fn only_a_marked_field_is_a_title_and_required_does_not_mark_one() {
        let mut sel = Sel::new();
        let mut fields = crate::room::field::Fields::default();
        let required = text(
            &mut sel,
            &mut fields,
            "name",
            "Name",
            wire::RoomTextKind::Line,
            "",
            80,
        )
        .required()
        .build();
        let titled = text(
            &mut sel,
            &mut fields,
            "title",
            "Title",
            wire::RoomTextKind::Line,
            "",
            80,
        )
        .title()
        .build();
        assert!(required.required && !required.title);
        assert!(titled.title);
    }
}
