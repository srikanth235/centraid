use centraid_api_proto::core_v1 as wire;
use centraid_vault::alerts::{DAY_LEAD_MIN, MAX_ALERTS, longest_first};

use super::blocks;
use super::door::Door;
use super::form::{self, Explicit, Save};
use super::frame::room;
use super::notify_words::{day_minute, day_only_lead, lead, window_hint};
use super::screen::{Build, Event, Input, Outcome};
use super::selector::Handler;
use crate::strings::{Locale, calendar as words, fill, room as shared_words, shared};

const EN: Locale = Locale::En;
const DAY_MIN: i64 = 1440;
const YEAR_MIN: i64 = centraid_vault::commands::reminder::MAX_OFFSET_MIN;

/// Every alert of one event, kept apart from the form until Done.
pub(super) struct AlertSheet {
    leads: Vec<i64>,
    all_day: bool,
    unit: Unit,
}

/// What a tag did to the open sheet.
pub(super) enum Heard {
    Open(Box<Outcome>),
    Closed,
    Done(Vec<i64>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Unit {
    Minutes,
    Hours,
    Days,
    Weeks,
}

impl Unit {
    const ALL: [Self; 4] = [Self::Minutes, Self::Hours, Self::Days, Self::Weeks];

    const fn code(self) -> &'static str {
        match self {
            Self::Minutes => "minutes",
            Self::Hours => "hours",
            Self::Days => "days",
            Self::Weeks => "weeks",
        }
    }

    const fn minutes(self) -> i64 {
        match self {
            Self::Minutes => 1,
            Self::Hours => 60,
            Self::Days => DAY_MIN,
            Self::Weeks => 7 * DAY_MIN,
        }
    }

    fn label(self) -> String {
        match self {
            Self::Minutes => words::alert_unit_minutes(EN),
            Self::Hours => words::alert_unit_hours(EN),
            Self::Days => words::alert_unit_days(EN),
            Self::Weeks => words::alert_unit_weeks(EN),
        }
    }
}

const QUICK: [i64; 7] = [0, 10, 30, 60, 120, DAY_MIN, 7 * DAY_MIN];
const QUICK_ALL_DAY: [i64; 4] = [0, DAY_MIN, 2 * DAY_MIN, 7 * DAY_MIN];

/// How an event's alert reads.
pub(super) fn event_lead(door: &dyn Door, minutes: i64, all_day: bool) -> String {
    if all_day {
        day_only_lead(minutes, door.hour_cycle())
    } else {
        lead(minutes, &words::alert_at_start(EN))
    }
}

/// What the form's one Alerts row says.
pub(super) fn summary(door: &dyn Door, leads: &[i64], all_day: bool) -> String {
    let Some((first, rest)) = leads.split_first() else {
        return words::alert_none(EN);
    };
    let first = event_lead(door, *first, all_day);
    match rest.len() as u64 {
        0 => first,
        more => fill(&shared::history_and_more(EN, more), &[("summary", &first)]),
    }
}

/// The leads that stand for the same alerts once an event gains or loses its time.
pub(super) fn for_timing(leads: &[i64], all_day: bool) -> Vec<i64> {
    longest_first(
        leads
            .iter()
            .map(|lead| {
                let days = if all_day {
                    lead.div_euclid(DAY_MIN)
                } else {
                    -day_minute(*lead).0
                };
                days.max(0) * DAY_MIN
            })
            .collect(),
    )
}

fn quick_label(minutes: i64, all_day: bool) -> String {
    match minutes {
        0 if all_day => words::alert_on_the_day(EN),
        0 => words::alert_at_start(EN),
        n if n % (7 * DAY_MIN) == 0 => shared_words::span_weeks(EN, n.unsigned_abs() / 10_080),
        n if n % DAY_MIN == 0 => shared::days_count(EN, n.unsigned_abs() / 1440),
        n if n % 60 == 0 => shared_words::span_hours(EN, n.unsigned_abs() / 60),
        n => shared_words::span_minutes(EN, n.unsigned_abs()),
    }
}

/// A lead said after another word, "Add at 09:00, 2 weeks before".
fn mid_sentence(lead: &str) -> String {
    let mut chars = lead.chars();
    chars
        .next()
        .map(|first| first.to_lowercase().chain(chars).collect())
        .unwrap_or_default()
}

impl AlertSheet {
    pub(super) fn open(leads: &[i64], all_day: bool, fields: &mut super::field::Fields) -> Self {
        fields.reset("lead_count", "2");
        fields.reset("lead_time", centraid_vault::alerts::DAY_ALERT_TIME);
        Self {
            leads: leads.to_vec(),
            all_day,
            unit: Unit::Weeks,
        }
    }

