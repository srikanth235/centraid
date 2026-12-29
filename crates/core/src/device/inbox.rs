//! THE SHARE-IN INBOX (app-plane §10, D2, N8). The share extension and the Android receiver write
//! files only; they never open the vault. The app files each item on the next open through the
//! mapping below. A partly imported file stays in its folder without being filed again.
//!
//! | Inbox item | Becomes | `arrived_via` |
//! |---|---|---|
//! | `text`, `url` | a note (`note.import`, one Markdown file) | `share` |
//! | An image or video | a photo (`photo.add`) | `share` |
//! | A PDF or any other file | a document (`document.add`) | `share` |
//! | `.vcf` | people (`person.import_vcf`) | `vcard` |
//! | `.csv` that names people's columns | people (`person.import_csv`) | `csv` |
//! | `.ics` | events (`event.import_ics`) | `ics` |
//! | `.csv` of anything else | kept in the inbox: Money's column mapping needs its account and column layout | |
//!
//! A pending delivery reserves its destination before filing. The vault records its action key
//! in the same commit as the imported data. If the app stops before updating `drained.json`,
//! the same vault can finish cleanup without repeating the import.

use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Value, json};

const MANIFEST: &str = "manifest.json";
const PAYLOAD: &str = "payload";
const RECIPIENT: &str = "recipient";
const PARTIAL: &str = "partial";
const LEDGER: &str = "drained.json";
const LEDGER_MOST: usize = 500;
const TITLE_MOST: usize = 80;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Type {
    File,
    Text,
    Url,
}

/// `manifest.json`, version 1.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Manifest {
    pub v: u32,
    #[serde(rename = "type")]
    pub kind: Type,
    #[serde(default)]
    pub uti_or_mime: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub from_app: String,
    #[serde(default)]
    pub received_at: i64,
}

#[derive(Debug, Clone)]
pub struct Item {
    pub uuid: String,
    pub dir: PathBuf,
    pub manifest: Manifest,
}

/// Where an item goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Note,
    Photo,
    Document,
    Vcard,
    CsvPeople,
    Ics,
    /// Left in the inbox, and why.
    Later(&'static str),
}

