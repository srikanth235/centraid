use std::collections::BTreeSet;

use centraid_api_proto::core_v1 as wire;
use centraid_core::notify::rest_timer::{self, Rest};
use centraid_domain::apps::health::gym::{self as reads, Exercise};
use centraid_domain::read::{Args, RELOAD_CAP};
use centraid_vault::clock::format_iso_ms;
use centraid_vault::commands::gym::Set;
use centraid_vault::model::fold_label;
use centraid_vault::time::recurrence::parse_instant_ms;
use serde_json::{Value, json};

use super::super::blocks::{self, glyph};
use super::super::door::{Done, Door, Refused};
use super::super::draft;
use super::super::field::Fields;
use super::super::form::{self, Explicit, Save};
use super::super::frame::{Frame, room};
use super::super::item_menu;
use super::super::screen::{Build, Event, Input, Nav, Outcome, Registry, RoomScreen};
use super::super::selector::{Act, Handler, Sel};
use super::{MAX_TEXT, Units, member_units, workout_name};
use crate::kit::civil;
use crate::kit::quantity::{Quantity, stopwatch};
use crate::strings::{Locale, fill, health as words, quantity as quantity_words, shared};

const EN: Locale = Locale::En;
pub(super) const GYM: &str = "health/gym";
const EXERCISES: &str = "health/gym/exercises";
const DRAFT: &str = "gym";
const KG_TO_LB: f64 = 2.204_622_621_8;
const MOST: f64 = 100_000.0;
const FIGURE_CHARS: usize = 8;
const STEP_S: i64 = 15;
const USUAL_REST_S: i64 = 120;
const RESTS: [i64; 7] = [0, 30, 60, 90, 120, 180, 300];
const LATELY: usize = 5;
const MUSCLES: [&str; 7] = [
    "Chest",
    "Back",
    "Legs",
    "Shoulders",
    "Arms",
    "Core",
    "Full body",
];

pub(super) fn registry() -> Registry {
    Registry::new()
        .exact(GYM, || Box::new(GymRoom::default()))
        .exact(EXERCISES, || Box::new(ExercisesRoom::default()))
}

struct Running {
    id: String,
    name: String,
    starts_ms: i64,
    rev: i64,
    exercises: Vec<Exercise>,
}

fn newest(b: &mut Build<'_>) -> Result<Option<reads::Running>, Refused> {
    let open = b.run(&reads::RUNNING, &Args::new())?;
    Ok(open.rows.into_iter().next())
}

fn title(door: &dyn Door, open: &reads::Running) -> String {
    workout_name(door, &open.title, "Strength", &open.starts, None)
}

fn running(b: &mut Build<'_>) -> Result<Option<Running>, Refused> {
    let Some(open) = newest(b)? else {
        return Ok(None);
    };
    let exercises = b.run(&reads::SESSION, &Args::new().text("id", &open.id))?;
    Ok(Some(Running {
        name: title(b.door, &open),
        starts_ms: parse_instant_ms(&open.starts).unwrap_or_default(),
        id: open.id,
        rev: open.rev,
        exercises: exercises.rows,
    }))
}

/// The workout still under way, for the lists that would otherwise open it as a finished one.
pub(super) fn under_way(b: &mut Build<'_>) -> Option<String> {
    newest(b).ok()?.map(|open| open.id)
}

pub(super) fn summary(b: &mut Build<'_>) -> Option<(String, String)> {
    let open = newest(b).ok()??;
    let wall = b.door.wall_time(&open.starts)?;
    let since = fill(
        &words::gym_under_way(EN),
        &[("time", &b.door.clock_at(&wall))],
    );
    Some((title(b.door, &open), since))
}

