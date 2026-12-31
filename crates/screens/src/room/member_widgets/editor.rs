use super::super::{
    door::Door,
    form::{self, Save},
    item_menu::{ItemMenu, to_trash},
    screen::Nav,
    ui::Ui,
};
use super::{
    Act, Args, Build, EN, Event, Handler, Input, Layout, Outcome, PLACE, Part, ROOT, Recipe,
    Refused, RoomScreen, Saved, Size, Source, blocks, draw, get, label, name, on_wallpaper, pin,
    room, size, source, widgets, wire, words,
};
use centraid_domain::apps::widgets::{Choice, Preview};
use centraid_vault::commands::widget::{Countdown, Look, Order};
use serde_json::json;

const LONGEST_NAME: usize = 64;

/// What the picker over this page is choosing.
enum Picking {
    Part,
    Item(usize),
    ToDo,
}

pub(super) struct Editor {
    key: String,
    original: Option<Saved>,
    draft: Option<Recipe>,
    picking: Option<Picking>,
    error: Option<String>,
    card: wire::MemberWidgetCard,
}

fn starter(code: &str) -> Option<Saved> {
    let word = json!(code);
    if let Ok(source) = serde_json::from_value::<Source>(word.clone()) {
        let recipe = Recipe::single(Part::new(source, None));
        return recipe.valid().then(|| Saved::preview(name(source), recipe));
    }
    let (title, recipe) = match serde_json::from_value(word).ok()? {
        Layout::MyDay => (words::my_day(EN), widgets::my_day()),
        Layout::Week => (words::week(EN), widgets::week()),
        Layout::Mix => (
            words::mix(EN),
            Recipe {
                layout: Layout::Mix,
                parts: Vec::new(),
                ..widgets::week()
            },
        ),
        Layout::Single => return None,
    };
    Some(Saved::preview(title, recipe))
}

fn item(b: &mut Build<'_>, id: &str) -> Result<Saved, Refused> {
    let refused = || Refused(words::refused(EN));
    let row = b
        .run(
            &centraid_domain::apps::entity::META_BY_ID,
            &Args::new().text("id", id),
        )?
        .rows
        .into_iter()
        .next()
        .ok_or_else(refused)?;
    let src = source(&row.kind).ok_or_else(refused)?;
    let mut recipe = Recipe::single(Part::new(src, Some(id.into())));
    if recipe.parts[0].countdown.is_some() || src.has_tasks() {
        recipe.size = Size::Medium;
    }
    Ok(Saved::preview(titled(src, &row.title), recipe))
}

fn titled(source: Source, title: &str) -> String {
    let title = title
        .chars()
        .filter(|c| !c.is_control())
        .take(LONGEST_NAME)
        .collect::<String>();
    match title.trim() {
        "" => name(source),
        title => title.to_owned(),
    }
}

/// The colors on offer: the widget's own first, then the others it can take.
fn color(b: &mut Build<'_>, recipe: &Recipe, own: &str) -> wire::RoomBlock {
    let mut options = vec![blocks::option(
        own,
        &words::own_color(EN),
        recipe.look == Look::Own,
    )];
    for (id, text, look) in [
        ("terracotta", words::terracotta(EN), Look::Terracotta),
        ("blue", words::blue(EN), Look::Blue),
        ("green", words::green(EN), Look::Green),
        ("purple", words::purple(EN), Look::Purple),
        ("yellow", words::yellow(EN), Look::Yellow),
        ("quiet", words::quiet(EN), Look::Quiet),
        ("photo", words::photo_look(EN), Look::Photo),
        ("phone", words::phone_look(EN), Look::Phone),
    ] {
        let here = look != Look::Phone || b.door.wallpaper_colors();
        if id != own && here && recipe.takes(look) {
            options.push(blocks::option(id, &text, recipe.look == look));
        }
    }
    blocks::choice_block(wire::RoomChoice {
        label_hidden: true,
        ..blocks::choice(
            &mut b.sel,
            "look",
            &words::color(EN),
            wire::RoomChoiceStyle::Grounds,
            false,
            options,
            "look",
        )
    })
}

fn picked(names: &[Choice], id: Option<&String>) -> String {
    id.and_then(|id| names.iter().find(|held| &held.id == id))
        .map(|held| held.title.clone())
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| words::pick(EN))
}

fn item_row(b: &mut Build<'_>, id: &str, title: &str, value: &str) -> wire::RoomBlock {
    blocks::row(&mut b.sel, id, title, Handler::Tag(id.to_owned()))
        .meta(value)
        .chevron()
        .into_block()
}

