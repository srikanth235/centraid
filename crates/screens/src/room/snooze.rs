//! SNOOZE. The one sheet that moves an alert, whatever it is an alert of: the three choices the
//! alert itself carries and the others usually wanted, each with the moment it gives; a day and time
//! of the member's own; and which three the alert carries on this phone.

use centraid_api_proto::core_v1 as wire;
use centraid_core::notify::snooze::{self, Choice, Choices};
use centraid_domain::apps::entity;
use centraid_domain::apps::money::repeats;
use centraid_domain::read::Args;
use centraid_vault::clock::format_iso_ms;
use centraid_vault::time::FireZone;
use centraid_vault::time::recurrence::parse_instant_ms;
use serde_json::json;

use super::blocks;
use super::door::Door;
use super::form::{self, Explicit, Save, When};
use super::frame::room;
use super::screen::{Build, Event, Input, Nav, Outcome, Registry, RoomScreen};
use super::selector::{Act, Handler};
use crate::kit::civil;
use crate::strings::{Locale, fill, shared, snooze as words};

const EN: Locale = Locale::En;
const PREFIX: &str = "snooze/";
const LOCKER: &str = "locker/snooze/";
const MOMENT: &str = "until";
const SLOTS: [&str; 3] = ["choice-1", "choice-2", "choice-3"];
/// Offered beside the three the member put on the alert.
const USUAL: [Choice; 3] = [Choice::Evening, Choice::Tomorrow, Choice::NextWeek];

/// The sheet for an item's alert: the named reminder's, or the one that rang last or rings next.
#[must_use]
pub fn route(item: &str, reminder: Option<&str>) -> String {
    key(PREFIX, item, reminder)
}

/// The same sheet for a Locker item, which closes when Locker locks.
#[must_use]
pub fn locker_route(item: &str, reminder: &str) -> String {
    key(LOCKER, item, Some(reminder))
}

fn key(prefix: &str, item: &str, reminder: Option<&str>) -> String {
    reminder.map_or_else(
        || format!("{prefix}{item}"),
        |reminder| format!("{prefix}{item}/{reminder}"),
    )
}

pub fn registry() -> Registry {
    Registry::new().with(Box::new(|key| {
        let (rest, locker) = match key.strip_prefix(LOCKER) {
            Some(rest) => (rest, true),
            None => (key.strip_prefix(PREFIX)?, false),
        };
        let (item, reminder) = rest
            .split_once('/')
            .map_or((rest, None), |(item, reminder)| (item, Some(reminder)));
        (!item.is_empty()).then(|| -> Box<dyn RoomScreen> {
            Box::new(SnoozeSheet {
                item: item.to_owned(),
                reminder: reminder.map(str::to_owned),
                locker,
                picked: None,
            })
        })
    }))
}

fn zone(door: &dyn Door) -> Option<FireZone> {
    door.time_zone().or_else(|| FireZone::named("Etc/UTC").ok())
}

/// A moment beside a choice: the time alone today, the weekday within a week, else the date.
#[must_use]
pub(super) fn at(door: &dyn Door, instant: &str) -> String {
    let Some(local) = door.wall_time(instant) else {
        return instant.to_owned();
    };
    let (day, today, time) = (
        local.get(..10).unwrap_or(&local),
        door.today(),
        door.clock_at(&local),
    );
    let days = civil::epoch_day_of(day).zip(civil::epoch_day_of(&today));
    match days.map(|(day, today)| day - today) {
        Some(0) => time,
        Some(1..=6) => fill(
            &words::day_time(EN),
            &[("day", &civil::weekday_short(EN, day)), ("time", &time)],
        ),
        _ => fill(
            &words::date_at_time(EN),
            &[
                ("date", &civil::calendar_date(EN, day, &today)),
                ("time", &time),
            ],
        ),
    }
}

/// A choice by its length alone, as the three rows name it: "10 minutes", "Tomorrow morning".
fn named(choice: Choice) -> String {
    match choice {
        Choice::Minutes(minutes) if minutes % 60 == 0 => words::hours(EN, u64::from(minutes / 60)),
        Choice::Minutes(minutes) => words::minutes(EN, u64::from(minutes)),
        Choice::Evening => words::this_evening(EN),
        Choice::Tomorrow => words::tomorrow_morning(EN),
        Choice::NextWeek => words::next_week(EN),
    }
}

