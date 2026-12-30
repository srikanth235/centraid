use super::{
    LAST_HOUR,
    card::{Action, Drawing, Ribbon, Row, Sky, Target, clipped, face, number, sentence},
    draw::{Pen, money, safe_name, turning},
    facts::Fact,
    schedule::{self, Appointment, weekday},
};
use crate::glance::instant_ms;
use centraid_vault::commands::{
    money_repeat::payment_days,
    widget::{Part, Size, Source},
};
use std::collections::BTreeSet;

const MORNING_ENDS: u32 = 12;
const EVENING_STARTS: u32 = 18;
const RIBBON: std::ops::RangeInclusive<u32> = 6..=22;
const RIBBON_MINUTES: i64 = 16 * 60;

struct Bill {
    day: String,
    title: String,
    id: String,
    detail: String,
}

enum Phase {
    Next(Appointment),
    Morning,
    Day,
    Evening,
}

impl Pen<'_, '_> {
    fn part(&self, source: Source) -> Option<&Part> {
        self.recipe
            .parts
            .iter()
            .find(|part| part.source == source && !part.off)
    }

    fn hour(&self) -> u32 {
        let wall = self.times.clock.zone.zoned_parts(self.times.clock.now);
        u32::try_from(wall.hour).unwrap_or_default()
    }

    fn ribbon(&mut self, events: &[Appointment]) -> Ribbon {
        for hour in RIBBON {
            self.times.change_at(hour);
        }
        let start = instant_ms(&format!("{}T06:00", self.times.day), self.times.clock.zone)
            .unwrap_or_default();
        let at = |ms: i64| (ms - start) / 60_000 * 1000 / RIBBON_MINUTES;
        let place = |ms: i64| u32::try_from(at(ms).clamp(0, 1000)).unwrap_or_default();
        let now = at(self.times.clock.now);
        Ribbon {
            events: events
                .iter()
                .filter(|e| !e.all_day)
                .map(|e| (place(e.start), place(e.end)))
                .filter(|(from, to)| *from < 1000 && *to > 0)
                .collect(),
            now: (0..=1000)
                .contains(&now)
                .then(|| place(self.times.clock.now)),
            hours: ["08:00", "12:00", "16:00", "20:00"]
                .iter()
                .map(|hour| self.times.hour(hour))
                .collect(),
        }
    }

    fn bills(&self) -> Vec<Bill> {
        let shown = self.recipe.show_amounts;
        let mut bills = Vec::new();
        for fact in self.facts {
            let Fact::Payment(bill) = fact else { continue };
            for day in payment_days(
                &bill.rule,
                &bill.start,
                (&bill.effective).max(&self.times.day),
                &self.times.tomorrow,
                2,
            ) {
                if bill.stopped.as_ref().is_some_and(|end| end <= &day)
                    || bill.next.as_ref().is_some_and(|end| end <= &day)
                    || bill.decided.split(',').any(|d| d == day)
                {
                    continue;
                }
                let detail = match (shown, bill.amount, &bill.currency) {
                    (true, Some(minor), Some(code)) => money(minor.saturating_abs(), code),
                    _ => String::new(),
                };
                bills.push(Bill {
                    day,
                    title: safe_name(bill.title.as_deref().unwrap_or("Payment"), "Payment", shown),
                    id: bill.id.clone(),
                    detail,
                });
            }
        }
        bills.sort_by(|a, b| (&a.day, &a.title, &a.id).cmp(&(&b.day, &b.title, &b.id)));
        bills
    }

    /// Birthdays within `days`, the nearest first: the day, the words, the person and their face.
    fn birthdays(&self, days: i64) -> Vec<(String, Row)> {
        let mut seen = BTreeSet::new();
        let mut rows = self
            .facts
            .iter()
            .filter_map(|fact| {
                let Fact::Birthday(id, name, date, hash) = fact else {
                    return None;
                };
                let next = self.times.birthday(date)?;
                (next.days < days && seen.insert(id)).then(|| {
                    let when = self.times.when(&next.day);
                    let mut row =
                        Row::new(&turning(name, &next), &when, "Gift").open(Source::Person, id);
                    row.picture = Some(face(name, hash.as_ref()));
                    (next.day, row)
                })
            })
            .collect::<Vec<_>>();
        rows.sort_by(|a, b| (&a.0, &a.1.text).cmp(&(&b.0, &b.1.text)));
        rows
    }