fn trimmed(value: f64) -> String {
    let text = format!("{value:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn weight(units: Units, kg: f64) -> String {
    trimmed(match units {
        Units::Metric => kg,
        Units::Imperial => kg * KG_TO_LB,
    })
}

fn unit(units: Units) -> String {
    match units {
        Units::Metric => quantity_words::unit_kg(EN),
        Units::Imperial => quantity_words::unit_lb(EN),
    }
}

fn set_words(units: Units, set: &Set, with_unit: bool) -> String {
    let reps = set.reps.unwrap_or_default();
    match set.kg {
        Some(kg) if with_unit => format!("{} {} × {reps}", weight(units, kg), unit(units)),
        Some(kg) => format!("{} × {reps}", weight(units, kg)),
        None => format!("× {reps}"),
    }
}

fn set_said(units: Units, set: &Set) -> String {
    let reps = words::gym_repetitions(EN, set.reps.unwrap_or_default().unsigned_abs());
    let Some(kg) = set.kg else { return reps };
    let figure = weight(units, kg);
    let said = match (units, figure == "1") {
        (Units::Metric, true) => words::gym_kilograms(EN, 1),
        (Units::Imperial, true) => words::gym_pounds(EN, 1),
        (Units::Metric, false) => fill(&words::gym_kilograms_of(EN), &[("n", &figure)]),
        (Units::Imperial, false) => fill(&words::gym_pounds_of(EN), &[("n", &figure)]),
    };
    format!("{said}, {reps}")
}

/// What a finished gym workout held, one row for each exercise.
pub(super) fn done_section(b: &mut Build<'_>, id: &str) -> Option<wire::RoomBlock> {
    let units = member_units(b.door);
    let held = b.run(&reads::SESSION, &Args::new().text("id", id)).ok()?;
    let rows: Vec<_> = held
        .rows
        .iter()
        .enumerate()
        .filter_map(|(i, exercise)| {
            let done: Vec<_> = exercise.sets.iter().filter(|set| set.done).collect();
            let shown: Vec<_> = done.iter().map(|set| set_words(units, set, true)).collect();
            let said: Vec<_> = done.iter().map(|set| set_said(units, set)).collect();
            let row = blocks::still_row(&mut b.sel, &format!("exercise/{i}"), &exercise.name)
                .meta(&shown.join(", "))
                .a11y(&format!("{}, {}", exercise.name, said.join("; ")));
            (!done.is_empty()).then(|| row.into_block())
        })
        .collect();
    (!rows.is_empty()).then(|| {
        blocks::section(&mut b.sel, "section/exercises", &words::gym_exercises(EN))
            .blocks(rows)
            .into_block()
    })
}

fn kg_box(i: usize, j: usize) -> String {
    format!("kg/{i}/{j}")
}

fn reps_box(i: usize, j: usize) -> String {
    format!("reps/{i}/{j}")
}

fn shown(units: Units, set: &Set) -> [String; 2] {
    [
        set.kg.map(|kg| weight(units, kg)).unwrap_or_default(),
        set.reps.map(|reps| reps.to_string()).unwrap_or_default(),
    ]
}

fn fill_boxes(fields: &mut Fields, units: Units, set: &Set, i: usize, j: usize) {
    for (name, value) in [kg_box(i, j), reps_box(i, j)]
        .into_iter()
        .zip(shown(units, set))
    {
        if fields.value(&name) != Some(&value) {
            fields.reset(&name, value);
        }
    }
}

fn sessions(exercises: &[Exercise]) -> Value {
    exercises
        .iter()
        .map(|exercise| {
            json!({
                "name": exercise.name, "muscle": exercise.muscle,
                "rest_s": exercise.rest_s, "sets": exercise.sets,
            })
        })
        .collect()
}

fn rest(door: &dyn Door) -> Option<Rest> {
    Rest::read(
        door.device_get(&rest_timer::key(&door.vault_id()))
            .as_deref(),
    )
}

fn rest_until(door: &dyn Door, rest: Option<&Rest>) {
    let key = rest_timer::key(&door.vault_id());
    let _ = match rest {
        Some(rest) => door.device_put(&key, &rest.stored()),
        None => door.device_delete(&key),
    };
}

fn rest_said(seconds: i64) -> String {
    if seconds == 0 {
        words::gym_rest_none(EN)
    } else {
        fill(
            &words::gym_rest_between(EN),
            &[("time", &stopwatch(seconds))],
        )
    }
}

fn rest_timer(sel: &mut Sel, rest: &Rest) -> wire::RoomTimer {
    let mut key = |id: &str, label: &str, said: String| wire::RoomKey {
        selector_id: sel.on(format!("rest/{id}"), Handler::Tag(format!("rest/{id}"))),
        role: wire::RoomKeyRole::Word as i32,
        label: label.to_owned(),
        a11y_label: said,
        enabled: true,
        ..wire::RoomKey::default()
    };
    let keys = vec![
        key("less", &format!("−{STEP_S}"), words::gym_rest_less(EN)),
        key("more", &format!("+{STEP_S}"), words::gym_rest_more(EN)),
        key(
            "skip",
            &words::gym_rest_skip(EN),
            words::gym_rest_skip_said(EN),
        ),
    ];
    wire::RoomTimer {
        label: words::gym_rest(EN),
        ends_at_ms: rest.ends_ms,
        total_seconds: u32::try_from(rest.total_s).unwrap_or(u32::MAX),
        keys,
        left_a11y: words::gym_rest_left(EN),
        ended_selector_id: sel.on("rest/ended", Handler::Tag("rest/ended".to_owned())),
    }
}

#[derive(Default)]
struct GymRoom {
    fresh: bool,
    units: Option<Units>,
    held: Option<Running>,
}

impl GymRoom {
    /// Reads the workout after a commit and keeps what is being typed wherever its set is unchanged.
    fn load(&mut self, b: &mut Build<'_>) -> Result<(), Refused> {
        b.read(&reads::RUNNING.decl);
        b.read(&reads::SESSION.decl);
        let units = member_units(b.door);
        if self.fresh && self.units == Some(units) {
            return Ok(());
        }
        let next = running(b)?;
        let same_units = self.units == Some(units);
        let was = self.held.take();
        if let Some(open) = &next {
            let was = was.filter(|was| same_units && was.id == open.id);
            for (i, exercise) in open.exercises.iter().enumerate() {
                let before = was
                    .as_ref()
                    .and_then(|was| was.exercises.get(i))
                    .filter(|before| before.name == exercise.name);
                for (j, set) in exercise.sets.iter().enumerate() {
                    let before = before.and_then(|before| before.sets.get(j));
                    if before.is_some_and(|before| before.kg == set.kg && before.reps == set.reps) {
                        continue;
                    }
                    fill_boxes(&mut b.ui.fields, units, set, i, j);
                }
            }
            if was.is_none() {
                Self::take_up_draft(b, open);
            }
        }
        self.held = next;
        self.units = Some(units);
        self.fresh = true;
        Ok(())
    }

    fn take_up_draft(b: &mut Build<'_>, open: &Running) {
        let Some(kept) = draft::read(b.door, DRAFT) else {
            return;
        };
        if kept.get("workout") != Some(&json!(open.id)) || kept.get("rev") != Some(&json!(open.rev))
        {
            return;
        }
        for (name, typed) in kept
            .get("typed")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            b.ui.fields
                .reset(name, typed.as_str().unwrap_or_default().to_owned());
        }
    }

    fn keep_typed(&self, e: &Event<'_>) {
        let (Some(open), Some(units)) = (&self.held, self.units) else {
            return;
        };
        let mut typed = serde_json::Map::new();
        for (i, exercise) in open.exercises.iter().enumerate() {
            for (j, set) in exercise.sets.iter().enumerate() {
                for (name, saved) in [kg_box(i, j), reps_box(i, j)]
                    .into_iter()
                    .zip(shown(units, set))
                {
                    let text = e.ui.fields.value(&name).unwrap_or_default();
                    if text != saved {
                        typed.insert(name, json!(text));
                    }
                }
            }
        }
        let fields = json!({ "workout": open.id, "rev": open.rev, "typed": typed });
        draft::write(e.door, DRAFT, &fields);
    }

    /// The sets as the boxes now say them; a box that says no number is marked, and `None` answers.
    fn typed(&self, fields: &mut Fields) -> Option<Vec<Exercise>> {
        let (open, units) = (self.held.as_ref()?, self.units?);
        let mut exercises = open.exercises.clone();
        let mut good = true;
        let mut refuse = |fields: &mut Fields, name: &str, sentence: String| {
            fields.refuse(name, &sentence);
            good = false;
        };
        for (i, exercise) in exercises.iter_mut().enumerate() {
            for (j, set) in exercise.sets.iter_mut().enumerate() {
                let [kg_was, reps_was] = shown(units, set);
                let name = kg_box(i, j);
                let kg = fields.value(&name).unwrap_or(&kg_was).trim().to_owned();
                if kg.is_empty() {
                    set.kg = None;
                } else if kg != kg_was {
                    let typed = crate::kit::typed::number(&kg).map(|value| match units {
                        Units::Metric => value,
                        Units::Imperial => value / KG_TO_LB,
                    });
                    match typed.filter(|kg| (0.0..=MOST).contains(kg)) {
                        Some(kg) => set.kg = Some(kg),
                        None => refuse(fields, &name, shared::value_not_a_number(EN)),
                    }
                }
                let name = reps_box(i, j);
                let reps = fields.value(&name).unwrap_or(&reps_was).trim().to_owned();
                if reps.is_empty() {
                    set.reps = None;
                } else if reps != reps_was {
                    match reps
                        .parse()
                        .ok()
                        .filter(|reps| (1..=100_000).contains(reps))
                    {
                        Some(reps) => set.reps = Some(reps),
                        None => refuse(fields, &name, words::gym_whole_reps(EN)),
                    }
                }
            }
        }
        good.then_some(exercises)
    }

    /// Writes every set as it is typed, after `change`.
    fn save(
        &mut self,
        e: &mut Event<'_>,
        ends: Option<String>,
        tick: Option<(usize, usize)>,
        change: impl FnOnce(&mut Vec<Exercise>),
    ) -> Result<Done, String> {
        let Some(mut exercises) = self.typed(&mut e.ui.fields) else {
            return Err(words::gym_check_boxes(EN));
        };
        if let Some((i, j)) = tick
            && let Some(set) = exercises.get_mut(i).and_then(|each| each.sets.get_mut(j))
        {
            set.done = !set.done;
        }
        for (i, exercise) in exercises.iter().enumerate() {
            for (j, set) in exercise.sets.iter().enumerate() {
                if set.done && set.reps.is_none() {
                    let sentence = words::gym_reps_needed(EN);
                    e.ui.fields.refuse(&reps_box(i, j), &sentence);
                    return Err(sentence);
                }
            }
        }
        change(&mut exercises);
        let Some(open) = &mut self.held else {
            return Err(words::workout_gone(EN));
        };
        let mut input = json!({
            "id": open.id, "expected_rev": open.rev, "exercises": sessions(&exercises),
        });
        if let Some(ends) = ends {
            input["ends"] = json!(ends);
        }
        let done = e
            .door
            .act(&Act::new("workout.save", input))
            .map_err(|why| why.0)?;
        draft::clear(e.door, DRAFT);
        let units = self.units.unwrap_or(Units::Metric);
        for (i, exercise) in exercises.iter().enumerate() {
            for (j, set) in exercise.sets.iter().enumerate() {
                fill_boxes(&mut e.ui.fields, units, set, i, j);
            }
        }
        open.exercises = exercises;
        self.fresh = false;
        Ok(done)
    }

    fn rest_after(&self, door: &dyn Door, i: usize, j: usize) {
        let Some((open, exercise)) = self
            .held
            .as_ref()
            .and_then(|open| Some((open, open.exercises.get(i)?)))
        else {
            return;
        };
        let done = exercise.sets.get(j).is_some_and(|set| set.done);
        if done && exercise.rest_s > 0 {
            let rest = Rest::starting(&open.id, &exercise.name, door.now_ms(), exercise.rest_s);
            rest_until(door, Some(&rest));
            door.want_alerts();
        } else {
            rest_until(door, None);
        }
    }

    fn move_rest(door: &dyn Door, tag: &str) {
        let Some(mut rest) = rest(door) else { return };
        let by = match tag {
            "less" => -STEP_S,
            "more" => STEP_S,
            _ => return rest_until(door, None),
        };
        rest.ends_ms += by * 1_000;
        rest.total_s = (rest.total_s + by).max(1);
        let left = rest.ends_ms > door.now_ms();
        rest_until(door, left.then_some(&rest));
    }

    fn exercise_menu(b: &mut Build<'_>, open: &Running, i: usize) -> wire::RoomMenu {
        let exercise = &open.exercises[i];
        let mut item = |id: &str, label: &str| {
            let id = format!("{id}/{i}");
            blocks::menu_item(&mut b.sel, &id, label, Handler::Tag(id.clone()))
        };
        let rests = RESTS
            .into_iter()
            .map(|seconds| {
                let label = if seconds == 0 {
                    words::gym_rest_off(EN)
                } else {
                    stopwatch(seconds)
                };
                let mut each = item(&format!("rest_s/{seconds}"), &label);
                each.checked = seconds == exercise.rest_s;
                each
            })
            .collect();
        let mut items = vec![blocks::submenu(&words::gym_rest_choose(EN), rests)];
        if i > 0 {
            items.push(item("up", &words::gym_move_up(EN)));
        }
        if i + 1 < open.exercises.len() {
            items.push(item("down", &words::gym_move_down(EN)));
        }
        if exercise.sets.len() > 1 {
            items.push(item("less", &words::gym_remove_set(EN)));
        }
        let mut sections = vec![blocks::menu_section("", items)];
        if open.exercises.len() > 1 {
            let mut remove = item("remove", &words::gym_remove_exercise(EN));
            remove.destructive = true;
            sections.push(blocks::menu_section("", vec![remove]));
        }
        blocks::menu(&format!("exercise/{i}/menu"), sections, &mut b.sel)
    }

    fn set_row(
        b: &mut Build<'_>,
        units: Units,
        exercise: &Exercise,
        i: usize,
        j: usize,
    ) -> wire::RoomSetRow {
        let set = &exercise.sets[j];
        let number = (j + 1).to_string();
        let said = |words: String| fill(&words, &[("n", &number)]);
        let weigh = match units {
            Units::Metric => words::gym_set_kilograms(EN),
            Units::Imperial => words::gym_set_pounds(EN),
        };
        let [kg, reps] = shown(units, set);
        let mut number_box = |name: String, label: String, initial: &str| {
            form::text(
                &mut b.sel,
                &mut b.ui.fields,
                &name,
                &label,
                wire::RoomTextKind::Number,
                initial,
                FIGURE_CHARS,
            )
            .label_hidden()
            .build()
        };
        let boxes = vec![
            number_box(kg_box(i, j), said(weigh), &kg),
            number_box(reps_box(i, j), said(words::gym_set_reps(EN)), &reps),
        ];
        let last = exercise.previous.get(j);
        let tick = format!("tick/{i}/{j}");
        wire::RoomSetRow {
            label: number.clone(),
            last: last
                .map(|set| set_words(units, set, false))
                .unwrap_or_default(),
            last_a11y: last
                .map(|set| {
                    fill(
                        &words::gym_last_said(EN),
                        &[("figure", &set_said(units, set))],
                    )
                })
                .unwrap_or_default(),
            boxes,
            tick_selector_id: b.sel.on(tick.clone(), Handler::Tag(tick)),
            ticked: set.done,
            tick_a11y: said(words::gym_set_done(EN)),
        }
    }

    fn exercise(b: &mut Build<'_>, units: Units, open: &Running, i: usize) -> wire::RoomBlock {
        let exercise = &open.exercises[i];
        let menu = Self::exercise_menu(b, open, i);
        let head = blocks::still_row(&mut b.sel, &format!("exercise/{i}"), &exercise.name)
            .strong_title()
            .meta(&rest_said(exercise.rest_s))
            .menu_key(menu)
            .into_block();
        let sets = wire::RoomSets {
            columns: vec![
                words::gym_set(EN),
                words::gym_last_time(EN),
                unit(units),
                words::gym_reps(EN),
                words::gym_done(EN),
            ],
            rows: (0..exercise.sets.len())
                .map(|j| Self::set_row(b, units, exercise, i, j))
                .collect(),
        };
        let more = format!("more/{i}");
        let add = blocks::row(
            &mut b.sel,
            &more,
            &words::gym_add_set(EN),
            Handler::Tag(more.clone()),
        )
        .add()
        .into_block();
        blocks::section(&mut b.sel, &format!("section/exercise/{i}"), "")
            .style(wire::RoomSectionStyle::Card)
            .blocks([head, blocks::sets(sets), add])
            .into_block()
    }

    fn empty(b: &mut Build<'_>, frame: Frame) -> wire::Room {
        let start = blocks::action(
            &mut b.sel,
            "start",
            &words::exercises_add(EN),
            "Plus",
            Handler::Open(EXERCISES.to_owned()),
        );
        frame
            .title(&words::gym_title(EN))
            .ready(vec![blocks::empty(
                glyph("Gym", "app.health"),
                &words::gym_start_body(EN),
                Some(start),
            )])
            .build()
    }
}