    fn units(&self) -> &'static [Unit] {
        if self.all_day {
            &Unit::ALL[2..]
        } else {
            &Unit::ALL
        }
    }

    /// The most of the chosen unit that still fits in a year.
    fn most(&self) -> i64 {
        let year = YEAR_MIN - if self.all_day { DAY_MIN } else { 0 };
        year / self.unit.minutes()
    }

    /// The lead the number, the unit and the time of day stand for.
    fn typed(&self, fields: &super::field::Fields) -> Option<i64> {
        let least = i64::from(!self.all_day);
        let count = fields
            .value("lead_count")?
            .trim()
            .parse::<i64>()
            .ok()
            .filter(|count| (least..=self.most()).contains(count))?;
        let before = count * self.unit.minutes();
        if !self.all_day {
            return Some(before);
        }
        let (hour, minute) = fields.value("lead_time")?.split_once(':')?;
        let clock = hour.parse::<i64>().ok()? * 60 + minute.get(..2)?.parse::<i64>().ok()?;
        Some(before + DAY_LEAD_MIN - clock)
    }

    /// `start_day` is the day the event starts, which says whether an alert lies beyond the days
    /// the phone keeps alerts for.
    pub(super) fn room(&self, b: &mut Build<'_>, key: &str, start_day: &str) -> wire::Room {
        let mut content = Vec::new();
        if !self.leads.is_empty() {
            let rows: Vec<wire::RoomBlock> = self
                .leads
                .iter()
                .map(|lead| {
                    let said = event_lead(b.door, *lead, self.all_day);
                    let id = format!("alert/{lead}");
                    blocks::still_row(&mut b.sel, &id, &said)
                        .remove_key(
                            &mut b.sel,
                            &format!("{id}/remove"),
                            &fill(&words::alert_remove(EN), &[("alert", &said)]),
                            Handler::Tag(format!("alerts:remove:{lead}")),
                        )
                        .into_block()
                })
                .collect();
            content.push(
                blocks::section(&mut b.sel, "section/alerts", "")
                    .blocks(rows)
                    .into_block(),
            );
        }
        let window = self.leads.iter().find_map(|lead| {
            let days = if self.all_day {
                day_minute(*lead).0
            } else {
                -(lead / DAY_MIN)
            };
            window_hint(b.door, &b.door.shift_day(start_day, days))
        });
        if let Some(line) = window {
            content.push(blocks::footnote(&line));
        }
        let done = form::done(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_done(EN),
                save: Handler::Tag("alerts:done".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Tag("alerts:cancel".to_owned()),
                save_enabled: true,
                dirty: false,
                drafted: false,
            },
        );
        let full = self.leads.len() >= MAX_ALERTS;
        let mut fields = Vec::new();
        if full {
            content.push(blocks::prose(&fill(
                &words::alerts_full(EN),
                &[("most", &MAX_ALERTS.to_string())],
            )));
        } else {
            self.quick(b, &mut content);
            fields = self.fields(b);
        }
        let choose = form::form(fields, Vec::new(), Save::Explicit(done));
        if full {
            content.push(choose);
        } else {
            content.push(
                blocks::section(&mut b.sel, "alerts/choose", &words::alerts_choose(EN))
                    .block(choose)
                    .into_block(),
            );
            if let Some(lead) = self.typed(&b.ui.fields) {
                let said = mid_sentence(&event_lead(b.door, lead, self.all_day));
                content.push(blocks::action_stack(vec![blocks::action(
                    &mut b.sel,
                    "alerts/add",
                    &fill(&words::alert_add(EN), &[("alert", &said)]),
                    "",
                    Handler::Tag("alerts:add".to_owned()),
                )]));
            }
        }
        room(wire::RoomKind::Sheet, key)
            .title(&words::section_alerts(EN))
            .ready(content)
            .build()
    }

