use super::{
    LAST_HOUR, Saved,
    card::{
        Action, Bar, Dose, DoseState, Drawing, Picture, Row, Target, Tone, Widget, clipped, face,
        number, sentence,
    },
    facts::{Contact, Fact, Item, Look as Seen, Place},
    schedule::{self, Appointment, Birthday, Times, short_date, weekday},
};
use crate::{
    civil::shift_day,
    glance::instant_ms,
    handoff,
    money::{Amount, format},
};
use centraid_vault::commands::widget::{Countdown, Layout, Look, Part, Recipe, Size, Source};

/// How far ahead the dots reach.
const DOTS: u32 = 36;
/// The drawn glass: 2.5 litres stands at nine tenths of the tile.
const FULL_ML: f64 = 2500.0;
const FULL_PERCENT: f64 = 90.0;

/// An amount as a widget says it: a round one without its zeros.
pub(super) fn money(minor: i64, currency: &str) -> String {
    let places = u32::from(centraid_ontology::money::minor_units(currency));
    let unit = 10_i64.pow(places);
    let shown = if minor % unit == 0 {
        Amount::new(minor / unit, currency, 0)
    } else {
        Amount::new(minor, currency, places)
    };
    format(&shown, "en")
}

pub(super) fn safe_name(name: &str, fallback: &str, visible: bool) -> String {
    if !visible && name.chars().any(char::is_numeric) {
        fallback.to_owned()
    } else {
        name.to_owned()
    }
}

/// The member's name for a file, without its ending.
fn document_name(title: &str) -> &str {
    match title.rsplit_once('.') {
        Some((name, ending))
            if !name.trim().is_empty()
                && (1..=5).contains(&ending.len())
                && ending.chars().all(|c| c.is_ascii_alphanumeric())
                && ending.chars().any(|c| c.is_ascii_alphabetic()) =>
        {
            name
        }
        _ => title,
    }
}

fn sleep(minutes: f64) -> String {
    #[allow(clippy::cast_possible_truncation)]
    let total = minutes.round().max(0.0) as i64;
    match (total / 60, total % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m}"),
    }
}

fn percent(part: f64, whole: f64) -> u32 {
    if whole <= 0.0 {
        return 0;
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let value = (part * 100.0 / whole).round().clamp(0.0, 100.0) as u32;
    value
}

pub(super) struct Since {
    pub days: i64,
    pub spoke: Option<bool>,
}

fn since(times: &Times<'_>, contact: &Contact) -> Option<Since> {
    let zone = times.clock.zone;
    let text = |at: &Option<String>| at.as_deref().and_then(|at| instant_ms(at, zone).ok());
    let last = [
        contact.touched.map(|at| (at, true)),
        contact.photo.map(|at| (at, false)),
        contact.note.map(|at| (at, false)),
        text(&contact.event).map(|at| (at, false)),
        text(&contact.zoned_event).map(|at| (at, false)),
        text(&contact.payment).map(|at| (at, false)),
    ]
    .into_iter()
    .flatten()
    .max();
    let at = last.map_or(contact.created, |(at, _)| at);
    Some(Since {
        days: -times.days_to(&times.day_of(at))?,
        spoke: last.map(|(_, spoke)| spoke),
    })
}

/// Whose turn it is: the person furthest past the gap the member chose.
pub(super) fn overdue<'f>(times: &Times<'_>, facts: &'f [Fact]) -> Option<(&'f Contact, Since)> {
    facts
        .iter()
        .filter_map(|fact| match fact {
            Fact::Contact(contact) => Some((contact, since(times, contact)?)),
            _ => None,
        })
        .filter(|(contact, since)| since.days > contact.cadence)
        .max_by(|(a, x), (b, y)| {
            (x.days - a.cadence)
                .cmp(&(y.days - b.cadence))
                .then(b.id.cmp(&a.id))
        })
}

fn since_words(since: &Since) -> String {
    let gap = match since.days {
        days if days < 14 => number(days, "day"),
        days if days < 60 => number(days / 7, "week"),
        days if days < 730 => number(days / 30, "month"),
        days => number(days / 365, "year"),
    };
    match since.spoke {
        Some(true) => format!("{gap} since you last spoke"),
        Some(false) => format!("{gap} since you were last in touch"),
        None => "No contact yet".into(),
    }
}

fn turns(birthday: &Birthday) -> String {
    birthday
        .turns
        .map_or_else(|| "’s birthday".into(), |age| format!(" turns {age}"))
}

/// “Ana Díaz turns 41”: a long name is cut, never the words after it.
pub(super) fn turning(name: &str, birthday: &Birthday) -> String {
    clipped(name, 24) + &turns(birthday)
}

pub(super) struct DoseAt<'f> {
    pub ms: i64,
    pub id: &'f str,
    pub name: &'f str,
    pub slot: &'f str,
    pub rev: i64,
    pub status: Option<&'f str>,
}

impl DoseAt<'_> {
    pub fn due(&self, now: i64) -> bool {
        self.status.is_none() && self.ms <= now
    }

    pub fn missed(&self, now: i64) -> bool {
        self.status.is_none() && self.ms + LAST_HOUR <= now
    }
}

