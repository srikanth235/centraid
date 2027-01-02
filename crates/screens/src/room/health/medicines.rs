use centraid_domain::apps::health::medicine as reads;
use centraid_vault::commands::medicine::Plan;
use centraid_vault::time::FireZone;
use centraid_vault::time::recurrence::parse_instant_ms;
use centraid_vault::time::rrule::{Freq, parse};

use super::super::door::Refused;
use super::super::screen::Nav;
use super::*;
use crate::kit::civil;

pub(super) const MEDICINES: &str = "health/medicines";
const NEW: &str = "health/medicines/new";
const PAGE: usize = 200;
/// A dose may be recorded this long before it is due.
const EARLY_MS: i64 = 60 * 60 * 1_000;
const MOST_TIMES: usize = 24;
const DAILY: &str = "FREQ=DAILY";
const OTHER_DAY: &str = "FREQ=DAILY;INTERVAL=2";
/// Monday first, each with a day that falls on it.
const WEEKDAYS: [(&str, &str); 7] = [
    ("MO", "2024-01-01"),
    ("TU", "2024-01-02"),
    ("WE", "2024-01-03"),
    ("TH", "2024-01-04"),
    ("FR", "2024-01-05"),
    ("SA", "2024-01-06"),
    ("SU", "2024-01-07"),
];

pub(super) fn registry() -> Registry {
    Registry::new()
        .exact(MEDICINES, || Box::new(MedicinesRoom::default()))
        .exact(NEW, || Box::new(MedicineForm::new(None)))
        .with(Box::new(|key| {
            let id = key
                .strip_prefix("health/medicines/")?
                .strip_suffix("/edit")?;
            Some(Box::new(MedicineForm::new(Some(id))))
        }))
}

fn zone(door: &dyn Door) -> FireZone {
    door.time_zone().unwrap_or_else(|| {
        FireZone::named("UTC").expect("UTC is in every zone database this build carries")
    })
}

/// The days a weekly rule names, or nothing when it is more than days of the week.
fn weekdays(rule: &str) -> Option<Vec<&'static str>> {
    let rule = parse(rule)?;
    (rule.freq == Freq::Weekly && rule.interval == 1 && !rule.by_day.is_empty()).then(|| {
        WEEKDAYS
            .into_iter()
            .map(|(token, _)| token)
            .filter(|token| rule.by_day.iter().any(|day| day.token() == *token))
            .collect()
    })
}

/// "Every morning", "Twice a day", "Mon and Thu, every evening".
fn often(plan: &Plan) -> String {
    let times = match plan.times.as_slice() {
        [one] => match one.as_str() {
            time if ("04:00".."12:00").contains(&time) => words::often_morning(EN),
            time if ("12:00".."17:00").contains(&time) => words::often_afternoon(EN),
            time if ("17:00".."21:00").contains(&time) => words::often_evening(EN),
            _ => words::often_night(EN),
        },
        [_, _] => words::often_twice(EN),
        many => words::often_times(EN, many.len() as u64),
    };
    let days = if let Some(days) = weekdays(&plan.rule) {
        let days: Vec<String> = WEEKDAYS
            .iter()
            .filter(|(token, _)| days.contains(token))
            .map(|(_, day)| civil::weekday_short(EN, day))
            .collect();
        crate::strings::calendar::and_list(EN, &days)
    } else if parse(&plan.rule) == parse(DAILY) {
        return times;
    } else if parse(&plan.rule) == parse(OTHER_DAY) {
        words::often_other_day(EN)
    } else {
        super::super::schedule_words::repeat(EN, &plan.rule)
    };
    if plan.times.len() == 1 {
        return days;
    }
    fill(
        &words::often_on(EN),
        &[("days", &days), ("times", &times.to_lowercase())],
    )
}

fn joined(parts: &[&str]) -> String {
    let parts: Vec<&str> = parts
        .iter()
        .copied()
        .filter(|part| !part.trim().is_empty())
        .collect();
    parts.join(" · ")
}

