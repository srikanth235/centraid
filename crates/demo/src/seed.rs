use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use centraid_blobs::{ByteStore, ContentBytes};
use centraid_vault::commands::locker::schema::{
    SEALED_PLACEHOLDER, built_in, field_id_of, is_sealed_kind,
};
use centraid_vault::custody::locker_key::{encrypt_under_locker_key, is_locker_ciphertext};
use centraid_vault::{Clock, Command, CommandStatus, Principal, Registry, SeededIds, Vault};
use serde_json::{Map, Value, json};

use crate::blobs;
use crate::dates::{millis_of, relative};

/// The demo vault's recovery words: BIP-39's public all-zero-entropy 24-word phrase, never
/// anybody's. `demo-vault.sh` seeds and keys the demo vault from these, so they restore it.
pub const DEMO_WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
     abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon \
     abandon abandon abandon abandon art";

/// The index the demo vault's keys derive at, the shell's `DEV_INDEX`.
pub const DEMO_VAULT_INDEX: u32 = 0;

const DEVICE: &str = "demo-seed";
const HARNESS_LOCKER_KEY: [u8; 32] = *b"centraid-demo-seed-harness-key!!";
const SECTIONS: &[&str] = &[
    "me",
    "epoch",
    "seed",
    "currency",
    "today",
    "health_days",
    "workouts",
    "steps",
];

#[derive(Default)]
pub struct Options {
    pub today: Option<String>,
    pub locker_seed: Option<[u8; 64]>,
}

/// The seed [`DEMO_WORDS`] derive, as the app derives it from typed words.
///
/// # Errors
/// Never for the constant; the words are parsed, not trusted.
pub fn demo_seed() -> Result<[u8; 64], String> {
    centraid_identity::phrase::RecoveryPhrase::parse(DEMO_WORDS)
        .map(|phrase| *phrase.seed().as_bytes())
        .map_err(|error| error.to_string())
}

/// The directory the demo vault is kept in, the one a restore of it lands on.
///
/// # Errors
/// Never for the constant words.
pub fn demo_home() -> Result<String, String> {
    let seed = centraid_identity::phrase::Seed::from_bytes(demo_seed()?);
    centraid_identity::derive::restore_vault_keys(&seed, DEMO_VAULT_INDEX)
        .map(|keys| keys.identity.home_name())
        .map_err(|error| error.to_string())
}

#[derive(Clone)]
struct SetClock(Arc<AtomicI64>);

impl Clock for SetClock {
    fn now_ms(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

struct Seeder {
    vault: Vault,
    registry: Registry,
    clock: SetClock,
    locker_key: [u8; 32],
    keys: BTreeMap<String, String>,
    cursor: i64,
}

fn str_of<'a>(row: &'a Value, key: &str) -> Option<&'a str> {
    row.get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
}

fn rows<'a>(world: &'a Value, key: &str) -> &'a [Value] {
    world
        .get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn blobs_dir(vault: &Path) -> PathBuf {
    vault.with_file_name("vault.bytes")
}

fn refs(seeder: &Seeder, value: &mut Value) -> Result<(), String> {
    match value {
        Value::String(text) => {
            if let Some(name) = text.strip_prefix('@')
                && !name.is_empty()
                && name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            {
                *text = seeder
                    .keys
                    .get(name)
                    .cloned()
                    .ok_or_else(|| format!("no step has the key \"{name}\""))?;
            }
        }
        Value::Array(items) => {
            for item in items {
                refs(seeder, item)?;
            }
        }
        Value::Object(fields) => {
            for item in fields.values_mut() {
                refs(seeder, item)?;
            }
        }
        _ => {}
    }
    Ok(())
}

impl Seeder {
    fn mint(&self) -> String {
        centraid_vault::Ids::next(self.vault.ids())
    }

    fn run(&self, name: &str, input: Value) -> Result<Value, String> {
        let input = self.sealed(name, input)?;
        let outcome = self
            .vault
            .execute(
                &self.registry,
                &Principal::owner(DEVICE),
                &Command::new(name, input.clone()),
            )
            .map_err(|error| format!("{name}: {error}"))?;
        if outcome.status == CommandStatus::Executed {
            Ok(outcome.output)
        } else {
            Err(format!(
                "{name} refused {input}: {}",
                outcome.detail.or(outcome.reason).unwrap_or_default()
            ))
        }
    }

