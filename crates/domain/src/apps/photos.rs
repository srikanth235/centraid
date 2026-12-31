use rusqlite::Row;

use crate::kind::{Export, Footer, KindDecl, Share, Trash, plain};
use crate::read::{
    Args, DEFAULT_PAGE, ParamTy, Read, ReadDecl, Shape, asc, asc_id, asc_int, desc_id, desc_int,
    param, read,
};

use super::{
    Titled, Trashed, blob_hash, id, instant, instant_or_text, opt_blob_hash, opt_id, opt_instant,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tile {
    pub id: String,
    pub title: String,
    pub at: String,
    pub starred: bool,
}

impl Tile {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            at: instant(row, "at")?,
            starred: row.get("starred")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PhotoTile {
    pub id: String,
    pub title: String,
    pub at: String,
    pub starred: bool,
    pub blob: String,
    pub form: String,
    pub taken_at: Option<String>,
    pub offset_min: Option<i64>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub duration_s: Option<f64>,
    /// A Live Photo: a short clip was taken with it.
    pub live: bool,
}

impl PhotoTile {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            at: instant(row, "at")?,
            starred: row.get("starred")?,
            blob: blob_hash(row, "blob")?,
            form: row.get("form")?,
            taken_at: opt_instant(row, "taken_at")?,
            offset_min: row.get("offset_min")?,
            width: row.get("width")?,
            height: row.get("height")?,
            duration_s: row.get("duration_s")?,
            live: row.get("live")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PhotoDetail {
    pub id: String,
    pub title: String,
    pub created_at: String,
    pub starred: bool,
    pub archived: bool,
    pub arrived_via: Option<String>,
    pub arrived_label: Option<String>,
    pub blob: String,
    pub motion_blob: Option<String>,
    pub companion_blob: Option<String>,
    pub media_type: String,
    pub companion_media_type: Option<String>,
    pub form: String,
    pub taken_at: Option<String>,
    /// Minutes east of UTC where the photo was taken, when the file said.
    pub offset_min: Option<i64>,
    /// The file's EXIF bag as JSON, when it carried one.
    pub exif: Option<String>,
    /// Non-destructive edit recipe JSON, when saved.
    pub edit_params: Option<String>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub duration_s: Option<f64>,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub place_id: Option<String>,
    pub place_title: Option<String>,
    pub edited_from: Option<String>,
    pub edited_from_title: Option<String>,
    pub size: i64,
}

impl PhotoDetail {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            created_at: instant(row, "created_at")?,
            starred: row.get("starred")?,
            archived: row.get("archived")?,
            arrived_via: row.get("arrived_via")?,
            arrived_label: row.get("arrived_label")?,
            blob: blob_hash(row, "blob")?,
            motion_blob: opt_blob_hash(row, "motion_blob")?,
            companion_blob: opt_blob_hash(row, "companion_blob")?,
            media_type: row.get("media_type")?,
            companion_media_type: row.get("companion_media_type")?,
            form: row.get("form")?,
            taken_at: opt_instant(row, "taken_at")?,
            offset_min: row.get("offset_min")?,
            exif: row.get("exif")?,
            edit_params: row.get("edit_params")?,
            width: row.get("width")?,
            height: row.get("height")?,
            duration_s: row.get("duration_s")?,
            lat: row.get("lat")?,
            lon: row.get("lon")?,
            place_id: opt_id(row, "place_id")?,
            place_title: row.get("place_title")?,
            edited_from: opt_id(row, "edited_from")?,
            edited_from_title: row.get("edited_from_title")?,
            size: row.get("size")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlbumRow {
    pub id: String,
    pub title: String,
    pub cover: Option<String>,
    pub color: Option<String>,
    pub icon: Option<String>,
}

impl AlbumRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            cover: opt_id(row, "cover")?,
            color: row.get("color")?,
            icon: row.get("icon")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlbumTally {
    pub album: String,
    pub count: i64,
    /// A member photo's id.
    pub cover: String,
}

impl AlbumTally {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            album: id(row, "album")?,
            count: row.get("count")?,
            cover: id(row, "cover")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlaceRow {
    pub id: String,
    pub title: String,
    pub address: Option<String>,
    pub locality: Option<String>,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub zone: Option<String>,
}

impl PlaceRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            address: row.get("address")?,
            locality: row.get("locality")?,
            lat: row.get("lat")?,
            lon: row.get("lon")?,
            zone: row.get("zone")?,
        })
    }
}

/// A photograph whose camera-roll original the phone no longer holds ("Deleted on your phone").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RollGone {
    pub id: String,
    pub title: String,
    pub blob: String,
}

