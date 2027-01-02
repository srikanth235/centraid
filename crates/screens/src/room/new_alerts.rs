//! The alerts new events start with, chosen from Calendar's More.

use std::collections::BTreeMap;

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::calendar as reads;
use centraid_domain::read::Args;
use centraid_vault::commands::event::new_event_alert;
use serde_json::json;

use super::alert_sheet::event_lead;
use super::blocks;
use super::door::{Door, Refused};
use super::form::{self, Explicit, Save};
use super::frame::room;
use super::screen::{Build, Event, Input, Outcome, RoomScreen};
use super::selector::{Act, Handler};
use crate::strings::{Locale, calendar as words, shared};

const EN: Locale = Locale::En;
pub(super) const NEW_ALERTS: &str = "calendar/new-alerts";
const TIMED: [i64; 9] = [0, 5, 10, 15, 30, 60, 120, 1440, 10_080];
const ALL_DAY: [i64; 4] = [0, 1440, 2880, 10_080];

/// The member's choice for new events. A calendar with no entry takes the one for its events' kind.
#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct NewAlerts {
    timed: Option<i64>,
    all_day: Option<i64>,
    calendars: BTreeMap<String, Option<i64>>,
}

impl NewAlerts {
    pub(super) fn read(door: &dyn Door) -> Result<Self, Refused> {
        let mut read = Self::default();
        let rows = door
            .reader()?
            .run(&reads::NEW_ALERTS, &Args::new())
            .map_err(Refused::unread)?
            .rows;
        for row in rows {
            match (row.calendar_id, row.all_day) {
                (Some(id), _) => {
                    read.calendars.insert(id, row.offset_min);
                }
                (None, Some(true)) => read.all_day = row.offset_min,
                (None, _) => read.timed = row.offset_min,
            }
        }
        Ok(read)
    }

    /// The alerts a new event on `calendar` starts with.
    pub(super) fn starting(&self, calendar: &str, all_day: bool) -> Vec<i64> {
        let of_kind = if all_day { self.all_day } else { self.timed };
        let own = self.calendars.get(calendar).copied();
        new_event_alert(of_kind, own, all_day).into_iter().collect()
    }

    fn any(&self) -> bool {
        self.timed.is_some()
            || self.all_day.is_some()
            || self.calendars.values().any(Option::is_some)
    }

    fn input(&self) -> serde_json::Value {
        let calendars: Vec<_> = self
            .calendars
            .iter()
            .map(|(id, lead)| json!({ "calendar_id": id, "offset_min": lead }))
            .collect();
        json!({ "timed": self.timed, "all_day": self.all_day, "calendars": calendars })
    }
}

#[derive(Clone, PartialEq, Eq)]
enum Which {
    Timed,
    AllDay,
    Calendar(String),
}

impl Which {
    fn of(name: &str) -> Self {
        match name {
            "timed" => Self::Timed,
            "all-day" => Self::AllDay,
            id => Self::Calendar(id.to_owned()),
        }
    }
}

/// `Same` is a calendar's "Same as above".
#[derive(Clone, Copy, PartialEq, Eq)]
enum Choice {
    Same,
    Lead(Option<i64>),
}

impl Choice {
    fn code(self) -> String {
        match self {
            Self::Same => "same".to_owned(),
            Self::Lead(None) => "none".to_owned(),
            Self::Lead(Some(lead)) => lead.to_string(),
        }
    }
}

#[derive(Default)]
pub(super) struct NewAlertsRoom {
    chosen: Option<NewAlerts>,
    open: Option<(Which, Choice)>,
}

impl NewAlertsRoom {
    fn choice(&self, which: &Which) -> Choice {
        let chosen = self.chosen.as_ref();
        match which {
            Which::Timed => Choice::Lead(chosen.and_then(|chosen| chosen.timed)),
            Which::AllDay => Choice::Lead(chosen.and_then(|chosen| chosen.all_day)),
            Which::Calendar(id) => chosen
                .and_then(|chosen| chosen.calendars.get(id))
                .map_or(Choice::Same, |lead| Choice::Lead(*lead)),
        }
    }