fn due_now(door: &dyn Door, dose: &reads::Dose) -> bool {
    dose.recorded.is_none()
        && parse_instant_ms(&dose.due).is_some_and(|due| due <= door.now_ms() + EARLY_MS)
}

fn listed(
    b: &mut Build<'_>,
    loaded: usize,
) -> Result<centraid_domain::read::Answer<reads::Medicine>, Refused> {
    let args = Args::new().day("day", b.door.today()).text("query", "");
    b.reload(&reads::DAY, &args, loaded.max(PAGE))
}

pub(super) fn summary(b: &mut Build<'_>) -> Option<(String, String)> {
    if !first::holds(b, "medicine") {
        return None;
    }
    let zone = zone(b.door);
    let due = listed(b, 0)
        .ok()?
        .rows
        .iter()
        .flat_map(|medicine| medicine.doses(&zone))
        .filter(|dose| due_now(b.door, dose))
        .count();
    let meta = if due > 0 {
        words::doses_due(EN, due as u64)
    } else {
        String::new()
    };
    Some((words::medicines_title(EN), meta))
}

#[derive(Default)]
struct MedicinesRoom {
    loaded: usize,
}

struct Due<'a> {
    medicine: &'a reads::Medicine,
    dose: reads::Dose,
}

impl Due<'_> {
    fn amount(&self) -> String {
        let plan = &self.medicine.plan;
        joined(&[&plan.dose, plan.note.as_deref().unwrap_or_default()])
    }

    fn row(&self, b: &mut Build<'_>, meta: &str) -> blocks::Row {
        let id = format!("dose/{}/{}", self.medicine.id, self.dose.slot);
        blocks::still_row(&mut b.sel, &id, &self.medicine.title)
            .meta(meta)
            .mark(blocks::tinted_glyph_mark("Pill", "app.health"))
    }

    fn keys(&self, b: &mut Build<'_>) -> wire::RoomBlock {
        let of = format!("{}/{}", self.medicine.id, self.dose.slot);
        let mut key = |status: &str, label: String| {
            let id = format!("{status}/{of}");
            blocks::action(&mut b.sel, &id, &label, "", Handler::Tag(id.clone()))
        };
        let skip = key("skipped", words::dose_skip(EN));
        let mut taken = key("taken", words::dose_taken(EN));
        taken.primary = true;
        blocks::action_pills(vec![skip, taken])
    }

    fn recorded(&self, door: &dyn Door) -> (String, wire::RoomTone) {
        let Some(decision) = &self.dose.recorded else {
            return (door.time_at(&self.dose.slot), wire::RoomTone::Neutral);
        };
        if decision.status == reads::Status::Skipped {
            return (words::dose_skipped(EN), wire::RoomTone::Neutral);
        }
        let at = centraid_vault::clock::format_iso_ms(decision.at);
        let time = door.clock_at(&door.wall_time(&at).unwrap_or_default());
        (
            fill(&words::dose_taken_at(EN), &[("time", &time)]),
            wire::RoomTone::Net,
        )
    }
}

fn now_section(b: &mut Build<'_>, due: &[&Due<'_>]) -> Option<wire::RoomBlock> {
    let first = due.first()?;
    let same = due.iter().all(|each| each.dose.slot == first.dose.slot);
    let heading = if same {
        let time = b.door.time_at(&first.dose.slot);
        fill(&words::medicines_now_at(EN), &[("time", &time)])
    } else {
        words::medicines_now(EN)
    };
    let mut rows = Vec::new();
    for each in due {
        let time = b.door.time_at(&each.dose.slot);
        let meta = if same {
            each.amount()
        } else {
            joined(&[&time, &each.amount()])
        };
        rows.push(each.row(b, &meta).into_block());
        rows.push(each.keys(b));
    }
    Some(
        blocks::section(&mut b.sel, "section/now", &heading)
            .style(wire::RoomSectionStyle::Card)
            .blocks(rows)
            .into_block(),
    )
}

