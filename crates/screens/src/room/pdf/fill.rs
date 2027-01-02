//! A PDF's own form fields, filled in where they stand.

use centraid_api_proto::core_v1 as wire;
use centraid_vault::pdf::{Change, Field, FieldKind, FieldValue, can_write};

use super::super::blocks::{self, glyph};
use super::super::form;
use super::super::frame::room;
use super::super::screen::{Build, Event, Input, Outcome, RoomScreen};
use super::super::selector::{Handler, Sel};
use super::super::ui::Ui;
use super::{Open, name_of, shut_page, words};
use crate::strings::{Locale, fill, shared};

const EN: Locale = Locale::En;
const CHOICE: &str = "choice:";
const MAX_WORDS: usize = 1_000;

pub(super) struct Fill {
    id: String,
    open: Option<Open>,
    values: Vec<FieldValue>,
    /// The fields that can be changed, in the order they stand on the pages.
    order: Vec<usize>,
    at: usize,
    typing: bool,
    page: u32,
}

fn holds(value: &FieldValue) -> bool {
    match value {
        FieldValue::Text(words) => !words.trim().is_empty(),
        FieldValue::Tick(on) => *on,
        FieldValue::Empty => false,
    }
}

fn same(one: &FieldValue, other: &FieldValue) -> bool {
    let empty = |value: &FieldValue| match value {
        FieldValue::Text(words) => words.is_empty(),
        FieldValue::Tick(on) => !on,
        FieldValue::Empty => true,
    };
    one == other || (empty(one) && empty(other))
}

fn shown(field: &Field, value: &FieldValue) -> String {
    let FieldValue::Text(value) = value else {
        return String::new();
    };
    match field.kind {
        FieldKind::Text => value.clone(),
        FieldKind::Tick | FieldKind::Radio => String::new(),
        FieldKind::Choice => field
            .options
            .iter()
            .find(|option| option.value == *value)
            .map_or_else(|| value.clone(), |option| option.label.clone()),
    }
}

fn words_field(field: usize) -> String {
    format!("fill/{field}")
}

impl Fill {
    pub(super) fn new(id: String) -> Self {
        Self {
            id,
            open: None,
            values: Vec::new(),
            order: Vec::new(),
            at: 0,
            typing: true,
            page: 1,
        }
    }

    fn fields(&self) -> &[Field] {
        self.open.as_ref().map_or(&[], |open| &open.form.fields)
    }

    fn pages(&self) -> u32 {
        self.open.as_ref().map_or(0, |open| {
            u32::try_from(open.form.pages.len()).unwrap_or(u32::MAX)
        })
    }

    fn take_in(&mut self, ui: &mut Ui) {
        let fields = self.fields();
        let values = fields.iter().map(|field| field.value.clone()).collect();
        let order: Vec<usize> = (0..fields.len())
            .filter(|&at| !fields[at].read_only && !fields[at].widgets.is_empty())
            .collect();
        for &at in &order {
            if let FieldValue::Text(words) = &fields[at].value
                && fields[at].kind == FieldKind::Text
            {
                ui.fields.reset(&words_field(at), words.clone());
            } else {
                ui.fields.reset(&words_field(at), "");
            }
        }
        self.values = values;
        self.order = order;
        let first = self
            .order
            .iter()
            .position(|&at| !holds(&self.values[at]))
            .unwrap_or(0);
        self.go(first);
    }

    fn go(&mut self, at: usize) {
        if let Some(&field) = self.order.get(at) {
            self.at = at;
            self.typing = true;
            self.page = self.fields()[field].widgets[0].page;
        }
    }

    fn changed(&self, at: usize) -> bool {
        self.fields()
            .get(at)
            .is_some_and(|field| !same(&field.value, &self.values[at]))
    }

    fn edited(&self) -> bool {
        (0..self.values.len()).any(|at| self.changed(at))
    }

