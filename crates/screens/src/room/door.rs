//! WHAT A ROOM MAY ASK OF THE CORE: run one catalogue action, take it back, and the time. A room
//! never opens the vault itself; the core hands the runtime this door.

use centraid_api_proto::core_v1 as wire;

use super::selector::Act;

/// An action that ran.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Done {
    /// The status line's sentence ("Note moved to trash").
    pub sentence: String,
    /// Whether the status line offers Undo.
    pub undo: bool,
    /// A real committed action replaced the host's previous Undo slot.
    pub supersedes_undo: bool,
    /// Typed command result for room actions that need the command's exact counts.
    pub output: Option<serde_json::Value>,
}

/// An action the core refused, in words written for the member.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused(pub String);

impl Refused {
    /// What a room says for `error`: the core's member-facing sentence. The error itself is
    /// written for a log, and goes there.
    #[must_use]
    pub fn of(error: &centraid_core::CoreError) -> Self {
        tracing::debug!(%error, "the core refused a room");
        Self(error.sentence())
    }

    pub(super) fn no_locker() -> Self {
        Self(crate::strings::locker::open_failed(
            crate::strings::Locale::En,
        ))
    }

    /// A read that failed below the core's door.
    #[must_use]
    pub fn unread(error: impl std::fmt::Display) -> Self {
        tracing::debug!(%error, "a room's read failed");
        Self(crate::strings::shared::read_failed(
            crate::strings::Locale::En,
        ))
    }
}

/// A floating room date/time resolved using the open vault's time zone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedRoomMoment {
    /// Canonical UTC instant spelling used by vault commands.
    pub instant: String,
    /// True when the local wall clock occurs twice; the earlier instant is selected.
    pub overlap: bool,
}

