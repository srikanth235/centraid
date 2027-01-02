//! One choice that alerts for every birthday, and who is left out of it.

use std::collections::BTreeMap;

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::people as reads;
use centraid_domain::read::{Answer, Args};
use centraid_vault::alerts::birthdays::{BEFORE_DAYS, Rule};
use serde_json::json;

use super::blocks;
use super::door::{Door, Refused};
use super::form::{self, Explicit, Save};
use super::frame::room;
use super::notify_words::{alert_off, alert_settings, lead};
use super::people::{avatar, days_until_month_day, when_words};
use super::people_ways::turning;
use super::screen::{Build, Event, Input, LastPage, Nav, Outcome, RoomScreen, Status};
use super::selector::{Act, Handler};
use crate::kit::civil;
use crate::strings::{Locale, fill, people as words, shared};

const EN: Locale = Locale::En;
pub(super) const BIRTHDAYS: &str = "people/birthdays";
const AT: &str = "birthdays_at";
const BEFORE: &str = "birthdays_before";
const FIRST: usize = 4;
const COMMAND: &str = "person.set_birthday_alerts";

pub(super) fn held(door: &dyn Door) -> Result<Rule, Refused> {
    Ok(door
        .reader()?
        .run(&reads::BIRTHDAY_ALERT, &Args::new())
        .map_err(Refused::unread)?
        .rows
        .into_iter()
        .next()
        .unwrap_or_default())
}

/// What the choice does for one person: `None` while it is off, else whether it covers them.
pub(super) fn covers(b: &mut Build<'_>, person: &str) -> Result<Option<bool>, Refused> {
    b.watch(&["birthday_alert", "birthday_alert_off"]);
    if !held(b.door)?.on {
        return Ok(None);
    }
    let out = b.run(
        &reads::BIRTHDAY_LEFT_OUT,
        &Args::new().text("person", person),
    )?;
    Ok(Some(out.rows.is_empty()))
}

/// Leave one person out of the choice, or put them back.
pub(super) fn one(door: &dyn Door, person: &str, remind: bool) -> Result<Act, Refused> {
    Ok(act(
        held(door)?,
        &BTreeMap::from([(person.to_owned(), remind)]),
    ))
}

fn act(rule: Rule, people: &BTreeMap<String, bool>) -> Act {
    let people: Vec<_> = people
        .iter()
        .map(|(id, remind)| json!({ "id": id, "remind": remind }))
        .collect();
    Act::new(
        COMMAND,
        json!({
            "on": rule.on, "minute": rule.minute, "before_days": rule.before_days, "people": people
        }),
    )
}

/// "Off", or when it sounds: the one line Calendar's sheet shows.
pub(super) fn said(door: &dyn Door, rule: Rule) -> String {
    if !rule.on {
        return words::birthdays_off(EN);
    }
    let on_the_day = fill(
        &crate::strings::room::lead_on_the_day(EN),
        &[("time", &door.time_at(&clock(rule.minute)))],
    );
    if rule.before_days.is_none() {
        return on_the_day;
    }
    fill(
        &shared::history_and_more(EN, 1),
        &[("summary", &on_the_day)],
    )
}

fn clock(minute: i64) -> String {
    format!("{:02}:{:02}", minute / 60, minute % 60)
}

fn minute(time: &str) -> Option<i64> {
    let time = time.rsplit('T').next()?;
    let hour: i64 = time.get(..2)?.parse().ok()?;
    let minute: i64 = time.get(3..5)?.parse().ok()?;
    ((0..24).contains(&hour) && (0..60).contains(&minute)).then_some(hour * 60 + minute)
}

#[derive(Default)]
pub(super) struct BirthdaysRoom {
    rule: Option<Rule>,
    people: BTreeMap<String, bool>,
    loaded: usize,
}