/// A choice as a key that acts: "In 10 minutes", "Tomorrow morning".
#[must_use]
pub fn offered(choice: Choice) -> String {
    match choice {
        Choice::Minutes(_) => fill(&words::in_a_while(EN), &[("time", &named(choice))]),
        _ => named(choice),
    }
}

struct SnoozeSheet {
    item: String,
    reminder: Option<String>,
    locker: bool,
    picked: Option<String>,
}

impl SnoozeSheet {
    fn choices(door: &dyn Door) -> Choices {
        Choices::read(door.device_get(snooze::KEY).as_deref())
    }

    /// The member's three and the usual ones, soonest first, one row a moment.
    fn offers(door: &dyn Door) -> Vec<(i64, Choice)> {
        let (now, Some(zone)) = (door.now_ms(), zone(door)) else {
            return Vec::new();
        };
        let today = door.today();
        let mine = Self::choices(door).all();
        let mut offers: Vec<(i64, Choice)> = Vec::new();
        for choice in mine.into_iter().chain(USUAL) {
            let Some(until) = choice.until(now, &zone) else {
                continue;
            };
            let passed = choice == Choice::Evening
                && !mine.contains(&choice)
                && door
                    .wall_time(&format_iso_ms(until))
                    .is_none_or(|wall| !wall.starts_with(&today));
            if !passed && offers.iter().all(|(at, _)| *at != until) {
                offers.push((until, choice));
            }
        }
        offers.sort_by_key(|(until, _)| *until);
        offers
    }

    fn label(door: &dyn Door, choice: Choice, until: i64) -> String {
        let tomorrow = choice == Choice::Evening
            && door
                .wall_time(&format_iso_ms(until))
                .is_some_and(|wall| !wall.starts_with(&door.today()));
        if tomorrow {
            words::tomorrow_evening(EN)
        } else {
            offered(choice)
        }
    }

