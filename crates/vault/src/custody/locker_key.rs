//! The Locker key `K`'s cell format, and the vault's two doors onto it
//! (#1020, D-1020-R2; #1047, D-6).
//!
//! ## Where `K` is, and where it is not
//!
//! `K` is the 24 words' own leaf, `seed / vault'(i) / locker'`
//! (`centraid_identity::derive`). The core re-derives it only after the phone's
//! owner check and holds it in the volatile Locker session until relock; it is
//! **never a file** and this crate never holds it. Every function here
//! takes the key **by value**, so there is no ambient `K` for a read path to
//! reach for. The vault stores only the live generation's **id**, in
//! `locker_key`, and a restore from the 24 words re-derives the same `K` for
//! the same id.
//!
//! The multi-seat file custody that stood beside this module under #1020 — key
//! files in a `keys/` directory, `mk1:` transfer envelopes, the recovery kit's
//! adopt, and rotation across seats — is deleted (#1047 slice D1): there is one
//! seat, it derives `K`, and nothing held a key file any more.
//!
//! Only secret **values** are encrypted. Title, url and username stay
//! plaintext, so a locked Locker can list and search — which is the whole
//! reason Locker is usable on a phone in airplane mode.
//!
//! Wire form `lk1:<base64(nonce ‖ ct ‖ tag)>`, XChaCha20-Poly1305, a fresh random
//! 192-bit nonce per value, **AAD = `lk1\x1f<rowId>‖<keyId>`**. The `keyId` half is as
//! load-bearing as the row half: a ciphertext is unopenable under a generation
//! it was not sealed with, so a mismatch is a *distinguishable* refusal rather
//! than a corrupt secret.
//!
//! ## `locker_key` carries one id, never material
//!
//! `locker_key(id, key_id, created_at, ..)` holds **at most one row**, the vault's
//! generation, and a singleton key makes a second one unrepresentable, as the `vault` row is
//! (in the baseline, `contracts/migrations/001_baseline.sql`):
//!
//! ```sql
//! id INTEGER PRIMARY KEY CHECK (id = 1)
//! ```
//!
//! `K` is the seed's single leaf, so there is no `K′` to rotate to and nothing
//! ever retires a generation; the `retired_at` column and the predicate index
//! that let one live row stand beside retired ones went with rotation
//! (R-1047-D1, R-1047-D2). The live generation is the row.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305};
use rusqlite::OptionalExtension;

/// `K` is 32 bytes. Anything else is not a Locker key.
pub const LOCKER_KEY_BYTES: usize = 32;

/// Wire prefix of a value encrypted under `K`.
pub const LOCKER_CIPHERTEXT_PREFIX: &str = "lk1:";

const NONCE_BYTES: usize = 24;
const TAG_BYTES: usize = 16;

