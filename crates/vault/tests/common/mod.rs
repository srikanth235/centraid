//! One founded vault in a scratch directory, for every test in this crate.
//!
//! `dead_code` is allowed because each integration test is its own binary and
//! compiles this whole module: a helper used by `doors.rs` and not by
//! `baseline.rs` is dead in one binary and live in another, and there is no
//! per-binary way to say so. The alternative is six copies of the same setup.
#![allow(dead_code)]

pub mod edge_shapes;
pub mod event_schema_fault;
pub mod follow;
pub mod index;
pub mod locker;
pub mod world;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use centraid_vault::clock::{FixedClock, SeededIds};
use centraid_vault::{Result, Vault};

static MEMORY_POOL_GATE: std::sync::RwLock<()> = std::sync::RwLock::new(());
std::thread_local! {
    static MEMORY_EXCLUSIVE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub struct MemoryLockGuard(Option<std::sync::RwLockWriteGuard<'static, ()>>);

impl Drop for MemoryLockGuard {
    fn drop(&mut self) {
        self.0.take();
        MEMORY_EXCLUSIVE.with(|flag| flag.set(false));
    }
}

/// Exclusive process-wide gate for tests asserting on the 16 MiB `MemoryBudget`
/// (or running multi-step backup simulations that reserve multiple MiB at once).
pub fn backup_memory_exclusive() -> MemoryLockGuard {
    let guard = MEMORY_POOL_GATE
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    MEMORY_EXCLUSIVE.with(|flag| flag.set(true));
    MemoryLockGuard(Some(guard))
}

pub fn backup_memory_shared() -> Option<std::sync::RwLockReadGuard<'static, ()>> {
    if MEMORY_EXCLUSIVE.with(std::cell::Cell::get) {
        None
    } else {
        Some(
            MEMORY_POOL_GATE
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }
}

pub fn hex_id(id: &str) -> String {
    hex::encode_upper(centraid_vault::id::parse_id_bytes(id).expect("an id"))
}

/// The SQL expression that spells a BLOB id column as the canonical text a test names it by.
pub fn uuid_sql(column: &str) -> String {
    format!(
        "CASE WHEN {c} IS NULL THEN NULL ELSE lower(substr(hex({c}),1,8)||'-'||substr(hex({c}),9,4)||'-'||substr(hex({c}),13,4)||'-'||substr(hex({c}),17,4)||'-'||substr(hex({c}),21)) END",
        c = column
    )
}

/// The canonical text a seeded `kind:slug` id (or a uuid) is stored under.
pub fn id_text(id: &str) -> String {
    centraid_vault::id::format_id_bytes(&centraid_vault::id::parse_id_bytes(id).expect("an id"))
        .expect("an id")
}

/// An id a test names however it likes (`'scan-field-1'`, a uuid): the BLOB the vault stores for it.
pub fn bind_id(id: &str) -> rusqlite::types::Value {
    rusqlite::types::Value::Blob(
        centraid_vault::id::parse_id_bytes(id)
            .expect("an id")
            .to_vec(),
    )
}

/// The hyphenated uuid spelling of an id's 16 bytes, as `uuid_sql` writes it: never a seeded slug.
pub fn uuid_text(id: &str) -> String {
    let hex = hex::encode(centraid_vault::id::parse_id_bytes(id).expect("an id"));
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

pub fn sql_id(id: &str) -> String {
    format!("x'{}'", hex_id(id))
}

/// Raw test SQL written the way the schema stores ids: a quoted canonical id anywhere is the BLOB
/// literal, and in `INSERT INTO t (cols) VALUES (...)` every value of an id column (`id`, `*_id`) is
/// too, so a seed may keep naming a row `'calendar:default'` or `'01900000-…'` as a test reads it.
pub fn blob_ids(sql: &str) -> String {
    sql.split(';')
        .map(blob_ids_statement)
        .collect::<Vec<_>>()
        .join(";")
}

fn blob_ids_statement(statement: &str) -> String {
    let trimmed = statement.trim_start();
    if !trimmed.to_ascii_uppercase().starts_with("INSERT") {
        return blob_uuid_literals(statement);
    }
    let Some(columns_at) = statement.find('(') else {
        return blob_uuid_literals(statement);
    };
    let Some(columns_end) = statement[columns_at..].find(')').map(|n| n + columns_at) else {
        return blob_uuid_literals(statement);
    };
    let columns: Vec<String> = statement[columns_at + 1..columns_end]
        .split(',')
        .map(|column| column.trim().to_ascii_lowercase())
        .collect();
    let Some(values_at) = statement[columns_end..]
        .to_ascii_uppercase()
        .find("VALUES")
        .map(|n| n + columns_end + "VALUES".len())
    else {
        return blob_uuid_literals(statement);
    };
    let mut out = String::from(&statement[..values_at]);
    let rest = &statement[values_at..];
    let bytes = rest.as_bytes();
    let (mut at, mut depth, mut quoted, mut field) = (0usize, 0usize, false, 0usize);
    let mut token_start = None::<usize>;
    let flush = |out: &mut String, from: usize, to: usize, field: usize| {
        let text = &rest[from..to];
        let value = text.trim();
        let is_id = columns.get(field).is_some_and(|column| {
            column == "id"
                || (column.ends_with("_id")
                    && column != "external_id"
                    && column != "key_id"
                    && column != "rp_id"
                    && column != "device_id")
        });
        if is_id
            && value.len() >= 2
            && value.starts_with('\'')
            && value.ends_with('\'')
            && !value[1..value.len() - 1].contains('\'')
        {
            let lead = &text[..text.len() - text.trim_start().len()];
            out.push_str(lead);
            out.push_str(&sql_id(&value[1..value.len() - 1]));
            out.push_str(&text[lead.len() + value.len()..]);
        } else if columns.get(field).is_some_and(|column| {
            matches!(
                column.as_str(),
                "hash" | "blob" | "thumb" | "value_blob" | "blob_hash"
            )
        }) && value.len() == 66
            && value.starts_with('\'')
            && value.ends_with('\'')
            && value[1..65].bytes().all(|b| b.is_ascii_hexdigit())
        {
            let lead = &text[..text.len() - text.trim_start().len()];
            out.push_str(lead);
            out.push_str(&format!("x'{}'", &value[1..65]));
            out.push_str(&text[lead.len() + value.len()..]);
        } else if columns
            .get(field)
            .is_some_and(|column| column.ends_with("_at"))
            && value.len() >= 2
            && value.starts_with('\'')
            && value.ends_with('\'')
            && let Some(ms) =
                centraid_vault::time::recurrence::parse_instant_ms(&value[1..value.len() - 1])
        {
            let lead = &text[..text.len() - text.trim_start().len()];
            out.push_str(lead);
            out.push_str(&ms.to_string());
            out.push_str(&text[lead.len() + value.len()..]);
        } else if columns.get(field).is_some_and(|column| {
            matches!(
                column.as_str(),
                "key_id" | "external_id" | "rp_id" | "device_id"
            )
        }) {
            out.push_str(text);
        } else {
            out.push_str(&blob_uuid_literals(text));
        }
    };
    let mut last = 0usize;
    while at < bytes.len() {
        let byte = bytes[at];
        if quoted {
            if byte == b'\'' {
                if bytes.get(at + 1) == Some(&b'\'') {
                    at += 1;
                } else {
                    quoted = false;
                }
            }
        } else {
            match byte {
                b'\'' => quoted = true,
                b'(' => {
                    depth += 1;
                    if depth == 1 {
                        out.push_str(&rest[last..=at]);
                        last = at + 1;
                        token_start = Some(last);
                        field = 0;
                    }
                }
                b',' if depth == 1 => {
                    flush(&mut out, last, at, field);
                    out.push(',');
                    last = at + 1;
                    field += 1;
                }
                b')' => {
                    if depth == 1 {
                        flush(&mut out, last, at, field);
                        out.push(')');
                        last = at + 1;
                        token_start = None;
                    }
                    depth = depth.saturating_sub(1);
                }
                _ => {}
            }
        }
        at += 1;
    }
    let _ = token_start;
    out.push_str(&rest[last..]);
    out
}

fn blob_uuid_literals(sql: &str) -> String {
    blob_uuid_literals_only(&id_columns_as_blobs(&at_columns_as_ms(sql)))
}

/// `WHERE id = 'source-1'` or `entity_id = 'calendar:default'`: an id column compared with a quoted
/// id is compared with the BLOB the row holds.
fn id_columns_as_blobs(sql: &str) -> String {
    let bytes = sql.as_bytes();
    let mut out = String::with_capacity(sql.len());
    let mut at = 0;
    while at < sql.len() {
        let rest = &sql[at..];
        let starts_ident =
            at == 0 || !(bytes[at - 1].is_ascii_alphanumeric() || bytes[at - 1] == b'_');
        if starts_ident && rest.chars().next().is_some_and(|c| c.is_ascii_lowercase()) {
            let end = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(rest.len());
            let ident = &rest[..end];
            let after = rest[end..].trim_start();
            if (ident == "id"
                || (ident.ends_with("_id")
                    && ident != "external_id"
                    && ident != "key_id"
                    && ident != "rp_id"
                    && ident != "device_id"))
                && let Some(eq) = after.strip_prefix('=')
                && let Some(lit) = eq.trim_start().strip_prefix('\'')
                && let Some(close) = lit.find('\'')
                && !lit[..close].is_empty()
                && !lit[close..].starts_with("''")
            {
                out.push_str(ident);
                out.push_str(" = ");
                out.push_str(&sql_id(&lit[..close]));
                at = sql.len() - lit[close + 1..].len();
                continue;
            }
            if (ident == "id"
                || (ident.ends_with("_id")
                    && ident != "external_id"
                    && ident != "key_id"
                    && ident != "rp_id"
                    && ident != "device_id"))
                && let Some(list) = after
                    .strip_prefix("IN")
                    .map(str::trim_start)
                    .and_then(|l| l.strip_prefix('('))
                && let Some(close) = list.find(')')
                && list[..close].split(',').all(|v| {
                    let v = v.trim();
                    v.len() >= 2 && v.starts_with('\'') && v.ends_with('\'')
                })
            {
                out.push_str(ident);
                out.push_str(" IN (");
                out.push_str(
                    &list[..close]
                        .split(',')
                        .map(|v| sql_id(v.trim().trim_matches('\'')))
                        .collect::<Vec<_>>()
                        .join(", "),
                );
                out.push(')');
                at = sql.len() - list[close + 1..].len();
                continue;
            }
            out.push_str(ident);
            at += end;
            continue;
        }
        let ch = rest.chars().next().expect("a char");
        out.push(ch);
        at += ch.len_utf8();
    }
    out
}

/// `done_at = '2026-01-01T00:00:00.000Z'` in an UPDATE or a WHERE: the column holds epoch ms.
fn at_columns_as_ms(sql: &str) -> String {
    let mut out = String::with_capacity(sql.len());
    let mut rest = sql;
    while let Some(at) = rest.find("_at") {
        let after = &rest[at + 3..];
        let trimmed = after.trim_start();
        let gap = after.len() - trimmed.len();
        out.push_str(&rest[..at + 3 + gap]);
        if let Some(eq) = trimmed.strip_prefix('=')
            && let eq_trim = eq.trim_start()
            && let Some(lit) = eq_trim.strip_prefix('\'')
            && let Some(end) = lit.find('\'')
            && let Some(ms) = centraid_vault::time::recurrence::parse_instant_ms(&lit[..end])
        {
            out.push_str(&trimmed[..1 + (eq.len() - eq_trim.len())]);
            out.push_str(&ms.to_string());
            rest = &lit[end + 1..];
        } else {
            rest = trimmed;
        }
    }
    out.push_str(rest);
    out
}

fn blob_uuid_literals_only(sql: &str) -> String {
    let bytes = sql.as_bytes();
    let mut out = String::with_capacity(sql.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'\''
            && at + 38 <= bytes.len()
            && bytes[at + 37] == b'\''
            && bytes[at + 9] == b'-'
            && sql[at + 1..at + 37]
                .bytes()
                .all(|b| b.is_ascii_hexdigit() || b == b'-')
        {
            out.push_str(&sql_id(&sql[at + 1..at + 37]));
            at += 38;
        } else {
            let ch = sql[at..].chars().next().expect("a char");
            out.push(ch);
            at += ch.len_utf8();
        }
    }
    out
}

pub fn bind_param(text: &str) -> rusqlite::types::Value {
    use rusqlite::types::Value;
    let canonical = text.len() == 36 && text.as_bytes().get(8) == Some(&b'-');
    if (canonical || text.starts_with("category:") || text.starts_with("label:"))
        && let Some(id) = centraid_vault::id::try_parse_id_bytes(text)
    {
        return Value::Blob(id.to_vec());
    }
    if text.len() == 64
        && let Ok(bytes) = hex::decode(text)
    {
        return Value::Blob(bytes);
    }
    Value::Text(text.to_owned())
}

pub fn column<T: rusqlite::types::FromSql>(
    row: &rusqlite::Row<'_>,
    at: usize,
) -> rusqlite::Result<T> {
    use rusqlite::types::ValueRef;
    match row.get(at) {
        Err(error @ rusqlite::Error::InvalidColumnType(..)) => {
            if let ValueRef::Blob(bytes) = row.get_ref(at)?
                && bytes.len() == 16
            {
                let id = centraid_vault::id::format_id_bytes(bytes)
                    .map_err(|_| rusqlite::Error::InvalidQuery)?;
                return T::column_result(ValueRef::Text(id.as_bytes())).map_err(|_| error);
            }
            if let ValueRef::Blob(bytes) = row.get_ref(at)?
                && bytes.len() == 32
            {
                let hex = hex::encode(bytes);
                return T::column_result(ValueRef::Text(hex.as_bytes())).map_err(|_| error);
            }
            // An instant column holds epoch milliseconds; a test reads it as the ISO text it names.
            if let ValueRef::Integer(ms) = row.get_ref(at)?
                && row
                    .as_ref()
                    .column_name(at)
                    .is_ok_and(|name| name.ends_with("_at"))
            {
                let iso = centraid_vault::clock::format_iso_ms(ms);
                return T::column_result(ValueRef::Text(iso.as_bytes())).map_err(|_| error);
            }
            Err(error)
        }
        result => result,
    }
}

pub fn first_column<T: rusqlite::types::FromSql>(row: &rusqlite::Row<'_>) -> rusqlite::Result<T> {
    column(row, 0)
}

/// A founded vault on a deterministic clock and id sequence, removed on drop.
pub struct Scratch {
    dir: PathBuf,
    pub vault: Vault,
    /// The clock the vault was given, so a test can move it. Retention's two
    /// windows are different lengths (30 days of rows, a 14-day cursor hold),
    /// so a live cursor and an aged-out row can only coexist if time moves.
    pub clock: Arc<FixedClock>,
}

impl Scratch {
    /// A vault with the schema and nothing else (cloned from the fast template, zero `fsync`).
    pub fn empty(seed: &str) -> Result<Self> {
        let dir = centraid_ontology::scratch::scratch_dir();
        std::fs::create_dir_all(&dir)?;
        let clock = Arc::new(FixedClock::frozen());
        let vault = centraid_vault::testdoor::open_template_copy(
            dir.join("vault.db"),
            Box::new(Arc::clone(&clock)),
            Box::new(SeededIds::new(seed)),
        )?;
        Ok(Self { dir, vault, clock })
    }

    /// A real on-disk vault founded through the production path (`synchronous = FULL`, `fsync`),
    /// reserved for durability and pragma tests.
    pub fn durable_founded(seed: &str) -> Result<Self> {
        let dir = centraid_ontology::scratch::scratch_dir();
        std::fs::create_dir_all(&dir)?;
        let clock = Arc::new(FixedClock::frozen());
        let vault = Vault::create_with(
            dir.join("vault.db"),
            Box::new(Arc::clone(&clock)),
            Box::new(SeededIds::new(seed)),
        )?;
        vault.found("Test", "Test Owner")?;
        Ok(Self { dir, vault, clock })
    }

    /// A vault with its own identity and owner written.
    pub fn founded(seed: &str) -> Result<Self> {
        let scratch = Self::empty(seed)?;
        scratch.vault.found("Test", "Test Owner")?;
        Ok(scratch)
    }

    /// The same, with THE BYTE PLANE'S CONTENT STORE beside it (#1025 S3).
    ///
    /// Separate from [`Self::founded`] and deliberately so: a vault with no
    /// store refuses every binary byte, and that is a real configuration with
    /// its own behaviour worth testing — a command that silently wrote a row
    /// pointing at bytes nothing kept would pass a test that always had a
    /// store.
    ///
    /// It is **the real store**, `<vault>.bytes` behind
    /// `centraid_blobs::ContentBytes`, and not a stand-in. A device holds one
    /// content store (D-1025-S3-1), so a test fixture that attached a second
    /// kind would be testing an arrangement no device has.
    pub fn founded_with_blobs(seed: &str) -> Result<Self> {
        let dir = centraid_ontology::scratch::scratch_dir();
        std::fs::create_dir_all(&dir)?;
        let clock = Arc::new(FixedClock::frozen());
        let file = dir.join("vault.db");
        let store = centraid_blobs::ByteStore::open(file.with_extension("bytes"))
            .expect("a content store opens");
        let blobs = centraid_blobs::ContentBytes::new(store);
        let vault = centraid_vault::testdoor::open_template_copy(
            file,
            Box::new(Arc::clone(&clock)),
            Box::new(SeededIds::new(seed)),
        )?
        .with_blobs(Box::new(blobs));
        vault.found("Test", "Test Owner")?;
        Ok(Self { dir, vault, clock })
    }

    /// The same store, its door reading the backup ledger beside the vault —
    /// what a phone's core attaches (#1080 ruling 6). The ledger is handed
    /// back so a test can record what the operating system's library holds.
    pub fn founded_with_library(
        seed: &str,
    ) -> Result<(
        Self,
        Arc<std::sync::Mutex<centraid_vault::backup::state::DeviceState>>,
    )> {
        let dir = centraid_ontology::scratch::scratch_dir();
        std::fs::create_dir_all(&dir)?;
        let clock = Arc::new(FixedClock::frozen());
        let file = dir.join("vault.db");
        let store = centraid_blobs::ByteStore::open(file.with_extension("bytes"))
            .expect("a content store opens");
        let ledger = Arc::new(std::sync::Mutex::new(
            centraid_vault::backup::state::DeviceState::open_beside(&file)
                .expect("the device state opens"),
        ));
        let blobs = centraid_blobs::ContentBytes::new(store).with_state(Arc::clone(&ledger));
        let vault = centraid_vault::testdoor::open_template_copy(
            file,
            Box::new(Arc::clone(&clock)),
            Box::new(SeededIds::new(seed)),
        )?
        .with_blobs(Box::new(blobs));
        vault.found("Test", "Test Owner")?;
        Ok((Self { dir, vault, clock }, ledger))
    }

    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// A path inside the scratch directory.
    #[must_use]
    pub fn join(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // A failure to clean up must not mask the assertion the test was about.
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Insert a note, returning its id: an entity and its kind row, written as a
/// command would, through the commit guard.
pub fn insert_note(vault: &Vault, title: &str) -> Result<String> {
    insert_note_with(vault, title, &format!("the body of {title}"))
}

/// [`insert_note`] with the note's own words.
pub fn insert_note_with(vault: &Vault, title: &str, body: &str) -> Result<String> {
    let id = vault.ids().next();
    let now = vault.clock().now_text();
    vault.commit(|tx| {
        tx.set_producer("test.insert_note");
        tx.insert_entity(&id, centraid_vault::model::Kind::Note, title, &now)?;
        let id_bytes = centraid_vault::id::parse_id_bytes(&id)?;
        tx.connection().execute(
            "INSERT INTO note (id, body) VALUES (?1, ?2)",
            rusqlite::params![id_bytes.as_slice(), body],
        )?;
        Ok(())
    })?;
    Ok(id)
}

/// Insert a person (an entity and its kind row) inside a commit, as a command
/// would.
pub fn add_person(tx: &centraid_vault::CommitTx<'_>, id: &str, name: &str, at: &str) -> Result<()> {
    tx.insert_entity(id, centraid_vault::model::Kind::Person, name, at)?;
    let id_bytes = centraid_vault::id::parse_id_bytes(id)?;
    tx.connection()
        .execute("INSERT INTO person (id) VALUES (?1)", [id_bytes.as_slice()])?;
    Ok(())
}

/// The vault's own self person, for a test that needs a real person id.
pub fn self_person(vault: &Vault) -> Result<String> {
    Ok(vault.self_id()?.expect("a founded vault has a self person"))
}

/// A credential-shaped canary planted in a private table, the Locker's key row, which a
/// founded vault holds none of until the member unlocks. Written raw: the canary is bytes to
/// look for in a file and a copy, not a key anything opens. (It was an `access_device_secret`
/// row until the device tables left the baseline with the gateway's allowlist, #1080.)
pub fn plant_canary(vault: &Vault, canary: &str) -> Result<()> {
    let now = vault.clock().now_ms();
    vault.commit(|tx| {
        tx.set_producer("test.plant_canary");
        tx.connection().execute(
            "INSERT INTO locker_key (key_id, created_at) VALUES (?1, ?2)",
            rusqlite::params![canary, now],
        )?;
        Ok(())
    })?;
    Ok(())
}

/// What refused, as its author wrote it. A screen's sentence is that text or a plain one.
pub fn said(outcome: &centraid_vault::commands::CommandOutcome) -> Option<String> {
    let reason = outcome.reason.clone()?;
    let detail = outcome.detail.clone().unwrap_or_else(|| reason.clone());
    assert!(
        reason == detail
            || reason == centraid_vault::error::COULD_NOT_SAVE
            || reason == centraid_vault::error::TOO_LONG,
        "a screen says {reason:?} of {detail:?}"
    );
    Some(detail)
}