fn elapsed(now_ms: i64, starts_ms: i64) -> String {
    let (figure, unit) = Quantity::span_s((now_ms - starts_ms).max(0) / 1_000)
        .figure(EN, crate::kit::quantity::UnitsPref::Metric);
    format!("{figure} {unit}").trim().to_owned()
}

impl RoomScreen for GymRoom {
    fn key(&self) -> String {
        GYM.to_owned()
    }

    fn invalidate_reads(&mut self) {
        self.fresh = false;
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let frame = room(wire::RoomKind::PushedPage, GYM).back_from(b, &words::title(EN));
        if let Err(refused) = self.load(b) {
            return frame
                .title(&words::gym_title(EN))
                .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                .build();
        }
        let (Some(open), Some(units)) = (&self.held, self.units) else {
            return Self::empty(b, frame);
        };
        let mut content: Vec<_> = (0..open.exercises.len())
            .map(|i| Self::exercise(b, units, open, i))
            .collect();
        content.push(blocks::action_stack(vec![blocks::action(
            &mut b.sel,
            "exercises",
            &words::gym_add_exercise(EN),
            "Plus",
            Handler::Open(EXERCISES.to_owned()),
        )]));
        let starts_ms = open.starts_ms;
        b.clock(move |door, room| {
            if let Some(header) = &mut room.header {
                header.subtitle = elapsed(door.now_ms(), starts_ms);
            }
        });
        let menu = item_menu::ItemMenu::new(&mut b.sel, "menu", &open.id)
            .own(
                "edit",
                &words::workout_menu_edit(EN),
                "Edit",
                Handler::Open(format!("health/workout/{}/edit", open.id)),
            )
            .trash(item_menu::to_trash(&open.id, true))
            .build();
        let timer = rest(b.door)
            .filter(|rest| rest.workout_id == open.id && rest.ends_ms > b.door.now_ms())
            .map(|rest| rest_timer(&mut b.sel, &rest));
        frame
            .title(&open.name)
            .subtitle(&elapsed(b.door.now_ms(), starts_ms))
            .menu_key(&mut b.sel, "key/menu", &shared::menu_more(EN), menu)
            .key(
                &mut b.sel,
                "key/finish",
                wire::RoomKeyRole::Verb,
                "",
                &words::gym_finish(EN),
                Handler::Tag("finish".to_owned()),
            )
            .timer(timer)
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if matches!(input, Input::Text(_)) {
            self.keep_typed(e);
            return Outcome::default();
        }
        let (verb, rest_of) = tag.split_once('/').unwrap_or((tag, ""));
        if verb == "rest" {
            Self::move_rest(e.door, rest_of);
            return if rest_of == "ended" {
                Outcome::say(&words::rest_over(EN))
            } else {
                Outcome::default()
            };
        }
        let mut at = rest_of.split('/').map(|part| part.parse::<usize>().ok());
        let (first, second) = (at.next().flatten(), at.next().flatten());
        let name = |i: usize| {
            let open = self.held.as_ref();
            open.and_then(|open| open.exercises.get(i))
                .map(|exercise| exercise.name.clone())
                .unwrap_or_default()
        };
        let quiet = |saved: Result<Done, String>| match saved {
            Ok(_) => Outcome::default(),
            Err(why) => Outcome::refuse(&why),
        };
        let named = |saved: Result<Done, String>, words: String, name: &str| match saved {
            Ok(done) => Outcome::done(&fill(&words, &[("name", name)]), done.undo),
            Err(why) => Outcome::refuse(&why),
        };
        match (verb, first, second) {
            ("finish", ..) => {
                let title = self.held.as_ref().map(|open| open.name.clone());
                let ends = format_iso_ms(e.door.now_ms());
                let saved = self.save(e, Some(ends), None, |_| ());
                if saved.is_ok() {
                    rest_until(e.door, None);
                }
                let nav = if saved.is_ok() { Nav::Pop } else { Nav::Stay };
                Outcome {
                    nav,
                    ..named(saved, words::gym_finished(EN), &title.unwrap_or_default())
                }
            }
            ("tick", Some(i), Some(j)) => {
                let saved = self.save(e, None, Some((i, j)), |_| ());
                if saved.is_ok() {
                    self.rest_after(e.door, i, j);
                }
                quiet(saved)
            }
            ("more", Some(i), _) => quiet(self.save(e, None, None, |exercises| {
                if let Some(last) = exercises.get(i).and_then(|each| each.sets.last().cloned()) {
                    exercises[i].sets.push(Set {
                        done: false,
                        ..last
                    });
                }
            })),
            ("less", Some(i), _) => {
                let name = name(i);
                let saved = self.save(e, None, None, |exercises| {
                    if let Some(exercise) = exercises.get_mut(i) {
                        exercise.sets.pop();
                    }
                });
                named(saved, words::gym_set_removed(EN), &name)
            }
            ("rest_s", Some(seconds), Some(i)) => {
                let seconds = i64::try_from(seconds).unwrap_or_default();
                quiet(self.save(e, None, None, |exercises| {
                    if let Some(exercise) = exercises.get_mut(i) {
                        exercise.rest_s = seconds;
                    }
                }))
            }
            ("up" | "down", Some(i), _) => {
                let to = if verb == "up" {
                    i.wrapping_sub(1)
                } else {
                    i + 1
                };
                quiet(self.save(e, None, None, |exercises| {
                    if i < exercises.len() && to < exercises.len() {
                        exercises.swap(i, to);
                    }
                }))
            }
            ("remove", Some(i), _) => {
                let name = name(i);
                let saved = self.save(e, None, None, |exercises| {
                    if i < exercises.len() {
                        exercises.remove(i);
                    }
                });
                named(saved, words::gym_exercise_removed(EN), &name)
            }
            _ => Outcome::default(),
        }
    }
}