    /// The medicine to take now, with how many more are due.
    fn dose_due(&mut self) -> Option<Row> {
        let button = self.part(Source::Medicines)?.button;
        let now = self.times.clock.now;
        let doses = self.doses();
        let due = doses
            .iter()
            .filter(|dose| dose.due(now))
            .collect::<Vec<_>>();
        let first = due.first()?;
        let mut detail = self.dose_words(first);
        if due.len() > 1 {
            detail.push_str(&format!(", {} more due", due.len() - 1));
        }
        let mut row = Row::new(first.name, &detail, "Pill").open(Source::Medicines, first.id);
        row.button = button.then(|| self.take(first));
        Some(row)
    }

    fn reminder(&self) -> Option<Row> {
        self.part(Source::Reminders)?;
        let tasks = self.tasks(Source::Reminders);
        let (id, title, rev, due) = tasks.rows.first()?;
        let due = self.due(*due);
        let detail = if tasks.total > 1 {
            format!("First of {} reminders", tasks.total)
        } else if due.is_empty() {
            "Today".into()
        } else {
            due
        };
        Some(Self::tick(id, title, *rev, &detail))
    }

    fn glass_row(&self, button: bool) -> Option<Row> {
        let part = self.part(Source::Water)?;
        let water = self.drunk()?;
        let mut row = Row::new(&format!("{} L", water.ml / 1000.0), "Water today", "Glass")
            .open(Source::Water, "");
        row.button = (button && part.button).then(|| self.glass(water.entries));
        Some(row)
    }

    fn bill_row(&self, today_only: bool) -> Option<Row> {
        self.part(Source::Payments)?;
        let bill = self
            .bills()
            .into_iter()
            .find(|bill| !today_only || bill.day == self.times.day)?;
        let due = format!("Due {}", self.times.when(&bill.day).to_lowercase());
        let detail = if bill.detail.is_empty() {
            due
        } else {
            format!("{}, {}", bill.detail, due.to_lowercase())
        };
        Some(Row::new(&bill.title, &detail, "Coin").open(Source::Payments, &bill.id))
    }

    /// What is waiting, in the member's order, the medicine due now first.
    fn waiting(&mut self) -> Vec<Row> {
        let mut rows = self.dose_due().into_iter().collect::<Vec<_>>();
        for part in &self.recipe.parts {
            if part.off {
                continue;
            }
            let free = rows
                .iter()
                .all(|row| row.button.as_ref().is_none_or(|b| b.text == "Done"));
            rows.extend(match part.source {
                Source::Birthdays => self.birthdays(2).into_iter().next().map(|(_, row)| row),
                Source::Payments => self.bill_row(false),
                Source::Reminders => self.reminder(),
                Source::Water => self.glass_row(free),
                _ => None,
            });
        }
        rows
    }

    fn settle(&mut self, mut rows: Vec<Row>) {
        rows.truncate(3);
        if let Some(first) = rows.first_mut() {
            first.main = true;
            if let Some(target) = &first.open {
                self.view.open = target.clone();
            }
        }
        self.view.rows = rows;
    }

    fn phase(&self, events: &[Appointment]) -> Phase {
        let now = self.times.clock.now;
        let today = |e: &&Appointment| !e.all_day && e.day == self.times.day;
        let next = events.iter().filter(today).find(|e| e.start > now);
        let hour = self.hour();
        if let Some(next) = next
            && next.start - now <= LAST_HOUR
        {
            return Phase::Next(next.clone());
        }
        if hour >= EVENING_STARTS {
            return Phase::Evening;
        }
        let begun = events.iter().filter(today).any(|e| e.start <= now);
        if hour < MORNING_ENDS && !begun {
            return Phase::Morning;
        }
        next.map_or(Phase::Day, |next| Phase::Next(next.clone()))
    }

