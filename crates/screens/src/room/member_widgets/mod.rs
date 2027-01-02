use super::{
    blocks,
    door::Refused,
    frame::room,
    screen::{Build, Event, Input, Outcome, Registry, RoomScreen},
    selector::{Act, Handler},
};
use crate::strings::{Locale, fill, settings, widgets as words};
use centraid_api_proto::core_v1 as wire;
use centraid_core::device::member_widgets as device;
use centraid_domain::{
    apps::widgets::{self, Clock, Saved, Widget},
    read::{Args, ReadError, Reader},
};
use centraid_vault::commands::widget::{Layout, Part, Recipe, Size, Source};

mod editor;
mod picker;

const EN: Locale = Locale::En;
pub(super) const ROOT: &str = "settings/widgets";
const PLACE: &str = "settings/widgets/place";
const MAKE: &str = "settings/widgets/make";

/// `new/<item id>` and `start/<a source or a layout>` open the page that makes a widget with that
/// already chosen, from an item's menu, from Chat or from the ready ones.
pub(super) fn registry() -> Registry {
    Registry::new()
        .exact(ROOT, || Box::new(Yours::default()))
        .exact(MAKE, || Box::new(picker::Make))
        .with(Box::new(|key| {
            let (action, arg) = key.strip_prefix("settings/widgets/")?.split_once('/')?;
            match action {
                "place" => Some(Box::new(Placement(arg.into()))),
                "new" | "start" | "edit" => Some(Box::new(editor::Editor::new(key))),
                "pick" | "from" => Some(Box::new(picker::Picker::new(key))),
                _ => None,
            }
        }))
}

fn source(kind: &str) -> Option<Source> {
    [
        Source::List,
        Source::Filter,
        Source::Note,
        Source::Person,
        Source::Goal,
        Source::Album,
        Source::Photo,
        Source::Event,
        Source::Document,
    ]
    .into_iter()
    .find(|source| source.kind().is_some_and(|held| held.as_str() == kind))
}

/// A source's or a layout's name in a page's address.
fn code(value: impl serde::Serialize) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn label(source: Source) -> String {
    match source {
        Source::List => words::list(EN),
        Source::Filter => words::filter(EN),
        Source::Note => words::note(EN),
        Source::Person => words::person(EN),
        Source::Goal => words::goal(EN),
        Source::Album => words::album(EN),
        Source::Photo => words::photo(EN),
        Source::Event => words::event(EN),
        Source::Document => words::document(EN),
        Source::Reminders => words::reminders(EN),
        Source::Water => words::water(EN),
        Source::Medicines => words::medicines(EN),
        Source::Payments => words::payments(EN),
        Source::Birthdays => words::birthdays(EN),
        Source::Events => words::events(EN),
        Source::Spending => words::spending(EN),
        Source::Sleep => words::sleep(EN),
        Source::Touch => words::touch(EN),
        Source::Memories => words::memories(EN),
    }
}

/// What a widget of one thing is called when that thing has no name of its own.
fn name(source: Source) -> String {
    match source {
        Source::Events => words::next_up(EN),
        Source::Birthdays => words::next_birthday(EN),
        source => label(source),
    }
}

fn size(value: Size) -> String {
    match value {
        Size::Small => words::small(EN),
        Size::Medium => words::medium(EN),
        Size::Large => words::large(EN),
    }
}

fn get(b: &mut Build<'_>, id: &str) -> Result<Saved, Refused> {
    b.run(&widgets::PLACED, &Args::new().ids("ids", &[id.to_owned()]))?
        .rows
        .into_iter()
        .find(|s| s.id == id)
        .ok_or_else(|| Refused(words::refused(EN)))
}