struct Known {
    used: Vec<reads::Used>,
    open: Option<Running>,
}

#[derive(Default)]
struct ExercisesRoom {
    known: Option<Known>,
    muscle: String,
    picked: Vec<(String, String)>,
    own: bool,
    own_muscle: Option<String>,
}

impl ExercisesRoom {
    fn know(b: &mut Build<'_>) -> Result<Known, Refused> {
        let any = Args::new().text("query", "").text("muscle", "");
        let mut used = b.reload(&reads::USED, &any, RELOAD_CAP)?.rows;
        used.sort_by(|a, b| b.last_time.cmp(&a.last_time));
        Ok(Known {
            used,
            open: running(b)?,
        })
    }

    fn own_name(&self, fields: &Fields) -> Option<String> {
        let typed = fields.value("own").unwrap_or_default().trim();
        (self.own && !typed.is_empty()).then(|| typed.to_owned())
    }

    fn own_muscle(&self) -> &str {
        match &self.own_muscle {
            Some(muscle) => muscle,
            None if self.muscle.is_empty() => MUSCLES[MUSCLES.len() - 1],
            None => &self.muscle,
        }
    }

    fn row(&self, b: &mut Build<'_>, name: &str, muscle: &str, meta: &str) -> wire::RoomBlock {
        let picked = self.picked.iter().any(|(n, m)| n == name && m == muscle);
        let id = format!("pick/{muscle}/{name}");
        blocks::row(&mut b.sel, &id, name, Handler::Tag(id.clone()))
            .meta(meta)
            .picking(picked)
            .into_block()
    }