fn day_section(
    b: &mut Build<'_>,
    id: &str,
    heading: &str,
    doses: &[&Due<'_>],
) -> Option<wire::RoomBlock> {
    let rows: Vec<_> = doses
        .iter()
        .map(|each| {
            let (trailing, tone) = each.recorded(b.door);
            each.row(b, &each.amount())
                .trailing(&trailing, tone)
                .into_block()
        })
        .collect();
    (!rows.is_empty()).then(|| {
        blocks::section(&mut b.sel, id, heading)
            .blocks(rows)
            .into_block()
    })
}

fn medicine_row(b: &mut Build<'_>, medicine: &reads::Medicine) -> wire::RoomBlock {
    let row = format!("medicine/{}", medicine.id);
    let edit = Handler::Open(format!("health/medicines/{}/edit", medicine.id));
    let trash = item_menu::to_trash(&medicine.id, false);
    let menu = ItemMenu::new(&mut b.sel, &format!("{row}/menu"), &medicine.id)
        .own(
            "edit",
            &words::workout_menu_edit(EN),
            "Pencil",
            edit.clone(),
        )
        .trash(trash.clone())
        .build();
    let left = medicine
        .supply
        .map(|left| words::supply_left(EN, u64::try_from(left).unwrap_or_default()))
        .unwrap_or_default();
    let tone = if medicine.low() == Some(true) {
        wire::RoomTone::Warning
    } else {
        wire::RoomTone::Neutral
    };
    blocks::row(&mut b.sel, &row, &medicine.title, edit)
        .meta(&often(&medicine.plan))
        .trailing(&left, tone)
        .chevron()
        .menu(menu)
        .swipe(
            &mut b.sel,
            &format!("{row}/swipe"),
            &shared::trash_move(EN),
            trash,
        )
        .into_block()
}

impl RoomScreen for MedicinesRoom {
    fn key(&self) -> String {
        MEDICINES.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let today = b.door.today();
        let frame = room(wire::RoomKind::PushedPage, MEDICINES)
            .title(&words::medicines_title(EN))
            .subtitle(&civil::long(EN, &today, &today))
            .back(&mut b.sel, &words::title(EN))
            .key(
                &mut b.sel,
                "key/add",
                wire::RoomKeyRole::Add,
                "Plus",
                &words::medicine_new(EN),
                Handler::Open(NEW.to_owned()),
            );
        let held = match listed(b, self.loaded) {
            Ok(held) => held,
            Err(refused) => {
                return frame
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        if held.rows.is_empty() {
            let add = blocks::action(
                &mut b.sel,
                "empty/add",
                &words::medicine_new(EN),
                "Plus",
                Handler::Open(NEW.to_owned()),
            );
            let empty = blocks::empty(
                glyph("Pill", "app.health"),
                &words::medicines_none(EN),
                Some(add),
            );
            return frame.ready(vec![empty]).build();
        }
        let zone = zone(b.door);
        let mut doses: Vec<Due<'_>> = held
            .rows
            .iter()
            .flat_map(|medicine| {
                medicine
                    .doses(&zone)
                    .into_iter()
                    .map(move |dose| Due { medicine, dose })
            })
            .collect();
        doses.sort_by(|a, b| a.dose.slot.cmp(&b.dose.slot));
        let (open, decided): (Vec<_>, Vec<_>) =
            doses.iter().partition(|each| each.dose.recorded.is_none());
        let (now, later): (Vec<_>, Vec<_>) = open
            .into_iter()
            .partition(|each| due_now(b.door, &each.dose));
        let mut content = Vec::new();
        content.extend(now_section(b, &now));
        content.extend(day_section(
            b,
            "section/earlier",
            &words::medicines_earlier(EN),
            &decided,
        ));
        content.extend(day_section(
            b,
            "section/later",
            &words::medicines_later(EN),
            &later,
        ));
        let rows: Vec<_> = held
            .rows
            .iter()
            .map(|medicine| medicine_row(b, medicine))
            .collect();
        let mut all =
            blocks::section(&mut b.sel, "section/all", &words::medicines_all(EN)).blocks(rows);
        if held.next.is_some() {
            all = all.next_page(&mut b.sel, "section/all/next");
        }
        content.push(all.into_block());
        frame.ready(content).build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag.starts_with("next:") {
            self.loaded = self.loaded.max(PAGE) + PAGE;
            return Outcome::default();
        }
        let mut parts = tag.splitn(3, '/');
        let (Some(status @ ("taken" | "skipped")), Some(id), Some(slot)) =
            (parts.next(), parts.next(), parts.next())
        else {
            return Outcome::default();
        };
        let at = centraid_vault::clock::format_iso_ms(e.door.now_ms());
        let dose = json!({ "day": e.door.today(), "slot": slot, "status": status, "at": at });
        let act = Act::new("medicine.record", json!({ "id": id, "dose": dose }));
        let name = e
            .door
            .reader()
            .ok()
            .and_then(|reader| {
                let args = Args::new().text("id", id).day("day", e.door.today());
                reader.run(&reads::MEDICINE, &args).ok()
            })
            .and_then(|found| found.rows.into_iter().next())
            .map(|medicine| medicine.title)
            .unwrap_or_default();
        match e.door.act(&act) {
            Ok(done) => {
                let said = if status == "taken" {
                    words::dose_taken_said(EN)
                } else {
                    words::dose_skipped_said(EN)
                };
                Outcome::done(&fill(&said, &[("medicine", &name)]), done.undo)
            }
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

/// How often, as the form asks it: a rule the form has no control for is kept as it stands.
#[derive(Clone, PartialEq)]
enum Days {
    Every,
    Other,
    Chosen,
    Kept,
}

impl Days {
    const fn token(&self) -> &'static str {
        match self {
            Self::Every => "every",
            Self::Other => "other",
            Self::Chosen => "chosen",
            Self::Kept => "kept",
        }
    }
}

struct MedicineForm {
    id: Option<String>,
    held: Option<reads::Medicine>,
    days: Days,
    chosen: BTreeSet<String>,
    times: Vec<String>,
    alert: bool,
    dirty: bool,
}

const TEXTS: [&str; 5] = ["name", "dose", "note", "have", "low"];

impl MedicineForm {
    fn new(id: Option<&str>) -> Self {
        Self {
            id: id.map(str::to_owned),
            held: None,
            days: Days::Every,
            chosen: BTreeSet::new(),
            times: vec!["08:00".to_owned()],
            alert: true,
            dirty: false,
        }
    }

    fn read(&mut self, b: &mut Build<'_>) -> Result<(), Refused> {
        let Some(id) = self.id.as_ref().filter(|_| self.held.is_none()) else {
            return Ok(());
        };
        let args = Args::new().text("id", id).day("day", b.door.today());
        let gone = || Refused(reminder_words::error_not_found(EN));
        let held = b
            .run(&reads::MEDICINE, &args)?
            .rows
            .into_iter()
            .next()
            .ok_or_else(gone)?;
        let number = |value: Option<i64>| value.map(|value| value.to_string()).unwrap_or_default();
        let shown = [
            held.title.clone(),
            held.plan.dose.clone(),
            held.plan.note.clone().unwrap_or_default(),
            number(held.supply),
            number(held.low_at),
        ];
        for (name, value) in TEXTS.into_iter().zip(shown) {
            b.ui.fields.get_or(name, &value);
        }
        if let Some(days) = weekdays(&held.plan.rule) {
            self.days = Days::Chosen;
            self.chosen = days.into_iter().map(str::to_owned).collect();
        } else if parse(&held.plan.rule) == parse(DAILY) {
            self.days = Days::Every;
        } else if parse(&held.plan.rule) == parse(OTHER_DAY) {
            self.days = Days::Other;
        } else {
            self.days = Days::Kept;
        }
        self.times.clone_from(&held.plan.times);
        self.alert = held.alert;
        self.held = Some(held);
        Ok(())
    }

    fn rule(&self) -> String {
        match self.days {
            Days::Every => DAILY.to_owned(),
            Days::Other => OTHER_DAY.to_owned(),
            Days::Chosen => {
                let days: Vec<&str> = WEEKDAYS
                    .iter()
                    .map(|(token, _)| *token)
                    .filter(|token| self.chosen.contains(*token))
                    .collect();
                format!("FREQ=WEEKLY;BYDAY={}", days.join(","))
            }
            Days::Kept => self
                .held
                .as_ref()
                .map(|held| held.plan.rule.clone())
                .unwrap_or_default(),
        }
    }

    fn when(&self, b: &mut Build<'_>) -> wire::RoomBlock {
        let mut options = vec![
            blocks::option("every", &words::often_day(EN), self.days == Days::Every),
            blocks::option(
                "other",
                &words::often_other_day(EN),
                self.days == Days::Other,
            ),
            blocks::option(
                "chosen",
                &words::medicine_days_chosen(EN),
                self.days == Days::Chosen,
            ),
        ];
        if let Some(held) = &self.held
            && weekdays(&held.plan.rule).is_none()
            && ![parse(DAILY), parse(OTHER_DAY)].contains(&parse(&held.plan.rule))
        {
            let label = super::super::schedule_words::repeat(EN, &held.plan.rule);
            options.push(blocks::option("kept", &label, self.days == Days::Kept));
        }
        let mut fields = vec![
            form::choice(
                &mut b.sel,
                "days",
                &words::medicine_days(EN),
                wire::RoomChoiceStyle::Menu,
                options,
            )
            .build(),
        ];
        if self.days == Days::Chosen {
            let mut days: Vec<_> = WEEKDAYS
                .iter()
                .map(|(token, day)| {
                    let label = civil::weekday_short(EN, day);
                    blocks::option(token, &label, self.chosen.contains(*token))
                })
                .collect();
            days.rotate_left(b.door.first_weekday().clamp(1, 7) as usize - 1);
            fields.push(
                form::choice(
                    &mut b.sel,
                    "weekday",
                    &words::medicine_days_on(EN),
                    wire::RoomChoiceStyle::Days,
                    days,
                )
                .several()
                .build(),
            );
        }
        let rows = self
            .times
            .iter()
            .enumerate()
            .map(|(at, time)| {
                let field = form::moment(
                    &mut b.sel,
                    b.door,
                    &format!("time_{at}"),
                    &words::medicine_time(EN),
                    form::When::Time(time),
                )
                .build();
                let mut group = form::group(
                    &format!("time/{at}"),
                    vec![field],
                    Handler::Tag(format!("untime:{at}")),
                    &mut b.sel,
                );
                if self.times.len() == 1 {
                    group.remove_selector_id = String::new();
                }
                group
            })
            .collect();
        let mut times = form::repeat(
            &mut b.sel,
            "times",
            "",
            rows,
            &words::medicine_time_add(EN),
            Handler::Tag("time".to_owned()),
        );
        if self.times.len() >= MOST_TIMES {
            times.add = None;
        }
        blocks::section(&mut b.sel, "section/when", &words::medicine_when(EN))
            .block(form::form(fields, vec![times], Save::None))
            .into_block()
    }

    fn supply(b: &mut Build<'_>) -> wire::RoomBlock {
        let mut number = |name: &str, label: &str| {
            let kind = wire::RoomTextKind::Number;
            form::text(&mut b.sel, &mut b.ui.fields, name, label, kind, "", 7)
        };
        let have = number("have", &words::medicine_have(EN)).build();
        let low = number("low", &words::medicine_low_at(EN))
            .hint(&words::medicine_low_hint(EN))
            .suffix(&words::medicine_low_suffix(EN))
            .build();
        blocks::section(&mut b.sel, "section/supply", &words::medicine_supply(EN))
            .block(form::form(vec![have, low], Vec::new(), Save::None))
            .into_block()
    }

    /// The typed medicine, or nothing once a field says what is wrong with it.
    fn typed(&self, e: &mut Event<'_>) -> Result<Typed, Option<String>> {
        let fields = &mut e.ui.fields;
        let [name, dose, note, have, low] =
            TEXTS.map(|name| fields.value(name).unwrap_or_default().trim().to_owned());
        let mut wrong = false;
        for (field, value, sentence) in [
            ("name", &name, words::medicine_name_needed(EN)),
            ("dose", &dose, words::medicine_dose_needed(EN)),
        ] {
            if value.is_empty() {
                fields.refuse(field, &sentence);
                wrong = true;
            }
        }
        let mut whole = |field: &str, typed: &str| {
            if typed.is_empty() {
                return None;
            }
            let value = typed.parse::<i64>().ok();
            if value.is_none_or(|value| !(0..=1_000_000).contains(&value)) {
                fields.refuse(field, &words::medicine_whole(EN));
                wrong = true;
            }
            value
        };
        let (have, low) = (whole("have", &have), whole("low", &low));
        if have.is_none() && low.is_some() && !wrong {
            fields.refuse("have", &words::medicine_have_needed(EN));
            wrong = true;
        }
        if wrong {
            return Err(None);
        }
        let mut times = self.times.clone();
        times.sort();
        if times.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(Some(words::medicine_times_same(EN)));
        }
        if self.days == Days::Chosen && self.chosen.is_empty() {
            return Err(Some(words::medicine_day_needed(EN)));
        }
        Ok(Typed {
            title: name,
            dose,
            note: (!note.is_empty()).then_some(note),
            times,
            have,
            low,
        })
    }

    fn save(&self, e: &mut Event<'_>) -> Outcome {
        let typed = match self.typed(e) {
            Ok(typed) => typed,
            Err(None) => return Outcome::default(),
            Err(Some(sentence)) => return Outcome::refuse(&sentence),
        };
        let today = e.door.today();
        let mut plan = json!({ "starts_on": today, "dose": typed.dose, "rule": self.rule(), "times": typed.times });
        if let Some(note) = &typed.note {
            plan["note"] = json!(note);
        }
        let mut said = words::medicine_saved(EN);
        let act = if let (Some(id), Some(held)) = (&self.id, &self.held) {
            let mut input = json!({ "id": id, "expected_rev": held.rev, "zone": zone(e.door).name(), "alert": self.alert });
            let old = &held.plan;
            let changed = old.dose != typed.dose
                || old.note != typed.note
                || old.rule != self.rule()
                || old.times != typed.times;
            if changed {
                let starts = if held.recorded.is_empty() {
                    today
                } else {
                    said = words::medicine_from_tomorrow(EN);
                    shift_day(&today, 1)
                };
                plan["starts_on"] = json!(starts.max(old.starts_on.clone()));
                input["plan"] = plan;
            }
            if held.title != typed.title {
                input["title"] = json!(typed.title);
            }
            if held.supply != typed.have {
                input["supply"] = json!(typed.have);
            }
            if held.low_at != typed.low {
                input["low_at"] = json!(typed.low);
            }
            Act::new("medicine.edit", input)
        } else {
            said = words::medicine_added(EN);
            if let Some(have) = typed.have {
                plan["supply"] = json!(have);
            }
            let mut input = json!({
                "id": super::super::mint_uuid_v7(e.door.now_ms()),
                "title": typed.title,
                "alert": self.alert,
                "zone": zone(e.door).name(),
                "plan": plan,
            });
            if let Some(low) = typed.low {
                input["low_at"] = json!(low);
            }
            Act::new("medicine.add", input)
        };
        match e.door.act(&act) {
            Ok(done) => {
                if self.alert || typed.low.is_some() {
                    e.door.want_alerts();
                }
                Outcome {
                    nav: Nav::Pop,
                    ..Outcome::done(&fill(&said, &[("medicine", &typed.title)]), done.undo)
                }
            }
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

struct Typed {
    title: String,
    dose: String,
    note: Option<String>,
    times: Vec<String>,
    have: Option<i64>,
    low: Option<i64>,
}

impl RoomScreen for MedicineForm {
    fn key(&self) -> String {
        self.id.as_ref().map_or_else(
            || NEW.to_owned(),
            |id| format!("health/medicines/{id}/edit"),
        )
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let (kind, title) = if self.id.is_some() {
            (wire::RoomKind::Editor, words::medicine_edit(EN))
        } else {
            (wire::RoomKind::Sheet, words::medicine_new(EN))
        };
        let frame = room(kind, &self.key()).title(&title);
        if let Err(refused) = self.read(b) {
            return frame
                .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                .build();
        }
        let mut text = |name: &str, label: String, kind: wire::RoomTextKind, most: usize| {
            form::text(&mut b.sel, &mut b.ui.fields, name, &label, kind, "", most)
        };
        let line = wire::RoomTextKind::Line;
        let fields = vec![
            text("name", words::medicine_name(EN), line, MAX_TEXT)
                .required()
                .build(),
            text("dose", words::medicine_dose(EN), line, MAX_TEXT)
                .hint(&words::medicine_dose_hint(EN))
                .build(),
            text("note", words::medicine_note(EN), line, MAX_NOTES)
                .hint(&words::medicine_note_hint(EN))
                .build(),
        ];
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
        let when = self.when(b);
        let mut alert = form::toggle(&mut b.sel, "alert", &words::medicine_alert(EN), self.alert)
            .note(&words::medicine_alert_note(EN));
        if self.alert
            && let Some((line, open)) = super::super::notify_words::alert_note(b)
        {
            alert = alert.note(&line).accessory(open);
        }
        let supply = Self::supply(b);
        frame
            .ready(vec![
                form::form(fields, Vec::new(), Save::Explicit(save)),
                when,
                form::form(vec![alert.build()], Vec::new(), Save::None),
                supply,
                blocks::footnote(&words::medicine_foot(EN)),
            ])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match (tag, input) {
            ("save", _) => return self.save(e),
            ("days", Input::Option(days)) => {
                self.days = [Days::Every, Days::Other, Days::Chosen, Days::Kept]
                    .into_iter()
                    .find(|each| each.token() == days)
                    .unwrap_or(Days::Every);
            }
            ("weekday", Input::Option(day)) => {
                if !self.chosen.remove(day) {
                    self.chosen.insert(day.clone());
                }
            }
            ("alert", Input::Flag(on)) => self.alert = *on,
            ("time", _) => {
                let last = self.times.last().cloned().unwrap_or_default();
                let next = ["08:00", "13:00", "20:00", "22:00"]
                    .into_iter()
                    .find(|time| *time > last.as_str() && !self.times.iter().any(|t| t == time));
                self.times.push(next.unwrap_or("12:00").to_owned());
            }
            (_, Input::Moment(value)) => {
                let time = value.get(value.len().saturating_sub(5)..).unwrap_or(value);
                if let Some(slot) = tag
                    .strip_prefix("time_")
                    .and_then(|at| at.parse::<usize>().ok())
                    .and_then(|at| self.times.get_mut(at))
                {
                    time.clone_into(slot);
                }
            }
            (_, Input::Text(_)) => {}
            _ => {
                let Some(at) = tag
                    .strip_prefix("untime:")
                    .and_then(|at| at.parse::<usize>().ok())
                    .filter(|at| *at < self.times.len() && self.times.len() > 1)
                else {
                    return Outcome::default();
                };
                self.times.remove(at);
            }
        }
        self.dirty = true;
        Outcome::default()
    }
}