impl BirthdaysRoom {
    fn coming(b: &mut Build<'_>, limit: usize) -> Result<Answer<reads::Birthday>, Refused> {
        let today = b.door.today();
        let from = today.get(5..10).unwrap_or("01-01").to_owned();
        let mut found = Answer {
            rows: Vec::new(),
            next: None,
        };
        let before = civil::plus_days(&today, -1).filter(|day| day.get(..4) == today.get(..4));
        let ranges = [
            Some((from, "12-31".to_owned())),
            before.and_then(|day| Some(("01-01".to_owned(), day.get(5..10)?.to_owned()))),
        ];
        for (from, to) in ranges.into_iter().flatten() {
            if found.rows.len() >= limit {
                found.next.get_or_insert_with(|| "year".to_owned());
                break;
            }
            let args = Args::new().text("from_md", &from).text("to_md", &to);
            let page = b.pages(
                &reads::BIRTHDAYS,
                &args,
                limit - found.rows.len(),
                LastPage::Keep,
            )?;
            found.rows.extend(page.rows);
            found.next = page.next;
            if found.rows.len() > limit {
                found.rows.truncate(limit);
                found.next.get_or_insert_with(|| "year".to_owned());
            }
        }
        Ok(found)
    }

    fn person(&self, b: &mut Build<'_>, today: &str, row: &reads::Birthday) -> wire::RoomBlock {
        let day = row
            .date
            .get(row.date.len().saturating_sub(5)..)
            .and_then(|day| days_until_month_day(day, today))
            .unwrap_or_default();
        let on = civil::plus_days(today, day).unwrap_or_default();
        let when = if day <= 1 {
            when_words(day)
        } else {
            fill(
                &words::birthdays_day(EN),
                &[
                    ("weekday", &civil::weekday_short(EN, &on)),
                    (
                        "day",
                        &civil::yearly(EN, &format!("--{}", on.get(5..).unwrap_or_default())),
                    ),
                ],
            )
        };
        let meta = match turning(&row.date, today) {
            Some(age) => fill(
                &words::day_turning(EN),
                &[("day", &when), ("age", &age.to_string())],
            ),
            None => when,
        };
        let remind = self.people.get(&row.person_id).copied();
        let remind = remind.unwrap_or(!row.left_out);
        let turn = if remind { "leave" } else { "remind" };
        let line = blocks::row(
            &mut b.sel,
            &format!("birthdays/{}", row.person_id),
            &row.name,
            if row.own_reminder {
                Handler::Open(format!("person/{}", row.person_id))
            } else {
                Handler::Tag(format!("birthdays:{turn}:{}", row.person_id))
            },
        )
        .mark(avatar(&row.name, &row.person_id))
        .meta(&meta);
        if row.own_reminder {
            line.trailing(&words::birthdays_own(EN), wire::RoomTone::Neutral)
                .chevron()
                .into_block()
        } else {
            line.toggle(remind).into_block()
        }
    }

    fn keys(b: &mut Build<'_>) -> Save {
        Save::Explicit(form::done(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_done(EN),
                save: Handler::Tag("birthdays:done".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Tag("birthdays:cancel".to_owned()),
                save_enabled: true,
                dirty: false,
                drafted: false,
            },
        ))
    }

    fn when(b: &mut Build<'_>, rule: Rule) -> wire::RoomBlock {
        let options = std::iter::once((String::new(), words::birthdays_before_none(EN)))
            .chain(BEFORE_DAYS.map(|days| (days.to_string(), lead(days * 1440, ""))))
            .map(|(id, label)| {
                let chosen = rule
                    .before_days
                    .map(|days| days.to_string())
                    .unwrap_or_default();
                blocks::option(&id, &label, id == chosen)
            })
            .collect();
        let fields = vec![
            form::moment(
                &mut b.sel,
                b.door,
                AT,
                &words::birthdays_on_day(EN),
                form::When::Time(&clock(rule.minute)),
            )
            .build(),
            form::choice(
                &mut b.sel,
                BEFORE,
                &words::birthdays_before(EN),
                wire::RoomChoiceStyle::Menu,
                options,
            )
            .build(),
        ];
        form::form(fields, Vec::new(), Self::keys(b))
    }

