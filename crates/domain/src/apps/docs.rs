use rusqlite::Row;

use crate::kind::{Export, Footer, KindDecl, Share, Trash, exported, plain};
use crate::read::{
    DEFAULT_PAGE, ParamTy, Read, ReadDecl, Shape, asc, asc_id, asc_int, desc, desc_hash, desc_id,
    desc_int, param, read,
};

use super::{Trashed, blob_hash, id, instant, opt_id, opt_instant, trash};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocRow {
    pub id: String,
    pub title: String,
    pub parent_id: Option<String>,
    pub at: String,
    pub starred: bool,
    pub blob: String,
    pub media_type: String,
    pub file_created_at: Option<String>,
    pub size: i64,
    pub lead_text: Option<String>,
}

fn editable_text(media_type: &str, size: i64, text: Option<&str>) -> bool {
    use centraid_vault::commands::note::BODY_BUDGET_BYTES;
    centraid_vault::blob::base_media_type(media_type).starts_with("text/")
        && usize::try_from(size).is_ok_and(|bytes| bytes <= BODY_BUDGET_BYTES)
        && (size == 0 || text.is_some_and(|s| !s.is_empty() && s.len() <= BODY_BUDGET_BYTES))
}

impl DocRow {
    #[must_use]
    pub fn can_edit_text(&self) -> bool {
        editable_text(&self.media_type, self.size, self.lead_text.as_deref())
    }

