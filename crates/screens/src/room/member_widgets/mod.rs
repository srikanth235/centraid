use super::{
    blocks,
    door::Refused,
    frame::room,
    screen::{Build, Event, Input, Outcome, Registry, RoomScreen},
    selector::{Act, Handler},
};
use crate::strings::{Locale, settings, widgets as words};
use centraid_api_proto::core_v1 as wire;
use centraid_core::device::member_widgets as device;
use centraid_domain::{
    apps::widgets::{self, Clock, Saved},
    read::Args,
};
use centraid_vault::commands::widget::{Layout, Part, Recipe, Size, Source};

mod editor;
mod picker;

const EN: Locale = Locale::En;
pub(super) const ROOT: &str = "settings/widgets";
const PLACE: &str = "settings/widgets/place";

pub(super) fn registry() -> Registry {
    Registry::new()
        .exact(ROOT, || Box::new(Yours::default()))
        .with(Box::new(|key| {
            let suffix = key.strip_prefix("settings/widgets/")?;
            let (action, arg) = suffix.split_once('/').unwrap_or((suffix, ""));
            match action {
                "place" => Some(Box::new(Placement(arg.into()))),
                "new" | "start" | "edit" => Some(Box::new(editor::Editor::new(key))),
                "pick" => Some(Box::new(picker::Picker::new(arg))),
                _ => None,
            }
        }))
}

fn source(kind: &str) -> Option<Source> {
    Some(match kind {
        "task_list" => Source::List,
        "task_filter" => Source::Filter,
        "note" => Source::Note,
        "person" => Source::Person,
        "goal" => Source::Goal,
        "album" => Source::Album,
        _ => return None,
    })
}