    fn go(&self, e: &Event<'_>, until: i64) -> Outcome {
        let until = format_iso_ms(until);
        let mut input = json!({ "entity_id": self.item, "until": until });
        if let Some(reminder) = &self.reminder {
            input["reminder_id"] = json!(reminder);
        }
        match e.door.act(&Act::new("alert.snooze", input)) {
            Ok(done) => Outcome {
                nav: Nav::Pop,
                ..Outcome::done(
                    &if self.locker {
                        fill(
                            &words::alert_snoozed_until(EN),
                            &[("when", &at(e.door, &until))],
                        )
                    } else {
                        done.sentence
                    },
                    done.undo,
                )
            },
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }

    /// What the alert is of, and what a snooze leaves as it is.
    fn named(&self, b: &mut Build<'_>) -> Result<(String, String), String> {
        let args = Args::new().text("id", &self.item);
        let item = b
            .run(&entity::META_BY_ID, &args)
            .map_err(|refused| refused.0)?
            .rows
            .into_iter()
            .next();
        if let Some(item) = item {
            let note = match item.kind.as_str() {
                "task" => words::moves_one(EN),
                "event" => words::moves_one_event(EN),
                _ => words::moves_one_date(EN),
            };
            return Ok((item.title, note));
        }
        b.run(&repeats::REPEAT_BY_ID, &args)
            .map_err(|refused| refused.0)?
            .rows
            .into_iter()
            .next()
            .map(|repeat| (repeat.term.payment.title, words::moves_one_payment(EN)))
            .ok_or_else(|| words::gone(EN))
    }

    fn picked_ms(&self, door: &dyn Door) -> Result<i64, String> {
        let wall = self.picked.as_deref().unwrap_or_default();
        let moment = door.resolve_wall_time(wall).map_err(|refused| refused.0)?;
        parse_instant_ms(&moment.instant)
            .filter(|until| *until > door.now_ms())
            .ok_or_else(|| words::later_than_now(EN))
    }

    fn own_moment(&self, b: &mut Build<'_>) -> wire::RoomBlock {
        let wall = self.picked.clone().unwrap_or_default();
        let read = self.picked_ms(b.door);
        let mut field = form::moment(
            &mut b.sel,
            b.door,
            MOMENT,
            &words::day_and_time(EN),
            When::DayTime(&wall),
        );
        if let Err(sentence) = &read {
            field = field.error(sentence);
        }
        let save = form::done(
            &mut b.sel,
            Explicit {
                save_label: &words::title(EN),
                save: Handler::Tag("own".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
                save_enabled: read.is_ok(),
                dirty: false,
                drafted: false,
            },
        );
        form::form(vec![field.build()], Vec::new(), Save::Explicit(save))
    }
}

impl RoomScreen for SnoozeSheet {
    fn key(&self) -> String {
        key(
            if self.locker { LOCKER } else { PREFIX },
            &self.item,
            self.reminder.as_deref(),
        )
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let mut page = room(wire::RoomKind::Sheet, &self.key()).title(&words::title(EN));
        if self.locker {
            page = page.secure();
        }
        let (title, note) = match self.named(b) {
            Ok(named) => named,
            Err(sentence) => {
                return page
                    .back(&mut b.sel, &shared::kit_dismiss(EN))
                    .failed(&mut b.sel, &sentence, &shared::kit_retry(EN))
                    .build();
            }
        };
        let mut rows: Vec<wire::RoomBlock> = Self::offers(b.door)
            .into_iter()
            .map(|(until, choice)| {
                blocks::row(
                    &mut b.sel,
                    &format!("snooze/{}", choice.id()),
                    &Self::label(b.door, choice, until),
                    Handler::Tag(format!("take:{}", choice.id())),
                )
                .trailing(&at(b.door, &format_iso_ms(until)), wire::RoomTone::Neutral)
                .into_block()
            })
            .collect();
        if self.picked.is_none() {
            rows.push(
                blocks::row(
                    &mut b.sel,
                    "snooze/pick",
                    &words::pick(EN),
                    Handler::Tag("pick".to_owned()),
                )
                .into_block(),
            );
        }
        let mut content = vec![
            blocks::prose(&title),
            blocks::section(&mut b.sel, "section/offers", "")
                .blocks(rows)
                .into_block(),
        ];
        if self.picked.is_some() {
            content.push(self.own_moment(b));
        } else {
            page = page.back(&mut b.sel, &shared::kit_dismiss(EN));
        }
        let choices = Self::choices(b.door).all();
        let labels = [
            words::first_choice(EN),
            words::second_choice(EN),
            words::third_choice(EN),
        ];
        let fields = SLOTS
            .iter()
            .zip(labels)
            .zip(choices)
            .map(|((slot, label), held)| {
                form::choice(
                    &mut b.sel,
                    slot,
                    &label,
                    wire::RoomChoiceStyle::Menu,
                    Choice::ALL
                        .into_iter()
                        .map(|each| blocks::option(&each.id(), &named(each), each == held))
                        .collect(),
                )
                .build()
            })
            .collect();
        content.push(
            blocks::section(&mut b.sel, "section/on-the-alert", &words::on_the_alert(EN))
                .blocks(vec![form::form(fields, Vec::new(), Save::None)])
                .into_block(),
        );
        content.push(blocks::footnote(&note));
        page.ready(content).build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(choice) = tag.strip_prefix("take:").and_then(Choice::of) {
            let until = zone(e.door).and_then(|zone| choice.until(e.door.now_ms(), &zone));
            return until.map_or_else(Outcome::default, |until| self.go(e, until));
        }
        match (tag, input) {
            ("pick", _) => {
                let first = zone(e.door)
                    .and_then(|zone| Choice::Tomorrow.until(e.door.now_ms(), &zone))
                    .and_then(|until| e.door.wall_time(&format_iso_ms(until)));
                self.picked = Some(first.unwrap_or_else(|| e.door.now_local()));
            }
            ("own", _) => {
                return match self.picked_ms(e.door) {
                    Ok(until) => self.go(e, until),
                    Err(sentence) => Outcome::refuse(&sentence),
                };
            }
            (MOMENT, Input::Moment(wall)) => self.picked = Some(wall.clone()),
            (slot, Input::Option(id)) => {
                let place = SLOTS.iter().position(|each| *each == slot);
                if let (Some(place), Some(choice)) = (place, Choice::of(id)) {
                    let kept = Self::choices(e.door).with(place, choice).stored();
                    if let Err(refused) = e.door.device_put(snooze::KEY, &kept) {
                        return Outcome::refuse(&refused.0);
                    }
                }
            }
            _ => {}
        }
        Outcome::default()
    }
}