/// What became of one item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fate {
    Filed(Route),
    /// Already drained: its folder is deleted.
    Already,
    Kept(&'static str),
    /// The original stays available, but the readable entries have been committed.
    Partial(&'static str),
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Report {
    pub items: Vec<(String, Fate)>,
    pub notice: String,
}

impl Report {
    #[must_use]
    pub fn filed(&self) -> usize {
        self.items
            .iter()
            .filter(|(_, fate)| matches!(fate, Fate::Filed(_)))
            .count()
    }

    #[must_use]
    pub fn kept(&self) -> usize {
        self.items
            .iter()
            .filter(|(_, fate)| matches!(fate, Fate::Kept(_) | Fate::Partial(_)))
            .count()
    }
}

#[derive(Clone, Copy)]
pub enum Completion {
    Complete,
    Partial,
}

/// What filing needs of the core.
pub trait Filer {
    fn recipient(&self) -> (String, i64);

    /// Run one vault command, once under `invoke_key`.
    ///
    /// # Errors
    /// The command's refusal in words.
    fn command(&self, name: &str, input: &Value, invoke_key: &str) -> Result<Completion, String>;

    /// Stage `path`'s bytes and answer their content hash and measured size.
    ///
    /// # Errors
    /// The stage door's refusal in words.
    fn stage(&self, path: &Path, media_type: &str) -> Result<(String, u64), String>;

    /// Whether an entity with `id` exists, trashed or not.
    ///
    /// # Errors
    /// The read's failure.
    fn exists(&self, id: &str) -> Result<bool, String>;
}

/// Only a completed, supported manifest publishes an item to the drain.
pub fn list(inbox: &Path) -> std::io::Result<Vec<Item>> {
    let read = match std::fs::read_dir(inbox) {
        Ok(read) => read,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut items = Vec::new();
    for entry in read {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let Ok(uuid) = entry.file_name().into_string() else {
            continue;
        };
        let dir = entry.path();
        let raw = match std::fs::read(dir.join(MANIFEST)) {
            Ok(raw) => raw,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        if let Ok(manifest) = serde_json::from_slice::<Manifest>(&raw)
            && manifest.v == 1
        {
            items.push(Item {
                uuid,
                dir,
                manifest,
            });
        }
    }
    items.sort_by(|a, b| (a.manifest.received_at, &a.uuid).cmp(&(b.manifest.received_at, &b.uuid)));
    Ok(items)
}

fn extension(name: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default()
}

/// The route an item takes. `head` is the first bytes of its payload, for a CSV's header.
#[must_use]
pub fn route(manifest: &Manifest, head: &[u8]) -> Route {
    if manifest.kind != Type::File {
        return Route::Note;
    }
    let ext = extension(&manifest.name);
    let mime = manifest.uti_or_mime.to_ascii_lowercase();
    if ext == "vcf" || mime.contains("vcard") {
        return Route::Vcard;
    }
    if ext == "ics" || mime.contains("calendar") {
        return Route::Ics;
    }
    if ext == "csv" || mime.contains("csv") || mime.contains("comma-separated") {
        let header_text = String::from_utf8_lossy(head);
        let header = header_text.lines().next().unwrap_or_default();
        let columns: Vec<String> = header
            .split([',', ';', '\t'])
            .map(|column| column.trim().trim_matches('"').trim().to_ascii_lowercase())
            .collect();
        let has = |column: &str| columns.iter().any(|cell| cell == column);
        let sensitive_export =
            has("password") || has("amount") || has("balance") || (has("url") && has("username"));
        let names_people =
            ["name", "email", "phone"].iter().any(|column| has(column)) && !sensitive_export;
        return if names_people {
            Route::CsvPeople
        } else {
            Route::Later(crate::words::share_in_needs_mapping())
        };
    }
    if mime.starts_with("image/")
        || mime.starts_with("video/")
        || mime.contains("public.image")
        || mime.contains("public.movie")
        || matches!(
            ext.as_str(),
            "jpg" | "jpeg" | "png" | "gif" | "webp" | "heic" | "mov" | "mp4"
        )
    {
        return Route::Photo;
    }
    Route::Document
}

fn media_type(manifest: &Manifest) -> String {
    let mime = manifest.uti_or_mime.to_ascii_lowercase();
    if mime.contains('/') && !mime.starts_with("public.") {
        return mime;
    }
    match extension(&manifest.name).as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" => "image/heic",
        "mov" => "video/quicktime",
        "mp4" => "video/mp4",
        "pdf" => "application/pdf",
        "txt" => "text/plain",
        _ => "application/octet-stream",
    }
    .to_owned()
}

fn label(manifest: &Manifest, from: &str) -> String {
    let name = manifest.name.trim();
    if name.is_empty() {
        from.to_owned()
    } else {
        name.to_owned()
    }
}

fn title_of(text: &str, name: &str) -> String {
    let first = text
        .lines()
        .map(|line| line.trim().trim_start_matches('#').trim())
        .find(|line| !line.is_empty())
        .unwrap_or(name);
    let cut: String = first.chars().take(TITLE_MOST).collect();
    if cut.is_empty() {
        crate::words::share_in_title_shared().to_owned()
    } else {
        cut
    }
}

fn is_minted_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(at, byte)| match at {
            8 | 13 | 18 | 23 => *byte == b'-',
            14 => *byte == b'7',
            19 => matches!(byte, b'8'..=b'b'),
            _ => matches!(byte, b'0'..=b'9' | b'a'..=b'f'),
        })
}

#[derive(Deserialize)]
struct Ledger {
    v: u32,
    uuids: Vec<String>,
}

fn drained(inbox: &Path) -> Result<Vec<String>, String> {
    let bytes = match std::fs::read(inbox.join(LEDGER)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.to_string()),
    };
    let ledger: Ledger = serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
    if ledger.v != 1 {
        return Err("unsupported share inbox ledger version".to_owned());
    }
    Ok(ledger.uuids)
}

const MAX_TEXT_PAYLOAD_BYTES: u64 = 16 * 1024 * 1024;
static LEDGER_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
static NEXT_LEDGER_TMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn read_text_payload(path: &Path) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if meta.len() > MAX_TEXT_PAYLOAD_BYTES {
        return Err(format!(
            "shared text file exceeds {} bytes",
            MAX_TEXT_PAYLOAD_BYTES
        ));
    }
    std::fs::read_to_string(path).map_err(|e| e.to_string())
}

