#![allow(dead_code)]

#[path = "../vault_support/mod.rs"]
mod room_launch_binding;
mod vault_support;
#[path = "../words_support/mod.rs"]
mod words_support;

mod backup;
mod backup_fake;
mod backup_page;
mod backup_survives_restart;
mod calendar_ics_import;
mod chat_rename;
mod chats_error;
mod courtyard;
mod design_rulings;
mod docs_file_import;
mod golden_apps;
mod golden_notes_docs;
mod icon_keys;
mod locale_tags;
mod locker_journey;
mod locker_lock_delay;
mod money_amount_input;
mod money_import_preview;
mod notes_import;
mod off_thread;
mod one_byte_formatter;
mod pairing;
mod passes_platform;
mod people_import;
mod permission_words;
mod person_edit_form;
mod person_links;
mod promise_support;
mod reminders_capture;
mod reminders_history;
mod room_chat_live;
mod room_event_places;
mod room_follow;
mod room_lists;
mod room_sheet_foot;
mod room_support;
mod rooms;
mod runtime_navigation;
mod search_rows;
mod settings_export;
mod shell_settings;
mod tag_picker;
mod vault_fetch_original;
mod vault_home;
mod vault_restore_pairing;
mod vault_restore_preparation;
mod vault_shelf;
mod words_enter;
mod words_make;
mod words_show;