    fn tapped(&mut self, at: usize, widget: usize) -> Outcome {
        let Some(place) = self.order.iter().position(|&field| field == at) else {
            return Outcome::default();
        };
        let page = self.page;
        self.go(place);
        self.page = page;
        let field = &self.fields()[at];
        match field.kind {
            FieldKind::Text => {}
            FieldKind::Tick => {
                let on = holds(&self.values[at]);
                self.values[at] = FieldValue::Tick(!on);
            }
            FieldKind::Radio => {
                if let Some(on) = field
                    .widgets
                    .get(widget)
                    .and_then(|widget| widget.on.clone())
                {
                    self.values[at] = FieldValue::Text(on);
                }
            }
            FieldKind::Choice => {
                let chosen = match &self.values[at] {
                    FieldValue::Text(value) => field
                        .options
                        .iter()
                        .position(|option| option.value == *value),
                    _ => None,
                };
                let chosen = chosen.map_or_else(|| "none".to_owned(), |at| at.to_string());
                return Outcome::push(&super::route(&self.id, &format!("choose/{at}/{chosen}")));
            }
        }
        Outcome::default()
    }

    fn save(&mut self, e: &Event<'_>) -> Outcome {
        let changed: Vec<usize> = (0..self.values.len())
            .filter(|&at| self.changed(at))
            .collect();
        let unwritable = changed
            .iter()
            .copied()
            .find(|&at| matches!(&self.values[at], FieldValue::Text(words) if !can_write(words)));
        if let Some(at) = unwritable {
            let place = self.order.iter().position(|&field| field == at);
            self.go(place.unwrap_or(self.at));
            return Outcome::refuse(&words::letters_only(EN));
        }
        let Some(open) = &self.open else {
            return Outcome::default();
        };
        let changes = changed
            .into_iter()
            .map(|at| Change::Fill {
                field: open.form.fields[at].name.clone(),
                value: self.values[at].clone(),
            })
            .collect();
        super::save(e, open, changes)
    }

    fn entry(&self, b: &mut Build<'_>, at: usize) -> wire::RoomField {
        let field = &self.fields()[at];
        let typed = shown(field, &self.values[at]);
        let kind = if field.takes_lines() {
            wire::RoomTextKind::Paragraph
        } else {
            wire::RoomTextKind::Line
        };
        let entry = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            &words_field(at),
            &field.label,
            kind,
            &typed,
            field.max_length.unwrap_or(MAX_WORDS).min(MAX_WORDS),
        )
        .label_hidden()
        .focused()
        .on_return(&mut b.sel, "fields/return", Handler::Tag("next".to_owned()));
        if can_write(&typed) {
            entry.build()
        } else {
            entry.error(&words::letters_only(EN)).build()
        }
    }

    fn drawn(&self, b: &mut Build<'_>) -> Vec<wire::RoomPdfField> {
        let current = self.order.get(self.at).copied();
        let mut drawn = Vec::new();
        for (at, field) in self.fields().iter().enumerate() {
            let value = &self.values[at];
            let mut entered = false;
            for (index, widget) in field.widgets.iter().enumerate() {
                if widget.page != self.page {
                    continue;
                }
                let types =
                    current == Some(at) && self.typing && field.kind == FieldKind::Text && !entered;
                entered |= types;
                let selector_id = if field.read_only {
                    b.sel.anchor(format!("field/{at}/{index}"))
                } else {
                    b.sel.on(
                        format!("field/{at}/{index}"),
                        Handler::Tag(format!("field:{at}:{index}")),
                    )
                };
                let on = match value {
                    FieldValue::Tick(on) => *on,
                    FieldValue::Text(value) => {
                        field.kind == FieldKind::Radio && widget.on.as_ref() == Some(value)
                    }
                    FieldValue::Empty => false,
                };
                let label = widget
                    .on
                    .as_ref()
                    .filter(|_| field.kind == FieldKind::Radio)
                    .and_then(|on| field.options.iter().find(|option| option.value == *on))
                    .map_or_else(
                        || field.label.clone(),
                        |option| format!("{}, {}", field.label, option.label),
                    );
                let (size, baseline) = field.words_at(widget.rect[3]);
                drawn.push(wire::RoomPdfField {
                    selector_id,
                    r#box: Some(super::rect(widget.rect)),
                    kind: match field.kind {
                        FieldKind::Text => wire::RoomPdfFieldKind::Text,
                        FieldKind::Tick => wire::RoomPdfFieldKind::Tick,
                        FieldKind::Choice => wire::RoomPdfFieldKind::Choice,
                        FieldKind::Radio => wire::RoomPdfFieldKind::Radio,
                    } as i32,
                    label,
                    value: shown(field, value),
                    on,
                    changed: self.changed(at),
                    current: current == Some(at),
                    read_only: field.read_only,
                    entry: types.then(|| self.entry(b, at)),
                    size,
                    baseline,
                });
            }
        }
        drawn
    }

    fn bar(&self, sel: &mut Sel) -> wire::RoomFloatBar {
        let mut step = |id: &str, icon: &str, label: &str, enabled: bool| wire::RoomAction {
            enabled,
            ..blocks::action(
                sel,
                &format!("fields/{id}"),
                label,
                icon,
                Handler::Tag(id.to_owned()),
            )
        };
        wire::RoomFloatBar {
            before: vec![
                step(
                    "previous",
                    "ArrowUp",
                    &words::previous_field(EN),
                    self.at > 0,
                ),
                step(
                    "next",
                    "ArrowDown",
                    &words::next_field(EN),
                    self.at + 1 < self.order.len(),
                ),
            ],
            label: fill(
                &words::fill_place(EN),
                &[
                    ("n", &(self.at + 1).to_string()),
                    ("count", &self.order.len().to_string()),
                ],
            ),
            ..Default::default()
        }
    }
}

