use super::super::{
    door::Door,
    form::{self, Explicit, Save},
    screen::Nav,
    ui::Ui,
};
use super::{
    Act, Args, Build, EN, Event, Handler, Input, Layout, Outcome, PLACE, Part, ROOT, Recipe,
    Refused, RoomScreen, Saved, Size, Source, blocks, get, label, preview, room, size, source,
    wire, words,
};
use centraid_domain::apps::widgets::Choice;
use centraid_vault::commands::widget::{Button, MORNING, Order, Style};
use serde_json::json;

pub(super) struct Editor {
    key: String,
    original: Option<Saved>,
    draft: Option<Recipe>,
    replacing: Option<usize>,
    error: Option<String>,
}

fn starter(code: &str) -> Option<Saved> {
    let (title, layout, parts) = match code {
        "morning" => (words::morning(EN), Layout::Morning, MORNING.to_vec()),
        "week" => (
            words::week(EN),
            Layout::Week,
            vec![Source::Events, Source::Birthdays],
        ),
        "evening" => (
            words::evening(EN),
            Layout::Evening,
            vec![Source::Reminders, Source::Events],
        ),
        "mix" => (words::mix(EN), Layout::Mix, vec![]),
        _ => return None,
    };
    let parts = parts
        .into_iter()
        .map(|src| {
            let mut p = Part::new(src, None);
            p.off = src == Source::Water;
            p
        })
        .collect();
    let size = if layout == Layout::Morning {
        Size::Large
    } else {
        Size::Medium
    };
    Some(Saved::preview(
        title,
        Recipe {
            layout,
            size,
            parts,
            show_amounts: false,
        },
    ))
}

fn item(b: &mut Build<'_>, id: &str) -> Result<Saved, Refused> {
    let row = b
        .run(
            &centraid_domain::apps::entity::META_BY_ID,
            &Args::new().text("id", id),
        )?
        .rows
        .into_iter()
        .next()
        .ok_or_else(|| Refused(words::refused(EN)))?;
    let src = source(&row.kind).ok_or_else(|| Refused(words::refused(EN)))?;
    let size = if matches!(src, Source::List | Source::Filter) {
        Size::Medium
    } else {
        Size::Small
    };
    let title = if row.title.is_empty() {
        label(src)
    } else {
        row.title.chars().take(64).collect()
    };
    Ok(Saved::preview(
        title,
        Recipe {
            layout: Layout::Single,
            size,
            show_amounts: false,
            parts: vec![Part::new(src, Some(id.into()))],
        },
    ))
}

fn choices(
    b: &mut Build<'_>,
    recipe: &Recipe,
    names: &[Choice],
    slot: usize,
    p: &Part,
    body: &mut Vec<wire::RoomBlock>,
) {
    let mut fields = Vec::new();
    let name = |key: &str| format!("{key}/{slot}");
    if p.source.kind().is_some() {
        let value = p
            .item_id
            .as_ref()
            .and_then(|id| names.iter().find(|v| &v.id == id))
            .map(|e| e.title.clone())
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| words::pick(EN));
        body.push(
            blocks::row(
                &mut b.sel,
                &name("choose"),
                &label(p.source),
                Handler::Tag(name("choose")),
            )
            .meta(&value)
            .chevron()
            .into_block(),
        );
    }
    if matches!(p.source, Source::List | Source::Filter | Source::Reminders) {
        let options = [
            ("list", words::rows(EN), Style::List),
            ("number", words::amount(EN), Style::Number),
            ("row", words::single(EN), Style::Row),
        ]
        .into_iter()
        .map(|(key, text, style)| blocks::option(key, &text, p.style == style))
        .collect();
        fields.push(
            form::choice(
                &mut b.sel,
                &name("style"),
                &words::style(EN),
                wire::RoomChoiceStyle::Menu,
                options,
            )
            .build(),
        );
        if p.style != Style::Number {
            let default = match p.source {
                Source::Filter => words::by_filter(EN),
                Source::List => words::by_list(EN),
                _ => words::by_date(EN),
            };
            let mut orders = vec![blocks::option("default", &default, p.order.is_none())];
            for (key, text, order) in [
                ("date", words::by_date(EN), Order::Date),
                ("name", words::by_name(EN), Order::Name),
                ("priority", words::by_priority(EN), Order::Priority),
            ] {
                if order != Order::Date || p.source != Source::Reminders {
                    orders.push(blocks::option(key, &text, p.order == Some(order)));
                }
            }
            fields.push(
                form::choice(
                    &mut b.sel,
                    &name("order"),
                    &words::order(EN),
                    wire::RoomChoiceStyle::Menu,
                    orders,
                )
                .build(),
            );
        }
    }
    let prompt = match p.source {
        Source::Water => Some(words::glass(EN)),
        Source::Medicines => Some(words::taken(EN)),
        Source::List | Source::Reminders => Some(words::button(EN)),
        _ => None,
    };
    if let Some(prompt) = prompt {
        fields.push(form::toggle(&mut b.sel, &name("button"), &prompt, p.button.is_some()).build());
    }
    if !fields.is_empty() {
        body.push(form::form(fields, Vec::new(), Save::None));
    }
    if p.source == Source::List && p.button.is_some() {
        body.push(blocks::footnote(&words::quick(EN)));
    }
    if recipe.layout == Layout::Single && p.style == Style::List {
        body.push(blocks::footnote(&words::tick(EN)));
    }
}