    fn advance(&mut self, at: Option<&str>) -> Result<(), String> {
        match at {
            Some(text) => self.cursor = millis_of(text)?,
            None => self.cursor += 60_000,
        }
        self.clock.0.store(self.cursor, Ordering::SeqCst);
        Ok(())
    }

    fn sealed(&self, name: &str, mut input: Value) -> Result<Value, String> {
        if !matches!(name, "locker.add_item" | "locker.edit_item") {
            return Ok(input);
        }
        let item_id = input["id"].as_str().unwrap_or_default().to_owned();
        let item_type = input["type"].as_str().unwrap_or("login").to_owned();
        let Some(fields) = input.get_mut("fields").and_then(Value::as_array_mut) else {
            return Ok(input);
        };
        let mut key_id = None;
        for field in fields {
            let Some(object) = field.as_object_mut() else {
                continue;
            };
            let field_key = object
                .get("field_key")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let kind = object
                .get("kind")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or_else(|| {
                    field_key
                        .as_deref()
                        .and_then(|key| built_in(&item_type, key))
                        .map(|built| built.kind.to_owned())
                });
            if !kind.as_deref().is_some_and(is_sealed_kind) {
                continue;
            }
            let Some(plain) = object
                .get("value")
                .and_then(Value::as_str)
                .filter(|v| !v.is_empty() && *v != SEALED_PLACEHOLDER && !is_locker_ciphertext(v))
                .map(str::to_owned)
            else {
                continue;
            };
            if key_id.is_none() {
                key_id = Some(
                    self.vault
                        .locker_generation()
                        .map_err(|error| error.to_string())?,
                );
            }
            let key_id = key_id.as_deref().unwrap_or_default();
            let field_id = object
                .get("field_id")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or_else(|| field_key.as_deref().map(|key| field_id_of(&item_id, key)))
                .unwrap_or_else(|| self.mint());
            let sealed = encrypt_under_locker_key(&self.locker_key, key_id, &field_id, &plain)
                .map_err(|error| error.to_string())?;
            object.insert("value".to_owned(), Value::String(sealed));
            object.insert("key_id".to_owned(), Value::String(key_id.to_owned()));
        }
        Ok(input)
    }

    fn followed(&self, origin: &str, external_id: &str) -> Result<String, String> {
        self.vault
            .read(|connection| {
                Ok(centraid_domain::read::door::run_on(
                    connection,
                    &centraid_domain::apps::entity::SOURCE_ENTITY,
                    &centraid_domain::read::Args::new()
                        .text("origin", origin)
                        .text("external_id", external_id),
                )
                .ok()
                .and_then(|answer| answer.rows.into_iter().next())
                .map(|row| row.entity_id))
            })
            .map_err(|error| error.to_string())?
            .ok_or_else(|| format!("no line was followed as {external_id}"))
    }

    fn keep(&self, bytes: &[u8]) -> Result<(String, i64), String> {
        let store = self
            .vault
            .blobs()
            .ok_or("this vault has no content store")?;
        let hash = store.put(bytes).map_err(|error| error.to_string())?;
        Ok((hash, i64::try_from(bytes.len()).unwrap_or(i64::MAX)))
    }