impl RoomScreen for Fill {
    fn key(&self) -> String {
        super::route(&self.id, "fill")
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let busy = self.edited();
        match Open::keep(b, &self.id, &mut self.open, busy) {
            Ok(true) => self.take_in(b.ui),
            Ok(false) => {}
            Err(shut) => return shut_page(b, &self.key(), &self.id, &shut),
        }
        let open = self.open.as_ref().expect("the document is open");
        let title = name_of(&open.file);
        let frame = room(wire::RoomKind::Editor, &self.key())
            .title(title)
            .back(&mut b.sel, &shared::kit_dismiss(EN));
        if self.order.is_empty() {
            let instead = blocks::action(
                &mut b.sel,
                "fields/mark",
                &words::menu_mark(EN),
                "Highlighter",
                Handler::Tag("mark".to_owned()),
            );
            return frame
                .ready(vec![blocks::explained(
                    glyph("FileText", "docs"),
                    &words::fill_none(EN),
                    &words::fill_none_note(EN),
                    Some(instead),
                )])
                .build();
        }
        let pages = self.pages();
        let size = open.form.pages[(self.page.clamp(1, pages) - 1) as usize];
        let mut page = wire::RoomPdfPage {
            selector_id: b.sel.on("page", Handler::Tag("page".to_owned())),
            file: Some(super::sheet_of(
                &self.id,
                &open.file.blob,
                super::PDF,
                title,
                self.page,
            )),
            page: self.page,
            pages,
            width: size.width,
            height: size.height,
            fields: self.drawn(b),
            ..Default::default()
        };
        super::page_keys(&mut b.sel, &mut page);
        let filled = self
            .order
            .iter()
            .filter(|&&at| holds(&self.values[at]))
            .count();
        let bar = self.bar(&mut b.sel);
        frame
            .subtitle(&fill(
                &words::fill_filled(EN),
                &[
                    ("n", &filled.to_string()),
                    ("count", &self.order.len().to_string()),
                ],
            ))
            .verb(
                &mut b.sel,
                &shared::kit_save(EN),
                busy,
                Handler::Tag("save".to_owned()),
            )
            .float_bar(bar)
            .ready(vec![blocks::block(wire::room_block::Kind::PdfPage(page))])
            .build()
    }

