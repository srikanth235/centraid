//! Passwords from another app's file. The file is read once and its text dropped; what it holds
//! waits in the open Locker session, beside the key, until the member adds it, leaves the page or
//! Locker locks.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::{Arc, OnceLock};

use centraid_vault::commands::locker;
use centraid_vault::commands::locker_portable::{
    ImportRefusal, ImportWarning, ImportedField, ImportedItem, ImportedValue, MAX_IMPORT_BYTES,
    ParsedImport, parse_import, site_of,
};
use centraid_vault::custody::locker_key::{HeldField, HeldItem, decrypt_under_locker_key};
use zeroize::Zeroizing;

use crate::error::{CoreError, Result};
use crate::handle::HandleState;
use crate::rooms::RoomCtx;

pub struct StagedImport {
    items: Vec<ImportedItem>,
    is_csv: bool,
    preview: Arc<ImportPreview>,
}

/// What the member is told before anything is written. Never a secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportPreview {
    pub label: String,
    pub items: Vec<ImportRow>,
    pub already: usize,
    pub repeated: usize,
    pub warnings: Vec<ImportWarning>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportRow {
    pub item_type: String,
    pub title: String,
    pub username: String,
}

/// Read the file at `path`, which is this app's own temporary copy: it is deleted before a byte of
/// it is looked at, whatever comes of the reading.
///
/// # Errors
/// Locker is locked, or the file is not one of the exports it reads.
pub(crate) fn read(state: &HandleState, path: &Path, name: &str) -> Result<()> {
    let file = File::open(path);
    let _ = std::fs::remove_file(path);
    let (key, key_id, epoch) = open_session(state)?;
    let bytes = bytes_of(file)?;
    let parsed = parse_import(&bytes, Some(name)).map_err(refused)?;
    drop(bytes);
    let held = state.with_vault(|vault| vault.locker_held_items().map_err(CoreError::from))?;
    let staged = sort_out(parsed, &held, &|field: &HeldField| {
        let ciphertext = field.cell.ciphertext.as_deref()?;
        let cell_key = field.cell.key_id.as_deref()?;
        if cell_key != key_id {
            return None;
        }
        decrypt_under_locker_key(key.as_bytes(), cell_key, &field.id, ciphertext)
            .ok()
            .map(Zeroizing::new)
    });
    let mut session = state
        .locker_session
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match session.as_mut().filter(|open| open.epoch == epoch) {
        Some(open) => {
            open.import = Some(Arc::new(staged));
            Ok(())
        }
        None => Err(locked()),
    }
}

/// What waits to be added, with every secret sealed for the item it goes to: the input of
/// `locker.import`.
///
/// # Errors
/// Locker is locked, or nothing waits.
pub(crate) fn sealed(state: &HandleState) -> Result<serde_json::Value> {
    let (_, _, epoch) = open_session(state)?;
    let staged = staged(state).ok_or_else(|| CoreError::Refused {
        sentence: crate::words::import_gone().to_owned(),
    })?;
    let mut items = Vec::with_capacity(staged.items.len());
    for item in &staged.items {
        items.push(sealed_item(state, item)?);
    }
    if RoomCtx::locker_epoch(state) != epoch {
        return Err(locked());
    }
    let mut input = serde_json::json!({ "items": items });
    if staged.is_csv {
        input["arrived_via"] = serde_json::json!("csv");
        input["arrived_label"] = serde_json::json!(staged.preview.label);
    }
    Ok(input)
}

pub(crate) fn preview(state: &HandleState) -> Option<Arc<ImportPreview>> {
    staged(state).map(|staged| Arc::clone(&staged.preview))
}

pub(crate) fn forget(state: &HandleState) {
    if let Some(open) = state
        .locker_session
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_mut()
    {
        open.import = None;
    }
}

fn staged(state: &HandleState) -> Option<Arc<StagedImport>> {
    state
        .locker_session
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()?
        .import
        .clone()
}

pub(crate) fn open_session(
    state: &HandleState,
) -> Result<(centraid_identity::LockerKey, String, u64)> {
    if !state.locker_session_live(true) {
        return Err(locked());
    }
    let session = state
        .locker_session
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let open = session.as_ref().ok_or_else(locked)?;
    Ok((open.key.clone(), open.key_id.clone(), open.epoch))
}

pub(crate) fn locked() -> CoreError {
    CoreError::Refused {
        sentence: crate::words::locker_locked().to_owned(),
    }
}

fn refused(refusal: ImportRefusal) -> CoreError {
    CoreError::Refused {
        sentence: refusal.to_string(),
    }
}

fn bytes_of(file: std::io::Result<File>) -> Result<Zeroizing<Vec<u8>>> {
    held_whole(file, MAX_IMPORT_BYTES).map_err(|unread| {
        refused(match unread {
            Unread::TooLarge => ImportRefusal::TooLarge,
            Unread::Io(error) => ImportRefusal::Io(error),
        })
    })
}

