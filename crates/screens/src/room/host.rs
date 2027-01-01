//! THE ROOM RUNTIME ON A CORE (app-plane §1): the one object the core's `RoomHost` door is. It
//! holds the stacks of rooms behind a lock and, for each call, a door over the core's own
//! context, through which a tap runs a catalogue action and a room reads the backup status.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use centraid_api_proto::core_v1 as wire;
use centraid_core::error::{CoreError, Result};
use centraid_core::rooms::{RoomCtx, RoomHost};
use centraid_domain::action::{ActionDecl, Inverse};
use centraid_domain::catalogue::ACTIONS;
use centraid_vault::CommandStatus;

use super::door::{Done, Door, Refused};
use super::rooms::{Refusal, Rooms, Secret};
use super::screen::Registry;
use super::selector::Act;
use crate::strings::{Locale, room as words};

/// The tab a request with none names.
pub const DEFAULT_TAB: &str = "home";

enum UndoRecord {
    Pair {
        command: String,
        input: serde_json::Value,
        heads: Vec<(String, Option<i64>)>,
    },
    Restore {
        pairs: Vec<(String, i64, i64)>,
        task_star: Option<serde_json::Value>,
        require_task_home: bool,
    },
    /// Several steps the member took as one, in the order they were taken.
    Many(Vec<UndoRecord>),
}

pub struct RoomRuntime {
    rooms: Mutex<Rooms>,
    keys: AtomicU64,
    undo_generation: AtomicU64,
    last: Mutex<Option<UndoRecord>>,
    vault: Mutex<Option<VaultBinding>>,
    platform: Mutex<String>,
    biometry: Mutex<String>,
    no_camera: AtomicBool,
    no_pdf_search: AtomicBool,
    pickers_leave: AtomicBool,
    cannot_open: Mutex<Vec<String>>,
    first_weekday: AtomicU32,
    currency: Mutex<String>,
    can_pin_widget: AtomicBool,
    wallpaper_colors: AtomicBool,
    photo_delete_supported: AtomicBool,
    time_zone: Mutex<Option<String>>,
    facts: Mutex<Option<wire::RoomDeviceFacts>>,
    progress: Mutex<BTreeMap<String, wire::RoomDownloadProgress>>,
    prepare_due: AtomicBool,
    backgrounded: AtomicBool,
}

type RoomDevice = Arc<centraid_core::device::Checked<centraid_core::device::DirStore>>;

struct VaultBinding {
    id: String,
    device: Option<RoomDevice>,
}

impl RoomRuntime {
    fn update_biometry(&self, word: &str) {
        if !word.is_empty() {
            word.clone_into(&mut self.biometry.lock().unwrap_or_else(PoisonError::into_inner));
        }
    }

    #[must_use]
    pub fn new(registry: Registry) -> Self {
        Self {
            rooms: Mutex::new(Rooms::new(registry)),
            keys: AtomicU64::new(1),
            undo_generation: AtomicU64::new(0),
            last: Mutex::new(None),
            vault: Mutex::new(None),
            platform: Mutex::new(String::new()),
            biometry: Mutex::new(String::new()),
            no_camera: AtomicBool::new(false),
            no_pdf_search: AtomicBool::new(false),
            pickers_leave: AtomicBool::new(false),
            cannot_open: Mutex::new(Vec::new()),
            first_weekday: AtomicU32::new(1),
            currency: Mutex::new(String::new()),
            can_pin_widget: AtomicBool::new(false),
            wallpaper_colors: AtomicBool::new(false),
            photo_delete_supported: AtomicBool::new(false),
            time_zone: Mutex::new(None),
            facts: Mutex::new(None),
            progress: Mutex::new(BTreeMap::new()),
            prepare_due: AtomicBool::new(true),
            backgrounded: AtomicBool::new(false),
        }
    }

    /// The launch's one preparation, held until the phone has said its facts and the vaults
    /// are open.
    fn prepare_once(&self, ctx: &dyn RoomCtx) {
        let told = self
            .facts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some();
        if told && !ctx.opening() && self.prepare_due.swap(false, Ordering::AcqRel) {
            super::chat_live::prepare_model(&CtxDoor { ctx, runtime: self });
        }
    }

    /// Detect a shelf foreground change while the room lock serializes all runtime entry points.
    /// While the launch is still opening the vaults the id is a placeholder, not a vault, so nothing
    /// is bound until one is in front; a room opened before that is the first vault's own.
    /// Kept drafts are device data, so clear only the outgoing vault's registered D1 family.
    fn transition_vault(
        &self,
        ctx: &dyn RoomCtx,
        rooms: &mut Rooms,
    ) -> Option<Vec<super::rooms::Shown>> {
        let current_id = ctx.vault_id();
        let current_device = ctx.device().ok();
        let old = {
            let mut binding = self.vault.lock().unwrap_or_else(PoisonError::into_inner);
            match binding.as_mut() {
                None if ctx.opening() => return None,
                None => {
                    *binding = Some(VaultBinding {
                        id: current_id,
                        device: current_device,
                    });
                    return None;
                }
                Some(previous) if previous.id == current_id => {
                    if previous.device.is_none() {
                        previous.device = current_device;
                    }
                    return None;
                }
                Some(_) => binding.replace(VaultBinding {
                    id: current_id,
                    device: current_device,
                }),
            }
        };
        ctx.search_invalidate();
        let old = old.expect("a changed vault binding had a previous value");
        if !old.id.is_empty()
            && let Some(device) = old.device
            && let Ok(keys) = device.list(&format!("draft.{}.", old.id))
        {
            for key in keys {
                let _ = device.delete(&key);
            }
        }
        self.last
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        Some(rooms.reset_for_vault(&CtxDoor { ctx, runtime: self }, &old.id))
    }
}

struct CtxDoor<'a> {
    ctx: &'a dyn RoomCtx,
    runtime: &'a RoomRuntime,
}

fn decl_of(name: &str) -> Option<&'static ActionDecl> {
    ACTIONS.iter().find(|decl| decl.name() == name)
}

fn target_ids(input: &serde_json::Value, output: &serde_json::Value) -> Vec<String> {
    let mut ids = Vec::new();
    let mut push = |id: &str| {
        if !id.is_empty() && !ids.iter().any(|existing| existing == id) {
            ids.push(id.to_owned());
        }
    };
    for source in [input, output] {
        for field in ["id", "entity_id"] {
            if let Some(id) = source.get(field).and_then(serde_json::Value::as_str) {
                push(id);
            }
        }
        if let Some(list) = source.get("ids").and_then(serde_json::Value::as_array) {
            for item in list {
                if let Some(id) = item.as_str() {
                    push(id);
                }
            }
        }
    }
    ids
}

