#![allow(dead_code)]

#[path = "../vault_support/mod.rs"]
mod vault_support;
#[path = "../words_support/mod.rs"]
mod words_support;

mod backup;
mod backup_page;
mod backup_survives_restart;
mod calendar_promises;
mod docs_words;
mod draft_resume;
mod editor_dirty;
mod export_flow;
mod golden_apps;
mod icon_keys;
mod locale_tags;
mod money_promises;
mod notes_history;
mod notes_words;
mod off_thread;
mod one_byte_formatter;
mod pairing;
mod passes_platform;
mod people_promises;
mod permission_words;
mod photos_delete;
mod photos_free_space;
mod photos_selection;
mod promise_charter;
mod promise_support;
mod room_chat_live;
mod room_follow;
mod rooms;
mod runtime_navigation;
mod settings_export;
mod shell_boundaries;
mod shell_settings;
mod trash_empty;
mod vault_fetch_original;
mod vault_home;
mod vault_restore_pairing;
mod vault_restore_preparation;
mod vault_shelf;
mod words_enter;
mod words_make;
mod words_show;
