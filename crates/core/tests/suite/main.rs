#![allow(dead_code)]

#[path = "../common/mod.rs"]
mod common;

mod assist_mock;
mod assist_session;
mod assist_vault;
mod backup_check;
mod backup_fake;
mod backup_inflight;
mod backup_journeys;
mod backup_priority;
mod backup_readback;
mod backup_status;
mod backup_unknown_size;
mod backup_v0;
mod backup_volume;
mod backup_work;
mod camera_import;
mod damaged_record;
mod device;
mod drafts;
mod follow;
mod library_assets;
mod locker_fill;
mod locker_fill_copy;
mod locker_history_reveal;
mod locker_import;
mod locker_session;
mod log_hygiene;
mod notify;
mod phone_backup;
mod phone_space;
mod restore_damaged;
mod restore_directory;
mod restore_edges;
mod screens_clock;
mod send;
mod shelf_damaged;
mod shell_backup;
mod v0_backup_invariants;
mod v0_recovery_acceptance;
