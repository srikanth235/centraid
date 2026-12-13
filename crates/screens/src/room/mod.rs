//! THE ROOM BUILDERS (app-plane §1, §5, §6): Rust types and a builder for every block, slot and
//! canvas of `room.proto`; the selector allocator and its handler map; the shared text field's
//! state; keep-my-place; and the runtime that holds a stack of rooms per tab.
//!
//! A screen implements [`RoomScreen`] and returns a `Room` built from its typed reads.
//! The shells draw the room and send `RoomEvent`s; the runtime routes each through the
//! handler map the build made.

pub(crate) mod attachments;
pub mod blocks;
pub mod calendar;
pub(crate) mod calendar_chrome;
pub mod chat;
mod chat_live;
mod chat_stored;
mod chat_text;
pub mod doc_kind;
pub mod docs;
pub mod door;
pub(crate) mod export;
pub mod field;
pub mod first;
pub mod follow;
pub mod form;
pub mod frame;
pub mod health;
pub mod home;
pub mod host;
pub(crate) mod link_picker;
pub mod locker;
pub mod locker_tiles;
pub mod mention;
pub mod money;
pub(crate) mod money_metrics;
pub(crate) mod more;
pub mod notes;
pub mod notify_words;
pub(crate) mod organize;
pub mod people;
mod person_links;
pub mod photos;
pub mod reminders;
pub mod reminders_smart;
mod reminders_staged;
pub(crate) mod reminders_view;
pub mod rooms;
pub mod said;
pub(crate) mod schedule_words;
pub mod screen;
pub(crate) mod search_view;
pub mod selector;
pub mod setup;
pub mod shell;
pub mod snapshot;
pub(crate) mod timeline;
pub mod ui;
pub mod versions;
pub mod widgets;

pub use door::{Done, Door, Refused, ResolvedRoomMoment};
pub use host::RoomRuntime;
pub use rooms::{Move, Refusal, Rooms, Shown};
pub use screen::{Build, Event, Input, Nav, Outcome, Registry, RoomScreen, Status};
pub use selector::{Act, Handler, HandlerMap, RoomError, Sel};
pub use ui::{Place, Scroll, Ui};