pub(super) struct Tasks<'f> {
    pub rows: Vec<(&'f str, &'f str, i64, Option<&'f str>)>,
    pub total: i64,
}

/// What an event is near: its people, reminders, papers and place.
#[derive(Default)]
pub(super) struct Near<'f> {
    pub guest: Option<(&'f str, &'f str, Option<&'f String>)>,
    pub birthday: Option<(String, &'f str)>,
    pub task: Option<(&'f str, &'f str, i64)>,
    pub paper: Option<(&'f str, &'f str)>,
    pub place: Place,
    pub travel: Option<i64>,
}

pub(super) struct Pen<'f, 'c> {
    pub facts: &'f [Fact],
    pub times: Times<'c>,
    pub saved: &'f Saved,
    pub recipe: &'f Recipe,
    pub view: Widget,
}

impl<'f> Pen<'f, '_> {
    pub fn paint(&mut self, own: &'static str) {
        let named = match self.recipe.look {
            Look::Terracotta => "terracotta",
            Look::Blue => "blue",
            Look::Green => "green",
            Look::Purple => "purple",
            Look::Yellow => "yellow",
            Look::Own | Look::Quiet | Look::Photo | Look::Phone => own,
        };
        self.view.ground = named;
        self.view.tone = match self.recipe.look {
            Look::Quiet => Tone::Quiet,
            Look::Phone => Tone::Phone,
            _ => Tone::Color,
        };
    }

    pub fn say(&mut self, label: &str, words: &str) {
        self.view.drawing = Drawing::Say;
        self.view.label = clipped(label, 60);
        words.clone_into(&mut self.view.answer);
        self.view.spoken = sentence([label, words]);
        self.view.empty = true;
    }

    fn opens(&mut self, source: Source, id: &str) {
        self.view.open = Target::Open(source, id.to_owned());
    }

    pub fn item(&self, source: Source, id: &str) -> Option<&'f Item> {
        let kind = source.kind()?;
        self.facts.iter().find_map(|fact| match fact {
            Fact::Item(item) if item.id == id && item.kind == kind.as_str() => Some(item),
            _ => None,
        })
    }

    fn seen(&self, id: &str) -> Option<&'f Seen> {
        self.facts.iter().find_map(|fact| match fact {
            Fact::Look(look) if look.id == id => Some(look),
            _ => None,
        })
    }

    pub fn tasks(&self, source: Source) -> Tasks<'f> {
        let mut found = Tasks {
            rows: Vec::new(),
            total: 0,
        };
        for fact in self.facts {
            match fact {
                Fact::Task(from, id, title, rev, due) if *from == source => {
                    found.rows.push((id, title, *rev, due.as_deref()));
                }
                Fact::Total(from, count) if *from == source => found.total = *count,
                _ => {}
            }
        }
        found
    }

    /// When a reminder is due, as its row says it.
    pub fn due(&self, due: Option<&str>) -> String {
        let Some(at) = due else {
            return String::new();
        };
        let Ok(ms) = instant_ms(at, self.times.clock.zone) else {
            return String::new();
        };
        let day = self.times.day_of(ms);
        if day < self.times.day {
            "Overdue".into()
        } else if day == self.times.day && at.len() > 10 {
            self.times.time(ms)
        } else {
            self.times.when(&day)
        }
    }

    pub fn tick(id: &str, title: &str, rev: i64, detail: &str) -> Row {
        let mut row = Row::new(title, detail, "").open(Source::Reminders, id);
        row.button = Some(Action {
            text: "Done",
            icon: "Check",
            spoken: format!("Complete {}", clipped(title, 80)),
            target: Target::Tick(id.to_owned(), rev),
        });
        row
    }

    fn list(&mut self, part: &Part, name: &str, own: &'static str) {
        self.paint(own);
        self.opens(part.source, part.item_id.as_deref().unwrap_or_default());
        let tasks = self.tasks(part.source);
        let medium = self.recipe.size == Size::Medium;
        let add = (part.button && medium).then(|| Action {
            text: "Add",
            icon: "Plus",
            spoken: if part.item_id.is_some() {
                format!("Add to {}", clipped(name, 80))
            } else {
                "Add a reminder".into()
            },
            target: Target::Add(part.item_id.clone()),
        });
        let nothing = if part.source == Source::Reminders {
            "Nothing due"
        } else {
            "All done"
        };
        if tasks.total == 0 && add.is_none() {
            self.say(name, nothing);
            return;
        }
        for (id, title, rev, due) in tasks.rows.iter().take(3) {
            let detail = if medium {
                self.due(*due)
            } else {
                String::new()
            };
            self.view.rows.push(Self::tick(id, title, *rev, &detail));
        }
        self.view.drawing = Drawing::List;
        self.view.label = clipped(name, 60);
        self.view.button = add;
        if tasks.total == 0 {
            self.view.note = nothing.into();
            self.view.spoken = sentence([name, nothing]);
            self.view.empty = true;
            return;
        }
        self.view.answer = tasks.total.to_string();
        let more = tasks.total - i64::try_from(self.view.rows.len()).unwrap_or(3);
        if more > 0 {
            self.view.more = format!("{more} more");
        }
        self.view.spoken = sentence([
            name,
            &format!("{} to do", tasks.total),
            &tasks
                .rows
                .iter()
                .take(3)
                .map(|(_, title, ..)| *title)
                .collect::<Vec<_>>()
                .join(", "),
        ]);
    }

    fn note(&mut self, id: &str, item: &Item) {
        self.paint("yellow");
        self.opens(Source::Note, id);
        let words = centraid_vault::rich_text::parse(item.text.as_deref().unwrap_or_default())
            .iter()
            .map(centraid_vault::rich_text::Line::words)
            .filter(|line| !line.trim().is_empty())
            .take(8)
            .collect::<Vec<_>>()
            .join("\n");
        let title = if item.title.is_empty() {
            item.heading.as_deref().unwrap_or("Note")
        } else {
            &item.title
        };
        let words = if words.is_empty() { title } else { &words };
        self.view.drawing = Drawing::Paper;
        self.view.answer = words.chars().take(400).collect();
        self.view.spoken = sentence([title, &clipped(words, 220)]);
    }

    fn picture(&self, id: &str, name: &str) -> Picture {
        let hash = self.seen(id).and_then(|look| look.hash.as_ref());
        face(name, hash)
    }

    fn birthday(&mut self, id: &str, name: &str, born: Option<&str>, picture: Picture) {
        self.paint("purple");
        self.opens(Source::Person, id);
        let Some(next) = born.and_then(|date| self.times.birthday(date)) else {
            self.say(name, "Add a birthday");
            return;
        };
        let turns = turns(&next);
        let when = self.days(next.days);
        self.view.spoken = match next.days {
            0 | 1 => format!("{name}{turns} {}", when.to_lowercase()),
            _ => format!("{name}{turns} in {when}"),
        };
        self.view.label = clipped(name, 60);
        let filled = self.recipe.look == Look::Photo && !picture.hash.is_empty();
        self.view.picture = Some(picture);
        if filled {
            self.view.drawing = Drawing::Photo;
            self.view.label_tail = format!("{turns}, {}", when.to_lowercase());
        } else {
            self.view.drawing = Drawing::Face;
            self.view.label_tail = turns;
            self.view.answer = when;
        }
    }

    fn days(&self, days: i64) -> String {
        match days {
            0 => "Today".into(),
            1 => "Tomorrow".into(),
            n if n > 1 => number(n, "day"),
            n => format!("{} ago", number(-n, "day")),
        }
    }

    /// `name` and `tail` are what the days run to: “Goa”, “Ravi” and “ turns 41”.
    fn count(
        &mut self,
        own: &'static str,
        (name, tail): (&str, &str),
        days: i64,
        day: &str,
        ongoing: bool,
        shown: &Countdown,
    ) {
        self.paint(own);
        let medium = self.recipe.size == Size::Medium;
        self.view.drawing = Drawing::Count;
        self.view.label = clipped(name, 60);
        self.view.label_tail = format!("{tail}{}", if days > 1 { " in" } else { "" });
        self.view.answer = if ongoing {
            "Now".into()
        } else {
            self.days(days)
        };
        let date = short_date(day).unwrap_or_default();
        let when = if days > 1 {
            format!("{name}{tail} in {}", self.view.answer)
        } else {
            format!("{name}{tail}, {}", self.view.answer.to_lowercase())
        };
        self.view.spoken = sentence([when.as_str(), &date]);
        if shown.date && (medium || !shown.dots) {
            self.view.note = date;
        }
        if shown.dots {
            let left = u32::try_from(days.max(0)).unwrap_or(DOTS).min(DOTS);
            self.view.dots = Some((left, DOTS));
        }
        if let Some(list) = shown.list_id.as_deref().filter(|_| medium)
            && self.item(Source::List, list).is_some()
        {
            let tasks = self.tasks(Source::List);
            let heading = if tasks.total == 0 {
                "All done".to_owned()
            } else {
                format!("{} left to do", tasks.total)
            };
            self.view.spoken = sentence([self.view.spoken.as_str(), &heading]);
            self.view.heading = Some(heading);
            self.view.rows = tasks
                .rows
                .iter()
                .take(3)
                .map(|(id, title, rev, _)| Self::tick(id, title, *rev, ""))
                .collect();
        }
    }

    fn event(&mut self, id: &str, shown: &Countdown) {
        let cancelled = self.facts.iter().find_map(|fact| match fact {
            Fact::Dated(event, off) if event.id == id => Some((event.title.as_str(), *off)),
            _ => None,
        });
        let Some((title, cancelled)) = cancelled else {
            self.view.gone();
            return;
        };
        self.opens(Source::Event, id);
        if cancelled {
            self.paint("terracotta");
            self.say(title, "Canceled");
            return;
        }
        let Some(next) = schedule::dated(&self.times, self.facts, id) else {
            self.paint("terracotta");
            self.say(title, "No more dates");
            return;
        };
        self.times.change(next.start);
        self.times.change(next.end);
        let ongoing = next.start <= self.times.clock.now
            && self.times.clock.now < next.end
            && next.day < self.times.day;
        let last = if next.end <= self.times.clock.now {
            self.times.day_of(next.end.max(next.start + 1) - 1)
        } else {
            next.day.clone()
        };
        let days = self.times.days_to(&last).unwrap_or_default();
        let name = (next.title.as_str(), "");
        self.count("terracotta", name, days, &next.day, ongoing, shown);
    }

    fn goal(&mut self, part: &Part, item: &Item) {
        let shown = self.recipe.show_amounts;
        let name = safe_name(&item.title, "Savings goal", shown);
        self.opens(Source::Goal, &item.id);
        if let Some(countdown) = &part.countdown {
            let Some(day) = item.date.as_deref() else {
                self.paint("navy");
                self.say(&name, "Add a date to this goal");
                return;
            };
            let days = self.times.days_to(day).unwrap_or_default();
            self.count("navy", (&name, ""), days, day, false, countdown);
            return;
        }
        self.paint("navy");
        let saved = u32::try_from(item.percent.unwrap_or_default().clamp(0, 100)).unwrap_or(0);
        self.view.drawing = Drawing::Ring;
        self.view.percent = saved;
        self.view.answer = format!("{saved}%");
        self.view.label = clipped(&name, 40);
        if let (true, Some(currency), Some(minor)) = (shown, &item.currency, item.saved) {
            self.view.note = money(minor, currency);
        }
        self.view.spoken = sentence([
            name.as_str(),
            &format!("{saved} percent saved"),
            &self.view.note,
        ]);
    }

    fn photo(&mut self, id: &str, (name, tail): (String, String)) {
        self.view.drawing = Drawing::Photo;
        self.view.picture = Some(Picture {
            photo: id.to_owned(),
            ..Picture::default()
        });
        self.view.spoken = format!("A photo. {name}{tail}");
        self.view.label = clipped(&name, 60);
        self.view.label_tail = tail;
    }

    fn taken(&self, look: &Seen) -> Option<String> {
        let at = look.taken?;
        Some(match look.offset_min {
            Some(offset) => centraid_vault::clock::format_iso_ms(at + offset * 60_000)
                .get(..10)?
                .to_owned(),
            None => self.times.day_of(at),
        })
    }

    fn picture_of(&mut self, source: Source, item: &Item) {
        self.paint("teal");
        self.opens(source, &item.id);
        let Some((look, photo)) = self
            .seen(&item.id)
            .and_then(|look| Some((look, look.photo.as_deref()?)))
        else {
            self.say(&item.title, "No photos yet");
            return;
        };
        let day = self.taken(look);
        let year = |day: &str| day.get(..4)?.parse::<i64>().ok();
        let years = day
            .as_deref()
            .and_then(year)
            .zip(year(&self.times.day))
            .map_or(0, |(then, now)| now - then);
        let place = look.place.as_deref().unwrap_or_default();
        let caption = match (source, place) {
            (Source::Photo, "") if years < 1 => {
                let day = day.as_deref().and_then(short_date);
                (day.unwrap_or_else(|| "A photo".into()), String::new())
            }
            (Source::Photo, place) => years_ago(place, years),
            _ => years_ago(&item.title, years),
        };
        self.photo(photo, caption);
    }

    fn memories(&mut self) {
        self.paint("teal");
        let day = self.times.day.clone();
        let found = self.facts.iter().find_map(|fact| match fact {
            Fact::Memory(id, place, years) => Some((id, place, *years)),
            _ => None,
        });
        let Some((id, place, years)) = found else {
            self.opens(Source::Album, "");
            self.say("On this day", "No photos from this day");
            return;
        };
        let year = day
            .get(..4)
            .and_then(|year| year.parse::<i64>().ok())
            .unwrap_or_default()
            - years;
        self.opens(
            Source::Memories,
            &format!("{year:04}{}", day.get(4..).unwrap_or_default()),
        );
        self.photo(id, years_ago(place.as_deref().unwrap_or_default(), years));
    }

    fn document(&mut self, item: &Item) {
        self.paint("teal");
        self.opens(Source::Document, &item.id);
        let name = document_name(&item.title);
        let name = if name.trim().is_empty() {
            "Document"
        } else {
            name
        };
        let look = self.seen(&item.id);
        self.view.drawing = Drawing::Page;
        self.view.label = clipped(name, 60);
        self.view.picture = Some(Picture {
            hash: look.and_then(|l| l.hash.clone()).unwrap_or_default(),
            media_type: look.and_then(|l| l.media_type.clone()).unwrap_or_default(),
            ..Picture::default()
        });
        self.view.spoken = format!("Open {name}");
    }

    pub fn litres(&self) -> Option<(f64, i64)> {
        self.facts.iter().find_map(|fact| match fact {
            Fact::Water(ml, count) => Some((*ml, *count)),
            _ => None,
        })
    }

    pub fn glass(&self, count: i64) -> Action {
        Action {
            text: "Glass",
            icon: "Plus",
            spoken: "Add a glass of water".into(),
            target: Target::Glass(self.times.day.clone(), count),
        }
    }

    fn water(&mut self, part: &Part) {
        self.paint("water");
        self.opens(Source::Water, "");
        let (ml, count) = self.litres().unwrap_or_default();
        self.view.drawing = Drawing::Level;
        self.view.label = "Water".into();
        self.view.answer = format!("{} L", ml / 1000.0);
        self.view.percent = percent(ml.min(FULL_ML) * FULL_PERCENT / 100.0, FULL_ML);
        self.view.button = part.button.then(|| self.glass(count));
        self.view.spoken = format!("Water today, {} litres", ml / 1000.0);
        self.view.empty = count == 0;
    }

    pub fn doses(&mut self) -> Vec<DoseAt<'f>> {
        let mut doses = Vec::new();
        for fact in self.facts {
            let Fact::Medicine(medicine) = fact else {
                continue;
            };
            if !medicine.plan.on(&self.times.day) {
                continue;
            }
            for slot in &medicine.plan.times {
                let at = format!("{}T{slot}", self.times.day);
                let Ok(ms) = instant_ms(&at, self.times.clock.zone) else {
                    continue;
                };
                let status = medicine
                    .recorded
                    .split(',')
                    .filter_map(|value| value.split_once(' '))
                    .find(|(at, _)| at == slot)
                    .map(|(_, status)| status);
                if status.is_none() {
                    self.times.change(ms);
                    self.times.change(ms + LAST_HOUR);
                }
                doses.push(DoseAt {
                    ms,
                    id: &medicine.id,
                    name: &medicine.name,
                    slot,
                    rev: medicine.rev,
                    status,
                });
            }
        }
        doses.sort_by(|a, b| (a.ms, a.name, a.id).cmp(&(b.ms, b.name, b.id)));
        doses
    }

    /// “Next at 14:00”, then “Due at 14:00”, and an hour later “Was due at 14:00”.
    pub fn dose_words(&self, dose: &DoseAt<'_>) -> String {
        let now = self.times.clock.now;
        let word = if dose.missed(now) {
            "Was due"
        } else if dose.due(now) {
            "Due"
        } else {
            "Next"
        };
        format!("{word} at {}", self.times.time(dose.ms))
    }

    pub fn take(&self, dose: &DoseAt<'_>) -> Action {
        Action {
            text: "Taken",
            icon: "Check",
            spoken: format!(
                "Mark {} at {} taken",
                clipped(dose.name, 80),
                self.times.time(dose.ms)
            ),
            target: Target::Taken(
                dose.id.to_owned(),
                dose.rev,
                self.times.day.clone(),
                dose.slot.to_owned(),
            ),
        }
    }

    fn medicines(&mut self, part: &Part) {
        self.paint("rose");
        self.opens(Source::Medicines, "");
        let doses = self.doses();
        if doses.is_empty() {
            self.say("Medicines", "None today");
            return;
        }
        let now = self.times.clock.now;
        let next = doses.iter().position(|dose| dose.status.is_none());
        self.view.drawing = Drawing::Doses;
        if let Some(dose) = next.map(|at| &doses[at]) {
            let words = self.dose_words(dose);
            let missed = doses.iter().filter(|dose| dose.missed(now)).count();
            let said = words[..1].to_lowercase() + &words[1..];
            self.view.spoken = match missed {
                0 => format!("{}, {said}", dose.name),
                n => format!("{}, {said}, {n} missed", dose.name),
            };
            self.view.label = words;
            self.view.answer = clipped(dose.name, 60);
            self.view.button = (dose.due(now) && part.button).then(|| self.take(dose));
        } else {
            self.view.label = "Today".into();
            self.view.answer = "None left".into();
            self.view.spoken = "Medicines today, none left".into();
        }
        let from = next
            .unwrap_or(doses.len())
            .saturating_sub(1)
            .min(doses.len().saturating_sub(4));
        self.view.doses = doses
            .iter()
            .enumerate()
            .skip(from)
            .take(4)
            .map(|(at, dose)| Dose {
                label: self.times.hour(dose.slot),
                state: match dose.status {
                    Some("taken") => DoseState::Taken,
                    Some(_) => DoseState::Skipped,
                    None if !dose.due(now) => DoseState::Later,
                    None if next == Some(at) => DoseState::Now,
                    None => DoseState::Due,
                },
            })
            .collect();
    }

    pub fn near(&self, event: &Appointment) -> Near<'f> {
        let mut near = Near {
            place: event.place.clone(),
            ..Near::default()
        };
        for fact in self.facts {
            match fact {
                Fact::Place(id, place, travel) if *id == event.id => {
                    if near.place.name.is_none() && near.place.at.is_none() {
                        near.place = place.clone();
                    }
                    near.travel = travel.filter(|minutes| *minutes > 0);
                }
                Fact::Guest {
                    event: at,
                    name,
                    id,
                    avatar,
                    birthday,
                } if *at == event.id => {
                    if near
                        .guest
                        .is_none_or(|(_, _, held)| held.is_none() && avatar.is_some())
                    {
                        near.guest = Some((id, name, avatar.as_ref()));
                    }
                    if near.birthday.is_none()
                        && let Some(next) = birthday.as_deref().and_then(|d| self.times.birthday(d))
                        && next.day == event.day
                    {
                        near.birthday = Some((turning(name, &next), id));
                    }
                }
                Fact::About(at, title, id, rev) if *at == event.id && near.task.is_none() => {
                    near.task = Some((id, title, *rev));
                }
                Fact::Paper(at, title, id) if *at == event.id && near.paper.is_none() => {
                    near.paper = Some((id, document_name(title)));
                }
                _ => {}
            }
        }
        near
    }

    pub fn directions(event: &Appointment, near: &Near<'_>) -> Option<Action> {
        let to = handoff::destination(near.place.name.as_deref(), near.place.at)?;
        Some(Action {
            text: "Directions",
            icon: "MapPin",
            spoken: format!("Directions to {}", clipped(&event.title, 80)),
            target: Target::Directions(event.id.clone(), to),
        })
    }

    /// The next thing with a time, then one running now, then one that lasts the day.
    pub fn upcoming(&self, events: &[Appointment]) -> Option<Appointment> {
        let now = self.times.clock.now;
        let today = &self.times.day;
        let timed = |event: &&Appointment| !event.all_day;
        let first = events
            .iter()
            .filter(timed)
            .find(|e| e.start > now && e.day == *today)
            .or_else(|| events.iter().filter(timed).find(|e| e.end > now))
            .or_else(|| events.iter().find(|e| e.end > now))?;
        Some(first.clone())
    }

    fn next(&mut self, part: &Part) {
        self.paint("blue");
        self.opens(Source::Events, "");
        let events = schedule::events(&mut self.times, self.facts, 2).unwrap_or_default();
        let Some(event) = self.upcoming(&events) else {
            self.say("Next up", "Nothing else today");
            return;
        };
        let now = self.times.clock.now;
        let near = self.near(&event);
        let medium = self.recipe.size == Size::Medium;
        let today = event.day <= self.times.day;
        let day = self.times.when(&event.day);
        let start = self.times.time(event.start);
        let last_hour = event.start > now && event.start - now <= LAST_HOUR;
        self.opens(Source::Event, &event.id);
        self.view.drawing = Drawing::Next;
        self.view.picture = near.guest.map(|(_, name, hash)| face(name, hash));
        let title = clipped(&event.title, 60);
        let (label, answer) = if event.all_day {
            (
                if today { "Today".into() } else { day.clone() },
                "All day".into(),
            )
        } else if event.start <= now {
            ("Now, until".into(), self.times.time(event.end))
        } else if last_hour {
            (start.clone(), String::new())
        } else {
            (
                if today { "Next".into() } else { day.clone() },
                start.clone(),
            )
        };
        self.view.spoken = if event.all_day {
            format!("{title}, {} all day", day.to_lowercase())
        } else if event.start <= now {
            format!("{title}, until {}", self.times.time(event.end))
        } else if today {
            format!("{title} at {start}")
        } else {
            format!("{title}, {} at {start}", day.to_lowercase())
        };
        if !medium {
            self.view.label = label;
            self.view.answer = answer;
            self.view.note = title;
            if last_hour {
                self.view.answer_until = event.start;
            }
            return;
        }
        self.view.answer = title;
        self.view.label = if event.all_day {
            format!("{day}, all day")
        } else if event.start <= now {
            format!("Until {}", self.times.time(event.end))
        } else if last_hour {
            self.view.label_until = event.start;
            "In ".into()
        } else if today {
            format!("At {start}")
        } else {
            format!("{day}, {start}")
        };
        self.view.button = part
            .button
            .then(|| Self::directions(&event, &near))
            .flatten();
        self.view.rows = self.near_rows(&event, &near);
        let place = self.place_row(&event, &near);
        self.view.rows.truncate(2);
        self.view.rows.extend(place);
    }

    /// A birthday, an open reminder and a paper that belong to this event.
    pub fn near_rows(&self, event: &Appointment, near: &Near<'_>) -> Vec<Row> {
        let mut rows = Vec::new();
        if let Some((words, id)) = &near.birthday {
            let day = self.times.when(&event.day).to_lowercase();
            rows.push(Row::new(&format!("{words} {day}"), "", "Gift").open(Source::Person, id));
        }
        if let Some((id, title, _)) = near.task {
            rows.push(Row::new(title, "", "Circle").open(Source::Reminders, id));
        }
        if let Some((id, title)) = near.paper {
            rows.push(Row::new(title, "", "FileText").open(Source::Document, id));
        }
        rows
    }

    fn place_row(&self, event: &Appointment, near: &Near<'_>) -> Option<Row> {
        let place = near
            .place
            .name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty() && !name.contains("://"));
        let time = self.times.time(event.start);
        let row = match (place, event.all_day) {
            (Some(place), true) => Row::new(place, "", "MapPin"),
            (Some(place), false) => {
                Row::new(&format!("{}, {time}", clipped(place, 60)), "", "MapPin")
            }
            (None, true) => return None,
            (None, false) if event.end > event.start => Row::new(
                &format!("{time} to {}", self.times.time(event.end)),
                "",
                "Clock",
            ),
            (None, false) => Row::new(&time, "", "Clock"),
        };
        Some(row.open(Source::Event, &event.id))
    }

    fn next_birthday(&mut self) {
        self.paint("purple");
        self.opens(Source::Birthdays, "");
        let first = self
            .facts
            .iter()
            .filter_map(|fact| match fact {
                Fact::Birthday(id, name, date, hash) => {
                    Some((self.times.birthday(date)?.days, id, name, date, hash))
                }
                _ => None,
            })
            .min_by_key(|(days, id, ..)| (*days, *id));
        match first {
            Some((_, id, name, date, hash)) => {
                self.birthday(id, name, Some(date), face(name, hash.as_ref()));
            }
            None => self.say("Birthdays", "No birthdays yet"),
        }
    }

    pub fn spent(&self) -> Option<(i64, i64, &'f str, [i64; 7])> {
        let mut days = [0; 7];
        let mut before = 0;
        let mut currency = None;
        for fact in self.facts {
            let Fact::Spent(code, day, minor) = fact else {
                continue;
            };
            currency = Some(code.as_str());
            match self.times.days_to(day) {
                Some(back @ -6..=0) => {
                    days[usize::try_from(back + 6).unwrap_or_default()] = *minor;
                }
                Some(_) => before += minor,
                None => {}
            }
        }
        Some((days.iter().sum(), before, currency?, days))
    }

    pub fn spending_words(&self, week: i64, before: i64, currency: &str) -> String {
        let gap = week - before;
        let than = match gap.signum() {
            -1 => "less than the week before",
            0 => "the same as the week before",
            _ => "more than the week before",
        };
        if gap != 0 && self.recipe.show_amounts {
            return format!("{} {than}", money(gap.abs(), currency));
        }
        let mut words = than.to_owned();
        words[..1].make_ascii_uppercase();
        words
    }

    fn week_bars(&self, values: &[f64; 7]) -> Vec<Bar> {
        let most = values.iter().copied().fold(0.0, f64::max);
        (0..7)
            .zip(values)
            .map(|(index, value)| Bar {
                value: percent(*value, most),
                label: shift_day(&self.times.day, index - 6)
                    .and_then(|day| weekday(&day)?.get(..1).map(str::to_owned))
                    .unwrap_or_default(),
                now: index == 6,
            })
            .collect()
    }

    fn spending(&mut self) {
        self.paint("navy");
        self.opens(Source::Spending, "");
        let Some((week, before, currency, days)) = self.spent() else {
            self.say("Last 7 days", "Nothing spent yet");
            return;
        };
        self.view.drawing = Drawing::Bars;
        self.view.label = "Last 7 days".into();
        self.view.note = self.spending_words(week, before, currency);
        if self.recipe.show_amounts {
            self.view.answer = money(week, currency);
        }
        #[allow(clippy::cast_precision_loss)]
        let values = days.map(|minor| minor as f64);
        self.view.bars = self.week_bars(&values);
        self.view.spoken = sentence([
            "Spending in the last 7 days",
            &self.view.answer,
            &self.view.note,
        ]);
    }

    pub fn slept(&self) -> Option<(&'f str, f64, [f64; 7])> {
        let mut nights = [0.0; 7];
        let mut last = None;
        for fact in self.facts {
            let Fact::Slept(day, minutes) = fact else {
                continue;
            };
            if let Some(back @ -6..=0) = self.times.days_to(day) {
                nights[usize::try_from(back + 6).unwrap_or_default()] = *minutes;
                last = Some((day.as_str(), *minutes));
            }
        }
        last.map(|(day, minutes)| (day, minutes, nights))
    }

    pub fn slept_label(&self, day: &str) -> String {
        if day == self.times.day {
            "Slept".into()
        } else {
            format!("Slept, {}", weekday(day).unwrap_or(day))
        }
    }

    fn sleep(&mut self) {
        self.paint("night");
        self.opens(Source::Sleep, "");
        let Some((day, minutes, nights)) = self.slept() else {
            self.say("Sleep", "No nights yet");
            return;
        };
        self.view.drawing = Drawing::Bars;
        self.view.sky = super::card::Sky::Moon;
        self.view.label = self.slept_label(day);
        self.view.answer = sleep(minutes);
        self.view.bars = self.week_bars(&nights);
        let latest = self.times.days_to(day).unwrap_or_default() + 6;
        for (index, bar) in (0..).zip(&mut self.view.bars) {
            bar.now = index == latest;
        }
        self.view.spoken = format!("{} {}", self.view.label, self.view.answer);
    }

    pub fn sleep_words(minutes: f64) -> String {
        sleep(minutes)
    }

    pub fn turn(&self) -> Option<(&'f Contact, String)> {
        overdue(&self.times, self.facts).map(|(contact, since)| (contact, since_words(&since)))
    }

    fn touch(&mut self, part: &Part) {
        self.paint("purple");
        self.opens(Source::Touch, "");
        let Some((contact, words)) = self.turn() else {
            self.say("Stay in touch", "Nobody is overdue");
            return;
        };
        let reach = self.facts.iter().find_map(|fact| match fact {
            Fact::Reach(id, phone, avatar) if *id == contact.id => {
                Some((phone.as_deref(), avatar.as_ref()))
            }
            _ => None,
        });
        self.opens(Source::Person, &contact.id);
        self.view.drawing = Drawing::Touch;
        self.view.label = clipped(&contact.name, 40);
        self.view.picture = Some(face(&contact.name, reach.and_then(|(_, avatar)| avatar)));
        self.view.spoken = sentence([contact.name.as_str(), &words]);
        self.view.note = words;
        self.view.button = reach
            .and_then(|(phone, _)| handoff::dialled(phone?))
            .filter(|_| part.button)
            .map(|phone| Action {
                text: "Call",
                icon: "Call",
                spoken: format!("Call {}", clipped(&contact.name, 80)),
                target: Target::Call(contact.id.clone(), phone),
            });
    }

    fn single(&mut self, part: &Part) {
        if let (Source::Event, Some(id), Some(shown)) =
            (part.source, &part.item_id, &part.countdown)
        {
            self.event(id, shown);
            return;
        }
        if let Some(id) = part.item_id.as_deref() {
            let Some(item) = self.item(part.source, id) else {
                self.view.gone();
                return;
            };
            match part.source {
                Source::List => {
                    let color = self.seen(id).and_then(|look| look.color.as_deref());
                    self.list(part, &item.title, list_ground(color));
                }
                Source::Filter => self.list(part, &item.title, "green"),
                Source::Note => self.note(id, item),
                Source::Person => {
                    if let Some(shown) = &part.countdown
                        && let Some(next) =
                            item.date.as_deref().and_then(|d| self.times.birthday(d))
                    {
                        self.opens(Source::Person, id);
                        let turns = turns(&next);
                        let name = (item.title.as_str(), turns.as_str());
                        self.count("purple", name, next.days, &next.day, false, shown);
                    } else {
                        let picture = self.picture(id, &item.title);
                        self.birthday(id, &item.title, item.date.as_deref(), picture);
                    }
                }
                Source::Album | Source::Photo => self.picture_of(part.source, item),
                Source::Goal => self.goal(part, item),
                Source::Document => self.document(item),
                _ => {}
            }
            return;
        }
        match part.source {
            Source::Water => self.water(part),
            Source::Medicines => self.medicines(part),
            Source::Events => self.next(part),
            Source::Birthdays => self.next_birthday(),
            Source::Reminders => self.list(part, "Today", "green"),
            Source::Spending => self.spending(),
            Source::Sleep => self.sleep(),
            Source::Touch => self.touch(part),
            Source::Memories => self.memories(),
            _ => {}
        }
    }
}

