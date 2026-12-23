//! Send a copy of one photo or several. A copy says nothing of where it was taken; photos that hold
//! a location ask first, with that choice off.

use std::collections::BTreeSet;

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::photos as reads;

use super::super::blocks;
use super::super::door::Door;
use super::super::export;
use super::super::frame::room;
use super::super::screen::{Build, Event, Input, Outcome, RoomScreen};
use super::super::selector::Handler;
use super::{EN, copy_name, format_bytes, originals_at, stored};
use crate::strings::{fill, photos as words, shared};

/// What one send carries, a photo or a selection of them: 500 MB of originals.
pub(super) const MAX_BYTES: u64 = 500_000_000;

pub(super) const ROUTE: &str = "photos/send/";

pub(super) struct SendPage {
    ids: Vec<String>,
    with_location: bool,
}

impl SendPage {
    pub(super) fn of(ids: &str) -> Self {
        Self {
            ids: ids.split(',').map(str::to_owned).collect(),
            with_location: false,
        }
    }
}

fn verb(count: usize) -> String {
    if count > 1 {
        words::selection_send_copies(EN)
    } else {
        words::verb_send_copy(EN)
    }
}

/// Send a copy, by way of the location question when any of the photos holds one.
pub(super) fn send(e: &mut Event<'_>, ids: &[String]) -> Outcome {
    if ids.is_empty() {
        return Outcome::default();
    }
    let photos = match sendable(e.door, ids) {
        Ok(photos) => photos,
        Err(why) => return Outcome::refuse(&why),
    };
    if photos.iter().any(|photo| photo.lat.is_some()) {
        return Outcome::push(&format!("{ROUTE}{}", ids.join(",")));
    }
    hand_over(e.door, &photos, None)
}

fn sendable(door: &dyn Door, ids: &[String]) -> Result<Vec<reads::PhotoDetail>, String> {
    let mut photos = Vec::with_capacity(ids.len());
    let mut total = 0_u64;
    for id in ids {
        let photo = stored(door, id)?;
        total = total.saturating_add(u64::try_from(photo.size).unwrap_or(0));
        photos.push(photo);
    }
    if total > MAX_BYTES {
        let size = format_bytes(i64::try_from(MAX_BYTES).unwrap_or(i64::MAX));
        return Err(fill(&words::send_copies_too_big(EN), &[("size", &size)]));
    }
    Ok(photos)
}

/// The originals as this phone holds them, handed to the system share sheet together, with what the
/// member answered to the location question when it was asked.
fn hand_over(door: &dyn Door, photos: &[reads::PhotoDetail], asked: Option<bool>) -> Outcome {
    let mut items: Vec<wire::ShellShareItem> = Vec::with_capacity(photos.len());
    let mut names = BTreeSet::new();
    let undo = |items: &[wire::ShellShareItem]| {
        for item in items.iter().filter(|item| !item.path.is_empty()) {
            door.remove_export(&item.path);
        }
    };
    let mut originals = originals_at(door, photos);
    for photo in photos {
        let os_ref = originals
            .remove(&photo.id)
            .map(|original| original.os_ref)
            .unwrap_or_default();
        let path = if os_ref.is_empty() {
            let Ok(bytes) = door.held_bytes(&photo.blob, MAX_BYTES) else {
                undo(&items);
                return Outcome::refuse(&shared::original_unavailable(EN));
            };
            let Ok(path) = door.stage_export(&bytes) else {
                undo(&items);
                return Outcome::refuse(&shared::export_prepare_failed(EN));
            };
            path
        } else {
            String::new()
        };
        let mut name = copy_name(photo);
        if !names.insert(name.clone()) {
            name = format!("{} {name}", items.len() + 1);
            names.insert(name.clone());
        }
        items.push(wire::ShellShareItem {
            name,
            media_type: photo.media_type.clone(),
            path,
            os_ref,
            strip_location: asked != Some(true),
            ..Default::default()
        });
    }
    export::share_files(items, &verb(photos.len()), asked.is_some())
}

impl RoomScreen for SendPage {
    fn key(&self) -> String {
        format!("{ROUTE}{}", self.ids.join(","))
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let verb = verb(self.ids.len());
        let choice = blocks::row(
            &mut b.sel,
            "send/location",
            &words::send_include_location(EN),
            Handler::Tag("location".to_owned()),
        )
        .meta(&words::send_include_location_meta(EN))
        .toggle(self.with_location)
        .into_block();
        let choice = blocks::section(&mut b.sel, "section/send", "")
            .block(choice)
            .into_block();
        let mut send = blocks::action(
            &mut b.sel,
            "send/go",
            &verb,
            "",
            Handler::Tag("send".to_owned()),
        );
        send.primary = true;
        room(wire::RoomKind::Sheet, &self.key())
            .title(&verb)
            .back(&mut b.sel, &shared::kit_dismiss(EN))
            .foot(send)
            .ready(vec![choice])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        match tag {
            "location" => self.with_location = !self.with_location,
            "send" => {
                return match sendable(e.door, &self.ids) {
                    Ok(photos) => hand_over(e.door, &photos, Some(self.with_location)),
                    Err(why) => Outcome::refuse(&why),
                };
            }
            _ => {}
        }
        Outcome::default()
    }
}
