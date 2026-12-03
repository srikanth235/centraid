//! Every file the vault knows by hash, as the phone backs it up (#1080, "The
//! phone core").
//!
//! A backup pass needs to know of each file whether it is an original or a
//! derivative (a thumbnail crosses on any link, an original by the member's
//! rule), whether it is a moving image (a video's original never crosses a
//! metered link), what the vault reads it as, and how recent it is (newest
//! first, so the photograph just taken is safe before last year's). The SQL
//! stays here because SQL is confined to this crate.
//!
//! **Which columns rent a blob is the schema's** ([`renting_columns`]; [`RENTERS`] says whose a row
//! is), and a Locker sealed file is flagged ([`ContentFile::sealed`]): opaque, always an original,
//! never excluded.
//!
//! **A file is a `blob` row** ([#1135](https://github.com/srikanth235/centraid/issues/1135)):
//! the originals and, because `derivative.out` is a foreign key into `blob`,
//! every thumbnail, preview and poster. A body kept in a row (a note's text) is
//! not a blob: it is the vault file's own and travels in every snapshot of it.
//! A purged document's blob row was collected with it, so its bytes are the
//! store's to reclaim and are listed nowhere; a trashed one's are listed until
//! the committed purge, because trash keeps its reference alive
//! ([`content_files`]).

use super::naming::PlaintextHash;
use super::{Result, invariant};
use crate::file::Vault;

#[cfg(feature = "backup-measurements")]
pub mod measurements {
    use std::sync::atomic::AtomicUsize;
    pub static INVENTORY: AtomicUsize = AtomicUsize::new(0);
    pub static CHUNK_QUERIES: AtomicUsize = AtomicUsize::new(0);

    pub fn missing_photos(vault: &crate::Vault, count: usize) -> crate::error::Result<()> {
        photo_rows(vault, count, 1_048_576)
    }

    pub fn photo_rows(vault: &crate::Vault, count: usize, size: i64) -> crate::error::Result<()> {
        let now = vault.clock().now_text();
        let ms = vault.clock().now_ms();
        vault.commit(|tx| {
            let mut insert = tx
                .connection()
                .prepare("INSERT INTO blob(hash,size) VALUES (?1,?2)")?;
            let mut photo = tx.connection().prepare(
                "INSERT INTO photo(id,blob,media_type,form,effective_at)
                 VALUES (?1,?2,'image/jpeg','photo',?3)",
            )?;
            for index in 0..count {
                let id = vault.ids().next();
                let h = blake3::hash(&(index as u64).to_le_bytes());
                tx.insert_entity(&id, crate::model::Kind::Photo, "", &now)?;
                insert.execute(rusqlite::params![h.as_bytes().as_slice(), size])?;
                photo.execute(rusqlite::params![
                    crate::id::parse_id_bytes(&id)?,
                    h.as_bytes().as_slice(),
                    ms
                ])?;
            }
            Ok(())
        })?;
        Ok(())
    }
}

/// One file the vault knows by hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentFile {
    pub h: PlaintextHash,
    pub len: u64,
    /// What the vault reads the bytes as: the media type the row that rents
    /// them states, or the derivative's own.
    pub media_type: String,
    /// `None` for an original; `thumb`, `preview` or `poster` for a derivative.
    pub variant: Option<String>,
    /// A moving image: its media type is a video's.
    pub video: bool,
    /// When the row that holds the bytes was made, as it stores it; empty for
    /// bytes whose renter does not say.
    pub created_at: String,
    /// A Locker sealed file: bytes already encrypted under the Locker key. Always part of a backup,
    /// whatever the member's exclusions, never freed from the phone, and no derivative is made from
    /// it, so it is never a [`Self::variant`] and never a video (its media type is sealed with it).
    pub sealed: bool,
}

pub fn library_generation(vault: &Vault) -> u64 {
    vault.blob_track.get().generation
}

pub fn library_coverage(
    vault: &Vault,
    mut held: impl FnMut(&PlaintextHash) -> bool,
    waiting: &std::collections::BTreeSet<String>,
) -> Result<(u64, u64)> {
    let counts = vault.read(|db| {
        let mut query = db.prepare(
            "SELECT s.device_id, s.external_id, p.blob, p.motion_blob
             FROM source s JOIN photo p ON p.id = s.entity_id
             WHERE s.system = 'camera_roll'",
        )?;
        let rows = query.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, [u8; 32]>(2)?,
                row.get::<_, Option<[u8; 32]>>(3)?,
            ))
        })?;
        let mut assets = std::collections::BTreeMap::new();
        let mut unseen = waiting.clone();
        for row in rows {
            #[cfg(feature = "backup-measurements")]
            measurements::INVENTORY.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let (device, id, original, motion) = row?;
            let asset = id.split_once('#').map_or(id.as_str(), |(prefix, _)| prefix);
            unseen.remove(asset);
            let (primary, whole) = assets
                .entry((device, asset.to_owned()))
                .or_insert((false, true));
            *primary |= asset == id;
            *whole &= !waiting.contains(asset)
                && held(&PlaintextHash::from_bytes(original))
                && motion.is_none_or(|m| held(&PlaintextHash::from_bytes(m)));
        }
        let complete = assets
            .values()
            .filter(|(primary, whole)| *primary && *whole)
            .count();
        Ok(((assets.len() + unseen.len()) as u64, complete as u64))
    })?;
    Ok(counts)
}