fn draw<T>(
    b: &mut Build<'_>,
    read: impl FnOnce(&Reader, &Clock<'_>) -> Result<T, ReadError>,
) -> Result<T, Refused> {
    let zone = b
        .door
        .time_zone()
        .or_else(|| centraid_vault::time::FireZone::named("UTC").ok())
        .ok_or_else(|| Refused(words::refused(EN)))?;
    let hidden = super::calendar::hidden_calendars(b.door)
        .into_iter()
        .collect::<Vec<_>>();
    let clock = Clock {
        zone: &zone,
        now: b.door.now_ms(),
        twelve: matches!(b.door.hour_cycle(), crate::kit::civil::HourCycle::H12),
        hidden: &hidden,
    };
    for read in widgets::dependencies() {
        b.read(read);
    }
    read(b.reader()?, &clock).map_err(Refused::unread)
}

fn on_wallpaper(card: &Widget) -> wire::RoomBlock {
    blocks::block(wire::room_block::Kind::WidgetPreview(device::preview(card)))
}

fn tile(b: &mut Build<'_>, id: &str, page: String, card: &Widget) -> wire::RoomWidgetTile {
    wire::RoomWidgetTile {
        selector_id: b.sel.on(id, Handler::Open(page)),
        card: Some(device::preview(card)),
    }
}

fn gallery(tiles: Vec<wire::RoomWidgetTile>) -> wire::RoomBlock {
    blocks::block(wire::room_block::Kind::WidgetGallery(
        wire::RoomWidgetGallery { tiles },
    ))
}

/// The page that makes this widget.
fn start(recipe: &Recipe) -> String {
    match (recipe.layout, &recipe.parts[0]) {
        (
            Layout::Single,
            Part {
                item_id: Some(id), ..
            },
        ) => format!("{ROOT}/new/{id}"),
        (Layout::Single, part) => format!("{ROOT}/start/{}", code(part.source)),
        (layout, _) => format!("{ROOT}/start/{}", code(layout)),
    }
}

fn same_subject(a: &Recipe, b: &Recipe) -> bool {
    a.layout == b.layout
        && (a.layout != Layout::Single
            || (a.parts[0].source == b.parts[0].source && a.parts[0].item_id == b.parts[0].item_id))
}

#[derive(Default)]
struct Yours {
    loaded: usize,
}

impl Yours {
    fn content(&mut self, b: &mut Build<'_>) -> Result<Vec<wire::RoomBlock>, Refused> {
        let page = b.reload(&widgets::SAVED, &Args::new(), self.loaded)?;
        self.loaded = page.rows.len();
        let more = page.next.is_some();
        let (trash, yours): (Vec<_>, Vec<_>) = page.rows.into_iter().partition(|s| s.deleted);
        let (cards, ready) = draw(b, |reader, clock| {
            Ok((
                widgets::render(reader, clock, &yours)?,
                widgets::ready(reader, clock)?,
            ))
        })?;
        let mut body = vec![blocks::quiet(&words::intro(EN))];
        if !yours.is_empty() || more {
            let tiles = yours
                .iter()
                .zip(&cards)
                .map(|(saved, card)| {
                    let id = &saved.id;
                    tile(
                        b,
                        &format!("widget/{id}"),
                        format!("{ROOT}/edit/{id}"),
                        card,
                    )
                })
                .collect();
            let mut section = blocks::section(&mut b.sel, "yours", &words::yours(EN));
            section = section.block(gallery(tiles));
            if more {
                section = section.block(
                    blocks::row(
                        &mut b.sel,
                        "yours/more",
                        &words::more(EN),
                        Handler::Tag("more".into()),
                    )
                    .into_block(),
                );
            }
            body.push(section.into_block());
        }
        let tiles = ready
            .iter()
            .filter(|(recipe, _)| !yours.iter().any(|s| same_subject(&s.recipe, recipe)))
            .map(|(recipe, card)| {
                let page = start(recipe);
                let id = page.trim_start_matches(ROOT).trim_start_matches('/');
                tile(b, &format!("ready/{id}"), page.clone(), card)
            })
            .collect::<Vec<_>>();
        if !tiles.is_empty() {
            body.push(
                blocks::section(&mut b.sel, "ready", &words::ready(EN))
                    .block(gallery(tiles))
                    .into_block(),
            );
        }
        if !trash.is_empty() {
            let rows = trash
                .iter()
                .map(|saved| {
                    let restore = Act::new("entity.restore", serde_json::json!({"ids":[saved.id]}));
                    blocks::row(
                        &mut b.sel,
                        &format!("restore/{}", saved.id),
                        &saved.title,
                        Handler::Act(restore),
                    )
                    .meta(&words::restore(EN))
                    .into_block()
                })
                .collect::<Vec<_>>();
            body.push(
                blocks::section(&mut b.sel, "trash", &words::trash(EN))
                    .blocks(rows)
                    .into_block(),
            );
        }
        body.push(blocks::footnote(&words::privacy(EN)));
        Ok(body)
    }
}

impl RoomScreen for Yours {
    fn key(&self) -> String {
        ROOT.into()
    }
    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let mut make = blocks::action(
            &mut b.sel,
            "make",
            &words::make(EN),
            "Plus",
            Handler::Open(MAKE.into()),
        );
        make.primary = true;
        let frame = room(wire::RoomKind::PushedPage, ROOT)
            .title(&settings::settings_widgets(EN))
            .back_from(b, &settings::settings_title(EN))
            .foot(make);
        match self.content(b) {
            Ok(content) => frame.ready(content),
            Err(error) => frame.failed(&mut b.sel, &error.0, &words::retry(EN)),
        }
        .build()
    }
    fn on(&mut self, _: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag == "more" {
            self.loaded = self.loaded.saturating_add(widgets::SAVED.decl.bound);
        }
        Outcome::default()
    }
}