/// Which columns of which physical table hold ciphertext under `K`.
///
/// Stated ONCE, here, and read by the command plane's guards, the core's
/// sealing and the tests. The list is tight on purpose: only where the value **is** the
/// secret. Everything else on these tables is the browsable half a locked Locker
/// still needs.
pub const LOCKER_ENCRYPTED_COLUMNS: &[(&str, &str, &[&str])] = &[
    ("locker_item_field", "id", &["value_sealed"]),
    ("locker_item_passkey", "id", &["private_key"]),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockerKeyErrorCode {
    /// A write names a key generation that is not the vault's live one.
    StaleKeyId,
    /// This vault has no key plane; it was never founded.
    NotFounded,
}

impl LockerKeyErrorCode {
    #[must_use]
    pub const fn as_wire(self) -> &'static str {
        match self {
            Self::StaleKeyId => "stale_key_id",
            Self::NotFounded => "not_founded",
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum LockerKeyError {
    #[error("{code}: {message}", code = code.as_wire())]
    Plane {
        code: LockerKeyErrorCode,
        message: String,
    },
    #[error("value is not locker ciphertext")]
    NotCiphertext,
    #[error("locker ciphertext truncated")]
    Truncated,
    /// Tampering, a wrong row, or a wrong key generation.
    #[error("locker ciphertext failed to authenticate for {aad}")]
    Authentication { aad: String },
    #[error("locker plaintext is not UTF-8")]
    NotUtf8,
    #[error("locker key is {0} bytes, expected {LOCKER_KEY_BYTES}")]
    KeyLength(usize),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
}

impl LockerKeyError {
    fn plane(code: LockerKeyErrorCode, message: impl Into<String>) -> Self {
        Self::Plane {
            code,
            message: message.into(),
        }
    }

    #[must_use]
    pub const fn code(&self) -> Option<LockerKeyErrorCode> {
        match self {
            Self::Plane { code, .. } => Some(*code),
            _ => None,
        }
    }
}

type Result<T> = std::result::Result<T, LockerKeyError>;

/// The live key id, or `None` on a vault whose key plane was never founded.
pub fn live_locker_key_id(connection: &rusqlite::Connection) -> Result<Option<String>> {
    let mut statement =
        connection.prepare("SELECT key_id FROM locker_key ORDER BY created_at DESC, key_id DESC LIMIT 1")?;
    let mut rows = statement.query([])?;
    Ok(match rows.next()? {
        Some(row) => Some(row.get(0)?),
        None => None,
    })
}

/// AAD binding a ciphertext to its format version, its row, AND its key generation.
#[must_use]
pub fn locker_aad(row_id: &str, key_id: &str) -> String {
    format!("lk1\x1f{row_id}‖{key_id}")
}

/// The structural predicate, not a prefix test: a plaintext that merely begins
/// `lk1:` is not ciphertext. A bare `starts_with` would hand a caller a way to
/// store a plaintext secret as "already sealed" by choosing its first four
/// characters (#298).
#[must_use]
pub fn is_locker_ciphertext(value: &str) -> bool {
    let Some(body) = value.strip_prefix(LOCKER_CIPHERTEXT_PREFIX) else {
        return false;
    };
    if body.is_empty() || !body.len().is_multiple_of(4) {
        return false;
    }
    let padding = body.len() - body.trim_end_matches('=').len();
    if padding > 2 {
        return false;
    }
    let core = &body[..body.len() - padding];
    if core.is_empty()
        || !core
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/')
    {
        return false;
    }
    STANDARD
        .decode(body)
        .is_ok_and(|bytes| bytes.len() >= NONCE_BYTES + TAG_BYTES)
}

fn cipher_for(key: &[u8]) -> Result<XChaCha20Poly1305> {
    if key.len() != LOCKER_KEY_BYTES {
        return Err(LockerKeyError::KeyLength(key.len()));
    }
    XChaCha20Poly1305::new_from_slice(key).map_err(|_| LockerKeyError::KeyLength(key.len()))
}

/// Encrypt one secret under `K`. Fresh nonce every call, never derived.
pub fn encrypt_under_locker_key(
    key: &[u8],
    key_id: &str,
    row_id: &str,
    plaintext: &str,
) -> Result<String> {
    let cipher = cipher_for(key)?;
    let aad = locker_aad(row_id, key_id);
    let nonce = super::random_bytes::<NONCE_BYTES>();
    let body = cipher
        .encrypt(
            (&nonce).into(),
            Payload {
                msg: plaintext.as_bytes(),
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| LockerKeyError::Authentication { aad: aad.clone() })?;
    let mut raw = Vec::with_capacity(NONCE_BYTES + body.len());
    raw.extend_from_slice(&nonce);
    raw.extend_from_slice(&body);
    Ok(format!(
        "{LOCKER_CIPHERTEXT_PREFIX}{}",
        STANDARD.encode(raw)
    ))
}

/// Decrypt under `K`. Fails on tampering, a wrong row, or a wrong key id.
pub fn decrypt_under_locker_key(
    key: &[u8],
    key_id: &str,
    row_id: &str,
    value: &str,
) -> Result<String> {
    let cipher = cipher_for(key)?;
    let body = value
        .strip_prefix(LOCKER_CIPHERTEXT_PREFIX)
        .ok_or(LockerKeyError::NotCiphertext)?;
    let raw = STANDARD
        .decode(body)
        .map_err(|_| LockerKeyError::NotCiphertext)?;
    if raw.len() < NONCE_BYTES + TAG_BYTES {
        return Err(LockerKeyError::Truncated);
    }
    let aad = locker_aad(row_id, key_id);
    let nonce: [u8; NONCE_BYTES] = raw[..NONCE_BYTES].try_into().expect("checked length");
    let plain = cipher
        .decrypt(
            (&nonce).into(),
            Payload {
                msg: &raw[NONCE_BYTES..],
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| LockerKeyError::Authentication { aad })?;
    String::from_utf8(plain).map_err(|_| LockerKeyError::NotUtf8)
}

/// Refuse a write that names a key generation other than the vault's live one.
///
/// Storing that ciphertext would put a row under a generation id the vault does
/// not name, so its AAD would never match on reveal. "Re-enter this secret" is
/// the only repair: the command plane cannot decrypt the intent in order to
/// re-encrypt it, which is the point of the layer.
pub fn assert_live_locker_key_id(connection: &rusqlite::Connection, key_id: &str) -> Result<()> {
    match live_locker_key_id(connection)? {
        None => Err(LockerKeyError::plane(
            LockerKeyErrorCode::NotFounded,
            "this vault has no Locker key plane — no secret can be stored until one is founded",
        )),
        Some(live) if live == key_id => Ok(()),
        Some(live) => Err(LockerKeyError::plane(
            LockerKeyErrorCode::StaleKeyId,
            format!(
                "this secret was encrypted under Locker key {key_id}, which is not this vault's \
                 generation ({live}) — re-enter this secret"
            ),
        )),
    }
}

// ---------------------------------------------------------------------------
// THE PHONE'S TWO DOORS ONTO THE KEY PLANE (#1047, wave L1; D-5, D-6).
//
// The phone is the vault (#1029), so the core that derives `K` and the file
// are on one device. These are the two things the core's Locker session needs
// from the file and cannot say itself (`crates/core` holds no SQL): the live
// generation's id, and one sealed cell's ciphertext for a reveal. Neither
// returns plaintext and neither touches key material; the unwrap is the core's.
// ---------------------------------------------------------------------------

/// One sealed item cell, as it is at rest: the ciphertext and the key
/// generation it names. Both `None` when the cell is empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedItemCell {
    pub ciphertext: Option<String>,
    pub key_id: Option<String>,
}

impl crate::file::Vault {
    /// THE LIVE LOCKER GENERATION'S ID, naming one if the vault has none —
    /// ids only, never material (#1047, Q-1047-11).
    ///
    /// The phone's `K` is derived from the 24 words, not held here, so this
    /// door writes no key file and reads none: it answers the `key_id` every
    /// sealed cell names in its AAD, and on a vault whose key plane was never
    /// founded it commits the one `locker_key` row. A restored vault carries
    /// that row in the backup, so the restored phone seals and opens under the
    /// same generation with the `K` it re-derived.
    ///
    /// Not inside a read or a commit: it may write the one `locker_key` row,
    /// and a write under `query_only` or inside another command's transaction
    /// is the escape the two guards exist to prevent.
    ///
    /// # Errors
    /// [`LockerKeyError`] — `NotFounded` inside a commit, or a failed read or
    /// write of `locker_key`.
    pub fn locker_generation(&self) -> std::result::Result<String, LockerKeyError> {
        if self.depth.get() > 0 {
            return Err(LockerKeyError::Plane {
                code: LockerKeyErrorCode::NotFounded,
                message: "the Locker generation is named outside a commit, never inside one"
                    .to_owned(),
            });
        }
        if let Some(live) = live_locker_key_id(&self.connection())? {
            return Ok(live);
        }
        // THROUGH THE COMMIT GUARD AND NOWHERE ELSE (#1047 R3). This insert
        // used to go straight to the connection, so the `update_hook` never
        // saw it: the running census said `locker_key: 0`, the generation
        // manifest carried 0, and every restore of a phone that had ever
        // opened Locker was refused by `census_matches` with the row right
        // there in the file. The guard is what counts rows; a write that
        // skips it is a row the backup's own check will call missing.
        let key_id = self.ids().next();
        let created_at = self.clock().now_text();
        self.commit(|tx| {
            tx.set_producer("locker.generation");
            // Re-read under the write lock: one row, whoever got here first.
            if let Some(live) = live_locker_key_id(tx.connection()).map_err(|error| {
                crate::error::VaultError::Invariant {
                    context: format!("reading the Locker generation: {error}"),
                }
            })? {
                return Ok(live);
            }
            let created_at_ms =
                crate::clock::parse_iso_ms(&created_at).unwrap_or_else(|| self.clock().now_ms());
            tx.connection().execute(
                "INSERT INTO locker_key (key_id, created_at) VALUES (?1, ?2)",
                rusqlite::params![&key_id, created_at_ms],
            )?;
            Ok(key_id.clone())
        })
        .map(|committed| committed.value)
        .map_err(|error| match error {
            crate::error::VaultError::Sqlite(inner) => LockerKeyError::Sqlite(inner),
            other => LockerKeyError::plane(LockerKeyErrorCode::NotFounded, other.to_string()),
        })
    }

    /// The unlocks the phone refused since the last one it allowed, and when
    /// the latest was (#1146): `(0, None)` on a vault with no refused unlock yet.
    /// Kept in a device-local sidecar beside `vault.db` so failed passcode attempts
    /// never mutate `vault.db` or dirty backup ranges.
    ///
    /// # Errors
    /// A failed read.
    pub fn locker_failed_unlocks(&self) -> crate::error::Result<(u32, Option<String>)> {
        read_failed_unlocks(self.path())
    }
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct UnlockAttempts {
    failed_unlocks: u32,
    failed_unlock_at: Option<String>,
}

fn unlocks_sidecar_path(vault_path: &std::path::Path) -> std::path::PathBuf {
    let mut name = vault_path.file_stem().unwrap_or_default().to_os_string();
    name.push(".unlocks.json");
    vault_path.with_file_name(name)
}

pub(crate) fn read_failed_unlocks(
    vault_path: &std::path::Path,
) -> crate::error::Result<(u32, Option<String>)> {
    let path = unlocks_sidecar_path(vault_path);
    match std::fs::read(&path) {
        Ok(bytes) => {
            let state: UnlockAttempts = serde_json::from_slice(&bytes).unwrap_or_default();
            Ok((state.failed_unlocks, state.failed_unlock_at))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok((0, None)),
        Err(error) => Err(error.into()),
    }
}

pub(crate) fn write_failed_unlocks(
    vault_path: &std::path::Path,
    failed_unlocks: u32,
    failed_unlock_at: Option<&str>,
) -> crate::error::Result<()> {
    let path = unlocks_sidecar_path(vault_path);
    let tmp = path.with_extension("json.tmp");
    let state = UnlockAttempts {
        failed_unlocks,
        failed_unlock_at: failed_unlock_at.map(str::to_owned),
    };
    let bytes =
        serde_json::to_vec(&state).map_err(|error| crate::error::VaultError::Invariant {
            context: format!("serializing unlock attempts: {error}"),
        })?;
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

impl crate::file::Vault {
    /// One single-instance built-in secret of a LIVE item, by its stable `field_key`
    /// (`password`, `card_number`, `otp_seed`), for a reveal. `None` when no live item has
    /// `item_id` or `field_key` is not a built-in secret key; `Some` with no ciphertext when the
    /// live item holds no value for it.
    ///
    /// # Errors
    /// A failed read.
    pub fn locker_sealed_item_cell(
        &self,
        item_id: &str,
        field_key: &str,
    ) -> crate::error::Result<Option<SealedItemCell>> {
        if !crate::commands::locker::secret_keys().contains(&field_key) {
            return Ok(None);
        }
        self.read(|connection| {
            let mut statement = connection.prepare(
                "SELECT f.value_sealed, f.key_id
                   FROM locker_item i
                   JOIN entity e ON e.id = i.id
                   LEFT JOIN locker_item_field f
                     ON f.item_id = i.id AND f.field_key = ?2 AND f.single = 1
                  WHERE i.id = ?1 AND e.deleted_at IS NULL",
            )?;
            let item_bytes = crate::id::parse_id_bytes(item_id)?;
            let mut rows = statement.query(rusqlite::params![item_bytes, field_key])?;
            Ok(match rows.next()? {
                Some(row) => Some(cell_of(row.get(0)?, row.get(1)?)),
                None => None,
            })
        })
    }

    /// The item id, field id and ciphertext of every live item's sealed password, for the core's reuse
    /// comparison and to tell whether any of them changed. Ciphertext only: the core opens each cell under the live session and compares in memory.
    ///
    /// # Errors
    /// A failed read.
    pub fn locker_password_fields(&self) -> crate::error::Result<Vec<(String, String, String)>> {
        self.read(|connection| {
            let mut statement = connection.prepare(
                "SELECT f.item_id, f.id, f.value_sealed
                   FROM locker_item_field f
                   JOIN entity i ON i.id = f.item_id
                  WHERE f.field_key = 'password' AND f.single = 1
                    AND f.value_sealed IS NOT NULL AND f.value_sealed != ''
                    AND i.deleted_at IS NULL
                  ORDER BY f.item_id",
            )?;
            let ids = statement
                .query_map([], |row| {
                    Ok((
                        crate::id::get_id(row, 0)?,
                        crate::id::get_id(row, 1)?,
                        row.get::<_, String>(2)?,
                    ))
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            Ok(ids)
        })
    }

    /// One sealed secret's value, for a reveal behind the owner check. `None` when no field
    /// `field_id` of a LIVE item `item_id` exists or it is not a `sealed` field: the same `None`
    /// for each, so a reveal adds no existence oracle beside the item's own. A one-time-code
    /// seed is never answered here; [`Self::locker_otp_field_cell`] hands it to the core, which
    /// shows the code and never the seed.
    ///
    /// The ciphertext's additional data binds it to the FIELD's id, not the item's.
    ///
    /// # Errors
    /// A failed read.
    pub fn locker_sealed_field_cell(
        &self,
        item_id: &str,
        field_id: &str,
    ) -> crate::error::Result<Option<SealedItemCell>> {
        let (Some(item_bytes), Some(field_bytes)) = (
            crate::id::try_parse_id_bytes(item_id),
            crate::id::try_parse_id_bytes(field_id),
        ) else {
            return Ok(None);
        };
        self.read(|connection| {
            let mut statement = connection.prepare(
                "SELECT f.value_sealed, f.key_id
                   FROM locker_item_field f
                   JOIN entity i ON i.id = f.item_id
                  WHERE f.id = ?1 AND f.item_id = ?2
                    AND f.kind = 'sealed' AND i.deleted_at IS NULL",
            )?;
            let mut rows = statement.query([field_bytes, item_bytes])?;
            Ok(match rows.next()? {
                Some(row) => Some(cell_of(row.get(0)?, row.get(1)?)),
                None => None,
            })
        })
    }

    /// One one-time-code field's sealed seed, for the core to compute the current code from.
    /// `None` unless `field_id` is an `otp` field of a LIVE item `item_id`.
    ///
    /// # Errors
    /// A failed read.
    pub fn locker_otp_field_cell(
        &self,
        item_id: &str,
        field_id: &str,
    ) -> crate::error::Result<Option<SealedItemCell>> {
        let (Some(item_bytes), Some(field_bytes)) = (
            crate::id::try_parse_id_bytes(item_id),
            crate::id::try_parse_id_bytes(field_id),
        ) else {
            return Ok(None);
        };
        self.read(|connection| {
            let mut statement = connection.prepare(
                "SELECT f.value_sealed, f.key_id
                   FROM locker_item_field f
                   JOIN entity i ON i.id = f.item_id
                  WHERE f.id = ?1 AND f.item_id = ?2
                    AND f.kind = 'otp' AND i.deleted_at IS NULL",
            )?;
            let mut rows = statement.query([field_bytes, item_bytes])?;
            Ok(match rows.next()? {
                Some(row) => Some(cell_of(row.get(0)?, row.get(1)?)),
                None => None,
            })
        })
    }

    /// One passkey's sealed private key, for the core to sign with behind the unlock. `None`
    /// unless the passkey is one of a LIVE item's.
    ///
    /// # Errors
    /// A failed read.
    pub fn locker_sealed_passkey_cell(
        &self,
        item_id: &str,
        passkey_id: &str,
    ) -> crate::error::Result<Option<SealedItemCell>> {
        let (Some(item_bytes), Some(passkey_bytes)) = (
            crate::id::try_parse_id_bytes(item_id),
            crate::id::try_parse_id_bytes(passkey_id),
        ) else {
            return Ok(None);
        };
        self.read(|connection| {
            let mut statement = connection.prepare(
                "SELECT p.private_key, p.key_id
                   FROM locker_item_passkey p JOIN entity i ON i.id = p.item_id
                  WHERE p.id = ?1 AND p.item_id = ?2 AND i.deleted_at IS NULL",
            )?;
            let mut rows = statement.query([passkey_bytes, item_bytes])?;
            Ok(match rows.next()? {
                Some(row) => Some(cell_of(row.get(0)?, row.get(1)?)),
                None => None,
            })
        })
    }

    /// A sealed file of a LIVE item, for the core to open: the stored (sealed) bytes' hash, and
    /// the sealed cell that holds its name and media type. With `seq`, the file as that earlier
    /// version held it, from the history slot `field:<id>` (a replaced or removed file stays
    /// readable). The bytes are `lkf1` ciphertext; opening them is the core's.
    ///
    /// # Errors
    /// A failed read.
    pub fn locker_sealed_file(
        &self,
        item_id: &str,
        field_id: &str,
        seq: Option<i64>,
    ) -> crate::error::Result<Option<SealedFile>> {
        let (Some(item_bytes), Some(field_bytes)) = (
            crate::id::try_parse_id_bytes(item_id),
            crate::id::try_parse_id_bytes(field_id),
        ) else {
            return Ok(None);
        };
        self.read(|connection| {
            let live: i64 = connection.query_row(
                "SELECT COUNT(*) FROM locker_item i JOIN entity e ON e.id = i.id
                  WHERE i.id = ?1 AND e.deleted_at IS NULL",
                [item_bytes],
                |row| row.get(0),
            )?;
            if live != 1 {
                return Ok(None);
            }
            let Some(seq) = seq else {
                let mut statement = connection.prepare(
                    "SELECT value_blob, value_sealed, key_id FROM locker_item_field
                      WHERE id = ?1 AND item_id = ?2 AND kind = 'file'",
                )?;
                let mut rows = statement.query([field_bytes, item_bytes])?;
                return Ok(match rows.next()? {
                    Some(row) => Some(SealedFile {
                        blob: crate::blob::encode_hash(&row.get::<_, Vec<u8>>(0)?),
                        name: cell_of(row.get(1)?, row.get(2)?),
                    }),
                    None => None,
                });
            };
            let Some(state) = crate::history::version_state(connection, item_id, seq)? else {
                return Ok(None);
            };
            let row = state
                .get("locker_item_field")
                .and_then(serde_json::Value::as_array)
                .into_iter()
                .flatten()
                .find(|row| text_of(row, "id").as_deref() == Some(field_id));
            let Some(row) = row.filter(|row| text_of(row, "kind").as_deref() == Some("file"))
            else {
                return Ok(None);
            };
            let slot = format!("field:{field_id}");
            let blob: Option<String> = connection
                .query_row(
                    "SELECT blob FROM revision_blob WHERE entity_id = ?1 AND seq = ?2 AND slot = ?3",
                    rusqlite::params![item_bytes, seq, slot],
                    |row| Ok(crate::blob::encode_hash(&row.get::<_, Vec<u8>>(0)?)),
                )
                .optional()?;
            Ok(blob.map(|blob| SealedFile {
                blob,
                name: cell_of(text_of(row, "value_sealed"), text_of(row, "key_id")),
            }))
        })
    }

    /// One sealed field of a LIVE item as an EARLIER version held it, for a reveal of a changed
    /// secret. `None` when the item is not live or the version does not hold that `sealed` field;
    /// a one-time-code seed is never answered. The ciphertext is as the version kept it, bound to the same
    /// field id and key generation it was sealed with, so the core opens it with the same key
    /// and the same AAD as the live cell.
    ///
    /// # Errors
    /// A failed read.
    pub fn locker_sealed_earlier_cell(
        &self,
        item_id: &str,
        seq: i64,
        field_id: &str,
    ) -> crate::error::Result<Option<SealedItemCell>> {
        let Some(item_bytes) = crate::id::try_parse_id_bytes(item_id) else {
            return Ok(None);
        };
        self.read(|connection| {
            let live: i64 = connection.query_row(
                "SELECT COUNT(*) FROM locker_item i JOIN entity e ON e.id = i.id
                  WHERE i.id = ?1 AND e.deleted_at IS NULL",
                [item_bytes],
                |row| row.get(0),
            )?;
            if live != 1 {
                return Ok(None);
            }
            let Some(state) = crate::history::version_state(connection, item_id, seq)? else {
                return Ok(None);
            };
            let field = state
                .get("locker_item_field")
                .and_then(serde_json::Value::as_array)
                .into_iter()
                .flatten()
                .find(|row| text_of(row, "id").as_deref() == Some(field_id));
            Ok(match field {
                Some(row) if text_of(row, "kind").as_deref() == Some("sealed") => Some(cell_of(
                    text_of(row, "value_sealed"),
                    text_of(row, "key_id"),
                )),
                _ => None,
            })
        })
    }
}

fn text_of(row: &serde_json::Value, name: &str) -> Option<String> {
    row.get(name)
        .and_then(serde_json::Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn cell_of(ciphertext: Option<String>, key_id: Option<String>) -> SealedItemCell {
    let ciphertext = ciphertext.filter(|value| !value.is_empty());
    SealedItemCell {
        key_id: if ciphertext.is_some() { key_id } else { None },
        ciphertext,
    }
}

/// A sealed file as it is at rest: the hash of its `lkf1` bytes in the content store, and the
/// sealed cell holding its name and media type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedFile {
    pub blob: String,
    pub name: SealedItemCell,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file::Vault;

    struct Fixture {
        _dir: tempfile::TempDir,
        connection: rusqlite::Connection,
        vault_file: std::path::PathBuf,
    }

    /// A real vault file (the ladder head, which carries the whole Locker plane
    /// and the singleton `locker_key`), reopened on a plain writable
    /// connection with its generation named.
    fn founded() -> Fixture {
        let dir = tempfile::tempdir().expect("scratch dir");
        let vault_file = dir.path().join("vault").join("v1").join("vault.db");
        std::fs::create_dir_all(vault_file.parent().unwrap()).unwrap();
        Vault::create(&vault_file).unwrap().close().unwrap();
        let connection = rusqlite::Connection::open(&vault_file).unwrap();
        connection
            .execute_batch("PRAGMA foreign_keys = ON")
            .unwrap();
        connection
            .execute(
                "INSERT INTO locker_key (key_id, created_at) \
                 VALUES ('k-1', 1767225600000)",
                [],
            )
            .unwrap();
        Fixture {
            _dir: dir,
            connection,
            vault_file,
        }
    }

    fn insert_item(connection: &rusqlite::Connection, item_id: &str, password: &str, key_id: &str) {
        let item_bytes = crate::id::parse_id_bytes(item_id).unwrap();
        connection
            .execute(
                "INSERT INTO entity (id, kind, title, created_at, updated_at) \
                 VALUES (?1, 'locker_item', 'a login', 1767225600000, 1767225600000)",
                [item_bytes],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO locker_item (id, type) VALUES (?1, 'login')",
                [item_bytes],
            )
            .unwrap();
        let field_id = crate::commands::locker::field_id_of(item_id, "password");
        let field_bytes = crate::id::parse_id_bytes(&field_id).unwrap();
        connection
            .execute(
                "INSERT INTO locker_item_field \
                   (id, item_id, item_type, field_key, single, section, label, kind, value_sealed, \
                    created_at, updated_at, key_id, value_set_at) \
                 VALUES (?1, ?2, 'login', 'password', 1, '', 'Password', 'sealed', ?3, \
                         1767225600000, 1767225600000, ?4, 1767225600000)",
                rusqlite::params![field_bytes, item_bytes, password, key_id],
            )
            .unwrap();
    }

    #[test]
    fn a_second_generation_is_representable_for_rekeying() {
        let fixture = founded();
        let inserted = fixture
            .connection
            .execute(
                "INSERT INTO locker_key (key_id, created_at) \
                 VALUES ('k-2', 1767312000000)",
                [],
            )
            .expect("second key generation inserts without rebuilding locker_key");
        assert_eq!(inserted, 1);
    }

    /// THE FOUNDED `locker_key` IS ONE ROW (R-1047-D2): the table carries the generation's id
    /// and nothing that retires one, and its key is the singleton `id = 1` that makes a second row
    /// unrepresentable. The guard reads the survivor.
    #[test]
    fn the_founded_locker_key_names_one_generation_and_nothing_retires_it() {
        let fixture = founded();
        let (objects, columns, live) = (
            fixture
                .connection
                .prepare(
                    "SELECT name FROM sqlite_master
                      WHERE tbl_name = 'locker_key' AND sql IS NOT NULL ORDER BY name",
                )
                .unwrap()
                .query_map([], |row| row.get::<_, String>(0))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap(),
            fixture
                .connection
                .prepare("SELECT name FROM pragma_table_info('locker_key') ORDER BY cid")
                .unwrap()
                .query_map([], |row| row.get::<_, String>(0))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap(),
            live_locker_key_id(&fixture.connection).unwrap(),
        );
        assert_eq!(objects, ["locker_key"]);
        assert_eq!(
            columns,
            ["key_id", "created_at"],
            "no `id`, `retired_at`, or `failed_unlocks`"
        );
        assert_eq!(live.as_deref(), Some("k-1"));
    }

    #[test]
    fn a_ciphertext_opens_only_under_its_own_row_and_its_own_key_id() {
        let key = [21_u8; 32];
        let sealed = encrypt_under_locker_key(&key, "k-1", "item-1", "s3cret").unwrap();
        assert!(is_locker_ciphertext(&sealed));
        assert_eq!(
            decrypt_under_locker_key(&key, "k-1", "item-1", &sealed).unwrap(),
            "s3cret"
        );
        // Wrong row, wrong key generation, wrong key — three distinct mistakes,
        // one answer.
        assert!(decrypt_under_locker_key(&key, "k-1", "item-2", &sealed).is_err());
        assert!(decrypt_under_locker_key(&key, "k-2", "item-1", &sealed).is_err());
        assert!(decrypt_under_locker_key(&[22_u8; 32], "k-1", "item-1", &sealed).is_err());
    }

    #[test]
    fn a_plaintext_that_merely_starts_with_the_prefix_is_not_ciphertext() {
        assert!(!is_locker_ciphertext("lk1:hunter2"));
        assert!(!is_locker_ciphertext("lk1:"));
        assert!(!is_locker_ciphertext("lk1:AAAA"));
        assert!(!is_locker_ciphertext(&format!("lk1:{}", "-".repeat(40))));
        assert!(!is_locker_ciphertext("no prefix at all"));
    }

    #[test]
    fn a_write_under_a_generation_that_is_not_live_is_refused_as_stale_not_stored() {
        let fixture = founded();
        assert!(assert_live_locker_key_id(&fixture.connection, "k-1").is_ok());
        let error = assert_live_locker_key_id(&fixture.connection, "k-0").unwrap_err();
        assert_eq!(error.code(), Some(LockerKeyErrorCode::StaleKeyId));
        assert!(error.to_string().contains("re-enter this secret"));
    }

    /// A SEALED CELL DEPENDS ON `K` AND ON NOTHING ELSE IN THE FILE
    /// (#1020, D-1020-R4; #1047, D-6).
    ///
    /// Read the vault file with `K` withheld, and every `lk1:` cell must fail
    /// to open under everything the file itself says about its key plane — the
    /// generation id, a zero key. `K` lives only in the core's memory, so this
    /// is the whole of what a copy of the file (a backup restored anywhere, a
    /// stolen disk) offers towards a secret.
    #[test]
    fn the_vault_file_does_not_reveal_a_cell_without_k() {
        let fixture = founded();
        let key = [0x5a_u8; LOCKER_KEY_BYTES];
        let secrets = ["s3cret", "otp-seed-bytes", "4111111111111111"];
        for (index, plaintext) in secrets.iter().enumerate() {
            let item = crate::test_ids::uuid(index as u64 + 1);
            let field_id = crate::commands::locker::field_id_of(&item, "password");
            let sealed = encrypt_under_locker_key(&key, "k-1", &field_id, plaintext).unwrap();
            insert_item(&fixture.connection, &item, &sealed, "k-1");
        }
        drop(fixture.connection);

        let stolen = rusqlite::Connection::open(&fixture.vault_file).unwrap();
        let mut statement = stolen
            .prepare("SELECT id, value_sealed, key_id FROM locker_item_field ORDER BY id")
            .unwrap();
        let cells = statement
            .query_map([], |row| {
                Ok((
                    crate::id::get_id(row, 0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .unwrap()
            .collect::<std::result::Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(cells.len(), secrets.len());

        let candidates: Vec<Vec<u8>> = vec![[0_u8; 32].to_vec(), b"k-1".to_vec()];
        for (field_id, cell, stamped) in &cells {
            assert!(
                is_locker_ciphertext(cell),
                "{field_id} must be stored as ciphertext, not plaintext"
            );
            for plaintext in secrets {
                assert!(
                    !cell.contains(plaintext),
                    "{field_id}'s cell must not carry its plaintext"
                );
            }
            for candidate in &candidates {
                assert!(
                    decrypt_under_locker_key(candidate, stamped, field_id, cell).is_err(),
                    "{field_id} opened under a key that is not K"
                );
            }
            // …and it DOES open under `K`, so the refusals above are not vacuous.
            assert!(decrypt_under_locker_key(&key, stamped, field_id, cell).is_ok());
        }
        let raw = std::fs::read(&fixture.vault_file).unwrap();
        for plaintext in secrets {
            assert!(
                !raw.windows(plaintext.len())
                    .any(|w| w == plaintext.as_bytes()),
                "the vault file's bytes must not contain {plaintext}"
            );
        }
    }
}