/// Build the inverse command's own payload. Forward inputs often contain creation fields that
/// the inverse schema rejects (and may contain fields that must never be retained in an undo
/// record); only declared inverse fields are copied. Commands that remove an entity receive the
/// IDs actually produced by the forward commit when it reports them.
fn inverse_input(
    inverse: &ActionDecl,
    input: &serde_json::Value,
    output: &serde_json::Value,
) -> serde_json::Value {
    if let Some(undo) = output.get("undo").filter(|undo| undo.is_object()) {
        return undo.clone();
    }
    let mut result = serde_json::Map::new();
    let deletion = matches!(inverse.command, "entity.trash" | "entity.purge");
    if deletion {
        let produced = ["created_ids", "ids", "id", "restored", "trashed"]
            .iter()
            .find_map(|key| output.get(*key).filter(|value| !value.is_null()));
        let ids = produced
            .map(|value| match value {
                serde_json::Value::Array(ids) => ids.clone(),
                serde_json::Value::String(id) => vec![serde_json::Value::String(id.clone())],
                _ => Vec::new(),
            })
            .or_else(|| {
                let ids = target_ids(input, &serde_json::Value::Null);
                (!ids.is_empty()).then(|| ids.into_iter().map(serde_json::Value::String).collect())
            })
            .unwrap_or_default();
        if inverse.input.iter().any(|field| field.name == "ids") {
            result.insert("ids".to_owned(), serde_json::Value::Array(ids));
        } else if inverse.input.iter().any(|field| field.name == "id")
            && let Some(id) = ids.first()
        {
            result.insert("id".to_owned(), id.clone());
        }
        return serde_json::Value::Object(result);
    }
    let changed_ids = output
        .get("changed_ids")
        .and_then(serde_json::Value::as_array);
    let replaced = output.get("replaced");
    for field in inverse.input.iter().filter(|field| !field.screen) {
        let value = if field.name == "ids" {
            changed_ids
                .map(|changed| serde_json::Value::Array(changed.clone()))
                .or_else(|| {
                    let key = match inverse.command {
                        "entity.restore" => "trashed",
                        "entity.trash" => "restored",
                        _ => "",
                    };
                    (!key.is_empty())
                        .then(|| output.get(key).cloned())
                        .flatten()
                })
                .or_else(|| output.get(field.name).cloned())
                .or_else(|| input.get(field.name).cloned())
        } else {
            let replaced_value = replaced.and_then(|value| value.get(field.name)).cloned();
            if inverse.command == "account.edit" {
                match field.name {
                    "id" => output.get("id").or_else(|| input.get("id")).cloned(),
                    "expected_rev" => output.get("rev").cloned(),
                    _ => replaced_value,
                }
            } else if inverse.command == "checkpoint.add"
                && field.name == "balance"
                && output
                    .get("replaced")
                    .is_some_and(serde_json::Value::is_null)
            {
                Some(serde_json::Value::Null)
            } else if field.name == "value"
                && let Some(value) = replaced.filter(|value| value.is_number())
            {
                Some(value.clone())
            } else {
                replaced_value
                    .or_else(|| output.get(field.name).cloned())
                    .or_else(|| input.get(field.name).cloned())
            }
        };
        if let Some(value) = value {
            result.insert(field.name.to_owned(), value);
        }
    }
    // Undo targets the same tag. Removing its last edge frees the name until Undo.
    let guard = match inverse.command {
        "tag.remove" => output.get("tag"),
        "tag.add" => output.get("tag_after"),
        _ => None,
    };
    if let Some(tag) = guard {
        result.insert("expected_tag".to_owned(), tag.clone());
    }
    serde_json::Value::Object(result)
}

/// The inverse for the changed items that got no version of their own, when others did: a tag
/// taken off a note edits its words, and off a photo it does not.
fn unversioned_inverse(
    inverse: &ActionDecl,
    act_input: &serde_json::Value,
    output: &serde_json::Value,
    restored: &[serde_json::Value],
) -> Option<UndoRecord> {
    if restored.is_empty() || !inverse.input.iter().any(|field| field.name == "ids") {
        return None;
    }
    let restored: BTreeSet<&str> = restored
        .iter()
        .filter_map(|item| item.get("id")?.as_str())
        .collect();
    let manual_tags: BTreeSet<&str> = output
        .get("manual_tag_ids")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(serde_json::Value::as_str)
        .collect();
    let rest: Vec<&serde_json::Value> = output
        .get("changed_ids")?
        .as_array()?
        .iter()
        .filter(|id| {
            id.as_str()
                .is_some_and(|id| !restored.contains(id) || manual_tags.contains(id))
        })
        .collect();
    if rest.is_empty() {
        return None;
    }
    let mut input = inverse_input(inverse, act_input, output);
    input["ids"] = serde_json::json!(rest);
    Some(UndoRecord::Pair {
        command: inverse.command.to_owned(),
        input,
        heads: Vec::new(),
    })
}

fn restore_many_receipts(
    output: &serde_json::Value,
) -> (
    Vec<serde_json::Value>,
    Vec<serde_json::Value>,
    Vec<serde_json::Value>,
) {
    let mut checkpoints = output
        .get("checkpoints")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    if let Some(checkpoint) = output
        .get("checkpoint_undo")
        .filter(|value| !value.is_null())
    {
        checkpoints.push(checkpoint.clone());
    }
    let singleton = |key: &str| {
        output
            .get(key)
            .filter(|value| !value.is_null())
            .cloned()
            .into_iter()
            .collect::<Vec<_>>()
    };
    (
        singleton("measurement_undo"),
        singleton("budget_undo"),
        checkpoints,
    )
}

fn inverse_decl(
    decl: &ActionDecl,
    inverse_name: &str,
    output: &serde_json::Value,
) -> Option<&'static ActionDecl> {
    if decl.command == "measurement.add" && output["id"].is_string() {
        return decl_of("entity.trash");
    }
    if decl.command == "measurement.add"
        && output
            .get("replaced")
            .and_then(serde_json::Value::as_f64)
            .is_some()
    {
        decl_of("measurement.add")
    } else {
        decl_of(inverse_name)
    }
}

fn latest_revision(
    ctx: &dyn RoomCtx,
    entity_id: &str,
) -> std::result::Result<Option<i64>, Refused> {
    let reader = ctx.reader().map_err(|error| Refused::of(&error))?;
    let answer = reader
        .run(
            &centraid_domain::apps::entity::REVISION_HEAD,
            &centraid_domain::read::Args::new().text("id", entity_id),
        )
        .map_err(Refused::unread)?;
    Ok(answer.rows.first().map(|row| row.seq))
}

impl CtxDoor<'_> {
    fn key(&self) -> String {
        format!(
            "room:{}:{}",
            self.ctx.now_ms(),
            self.runtime.keys.fetch_add(1, Ordering::Relaxed)
        )
    }

    fn run_command_outcome(
        &self,
        command: &str,
        input: &serde_json::Value,
    ) -> std::result::Result<centraid_vault::commands::CommandOutcome, Refused> {
        dev_fail("save")?;
        Self::settle(self.ctx.command(command, input, &self.key()))
    }

    fn settle(
        outcome: Result<centraid_vault::commands::CommandOutcome>,
    ) -> std::result::Result<centraid_vault::commands::CommandOutcome, Refused> {
        match outcome {
            Ok(outcome) if outcome.status == CommandStatus::Executed => Ok(outcome),
            Ok(outcome) => Err(Refused(
                outcome
                    .reason
                    .unwrap_or_else(|| words::act_refused(Locale::En)),
            )),
            Err(error) => Err(Refused::of(&error)),
        }
    }

    fn run_command(
        &self,
        command: &str,
        input: &serde_json::Value,
    ) -> std::result::Result<serde_json::Value, Refused> {
        self.run_command_outcome(command, input)
            .map(|outcome| outcome.output)
    }
}

/// A debug build run with `CENTRAID_DEV_FAIL=read` or `=save` refuses every read or save, so a
/// screen's failure can be looked at on a phone.
fn dev_fail(what: &str) -> std::result::Result<(), Refused> {
    if cfg!(debug_assertions) && std::env::var("CENTRAID_DEV_FAIL").is_ok_and(|asked| asked == what)
    {
        return Err(Refused(words::act_refused(Locale::En)));
    }
    Ok(())
}

impl CtxDoor<'_> {
    /// `later` holds the records a later step wrote again: that step's own receipt answers for them.
    fn unchanged_since(
        &self,
        record: &UndoRecord,
        later: &mut BTreeSet<String>,
    ) -> std::result::Result<(), Refused> {
        if let UndoRecord::Restore { pairs, .. } = record {
            later.extend(pairs.iter().map(|(id, ..)| id.clone()));
        }
        if let UndoRecord::Pair { heads, .. } = record {
            for (id, expected) in heads {
                if !later.insert(id.clone()) {
                    continue;
                }
                // A failed revision read is not evidence that the row still matches the
                // command's receipt. Propagate the refusal so the inverse remains available.
                if latest_revision(self.ctx, id)? != *expected {
                    return Err(Refused(words::act_changed_since(Locale::En)));
                }
            }
        }
        Ok(())
    }

    fn take_back(&self, record: &UndoRecord) -> std::result::Result<(), Refused> {
        match record {
            UndoRecord::Pair { command, input, .. } => self.run_command(command, input).map(|_| ()),
            UndoRecord::Restore {
                pairs,
                task_star,
                require_task_home,
            } => {
                let mut input = serde_json::json!({
                    "items": pairs.iter().rev().map(|(id, seq, version)| {
                        serde_json::json!({ "id": id, "seq": seq, "expected_rev": version })
                    }).collect::<Vec<_>>()
                });
                if let Some(star) = task_star {
                    input["task_star"] = star.clone();
                }
                if *require_task_home {
                    input["require_task_home"] = serde_json::Value::Bool(true);
                }
                self.run_command("history.restore_many", &input).map(|_| ())
            }
            UndoRecord::Many(steps) => steps.iter().rev().try_for_each(|step| self.take_back(step)),
        }
    }
}