    pub(crate) fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            parent_id: opt_id(row, "parent_id")?,
            at: instant(row, "at")?,
            starred: row.get("starred")?,
            blob: blob_hash(row, "blob")?,
            media_type: row.get("media_type")?,
            file_created_at: opt_instant(row, "file_created_at")?,
            size: row.get("size")?,
            lead_text: row.get("lead_text")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderRow {
    pub id: String,
    pub title: String,
    pub parent_id: Option<String>,
    pub color: Option<String>,
    pub icon: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderSummary {
    pub documents: i64,
    pub connected: bool,
}

impl FolderRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            parent_id: opt_id(row, "parent_id")?,
            color: row.get("color")?,
            icon: row.get("icon")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocDetail {
    pub id: String,
    pub title: String,
    pub parent_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub starred: bool,
    pub arrived_via: Option<String>,
    pub arrived_label: Option<String>,
    pub blob: String,
    pub media_type: String,
    pub original_name: Option<String>,
    pub file_created_at: Option<String>,
    pub expires_on: Option<String>,
    pub size: i64,
    pub search_text: Option<String>,
}

impl DocDetail {
    #[must_use]
    pub fn editable_body(&self) -> Option<&str> {
        let words = self.search_text.as_deref().unwrap_or_default();
        (editable_text(&self.media_type, self.size, Some(words))
            && usize::try_from(self.size).ok() == Some(words.len()))
        .then_some(words)
    }

    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            parent_id: opt_id(row, "parent_id")?,
            created_at: instant(row, "created_at")?,
            updated_at: instant(row, "updated_at")?,
            starred: row.get("starred")?,
            arrived_via: row.get("arrived_via")?,
            arrived_label: row.get("arrived_label")?,
            blob: blob_hash(row, "blob")?,
            media_type: row.get("media_type")?,
            original_name: row.get("original_name")?,
            file_created_at: opt_instant(row, "file_created_at")?,
            expires_on: row.get("expires_on")?,
            size: row.get("size")?,
            search_text: row.get("search_text")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpiringDocRow {
    pub id: String,
    pub title: String,
    pub parent_id: Option<String>,
    pub expires_on: String,
    pub blob: String,
    pub media_type: String,
    pub size: i64,
}

impl ExpiringDocRow {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            parent_id: opt_id(row, "parent_id")?,
            expires_on: row.get("expires_on")?,
            blob: blob_hash(row, "blob")?,
            media_type: row.get("media_type")?,
            size: row.get("size")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FollowedFolder {
    pub id: String,
    pub external_ref: String,
    pub label: String,
}

impl FollowedFolder {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            external_ref: row.get("ref")?,
            label: row.get("label")?,
        })
    }
}

pub const TOP_LEVEL: Read<DocRow> = read(
    ReadDecl {
        name: "docs.top_level",
        shape: Shape::PagedList,
        sql: "SELECT e.id, e.title, e.parent_id, e.updated_at AS at, \
                     e.starred_at IS NOT NULL AS starred, d.blob, d.media_type, d.file_created_at, b.size,\
   (SELECT substr(text, 1, 400) FROM derivative WHERE blob = d.blob AND variant = 'text') AS lead_text \
              FROM entity e INDEXED BY entity_root_docs CROSS JOIN document d ON d.id = e.id CROSS JOIN blob b ON b.hash = d.blob \
              WHERE e.kind = 'document' AND e.parent_id IS NULL AND e.deleted_at IS NULL \
                AND (e.updated_at, e.id) < (:a, :b) \
              ORDER BY e.updated_at DESC, e.id DESC LIMIT :n",
        params: &[],
        reads: &["entity", "document", "blob", "derivative"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[desc_int("at", "a"), desc_id("id", "b")],
    },
    DocRow::of,
);

pub const IN_FOLDER: Read<DocRow> = read(
    ReadDecl {
        name: "docs.in_folder",
        shape: Shape::PagedList,
        sql: "SELECT e.id, e.title, e.parent_id, e.updated_at AS at, \
                     e.starred_at IS NOT NULL AS starred, d.blob, d.media_type, d.file_created_at, b.size,\
   (SELECT substr(text, 1, 400) FROM derivative WHERE blob = d.blob AND variant = 'text') AS lead_text \
              FROM entity e JOIN document d ON d.id = e.id JOIN blob b ON b.hash = d.blob \
              WHERE e.parent_id = :folder AND e.kind = 'document' AND e.deleted_at IS NULL \
                AND (e.updated_at, e.id) < (:a, :b) \
              ORDER BY e.updated_at DESC, e.id DESC LIMIT :n",
        params: &[param("folder", ParamTy::Id)],
        reads: &["entity", "document", "blob", "derivative"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[desc_int("at", "a"), desc_id("id", "b")],
    },
    DocRow::of,
);

pub const STARRED: Read<DocRow> = read(
    ReadDecl {
        name: "docs.starred",
        shape: Shape::PagedList,
        sql: "SELECT e.id, e.title, e.parent_id, e.updated_at AS at, e.starred_at AS sort_key, \
                     1 AS starred, d.blob, d.media_type, d.file_created_at, b.size,\
   (SELECT substr(text, 1, 400) FROM derivative WHERE blob = d.blob AND variant = 'text') AS lead_text \
              FROM entity e JOIN document d ON d.id = e.id JOIN blob b ON b.hash = d.blob \
              WHERE e.kind = 'document' AND e.starred_at IS NOT NULL AND e.deleted_at IS NULL \
                AND (e.parent_id IS NULL OR e.parent_kind = 'folder') \
                AND (e.starred_at, e.id) < (:a, :b) \
              ORDER BY e.starred_at DESC, e.id DESC LIMIT :n",
        params: &[],
        reads: &["entity", "document", "blob", "derivative"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[desc_int("sort_key", "a"), desc_id("id", "b")],
    },
    DocRow::of,
);

/// Docs' library (top-level and foldered documents, never another item's), newest change first,
/// narrowed by changed-since, a media-type prefix and a label; an empty filter matches all.
pub const LIBRARY: Read<DocRow> = read(
    ReadDecl {
        name: "docs.library",
        shape: Shape::PagedList,
        sql: "SELECT e.id, e.title, e.parent_id, e.updated_at AS at, \
                     e.starred_at IS NOT NULL AS starred, d.blob, d.media_type, d.file_created_at, b.size,\
   (SELECT substr(text, 1, 400) FROM derivative WHERE blob = d.blob AND variant = 'text') AS lead_text \
              FROM entity e INDEXED BY entity_by_updated \
              JOIN document d ON d.id = e.id JOIN blob b ON b.hash = d.blob \
              WHERE e.kind = 'document' AND e.deleted_at IS NULL \
                AND (e.parent_id IS NULL OR e.parent_kind = 'folder') \
                AND e.updated_at >= :since \
                AND (:mt = '' OR substr(d.media_type, 1, length(:mt)) = :mt) \
                AND (:label = x'' OR EXISTS (SELECT 1 FROM edge x \
                     WHERE x.from_id = e.id AND x.to_id = :label AND x.rel = 'tagged')) \
                AND (e.updated_at, e.id) < (:a, :b) \
              ORDER BY e.updated_at DESC, e.id DESC LIMIT :n",
        params: &[
            param("since", ParamTy::Int),
            param("mt", ParamTy::Text),
            param("label", ParamTy::OptId),
        ],
        reads: &["entity", "document", "blob", "edge", "derivative"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[desc_int("at", "a"), desc_id("id", "b")],
    },
    DocRow::of,
);

/// [`LIBRARY`], oldest change first.
pub const LIBRARY_OLDEST: Read<DocRow> = read(
    ReadDecl {
        name: "docs.library_oldest",
        shape: Shape::PagedList,
        sql: "SELECT e.id, e.title, e.parent_id, e.updated_at AS at, \
                     e.starred_at IS NOT NULL AS starred, d.blob, d.media_type, d.file_created_at, b.size,\
   (SELECT substr(text, 1, 400) FROM derivative WHERE blob = d.blob AND variant = 'text') AS lead_text \
              FROM entity e INDEXED BY entity_by_updated \
              JOIN document d ON d.id = e.id JOIN blob b ON b.hash = d.blob \
              WHERE e.kind = 'document' AND e.deleted_at IS NULL \
                AND (e.parent_id IS NULL OR e.parent_kind = 'folder') \
                AND e.updated_at >= :since \
                AND (:mt = '' OR substr(d.media_type, 1, length(:mt)) = :mt) \
                AND (:label = x'' OR EXISTS (SELECT 1 FROM edge x \
                     WHERE x.from_id = e.id AND x.to_id = :label AND x.rel = 'tagged')) \
                AND (e.updated_at, e.id) > (:a, :b) \
              ORDER BY e.updated_at ASC, e.id ASC LIMIT :n",
        params: &[
            param("since", ParamTy::Int),
            param("mt", ParamTy::Text),
            param("label", ParamTy::OptId),
        ],
        reads: &["entity", "document", "blob", "edge", "derivative"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[asc_int("at", "a"), asc_id("id", "b")],
    },
    DocRow::of,
);

/// [`LIBRARY`] by name, A to Z.
pub const LIBRARY_BY_TITLE: Read<DocRow> = read(
    ReadDecl {
        name: "docs.library_by_title",
        shape: Shape::PagedList,
        sql: "SELECT e.id, e.title, e.title AS title_key, e.created_at AS sort_key, \
                     e.parent_id, e.updated_at AS at, e.starred_at IS NOT NULL AS starred, \
                     d.blob, d.media_type, d.file_created_at, b.size,\
   (SELECT substr(text, 1, 400) FROM derivative WHERE blob = d.blob AND variant = 'text') AS lead_text \
              FROM entity e INDEXED BY entity_by_title_nocase \
              JOIN document d ON d.id = e.id JOIN blob b ON b.hash = d.blob \
              WHERE e.kind = 'document' AND e.deleted_at IS NULL \
                AND (e.parent_id IS NULL OR e.parent_kind = 'folder') \
                AND e.updated_at >= :since \
                AND (:mt = '' OR substr(d.media_type, 1, length(:mt)) = :mt) \
                AND (:label = x'' OR EXISTS (SELECT 1 FROM edge x \
                     WHERE x.from_id = e.id AND x.to_id = :label AND x.rel = 'tagged')) \
                AND ((e.title COLLATE NOCASE), e.created_at, e.id) > (:a COLLATE NOCASE, :b, :c) \
              ORDER BY e.title COLLATE NOCASE ASC, e.created_at ASC, e.id ASC LIMIT :n",
        params: &[
            param("since", ParamTy::Int),
            param("mt", ParamTy::Text),
            param("label", ParamTy::OptId),
        ],
        reads: &["entity", "document", "blob", "edge", "derivative"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[
            asc("title_key", "a"),
            asc_int("sort_key", "b"),
            asc_id("id", "c"),
        ],
    },
    DocRow::of,
);

/// [`LIBRARY`] by name, Z to A.
pub const LIBRARY_BY_TITLE_DESC: Read<DocRow> = read(
    ReadDecl {
        name: "docs.library_by_title_desc",
        shape: Shape::PagedList,
        sql: "SELECT e.id, e.title, e.title AS title_key, e.created_at AS sort_key, \
                     e.parent_id, e.updated_at AS at, e.starred_at IS NOT NULL AS starred, \
                     d.blob, d.media_type, d.file_created_at, b.size,\
   (SELECT substr(text, 1, 400) FROM derivative WHERE blob = d.blob AND variant = 'text') AS lead_text \
              FROM entity e INDEXED BY entity_by_title_nocase \
              JOIN document d ON d.id = e.id JOIN blob b ON b.hash = d.blob \
              WHERE e.kind = 'document' AND e.deleted_at IS NULL \
                AND (e.parent_id IS NULL OR e.parent_kind = 'folder') \
                AND e.updated_at >= :since \
                AND (:mt = '' OR substr(d.media_type, 1, length(:mt)) = :mt) \
                AND (:label = x'' OR EXISTS (SELECT 1 FROM edge x \
                     WHERE x.from_id = e.id AND x.to_id = :label AND x.rel = 'tagged')) \
                AND ((e.title COLLATE NOCASE), e.created_at, e.id) < (:a COLLATE NOCASE, :b, :c) \
              ORDER BY e.title COLLATE NOCASE DESC, e.created_at DESC, e.id DESC LIMIT :n",
        params: &[
            param("since", ParamTy::Int),
            param("mt", ParamTy::Text),
            param("label", ParamTy::OptId),
        ],
        reads: &["entity", "document", "blob", "edge", "derivative"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[
            desc("title_key", "a"),
            desc_int("sort_key", "b"),
            desc_id("id", "c"),
        ],
    },
    DocRow::of,
);

/// [`LIBRARY`] by media type, A to Z.
pub const LIBRARY_BY_KIND: Read<DocRow> = read(
    ReadDecl {
        name: "docs.library_by_kind",
        shape: Shape::PagedList,
        sql: "SELECT e.id, e.title, e.parent_id, e.updated_at AS at, \
                     e.starred_at IS NOT NULL AS starred, d.blob, d.media_type, d.file_created_at, b.size,\
   (SELECT substr(text, 1, 400) FROM derivative WHERE blob = d.blob AND variant = 'text') AS lead_text \
              FROM document d INDEXED BY document_by_media_type \
              CROSS JOIN entity e ON e.id = d.id CROSS JOIN blob b ON b.hash = d.blob \
              WHERE e.kind = 'document' AND e.deleted_at IS NULL \
                AND (e.parent_id IS NULL OR e.parent_kind = 'folder') \
                AND e.updated_at >= :since \
                AND (:mt = '' OR substr(d.media_type, 1, length(:mt)) = :mt) \
                AND (:label = x'' OR EXISTS (SELECT 1 FROM edge x \
                     WHERE x.from_id = e.id AND x.to_id = :label AND x.rel = 'tagged')) \
                AND (d.media_type, d.id) > (:a, :b) \
              ORDER BY d.media_type ASC, d.id ASC LIMIT :n",
        params: &[
            param("since", ParamTy::Int),
            param("mt", ParamTy::Text),
            param("label", ParamTy::OptId),
        ],
        reads: &["entity", "document", "blob", "edge", "derivative"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[asc("media_type", "a"), asc_id("id", "b")],
    },
    DocRow::of,
);

/// [`LIBRARY`] by size, largest first.
pub const LIBRARY_BY_SIZE: Read<DocRow> = read(
    ReadDecl {
        name: "docs.library_by_size",
        shape: Shape::PagedList,
        sql: "SELECT e.id, e.title, e.parent_id, e.updated_at AS at, \
                     e.starred_at IS NOT NULL AS starred, d.blob, d.media_type, d.file_created_at, b.size,\
   (SELECT substr(text, 1, 400) FROM derivative WHERE blob = d.blob AND variant = 'text') AS lead_text \
              FROM blob b INDEXED BY blob_by_size \
              CROSS JOIN document d INDEXED BY document_by_blob ON d.blob = b.hash \
              CROSS JOIN entity e ON e.id = d.id \
              WHERE e.kind = 'document' AND e.deleted_at IS NULL \
                AND (e.parent_id IS NULL OR e.parent_kind = 'folder') \
                AND e.updated_at >= :since \
                AND (:mt = '' OR substr(d.media_type, 1, length(:mt)) = :mt) \
                AND (:label = x'' OR EXISTS (SELECT 1 FROM edge x \
                     WHERE x.from_id = e.id AND x.to_id = :label AND x.rel = 'tagged')) \
                AND (b.size, b.hash) <= (:a, :b) AND (b.size, b.hash, d.id) < (:a, :b, :c) \
              ORDER BY b.size DESC, b.hash DESC, d.id DESC LIMIT :n",
        params: &[
            param("since", ParamTy::Int),
            param("mt", ParamTy::Text),
            param("label", ParamTy::OptId),
        ],
        reads: &["entity", "document", "blob", "edge", "derivative"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[
            desc_int("size", "a"),
            desc_hash("blob", "b"),
            desc_id("id", "c"),
        ],
    },
    DocRow::of,
);

/// The Recents count, never a page's.
pub const LIBRARY_COUNT: Read<i64> = read(
    ReadDecl {
        name: "docs.library_count",
        shape: Shape::Aggregate,
        sql: "SELECT count(*) AS count FROM entity e INDEXED BY entity_live_kind \
              JOIN document d ON d.id = e.id \
              WHERE e.kind = 'document' AND e.deleted_at IS NULL \
                AND (e.parent_id IS NULL OR e.parent_kind = 'folder')",
        params: &[],
        reads: &["entity", "document"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row| row.get("count"),
);

/// The Starred count, never a page's.
pub const STARRED_COUNT: Read<i64> = read(
    ReadDecl {
        name: "docs.starred_count",
        shape: Shape::Aggregate,
        sql: "SELECT count(*) AS count FROM entity e INDEXED BY entity_starred \
              JOIN document d ON d.id = e.id \
              WHERE e.kind = 'document' AND e.starred_at IS NOT NULL AND e.deleted_at IS NULL \
                AND (e.parent_id IS NULL OR e.parent_kind = 'folder')",
        params: &[],
        reads: &["entity", "document"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row| row.get("count"),
);

pub const FOLDERS: Read<FolderRow> = read(
    ReadDecl {
        name: "docs.folders",
        shape: Shape::PagedList,
        sql: "SELECT c.id, e.title, e.parent_id, c.color, c.icon \
              FROM grouping c INDEXED BY grouping_by_kind JOIN entity e ON e.id = c.id \
              WHERE c.kind = 'folder' AND e.parent_id IS NULL AND e.deleted_at IS NULL AND c.id > :after_id \
              ORDER BY c.id ASC LIMIT :n",
        params: &[],
        reads: &["grouping", "entity"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[asc_id("id", "after_id")],
    },
    FolderRow::of,
);

pub const FOLDERS_COUNT: Read<i64> = read(
    ReadDecl {
        name: "docs.folders_count",
        shape: Shape::Aggregate,
        sql: "SELECT count(*) \
              FROM grouping c INDEXED BY grouping_by_kind JOIN entity e ON e.id = c.id \
              WHERE c.kind = 'folder' AND e.parent_id IS NULL AND e.deleted_at IS NULL",
        params: &[],
        reads: &["grouping", "entity"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row| row.get(0),
);

pub const SUBFOLDERS: Read<FolderRow> = read(
    ReadDecl {
        name: "docs.subfolders",
        shape: Shape::PagedList,
        sql: "SELECT e.id, e.title, e.parent_id, c.color, c.icon, e.updated_at \
              FROM entity e LEFT JOIN grouping c INDEXED BY grouping_by_kind \
                ON c.kind = 'folder' AND c.id = e.id \
              WHERE e.parent_id = :folder AND e.kind = 'folder' AND e.deleted_at IS NULL \
                AND (e.updated_at, e.id) < (:before_at, :before_id) \
              ORDER BY e.updated_at DESC, e.id DESC LIMIT :n",
        params: &[param("folder", ParamTy::Id)],
        reads: &["entity", "grouping"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[
            desc_int("updated_at", "before_at"),
            desc_id("id", "before_id"),
        ],
    },
    FolderRow::of,
);

pub const BY_ID: Read<DocDetail> = read(
    ReadDecl {
        name: "docs.by_id",
        shape: Shape::ByKey,
        sql: "SELECT entity.id, entity.title, entity.parent_id, entity.created_at, entity.updated_at, \
                     entity.starred_at IS NOT NULL AS starred, entity.arrived_via, entity.arrived_label, \
                     document.blob, document.media_type, document.original_name, document.file_created_at, \
                     document.expires_on, blob.size, \
                     (SELECT text FROM derivative WHERE blob = document.blob AND variant = 'text') AS search_text \
              FROM entity JOIN document ON document.id = entity.id JOIN blob ON blob.hash = document.blob \
              WHERE entity.id = :id AND entity.deleted_at IS NULL",
        params: &[param("id", ParamTy::Id)],
        reads: &["entity", "document", "blob", "derivative"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    DocDetail::of,
);

pub const EXPIRING: Read<ExpiringDocRow> = read(
    ReadDecl {
        name: "docs.expiring",
        shape: Shape::PagedList,
        sql: "SELECT d.id, e.title, e.parent_id, d.expires_on, d.blob, d.media_type, b.size \
              FROM document d INDEXED BY document_by_expires_on \
              JOIN entity e ON e.id = d.id JOIN blob b ON b.hash = d.blob \
              WHERE d.expires_on IS NOT NULL AND e.deleted_at IS NULL \
                AND d.expires_on >= :from_day \
                AND (d.expires_on, d.id) > (:a, :b) \
              ORDER BY d.expires_on ASC, d.id ASC LIMIT :n",
        params: &[param("from_day", ParamTy::Text)],
        reads: &["document", "entity", "blob"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[asc("expires_on", "a"), asc_id("id", "b")],
    },
    ExpiringDocRow::of,
);

pub const FOLDER_SUMMARY: Read<FolderSummary> = read(
    ReadDecl {
        name: "docs.folder_summary",
        shape: Shape::Aggregate,
        sql: "SELECT count(*) AS documents, \
                     EXISTS(SELECT 1 FROM origin WHERE fills = :folder AND system = 'files' AND retired_at IS NULL) AS connected \
              FROM entity INDEXED BY entity_by_home \
              WHERE parent_id = :folder AND kind = 'document' AND deleted_at IS NULL",
        params: &[param("folder", ParamTy::Id)],
        reads: &["entity", "origin"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row| {
        Ok(FolderSummary {
            documents: row.get("documents")?,
            connected: row.get("connected")?,
        })
    },
);

pub const FOLLOWED_FOLDERS_COUNT: Read<i64> = read(
    ReadDecl {
        name: "docs.followed_folders_count",
        shape: Shape::Aggregate,
        sql: "SELECT count(*) FROM origin WHERE system = 'files' AND retired_at IS NULL",
        params: &[],
        reads: &["origin"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row| row.get(0),
);

pub const FOLLOWED_FOLDERS: Read<FollowedFolder> = read(
    ReadDecl {
        name: "docs.followed_folders",
        shape: Shape::PagedList,
        sql: "SELECT id, ref, label \
              FROM origin WHERE system = 'files' AND retired_at IS NULL AND ref > :after_ref \
              ORDER BY ref ASC LIMIT :n",
        params: &[],
        reads: &["origin"],
        across: &[],
        bound: DEFAULT_PAGE,
        cursor: &[asc("ref", "after_ref")],
    },
    FollowedFolder::of,
);

pub const PDF_FORM: Read<i64> = read(
    ReadDecl {
        name: "docs.pdf_form",
        shape: Shape::ByKey,
        sql: "SELECT entity.edit_version FROM entity JOIN document ON document.id = entity.id
               WHERE entity.id = :id AND entity.deleted_at IS NULL AND document.media_type = 'application/pdf'",
        params: &[param("id", ParamTy::Id)],
        reads: &["entity", "document"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row| row.get(0),
);

pub const PDF_SIGNATURE: Read<i64> = read(
    ReadDecl {
        name: "docs.pdf_signature",
        shape: Shape::ByKey,
        sql: "SELECT rev FROM pdf_signature WHERE id = 1",
        params: &[],
        reads: &["pdf_signature"],
        across: &[],
        bound: 1,
        cursor: &[],
    },
    |row| row.get(0),
);

pub const TRASH: Read<Trashed> = trash!("docs.trash", "'document', 'folder'");

pub const READS: &[ReadDecl] = &[
    TOP_LEVEL.decl,
    LIBRARY.decl,
    LIBRARY_OLDEST.decl,
    LIBRARY_BY_TITLE.decl,
    LIBRARY_BY_TITLE_DESC.decl,
    LIBRARY_BY_KIND.decl,
    LIBRARY_BY_SIZE.decl,
    LIBRARY_COUNT.decl,
    STARRED_COUNT.decl,
    IN_FOLDER.decl,
    STARRED.decl,
    FOLDERS.decl,
    FOLDERS_COUNT.decl,
    SUBFOLDERS.decl,
    BY_ID.decl,
    PDF_FORM.decl,
    PDF_SIGNATURE.decl,
    EXPIRING.decl,
    FOLDER_SUMMARY.decl,
    FOLLOWED_FOLDERS_COUNT.decl,
    FOLLOWED_FOLDERS.decl,
    TRASH.decl,
];

pub const KINDS: &[KindDecl] = &[
    KindDecl::new(
        "document",
        "docs",
        "document",
        "documents",
        Trash::Listed("docs.trash"),
    )
    .sits_in(&[
        "folder",
        "transaction",
        "event",
        "workout",
        "note",
        "task",
        "person",
    ])
    .footers(&[
        Footer::Linked,
        Footer::MentionedIn,
        Footer::Origin,
        Footer::Says,
    ])
    .exports(Export::File {
        header: "centraid.documents.v1",
        format: exported,
    })
    .shares(Share::Payload(plain)),
    KindDecl::new(
        "folder",
        "docs",
        "folder",
        "folders",
        Trash::Listed("docs.trash"),
    )
    .sits_in(&["folder"])
    .holds(&["document", "folder"], &["entity.held_counts"])
    .exports(Export::Within("document")),
];
