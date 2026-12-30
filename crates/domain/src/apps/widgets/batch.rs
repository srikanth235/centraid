use super::{
    Clock, draw,
    facts::{Fact, NEAR_SLOTS},
    schedule::{self, Times},
};
use crate::{
    civil::{civil_minute, day_start, shift_day},
    glance::instant_ms,
    read::Args,
};
use centraid_vault::{
    clock::format_iso_ms,
    commands::widget::{Layout, Order, Part, Recipe, Source},
    time::zone::{parse_wall_iso, wall_epoch},
};

const SLOTS: [&str; 6] = ["slot0", "slot1", "slot2", "slot3", "slot4", "slot5"];
const YEARS_BACK: i64 = 30;
const DAY_MS: i64 = 86_400_000;

/// Recipes that one read of the vault can draw.
pub(super) struct Batch<'a>(pub Vec<&'a Recipe>);

const fn sort(part: &Part) -> &'static str {
    match (part.order, part.source) {
        (Some(Order::Name), _) => "name",
        (Some(Order::Priority), _) => "priority",
        (Some(Order::Date), _) | (None, Source::Reminders) => "date",
        (None, _) => "",
    }
}

fn unique<T: PartialEq>(values: impl Iterator<Item = T>) -> Vec<T> {
    values.fold(Vec::new(), |mut held, value| {
        if !held.contains(&value) {
            held.push(value);
        }
        held
    })
}

impl<'a> Batch<'a> {
    pub fn split(recipes: impl Iterator<Item = &'a Recipe>) -> Vec<Self> {
        let mut batches = Vec::<Self>::new();
        for recipe in recipes {
            if let Some(last) = batches.last_mut() {
                last.0.push(recipe);
                if last.fits() {
                    continue;
                }
                last.0.pop();
            }
            batches.push(Self(vec![recipe]));
        }
        batches
    }

    fn parts(&self) -> impl Iterator<Item = &'a Part> + '_ {
        self.0
            .iter()
            .flat_map(|recipe| &recipe.parts)
            .filter(|part| !part.off)
    }

    fn has(&self, source: Source) -> bool {
        self.parts().any(|part| part.source == source)
    }

