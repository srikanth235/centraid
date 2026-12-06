use std::io::BufRead;
use std::sync::atomic::{AtomicU64, Ordering};

use centraid_vault::commands::CommandStatus;
use centraid_vault::commands::locker;
use centraid_vault::commands::locker_portable::{
    ImportFormat, ImportWarning, ImportedValue, parse_import_reader,
};

use crate::error::{CoreError, Result};
use crate::handle::Handle;
use crate::rooms::RoomCtx;

static IMPORT_BATCH_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailedImportItem {
    pub index: usize,
    pub title: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportSummary {
    pub format: ImportFormat,
    pub arrived_label: String,
    pub imported: usize,
    pub imported_item_ids: Vec<String>,
    pub failed_items: Vec<FailedImportItem>,
    pub warnings: Vec<ImportWarning>,
}

/// Parses and seals a Locker import from bytes into the vault using the active unlocked session.
///
/// # Errors
/// Returns [`CoreError`] if Locker is locked, locks mid-import, or the payload is refused.
pub fn import_bytes(
    handle: &Handle,
    bytes: &[u8],
    file_name: Option<&str>,
) -> Result<ImportSummary> {
    import_reader(handle, std::io::Cursor::new(bytes), file_name)
}

/// Streams, parses, and seals a Locker import from a buffered reader using the active unlocked session.
///
/// # Errors
/// Returns [`CoreError`] if Locker is locked, locks mid-import, or the stream is refused.
#[allow(clippy::too_many_lines)]
pub fn import_reader<R: BufRead>(
    handle: &Handle,
    reader: R,
    file_name: Option<&str>,
) -> Result<ImportSummary> {
    if !RoomCtx::locker_unlocked(&**handle) {
        return Err(CoreError::InvalidRequest {
            detail: "Locker is locked".to_owned(),
        });
    }
    let epoch = RoomCtx::locker_epoch(&**handle);

    let parsed =
        parse_import_reader(reader, file_name).map_err(|refusal| CoreError::InvalidRequest {
            detail: refusal.to_string(),
        })?;

    ensure_same_session(handle, epoch)?;

    let batch_id = IMPORT_BATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut imported = 0_usize;
    let mut imported_item_ids = Vec::with_capacity(parsed.items.len());
    let mut failed_items = Vec::new();
    let mut warnings = parsed.warnings;

    for (idx, item) in parsed.items.into_iter().enumerate() {
        ensure_same_session(handle, epoch)?;

        let custom_sealed_count = item
            .fields
            .iter()
            .filter(|f| {
                let is_single_builtin = f
                    .field_key
                    .as_deref()
                    .and_then(|key| locker::built_in(&item.item_type, key))
                    .is_some_and(|spec| spec.single);
                !is_single_builtin && locker::is_sealed_kind(&f.kind)
            })
            .count();

        let (item_id, mut custom_field_ids) = handle.with_vault(|vault| {
            let ids = vault.ids();
            let item_id = ids.next();
            let mut custom_ids = Vec::with_capacity(custom_sealed_count);
            for _ in 0..custom_sealed_count {
                custom_ids.push(ids.next());
            }
            Ok((item_id, custom_ids))
        })?;
        custom_field_ids.reverse();

        let mut fields_json = Vec::with_capacity(item.fields.len());
        for field in item.fields {
            let is_single_builtin = field
                .field_key
                .as_deref()
                .and_then(|key| locker::built_in(&item.item_type, key))
                .is_some_and(|spec| spec.single);

            let field_id = if is_single_builtin {
                field
                    .field_key
                    .as_deref()
                    .map(|key| locker::field_id_of(&item_id, key))
            } else if locker::is_sealed_kind(&field.kind) {
                custom_field_ids.pop()
            } else {
                None
            };

            match field.value {
                ImportedValue::Secret(secret) => {
                    if secret.is_empty() {
                        continue;
                    }
                    let fid = field_id.ok_or_else(|| CoreError::Invariant {
                        context: "sealed imported field is missing a bound id".to_owned(),
                    })?;
                    let (ciphertext, key_id) =
                        RoomCtx::locker_seal_field(&**handle, &fid, &secret)?;
                    let mut obj = serde_json::json!({
                        "field_id": fid,
                        "kind": field.kind,
                        "value": ciphertext,
                        "key_id": key_id,
                    });
                    if let Some(key) = field.field_key {
                        obj["field_key"] = serde_json::Value::String(key);
                    }
                    if let Some(label) = field.label {
                        obj["label"] = serde_json::Value::String(label);
                    }
                    fields_json.push(obj);
                }
                ImportedValue::Plain(text) => {
                    let mut obj = serde_json::json!({
                        "kind": field.kind,
                        "value": text,
                    });
                    if let Some(fid) = field_id {
                        obj["field_id"] = serde_json::Value::String(fid);
                    }
                    if let Some(key) = field.field_key {
                        obj["field_key"] = serde_json::Value::String(key);
                    }
                    if let Some(label) = field.label {
                        obj["label"] = serde_json::Value::String(label);
                    }
                    if let Some(mode) = field.match_mode {
                        obj["match_mode"] = serde_json::Value::String(mode);
                    }
                    fields_json.push(obj);
                }
            }
        }

        let mut password_history_json = Vec::new();
        if !item.password_history.is_empty()
            && locker::built_in(&item.item_type, "password").is_some()
        {
            let pwd_field_id = locker::field_id_of(&item_id, "password");
            for hist in item.password_history {
                if hist.value.is_empty() {
                    continue;
                }
                let (ciphertext, key_id) =
                    RoomCtx::locker_seal_field(&**handle, &pwd_field_id, &hist.value)?;
                let mut obj = serde_json::json!({
                    "value": ciphertext,
                    "key_id": key_id,
                });
                if let Some(ts) = hist.last_used_at {
                    obj["last_used_at"] = serde_json::Value::String(ts);
                }
                password_history_json.push(obj);
            }
        }

        ensure_same_session(handle, epoch)?;

        let mut input = serde_json::json!({
            "item_id": item_id,
            "type": item.item_type,
            "title": item.title,
            "reprompt": item.reprompt,
            "fields": fields_json,
        });
        if !password_history_json.is_empty() {
            input["password_history"] = serde_json::Value::Array(password_history_json);
        }
        if parsed.format.is_csv() {
            input["arrived_via"] = serde_json::Value::String("csv".to_owned());
            input["arrived_label"] = serde_json::Value::String(parsed.arrived_label.clone());
        }

        let invoke_key = format!("locker-import-{batch_id}-{idx}");
        let outcome = handle.command("locker.add_item", &input, &invoke_key)?;
        if outcome.status == CommandStatus::Executed {
            imported += 1;
            imported_item_ids.push(item_id.clone());
            if item.favorite {
                let star_key = format!("locker-import-star-{batch_id}-{idx}");
                let star_outcome = handle.command(
                    "flag.set",
                    &serde_json::json!({ "id": item_id, "flag": "starred" }),
                    &star_key,
                )?;
                if star_outcome.status != CommandStatus::Executed {
                    warnings.push(ImportWarning {
                        item_index: idx,
                        title: item.title,
                        reason: star_outcome
                            .reason
                            .unwrap_or_else(|| "could not star imported item".to_owned()),
                    });
                }
            }
        } else {
            failed_items.push(FailedImportItem {
                index: idx,
                title: item.title,
                reason: outcome
                    .reason
                    .unwrap_or_else(|| "could not save imported item".to_owned()),
            });
        }
    }

    Ok(ImportSummary {
        format: parsed.format,
        arrived_label: parsed.arrived_label,
        imported,
        imported_item_ids,
        failed_items,
        warnings,
    })
}

fn ensure_same_session(handle: &Handle, epoch: u64) -> Result<()> {
    if RoomCtx::locker_epoch(&**handle) != epoch || !RoomCtx::locker_unlocked(&**handle) {
        return Err(CoreError::InvalidRequest {
            detail: "Locker is locked".to_owned(),
        });
    }
    Ok(())
}
