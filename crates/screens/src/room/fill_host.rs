//! The rooms of the iPhone's fill extension (#1301): the pages of [`super::fill`] and no others, over the
//! sealed copy. The process holds no vault, so nothing here can read or change one.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use centraid_api_proto::core_v1 as wire;
use centraid_core::locker_fill::copy::InCopy;
use centraid_core::locker_fill::{Desk, ROOM, Standing};
use centraid_core::{CoreError, Result};
use centraid_vault::Clock as _;
use centraid_vault::clock::SystemClock;
use centraid_vault::time::FireZone;
use wire::locker_fill_answered as answered;
use wire::locker_fill_call as called;
use wire::locker_fill_request::Kind as Ask;

use super::door::{Done, Door, Refused};
use super::fill::{self, NOT_READY, OFF};
use super::rooms::{Refusal, Rooms, Shown};
use super::selector::Act;
use crate::kit::civil::HourCycle;

const TAB: &str = "fill";

pub struct FillHost {
    copy: Arc<InCopy>,
    held: Mutex<Held>,
}

struct Held {
    rooms: Rooms,
    door: FillDoor,
}

struct FillDoor {
    desk: Desk,
    biometry: String,
    time_zone: Option<FireZone>,
    hour_12: bool,
}

impl Door for FillDoor {
    fn undo_generation(&self) -> u64 {
        0
    }

    fn act(&self, _: &Act) -> std::result::Result<Done, Refused> {
        Err(Refused::no_locker())
    }

    fn undo(&self) -> std::result::Result<Done, Refused> {
        Err(Refused::no_locker())
    }

    fn now_ms(&self) -> i64 {
        SystemClock.now_ms()
    }

    fn platform(&self) -> String {
        "ios".to_owned()
    }

    fn biometry(&self) -> String {
        self.biometry.clone()
    }

    fn time_zone(&self) -> Option<FireZone> {
        self.time_zone.clone()
    }

    fn hour_cycle(&self) -> HourCycle {
        HourCycle::of(self.hour_12)
    }

    fn locker_fill(&self) -> Option<Desk> {
        Some(self.desk.clone())
    }
}

impl FillHost {
    #[must_use]
    pub fn at(folder: impl Into<PathBuf>) -> Self {
        let copy = InCopy::at(folder);
        let desk = Desk::over(Arc::clone(&copy));
        Self {
            copy,
            held: Mutex::new(Held {
                rooms: Rooms::new(fill::registry()),
                door: FillDoor {
                    desk,
                    biometry: "face".to_owned(),
                    time_zone: None,
                    hour_12: false,
                },
            }),
        }
    }

    /// # Errors
    /// A call that is not complete, or a tap on a page that is gone.
    pub fn call(&self, call: &wire::LockerFillCall) -> Result<wire::LockerFillAnswered> {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        held.door.hour_12 = call.hour_12;
        let kind = match &call.kind {
            Some(called::Kind::Fill(asked)) => answered::Kind::Fill(self.fill(&mut held, asked)?),
            Some(called::Kind::Room(asked)) => answered::Kind::Room(held.room(asked)?),
            None => return Err(unsaid("a call names what it is for")),
        };
        Ok(wire::LockerFillAnswered { kind: Some(kind) })
    }

    fn fill(
        &self,
        held: &mut Held,
        asked: &wire::LockerFillRequest,
    ) -> Result<wire::LockerFillResponse> {
        let answer = wire::LockerFillResponse::default();
        let desk = held.door.desk.clone();
        let ask = match &asked.kind {
            Some(Ask::Copy(copy)) => {
                self.copy.take_key(&copy.key);
                return Ok(answer);
            }
            Some(Ask::End(_)) => {
                desk.end_any();
                held.rooms.close_fill();
                return Ok(answer);
            }
            Some(ask @ (Ask::Fill(_) | Ask::Save(_) | Ask::PasskeyNew(_) | Ask::PasskeyUse(_))) => {
                ask
            }
            _ => {
                return Err(unsaid(
                    "the fill extension asks to fill, to save or for a passkey",
                ));
            }
        };
        held.rooms.close_fill();
        let id = desk.start(ask)?.unwrap_or_else(|| {
            match desk.standing() {
                Standing::Ready => OFF,
                Standing::NotReady => NOT_READY,
            }
            .to_owned()
        });
        Ok(wire::LockerFillResponse {
            room: format!("{ROOM}{id}"),
            ..answer
        })
    }
}

impl Held {
    fn room(&mut self, asked: &wire::RoomRequest) -> Result<wire::RoomResponse> {
        use wire::room_lifecycle::Phase;
        use wire::room_request::Kind as K;
        let Self { rooms, door } = self;
        let mut cancelled = Vec::new();
        let shown = match &asked.kind {
            Some(K::Open(open)) if open.key.starts_with(ROOM) => {
                if !open.biometry.is_empty() {
                    open.biometry.clone_into(&mut door.biometry);
                }
                if !open.time_zone.is_empty() {
                    door.time_zone = FireZone::named(&open.time_zone).ok();
                }
                vec![
                    rooms
                        .open(door, &open.key, TAB, true)
                        .map_err(|refusal| refused(&refusal))?,
                ]
            }
            Some(K::Send(send)) => {
                let event = send.event.clone().unwrap_or_default();
                let counts = rooms.secret_input(send.instance, &event).is_some();
                let shown = rooms
                    .event(door, send.instance, &event)
                    .map_err(|refusal| refused(&refusal))?;
                if counts && shown.is_some() {
                    door.desk.touch();
                }
                let mut shown: Vec<_> = shown.into_iter().collect();
                shown.extend(rooms.take_transitions());
                shown
            }
            Some(K::Lifecycle(lifecycle)) => match lifecycle.phase() {
                Phase::Background => {
                    door.desk.end_any();
                    cancelled = rooms.close_fill();
                    Vec::new()
                }
                Phase::Idle if door.desk.closes_in_ms() == 0 => rooms.redraw_fill(door),
                _ => Vec::new(),
            },
            _ => return Err(unsaid("the fill extension opens the pages that fill")),
        };
        let mut effects = rooms.take_effects();
        effects.append(&mut cancelled);
        Ok(wire::RoomResponse {
            shown: shown.iter().map(Shown::wire).collect(),
            effects,
            secure_epoch: 0,
            locks_in_ms: door.desk.closes_in_ms(),
            member_widgets: None,
        })
    }
}

fn unsaid(detail: &str) -> CoreError {
    CoreError::InvalidRequest {
        detail: detail.to_owned(),
    }
}

fn refused(refusal: &Refusal) -> CoreError {
    unsaid(&refusal.to_string())
}