fn button(source: Source) -> Option<String> {
    Some(match source {
        Source::Water => words::glass(EN),
        Source::Medicines => words::taken(EN),
        Source::List | Source::Reminders => words::add_button(EN),
        Source::Events => words::directions(EN),
        Source::Touch => words::call(EN),
        _ => return None,
    })
}

fn menu(
    b: &mut Build<'_>,
    name: &str,
    label: &str,
    options: Vec<wire::RoomOption>,
) -> wire::RoomField {
    form::choice(
        &mut b.sel,
        name,
        label,
        wire::RoomChoiceStyle::Menu,
        options,
    )
    .build()
}

fn toggle(b: &mut Build<'_>, name: &str, label: &str, on: bool) -> wire::RoomField {
    form::toggle(&mut b.sel, name, label, on).build()
}

fn order(b: &mut Build<'_>, part: &Part) -> wire::RoomField {
    let default = match part.source {
        Source::Filter => words::by_filter(EN),
        Source::List => words::by_list(EN),
        _ => words::by_date(EN),
    };
    let mut options = vec![blocks::option("default", &default, part.order.is_none())];
    for (key, text, order) in [
        ("date", words::by_date(EN), Order::Date),
        ("name", words::by_name(EN), Order::Name),
        ("priority", words::by_priority(EN), Order::Priority),
    ] {
        if order != Order::Date || part.source != Source::Reminders {
            options.push(blocks::option(key, &text, part.order == Some(order)));
        }
    }
    menu(b, "order/0", &words::order(EN), options)
}

/// Only the choices a widget of one thing has.
fn one_thing(b: &mut Build<'_>, recipe: &Recipe, names: &[Choice]) -> Vec<wire::RoomBlock> {
    let part = &recipe.parts[0];
    let medium = recipe.size == Size::Medium;
    let mut fields = Vec::new();
    let mut body = Vec::new();
    if matches!(part.source, Source::Person | Source::Goal) {
        let plain = if part.source == Source::Person {
            words::face(EN)
        } else {
            words::progress(EN)
        };
        let options = vec![
            blocks::option("plain", &plain, part.countdown.is_none()),
            blocks::option("countdown", &words::countdown(EN), part.countdown.is_some()),
        ];
        fields.push(menu(b, "style", &words::style(EN), options));
    }
    if let Some(shown) = &part.countdown {
        fields.push(toggle(b, "dots", &words::dots(EN), shown.dots));
        fields.push(toggle(b, "date", &words::date(EN), shown.date));
        if medium {
            let on = shown.list_id.is_some();
            fields.push(toggle(b, "todo", &words::left_to_do(EN), on));
            if on {
                let list = picked(names, shown.list_id.as_ref());
                body.push(item_row(b, "todo-list", &words::list(EN), &list));
            }
        }
    }
    if part.source.has_tasks() {
        fields.push(order(b, part));
    }
    let shows = !matches!(
        part.source,
        Source::List | Source::Reminders | Source::Events
    ) || medium;
    if let Some(prompt) = button(part.source).filter(|_| shows) {
        fields.push(toggle(b, "button/0", &prompt, part.button));
    }
    if matches!(part.source, Source::Goal | Source::Spending) && part.countdown.is_none() {
        fields.push(toggle(
            b,
            "amounts",
            &words::amounts(EN),
            recipe.show_amounts,
        ));
        body.push(blocks::footnote(&words::hide(EN)));
    }
    if !fields.is_empty() {
        body.insert(0, form::form(fields, Vec::new(), Save::None));
    }
    body
}

fn hint(layout: Layout, part: &Part) -> String {
    if layout == Layout::Mix {
        return if part.item_id.is_some() {
            words::item(EN)
        } else {
            String::new()
        };
    }
    if layout == Layout::Week {
        return String::new();
    }
    match part.source {
        Source::Events => words::events_hint(EN),
        Source::Medicines => words::dose_hint(EN),
        Source::Birthdays => words::today_tomorrow(EN),
        Source::Payments => words::bills_hint(EN),
        Source::Reminders => words::tasks_hint(EN),
        Source::Water => words::glass_hint(EN),
        _ => String::new(),
    }
}