pub(crate) enum Unread {
    TooLarge,
    Io(String),
}

/// A file's bytes in one buffer that is taken once and wiped after use.
pub(crate) fn held_whole(
    file: std::io::Result<File>,
    most: usize,
) -> std::result::Result<Zeroizing<Vec<u8>>, Unread> {
    let unread = |error: std::io::Error| Unread::Io(error.to_string());
    let mut file = file.map_err(unread)?;
    let known = file.metadata().map_err(unread)?;
    if !known.is_file() {
        return Err(Unread::Io("not a file".to_owned()));
    }
    let size = usize::try_from(known.len()).unwrap_or(usize::MAX);
    if size > most {
        return Err(Unread::TooLarge);
    }
    let mut bytes = Zeroizing::new(vec![0; size]);
    let mut at = 0;
    while at < size {
        match file.read(&mut bytes[at..]).map_err(unread)? {
            0 => break,
            read => at += read,
        }
    }
    bytes.truncate(at);
    Ok(bytes)
}

/// One thing an item holds, as it is compared: which field, and the value for a plain one.
fn field_name(key: Option<&str>, label: &str, kind: &str) -> String {
    key.map_or_else(
        || format!("{kind}\u{0}{}", label.trim().to_lowercase()),
        str::to_owned,
    )
}

fn plain_mark(name: &str, kind: &str, value: &str) -> String {
    let value = value.trim();
    let value = if kind == "url" {
        site_of(value)
    } else {
        value.to_owned()
    };
    format!("{name}\u{0}{value}")
}

fn title_mark(item_type: &str, title: &str) -> String {
    format!("\u{0}{item_type}\u{0}{}", title.trim().to_lowercase())
}

fn secret_value(kind: &str, value: &str) -> Zeroizing<String> {
    if kind == "otp" {
        Zeroizing::new(
            value
                .chars()
                .filter(|letter| !letter.is_whitespace() && !matches!(letter, '=' | '-'))
                .map(|letter| letter.to_ascii_uppercase())
                .collect(),
        )
    } else {
        Zeroizing::new(value.to_owned())
    }
}

type Secrets = Vec<(String, Zeroizing<String>)>;

/// An item to compare with. The vault's are opened once, when the plain values already agree.
struct Known<'a> {
    marks: HashSet<String>,
    held: &'a [HeldField],
    secrets: OnceLock<Secrets>,
}

fn learn<'a>(
    known: &mut Vec<Known<'a>>,
    places: &mut HashMap<String, Vec<usize>>,
    item: Known<'a>,
) {
    for mark in &item.marks {
        places.entry(mark.clone()).or_default().push(known.len());
    }
    known.push(item);
}

/// Which of the file's items are new. An item is already here when one of ours holds everything it
/// holds: a login with an address is known by its site, anything else by its title.
fn sort_out(
    parsed: ParsedImport,
    held: &[HeldItem],
    open: &dyn Fn(&HeldField) -> Option<Zeroizing<String>>,
) -> StagedImport {
    let mut known: Vec<Known<'_>> = Vec::with_capacity(held.len());
    let mut places: HashMap<String, Vec<usize>> = HashMap::new();
    for item in held {
        let mut marks: HashSet<String> = item
            .fields
            .iter()
            .filter_map(|field| {
                let name = field_name(field.field_key.as_deref(), &field.label, &field.kind);
                Some(plain_mark(&name, &field.kind, field.text.as_deref()?))
            })
            .collect();
        marks.insert(title_mark(&item.item_type, &item.title));
        learn(
            &mut known,
            &mut places,
            Known {
                marks,
                held: &item.fields,
                secrets: OnceLock::new(),
            },
        );
    }
    let ours = known.len();
    let (mut already, mut repeated) = (0, 0);
    let mut kept = Vec::with_capacity(parsed.items.len());
    for item in parsed.items {
        let (marks, secrets) = marks_of(&item);
        let fewest = marks
            .iter()
            .map(|mark| places.get(mark).map_or(&[][..], Vec::as_slice))
            .min_by_key(|places| places.len())
            .unwrap_or_default();
        let same = fewest.iter().copied().find(|at| {
            let candidate = &known[*at];
            marks.iter().all(|mark| candidate.marks.contains(mark))
                && holds(candidate, &secrets, open)
        });
        match same {
            Some(at) if at < ours => already += 1,
            Some(_) => repeated += 1,
            None => {
                let mut marks = marks;
                marks.insert(title_mark(&item.item_type, &item.title));
                learn(
                    &mut known,
                    &mut places,
                    Known {
                        marks,
                        held: &[],
                        secrets: OnceLock::from(secrets),
                    },
                );
                kept.push(item);
            }
        }
    }
    let rows = kept.iter().map(row_of).collect();
    StagedImport {
        is_csv: parsed.format.is_csv(),
        preview: Arc::new(ImportPreview {
            label: parsed.arrived_label,
            items: rows,
            already,
            repeated,
            warnings: parsed.warnings,
        }),
        items: kept,
    }
}

