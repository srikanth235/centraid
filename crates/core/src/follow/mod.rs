//! THE FOLLOWER (app-plane §16, D13): when the phone's own stores are read into the vault.
//!
//! A room's tap enrols a store, a shell's trigger (the app came forward, a watch fired, a window
//! opened) carries no data, and the shell answers a `store_read` with what the OS said and what it
//! read. This module holds every decision between them: whether this device enrolled the store,
//! whether the OS may be asked (only in the ask a member's tap made), that a refusal ends reading,
//! that one ask is in flight per store and later triggers queue exactly one more, and what a pass
//! leaves for the room to say. It has no clock and no thread; tests count asks and reads.
//!
//! The merge is the vault's: the shell's snapshot is the follow command's input, run as
//! `follow.<system>`. A cursor rides in `origin.cursor` and moves in the commit of the records it
//! covers; this device's id is set here, never by a shell.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use centraid_api_proto::core_v1 as wire;
use centraid_vault::backup::state::{DeviceState, LibraryRead};
pub use centraid_vault::lookups::DeviceStore as Store;
use serde_json::{Value, json};

use crate::error::{CoreError, Result};

pub const HEALTH_TYPES: [&str; 10] = [
    "steps",
    "sleep_min",
    "active_energy_kcal",
    "exercise_min",
    "resting_hr_bpm",
    "weight_kg",
    "blood_pressure",
    "glucose_mmol",
    "body_temp_c",
    "workouts",
];

/// The initial read around today. Browsing requests other dates independently.
pub const CALENDAR_DAYS_BACK: u32 = 90;
pub const CALENDAR_DAYS_ON: u32 = 90;
/// The Health window: a year of day totals and 90 days of workouts.
pub const HEALTH_DAYS_BACK: u32 = 365;
const DAY_MS: i64 = 86_400_000;
static NEXT_FOLLOW_EFFECT_ID: AtomicU64 = AtomicU64::new(1);
const WORKOUT_DAYS: i64 = 90;
const UNANSWERED_READ_MS: u64 = 60_000;
const FILES_GONE_PLAN_MAX_BYTES: usize = 1_048_576;
const FILE_SOURCE_ID_MAX_BYTES: usize = 4096;
const FILES_READ_MAX_BYTES: usize = 512 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FilesPlanPhase {
    ProveGone,
    Import,
}

#[derive(Clone, Debug)]
struct FilesPlan {
    walk_id: String,
    phase: FilesPlanPhase,
    source_cursor: Option<String>,
    fingerprint: Option<String>,
    native_cursor: String,
    gone: Vec<String>,
    gone_bytes: usize,
    cleanup_allowed: bool,
}

impl FilesPlan {
    fn discard_proof(&mut self) {
        self.cleanup_allowed = false;
        self.gone.clear();
        self.gone_bytes = 0;
    }
}

struct FilesAnswer {
    input: Value,
    should_merge: bool,
    picked_more: BTreeSet<String>,
    continue_read: bool,
    incomplete: bool,
}

trait StoreWire {
    fn key(self) -> &'static str;
    fn command(self) -> &'static str;
}