    fn muscles(b: &mut Build<'_>, id: &str, label: &str, all: bool, on: &str) -> wire::RoomChoice {
        let everything =
            all.then(|| blocks::option("all", &words::exercises_all(EN), on.is_empty()));
        let options = everything
            .into_iter()
            .chain(MUSCLES.map(|muscle| blocks::option(muscle, muscle, muscle == on)))
            .collect();
        let style = wire::RoomChoiceStyle::Chips;
        let mut choice = blocks::choice(&mut b.sel, id, label, style, false, options, id);
        choice.label_hidden = all;
        choice
    }

    fn own_form(&self, b: &mut Build<'_>) -> wire::RoomBlock {
        let label = words::exercises_own_name(EN);
        let kind = wire::RoomTextKind::Line;
        let name = form::text(&mut b.sel, &mut b.ui.fields, "own", &label, kind, "", 100)
            .focused()
            .build();
        let label = words::exercises_own_muscle(EN);
        let muscle = Self::muscles(b, "own_muscle", &label, false, self.own_muscle());
        blocks::section(&mut b.sel, "section/own", &words::exercises_own(EN))
            .block(form::form(vec![name], Vec::new(), Save::None))
            .block(blocks::choice_block(muscle))
            .into_block()
    }

    fn chosen(&self, fields: &Fields) -> Vec<(String, String)> {
        let own = self.own_name(fields).map(|name| {
            let muscle = self.own_muscle().to_owned();
            let listed = reads::EXERCISES
                .iter()
                .find(|(known, m)| *m == muscle && fold_label(known) == fold_label(&name));
            (
                listed.map_or(name, |(known, _)| (*known).to_owned()),
                muscle,
            )
        });
        let mut chosen = self.picked.clone();
        if let Some(own) = own
            && !chosen.contains(&own)
        {
            chosen.push(own);
        }
        chosen
    }