fn label(source: Source) -> String {
    match source {
        Source::List => words::list(EN),
        Source::Filter => words::filter(EN),
        Source::Note => words::note(EN),
        Source::Person => words::person(EN),
        Source::Goal => words::goal(EN),
        Source::Album => words::album(EN),
        Source::Reminders => words::reminders(EN),
        Source::Water => words::water(EN),
        Source::Medicines => words::medicines(EN),
        Source::Payments => words::payments(EN),
        Source::Birthdays => words::birthdays(EN),
        Source::Events => words::events(EN),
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

fn preview(
    b: &mut Build<'_>,
    saved: &Saved,
) -> Result<(wire::RoomBlock, Vec<widgets::Choice>), Refused> {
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
    b.read(widgets::dependencies());
    let (view, names) = widgets::preview(b.reader()?, &clock, saved).map_err(Refused::unread)?;
    Ok((
        blocks::block(wire::room_block::Kind::WidgetPreview(device::preview(
            &view,
        ))),
        names,
    ))
}

#[derive(Default)]
struct Yours {
    loaded: usize,
}

impl Yours {
    fn content(&mut self, b: &mut Build<'_>) -> Result<Vec<wire::RoomBlock>, Refused> {
        let mut yours = Vec::new();
        let mut trash = Vec::new();
        let mut morning = false;
        let page = b.reload(&widgets::SAVED, &Args::new(), self.loaded.max(50))?;
        for saved in page.rows {
            let id = &saved.id;
            if saved.deleted {
                trash.push(
                    blocks::row(
                        &mut b.sel,
                        &format!("restore/{id}"),
                        &saved.title,
                        Handler::Act(Act::new("entity.restore", serde_json::json!({"ids":[id]}))),
                    )
                    .meta(&words::restore(EN))
                    .into_block(),
                );
                continue;
            }
            let recipe = &saved.recipe;
            morning |= recipe.layout == Layout::Morning;
            let detail = match recipe.layout {
                Layout::Single => match recipe.parts[0].source {
                    Source::List => words::one_list(EN),
                    Source::Filter => words::one_filter(EN),
                    Source::Note => words::one_note(EN),
                    Source::Goal => words::one_goal(EN),
                    Source::Album => words::one_album(EN),
                    Source::Person => words::one_person(EN),
                    Source::Water if recipe.parts[0].button.is_some() => words::glass_hint(EN),
                    source => label(source),
                },
                _ => words::parts(
                    EN,
                    recipe.parts.iter().filter(|part| !part.off).count() as u64,
                ),
            };
            let menu =
                super::item_menu::ItemMenu::new(&mut b.sel, &format!("widget/{id}/menu"), id)
                    .own(
                        "place",
                        &words::place(EN),
                        "Plus",
                        Handler::Open(format!("{PLACE}/{id}")),
                    )
                    .trash(super::item_menu::to_trash(id, false))
                    .build();
            yours.push(
                blocks::row(
                    &mut b.sel,
                    &format!("widget/{id}"),
                    &saved.title,
                    Handler::Open(format!("{ROOT}/edit/{id}")),
                )
                .meta(&format!("{} · {detail}", size(recipe.size)))
                .menu(menu)
                .into_block(),
            );
        }
        if page.next.is_some() {
            if !morning {
                morning = b.run(&widgets::HAS_MORNING, &Args::new())?.rows.first() == Some(&true);
            }
            yours.push(
                blocks::row(
                    &mut b.sel,
                    "yours/more",
                    &words::more(EN),
                    Handler::Tag("more".into()),
                )
                .into_block(),
            );
        }
        let mut body = Vec::new();
        if !yours.is_empty() {
            body.push(
                blocks::section(&mut b.sel, "yours", &words::yours(EN))
                    .blocks(yours)
                    .into_block(),
            );
        }
        let mut starters = Vec::new();
        for (code, title, detail) in [
            ("morning", words::morning(EN), words::morning_hint(EN)),
            ("week", words::week(EN), words::week_hint(EN)),
            ("evening", words::evening(EN), words::evening_hint(EN)),
            ("mix", words::mix(EN), words::mix_hint(EN)),
        ] {
            if code == "morning" && morning {
                continue;
            }
            starters.push(
                blocks::row(
                    &mut b.sel,
                    &format!("start/{code}"),
                    &title,
                    Handler::Open(format!("{ROOT}/start/{code}")),
                )
                .meta(&detail)
                .chevron()
                .into_block(),
            );
        }
        body.push(
            blocks::section(&mut b.sel, "start", &words::start(EN))
                .blocks(starters)
                .into_block(),
        );
        body.push(blocks::footnote(&words::empty(EN)));
        body.push(
            blocks::row(
                &mut b.sel,
                "how",
                &words::how(EN),
                Handler::Open(PLACE.into()),
            )
            .chevron()
            .into_block(),
        );
        if !trash.is_empty() {
            body.push(
                blocks::section(&mut b.sel, "trash", &words::trash(EN))
                    .blocks(trash)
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
        let frame = room(wire::RoomKind::PushedPage, ROOT)
            .title(&settings::settings_widgets(EN))
            .back_from(b, &settings::settings_title(EN));
        match self.content(b) {
            Ok(content) => frame.ready(content),
            Err(error) => frame.failed(&mut b.sel, &error.0, &words::retry(EN)),
        }
        .build()
    }
    fn on(&mut self, _: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag == "more" {
            self.loaded = self.loaded.max(50).saturating_add(50);
        }
        Outcome::default()
    }
}

struct Placement(String);

impl RoomScreen for Placement {
    fn key(&self) -> String {
        if self.0.is_empty() {
            PLACE.into()
        } else {
            format!("{PLACE}/{}", self.0)
        }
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
        let android = b.door.platform() == "android";
        let mut body = Vec::new();
        if !self.0.is_empty() {
            match get(b, &self.0).and_then(|saved| preview(b, &saved)) {
                Ok((block, _)) => body.push(block),
                Err(err) => return page.failed(&mut b.sel, &err.0, &words::retry(EN)).build(),
            }
            if b.door.can_pin_widget() {
                body.push(
                    blocks::row(
                        &mut b.sel,
                        "place/pin",
                        &words::pin(EN),
                        Handler::Tag("pin".into()),
                    )
                    .mark(blocks::glyph_mark("Plus", "graphite"))
                    .into_block(),
                );
            }
        }
        let steps = if android {
            [words::iphone1(EN), words::android2(EN), words::android3(EN)]
        } else {
            [words::iphone1(EN), words::iphone2(EN), words::iphone3(EN)]
        };
        for (index, text) in steps.iter().enumerate() {
            body.push(blocks::line(&format!("{}. {text}", index + 1), None));
        }
        body.push(blocks::footnote(&if android {
            words::android4(EN)
        } else {
            words::iphone3meta(EN)
        }));
        page.ready(body).build()
    }
    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag == "done" {
            return Outcome::pop();
        }
        if tag == "pin" && e.door.can_pin_widget() {
            let Ok(data) = e.door.reader().and_then(|reader| {
                reader
                    .run(
                        &widgets::PLACED,
                        &Args::new().ids("ids", std::slice::from_ref(&self.0)),
                    )
                    .map_err(Refused::unread)
            }) else {
                return Outcome::refuse(&words::refused(EN));
            };
            let Some(saved) = data.rows.first() else {
                return Outcome::refuse(&words::refused(EN));
            };
            return Outcome::effect(
                "pinned",
                wire::shell_effect::Kind::PinWidget(wire::PinMemberWidget {
                    owner_vault_id: e.door.vault_id(),
                    id: self.0.clone(),
                    size: device::size(saved.recipe.size).into(),
                }),
            );
        }
        Outcome::default()
    }
}