    fn coming_up(&self, b: &mut Build<'_>, count: u64) -> Result<Vec<wire::RoomBlock>, Refused> {
        let limit = self.loaded.max(FIRST);
        let found = Self::coming(b, limit)?;
        if found.rows.is_empty() {
            return Ok(Vec::new());
        }
        let today = b.door.today();
        let mut rows: Vec<_> = found
            .rows
            .iter()
            .map(|row| self.person(b, &today, row))
            .collect();
        let more = found.next.is_some();
        if more && self.loaded == 0 {
            rows.push(
                blocks::row(
                    &mut b.sel,
                    "birthdays/all",
                    &words::birthdays_all(EN, count),
                    Handler::Tag("birthdays:all".to_owned()),
                )
                .chevron()
                .into_block(),
            );
        }
        let mut section = blocks::section(
            &mut b.sel,
            "section/birthdays",
            &words::birthdays_coming(EN),
        )
        .style(wire::RoomSectionStyle::Title)
        .blocks(rows);
        if more && self.loaded > 0 {
            section = section.next_page(&mut b.sel, "section/birthdays/more");
        }
        Ok(vec![
            section.into_block(),
            blocks::footnote(&words::birthdays_note(EN)),
        ])
    }

    fn save(&mut self, e: &mut Event<'_>) -> Outcome {
        let rule = self.rule.unwrap_or_default();
        match e.door.act(&act(rule, &self.people)) {
            Ok(done) => {
                if rule.on {
                    e.door.want_alerts();
                }
                Outcome {
                    nav: Nav::Pop,
                    status: Some(Status {
                        sentence: done.sentence,
                        undo: done.undo,
                        refused: false,
                        seq: 0,
                    }),
                    ..Outcome::default()
                }
            }
            Err(error) => Outcome::refuse(&error.0),
        }
    }

    fn body(&mut self, b: &mut Build<'_>) -> Result<Vec<wire::RoomBlock>, Refused> {
        let rule = match self.rule {
            Some(rule) => rule,
            None => *self.rule.insert(held(b.door)?),
        };
        let count = b
            .run(&reads::BIRTHDAY_COUNT, &Args::new())?
            .rows
            .first()
            .map_or(0, |count| count.unsigned_abs());
        let every = blocks::row(
            &mut b.sel,
            "birthdays/every",
            &words::birthdays_every(EN),
            Handler::Tag("birthdays:every".to_owned()),
        )
        .meta(&words::birthdays_count(EN, count))
        .toggle(rule.on)
        .into_block();
        let mut out = vec![
            blocks::section(&mut b.sel, "section/birthdays-every", "")
                .block(every)
                .into_block(),
        ];
        if !rule.on {
            let keys = Self::keys(b);
            out.push(form::form(Vec::new(), Vec::new(), keys));
            return Ok(out);
        }
        out.extend(alert_off(b));
        out.push(Self::when(b, rule));
        out.push(blocks::footnote(&words::birthdays_before_note(EN)));
        out.extend(self.coming_up(b, count)?);
        Ok(out)
    }
}

impl RoomScreen for BirthdaysRoom {
    fn key(&self) -> String {
        BIRTHDAYS.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let sheet = room(wire::RoomKind::Sheet, BIRTHDAYS).title(&words::birthdays_title(EN));
        match self.body(b) {
            Ok(blocks) => sheet.ready(blocks).build(),
            Err(error) => sheet
                .failed(&mut b.sel, &error.0, &shared::kit_retry(EN))
                .build(),
        }
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = alert_settings(tag) {
            return outcome;
        }
        if tag.starts_with("next:") {
            self.loaded = self.loaded.saturating_add(reads::BIRTHDAYS.decl.bound);
            return Outcome::default();
        }
        let rule = self.rule.get_or_insert_with(Rule::default);
        match (tag, input) {
            (AT, Input::Moment(value)) => {
                if let Some(at) = minute(value) {
                    rule.minute = at;
                }
            }
            (BEFORE, Input::Option(id)) => rule.before_days = id.parse().ok(),
            ("birthdays:every", _) => rule.on = !rule.on,
            ("birthdays:all", _) => self.loaded = reads::BIRTHDAYS.decl.bound,
            ("birthdays:done", _) => return self.save(e),
            ("birthdays:cancel", _) => return Outcome::pop(),
            _ => {
                if let Some(id) = tag.strip_prefix("birthdays:leave:") {
                    self.people.insert(id.to_owned(), false);
                } else if let Some(id) = tag.strip_prefix("birthdays:remind:") {
                    self.people.insert(id.to_owned(), true);
                }
            }
        }
        Outcome::default()
    }
}