/// Safe projection of one earlier Locker version. Sealed values are never present here.
#[derive(Debug, Clone, PartialEq)]
pub struct LockerEarlierPreview {
    pub added: Vec<String>,
    pub title: String,
    pub item_type: String,
    pub fields: Vec<LockerEarlierFieldPreview>,
    pub passkeys: Vec<LockerEarlierPasskeyPreview>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LockerEarlierFieldPreview {
    pub id: String,
    pub field_key: Option<String>,
    pub section: String,
    pub label: String,
    pub kind: String,
    pub position: f64,
    /// Plain value only; sealed, OTP and file fields are always `None`.
    pub value: Option<String>,
    /// Whether this historical field differs from the current live field.
    pub changed: bool,
    pub gone: bool,
    /// A sealed cell has ciphertext and a key id and can be offered for Reveal; a one-time-code
    /// seed never is.
    pub revealable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockerEarlierPasskeyPreview {
    pub rp_id: String,
    pub display_name: Option<String>,
}

pub trait Door {
    /// Monotonically advances after each committed, nonreplayed content action.
    /// Rooms use this signal to invalidate stale Undo affordances even when a screen
    /// runs the action from its own tag or form handler rather than `Handler::Act`.
    fn undo_generation(&self) -> u64;
    /// What the phone last said about notifications.
    fn alert_facts(&self) -> crate::kit::permission::AlertFacts {
        crate::kit::permission::AlertFacts::default()
    }
    /// The member saved something that should sound: ask the phone if it may.
    fn want_alerts(&self) {}

    /// Whether the current shell can confirm and verify photo-library deletion.
    /// Unknown shells default to false so the destructive action stays hidden.
    fn photo_delete_supported(&self) -> bool {
        false
    }

    fn wallpaper_colors(&self) -> bool {
        false
    }

    fn can_pin_widget(&self) -> bool {
        false
    }

    fn has_camera(&self) -> bool {
        true
    }

    /// Whether a page stays open while the phone's own picker is up.
    fn picks_in_app(&self) -> bool {
        true
    }

    /// Whether the phone's PDF renderer can say where words stand on a page.
    fn finds_in_pdf(&self) -> bool {
        true
    }

    /// The pages and form fields of a live PDF, as the vault can edit it.
    ///
    /// # Errors
    /// Why it cannot be changed: locked, signed, damaged, too large, or not on this phone.
    fn pdf_form(&self, _id: &str) -> Result<centraid_vault::pdf::Form, Refused> {
        Err(Refused("PDF forms are unavailable.".to_owned()))
    }

    /// A copy of the PDF `hash` with its marks painted in, for a phone that draws only the page.
    fn painted_pdf(&self, _hash: &str) -> Option<String> {
        None
    }

    /// The member's kept signature.
    ///
    /// # Errors
    /// The core's sentence when it cannot be opened.
    fn pdf_signature(&self) -> Result<centraid_vault::pdf::SavedSignature, Refused> {
        Err(Refused("Saved signatures are unavailable.".to_owned()))
    }

    /// The drawing sealed for the vault, which keeps nothing else of it.
    ///
    /// # Errors
    /// The core's sentence for a drawing it cannot keep.
    fn seal_pdf_signature(
        &self,
        _drawing: &centraid_vault::pdf::Drawing,
    ) -> Result<String, Refused> {
        Err(Refused("Saved signatures are unavailable.".to_owned()))
    }

    /// Whether an app on the phone opens links of `scheme` (`tel`, `sms`, `mailto`).
    fn can_open(&self, _scheme: &str) -> bool {
        true
    }

    /// What the phone unlocks with (`face`, `fingerprint`, `optic`, `passcode`); an unknown shell says `face`.
    fn biometry(&self) -> String {
        "face".to_owned()
    }

    /// Run `act` as one commit.
    ///
    /// # Errors
    /// The core's sentence for a refusal.
    fn act(&self, act: &Act) -> Result<Done, Refused>;
    /// Run `acts` in order as one step, and say whether one Undo takes them all back.
    fn act_together(&self, acts: &[Act]) -> Result<bool, Refused> {
        for act in acts {
            self.act(act)?;
        }
        Ok(false)
    }

    /// Apply additional actions to distinct items, keeping the current change and
    /// its Undo intact if the follow-up is refused.
    fn extend_undo(&self, _acts: &[Act]) -> Result<bool, Refused> {
        Err(Refused(crate::strings::room::act_refused(
            crate::strings::Locale::En,
        )))
    }

    /// Apply a settled Assist step's guarded revision receipt as one vault transaction.
    ///
    /// # Errors
    /// The vault rejects receipts whose records have changed since the step.
    fn undo_assist_receipt(&self, _input: &serde_json::Value) -> Result<(), Refused> {
        Err(Refused(crate::strings::room::act_refused(
            crate::strings::Locale::En,
        )))
    }

    /// Run a read-only catalogue command and return its typed JSON output.
    ///
    /// # Errors
    /// The core's sentence for a refusal.
    fn command_result(
        &self,
        command: &str,
        input: &serde_json::Value,
    ) -> Result<serde_json::Value, Refused> {
        let _ = (command, input);
        Err(Refused("this door cannot return command output".to_owned()))
    }

    /// Stage export bytes in the core-owned vault staging area for the OS save sheet.
    ///
    /// # Errors
    /// The core's refusal.
    fn stage_export(&self, bytes: &[u8]) -> Result<String, Refused> {
        let _ = bytes;
        Err(Refused("this door cannot stage an export".to_owned()))
    }

    fn stage_archive(&self) -> Result<String, Refused> {
        Err(Refused("this door cannot stage an archive".to_owned()))
    }

    fn held_bytes(&self, hash: &str, max_bytes: u64) -> Result<Vec<u8>, Refused> {
        let _ = (hash, max_bytes);
        Err(Refused("held content is unavailable".to_owned()))
    }

    /// Remove an export file after the save sheet closes.
    fn remove_export(&self, path: &str) {
        let _ = path;
    }

    /// Which of these items have an alert to snooze: one still to come, or one that just rang.
    fn alerting(&self, ids: &[String]) -> Result<Vec<String>, Refused> {
        let _ = ids;
        Ok(Vec::new())
    }

    /// Who rings for this open reminder at its place.
    fn place_turn(&self, task_id: &str) -> centraid_vault::alerts::places::Turn {
        let _ = task_id;
        centraid_vault::alerts::places::Turn::Ours
    }

    fn locker_unlocked(&self) -> bool {
        false
    }
    /// The ids of the items whose password equals another item's, compared in memory under the open
    /// session; refused while Locker is locked.
    fn locker_shared_password_items(&self) -> Result<Vec<String>, Refused> {
        Err(Refused::no_locker())
    }
    fn locker_fill(&self) -> Option<centraid_core::locker_fill::Desk> {
        None
    }
    fn locker_unlock(&self) -> Result<(u32, Option<String>), Refused> {
        Err(Refused::no_locker())
    }
    fn locker_unlock_failed(&self) -> Result<u32, Refused> {
        Err(Refused::no_locker())
    }
    fn locker_failed_unlocks(&self) -> Result<(u32, Option<String>), Refused> {
        Err(Refused::no_locker())
    }
    fn locker_lock(&self) -> Result<(), Refused> {
        Err(Refused::no_locker())
    }
    /// Read another app's export at `path`, a copy the door deletes at once; what it adds waits in
    /// the open session.
    fn locker_import_read(&self, path: &std::path::Path, name: &str) -> Result<(), Refused> {
        let _ = (path, name);
        Err(Refused::no_locker())
    }
    fn locker_import_preview(
        &self,
    ) -> Option<std::sync::Arc<centraid_core::locker_import::ImportPreview>> {
        None
    }
    /// Add what waits, in one commit with one Undo.
    fn locker_import_add(&self) -> Result<Done, Refused> {
        Err(Refused::no_locker())
    }
    /// Seal the copy at `path`, deleted at once, for the item: the input of `locker.set_field`.
    fn locker_file_sealed(
        &self,
        item_id: &str,
        path: &std::path::Path,
        name: &str,
        media_type: &str,
    ) -> Result<serde_json::Value, Refused> {
        let _ = (item_id, path, name, media_type);
        Err(Refused::no_locker())
    }
    fn locker_file_note(
        &self,
        item_id: &str,
        field_id: &str,
    ) -> Result<centraid_core::locker_files::FileNote, Refused> {
        let _ = (item_id, field_id);
        Err(Refused::no_locker())
    }
    fn locker_file_renamed(
        &self,
        item_id: &str,
        field_id: &str,
        name: &str,
    ) -> Result<serde_json::Value, Refused> {
        let _ = (item_id, field_id, name);
        Err(Refused::no_locker())
    }
    fn locker_file_opened(
        &self,
        item_id: &str,
        field_id: &str,
    ) -> Result<centraid_core::locker_files::OpenedFile, Refused> {
        let _ = (item_id, field_id);
        Err(Refused::no_locker())
    }
    fn locker_reveal_field(
        &self,
        item_id: &str,
        field_id: &str,
    ) -> Result<zeroize::Zeroizing<String>, Refused> {
        let _ = (item_id, field_id);
        Err(Refused::no_locker())
    }
    fn locker_otp_code(
        &self,
        item_id: &str,
        field_id: &str,
    ) -> Result<centraid_core::rooms::LockerCode, Refused> {
        let _ = (item_id, field_id);
        Err(Refused::no_locker())
    }
    fn locker_reveal_earlier_field(
        &self,
        item_id: &str,
        seq: i64,
        field_id: &str,
    ) -> Result<zeroize::Zeroizing<String>, Refused> {
        let _ = (item_id, seq, field_id);
        Err(Refused::no_locker())
    }

    /// A record as it is now, in the shape its versions are kept in; never a Locker item.
    fn live_state(&self, id: &str) -> Result<serde_json::Value, Refused> {
        Err(Refused::unread(id))
    }

    fn locker_earlier_preview(
        &self,
        item_id: &str,
        seq: i64,
        against: Option<i64>,
    ) -> Result<LockerEarlierPreview, Refused> {
        let _ = (item_id, seq, against);
        Err(Refused::no_locker())
    }
    fn locker_seal_field(
        &self,
        field_id: &str,
        plaintext: &str,
    ) -> Result<(String, String), Refused> {
        let _ = (field_id, plaintext);
        Err(Refused::no_locker())
    }

    /// Take back the last action the status line offered Undo for.
    ///
    /// # Errors
    /// The core's sentence, when the record changed again.
    fn undo(&self) -> Result<Done, Refused>;

    fn now_ms(&self) -> i64;

    /// How the phone words a time of day, 12 or 24 hour, as the shell last said it. A fake door
    /// that never says keeps 24-hour time; the real one always answers.
    fn hour_cycle(&self) -> crate::kit::civil::HourCycle {
        crate::kit::civil::HourCycle::H24
    }

    /// The time of day in a local `YYYY-MM-DDTHH:MM` as the member reads it, empty when it has none.
    /// Every room's member-facing time goes through this or [`Self::time_at`], never `civil::clock`.
    fn clock_at(&self, local_iso: &str) -> String {
        crate::kit::civil::clock_for(crate::strings::Locale::En, local_iso, self.hour_cycle())
    }

    /// A bare `HH:MM` as the member reads it.
    fn time_at(&self, hhmm: &str) -> String {
        crate::kit::civil::time_for(crate::strings::Locale::En, hhmm, self.hour_cycle())
    }

    /// A start and an end (local `YYYY-MM-DDTHH:MM`, the end maybe empty) as the member reads a span.
    fn span_at(&self, start: &str, end: &str, all_day: bool) -> String {
        crate::kit::civil::span(
            crate::strings::Locale::En,
            start,
            end,
            all_day,
            self.hour_cycle(),
        )
    }

    fn time_zone(&self) -> Option<centraid_vault::time::FireZone> {
        None
    }

    /// The currency the phone's region uses, as an ISO 4217 code; empty until the phone says it.
    fn currency(&self) -> String {
        String::new()
    }

    /// The ISO weekday (1 Monday … 7 Sunday) the phone's region starts its weeks on.
    fn first_weekday(&self) -> u32 {
        1
    }

    fn today(&self) -> String {
        let zone = self
            .time_zone()
            .or_else(|| centraid_vault::time::FireZone::named("UTC").ok());
        let now = centraid_vault::clock::format_iso_ms(self.now_ms());
        zone.and_then(|zone| centraid_domain::civil::today(&zone, &now))
            .unwrap_or_else(|| now.chars().take(10).collect())
    }

    fn now_local(&self) -> String {
        let zone = self
            .time_zone()
            .or_else(|| centraid_vault::time::FireZone::named("UTC").ok());
        let now = centraid_vault::clock::format_iso_ms(self.now_ms());
        zone.and_then(|zone| centraid_domain::civil::now_local(&zone, &now))
            .unwrap_or_else(|| now.chars().take(16).collect())
    }

    /// Render a canonical instant as the open vault's local `YYYY-MM-DDTHH:mm` value.
    fn wall_time(&self, instant: &str) -> Option<String> {
        if !centraid_vault::time::has_zone_designator(instant) {
            return None;
        }
        let millis = centraid_vault::time::recurrence::parse_instant_ms(instant)?;
        let zone = self
            .time_zone()
            .or_else(|| centraid_vault::time::FireZone::named("Etc/UTC").ok())?;
        Some(centraid_domain::civil::civil_minute(
            zone.zoned_parts(millis),
        ))
    }

    /// The phone's own day at `instant`, `YYYY-MM-DD`; the input when it is not an instant.
    fn local_day(&self, instant: &str) -> String {
        let mut wall = self
            .wall_time(instant)
            .unwrap_or_else(|| instant.to_owned());
        if wall.is_char_boundary(10) {
            wall.truncate(10);
        }
        wall
    }

    fn offset_min(&self, instant: &str) -> Option<i64> {
        let millis = centraid_vault::time::recurrence::parse_instant_ms(instant)?;
        Some(i64::from(self.time_zone()?.offset_minutes(millis)))
    }

    /// Resolve a floating local wall time. A skipped clock time is rejected for
    /// one-off edits; an overlapping time selects the earlier instant and marks
    /// the result so the room can explain that choice.
    fn resolve_wall_time(&self, wall: &str) -> Result<ResolvedRoomMoment, Refused> {
        let invalid = || Refused("Enter a real date and time.".to_owned());
        if centraid_vault::time::has_zone_designator(wall) {
            return Err(invalid());
        }
        let wall = centraid_vault::time::zone::parse_wall_iso(wall).ok_or_else(invalid)?;
        let zone = self
            .time_zone()
            .or_else(|| centraid_vault::time::FireZone::named("Etc/UTC").ok())
            .ok_or_else(invalid)?;
        let resolved = zone
            .resolve_wall_time(wall)
            .ok_or_else(|| Refused(centraid_vault::error::SKIPPED_TIME.to_owned()))?;
        Ok(ResolvedRoomMoment {
            instant: resolved.instant,
            overlap: resolved.overlap,
        })
    }

    fn shift_day(&self, day: &str, days: i64) -> String {
        centraid_domain::civil::shift_day(day, days).unwrap_or_else(|| day.to_owned())
    }

    fn day_start(&self, day: &str) -> String {
        let zone = self
            .time_zone()
            .or_else(|| centraid_vault::time::FireZone::named("UTC").ok());
        zone.and_then(|zone| centraid_domain::civil::day_start(&zone, day))
            .unwrap_or_else(|| format!("{day}T00:00:00.000Z"))
    }

    fn at_time(&self, day: &str, hour: u8, minute: u8) -> String {
        let zone = self
            .time_zone()
            .or_else(|| centraid_vault::time::FireZone::named("UTC").ok());
        zone.and_then(|zone| centraid_domain::civil::at_time(&zone, day, hour, minute))
            .unwrap_or_else(|| format!("{day}T{hour:02}:{minute:02}:00.000Z"))
    }

    /// One request of the core's own (the backup status, a drain).
    ///
    /// # Errors
    /// The core's sentence.
    fn call(
        &self,
        request: &centraid_api_proto::core_v1::Request,
    ) -> Result<centraid_api_proto::core_v1::Response, Refused> {
        let _ = request;
        Err(Refused("this door carries no core".to_owned()))
    }

    /// A device-store key's value.
    fn device_get(&self, key: &str) -> Option<String> {
        let _ = key;
        None
    }

    /// Write a device-store key, through the registry.
    ///
    /// # Errors
    /// The registry's or the store's sentence.
    fn device_put(&self, key: &str, value: &str) -> Result<(), Refused> {
        let _ = (key, value);
        Err(Refused("this door keeps no device store".to_owned()))
    }

    /// Remove a device-store key, through the registry.
    ///
    /// # Errors
    /// The registry's or the store's sentence.
    fn device_delete(&self, key: &str) -> Result<(), Refused> {
        let _ = key;
        Err(Refused("this door keeps no device store".to_owned()))
    }

    /// A read-only door onto the vault file, guarded by the SQLite authorizer.
    ///
    /// # Errors
    /// The core's sentence.
    fn reader(&self) -> Result<centraid_domain::read::Reader, Refused> {
        Err(Refused("this door carries no reader".to_owned()))
    }

    fn search(
        &self,
        request: &centraid_search::EachRequest,
    ) -> Result<Vec<centraid_search::Target>, Refused> {
        let _ = request;
        Err(Refused("search is unavailable".to_owned()))
    }

    fn search_invalidate(&self) {}

    fn search_cancel(&self, _channel: u64) {}

    fn search_ready(&self, channel: u64) -> bool {
        self.search_ready_channel() == Some(channel)
    }

    fn search_ready_channel(&self) -> Option<u64> {
        None
    }

    fn search_latest(
        &self,
        _job: &centraid_search::runner::Job,
    ) -> Option<centraid_search::runner::Status> {
        None
    }

    fn search_page(
        &self,
        request: &centraid_search::SearchRequest,
    ) -> Result<centraid_search::Answer, Refused> {
        let _ = request;
        Err(Refused("search is unavailable".to_owned()))
    }

    fn search_correction(
        &self,
        kinds: &[String],
        query: &str,
        thin: bool,
    ) -> Result<Option<String>, Refused> {
        let _ = (kinds, query, thin);
        Err(Refused("search is unavailable".to_owned()))
    }

    /// Whether this phone has a Reminders store to import from (iOS does, Android has none).
    fn reminders_source(&self) -> bool {
        true
    }

    /// The shell's platform, `ios` or `android`; empty until a room is opened with it.
    fn platform(&self) -> String {
        String::new()
    }

    /// What the phone last said of itself (`RoomRequest.facts`); `None` before it has.
    fn device_facts(&self) -> Option<wire::RoomDeviceFacts> {
        None
    }

    /// The last progress of the model transfer of `file_name` (`RoomRequest.progress`).
    fn download_progress(&self, file_name: &str) -> Option<wire::RoomDownloadProgress> {
        let _ = file_name;
        None
    }

    fn set_creation_place(
        &self,
        _owner: &str,
        _id: &str,
        _place: Option<centraid_vault::creation_place::CreationPlace>,
    ) -> Result<bool, Refused> {
        Ok(false)
    }

    /// What a draft is kept under for the vault in front.
    fn vault_id(&self) -> String {
        String::new()
    }

    /// Whether the phone holds a vault in front: a fresh install holds none.
    fn founded(&self) -> bool {
        true
    }

    /// Whether the launch is still opening the vaults: nothing is in front yet, but a vault may
    /// be, so the first screen is not Welcome.
    fn opening(&self) -> bool {
        false
    }
}

/// A door with no vault that keeps the given 12 or 24 hour clock, for tests of how a time reads.
#[cfg(test)]
pub(crate) struct CycleDoor(pub crate::kit::civil::HourCycle);

#[cfg(test)]
impl Door for CycleDoor {
    fn undo_generation(&self) -> u64 {
        0
    }

    fn act(&self, _: &Act) -> Result<Done, Refused> {
        Err(Refused("unused in a clock test".to_owned()))
    }

    fn undo(&self) -> Result<Done, Refused> {
        Err(Refused("unused in a clock test".to_owned()))
    }

    fn now_ms(&self) -> i64 {
        0
    }

    fn hour_cycle(&self) -> crate::kit::civil::HourCycle {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Clock;

    impl Door for Clock {
        fn undo_generation(&self) -> u64 {
            0
        }

        fn act(&self, _: &Act) -> Result<Done, Refused> {
            unreachable!()
        }

        fn undo(&self) -> Result<Done, Refused> {
            unreachable!()
        }

        fn now_ms(&self) -> i64 {
            centraid_vault::time::recurrence::parse_instant_ms("2026-01-01T02:00:00.000Z")
                .expect("an instant")
        }

        fn time_zone(&self) -> Option<centraid_vault::time::FireZone> {
            centraid_vault::time::FireZone::named("America/New_York").ok()
        }
    }

    #[test]
    fn a_door_words_a_time_in_the_cycle_it_keeps() {
        use crate::kit::civil::HourCycle::{H12, H24};
        let (h12, h24) = (CycleDoor(H12), CycleDoor(H24));
        assert_eq!(h24.clock_at("2026-03-11T00:05"), "00:05");
        assert_eq!(h12.clock_at("2026-03-11T00:05"), "12:05 AM");
        assert_eq!(h12.clock_at("2026-03-11T12:00"), "12:00 PM");
        assert_eq!(h12.time_at("21:05"), "9:05 PM");
        assert_eq!(h24.time_at("21:05"), "21:05");
        assert_eq!(
            h12.span_at("2026-03-11T11:30", "2026-03-11T13:00", false),
            "11:30 AM – 1:00 PM"
        );
        assert_eq!(h12.clock_at("2026-03-11"), "");
    }

    #[test]
    fn civil_clock_uses_the_supplied_zone_near_midnight() {
        assert_eq!(Clock.today(), "2025-12-31");
        assert_eq!(Clock.now_local(), "2025-12-31T21:00");
        assert_eq!(Clock.shift_day(&Clock.today(), 1), "2026-01-01");
        assert_eq!(Clock.day_start("2025-12-31"), "2025-12-31T05:00:00.000Z");
        assert_eq!(
            Clock.at_time("2025-12-31", 7, 0),
            "2025-12-31T12:00:00.000Z"
        );
    }

    #[test]
    fn room_moments_use_the_vault_zone_and_refuse_gaps() {
        assert_eq!(
            Clock.wall_time("2026-10-22T13:00:00.000Z").as_deref(),
            Some("2026-10-22T09:00")
        );
        let ordinary = Clock
            .resolve_wall_time("2026-10-22T09:00")
            .expect("ordinary local time");
        assert_eq!(ordinary.instant, "2026-10-22T13:00:00.000Z");
        assert!(!ordinary.overlap);

        let overlap = Clock
            .resolve_wall_time("2026-11-01T01:30")
            .expect("overlap chooses the earlier instant");
        assert_eq!(overlap.instant, "2026-11-01T05:30:00.000Z");
        assert!(overlap.overlap);

        let gap = Clock
            .resolve_wall_time("2026-03-08T02:30")
            .expect_err("one-off edits cannot normalize a nonexistent time");
        assert_eq!(gap.0, centraid_vault::error::SKIPPED_TIME);
    }
}

#[cfg(test)]
mod error_words_tests {
    use centraid_core::CoreError;

    use super::Refused;
    use crate::strings::{Locale, shared};

    #[test]
    fn an_internal_failure_never_shows_its_log_text() {
        let error = CoreError::InvalidRequest {
            detail: "`page_query` has no order column".to_owned(),
        };
        assert_eq!(Refused::of(&error).0, centraid_vault::error::COULD_NOT_SAVE);
        assert_eq!(Refused::unread(error).0, shared::read_failed(Locale::En));

        let meant = CoreError::Refused {
            sentence: "That item is no longer here.".to_owned(),
        };
        assert_eq!(Refused::of(&meant).0, "That item is no longer here.");
    }
}