    fn keep(&mut self, which: Which, choice: Choice) {
        let chosen = self.chosen.get_or_insert_with(NewAlerts::default);
        match (which, choice) {
            (Which::Timed, Choice::Lead(lead)) => chosen.timed = lead,
            (Which::AllDay, Choice::Lead(lead)) => chosen.all_day = lead,
            (Which::Calendar(id), Choice::Lead(lead)) => {
                chosen.calendars.insert(id, lead);
            }
            (Which::Calendar(id), Choice::Same) => {
                chosen.calendars.remove(&id);
            }
            (Which::Timed | Which::AllDay, Choice::Same) => {}
        }
    }

    fn row(
        &self,
        b: &mut Build<'_>,
        name: &str,
        title: &str,
        dot: Option<&str>,
    ) -> wire::RoomBlock {
        let which = Which::of(name);
        let said = say(b, self.choice(&which), which == Which::AllDay);
        let mut row = blocks::row(
            &mut b.sel,
            &format!("new-alert/{name}"),
            title,
            Handler::Tag(format!("new-alerts:open:{name}")),
        )
        .trailing(&said, wire::RoomTone::Neutral)
        .chevron();
        if let Some(hue) = dot {
            row = row.mark(blocks::dot_mark(hue));
        }
        row.into_block()
    }

    fn picker(&self, b: &mut Build<'_>, which: &Which, choice: Choice, title: &str) -> wire::Room {
        let all_day = *which == Which::AllDay;
        let presets: &[i64] = if all_day { &ALL_DAY } else { &TIMED };
        let mut leads = presets.to_vec();
        if let Choice::Lead(Some(lead)) = self.choice(which)
            && !leads.contains(&lead)
        {
            leads.push(lead);
            leads.sort_unstable();
        }
        let same = matches!(which, Which::Calendar(_)).then_some(Choice::Same);
        let rows: Vec<wire::RoomBlock> = same
            .into_iter()
            .chain([Choice::Lead(None)])
            .chain(leads.into_iter().map(|lead| Choice::Lead(Some(lead))))
            .map(|offered| {
                let code = offered.code();
                let said = say(b, offered, all_day);
                blocks::row(
                    &mut b.sel,
                    &format!("new-alert/pick/{code}"),
                    &said,
                    Handler::Tag(format!("new-alerts:pick:{code}")),
                )
                .selected(offered == choice)
                .into_block()
            })
            .collect();
        let done = finish(b, "new-alerts:keep", "new-alerts:back");
        room(wire::RoomKind::Sheet, NEW_ALERTS)
            .title(title)
            .ready(vec![
                blocks::section(&mut b.sel, "section/new-alert", "")
                    .blocks(rows)
                    .into_block(),
                done,
            ])
            .build()
    }

    fn save(&mut self, e: &mut Event<'_>) -> Outcome {
        let chosen = self.chosen.take().unwrap_or_default();
        if chosen.any() {
            e.door.want_alerts();
        }
        match e
            .door
            .act(&Act::new("event.set_new_alerts", chosen.input()))
        {
            Ok(done) => Outcome {
                nav: super::screen::Nav::Pop,
                status: Some(super::screen::Status {
                    sentence: done.sentence,
                    undo: done.undo,
                    refused: false,
                    seq: 0,
                }),
                ..Outcome::default()
            },
            Err(error) => {
                self.chosen = Some(chosen);
                Outcome::refuse(&error.0)
            }
        }
    }
}

fn say(b: &Build<'_>, choice: Choice, all_day: bool) -> String {
    match choice {
        Choice::Same => words::new_alerts_same(EN),
        Choice::Lead(None) => words::alert_none(EN),
        Choice::Lead(Some(lead)) => event_lead(b.door, lead, all_day),
    }
}

fn finish(b: &mut Build<'_>, save: &str, cancel: &str) -> wire::RoomBlock {
    let keys = form::done(
        &mut b.sel,
        Explicit {
            save_label: &shared::kit_done(EN),
            save: Handler::Tag(save.to_owned()),
            cancel_label: &shared::kit_cancel(EN),
            cancel: Handler::Tag(cancel.to_owned()),
            save_enabled: true,
            dirty: false,
            drafted: false,
        },
    );
    form::form(Vec::new(), Vec::new(), Save::Explicit(keys))
}