fn remember(inbox: &Path, uuid: &str) -> Result<(), String> {
    let _guard = LEDGER_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut seen = drained(inbox)?;
    if !seen.iter().any(|id| id == uuid) {
        seen.push(uuid.to_owned());
    }
    let from = seen.len().saturating_sub(LEDGER_MOST);
    let record = json!({ "v": 1, "uuids": &seen[from..] });
    let file = inbox.join(LEDGER);
    let seq = NEXT_LEDGER_TMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp = inbox.join(format!(".{LEDGER}-{}-{seq}.tmp", std::process::id()));
    let mut out = std::fs::File::create(&temp).map_err(|e| e.to_string())?;
    if let Err(error) = std::io::Write::write_all(&mut out, record.to_string().as_bytes())
        .and_then(|()| out.sync_all())
    {
        drop(out);
        let _ = std::fs::remove_file(&temp);
        return Err(error.to_string());
    }
    drop(out);
    if let Err(error) = std::fs::rename(&temp, &file) {
        let _ = std::fs::remove_file(&temp);
        return Err(error.to_string());
    }
    #[cfg(unix)]
    if let Ok(dir) = std::fs::File::open(inbox) {
        let _ = dir.sync_all();
    }
    Ok(())
}

fn completion(result: &Value) -> Option<Completion> {
    let count = |field: &str| result[field].as_u64().unwrap_or_default();
    if count("ignored") > 0 || result["cards"].as_u64() == Some(0) {
        return None;
    }
    let present = result["skip_reasons"].as_array().map_or(0, |skips| {
        skips
            .iter()
            .filter(|skip| skip["reason"] == "already_imported")
            .count() as u64
    });
    if count("skipped") > present && count("imported") == 0 && present == 0 {
        return None;
    }
    if count("unreadable") > 0 || count("truncated") > 0 || count("skipped") > present {
        return Some(Completion::Partial);
    }
    Some(Completion::Complete)
}

fn partial_digest(asked: &str) -> String {
    blake3::hash(format!("partial:{asked}").as_bytes())
        .to_hex()
        .to_string()
}

pub(crate) fn receipt(result: &Value, asked: &str) -> Option<String> {
    completion(result).map(|done| match done {
        Completion::Complete => asked.to_owned(),
        Completion::Partial => partial_digest(asked),
    })
}

fn partial(manifest: &Manifest) -> Fate {
    // Only calendars and contacts can be partly imported. We need no further payload access.
    if route(manifest, &[]) == Route::Ics {
        Fate::Partial(crate::words::share_in_events_partial())
    } else {
        Fate::Partial(crate::words::share_in_people_partial())
    }
}

enum Reservation {
    New,
    Retry,
    Partial,
    Elsewhere,
}

fn read_recipient(path: &Path) -> std::io::Result<(String, i64)> {
    use std::io::Read;
    let mut saved = String::new();
    std::fs::File::open(path)?
        .take(128)
        .read_to_string(&mut saved)?;
    let (owner, start) = saved
        .trim_end()
        .split_once(' ')
        .ok_or(std::io::ErrorKind::InvalidData)?;
    let start = start.parse().map_err(|_| std::io::ErrorKind::InvalidData)?;
    Ok((owner.to_owned(), start))
}