fn parts(b: &mut Build<'_>, recipe: &Recipe, names: &[Choice]) -> Vec<wire::RoomBlock> {
    let mut body = Vec::new();
    for (index, part) in recipe.parts.iter().enumerate() {
        if recipe.layout != Layout::Single {
            let mut items = Vec::new();
            for (command, text, enabled) in [
                ("up", words::move_up(EN), index > 0),
                ("down", words::move_down(EN), index + 1 < recipe.parts.len()),
                ("remove", words::remove(EN), recipe.layout == Layout::Mix),
            ] {
                if enabled {
                    let id = format!("{command}/{index}");
                    items.push(blocks::menu_item(
                        &mut b.sel,
                        &id,
                        &text,
                        Handler::Tag(id.clone()),
                    ));
                }
            }
            let menu = blocks::menu(
                &format!("part/{index}/menu"),
                vec![blocks::menu_section("", items)],
                &mut b.sel,
            );
            let id = format!("part/{index}");
            let mut row = blocks::row(
                &mut b.sel,
                &id,
                &label(part.source),
                Handler::Tag(format!("toggle/{index}")),
            )
            .toggle(!part.off)
            .movable(
                &mut b.sel,
                &format!("move/{index}"),
                &format!("move/{index}"),
            )
            .menu(menu);
            if recipe.layout == Layout::Morning {
                let hint = match part.source {
                    Source::Events => words::events_hint(EN),
                    Source::Medicines if part.button.is_some() => words::dose_hint(EN),
                    Source::Birthdays => words::today_tomorrow(EN),
                    Source::Payments => words::bills_hint(EN),
                    Source::Reminders => words::tasks_hint(EN),
                    Source::Water if part.button.is_some() => words::glass_hint(EN),
                    _ => String::new(),
                };
                row = row.meta(&hint);
            }
            if recipe.layout == Layout::Mix && part.item_id.is_some() {
                row = row.meta(&words::item(EN));
            }
            body.push(row.into_block());
        }
        if !part.off && matches!(recipe.layout, Layout::Mix | Layout::Single) {
            choices(b, recipe, names, index, part, &mut body);
        }
    }
    if recipe.layout == Layout::Mix && recipe.parts.len() < 6 {
        body.push(
            blocks::row(
                &mut b.sel,
                "part/add",
                &words::pick_part(EN),
                Handler::Tag("add".into()),
            )
            .mark(blocks::glyph_mark("Plus", "graphite"))
            .into_block(),
        );
    }
    if recipe.layout != Layout::Single {
        body.push(blocks::footnote(&words::explain(EN)));
    }
    if recipe
        .parts
        .iter()
        .any(|p| matches!(p.source, Source::Goal | Source::Payments))
    {
        body.push(form::form(
            vec![
                form::toggle(
                    &mut b.sel,
                    "amounts",
                    &words::amounts(EN),
                    recipe.show_amounts,
                )
                .build(),
            ],
            Vec::new(),
            Save::None,
        ));
        body.push(blocks::footnote(&words::hide(EN)));
    }
    body
}