impl ContentFile {
    /// An original: the bytes a member took, made or received.
    #[must_use]
    pub const fn is_original(&self) -> bool {
        self.variant.is_none()
    }
}

/// Every claimed blob, including trash until its purge commits.
///
/// # Errors
/// A vault read failure or invalid blob metadata.
pub fn content_files(vault: &Vault) -> Result<Vec<ContentFile>> {
    vault.read(|connection| Ok(content_files_on(connection)))?
}

/// [`content_files`] read directly on `connection` (used by pinned read transactions without
/// locking [`Vault`]).
///
/// # Errors
/// As [`content_files`].
pub fn content_files_on(connection: &rusqlite::Connection) -> Result<Vec<ContentFile>> {
    for (table, column) in renting_columns(connection)? {
        if !(RENTERS.iter().any(|(t, c, _)| *t == table && *c == column)
            || table == "derivative" && column == "out")
        {
            return Err(invariant(format!("unknown blob owner {table}.{column}")));
        }
    }
    type Row = (
        Vec<u8>,
        i64,
        Option<String>,
        Option<String>,
        Option<i64>,
        bool,
    );
    let rows: Vec<Row> = (|| -> rusqlite::Result<Vec<Row>> {
        let mut statement = connection.prepare(&format!(
            "{} ORDER BY 5 DESC, variant IS NOT NULL, 1",
            select_files()
        ))?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
            ))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
    })()?;
    #[cfg(feature = "backup-measurements")]
    measurements::INVENTORY.fetch_add(rows.len(), std::sync::atomic::Ordering::Relaxed);
    let mut out = Vec::with_capacity(rows.len());
    for (hash_bytes, size, variant, media_type, created_at_ms, sealed) in rows {
        let hash = crate::blob::encode_hash(&hash_bytes);
        let h = PlaintextHash::from_hex(&hash)
            .map_err(|_| invariant(format!("a blob's hash `{hash}` cannot be named")))?;
        let len = u64::try_from(size)
            .map_err(|_| invariant(format!("blob `{hash}` has a negative size")))?;
        let (media_type, variant, video) = read_as(media_type, variant, sealed);
        out.push(ContentFile {
            h,
            len,
            media_type,
            variant,
            video,
            created_at: created_at_ms
                .map(crate::clock::format_iso_ms)
                .unwrap_or_default(),
            sealed,
        });
    }
    Ok(out)
}

/// The query behind [`content_files_on`]: one row per blob,
/// `(hash, size, variant, media type, taken, sealed)`.
fn select_files() -> String {
    format!(
        "SELECT b.hash, b.size,
                (SELECT variant FROM derivative WHERE out = b.hash LIMIT 1) AS variant,
                COALESCE((SELECT 'video/quicktime' FROM photo WHERE motion_blob = b.hash LIMIT 1),
                         (SELECT media_type FROM derivative WHERE out = b.hash LIMIT 1),
                         (SELECT media_type FROM photo WHERE blob = b.hash LIMIT 1),
                         (SELECT media_type FROM document WHERE blob = b.hash LIMIT 1),
                         (SELECT media_type FROM revision_blob WHERE blob = b.hash AND media_type IS NOT NULL LIMIT 1)),
                COALESCE((SELECT p.taken_at FROM derivative dv JOIN photo p ON p.blob = dv.blob
                           WHERE dv.out = b.hash LIMIT 1),
                         (SELECT created_at FROM derivative WHERE out = b.hash LIMIT 1),
                         (SELECT COALESCE(p.taken_at, e.created_at) FROM photo p JOIN entity e ON e.id = p.id
                           WHERE p.blob = b.hash LIMIT 1),
                         (SELECT e.created_at FROM document d JOIN entity e ON e.id = d.id
                           WHERE d.blob = b.hash LIMIT 1),
                         (SELECT r.at FROM revision_blob rb JOIN revision r ON r.entity_id = rb.entity_id AND r.seq = rb.seq
                           WHERE rb.blob = b.hash LIMIT 1)),
                {sealed}
           FROM blob b",
        sealed = crate::blob::sealed_condition("b.hash"),
    )
}