impl RoomScreen for NewAlertsRoom {
    fn key(&self) -> String {
        NEW_ALERTS.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if self.chosen.is_none() {
            match NewAlerts::read(b.door) {
                Ok(held) => self.chosen = Some(held),
                Err(error) => return failed(b, &error),
            }
        }
        let calendars = match b.all(&reads::CALENDARS, &Args::new()) {
            Ok(calendars) => calendars,
            Err(error) => return failed(b, &error),
        };
        if let Some((which, choice)) = &self.open {
            let title = match which {
                Which::Timed => words::new_alerts_timed(EN),
                Which::AllDay => words::new_alerts_all_day(EN),
                Which::Calendar(id) => calendars
                    .iter()
                    .find(|calendar| calendar.id == *id)
                    .map(|calendar| calendar.title.clone())
                    .unwrap_or_default(),
            };
            return self.picker(b, which, *choice, &title);
        }
        let kinds = vec![
            self.row(b, "timed", &words::new_alerts_timed(EN), None),
            self.row(b, "all-day", &words::new_alerts_all_day(EN), None),
        ];
        let own: Vec<wire::RoomBlock> = calendars
            .iter()
            .map(|calendar| {
                let hue =
                    super::calendar::calendar_hue_key(&calendar.id, calendar.color.as_deref());
                self.row(b, &calendar.id, &calendar.title, Some(&hue))
            })
            .collect();
        let birthdays = match super::people_birthdays::held(b.door) {
            Ok(rule) => super::people_birthdays::said(b.door, rule),
            Err(error) => return failed(b, &error),
        };
        b.watch(&["birthday_alert"]);
        let birthdays = blocks::row(
            &mut b.sel,
            "new-alert/birthdays",
            &crate::strings::people::birthdays_title(EN),
            Handler::Open(super::people_birthdays::BIRTHDAYS.to_owned()),
        )
        .trailing(&birthdays, wire::RoomTone::Neutral)
        .chevron()
        .into_block();
        let done = finish(b, "new-alerts:done", "new-alerts:cancel");
        room(wire::RoomKind::Sheet, NEW_ALERTS)
            .title(&words::new_alerts_title(EN))
            .ready(vec![
                blocks::section(&mut b.sel, "section/new-alerts", "")
                    .blocks(kinds)
                    .into_block(),
                blocks::section(
                    &mut b.sel,
                    "section/new-alerts-by-calendar",
                    &words::new_alerts_by_calendar(EN),
                )
                .blocks(own)
                .into_block(),
                blocks::footnote(&words::new_alerts_note(EN)),
                blocks::section(&mut b.sel, "section/new-alerts-birthdays", "")
                    .block(birthdays)
                    .into_block(),
                done,
            ])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        let Some(tag) = tag.strip_prefix("new-alerts:") else {
            return Outcome::default();
        };
        match tag.split_once(':') {
            Some(("open", name)) => {
                let which = Which::of(name);
                self.open = Some((which.clone(), self.choice(&which)));
            }
            Some(("pick", code)) => {
                if let Some((_, choice)) = &mut self.open {
                    *choice = match code {
                        "same" => Choice::Same,
                        "none" => Choice::Lead(None),
                        lead => Choice::Lead(lead.parse().ok()),
                    };
                }
            }
            _ => match tag {
                "keep" => {
                    if let Some((which, choice)) = self.open.take() {
                        self.keep(which, choice);
                    }
                }
                "back" => self.open = None,
                "done" => return self.save(e),
                _ => return Outcome::pop(),
            },
        }
        Outcome::default()
    }
}

fn failed(b: &mut Build<'_>, error: &Refused) -> wire::Room {
    room(wire::RoomKind::Sheet, NEW_ALERTS)
        .title(&words::new_alerts_title(EN))
        .failed(&mut b.sel, &error.0, &shared::kit_retry(EN))
        .build()
}