    fn quick(&self, b: &mut Build<'_>, content: &mut Vec<wire::RoomBlock>) {
        let offered: &[i64] = if self.all_day { &QUICK_ALL_DAY } else { &QUICK };
        let pills: Vec<wire::RoomAction> = offered
            .iter()
            .filter(|lead| !self.leads.contains(lead))
            .map(|lead| {
                blocks::action(
                    &mut b.sel,
                    &format!("alerts/quick/{lead}"),
                    &quick_label(*lead, self.all_day),
                    "",
                    Handler::Tag(format!("alerts:quick:{lead}")),
                )
            })
            .collect();
        if pills.is_empty() {
            return;
        }
        let heading = if self.leads.is_empty() {
            words::alerts_add_first(EN)
        } else {
            words::alerts_add_another(EN)
        };
        content.push(
            blocks::section(&mut b.sel, "alerts/quick", &heading)
                .block(blocks::pick_pills(pills))
                .into_block(),
        );
    }

    fn fields(&self, b: &mut Build<'_>) -> Vec<wire::RoomField> {
        let mut count = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "lead_count",
            &words::alert_how_long(EN),
            wire::RoomTextKind::Number,
            "",
            6,
        );
        let typed = b.ui.fields.value("lead_count").unwrap_or("").trim();
        if !typed.is_empty() && self.typed(&b.ui.fields).is_none() {
            count = count.error(&fill(
                &words::number_between(EN),
                &[("most", &self.most().to_string())],
            ));
        }
        let mut fields = vec![
            count.build(),
            form::choice(
                &mut b.sel,
                "lead_unit",
                &words::alert_unit(EN),
                wire::RoomChoiceStyle::Segmented,
                self.units()
                    .iter()
                    .map(|unit| blocks::option(unit.code(), &unit.label(), self.unit == *unit))
                    .collect(),
            )
            .label_hidden()
            .build(),
        ];
        if self.all_day {
            let time = b.ui.fields.value("lead_time").unwrap_or("").to_owned();
            fields.push(
                form::moment(
                    &mut b.sel,
                    b.door,
                    "lead_time",
                    &words::alert_time_of_day(EN),
                    form::When::Time(&time),
                )
                .build(),
            );
        }
        fields
    }

    fn add(&mut self, lead: i64) -> Outcome {
        if self.leads.contains(&lead) {
            return Outcome::refuse(&words::alert_already(EN));
        }
        if self.leads.len() < MAX_ALERTS {
            self.leads.push(lead);
            self.leads = longest_first(std::mem::take(&mut self.leads));
        }
        Outcome::default()
    }

    /// Answers the sheet's own tags; `None` for any other tag, which leaves the sheet as it was.
    pub(super) fn on(
        slot: &mut Option<Self>,
        e: &mut Event<'_>,
        tag: &str,
        input: &Input,
    ) -> Option<Heard> {
        let own = tag.strip_prefix("alerts:");
        if own.is_none() && !matches!(tag, "lead_count" | "lead_unit" | "lead_time") {
            return None;
        }
        let Some(sheet) = slot else {
            return Some(Heard::Closed);
        };
        match (own, input) {
            (Some("cancel"), _) => {
                *slot = None;
                return Some(Heard::Closed);
            }
            (Some("done"), _) => {
                let leads = std::mem::take(&mut sheet.leads);
                *slot = None;
                return Some(Heard::Done(leads));
            }
            (Some("add"), _) => {
                if let Some(lead) = sheet.typed(&e.ui.fields) {
                    return Some(Heard::Open(Box::new(sheet.add(lead))));
                }
            }
            (Some(named), _) => {
                let (verb, lead) = named.split_once(':').unwrap_or_default();
                if let Ok(lead) = lead.parse::<i64>() {
                    if verb == "remove" {
                        sheet.leads.retain(|held| *held != lead);
                    } else {
                        return Some(Heard::Open(Box::new(sheet.add(lead))));
                    }
                }
            }
            (None, Input::Option(code)) => {
                if let Some(unit) = Unit::ALL.into_iter().find(|unit| unit.code() == code) {
                    sheet.unit = unit;
                }
            }
            (None, Input::Moment(time)) => {
                if let Some(field) = e.ui.fields.get_mut("lead_time") {
                    field.set(time);
                }
            }
            (None, _) => {}
        }
        Some(Heard::Open(Box::default()))
    }
}