/// A name and how long ago it was: “Goa” and “, 3 years ago”.
fn years_ago(what: &str, years: i64) -> (String, String) {
    let name = match (what.trim(), years) {
        ("", n) if n < 1 => "A photo".into(),
        ("", 1) => "A year ago".into(),
        ("", n) => format!("{n} years ago"),
        (what, _) => what.to_owned(),
    };
    let tail = match years {
        n if n < 1 || what.trim().is_empty() => String::new(),
        1 => ", a year ago".into(),
        n => format!(", {n} years ago"),
    };
    (name, tail)
}

fn list_ground(color: Option<&str>) -> &'static str {
    match color {
        Some("blue" | "slate") => "blue",
        Some("mustard" | "amber" | "ochre") => "yellow",
        Some("violet" | "orchid") => "purple",
        Some("petrol" | "teal") => "teal",
        Some("indigo") => "navy",
        Some("graphite") => "night",
        Some("raspberry" | "rose") => "rose",
        _ => "green",
    }
}

pub(super) fn draw(facts: &[Fact], clock: &super::Clock<'_>, saved: &Saved) -> Widget {
    let Some(times) = Times::new(clock) else {
        return Widget::missing(saved);
    };
    let recipe = &saved.recipe;
    let mut view = Widget::blank(recipe.size);
    view.version = facts
        .iter()
        .find_map(|fact| match fact {
            Fact::Writes(writes) => Some(*writes),
            _ => None,
        })
        .unwrap_or_default();
    let mut pen = Pen {
        facts,
        times,
        saved,
        recipe,
        view,
    };
    match recipe.layout {
        Layout::Single => {
            for part in &recipe.parts {
                pen.view = Widget {
                    version: pen.view.version,
                    ..Widget::blank(recipe.size)
                };
                pen.single(part);
                if !pen.view.empty {
                    break;
                }
            }
        }
        Layout::MyDay => pen.my_day(),
        Layout::Week => pen.week(),
        Layout::Mix => pen.mix(),
    }
    let Pen {
        times, mut view, ..
    } = pen;
    view.refresh = times.changes.into_iter().collect();
    view
}
