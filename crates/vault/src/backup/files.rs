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
    validate_renters(connection)?;
    type Row = (
        Vec<u8>,
        i64,
        Option<String>,
        Option<String>,
        Option<i64>,
        bool,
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
                row.get(6)?,
            ))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
    })()?;
    let mut out = Vec::with_capacity(rows.len());
    for (hash_bytes, size, variant, media_type, created_at_ms, sealed, forbid_metered) in rows {
        let hash = crate::blob::encode_hash(&hash_bytes);
        let h = PlaintextHash::from_hex(&hash)
            .map_err(|_| invariant(format!("a blob's hash `{hash}` cannot be named")))?;
        let len = u64::try_from(size)
            .map_err(|_| invariant(format!("blob `{hash}` has a negative size")))?;
        let (media_type, variant, _) = read_as(media_type, variant, sealed);
        let video = forbid_metered;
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
    format!("{OWNER_CTE}
        SELECT b.hash,b.size,
         (SELECT variant FROM derivative WHERE out=b.hash LIMIT 1) AS variant,
         COALESCE((SELECT media_type FROM all_owners WHERE hash=b.hash ORDER BY is_sealed DESC,owner_kind DESC LIMIT 1),'application/octet-stream'),
         COALESCE((SELECT max(p.taken_at) FROM derivative d JOIN photo p ON p.blob=d.blob OR p.motion_blob=d.blob OR p.companion_blob=d.blob WHERE d.out=b.hash),
                  (SELECT max(created_at) FROM derivative WHERE out=b.hash),
                  (SELECT max(priority_ts_ms) FROM all_owners WHERE hash=b.hash)),
         EXISTS(SELECT 1 FROM all_owners WHERE hash=b.hash AND is_sealed=1),
         EXISTS(SELECT 1 FROM all_owners WHERE hash=b.hash AND is_video=1 AND is_sealed=0)
        FROM blob b")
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
    ("photo", "companion_blob", "id"),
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlobOwner {
    pub owner_id: [u8; 16],
    pub slot: String,
    pub hash: PlaintextHash,
    pub owner_kind: u8,
    pub media_type: String,
    pub is_video: bool,
    pub is_sealed: bool,
    pub priority_ts_ms: i64,
}

const OWNER_CTE: &str = "WITH owners AS (
 SELECT d.id owner_id,'blob' slot,d.blob hash,0 owner_kind,d.media_type media_type,
        lower(d.media_type) LIKE 'video/%' is_video,0 is_sealed,e.created_at priority_ts_ms
 FROM document d JOIN entity e ON e.id=d.id
 UNION ALL
 SELECT n.note_id,'asset:'||lower(hex(n.id)),n.blob,1,n.media_type,
        lower(n.media_type) LIKE 'video/%',0,e.created_at
 FROM note_asset n JOIN entity e ON e.id=n.note_id
 UNION ALL
 SELECT p.id,'blob',p.blob,2,p.media_type,p.form='video',0,COALESCE(p.taken_at,e.created_at)
 FROM photo p JOIN entity e ON e.id=p.id
 UNION ALL
 SELECT p.id,'motion',p.motion_blob,2,'image/live-photo',0,0,COALESCE(p.taken_at,e.created_at)
 FROM photo p JOIN entity e ON e.id=p.id WHERE p.motion_blob IS NOT NULL
 UNION ALL
 SELECT p.id,'companion',p.companion_blob,2,COALESCE(p.companion_media_type,'image/x-raw'),0,0,COALESCE(p.taken_at,e.created_at)
 FROM photo p JOIN entity e ON e.id=p.id WHERE p.companion_blob IS NOT NULL
 UNION ALL
 SELECT f.item_id,'field:'||lower(hex(f.id)),f.value_blob,3,'application/octet-stream',0,1,e.created_at
 FROM locker_item_field f JOIN entity e ON e.id=f.item_id WHERE f.value_blob IS NOT NULL
 UNION ALL
 SELECT p.id,'avatar',p.avatar,4,'image/jpeg',0,0,e.created_at
 FROM person p JOIN entity e ON e.id=p.id WHERE p.avatar IS NOT NULL
 UNION ALL
 SELECT a.thread_id,'message:'||a.ordinal||':'||a.position,a.thumb,5,'image/jpeg',0,0,e.created_at
 FROM message_attachment a JOIN entity e ON e.id=a.thread_id WHERE a.thumb IS NOT NULL
 UNION ALL
 SELECT r.entity_id,'revision:'||r.seq||':'||r.slot,r.blob,6,
        CASE WHEN r.slot LIKE 'field:%' THEN 'application/octet-stream' ELSE COALESCE(r.media_type,'application/octet-stream') END,
        r.slot NOT LIKE 'field:%' AND r.slot NOT LIKE '%motion%' AND lower(COALESCE(r.media_type,'')) LIKE 'video/%',
        r.slot LIKE 'field:%',v.at
 FROM revision_blob r JOIN revision v ON v.entity_id=r.entity_id AND v.seq=r.seq
), all_owners AS (
 SELECT * FROM owners
 UNION ALL
 SELECT o.owner_id,'preview:'||o.slot||':'||d.variant,d.out,7,COALESCE(d.media_type,'image/jpeg'),0,0,o.priority_ts_ms
 FROM derivative d JOIN owners o ON o.hash=d.blob WHERE d.out IS NOT NULL AND o.is_sealed=0
)
";
const OWNER_SELECT: &str = "SELECT owner_id,slot,hash,owner_kind,media_type,is_video,is_sealed,priority_ts_ms FROM all_owners";

fn read_owner(row: &rusqlite::Row<'_>) -> rusqlite::Result<BlobOwner> {
    let owner: Vec<u8> = row.get(0)?;
    let hash: Vec<u8> = row.get(2)?;
    let conversion = |column| {
        rusqlite::Error::InvalidColumnType(
            column,
            "blob identity".into(),
            rusqlite::types::Type::Blob,
        )
    };
    Ok(BlobOwner {
        owner_id: owner.as_slice().try_into().map_err(|_| conversion(0))?,
        slot: row.get(1)?,
        hash: PlaintextHash::from_bytes(hash.as_slice().try_into().map_err(|_| conversion(2))?),
        owner_kind: row.get(3)?,
        media_type: row.get(4)?,
        is_video: row.get(5)?,
        is_sealed: row.get(6)?,
        priority_ts_ms: row.get(7)?,
    })
}

pub fn owners_for_hash(
    connection: &rusqlite::Connection,
    hash: &PlaintextHash,
) -> Result<Vec<BlobOwner>> {
    let mut statement = connection.prepare(&owners_for_hash_query())?;
    Ok(statement
        .query_map([hash.as_bytes().as_slice()], read_owner)?
        .collect::<rusqlite::Result<_>>()?)
}

pub(crate) fn owners_for_hash_query() -> String {
    let mut query = format!("{OWNER_CTE}{OWNER_SELECT}");
    for (needle, column, has_where) in [
        (
            "FROM document d JOIN entity e ON e.id=d.id",
            "d.blob",
            false,
        ),
        (
            "FROM note_asset n JOIN entity e ON e.id=n.note_id",
            "n.blob",
            false,
        ),
        (
            "FROM photo p JOIN entity e ON e.id=p.id\n UNION ALL",
            "p.blob",
            false,
        ),
        (
            "FROM photo p JOIN entity e ON e.id=p.id WHERE p.motion_blob IS NOT NULL",
            "p.motion_blob",
            true,
        ),
        (
            "FROM photo p JOIN entity e ON e.id=p.id WHERE p.companion_blob IS NOT NULL",
            "p.companion_blob",
            true,
        ),
        (
            "FROM locker_item_field f JOIN entity e ON e.id=f.item_id WHERE f.value_blob IS NOT NULL",
            "f.value_blob",
            true,
        ),
        (
            "FROM person p JOIN entity e ON e.id=p.id WHERE p.avatar IS NOT NULL",
            "p.avatar",
            true,
        ),
        (
            "FROM message_attachment a JOIN entity e ON e.id=a.thread_id WHERE a.thumb IS NOT NULL",
            "a.thumb",
            true,
        ),
        (
            "FROM revision_blob r JOIN revision v ON v.entity_id=r.entity_id AND v.seq=r.seq",
            "r.blob",
            false,
        ),
    ] {
        let conjunction = if has_where { "AND" } else { "WHERE" };
        let predicate = format!(
            "{conjunction} ({column}=?1 OR {column} IN(SELECT blob FROM derivative WHERE out=?1))"
        );
        if needle.ends_with("\n UNION ALL") {
            let base = needle.trim_end_matches("\n UNION ALL");
            query = query.replace(needle, &format!("{base} {predicate}\n UNION ALL"));
        } else {
            query = query.replace(needle, &format!("{needle} {predicate}"));
        }
    }
    query = query
        .replace(" JOIN entity e ON", " CROSS JOIN entity e ON")
        .replace(" JOIN revision v ON", " CROSS JOIN revision v ON");
    format!("{query} WHERE hash=?1")
}

pub fn all_owners(connection: &rusqlite::Connection) -> Result<Vec<BlobOwner>> {
    validate_renters(connection)?;
    let mut statement = connection.prepare(&format!("{OWNER_CTE}{OWNER_SELECT}"))?;
    Ok(statement
        .query_map([], read_owner)?
        .collect::<rusqlite::Result<_>>()?)
}

pub fn visit_owners(
    connection: &rusqlite::Connection,
    mut visit: impl FnMut(BlobOwner) -> Result<()>,
) -> Result<()> {
    validate_renters(connection)?;
    let mut statement = connection.prepare(&format!("{OWNER_CTE}{OWNER_SELECT}"))?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        visit(read_owner(row)?)?;
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlobPolicy {
    pub tier: u8,
    pub must_backup: bool,
    pub forbid_metered: bool,
    pub priority_ts_ms: i64,
}

pub fn policy_for_owners(owners: &[BlobOwner], exclude_videos: bool) -> BlobPolicy {
    let forbid_metered = owners
        .iter()
        .any(|owner| owner.is_video && !owner.is_sealed);
    let required = owners.is_empty()
        || owners
            .iter()
            .any(|owner| owner.owner_kind != 2 || !owner.is_video || owner.is_sealed);
    BlobPolicy {
        tier: owners
            .iter()
            .map(|owner| match owner.owner_kind {
                7 => 0,
                2 => 2,
                _ => 1,
            })
            .min()
            .unwrap_or(1),
        must_backup: !exclude_videos || required,
        forbid_metered,
        priority_ts_ms: owners
            .iter()
            .map(|owner| owner.priority_ts_ms)
            .max()
            .unwrap_or(0),
    }
}

pub fn validate_renters(connection: &rusqlite::Connection) -> Result<()> {
    let mut supported = RENTERS
        .iter()
        .map(|(table, column, _)| (table.to_string(), column.to_string()))
        .collect::<std::collections::BTreeSet<_>>();
    supported.insert(("derivative".to_owned(), "out".to_owned()));
    for (table, column) in renting_columns(connection)? {
        if !supported.contains(&(table.clone(), column.clone())) {
            return Err(invariant(format!(
                "backup has no owner for {table}.{column}"
            )));
        }
    }
    Ok(())
}
