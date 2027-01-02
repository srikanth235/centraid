//! Moving an event to another time: dragged in the grid, or a step at a time from its menu.

use std::collections::BTreeSet;

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::{calendar as reads, entity, photos};
use centraid_domain::read::{Args, Read};
use centraid_vault::time::recurrence::shift_temporal;
use serde_json::{Value, json};

use super::blocks;
use super::calendar::{
    effective_occurrence_time, local_wall, minutes_label, now_minute_of,
    occurrence_expected_current, parse_ymd, shift_day, temporal_delta_ms,
};
use super::door::{Door, Refused};
use super::screen::{Build, Event, Outcome};
use super::selector::{Act, Handler, Sel};
use crate::kit::civil;
use crate::strings::{Locale, calendar as words, fill, shared};

const EN: Locale = Locale::En;
const SHIFT: &str = "event:shift:";
const DAY: i64 = 1440;
/// A menu's own steps, in minutes.
const STEPS: [(&str, i64); 4] = [
    ("earlier", -15),
    ("later", 15),
    ("day-before", -DAY),
    ("day-after", DAY),
];

/// The event, or one day of a series, that a grid item stands for.
pub(super) fn item_selector(day: &str, id: &str, occurrence: Option<&str>) -> String {
    occurrence.map_or_else(
        || format!("cal/{day}/event/{id}"),
        |key| format!("cal/{day}/event/{id}/occurrence/{key}"),
    )
}

fn item_named(selector: &str) -> Option<(&str, &str, Option<&str>)> {
    let (day, rest) = selector.strip_prefix("cal/")?.split_once("/event/")?;
    Some(match rest.split_once("/occurrence/") {
        Some((id, key)) => (day, id, Some(key)),
        None => (day, rest, None),
    })
}

/// Which of these events stay where they are: followed from the phone, or someone else's to move.
pub(super) fn held<'a>(
    b: &mut Build<'_>,
    ids: impl Iterator<Item = &'a str>,
) -> Result<BTreeSet<String>, Refused> {
    let ids: Vec<String> = ids
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(str::to_owned)
        .collect();
    let mut held = BTreeSet::new();
    for page in ids.chunks(photos::TILES_AT_ONCE) {
        held.extend(b.run(&reads::HELD_IN_PLACE, &photos::tiles_of(page))?.rows);
    }
    Ok(held)
}

pub(super) fn length(event: &reads::EventSummary) -> u32 {
    let ends = event.ends.as_deref();
    ends.and_then(|ends| temporal_delta_ms(&event.starts, ends))
        .map_or(60, |ms| u32::try_from(ms / 60_000).unwrap_or_default())
}

/// "Change time" in an event's menu.
pub(super) fn menu_item(
    sel: &mut Sel,
    at: &str,
    id: &str,
    occurrence: Option<&str>,
) -> wire::RoomMenuItem {
    let whole = occurrence.map_or_else(|| id.to_owned(), |key| format!("{id}/{key}"));
    let labels = [
        words::move_earlier(EN),
        words::move_later(EN),
        words::move_day_before(EN),
        words::move_day_after(EN),
    ];
    let steps = STEPS.iter().zip(labels).map(|((name, _), label)| {
        let tag = Handler::Tag(format!("{SHIFT}{name}:{whole}"));
        blocks::menu_item(sel, &format!("{at}/time/{name}"), &label, tag)
    });
    let steps = steps.collect();
    blocks::iconed_item(blocks::submenu(&words::move_time(EN), steps), "Clock")
}

/// A step from any menu that offers one.
pub(super) fn handle(e: &Event<'_>, tag: &str) -> Option<Outcome> {
    let (name, whole) = tag.strip_prefix(SHIFT)?.split_once(':')?;
    let (_, step) = STEPS.iter().find(|(step, _)| *step == name)?;
    let (id, key) = whole
        .split_once('/')
        .map_or((whole, None), |(id, key)| (id, Some(key)));
    let moved = Placed::read(e.door, id, key).and_then(|placed| {
        let at = i64::from(placed.minute) + step;
        let day = shift_day(&placed.day, at.div_euclid(DAY));
        let minute = u32::try_from(at.rem_euclid(DAY)).unwrap_or_default();
        placed.put(e.door, &day, minute)
    });
    Some(moved.unwrap_or_else(|refused| Outcome::refuse(&refused.0)))
}

/// An event let go of over another day or time of the grid.
pub(super) fn dropped(e: &Event<'_>, moved: &wire::RoomCalendarMoved) -> Outcome {
    let Some((day, id, key)) = item_named(&moved.item) else {
        return Outcome::default();
    };
    if parse_ymd(&moved.day).is_none() || i64::from(moved.minute) >= DAY {
        return Outcome::default();
    }
    let put = Placed::read(e.door, id, key).and_then(|placed| {
        if placed.day != day || placed.minute != moved.from_minute {
            return Err(Refused(words::move_stale(EN)));
        }
        placed.put(e.door, &moved.day, moved.minute)
    });
    put.unwrap_or_else(|refused| Outcome::refuse(&refused.0))
}

