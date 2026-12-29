//! Adjust date and time: the member changes the moment a photo was taken. The photo keeps its
//! earlier moment as an earlier version; Places and Around this follow the new one.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::photos as reads;
use centraid_vault::clock::{format_iso_ms, parse_iso_ms};
use serde_json::json;

use super::super::form::{self, Explicit, Save};
use super::super::frame::room;
use super::super::screen::{Build, Event, Input, Outcome, RoomScreen};
use super::super::selector::{Act, Handler};
use super::{EN, committed_pop, edit_targets, taken_wall};
use crate::kit::civil;
use crate::strings::{photos as words, shared};

const FIELD: &str = "when";

pub(super) struct AdjustWhen {
    id: String,
    photos: Vec<reads::SelectedPhoto>,
    original: String,
    error: Option<String>,
}

impl AdjustWhen {
    pub(super) fn new(id: String) -> Self {
        Self {
            id,
            photos: Vec::new(),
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

impl RoomScreen for AdjustWhen {
    fn key(&self) -> String {
        format!("photos/photo/{}/when", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if self.photos.is_empty() {
            self.photos = match edit_targets(b, &self.id) {
                Ok(photos) => photos,
                Err(error) => {
                    return room(wire::RoomKind::Sheet, &self.key())
                        .title(&words::when_title(EN))
                        .failed(&mut b.sel, &error, &shared::kit_retry(EN))
                        .build();
                }
            };
            self.photos.sort_by_key(|photo| photo.at);
            if let Some(first) = self.photos.first() {
                self.original = taken_wall(b.door, &format_iso_ms(first.at), first.offset_min);
                b.ui.fields.get_or(FIELD, &self.original);
            }
        }
        let several = self.photos.len() > 1;
        let label = if several {
            words::when_first(EN)
        } else {
            words::when_field(EN)
        };
        let value = b.ui.fields.value(FIELD).unwrap_or_default().to_owned();
        let mut field = form::moment(
            &mut b.sel,
            b.door,
            FIELD,
            &label,
            form::When::DayTime(&value),
        );
        if several {
            field = field.note(&words::when_shift(EN));
        }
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
        let Some(first) = self.photos.first() else {
            return Outcome::refuse(&words::not_found(EN));
        };
        let instant = match first.offset_min {
            Some(offset) => instant_at_offset(&wall, offset),
            None => e.door.resolve_wall_time(&wall).ok().map(|at| at.instant),
        };
        let Some(instant) = instant else {
            self.error = Some(words::when_invalid(EN));
            return Outcome::default();
        };
        let edit = |photo: &reads::SelectedPhoto, instant: String| {
            Act::new(
                "photo.edit",
                json!({ "id": photo.id, "taken_at": instant, "expected_rev": photo.revision }),
            )
        };
        if self.photos.len() == 1 {
            return e
                .door
                .act(&edit(first, instant))
                .map_or_else(|refused| Outcome::refuse(&refused.0), committed_pop);
        }
        if wall == self.original {
            return Outcome::pop();
        }
        // The picker only displays minutes. Keep the seconds and milliseconds of every shot.
        let first_minute = first.at.checked_sub(first.at.rem_euclid(60_000));
        let Some(delta) = parse_iso_ms(&instant)
            .zip(first_minute)
            .and_then(|(at, before)| at.checked_sub(before))
        else {
            self.error = Some(words::when_invalid(EN));
            return Outcome::default();
        };
        let acts: Option<Vec<_>> = self
            .photos
            .iter()
            .map(|photo| {
                let at = photo.at.checked_add(delta)?;
                let instant = format_iso_ms(at);
                (parse_iso_ms(&instant) == Some(at)).then(|| edit(photo, instant))
            })
            .collect();
        let Some(acts) = acts else {
            self.error = Some(words::when_invalid(EN));
            return Outcome::default();
        };
        super::commit_selection(e, &acts, &words::when_changed(EN))
    }
}