fn pin(
    e: &Event<'_>,
    id: &str,
    size: Size,
    card: &wire::MemberWidgetCard,
) -> wire::shell_effect::Kind {
    wire::shell_effect::Kind::PinWidget(Box::new(wire::PinMemberWidget {
        owner_vault_id: e.door.vault_id(),
        id: id.to_owned(),
        card: Some(wire::MemberWidgetCard {
            size: device::size(size).into(),
            ..card.clone()
        }),
    }))
}

/// How to put a saved widget on the Home Screen, where the phone will not do it when asked.
struct Placement(String);

impl RoomScreen for Placement {
    fn key(&self) -> String {
        format!("{PLACE}/{}", self.0)
    }
    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let page = room(wire::RoomKind::Sheet, &self.key())
            .title(&words::place(EN))
            .verb(
                &mut b.sel,
                &words::done(EN),
                true,
                Handler::Tag("done".into()),
            );
        let drawn = get(b, &self.0).and_then(|saved| {
            let one = std::slice::from_ref(&saved);
            let cards = draw(b, |reader, clock| widgets::render(reader, clock, one))?;
            Ok((widgets::display_title(&saved), cards))
        });
        let (title, cards) = match drawn {
            Ok(drawn) => drawn,
            Err(err) => return page.failed(&mut b.sel, &err.0, &words::retry(EN)).build(),
        };
        let pick = fill(&words::sized(EN), &[("name", &title)]);
        let (steps, more) = if b.door.platform() == "android" {
            (
                [
                    (words::hold(EN), words::hold_meta_android(EN)),
                    (words::android2(EN), words::android2_meta(EN)),
                    (words::android3(EN), pick),
                ],
                words::android_more(EN),
            )
        } else {
            (
                [
                    (words::hold(EN), words::hold_meta(EN)),
                    (words::iphone2(EN), words::iphone2_meta(EN)),
                    (words::iphone3(EN), pick),
                ],
                words::iphone_more(EN),
            )
        };
        let mut body = cards.iter().map(on_wallpaper).collect::<Vec<_>>();
        for (index, (step, meta)) in (1..).zip(steps) {
            body.push(
                blocks::still_row(&mut b.sel, &format!("step/{index}"), &step)
                    .meta(&meta)
                    .mark(blocks::initials_mark(&index.to_string(), "graphite", true))
                    .into_block(),
            );
        }
        body.push(blocks::footnote(&more));
        page.ready(body).build()
    }
    fn on(&mut self, _: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag == "done" {
            return Outcome::pop();
        }
        Outcome::default()
    }
}