    fn unsaved(&self, _: &Ui) -> bool {
        self.edited()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match tag {
            "previous" => self.go(self.at.saturating_sub(1)),
            "next" => self.go(self.at + 1),
            "save" => return self.save(e),
            "mark" => return Outcome::swap(&super::route(&self.id, "mark")),
            "page" => {
                if matches!(
                    input,
                    Input::Canvas(wire::room_canvas_event::Kind::PdfTap(_))
                ) {
                    self.typing = false;
                }
            }
            _ => {
                if let Some(page) = super::turned_to(tag, self.pages()) {
                    self.page = page;
                } else if let Some(at) = tag
                    .strip_prefix("fill/")
                    .and_then(|at| at.parse::<usize>().ok())
                    .filter(|at| self.order.contains(at))
                {
                    let typed = e.ui.fields.value(tag).unwrap_or_default();
                    self.values[at] = FieldValue::Text(typed.to_owned());
                } else if let Some((at, widget)) = tag
                    .strip_prefix("field:")
                    .and_then(|rest| rest.split_once(':'))
                    && let (Ok(at), Ok(widget)) = (at.parse(), widget.parse())
                {
                    return self.tapped(at, widget);
                }
            }
        }
        Outcome::default()
    }

    fn on_answer(&mut self, _: &dyn super::super::door::Door, answer: &str) {
        let Some((at, option)) = answer
            .strip_prefix(CHOICE)
            .and_then(|rest| rest.split_once(':'))
        else {
            return;
        };
        let Some(field) = at
            .parse::<usize>()
            .ok()
            .filter(|at| self.order.contains(at))
        else {
            return;
        };
        self.values[field] = option
            .parse::<usize>()
            .ok()
            .and_then(|option| self.fields()[field].options.get(option))
            .map_or(FieldValue::Empty, |option| {
                FieldValue::Text(option.value.clone())
            });
    }
}

pub(super) struct Choose {
    id: String,
    field: usize,
    chosen: Option<usize>,
    options: Option<(String, Vec<String>)>,
}

impl Choose {
    pub(super) fn new(id: String, field: usize, chosen: Option<usize>) -> Self {
        Self {
            id,
            field,
            chosen,
            options: None,
        }
    }

    fn read(&mut self, b: &Build<'_>) -> Result<(), String> {
        if self.options.is_none() {
            let form = b.door.pdf_form(&self.id).map_err(|refused| refused.0)?;
            let field = form
                .fields
                .into_iter()
                .nth(self.field)
                .ok_or_else(|| words::not_found(EN))?;
            let options = field.options.into_iter().map(|option| option.label);
            self.options = Some((field.label, options.collect()));
        }
        Ok(())
    }
}

impl RoomScreen for Choose {
    fn key(&self) -> String {
        let chosen = self
            .chosen
            .map_or_else(|| "none".to_owned(), |at| at.to_string());
        super::route(&self.id, &format!("choose/{}/{chosen}", self.field))
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let read = self.read(b);
        let (label, options) = self.options.clone().unwrap_or_default();
        let sheet = room(wire::RoomKind::Sheet, &self.key())
            .title(&label)
            .back(&mut b.sel, &shared::kit_dismiss(EN));
        if let Err(sentence) = read {
            return sheet
                .failed(&mut b.sel, &sentence, &shared::kit_retry(EN))
                .build();
        }
        let none = (None, words::field_choose(EN));
        let rows: Vec<_> = std::iter::once(none)
            .chain(
                options
                    .into_iter()
                    .enumerate()
                    .map(|(at, label)| (Some(at), label)),
            )
            .map(|(at, label)| {
                let id = at.map_or_else(|| "none".to_owned(), |at| at.to_string());
                blocks::row(
                    &mut b.sel,
                    &format!("option/{id}"),
                    &label,
                    Handler::Tag(format!("{CHOICE}{}:{id}", self.field)),
                )
                .selected(self.chosen == at)
                .into_block()
            })
            .collect();
        sheet
            .ready(vec![
                blocks::section(&mut b.sel, "section/options", "")
                    .style(wire::RoomSectionStyle::Card)
                    .blocks(rows)
                    .into_block(),
            ])
            .build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag.starts_with(CHOICE) {
            return Outcome::answer(tag);
        }
        Outcome::default()
    }
}
