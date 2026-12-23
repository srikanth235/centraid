//! THE ORIGINALS THIS DEVICE HOLDS, AND THE SHARE OF THEM A MEMBER KEPT
//! (#1029, the photos port — v0's `photos-library-pins.ts` and
//! `free-up-space.ts`).
//!
//! One question, asked of two places at once: which distinct ORIGINAL
//! byte objects are whole in this device's content store, and how many of those sit in
//! an album the member said to keep on this phone. The rows say which bytes are
//! an original and which album holds them; the store says whether the bytes are
//! here. Neither can answer alone, and the SQL half stays in this crate because
//! SQL is confined to it (`sql-confinement`).
//!
//! ## WHAT THIS DOES NOT COUNT
//!
//! There is no `freeable` total here. v0 offered to delete a phone's originals
//! only where a copy elsewhere was PROVED (`selectFreeUpCandidates`: a settled
//! `casAck` and a verified hash), and the proof on this device is a gateway's
//! acknowledgement of every part of an original, which the backup ledger
//! records and the vault never sees (#1080 ruling 7). So the releasable
//! originals are the phone core's answer over that ledger
//! (`crates/core/src/phone`, the `releasable` door), and this module gives it
//! the two facts only the rows hold: which originals sit in a kept album
//! ([`kept_hashes`]), and which asset rows a set of bytes belongs to
//! ([`assets_for_hashes`]).
//!
//! ## THE KEPT JOIN IS BY ALBUM MEMBERSHIP
//!
//! An album holds a photograph by a `contains` edge, and `edge_shape` allows no
//! other kind into an album, so the join needs no type test. A photograph's
//! `blob` is not unique (two photographs may offer the same bytes), so count each distinct still or
//! motion hash once. A kept album keeps a hash whenever any live photograph holding that hash as
//! its still or motion clip belongs to the album.
//! The Photos lane owns what an original means beyond these questions.
//!
//! ## WHAT NO PASS MAY FREE
//!
//! [`never_freed`] is the set of hashes the phone's "free up space" must never offer to delete: the
//! kept albums' originals and every **Locker sealed file**. A sealed file has no other copy but the
//! backup's, is not a photograph the member can fetch again from anywhere, and its bytes are the
//! Locker's own; they are always sent with a backup (`backup::files`, whatever the member's
//! exclusions) and are never freed from the phone.

use std::collections::BTreeSet;

use crate::error::Result;
use crate::file::Vault;
use rusqlite::OptionalExtension as _;

/// A count and the bytes it adds up to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Totals {
    pub count: u64,
    pub bytes: u64,
}

impl Totals {
    const fn add(self, bytes: u64) -> Self {
        Self {
            count: self.count + 1,
            bytes: self.bytes + bytes,
        }
    }
}

/// What [`census`] found.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OriginalsCensus {
    /// Every distinct still or motion original whose bytes are whole on this device.
    pub on_device: Totals,
    /// The part of [`Self::on_device`] that is in at least one kept album.
    /// Counted once however many kept albums hold it.
    pub kept: Totals,
}