/// The parts of a widget that shows several things, in the member's order.
fn parts(b: &mut Build<'_>, recipe: &Recipe, names: &[Choice]) -> Vec<wire::RoomBlock> {
    let mix = recipe.layout == Layout::Mix;
    let mut body = Vec::new();
    for (index, part) in recipe.parts.iter().enumerate() {
        let mut items = Vec::new();
        for (command, text, enabled) in [
            ("up", words::move_up(EN), index > 0),
            ("down", words::move_down(EN), index + 1 < recipe.parts.len()),
            ("remove", words::remove(EN), mix),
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
        let toggled = Handler::Tag(format!("toggle/{index}"));
        let moved = format!("move/{index}");
        body.push(
            blocks::row(
                &mut b.sel,
                &format!("part/{index}"),
                &label(part.source),
                toggled,
            )
            .toggle(!part.off)
            .movable(&mut b.sel, &moved, &moved)
            .menu(menu)
            .meta(&hint(recipe.layout, part))
            .into_block(),
        );
        if part.off || !mix {
            continue;
        }
        if part.source.kind().is_some() {
            let value = picked(names, part.item_id.as_ref());
            let id = format!("choose/{index}");
            body.push(item_row(b, &id, &label(part.source), &value));
        }
        let prompt =
            button(part.source).filter(|_| !matches!(part.source, Source::Events | Source::Touch));
        if let Some(prompt) = prompt {
            let field = toggle(b, &format!("button/{index}"), &prompt, part.button);
            body.push(form::form(vec![field], Vec::new(), Save::None));
        }
    }
    if mix && recipe.parts.len() < 6 {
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
    body.push(blocks::footnote(&words::explain(EN)));
    if recipe.parts.iter().any(|part| {
        matches!(
            part.source,
            Source::Goal | Source::Payments | Source::Spending
        )
    }) {
        let field = toggle(b, "amounts", &words::amounts(EN), recipe.show_amounts);
        body.push(form::form(vec![field], Vec::new(), Save::None));
        body.push(blocks::footnote(&words::hide(EN)));
    }
    body
}

fn shift(parts: &mut Vec<Part>, from: usize, before: &str) {
    let to = before.strip_prefix("part/").unwrap_or(before);
    let to = if to.is_empty() {
        Some(parts.len())
    } else {
        to.parse::<usize>().ok()
    };
    if let Some(to) = to.filter(|to| *to <= parts.len()) {
        let part = parts.remove(from);
        parts.insert(if to > from { to - 1 } else { to }, part);
    }
}

impl Editor {
    pub fn new(key: &str) -> Self {
        Self {
            key: key.into(),
            original: None,
            draft: None,
            picking: None,
            error: None,
            card: wire::MemberWidgetCard::default(),
        }
    }

    fn load(&mut self, b: &mut Build<'_>) -> Result<(), Refused> {
        if self.original.is_some() {
            return Ok(());
        }
        let refused = || Refused(words::refused(EN));
        let (op, arg) = self
            .key
            .strip_prefix("settings/widgets/")
            .and_then(|s| s.split_once('/'))
            .ok_or_else(refused)?;
        let saved = match op {
            "start" => starter(arg).ok_or_else(refused)?,
            "new" => item(b, arg)?,
            _ => get(b, arg)?,
        };
        self.draft = Some(saved.recipe.clone());
        self.original = Some(saved);
        Ok(())
    }

    fn title(&self, ui: &Ui) -> String {
        let typed = ui.fields.value("title").map(str::trim);
        let own = self.original.as_ref().map(|held| held.title.as_str());
        typed.or(own).unwrap_or_default().to_owned()
    }

    fn save(&mut self, e: &mut Event<'_>) -> Outcome {
        let title = self.title(e.ui);
        let (Some(original), Some(recipe)) = (&self.original, &self.draft) else {
            return Outcome::refuse(&words::refused(EN));
        };
        if title.is_empty() {
            return Outcome::refuse(&words::bad_name(EN));
        }
        if !recipe.valid() {
            return Outcome::refuse(&words::empty_parts(EN));
        }
        let new = original.id.is_empty();
        let mut input = json!({"title":title,"recipe":recipe});
        let command = if new {
            "vault.add_item/widget"
        } else {
            input["id"] = json!(original.id);
            input["expected_rev"] = json!(original.rev);
            "vault.edit_item/widget"
        };
        let done = match e.door.act(&Act::new(command, input)) {
            Ok(done) => done,
            Err(error) => return Outcome::refuse(&error.0),
        };
        if !new {
            return Outcome {
                nav: Nav::Pop,
                ..Outcome::done(&words::changed(EN), done.undo)
            };
        }
        let id = done
            .output
            .as_ref()
            .and_then(|v| v["id"].as_str())
            .unwrap_or_default();
        let added = Outcome::done(&words::created(EN), done.undo);
        if e.door.platform() == "android" && e.door.can_pin_widget() {
            let effect = pin(e, id, recipe.size, &self.card);
            return Outcome {
                nav: Nav::Pop,
                ..added
            }
            .and_effect("pinned", effect);
        }
        Outcome {
            nav: Nav::SwapCreated(format!("{PLACE}/{id}")),
            ..added
        }
    }

    fn change(&mut self, tag: &str, input: &Input) -> Option<Outcome> {
        let recipe = self.draft.as_mut()?;
        let first = recipe.parts.first_mut();
        match (tag, input) {
            ("size", Input::Option(value)) => {
                recipe.size = serde_json::from_value(json!(value)).ok()?;
            }
            ("look", Input::Option(value)) => {
                recipe.look = serde_json::from_value(json!(value)).unwrap_or(Look::Own);
            }
            ("amounts", Input::Flag(on)) => recipe.show_amounts = *on,
            ("style", Input::Option(value)) => {
                first?.countdown = (value == "countdown").then(Countdown::default);
            }
            ("dots", Input::Flag(on)) => first?.countdown.as_mut()?.dots = *on,
            ("date", Input::Flag(on)) => first?.countdown.as_mut()?.date = *on,
            ("todo", Input::Flag(false)) => first?.countdown.as_mut()?.list_id = None,
            ("todo", _) | ("todo-list", _) => {
                self.picking = Some(Picking::ToDo);
                return Some(Outcome::push(&format!("{ROOT}/pick/task_list")));
            }
            ("add", _) => {
                self.picking = Some(Picking::Part);
                return Some(Outcome::push(&format!("{ROOT}/pick/any")));
            }
            _ => {
                let (action, index) = tag.split_once('/')?;
                let index = index.parse::<usize>().ok()?;
                let last = recipe.parts.len().checked_sub(1)?;
                let part = recipe.parts.get_mut(index)?;
                match (action, input) {
                    ("toggle", _) => part.off = !part.off,
                    ("button", Input::Flag(on)) => part.button = *on,
                    ("order", Input::Option(key)) => {
                        part.order = serde_json::from_value(json!(key)).ok();
                    }
                    ("choose", _) => {
                        let kind = part.source.kind()?;
                        self.picking = Some(Picking::Item(index));
                        return Some(Outcome::push(&format!("{ROOT}/pick/{}", kind.as_str())));
                    }
                    ("up", _) if index > 0 => recipe.parts.swap(index, index - 1),
                    ("down", _) if index < last => recipe.parts.swap(index, index + 1),
                    ("remove", _) if recipe.layout == Layout::Mix => {
                        recipe.parts.remove(index);
                    }
                    ("move", Input::Option(before)) => shift(&mut recipe.parts, index, before),
                    _ => {}
                }
            }
        }
        if !recipe.sizes().contains(&recipe.size) {
            recipe.size = recipe.sizes()[0];
        }
        if !recipe.takes(recipe.look) {
            recipe.look = Look::Own;
        }
        None
    }

    fn body(&self, b: &mut Build<'_>, title: &str) -> Vec<wire::RoomBlock> {
        let (Some(original), Some(recipe)) = (&self.original, &self.draft) else {
            return Vec::new();
        };
        let single = recipe.layout == Layout::Single;
        let mut body = Vec::new();
        let mut names = Vec::new();
        let mut own = "teal";
        if recipe.valid() {
            let saved = Saved::preview(title.to_owned(), recipe.clone());
            match draw(b, |reader, clock| widgets::preview(reader, clock, &saved)) {
                Ok(Preview {
                    card,
                    own: ground,
                    names: held,
                }) => {
                    body.push(on_wallpaper(&card));
                    names = held;
                    own = ground;
                }
                Err(error) => body.push(blocks::footnote(&error.0)),
            }
        } else {
            body.push(blocks::footnote(&words::empty_parts(EN)));
        }
        let sizes = recipe.sizes();
        if sizes.len() > 1 {
            let options = sizes
                .iter()
                .map(|s| blocks::option(&super::code(s), &size(*s), recipe.size == *s))
                .collect();
            body.push(blocks::choice_block(wire::RoomChoice {
                label_hidden: true,
                ..blocks::choice(
                    &mut b.sel,
                    "size",
                    &words::size(EN),
                    wire::RoomChoiceStyle::Segmented,
                    false,
                    options,
                    "size",
                )
            }));
        }
        if !own.is_empty() && recipe.takes(Look::Quiet) {
            let dots = color(b, recipe, own);
            body.push(
                blocks::section(&mut b.sel, "color", &words::color(EN))
                    .block(dots)
                    .into_block(),
            );
        }
        if !single {
            let name = form::text(
                &mut b.sel,
                &mut b.ui.fields,
                "title",
                &words::name(EN),
                wire::RoomTextKind::Line,
                &original.title,
                LONGEST_NAME,
            )
            .required()
            .build();
            body.push(form::form(vec![name], Vec::new(), Save::None));
        }
        let rows = if single {
            one_thing(b, recipe, &names)
        } else {
            parts(b, recipe, &names)
        };
        if !rows.is_empty() {
            body.push(
                blocks::section(&mut b.sel, "shows", &words::shows(EN))
                    .blocks(rows)
                    .into_block(),
            );
        }
        if let Some(error) = &self.error {
            body.push(blocks::footnote(error));
        }
        body
    }
}

impl RoomScreen for Editor {
    fn key(&self) -> String {
        self.key.clone()
    }

    fn unsaved(&self, ui: &Ui) -> bool {
        self.original.as_ref().is_some_and(|original| {
            self.draft.as_ref() != Some(&original.recipe) || self.title(ui) != original.title
        })
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let page = room(wire::RoomKind::PushedPage, &self.key);
        if let Err(why) = self.load(b) {
            return page
                .title(&words::edit(EN))
                .back(&mut b.sel, &words::cancel(EN))
                .failed(&mut b.sel, &why.0, &words::retry(EN))
                .build();
        }
        let title = self.title(b.ui);
        let body = self.body(b, &title);
        self.card = body
            .iter()
            .find_map(|block| match &block.kind {
                Some(wire::room_block::Kind::WidgetPreview(card)) => Some(card.clone()),
                _ => None,
            })
            .unwrap_or_default();
        let new = self
            .original
            .as_ref()
            .is_some_and(|held| held.id.is_empty());
        let valid = self.draft.as_ref().is_some_and(Recipe::valid) && !title.is_empty();
        let mut save = blocks::action(
            &mut b.sel,
            "save",
            &if new {
                words::save_place(EN)
            } else {
                words::save(EN)
            },
            "",
            Handler::Tag("save".into()),
        );
        save.primary = true;
        save.enabled = valid && (new || self.unsaved(b.ui));
        let mut page = page
            .title(&title)
            .back(&mut b.sel, &words::cancel(EN))
            .foot(save);
        if let Some(held) = self.original.as_ref().filter(|_| !new) {
            let menu = ItemMenu::new(&mut b.sel, "widget/menu", &held.id)
                .own(
                    "place",
                    &words::place(EN),
                    "Plus",
                    Handler::Tag("place".into()),
                )
                .trash(to_trash(&held.id, true))
                .build();
            page = page.menu_key(&mut b.sel, "widget/more", &words::edit(EN), menu);
        }
        page.ready(body).build()
    }

    fn on_answer(&mut self, _: &dyn Door, answer: &str) {
        let (Ok(part), Some(recipe), Some(picking)) = (
            serde_json::from_str::<Part>(answer),
            self.draft.as_mut(),
            self.picking.take(),
        ) else {
            return;
        };
        let mut next = recipe.clone();
        match picking {
            Picking::Part => next.parts.push(part),
            Picking::Item(index) => {
                if let Some(held) = next.parts.get_mut(index)
                    && held.source == part.source
                {
                    held.item_id = part.item_id;
                }
            }
            Picking::ToDo => {
                if let Some(shown) = next.parts.first_mut().and_then(|p| p.countdown.as_mut()) {
                    shown.list_id = part.item_id;
                }
            }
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
        match tag {
            "save" => self.save(e),
            "place" => {
                let Some(held) = &self.original else {
                    return Outcome::default();
                };
                if e.door.platform() == "android" && e.door.can_pin_widget() {
                    Outcome::effect("pinned", pin(e, &held.id, held.recipe.size, &self.card))
                } else {
                    Outcome::push(&format!("{PLACE}/{}", held.id))
                }
            }
            _ => self.change(tag, input).unwrap_or_default(),
        }
    }
}