fn reservation(item: &Item, owner: &str, now: i64) -> std::io::Result<Reservation> {
    for marker in [PARTIAL, RECIPIENT] {
        let (vault, start) = match read_recipient(&item.dir.join(marker)) {
            Ok(saved) => saved,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        if vault != owner {
            return Ok(Reservation::Elsewhere);
        }
        if marker == PARTIAL {
            return Ok(Reservation::Partial);
        }
        if (0..centraid_vault::action_key::KEEP_DAYS * 86_400_000)
            .contains(&now.saturating_sub(start))
        {
            return Ok(Reservation::Retry);
        }
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    Ok(Reservation::New)
}

fn reserve(item: &Item, owner: &str, now: i64) -> std::io::Result<()> {
    use std::io::Write;
    let mut file = std::fs::File::create_new(item.dir.join(RECIPIENT))?;
    writeln!(file, "{owner} {now}")?;
    file.sync_all()?;
    #[cfg(unix)]
    std::fs::File::open(&item.dir)?.sync_all()?;
    Ok(())
}

fn file_item(item: &Item, route: Route, filer: &dyn Filer) -> Result<Completion, String> {
    let payload = item.dir.join(PAYLOAD);
    let manifest = &item.manifest;
    let key = format!("share-in:{}", item.uuid);
    let named = label(manifest, &item.uuid);
    match route {
        Route::Note => {
            let raw = read_text_payload(&payload)?;
            let body = raw.trim();
            let title = title_of(body, crate::words::share_in_title_shared());
            let text = format!("---\ntitle: {}\n---\n{body}", json!(title));
            filer.command(
                "note.import",
                &json!({
                    "files": [{ "path": format!("share-{}.md", item.uuid), "text": text }],
                    "arrived_via": "share",
                    "arrived_label": if manifest.from_app.is_empty() { named } else { manifest.from_app.clone() },
                }),
                &key,
            )
        }
        Route::Photo | Route::Document => {
            let media = media_type(manifest);
            let id = is_minted_id(&item.uuid).then(|| item.uuid.clone());
            if let Some(id) = &id
                && filer.exists(id)?
            {
                return Ok(Completion::Complete);
            }
            let (blob, size) = filer.stage(&payload, &media)?;
            let mut input = json!({
                "blob": blob,
                "size": size,
                "media_type": media,
                "arrived_via": "share",
                "arrived_label": named,
            });
            if let Some(id) = id {
                input["id"] = Value::String(id);
            }
            if route == Route::Photo {
                filer.command("photo.add", &input, &key)
            } else {
                input["title"] = Value::String(
                    Path::new(&named)
                        .file_stem()
                        .and_then(|stem| stem.to_str())
                        .unwrap_or(crate::words::share_in_title_shared())
                        .to_owned(),
                );
                filer.command("document.add", &input, &key)
            }
        }
        Route::Vcard | Route::CsvPeople => {
            let text = read_text_payload(&payload)?;
            let (command, input) = if route == Route::Vcard {
                (
                    "person.import_vcf",
                    json!({ "cards": text, "arrived_via": "vcard", "arrived_label": named }),
                )
            } else {
                (
                    "person.import_csv",
                    json!({ "csv": text, "arrived_via": "csv", "arrived_label": named }),
                )
            };
            filer.command(command, &input, &key)
        }
        Route::Ics => {
            let text = read_text_payload(&payload)?;
            let calendar = parse_ics_calendar(&text);
            if calendar.events.is_empty() {
                return Err("no events found in calendar file".to_owned());
            }
            if calendar.unsupported_recurrence_id_count > 0
                || calendar.duplicate_uid_count > 0
                || calendar
                    .method
                    .as_deref()
                    .is_some_and(|method| !method.eq_ignore_ascii_case("PUBLISH"))
            {
                return Err(
                    "this calendar file contains events that cannot be imported safely".to_owned(),
                );
            }
            filer.command(
                "event.import_ics",
                &json!({
                    "events": calendar.events,
                    "rejected": calendar.invalid_event_count,
                    "arrived_via": "ics",
                    "arrived_label": named
                }),
                &key,
            )
        }
        Route::Later(reason) => Err(reason.to_owned()),
    }
}

fn unfold_ics(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for raw in text.lines() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if let Some(rest) = line.strip_prefix(' ').or_else(|| line.strip_prefix('\t')) {
            if let Some(last) = lines.last_mut() {
                last.push_str(rest);
            }
        } else {
            lines.push(line.to_owned());
        }
    }
    lines
}

fn unescape_ics_text(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n' | 'N') => out.push('\n'),
                Some('\\') => out.push('\\'),
                Some(';') => out.push(';'),
                Some(',') => out.push(','),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn parse_ics_moment(params: &str, value: &str) -> Option<(String, &'static str, Option<String>)> {
    let v = value.trim();
    // The fixed-width fields below are ASCII in RFC 5545. Check bytes before using
    // string ranges so a malformed multi-byte value cannot panic the share-in drain.
    if !v.is_ascii() {
        return None;
    }
    let tzid = params.split(';').find_map(|p| {
        let (k, val) = p.split_once('=')?;
        k.eq_ignore_ascii_case("TZID")
            .then(|| val.trim().to_owned())
    });
    if v.len() == 8 && v.bytes().all(|b| b.is_ascii_digit()) {
        let day = format!("{}-{}-{}", &v[0..4], &v[4..6], &v[6..8]);
        return Some((day, "all-day", None));
    }
    if v.len() >= 15 && v.as_bytes()[8] == b'T' {
        let y = &v[0..4];
        let m = &v[4..6];
        let d = &v[6..8];
        let hh = &v[9..11];
        let mm = &v[11..13];
        let ss = &v[13..15];
        if v.ends_with('Z') {
            return Some((
                format!("{y}-{m}-{d}T{hh}:{mm}:{ss}.000Z"),
                "zoned",
                Some("UTC".to_owned()),
            ));
        }
        if let Some(zone) = tzid {
            return Some((format!("{y}-{m}-{d}T{hh}:{mm}:{ss}"), "zoned", Some(zone)));
        }
        return Some((format!("{y}-{m}-{d}T{hh}:{mm}"), "floating", None));
    }
    None
}

/// The minutes before the event's start that a relative trigger names, negative for after it.
fn parse_trigger_minutes(value: &str) -> Option<i64> {
    let v = value.trim();
    let (sign, rest) = match v.strip_prefix("-P") {
        Some(rest) => (1, rest),
        None => (-1, v.strip_prefix("+P").or_else(|| v.strip_prefix("P"))?),
    };
    let mut mins: i64 = 0;
    let mut num = String::new();
    let mut in_time = false;
    for ch in rest.chars() {
        if ch == 'T' {
            in_time = true;
            continue;
        }
        if ch.is_ascii_digit() {
            num.push(ch);
            continue;
        }
        let n: i64 = num.parse().ok()?;
        num.clear();
        let component = match (in_time, ch) {
            (false, 'W') => n.checked_mul(7 * 24 * 60)?,
            (false, 'D') => n.checked_mul(24 * 60)?,
            (true, 'H') => n.checked_mul(60)?,
            (true, 'M') => n,
            (true, 'S') => n / 60,
            _ => return None,
        };
        mins = mins.checked_add(component)?;
    }
    Some(sign * mins)
}

fn day_before(iso_day: &str) -> Option<String> {
    let iso = format!("{iso_day}T00:00:00.000Z");
    let ms = centraid_vault::time::recurrence::parse_instant_ms(&iso)?;
    Some(centraid_vault::clock::format_iso_ms(ms - 86_400_000)[..10].to_owned())
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct IcsCalendar {
    pub method: Option<String>,
    pub events: Vec<Value>,
    pub unsupported_recurrence_id_count: usize,
    pub invalid_event_count: usize,
    pub duplicate_uid_count: usize,
}

#[must_use]
pub fn parse_ics_events(text: &str) -> Vec<Value> {
    parse_ics_calendar(text).events
}

#[must_use]
pub fn parse_ics_calendar(text: &str) -> IcsCalendar {
    let mut calendar = IcsCalendar::default();
    let mut in_event = false;
    let mut in_alarm = false;
    let mut title = String::new();
    let mut uid: Option<String> = None;
    let mut sequence: Option<String> = None;
    let mut seen_uids = std::collections::BTreeSet::new();
    let mut starts: Option<(String, &'static str, Option<String>)> = None;
    let mut ends: Option<(String, &'static str, Option<String>)> = None;
    let mut location = String::new();
    let mut description = String::new();
    let mut url = String::new();
    let mut rule = String::new();
    let mut guests: Vec<Value> = Vec::new();
    let mut reminders: Vec<i64> = Vec::new();

    for line in unfold_ics(text) {
        if line.eq_ignore_ascii_case("BEGIN:VCALENDAR")
            || line.eq_ignore_ascii_case("END:VCALENDAR")
        {
            if in_event {
                calendar.invalid_event_count += 1;
                in_event = false;
                in_alarm = false;
            }
            continue;
        }
        if line.eq_ignore_ascii_case("BEGIN:VEVENT") {
            if in_event {
                calendar.invalid_event_count += 1;
            }
            in_event = true;
            in_alarm = false;
            title.clear();
            uid = None;
            sequence = None;
            starts = None;
            ends = None;
            location.clear();
            description.clear();
            url.clear();
            rule.clear();
            guests.clear();
            reminders.clear();
            continue;
        }
        if line.eq_ignore_ascii_case("END:VEVENT") {
            if in_event {
                if let Some((start_val, timing, zone)) = starts.take() {
                    let mut obj = serde_json::Map::new();
                    let clean_title = if title.trim().is_empty() {
                        crate::words::share_in_title_untitled().to_owned()
                    } else {
                        title.trim().to_owned()
                    };
                    obj.insert("title".to_owned(), Value::String(clean_title));
                    obj.insert("starts".to_owned(), Value::String(start_val.clone()));
                    obj.insert("timing".to_owned(), Value::String(timing.to_owned()));
                    if let Some(uid) = uid.as_ref() {
                        obj.insert("uid".to_owned(), Value::String(uid.clone()));
                    }
                    if let Some(sequence) = sequence.as_ref() {
                        obj.insert("sequence".to_owned(), Value::String(sequence.clone()));
                    }
                    if let Some(z) = zone {
                        obj.insert("zone".to_owned(), Value::String(z));
                    }
                    if let Some((end_val, end_timing, _)) = ends.take() {
                        if timing == "all-day" && end_timing == "all-day" {
                            if let Some(inclusive) = day_before(&end_val)
                                && inclusive >= start_val
                            {
                                obj.insert("ends".to_owned(), Value::String(inclusive));
                            }
                        } else if end_val >= start_val {
                            obj.insert("ends".to_owned(), Value::String(end_val));
                        }
                    }
                    if !location.trim().is_empty() {
                        obj.insert(
                            "location".to_owned(),
                            Value::String(location.trim().to_owned()),
                        );
                    }
                    if !description.trim().is_empty() {
                        obj.insert(
                            "description".to_owned(),
                            Value::String(description.trim().to_owned()),
                        );
                    }
                    if !url.trim().is_empty() {
                        obj.insert("url".to_owned(), Value::String(url.trim().to_owned()));
                    }
                    if !rule.trim().is_empty() {
                        obj.insert("rule".to_owned(), Value::String(rule.trim().to_owned()));
                    }
                    if !guests.is_empty() {
                        obj.insert(
                            "guests".to_owned(),
                            Value::Array(std::mem::take(&mut guests)),
                        );
                    }
                    let all_day = obj.get("timing").and_then(Value::as_str) == Some("all-day");
                    let leads: Vec<i64> =
                        centraid_vault::alerts::longest_first(std::mem::take(&mut reminders))
                            .into_iter()
                            .filter_map(|m| centraid_vault::alerts::lead_from_file(m, all_day))
                            .collect();
                    if !leads.is_empty() {
                        obj.insert("reminders".to_owned(), json!(leads));
                    }
                    calendar.events.push(Value::Object(obj));
                } else {
                    calendar.invalid_event_count += 1;
                }
            }
            in_event = false;
            in_alarm = false;
            continue;
        }
        let Some((head, value)) = line.split_once(':') else {
            continue;
        };
        let (prop, params) = head.split_once(';').unwrap_or((head, ""));
        // A missing END must not hide a scheduling request or let a later PUBLISH override it.
        if prop.eq_ignore_ascii_case("METHOD") {
            if calendar
                .method
                .as_deref()
                .is_none_or(|m| m.eq_ignore_ascii_case("PUBLISH"))
            {
                calendar.method = Some(value.trim().to_owned());
            }
            continue;
        }
        if !in_event {
            continue;
        }
        if line.eq_ignore_ascii_case("BEGIN:VALARM") {
            in_alarm = true;
            continue;
        }
        if line.eq_ignore_ascii_case("END:VALARM") {
            in_alarm = false;
            continue;
        }
        if in_alarm {
            if prop.eq_ignore_ascii_case("TRIGGER")
                && let Some(mins) = parse_trigger_minutes(value)
            {
                reminders.push(mins);
            }
            continue;
        }
        match prop.to_ascii_uppercase().as_str() {
            "SUMMARY" => title = unescape_ics_text(value),
            "UID" => {
                uid = (!value.trim().is_empty()).then(|| value.trim().to_owned());
                if let Some(id) = &uid
                    && !seen_uids.insert(id.clone())
                {
                    calendar.duplicate_uid_count += 1;
                }
            }
            "SEQUENCE" => sequence = (!value.trim().is_empty()).then(|| value.trim().to_owned()),
            "RECURRENCE-ID" => calendar.unsupported_recurrence_id_count += 1,
            "DTSTART" => starts = parse_ics_moment(params, value),
            "DTEND" => ends = parse_ics_moment(params, value),
            "LOCATION" => location = unescape_ics_text(value),
            "DESCRIPTION" => description = unescape_ics_text(value),
            "URL" => url = value.trim().to_owned(),
            "RRULE" => rule = value.trim().to_owned(),
            "ATTENDEE" => {
                let raw_addr = value.trim();
                let addr = raw_addr
                    .get(..7)
                    .filter(|h| h.eq_ignore_ascii_case("mailto:"))
                    .map_or(raw_addr, |_| &raw_addr[7..])
                    .trim();
                if !addr.is_empty() {
                    let cn = params.split(';').find_map(|p| {
                        let (k, val) = p.split_once('=')?;
                        k.eq_ignore_ascii_case("CN")
                            .then(|| val.trim().trim_matches('"').to_owned())
                    });
                    let mut g = serde_json::Map::new();
                    g.insert("address".to_owned(), Value::String(addr.to_owned()));
                    if let Some(name) = cn.filter(|n| !n.is_empty()) {
                        g.insert("name".to_owned(), Value::String(name));
                    }
                    guests.push(Value::Object(g));
                }
            }
            _ => {}
        }
    }
    if in_event {
        calendar.invalid_event_count += 1;
    }
    calendar
}

/// A successful partial import deserves its own notice even if a previous attempt failed.
/// Keep the old phone marker for ordinary failures. Mark each item before grouping sentences.
fn notice(inbox: &Path, items: &[(String, Fate)]) -> String {
    let mut lines = Vec::new();
    for (uuid, fate) in items {
        let (sentence, marker) = match fate {
            Fate::Kept(why) if !why.is_empty() => (*why, ".reported"),
            Fate::Partial(why) => (*why, ".partial-reported"),
            _ => continue,
        };
        let dir = inbox.join(uuid);
        if !dir.symlink_metadata().is_ok_and(|info| info.is_dir()) {
            continue;
        }
        let path = dir.join(marker);
        if let Err(error) = std::fs::File::create_new(&path)
            && error.kind() == std::io::ErrorKind::AlreadyExists
            && path.symlink_metadata().is_ok_and(|info| info.is_file())
        {
            continue;
        }
        if !lines.contains(&sentence) {
            lines.push(sentence);
        }
    }
    lines.join("\n")
}

/// Drain until empty or cooperatively stop between files and stage chunks. A stopped item stays
/// in the inbox unless its command already succeeded, in which case the UUID ledger settles it.
pub fn drain(
    inbox: &Path,
    filer: &dyn Filer,
    mut check: impl FnMut() -> crate::error::Result<()>,
) -> crate::error::Result<Report> {
    let seen = drained(inbox).map_err(|context| crate::error::CoreError::Invariant { context })?;
    let mut report = Report::default();
    let kept = || Fate::Kept(crate::words::share_in_kept());
    let items = list(inbox).map_err(|error| crate::error::CoreError::Unavailable {
        reason: format!("cannot read the share inbox: {error}"),
    })?;
    for item in items {
        check()?;
        let uuid = item.uuid.clone();
        let manifest = match std::fs::File::open(item.dir.join(MANIFEST)) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => {
                report.items.push((uuid, kept()));
                continue;
            }
        };
        #[cfg(unix)]
        let locked = rustix::fs::flock(
            &manifest,
            rustix::fs::FlockOperation::NonBlockingLockExclusive,
        )
        .map_err(std::io::Error::from);
        #[cfg(not(unix))]
        let locked = manifest.try_lock().map_err(std::io::Error::from);
        if let Err(error) = locked {
            if error.kind() != std::io::ErrorKind::WouldBlock {
                report.items.push((uuid, kept()));
            }
            continue;
        }
        if !item.dir.exists() {
            continue;
        }
        if seen.contains(&uuid) {
            let _ = std::fs::remove_dir_all(&item.dir);
            report.items.push((uuid, Fate::Already));
            continue;
        }
        let (owner, now) = filer.recipient();
        let reservation = match reservation(&item, &owner, now) {
            Ok(Reservation::Partial) => {
                report.items.push((uuid, partial(&item.manifest)));
                continue;
            }
            Ok(Reservation::Elsewhere) => {
                report.items.push((uuid, Fate::Kept("")));
                continue;
            }
            Ok(reservation) => reservation,
            Err(_) => {
                report.items.push((uuid, kept()));
                continue;
            }
        };
        let head = match read_head(&item.dir.join(PAYLOAD)) {
            Ok(head) => head,
            Err(_) => {
                report.items.push((uuid, kept()));
                continue;
            }
        };
        let route = route(&item.manifest, &head);
        if let Route::Later(why) = route {
            report.items.push((uuid, Fate::Kept(why)));
            continue;
        }
        if matches!(reservation, Reservation::New) && reserve(&item, &owner, now).is_err() {
            report.items.push((uuid, kept()));
            continue;
        }
        match file_item(&item, route, filer) {
            Ok(Completion::Complete) => {
                let tidy = remember(inbox, &uuid)
                    .and_then(|()| std::fs::remove_dir_all(&item.dir).map_err(|e| e.to_string()));
                match tidy {
                    Ok(()) => report.items.push((uuid, Fate::Filed(route))),
                    Err(_) => report.items.push((uuid, kept())),
                }
            }
            Ok(Completion::Partial) => {
                let _ = std::fs::rename(item.dir.join(RECIPIENT), item.dir.join(PARTIAL));
                report.items.push((uuid, partial(&item.manifest)));
            }
            Err(_) => {
                if matches!(reservation, Reservation::New) {
                    let _ = std::fs::remove_file(item.dir.join(RECIPIENT));
                }
                check()?;
                report.items.push((uuid, kept()));
            }
        }
    }
    check()?;
    // A cancelled batch never reaches the phone. Leave its notices for the next drain.
    report.notice = notice(inbox, &report.items);
    Ok(report)
}

fn read_head(payload: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read as _;
    let mut head = Vec::new();
    std::fs::File::open(payload)?
        .take(512)
        .read_to_end(&mut head)?;
    Ok(head)
}

const CHUNK: usize = 64 * 1024;

/// The core as the drain's filer: commands through its one write path, bytes through the stage
/// door in 64 KiB frames, existence from one read of `entity`.
pub struct CoreFiler<'a> {
    pub(crate) owner: &'a str,
    pub handle: &'a crate::Handle,
    pub(crate) cancellation: crate::handle::Cancellation,
}

impl Filer for CoreFiler<'_> {
    fn recipient(&self) -> (String, i64) {
        (self.owner.to_owned(), self.handle.room_now_ms())
    }

    fn command(&self, name: &str, input: &Value, invoke_key: &str) -> Result<Completion, String> {
        let digest = blake3::hash(invoke_key.as_bytes()).to_hex();
        let key = format!("share-in:{digest}");
        let mark = centraid_vault::action_key::KeyMark {
            key: &key,
            asked: &digest,
        };
        self.handle
            .command_keyed_then(
                name,
                input,
                invoke_key,
                false,
                Some(&mark),
                |vault, outcome| {
                    if outcome.status != centraid_vault::CommandStatus::Executed {
                        return Ok(None);
                    }
                    if !outcome.replayed {
                        return Ok(completion(&outcome.output));
                    }
                    let Some(saved) = vault.recall_key(&key)? else {
                        return Ok(None);
                    };
                    Ok(if saved.asked == mark.asked {
                        Some(Completion::Complete)
                    } else if saved.asked == partial_digest(mark.asked) {
                        Some(Completion::Partial)
                    } else {
                        None
                    })
                },
            )
            .map_err(|error| error.to_string())?
            .ok_or_else(|| crate::words::share_in_kept().to_owned())
    }

    fn stage(&self, path: &Path, media_type: &str) -> Result<(String, u64), String> {
        use centraid_api_proto::core_v1 as wire;
        use std::io::Read as _;
        let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let size = file.metadata().map_err(|e| e.to_string())?.len();
        let call = |kind: wire::stage_request::Kind| {
            self.handle
                .call(&wire::Request {
                    kind: Some(wire::request::Kind::Stage(wire::StageRequest {
                        kind: Some(kind),
                        owner_vault_id: String::new(),
                    })),
                })
                .map_err(|error| error.to_string())
        };
        let answer = |response: wire::Response| match response.kind {
            Some(wire::response::Kind::Stage(stage)) => Ok(stage),
            _ => Err("the stage door answered something else".to_owned()),
        };
        let begun = answer(call(wire::stage_request::Kind::Begin(
            wire::StageBegin {
                media_type: media_type.to_owned(),
                byte_size: size,
                source: wire::StageSource::Owned as i32,
                ..wire::StageBegin::default()
            }
            .into(),
        ))?)?;
        let Some(wire::stage_response::Kind::Begun(begun)) = begun.kind else {
            return Err("the stage door did not begin".to_owned());
        };
        let mut stream = || {
            let mut buffer = vec![0_u8; CHUNK];
            let mut seq = 0_u64;
            loop {
                self.cancellation
                    .check()
                    .map_err(|error| error.to_string())?;
                let read = file.read(&mut buffer).map_err(|e| e.to_string())?;
                if read == 0 {
                    break;
                }
                call(wire::stage_request::Kind::Chunk(wire::StageChunk {
                    staging_id: begun.staging_id.clone(),
                    seq,
                    payload: buffer[..read].to_vec(),
                }))?;
                seq += 1;
            }
            let ended = answer(call(wire::stage_request::Kind::End(wire::StageEnd {
                staging_id: begun.staging_id.clone(),
            }))?)?;
            match ended.kind {
                Some(wire::stage_response::Kind::Handle(handle)) => {
                    Ok((handle.content_hash, handle.byte_size))
                }
                _ => Err("the stage door did not end".to_owned()),
            }
        };
        let result = stream();
        if result.is_err() {
            let _ = call(wire::stage_request::Kind::Abort(wire::StageAbort {
                staging_id: begun.staging_id,
            }));
        }
        result
    }

    fn exists(&self, id: &str) -> Result<bool, String> {
        self.handle
            .with_vault(|vault| {
                vault
                    .read(|connection| Ok(centraid_domain::glance::entity_held(connection, id)?))
                    .map_err(Into::into)
            })
            .map_err(|error| error.to_string())
    }
}