/// What the vault reads a file as. A sealed file is read as opaque bytes whatever else names its
/// hash (its real name and type are sealed inside the Locker item), is no one's derivative and is
/// never a moving image, so no exclusion of videos reaches it.
fn read_as(
    media_type: Option<String>,
    variant: Option<String>,
    sealed: bool,
) -> (String, Option<String>, bool) {
    if sealed {
        return ("application/octet-stream".to_owned(), None, false);
    }
    let media_type = media_type.unwrap_or_else(|| "application/octet-stream".to_owned());
    let video = media_type.trim().to_ascii_lowercase().starts_with("video/");
    (media_type, variant, video)
}

/// Blob references and their owning entity columns. Derivatives belong to their original.
pub const RENTERS: &[(&str, &str, &str)] = &[
    ("document", "blob", "id"),
    // A sealed file is a field of its item (I7); an earlier version names every blob it held
    // through `revision_blob` (B3).
    ("locker_item_field", "value_blob", "item_id"),
    ("message_attachment", "thumb", "thread_id"),
    ("note_asset", "blob", "note_id"),
    ("person", "avatar", "id"),
    ("photo", "blob", "id"),
    ("photo", "motion_blob", "id"),
    ("revision_blob", "blob", "entity_id"),
];

/// The columns that keep a blob alive, read from the file: every plain (not cascading) reference
/// into `blob(hash)`, as `(table, column)`, `derivative.out` included.
///
/// # Errors
/// SQLite's refusal.
pub fn renting_columns(
    connection: &rusqlite::Connection,
) -> crate::error::Result<std::collections::BTreeSet<(String, String)>> {
    Ok(crate::blob::references(connection)?
        .into_iter()
        .filter(|reference| reference.keeps_alive)
        .map(|reference| (reference.table, reference.column))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hash(bytes: &[u8]) -> PlaintextHash {
        PlaintextHash::from_hex(&crate::blob::content_digest(bytes)).expect("a digest is a hash")
    }

    fn founded() -> (tempfile::TempDir, Vault) {
        let dir = tempfile::tempdir().expect("a directory");
        let vault = Vault::create(dir.path().join("vault.db")).expect("a vault");
        vault.found("Household", "Ada").expect("founds");
        (dir, vault)
    }

    #[test]
    fn a_trashed_original_is_a_file_and_a_collected_one_is_not() {
        let (_dir, vault) = founded();
        let (original, thumb) = (hash(b"a photograph"), hash(b"its thumbnail"));
        let now_ms = vault.clock().now_ms();
        let now = crate::clock::format_iso_ms(now_ms);
        let id = vault.ids().next();
        let id_bytes = crate::id::parse_id_bytes(&id).expect("id bytes");
        vault
            .commit(|tx| {
                let c = tx.connection();
                crate::blob::stage(c, &original.to_hex(), 12)?;
                tx.insert_entity(&id, crate::model::Kind::Photo, "", &now)?;
                c.execute(
                    "INSERT INTO photo (id, blob, media_type, form, effective_at) VALUES (?1, ?2, 'image/jpeg', 'photo', ?3)",
                    rusqlite::params![id_bytes, original.as_bytes().as_slice(), now_ms],
                )?;
                crate::blob::write_derivative(
                    c,
                    &now,
                    &original.to_hex(),
                    "thumb",
                    Some((&thumb.to_hex(), 30, "image/jpeg")),
                    None,
                )?;
                c.execute(
                    "UPDATE entity SET deleted_at = ?2, purge_at = ?3
                      WHERE id = ?1",
                    rusqlite::params![
                        id_bytes,
                        now_ms,
                        crate::clock::parse_iso_ms("9999-12-31T00:00:00.000Z").unwrap()
                    ],
                )?;
                Ok(())
            })
            .expect("commits");
        assert_eq!(content_files(&vault).expect("reads").len(), 2);
        vault
            .commit(|tx| {
                tx.connection().execute(
                    "UPDATE entity SET purge_at = ?2 WHERE id = ?1",
                    rusqlite::params![
                        id_bytes,
                        crate::clock::parse_iso_ms("2000-01-01T00:00:00.000Z").unwrap()
                    ],
                )?;
                Ok(())
            })
            .expect("lapses");
        assert_eq!(content_files(&vault).expect("reads").len(), 2);
        vault
            .commit(|tx| {
                tx.connection()
                    .execute("DELETE FROM entity WHERE id = ?1", [id_bytes])?;
                Ok(())
            })
            .expect("purges");
        assert_eq!(vault.collect_blobs().expect("collects").len(), 2);
        assert!(content_files(&vault).expect("reads").is_empty());
        assert_eq!(
            vault
                .read(|c| Ok(c.query_row("SELECT count(*) FROM blob", [], |r| r.get::<_, i64>(0))?))
                .expect("reads"),
            0
        );
    }

    #[test]
    fn an_original_and_its_poster_are_two_files_newest_first() {
        let (_dir, vault) = founded();
        let (original, poster) = (hash(b"a film"), hash(b"its poster"));
        let now = vault.clock().now_text();
        let id = vault.ids().next();
        let id_bytes = crate::id::parse_id_bytes(&id).expect("id bytes");
        vault
            .commit(|tx| {
                let c = tx.connection();
                crate::blob::stage(c, &original.to_hex(), 9000)?;
                tx.insert_entity(&id, crate::model::Kind::Photo, "", "2026-01-01T00:00:00.000Z")?;
                c.execute(
                    "INSERT INTO photo (id, blob, media_type, form, effective_at) VALUES (?1, ?2, 'video/mp4', 'video', ?3)",
                    rusqlite::params![
                        id_bytes,
                        original.as_bytes().as_slice(),
                        crate::clock::parse_iso_ms("2026-01-01T00:00:00.000Z").unwrap()
                    ],
                )?;
                crate::blob::write_derivative(
                    c,
                    "2026-02-01T00:00:00.000Z",
                    &original.to_hex(),
                    "poster",
                    Some((&poster.to_hex(), 30, "image/jpeg")),
                    None,
                )?;
                let _ = now;
                Ok(())
            })
            .expect("commits");
        let files = content_files(&vault).expect("reads");
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].h, poster, "newest first");
        assert_eq!(files[0].variant.as_deref(), Some("poster"));
        assert!(!files[0].video, "a poster is a picture");
        assert_eq!(files[1].h, original);
        assert!(files[1].is_original() && files[1].video);
        assert_eq!(files[1].len, 9000);
    }

    #[test]
    fn photo_taken_at_orders_capture_time_and_propagates_to_derivatives() {
        let (_dir, vault) = founded();
        let (moon_orig, moon_thumb, recent_orig) = (
            hash(b"moon landing"),
            hash(b"moon thumb"),
            hash(b"recent photo"),
        );
        let id_moon = vault.ids().next();
        let id_recent = vault.ids().next();
        let id_moon_bytes = crate::id::parse_id_bytes(&id_moon).expect("id bytes");
        let id_recent_bytes = crate::id::parse_id_bytes(&id_recent).expect("id bytes");
        let moon_ms = crate::clock::parse_iso_ms("1969-07-20T20:17:40.000Z").unwrap();
        let recent_ms = crate::clock::parse_iso_ms("2025-06-01T12:00:00.000Z").unwrap();
        vault
            .commit(|tx| {
                let c = tx.connection();
                crate::blob::stage(c, &moon_orig.to_hex(), 100)?;
                tx.insert_entity(
                    &id_moon,
                    crate::model::Kind::Photo,
                    "",
                    "2026-11-24T12:00:00.000Z",
                )?;
                c.execute(
                    "INSERT INTO photo (id, blob, media_type, form, taken_at, effective_at)
                     VALUES (?1, ?2, 'image/jpeg', 'photo', ?3, ?3)",
                    rusqlite::params![id_moon_bytes, moon_orig.as_bytes().as_slice(), moon_ms],
                )?;
                crate::blob::write_derivative(
                    c,
                    "2026-11-24T12:00:01.000Z",
                    &moon_orig.to_hex(),
                    "thumb",
                    Some((&moon_thumb.to_hex(), 30, "image/jpeg")),
                    None,
                )?;

                crate::blob::stage(c, &recent_orig.to_hex(), 200)?;
                tx.insert_entity(
                    &id_recent,
                    crate::model::Kind::Photo,
                    "",
                    "2026-11-23T12:00:00.000Z",
                )?;
                c.execute(
                    "INSERT INTO photo (id, blob, media_type, form, taken_at, effective_at)
                     VALUES (?1, ?2, 'image/jpeg', 'photo', ?3, ?3)",
                    rusqlite::params![
                        id_recent_bytes,
                        recent_orig.as_bytes().as_slice(),
                        recent_ms
                    ],
                )?;
                Ok(())
            })
            .expect("commits");

        let files = content_files(&vault).expect("reads");
        assert_eq!(files.len(), 3);
        assert_eq!(files[0].h, recent_orig);
        assert_eq!(files[0].created_at, "2025-06-01T12:00:00.000Z");
        // Moon photo and its derivative both carry 1969-07-20T20:17:40.000Z and sort after 2025.
        assert_eq!(files[1].h, moon_orig);
        assert_eq!(files[1].created_at, "1969-07-20T20:17:40.000Z");
        assert_eq!(files[2].h, moon_thumb);
        assert_eq!(files[2].created_at, "1969-07-20T20:17:40.000Z");
    }
}