    fn blob_fields(&self, command: &str, input: &mut Value) -> Result<(), String> {
        if command == "follow.files" {
            let Some(records) = input.get_mut("records").and_then(Value::as_array_mut) else {
                return Ok(());
            };
            for record in records {
                let Some(spec) = record.pointer("/fields/blob/$blob").cloned() else {
                    continue;
                };
                let made = blobs::make(&spec)?;
                let (hash, size) = self.keep(&made.bytes)?;
                record["size"] = json!(size);
                let fields = &mut record["fields"];
                fields["blob"] = json!(hash);
                if fields.get("media_type").is_none() {
                    fields["media_type"] = json!(made.media_type);
                }
                if fields.get("stat").is_none() {
                    fields["stat"] = json!(format!("{size}:1"));
                }
            }
            return Ok(());
        }
        let Some(object) = input.as_object_mut() else {
            return Ok(());
        };
        let Some(spec) = object
            .get("blob")
            .and_then(|blob| blob.get("$blob"))
            .cloned()
        else {
            return Ok(());
        };
        let made = blobs::make(&spec)?;
        let (hash, size) = self.keep(&made.bytes)?;
        object.insert("blob".to_owned(), json!(hash));
        object
            .entry("media_type")
            .or_insert_with(|| json!(made.media_type));
        if matches!(command, "photo.add" | "document.add" | "document.replace") {
            object.entry("size").or_insert_with(|| json!(size));
        }
        if command == "photo.add" && spec.get("live").is_some() {
            let (hash, size) = self.keep(blobs::WAVES)?;
            object.insert("motion_blob".to_owned(), json!(hash));
            object.insert("motion_size".to_owned(), json!(size));
            object.insert("motion_duration_s".to_owned(), json!(blobs::WAVES_SECONDS));
        }
        if command == "photo.add"
            && let Some(dims) = made.dims
        {
            let (width, height) = blobs::dims_json(dims);
            object.entry("width").or_insert(width);
            object.entry("height").or_insert(height);
        }
        Ok(())
    }

    fn step(&mut self, step: &Value) -> Result<(), String> {
        let command = str_of(step, "run").ok_or_else(|| format!("a step needs run: {step}"))?;
        self.advance(str_of(step, "at"))?;
        let mut input = step.get("input").cloned().unwrap_or_else(|| json!({}));
        refs(self, &mut input)?;
        self.blob_fields(command, &mut input)?;
        let mut categories = Vec::new();
        if command == "follow.statement"
            && let Some(records) = input.get_mut("records").and_then(Value::as_array_mut)
        {
            for record in records {
                let external = record
                    .get("external_id")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let category = record
                    .as_object_mut()
                    .and_then(|object| object.remove("category_id"));
                if let (Some(external), Some(Value::String(category))) = (external, category) {
                    categories.push((external, category));
                }
            }
        }
        if command == "link.add"
            && let (Some(a), Some(b)) = (
                input.get("a").and_then(Value::as_str).map(str::to_owned),
                input.get("b").and_then(Value::as_str).map(str::to_owned),
            )
            && a > b
        {
            input["a"] = json!(b);
            input["b"] = json!(a);
        }
        let key = str_of(step, "key");
        let id_field = str_of(step, "id_field").unwrap_or("id");
        let bound = str_of(step, "bind");
        let minted = (key.is_some() && bound.is_none()).then(|| self.mint());
        if let Some(id) = &minted {
            input[id_field] = json!(id);
        }
        let output = self.run(command, input)?;
        let origin = output
            .get("origin")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        for (external, category) in categories {
            let id = self.followed(&origin, &external)?;
            self.run(
                "transaction.categorize",
                json!({"ids": [id], "category_id": category}),
            )?;
        }
        if let Some(key) = key {
            let id = match (minted, bound) {
                (Some(id), _) => id,
                (None, Some(pointer)) => output
                    .pointer(pointer)
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("{command} answered nothing at {pointer}: {output}"))?
                    .to_owned(),
                (None, None) => unreachable!("a key binds from a minted id or a pointer"),
            };
            if self.keys.insert(key.to_owned(), id).is_some() {
                return Err(format!("the key \"{key}\" is used twice"));
            }
        }
        Ok(())
    }

    fn health(&mut self, world: &Value) -> Result<(), String> {
        let workouts = rows(world, "workouts");
        let days = rows(world, "health_days");
        for row in workouts {
            self.advance(None)?;
            let key = str_of(row, "key").ok_or("a workout needs a key")?;
            let mut fields = Map::new();
            for name in [
                "kind",
                "starts",
                "ends",
                "recorded_by",
                "moving_s",
                "distance_m",
                "energy_kcal",
                "heart_bpm",
                "climb_m",
                "offset_min",
            ] {
                if let Some(value) = row.get(name) {
                    fields.insert(name.to_owned(), value.clone());
                }
            }
            self.run(
                "follow.health",
                json!({
                    "origin": {"ref": "store:seed", "label": "Health"},
                    "records": [{"external_id": format!("store:{key}"), "fields": fields}],
                }),
            )?;
        }
        let (readings, totals): (Vec<&Value>, Vec<&Value>) = days.iter().partition(|entry| {
            matches!(
                str_of(entry, "metric"),
                Some("weight_kg" | "blood_pressure" | "glucose_mmol" | "body_temp_c")
            )
        });
        if !totals.is_empty() {
            self.advance(None)?;
            self.run(
                "measurement.record",
                json!({"origin": {"system": "health", "ref": "store:seed"}, "days": totals}),
            )?;
        }
        for entry in readings {
            if let (Some(day), Some(metric), Some(value)) = (
                str_of(entry, "day"),
                str_of(entry, "metric"),
                entry.get("value").and_then(Value::as_f64),
            ) {
                self.advance(None)?;
                self.run(
                    "measurement.add",
                    json!({"metric": metric, "at": format!("{day}T12:00:00.000Z"), "value": value}),
                )?;
            }
        }
        Ok(())
    }
}

