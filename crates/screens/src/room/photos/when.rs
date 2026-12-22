//! Adjust date and time: the member changes the moment a photo was taken. The photo keeps its
//! earlier moment as an earlier version; Places and Around this follow the new one.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::photos as reads;
use centraid_domain::read::Args;
use serde_json::json;

use super::super::door::Door;
use super::super::form::{self, Explicit, Save};
use super::super::frame::room;
use super::super::screen::{Build, Event, Input, Outcome, RoomScreen};
use super::super::selector::{Act, Handler};
use super::{EN, capture_local, committed_pop, short_day, stamp_date};
use crate::kit::civil;
use crate::strings::{photos as words, shared};

const FIELD: &str = "when";

pub(super) struct AdjustWhen {
    id: String,
    initialized: bool,
    original: String,
    error: Option<String>,
}

impl AdjustWhen {
    pub(super) fn new(id: String) -> Self {
        Self {
            id,
            initialized: false,
            original: String::new(),
            error: None,
        }
    }
}

/// The instant a wall clock in the photo's own zone (minutes east of UTC) names, as the vault
/// spells it.
fn instant_at_offset(wall: &str, offset_min: i64) -> Option<String> {
    let day = wall.get(..10)?;
    let hour: i64 = wall.get(11..13)?.parse().ok()?;
    let minute: i64 = wall.get(14..16)?.parse().ok()?;
    if !(0..24).contains(&hour) || !(0..60).contains(&minute) {
        return None;
    }
    let ms = civil::epoch_day_of(day)? * 86_400_000 + (hour * 60 + minute - offset_min) * 60_000;
    Some(centraid_vault::clock::format_iso_ms(ms))
}

fn shown(door: &dyn Door, wall: &str) -> String {
    if wall.len() < 16 {
        return wall.to_owned();
    }
    format!("{} {}", stamp_date(short_day(wall)), door.clock_at(wall))
}

impl RoomScreen for AdjustWhen {
    fn key(&self) -> String {
        format!("photos/photo/{}/when", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let photo = match b.run(&reads::BY_ID, &Args::new().text("id", &self.id)) {
            Ok(answer) => answer.rows.into_iter().next(),
            Err(err) => {
                return room(wire::RoomKind::Sheet, &self.key())
                    .title(&words::when_title(EN))
                    .failed(&mut b.sel, &err.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let Some(photo) = photo else {
            return room(wire::RoomKind::Sheet, &self.key())
                .title(&words::when_title(EN))
                .failed(&mut b.sel, &words::not_found(EN), &shared::kit_retry(EN))
                .build();
        };
        if !self.initialized {
            self.initialized = true;
            let local = capture_local(b.door, &photo);
            b.ui.fields.get_or(FIELD, &local.stamp);
            self.original = local.stamp.clone();
        }
        let value = b.ui.fields.value(FIELD).unwrap_or_default().to_owned();
        let mut field = form::moment(
            &mut b.sel,
            b.door.hour_cycle(),
            FIELD,
            &words::when_field(EN),
            wire::RoomMoment {
                kind: wire::RoomMomentKind::DayTime as i32,
                display: shown(b.door, &value),
                value: value.clone(),
                ..wire::RoomMoment::default()
            },
        )
        .required();
        if let Some(error) = &self.error {
            field = field.error(error);
        }
        let save_label = shared::kit_save(EN);
        let cancel_label = shared::kit_cancel(EN);
        let save = form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &save_label,
                cancel_label: &cancel_label,
                save_enabled: value.len() >= 16,
                dirty: value != self.original,
                drafted: false,
                save: Handler::Tag("save".to_owned()),
                cancel: Handler::Back,
            },
        );
        let block = form::form(vec![field.build()], Vec::new(), Save::Explicit(save));
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::when_title(EN))
            .ready(vec![block])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match (tag, input) {
            (FIELD, Input::Moment(value) | Input::Text(value)) => {
                if let Some(field) = e.ui.fields.get_mut(FIELD) {
                    field.set(value.trim());
                }
                self.error = None;
                Outcome::default()
            }
            ("save", _) => self.save(e),
            _ => Outcome::default(),
        }
    }
}

impl AdjustWhen {
    fn save(&mut self, e: &mut Event<'_>) -> Outcome {
        let wall =
            e.ui.fields
                .value(FIELD)
                .unwrap_or_default()
                .trim()
                .to_owned();
        let photo = match e
            .door
            .reader()
            .and_then(|reader| {
                reader
                    .run(&reads::BY_ID, &Args::new().text("id", &self.id))
                    .map_err(|error| super::super::door::Refused(error.to_string()))
            })
            .map(|answer| answer.rows.into_iter().next())
        {
            Ok(Some(photo)) => photo,
            Ok(None) => return Outcome::refuse(&words::not_found(EN)),
            Err(refused) => return Outcome::refuse(&refused.0),
        };
        let instant = match photo.offset_min {
            Some(offset) => instant_at_offset(&wall, offset),
            None => e.door.resolve_wall_time(&wall).ok().map(|at| at.instant),
        };
        let Some(instant) = instant else {
            self.error = Some(words::when_invalid(EN));
            return Outcome::default();
        };
        match e.door.act(&Act::new(
            "photo.edit",
            json!({ "id": self.id, "taken_at": instant }),
        )) {
            Ok(done) => committed_pop(done, &words::when_saved(EN)),
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}
