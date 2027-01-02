use centraid_core::notify::cycle_alert;
use centraid_domain::apps::health::cycle as reads;
use centraid_domain::read::RELOAD_CAP;

use super::super::door::Refused;
use super::super::screen::Nav;
use super::*;
use crate::kit::civil;

pub(super) const CYCLE: &str = "health/cycle";
const DAY: &str = "health/cycle/day/";
/// The likely days are drawn no further than this many months ahead.
const MONTHS_AHEAD: i64 = 3;
const BLEEDING: [&str; 4] = ["none", "light", "medium", "heavy"];
const FEELINGS: [&str; 8] = [
    "cramps",
    "headache",
    "tired",
    "bloated",
    "tender",
    "calm",
    "low",
    "irritable",
];

pub(super) fn registry() -> Registry {
    Registry::new()
        .exact(CYCLE, || Box::new(CycleRoom::default()))
        .with(Box::new(|key| {
            let day = key.strip_prefix(DAY)?;
            civil::epoch_day_of(day)?;
            Some(Box::new(CycleDayForm::new(day)))
        }))
}

fn bleeding_label(token: &str) -> String {
    match token {
        "light" => words::bleeding_light(EN),
        "medium" => words::bleeding_medium(EN),
        "heavy" => words::bleeding_heavy(EN),
        _ => words::bleeding_none(EN),
    }
}

fn feeling_label(token: &str) -> String {
    match token {
        "cramps" => words::feeling_cramps(EN),
        "headache" => words::feeling_headache(EN),
        "tired" => words::feeling_tired(EN),
        "bloated" => words::feeling_bloated(EN),
        "tender" => words::feeling_tender(EN),
        "calm" => words::feeling_calm(EN),
        "low" => words::feeling_low(EN),
        _ => words::feeling_irritable(EN),
    }
}

/// Summary names the page once the member has kept a day in it, and says nothing about the days.
pub(super) fn summary(b: &mut Build<'_>) -> Option<(String, String)> {
    first::holds(b, "cycle_day").then(|| (words::cycle_title(EN), String::new()))
}

fn entries(b: &mut Build<'_>, from: &str, to: &str) -> Result<Vec<reads::Entry>, Refused> {
    let args = Args::new()
        .day("from_day", from)
        .day("to_day", to)
        .text("query", "");
    Ok(b.reload(&reads::DAYS, &args, RELOAD_CAP)?.rows)
}

fn periods(b: &mut Build<'_>) -> Result<Vec<reads::Period>, Refused> {
    let args = Args::new().day("today", b.door.today());
    Ok(b.run(&reads::PERIODS, &args)?.rows)
}

fn length(period: &reads::Period) -> i64 {
    let day = |day: &str| civil::epoch_day_of(day).unwrap_or_default();
    day(&period.last) - day(&period.first)
}

/// The days the next period may cover: from its earliest start to its latest one run out.
fn likely(held: &[reads::Period], estimate: Option<&reads::Estimate>) -> Option<(String, String)> {
    let estimate = estimate?;
    let run = held.first().map(length)?;
    Some((estimate.earliest.clone(), shift_day(&estimate.latest, run)))
}

fn next_line(estimate: Option<&reads::Estimate>, today: &str) -> String {
    let Some(estimate) = estimate else {
        return words::cycle_too_few(EN);
    };
    let said = |day: &str| civil::long(EN, day, today);
    if estimate.latest.as_str() < today {
        return fill(
            &words::cycle_was_likely(EN),
            &[("day", &said(&estimate.latest))],
        );
    }
    if estimate.earliest == estimate.latest {
        return fill(
            &words::cycle_likely(EN),
            &[("day", &said(&estimate.earliest))],
        );
    }
    fill(
        &words::cycle_likely_between(EN),
        &[
            ("first", &said(&estimate.earliest)),
            ("last", &said(&estimate.latest)),
        ],
    )
}

fn month_start(day: &str) -> String {
    format!("{}-01", day.get(..7).unwrap_or(day))
}

fn month_after(month: &str, step: i64) -> String {
    let middle = shift_day(month, 14);
    month_start(&shift_day(&middle, step * 30))
}

#[derive(Default)]
struct CycleRoom {
    month: String,
}

struct Month<'a> {
    first: &'a str,
    last: &'a str,
    today: &'a str,
    entries: &'a [reads::Entry],
    likely: Option<(String, String)>,
}