/// Found a vault at `path` from `world` and run its steps.
///
/// # Errors
/// A world with a section the seeder does not read, a step the vault refuses, or a vault that
/// cannot be made.
pub fn seed_with(world: &Value, path: &Path, options: &Options) -> Result<(), String> {
    let object = world.as_object().ok_or("a world is a JSON object")?;
    let unknown: Vec<&str> = object
        .keys()
        .map(String::as_str)
        .filter(|key| !SECTIONS.contains(key))
        .collect();
    if !unknown.is_empty() {
        return Err(format!(
            "the world has sections the seeder does not read: {} (known: {})",
            unknown.join(", "),
            SECTIONS.join(", ")
        ));
    }
    let today = match options.today.as_deref().or_else(|| str_of(world, "today")) {
        Some(text) => text
            .get(..10)
            .unwrap_or(text)
            .parse::<jiff::civil::Date>()
            .map_err(|error| format!("today is YYYY-MM-DD: {error}"))?,
        None => jiff::Timestamp::now()
            .to_zoned(jiff::tz::TimeZone::UTC)
            .date(),
    };
    let mut world = world.clone();
    relative(&mut world, today);
    let world = &world;
    let me = str_of(world, "me").unwrap_or("Me");
    let epoch = millis_of(str_of(world, "epoch").unwrap_or("2026-01-01T09:00"))?;
    let currency = str_of(world, "currency").unwrap_or("USD").to_uppercase();
    if currency.len() != 3 || !currency.chars().all(|c| c.is_ascii_alphabetic()) {
        return Err(format!(
            "currency is a three-letter ISO code, not \"{currency}\""
        ));
    }
    let clock = SetClock(Arc::new(AtomicI64::new(epoch)));
    let ids = SeededIds::new(format!(
        "demo:seed:{}",
        str_of(world, "seed").unwrap_or("0")
    ));
    let vault = Vault::create_with(path, Box::new(clock.clone()), Box::new(ids))
        .map_err(|error| error.to_string())?;
    let store = ByteStore::open(blobs_dir(path)).map_err(|error| error.to_string())?;
    let vault = vault.with_blobs(Box::new(ContentBytes::new(store)));
    let founded = vault
        .found_in("Demo", me, &currency)
        .map_err(|error| error.to_string())?;
    let mut seeder = Seeder {
        vault,
        registry: Registry::with_system_commands().map_err(|error| error.to_string())?,
        clock,
        locker_key: HARNESS_LOCKER_KEY,
        keys: BTreeMap::from([("me".to_owned(), founded.self_id)]),
        cursor: epoch,
    };
    if let Some(bytes) = options.locker_seed {
        let key = centraid_identity::derive::derive_locker_key(
            &centraid_identity::phrase::Seed::from_bytes(bytes),
            DEMO_VAULT_INDEX,
        )
        .map_err(|error| error.to_string())?;
        seeder.locker_key = *key.as_bytes();
    }
    for step in rows(world, "steps") {
        seeder.step(step)?;
    }
    seeder.health(world)?;
    seeder
        .vault
        .read(|connection| Ok(connection.pragma_update(None, "wal_checkpoint", "TRUNCATE")?))
        .map_err(|error| error.to_string())?;
    seeder.vault.close().map_err(|error| error.to_string())
}
