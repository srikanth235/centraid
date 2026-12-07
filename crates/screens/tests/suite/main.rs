#![allow(dead_code)]

#[path = "../vault_support/mod.rs"]
mod vault_support;
#[path = "../words_support/mod.rs"]
mod words_support;

mod backup;
mod backup_page;
mod backup_survives_restart;
mod chat_locker;
mod golden_apps;
mod icon_keys;
mod locale_tags;
mod locker_history;
mod locker_lock_delay;
mod locker_secrets;
mod locker_shared_passwords;
mod locker_shelf;
mod locker_surfaces;
mod locker_undo;
mod locker_wall;
mod off_thread;
mod one_byte_formatter;
mod pairing;
mod passes_platform;
mod permission_words;
mod reminders_editor;
mod reminders_undo;
mod room_chat_live;
mod room_follow;
mod room_support;
mod rooms;
mod runtime_navigation;
mod settings_export;
mod shell_settings;
mod vault_fetch_original;
mod vault_home;
mod vault_restore_pairing;
mod vault_restore_preparation;
mod vault_shelf;
mod words_enter;
mod words_make;
mod words_show;