    pub(super) fn my_day(&mut self) {
        self.view.drawing = Drawing::Day;
        self.view.open = Target::Open(Source::Events, String::new());
        self.times.change_at(MORNING_ENDS);
        self.times.change_at(EVENING_STARTS);
        let shown = self.part(Source::Events).is_some();
        let events = if shown {
            schedule::events(&mut self.times, self.facts, 2).unwrap_or_default()
        } else {
            Vec::new()
        };
        match self.phase(&events) {
            Phase::Next(event) => self.day_next(&event),
            Phase::Evening => self.evening(&events, shown),
            phase => self.date(&events, shown, matches!(phase, Phase::Morning)),
        }
        self.view.empty = events.is_empty()
            && self.view.rows.iter().all(
                |row| matches!(&row.open, Some(Target::Open(Source::Events, id)) if id.is_empty()),
            );
        let ribbon = self.ribbon(&events);
        self.view.ribbon = shown.then_some(ribbon);
        let lead = if self.view.answer_until == 0 {
            [self.view.answer.as_str(), &self.view.note]
        } else {
            ["", self.view.note.as_str()]
        };
        self.view.spoken = sentence(
            lead.into_iter()
                .chain(self.view.rows.iter().map(|row| row.spoken.as_str())),
        );
    }

    fn date(&mut self, events: &[Appointment], shown: bool, morning: bool) {
        self.paint(if morning { "morning" } else { "blue" });
        self.view.sky = Sky::Sun;
        let day = &self.times.day;
        let number = day.get(8..).unwrap_or_default().trim_start_matches('0');
        self.view.answer = format!("{} {number}", weekday(day).unwrap_or_default());
        if shown {
            let now = self.times.clock.now;
            let left = events
                .iter()
                .filter(|e| e.day <= *day && e.end > now)
                .collect::<Vec<_>>();
            self.view.note = match left.split_first() {
                None if morning => "Nothing in the calendar today".into(),
                None => "Nothing else in the calendar today".into(),
                Some((first, rest)) => {
                    let mut line = if first.all_day {
                        format!("{} today", clipped(&first.title, 40))
                    } else if first.start <= now {
                        format!(
                            "{} until {}",
                            clipped(&first.title, 40),
                            self.times.time(first.end)
                        )
                    } else {
                        format!(
                            "{} at {}",
                            clipped(&first.title, 40),
                            self.times.time(first.start)
                        )
                    };
                    match rest.len() {
                        0 => {}
                        1 => line.push_str(", then 1 more event"),
                        n => line.push_str(&format!(", then {n} more events")),
                    }
                    line
                }
            };
        }
        let rows = self.waiting();
        self.settle(rows);
    }