/// Where an event stands now, on this phone's clock.
struct Placed {
    id: String,
    occurrence: Option<(String, Value)>,
    rev: i64,
    starts: String,
    ends: Option<String>,
    timing: String,
    zone: Option<String>,
    day: String,
    minute: u32,
}

fn first<R: 'static>(door: &dyn Door, read: &Read<R>, args: &Args) -> Result<Option<R>, Refused> {
    let unread = |_| Refused(shared::read_failed(EN));
    let answer = door.reader()?.run(read, args).map_err(unread)?;
    Ok(answer.rows.into_iter().next())
}

impl Placed {
    fn read(door: &dyn Door, id: &str, key: Option<&str>) -> Result<Self, Refused> {
        let named = Args::new().text("id", id);
        let rev = first(door, &entity::REVISION_HEAD, &named)?.map(|head| head.seq);
        let event = first(door, &reads::BY_ID, &named)?;
        let (Some(rev), Some(event)) = (rev, event) else {
            return Err(Refused(words::error_not_found(EN)));
        };
        let alone = photos::tiles_of(&[id.to_owned()]);
        if first(door, &reads::HELD_IN_PLACE, &alone)?.is_some() {
            return Err(Refused(words::move_held(EN)));
        }
        let (starts, ends, timing, zone, occurrence) = match key {
            None => (event.starts, event.ends, event.timing, event.zone, None),
            Some(key) => {
                let day = Args::new()
                    .text("series_id", id)
                    .text("original_start", key);
                let kept = first(door, &reads::OCCURRENCE_BY_KEY, &day)?;
                let (starts, ends, timing, zone) =
                    effective_occurrence_time(door, &event, key, kept.as_ref())?;
                let kept = occurrence_expected_current(kept.as_ref());
                (starts, ends, timing, zone, Some((key.to_owned(), kept)))
            }
        };
        let wall = local_wall(door, &starts, &timing).filter(|_| timing != "all-day");
        let wall = wall.ok_or_else(|| Refused(words::move_held(EN)))?;
        Ok(Self {
            id: id.to_owned(),
            occurrence,
            rev,
            starts,
            ends,
            timing,
            zone,
            day: wall.get(..10).unwrap_or_default().to_owned(),
            minute: now_minute_of(&wall),
        })
    }

    /// Keeps the length, the time zone and the alerts, and moves one day of a series alone.
    fn put(self, door: &dyn Door, day: &str, minute: u32) -> Result<Outcome, Refused> {
        if self.day == day && self.minute == minute {
            return Ok(Outcome::default());
        }
        let wall = format!("{day}T{:02}:{:02}", minute / 60, minute % 60);
        let starts = if self.timing == "floating" {
            Some(wall)
        } else {
            civil::editor_instant(&wall, None, door.time_zone())
        };
        let starts = starts.ok_or_else(|| Refused(words::move_no_such_time(EN)))?;
        let by = temporal_delta_ms(&self.starts, &starts)
            .ok_or_else(|| Refused(shared::read_failed(EN)))?;
        let ends = self.ends.as_deref().map(|ends| shift_temporal(ends, by));
        let mut changed = json!({
            "id": self.id,
            "expected_rev": self.rev,
            "timing": self.timing,
            "starts": starts,
            "ends": ends,
            "zone": self.zone,
        });
        let when = fill(
            &words::moved_when(EN),
            &[
                ("day", &civil::short_in_line(EN, day, &door.today())),
                ("time", &minutes_label(door, minute)),
            ],
        );
        let (command, said) = match self.occurrence {
            None => ("event.edit", words::status_moved(EN)),
            Some((key, kept)) => {
                for name in KEPT_OF_A_DAY {
                    if let Some(value) = kept.get(name).filter(|value| !value.is_null()) {
                        changed[*name] = value.clone();
                    }
                }
                changed["original_start"] = json!(key);
                changed["action"] = json!("override");
                changed["preserve_exact"] = json!(true);
                changed["expected_current"] = kept;
                ("event.edit_occurrence", words::status_moved_day(EN))
            }
        };
        let done = door.act(&Act::new(command, changed))?;
        Ok(Outcome::done(&fill(&said, &[("when", &when)]), done.undo))
    }
}

/// What a day of a series may already say for itself beside its time.
pub(super) const KEPT_OF_A_DAY: &[&str] = &[
    "title",
    "description",
    "url",
    "conference_url",
    "location",
    "lat",
    "lon",
    "place_id",
];