impl Editor {
    pub fn new(key: &str) -> Self {
        Self {
            key: key.into(),
            original: None,
            draft: None,
            replacing: None,
            error: None,
        }
    }
    fn load(&mut self, b: &mut Build<'_>) -> Result<(), Refused> {
        if self.original.is_some() {
            return Ok(());
        }
        let Some((op, arg)) = self
            .key
            .strip_prefix("settings/widgets/")
            .and_then(|s| s.split_once('/'))
        else {
            return Err(Refused(words::refused(EN)));
        };
        let saved = match op {
            "start" => starter(arg).ok_or_else(|| Refused(words::refused(EN)))?,
            "new" => item(b, arg)?,
            "edit" => get(b, arg)?,
            _ => return Err(Refused(words::refused(EN))),
        };
        self.draft = Some(saved.recipe.clone());
        self.original = Some(saved);
        Ok(())
    }

    fn save(&mut self, e: &mut Event<'_>) -> Outcome {
        let (Some(original), Some(recipe)) = (&self.original, &self.draft) else {
            return Outcome::refuse(&words::refused(EN));
        };
        let title = e.ui.fields.value("title").unwrap_or_default().trim();
        if title.is_empty() {
            return Outcome::refuse(&words::bad_name(EN));
        }
        if !recipe.valid() {
            return Outcome::refuse(&words::empty_parts(EN));
        }
        let new = original.id.is_empty();
        let mut input = json!({"title":title,"recipe":recipe});
        let name = if new {
            "vault.add_item/widget"
        } else {
            input["id"] = json!(original.id);
            input["expected_rev"] = json!(original.rev);
            "vault.edit_item/widget"
        };
        match e.door.act(&Act::new(name, input)) {
            Ok(done) => {
                let id = done
                    .output
                    .as_ref()
                    .and_then(|v| v["id"].as_str())
                    .unwrap_or_default();
                let (nav, message) = if new {
                    (
                        Nav::SwapCreated(format!("{PLACE}/{id}")),
                        words::created(EN),
                    )
                } else {
                    (Nav::Pop, words::changed(EN))
                };
                Outcome {
                    nav,
                    ..Outcome::done(&message, done.undo)
                }
            }
            Err(error) => Outcome::refuse(&error.0),
        }
    }
}