    fn day_next(&mut self, event: &Appointment) {
        self.paint("blue");
        let near = self.near(event);
        let now = self.times.clock.now;
        let start = self.times.time(event.start);
        let counting = event.start - now <= LAST_HOUR;
        if counting {
            self.view.answer = "In ".into();
            self.view.answer_until = event.start;
        } else {
            self.view.answer.clone_from(&start);
        }
        if let Some(minutes) = near.travel {
            let leave = event.start - minutes * 60_000;
            if leave > now {
                self.view.note = format!("Leave by {}", self.times.time(leave));
                self.times.change(leave);
            }
        }
        let place = near
            .place
            .name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty() && !name.contains("://"))
            .map(|name| clipped(name, 60));
        let detail = match (place, counting) {
            (Some(place), true) => format!("{place}, {start}"),
            (Some(place), false) => place,
            (None, true) => format!("At {start}"),
            (None, false) if event.end > event.start => {
                format!("Until {}", self.times.time(event.end))
            }
            (None, false) => String::new(),
        };
        let mut main = Row::new(&event.title, &detail, "Calendar").open(Source::Event, &event.id);
        main.spoken = format!("{} at {start}", event.title);
        main.picture = near.guest.map(|(_, name, hash)| face(name, hash));
        let mut rows = vec![main];
        rows.extend(self.dose_due());
        if let Some((id, title)) = near.paper {
            rows.push(
                Row::new(title, "Attached to this event", "FileText").open(Source::Document, id),
            );
        }
        if let Some((words, id)) = &near.birthday {
            rows.push(Row::new(words, "Today", "Gift").open(Source::Person, id));
        }
        if let Some((id, title, rev)) = near.task {
            rows.push(Self::tick(id, title, rev, "For this event"));
        }
        let held = rows
            .iter()
            .filter_map(|row| row.open.clone())
            .collect::<Vec<_>>();
        let more = self.waiting().into_iter().filter(|row| {
            row.icon != "Pill" && row.open.as_ref().is_none_or(|o| !held.contains(o))
        });
        rows.extend(more);
        self.settle(rows);
    }

    fn evening(&mut self, events: &[Appointment], shown: bool) {
        self.paint("night");
        self.view.sky = Sky::Moon;
        let now = self.times.clock.now;
        let mut rows = Vec::new();
        if shown {
            rows.push(self.tomorrow(events));
        }
        let tonight = events
            .iter()
            .find(|e| !e.all_day && e.day == self.times.day && e.start > now)
            .map(|e| {
                Row::new(
                    &e.title,
                    &format!("At {}", self.times.time(e.start)),
                    "Calendar",
                )
                .open(Source::Event, &e.id)
            });
        rows.extend(tonight);
        let due = self.dose_due();
        let doses = if self.part(Source::Medicines).is_some() {
            self.doses()
        } else {
            Vec::new()
        };
        let open = doses.iter().filter(|dose| dose.status.is_none());
        let mut left = i64::try_from(open.clone().count()).unwrap_or_default();
        rows.extend(due.or_else(|| {
            open.clone().next().map(|dose| {
                Row::new(
                    dose.name,
                    &format!("Due at {}", self.times.time(dose.ms)),
                    "Pill",
                )
                .open(Source::Medicines, dose.id)
            })
        }));
        if self.part(Source::Payments).is_some() {
            left += i64::try_from(
                self.bills()
                    .iter()
                    .filter(|bill| bill.day == self.times.day)
                    .count(),
            )
            .unwrap_or_default();
        }
        if self.part(Source::Reminders).is_some() {
            let tasks = self.tasks(Source::Reminders);
            let ticked = self
                .facts
                .iter()
                .find_map(|fact| match fact {
                    Fact::Ticked(count) => Some(*count),
                    _ => None,
                })
                .unwrap_or_default();
            left += tasks.total;
            if ticked + tasks.total > 0 {
                self.view.note = format!(
                    "{ticked} of {} ticked",
                    number(ticked + tasks.total, "reminder")
                );
            }
            for (id, title, rev, due) in tasks.rows.iter().take(2) {
                let due = self.due(*due);
                let detail = if due.is_empty() { "Today" } else { &due };
                rows.push(Self::tick(id, title, *rev, detail));
            }
        }
        rows.extend(self.bill_row(true));
        self.view.answer = if left == 0 {
            "All done".into()
        } else {
            format!("{left} left today")
        };
        self.settle(rows);
    }

    fn tomorrow(&self, events: &[Appointment]) -> Row {
        let ahead = events
            .iter()
            .filter(|e| e.day == self.times.tomorrow)
            .collect::<Vec<_>>();
        let first = ahead.iter().find(|e| !e.all_day).or(ahead.first());
        let Some(first) = first else {
            return Row::new("Nothing planned tomorrow", "", "Calendar").open(Source::Events, "");
        };
        let start = self.times.time(first.start);
        let title = if first.all_day {
            "Tomorrow, all day".to_owned()
        } else {
            format!("Tomorrow starts at {start}")
        };
        let detail = match ahead.len() - 1 {
            0 => clipped(&first.title, 60),
            more => format!("{}, then {more} more", clipped(&first.title, 40)),
        };
        Row::new(&title, &detail, "Calendar").open(Source::Event, &first.id)
    }

    fn table(&mut self, rows: Vec<Row>, button: Option<Action>) {
        self.paint("teal");
        self.view.drawing = Drawing::Rows;
        self.view.label = safe_name(
            &self.saved.title,
            "Widget",
            super::shows_numbers(self.recipe),
        );
        if rows.is_empty() && button.is_none() {
            let label = self.view.label.clone();
            self.say(&label, "Nothing to show");
            return;
        }
        let most = match self.recipe.size {
            Size::Large => 9,
            _ => 3,
        };
        if rows.len() > most {
            self.view.more = format!("{} more", rows.len() - most);
        }
        self.view.open = rows
            .iter()
            .find_map(|row| row.open.clone())
            .unwrap_or(Target::Choose);
        self.view.rows = rows.into_iter().take(most).collect();
        self.view.button = button;
        self.view.spoken = sentence(
            [self.view.label.as_str()]
                .into_iter()
                .chain(self.view.rows.iter().map(|row| row.spoken.as_str()))
                .chain([self.view.more.as_str()]),
        );
    }

    fn dated_row(&self, day: &str, text: &str, source: Source, id: &str) -> Row {
        let mut row = Row::new(text, &self.times.when(day), "").open(source, id);
        row.spoken = sentence([row.detail.as_str(), &row.text]);
        row
    }

    fn event_words(&self, event: &Appointment) -> String {
        if event.all_day {
            event.title.clone()
        } else {
            format!(
                "{}, {}",
                clipped(&event.title, 60),
                self.times.time(event.start)
            )
        }
    }

    pub(super) fn week(&mut self) {
        let now = self.times.clock.now;
        let mut rows = Vec::<(String, i64, Row)>::new();
        for part in &self.recipe.parts {
            match (part.off, part.source) {
                (false, Source::Events) => {
                    let events =
                        schedule::events(&mut self.times, self.facts, 7).unwrap_or_default();
                    rows.extend(events.iter().filter(|e| e.end > now).map(|event| {
                        let day = event.day.clone().max(self.times.day.clone());
                        let row = self.dated_row(
                            &day,
                            &self.event_words(event),
                            Source::Event,
                            &event.id,
                        );
                        (day, event.start, row)
                    }));
                }
                (false, Source::Birthdays) => {
                    rows.extend(self.birthdays(7).into_iter().map(|(day, row)| {
                        let mut row = row;
                        row.spoken = sentence([row.detail.as_str(), &row.text]);
                        row.picture = None;
                        row.icon = "";
                        (day, 0, row)
                    }));
                }
                _ => {}
            }
        }
        rows.sort_by(|a, b| (&a.0, a.1, &a.2.text).cmp(&(&b.0, b.1, &b.2.text)));
        self.table(rows.into_iter().map(|(.., row)| row).collect(), None);
    }

    pub(super) fn mix(&mut self) {
        let mut rows = Vec::new();
        let mut button = None;
        for part in self.recipe.parts.iter().filter(|part| !part.off) {
            let (found, action) = self.mixed(part);
            rows.extend(found.into_iter().map(|mut row| {
                row.icon = "";
                row.picture = None;
                row.button = None;
                row.spoken = sentence([row.detail.as_str(), &row.text]);
                row
            }));
            if button.is_none() {
                button = action.filter(|_| part.button);
            }
        }
        self.table(rows, button);
    }

    fn mixed(&mut self, part: &Part) -> (Vec<Row>, Option<Action>) {
        let id = part.item_id.as_deref().unwrap_or_default();
        let row = |word: &str, text: &str, source, id: &str| {
            Some(Row::new(text, word, "").open(source, id))
        };
        if let Some(kind) = part.source.kind() {
            return self.mixed_item(part, kind.as_str(), id);
        }
        let mut action = None;
        let rows = match part.source {
            Source::Events => {
                let events = schedule::events(&mut self.times, self.facts, 2).unwrap_or_default();
                let now = self.times.clock.now;
                events
                    .iter()
                    .filter(|e| e.end > now)
                    .take(2)
                    .map(|event| {
                        let day = event.day.clone().max(self.times.day.clone());
                        self.dated_row(&day, &self.event_words(event), Source::Event, &event.id)
                    })
                    .collect()
            }
            Source::Medicines => {
                let now = self.times.clock.now;
                let doses = self.doses();
                let next = doses.iter().find(|dose| dose.status.is_none());
                action = next
                    .filter(|dose| dose.ms <= now)
                    .map(|dose| self.take(dose));
                next.and_then(|dose| {
                    row(
                        &self.times.time(dose.ms),
                        dose.name,
                        Source::Medicines,
                        dose.id,
                    )
                })
                .into_iter()
                .collect()
            }
            Source::Birthdays => self
                .birthdays(2)
                .into_iter()
                .take(2)
                .map(|(_, row)| row)
                .collect(),
            Source::Payments => self
                .bills()
                .iter()
                .take(2)
                .map(|bill| {
                    let text = if bill.detail.is_empty() {
                        format!("{} due", bill.title)
                    } else {
                        format!("{}, {}", bill.title, bill.detail)
                    };
                    self.dated_row(&bill.day, &text, Source::Payments, &bill.id)
                })
                .collect(),
            Source::Reminders => {
                let tasks = self.tasks(Source::Reminders);
                action = Some(Action {
                    text: "Add",
                    icon: "Plus",
                    spoken: "Add a reminder".into(),
                    target: Target::Add(None),
                });
                tasks
                    .rows
                    .first()
                    .and_then(|(id, title, ..)| {
                        row(
                            &format!("{} to do", tasks.total),
                            title,
                            Source::Reminders,
                            id,
                        )
                    })
                    .into_iter()
                    .collect()
            }
            Source::Water => {
                let water = self.drunk().unwrap_or_default();
                action = Some(self.glass(water.entries));
                row(
                    "Water",
                    &format!("{} L", water.ml / 1000.0),
                    Source::Water,
                    "",
                )
                .into_iter()
                .collect()
            }
            Source::Spending => self
                .spent()
                .and_then(|(week, before, code, _)| {
                    let text = if self.recipe.show_amounts {
                        money(week, code)
                    } else {
                        self.spending_words(week, before, code)
                    };
                    row("7 days", &text, Source::Spending, "")
                })
                .into_iter()
                .collect(),
            Source::Sleep => self
                .slept()
                .and_then(|(day, minutes, _)| {
                    row(
                        &self.slept_label(day),
                        &Self::sleep_words(minutes),
                        Source::Sleep,
                        "",
                    )
                })
                .into_iter()
                .collect(),
            Source::Touch => self
                .turn()
                .and_then(|(contact, words)| {
                    let gap = words.split(" since").next().unwrap_or_default();
                    row(gap, &contact.name, Source::Person, &contact.id)
                })
                .into_iter()
                .collect(),
            _ => Vec::new(),
        };
        (rows, action)
    }

    fn mixed_item(&mut self, part: &Part, kind: &str, id: &str) -> (Vec<Row>, Option<Action>) {
        let live = self
            .facts
            .iter()
            .any(|fact| matches!(fact, Fact::Item(item) if item.id == id && item.kind == kind));
        if !live {
            let mut row = Row::new("Choose another", "Deleted", "");
            row.open = Some(Target::Choose);
            return (vec![row], None);
        }
        let Some(item) = self.item(part.source, id) else {
            return (Vec::new(), None);
        };
        let title = clipped(&item.title, 60);
        let mut action = None;
        let (word, text) = match part.source {
            Source::List | Source::Filter => {
                let total = self.tasks(part.source).total;
                action = (part.source == Source::List).then(|| Action {
                    text: "Add",
                    icon: "Plus",
                    spoken: format!("Add to {title}"),
                    target: Target::Add(part.item_id.clone()),
                });
                let word = if total == 0 {
                    "All done".into()
                } else {
                    format!("{total} to do")
                };
                (word, title)
            }
            Source::Note => {
                let text = if item.title.is_empty() {
                    item.heading.clone().unwrap_or_default()
                } else {
                    title
                };
                ("Note".into(), text)
            }
            Source::Goal => {
                let name = safe_name(&item.title, "Savings goal", self.recipe.show_amounts);
                (
                    format!("{}%", item.percent.unwrap_or_default().clamp(0, 100)),
                    name,
                )
            }
            Source::Person => match item.date.as_deref().and_then(|d| self.times.birthday(d)) {
                Some(next) => (self.gap(next.days), turning(&item.title, &next)),
                None => ("Birthday".into(), title),
            },
            Source::Event => {
                let next = schedule::dated(&self.times, self.facts, id);
                let days = next
                    .as_ref()
                    .and_then(|next| self.times.days_to(&next.day))
                    .unwrap_or_default();
                (self.gap(days), next.map_or(title, |next| next.title))
            }
            _ => return (Vec::new(), None),
        };
        let row = Row::new(&text, &word, "").open(part.source, id);
        (vec![row], action)
    }

    fn gap(&self, days: i64) -> String {
        match days {
            0 => "Today".into(),
            1 => "Tomorrow".into(),
            n if n < 0 => format!("{} ago", number(-n, "day")),
            n => number(n, "day"),
        }
    }
}
