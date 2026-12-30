use super::{
    Args, Build, EN, Event, Handler, Input, Layout, MAKE, Outcome, Part, ROOT, RoomScreen, Source,
    blocks, code, label, name, room, source, widgets, wire, words,
};
use centraid_domain::read::Read;
use centraid_vault::commands::widget::MY_DAY;

const HUE: &str = "graphite";

/// One thing the vault holds, or one of its kinds. `pick/…` answers the page under it with a part;
/// `from/…` opens the page that makes a widget of what is chosen.
pub(super) struct Picker {
    key: String,
    makes: bool,
    kind: Option<Source>,
    loaded: usize,
}

impl Picker {
    pub fn new(key: &str) -> Self {
        let suffix = key.strip_prefix("settings/widgets/").unwrap_or_default();
        let (action, kind) = suffix.split_once('/').unwrap_or_default();
        Self {
            key: key.into(),
            makes: action == "from",
            kind: source(kind),
            loaded: 0,
        }
    }

    fn choose(&self, part: &Part) -> Handler {
        match &part.item_id {
            Some(id) if self.makes => Handler::Tag(format!("make/{id}")),
            _ => Handler::Tag(format!("choose/{}", serde_json::json!(part))),
        }
    }
}

fn icon(source: Source) -> &'static str {
    match source {
        Source::List | Source::Filter | Source::Reminders => "ListChecks",
        Source::Events | Source::Event => "Calendar",
        Source::Note | Source::Document => "FileText",
        Source::Person | Source::Birthdays => "Gift",
        Source::Album | Source::Photo | Source::Memories => "Image",
        Source::Goal => "Flag",
        Source::Payments | Source::Spending => "Coin",
        Source::Water => "Glass",
        Source::Medicines => "Pill",
        Source::Sleep => "Moon",
        Source::Touch => "Phone",
    }
}

impl RoomScreen for Picker {
    fn key(&self) -> String {
        self.key.clone()
    }
    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let kind = if self.makes {
            wire::RoomKind::PushedPage
        } else {
            wire::RoomKind::Sheet
        };
        let mut page = room(kind, &self.key).back(&mut b.sel, &words::cancel(EN));
        let Some((src, kind)) = self.kind.and_then(|src| Some((src, src.kind()?))) else {
            page = page.title(&words::pick_part(EN));
            let held = [
                Source::List,
                Source::Filter,
                Source::Note,
                Source::Person,
                Source::Goal,
                Source::Event,
                Source::Spending,
                Source::Sleep,
                Source::Touch,
            ];
            let rows = MY_DAY
                .into_iter()
                .chain(held)
                .map(|src| {
                    let handler = src.kind().map_or_else(
                        || self.choose(&Part::new(src, None)),
                        |kind| Handler::Tag(format!("kind/{}", kind.as_str())),
                    );
                    blocks::row(
                        &mut b.sel,
                        &format!("part/{}", code(src)),
                        &label(src),
                        handler,
                    )
                    .mark(blocks::glyph_mark(icon(src), HUE))
                    .chevron()
                    .into_block()
                })
                .collect();
            return page.ready(rows).build();
        };
        page = page.title(&label(src));
        let (read, args): (&Read<widgets::Choice>, Args) = if src == Source::Event {
            (&widgets::DATES, Args::new().day("day", b.door.today()))
        } else {
            (&widgets::CHOICES, Args::new().text("source", kind.as_str()))
        };
        let items = match b.reload(read, &args, self.loaded) {
            Ok(items) => items,
            Err(err) => return page.failed(&mut b.sel, &err.0, &words::retry(EN)).build(),
        };
        self.loaded = items.rows.len();
        let mut rows = Vec::new();
        for item in items.rows {
            let title = if item.title.is_empty() {
                words::unknown(EN)
            } else {
                item.title
            };
            let key = format!("choose/{}", item.id);
            let choose = self.choose(&Part::new(src, Some(item.id)));
            rows.push(blocks::row(&mut b.sel, &key, &title, choose).into_block());
        }
        if items.next.is_some() {
            rows.push(
                blocks::row(
                    &mut b.sel,
                    "more",
                    &words::more(EN),
                    Handler::Tag("more".into()),
                )
                .into_block(),
            );
        }
        if rows.is_empty() {
            rows.push(blocks::footnote(&words::nothing(EN)));
        }
        page.ready(rows).build()
    }
    fn on(&mut self, _: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if let Some(part) = tag.strip_prefix("choose/") {
            return Outcome::answer(part);
        }
        if let Some(id) = tag.strip_prefix("make/") {
            return Outcome::swap(&format!("{ROOT}/new/{id}"));
        }
        if let Some(kind) = tag.strip_prefix("kind/") {
            self.kind = source(kind);
        }
        if tag == "more" {
            self.loaded = self.loaded.saturating_add(1);
        }
        Outcome::default()
    }
}

/// Every kind of widget there is.
pub(super) struct Make;

impl RoomScreen for Make {
    fn key(&self) -> String {
        MAKE.into()
    }
    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let one = [
            Source::Events,
            Source::Event,
            Source::List,
            Source::Reminders,
            Source::Filter,
            Source::Medicines,
            Source::Water,
            Source::Sleep,
            Source::Birthdays,
            Source::Person,
            Source::Touch,
            Source::Note,
            Source::Document,
            Source::Album,
            Source::Memories,
            Source::Goal,
            Source::Spending,
        ]
        .map(|src| {
            let page = src.kind().map_or_else(
                || format!("{ROOT}/start/{}", code(src)),
                |kind| format!("{ROOT}/from/{}", kind.as_str()),
            );
            blocks::row(
                &mut b.sel,
                &format!("one/{}", code(src)),
                &name(src),
                Handler::Open(page),
            )
            .mark(blocks::glyph_mark(icon(src), HUE))
            .chevron()
            .into_block()
        });
        let several = [
            (Layout::MyDay, words::my_day(EN), words::my_day_hint(EN)),
            (Layout::Week, words::week(EN), words::week_hint(EN)),
            (Layout::Mix, words::mix(EN), words::mix_hint(EN)),
        ]
        .map(|(layout, title, hint)| {
            let layout = code(layout);
            blocks::row(
                &mut b.sel,
                &format!("several/{layout}"),
                &title,
                Handler::Open(format!("{ROOT}/start/{layout}")),
            )
            .meta(&hint)
            .chevron()
            .into_block()
        });
        let body = vec![
            blocks::section(&mut b.sel, "one", &words::one_thing(EN))
                .blocks(one)
                .into_block(),
            blocks::section(&mut b.sel, "several", &words::several(EN))
                .blocks(several)
                .into_block(),
        ];
        room(wire::RoomKind::PushedPage, MAKE)
            .title(&words::make(EN))
            .back_from(b, &crate::strings::settings::settings_widgets(EN))
            .ready(body)
            .build()
    }
    fn on(&mut self, _: &mut Event<'_>, _: &str, _: &Input) -> Outcome {
        Outcome::default()
    }
}