impl RollGone {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            blob: blob_hash(row, "blob")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrashedPhoto {
    pub is_video: bool,
    pub id: String,
    pub blob: String,
    pub motion_blob: Option<String>,
    pub deleted_at: String,
    pub n: i64,
}

impl TrashedPhoto {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            blob: blob_hash(row, "blob")?,
            motion_blob: opt_blob_hash(row, "motion_blob")?,
            is_video: row.get("is_video")?,
            deleted_at: instant(row, "deleted_at")?,
            n: row.get("n")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaceTally {
    pub place: String,
    pub count: i64,
    /// A photo id at the place: the newest.
    pub cover: String,
}

impl PlaceTally {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            place: id(row, "place")?,
            count: row.get("count")?,
            cover: id(row, "cover")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Count {
    pub count: i64,
}

impl Count {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            count: row.get("count")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaceItem {
    pub id: String,
    pub title: String,
    pub at: String,
}

impl PlaceItem {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            at: instant_or_text(row, "at")?,
        })
    }
}

pub const LIBRARY: Read<Tile> = read(
    ReadDecl {
        name: "photos.library",
        shape: Shape::PagedList,
        sql: "SELECT e.id, e.title, e.created_at AS at, e.starred_at IS NOT NULL AS starred \
              FROM entity e JOIN photo p ON p.id = e.id \
              WHERE e.kind = 'photo' AND e.parent_id IS NULL AND e.deleted_at IS NULL \
                AND (e.created_at, e.id) < (:a, :b) \
              ORDER BY e.created_at DESC, e.id DESC LIMIT :n",
        params: &[],
        reads: &["entity", "photo"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[desc_int("at", "a"), desc_id("id", "b")],
    },
    Tile::of,
);

/// The Library grid in the order it is drawn: by the moment each photo was taken (its capture
/// moment, else when it arrived), newest first, so a scrubber's month offsets and the viewer's
/// neighbours are positions in the same list the grid shows.
pub const LIBRARY_GRID: Read<PhotoTile> = read(
    ReadDecl {
        name: "photos.library_grid",
        shape: Shape::PagedList,
        sql: "SELECT p.id, e.title, p.effective_at AS at, e.starred_at IS NOT NULL AS starred, \
                     p.blob, p.form, p.taken_at, p.offset_min, p.width, p.height, p.duration_s, \
                     p.motion_blob IS NOT NULL AS live \
              FROM photo p INDEXED BY photo_by_effective CROSS JOIN entity e ON e.id = p.id \
              WHERE e.parent_id IS NULL AND e.deleted_at IS NULL AND e.archived_at IS NULL \
                AND (p.effective_at, p.id) < (:a, :b) \
              ORDER BY p.effective_at DESC, p.id DESC LIMIT :n",
        params: &[],
        reads: &["photo", "entity"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[desc_int("at", "a"), desc_id("id", "b")],
    },
    PhotoTile::of,
);

#[derive(Debug, PartialEq, Eq)]
pub struct LibraryRank {
    pub owner: String,
    pub writes: i64,
    pub newer: i64,
    pub older: i64,
    /// The oldest photo, which the Library's order begins with.
    pub first: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct StripPhoto {
    pub id: String,
    pub at: i64,
    pub rank: Option<LibraryRank>,
}

macro_rules! hidden_photos {
    () => {
        "WITH hidden(id) AS NOT MATERIALIZED ( \
           SELECT id FROM entity INDEXED BY entity_by_updated WHERE kind='photo' AND deleted_at IS NOT NULL \
           UNION ALL SELECT id FROM entity INDEXED BY entity_archived WHERE kind='photo' AND archived_at IS NOT NULL \
           UNION ALL SELECT id FROM entity INDEXED BY entity_live_kind WHERE kind='photo' AND deleted_at IS NULL AND parent_id IS NOT NULL) "
    };
}

/// The count supplies a shorter seek from the oldest end only while its stamp is current.
#[must_use]
pub fn window_args(newer: usize, cached: Option<&(Stamp, Tally)>) -> Args {
    let newer = i64::try_from(newer).unwrap_or(i64::MAX);
    let (owner, writes, older) = cached.map_or(("", -1, -1), |(stamp, tally)| {
        (stamp.owner.as_str(), stamp.writes, tally.count - 1 - newer)
    });
    Args::new()
        .int("newer", newer)
        .int("older", older)
        .text("owner", owner)
        .int("writes", writes)
}

pub const LIBRARY_WINDOW: Read<PhotoTile> = read(
    ReadDecl {
        name: "photos.library_window",
        shape: Shape::PagedList,
        sql: concat!(
            hidden_photos!(),
            "SELECT p.id, e.title, p.effective_at AS at, e.starred_at IS NOT NULL AS starred, \
                    p.blob, p.form, p.taken_at, p.offset_min, p.width, p.height, p.duration_s, \
                    p.motion_blob IS NOT NULL AS live \
             FROM photo p INDEXED BY photo_by_effective CROSS JOIN entity e ON e.id=p.id \
             WHERE (p.effective_at,p.id) <= ( \
                SELECT a.effective_at,a.id FROM photo a WHERE a.id = CASE \
                  WHEN :older >= 0 AND :older < :newer AND EXISTS ( \
                    SELECT 1 FROM vault WHERE id=1 AND self_id=:owner AND writes=:writes) THEN \
                    (SELECT w.id FROM photo w INDEXED BY photo_by_effective \
                     WHERE w.effective_at >= -9223372036854775808 AND w.id NOT IN hidden \
                     ORDER BY w.effective_at ASC,w.id ASC LIMIT 1 OFFSET :older) \
                  ELSE (SELECT w.id FROM photo w INDEXED BY photo_by_effective \
                        WHERE w.effective_at >= -9223372036854775808 AND w.id NOT IN hidden \
                        ORDER BY w.effective_at DESC,w.id DESC LIMIT 1 OFFSET :newer) END) \
               AND e.parent_id IS NULL AND e.deleted_at IS NULL AND e.archived_at IS NULL \
               AND (p.effective_at,p.id) < (:a,:b) \
             ORDER BY p.effective_at DESC,p.id DESC LIMIT :n"
        ),
        params: &[
            param("newer", ParamTy::Int),
            param("older", ParamTy::Int),
            param("owner", ParamTy::OptId),
            param("writes", ParamTy::Int),
        ],
        reads: &["photo", "entity", "vault"],
        across: &[],
        bound: 200,
        cursor: &[desc_int("at", "a"), desc_id("id", "b")],
    },
    PhotoTile::of,
);

// Keep the rank and both seeks in one SQLite snapshot. Only the anchor carries
// the counts. The previous strip's ranks expire on any vault write.
pub const LIBRARY_STRIP: Read<StripPhoto> = read(
    ReadDecl {
        name: "photos.library_strip",
        shape: Shape::BoundedChild,
        sql: concat!(
            hidden_photos!(),
            ", anchor AS NOT MATERIALIZED ( \
                SELECT p.id, p.effective_at FROM photo p CROSS JOIN entity e ON e.id=p.id \
                WHERE p.id=:id AND e.parent_id IS NULL AND e.deleted_at IS NULL AND e.archived_at IS NULL) \
              SELECT a.id, a.effective_at, v.self_id, v.writes, \
                     CASE WHEN v.self_id=:owner AND v.writes=:writes THEN :newer ELSE \
                       (SELECT count(*) FROM photo p INDEXED BY photo_by_effective \
                         WHERE (p.effective_at,p.id) > (a.effective_at,a.id)) \
                       - (SELECT count(*) FROM photo h WHERE h.id IN hidden \
                           AND (h.effective_at,h.id) > (a.effective_at,a.id)) END AS newer, \
                     CASE WHEN v.self_id=:owner AND v.writes=:writes THEN :older ELSE \
                       (SELECT count(*) FROM photo p INDEXED BY photo_by_effective \
                         WHERE (p.effective_at,p.id) < (a.effective_at,a.id)) \
                       - (SELECT count(*) FROM photo h WHERE h.id IN hidden \
                           AND (h.effective_at,h.id) < (a.effective_at,a.id)) END AS older, \
                     CASE WHEN v.self_id=:owner AND v.writes=:writes THEN :first ELSE \
                       (SELECT p.id FROM photo p INDEXED BY photo_by_effective CROSS JOIN entity e ON e.id=p.id \
                        WHERE (p.effective_at,p.id) <= (a.effective_at,a.id) AND e.parent_id IS NULL \
                          AND e.deleted_at IS NULL AND e.archived_at IS NULL \
                        ORDER BY p.effective_at ASC,p.id ASC LIMIT 1) END AS first_id \
              FROM anchor a CROSS JOIN vault v ON v.id=1 \
              UNION ALL SELECT id, effective_at, NULL,NULL,NULL,NULL,NULL FROM ( \
                SELECT p.id, p.effective_at FROM photo p INDEXED BY photo_by_effective \
                CROSS JOIN entity e ON e.id=p.id \
                WHERE (p.effective_at,p.id) > (SELECT effective_at,id FROM anchor) \
                  AND e.parent_id IS NULL AND e.deleted_at IS NULL AND e.archived_at IS NULL \
                ORDER BY p.effective_at ASC,p.id ASC \
                LIMIT (SELECT CASE WHEN self_id=:owner AND writes=:writes AND :newer BETWEEN 0 AND 6 \
                                   THEN :newer ELSE 7 END FROM vault WHERE id=1)) \
              UNION ALL SELECT id, effective_at, NULL,NULL,NULL,NULL,NULL FROM ( \
                SELECT p.id, p.effective_at FROM photo p INDEXED BY photo_by_effective \
                CROSS JOIN entity e ON e.id=p.id \
                WHERE (p.effective_at,p.id) < (SELECT effective_at,id FROM anchor) \
                  AND e.parent_id IS NULL AND e.deleted_at IS NULL AND e.archived_at IS NULL \
                ORDER BY p.effective_at DESC,p.id DESC \
                LIMIT (SELECT CASE WHEN self_id=:owner AND writes=:writes AND :older BETWEEN 0 AND 6 \
                                   THEN :older ELSE 7 END FROM vault WHERE id=1)) LIMIT 16"
        ),
        params: &[
            param("id", ParamTy::Id),
            param("owner", ParamTy::OptId),
            param("writes", ParamTy::Int),
            param("newer", ParamTy::Int),
            param("older", ParamTy::Int),
            param("first", ParamTy::OptId),
        ],
        reads: &["photo", "entity", "vault"],
        across: &[],
        bound: 15,
        cursor: &[],
    },
    |row| {
        Ok(StripPhoto {
            id: id(row, "id")?,
            at: row.get("effective_at")?,
            rank: match opt_id(row, "self_id")? {
                Some(owner) => Some(LibraryRank {
                    owner,
                    writes: row.get("writes")?,
                    newer: row.get("newer")?,
                    older: row.get("older")?,
                    first: id(row, "first_id")?,
                }),
                None => None,
            },
        })
    },
);

// The displayed ID is current only for that vault revision. Resolve the ordinal
// afresh after writes or for a direct jump outside the rendered strip.
pub const LIBRARY_JUMP: Read<Option<String>> = read(
    ReadDecl {
        name: "photos.library_jump",
        shape: Shape::BoundedChild,
        sql: concat!(
            hidden_photos!(),
            "SELECT CASE WHEN self_id=:owner AND writes=:writes THEN :candidate ELSE \
                       (SELECT p.id FROM photo p INDEXED BY photo_by_effective \
                        WHERE p.effective_at >= -9223372036854775808 AND p.id NOT IN hidden \
                        ORDER BY p.effective_at ASC,p.id ASC LIMIT 1 OFFSET :target) END AS id \
              FROM vault v CROSS JOIN entity e ON e.id=:current \
              WHERE v.id=1 AND e.parent_id IS NULL AND e.deleted_at IS NULL AND e.archived_at IS NULL LIMIT 2"
        ),
        params: &[
            param("current", ParamTy::Id),
            param("owner", ParamTy::OptId),
            param("writes", ParamTy::Int),
            param("candidate", ParamTy::OptId),
            param("target", ParamTy::Int),
        ],
        reads: &["photo", "entity", "vault"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row| opt_id(row, "id"),
);

/// How many the Library holds, and how many of them are videos.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tally {
    pub count: i64,
    pub videos: i64,
}

pub const LIBRARY_COUNT: Read<Tally> = read(
    ReadDecl {
        name: "photos.library_count",
        shape: Shape::Aggregate,
        sql: "SELECT count(*) AS count, coalesce(sum(p.form = 'video'), 0) AS videos \
              FROM photo p INDEXED BY photo_by_effective CROSS JOIN entity e ON e.id = p.id \
              WHERE e.parent_id IS NULL AND e.deleted_at IS NULL AND e.archived_at IS NULL \
                AND p.effective_at >= -9223372036854775808",
        params: &[],
        reads: &["photo", "entity"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row| {
        Ok(Tally {
            count: row.get("count")?,
            videos: row.get("videos")?,
        })
    },
);

pub const BY_TAKEN: Read<PhotoTile> = read(
    ReadDecl {
        name: "photos.by_taken",
        shape: Shape::PagedList,
        sql: "SELECT p.id, e.title, p.effective_at AS at, e.starred_at IS NOT NULL AS starred, \
                     p.blob, p.form, p.taken_at, p.offset_min, p.width, p.height, p.duration_s, \
                     p.motion_blob IS NOT NULL AS live \
              FROM photo p INDEXED BY photo_by_effective CROSS JOIN entity e ON e.id = p.id \
              WHERE e.parent_id IS NULL AND e.deleted_at IS NULL \
                AND (p.effective_at, p.id) < (:a, :b) \
              ORDER BY p.effective_at DESC, p.id DESC LIMIT :n",
        params: &[],
        reads: &["photo", "entity"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[desc_int("at", "a"), desc_id("id", "b")],
    },
    PhotoTile::of,
);

pub const TAKEN_BETWEEN: Read<PhotoTile> = read(
    ReadDecl {
        name: "photos.taken_between",
        shape: Shape::PagedList,
        sql: "SELECT p.id, e.title, p.effective_at AS at, e.starred_at IS NOT NULL AS starred, \
                     p.blob, p.form, p.taken_at, p.offset_min, p.width, p.height, p.duration_s, \
                     p.motion_blob IS NOT NULL AS live \
              FROM photo p INDEXED BY photo_by_effective CROSS JOIN entity e ON e.id = p.id \
              WHERE e.parent_id IS NULL AND e.deleted_at IS NULL AND e.archived_at IS NULL \
                AND p.taken_at IS NOT NULL \
                AND p.effective_at >= :from AND p.effective_at < :to \
                AND (p.effective_at, p.id) < (:a, :b) \
              ORDER BY p.effective_at DESC, p.id DESC LIMIT :n",
        params: &[param("from", ParamTy::Int), param("to", ParamTy::Int)],
        reads: &["photo", "entity"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[desc_int("at", "a"), desc_id("id", "b")],
    },
    PhotoTile::of,
);

/// Which vault, and how many times it has been written: what a list read once is still true of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stamp {
    pub owner: String,
    pub writes: i64,
}

pub const STAMP: Read<Stamp> = read(
    ReadDecl {
        name: "photos.stamp",
        shape: Shape::ByKey,
        sql: "SELECT self_id, writes FROM vault WHERE id = 1",
        params: &[],
        reads: &["vault"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row| {
        Ok(Stamp {
            owner: id(row, "self_id")?,
            writes: row.get("writes")?,
        })
    },
);

/// Every photo of one list, in the Library's order: the oldest moment first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ordered {
    pub ids: Vec<String>,
    pub videos: usize,
}

impl Ordered {
    /// Both columns gather the same rows in the same walk: 16 bytes of id each, and the moments.
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        let bad = |column: &str| {
            rusqlite::Error::InvalidColumnType(0, column.to_owned(), rusqlite::types::Type::Text)
        };
        let ids = match row.get_ref("ids")? {
            rusqlite::types::ValueRef::Text(bytes) | rusqlite::types::ValueRef::Blob(bytes) => {
                bytes
            }
            _ => &[],
        };
        let moments: Option<String> = row.get("moments")?;
        let mut photos = moments
            .iter()
            .flat_map(|moments| moments.split(','))
            .zip(ids.chunks(16))
            .map(|(at, id)| at.parse::<i64>().map(|at| (at, id)))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| bad("moments"))?;
        if photos.len() * 16 != ids.len()
            || usize::try_from(row.get::<_, i64>("count")?) != Ok(photos.len())
        {
            return Err(bad("ids"));
        }
        photos.sort_unstable();
        let ids = photos
            .into_iter()
            .map(|(_, id)| centraid_vault::id::format_id_bytes(id).map_err(|_| bad("ids")))
            .collect::<rusqlite::Result<_>>()?;
        Ok(Self {
            ids,
            videos: usize::try_from(row.get::<_, i64>("videos")?).unwrap_or(0),
        })
    }
}

/// Membership and the moment taken live in different tables, so no index holds a list's order: one
/// statement names the photos and when each was taken, and [`Ordered`] sorts them.
macro_rules! ordered {
    ($name:literal, $from:literal, $params:expr, $reads:expr) => {
        read(
            ReadDecl {
                name: $name,
                shape: Shape::Aggregate,
                sql: concat!(
                    "SELECT count(*) AS count, group_concat(p.id, '') AS ids, \
                            group_concat(p.effective_at) AS moments, \
                            coalesce(sum(p.form = 'video'), 0) AS videos ",
                    $from,
                    " AND e.parent_id IS NULL AND e.deleted_at IS NULL"
                ),
                params: $params,
                reads: $reads,
                across: &[],
                bound: 1,
                cursor: &[],
            },
            Ordered::of,
        )
    };
}

pub const STARRED_ORDER: Read<Ordered> = ordered!(
    "photos.starred_order",
    "FROM entity e INDEXED BY entity_starred JOIN photo p ON p.id = e.id \
     WHERE e.kind = 'photo' AND e.starred_at IS NOT NULL AND e.archived_at IS NULL",
    &[],
    &["entity", "photo"]
);

pub const ARCHIVED_ORDER: Read<Ordered> = ordered!(
    "photos.archived_order",
    "FROM entity e INDEXED BY entity_archived JOIN photo p ON p.id = e.id \
     WHERE e.kind = 'photo' AND e.archived_at IS NOT NULL",
    &[],
    &["entity", "photo"]
);

pub const VIDEO_ORDER: Read<Ordered> = ordered!(
    "photos.video_order",
    "FROM photo p INDEXED BY photo_by_form CROSS JOIN entity e ON e.id = p.id \
     WHERE p.form = 'video' AND e.archived_at IS NULL",
    &[],
    &["entity", "photo"]
);

pub const UNPLACED_ORDER: Read<Ordered> = ordered!(
    "photos.unplaced_order",
    "FROM entity e INDEXED BY entity_live_kind JOIN photo p ON p.id = e.id \
     WHERE e.kind = 'photo' AND e.archived_at IS NULL AND p.place_id IS NULL",
    &[],
    &["entity", "photo"]
);

pub const ALBUM_ORDER: Read<Ordered> = ordered!(
    "photos.album_order",
    "FROM edge x CROSS JOIN entity e ON e.id = x.to_id CROSS JOIN photo p ON p.id = e.id \
     WHERE x.from_id = :album AND x.rel = 'contains'",
    &[param("album", ParamTy::Id)],
    &["edge", "entity", "photo"]
);

pub const PLACE_ORDER: Read<Ordered> = ordered!(
    "photos.place_order",
    "FROM photo p INDEXED BY photo_by_place CROSS JOIN entity e ON e.id = p.id \
     WHERE p.place_id = :place",
    &[param("place", ParamTy::Id)],
    &["entity", "photo"]
);

pub const TAG_ORDER: Read<Ordered> = ordered!(
    "photos.tag_order",
    "FROM edge x INDEXED BY edge_reverse CROSS JOIN entity e ON e.id = x.from_id \
     CROSS JOIN photo p ON p.id = e.id \
     WHERE x.to_id = :tag AND x.rel = 'tagged'",
    &[param("tag", ParamTy::Id)],
    &["edge", "entity", "photo"]
);

/// The ids [`tiles_of`] names, for an `IN (…)`.
macro_rules! requested_ids {
    () => {
        ":i0, :i1, :i2, :i3, :i4, :i5, :i6, :i7, :i8, :i9, \
         :i10, :i11, :i12, :i13, :i14, :i15, :i16, :i17, :i18, :i19, \
         :i20, :i21, :i22, :i23, :i24, :i25, :i26, :i27, :i28, :i29, \
         :i30, :i31, :i32, :i33, :i34, :i35, :i36, :i37, :i38, :i39, \
         :i40, :i41, :i42, :i43, :i44, :i45, :i46, :i47, :i48, :i49"
    };
}
pub(super) use requested_ids;

macro_rules! requested_photos {
    () => {
        concat!(
            " FROM photo p CROSS JOIN entity e ON e.id = p.id WHERE p.id IN (",
            requested_ids!(),
            ") AND e.parent_id IS NULL AND e.deleted_at IS NULL"
        )
    };
}

pub const LIBRARY_MEMBERS: Read<String> = read(
    ReadDecl {
        name: "photos.library_members",
        sql: concat!(
            "SELECT p.id",
            requested_photos!(),
            " AND e.archived_at IS NULL LIMIT 51"
        ),
        ..TILES.decl
    },
    |row| id(row, "id"),
);

/// The current values a selection can change. No image, EXIF or coordinates are needed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectedPhoto {
    pub id: String,
    pub revision: i64,
    pub starred: bool,
    pub archived: bool,
    pub place_id: Option<String>,
    pub at: i64,
    pub offset_min: Option<i64>,
}

pub const SELECTION: Read<SelectedPhoto> = read(
    ReadDecl {
        name: "photos.selection",
        sql: concat!(
            "SELECT p.id, e.edit_version, e.starred_at IS NOT NULL AS starred, \
                    e.archived_at IS NOT NULL AS archived, p.place_id, p.effective_at, p.offset_min",
            requested_photos!(),
            " LIMIT 51"
        ),
        ..TILES.decl
    },
    |row| {
        Ok(SelectedPhoto {
            id: id(row, "id")?,
            revision: row.get("edit_version")?,
            starred: row.get("starred")?,
            archived: row.get("archived")?,
            place_id: opt_id(row, "place_id")?,
            at: row.get("effective_at")?,
            offset_min: row.get("offset_min")?,
        })
    },
);

pub const SELECTION_PEOPLE: Read<(String, String)> = read(
    ReadDecl {
        name: "photos.selection_people",
        shape: Shape::PagedList,
        sql: concat!(
            "SELECT x.from_id, x.to_id FROM edge x CROSS JOIN entity person ON person.id = x.to_id \
             WHERE x.from_id IN (SELECT p.id",
            requested_photos!(),
            ") AND x.rel = 'depicts' AND person.kind = 'person' AND person.deleted_at IS NULL \
               AND (x.from_id, x.to_id) > (:after_photo, :after_person) \
             ORDER BY x.from_id, x.to_id LIMIT :n"
        ),
        params: TILES.decl.params,
        reads: &["photo", "entity", "edge"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[
            asc_id("from_id", "after_photo"),
            asc_id("to_id", "after_person"),
        ],
    },
    |row| Ok((id(row, "from_id")?, id(row, "to_id")?)),
);

/// The tiles of up to [`TILES_AT_ONCE`] photos named by id, in no order of their own. An id left
/// empty names nothing.
pub const TILES: Read<PhotoTile> = read(
    ReadDecl {
        name: "photos.tiles",
        shape: Shape::BoundedChild,
        sql: concat!(
            "SELECT p.id, e.title, p.effective_at AS at, e.starred_at IS NOT NULL AS starred, \
                    p.blob, p.form, p.taken_at, p.offset_min, p.width, p.height, p.duration_s, \
                    p.motion_blob IS NOT NULL AS live",
            requested_photos!(),
            " LIMIT 51"
        ),
        params: &[
            param("i0", ParamTy::OptId),
            param("i1", ParamTy::OptId),
            param("i2", ParamTy::OptId),
            param("i3", ParamTy::OptId),
            param("i4", ParamTy::OptId),
            param("i5", ParamTy::OptId),
            param("i6", ParamTy::OptId),
            param("i7", ParamTy::OptId),
            param("i8", ParamTy::OptId),
            param("i9", ParamTy::OptId),
            param("i10", ParamTy::OptId),
            param("i11", ParamTy::OptId),
            param("i12", ParamTy::OptId),
            param("i13", ParamTy::OptId),
            param("i14", ParamTy::OptId),
            param("i15", ParamTy::OptId),
            param("i16", ParamTy::OptId),
            param("i17", ParamTy::OptId),
            param("i18", ParamTy::OptId),
            param("i19", ParamTy::OptId),
            param("i20", ParamTy::OptId),
            param("i21", ParamTy::OptId),
            param("i22", ParamTy::OptId),
            param("i23", ParamTy::OptId),
            param("i24", ParamTy::OptId),
            param("i25", ParamTy::OptId),
            param("i26", ParamTy::OptId),
            param("i27", ParamTy::OptId),
            param("i28", ParamTy::OptId),
            param("i29", ParamTy::OptId),
            param("i30", ParamTy::OptId),
            param("i31", ParamTy::OptId),
            param("i32", ParamTy::OptId),
            param("i33", ParamTy::OptId),
            param("i34", ParamTy::OptId),
            param("i35", ParamTy::OptId),
            param("i36", ParamTy::OptId),
            param("i37", ParamTy::OptId),
            param("i38", ParamTy::OptId),
            param("i39", ParamTy::OptId),
            param("i40", ParamTy::OptId),
            param("i41", ParamTy::OptId),
            param("i42", ParamTy::OptId),
            param("i43", ParamTy::OptId),
            param("i44", ParamTy::OptId),
            param("i45", ParamTy::OptId),
            param("i46", ParamTy::OptId),
            param("i47", ParamTy::OptId),
            param("i48", ParamTy::OptId),
            param("i49", ParamTy::OptId),
        ],
        reads: &["photo", "entity"],
        across: &[],
        bound: TILES_AT_ONCE,
        cursor: &[],
    },
    PhotoTile::of,
);

pub const TILES_AT_ONCE: usize = 50;

const TILE_SLOTS: [&str; TILES_AT_ONCE] = [
    "i0", "i1", "i2", "i3", "i4", "i5", "i6", "i7", "i8", "i9", "i10", "i11", "i12", "i13", "i14",
    "i15", "i16", "i17", "i18", "i19", "i20", "i21", "i22", "i23", "i24", "i25", "i26", "i27",
    "i28", "i29", "i30", "i31", "i32", "i33", "i34", "i35", "i36", "i37", "i38", "i39", "i40",
    "i41", "i42", "i43", "i44", "i45", "i46", "i47", "i48", "i49",
];

/// The arguments of [`TILES`] for up to [`TILES_AT_ONCE`] photos.
#[must_use]
pub fn tiles_of(ids: &[String]) -> Args {
    TILE_SLOTS
        .iter()
        .enumerate()
        .fold(Args::new(), |args, (at, slot)| {
            args.text(slot, ids.get(at).map_or("", String::as_str))
        })
}

pub const ATTACHED_BY_ID: Read<(PhotoTile, Option<String>)> = read(
    ReadDecl {
        name: "photos.attached_by_id",
        shape: Shape::ByKey,
        sql: "WITH capture AS ( \
                SELECT id, title, starred_at, parent_id, parent_kind FROM entity \
                WHERE id = :id AND kind = 'photo' AND deleted_at IS NULL AND archived_at IS NULL \
              ) SELECT photo.id, capture.title, photo.effective_at AS at, capture.starred_at IS NOT NULL AS starred, \
                       photo.blob, photo.form, photo.taken_at, photo.offset_min, photo.width, photo.height, photo.duration_s, \
                       photo.motion_blob IS NOT NULL AS live, \
                       CASE WHEN entity.kind = 'event' THEN entity.parent_id END AS parent_id \
                FROM capture JOIN photo ON photo.id = capture.id \
                JOIN entity ON entity.id = capture.parent_id AND entity.kind = capture.parent_kind \
                WHERE entity.deleted_at IS NULL AND entity.archived_at IS NULL \
                  AND entity.kind IN ('transaction','event','workout','note','task','person') \
                  AND (entity.kind <> 'event' OR EXISTS (SELECT 1 FROM event WHERE id = entity.id AND status <> 'cancelled'))",
        params: &[param("id", ParamTy::Id)],
        reads: &["entity", "photo"],
        across: &["event"],
        bound: 1,
        cursor: &[],
    },
    |row| Ok((PhotoTile::of(row)?, opt_id(row, "parent_id")?)),
);

pub const BY_ID: Read<PhotoDetail> = read(
    ReadDecl {
        name: "photos.by_id",
        shape: Shape::ByKey,
        sql: "SELECT entity.id, entity.title, entity.created_at, entity.starred_at IS NOT NULL AS starred, \
                     entity.archived_at IS NOT NULL AS archived, \
                     entity.arrived_via, entity.arrived_label, photo.blob, photo.motion_blob, photo.companion_blob, \
                     photo.media_type, photo.companion_media_type, photo.form, \
                     photo.taken_at, photo.offset_min, photo.width, photo.height, photo.duration_s, \
                     photo.lat, photo.lon, photo.exif, photo.edit_params, \
                     photo.place_id, photo.edited_from, \
                     (SELECT title FROM entity WHERE id = photo.place_id AND deleted_at IS NULL) AS place_title, \
                     (SELECT title FROM entity WHERE id = photo.edited_from AND deleted_at IS NULL) AS edited_from_title, \
                     blob.size \
              FROM entity JOIN photo ON photo.id = entity.id JOIN blob ON blob.hash = photo.blob \
              WHERE entity.id = :id AND entity.parent_id IS NULL AND entity.deleted_at IS NULL",
        params: &[param("id", ParamTy::Id)],
        reads: &["entity", "photo", "blob"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    PhotoDetail::of,
);

pub const BURST: Read<PhotoTile> = read(
    ReadDecl {
        name: "photos.burst",
        shape: Shape::BoundedChild,
        sql: "SELECT p.id, e.title, e.created_at AS at, e.starred_at IS NOT NULL AS starred, \
                     p.blob, p.form, p.taken_at, p.offset_min, p.width, p.height, p.duration_s, \
                     p.motion_blob IS NOT NULL AS live \
              FROM photo p INDEXED BY photo_by_burst JOIN entity e ON e.id = p.id \
              WHERE p.burst = :burst AND e.parent_id IS NULL AND e.deleted_at IS NULL \
              ORDER BY p.effective_at ASC, p.id ASC \
              LIMIT 51",
        params: &[param("burst", ParamTy::Text)],
        reads: &["photo", "entity"],
        across: &[],
        bound: 50,
        cursor: &[],
    },
    PhotoTile::of,
);

pub const ALBUMS: Read<AlbumRow> = read(
    ReadDecl {
        name: "photos.albums",
        shape: Shape::PagedList,
        sql: "SELECT c.id, e.title, c.cover_photo_id AS cover, c.color, c.icon \
              FROM grouping c INDEXED BY grouping_by_kind JOIN entity e ON e.id = c.id \
              WHERE c.kind = 'album' AND e.deleted_at IS NULL AND c.id > :after_id \
              ORDER BY c.id ASC LIMIT :n",
        params: &[],
        reads: &["grouping", "entity"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[asc_id("id", "after_id")],
    },
    AlbumRow::of,
);

/// One pinned shelf of Collections: how many it holds, and its newest photo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShelfCount {
    pub kind: String,
    pub count: i64,
    pub cover: Option<String>,
}

/// The pinned shelves for Collections: `starred`, `archived` and `video` library photos, each with
/// its newest as the cover, and how many `place`s there are.
pub const SHELF_COUNTS: Read<ShelfCount> = read(
    ReadDecl {
        name: "photos.shelf_counts",
        shape: Shape::Aggregate,
        sql: "SELECT 'starred' AS kind, count(*) AS count, max(p.effective_at) AS newest, p.id AS cover \
              FROM entity INDEXED BY entity_starred JOIN photo p ON p.id = entity.id \
              WHERE entity.kind = 'photo' AND entity.starred_at IS NOT NULL AND entity.archived_at IS NULL \
                AND entity.parent_id IS NULL AND entity.deleted_at IS NULL \
              UNION ALL SELECT 'archived', count(*), max(p.effective_at), p.id \
                FROM entity INDEXED BY entity_archived \
                JOIN photo p ON p.id = entity.id \
                WHERE entity.kind = 'photo' AND entity.archived_at IS NOT NULL \
                  AND entity.parent_id IS NULL AND entity.deleted_at IS NULL \
              UNION ALL SELECT 'video', count(*), max(p.effective_at), p.id \
                FROM photo p INDEXED BY photo_by_form \
                JOIN entity e ON e.id = p.id \
                WHERE p.form = 'video' AND e.archived_at IS NULL \
                  AND e.parent_id IS NULL AND e.deleted_at IS NULL \
              UNION ALL SELECT 'place', count(*), NULL, NULL \
                FROM entity INDEXED BY entity_by_title_nocase \
                WHERE kind = 'place' AND deleted_at IS NULL",
        params: &[],
        reads: &["entity", "photo"],
        across: &[],
        bound: 4,
        cursor: &[],
    },
    |row| {
        Ok(ShelfCount {
            kind: row.get("kind")?,
            count: row.get("count")?,
            cover: opt_id(row, "cover")?,
        })
    },
);

/// Each album's live library photos: how many, and the cover a shell can draw (a photo id: the
/// album's chosen cover member, else the newest member). An empty album has no row.
pub const ALBUM_COUNTS: Read<AlbumTally> = read(
    ReadDecl {
        name: "photos.album_counts",
        shape: Shape::PagedList,
        sql: "SELECT c.id AS album, count(*) AS count, p.id AS cover, \
                     max(CASE WHEN p.id = c.cover_photo_id THEN 9223372036854775807 ELSE p.effective_at END) AS newest \
              FROM grouping c INDEXED BY grouping_by_kind \
              CROSS JOIN edge x ON x.from_id = c.id AND x.rel = 'contains' \
              CROSS JOIN entity e ON e.id = x.to_id \
              CROSS JOIN photo p ON p.id = e.id \
              WHERE c.kind = 'album' AND e.kind = 'photo' \
                AND e.parent_id IS NULL AND e.deleted_at IS NULL AND c.id > :after_id \
              GROUP BY c.id ORDER BY c.id ASC LIMIT :n",
        params: &[],
        reads: &["grouping", "edge", "entity", "photo"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[asc_id("album", "after_id")],
    },
    AlbumTally::of,
);

/// The albums a photo is in, for its Details.
pub const PHOTO_ALBUMS: Read<Titled> = read(
    ReadDecl {
        name: "photos.photo_albums",
        shape: Shape::PagedList,
        sql: "SELECT c.id AS id, e.title AS title \
              FROM edge x INDEXED BY edge_reverse \
              CROSS JOIN grouping c ON c.id = x.from_id CROSS JOIN entity e ON e.id = c.id \
              WHERE x.rel = 'contains' AND x.to_id = :id \
                AND c.kind = 'album' AND e.deleted_at IS NULL AND x.from_id > :after_id \
              ORDER BY x.from_id LIMIT :n",
        params: &[param("id", ParamTy::Id)],
        reads: &["edge", "grouping", "entity"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[asc_id("id", "after_id")],
    },
    Titled::of,
);

pub const PLACES: Read<PlaceRow> = read(
    ReadDecl {
        name: "photos.places",
        shape: Shape::PagedList,
        sql: "SELECT e.id, e.title, pl.address, pl.locality, pl.lat, pl.lon, pl.zone \
              FROM entity e JOIN place pl ON pl.id = e.id \
              WHERE e.kind = 'place' AND e.deleted_at IS NULL \
                AND (e.title, e.id) > (:a, :b) \
              ORDER BY e.title ASC, e.id ASC LIMIT :n",
        params: &[],
        reads: &["entity", "place"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[asc("title", "a"), asc_id("id", "b")],
    },
    PlaceRow::of,
);

pub const PLACE_BY_ID: Read<PlaceRow> = read(
    ReadDecl {
        name: "photos.place_by_id",
        shape: Shape::ByKey,
        sql: "SELECT entity.id, entity.title, place.address, place.locality, place.lat, place.lon, place.zone \
              FROM entity JOIN place ON place.id = entity.id \
              WHERE entity.id = :id AND entity.kind = 'place' AND entity.deleted_at IS NULL",
        params: &[param("id", ParamTy::Id)],
        reads: &["entity", "place"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    PlaceRow::of,
);

pub const AT_PLACE_EVENTS: Read<PlaceItem> = read(
    ReadDecl {
        name: "photos.at_place_events",
        shape: Shape::BoundedChild,
        sql: "SELECT ev.id, e.title, ev.starts AS at \
              FROM event ev INDEXED BY event_by_place JOIN entity e ON e.id = ev.id \
              WHERE ev.place_id = :place AND e.deleted_at IS NULL \
              ORDER BY ev.starts DESC, ev.id DESC \
              LIMIT 51",
        params: &[param("place", ParamTy::Id)],
        reads: &["event"],
        across: &["entity"],
        bound: 50,
        cursor: &[],
    },
    PlaceItem::of,
);

pub const AT_PLACE_WORKOUTS: Read<PlaceItem> = read(
    ReadDecl {
        name: "photos.at_place_workouts",
        shape: Shape::BoundedChild,
        sql: "SELECT w.id, e.title, w.starts AS at \
              FROM activity w INDEXED BY activity_by_place JOIN entity e ON e.id = w.id \
              WHERE w.kind = 'workout' AND w.place_id = :place AND e.deleted_at IS NULL \
              ORDER BY w.starts DESC, w.id DESC \
              LIMIT 51",
        params: &[param("place", ParamTy::Id)],
        reads: &["activity"],
        across: &["entity"],
        bound: 50,
        cursor: &[],
    },
    PlaceItem::of,
);

pub const AT_PLACE_TOUCHES: Read<PlaceItem> = read(
    ReadDecl {
        name: "photos.at_place_touches",
        shape: Shape::BoundedChild,
        sql: "SELECT t.id, e.title, t.starts AS at \
              FROM activity t INDEXED BY activity_by_place JOIN entity e ON e.id = t.id \
              WHERE t.kind = 'touch' AND t.place_id = :place AND e.deleted_at IS NULL \
              ORDER BY t.starts DESC, t.id DESC \
              LIMIT 51",
        params: &[param("place", ParamTy::Id)],
        reads: &["activity"],
        across: &["entity"],
        bound: 50,
        cursor: &[],
    },
    PlaceItem::of,
);

/// Each place's live library photos: how many, and the newest as the card's cover. A place with
/// no photo has no row.
pub const PLACE_COUNTS: Read<PlaceTally> = read(
    ReadDecl {
        name: "photos.place_counts",
        shape: Shape::Aggregate,
        sql: "SELECT pe.id AS place, count(*) AS count, max(p.effective_at) AS newest, p.id AS cover \
              FROM entity pe INDEXED BY entity_by_created \
              CROSS JOIN photo p INDEXED BY photo_by_place ON p.place_id = pe.id \
              CROSS JOIN entity e ON e.id = p.id \
              WHERE pe.kind = 'place' AND pe.deleted_at IS NULL \
                AND e.parent_id IS NULL AND e.deleted_at IS NULL \
              GROUP BY pe.created_at, pe.id",
        params: &[],
        reads: &["entity", "photo"],
        across: &[],
        bound: 200,
        cursor: &[],
    },
    PlaceTally::of,
);

pub const PLACE_TALLY: Read<PlaceTally> = read(
    ReadDecl {
        name: "photos.place_tally",
        shape: Shape::Aggregate,
        sql: "SELECT pe.id AS place, count(*) AS count, max(p.effective_at) AS newest, p.id AS cover \
              FROM entity pe \
              CROSS JOIN photo p INDEXED BY photo_by_place ON p.place_id = pe.id \
              CROSS JOIN entity e ON e.id = p.id \
              WHERE pe.id = :place AND pe.kind = 'place' AND pe.deleted_at IS NULL \
                AND e.parent_id IS NULL AND e.deleted_at IS NULL \
              GROUP BY pe.created_at, pe.id",
        params: &[param("place", ParamTy::Id)],
        reads: &["entity", "photo"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    PlaceTally::of,
);

/// Library photos with no place, for Places' "N photos have no place".
pub const UNPLACED_COUNT: Read<Count> = read(
    ReadDecl {
        name: "photos.unplaced_count",
        shape: Shape::Aggregate,
        sql: "SELECT count(*) AS count \
              FROM entity e INDEXED BY entity_live_kind JOIN photo p ON p.id = e.id \
              WHERE e.kind = 'photo' AND e.parent_id IS NULL AND e.deleted_at IS NULL \
                AND e.archived_at IS NULL AND p.place_id IS NULL",
        params: &[],
        reads: &["entity", "photo"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    Count::of,
);

/// The photos in trash with their files: what a delete forever asks the backup about.
pub const TRASHED_BY_ID: Read<TrashedPhoto> = read(
    ReadDecl {
        name: "photos.trashed_by_id",
        shape: Shape::ByKey,
        sql: "SELECT entity.id, photo.blob, photo.motion_blob, entity.deleted_at, entity.n,
                     photo.form = 'video' AS is_video
              FROM entity INDEXED BY sqlite_autoindex_entity_1 JOIN photo ON photo.id=entity.id
              WHERE entity.id=:id AND entity.deleted_at IS NOT NULL AND entity.trashed_by IS NULL",
        params: &[param("id", ParamTy::Id)],
        reads: &["entity", "photo"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    TrashedPhoto::of,
);

pub const TRASH_PHOTOS: Read<TrashedPhoto> = read(
    ReadDecl {
        name: "photos.trash_photos",
        shape: Shape::PagedList,
        sql: "SELECT e.id, p.blob, p.motion_blob, e.deleted_at, e.n, p.form = 'video' AS is_video \
              FROM entity e INDEXED BY entity_trashed JOIN photo p ON p.id = e.id \
              WHERE e.deleted_at IS NOT NULL AND e.trashed_by IS NULL AND e.kind = 'photo' \
                AND (e.deleted_at, e.n) < (:a, :b) \
              ORDER BY e.deleted_at DESC, e.n DESC LIMIT :n",
        params: &[],
        reads: &["entity", "photo"],
        across: &[],
        bound: 200,
        cursor: &[desc_int("deleted_at", "a"), desc_int("n", "b")],
    },
    TrashedPhoto::of,
);

/// The live photographs the phone's camera roll no longer holds, newest mark first: the review
/// "Deleted on your phone". The mark is the camera-roll source's `gone_at`, set only by a complete
/// read, a delta that names the photo deleted, or the member's own delete from the phone.
pub const ROLL_GONE: Read<RollGone> = read(
    ReadDecl {
        name: "photos.roll_gone",
        shape: Shape::PagedList,
        sql: "SELECT e.id, e.title, p.blob, s.gone_at, s.id AS source_id \
              FROM source s INDEXED BY source_gone \
              JOIN origin o ON o.id = s.origin_id \
              JOIN entity e ON e.id = s.entity_id \
              JOIN photo p ON p.id = e.id \
              WHERE s.gone_at IS NOT NULL AND o.system = 'camera_roll' AND e.deleted_at IS NULL \
                AND (s.gone_at, s.id) < (:a, :b) \
              ORDER BY s.gone_at DESC, s.id DESC LIMIT :n",
        params: &[],
        reads: &["source", "origin", "entity", "photo"],
        across: &[],
        bound: 100,
        cursor: &[desc_int("gone_at", "a"), desc_id("source_id", "b")],
    },
    RollGone::of,
);

pub const TRASH: Read<Trashed> = read(
    ReadDecl {
        name: "photos.trash",
        shape: Shape::PagedList,
        sql: concat!(
            "SELECT t.id, t.kind, t.title, t.deleted_at, t.purge_at, t.n, 0 AS protected_account, ",
            "coalesce(p.form = 'video', 0) AS is_video, ",
            super::went_sql!(),
            " FROM entity t INDEXED BY entity_trashed LEFT JOIN photo p ON p.id = t.id \
              WHERE t.deleted_at IS NOT NULL AND t.trashed_by IS NULL \
                AND t.kind IN ('photo', 'album', 'place') AND (t.deleted_at, t.n) > (:a, :b) \
              ORDER BY t.deleted_at, t.n LIMIT :n"
        ),
        params: &[],
        reads: &["entity", "photo"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[asc_int("deleted_at", "a"), asc_int("n", "b")],
    },
    Trashed::of,
);

pub const READS: &[ReadDecl] = &[
    ROLL_GONE.decl,
    STAMP.decl,
    STARRED_ORDER.decl,
    ARCHIVED_ORDER.decl,
    VIDEO_ORDER.decl,
    UNPLACED_ORDER.decl,
    ALBUM_ORDER.decl,
    PLACE_ORDER.decl,
    TAG_ORDER.decl,
    TILES.decl,
    LIBRARY_MEMBERS.decl,
    SELECTION.decl,
    SELECTION_PEOPLE.decl,
    LIBRARY.decl,
    LIBRARY_GRID.decl,
    LIBRARY_WINDOW.decl,
    LIBRARY_STRIP.decl,
    LIBRARY_JUMP.decl,
    LIBRARY_COUNT.decl,
    BY_TAKEN.decl,
    TAKEN_BETWEEN.decl,
    ATTACHED_BY_ID.decl,
    BY_ID.decl,
    BURST.decl,
    ALBUMS.decl,
    SHELF_COUNTS.decl,
    ALBUM_COUNTS.decl,
    PHOTO_ALBUMS.decl,
    PLACES.decl,
    PLACE_BY_ID.decl,
    AT_PLACE_EVENTS.decl,
    AT_PLACE_WORKOUTS.decl,
    AT_PLACE_TOUCHES.decl,
    PLACE_COUNTS.decl,
    PLACE_TALLY.decl,
    UNPLACED_COUNT.decl,
    TRASHED_BY_ID.decl,
    TRASH_PHOTOS.decl,
    TRASH.decl,
];

pub const KINDS: &[KindDecl] = &[
    KindDecl::new(
        centraid_vault::model::Kind::Photo,
        "photos",
        "photo",
        "photos",
        Trash::Listed("photos.trash"),
    )
    .footers(&[
        Footer::Linked,
        Footer::MentionedIn,
        Footer::Origin,
        Footer::Says,
    ])
    .exports(Export::File {
        header: "centraid.photos.v1",
        format: crate::kind::exported,
    })
    .shares(Share::Payload(plain)),
    KindDecl::new(
        centraid_vault::model::Kind::Album,
        "photos",
        "album",
        "albums",
        Trash::Listed("photos.trash"),
    )
    .exports(Export::Within("photo")),
    KindDecl::new(
        centraid_vault::model::Kind::Place,
        "photos",
        "place",
        "places",
        Trash::Listed("photos.trash"),
    )
    .footers(&[Footer::Linked, Footer::MentionedIn])
    .shares(Share::Payload(plain)),
];