/// **Count the originals on this device, and the kept share of them.**
///
/// `kept_albums` is the member's list of albums whose originals stay on this
/// phone. An id naming no album — one deleted since, whose pin outlived it so a
/// restore brings the promise back with the album — matches no entry and
/// changes nothing.
///
/// `Ok(None)` when no content store is attached: a vault with no byte door
/// cannot say what is on the disk, and "0 originals here" would be a claim
/// about a store nobody asked. A shell draws that as "not counted", never as
/// zero.
///
/// **Live rows only.** A trashed photograph's bytes are still here until the
/// purge takes them, and that purge is the trash's own promise with its own
/// window; counting them here would offer the same bytes to two verbs.
///
/// # Errors
/// [`crate::error::VaultError`] for anything SQLite refused, or a store that
/// could not list what it holds.
pub fn census(vault: &Vault, kept_albums: &BTreeSet<String>) -> Result<Option<OriginalsCensus>> {
    let Some(store) = vault.blobs() else {
        return Ok(None);
    };
    // ONE LISTING AND NOT ONE LOOKUP PER ROW. A camera roll is tens of
    // thousands of photographs, and `ids()` is one round trip to the store's
    // actor where `has()` per row would be one each.
    let held = store
        .ids()
        .map_err(|error| crate::error::VaultError::Invariant {
            context: format!("the content store could not list what it holds: {error}"),
        })?;
    let kept_hex_json = serde_json::to_string(
        &kept_albums
            .iter()
            .filter_map(|id| crate::id::try_parse_id_bytes(id).map(hex::encode))
            .collect::<Vec<_>>(),
    )
    .unwrap_or_else(|_| "[]".to_owned());
    let rows: Vec<(String, i64, bool)> = vault.read(|connection| {
        let mut statement = connection.prepare(
            "WITH originals(hash) AS (
                   SELECT p.blob
                     FROM photo p JOIN entity e ON e.id = p.id
                    WHERE e.deleted_at IS NULL
                   UNION
                   SELECT p.motion_blob
                     FROM photo p JOIN entity e ON e.id = p.id
                    WHERE e.deleted_at IS NULL AND p.motion_blob IS NOT NULL
               )
               SELECT o.hash, b.size,
                      EXISTS (
                          SELECT 1
                            FROM photo p JOIN entity e ON e.id = p.id
                            JOIN edge g ON g.rel = 'contains' AND g.to_id = p.id
                           WHERE e.deleted_at IS NULL
                             AND g.from_id IN (SELECT unhex(value) FROM json_each(?1))
                             AND (p.blob = o.hash OR p.motion_blob = o.hash)
                      )
                 FROM originals o JOIN blob b ON b.hash = o.hash",
        )?;
        let rows = statement.query_map([kept_hex_json], |row| {
            Ok((
                crate::blob::encode_hash(&row.get::<_, Vec<u8>>(0)?),
                row.get(1)?,
                row.get::<_, i64>(2)? != 0,
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })?;
    let mut census = OriginalsCensus::default();
    for (hash, bytes, kept) in rows {
        if !held.contains(&hash) {
            continue;
        }
        let bytes = u64::try_from(bytes).unwrap_or(0);
        census.on_device = census.on_device.add(bytes);
        if kept {
            census.kept = census.kept.add(bytes);
        }
    }
    Ok(Some(census))
}

/// The content hashes of every live photograph in at least one of
/// `kept_albums`: originals the member said to keep on this phone, which no
/// verb may offer to delete from it.
///
/// # Errors
/// [`crate::error::VaultError`] for anything SQLite refused.
pub fn kept_hashes(vault: &Vault, kept_albums: &BTreeSet<String>) -> Result<BTreeSet<String>> {
    if kept_albums.is_empty() {
        return Ok(BTreeSet::new());
    }
    let kept_hex_json = serde_json::to_string(
        &kept_albums
            .iter()
            .filter_map(|id| crate::id::try_parse_id_bytes(id).map(hex::encode))
            .collect::<Vec<_>>(),
    )
    .unwrap_or_else(|_| "[]".to_owned());
    vault.read(|connection| {
        let mut statement = connection.prepare(
            "SELECT p.blob
               FROM photo p
               JOIN entity e ON e.id = p.id
               JOIN edge g ON g.rel = 'contains' AND g.to_id = p.id
              WHERE e.deleted_at IS NULL
                AND g.from_id IN (SELECT unhex(value) FROM json_each(?1))
             UNION
             SELECT p.motion_blob
               FROM photo p
               JOIN entity e ON e.id = p.id
               JOIN edge g ON g.rel = 'contains' AND g.to_id = p.id
              WHERE e.deleted_at IS NULL AND p.motion_blob IS NOT NULL
                AND g.from_id IN (SELECT unhex(value) FROM json_each(?1))",
        )?;
        let rows = statement.query_map([kept_hex_json], |row| {
            Ok(crate::blob::encode_hash(&row.get::<_, Vec<u8>>(0)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<BTreeSet<_>>>()?)
    })
}

/// The hashes no pass may free from this phone: the originals [`kept_hashes`] names and every
/// Locker sealed file ([`crate::blob::sealed_hashes`]).
///
/// # Errors
/// [`crate::error::VaultError`] for anything SQLite refused.
pub fn never_freed(vault: &Vault, kept_albums: &BTreeSet<String>) -> Result<BTreeSet<String>> {
    let mut never = kept_hashes(vault, kept_albums)?;
    never.extend(vault.read(crate::blob::sealed_hashes)?);
    Ok(never)
}

pub fn size_of(vault: &Vault, hash: &[u8; 32]) -> Result<Option<u64>> {
    vault.read(|connection| {
        Ok(connection
            .query_row(
                "SELECT size FROM blob WHERE hash = ?1",
                [hash.as_slice()],
                |row| row.get::<_, i64>(0),
            )
            .optional()?
            .and_then(|size| u64::try_from(size).ok()))
    })
}

/// The asset rows whose bytes, or whose preview or thumbnail, are any of `hashes` (64 lowercase
/// hex each), live or trashed: the ids a grid is keyed by, for the change event that
/// tells it bytes arrived or left (`ChangeFeed::blobs_arrived`).
///
/// # Errors
/// [`crate::error::VaultError`] for anything SQLite refused.
pub fn assets_for_hashes(vault: &Vault, hashes: &[String]) -> Result<Vec<String>> {
    let decoded: Vec<rusqlite::types::Value> = hashes
        .iter()
        .filter_map(|h| {
            crate::blob::decode_hash(h).map(|b| rusqlite::types::Value::Blob(b.to_vec()))
        })
        .collect();
    if decoded.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders = (1..=decoded.len())
        .map(|i| format!("?{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "SELECT p.id FROM photo p WHERE p.blob IN ({placeholders})
         UNION
         SELECT p.id FROM photo p JOIN derivative d ON d.blob = p.blob WHERE d.out IN ({placeholders})
         ORDER BY 1"
    );
    vault.read(|connection| {
        let mut statement = connection.prepare(&sql)?;
        let rows = statement.query_map(rusqlite::params_from_iter(decoded.iter()), |row| {
            crate::id::get_id(row, 0)
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

/// The LIVE asset wrapping each of `hashes` (64 lowercase hex each), as
/// `(hash, asset_id)`: a trashed asset is not an answer, and neither is a hash
/// the vault holds no content row for (#1127, A20 — an edit made in place
/// names the asset it is an edit of, and a trashed or absent one is not
/// something to name).
///
/// # Errors
/// [`crate::error::VaultError`] for anything SQLite refused.
pub fn live_assets_for_hashes(vault: &Vault, hashes: &[String]) -> Result<Vec<(String, String)>> {
    let decoded: Vec<rusqlite::types::Value> = hashes
        .iter()
        .filter_map(|h| {
            crate::blob::decode_hash(h).map(|b| rusqlite::types::Value::Blob(b.to_vec()))
        })
        .collect();
    if decoded.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders = (1..=decoded.len())
        .map(|i| format!("?{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "SELECT p.blob, p.id
           FROM photo p
           JOIN entity e ON e.id = p.id
          WHERE e.deleted_at IS NULL
            AND p.blob IN ({placeholders})
          ORDER BY p.id"
    );
    vault.read(|connection| {
        let mut statement = connection.prepare(&sql)?;
        let rows = statement.query_map(rusqlite::params_from_iter(decoded.iter()), |row| {
            Ok((
                crate::blob::encode_hash(&row.get::<_, Vec<u8>>(0)?),
                crate::id::get_id(row, 1)?,
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}