impl Month<'_> {
    fn day(&self, sel: &mut Sel, day: &str) -> wire::RoomMonthDay {
        let entry = self.entries.iter().find(|entry| entry.day == day);
        let bleeding = entry
            .map(|entry| entry.bleeding.as_str())
            .filter(|bleeding| *bleeding != "none");
        let is_likely = bleeding.is_none()
            && day >= self.today
            && self
                .likely
                .as_ref()
                .is_some_and(|(first, last)| first.as_str() <= day && day <= last.as_str());
        let mut said = vec![civil::long(EN, day, self.today)];
        if day == self.today {
            said.push(words::when_today(EN));
        }
        if let Some(bleeding) = bleeding {
            said.push(words::cycle_period(EN));
            said.push(bleeding_label(bleeding));
        } else if is_likely {
            said.push(words::cycle_period_likely(EN));
        } else if entry.is_some() {
            said.push(words::cycle_has_entry(EN));
        }
        let mark = if bleeding.is_some() {
            wire::RoomDayMark::Filled
        } else if is_likely {
            wire::RoomDayMark::Dashed
        } else {
            wire::RoomDayMark::Unspecified
        };
        let selector_id = if day <= self.today {
            sel.on(format!("day/{day}"), Handler::Open(format!("{DAY}{day}")))
        } else {
            String::new()
        };
        wire::RoomMonthDay {
            selector_id,
            label: civil::day_of_month_of(day).unwrap_or_default().to_string(),
            mark: mark as i32,
            today: day == self.today,
            a11y_label: said.join(", "),
        }
    }

    fn card(&self, b: &mut Build<'_>) -> wire::RoomBlock {
        let mut step = |id: &str, label: String, icon: &str, by: i64| {
            blocks::action(
                &mut b.sel,
                &format!("month/{id}"),
                &label,
                icon,
                Handler::Tag(format!("month:{}", month_after(self.first, by))),
            )
        };
        let earlier = step("earlier", words::cycle_month_before(EN), "ChevronLeft", -1);
        let furthest = month_after(&month_start(self.today), MONTHS_AHEAD);
        let later = (self.first < furthest.as_str())
            .then(|| step("later", words::cycle_month_after(EN), "ChevronRight", 1));
        let starts = b.door.first_weekday();
        let lead = (civil::iso_weekday_of(self.first).unwrap_or(1) + 7 - starts) % 7;
        let sunday = shift_day(self.first, -i64::from(lead));
        let weekdays = (0..7)
            .map(|at| {
                let day = shift_day(&sunday, at);
                civil::weekday_short(EN, &day).chars().take(1).collect()
            })
            .collect();
        let mut days = Vec::new();
        let mut day = self.first.to_owned();
        while day.as_str() <= self.last {
            days.push(self.day(&mut b.sel, &day));
            day = shift_day(&day, 1);
        }
        let mut legend = Vec::new();
        for (mark, label) in [
            (wire::RoomDayMark::Filled, words::cycle_period(EN)),
            (wire::RoomDayMark::Dashed, words::cycle_likely_key(EN)),
        ] {
            if days.iter().any(|day| day.mark == mark as i32) {
                legend.push(wire::RoomMonthKey {
                    mark: mark as i32,
                    label,
                });
            }
        }
        blocks::month(wire::RoomMonth {
            title: civil::month_year(EN, self.first),
            earlier: Some(earlier),
            later,
            weekdays,
            lead,
            days,
            legend,
        })
    }
}

fn facts(
    b: &mut Build<'_>,
    held: &[reads::Period],
    estimate: Option<&reads::Estimate>,
) -> Option<wire::RoomBlock> {
    let last = held.first()?;
    let today = b.door.today();
    let span = if last.first == last.last {
        civil::long(EN, &last.first, &today)
    } else {
        let whole = civil::days_through(EN, &last.first, &last.last);
        let year = format!(" {}", today.get(..4).unwrap_or_default());
        whole
            .strip_suffix(&year)
            .map(str::to_owned)
            .unwrap_or(whole)
    };
    let mut rows = vec![
        blocks::still_row(&mut b.sel, "fact/last", &words::cycle_last(EN))
            .trailing(&span, wire::RoomTone::Neutral)
            .into_block(),
    ];
    if let Some(estimate) = estimate {
        let count = estimate.whole_cycles as u64;
        rows.push(
            blocks::still_row(&mut b.sel, "fact/usual", &words::cycle_usual(EN))
                .meta(&words::cycle_from_last(EN, count))
                .trailing(
                    &words::cycle_days(EN, estimate.usual_days.unsigned_abs()),
                    wire::RoomTone::Neutral,
                )
                .into_block(),
        );
    }
    Some(
        blocks::section(&mut b.sel, "section/facts", "")
            .blocks(rows)
            .into_block(),
    )
}