fn holds(
    known: &Known<'_>,
    secrets: &Secrets,
    open: &dyn Fn(&HeldField) -> Option<Zeroizing<String>>,
) -> bool {
    if secrets.is_empty() {
        return true;
    }
    let ours = known.secrets.get_or_init(|| {
        known
            .held
            .iter()
            .filter_map(|field| {
                let value = open(field)?;
                let name = field_name(field.field_key.as_deref(), &field.label, &field.kind);
                Some((name, secret_value(&field.kind, &value)))
            })
            .collect()
    });
    secrets.iter().all(|secret| ours.contains(secret))
}

fn marks_of(item: &ImportedItem) -> (HashSet<String>, Secrets) {
    let mut marks = HashSet::new();
    let mut secrets = Secrets::new();
    let mut has_site = false;
    for field in &item.fields {
        let name = name_of(item, field);
        match &field.value {
            ImportedValue::Plain(value) => {
                has_site |= field.kind == "url";
                marks.insert(plain_mark(&name, &field.kind, value));
            }
            ImportedValue::Secret(value) => {
                secrets.push((name, secret_value(&field.kind, value)));
            }
        }
    }
    if !(has_site && item.item_type == "login") {
        marks.insert(title_mark(&item.item_type, &item.title));
    }
    (marks, secrets)
}

fn name_of(item: &ImportedItem, field: &ImportedField) -> String {
    let built_in = field
        .field_key
        .as_deref()
        .filter(|key| locker::built_in(&item.item_type, key).is_some());
    field_name(
        built_in,
        field.label.as_deref().unwrap_or_default(),
        &field.kind,
    )
}

fn row_of(item: &ImportedItem) -> ImportRow {
    let username = item
        .fields
        .iter()
        .find_map(|field| match (&field.field_key, &field.value) {
            (Some(key), ImportedValue::Plain(value)) if key == "username" => Some(value.clone()),
            _ => None,
        })
        .unwrap_or_default();
    ImportRow {
        item_type: item.item_type.clone(),
        title: item.title.clone(),
        username,
    }
}

fn sealed_item(state: &HandleState, item: &ImportedItem) -> Result<serde_json::Value> {
    let mint = || state.with_vault(|vault| Ok(vault.ids().next()));
    let id = mint()?;
    let single = |key: Option<&str>| {
        key.and_then(|key| locker::built_in(&item.item_type, key))
            .is_some_and(|spec| spec.single)
    };
    let mut fields = Vec::with_capacity(item.fields.len());
    for field in &item.fields {
        let mut sent = serde_json::json!({ "kind": field.kind });
        if let Some(key) = &field.field_key {
            sent["field_key"] = serde_json::json!(key);
        }
        if let Some(label) = &field.label {
            sent["label"] = serde_json::json!(label);
        }
        if let Some(mode) = &field.match_mode {
            sent["match_mode"] = serde_json::json!(mode);
        }
        let derived = field
            .field_key
            .as_deref()
            .filter(|key| single(Some(key)))
            .map(|key| locker::field_id_of(&id, key));
        match &field.value {
            ImportedValue::Plain(value) => {
                sent["value"] = serde_json::json!(value);
                if let Some(derived) = derived {
                    sent["field_id"] = serde_json::json!(derived);
                }
            }
            ImportedValue::Secret(secret) => {
                if secret.is_empty() {
                    continue;
                }
                let field_id = derived.map_or_else(mint, Ok)?;
                let (ciphertext, key_id) = RoomCtx::locker_seal_field(state, &field_id, secret)?;
                sent["field_id"] = serde_json::json!(field_id);
                sent["value"] = serde_json::json!(ciphertext);
                sent["key_id"] = serde_json::json!(key_id);
            }
        }
        fields.push(sent);
    }
    let mut sent = serde_json::json!({
        "item_id": id,
        "type": item.item_type,
        "title": item.title,
        "reprompt": item.reprompt,
        "starred": item.favorite,
        "fields": fields,
    });
    if locker::built_in(&item.item_type, "password").is_some() {
        let password = locker::field_id_of(&id, "password");
        let mut history = Vec::with_capacity(item.password_history.len());
        for earlier in item
            .password_history
            .iter()
            .filter(|earlier| !earlier.value.is_empty())
        {
            let (ciphertext, key_id) =
                RoomCtx::locker_seal_field(state, &password, &earlier.value)?;
            let mut entry = serde_json::json!({ "value": ciphertext, "key_id": key_id });
            if let Some(at) = &earlier.last_used_at {
                entry["last_used_at"] = serde_json::json!(at);
            }
            history.push(entry);
        }
        if !history.is_empty() {
            sent["password_history"] = serde_json::json!(history);
        }
    }
    Ok(sent)
}