    fn items(&self) -> Vec<&'a str> {
        unique(self.parts().flat_map(|part| {
            let list = part.countdown.as_ref().and_then(|c| c.list_id.as_deref());
            part.item_id.as_deref().into_iter().chain(list)
        }))
    }

    fn lists(&self) -> Vec<(&'a str, &'static str)> {
        let own = self
            .parts()
            .filter(|part| part.source == Source::List)
            .filter_map(|part| Some((part.item_id.as_deref()?, sort(part))));
        let left = self
            .parts()
            .filter_map(|part| Some((part.countdown.as_ref()?.list_id.as_deref()?, "")));
        unique(own.chain(left))
    }

    fn filters(&self) -> Vec<(&'a str, &'static str)> {
        unique(
            self.parts()
                .filter(|part| part.source == Source::Filter)
                .filter_map(|part| Some((part.item_id.as_deref()?, sort(part)))),
        )
    }

    fn reminders(&self) -> Vec<&'static str> {
        unique(
            self.parts()
                .filter(|part| part.source == Source::Reminders)
                .map(sort),
        )
    }

    fn fits(&self) -> bool {
        self.items().len() <= SLOTS.len()
            && self.lists().len() <= 1
            && self.filters().len() <= 1
            && self.reminders().len() <= 1
    }

    pub fn args(&self, clock: &Clock<'_>) -> Option<Args> {
        let day = clock.day();
        let tomorrow = shift_day(&day, 1)?;
        let week = shift_day(&day, 8)?;
        let month = shift_day(&day, 31)?;
        let start = |date: &str| day_start(clock.zone, date);
        let on = |source| i64::from(self.has(source));
        let ahead = if self.0.iter().any(|r| r.layout == Layout::Week) {
            7
        } else {
            2
        };
        let (list, list_order) = self.lists().first().copied().unwrap_or_default();
        let (filter, filter_order) = self.filters().first().copied().unwrap_or_default();
        let next_birthday = self.0.iter().any(|recipe| {
            recipe.layout == Layout::Single && recipe.parts[0].source == Source::Birthdays
        });
        let mut args = Args::new()
            .day("day", &day)
            .day("today", &day)
            .day("tomorrow", &tomorrow)
            .day("until", shift_day(&day, ahead)?)
            .day("week_day", &week)
            .day("month_day", &month)
            .text("start", start(&day)?)
            .text("end", start(&tomorrow)?)
            .text("week_end", start(&week)?)
            .text("month_end", start(&month)?)
            .int("start_ms", instant_ms(&day, clock.zone).ok()?)
            .int("end_ms", instant_ms(&tomorrow, clock.zone).ok()?)
            .int("now", clock.now)
            .text("now_utc", format_iso_ms(clock.now))
            .text(
                "now_text",
                civil_minute(clock.zone.zoned_parts(clock.now)),
            )
            .text("years", years_back(&day)?)
            .int("epoch_day", wall_epoch(parse_wall_iso(&day)?) / DAY_MS)
            .int("offset", i64::from(clock.zone.offset_minutes(clock.now)))
            .int(
                "amounts",
                i64::from(self.0.iter().any(|recipe| recipe.show_amounts)),
            )
            .int("water", on(Source::Water))
            .int("medicines", on(Source::Medicines))
            .int("events", on(Source::Events))
            .int("birthdays", on(Source::Birthdays))
            .int("next_birthday", i64::from(next_birthday))
            .int("payments", on(Source::Payments))
            .int("spending", on(Source::Spending))
            .int("sleep", on(Source::Sleep))
            .int("touch", on(Source::Touch))
            .int("memories", on(Source::Memories))
            .int("reminders", on(Source::Reminders))
            .text("list", list)
            .text("list_order", list_order)
            .text("filter", filter)
            .text("filter_order", filter_order)
            .text(
                "reminder_order",
                self.reminders().first().copied().unwrap_or_default(),
            )
            .ids("hidden", clock.hidden);
        let items = self.items();
        for (index, slot) in SLOTS.into_iter().enumerate() {
            args = args.text(slot, items.get(index).copied().unwrap_or_default());
        }
        Some(args)
    }

    pub fn near(&self, clock: &Clock<'_>, facts: &[Fact]) -> Option<Args> {
        let mut times = Times::new(clock)?;
        let events = if self
            .0
            .iter()
            .any(|r| r.layout == Layout::MyDay || r.layout == Layout::Single)
            && self.has(Source::Events)
        {
            schedule::events(&mut times, facts, 2).unwrap_or_default()
        } else {
            Vec::new()
        };
        let ids = unique(
            events
                .iter()
                .filter(|event| !event.all_day && event.end > clock.now)
                .map(|event| event.id.as_str()),
        );
        let person = draw::overdue(&times, facts).map(|(contact, _)| contact.id.as_str());
        if ids.is_empty() && person.is_none() {
            return None;
        }
        let mut args = Args::new().text("person", person.unwrap_or_default());
        for (index, slot) in NEAR_SLOTS.into_iter().enumerate() {
            args = args.text(slot, ids.get(index).copied().unwrap_or_default());
        }
        Some(args)
    }
}

/// Five digits a year: how many days back this date fell in each of the last thirty years, and
/// nothing for a year without it.
fn years_back(day: &str) -> Option<String> {
    let year = day.get(..4)?.parse::<i64>().ok()?;
    let rest = day.get(4..)?;
    let today = wall_epoch(parse_wall_iso(day)?);
    let mut text = String::new();
    for back in 1..=YEARS_BACK {
        let days = parse_wall_iso(&format!("{:04}{rest}", year - back))
            .map_or(0, |then| (today - wall_epoch(then)) / DAY_MS);
        text.push_str(&format!("{days:05}"));
    }
    Some(text)
}
