use centraid_domain::apps::health::food as reads;
use centraid_vault::commands::food::Entry;
use centraid_vault::model::fold_label;

use super::*;
use crate::kit::quantity::{Quantity, grouped, round};

pub(super) const FOOD: &str = "health/food";
const NEW: &str = "health/food/new";
const PAGE: usize = 50;
const RECENT: usize = 1_000;
const OFTEN: usize = 5;
const FOUND: usize = 20;
const FIGURES: [&str; 4] = ["kcal", "protein_g", "carbs_g", "fat_g"];
const MEALS: [&str; 4] = ["breakfast", "lunch", "dinner", "snacks"];

pub(super) fn registry() -> Registry {
    Registry::new()
        .exact(FOOD, || Box::new(FoodRoom::default()))
        .exact(NEW, || Box::new(FoodAdd::default()))
        .with(Box::new(|key| {
            let id = key.strip_prefix("health/food/")?.strip_suffix("/edit")?;
            Some(Box::new(FoodEdit {
                id: id.to_owned(),
                held: None,
                meal: String::new(),
                dirty: false,
            }))
        }))
}

fn meal_label(meal: &str) -> String {
    match meal {
        "breakfast" => words::meal_breakfast(EN),
        "lunch" => words::meal_lunch(EN),
        "dinner" => words::meal_dinner(EN),
        _ => words::meal_snacks(EN),
    }
}

fn meal_now(door: &dyn Door) -> &'static str {
    match door.now_local().get(11..16).unwrap_or_default() {
        time if time < "11:00" => "breakfast",
        time if time < "16:00" => "lunch",
        time if time < "18:30" => "snacks",
        _ => "dinner",
    }
}

fn kcal(value: f64) -> String {
    Quantity::energy_kcal(value).words(EN, crate::kit::quantity::UnitsPref::Metric)
}

fn grams(value: f64) -> String {
    format!("{} {}", grouped(round(value)), words::unit_grams(EN))
}

