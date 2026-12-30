//! THE ROOM BUILDERS (app-plane §1, §5, §6): Rust types and a builder for every block, slot and
//! canvas of `room.proto`; the selector allocator and its handler map; the shared text field's
//! state; keep-my-place; and the runtime that holds a stack of rooms per tab.
//!
//! A screen implements [`RoomScreen`] and returns a `Room` built from its typed reads.
//! The shells draw the room and send `RoomEvent`s; the runtime routes each through the
//! handler map the build made.

mod acted;
mod alert_sheet;
mod around;
pub(crate) mod attachments;
mod avatars;
pub mod blocks;
pub mod calendar;
pub(crate) mod calendar_chrome;
mod calendar_move;
mod changes;
pub mod chat;
mod chat_change;
mod chat_draft;
mod chat_live;
mod chat_reply;
mod chat_stored;
mod chat_text;
pub mod doc_kind;
pub mod docs;
pub mod door;
mod draft;
pub(crate) mod export;
pub mod field;
mod fill;
pub mod fill_host;
pub mod first;
pub mod follow;
pub mod form;
pub mod frame;
pub mod health;
pub mod home;
mod home_add;
pub mod host;
mod inline;
pub mod item_menu;
mod item_row;
pub(crate) mod link_picker;
pub(crate) mod location;
pub mod locker;
mod locker_files;
mod locker_import;
mod locker_make;
mod locker_scan;
pub mod locker_tiles;
mod member_widgets;
pub mod mention;
pub mod money;
pub(crate) mod money_metrics;
pub(crate) mod more;
mod moving;
mod naming;
mod new_alerts;
pub mod notes;
pub mod notify_words;
pub(crate) mod organize;
mod pdf;
pub mod people;
mod people_birthdays;
mod people_doubles;
mod people_photo;
mod people_relation;
mod people_relations;
mod people_ways;
mod person_links;
mod person_picker;
pub mod photos;
mod reminder_place;
pub mod reminders;
mod reminders_filter;
pub mod reminders_smart;
mod reminders_staged;
mod reminders_typed;
pub(crate) mod reminders_view;
mod repeat_sheet;
pub mod rooms;
pub mod said;
pub(crate) mod schedule_words;
pub mod screen;
pub(crate) mod search_view;
mod selecting;
pub mod selector;
pub mod setup;
pub mod shell;
pub mod snapshot;
pub mod snooze;
mod tags;
mod text_editor;
pub(crate) mod timeline;
pub mod trash;
pub mod ui;
mod unread;
mod values;
pub mod versions;
pub mod widgets;
mod writing;
mod zone_sheet;

pub use door::{Done, Door, Refused, ResolvedRoomMoment};
pub use host::RoomRuntime;
pub use rooms::{Move, Refusal, Rooms, Shown};
pub use screen::{Build, Event, Input, Nav, Outcome, Registry, RoomScreen, Status};
pub use selector::{Act, Handler, HandlerMap, RoomError, Sel};
pub use ui::{Place, Scroll, Ui};

fn mint_uuid_v7(now_ms: i64) -> String {
    use rand::RngCore as _;
    let mut bytes = [0u8; 16];
    bytes[..6].copy_from_slice(&now_ms.max(0).to_be_bytes()[2..]);
    rand::rng().fill_bytes(&mut bytes[6..]);
    bytes[6] = (bytes[6] & 0x0f) | 0x70;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    centraid_vault::id::format_id_bytes(&bytes).expect("a sixteen-byte UUID")
}

#[cfg(test)]
mod tests {
    use super::mint_uuid_v7;

    #[test]
    fn room_ids_carry_the_supplied_time_and_uuid_version() {
        for ms in [-1_i64, 0, 1_795_687_200_000] {
            let id = centraid_vault::id::parse_id_bytes(&mint_uuid_v7(ms)).unwrap();
            assert_eq!(id[..6], ms.max(0).to_be_bytes()[2..]);
            assert_eq!(id[6] >> 4, 7);
            assert_eq!(id[8] >> 6, 2);
        }
    }
}