impl Door for CtxDoor<'_> {
    fn hour_cycle(&self) -> crate::kit::civil::HourCycle {
        crate::kit::civil::HourCycle::of(self.ctx.hour_cycle_12())
    }

    fn alert_facts(&self) -> crate::kit::permission::AlertFacts {
        self.ctx
            .notify_facts()
            .map(|scheduled| crate::kit::permission::AlertFacts::of(&scheduled))
            .unwrap_or_default()
    }

    fn want_alerts(&self) {
        if self.alert_facts().permission != Some(wire::NotificationPermission::Granted) {
            self.ctx.notify_ask_permission();
        }
    }

    fn undo_generation(&self) -> u64 {
        self.runtime.undo_generation.load(Ordering::Acquire)
    }

    fn wallpaper_colors(&self) -> bool {
        self.runtime.wallpaper_colors.load(Ordering::Acquire)
    }

    fn can_pin_widget(&self) -> bool {
        self.runtime.can_pin_widget.load(Ordering::Acquire)
    }
    fn photo_delete_supported(&self) -> bool {
        self.runtime.photo_delete_supported.load(Ordering::Acquire)
            && super::follow::status(self, "camera_roll").is_none_or(|status| {
                status.blocked == wire::FollowGrant::Unspecified as i32
                    && !status.limited
                    && !status.incomplete
            })
    }

    fn currency(&self) -> String {
        self.runtime
            .currency
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn has_camera(&self) -> bool {
        !self.runtime.no_camera.load(Ordering::Acquire)
    }

    fn picks_in_app(&self) -> bool {
        !self.runtime.pickers_leave.load(Ordering::Acquire)
    }

    fn finds_in_pdf(&self) -> bool {
        !self.runtime.no_pdf_search.load(Ordering::Acquire)
    }

    fn pdf_form(&self, id: &str) -> std::result::Result<centraid_vault::pdf::Form, Refused> {
        self.ctx.pdf_form(id).map_err(|error| Refused::of(&error))
    }

    fn painted_pdf(&self, hash: &str) -> Option<String> {
        self.ctx.painted_pdf(hash)
    }

    fn pdf_signature(&self) -> std::result::Result<centraid_vault::pdf::SavedSignature, Refused> {
        self.ctx
            .pdf_signature()
            .map_err(|error| Refused::of(&error))
    }

    fn seal_pdf_signature(
        &self,
        drawing: &centraid_vault::pdf::Drawing,
    ) -> std::result::Result<String, Refused> {
        self.ctx
            .seal_pdf_signature(drawing)
            .map_err(|error| Refused::of(&error))
    }

    fn can_open(&self, scheme: &str) -> bool {
        let refused = self
            .runtime
            .cannot_open
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        !refused.iter().any(|each| each == scheme)
    }

    fn first_weekday(&self) -> u32 {
        self.runtime.first_weekday.load(Ordering::Acquire)
    }

    fn biometry(&self) -> String {
        let told = self
            .runtime
            .biometry
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if told.is_empty() {
            "face".to_owned()
        } else {
            told.clone()
        }
    }

    fn time_zone(&self) -> Option<centraid_vault::time::FireZone> {
        self.runtime
            .time_zone
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_deref()
            .and_then(|name| centraid_vault::time::FireZone::named(name).ok())
    }

    fn platform(&self) -> String {
        self.runtime
            .platform
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn reminders_source(&self) -> bool {
        let platform = self
            .runtime
            .platform
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if platform.is_empty() {
            self.ctx.reminders_source()
        } else {
            *platform != "android"
        }
    }

    fn command_result(
        &self,
        command: &str,
        input: &serde_json::Value,
    ) -> std::result::Result<serde_json::Value, Refused> {
        self.run_command(command, input)
    }

    fn stage_export(&self, bytes: &[u8]) -> std::result::Result<String, Refused> {
        self.ctx
            .stage_room_file(bytes)
            .map_err(|error| Refused::of(&error))
    }

    fn stage_archive(&self) -> std::result::Result<String, Refused> {
        self.ctx
            .stage_room_archive()
            .map_err(|error| Refused::of(&error))
    }

    fn held_bytes(&self, hash: &str, max_bytes: u64) -> std::result::Result<Vec<u8>, Refused> {
        self.ctx
            .held_bytes(hash, max_bytes)
            .map_err(|error| Refused::of(&error))
    }

    fn remove_export(&self, path: &str) {
        self.ctx.remove_room_file(path);
    }

    fn locker_unlocked(&self) -> bool {
        self.ctx.locker_unlocked()
    }

    fn alerting(&self, ids: &[String]) -> std::result::Result<Vec<String>, Refused> {
        self.ctx.alerting(ids).map_err(|error| Refused::of(&error))
    }

    fn place_turn(&self, task_id: &str) -> centraid_vault::alerts::places::Turn {
        self.ctx
            .place_turn(task_id)
            .unwrap_or(centraid_vault::alerts::places::Turn::Ours)
    }

    fn locker_shared_password_items(&self) -> std::result::Result<Vec<String>, Refused> {
        self.ctx
            .locker_shared_password_items()
            .map_err(|error| Refused::of(&error))
    }

    fn locker_unlock(&self) -> std::result::Result<(u32, Option<String>), Refused> {
        self.ctx
            .locker_unlock()
            .map_err(|error| Refused::of(&error))
    }

    fn locker_fill(&self) -> Option<centraid_core::locker_fill::Desk> {
        self.ctx.locker_fill()
    }

    fn locker_unlock_failed(&self) -> std::result::Result<u32, Refused> {
        self.ctx
            .locker_unlock_failed()
            .map_err(|error| Refused::of(&error))
    }

    fn locker_failed_unlocks(&self) -> std::result::Result<(u32, Option<String>), Refused> {
        self.ctx
            .locker_failed_unlocks()
            .map_err(|error| Refused::of(&error))
    }

    fn locker_lock(&self) -> std::result::Result<(), Refused> {
        self.ctx.locker_lock().map_err(|error| Refused::of(&error))
    }

    fn locker_import_read(
        &self,
        path: &std::path::Path,
        name: &str,
    ) -> std::result::Result<(), Refused> {
        self.ctx
            .locker_import_read(path, name)
            .map_err(|error| Refused::of(&error))
    }

    fn locker_import_preview(
        &self,
    ) -> Option<std::sync::Arc<centraid_core::locker_import::ImportPreview>> {
        self.ctx.locker_import_preview()
    }

    fn locker_import_add(&self) -> std::result::Result<Done, Refused> {
        let input = self
            .ctx
            .locker_import_sealed()
            .map_err(|error| Refused::of(&error))?;
        let done = self.act(&Act::new("locker.import", input))?;
        self.ctx.locker_import_forget();
        Ok(done)
    }

    fn locker_file_sealed(
        &self,
        item_id: &str,
        path: &std::path::Path,
        name: &str,
        media_type: &str,
    ) -> std::result::Result<serde_json::Value, Refused> {
        self.ctx
            .locker_file_sealed(item_id, path, name, media_type)
            .map_err(|error| Refused::of(&error))
    }

    fn locker_file_note(
        &self,
        item_id: &str,
        field_id: &str,
    ) -> std::result::Result<centraid_core::locker_files::FileNote, Refused> {
        self.ctx
            .locker_file_note(item_id, field_id)
            .map_err(|error| Refused::of(&error))
    }

    fn locker_file_renamed(
        &self,
        item_id: &str,
        field_id: &str,
        name: &str,
    ) -> std::result::Result<serde_json::Value, Refused> {
        self.ctx
            .locker_file_renamed(item_id, field_id, name)
            .map_err(|error| Refused::of(&error))
    }

    fn locker_file_opened(
        &self,
        item_id: &str,
        field_id: &str,
    ) -> std::result::Result<centraid_core::locker_files::OpenedFile, Refused> {
        self.ctx
            .locker_file_opened(item_id, field_id)
            .map_err(|error| Refused::of(&error))
    }

    fn locker_reveal_field(
        &self,
        item_id: &str,
        field_id: &str,
    ) -> std::result::Result<zeroize::Zeroizing<String>, Refused> {
        self.ctx
            .locker_reveal_field(item_id, field_id)
            .map_err(|error| Refused::of(&error))
    }

    fn locker_otp_code(
        &self,
        item_id: &str,
        field_id: &str,
    ) -> std::result::Result<centraid_core::rooms::LockerCode, Refused> {
        self.ctx
            .locker_otp_code(item_id, field_id)
            .map_err(|error| Refused::of(&error))
    }

    fn locker_reveal_earlier_field(
        &self,
        item_id: &str,
        seq: i64,
        field_id: &str,
    ) -> std::result::Result<zeroize::Zeroizing<String>, Refused> {
        self.ctx
            .locker_reveal_earlier_field(item_id, seq, field_id)
            .map_err(|error| Refused::of(&error))
    }

    fn live_state(&self, id: &str) -> std::result::Result<serde_json::Value, Refused> {
        self.ctx
            .live_state(id)
            .map_err(|error| Refused::unread(&error))
    }

    fn locker_earlier_preview(
        &self,
        item_id: &str,
        seq: i64,
        against: Option<i64>,
    ) -> std::result::Result<super::door::LockerEarlierPreview, Refused> {
        self.ctx
            .locker_earlier_preview(item_id, seq, against)
            .map(|preview| super::door::LockerEarlierPreview {
                added: preview.added,
                title: preview.title,
                item_type: preview.item_type,
                fields: preview
                    .fields
                    .into_iter()
                    .map(|field| super::door::LockerEarlierFieldPreview {
                        id: field.id,
                        field_key: field.field_key,
                        section: field.section,
                        label: field.label,
                        kind: field.kind,
                        position: field.position,
                        value: field.value,
                        revealable: field.revealable,
                        changed: field.changed,
                        gone: field.gone,
                    })
                    .collect(),
                passkeys: preview
                    .passkeys
                    .into_iter()
                    .map(|passkey| super::door::LockerEarlierPasskeyPreview {
                        rp_id: passkey.rp_id,
                        display_name: passkey.display_name,
                    })
                    .collect(),
            })
            .map_err(|error| Refused::of(&error))
    }

    fn locker_seal_field(
        &self,
        field_id: &str,
        plaintext: &str,
    ) -> std::result::Result<(String, String), Refused> {
        self.ctx
            .locker_seal_field(field_id, plaintext)
            .map_err(|error| Refused::of(&error))
    }

    fn undo_assist_receipt(&self, input: &serde_json::Value) -> std::result::Result<(), Refused> {
        self.run_command("history.restore_many", input).map(|_| ())
    }

    fn act(&self, act: &Act) -> std::result::Result<Done, Refused> {
        let decl = decl_of(&act.name).ok_or_else(|| Refused(words::act_refused(Locale::En)))?;
        let subject = if act.quiet {
            super::acted::Subject::told(decl, &act.input)
        } else {
            super::acted::Subject::read(self, decl, &act.input)
        };
        let outcome = if act.quiet {
            dev_fail("save")?;
            Self::settle(
                self.ctx
                    .autosave_command(decl.command, &act.input, &self.key()),
            )?
        } else {
            self.run_command_outcome(decl.command, &act.input)?
        };
        let reported_inverse_change = [
            "changed_ids",
            "updated_items",
            "created_items",
            "created_ids",
            "statement_layouts",
            "checkpoints",
        ]
        .iter()
        .any(|key| {
            outcome
                .output
                .get(*key)
                .and_then(serde_json::Value::as_array)
                .is_some_and(|rows| !rows.is_empty())
        }) || ["measurement_undo", "budget_undo", "checkpoint_undo"]
            .iter()
            .any(|key| {
                outcome
                    .output
                    .get(*key)
                    .is_some_and(|value| !value.is_null())
            });
        let reports_no_inverse_changes = [
            "changed_ids",
            "updated_items",
            "created_items",
            "created_ids",
            "statement_layouts",
            "checkpoints",
        ]
        .iter()
        .any(|key| {
            outcome
                .output
                .get(*key)
                .and_then(serde_json::Value::as_array)
                .is_some_and(Vec::is_empty)
        });
        let authoritative_change = reported_inverse_change || !outcome.settled_entities.is_empty();
        let explicit_noop = !authoritative_change
            && (outcome
                .output
                .get("changed")
                .and_then(serde_json::Value::as_bool)
                == Some(false)
                || outcome
                    .output
                    .get("written")
                    .and_then(serde_json::Value::as_bool)
                    == Some(false)
                || reports_no_inverse_changes);
        let user_table_change = outcome.tables.iter().any(|table| {
            !matches!(
                table.as_str(),
                "action_key" | "command_receipt" | "source" | "search_owed"
            )
        });
        let supersedes_undo = !outcome.replayed
            && !explicit_noop
            && (!outcome.settled_entities.is_empty()
                || reported_inverse_change
                || user_table_change
                || outcome
                    .output
                    .get("changed")
                    .and_then(serde_json::Value::as_bool)
                    == Some(true)
                || outcome
                    .output
                    .get("written")
                    .and_then(serde_json::Value::as_bool)
                    == Some(true));
        let settled_entities = outcome.settled_entities;
        let output = outcome.output;
        let record = match decl.inverse {
            Inverse::Pair(inverse_name) => {
                let inverse = inverse_decl(decl, inverse_name, &output)
                    .ok_or_else(|| Refused(words::act_refused(Locale::En)))?;
                // `changed`/`written` are command-level hints. The settled transaction receipt
                // and nonempty importer inverse lists are authoritative when a command's hint is
                // stale; conversely, an explicitly empty inverse list or a false hint prevents
                // incidental SQL tables (for example seen-at bookkeeping) from superseding Undo.
                let no_changes = !supersedes_undo || explicit_noop;
                if no_changes {
                    None
                } else if decl.command == "task.complete" && inverse.command == "task.reopen" {
                    // Reopening a recurring task is a typed pair inverse. It must receive the
                    // exact successor receipt from task.complete so Vault can guard and trash
                    // that untouched row atomically with reopening the source.
                    let input = inverse_input(inverse, &act.input, &output);
                    let target = input.get("id").and_then(serde_json::Value::as_str);
                    let successor = input.get("next_id").and_then(serde_json::Value::as_str);
                    let heads = settled_entities
                        .iter()
                        .filter(|entity| {
                            (!entity.created && Some(entity.id.as_str()) == target)
                                || (entity.created
                                    && Some(entity.id.as_str()) == successor
                                    && entity.edit_version == 0)
                        })
                        .map(|entity| (entity.id.clone(), Some(entity.edit_version)))
                        .collect();
                    Some(UndoRecord::Pair {
                        command: inverse.command.to_owned(),
                        input,
                        heads,
                    })
                } else {
                    let settled_by_id: BTreeMap<&str, &centraid_vault::SettledEntity> =
                        settled_entities
                            .iter()
                            .map(|entity| (entity.id.as_str(), entity))
                            .collect();
                    let updated_report = output
                        .get("updated_items")
                        .and_then(serde_json::Value::as_array);
                    // A command that takes itself back and says what it replaced also wrote outside the
                    // record, where a revision does not reach.
                    let by_receipt = matches!(inverse.inverse, Inverse::Pair(name) if name == inverse.command)
                        && output
                            .get("replaced")
                            .is_some_and(serde_json::Value::is_object);
                    let mut restore_items = if by_receipt {
                        Vec::new()
                    } else if let Some(items) = updated_report {
                        items
                            .iter()
                            .filter_map(|item| {
                                let id = item.get("id")?.as_str()?;
                                let settled = settled_by_id.get(id)?;
                                (!settled.created).then(|| {
                                    serde_json::json!({
                                        "id": id,
                                        "seq": settled.revision_head,
                                        "expected_rev": settled.edit_version,
                                    })
                                })
                            })
                            .collect::<Vec<_>>()
                    } else {
                        let targets: BTreeSet<String> =
                            target_ids(&act.input, &output).into_iter().collect();
                        settled_entities
                            .iter()
                            .filter(|entity| !entity.created && targets.contains(&entity.id))
                            .map(|entity| {
                                serde_json::json!({
                                    "id": entity.id,
                                    "seq": entity.revision_head,
                                    "expected_rev": entity.edit_version,
                                })
                            })
                            .collect::<Vec<_>>()
                    };
                    if updated_report.is_none() && matches!(inverse.command, "history.restore_many")
                    {
                        let targets: BTreeSet<String> =
                            target_ids(&act.input, &output).into_iter().collect();
                        restore_items.extend(
                            settled_entities
                                .iter()
                                .filter(|entity| !entity.created && !targets.contains(&entity.id))
                                .map(|entity| {
                                    serde_json::json!({
                                        "id": entity.id,
                                        "seq": entity.revision_head,
                                        "expected_rev": entity.edit_version,
                                    })
                                }),
                        );
                    }
                    let created_report = output
                        .get("created_items")
                        .and_then(serde_json::Value::as_array);
                    let untouched = |id: &str| {
                        let settled = settled_by_id.get(id).filter(|settled| settled.created)?;
                        Some(serde_json::json!({
                            "id": id,
                            "expected_rev": settled.edit_version,
                        }))
                    };
                    let created_items =
                        if !matches!(inverse.command, "entity.trash" | "entity.purge") {
                            Vec::new()
                        } else if let Some(items) = created_report {
                            items
                                .iter()
                                .filter_map(|item| {
                                    let id = item.get("id")?.as_str()?;
                                    untouched(id)
                                })
                                .collect::<Vec<_>>()
                        } else {
                            let output_ids = ["created_ids", "ids", "id"]
                                .iter()
                                .find_map(|key| output.get(*key).filter(|value| !value.is_null()));
                            output_ids
                                .into_iter()
                                .flat_map(|value| match value {
                                    serde_json::Value::Array(ids) => ids
                                        .iter()
                                        .filter_map(serde_json::Value::as_str)
                                        .map(str::to_owned)
                                        .collect::<Vec<_>>(),
                                    serde_json::Value::String(id) => vec![id.clone()],
                                    _ => Vec::new(),
                                })
                                .filter_map(|id| untouched(&id))
                                .collect::<Vec<_>>()
                        };
                    let statement_layouts = output
                        .get("statement_layouts")
                        .and_then(serde_json::Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    let (measurements, budgets, checkpoints) = restore_many_receipts(&output);
                    if !restore_items.is_empty()
                        || !created_items.is_empty()
                        || !statement_layouts.is_empty()
                        || !checkpoints.is_empty()
                        || !measurements.is_empty()
                        || !budgets.is_empty()
                    {
                        let rest =
                            unversioned_inverse(inverse, &act.input, &output, &restore_items);
                        let mut input = serde_json::Map::new();
                        if !restore_items.is_empty() {
                            input.insert(
                                "items".to_owned(),
                                serde_json::Value::Array(restore_items),
                            );
                        }
                        if !created_items.is_empty()
                            && matches!(inverse.command, "entity.trash" | "entity.purge")
                        {
                            input.insert(
                                "trash_items".to_owned(),
                                serde_json::Value::Array(created_items),
                            );
                        }
                        if !statement_layouts.is_empty() {
                            input.insert(
                                "statement_layouts".to_owned(),
                                serde_json::Value::Array(statement_layouts),
                            );
                        }
                        if !checkpoints.is_empty() {
                            input.insert(
                                "checkpoints".to_owned(),
                                serde_json::Value::Array(checkpoints),
                            );
                        }
                        if !measurements.is_empty() {
                            input.insert(
                                "measurements".to_owned(),
                                serde_json::Value::Array(measurements),
                            );
                        }
                        if !budgets.is_empty() {
                            input.insert("budgets".to_owned(), serde_json::Value::Array(budgets));
                        }
                        let restore = UndoRecord::Pair {
                            command: "history.restore_many".to_owned(),
                            input: serde_json::Value::Object(input),
                            heads: Vec::new(),
                        };
                        Some(match rest {
                            Some(rest) => UndoRecord::Many(vec![rest, restore]),
                            None => restore,
                        })
                    } else {
                        let input = inverse_input(inverse, &act.input, &output);
                        let has_targets = input
                            .get("ids")
                            .and_then(serde_json::Value::as_array)
                            .is_some_and(|ids| !ids.is_empty())
                            || input
                                .get("id")
                                .and_then(serde_json::Value::as_str)
                                .is_some();
                        let heads = settled_entities
                            .iter()
                            .filter(|entity| !entity.created)
                            .map(|entity| (entity.id.clone(), Some(entity.edit_version)))
                            .collect();
                        (!no_changes
                            && (has_targets
                                || !matches!(inverse.command, "entity.trash" | "entity.purge")))
                        .then_some(UndoRecord::Pair {
                            command: inverse.command.to_owned(),
                            input,
                            heads,
                        })
                    }
                }
            }
            Inverse::Restore => {
                if decl.command == "event.split" {
                    let items = settled_entities
                        .iter()
                        .filter(|entity| !entity.created)
                        .map(|entity| {
                            serde_json::json!({
                                "id": entity.id,
                                "seq": entity.revision_head,
                                "expected_rev": entity.edit_version,
                            })
                        })
                        .collect::<Vec<_>>();
                    let trash_items = settled_entities
                        .iter()
                        .filter(|entity| entity.created)
                        .map(|entity| {
                            serde_json::json!({
                                "id": entity.id,
                                "expected_rev": 0,
                                "erase": true,
                            })
                        })
                        .collect::<Vec<_>>();
                    (!items.is_empty() && !trash_items.is_empty()).then(|| UndoRecord::Pair {
                        command: "history.restore_many".to_owned(),
                        input: serde_json::json!({
                            "items": items,
                            "trash_items": trash_items,
                        }),
                        heads: Vec::new(),
                    })
                } else {
                    let pairs = settled_entities
                        .iter()
                        .filter(|entity| !entity.created)
                        .map(|entity| {
                            (entity.id.clone(), entity.revision_head, entity.edit_version)
                        })
                        .collect::<Vec<_>>();
                    let task_star = output.get("task_star_undo").cloned();
                    (!pairs.is_empty() || task_star.is_some()).then_some(UndoRecord::Restore {
                        pairs,
                        task_star,
                        require_task_home: decl.command == "task.edit"
                            && act.input.get("parent_id").is_some(),
                    })
                }
            }
            Inverse::None => None,
        };
        // An autosave folds into its session's version, so no revision head names what it
        // replaced; the session is taken back from Earlier versions instead.
        let record = record.filter(|_| !act.quiet);
        let undo = record.is_some();
        if supersedes_undo {
            *self
                .runtime
                .last
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = record;
            let _ = self.runtime.undo_generation.fetch_update(
                Ordering::AcqRel,
                Ordering::Acquire,
                |generation| Some(generation.saturating_add(1)),
            );
        }
        let sentence = super::acted::sentence(self, decl, subject, &act.input, &output);
        Ok(Done {
            sentence,
            undo,
            supersedes_undo,
            output: Some(output),
        })
    }

    fn act_together(&self, acts: &[Act]) -> std::result::Result<bool, Refused> {
        let mut steps = Vec::new();
        for act in acts {
            match self.act(act) {
                Ok(done) if done.undo => steps.extend(
                    self.runtime
                        .last
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .take(),
                ),
                Ok(_) => {}
                Err(refused) => {
                    while let Some(step) = steps.pop() {
                        let _ = self.take_back(&step);
                    }
                    return Err(refused);
                }
            }
        }
        let undo = !steps.is_empty();
        if undo {
            *self
                .runtime
                .last
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(UndoRecord::Many(steps));
        }
        Ok(undo)
    }

    fn extend_undo(&self, acts: &[Act]) -> std::result::Result<bool, Refused> {
        // Never reverse the initial payment just to try filing its peers. Check the
        // original receipt first and keep it available if any new write is refused.
        let mut first = {
            let mut last = self
                .runtime
                .last
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let Some(UndoRecord::Restore {
                pairs,
                task_star: None,
                require_task_home: false,
            }) = last.as_ref()
            else {
                return Err(Refused(words::act_refused(Locale::En)));
            };
            for (id, _, version) in pairs {
                if latest_revision(self.ctx, id)? != Some(*version) {
                    return Err(Refused(words::act_changed_since(Locale::En)));
                }
            }
            last.take().expect("checked current receipt")
        };
        let applied = self.act_together(acts);
        let mut last = self
            .runtime
            .last
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // All category receipts are ordinary history restores. Merge them so a
        // single guarded history.restore_many validates every payment before Undo.
        if let Some(UndoRecord::Many(steps)) = last.as_mut()
            && let UndoRecord::Restore { pairs, .. } = &mut first
            && steps.iter().all(|step| {
                matches!(
                    step,
                    UndoRecord::Restore {
                        task_star: None,
                        require_task_home: false,
                        ..
                    }
                )
            })
        {
            for step in steps {
                if let UndoRecord::Restore { pairs: extra, .. } = step {
                    pairs.append(extra);
                }
            }
        } else if let Some(UndoRecord::Many(steps)) = last.as_mut() {
            steps.insert(0, first);
            return applied;
        }
        *last = Some(first);
        applied
    }

    fn undo(&self) -> std::result::Result<Done, Refused> {
        let record = self
            .runtime
            .last
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let Some(record) = record else {
            return Err(Refused(words::act_refused(Locale::En)));
        };
        let mut steps = match record {
            UndoRecord::Many(steps) => steps,
            step => vec![step],
        };
        // Every step is checked before any is taken back, so a changed record leaves all of them.
        let mut later = BTreeSet::new();
        let mut result = steps
            .iter()
            .rev()
            .try_for_each(|step| self.unchanged_since(step, &mut later));
        while result.is_ok()
            && let Some(step) = steps.pop()
        {
            result = self.take_back(&step);
            if result.is_err() {
                steps.push(step);
            }
        }
        if let Err(refused) = result {
            let mut last = self
                .runtime
                .last
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if last.is_none() {
                *last = match steps.len() {
                    0 | 1 => steps.pop(),
                    _ => Some(UndoRecord::Many(steps)),
                };
            }
            return Err(refused);
        }
        Ok(Done {
            sentence: words::act_undone(Locale::En),
            undo: false,
            supersedes_undo: false,
            output: None,
        })
    }

    fn now_ms(&self) -> i64 {
        self.ctx.now_ms()
    }

    fn call(&self, request: &wire::Request) -> std::result::Result<wire::Response, Refused> {
        self.ctx.call(request).map_err(|error| Refused::of(&error))
    }

    fn device_get(&self, key: &str) -> Option<String> {
        self.ctx.device().ok()?.get(key).ok().flatten()
    }

    fn search(
        &self,
        request: &centraid_search::EachRequest,
    ) -> std::result::Result<Vec<centraid_search::Target>, Refused> {
        self.ctx
            .search(request)
            .map_err(|error| Refused::of(&error))
    }

    fn search_invalidate(&self) {
        self.ctx.search_invalidate();
    }

    fn search_cancel(&self, channel: u64) {
        self.ctx.search_cancel(channel);
    }

    fn search_ready(&self, channel: u64) -> bool {
        self.ctx.search_ready(channel)
    }

    fn search_ready_channel(&self) -> Option<u64> {
        self.ctx.search_ready_channel()
    }

    fn search_latest(
        &self,
        job: &centraid_search::runner::Job,
    ) -> Option<centraid_search::runner::Status> {
        self.ctx.search_latest(job)
    }

    fn search_page(
        &self,
        request: &centraid_search::SearchRequest,
    ) -> std::result::Result<centraid_search::Answer, Refused> {
        self.ctx
            .search_page(request)
            .map_err(|error| Refused::of(&error))
    }

    fn search_correction(
        &self,
        kinds: &[String],
        query: &str,
        thin: bool,
    ) -> std::result::Result<Option<String>, Refused> {
        self.ctx
            .search_correction(kinds, query, thin)
            .map_err(|error| Refused::of(&error))
    }

    fn device_put(&self, key: &str, value: &str) -> std::result::Result<(), Refused> {
        self.ctx
            .device_core_write(key, Some(value))
            .map_err(|error| Refused::of(&error))
    }

    fn device_delete(&self, key: &str) -> std::result::Result<(), Refused> {
        self.ctx
            .device_core_write(key, None)
            .map_err(|error| Refused::of(&error))
    }

    fn reader(&self) -> std::result::Result<centraid_domain::read::Reader, Refused> {
        dev_fail("read")?;
        self.ctx.reader().map_err(|error| Refused::of(&error))
    }

    fn set_creation_place(
        &self,
        owner: &str,
        id: &str,
        place: Option<centraid_vault::creation_place::CreationPlace>,
    ) -> std::result::Result<bool, Refused> {
        self.ctx
            .set_creation_place(owner, id, place)
            .map_err(|error| Refused::of(&error))
    }

    fn vault_id(&self) -> String {
        self.ctx.vault_id()
    }

    fn founded(&self) -> bool {
        self.ctx.founded()
    }

    fn opening(&self) -> bool {
        self.ctx.opening()
    }

    fn device_facts(&self) -> Option<wire::RoomDeviceFacts> {
        self.runtime
            .facts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn download_progress(&self, file_name: &str) -> Option<wire::RoomDownloadProgress> {
        self.runtime
            .progress
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(file_name)
            .cloned()
    }
}

fn refused(refusal: &Refusal) -> CoreError {
    CoreError::InvalidRequest {
        detail: refusal.to_string(),
    }
}

impl RoomHost for RoomRuntime {
    fn call(&self, ctx: &dyn RoomCtx, request: &wire::RoomRequest) -> Result<wire::RoomResponse> {
        use wire::room_request::Kind as K;
        let door = CtxDoor { ctx, runtime: self };
        let mut rooms = self.rooms.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(shown) = self.transition_vault(ctx, &mut rooms) {
            for effect in rooms.take_effects() {
                ctx.push_effect(effect);
            }
            if !matches!(&request.kind, Some(K::Open(_))) {
                return Ok(response(ctx, shown, Vec::new()));
            }
        }
        let epoch = ctx.locker_epoch();
        let live = ctx.locker_unlocked();
        let expired = !live && (rooms.locker_was_open || ctx.locker_epoch() != epoch);
        rooms.locker_was_open = live;
        // Retire the old selectors before handling an input that arrived at the idle limit.
        let walls = if expired {
            rooms.lock_locker(&door)
        } else {
            Vec::new()
        };
        let mut fill_effects = Vec::new();
        let mut shown = match &request.kind {
            Some(K::Open(open)) => {
                if !open.platform.is_empty() {
                    open.platform.clone_into(
                        &mut self.platform.lock().unwrap_or_else(PoisonError::into_inner),
                    );
                    self.wallpaper_colors
                        .store(open.wallpaper_colors, Ordering::Release);
                    self.can_pin_widget.store(
                        open.platform == "android" && open.can_pin_widget,
                        Ordering::Release,
                    );
                    self.photo_delete_supported.store(
                        matches!(open.platform.as_str(), "ios" | "android")
                            && open.photo_delete_supported,
                        Ordering::Release,
                    );
                    self.no_camera.store(open.no_camera, Ordering::Release);
                    self.no_pdf_search
                        .store(open.no_pdf_search, Ordering::Release);
                    self.pickers_leave
                        .store(open.pickers_leave, Ordering::Release);
                    self.cannot_open
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .clone_from(&open.cannot_open);
                }
                if (1..=7).contains(&open.first_weekday) {
                    self.first_weekday
                        .store(open.first_weekday, Ordering::Release);
                }
                if centraid_domain::money::currency_name(&open.currency).is_some() {
                    open.currency.clone_into(
                        &mut self.currency.lock().unwrap_or_else(PoisonError::into_inner),
                    );
                }
                self.update_biometry(&open.biometry);
                if !open.time_zone.is_empty() {
                    centraid_vault::time::FireZone::named(&open.time_zone).map_err(|_| {
                        CoreError::InvalidRequest {
                            detail: "The phone's time zone is not recognized.".to_owned(),
                        }
                    })?;
                    *self
                        .time_zone
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner) = Some(open.time_zone.clone());
                }
                let tab = if open.tab.is_empty() {
                    DEFAULT_TAB
                } else {
                    &open.tab
                };
                let first = if open.key == "backup"
                    && !open.owner_vault_id.is_empty()
                    && open.owner_vault_id == ctx.vault_id()
                    && ctx.founded()
                {
                    rooms.open_backup_notice(&door, tab)
                } else {
                    rooms.open(&door, &open.key, tab, open.root)
                };
                let mut shown = vec![first.map_err(|r| refused(&r))?];
                shown.extend(rooms.take_transitions());
                shown
            }
            Some(K::Send(send)) if walls.iter().any(|wall| wall.instance == send.instance) => {
                Vec::new()
            }
            Some(K::Send(send)) => {
                let event = send.event.clone().unwrap_or_default();
                let secret = rooms.secret_input(send.instance, &event);
                let updated = rooms
                    .event(&door, send.instance, &event)
                    .map_err(|r| refused(&r))?;
                if updated.is_some() {
                    match secret {
                        Some(Secret::Locker) if ctx.locker_epoch() == epoch => {
                            ctx.locker_activity();
                        }
                        Some(Secret::Fill) => {
                            if let Some(desk) = ctx.locker_fill() {
                                desk.touch();
                            }
                        }
                        _ => {}
                    }
                }
                let mut shown: Vec<_> = updated.into_iter().collect();
                shown.extend(rooms.take_transitions());
                shown
            }
            Some(K::Facts(facts)) => {
                *self.facts.lock().unwrap_or_else(PoisonError::into_inner) = Some(facts.clone());
                // A chat room told while the app is away would load the model again; the
                // return tells it.
                if self.backgrounded.load(Ordering::Acquire) {
                    Vec::new()
                } else {
                    rooms.device(&door)
                }
            }
            Some(K::Progress(progress)) => {
                self.progress
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(progress.file_name.clone(), progress.clone());
                rooms.device(&door)
            }
            Some(K::Lifecycle(lifecycle)) => {
                match wire::room_lifecycle::Phase::try_from(lifecycle.phase).ok() {
                    Some(wire::room_lifecycle::Phase::Background) => {
                        ctx.locker_import_forget();
                        if let Some(desk) = ctx.locker_fill() {
                            desk.end_any();
                        }
                        fill_effects = rooms.close_fill();
                        self.backgrounded.store(true, Ordering::Release);
                        self.prepare_due.store(false, Ordering::Release);
                        let shown = rooms.background(&door, || ctx.locker_lock());
                        if ctx.locker_epoch() == epoch {
                            ctx.locker_cancel_check();
                        }
                        super::chat_live::unload_model(&door);
                        shown
                    }
                    Some(wire::room_lifecycle::Phase::Foreground) => {
                        self.update_biometry(&lifecycle.biometry);
                        self.backgrounded.store(false, Ordering::Release);
                        self.prepare_due.store(false, Ordering::Release);
                        super::chat_live::prepare_model(&door);
                        let mut shown = rooms.returned(&door, || ctx.locker_lock());
                        merge_shown(&mut shown, rooms.device(&door));
                        shown.extend(rooms.take_transitions());
                        shown
                    }
                    Some(wire::room_lifecycle::Phase::Idle) => {
                        let mut shown = if !expired && !ctx.locker_unlocked() {
                            rooms.lock_locker(&door)
                        } else {
                            Vec::new()
                        };
                        if fill_closes_in_ms(ctx) == 0 {
                            shown.extend(rooms.redraw_fill(&door));
                        }
                        shown
                    }
                    _ => Vec::new(),
                }
            }
            Some(K::MemberWidgets(_)) | None => {
                return Err(CoreError::InvalidRequest {
                    detail: "a room request names open or send".to_owned(),
                });
            }
        };
        for wall in walls {
            if !shown.iter().any(|current| current.tab == wall.tab) {
                shown.push(wall);
            }
        }
        self.prepare_once(ctx);
        rooms.retire_expired_locker(&door, &mut shown);
        if !rooms.reviews_an_import() {
            ctx.locker_import_forget();
        }
        let mut effects = rooms.take_effects();
        effects.append(&mut fill_effects);
        if effects.iter().any(|effect| {
            effect.kind.as_ref().is_some_and(
                |kind| matches!(kind, wire::shell_effect::Kind::OwnerCheck(check) if check.cancel),
            )
        }) {
            ctx.locker_cancel_check();
        }
        let result = response(ctx, shown, effects);
        rooms.locker_was_open = ctx.locker_locks_in_ms() > 0;
        Ok(result)
    }

    fn fill(
        &self,
        ctx: &dyn RoomCtx,
        request: &wire::LockerFillRequest,
    ) -> Result<wire::LockerFillResponse> {
        use wire::locker_fill_request::Kind as K;
        let Some(kind) = &request.kind else {
            return Err(CoreError::InvalidRequest {
                detail: "a fill request names what it is for".to_owned(),
            });
        };
        let desk = ctx.locker_fill();
        match kind {
            K::Offered(asked) => return Ok(super::fill::offered(desk.as_ref(), asked)),
            K::Browsers(_) => {
                return Ok(wire::LockerFillResponse {
                    browsers: centraid_core::locker_fill::browsers::privileged_list(),
                    ..Default::default()
                });
            }
            _ => {}
        }
        if let K::End(end) = kind
            && let Some(desk) = &desk
        {
            let in_hand = end
                .room
                .strip_prefix(centraid_core::locker_fill::ROOM)
                .is_some_and(|id| desk.view(id).is_some());
            if !in_hand && desk.closes_in_ms() > 0 {
                return Ok(wire::LockerFillResponse::default());
            }
            desk.end_any();
        }
        let cancelled = self
            .rooms
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .close_fill();
        for effect in cancelled {
            ctx.push_effect(effect);
        }
        let started = match (&desk, kind) {
            (_, K::End(_)) => None,
            (None, _) if ctx.opening() => {
                return Err(CoreError::Unavailable {
                    reason: "the vault is still opening".to_owned(),
                });
            }
            (None, _) => None,
            (Some(desk), kind) => desk.start(kind)?,
        };
        Ok(wire::LockerFillResponse {
            room: started
                .map(|id| format!("{}{id}", centraid_core::locker_fill::ROOM))
                .unwrap_or_default(),
            ..Default::default()
        })
    }

    fn changed(&self, ctx: &dyn RoomCtx, tables: &[String]) {
        let door = CtxDoor { ctx, runtime: self };
        let (shown, effects) = {
            let mut rooms = self.rooms.lock().unwrap_or_else(PoisonError::into_inner);
            self.prepare_once(ctx);
            if let Some(shown) = self.transition_vault(ctx, &mut rooms) {
                (shown, rooms.take_effects())
            } else {
                let mut shown = rooms.changed(&door, tables.iter().map(String::as_str));
                rooms.retire_expired_locker(&door, &mut shown);
                (shown, rooms.take_effects())
            }
        };
        for effect in effects {
            ctx.push_effect(effect);
        }
        for each in shown {
            let mut shown = each.wire();
            shown.secure_epoch = ctx.locker_epoch();
            ctx.push(shown);
        }
    }

    fn environment_changed(&self, ctx: &dyn RoomCtx, zone: Option<&str>, clock_changed: bool) {
        let door = CtxDoor { ctx, runtime: self };
        let shown = {
            let mut rooms = self.rooms.lock().unwrap_or_else(PoisonError::into_inner);
            let zone_changed = zone.is_some_and(|name| {
                let mut current = self
                    .time_zone
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                if current.as_deref() == Some(name) {
                    return false;
                }
                *current = Some(name.to_owned());
                true
            });
            if !zone_changed && !clock_changed {
                return;
            }
            let mut shown = rooms.redraw(&door);
            rooms.retire_expired_locker(&door, &mut shown);
            shown
        };
        for each in shown {
            let mut shown = each.wire();
            shown.secure_epoch = ctx.locker_epoch();
            ctx.push(shown);
        }
    }

    fn assist(&self, ctx: &dyn RoomCtx, event: &wire::AssistEvent) {
        let door = CtxDoor { ctx, runtime: self };
        let (shown, effects) = {
            let mut rooms = self.rooms.lock().unwrap_or_else(PoisonError::into_inner);
            let mut shown = rooms.assist(&door, event);
            rooms.retire_expired_locker(&door, &mut shown);
            (shown, rooms.take_effects())
        };
        for effect in effects {
            ctx.push_effect(effect);
        }
        for each in shown {
            let mut shown = each.wire();
            shown.secure_epoch = ctx.locker_epoch();
            ctx.push(shown);
        }
    }
}

fn merge_shown(shown: &mut Vec<super::rooms::Shown>, later: Vec<super::rooms::Shown>) {
    for mut next in later {
        match shown
            .iter_mut()
            .find(|held| held.tab == next.tab && held.instance == next.instance)
        {
            Some(held) => {
                next.movement = held.movement;
                *held = next;
            }
            None => shown.push(next),
        }
    }
}

fn response(
    ctx: &dyn RoomCtx,
    shown: Vec<super::rooms::Shown>,
    effects: Vec<wire::ShellEffect>,
) -> wire::RoomResponse {
    let secure_epoch = ctx.locker_epoch();
    wire::RoomResponse {
        shown: shown
            .iter()
            .map(|entry| {
                let mut shown = entry.wire();
                shown.secure_epoch = secure_epoch;
                shown
            })
            .collect(),
        effects,
        secure_epoch,
        locks_in_ms: [ctx.locker_locks_in_ms(), fill_closes_in_ms(ctx)]
            .into_iter()
            .filter(|left| *left > 0)
            .min()
            .unwrap_or(0),
        member_widgets: None,
    }
}

fn fill_closes_in_ms(ctx: &dyn RoomCtx) -> u64 {
    ctx.locker_fill().map_or(0, |desk| desk.closes_in_ms())
}

#[cfg(test)]
mod inverse_tests {
    use super::*;

    #[test]
    fn a_created_row_uses_the_deletion_inverse_schema_and_the_created_id() {
        let inverse = decl_of("entity.trash").expect("trash is declared");
        let actual = inverse_input(
            inverse,
            &serde_json::json!({ "title": "New note", "body": "words" }),
            &serde_json::json!({ "id": "created-note" }),
        );
        assert_eq!(actual, serde_json::json!({ "ids": ["created-note"] }));
    }

    #[test]
    fn a_reimport_with_no_created_ids_does_not_fall_back_to_forward_targets() {
        let inverse = decl_of("entity.trash").expect("trash is declared");
        let actual = inverse_input(
            inverse,
            &serde_json::json!({ "ids": ["existing-contact"] }),
            &serde_json::json!({ "created_ids": [] }),
        );
        assert_eq!(actual, serde_json::json!({ "ids": [] }));
    }

    #[test]
    fn partial_flag_inverse_uses_only_the_ids_the_forward_write_changed() {
        let inverse = decl_of("flag.clear/starred").expect("unstar is declared");
        let actual = inverse_input(
            inverse,
            &serde_json::json!({ "flag": "starred", "ids": ["already", "new"] }),
            &serde_json::json!({ "changed_ids": ["new"] }),
        );
        assert_eq!(
            actual,
            serde_json::json!({ "flag": "starred", "ids": ["new"] })
        );
    }

    #[test]
    fn recurring_task_inverse_carries_the_exact_successor_receipt() {
        let inverse = decl_of("task.reopen").expect("task reopen is declared");
        let actual = inverse_input(
            inverse,
            &serde_json::json!({ "id": "source-task" }),
            &serde_json::json!({
                "id": "source-task",
                "next_id": "created-successor",
                "next_due": "2026-06-16"
            }),
        );
        assert_eq!(
            actual,
            serde_json::json!({
                "id": "source-task",
                "next_id": "created-successor",
                "next_due": "2026-06-16"
            })
        );
    }

    #[test]
    fn an_account_inverse_uses_the_new_revision_and_only_the_values_replaced() {
        use serde_json::json;

        let edit = decl_of("account.edit").expect("account edit is declared");
        let forward = json!({
            "id":"card", "expected_rev":2, "title":"Visa", "type":"credit_card",
            "opening":"20.00", "opening_on":"2026-11-25", "opening_owed":true
        });
        let output = json!({
            "id":"card", "rev":3, "changed":true,
            "replaced":{"opening":"-12.50", "opening_on":"2026-11-01"}
        });
        assert_eq!(
            inverse_input(edit, &forward, &output),
            json!({
                "id":"card", "expected_rev":3, "opening":"-12.50", "opening_on":"2026-11-01"
            })
        );
        let unchanged = json!({"id":"card", "rev":2, "changed":false});
        assert_eq!(
            inverse_input(edit, &forward, &unchanged),
            json!({"id":"card", "expected_rev":2})
        );

        let currency = decl_of("account.edit/currency").expect("currency change is declared");
        let output = json!({"id":"card", "rev":3, "changed":true, "replaced":{"currency":"JPY"}});
        let mut relabel = forward;
        relabel["currency"] = json!("USD");
        assert_eq!(
            inverse_input(currency, &relabel, &output),
            json!({
                "id":"card", "expected_rev":3, "currency":"JPY"
            })
        );
    }

    #[test]
    fn a_checkpoint_inverse_keeps_the_previous_decimal_or_clears_a_new_balance() {
        use serde_json::json;

        let inverse = decl_of("checkpoint.add").expect("checkpoint is declared");
        let forward = json!({"account_id":"bank", "day":"2026-11-28", "balance":"48.500"});
        for (replaced, balance) in [
            (json!({"balance":"-12.345"}), json!("-12.345")),
            (json!(null), json!(null)),
        ] {
            assert_eq!(
                inverse_input(
                    inverse,
                    &forward,
                    &json!({"written":true, "replaced":replaced})
                ),
                json!({"account_id":"bank", "day":"2026-11-28", "balance":balance})
            );
        }
    }

    #[test]
    fn inverse_self_pair_uses_the_vaults_reported_previous_value() {
        let inverse = decl_of("budget.set").expect("budget set is declared");
        let actual = inverse_input(
            inverse,
            &serde_json::json!({ "category_id": "food", "month": "2026-11", "amount": "9.00" }),
            &serde_json::json!({ "changed": true, "replaced": { "amount": "2.50", "carry": true } }),
        );
        assert_eq!(
            actual,
            serde_json::json!({
                "category_id": "food", "month": "2026-11", "amount": "2.50", "carry": true
            })
        );
    }

    #[test]
    fn a_timed_measurement_undo_trashes_only_its_sample() {
        let forward = decl_of("measurement.add").expect("log is declared");
        let output = serde_json::json!({"id": "sample"});
        let inverse =
            inverse_decl(forward, "measurement.clear", &output).expect("sample trash is declared");
        assert_eq!(inverse.command, "entity.trash");
        assert_eq!(
            inverse_input(
                inverse,
                &serde_json::json!({"metric":"weight_kg","value":75}),
                &output
            ),
            serde_json::json!({"ids":["sample"]})
        );
    }

    #[test]
    fn a_measurement_overwrite_logs_the_previous_value_on_undo() {
        let forward = decl_of("measurement.add").expect("log is declared");
        let output = serde_json::json!({
            "day": "2026-11-28", "metric": "steps", "value": 9000, "replaced": 7200
        });
        let inverse = inverse_decl(forward, "measurement.clear", &output)
            .expect("measurement restore is declared");
        assert_eq!(inverse.command, "measurement.add");
        assert_eq!(
            inverse_input(inverse, &serde_json::json!({ "value": 9000 }), &output),
            serde_json::json!({
                "day": "2026-11-28", "metric": "steps", "value": 7200
            })
        );
    }

    #[test]
    fn a_new_measurement_undo_clears_only_its_new_value() {
        let forward = decl_of("measurement.add").expect("log is declared");
        let output = serde_json::json!({
            "day": "2026-11-28", "metric": "steps", "value": 9000, "replaced": null
        });
        let inverse = inverse_decl(forward, "measurement.clear", &output)
            .expect("measurement clear is declared");
        assert_eq!(inverse.command, "measurement.clear");
        assert_eq!(
            inverse_input(inverse, &serde_json::json!({ "value": 9000 }), &output),
            serde_json::json!({ "day": "2026-11-28", "metric": "steps" })
        );
    }

    #[test]
    fn self_pair_receipts_keep_null_absence_and_expected_current_guards() {
        let (measurements, budgets, checkpoints) = restore_many_receipts(&serde_json::json!({
            "measurement_undo": {
                "person_id":"self", "day":"2026-11-28", "metric":"steps",
                "expected_current":{"value":9000.0,"manual_value":9000.0,"stated_value":null,"origin_id":null}, "restore":null
            },
            "budget_undo": {
                "category_id":"food", "month":"2026-11", "expected_current":{
                    "amount":"9.00", "carry":false
                }, "restore":null
            },
            "checkpoint_undo": {
                "account_id":"checking", "day":"2026-11-28",
                "expected_balance":"100.00", "restore_balance":null
            }
        }));
        assert_eq!(measurements.len(), 1);
        assert_eq!(measurements[0]["expected_current"]["value"], 9000.0);
        assert!(measurements[0]["restore"].is_null());
        assert_eq!(budgets.len(), 1);
        assert!(budgets[0]["restore"].is_null());
        assert_eq!(checkpoints.len(), 1);
        assert_eq!(checkpoints[0]["expected_balance"], "100.00");
        assert!(checkpoints[0]["restore_balance"].is_null());
    }
}