impl RoomScreen for Editor {
    fn key(&self) -> String {
        self.key.clone()
    }
    fn unsaved(&self, ui: &Ui) -> bool {
        self.original.as_ref().is_some_and(|original| {
            self.draft.as_ref() != Some(&original.recipe)
                || ui
                    .fields
                    .value("title")
                    .is_some_and(|v| v != original.title)
        })
    }
    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let page = room(wire::RoomKind::Sheet, &self.key);
        if let Err(why) = self.load(b) {
            return page
                .title(&words::edit(EN))
                .back(&mut b.sel, &words::cancel(EN))
                .failed(&mut b.sel, &why.0, &words::retry(EN))
                .build();
        }
        let (Some(original), Some(recipe)) = (&self.original, &self.draft) else {
            return page.build();
        };
        let new = original.id.is_empty();
        let page = page.title(&if new { words::new(EN) } else { words::edit(EN) });
        let name = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "title",
            &words::name(EN),
            wire::RoomTextKind::Line,
            &original.title,
            64,
        )
        .required();
        let title =
            b.ui.fields
                .value("title")
                .unwrap_or_default()
                .trim()
                .to_owned();
        let mut body = Vec::new();
        let mut names = Vec::new();
        let valid = recipe.valid() && !title.is_empty();
        if recipe.valid() {
            let saved = Saved::preview(title, recipe.clone());
            match preview(b, &saved) {
                Ok((card, choices)) => {
                    names = choices;
                    body.push(card);
                }
                Err(error) => body.push(blocks::footnote(&error.0)),
            }
        } else {
            body.push(blocks::footnote(&words::empty_parts(EN)));
        }
        let options = [
            ("small", Size::Small),
            ("medium", Size::Medium),
            ("large", Size::Large),
        ]
        .into_iter()
        .map(|(key, s)| blocks::option(key, &size(s), recipe.size == s))
        .collect();
        let size = form::choice(
            &mut b.sel,
            "size",
            &words::size(EN),
            wire::RoomChoiceStyle::Segmented,
            options,
        );
        let dirty = self.unsaved(b.ui);
        let save = form::done(
            &mut b.sel,
            Explicit {
                save_label: &if new { words::add(EN) } else { words::save(EN) },
                save: Handler::Tag("save".into()),
                cancel_label: &words::cancel(EN),
                cancel: Handler::Back,
                save_enabled: valid && (new || dirty),
                dirty,
                drafted: false,
            },
        );
        body.push(form::form(
            vec![size.build(), name.build()],
            Vec::new(),
            Save::Explicit(save),
        ));
        let rows = parts(b, recipe, &names);
        body.push(
            blocks::section(&mut b.sel, "parts", &words::show(EN))
                .blocks(rows)
                .into_block(),
        );
        if let Some(error) = &self.error {
            body.push(blocks::footnote(error));
        }
        if !new {
            body.push(
                blocks::row(
                    &mut b.sel,
                    "place",
                    &words::place(EN),
                    Handler::Open(format!("{PLACE}/{}", original.id)),
                )
                .chevron()
                .into_block(),
            );
        }
        page.ready(body).build()
    }

    fn on_answer(&mut self, _: &dyn Door, answer: &str) {
        let Ok(part) = serde_json::from_str::<Part>(answer) else {
            return;
        };
        let Some(recipe) = self.draft.as_mut() else {
            return;
        };
        let mut next = recipe.clone();
        if let Some(i) = self.replacing.take() {
            if let Some(old) = next.parts.get_mut(i)
                && old.source == part.source
            {
                old.item_id = part.item_id;
            }
        } else if recipe.layout == Layout::Mix {
            next.parts.push(part);
        }
        if next.valid() {
            *recipe = next;
            self.error = None;
        } else {
            self.error = Some(words::pick(EN));
        }
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        self.error = None;
        if tag == "save" {
            return self.save(e);
        }
        let Some(recipe) = self.draft.as_mut() else {
            return Outcome::default();
        };
        match (tag, input) {
            ("size", Input::Option(value)) => {
                recipe.size = match value.as_str() {
                    "small" => Size::Small,
                    "large" => Size::Large,
                    _ => Size::Medium,
                }
            }
            ("amounts", Input::Flag(on)) => recipe.show_amounts = *on,
            ("add", _) => {
                self.replacing = None;
                return Outcome::push(&format!("{ROOT}/pick/any"));
            }
            _ => {
                let Some((action, i)) = tag
                    .split_once('/')
                    .and_then(|(a, i)| Some((a, i.parse::<usize>().ok()?)))
                else {
                    return Outcome::default();
                };
                let len = recipe.parts.len();
                let Some(p) = recipe.parts.get_mut(i) else {
                    return Outcome::default();
                };
                match (action, input) {
                    ("toggle", _) => p.off = !p.off,
                    ("button", Input::Flag(on)) => {
                        p.button = on.then_some(match p.source {
                            Source::Water => Button::Glass,
                            Source::Medicines => Button::Taken,
                            _ => Button::Add,
                        })
                    }
                    ("order", Input::Option(key)) => {
                        p.order = match key.as_str() {
                            "date" => Some(Order::Date),
                            "priority" => Some(Order::Priority),
                            "name" => Some(Order::Name),
                            _ => None,
                        }
                    }
                    ("style", Input::Option(key)) => {
                        p.style = match key.as_str() {
                            "row" => Style::Row,
                            "number" => Style::Number,
                            _ => Style::List,
                        }
                    }
                    ("choose", _) => {
                        if let Some(kind) = p.source.kind() {
                            self.replacing = Some(i);
                            return Outcome::push(&format!("{ROOT}/pick/{}", kind.as_str()));
                        }
                    }
                    ("up", _) if i > 0 => recipe.parts.swap(i, i - 1),
                    ("down", _) if i + 1 < len => recipe.parts.swap(i, i + 1),
                    ("remove", _) if recipe.layout == Layout::Mix => {
                        recipe.parts.remove(i);
                    }
                    ("move", Input::Option(before)) => {
                        let Some(pos) = before
                            .strip_prefix("part/")
                            .unwrap_or(before)
                            .parse::<usize>()
                            .ok()
                            .or_else(|| before.is_empty().then_some(len))
                        else {
                            return Outcome::default();
                        };
                        if pos <= len {
                            let part = recipe.parts.remove(i);
                            recipe
                                .parts
                                .insert(if pos > i { pos - 1 } else { pos }, part);
                        }
                    }
                    _ => {}
                }
            }
        }
        Outcome::default()
    }
}