    fn add(&self, e: &mut Event<'_>) -> Outcome {
        let (Some(known), chosen) = (&self.known, self.chosen(&e.ui.fields)) else {
            return Outcome::default();
        };
        if chosen.is_empty() {
            return Outcome::refuse(&words::exercises_choose(EN));
        }
        let count = chosen.len() as u64;
        let added = chosen.into_iter().map(|(name, muscle)| {
            let last = known
                .used
                .iter()
                .find(|used| used.name == name && used.muscle == muscle);
            let mut sets = last.map(|used| used.sets.clone()).unwrap_or_default();
            if sets.is_empty() {
                sets.push(Set {
                    kg: None,
                    reps: None,
                    done: false,
                });
            }
            for set in &mut sets {
                set.done = false;
            }
            Exercise {
                name,
                muscle,
                rest_s: last.map_or(USUAL_REST_S, |used| used.rest_s),
                sets,
                last_time: None,
                previous: Vec::new(),
                rev: 0,
            }
        });
        let now = e.door.now_ms();
        let (act, sentence) = if let Some(open) = &known.open {
            let exercises: Vec<_> = open.exercises.iter().cloned().chain(added).collect();
            let input = json!({
                "id": open.id, "expected_rev": open.rev, "exercises": sessions(&exercises),
            });
            (
                Act::new("workout.save", input),
                words::exercises_added(EN, count),
            )
        } else {
            let starts = format_iso_ms(now);
            let exercises: Vec<_> = added.collect();
            let mut input = json!({
                "id": super::super::mint_uuid_v7(now),
                "starts": starts, "exercises": sessions(&exercises),
            });
            if let Some(offset) = e.door.offset_min(&starts) {
                input["offset_min"] = json!(offset);
            }
            let name = workout_name(e.door, "", "Strength", &starts, None);
            (
                Act::new("workout.add", input),
                fill(&words::gym_started(EN), &[("name", &name)]),
            )
        };
        match e.door.act(&act) {
            Ok(done) => Outcome {
                nav: Nav::Pop,
                ..Outcome::done(&sentence, done.undo)
            },
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

impl RoomScreen for ExercisesRoom {
    fn key(&self) -> String {
        EXERCISES.to_owned()
    }

    fn invalidate_reads(&mut self) {
        self.known = None;
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let frame = room(wire::RoomKind::Sheet, EXERCISES).title(&words::exercises_add(EN));
        b.read(&reads::USED.decl);
        b.read(&reads::RUNNING.decl);
        b.read(&reads::SESSION.decl);
        if self.known.is_none() {
            match Self::know(b) {
                Ok(known) => self.known = Some(known),
                Err(refused) => {
                    return frame
                        .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                        .build();
                }
            }
        }
        let known = self.known.as_ref().expect("read above");
        let units = member_units(b.door);
        let today = b.door.today();
        let kind = wire::RoomTextKind::Search;
        let search = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "search",
            "",
            kind,
            "",
            MAX_TEXT,
        )
        .hint(&words::exercises_search(EN))
        .build();
        let count = self.chosen(&b.ui.fields).len();
        let label = if count == 0 {
            words::exercises_add_none(EN)
        } else {
            let count = count.to_string();
            fill(&words::exercises_add_some(EN), &[("n", &count)])
        };
        let save = form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &label,
                save: Handler::Tag("add".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
                save_enabled: count > 0,
                dirty: count > 0,
                drafted: false,
            },
        );
        let chips = Self::muscles(b, "muscle", &words::muscle_group(EN), true, &self.muscle);
        let mut content = vec![
            form::form(vec![search], Vec::new(), Save::Explicit(save)),
            blocks::choice_block(chips),
        ];
        let term = fold_label(b.ui.fields.value("search").unwrap_or_default());
        let taken: BTreeSet<(&str, &str)> = known
            .open
            .iter()
            .flat_map(|open| &open.exercises)
            .map(|exercise| (exercise.name.as_str(), exercise.muscle.as_str()))
            .collect();
        let wanted = |name: &str, muscle: &str| {
            (self.muscle.is_empty() || self.muscle == muscle)
                && fold_label(name).contains(&term)
                && !taken.contains(&(name, muscle))
        };
        let mut said = BTreeSet::new();
        let lately: Vec<_> = known
            .used
            .iter()
            .filter(|used| wanted(&used.name, &used.muscle))
            .take(LATELY)
            .map(|used| {
                said.insert((used.name.as_str(), used.muscle.as_str()));
                let day = civil::short(EN, &b.door.local_day(&used.last_time), &today);
                let meta = used.sets.last().map(|set| {
                    let figure = set_words(units, set, true);
                    fill(
                        &words::exercises_last(EN),
                        &[("figure", &figure), ("day", &day)],
                    )
                });
                self.row(b, &used.name, &used.muscle, &meta.unwrap_or_default())
            })
            .collect();
        if !lately.is_empty() {
            content.push(
                blocks::section(&mut b.sel, "section/lately", &words::exercises_lately(EN))
                    .blocks(lately)
                    .into_block(),
            );
        }
        let mut rest: Vec<(&str, &str)> = known
            .used
            .iter()
            .map(|used| (used.name.as_str(), used.muscle.as_str()))
            .chain(reads::EXERCISES.iter().copied())
            .filter(|(name, muscle)| wanted(name, muscle))
            .filter(|each| said.insert(*each))
            .collect();
        rest.sort_by_key(|(name, _)| fold_label(name));
        let mut rows: Vec<_> = rest
            .into_iter()
            .map(|(name, muscle)| self.row(b, name, muscle, muscle))
            .collect();
        if !self.own {
            let tag = Handler::Tag("own_open".to_owned());
            let own = blocks::row(&mut b.sel, "own_open", &words::exercises_own(EN), tag).add();
            rows.push(own.into_block());
        }
        if self.own {
            content.push(self.own_form(b));
        }
        if !rows.is_empty() {
            content.push(
                blocks::section(&mut b.sel, "section/all", &words::exercises_all(EN))
                    .blocks(rows)
                    .into_block(),
            );
        }
        content.push(blocks::footnote(&words::exercises_foot(EN)));
        frame.ready(content).build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match (tag, input) {
            ("muscle", Input::Option(muscle)) => {
                self.muscle = if muscle == "all" {
                    String::new()
                } else {
                    muscle.clone()
                };
            }
            ("own_muscle", Input::Option(muscle)) => self.own_muscle = Some(muscle.clone()),
            ("own_open", _) => {
                self.own = true;
                let typed = e.ui.fields.value("search").unwrap_or_default().trim();
                let typed = typed.to_owned();
                e.ui.fields.reset("own", typed);
            }
            ("add", _) => return self.add(e),
            _ => {
                let Some((muscle, name)) = tag
                    .strip_prefix("pick/")
                    .and_then(|pick| pick.split_once('/'))
                else {
                    return Outcome::default();
                };
                let pick = (name.to_owned(), muscle.to_owned());
                if let Some(at) = self.picked.iter().position(|each| *each == pick) {
                    self.picked.remove(at);
                } else {
                    self.picked.push(pick);
                }
            }
        }
        Outcome::default()
    }
}