impl StoreWire for Store {
    fn key(self) -> &'static str {
        match self {
            Store::PhoneReminders => "reminders",
            other => other.as_str(),
        }
    }

    fn command(self) -> &'static str {
        match self {
            Store::Contacts => "follow.contacts",
            Store::Calendar => "follow.calendar",
            Store::PhoneReminders => "follow.reminders",
            Store::Files => "follow.files",
            Store::Health => "follow.health",
            Store::CameraRoll => "follow.camera_roll",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Report {
    blocked: Option<wire::FollowGrant>,
    read: Option<u32>,
    doubted: u32,
    incomplete: bool,
    refused: Vec<String>,
    background_refused: bool,
    limited: bool,
    more: bool,
    receiving_camera_page: bool,
    /// Record count across pages in the active Camera Roll traversal.
    camera_roll_pages: Option<u32>,
}

struct PendingRead {
    id: u64,
    sent_ms: i64,
    from_start: bool,
    ask_permission: bool,
    folder: Option<wire::ShellFolderCursor>,
    calendar_known: Vec<wire::ShellCalendarKnown>,
}

fn limit_calendar_evidence(
    input: &mut Value,
    grant: wire::FollowGrant,
    known: &[wire::ShellCalendarKnown],
) {
    let Some(object) = input.as_object_mut() else {
        return;
    };
    // A complete range never establishes absence elsewhere in a calendar.
    if object.get("complete").and_then(Value::as_bool) == Some(true) {
        object.remove("complete");
    }
    if grant != wire::FollowGrant::Granted {
        object.remove("gone");
        return;
    }
    let origin = object
        .get("origin")
        .and_then(|origin| origin.get("ref"))
        .and_then(Value::as_str);
    let ids = known
        .iter()
        .find(|entry| Some(entry.r#ref.as_str()) == origin);
    if let Some(gone) = object.get_mut("gone").and_then(Value::as_array_mut) {
        gone.retain(|id| {
            ids.zip(id.as_str()).is_some_and(|(entry, id)| {
                entry
                    .external_ids
                    .binary_search_by(|known| known.as_str().cmp(id))
                    .is_ok()
            })
        });
    }
}

/// Keep today's events fresh for the rest of the app, plus the dates on screen.
/// Rapid navigation replaces the destination, never queues every intermediate page.
#[derive(Default)]
struct CalendarReads {
    visible: Option<wire::ShellCalendarWindow>,
    home: Option<wire::ShellCalendarWindow>,
    recent: Option<wire::ShellCalendarWindow>,
}

impl CalendarReads {
    fn next(&self) -> Option<wire::ShellCalendarWindow> {
        let view = self.visible.as_ref()?;
        if [&self.home, &self.recent]
            .into_iter()
            .flatten()
            .any(|read| {
                read.zone == view.zone
                    && read.first_day <= view.first_day
                    && read.last_day >= view.last_day
            })
        {
            return None;
        }
        Some(wire::ShellCalendarWindow {
            first_day: calendar_day(&view.first_day, -14),
            last_day: calendar_day(&view.last_day, 14),
            zone: view.zone.clone(),
        })
    }
}

fn calendar_day(date: &str, offset: i64) -> String {
    centraid_domain::civil::shift_day(date, offset)
        .filter(|day| day.len() == 10)
        .unwrap_or_else(|| date.to_owned())
}

struct Inner {
    launch_nonce: u64,
    current: BTreeMap<Store, PendingRead>,
    queued: BTreeSet<Store>,
    refresh_on_return: Option<BTreeSet<Store>>,
    watching: BTreeMap<Store, u64>,
    reports: BTreeMap<Store, Report>,
    calendar: CalendarReads,
    files_plans: BTreeMap<String, FilesPlan>,
    // Folders waiting for their own proof and import once the current walk finishes.
    files_due: BTreeSet<String>,
    files_unavailable: bool,
    files_completed_any: bool,
    files_subset: bool,
}

/// The board the follower keeps in memory: asks in flight, watches, what the last pass said.
pub struct Follower(Mutex<Inner>);

impl Default for Follower {
    fn default() -> Self {
        Self(Mutex::new(Inner {
            launch_nonce: rand::random(),
            current: BTreeMap::new(),
            queued: BTreeSet::new(),
            refresh_on_return: None,
            watching: BTreeMap::new(),
            reports: BTreeMap::new(),
            calendar: CalendarReads::default(),
            files_plans: BTreeMap::new(),
            files_due: BTreeSet::new(),
            files_unavailable: false,
            files_completed_any: false,
            files_subset: false,
        }))
    }
}

impl Inner {
    fn drop_files_walk(&mut self) {
        self.files_plans.clear();
        self.files_due.clear();
        self.files_completed_any = false;
        self.files_unavailable = false;
        self.files_subset = false;
    }
}

impl Follower {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn refused(detail: impl Into<String>) -> CoreError {
    CoreError::InvalidRequest {
        detail: detail.into(),
    }
}

fn is_blocking(grant: wire::FollowGrant) -> bool {
    matches!(
        grant,
        wire::FollowGrant::Refused | wire::FollowGrant::Restricted
    )
}

impl crate::handle::HandleState {
    /// Whether the store is connected (`true`), or the member asked for it and the phone refused
    /// (`false`). The refusal is kept because a phone ends the app when its access changes.
    fn follow_habit(&self, store: Store) -> Option<bool> {
        self.device()
            .ok()
            .and_then(|device| device.get(store.command()).ok().flatten())
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|value| value.get("on").and_then(Value::as_bool))
    }

    fn follow_enrolled(&self, store: Store) -> bool {
        self.follow_habit(store) == Some(true)
    }

    fn follow_waits_for_access(&self, store: Store) {
        if store != Store::Files
            && self.follow_habit(store).is_none()
            && let Ok(device) = self.device()
        {
            let _ = device.put(store.command(), &json!({ "v": 1, "on": false }).to_string());
        }
    }

    fn follow_set_habit(&self, store: Store, on: bool) {
        let Ok(device) = self.device() else { return };
        if on {
            let value = if store == Store::Health {
                json!({ "v": 1, "on": true, "chosen": HEALTH_TYPES })
            } else {
                json!({ "v": 1, "on": true })
            };
            let _ = device.put(store.command(), &value.to_string());
        } else {
            let _ = device.delete(store.command());
        }
    }

    pub(crate) fn follow_install(&self) -> String {
        let Ok(device) = self.device() else {
            return "this-phone".to_owned();
        };
        if let Some(id) = device
            .get("install-id")
            .ok()
            .flatten()
            .filter(|id| !id.trim().is_empty())
        {
            return id;
        }
        let minted = hex::encode(rand::random::<[u8; 16]>());
        if device.put("install-id", &minted).is_ok() {
            return minted;
        }
        "this-phone".to_owned()
    }

    fn follow_push(&self, ask: wire::ShellEffect) {
        self.events().respond(wire::Event {
            kind: Some(wire::event::Kind::Effect(ask)),
        });
    }

    fn follow_changed(&self) {
        self.events().invalidate("follow");
    }

    pub(crate) fn photo_library_unread(&self, state: &DeviceState) -> Result<bool> {
        Ok(self.follow_enrolled(Store::CameraRoll)
            && !self
                .follower
                .lock()
                .reports
                .get(&Store::CameraRoll)
                .and_then(|report| report.blocked)
                .is_some_and(is_blocking)
            && state.library_read().map_err(crate::phone::plane_error)? != LibraryRead::Whole)
    }

    pub(crate) fn follow_library_again(&self) {
        self.follower.lock().current.remove(&Store::CameraRoll);
        if let Err(error) = self.follow_trigger(&[Store::CameraRoll]) {
            tracing::warn!(%error, "the photo library is read again at the next trigger");
        }
    }

    fn follow_library_landed(&self, from_start: bool, whole: bool) -> Result<()> {
        let state = self.plane().state()?;
        let before = state.library_read().map_err(crate::phone::plane_error)?;
        let read = match before {
            LibraryRead::Never if !from_start => return Ok(()),
            LibraryRead::Whole => return Ok(()),
            _ if whole => LibraryRead::Whole,
            _ => LibraryRead::Begun,
        };
        if read != before {
            state
                .set_library_read(read)
                .map_err(crate::phone::plane_error)?;
        }
        Ok(())
    }

    fn follow_cursor(&self, store: Store) -> String {
        if !matches!(store, Store::Health | Store::CameraRoll) {
            return String::new();
        }
        if store == Store::CameraRoll
            && self
                .plane()
                .state()
                .is_ok_and(|state| matches!(state.library_read(), Ok(LibraryRead::Never)))
        {
            return String::new();
        }
        let install = self.follow_install();
        let Ok(reader) = self.reader_for_follow() else {
            return String::new();
        };
        let Ok(origins) = reader.run(
            &centraid_domain::apps::entity::FOLLOWED_STORES,
            &centraid_domain::read::Args::new().text("system", store.as_str()),
        ) else {
            return String::new();
        };
        origins
            .rows
            .into_iter()
            .filter(|row| {
                row.retired_at.is_none()
                    && row.device_id.as_deref() == Some(install.as_str())
                    && (store != Store::CameraRoll || row.r#ref == "camera-roll")
            })
            .find_map(|row| row.cursor.filter(|cursor| !cursor.is_empty()))
            .unwrap_or_default()
    }

    fn reader_for_follow(&self) -> Result<centraid_domain::read::Reader> {
        centraid_domain::read::Reader::open(self.path()).map_err(|error| refused(error.to_string()))
    }

    fn follow_ask(&self, store: Store, ask_permission: bool) -> Result<wire::ShellEffect> {
        self.follow_ask_window(store, ask_permission, None)
    }

    fn follow_ask_window(
        &self,
        store: Store,
        ask_permission: bool,
        visible: Option<wire::ShellCalendarWindow>,
    ) -> Result<wire::ShellEffect> {
        let id = NEXT_FOLLOW_EFFECT_ID.fetch_add(1, Ordering::SeqCst);
        let mut read = wire::ShellStoreRead {
            system: store.key().to_owned(),
            ask_permission,
            ..Default::default()
        };
        match store {
            Store::Calendar => {
                read.days_back = CALENDAR_DAYS_BACK;
                read.days_on = CALENDAR_DAYS_ON;
                let window = visible.clone().unwrap_or_else(|| self.calendar_home());
                read.calendar_known = self.follow_calendar_known(&window)?;
                read.calendar_window = Some(window);
            }
            Store::Health => {
                read.days_back = HEALTH_DAYS_BACK;
                read.chosen = HEALTH_TYPES.iter().map(|&t| t.to_owned()).collect();
                read.workouts_since_ms =
                    crate::rooms::RoomCtx::now_ms(self) - WORKOUT_DAYS * DAY_MS;
                read.cursor = self.follow_cursor(store);
                read.ask_background = ask_permission;
            }
            Store::CameraRoll => {
                read.cursor = self.follow_cursor(store);
                read.vault_id = self
                    .with_vault(|vault| Ok(vault.vault_id()?))?
                    .unwrap_or_default();
            }
            Store::Files => {
                let (refs, cursors) = match self.follow_files_read(id, ask_permission) {
                    Ok(result) => result,
                    Err(error) => {
                        self.follower.lock().drop_files_walk();
                        return Err(error);
                    }
                };
                read.folder_refs = refs;
                read.folder_cursors = cursors;
            }
            _ => {}
        }
        let pending = PendingRead {
            id,
            sent_ms: self.room_now_ms(),
            from_start: read.cursor.is_empty(),
            ask_permission,
            folder: read.folder_cursors.first().cloned(),
            calendar_known: read.calendar_known.clone(),
        };
        {
            let mut inner = self.follower.lock();
            if let Some(window) = &read.calendar_window {
                if visible.is_some() {
                    inner.calendar.recent = Some(window.clone());
                } else {
                    inner.calendar.home = Some(window.clone());
                    inner.calendar.recent = None;
                }
            }
            inner.current.insert(store, pending);
        }
        Ok(wire::ShellEffect {
            effect_id: id,
            kind: Some(wire::shell_effect::Kind::StoreRead(Box::new(read))),
        })
    }

    fn calendar_home(&self) -> wire::ShellCalendarWindow {
        let now = crate::rooms::RoomCtx::now_ms(self);
        let zone = self
            .notify
            .get()
            .map(|service| service.scheduler.zone())
            .filter(|zone| !zone.is_empty())
            .or_else(|| {
                self.follower
                    .lock()
                    .calendar
                    .visible
                    .as_ref()
                    .map(|view| view.zone.clone())
            })
            .unwrap_or_else(|| "UTC".to_owned());
        let today = centraid_vault::time::FireZone::named(&zone)
            .map(|clock| centraid_domain::civil::civil_day(clock.zoned_parts(now)))
            .unwrap_or_else(|_| centraid_vault::clock::format_iso_ms(now)[..10].to_owned());
        wire::ShellCalendarWindow {
            first_day: calendar_day(&today, -i64::from(CALENDAR_DAYS_BACK)),
            last_day: calendar_day(&today, i64::from(CALENDAR_DAYS_ON)),
            zone,
        }
    }

    fn follow_calendar_known(
        &self,
        window: &wire::ShellCalendarWindow,
    ) -> Result<Vec<wire::ShellCalendarKnown>> {
        let reader = self.reader_for_follow()?;
        let origins = reader
            .run(
                &centraid_domain::apps::entity::FOLLOWED_STORES,
                &centraid_domain::read::Args::new().text("system", Store::Calendar.as_str()),
            )
            .map_err(|error| refused(error.to_string()))?;
        let mut known = Vec::new();
        for origin in origins.rows {
            if origin.retired_at.is_some() {
                continue;
            }
            let mut external_ids = Vec::new();
            let mut after = None;
            loop {
                let mut args = centraid_domain::read::Args::new()
                    .text("ref", &origin.r#ref)
                    .text("from", &window.first_day)
                    .text("to", &window.last_day);
                if let Some(cursor) = after.take() {
                    args = args.after(cursor);
                }
                let page = reader
                    .run(&centraid_domain::apps::entity::CALENDAR_SOURCE_IDS, &args)
                    .map_err(|error| refused(error.to_string()))?;
                external_ids.extend(page.rows.into_iter().map(|row| row.external_id));
                after = page.next;
                if after.is_none() {
                    break;
                }
            }
            if !external_ids.is_empty() {
                known.push(wire::ShellCalendarKnown {
                    r#ref: origin.r#ref,
                    external_ids,
                });
            }
        }
        Ok(known)
    }

    fn follow_files_read(
        &self,
        effect_id: u64,
        ask_permission: bool,
    ) -> Result<(Vec<String>, Vec<wire::ShellFolderCursor>)> {
        let reader = self.reader_for_follow()?;
        let install = self.follow_install();
        let origins = reader
            .run(
                &centraid_domain::apps::entity::FOLLOWED_STORES,
                &centraid_domain::read::Args::new().text("system", Store::Files.as_str()),
            )
            .map_err(|error| refused(error.to_string()))?;
        let mut refs = Vec::new();
        let mut cursors = Vec::new();
        let mut inner = self.follower.lock();
        let launch_nonce = inner.launch_nonce;
        let origins: Vec<_> = origins
            .rows
            .into_iter()
            .filter(|row| row.retired_at.is_none())
            .collect();
        let active_refs: BTreeSet<String> =
            origins.iter().map(|origin| origin.r#ref.clone()).collect();
        inner
            .files_plans
            .retain(|reference, _| active_refs.contains(reference));
        refs.extend(origins.iter().map(|origin| origin.r#ref.clone()));
        if refs.iter().any(|reference| reference.len() > 1024)
            || refs.iter().map(String::len).sum::<usize>() > FILES_READ_MAX_BYTES / 4
        {
            return Err(refused("followed folder refs exceed the safe read size"));
        }
        if ask_permission {
            let interrupted = inner.current.contains_key(&Store::Files);
            inner.drop_files_walk();
            if interrupted {
                inner.queued.insert(Store::Files);
            }
            inner.files_subset = !refs.is_empty();
            inner.files_unavailable = inner.files_subset
                && inner
                    .reports
                    .get(&Store::Files)
                    .is_some_and(|report| report.incomplete);
            return Ok((refs, cursors));
        }
        let planned_ref = inner.files_plans.keys().next().cloned();
        inner
            .files_due
            .retain(|reference| active_refs.contains(reference));
        if planned_ref.is_none() && inner.files_due.is_empty() {
            inner.drop_files_walk();
            inner.files_due = active_refs;
        }
        let selected_ref = planned_ref.or_else(|| inner.files_due.pop_first());
        if let Some(origin) = origins
            .into_iter()
            .find(|origin| Some(origin.r#ref.as_str()) == selected_ref.as_deref())
        {
            let plan = inner
                .files_plans
                .entry(origin.r#ref.clone())
                .or_insert_with(|| FilesPlan {
                    walk_id: format!("{launch_nonce}:{effect_id}"),
                    phase: FilesPlanPhase::ProveGone,
                    source_cursor: None,
                    fingerprint: None,
                    // An origin cursor is install-scoped evidence. A different installation's
                    // provider cursor cannot safely skip this installation's first walk.
                    native_cursor: if origin.device_id.as_deref() == Some(install.as_str()) {
                        origin.cursor.clone().unwrap_or_default()
                    } else {
                        String::new()
                    },
                    gone: Vec::new(),
                    gone_bytes: 0,
                    cleanup_allowed: true,
                });
            let mut cursor = wire::ShellFolderCursor {
                r#ref: origin.r#ref.clone(),
                cursor: plan.native_cursor.clone(),
                phase: match plan.phase {
                    FilesPlanPhase::ProveGone => wire::ShellFolderReadPhase::ProveGone as i32,
                    FilesPlanPhase::Import => wire::ShellFolderReadPhase::Import as i32,
                },
                walk_id: plan.walk_id.clone(),
                walk_fingerprint: plan.fingerprint.clone().unwrap_or_default(),
                ..Default::default()
            };
            if plan.phase == FilesPlanPhase::ProveGone {
                let args = centraid_domain::read::Args::new().text("ref", &origin.r#ref);
                let args = plan
                    .source_cursor
                    .as_ref()
                    .map_or(args.clone(), |after| args.after(after.clone()));
                let page = reader
                    .run(&centraid_domain::apps::entity::FILE_SOURCE_IDS, &args)
                    .map_err(|error| refused(error.to_string()))?;
                if page.rows.iter().any(|row| {
                    row.external_id.is_empty() || row.external_id.len() > FILE_SOURCE_ID_MAX_BYTES
                }) {
                    return Err(refused(
                        "a followed file source ID exceeds the safe read size",
                    ));
                }
                cursor.known_external_ids = page
                    .rows
                    .iter()
                    .map(|row| row.external_id.clone())
                    .collect();
                cursor.known_external_ids_more = page.next.is_some();
                if cursor.known_external_ids_more {
                    cursor.known_external_ids_after = page
                        .rows
                        .last()
                        .map_or_else(String::new, |row| row.external_id.clone());
                }
                // The registered read cursor is opaque to the shell. Keep it in Core and send the
                // bounded last ID only as diagnostic continuation metadata.
                plan.source_cursor = page.next;
            }
            cursors.push(cursor);
        }
        let cursor_bytes = cursors
            .iter()
            .map(|cursor| {
                cursor.r#ref.len()
                    + cursor.cursor.len()
                    + cursor.walk_id.len()
                    + cursor.walk_fingerprint.len()
                    + cursor.known_external_ids_after.len()
                    + cursor
                        .known_external_ids
                        .iter()
                        .map(String::len)
                        .sum::<usize>()
            })
            .sum::<usize>();
        if refs.iter().map(String::len).sum::<usize>() + cursor_bytes > FILES_READ_MAX_BYTES {
            return Err(refused(
                "the Files source-ID page exceeds the safe read size",
            ));
        }
        Ok((refs, cursors))
    }

    fn prepare_chosen_folder(
        snapshot: &mut Value,
        picked_more: &mut BTreeSet<String>,
    ) -> Result<()> {
        let Some(object) = snapshot.as_object_mut() else {
            return Err(refused("a Files folder answer must be an object"));
        };
        if object
            .get("gone")
            .is_some_and(|gone| gone.as_array().is_none_or(|items| !items.is_empty()))
        {
            return Err(refused(
                "a new Files folder cannot report prior source deletions",
            ));
        }
        if object
            .get("has_more")
            .is_some_and(|flag| !flag.is_boolean())
        {
            return Err(refused("the Files continuation flag is invalid"));
        }
        if object.get("has_more").and_then(Value::as_bool) == Some(true) {
            let origin = object.get("origin");
            let text = |key: &str| {
                origin
                    .and_then(|o| o.get(key))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
            };
            let reference = text("ref");
            let cursor = text("cursor");
            if reference.trim().is_empty()
                || cursor.trim().is_empty()
                || object.get("complete").and_then(Value::as_bool) != Some(false)
            {
                return Err(refused(
                    "a Files continuation needs a partial page and an advancing cursor",
                ));
            }
            picked_more.insert(reference.to_owned());
        }
        for field in [
            "gone",
            "has_more",
            "walk_id",
            "walk_complete",
            "walk_fingerprint",
        ] {
            object.remove(field);
        }
        Ok(())
    }

    fn follow_files_answer(
        &self,
        request: &wire::FollowRequest,
        pending: &PendingRead,
    ) -> Result<FilesAnswer> {
        let mut input: Value = serde_json::from_str(&request.input_json)
            .map_err(|error| refused(format!("the Files snapshot is not JSON: {error}")))?;
        let origins = self
            .reader_for_follow()?
            .run(
                &centraid_domain::apps::entity::FOLLOWED_STORES,
                &centraid_domain::read::Args::new().text("system", Store::Files.as_str()),
            )
            .map_err(|error| refused(error.to_string()))?
            .rows;
        if pending.ask_permission {
            let snapshots = if input.get("snapshots").is_some() {
                input
                    .get_mut("snapshots")
                    .and_then(Value::as_array_mut)
                    .filter(|rows| !rows.is_empty())
                    .ok_or_else(|| refused("the Files picker must name a new folder"))?
                    .as_mut_slice()
            } else {
                std::slice::from_mut(&mut input)
            };
            let mut previous_refs = BTreeSet::new();
            let mut supplied_refs = BTreeSet::new();
            let mut picked_more = BTreeSet::new();
            let mut incomplete = false;
            for snapshot in snapshots {
                Self::prepare_chosen_folder(snapshot, &mut picked_more)?;
                let origin = &snapshot["origin"];
                let reference = origin["ref"]
                    .as_str()
                    .filter(|id| !id.trim().is_empty() && id.len() <= 1024)
                    .ok_or_else(|| refused("the Files picker must name its folder"))?;
                if !supplied_refs.insert(reference)
                    || origins.iter().any(|row| {
                        row.r#ref == reference
                            || row
                                .fills
                                .as_deref()
                                .is_some_and(|home| Some(home) == origin["fills"].as_str())
                    })
                {
                    return Err(refused("the Files picker must supply a fresh grant"));
                }
                if let Some(previous) = origin.get("previous_ref") {
                    let previous = previous
                        .as_str()
                        .filter(|id| !id.trim().is_empty() && id.len() <= 1024)
                        .ok_or_else(|| refused("invalid previous Files grant"))?;
                    if origin.get("fills").is_some() || !previous_refs.insert(previous) {
                        return Err(refused("the Files picker cannot replace that grant"));
                    }
                }
                incomplete |= snapshot.get("complete").and_then(Value::as_bool) != Some(true);
            }
            if !previous_refs.is_disjoint(&supplied_refs) {
                return Err(refused(
                    "a Files answer cannot also read a grant it replaces",
                ));
            }
            return Ok(FilesAnswer {
                input,
                picked_more,
                should_merge: true,
                continue_read: false,
                incomplete,
            });
        }
        let cursor = pending
            .folder
            .as_ref()
            .filter(|cursor| {
                origins
                    .iter()
                    .any(|row| row.retired_at.is_none() && row.r#ref == cursor.r#ref)
            })
            .ok_or_else(|| refused("the requested Files folder is no longer connected"))?;
        let snapshot = input
            .get_mut("snapshots")
            .and_then(Value::as_array_mut)
            .filter(|rows| rows.len() == 1)
            .and_then(|rows| rows.first_mut())
            .ok_or_else(|| refused("the Files answer must include only its requested folder"))?;
        if snapshot.pointer("/origin/ref").and_then(Value::as_str) != Some(&cursor.r#ref)
            || snapshot.pointer("/origin/previous_ref").is_some()
        {
            return Err(refused(
                "the Files answer does not match the requested grant",
            ));
        }
        let mut inner = self.follower.lock();
        let mut continue_read = false;
        let mut incomplete = false;
        let mut should_merge = false;
        let object = snapshot
            .as_object_mut()
            .ok_or_else(|| refused("a Files folder answer must be an object"))?;
        if object.get("walk_id").and_then(Value::as_str) != Some(cursor.walk_id.as_str()) {
            return Err(refused("the Files walk answer is stale"));
        }
        let full_access = request.grant() == wire::FollowGrant::Granted;
        let walk_complete = object
            .get("walk_complete")
            .and_then(Value::as_bool)
            .ok_or_else(|| refused("the Files answer must state whether its walk completed"))?;
        let fingerprint = object
            .get("walk_fingerprint")
            .and_then(Value::as_str)
            .filter(|fingerprint| !fingerprint.is_empty() && fingerprint.len() <= 128)
            .ok_or_else(|| refused("the Files walk fingerprint is invalid"))?
            .to_owned();
        let origin_cursor = object
            .get("origin")
            .and_then(|origin| origin.get("cursor"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();

        match wire::ShellFolderReadPhase::try_from(cursor.phase).unwrap_or_default() {
            wire::ShellFolderReadPhase::ProveGone => {
                if object
                    .get("records")
                    .and_then(Value::as_array)
                    .is_none_or(|records| !records.is_empty())
                    || object.get("complete").and_then(Value::as_bool) != Some(false)
                    || object
                        .get("has_more")
                        .is_some_and(|has_more| !has_more.is_boolean())
                {
                    return Err(refused("the Files proof pass must contain no file records"));
                }
                let gone = object
                    .get("gone")
                    .and_then(Value::as_array)
                    .ok_or_else(|| refused("the Files proof must name absent source IDs"))?;
                let allowed: BTreeSet<&str> = cursor
                    .known_external_ids
                    .iter()
                    .map(String::as_str)
                    .collect();
                let mut page_gone = BTreeSet::new();
                for value in gone {
                    let id = value
                        .as_str()
                        .filter(|id| !id.is_empty() && id.len() <= FILE_SOURCE_ID_MAX_BYTES)
                        .ok_or_else(|| refused("the Files proof contains an invalid source ID"))?;
                    if !allowed.contains(id) || !page_gone.insert(id.to_owned()) {
                        return Err(refused("the Files proof names an unrequested source ID"));
                    }
                }
                if !walk_complete && !page_gone.is_empty() {
                    return Err(refused(
                        "an incomplete Files metadata walk cannot prove absent source IDs",
                    ));
                }
                let valid_plan = inner.files_plans.get(&cursor.r#ref).is_some_and(|plan| {
                    plan.phase == FilesPlanPhase::ProveGone
                        && plan.walk_id == cursor.walk_id
                        && plan
                            .fingerprint
                            .as_ref()
                            .is_none_or(|known| known == &fingerprint)
                });
                if !valid_plan {
                    return Err(refused("the Files metadata changed during its proof"));
                }
                let plan = inner
                    .files_plans
                    .get_mut(&cursor.r#ref)
                    .ok_or_else(|| refused("the Files proof expired"))?;
                plan.fingerprint = Some(fingerprint);
                if !walk_complete || !full_access {
                    plan.discard_proof();
                    incomplete = true;
                }
                for id in page_gone {
                    let bytes = id.len();
                    if walk_complete
                        && plan.cleanup_allowed
                        && plan.gone_bytes.saturating_add(bytes) <= FILES_GONE_PLAN_MAX_BYTES
                    {
                        plan.gone_bytes += bytes;
                        plan.gone.push(id);
                    } else {
                        plan.discard_proof();
                        incomplete = true;
                    }
                }
                if !cursor.known_external_ids_more {
                    plan.phase = FilesPlanPhase::Import;
                    plan.source_cursor = None;
                    plan.native_cursor = origin_cursor;
                }
                continue_read = true;
            }
            wire::ShellFolderReadPhase::Import => {
                if object
                    .get("gone")
                    .and_then(Value::as_array)
                    .is_some_and(|gone| !gone.is_empty())
                {
                    return Err(refused("only Core may apply a proved Files cleanup list"));
                }
                let has_more =
                    object
                        .get("has_more")
                        .and_then(Value::as_bool)
                        .ok_or_else(|| {
                            refused("the Files answer must state whether more files remain")
                        })?;
                let content_complete =
                    object.get("complete").and_then(Value::as_bool) == Some(true);
                let valid_plan = inner.files_plans.get(&cursor.r#ref).is_some_and(|plan| {
                    plan.phase == FilesPlanPhase::Import
                        && plan.walk_id == cursor.walk_id
                        && plan.fingerprint.as_deref() == Some(fingerprint.as_str())
                });
                if !valid_plan {
                    return Err(refused("the Files metadata changed before cleanup"));
                }
                let plan = inner
                    .files_plans
                    .get_mut(&cursor.r#ref)
                    .ok_or_else(|| refused("the Files import plan expired"))?;
                if !walk_complete || !full_access {
                    plan.discard_proof();
                    incomplete = true;
                }
                if has_more
                    && (origin_cursor.trim().is_empty() || origin_cursor == plan.native_cursor)
                {
                    return Err(refused("the Files continuation did not advance"));
                }
                if has_more {
                    plan.native_cursor = origin_cursor;
                    continue_read = true;
                } else {
                    if !plan.cleanup_allowed || !content_complete {
                        incomplete = true;
                    } else if !plan.gone.is_empty() {
                        let proved = std::mem::take(&mut plan.gone)
                            .into_iter()
                            .map(Value::String)
                            .collect();
                        object.insert("gone".to_owned(), Value::Array(proved));
                    }
                    inner.files_plans.remove(&cursor.r#ref);
                }
                object.insert("complete".to_owned(), Value::Bool(false));
                object.remove("has_more");
                object.remove("walk_id");
                object.remove("walk_complete");
                object.remove("walk_fingerprint");
                should_merge = true;
                incomplete |= !walk_complete || !content_complete;
            }
            wire::ShellFolderReadPhase::Unspecified => {
                return Err(refused("the Files read phase is missing"));
            }
        }
        incomplete |= !inner.files_plans.is_empty();
        Ok(FilesAnswer {
            input,
            picked_more: BTreeSet::new(),
            should_merge,
            continue_read,
            incomplete,
        })
    }

    fn follow_watch(&self, store: Store, on: bool) {
        let effect_id = NEXT_FOLLOW_EFFECT_ID.fetch_add(1, Ordering::SeqCst);
        {
            let mut inner = self.follower.lock();
            if on {
                if (store != Store::Files && inner.watching.contains_key(&store))
                    || inner
                        .reports
                        .get(&store)
                        .and_then(|report| report.blocked)
                        .is_some_and(is_blocking)
                {
                    return;
                }
                inner.watching.insert(store, effect_id);
            } else if inner.watching.remove(&store).is_none() && store != Store::Files {
                return;
            }
        }
        self.follow_push(wire::ShellEffect {
            effect_id,
            kind: Some(wire::shell_effect::Kind::PhoneWatch(
                wire::ShellPhoneWatch {
                    system: store.key().to_owned(),
                    on,
                    folder_refs: if store == Store::Files {
                        self.follow_folder_refs()
                    } else {
                        Vec::new()
                    },
                },
            )),
        });
    }

    /// Active Files origin refs in this open vault. Native grant storage is keyed by these opaque
    /// refs, so a shell can read only grants enrolled in this vault.
    fn follow_folder_refs(&self) -> Vec<String> {
        let Ok(reader) = self.reader_for_follow() else {
            return Vec::new();
        };
        reader
            .run(
                &centraid_domain::apps::entity::FOLLOWED_STORES,
                &centraid_domain::read::Args::new().text("system", Store::Files.as_str()),
            )
            .map(|result| {
                result
                    .rows
                    .into_iter()
                    .filter(|row| row.retired_at.is_none())
                    .map(|row| row.r#ref)
                    .collect()
            })
            .unwrap_or_default()
    }

    fn with_active_follower(&self, check: impl FnOnce(&Inner) -> bool) -> bool {
        let front = self.foreground_if_shelved();
        if front.is_none() && self.vaults().is_some() {
            return false;
        }
        let core = front.as_deref().unwrap_or(self);
        check(&core.follower.lock())
    }

    fn follow_read_current(&self, system: &str, ask_id: u64) -> bool {
        self.with_active_follower(|inner| {
            inner
                .current
                .iter()
                .any(|(store, read)| read.id == ask_id && store.key() == system)
        })
    }

    /// A queued read or observer can outlive its permission or vault. Check the
    /// exact effect, even if a new connection now watches the same store.
    pub(crate) fn follow_effect_current(&self, effect: &wire::ShellEffect) -> bool {
        use wire::shell_effect::Kind;
        match &effect.kind {
            Some(Kind::StoreRead(read)) => self.follow_read_current(&read.system, effect.effect_id),
            Some(Kind::PhoneWatch(watch)) if watch.on => self.with_active_follower(|inner| {
                inner
                    .watching
                    .iter()
                    .any(|(store, id)| *id == effect.effect_id && store.key() == watch.system)
            }),
            _ => true,
        }
    }

    fn follow_status(&self, store: Store) -> wire::FollowStatus {
        let habit = self.follow_habit(store);
        let inner = self.follower.lock();
        let report = inner.reports.get(&store).cloned().unwrap_or_default();
        let asking = inner.current.contains_key(&store) || report.receiving_camera_page;
        let blocked = report
            .blocked
            .unwrap_or(if habit == Some(false) && !asking {
                wire::FollowGrant::Refused
            } else {
                wire::FollowGrant::Unspecified
            });
        wire::FollowStatus {
            enrolled: habit == Some(true),
            blocked: blocked as i32,
            read: report.read.is_some(),
            count: report.read.unwrap_or_default(),
            doubted: report.doubted,
            incomplete: report.incomplete,
            refused: report.refused,
            background_refused: report.background_refused,
            asking,
            limited: report.limited,
            more: report.more,
        }
    }

    /// A shell's follow request: the member's tap, a trigger, the answer to an ask, a stop, or a
    /// room's question about where a store stands.
    pub(crate) fn follow_call(
        &self,
        request: &wire::FollowRequest,
    ) -> Result<wire::FollowResponse> {
        let verb =
            wire::FollowVerb::try_from(request.verb).unwrap_or(wire::FollowVerb::Unspecified);
        let store = |system: &str| {
            Store::ALL
                .into_iter()
                .find(|store| store.key() == system)
                .ok_or_else(|| refused(format!("`{system}` is not a followed store")))
        };
        if verb != wire::FollowVerb::Status && self.is_read_only() {
            return Ok(wire::FollowResponse {
                stale: verb == wire::FollowVerb::Pass,
                ..Default::default()
            });
        }
        let _camera = (request.system == "camera_roll"
            && matches!(
                verb,
                wire::FollowVerb::Enrol
                    | wire::FollowVerb::Pass
                    | wire::FollowVerb::Stop
                    | wire::FollowVerb::Settle
            ))
        .then(|| {
            self.camera_follow
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        });
        match verb {
            wire::FollowVerb::ObserveAccess => {
                let access = request
                    .access
                    .iter()
                    .map(|(system, grant)| {
                        let store = store(system)?;
                        if store == Store::Files {
                            return Err(refused("this store has no single permission".to_owned()));
                        }
                        let grant = wire::FollowGrant::try_from(*grant)
                            .map_err(|_| refused("unknown permission".to_owned()))?;
                        Ok((store, grant))
                    })
                    .collect::<Result<Vec<_>>>()?;
                self.observe_access(&access)
            }
            wire::FollowVerb::Enrol => self.follow_enrol(store(&request.system)?, true),
            wire::FollowVerb::Settle => {
                let store = store(&request.system)?;
                self.follow_waits_for_access(store);
                self.follow_enrol(store, false)
            }
            wire::FollowVerb::Trigger => {
                if let Some(window) = &request.calendar_window {
                    if request.system != "calendar" {
                        return Err(refused("only Calendar reads a visible date range"));
                    }
                    return self.follow_visible_calendar(window);
                }
                let stores: Vec<Store> = if request.system.is_empty() {
                    Store::ALL.to_vec()
                } else {
                    vec![store(&request.system)?]
                };
                self.follow_trigger(&stores)
            }
            wire::FollowVerb::Pass => self.follow_answer(store(&request.system)?, request),
            wire::FollowVerb::Stop => self.follow_stop(store(&request.system)?, request),
            // Native workers recheck after a permission sheet or an asynchronous wait.
            // The scoped answer needs no device reads and never consumes the ask.
            wire::FollowVerb::Status if request.ask_id != 0 => {
                let system = store(&request.system)?;
                let asking = self.follow_read_current(system.key(), request.ask_id);
                Ok(wire::FollowResponse {
                    stale: !asking,
                    status: Some(wire::FollowStatus {
                        asking,
                        ..Default::default()
                    }),
                    ..Default::default()
                })
            }
            wire::FollowVerb::Status => Ok(wire::FollowResponse {
                status: Some(self.follow_status(store(&request.system)?)),
                ..Default::default()
            }),
            wire::FollowVerb::Unspecified => {
                Err(refused("a follow request names a verb".to_owned()))
            }
        }
    }

    /// Invalidate asks owned by a vault that is leaving the foreground and stop
    /// its native watchers. The vault's enrolments and merged rows stay intact.
    pub fn suspend_follow(&self) -> Vec<wire::ShellEffect> {
        let watched = {
            let mut inner = self.follower.lock();
            inner.current.clear();
            inner.calendar = CalendarReads::default();
            inner.refresh_on_return = None;
            inner.queued.clear();
            inner.drop_files_walk();
            std::mem::take(&mut inner.watching)
        };
        watched
            .into_keys()
            .map(|store| wire::ShellEffect {
                effect_id: 0,
                kind: Some(wire::shell_effect::Kind::PhoneWatch(
                    wire::ShellPhoneWatch {
                        system: store.key().to_owned(),
                        on: false,
                        folder_refs: if store == Store::Files {
                            self.follow_folder_refs()
                        } else {
                            Vec::new()
                        },
                    },
                )),
            })
            .collect()
    }

    /// A superseded phone must neither finish a pending read nor keep observing.
    pub(crate) fn follow_vault_moved(&self) {
        for effect in self.suspend_follow() {
            self.follow_push(effect);
        }
    }

    /// Refresh an enrolled store on app return even if its native watcher missed a change.
    /// An access change observed on return already starts a replacement read for that store.
    pub(crate) fn follow_lifecycle(&self, lifecycle: &wire::RoomLifecycle) {
        use wire::room_lifecycle::Phase;
        let phase = lifecycle.phase();
        if !matches!(phase, Phase::Background | Phase::Foreground) {
            return;
        }
        let front = self.foreground_if_shelved();
        if front.is_none() && self.vaults().is_some() {
            return;
        }
        let core = front.as_deref().unwrap_or(self);
        if phase == Phase::Background {
            core.follower
                .lock()
                .refresh_on_return
                .get_or_insert_with(|| Store::ALL.into_iter().collect());
            return;
        }
        let due = core.follower.lock().refresh_on_return.take();
        if let Some(due) = due
            && core.refuse_if_read_only().is_ok()
        {
            let _ = core.follow_trigger(&due.into_iter().collect::<Vec<_>>());
        }
    }

    /// Resume enrolled reads and native watches after this vault becomes the
    /// foreground. These are permission-free refreshes, as on an app return.
    pub fn resume_follow(&self) {
        if self.refuse_if_read_only().is_ok() {
            let _ = self.follow_trigger(&Store::ALL);
        }
    }

    fn observe_access(
        &self,
        access: &[(Store, wire::FollowGrant)],
    ) -> Result<wire::FollowResponse> {
        use wire::FollowGrant as Grant;
        let mut changed = false;
        let mut resume = Vec::new();
        let mut disarm = Vec::new();
        let waiting: Vec<Store> = access
            .iter()
            .map(|(store, _)| *store)
            .filter(|store| self.follow_habit(*store) == Some(false))
            .collect();
        let mut enrol = Vec::new();
        {
            let mut inner = self.follower.lock();
            for &(store, grant) in access {
                if grant == Grant::Unspecified && waiting.contains(&store) {
                    self.follow_set_habit(store, false);
                    changed = true;
                }
                if matches!(grant, Grant::Granted | Grant::Limited) {
                    let report = inner.reports.entry(store).or_default();
                    let limited = grant == Grant::Limited;
                    if report.limited != limited {
                        report.limited = limited;
                        changed = true;
                        if inner.current.remove(&store).is_some() {
                            enrol.push(store);
                            continue;
                        }
                    }
                    if waiting.contains(&store) {
                        if !inner.current.contains_key(&store) {
                            enrol.push(store);
                        }
                        continue;
                    }
                }
                let previous = inner.reports.get(&store).and_then(|report| report.blocked);
                let blocked = match grant {
                    Grant::Refused | Grant::Restricted => Some(grant),
                    Grant::Granted | Grant::Limited | Grant::Unspecified
                        if matches!(previous, Some(Grant::Refused | Grant::Restricted)) =>
                    {
                        None
                    }
                    _ => continue,
                };
                if previous == blocked {
                    continue;
                }
                if blocked.is_some() {
                    inner.current.remove(&store);
                    inner.queued.remove(&store);
                    disarm.push(store);
                } else if grant != Grant::Unspecified && !inner.current.contains_key(&store) {
                    resume.push(store);
                }
                inner.reports.entry(store).or_default().blocked = blocked;
                changed = true;
            }
            if let Some(due) = &mut inner.refresh_on_return {
                for store in resume.iter().chain(&enrol) {
                    due.remove(store);
                }
            }
        }
        for store in disarm {
            self.follow_watch(store, false);
        }
        if changed {
            self.follow_changed();
        }
        let mut answer = self.follow_trigger(&resume)?;
        for store in enrol {
            answer.asked += self.follow_enrol(store, false)?.asked;
        }
        Ok(answer)
    }

    fn follow_enrol(&self, store: Store, ask_permission: bool) -> Result<wire::FollowResponse> {
        if !ask_permission && store == Store::Files && !self.follow_enrolled(store) {
            return Ok(wire::FollowResponse::default());
        }
        {
            let mut inner = self.follower.lock();
            inner.queued.remove(&store);
            inner.reports.entry(store).or_default().blocked = None;
        }
        let ask = self.follow_ask(store, ask_permission)?;
        self.follow_push(ask);
        self.follow_changed();
        Ok(wire::FollowResponse {
            asked: 1,
            ..Default::default()
        })
    }

    fn follow_visible_calendar(
        &self,
        window: &wire::ShellCalendarWindow,
    ) -> Result<wire::FollowResponse> {
        let valid_day = |day: &str| {
            day.len() == 10 && centraid_domain::civil::shift_day(day, 0).as_deref() == Some(day)
        };
        if !valid_day(&window.first_day)
            || !valid_day(&window.last_day)
            || window.first_day > window.last_day
            || window.last_day > calendar_day(&window.first_day, 365)
            || centraid_vault::time::FireZone::named(&window.zone).is_err()
        {
            return Err(refused("Calendar needs a visible range of up to one year"));
        }
        let store = Store::Calendar;
        let now = self.room_now_ms();
        let next = {
            let mut inner = self.follower.lock();
            inner.calendar.visible = Some(window.clone());
            if inner
                .reports
                .get(&store)
                .and_then(|report| report.blocked)
                .is_some_and(is_blocking)
                || inner
                    .current
                    .get(&store)
                    .is_some_and(|pending| now.abs_diff(pending.sent_ms) < UNANSWERED_READ_MS)
            {
                return Ok(wire::FollowResponse::default());
            }
            inner.calendar.next()
        };
        let Some(next) = next.filter(|_| self.follow_enrolled(store)) else {
            return Ok(wire::FollowResponse::default());
        };
        let ask = self.follow_ask_window(store, false, Some(next))?;
        self.follow_watch(store, true);
        self.follow_push(ask);
        Ok(wire::FollowResponse {
            asked: 1,
            ..Default::default()
        })
    }

    fn follow_trigger(&self, stores: &[Store]) -> Result<wire::FollowResponse> {
        let mut asked = 0;
        for &store in stores {
            let _camera = (store == Store::CameraRoll).then(|| {
                self.camera_follow
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
            });
            if !self.follow_enrolled(store) {
                continue;
            }
            let now_ms = self.room_now_ms();
            let ask = {
                let mut inner = self.follower.lock();
                if inner
                    .reports
                    .get(&store)
                    .and_then(|report| report.blocked)
                    .is_some_and(is_blocking)
                {
                    continue;
                }
                if let Some(sent_ms) = inner.current.get(&store).map(|read| read.sent_ms) {
                    // A burst of changes during a slow read is not evidence that the shell lost it.
                    let first_change = inner.queued.insert(store);
                    if first_change || now_ms.abs_diff(sent_ms) < UNANSWERED_READ_MS {
                        continue;
                    }
                    if store == Store::Files {
                        inner.drop_files_walk();
                    }
                }
                inner.queued.remove(&store);
                drop(inner);
                self.follow_ask(store, false)?
            };
            self.follow_watch(store, true);
            self.follow_push(ask);
            asked += 1;
        }
        Ok(wire::FollowResponse {
            asked,
            ..Default::default()
        })
    }

    fn follow_answer(
        &self,
        store: Store,
        request: &wire::FollowRequest,
    ) -> Result<wire::FollowResponse> {
        let grant = wire::FollowGrant::try_from(request.grant).unwrap_or_default();
        let pending = {
            let mut inner = self.follower.lock();
            let pending = match inner.current.entry(store) {
                std::collections::btree_map::Entry::Occupied(entry)
                    if entry.get().id == request.ask_id =>
                {
                    entry.remove()
                }
                _ => {
                    return Ok(wire::FollowResponse {
                        stale: true,
                        output_json: "{}".to_owned(),
                        ..Default::default()
                    });
                }
            };
            if store == Store::CameraRoll
                && matches!(
                    grant,
                    wire::FollowGrant::Granted | wire::FollowGrant::Limited
                )
            {
                inner
                    .reports
                    .entry(store)
                    .or_default()
                    .receiving_camera_page = true;
            }
            pending
        };
        let mut response = wire::FollowResponse {
            output_json: "{}".to_owned(),
            ..Default::default()
        };
        let previous_camera_cursor =
            (store == Store::CameraRoll).then(|| self.follow_cursor(Store::CameraRoll));
        let mut camera_roll_has_more = false;
        let mut files_has_more = false;
        let mut landed = false;
        match grant {
            wire::FollowGrant::Unspecified => {
                return Err(refused(
                    "a follow answer names what the phone said".to_owned(),
                ));
            }
            wire::FollowGrant::Cancelled => {
                if store == Store::Files {
                    self.follower.lock().drop_files_walk();
                }
            }
            blocked if is_blocking(blocked) || blocked == wire::FollowGrant::Unavailable => {
                if is_blocking(blocked) {
                    self.follow_waits_for_access(store);
                }
                let mut inner = self.follower.lock();
                if is_blocking(blocked) {
                    inner.queued.remove(&store);
                }
                inner.reports.entry(store).or_default().blocked = Some(blocked);
                if store == Store::Files {
                    if blocked == wire::FollowGrant::Unavailable {
                        inner.files_plans.clear();
                        // One missing bookmark must not stall other connected folders.
                        inner.files_unavailable = true;
                        // Partial access must keep the picker available regardless
                        // of which folder the phone happened to read last.
                        let partial = inner.files_completed_any;
                        let report = inner.reports.entry(store).or_default();
                        report.incomplete = true;
                        if partial {
                            report.blocked = None;
                        }
                        files_has_more = !inner.files_due.is_empty();
                    } else {
                        inner.drop_files_walk();
                    }
                }
                drop(inner);
                if is_blocking(blocked) {
                    self.follow_watch(store, false);
                }
            }
            granted => {
                if store != Store::Files {
                    self.follow_set_habit(store, true);
                }
                if !matches!(store, Store::Files | Store::CameraRoll) {
                    self.follow_watch(store, true);
                }
                {
                    let mut inner = self.follower.lock();
                    let report = inner.reports.entry(store).or_default();
                    report.blocked = None;
                    report.limited = granted == wire::FollowGrant::Limited;
                }
                let mut merge_request = request.clone();
                let mut picked_more = BTreeSet::new();
                let mut files_incomplete = false;
                let mut should_merge = true;
                if store == Store::Files {
                    match self.follow_files_answer(request, &pending) {
                        Ok(answer) => {
                            files_has_more = answer.continue_read;
                            picked_more = answer.picked_more;
                            files_incomplete = answer.incomplete;
                            should_merge = answer.should_merge;
                            merge_request.input_json = answer.input.to_string();
                            if !should_merge {
                                response.output_json = json!({"pending": true}).to_string();
                            }
                        }
                        Err(error) => {
                            response.declined = true;
                            response.sentence =
                                crate::words::follow_files_check_failed().to_owned();
                            let mut inner = self.follower.lock();
                            inner.drop_files_walk();
                            let report = inner.reports.entry(store).or_default();
                            report.read = None;
                            report.incomplete = true;
                            let _ = error;
                        }
                    }
                }
                if !response.declined
                    && should_merge
                    && self
                        .follow_merge(
                            store,
                            &merge_request,
                            granted,
                            &pending.calendar_known,
                            &mut response,
                        )
                        .is_err()
                {
                    response.declined = true;
                    response.sentence = crate::words::follow_phone_store_read_failed().to_owned();
                    let mut inner = self.follower.lock();
                    if store == Store::Files {
                        inner.drop_files_walk();
                    }
                    let report = inner.reports.entry(store).or_default();
                    report.read = None;
                    if store == Store::Files {
                        report.incomplete = true;
                    }
                    if store == Store::CameraRoll {
                        report.camera_roll_pages = None;
                    }
                } else if store == Store::CameraRoll {
                    landed = !response.declined && should_merge;
                    camera_roll_has_more = camera_roll_page_has_more(&request.input_json)
                        && camera_roll_cursor_owned(&request.input_json)
                            .as_deref()
                            .is_some_and(|cursor| {
                                Some(cursor) != previous_camera_cursor.as_deref()
                            });
                }
                if store == Store::CameraRoll {
                    let mut inner = self.follower.lock();
                    let report = inner.reports.entry(store).or_default();
                    report.receiving_camera_page = false;
                    report.more = camera_roll_has_more;
                } else {
                    landed = !response.declined && should_merge;
                }
                if store == Store::Files && !response.declined {
                    self.follow_set_habit(store, true);
                    let mut inner = self.follower.lock();
                    if landed && !files_has_more && picked_more.is_empty() && files_incomplete {
                        inner.files_unavailable = true;
                    }
                    // Publish only after the new origins and their cursors have committed.
                    inner.files_due.extend(picked_more);
                    files_has_more |= !inner.files_due.is_empty();
                    let has_plans = !inner.files_plans.is_empty() || !inner.files_due.is_empty();
                    if landed && inner.files_plans.is_empty() {
                        inner.files_completed_any = true;
                    }
                    // The read receipt covers every origin. Never issue it after a partial failure.
                    landed &= !inner.files_unavailable && !inner.files_subset;
                    files_incomplete |= inner.files_unavailable;
                    let report = inner.reports.entry(store).or_default();
                    report.incomplete = files_incomplete || has_plans || report.doubted > 0;
                }
            }
        }
        // A Files enrol/read may have added new folder origins. Refresh the shell watch with the
        // exact current-vault refs after the merge has committed them.
        if matches!(store, Store::Files | Store::CameraRoll)
            && matches!(
                grant,
                wire::FollowGrant::Granted | wire::FollowGrant::Limited
            )
            && !response.declined
        {
            self.follow_watch(store, true);
        }
        if landed && store == Store::CameraRoll {
            self.follow_library_landed(pending.from_start, !camera_roll_has_more)?;
        }
        if landed && !camera_roll_has_more && !files_has_more {
            self.follow_read(store, request.ask_id)?;
        }
        let queued = {
            let mut inner = self.follower.lock();
            let more = (camera_roll_has_more || files_has_more) && !response.declined;
            inner.reports.entry(store).or_default().more = more;
            // Keep one watcher notification queued across Files proof and import
            // pages. A change may concern a folder we already visited in this pass.
            if more && store == Store::Files {
                true
            } else {
                inner.queued.remove(&store) || more
            }
        };
        let next_calendar = if store == Store::Calendar && landed && !queued {
            self.follower.lock().calendar.next()
        } else {
            None
        };
        if (queued || next_calendar.is_some()) && self.follow_enrolled(store) {
            let ask = self.follow_ask_window(store, false, next_calendar)?;
            self.follow_push(ask);
            response.asked = 1;
        }
        self.follow_changed();
        if store == Store::CameraRoll {
            self.backup_moved();
        }
        Ok(response)
    }

    fn camera_discovery_page(&self, snapshot: &Value) -> Result<u32> {
        use centraid_vault::backup::state::DiscoveryCandidate;
        let origin = snapshot
            .get("origin")
            .cloned()
            .ok_or_else(|| refused("a camera page names its origin"))?;
        let origin_ref = origin
            .get("ref")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| refused("a camera page names its origin"))?;
        let origin_hash = blake3::hash(origin_ref.as_bytes());
        let mut origin_id = [0_u8; 16];
        origin_id.copy_from_slice(&origin_hash.as_bytes()[..16]);
        let records = snapshot
            .get("records")
            .and_then(Value::as_array)
            .ok_or_else(|| refused("a camera page carries metadata records"))?;
        if records.len() > 500 {
            return Err(refused("a camera page contains at most 500 records"));
        }
        let mut candidates = Vec::with_capacity(records.len());
        for record in records {
            let external_id = record
                .get("external_id")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| refused("a camera candidate names its library identifier"))?;
            let fields = record
                .get("fields")
                .and_then(Value::as_object)
                .ok_or_else(|| refused("a camera candidate carries metadata"))?;
            if fields.contains_key("blob")
                || fields.contains_key("motion_blob")
                || fields.contains_key("companion_blob")
            {
                return Err(refused(
                    "camera discovery carries metadata without file hashes",
                ));
            }
            let media_type = fields
                .get("media_type")
                .and_then(Value::as_str)
                .unwrap_or("application/octet-stream")
                .to_owned();
            let is_video = fields.get("form").and_then(Value::as_str) == Some("video");
            let taken_at_ms = fields
                .get("taken_at")
                .and_then(Value::as_str)
                .and_then(centraid_vault::clock::parse_iso_ms)
                .unwrap_or(0);
            let metadata = json!({"origin":origin,"record":record});
            candidates.push(DiscoveryCandidate {
                origin_id,
                external_id: external_id.to_owned(),
                version_token: record
                    .get("version_token")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                media_type,
                is_video,
                size_hint: fields.get("size_hint").and_then(Value::as_u64),
                taken_at_ms,
                cloud_only: fields
                    .get("cloud_only")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                paired_roles: fields
                    .get("paired_roles")
                    .cloned()
                    .unwrap_or_else(|| json!([]))
                    .to_string(),
                metadata_json: metadata.to_string(),
                ..Default::default()
            });
        }
        self.plane()
            .state()?
            .upsert_discovery_candidates(&candidates)
            .map_err(crate::phone::plane_error)?;
        Ok(u32::try_from(candidates.len()).unwrap_or(u32::MAX))
    }

    fn camera_deleted(&self, snapshot: &mut Value, grant: wire::FollowGrant) -> Result<()> {
        if grant != wire::FollowGrant::Granted {
            if let Some(object) = snapshot.as_object_mut() {
                object.remove("gone");
            }
            return Ok(());
        }
        let Some(gone) = snapshot.get("gone").and_then(Value::as_array) else {
            return Ok(());
        };
        let origin = snapshot["origin"]["ref"]
            .as_str()
            .ok_or_else(|| refused("a camera page names its origin"))?;
        let origin_hash = blake3::hash(origin.as_bytes());
        let mut origin_id = [0_u8; 16];
        origin_id.copy_from_slice(&origin_hash.as_bytes()[..16]);
        let prefix = origin_id
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let state = self.plane().state()?;
        let mut removed = BTreeSet::new();
        for id in gone {
            let id = id
                .as_str()
                .filter(|id| !id.is_empty())
                .ok_or_else(|| refused("a deleted photo names its library identifier"))?;
            removed.insert(id.to_owned());
            removed.insert(format!("{id}#camera"));
            if let Some(candidate) = state
                .candidate_by_source_key(&format!("{prefix}:{id}"))
                .map_err(crate::phone::plane_error)?
            {
                let roles: Value = serde_json::from_str(&candidate.paired_roles)
                    .map_err(|_| refused("the discovered photo roles are invalid"))?;
                removed.extend(
                    roles
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|role| role.get("os_ref").and_then(Value::as_str))
                        .map(str::to_owned),
                );
            }
            state
                .cancel_discovery_candidate(&origin_id, id)
                .map_err(crate::phone::plane_error)?;
            self.cancel_library_source(&format!("{prefix}:{id}"));
            for local in state.local_os_item(id).map_err(crate::phone::plane_error)? {
                state
                    .forget_local_ref(&local.hash, local.source, local.os_ref.as_deref())
                    .map_err(crate::phone::plane_error)?;
            }
        }
        snapshot["gone"] = Value::Array(removed.into_iter().map(Value::String).collect());
        Ok(())
    }

    /// The last page of a pass committed: the store's live origins say when it was read.
    fn follow_read(&self, store: Store, ask_id: u64) -> Result<()> {
        let nonce = self.follower.lock().launch_nonce;
        self.command(
            "follow.mark_read",
            &json!({ "system": store.as_str() }),
            &format!("follow:{}:{nonce}:{ask_id}:read", store.key()),
        )?;
        Ok(())
    }

    fn follow_merge(
        &self,
        store: Store,
        request: &wire::FollowRequest,
        grant: wire::FollowGrant,
        calendar_known: &[wire::ShellCalendarKnown],
        response: &mut wire::FollowResponse,
    ) -> Result<()> {
        let mut snapshot = if request.input_json.is_empty() {
            Value::Null
        } else {
            serde_json::from_str::<Value>(&request.input_json)
                .map_err(|error| refused(format!("the snapshot is not JSON: {error}")))?
        };
        if store == Store::CameraRoll
            && (snapshot.get("origin").and_then(Value::as_object).is_none()
                || snapshot.get("records").and_then(Value::as_array).is_none()
                || snapshot.get("complete").and_then(Value::as_bool).is_none())
        {
            return Err(refused("the camera roll page is incomplete"));
        }
        if store == Store::CameraRoll
            && snapshot
                .get("has_more")
                .is_some_and(|value| !value.is_boolean())
        {
            return Err(refused("the camera roll continuation flag is invalid"));
        }
        let discovered = if store == Store::CameraRoll
            && snapshot.get("metadata_only").and_then(Value::as_bool) == Some(true)
        {
            let count = self.camera_discovery_page(&snapshot)?;
            snapshot["records"] = Value::Array(Vec::new());
            if let Some(object) = snapshot.as_object_mut() {
                object.remove("metadata_only");
            }
            Some(count)
        } else {
            None
        };
        if store == Store::CameraRoll {
            self.camera_deleted(&mut snapshot, grant)?;
        }
        let mut passes: Vec<(&str, Value)> = Vec::new();
        if store == Store::Health {
            for (part, command) in [
                ("workouts", "follow.health"),
                ("readings", "follow.health_readings"),
                ("totals", "measurement.record"),
            ] {
                let Some(input) = snapshot.get(part) else {
                    continue;
                };
                let mut input = input.clone();
                // Day totals belong to the store the workouts pass follows, whatever the adapter named.
                if part == "totals"
                    && let Some(followed) = snapshot.pointer("/workouts/origin/ref")
                    && let Some(origin) = input.get_mut("origin").and_then(Value::as_object_mut)
                {
                    origin.insert("ref".to_owned(), followed.clone());
                }
                passes.push((command, input));
            }
        } else if matches!(
            store,
            Store::Calendar | Store::Files | Store::PhoneReminders
        ) {
            if let Some(snapshots) = snapshot.get("snapshots").and_then(Value::as_array) {
                passes.extend(
                    snapshots
                        .iter()
                        .cloned()
                        .map(|snapshot| (store.command(), snapshot)),
                );
            } else if !snapshot.is_null() {
                passes.push((store.command(), snapshot));
            }
        } else if !snapshot.is_null() {
            passes.push((store.command(), snapshot));
        }
        let multiple_passes = passes.len() > 1;
        let install = self.follow_install();
        let (mut count, mut doubted, mut incomplete) = (
            discovered.unwrap_or(0),
            0u32,
            grant == wire::FollowGrant::Limited,
        );
        let mut outputs = Vec::new();
        for (index, (command, mut input)) in passes.into_iter().enumerate() {
            if store == Store::Files && input.pointer("/origin/previous_ref").is_some() {
                // A picker page cannot prove that older source files disappeared.
                input["complete"] = Value::Bool(false);
            }
            if store == Store::CameraRoll {
                incomplete |= input.get("complete").and_then(Value::as_bool) == Some(false);
                // `has_more` is native page-envelope metadata, not part of the vault command's
                // strict input schema.
                if let Some(object) = input.as_object_mut() {
                    object.remove("has_more");
                }
                // A page cannot prove that assets beyond its cursor disappeared. Deletions are
                // supplied explicitly through `gone`; never settle an entire origin per page.
                input["complete"] = Value::Bool(false);
            }
            if let Some(origin) = input.get_mut("origin").and_then(Value::as_object_mut) {
                if origin.get("cursor").and_then(Value::as_str) == Some("") {
                    origin.remove("cursor");
                }
                origin.insert("device_id".to_owned(), Value::String(install.clone()));
            }
            if store == Store::Calendar {
                limit_calendar_evidence(&mut input, grant, calendar_known);
            }
            if matches!(
                store,
                Store::Contacts | Store::PhoneReminders | Store::Calendar
            ) && grant == wire::FollowGrant::Limited
                && let Some(complete) = input.get_mut("complete")
                && complete.as_bool() == Some(true)
            {
                *complete = Value::Bool(false);
            }
            if let Some(records) = input.get_mut("records").and_then(Value::as_array_mut) {
                for record in records.iter_mut().filter_map(Value::as_object_mut) {
                    record
                        .entry("device_id")
                        .or_insert_with(|| Value::String(install.clone()));
                }
            }
            count += u32::try_from(
                input
                    .get("records")
                    .and_then(Value::as_array)
                    .or_else(|| input.get("days").and_then(Value::as_array))
                    .map_or(0, Vec::len),
            )
            .unwrap_or(u32::MAX);
            if store != Store::CameraRoll {
                incomplete |= input.get("complete").and_then(Value::as_bool) == Some(false);
            }
            let nonce = self.follower.lock().launch_nonce;
            let base = if request.invoke_key.is_empty() {
                format!("follow:{}:{nonce}:{}", store.key(), request.ask_id)
            } else if !multiple_passes {
                request.invoke_key.clone()
            } else {
                format!("{}:follow:{}", request.invoke_key, store.key())
            };
            let key = if request.invoke_key.is_empty() || multiple_passes {
                format!("{base}:{command}:{index}")
            } else {
                base
            };
            let outcome = self.command(command, &input, &key)?;
            if outcome.status != centraid_vault::CommandStatus::Executed {
                response.declined = true;
                response.sentence = outcome.reason.unwrap_or_default();
                break;
            }
            if matches!(store, Store::Contacts | Store::Calendar) {
                let left_out = outcome.output.get("refused").and_then(Value::as_u64);
                let left_out = u32::try_from(left_out.unwrap_or(0)).unwrap_or(u32::MAX);
                count = count.saturating_sub(left_out);
                incomplete |= store == Store::Calendar && left_out > 0;
            }
            doubted += u32::try_from(
                outcome
                    .output
                    .get("doubted")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
            )
            .unwrap_or(u32::MAX);
            if store == Store::Files
                && outcome
                    .output
                    .get("doubted")
                    .and_then(Value::as_u64)
                    .is_some_and(|count| count > 0)
            {
                incomplete = true;
            }
            outputs.push(outcome.output);
        }
        response.output_json = match outputs.len() {
            1 => outputs.remove(0).to_string(),
            _ => Value::Array(outputs).to_string(),
        };
        let mut inner = self.follower.lock();
        let report = inner.reports.entry(store).or_default();
        if !response.declined {
            if store == Store::CameraRoll {
                let total = report.camera_roll_pages.unwrap_or(0).saturating_add(count);
                let has_more = !camera_roll_complete(&request.input_json);
                report.camera_roll_pages = has_more.then_some(total);
                report.read = Some(total);
            } else {
                report.read = Some(count);
            }
            report.doubted = doubted;
            report.incomplete = incomplete;
        } else if store == Store::CameraRoll {
            report.camera_roll_pages = None;
        }
        report.refused.clone_from(&request.refused);
        report.background_refused = request.background_refused;
        Ok(())
    }

    fn follow_stop(
        &self,
        store: Store,
        request: &wire::FollowRequest,
    ) -> Result<wire::FollowResponse> {
        let only: Option<String> = if request.input_json.is_empty() {
            None
        } else {
            serde_json::from_str::<Value>(&request.input_json)
                .map_err(|error| refused(format!("a stop names its origin as JSON: {error}")))?
                .get("ref")
                .and_then(Value::as_str)
                .map(str::to_owned)
        };
        let reader = self.reader_for_follow()?;
        let origins = reader
            .run(
                &centraid_domain::apps::entity::FOLLOWED_STORES,
                &centraid_domain::read::Args::new().text("system", store.as_str()),
            )
            .map_err(|error| refused(error.to_string()))?;
        let mut stopped = 0u32;
        let mut live_left = 0u32;
        for origin in origins.rows.iter().filter(|row| row.retired_at.is_none()) {
            if only.as_deref().is_some_and(|wanted| wanted != origin.r#ref) {
                live_left += 1;
                continue;
            }
            let key = format!("follow:stop:{}:{}", origin.system, origin.r#ref);
            let outcome = self.command(
                "follow.stop",
                &json!({ "system": origin.system, "ref": origin.r#ref }),
                &key,
            )?;
            if outcome.status != centraid_vault::CommandStatus::Executed {
                return Ok(wire::FollowResponse {
                    output_json: "{}".to_owned(),
                    declined: true,
                    sentence: outcome.reason.unwrap_or_default(),
                    ..Default::default()
                });
            }
            stopped += 1;
            if store == Store::CameraRoll {
                let hash = blake3::hash(origin.r#ref.as_bytes());
                let mut origin_id = [0; 16];
                origin_id.copy_from_slice(&hash.as_bytes()[..16]);
                let state = self.plane().state()?;
                let prefix = hex::encode(origin_id);
                loop {
                    let ids = state
                        .pending_discovery_ids(&origin_id)
                        .map_err(crate::phone::plane_error)?;
                    if ids.is_empty() {
                        break;
                    }
                    state
                        .transaction(|state| {
                            for id in &ids {
                                state.cancel_discovery_candidate(&origin_id, id)?;
                            }
                            Ok(())
                        })
                        .map_err(crate::phone::plane_error)?;
                    for id in ids {
                        self.cancel_library_source(&format!("{prefix}:{id}"));
                    }
                }
            }
            if store == Store::Files {
                self.follow_push(wire::ShellEffect {
                    effect_id: 0,
                    kind: Some(wire::shell_effect::Kind::ReleaseGrant(
                        wire::ShellReleaseGrant {
                            r#ref: origin.r#ref.clone(),
                        },
                    )),
                });
            }
        }
        if live_left == 0 {
            self.follow_set_habit(store, false);
            self.follow_watch(store, false);
            let mut inner = self.follower.lock();
            inner.current.remove(&store);
            inner.queued.remove(&store);
            inner.reports.remove(&store);
            if store == Store::Calendar {
                inner.calendar = CalendarReads::default();
            }
            if store == Store::Files {
                inner.drop_files_walk();
            }
        } else if store == Store::Files && stopped != 0 {
            // An old plan may still name the disconnected folder. Issue a new
            // read against just the remaining origins if one was in flight.
            let reading = {
                let mut inner = self.follower.lock();
                // Restart interrupted walks from a fresh proof. The next ask
                // drops any refs that the member has just disconnected.
                let interrupted = std::mem::take(&mut inner.files_plans);
                inner.files_due.extend(interrupted.into_keys());
                inner.queued.remove(&store);
                inner.current.remove(&store).is_some()
            };
            if reading {
                self.follow_trigger(&[store])?;
            } else {
                self.follow_watch(store, true);
            }
        }
        self.follow_changed();
        if store == Store::CameraRoll {
            self.backup_moved();
        }
        Ok(wire::FollowResponse {
            output_json: json!({ "stopped": stopped }).to_string(),
            ..Default::default()
        })
    }
}

fn camera_roll_snapshot(input_json: &str) -> Option<Value> {
    serde_json::from_str(input_json).ok()
}

fn camera_roll_cursor_owned(input_json: &str) -> Option<String> {
    camera_roll_snapshot(input_json)?
        .get("origin")?
        .get("cursor")?
        .as_str()
        .map(str::to_owned)
}

fn camera_roll_complete(input_json: &str) -> bool {
    camera_roll_snapshot(input_json)
        .and_then(|value| value.get("complete").and_then(Value::as_bool))
        .unwrap_or(false)
}

fn camera_roll_page_has_more(input_json: &str) -> bool {
    let Some(snapshot) = camera_roll_snapshot(input_json) else {
        return false;
    };
    if snapshot.get("complete").and_then(Value::as_bool) != Some(false) {
        return false;
    }
    snapshot
        .get("has_more")
        .and_then(Value::as_bool)
        .unwrap_or(true)
}