/// What a food is under its name: "1 plate · 560 kcal".
fn about(entry: &Entry) -> String {
    [
        entry.amount.clone().filter(|amount| !amount.is_empty()),
        entry.kcal.map(kcal),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ")
}

pub(super) fn summary(b: &mut Build<'_>) -> Option<(String, String)> {
    if !first::holds(b, "food_entry") {
        return None;
    }
    let today = Args::new().day("day", b.door.today());
    let meals = b.run(&reads::MEALS, &today).ok()?.rows;
    let meta = reads::total(&meals)
        .and_then(|total| total.kcal.amount)
        .map(|amount| fill(&words::so_far(EN), &[("amount", &kcal(amount))]))
        .unwrap_or_default();
    Some((words::food_title(EN), meta))
}

#[derive(Default)]
struct FoodRoom {
    loaded: usize,
}

fn total_blocks(total: &reads::Totals) -> Vec<wire::RoomBlock> {
    let columns = [
        (words::food_protein(EN), total.protein_g.amount),
        (words::food_carbs(EN), total.carbs_g.amount),
        (words::food_fat(EN), total.fat_g.amount),
    ]
    .into_iter()
    .filter_map(|(label, amount)| {
        Some(wire::RoomFigureColumn {
            label,
            value: grams(amount?),
            ..Default::default()
        })
    })
    .collect();
    let mut out = Vec::new();
    if let Some(amount) = total.kcal.amount {
        let figure = grouped(round(amount));
        let unit = fill(
            &words::so_far(EN),
            &[("amount", &quantity_words::unit_kcal(EN))],
        );
        out.push(blocks::figure_block(wire::RoomFigure {
            value: format!("{figure} {unit}"),
            value_parts: vec![
                blocks::figure_part(&figure, false),
                blocks::figure_part(&unit, true),
            ],
            columns,
            ..Default::default()
        }));
    }
    if let Ok(missing @ 1..) = u64::try_from(total.kcal.missing) {
        out.push(blocks::footnote(&words::food_no_figure(EN, missing)));
    }
    out
}

impl RoomScreen for FoodRoom {
    fn key(&self) -> String {
        FOOD.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let today = b.door.today();
        let frame = room(wire::RoomKind::PushedPage, FOOD)
            .title(&words::food_title(EN))
            .subtitle(&crate::kit::civil::long(EN, &today, &today))
            .back(&mut b.sel, &words::title(EN))
            .key(
                &mut b.sel,
                "key/add",
                wire::RoomKeyRole::Add,
                "Plus",
                &words::food_add(EN),
                Handler::Open(NEW.to_owned()),
            );
        let by_day = Args::new().day("day", &today);
        let read = b
            .run(&reads::MEALS, &by_day)
            .and_then(|meals| Ok((meals.rows, b.reload(&reads::DAY, &by_day, self.loaded)?)));
        let (meals, foods) = match read {
            Ok(read) => read,
            Err(refused) => {
                return frame
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let Some(total) = reads::total(&meals) else {
            let add = blocks::action(
                &mut b.sel,
                "empty/add",
                &words::food_add(EN),
                "Plus",
                Handler::Open(NEW.to_owned()),
            );
            let empty = blocks::empty(
                glyph("Bowl", "app.health"),
                &words::nothing_today(EN),
                Some(add),
            );
            return frame.ready(vec![empty]).build();
        };
        let mut content = total_blocks(&total);
        let last = foods.rows.last().map(|food| food.entry.meal.clone());
        for meal in meals {
            let rows: Vec<_> = foods
                .rows
                .iter()
                .filter(|food| food.entry.meal == meal.meal)
                .map(|food| food_row(b, &food.entry))
                .collect();
            if rows.is_empty() {
                continue;
            }
            let id = format!("section/{}", meal.meal);
            let mut section =
                blocks::section(&mut b.sel, &id, &meal_label(&meal.meal)).blocks(rows);
            if let Some(amount) = meal.totals.kcal.amount {
                section = section.count_label(&kcal(amount));
            }
            if foods.next.is_some() && last.as_deref() == Some(meal.meal.as_str()) {
                section = section.next_page(&mut b.sel, &format!("{id}/next"));
            }
            content.push(section.into_block());
        }
        frame.ready(content).build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag.starts_with("next:") {
            self.loaded = self.loaded.max(PAGE) + PAGE;
        }
        Outcome::default()
    }
}

fn food_row(b: &mut Build<'_>, entry: &Entry) -> wire::RoomBlock {
    let row = format!("food/{}", entry.id);
    let edit = Handler::Open(format!("health/food/{}/edit", entry.id));
    let trash = item_menu::to_trash(&entry.id, false);
    let menu = ItemMenu::new(&mut b.sel, &format!("{row}/menu"), &entry.id)
        .own(
            "edit",
            &words::workout_menu_edit(EN),
            "Pencil",
            edit.clone(),
        )
        .trash(trash.clone())
        .build();
    let figure = entry.kcal.map_or_else(|| words::food_none(EN), kcal);
    blocks::row(&mut b.sel, &row, &entry.title, edit)
        .meta(entry.amount.as_deref().unwrap_or_default())
        .trailing(&figure, wire::RoomTone::Neutral)
        .menu(menu)
        .swipe(
            &mut b.sel,
            &format!("{row}/swipe"),
            &shared::trash_move(EN),
            trash,
        )
        .into_block()
}

/// What the form holds, or nothing once a field says what is wrong with it.
fn typed_entry(
    fields: &mut super::super::field::Fields,
    id: String,
    day: String,
    meal: &str,
) -> Option<Entry> {
    let name = fields.value("name").unwrap_or_default().trim().to_owned();
    if name.is_empty() {
        fields.refuse("name", &words::food_name_needed(EN));
    }
    let figures = FIGURES.map(|field| figure(fields, field, field));
    let [Ok(kcal), Ok(protein_g), Ok(carbs_g), Ok(fat_g)] = figures else {
        return None;
    };
    let amount = fields.value("amount").unwrap_or_default().trim().to_owned();
    (!name.is_empty()).then(|| Entry {
        id,
        day,
        meal: meal.to_owned(),
        title: name,
        amount: (!amount.is_empty()).then_some(amount),
        kcal,
        protein_g,
        carbs_g,
        fat_g,
    })
}

fn act(command: &str, entry: &Entry, rev: Option<i64>) -> Act {
    let mut input =
        json!({ "id": entry.id, "day": entry.day, "meal": entry.meal, "title": entry.title });
    if let Some(amount) = &entry.amount {
        input["amount"] = json!(amount);
    }
    let figures = [entry.kcal, entry.protein_g, entry.carbs_g, entry.fat_g];
    for (name, value) in FIGURES.into_iter().zip(figures) {
        if let Some(value) = value {
            input[name] = json!(value);
        }
    }
    if let Some(rev) = rev {
        input["expected_rev"] = json!(rev);
    }
    Act::new(command, input)
}

fn unusual(entry: &Entry) -> Option<values::Odd> {
    let amount = entry
        .kcal
        .filter(|kcal| values::odd("energy_kcal", *kcal, None))?;
    Some(values::Odd {
        name: entry.title.clone(),
        value: kcal(amount),
        why: values::Why::Unusual,
    })
}

fn number_field(b: &mut Build<'_>, name: &str, label: &str, unit: &str) -> wire::RoomField {
    form::text(
        &mut b.sel,
        &mut b.ui.fields,
        name,
        label,
        wire::RoomTextKind::Number,
        "",
        12,
    )
    .suffix(unit)
    .build()
}

fn food_fields(b: &mut Build<'_>) -> Vec<wire::RoomField> {
    let name = form::text(
        &mut b.sel,
        &mut b.ui.fields,
        "name",
        &words::food_name(EN),
        wire::RoomTextKind::Line,
        "",
        MAX_TEXT,
    );
    let name = name.required().build();
    let amount = form::text(
        &mut b.sel,
        &mut b.ui.fields,
        "amount",
        &words::food_amount(EN),
        wire::RoomTextKind::Line,
        "",
        MAX_TEXT,
    );
    let amount = amount.hint(&words::food_amount_hint(EN)).build();
    let unit = quantity_words::unit_kcal(EN);
    vec![
        name,
        amount,
        number_field(b, "kcal", &words::food_kcal(EN), &unit),
    ]
}

fn macro_fields(b: &mut Build<'_>) -> [wire::RoomField; 3] {
    [
        ("protein_g", words::food_protein(EN)),
        ("carbs_g", words::food_carbs(EN)),
        ("fat_g", words::food_fat(EN)),
    ]
    .map(|(name, label)| number_field(b, name, &label, &words::unit_grams(EN)))
}

fn meal_choice(sel: &mut Sel, picked: &str) -> wire::RoomChoice {
    let mut choice = blocks::choice(
        sel,
        "meal",
        &words::food_title(EN),
        wire::RoomChoiceStyle::Segmented,
        false,
        MEALS
            .into_iter()
            .map(|meal| blocks::option(meal, &meal_label(meal), meal == picked))
            .collect(),
        "meal",
    );
    choice.label_hidden = true;
    choice
}

/// The member's own foods and yesterday's, read once: typing filters what is held here.
struct Known {
    recent: Vec<Entry>,
    often: Vec<Entry>,
    yesterday: Vec<Entry>,
}

#[derive(Default)]
struct FoodAdd {
    meal: Option<String>,
    known: Option<Known>,
    named: bool,
    more: bool,
}

impl FoodAdd {
    fn know(b: &mut Build<'_>) -> Result<Known, super::super::door::Refused> {
        let today = b.door.today();
        let args = Args::new().day("day", &today).text("query", "");
        let often = reads::often(b.reader()?, &today)
            .map_err(super::super::door::Refused::unread)?
            .into_iter()
            .take(OFTEN)
            .map(|food| food.last)
            .collect();
        let mut seen = BTreeSet::new();
        let recent = b
            .reload(&reads::HISTORY, &args, RECENT)?
            .rows
            .into_iter()
            .map(|food| food.entry)
            .filter(|food| seen.insert(fold_label(&food.title)))
            .collect();
        let yesterday = match reads::yesterday(&today) {
            Some(day) => b.reload(&reads::DAY, &day, RECENT)?.rows,
            None => Vec::new(),
        };
        Ok(Known {
            recent,
            often,
            yesterday: yesterday.into_iter().map(|food| food.entry).collect(),
        })
    }

    fn meal(&self, door: &dyn Door) -> String {
        self.meal
            .clone()
            .unwrap_or_else(|| meal_now(door).to_owned())
    }

    fn again(&self, door: &dyn Door, entry: &Entry) -> Entry {
        Entry {
            id: super::super::mint_uuid_v7(door.now_ms()),
            day: door.today(),
            meal: self.meal(door),
            ..entry.clone()
        }
    }

    fn added(&self, door: &dyn Door, food: &str, undo: bool) -> Outcome {
        let meal = meal_label(&self.meal(door)).to_lowercase();
        Outcome::done(
            &fill(&words::food_added(EN), &[("food", food), ("meal", &meal)]),
            undo,
        )
    }

    fn add_new(&self, e: &mut Event<'_>, asked: bool) -> Outcome {
        let id = super::super::mint_uuid_v7(e.door.now_ms());
        let meal = self.meal(e.door);
        let Some(entry) = typed_entry(&mut e.ui.fields, id, e.door.today(), &meal) else {
            return Outcome::default();
        };
        if !asked && let Some(asked) = values::ask(unusual(&entry).as_slice(), "anyway") {
            return asked;
        }
        match e.door.act(&act("food_entry.add", &entry, None)) {
            Ok(done) => Outcome {
                nav: super::super::screen::Nav::Pop,
                ..self.added(e.door, &entry.title, done.undo)
            },
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

fn add_row(b: &mut Build<'_>, id: &str, title: &str, meta: &str) -> wire::RoomBlock {
    let says = fill(&words::food_add_one(EN), &[("food", title)]);
    blocks::row(&mut b.sel, id, title, Handler::Tag(id.to_owned()))
        .meta(meta)
        .mark(blocks::tinted_glyph_mark("Plus", "app.health"))
        .a11y(format!("{says}, {meta}").trim_end_matches(", "))
        .into_block()
}

impl RoomScreen for FoodAdd {
    fn key(&self) -> String {
        NEW.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let frame = room(wire::RoomKind::Sheet, NEW).title(&words::food_add(EN));
        if self.known.is_none() {
            match Self::know(b) {
                Ok(known) => self.known = Some(known),
                Err(refused) => {
                    return frame
                        .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                        .build();
                }
            }
        }
        let meal = self.meal(b.door);
        let search = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "search",
            "",
            wire::RoomTextKind::Search,
            "",
            MAX_TEXT,
        )
        .hint(&words::food_search(EN))
        .build();
        let named = !b.ui.fields.values(&["name"])[0].trim().is_empty();
        let done = form::done(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_done(EN),
                save: Handler::Tag("done".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
                save_enabled: true,
                dirty: named,
                drafted: false,
            },
        );
        let mut content = vec![
            form::form(vec![search], Vec::new(), Save::Explicit(done)),
            blocks::choice_block(meal_choice(&mut b.sel, &meal)),
        ];
        let term = fold_label(b.ui.fields.value("search").unwrap_or_default());
        let known = self.known.as_ref().expect("read above");
        let (heading, foods): (_, Vec<_>) = if term.is_empty() {
            (words::food_often(EN), known.often.iter().collect())
        } else {
            let found = known
                .recent
                .iter()
                .filter(|food| fold_label(&food.title).contains(&term))
                .take(FOUND)
                .collect();
            (words::food_yours(EN), found)
        };
        let mut rows: Vec<_> = foods
            .into_iter()
            .map(|food| add_row(b, &format!("add/{}", food.id), &food.title, &about(food)))
            .collect();
        let same: Vec<_> = known
            .yesterday
            .iter()
            .filter(|food| food.meal == meal)
            .collect();
        if term.is_empty() && !same.is_empty() {
            let figures: Vec<f64> = same.iter().filter_map(|food| food.kcal).collect();
            let count = words::foods(EN, same.len() as u64);
            let meta = if figures.is_empty() {
                count
            } else {
                format!("{count} · {}", kcal(figures.iter().sum()))
            };
            let title = fill(
                &words::food_same(EN),
                &[("meal", &meal_label(&meal).to_lowercase())],
            );
            rows.push(add_row(b, "yesterday", &title, &meta));
        }
        if !rows.is_empty() {
            let heading = if known.often.is_empty() && term.is_empty() {
                String::new()
            } else {
                heading
            };
            content.push(
                blocks::section(&mut b.sel, "section/foods", &heading)
                    .blocks(rows)
                    .into_block(),
            );
        }
        let mut fields = food_fields(b);
        fields
            .push(form::disclosure(&mut b.sel, "more", &words::food_macros(EN), self.more).build());
        if self.more {
            fields.extend(macro_fields(b));
        }
        content.push(
            blocks::section(&mut b.sel, "section/new", &words::food_new(EN))
                .block(form::form(fields, Vec::new(), Save::None))
                .into_block(),
        );
        content.push(blocks::footnote(&words::food_footnote(EN)));
        frame.ready(content).build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match (tag, input) {
            ("meal", Input::Option(meal)) => self.meal = Some(meal.clone()),
            ("more", Input::Flag(more)) => self.more = *more,
            ("search", Input::Text(typed)) if !self.named => e.ui.fields.reset("name", typed),
            ("name", Input::Text(typed)) => self.named = !typed.trim().is_empty(),
            ("done", _) if e.ui.fields.values(&["name"])[0].trim().is_empty() => {
                return Outcome::pop();
            }
            ("done" | "anyway", _) => return self.add_new(e, tag == "anyway"),
            ("yesterday", _) => {
                let meal = self.meal(e.door);
                let entries: Vec<_> = self
                    .known
                    .iter()
                    .flat_map(|known| &known.yesterday)
                    .filter(|food| food.meal == meal)
                    .map(|food| act("food_entry.add", &self.again(e.door, food), None))
                    .collect();
                return match e.door.act_together(&entries) {
                    Ok(undo) => {
                        let count = words::foods(EN, entries.len() as u64);
                        self.added(e.door, &count, undo)
                    }
                    Err(refused) => Outcome::refuse(&refused.0),
                };
            }
            _ => {
                let Some(food) = tag.strip_prefix("add/").and_then(|id| {
                    let known = self.known.as_ref()?;
                    let mut foods = known.often.iter().chain(&known.recent);
                    foods.find(|food| food.id == id)
                }) else {
                    return Outcome::default();
                };
                let entry = self.again(e.door, food);
                return match e.door.act(&act("food_entry.add", &entry, None)) {
                    Ok(done) => {
                        e.ui.fields.reset("search", "");
                        if !self.named {
                            e.ui.fields.reset("name", "");
                        }
                        self.added(e.door, &entry.title, done.undo)
                    }
                    Err(refused) => Outcome::refuse(&refused.0),
                };
            }
        }
        Outcome::default()
    }
}

struct FoodEdit {
    id: String,
    held: Option<(i64, String)>,
    meal: String,
    dirty: bool,
}

impl RoomScreen for FoodEdit {
    fn key(&self) -> String {
        format!("health/food/{}/edit", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let frame = room(wire::RoomKind::Editor, &self.key()).title(&words::food_edit(EN));
        if self.held.is_none() {
            let read = b
                .run(&reads::ENTRY, &Args::new().text("id", &self.id))
                .and_then(|found| {
                    let gone = || super::super::door::Refused(reminder_words::error_not_found(EN));
                    found.rows.into_iter().next().ok_or_else(gone)
                });
            let food = match read {
                Ok(food) => food,
                Err(refused) => {
                    return frame
                        .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                        .build();
                }
            };
            let entry = food.entry;
            b.ui.fields.get_or("name", &entry.title);
            b.ui.fields
                .get_or("amount", entry.amount.as_deref().unwrap_or_default());
            let figures = [entry.kcal, entry.protein_g, entry.carbs_g, entry.fat_g];
            for (name, value) in FIGURES.into_iter().zip(figures) {
                let shown = value.map(fmt_num).unwrap_or_default();
                b.ui.fields.get_or(name, &shown);
            }
            self.meal = entry.meal;
            self.held = Some((food.rev, entry.day));
        }
        let mut fields = food_fields(b);
        fields.extend(macro_fields(b));
        let save = form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_save(EN),
                save: Handler::Tag("save".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
                save_enabled: true,
                dirty: self.dirty,
                drafted: false,
            },
        );
        frame
            .ready(vec![
                blocks::choice_block(meal_choice(&mut b.sel, &self.meal)),
                form::form(fields, Vec::new(), Save::Explicit(save)),
            ])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let ("meal", Input::Option(meal)) = (tag, input) {
            self.meal.clone_from(meal);
            self.dirty = true;
        }
        self.dirty |= matches!(input, Input::Text(_));
        let (true, Some((rev, day))) = (matches!(tag, "save" | "anyway"), &self.held) else {
            return Outcome::default();
        };
        let entry = typed_entry(&mut e.ui.fields, self.id.clone(), day.clone(), &self.meal);
        let Some(entry) = entry else {
            return Outcome::default();
        };
        if tag == "save"
            && let Some(asked) = values::ask(unusual(&entry).as_slice(), "anyway")
        {
            return asked;
        }
        match e.door.act(&act("food_entry.edit", &entry, Some(*rev))) {
            Ok(done) => Outcome {
                nav: super::super::screen::Nav::Pop,
                ..Outcome::done(&done.sentence, done.undo)
            },
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}