impl RoomScreen for CycleRoom {
    fn key(&self) -> String {
        CYCLE.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let today = b.door.today();
        if self.month.is_empty() {
            self.month = month_start(&today);
        }
        let last = shift_day(&month_after(&self.month, 1), -1);
        let frame = room(wire::RoomKind::PushedPage, CYCLE)
            .title(&words::cycle_title(EN))
            .back(&mut b.sel, &words::title(EN))
            .key(
                &mut b.sel,
                "key/add",
                wire::RoomKeyRole::Add,
                "Plus",
                &words::cycle_add_today(EN),
                Handler::Open(format!("{DAY}{today}")),
            );
        let read = entries(b, &self.month, &last).and_then(|days| Ok((days, periods(b)?)));
        let (days, held) = match read {
            Ok(read) => read,
            Err(refused) => {
                return frame
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let estimate = reads::estimate(&held, &today);
        let mut content = Vec::new();
        if let Some(number) = reads::day_number(&held, &today) {
            content.push(blocks::figure_block(wire::RoomFigure {
                value: fill(&words::cycle_day(EN), &[("n", &number.to_string())]),
                caption: next_line(estimate.as_ref(), &today),
                ..Default::default()
            }));
        }
        let month = Month {
            first: &self.month,
            last: &last,
            today: &today,
            entries: &days,
            likely: likely(&held, estimate.as_ref()),
        };
        content.push(month.card(b));
        content.extend(facts(b, &held, estimate.as_ref()));
        let foot = if estimate.is_some() {
            words::cycle_foot(EN)
        } else {
            words::cycle_foot_start(EN)
        };
        content.push(blocks::footnote(&foot));
        frame.ready(content).build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if let Some(month) = tag.strip_prefix("month:") {
            month.clone_into(&mut self.month);
        }
        Outcome::default()
    }
}

struct CycleDayForm {
    day: String,
    held: Option<reads::Entry>,
    read: bool,
    bleeding: String,
    feelings: BTreeSet<String>,
    alert: bool,
    dirty: bool,
}

impl CycleDayForm {
    fn new(day: &str) -> Self {
        Self {
            day: day.to_owned(),
            held: None,
            read: false,
            bleeding: "none".to_owned(),
            feelings: BTreeSet::new(),
            alert: false,
            dirty: false,
        }
    }

    fn load(&mut self, b: &mut Build<'_>) -> Result<(), Refused> {
        if self.read {
            return Ok(());
        }
        self.held = entries(b, &self.day, &self.day)?.into_iter().next();
        if let Some(held) = &self.held {
            self.bleeding.clone_from(&held.bleeding);
            self.feelings = held.feelings.iter().cloned().collect();
            b.ui.fields
                .get_or("note", held.note.as_deref().unwrap_or_default());
        }
        self.alert = setting(b.door).on;
        self.read = true;
        Ok(())
    }

    fn save(&self, e: &mut Event<'_>) -> Outcome {
        let note =
            e.ui.fields
                .value("note")
                .unwrap_or_default()
                .trim()
                .to_owned();
        let feelings: Vec<&str> = FEELINGS
            .into_iter()
            .filter(|feeling| self.feelings.contains(*feeling))
            .collect();
        let was = self.held.as_ref();
        let unchanged = was.map_or_else(
            || self.bleeding == "none" && feelings.is_empty() && note.is_empty(),
            |held| {
                held.bleeding == self.bleeding
                    && held.note.as_deref().unwrap_or_default() == note
                    && held.feelings.len() == feelings.len()
                    && held
                        .feelings
                        .iter()
                        .all(|each| self.feelings.contains(each))
            },
        );
        let mut out = Outcome::default();
        if !unchanged {
            let now = e.door.now_ms();
            let id = was.map_or_else(|| super::super::mint_uuid_v7(now), |held| held.id.clone());
            let mut input = json!({
                "id": id, "day": self.day, "bleeding": self.bleeding, "feelings": feelings,
            });
            if !note.is_empty() {
                input["note"] = json!(note);
            }
            let act = if let Some(held) = was {
                input["expected_rev"] = json!(held.rev);
                Act::new("cycle_day.edit", input)
            } else {
                Act::new("cycle_day.add", input)
            };
            match e.door.act(&act) {
                Ok(done) => {
                    let day = civil::short(EN, &self.day, &e.door.today());
                    out =
                        Outcome::done(&fill(&words::cycle_saved(EN), &[("day", &day)]), done.undo);
                }
                Err(refused) => return Outcome::refuse(&refused.0),
            }
        }
        let held = setting(e.door);
        if held.on != self.alert {
            let key = cycle_alert::key(&e.door.vault_id());
            let kept = cycle_alert::Setting {
                on: self.alert,
                snoozed: None,
            };
            if let Err(refused) = e.door.device_put(&key, &kept.stored()) {
                return Outcome::refuse(&refused.0);
            }
            if self.alert {
                e.door.want_alerts();
            }
        }
        out.nav = Nav::Pop;
        out
    }
}

fn setting(door: &dyn Door) -> cycle_alert::Setting {
    let stored = door.device_get(&cycle_alert::key(&door.vault_id()));
    cycle_alert::Setting::read(stored.as_deref())
}

impl RoomScreen for CycleDayForm {
    fn key(&self) -> String {
        format!("{DAY}{}", self.day)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let frame = room(wire::RoomKind::Sheet, &self.key()).title(&civil::dated(EN, &self.day));
        if let Err(refused) = self.load(b) {
            return frame
                .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                .build();
        }
        let bleeding = BLEEDING
            .into_iter()
            .map(|token| blocks::option(token, &bleeding_label(token), self.bleeding == token))
            .collect();
        let bleeding = form::choice(
            &mut b.sel,
            "bleeding",
            &words::cycle_bleeding(EN),
            wire::RoomChoiceStyle::Segmented,
            bleeding,
        )
        .build();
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
        let feelings = FEELINGS
            .into_iter()
            .map(|token| {
                blocks::option(token, &feeling_label(token), self.feelings.contains(token))
            })
            .collect();
        let mut feelings = blocks::choice(
            &mut b.sel,
            "feelings",
            &words::cycle_feel(EN),
            wire::RoomChoiceStyle::Chips,
            true,
            feelings,
            "feelings",
        );
        feelings.label_hidden = true;
        let feelings = blocks::section(&mut b.sel, "section/feelings", &words::cycle_feel(EN))
            .block(blocks::choice_block(feelings))
            .into_block();
        let note = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "note",
            &words::cycle_note(EN),
            wire::RoomTextKind::Paragraph,
            "",
            MAX_NOTES,
        )
        .hint(&words::cycle_note_hint(EN))
        .build();
        let mut alert = form::toggle(&mut b.sel, "alert", &words::cycle_tell(EN), self.alert)
            .note(&words::cycle_tell_note(EN));
        if self.alert
            && let Some((line, open)) = super::super::notify_words::alert_note(b)
        {
            alert = alert.note(&line).accessory(open);
        }
        let mut content = vec![
            form::form(vec![bleeding], Vec::new(), Save::Explicit(save)),
            feelings,
            form::form(vec![note], Vec::new(), Save::None),
            form::form(vec![alert.build()], Vec::new(), Save::None),
            blocks::footnote(&words::cycle_kept(EN)),
        ];
        if let Some(held) = &self.held {
            let trash = item_menu::to_trash(&held.id, true);
            content.push(blocks::action_pills(vec![blocks::destructive(
                &mut b.sel,
                "trash",
                &shared::trash_move(EN),
                "Trash",
                trash,
            )]));
        }
        frame.ready(content).build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match (tag, input) {
            ("save", _) => return self.save(e),
            ("bleeding", Input::Option(token)) => token.clone_into(&mut self.bleeding),
            ("feelings", Input::Option(token)) => {
                if !self.feelings.remove(token) {
                    self.feelings.insert(token.clone());
                }
            }
            ("alert", Input::Flag(on)) => self.alert = *on,
            ("note", Input::Text(_)) => {}
            _ => return Outcome::default(),
        }
        self.dirty = true;
        Outcome::default()
    }
}
