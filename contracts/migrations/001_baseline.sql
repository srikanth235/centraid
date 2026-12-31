-- The v0 vault schema: the only rung of the ladder, edited in place until the first release.
-- A kind row has a generated `kind` constant and a composite key `(id, kind)` into `entity`; a
-- vocabulary that will grow is a seeded lookup table, and no CHECK or trigger names one of its values.
-- No clock is read here: a command stamps the injected one.

-- linkable        the kind may be an end of a hand-made `link` and the target of a `[[title]]`.
-- may_be_top      a row of the kind may sit at the top level; 0 means it needs a home.
-- may_be_named    a row of the kind may carry a title; 0 means the title must be empty.
-- may_be_unnamed  a row of the kind may have an empty title; 0 means it needs one.
CREATE TABLE entity_kind (
  code         TEXT PRIMARY KEY CHECK (code GLOB '[a-z]*' AND code NOT GLOB '*[^a-z_]*'),
  linkable     INTEGER NOT NULL CHECK (linkable IN (0,1)),
  may_be_top   INTEGER NOT NULL CHECK (may_be_top IN (0,1)),
  may_be_named INTEGER NOT NULL CHECK (may_be_named IN (0,1)),
  may_be_unnamed INTEGER NOT NULL CHECK (may_be_unnamed IN (0,1))
) STRICT, WITHOUT ROWID;

CREATE TABLE home_shape (
  kind      TEXT NOT NULL REFERENCES entity_kind(code) ON DELETE NO ACTION,
  home_kind TEXT NOT NULL REFERENCES entity_kind(code) ON DELETE NO ACTION,
  -- 1: a row in this home is one level deep; it holds no row that sits in such a home itself.
  shallow   INTEGER NOT NULL DEFAULT 0 CHECK (shallow IN (0,1)),
  PRIMARY KEY (kind, home_kind)
) STRICT, WITHOUT ROWID;
CREATE INDEX home_shape_by_home ON home_shape(home_kind, kind);

CREATE TABLE concept_kind (
  code        TEXT PRIMARY KEY REFERENCES entity_kind(code) ON DELETE NO ACTION
) STRICT, WITHOUT ROWID;

-- The vocabularies that grow and are only a list of codes share one table, so a new one is a seed
-- row, not a table; a vocabulary with more columns keeps its own. A column that takes a code carries a
-- generated `<col>_domain` constant and a composite key into `(code, domain)`, as a kind row does.
CREATE TABLE vocab (
  domain TEXT NOT NULL CHECK (domain GLOB '[a-z]*' AND domain NOT GLOB '*[^a-z_]*'),
  code   TEXT NOT NULL CHECK (code GLOB '[a-z]*' AND code NOT GLOB '*[^a-z0-9_-]*'),
  PRIMARY KEY (domain, code)
) STRICT, WITHOUT ROWID;

CREATE TABLE arrival_via_kind (
  via         TEXT NOT NULL,
  via_domain  TEXT GENERATED ALWAYS AS ('arrival_via') VIRTUAL,
  entity_kind TEXT NOT NULL REFERENCES entity_kind(code) ON DELETE NO ACTION,
  PRIMARY KEY (via, entity_kind),
  FOREIGN KEY (via, via_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION
) STRICT, WITHOUT ROWID;
CREATE INDEX arrival_via_kind_by_kind ON arrival_via_kind(entity_kind, via);

-- fills_kind  the kind of home a follow of this system fills; NULL: it fills none.
-- can_retire  stop-following retires the origin instead of deleting it.
-- on_device   the origin may name the device it reads.
CREATE TABLE origin_system (
  code       TEXT PRIMARY KEY CHECK (code GLOB '[a-z]*' AND code NOT GLOB '*[^a-z_]*'),
  fills_kind TEXT REFERENCES entity_kind(code) ON DELETE NO ACTION,
  can_retire INTEGER NOT NULL CHECK (can_retire IN (0,1)),
  on_device  INTEGER NOT NULL CHECK (on_device IN (0,1)),
  UNIQUE (code, fills_kind),
  UNIQUE (code, can_retire),
  UNIQUE (code, on_device)
) STRICT, WITHOUT ROWID;
CREATE INDEX origin_system_by_fills ON origin_system(fills_kind) WHERE fills_kind IS NOT NULL;

CREATE TABLE source_shape (
  system      TEXT NOT NULL REFERENCES origin_system(code) ON DELETE NO ACTION,
  entity_kind TEXT NOT NULL REFERENCES entity_kind(code) ON DELETE NO ACTION,
  PRIMARY KEY (system, entity_kind)
) STRICT, WITHOUT ROWID;
CREATE INDEX source_shape_by_kind ON source_shape(entity_kind, system);

CREATE TABLE derivative_variant (
  code    TEXT PRIMARY KEY CHECK (code GLOB '[a-z]*' AND code NOT GLOB '*[^a-z]*'),
  has_out INTEGER NOT NULL CHECK (has_out IN (0,1)),
  UNIQUE (code, has_out)
) STRICT, WITHOUT ROWID;

CREATE TABLE person_date_kind (
  code   TEXT PRIMARY KEY CHECK (code GLOB '[a-z]*' AND code NOT GLOB '*[^a-z]*'),
  single INTEGER NOT NULL CHECK (single IN (0,1))
) STRICT, WITHOUT ROWID;

-- via_child: the reminder must name a dated child row (a person's date, a Locker date field) when 1, and none when 0.
CREATE TABLE reminder_target (
  kind      TEXT NOT NULL REFERENCES entity_kind(code) ON DELETE NO ACTION,
  via_child INTEGER NOT NULL CHECK (via_child IN (0,1)),
  PRIMARY KEY (kind, via_child)
) STRICT, WITHOUT ROWID;

-- cadence: 'total' is one figure per person and day (`measurement`), 'reading' one taken at a moment (`reading`).
CREATE TABLE health_metric (
  code       TEXT PRIMARY KEY CHECK (code GLOB '[a-z]*' AND code NOT GLOB '*[^a-z_0-9]*'),
  cadence    TEXT NOT NULL CHECK (cadence IN ('total','reading')),
  has_value2 INTEGER NOT NULL CHECK (has_value2 IN (0,1)),
  unit       TEXT NOT NULL CHECK (length(trim(unit)) > 0),
  min_value  REAL,
  max_value  REAL,
  CHECK (cadence = 'reading' OR has_value2 = 0),
  CHECK (min_value IS NULL OR max_value IS NULL OR min_value <= max_value),
  UNIQUE (code, cadence),
  UNIQUE (code, cadence, has_value2)
) STRICT, WITHOUT ROWID;

CREATE TABLE vault (
  id         INTEGER PRIMARY KEY CHECK (id = 1),
  name       TEXT NOT NULL CHECK (length(trim(name)) > 0),
  self_id    BLOB NOT NULL CHECK (length(self_id) = 16),
  self_kind  TEXT GENERATED ALWAYS AS ('person') VIRTUAL,
  currency   TEXT NOT NULL CHECK (length(currency) = 3 AND currency GLOB '[A-Z][A-Z][A-Z]'),
  zone       TEXT CHECK (zone IS NULL OR length(trim(zone)) > 0),
  created_at INTEGER NOT NULL CHECK (created_at >= 0),
  -- How many commits changed something a screen reads, and when the last did, on the vault's
  -- clock: a takeover compares the counter to tell which copy is ahead (#1146). Bumped by the
  -- commit guard, once per such commit; nothing else writes them.
  writes     INTEGER NOT NULL DEFAULT 0 CHECK (writes >= 0),
  written_at INTEGER CHECK (written_at IS NULL OR written_at >= 0),
  -- Stamped once on the first non-starter member write so first-item checks are O(1).
  first_member_item_at INTEGER CHECK (first_member_item_at IS NULL OR first_member_item_at >= 0),
  -- Vault-local random key for keyed tombstone suppression fingerprints (`source_fingerprint`).
  match_secret BLOB NOT NULL CHECK (length(match_secret) = 32),
  FOREIGN KEY (self_id, self_kind) REFERENCES entity(id, kind) ON DELETE NO ACTION DEFERRABLE INITIALLY DEFERRED
) STRICT;

-- A15: the queue of what the index file owes, written in the SAME commit as the change. WAL gives no
-- atomic transaction across two files, so there is no boolean "stale" stamp; this is the catch-up
-- (the idle pass drains it and a rebuild empties it).
--   n      the owed entity's `entity.n`. No foreign key on purpose: a purged entity's rows must still be
--          removed from the index, and A18 means the number is never given to another item.
--   after  NULL: re-index (or remove) the entity itself. Not NULL: a label whose title is part of its
--          members' text; its members are owed in id order after this id (a label of thousands would
--          hold the vault for seconds, so a commit writes the first piece and leaves the rest here, #1146).
-- Keep the queue beside the write counter and entity sequence so one backup range covers all three.
CREATE TABLE search_owed (
  n     INTEGER PRIMARY KEY,
  after BLOB CHECK (after IS NULL OR length(after) = 16)
) STRICT;

CREATE TABLE entity (
  -- A18: AUTOINCREMENT, so a row number is never reused. Both search indexes (a separate file, A15)
  -- and the spatial index use it as their row id; a reused number would show a purged item's words
  -- under a new item.
  n          INTEGER PRIMARY KEY AUTOINCREMENT,
  id         BLOB NOT NULL UNIQUE CHECK (length(id) = 16),
  kind       TEXT NOT NULL REFERENCES entity_kind(code) ON DELETE NO ACTION,
  title      TEXT NOT NULL,
  -- ONE home column for every kind; `home_shape` says which kind may sit in which and `parent_kind` is the
  -- home's kind. A holder trashes what it holds. A photo or document captured inside an item takes it as its home.
  parent_id   BLOB CHECK (parent_id IS NULL OR length(parent_id) = 16),
  parent_kind TEXT,
  created_at INTEGER NOT NULL CHECK (created_at >= 0),
  updated_at INTEGER NOT NULL CHECK (updated_at >= 0),
  -- Monotonic concurrency version bumped on every committed mutation (including folded autosaves,
  -- child edits, and undo) so stale editors never overwrite newer work.
  edit_version INTEGER NOT NULL DEFAULT 0 CHECK (edit_version >= 0),
  deleted_at INTEGER CHECK (deleted_at IS NULL OR deleted_at >= 0),
  purge_at   INTEGER CHECK (purge_at IS NULL OR purge_at >= 0),
  -- A13: the holder whose trash took this row with it; NULL when it was trashed on its own. A restore
  -- of the holder brings back exactly the rows naming it, and no timestamp is compared.
  trashed_by BLOB REFERENCES entity(id) ON DELETE SET NULL CHECK (trashed_by IS NULL OR length(trashed_by) = 16),
  starred_at  INTEGER CHECK (starred_at IS NULL OR starred_at >= 0),
  archived_at INTEGER CHECK (archived_at IS NULL OR archived_at >= 0),
  arrived_via   TEXT,
  arrived_label TEXT CHECK (arrived_label IS NULL OR length(trim(arrived_label)) > 0),
  CHECK (parent_id IS NULL OR parent_id <> id),
  CHECK ((parent_id IS NULL) = (parent_kind IS NULL)),
  CHECK ((deleted_at IS NULL) = (purge_at IS NULL)),
  CHECK (trashed_by IS NULL OR deleted_at IS NOT NULL),
  CHECK (trashed_by IS NULL OR trashed_by <> id),
  CHECK ((arrived_via IS NULL) = (arrived_label IS NULL)),
  UNIQUE (id, kind),
  FOREIGN KEY (arrived_via, kind) REFERENCES arrival_via_kind(via, entity_kind) ON DELETE NO ACTION,
  FOREIGN KEY (parent_id, parent_kind) REFERENCES entity(id, kind) ON DELETE NO ACTION,
  FOREIGN KEY (kind, parent_kind) REFERENCES home_shape(kind, home_kind) ON DELETE NO ACTION
) STRICT;
CREATE INDEX entity_by_title   ON entity(kind, deleted_at, title, id);
CREATE INDEX entity_by_updated ON entity(kind, deleted_at, updated_at, id);
CREATE INDEX entity_by_title_nocase ON entity(kind, title COLLATE NOCASE, created_at, id) WHERE deleted_at IS NULL;
CREATE INDEX entity_by_created ON entity(kind, created_at, id);
CREATE INDEX entity_purge      ON entity(purge_at) WHERE purge_at IS NOT NULL;
CREATE INDEX entity_trashed    ON entity(deleted_at, n) WHERE deleted_at IS NOT NULL;
CREATE INDEX entity_trashed_title ON entity(title COLLATE NOCASE, deleted_at DESC, n) WHERE deleted_at IS NOT NULL;
CREATE INDEX entity_by_home    ON entity(parent_id, kind, updated_at, id) WHERE parent_id IS NOT NULL;
CREATE INDEX entity_root_docs ON entity(kind, updated_at, id)
  WHERE kind = 'document' AND deleted_at IS NULL AND parent_id IS NULL;
CREATE INDEX entity_by_trashed_by ON entity(trashed_by) WHERE trashed_by IS NOT NULL;
CREATE INDEX entity_starred    ON entity(kind, starred_at, id)  WHERE starred_at IS NOT NULL;
CREATE INDEX entity_archived   ON entity(kind, archived_at, id) WHERE archived_at IS NOT NULL;
CREATE INDEX entity_live_kind  ON entity(kind, parent_id) WHERE deleted_at IS NULL;
CREATE INDEX entity_by_arrival ON entity(arrived_via, kind) WHERE arrived_via IS NOT NULL;
CREATE TRIGGER entity_kind_is_fixed BEFORE UPDATE OF id, kind ON entity
  BEGIN SELECT RAISE(ABORT, 'an entity''s id and kind never change'); END;
CREATE TRIGGER entity_kind_rules_on_insert BEFORE INSERT ON entity
  BEGIN
    SELECT RAISE(ABORT, 'this kind needs a home')
     WHERE new.parent_id IS NULL
       AND EXISTS (SELECT 1 FROM entity_kind WHERE code = new.kind AND may_be_top = 0);
    SELECT RAISE(ABORT, 'this kind carries no name')
     WHERE length(trim(new.title)) > 0
       AND EXISTS (SELECT 1 FROM entity_kind WHERE code = new.kind AND may_be_named = 0);
    SELECT RAISE(ABORT, 'this kind needs a name')
     WHERE length(trim(new.title)) = 0
       AND EXISTS (SELECT 1 FROM entity_kind WHERE code = new.kind AND may_be_unnamed = 0);
  END;
CREATE TRIGGER entity_kind_rules_on_update BEFORE UPDATE OF title, parent_id ON entity
  BEGIN
    SELECT RAISE(ABORT, 'this kind needs a home')
     WHERE new.parent_id IS NULL
       AND EXISTS (SELECT 1 FROM entity_kind WHERE code = new.kind AND may_be_top = 0);
    SELECT RAISE(ABORT, 'this kind carries no name')
     WHERE length(trim(new.title)) > 0
       AND EXISTS (SELECT 1 FROM entity_kind WHERE code = new.kind AND may_be_named = 0);
    SELECT RAISE(ABORT, 'this kind needs a name')
     WHERE length(trim(new.title)) = 0
       AND EXISTS (SELECT 1 FROM entity_kind WHERE code = new.kind AND may_be_unnamed = 0);
  END;
CREATE TRIGGER entity_home_is_acyclic BEFORE UPDATE OF parent_id ON entity
  WHEN new.parent_id IS NOT NULL
  BEGIN
    SELECT RAISE(ABORT, 'that home is already inside this item: a home has no loops')
     WHERE EXISTS (
       WITH RECURSIVE ancestors(id) AS (
         SELECT new.parent_id
         UNION
         SELECT e.parent_id FROM entity e JOIN ancestors a ON e.id = a.id WHERE e.parent_id IS NOT NULL)
       SELECT 1 FROM ancestors WHERE id = new.id);
  END;
CREATE TRIGGER task_one_level_of_subtasks BEFORE INSERT ON entity
  WHEN new.parent_id IS NOT NULL
   AND EXISTS (SELECT 1 FROM home_shape WHERE kind = new.kind AND home_kind = new.parent_kind AND shallow = 1)
   AND EXISTS (SELECT 1 FROM entity p JOIN home_shape h ON h.kind = p.kind AND h.home_kind = p.parent_kind AND h.shallow = 1
                WHERE p.id = new.parent_id)
  BEGIN SELECT RAISE(ABORT, 'a subtask cannot have subtasks of its own'); END;
CREATE TRIGGER task_one_level_of_subtasks_on_update BEFORE UPDATE OF parent_id ON entity
  WHEN new.parent_id IS NOT NULL
   AND EXISTS (SELECT 1 FROM home_shape WHERE kind = new.kind AND home_kind = new.parent_kind AND shallow = 1)
   AND (EXISTS (SELECT 1 FROM entity p JOIN home_shape h ON h.kind = p.kind AND h.home_kind = p.parent_kind AND h.shallow = 1
                 WHERE p.id = new.parent_id)
        OR EXISTS (SELECT 1 FROM entity c JOIN home_shape h ON h.kind = c.kind AND h.home_kind = c.parent_kind AND h.shallow = 1
                    WHERE c.parent_id = new.id))
  BEGIN SELECT RAISE(ABORT, 'a subtask cannot have subtasks of its own'); END;
-- A13, A19: nothing live sits inside a trash. A row is not made in, moved into or restored under a
-- home that is in the trash. A row restored out of a trashed home leaves it first (to the top level,
-- where its kind may sit); a holder that comes back brings back the rows that name it. (A holder's own trash updates its members
-- to deleted, which none of these catch.)
CREATE TRIGGER entity_not_born_in_a_trash BEFORE INSERT ON entity
  WHEN new.deleted_at IS NULL AND new.parent_id IS NOT NULL
   AND EXISTS (SELECT 1 FROM entity h WHERE h.id = new.parent_id AND h.deleted_at IS NOT NULL)
  BEGIN SELECT RAISE(ABORT, 'that home is in the trash: restore it first'); END;
CREATE TRIGGER entity_not_moved_into_a_trash BEFORE UPDATE OF parent_id ON entity
  WHEN new.deleted_at IS NULL AND new.parent_id IS NOT NULL
   AND EXISTS (SELECT 1 FROM entity h WHERE h.id = new.parent_id AND h.deleted_at IS NOT NULL)
  BEGIN SELECT RAISE(ABORT, 'that home is in the trash: restore it first'); END;
CREATE TRIGGER entity_not_restored_into_a_trash BEFORE UPDATE OF deleted_at ON entity
  WHEN old.deleted_at IS NOT NULL AND new.deleted_at IS NULL
   AND EXISTS (SELECT 1 FROM entity h WHERE h.deleted_at IS NOT NULL AND h.id = new.parent_id)
  BEGIN SELECT RAISE(ABORT, 'that home is in the trash: restore it first'); END;

-- label_kind  the kind of the label a relation wears; NULL: no label.
-- ordered     the relation keeps a `position`.
-- anchored    the edge may carry an `anchor` (where in a note's text it was made): only a note's `about`.
-- `*` means any linkable kind (`entity_kind.linkable`), as `linked` and `mention` use it.
CREATE TABLE edge_shape (
  rel        TEXT NOT NULL CHECK (rel GLOB '[a-z]*' AND rel NOT GLOB '*[^a-z_]*'),
  from_kind  TEXT NOT NULL,
  to_kind    TEXT NOT NULL,
  label_kind TEXT,
  ordered    INTEGER NOT NULL DEFAULT 0 CHECK (ordered IN (0,1)),
  anchored   INTEGER NOT NULL DEFAULT 0 CHECK (anchored IN (0,1)),
  PRIMARY KEY (rel, from_kind, to_kind)
) STRICT, WITHOUT ROWID;

-- SQLite requires every WITHOUT ROWID key component to be non-null. Only the
-- storage key uses an empty blob. Reads and the cascading FK see NULL or an ID.
CREATE TABLE edge (
  from_id     BLOB NOT NULL REFERENCES entity(id) ON DELETE CASCADE CHECK (length(from_id) = 16),
  rel         TEXT NOT NULL,
  to_id       BLOB NOT NULL REFERENCES entity(id) ON DELETE CASCADE CHECK (length(to_id) = 16),
  label_key   BLOB NOT NULL DEFAULT x'' CHECK (length(label_key) IN (0, 16)),
  label_id    BLOB GENERATED ALWAYS AS (nullif(label_key, x'')) VIRTUAL REFERENCES entity(id) ON DELETE CASCADE,
  from_filing INTEGER NOT NULL DEFAULT 0 CHECK (from_filing = 0 OR (from_filing = 1 AND rel = 'attached')),
  from_text   INTEGER NOT NULL DEFAULT 0 CHECK (from_text = 0 OR (from_text = 1 AND rel = 'tagged')),
  position    REAL,
  anchor      TEXT CHECK (anchor IS NULL OR (json_valid(anchor) AND json_type(anchor) IS 'object' AND json_type(anchor, '$.v') IS 'integer' AND coalesce(json_extract(anchor, '$.v'), 0) >= 1)),
  created_at  INTEGER NOT NULL CHECK (created_at >= 0),
  PRIMARY KEY (from_id, rel, to_id, label_key),
  CHECK (from_id <> to_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX edge_reverse ON edge(to_id, rel, from_id);
CREATE INDEX edge_order   ON edge(from_id, rel, position) WHERE position IS NOT NULL;
CREATE INDEX edge_label   ON edge(label_id) WHERE label_id IS NOT NULL;
CREATE TRIGGER edge_has_a_shape BEFORE INSERT ON edge
  WHEN NOT EXISTS (
    SELECT 1 FROM edge_shape s
      JOIN entity f ON f.id = new.from_id JOIN entity_kind fk ON fk.code = f.kind
      JOIN entity t ON t.id = new.to_id   JOIN entity_kind tk ON tk.code = t.kind
      LEFT JOIN entity l ON new.label_id IS NOT NULL AND l.id = new.label_id
     WHERE s.rel = new.rel
       AND (s.from_kind = f.kind OR (s.from_kind = '*' AND fk.linkable = 1))
       AND (s.to_kind   = t.kind OR (s.to_kind   = '*' AND tk.linkable = 1))
       AND ((new.label_id IS NULL AND s.label_kind IS NULL) OR (new.label_id IS NOT NULL AND l.kind = s.label_kind))
       AND (new.position IS NULL OR s.ordered = 1)
       AND (new.anchor IS NULL OR s.anchored = 1))
  BEGIN SELECT RAISE(ABORT, 'no edge of this relation joins these kinds, or it cannot carry this'); END;
CREATE TRIGGER edge_anchor_needs_an_anchored_shape BEFORE UPDATE OF anchor ON edge
  WHEN new.anchor IS NOT NULL AND NOT EXISTS (
    SELECT 1 FROM edge_shape s
      JOIN entity f ON f.id = new.from_id JOIN entity_kind fk ON fk.code = f.kind
      JOIN entity t ON t.id = new.to_id   JOIN entity_kind tk ON tk.code = t.kind
     WHERE s.rel = new.rel AND s.anchored = 1
       AND (s.from_kind = f.kind OR (s.from_kind = '*' AND fk.linkable = 1))
       AND (s.to_kind   = t.kind OR (s.to_kind   = '*' AND tk.linkable = 1)))
  BEGIN SELECT RAISE(ABORT, 'this edge cannot carry an anchor'); END;
CREATE TRIGGER edge_position_needs_an_ordered_shape BEFORE UPDATE OF position ON edge
  WHEN new.position IS NOT NULL AND NOT EXISTS (
    SELECT 1 FROM edge_shape s
      JOIN entity f ON f.id = new.from_id JOIN entity_kind fk ON fk.code = f.kind
      JOIN entity t ON t.id = new.to_id   JOIN entity_kind tk ON tk.code = t.kind
     WHERE s.rel = new.rel AND s.ordered = 1
       AND (s.from_kind = f.kind OR (s.from_kind = '*' AND fk.linkable = 1))
       AND (s.to_kind   = t.kind OR (s.to_kind   = '*' AND tk.linkable = 1)))
  BEGIN SELECT RAISE(ABORT, 'this edge cannot keep a place in a list'); END;
CREATE TRIGGER edge_ends_are_fixed BEFORE UPDATE OF from_id, rel, to_id, label_key ON edge
  BEGIN SELECT RAISE(ABORT, 'an edge''s ends never change; remove it and add another'); END;

CREATE TABLE mention (
  token_id    BLOB PRIMARY KEY CHECK (length(token_id) = 16),
  source_id   BLOB NOT NULL REFERENCES entity(id) ON DELETE CASCADE CHECK (length(source_id) = 16),
  slot        TEXT NOT NULL DEFAULT '',
  token_index INTEGER CHECK (token_index >= 0),
  wikilink    TEXT NOT NULL CHECK (length(trim(wikilink)) > 0),
  UNIQUE (source_id, slot, token_index),
  UNIQUE (token_id, source_id)
) STRICT;
CREATE INDEX mention_by_words ON mention(wikilink COLLATE NOCASE, source_id) WHERE token_index IS NOT NULL;

CREATE TABLE mention_match (
  token_id  BLOB NOT NULL,
  source_id BLOB NOT NULL,
  target_id BLOB NOT NULL REFERENCES entity(id) ON DELETE CASCADE,
  -- 0 resolves by title, 1 is a single explicit pick, 2 retains a target after a rename.
  binding   INTEGER NOT NULL CHECK (binding IN (0, 1, 2)),
  PRIMARY KEY (token_id, target_id),
  FOREIGN KEY (token_id, source_id) REFERENCES mention(token_id, source_id) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;
CREATE INDEX match_by_target ON mention_match(target_id, source_id, token_id);
CREATE TRIGGER match_insert BEFORE INSERT ON mention_match
  WHEN NOT EXISTS (
    SELECT 1 FROM entity e JOIN mention m ON m.token_id = new.token_id
     WHERE e.id = new.target_id AND e.id <> m.source_id
       AND e.kind IN (SELECT code FROM entity_kind WHERE linkable = 1))
    OR EXISTS (
    SELECT 1 FROM mention_match WHERE token_id = new.token_id AND (new.binding = 1 OR binding = 1))
  BEGIN SELECT RAISE(ABORT, 'cannot mention this item or mix a pick with other targets'); END;
CREATE TRIGGER match_fixed BEFORE UPDATE ON mention_match
  WHEN old.source_id <> new.source_id OR old.token_id <> new.token_id
    OR (old.binding <> new.binding AND NOT (old.binding = 0 AND new.binding = 2))
    OR (old.target_id <> new.target_id AND NOT EXISTS (
      SELECT 1 FROM entity e JOIN entity_kind k ON e.kind = k.code
       WHERE e.id = new.target_id AND k.linkable = 1 AND e.id <> new.source_id))
  BEGIN SELECT RAISE(ABORT, 'replace changed mention bindings together'); END;
CREATE TRIGGER retain_renamed_match AFTER UPDATE OF title ON entity WHEN old.title <> new.title
  BEGIN UPDATE mention_match SET binding = 2 WHERE target_id = new.id AND binding = 0; END;

CREATE TABLE grouping (
  id               BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind             TEXT NOT NULL,
  is_label         INTEGER NOT NULL DEFAULT 0 CHECK (is_label IN (0, 1)),
  key            TEXT,
  color          TEXT,
  icon             TEXT CHECK (icon IS NULL OR length(trim(icon)) > 0),
  cover_photo_id   BLOB REFERENCES photo(id) ON DELETE SET NULL CHECK (cover_photo_id IS NULL OR length(cover_photo_id) = 16),
  position         REAL NOT NULL DEFAULT 0,
  label_type       TEXT GENERATED ALWAYS AS (CASE WHEN is_label = 1 THEN kind END) VIRTUAL,
  collection_type  TEXT GENERATED ALWAYS AS (CASE WHEN is_label = 0 THEN kind END) VIRTUAL,
  kind_domain      TEXT GENERATED ALWAYS AS ('container_kind') VIRTUAL,
  color_domain     TEXT GENERATED ALWAYS AS ('palette') VIRTUAL,
  UNIQUE (kind, key),
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE,
  FOREIGN KEY (label_type) REFERENCES concept_kind(code) ON DELETE NO ACTION,
  FOREIGN KEY (collection_type, kind_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  FOREIGN KEY (color, color_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  CHECK ((key IS NOT NULL) = is_label),
  CHECK (is_label = 0 OR (color IS NULL AND icon IS NULL AND position = 0 AND cover_photo_id IS NULL)),
  CHECK (cover_photo_id IS NULL OR kind = 'album')
) STRICT;
-- The public keyset page still exposes only collection rows and columns.
CREATE VIEW container AS
  SELECT id, kind, kind_domain, color, color_domain, icon, cover_photo_id, position
    FROM grouping WHERE is_label = 0;
CREATE INDEX grouping_by_kind ON grouping(kind, id);
CREATE INDEX grouping_labels ON grouping(label_type) WHERE label_type IS NOT NULL;
CREATE INDEX grouping_collections ON grouping(collection_type) WHERE collection_type IS NOT NULL;
CREATE INDEX grouping_by_color ON grouping(color) WHERE color IS NOT NULL;
CREATE INDEX grouping_by_cover_photo ON grouping(cover_photo_id) WHERE cover_photo_id IS NOT NULL;

CREATE TRIGGER container_cover_is_album_member_on_insert BEFORE INSERT ON grouping
  WHEN new.cover_photo_id IS NOT NULL
   AND NOT EXISTS (SELECT 1 FROM edge WHERE from_id = new.id AND rel = 'contains' AND to_id = new.cover_photo_id)
  BEGIN SELECT RAISE(ABORT, 'an album cover must be a photograph in that album'); END;
CREATE TRIGGER container_cover_is_album_member_on_update BEFORE UPDATE OF cover_photo_id ON grouping
  WHEN new.cover_photo_id IS NOT NULL
   AND NOT EXISTS (SELECT 1 FROM edge WHERE from_id = new.id AND rel = 'contains' AND to_id = new.cover_photo_id)
  BEGIN SELECT RAISE(ABORT, 'an album cover must be a photograph in that album'); END;
CREATE TRIGGER edge_remove_clears_album_cover AFTER DELETE ON edge
  WHEN old.rel = 'contains'
  BEGIN UPDATE grouping SET cover_photo_id = NULL WHERE id = old.from_id AND cover_photo_id = old.to_id; END;

CREATE TABLE blob (
  hash BLOB PRIMARY KEY CHECK (length(hash) = 32),
  size INTEGER NOT NULL CHECK (size >= 0)
) STRICT, WITHOUT ROWID;
CREATE UNIQUE INDEX blob_by_size ON blob(size, hash);

-- A1: a variant is a lookup row; whether it is a file or text is its `has_out` attribute, and the
-- row's own shape says which it is (`has_out` is generated from `out`), so the key checks the pair.
CREATE TABLE derivative (
  blob       BLOB NOT NULL REFERENCES blob(hash) ON DELETE CASCADE CHECK (length(blob) = 32),
  variant    TEXT NOT NULL,
  out        BLOB REFERENCES blob(hash) ON DELETE NO ACTION CHECK (out IS NULL OR length(out) = 32),
  media_type TEXT,
  text       TEXT,
  created_at INTEGER NOT NULL CHECK (created_at >= 0),
  has_out    INTEGER GENERATED ALWAYS AS (out IS NOT NULL) VIRTUAL,
  PRIMARY KEY (blob, variant),
  FOREIGN KEY (variant, has_out) REFERENCES derivative_variant(code, has_out) ON DELETE NO ACTION,
  CHECK ((out IS NULL) = (media_type IS NULL)),
  CHECK ((out IS NULL) = (text IS NOT NULL))
) STRICT;
CREATE INDEX derivative_by_out ON derivative(out) WHERE out IS NOT NULL;
CREATE INDEX derivative_by_variant ON derivative(variant, blob);

CREATE TABLE origin (
  id         BLOB PRIMARY KEY CHECK (length(id) = 16),
  system     TEXT NOT NULL REFERENCES origin_system(code) ON DELETE NO ACTION,
  ref        TEXT NOT NULL CHECK (length(trim(ref)) > 0),
  label      TEXT NOT NULL CHECK (length(trim(label)) > 0),
  device_id  TEXT CHECK (device_id IS NULL OR length(trim(device_id)) > 0),
  fills      BLOB CHECK (fills IS NULL OR length(fills) = 16),
  fills_kind TEXT,
  cursor     TEXT,
  config     TEXT CHECK (config IS NULL OR (json_valid(config) AND json_type(config) IS 'object' AND json_type(config, '$.v') IS 'integer' AND coalesce(json_extract(config, '$.v'), 0) >= 1)),
  created_at INTEGER NOT NULL CHECK (created_at >= 0),
  -- Stop following RETIRES an origin instead of deleting it: it keeps its `fills` and its sources,
  -- so following the same `ref` again finds them. A retired origin is followed by nobody.
  retired_at INTEGER CHECK (retired_at IS NULL OR retired_at >= 0),
  -- When the last pass over the store finished: a moment, never a claim the store is followed
  -- all the time. A retired origin has none, so a store followed again says nothing until read.
  read_at    INTEGER CHECK (read_at IS NULL OR read_at >= 0),
  retired INTEGER GENERATED ALWAYS AS (CASE WHEN retired_at IS NOT NULL THEN 1 END) VIRTUAL,
  bound   INTEGER GENERATED ALWAYS AS (CASE WHEN device_id  IS NOT NULL THEN 1 END) VIRTUAL,
  UNIQUE (system, ref),
  UNIQUE (id, system),
  CHECK ((fills IS NULL) = (fills_kind IS NULL)),
  CHECK (cursor IS NULL OR device_id IS NOT NULL),
  CHECK (cursor IS NULL OR retired_at IS NULL),
  CHECK (read_at IS NULL OR retired_at IS NULL),
  FOREIGN KEY (system, fills_kind) REFERENCES origin_system(code, fills_kind) ON DELETE NO ACTION,
  FOREIGN KEY (system, retired)    REFERENCES origin_system(code, can_retire) ON DELETE NO ACTION,
  FOREIGN KEY (system, bound)      REFERENCES origin_system(code, on_device)  ON DELETE NO ACTION,
  FOREIGN KEY (fills, fills_kind)  REFERENCES entity(id, kind) ON DELETE NO ACTION
) STRICT;
CREATE UNIQUE INDEX origin_one_per_home ON origin(fills) WHERE fills IS NOT NULL;

-- A9: a record may be stated by several sources (a merged person keeps every one it had). Each
-- source's own `stated` is what the field-by-field three-way merge compares against.
CREATE TABLE source (
  id          BLOB PRIMARY KEY CHECK (length(id) = 16),
  origin_id   BLOB NOT NULL CHECK (length(origin_id) = 16),
  system      TEXT NOT NULL,
  external_id TEXT NOT NULL CHECK (length(trim(external_id)) > 0),
  device_id   TEXT CHECK (device_id IS NULL OR length(trim(device_id)) > 0),
  entity_id   BLOB CHECK (entity_id IS NULL OR length(entity_id) = 16),
  entity_kind TEXT,
  stated_shape INTEGER CHECK (stated_shape IS NULL OR stated_shape > 0),
  stated      TEXT CHECK (stated IS NULL OR (json_valid(stated) AND json_type(stated) = 'object')),
  stated_title TEXT,
  seen_at     INTEGER NOT NULL CHECK (seen_at >= 0),
  -- When the follower trashed the row because its record left a complete read: the trash it may
  -- undo if the record returns and the member has not touched the row since (#1146).
  gone_at     INTEGER CHECK (gone_at IS NULL OR gone_at >= 0),
  bound       INTEGER GENERATED ALWAYS AS (CASE WHEN device_id IS NOT NULL THEN 1 END) VIRTUAL,
  FOREIGN KEY (origin_id, system) REFERENCES origin(id, system) ON DELETE NO ACTION,
  FOREIGN KEY (system, bound)     REFERENCES origin_system(code, on_device) ON DELETE NO ACTION,
  FOREIGN KEY (system, entity_kind) REFERENCES source_shape(system, entity_kind) ON DELETE NO ACTION,
  FOREIGN KEY (entity_id, entity_kind) REFERENCES entity(id, kind) ON DELETE NO ACTION,
  CHECK ((entity_id IS NULL) = (entity_kind IS NULL)),
  CHECK ((entity_id IS NULL) = (stated IS NULL)),
  CHECK ((stated IS NULL) = (stated_shape IS NULL)),
  CHECK (entity_id IS NOT NULL OR (stated_title IS NULL AND gone_at IS NULL))
) STRICT;
CREATE UNIQUE INDEX source_key    ON source(origin_id, external_id, ifnull(device_id, ''));
CREATE INDEX source_by_entity ON source(entity_id) WHERE entity_id IS NOT NULL;
CREATE INDEX source_by_seen ON source(system, seen_at, id);
CREATE INDEX source_gone ON source(gone_at, id) WHERE gone_at IS NOT NULL;
CREATE TRIGGER source_tombstone_is_final BEFORE UPDATE OF entity_id ON source
  WHEN old.entity_id IS NULL AND new.entity_id IS NOT NULL
  BEGIN SELECT RAISE(ABORT, 'a purged row''s source never takes a row again'); END;
CREATE TRIGGER source_never_names_the_owner BEFORE INSERT ON source
  WHEN new.entity_id IS NOT NULL AND new.entity_id IS (SELECT self_id FROM vault)
  BEGIN SELECT RAISE(ABORT, 'a source never names the vault''s owner'); END;
CREATE TRIGGER source_never_moves_to_the_owner BEFORE UPDATE OF entity_id ON source
  WHEN new.entity_id IS NOT NULL AND new.entity_id IS (SELECT self_id FROM vault)
  BEGIN SELECT RAISE(ABORT, 'a source never names the vault''s owner'); END;

-- Vault-keyed BLAKE3 fingerprints of the minimum replacement-phone matching fields kept for a
-- purged source tombstone so no plaintext merchant, amount, or contact details survive purge.
CREATE TABLE source_fingerprint (
  source_id   BLOB NOT NULL REFERENCES source(id) ON DELETE CASCADE CHECK (length(source_id) = 16),
  fingerprint BLOB NOT NULL CHECK (length(fingerprint) = 32),
  origin_id   BLOB CHECK (origin_id IS NULL OR length(origin_id) = 16),
  device_id   TEXT,
  PRIMARY KEY (source_id, fingerprint)
) STRICT, WITHOUT ROWID;
CREATE INDEX source_fingerprint_by_fp ON source_fingerprint(fingerprint, origin_id, device_id, source_id)
  WHERE device_id IS NOT NULL;
CREATE TRIGGER fingerprint_from_source AFTER INSERT ON source_fingerprint
  BEGIN
    UPDATE source_fingerprint
       SET (origin_id, device_id) = (SELECT origin_id, device_id FROM source
                                    WHERE id = new.source_id AND entity_id IS NULL)
     WHERE source_id = new.source_id AND fingerprint = new.fingerprint;
  END;
CREATE TRIGGER fingerprint_follows_source AFTER UPDATE OF entity_id, origin_id, device_id ON source
  WHEN new.entity_id IS NULL
  BEGIN
    UPDATE source_fingerprint SET origin_id = new.origin_id, device_id = new.device_id
     WHERE source_id = new.id;
  END;
CREATE TRIGGER fingerprint_matches_source BEFORE UPDATE OF source_id, origin_id, device_id ON source_fingerprint
  WHEN (new.origin_id, new.device_id) IS NOT
       (SELECT origin_id, device_id FROM source WHERE id = new.source_id AND entity_id IS NULL)
  BEGIN SELECT RAISE(ABORT, 'fingerprint must match its tombstone'); END;

-- Every record's history: one row per commit that changed an entity, holding its state as it was
-- BEFORE that commit. `state` is canonical JSON of the title, the kind row and its owned children
-- (B1: `budget`, `rule`, `occurrence` and edges are not part of a host's snapshot), minus the
-- columns `history::OMITTED` names. A hash never sits in `state`: every blob a version names is a
-- `revision_blob` row (B3). `history::settle` writes these at commit.
CREATE TABLE revision (
  entity_id  BLOB NOT NULL REFERENCES entity(id) ON DELETE CASCADE CHECK (length(entity_id) = 16),
  seq        INTEGER NOT NULL CHECK (seq >= 1),
  at         INTEGER NOT NULL CHECK (at >= 0),
  actor      TEXT NOT NULL CHECK (actor IN ('member','assistant','store')),
  origin_id  BLOB REFERENCES origin(id) ON DELETE NO ACTION CHECK (origin_id IS NULL OR length(origin_id) = 16),
  operation_id BLOB CHECK (operation_id IS NULL OR length(operation_id) = 16),
  cause      TEXT NOT NULL DEFAULT '',
  shape      INTEGER NOT NULL CHECK (shape >= 1),
  state      TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(state)),
  body       TEXT,
  -- Whether a quiet save (an editor's autosave) made this version, and when its session last folded
  -- another in (NULL: never). A quiet save of the same command by the same actor within ten idle
  -- minutes, and within an hour of `at`, writes no version.
  autosave   INTEGER NOT NULL DEFAULT 0 CHECK (autosave IN (0, 1)),
  touched_at INTEGER CHECK (touched_at IS NULL OR touched_at >= 0),
  CHECK ((actor = 'store') = (origin_id IS NOT NULL)),
  PRIMARY KEY (entity_id, seq)
) STRICT;
CREATE INDEX revision_by_origin ON revision(origin_id) WHERE origin_id IS NOT NULL;
-- Only `touched_at` moves, when a quiet save folds into the version's session; what it holds never.
-- B2: there is NO `revision_is_kept` trigger and v0 deletes no revision row: `fill_body` fills a
-- version that elided its body from the nearest newer one that kept it, so a deletion would silently
-- rewrite older versions. Any future thinning copies the body back and rebuilds `search_past` first.
CREATE TRIGGER revision_is_history
  BEFORE UPDATE OF entity_id, seq, at, actor, origin_id, operation_id, cause, shape, state, body, autosave ON revision
  BEGIN SELECT RAISE(ABORT, 'a revision is history'); END;

-- B3: EVERY blob an earlier version names: a document's bytes, a Locker sealed file (I7), a note
-- asset (H2), an avatar, a Live Photo's motion clip (an album's cover is a view of a photograph's
-- bytes, not its content, so no version keeps one). `slot` says which column or child it
-- was (`blob`, `avatar`, `motion`, `field:<id>`, `asset:<id>`); `media_type` is kept for
-- the document-bytes slot. No hash is stored inside `state`, so the blob collector and the backup
-- read this table and `PRAGMA foreign_key_list` alone.
CREATE TABLE revision_blob (
  entity_id  BLOB NOT NULL CHECK (length(entity_id) = 16),
  seq        INTEGER NOT NULL,
  slot       TEXT NOT NULL CHECK (length(trim(slot)) > 0),
  blob       BLOB NOT NULL REFERENCES blob(hash) ON DELETE NO ACTION CHECK (length(blob) = 32),
  media_type TEXT CHECK (media_type IS NULL OR length(trim(media_type)) > 0),
  PRIMARY KEY (entity_id, seq, slot),
  FOREIGN KEY (entity_id, seq) REFERENCES revision(entity_id, seq) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;
CREATE INDEX revision_blob_by_blob ON revision_blob(blob);
CREATE TRIGGER revision_blob_is_history BEFORE UPDATE ON revision_blob
  BEGIN SELECT RAISE(ABORT, 'a revision is history'); END;

-- An act's key and a digest of what it asked, written in the commit it names, so a delivery the
-- phone repeats after a restart is answered `replayed` and runs nothing (#1146). Both columns are
-- opaque. The commit that writes a key forgets the keys older than 30 days.
CREATE TABLE action_key (
  key   TEXT PRIMARY KEY,
  asked TEXT NOT NULL,
  at    INTEGER NOT NULL CHECK (at >= 0)
) STRICT, WITHOUT ROWID;
CREATE INDEX action_key_by_at ON action_key(at);

CREATE TABLE person (
  id           BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind         TEXT GENERATED ALWAYS AS ('person') VIRTUAL,
  form         TEXT NOT NULL DEFAULT 'person',
  form_domain  TEXT GENERATED ALWAYS AS ('person_form') VIRTUAL,
  sort_name    TEXT,
  given        TEXT,
  family       TEXT,
  phonetic     TEXT,
  nickname     TEXT,
  role         TEXT,
  org          TEXT,
  met          TEXT,
  prefix       TEXT,
  middle       TEXT,
  suffix       TEXT,
  department   TEXT,
  notes        TEXT,
  avatar       BLOB REFERENCES blob(hash) ON DELETE NO ACTION CHECK (avatar IS NULL OR length(avatar) = 32),
  cadence_days INTEGER CHECK (cadence_days IS NULL OR cadence_days > 0),
  last_touch_at INTEGER CHECK (last_touch_at IS NULL OR last_touch_at >= 0),
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE,
  FOREIGN KEY (form, form_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION
) STRICT;
CREATE INDEX person_by_form ON person(form, id);
CREATE INDEX person_by_avatar ON person(avatar) WHERE avatar IS NOT NULL;
CREATE INDEX person_by_cadence ON person(cadence_days, id) WHERE cadence_days IS NOT NULL;

CREATE TABLE person_org (
  id         BLOB PRIMARY KEY CHECK (length(id) = 16),
  person_id  BLOB NOT NULL REFERENCES person(id) ON DELETE CASCADE CHECK (length(person_id) = 16),
  org        TEXT NOT NULL CHECK (length(trim(org)) > 0),
  role       TEXT CHECK (role IS NULL OR length(trim(role)) > 0),
  department TEXT CHECK (department IS NULL OR length(trim(department)) > 0),
  position   REAL NOT NULL DEFAULT 0
) STRICT;
CREATE INDEX person_org_by_person ON person_org(person_id, position, id);

-- G3: EVERY date of a person, the birthday included; anniversaries are no longer yearly events
-- `about` the person. `date` is a full date or a yearless vCard `--MM-DD`. Each row has its own id
-- so a reminder can name it (D2). Calendar shows them derived from these rows; a reminder is optional.
-- `kind` is a lookup the app translates (amendment 1); `label` is only the member's own words, absent
-- when they added none.
CREATE TABLE person_date (
  id        BLOB PRIMARY KEY CHECK (length(id) = 16),
  person_id BLOB NOT NULL REFERENCES person(id) ON DELETE CASCADE CHECK (length(person_id) = 16),
  kind      TEXT NOT NULL REFERENCES person_date_kind(code) ON DELETE NO ACTION,
  label     TEXT CHECK (label IS NULL OR length(trim(label)) > 0),
  date      TEXT NOT NULL CHECK (
              date(date) IS date
              OR (length(date) = 7 AND substr(date, 1, 2) = '--'
                  AND date('2000-' || substr(date, 3)) IS '2000-' || substr(date, 3))),
  position  REAL NOT NULL DEFAULT 0,
  UNIQUE (id, person_id)
) STRICT;
CREATE INDEX person_date_by_person ON person_date(person_id, position, id);
CREATE INDEX person_date_by_day ON person_date(substr(date, -5), person_id);
CREATE INDEX person_date_by_kind ON person_date(kind, person_id);
CREATE TRIGGER person_date_single_kind_once BEFORE INSERT ON person_date
  WHEN EXISTS (SELECT 1 FROM person_date_kind WHERE code = new.kind AND single = 1)
   AND EXISTS (SELECT 1 FROM person_date WHERE person_id = new.person_id AND kind = new.kind)
  BEGIN SELECT RAISE(ABORT, 'a person holds at most one date of this kind'); END;
CREATE TRIGGER person_date_single_kind_once_on_update BEFORE UPDATE OF person_id, kind ON person_date
  WHEN (new.person_id IS NOT old.person_id OR new.kind IS NOT old.kind)
   AND EXISTS (SELECT 1 FROM person_date_kind WHERE code = new.kind AND single = 1)
   AND EXISTS (SELECT 1 FROM person_date WHERE person_id = new.person_id AND kind = new.kind AND id <> old.id)
  BEGIN SELECT RAISE(ABORT, 'a person holds at most one date of this kind'); END;

CREATE TABLE contact_point (
  id         BLOB PRIMARY KEY CHECK (length(id) = 16),
  person_id  BLOB NOT NULL REFERENCES person(id) ON DELETE CASCADE CHECK (length(person_id) = 16),
  kind       TEXT NOT NULL,
  kind_domain TEXT GENERATED ALWAYS AS ('contact_point_kind') VIRTUAL,
  value      TEXT NOT NULL CHECK (length(trim(value)) > 0),
  normalized TEXT NOT NULL,
  label      TEXT,
  preferred  INTEGER NOT NULL DEFAULT 0 CHECK (preferred IN (0,1)),
  position   REAL NOT NULL,
  FOREIGN KEY (kind, kind_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION
) STRICT;
CREATE UNIQUE INDEX contact_point_unique ON contact_point(person_id, kind, normalized, coalesce(label, ''));
CREATE INDEX contact_point_by_person ON contact_point(person_id, kind, normalized, id);
CREATE INDEX contact_point_by_value ON contact_point(kind, normalized, person_id);
CREATE UNIQUE INDEX contact_point_preferred ON contact_point(person_id, kind) WHERE preferred = 1;

CREATE TABLE place (
  id       BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind     TEXT GENERATED ALWAYS AS ('place') VIRTUAL,
  lat      REAL CHECK (lat IS NULL OR lat BETWEEN -90 AND 90),
  lon      REAL CHECK (lon IS NULL OR lon BETWEEN -180 AND 180),
  address  TEXT,
  locality TEXT,
  zone     TEXT,
  CHECK ((lat IS NULL) = (lon IS NULL)),
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE
) STRICT;

CREATE TABLE creation_place (
  entity_id    BLOB PRIMARY KEY CHECK (length(entity_id) = 16),
  entity_kind  TEXT NOT NULL,
  lat_e2       INTEGER NOT NULL CHECK (lat_e2 BETWEEN -9000 AND 9000),
  lon_e2       INTEGER NOT NULL CHECK (lon_e2 BETWEEN -18000 AND 18000),
  FOREIGN KEY (entity_id, entity_kind) REFERENCES entity(id, kind) ON DELETE CASCADE
) STRICT;

-- D1, D5, L3, L4. `timing` says how `starts`/`ends` read (A2): a zoned time is an instant, a floating
-- one a wall clock to the minute, an all-day one a date; `zone` is set exactly when zoned. The
-- calendar is the event's HOME (`entity.parent_id`, required by `entity_kind.may_be_top`).
-- `location` is free text; `place_id` is a real place the member has (D5). Overlapping busy events
-- are allowed (L3): no rule here. "This and following" splits the series (L4): the old series' `rule`
-- ends at the split day and a new `event` starts there; nothing links the halves.
CREATE TABLE event (
  id                  BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind                TEXT GENERATED ALWAYS AS ('event') VIRTUAL,
  starts              TEXT NOT NULL,
  ends                TEXT,
  timing              TEXT NOT NULL CHECK (timing IN ('zoned','floating','all-day')),
  zone                TEXT CHECK (zone IS NULL OR length(trim(zone)) > 0),
  rule                TEXT,
  rule_supported      INTEGER NOT NULL DEFAULT 1 CHECK (rule_supported IN (0,1)),
  status              TEXT NOT NULL DEFAULT 'confirmed',
  status_domain       TEXT GENERATED ALWAYS AS ('event_status') VIRTUAL,
  availability        TEXT NOT NULL DEFAULT 'busy',
  availability_domain TEXT GENERATED ALWAYS AS ('event_availability') VIRTUAL,
  busy                INTEGER GENERATED ALWAYS AS (CASE WHEN availability = 'free' THEN 0 ELSE 1 END) VIRTUAL,
  location            TEXT CHECK (location IS NULL OR length(trim(location)) > 0),
  lat                 REAL CHECK (lat IS NULL OR lat BETWEEN -90 AND 90),
  lon                 REAL CHECK (lon IS NULL OR lon BETWEEN -180 AND 180),
  place_id            BLOB REFERENCES place(id) ON DELETE NO ACTION CHECK (place_id IS NULL OR length(place_id) = 16),
  url                 TEXT,
  conference_url      TEXT CHECK (conference_url IS NULL OR length(trim(conference_url)) > 0),
  travel_min          INTEGER CHECK (travel_min IS NULL OR travel_min >= 0),
  description         TEXT,
  -- 1 when the event runs past a week (any of the three timings parses in `date()`); a calendar read
  -- looks for a long event on its own index and for a short one only a week back, so a day, a week or
  -- a month is a bounded walk however long a trip or a semester runs. Plain date arithmetic, no clock.
  long                INTEGER GENERATED ALWAYS AS (CASE WHEN ends IS NOT NULL AND date(ends) > date(starts, '+7 days') THEN 1 END) VIRTUAL,
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE,
  FOREIGN KEY (status, status_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  FOREIGN KEY (availability, availability_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  CHECK ((timing = 'zoned') = (zone IS NOT NULL)),
  CHECK ((lat IS NULL) = (lon IS NULL)),
  CHECK (ends IS NULL OR ends >= starts),
  CHECK (CASE timing WHEN 'zoned' THEN strftime('%Y-%m-%dT%H:%M:%fZ', starts) IS starts WHEN 'floating' THEN strftime('%Y-%m-%dT%H:%M', starts) IS starts ELSE date(starts) IS starts END),
  CHECK (ends IS NULL OR CASE timing WHEN 'zoned' THEN strftime('%Y-%m-%dT%H:%M:%fZ', ends) IS ends WHEN 'floating' THEN strftime('%Y-%m-%dT%H:%M', ends) IS ends ELSE date(ends) IS ends END)
) STRICT;
CREATE INDEX event_by_location ON event(location, lat, lon, id) WHERE lat IS NOT NULL AND location IS NOT NULL;
CREATE INDEX event_by_start        ON event(starts, id);
CREATE INDEX event_by_zone         ON event(zone, starts DESC) WHERE zone IS NOT NULL;
CREATE INDEX event_by_rule         ON event(starts, id) WHERE rule IS NOT NULL;
CREATE INDEX event_long            ON event(starts, id) WHERE long = 1;
CREATE INDEX event_by_place        ON event(place_id, starts DESC, id DESC) WHERE place_id IS NOT NULL;
CREATE INDEX event_by_status       ON event(status, id);
CREATE INDEX event_by_availability ON event(availability, id);

-- An address is the guest's identity on the event; `person_id` is the person it resolves to. A guest has at
-- least one of the two.
CREATE TABLE event_guest (
  id            BLOB PRIMARY KEY CHECK (length(id) = 16),
  event_id      BLOB NOT NULL REFERENCES event(id) ON DELETE CASCADE CHECK (length(event_id) = 16),
  address       TEXT CHECK (address IS NULL OR length(trim(address)) > 0),
  person_id     BLOB REFERENCES person(id) ON DELETE SET NULL CHECK (person_id IS NULL OR length(person_id) = 16),
  name          TEXT CHECK (name IS NULL OR length(trim(name)) > 0),
  role          TEXT NOT NULL DEFAULT 'required',
  role_domain   TEXT GENERATED ALWAYS AS ('event_guest_role') VIRTUAL,
  status        TEXT NOT NULL DEFAULT 'needs-action',
  status_domain TEXT GENERATED ALWAYS AS ('event_guest_status') VIRTUAL,
  organizer     INTEGER NOT NULL DEFAULT 0 CHECK (organizer IN (0,1)),
  FOREIGN KEY (role, role_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  FOREIGN KEY (status, status_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  CHECK (address IS NOT NULL OR person_id IS NOT NULL)
) STRICT;
CREATE INDEX event_guest_by_event ON event_guest(event_id, id);
CREATE UNIQUE INDEX event_guest_one_per_address ON event_guest(event_id, address COLLATE NOCASE) WHERE address IS NOT NULL;
CREATE UNIQUE INDEX event_guest_one_per_person  ON event_guest(event_id, person_id) WHERE person_id IS NOT NULL;
CREATE INDEX event_guest_by_person ON event_guest(person_id, event_id) WHERE person_id IS NOT NULL;
CREATE UNIQUE INDEX event_guest_one_organizer ON event_guest(event_id) WHERE organizer = 1;
CREATE INDEX event_guest_by_role   ON event_guest(role, id);
CREATE INDEX event_guest_by_status ON event_guest(status, id);

CREATE TABLE event_attachment (
  id         BLOB PRIMARY KEY CHECK (length(id) = 16),
  event_id   BLOB NOT NULL REFERENCES event(id) ON DELETE CASCADE CHECK (length(event_id) = 16),
  url        TEXT NOT NULL CHECK (length(trim(url)) > 0),
  title      TEXT CHECK (title IS NULL OR length(trim(title)) > 0),
  media_type TEXT CHECK (media_type IS NULL OR length(trim(media_type)) > 0),
  position   REAL NOT NULL DEFAULT 0
) STRICT;
CREATE INDEX event_attachment_by_event ON event_attachment(event_id, position, id);

-- D2, G3, I8: THE ONE NOTIFICATION RULE. A reminder has its own id, belongs to an entity and may name a
-- dated child row of that entity: a `person_date` or a Locker `date` field. `alert` (the index file) is
-- keyed on this id. The old key (entity, offset) would collide when one person has two dates with the
-- same lead time. The composite keys make a named child belong to the entity, and the Locker one a `date`
-- field (plain, never sealed: a notification names the item and the field's label, nothing else, I8).
-- Amendment 3: a reminder goes only where there is a time to fire at. It carries its entity's kind
-- (a key into `entity(id, kind)`) and `via_child` (whether it names a child row), and `reminder_target`
-- says which pairs exist: an event, a task or a medicine names no child, a person names a date or their cadence, a Locker item names a field.
CREATE TABLE reminder (
  id            BLOB PRIMARY KEY CHECK (length(id) = 16),
  entity_id     BLOB NOT NULL CHECK (length(entity_id) = 16),
  entity_kind   TEXT NOT NULL,
  date_id       BLOB CHECK (date_id IS NULL OR length(date_id) = 16),
  field_id      BLOB CHECK (field_id IS NULL OR length(field_id) = 16),
  offset_min    INTEGER NOT NULL,
  snoozed_until INTEGER CHECK (snoozed_until IS NULL OR snoozed_until >= 0),
  -- The day of the medicine dose a snooze moves: one dose time rings on many days.
  snoozed_day   TEXT CHECK (snoozed_day IS NULL OR date(snoozed_day) IS snoozed_day),
  cadence_from  INTEGER CHECK (cadence_from IS NULL OR (cadence_from >= 0
                  AND offset_min = 0 AND date_id IS NULL AND field_id IS NULL)),
  via_child     INTEGER GENERATED ALWAYS AS (date_id IS NOT NULL OR field_id IS NOT NULL OR cadence_from IS NOT NULL) VIRTUAL,
  dated_field   INTEGER GENERATED ALWAYS AS (CASE WHEN field_id IS NOT NULL THEN 1 END) VIRTUAL,
  CHECK (date_id IS NULL OR field_id IS NULL),
  FOREIGN KEY (entity_id, entity_kind) REFERENCES entity(id, kind) ON DELETE CASCADE,
  FOREIGN KEY (entity_kind, via_child) REFERENCES reminder_target(kind, via_child) ON DELETE NO ACTION,
  FOREIGN KEY (date_id, entity_id)  REFERENCES person_date(id, person_id)    ON DELETE CASCADE,
  FOREIGN KEY (field_id, entity_id) REFERENCES locker_item_field(id, item_id) ON DELETE CASCADE,
  FOREIGN KEY (field_id, dated_field) REFERENCES locker_item_field(id, dated) ON DELETE CASCADE
) STRICT;
CREATE UNIQUE INDEX reminder_key ON reminder(entity_id, ifnull(date_id, x''), ifnull(field_id, x''), offset_min);
-- Reader: the alert refresh of one kind of item (every event's, every task's); the child side of `entity_kind`.
CREATE INDEX reminder_by_kind ON reminder(entity_kind, entity_id);
CREATE INDEX reminder_by_date  ON reminder(date_id)  WHERE date_id  IS NOT NULL;
CREATE INDEX reminder_by_field ON reminder(field_id) WHERE field_id IS NOT NULL;
CREATE TRIGGER event_edit_clears_its_snooze AFTER UPDATE OF starts, ends, timing, zone, rule ON event
  WHEN new.starts IS NOT old.starts OR new.ends IS NOT old.ends OR new.timing IS NOT old.timing
    OR new.zone IS NOT old.zone OR new.rule IS NOT old.rule
  BEGIN UPDATE reminder SET snoozed_until = NULL WHERE entity_id = new.id AND snoozed_until IS NOT NULL; END;
CREATE INDEX reminder_by_cadence ON reminder(entity_id) WHERE cadence_from IS NOT NULL;
CREATE TRIGGER reminder_needs_a_cadence BEFORE INSERT ON reminder
  WHEN new.cadence_from IS NOT NULL AND NOT EXISTS (
    SELECT 1 FROM person WHERE id = new.entity_id AND cadence_days IS NOT NULL AND id IS NOT (SELECT self_id FROM vault))
  BEGIN SELECT RAISE(ABORT, 'Choose how often to keep in touch first.'); END;
CREATE TRIGGER reminder_edit_needs_a_cadence BEFORE UPDATE OF entity_id, cadence_from ON reminder
  WHEN new.cadence_from IS NOT NULL AND NOT EXISTS (
    SELECT 1 FROM person WHERE id = new.entity_id AND cadence_days IS NOT NULL AND id IS NOT (SELECT self_id FROM vault))
  BEGIN SELECT RAISE(ABORT, 'Choose how often to keep in touch first.'); END;
CREATE TRIGGER person_without_a_cadence_has_no_cadence_reminder AFTER UPDATE OF cadence_days ON person
  WHEN new.cadence_days IS NULL AND old.cadence_days IS NOT NULL
  BEGIN DELETE FROM reminder WHERE entity_id = new.id AND cadence_from IS NOT NULL; END;
CREATE TRIGGER person_cadence_edit_clears_its_snooze AFTER UPDATE OF cadence_days, last_touch_at ON person
  WHEN new.cadence_days IS NOT old.cadence_days OR new.last_touch_at IS NOT old.last_touch_at
  BEGIN UPDATE reminder SET snoozed_until = NULL WHERE entity_id = new.id AND cadence_from IS NOT NULL AND snoozed_until IS NOT NULL; END;
CREATE TRIGGER person_date_edit_clears_its_snooze AFTER UPDATE OF date ON person_date
  WHEN new.date IS NOT old.date
  BEGIN
    UPDATE reminder SET snoozed_until = NULL WHERE date_id = new.id AND snoozed_until IS NOT NULL;
    DELETE FROM birthday_snooze WHERE person_id = new.person_id
      AND EXISTS (SELECT 1 FROM person_date_kind WHERE code = new.kind AND single = 1);
  END;
CREATE TRIGGER reminder_lead_edit_clears_the_snooze AFTER INSERT ON reminder
  BEGIN UPDATE reminder SET snoozed_until = NULL WHERE entity_id = new.entity_id AND ifnull(date_id, x'') = ifnull(new.date_id, x'') AND ifnull(field_id, x'') = ifnull(new.field_id, x'') AND snoozed_until IS NOT NULL; END;
CREATE TRIGGER reminder_lead_change_clears_the_snooze AFTER UPDATE OF offset_min ON reminder
  WHEN new.offset_min <> old.offset_min
  BEGIN UPDATE reminder SET snoozed_until = NULL WHERE entity_id = new.entity_id AND ifnull(date_id, x'') = ifnull(new.date_id, x'') AND ifnull(field_id, x'') = ifnull(new.field_id, x'') AND snoozed_until IS NOT NULL; END;
CREATE TRIGGER reminder_lead_removal_clears_the_snooze AFTER DELETE ON reminder
  BEGIN UPDATE reminder SET snoozed_until = NULL WHERE entity_id = old.entity_id AND ifnull(date_id, x'') = ifnull(old.date_id, x'') AND ifnull(field_id, x'') = ifnull(old.field_id, x'') AND snoozed_until IS NOT NULL; END;

-- The alert a new event starts with, in minutes as `reminder.offset_min`. No row: no alert. An event
-- that exists keeps what it has.
CREATE TABLE event_alert (
  all_day    INTEGER PRIMARY KEY CHECK (all_day IN (0,1)),
  offset_min INTEGER NOT NULL
) STRICT, WITHOUT ROWID;

-- A calendar's own alert for new events, which stands in for `event_alert` there. NULL is none.
CREATE TABLE calendar_alert (
  calendar_id   BLOB PRIMARY KEY CHECK (length(calendar_id) = 16),
  calendar_kind TEXT GENERATED ALWAYS AS ('calendar') VIRTUAL,
  offset_min    INTEGER,
  FOREIGN KEY (calendar_id, calendar_kind) REFERENCES entity(id, kind) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;

-- The one choice that alerts for every person's birthday, at `minute` after midnight on the day and
-- `before_days` earlier. No row: off, and no reminder is written for a person.
CREATE TABLE birthday_alert (
  id          INTEGER PRIMARY KEY CHECK (id = 1),
  is_on       INTEGER NOT NULL CHECK (is_on IN (0,1)),
  minute      INTEGER NOT NULL CHECK (minute BETWEEN 0 AND 1439),
  before_days INTEGER CHECK (before_days IN (1,3,7,14))
) STRICT, WITHOUT ROWID;

-- The people `birthday_alert` leaves out.
CREATE TABLE birthday_alert_off (
  person_id BLOB PRIMARY KEY REFERENCES person(id) ON DELETE CASCADE CHECK (length(person_id) = 16)
) STRICT, WITHOUT ROWID;

-- Until when a person's birthday alert waits, in place of any it had before then.
CREATE TABLE birthday_snooze (
  person_id BLOB PRIMARY KEY REFERENCES person(id) ON DELETE CASCADE CHECK (length(person_id) = 16),
  until     INTEGER NOT NULL CHECK (until >= 0)
) STRICT, WITHOUT ROWID;

-- One-day overrides of a series (L4: "this and following" splits the series, so there is no scope
-- and no future override). `timing` NULL is the series' timing; a zoned day of another timing names
-- its zone.
CREATE TABLE occurrence (
  series_id      BLOB NOT NULL REFERENCES event(id) ON DELETE CASCADE CHECK (length(series_id) = 16),
  original_start TEXT NOT NULL,
  cancelled      INTEGER NOT NULL DEFAULT 0 CHECK (cancelled IN (0,1)),
  starts         TEXT,
  ends           TEXT,
  timing         TEXT CHECK (timing IS NULL OR timing IN ('zoned','floating','all-day')),
  zone           TEXT CHECK (zone IS NULL OR length(trim(zone)) > 0),
  title          TEXT,
  description    TEXT,
  url            TEXT,
  conference_url TEXT CHECK (conference_url IS NULL OR length(trim(conference_url)) > 0),
  location       TEXT,
  lat            REAL CHECK (lat IS NULL OR lat BETWEEN -90 AND 90),
  lon            REAL CHECK (lon IS NULL OR lon BETWEEN -180 AND 180),
  place_id       BLOB REFERENCES place(id) ON DELETE NO ACTION CHECK (place_id IS NULL OR length(place_id) = 16),
  PRIMARY KEY (series_id, original_start),
  CHECK ((timing IS 'zoned') = (zone IS NOT NULL)),
  CHECK ((lat IS NULL) = (lon IS NULL)),
  CHECK (strftime('%Y-%m-%dT%H:%M:%S', original_start) IS original_start
      OR strftime('%Y-%m-%dT%H:%M', original_start) IS original_start
      OR date(original_start) IS original_start),
  CHECK (starts IS NULL OR CASE WHEN timing IS NOT NULL THEN
           CASE timing WHEN 'zoned' THEN strftime('%Y-%m-%dT%H:%M:%fZ', starts) IS starts WHEN 'floating' THEN strftime('%Y-%m-%dT%H:%M', starts) IS starts ELSE date(starts) IS starts END
         ELSE strftime('%Y-%m-%dT%H:%M:%fZ', starts) IS starts OR strftime('%Y-%m-%dT%H:%M', starts) IS starts OR date(starts) IS starts END),
  CHECK (ends IS NULL OR CASE WHEN timing IS NOT NULL THEN
           CASE timing WHEN 'zoned' THEN strftime('%Y-%m-%dT%H:%M:%fZ', ends) IS ends WHEN 'floating' THEN strftime('%Y-%m-%dT%H:%M', ends) IS ends ELSE date(ends) IS ends END
         ELSE strftime('%Y-%m-%dT%H:%M:%fZ', ends) IS ends OR strftime('%Y-%m-%dT%H:%M', ends) IS ends OR date(ends) IS ends END)
) STRICT;
CREATE INDEX occurrence_by_place ON occurrence(place_id) WHERE place_id IS NOT NULL;
CREATE INDEX occurrence_by_moved ON occurrence(starts, series_id, original_start) WHERE starts IS NOT NULL;
CREATE TRIGGER occurrence_series_and_interval_on_insert BEFORE INSERT ON occurrence
  BEGIN
    SELECT RAISE(ABORT, 'an occurrence exception belongs to a repeating event')
     WHERE NOT EXISTS (SELECT 1 FROM event e WHERE e.id = new.series_id AND e.rule IS NOT NULL);
    SELECT RAISE(ABORT, 'original_start must match the series timing')
     WHERE EXISTS (
       SELECT 1 FROM event e WHERE e.id = new.series_id AND NOT (
         (e.timing = 'zoned' AND (strftime('%Y-%m-%dT%H:%M:%S', new.original_start) IS new.original_start
                                  OR strftime('%Y-%m-%dT%H:%M', new.original_start) IS new.original_start))
         OR (e.timing = 'floating' AND strftime('%Y-%m-%dT%H:%M', new.original_start) IS new.original_start)
         OR (e.timing = 'all-day' AND date(new.original_start) IS new.original_start)
       ));
    SELECT RAISE(ABORT, 'occurrence starts must match its effective timing')
     WHERE new.starts IS NOT NULL AND EXISTS (
       SELECT 1 FROM event e WHERE e.id = new.series_id AND NOT (
         (COALESCE(new.timing, e.timing) = 'zoned' AND strftime('%Y-%m-%dT%H:%M:%fZ', new.starts) IS new.starts)
         OR (COALESCE(new.timing, e.timing) = 'floating' AND strftime('%Y-%m-%dT%H:%M', new.starts) IS new.starts)
         OR (COALESCE(new.timing, e.timing) = 'all-day' AND date(new.starts) IS new.starts)
       ));
    SELECT RAISE(ABORT, 'occurrence ends must match its effective timing')
     WHERE new.ends IS NOT NULL AND EXISTS (
       SELECT 1 FROM event e WHERE e.id = new.series_id AND NOT (
         (COALESCE(new.timing, e.timing) = 'zoned' AND strftime('%Y-%m-%dT%H:%M:%fZ', new.ends) IS new.ends)
         OR (COALESCE(new.timing, e.timing) = 'floating' AND strftime('%Y-%m-%dT%H:%M', new.ends) IS new.ends)
         OR (COALESCE(new.timing, e.timing) = 'all-day' AND date(new.ends) IS new.ends)
       ));
    SELECT RAISE(ABORT, 'occurrence ends cannot precede its effective start')
     WHERE new.ends IS NOT NULL AND EXISTS (
       SELECT 1 FROM event e WHERE e.id = new.series_id
         AND (new.starts IS NOT NULL OR (e.timing <> 'zoned' AND (new.timing IS NULL OR new.timing = e.timing)))
         AND new.ends < COALESCE(new.starts, new.original_start));
  END;
CREATE TRIGGER occurrence_series_and_interval_on_update BEFORE UPDATE ON occurrence
  BEGIN
    SELECT RAISE(ABORT, 'an occurrence exception belongs to a repeating event')
     WHERE NOT EXISTS (SELECT 1 FROM event e WHERE e.id = new.series_id AND e.rule IS NOT NULL);
    SELECT RAISE(ABORT, 'original_start must match the series timing')
     WHERE EXISTS (
       SELECT 1 FROM event e WHERE e.id = new.series_id AND NOT (
         (e.timing = 'zoned' AND (strftime('%Y-%m-%dT%H:%M:%S', new.original_start) IS new.original_start
                                  OR strftime('%Y-%m-%dT%H:%M', new.original_start) IS new.original_start))
         OR (e.timing = 'floating' AND strftime('%Y-%m-%dT%H:%M', new.original_start) IS new.original_start)
         OR (e.timing = 'all-day' AND date(new.original_start) IS new.original_start)
       ));
    SELECT RAISE(ABORT, 'occurrence starts must match its effective timing')
     WHERE new.starts IS NOT NULL AND EXISTS (
       SELECT 1 FROM event e WHERE e.id = new.series_id AND NOT (
         (COALESCE(new.timing, e.timing) = 'zoned' AND strftime('%Y-%m-%dT%H:%M:%fZ', new.starts) IS new.starts)
         OR (COALESCE(new.timing, e.timing) = 'floating' AND strftime('%Y-%m-%dT%H:%M', new.starts) IS new.starts)
         OR (COALESCE(new.timing, e.timing) = 'all-day' AND date(new.starts) IS new.starts)
       ));
    SELECT RAISE(ABORT, 'occurrence ends must match its effective timing')
     WHERE new.ends IS NOT NULL AND EXISTS (
       SELECT 1 FROM event e WHERE e.id = new.series_id AND NOT (
         (COALESCE(new.timing, e.timing) = 'zoned' AND strftime('%Y-%m-%dT%H:%M:%fZ', new.ends) IS new.ends)
         OR (COALESCE(new.timing, e.timing) = 'floating' AND strftime('%Y-%m-%dT%H:%M', new.ends) IS new.ends)
         OR (COALESCE(new.timing, e.timing) = 'all-day' AND date(new.ends) IS new.ends)
       ));
    SELECT RAISE(ABORT, 'occurrence ends cannot precede its effective start')
     WHERE new.ends IS NOT NULL AND EXISTS (
       SELECT 1 FROM event e WHERE e.id = new.series_id
         AND (new.starts IS NOT NULL OR (e.timing <> 'zoned' AND (new.timing IS NULL OR new.timing = e.timing)))
         AND new.ends < COALESCE(new.starts, new.original_start));
  END;
CREATE TRIGGER event_with_occurrences_keeps_rule_and_timing BEFORE UPDATE OF rule, timing ON event
  WHEN (new.rule IS NULL OR new.timing IS NOT old.timing)
   AND EXISTS (SELECT 1 FROM occurrence WHERE series_id = old.id)
  BEGIN SELECT RAISE(ABORT, 'an event with occurrence exceptions cannot drop its repeat rule or change timing'); END;

-- O-13: a heading inside a task list that groups its tasks. A child row of the list: it goes with the
-- list, and removing it leaves its tasks in the list with no section.
CREATE TABLE task_section (
  id         BLOB PRIMARY KEY CHECK (length(id) = 16),
  list_id    BLOB NOT NULL CHECK (length(list_id) = 16),
  list_kind  TEXT GENERATED ALWAYS AS ('task_list') VIRTUAL,
  title      TEXT NOT NULL CHECK (length(trim(title)) > 0),
  position   REAL NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL CHECK (created_at >= 0),
  updated_at INTEGER NOT NULL CHECK (updated_at >= 0),
  FOREIGN KEY (list_id, list_kind) REFERENCES entity(id, kind) ON DELETE CASCADE
) STRICT;
CREATE INDEX task_section_by_list ON task_section(list_id, position, id);

-- A saved filter over the open reminders. It holds none of them. `lists` and `tags` are how many the
-- member chose, so its page can say that one is gone; `task_filter_pick` names those there still are.
CREATE TABLE task_filter (
  id      BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind    TEXT GENERATED ALWAYS AS ('task_filter') VIRTUAL,
  inbox   INTEGER NOT NULL DEFAULT 0 CHECK (inbox IN (0,1)),
  due     TEXT NOT NULL DEFAULT 'any',
  due_domain TEXT GENERATED ALWAYS AS ('task_filter_due') VIRTUAL,
  starred INTEGER NOT NULL DEFAULT 0 CHECK (starred IN (0,1)),
  placed  INTEGER NOT NULL DEFAULT 0 CHECK (placed IN (0,1)),
  sort    TEXT NOT NULL DEFAULT 'date',
  sort_domain TEXT GENERATED ALWAYS AS ('task_filter_sort') VIRTUAL,
  lists   INTEGER NOT NULL DEFAULT 0 CHECK (lists >= 0),
  tags    INTEGER NOT NULL DEFAULT 0 CHECK (tags >= 0),
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE,
  FOREIGN KEY (due, due_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  FOREIGN KEY (sort, sort_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION
) STRICT;
CREATE INDEX task_filter_by_due ON task_filter(due);
CREATE INDEX task_filter_by_sort ON task_filter(sort);

CREATE TABLE widget (
  id     BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind   TEXT GENERATED ALWAYS AS ('widget') VIRTUAL,
  recipe TEXT NOT NULL CHECK (length(recipe) <= 4096 AND json_valid(recipe)
      AND json_type(recipe,'$.parts') IS 'array' AND json_array_length(recipe,'$.parts') BETWEEN 1 AND 6),
  size   TEXT GENERATED ALWAYS AS (json_extract(recipe,'$.size')) STORED NOT NULL,
  size_domain TEXT GENERATED ALWAYS AS ('widget_size') VIRTUAL,
  layout TEXT GENERATED ALWAYS AS (json_extract(recipe,'$.layout')) STORED NOT NULL,
  layout_domain TEXT GENERATED ALWAYS AS ('widget_layout') VIRTUAL,
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE,
  FOREIGN KEY (size, size_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  FOREIGN KEY (layout, layout_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION
) STRICT;
CREATE INDEX widget_by_size ON widget(size);
CREATE INDEX widget_by_layout ON widget(layout);

CREATE TABLE task_filter_pick (
  filter_id BLOB NOT NULL REFERENCES task_filter(id) ON DELETE CASCADE CHECK (length(filter_id) = 16),
  pick_id   BLOB NOT NULL CHECK (length(pick_id) = 16),
  pick_kind TEXT NOT NULL,
  PRIMARY KEY (filter_id, pick_id),
  FOREIGN KEY (pick_id, pick_kind) REFERENCES entity(id, kind) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;
CREATE INDEX task_filter_pick_by_pick ON task_filter_pick(pick_id, pick_kind);

-- A task's home (`entity.parent_id`) is a task list or its parent task, one level deep. `due_timing` is set
-- exactly when `due` is and `zone` exactly when it is zoned; `scheduled_on` is a bare date. `section_id` is a
-- section of the list the task sits in directly (a subtask has none: it sits under its parent).
CREATE TABLE task (
  id            BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind          TEXT GENERATED ALWAYS AS ('task') VIRTUAL,
  status        TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open','done','cancelled')),
  priority      INTEGER NOT NULL DEFAULT 0 CHECK (priority BETWEEN 0 AND 9),
  due           TEXT,
  due_timing    TEXT CHECK (due_timing IS NULL OR due_timing IN ('zoned','floating','all-day')),
  zone          TEXT CHECK (zone IS NULL OR length(trim(zone)) > 0),
  scheduled_on  TEXT CHECK (date(scheduled_on) IS scheduled_on),
  done_at       INTEGER CHECK (done_at IS NULL OR done_at >= 0),
  cancelled_at  INTEGER CHECK ((status = 'cancelled') = (cancelled_at IS NOT NULL) AND (cancelled_at IS NULL OR cancelled_at >= 0)),
  rule          TEXT,
  anchor        TEXT NOT NULL DEFAULT 'scheduled',
  anchor_domain TEXT GENERATED ALWAYS AS ('task_anchor') VIRTUAL,
  series_id          BLOB CHECK (series_id IS NULL OR length(series_id) = 16),
  url                TEXT CHECK (url IS NULL OR length(trim(url)) > 0),
  location_name      TEXT CHECK (location_name IS NULL OR length(trim(location_name)) > 0),
  location_lat       REAL CHECK (location_lat IS NULL OR location_lat BETWEEN -90 AND 90),
  location_lon       REAL CHECK (location_lon IS NULL OR location_lon BETWEEN -180 AND 180),
  location_radius_m  REAL CHECK (location_radius_m IS NULL OR location_radius_m > 0),
  location_proximity TEXT CHECK (location_proximity IS NULL OR location_proximity IN ('enter','leave')),
  place_snoozed_until INTEGER CHECK (place_snoozed_until IS NULL OR place_snoozed_until >= 0),
  description        TEXT,
  position           REAL NOT NULL DEFAULT 0,
  section_id         BLOB REFERENCES task_section(id) ON DELETE SET NULL CHECK (section_id IS NULL OR length(section_id) = 16),
  -- What a filter sorts by: no date and no priority come last.
  due_order          TEXT GENERATED ALWAYS AS (ifnull(due, '~')) VIRTUAL,
  priority_order     INTEGER GENERATED ALWAYS AS ((priority + 9) % 10) VIRTUAL,
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE,
  FOREIGN KEY (anchor, anchor_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  CHECK (status <> 'done' OR done_at IS NOT NULL),
  CHECK ((due IS NULL) = (due_timing IS NULL)),
  CHECK ((due_timing IS 'zoned') = (zone IS NOT NULL)),
  CHECK (due IS NULL OR CASE due_timing WHEN 'zoned' THEN strftime('%Y-%m-%dT%H:%M:%fZ', due) IS due WHEN 'floating' THEN strftime('%Y-%m-%dT%H:%M', due) IS due ELSE date(due) IS due END),
  CHECK (rule IS NULL OR due IS NOT NULL),
  CHECK ((location_lat IS NULL) = (location_lon IS NULL)),
  CHECK (location_proximity IS NULL OR location_lat IS NOT NULL),
  CHECK (location_radius_m IS NULL OR location_lat IS NOT NULL)
) STRICT;
CREATE INDEX task_by_due       ON task(status, due, id);
CREATE INDEX task_open_rules ON task(due, id)
  WHERE status = 'open' AND rule IS NOT NULL AND due IS NOT NULL;
CREATE INDEX task_open_by_date ON task(due_order, id) WHERE status = 'open';
CREATE INDEX task_open_by_priority ON task(priority_order, due_order, id) WHERE status = 'open';
CREATE INDEX task_by_done      ON task(status, done_at, id);
CREATE INDEX task_by_scheduled ON task(scheduled_on, id) WHERE scheduled_on IS NOT NULL;
CREATE INDEX task_by_series    ON task(series_id, due, id) WHERE series_id IS NOT NULL;
CREATE INDEX task_by_section   ON task(section_id, position, id) WHERE section_id IS NOT NULL;
CREATE INDEX task_by_anchor    ON task(anchor, id);
CREATE INDEX task_rings_at_a_place ON task(due IS NULL, due, id DESC)
  WHERE status = 'open' AND location_proximity IS NOT NULL;
CREATE INDEX task_by_location  ON task(location_name, location_lat, location_lon, id, status)
  WHERE location_lat IS NOT NULL AND location_name IS NOT NULL;
-- A section is one of the list the task sits in; a task that leaves that list leaves the section.
CREATE TRIGGER task_section_is_its_lists BEFORE INSERT ON task
  WHEN new.section_id IS NOT NULL AND NOT EXISTS (
    SELECT 1 FROM task_section s JOIN entity e ON e.id = new.id
     WHERE s.id = new.section_id AND s.list_id IS e.parent_id)
  BEGIN SELECT RAISE(ABORT, 'that section is not in the list this task is in'); END;
CREATE TRIGGER task_section_is_its_lists_on_update BEFORE UPDATE OF section_id ON task
  WHEN new.section_id IS NOT NULL AND new.section_id IS NOT old.section_id AND NOT EXISTS (
    SELECT 1 FROM task_section s JOIN entity e ON e.id = new.id
     WHERE s.id = new.section_id AND s.list_id IS e.parent_id)
  BEGIN SELECT RAISE(ABORT, 'that section is not in the list this task is in'); END;
CREATE TRIGGER task_leaves_its_section_with_its_list AFTER UPDATE OF parent_id ON entity
  WHEN new.parent_id IS NOT old.parent_id
  BEGIN UPDATE task SET section_id = NULL WHERE id = new.id AND section_id IS NOT NULL; END;
CREATE TRIGGER task_edit_clears_its_snooze AFTER UPDATE OF due, rule, status ON task
  WHEN new.due IS NOT old.due OR new.rule IS NOT old.rule OR (new.status IS NOT old.status AND new.status <> 'open')
  BEGIN UPDATE reminder SET snoozed_until = NULL WHERE entity_id = new.id AND snoozed_until IS NOT NULL; END;
CREATE TRIGGER task_place_edit_clears_its_snooze
  AFTER UPDATE OF location_lat, location_lon, location_radius_m, location_proximity, status ON task
  WHEN old.place_snoozed_until IS NOT NULL AND (new.status <> 'open'
    OR new.location_lat IS NOT old.location_lat OR new.location_lon IS NOT old.location_lon
    OR new.location_radius_m IS NOT old.location_radius_m OR new.location_proximity IS NOT old.location_proximity)
  BEGIN UPDATE task SET place_snoozed_until = NULL WHERE id = new.id; END;
-- D2: a reminder counts back from a due, so a task with none holds none: one is not made on a task
-- without a due, and clearing the due takes the task's reminders with it. (Neither names a kind: the
-- row is the task's own, found by its key.)
CREATE TRIGGER reminder_needs_a_due BEFORE INSERT ON reminder
  WHEN EXISTS (SELECT 1 FROM task WHERE id = new.entity_id AND due IS NULL)
  BEGIN SELECT RAISE(ABORT, 'a reminder counts back from a due date: this task has none'); END;
CREATE TRIGGER task_without_a_due_has_no_reminders AFTER UPDATE OF due ON task
  WHEN new.due IS NULL
  BEGIN DELETE FROM reminder WHERE entity_id = new.id; END;

CREATE TABLE activity (
  id               BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind             TEXT NOT NULL,
  type_id          BLOB NOT NULL CHECK (length(type_id) = 16),
  type_kind        TEXT GENERATED ALWAYS AS (kind || '_kind') VIRTUAL,
  is_exercise      INTEGER NOT NULL DEFAULT 0 CHECK (is_exercise IN (0, 1)),
  activity_domain  TEXT GENERATED ALWAYS AS (
    CASE WHEN is_exercise = 1 THEN 'exercise_kind' ELSE 'activity_kind' END
  ) VIRTUAL,
  starts           INTEGER NOT NULL,
  ends             INTEGER CHECK (ends IS NULL OR ends >= starts),
  offset_min       INTEGER CHECK (offset_min IS NULL OR offset_min BETWEEN -1080 AND 1080),
  place_id         BLOB REFERENCES place(id) ON DELETE NO ACTION CHECK (place_id IS NULL OR length(place_id) = 16),
  recorded_by TEXT,
  moving_s         INTEGER CHECK (moving_s IS NULL OR moving_s > 0),
  distance_m       REAL CHECK (distance_m IS NULL OR distance_m >= 0),
  energy_kcal      REAL CHECK (energy_kcal IS NULL OR energy_kcal >= 0),
  heart_bpm        INTEGER CHECK (heart_bpm IS NULL OR heart_bpm > 0),
  climb_m          REAL CHECK (climb_m IS NULL OR climb_m >= 0),
  notes       TEXT,
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE,
  CHECK (is_exercise = 1 OR (recorded_by IS NULL AND moving_s IS NULL AND distance_m IS NULL
                             AND energy_kcal IS NULL AND heart_bpm IS NULL AND climb_m IS NULL)),
  FOREIGN KEY (kind, activity_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  FOREIGN KEY (type_id, type_kind) REFERENCES entity(id, kind) ON DELETE NO ACTION
) STRICT;
CREATE UNIQUE INDEX activity_by_start ON activity(kind, starts, id);
CREATE INDEX activity_by_type ON activity(type_id, kind);
CREATE INDEX activity_by_place ON activity(place_id, kind, starts DESC, id DESC) WHERE place_id IS NOT NULL;

CREATE TABLE workout_exercise (
  workout_id BLOB NOT NULL CHECK (length(workout_id) = 16),
  kind       TEXT GENERATED ALWAYS AS ('workout') VIRTUAL,
  position   INTEGER NOT NULL CHECK (position BETWEEN 0 AND 31),
  name       TEXT NOT NULL COLLATE NOCASE CHECK (length(trim(name)) BETWEEN 1 AND 100 AND name = trim(name)),
  muscle     TEXT NOT NULL,
  muscle_key TEXT GENERATED ALWAYS AS (lower(replace(muscle, ' ', '_'))) VIRTUAL,
  muscle_domain TEXT GENERATED ALWAYS AS ('exercise_muscle') VIRTUAL,
  rest_s     INTEGER NOT NULL CHECK (rest_s BETWEEN 0 AND 3600),
  sets       TEXT NOT NULL CHECK (json_valid(sets) AND json_type(sets) = 'array' AND json_array_length(sets) BETWEEN 1 AND 50),
  PRIMARY KEY (workout_id, position),
  UNIQUE (workout_id, name, muscle),
  FOREIGN KEY (muscle_key, muscle_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  FOREIGN KEY (workout_id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE
) STRICT;
CREATE INDEX exercise_by_muscle ON workout_exercise(muscle_key, muscle_domain);
CREATE INDEX exercise_by_name ON workout_exercise(name, muscle, workout_id);
CREATE INDEX workout_running ON activity(kind, starts DESC, id DESC) WHERE ends IS NULL;
CREATE TRIGGER exercise_sets_insert BEFORE INSERT ON workout_exercise
WHEN EXISTS (
  SELECT 1 FROM json_each(new.sets) s WHERE s.type <> 'object'
    OR json_type(s.value,'$.done') IS NULL OR json_type(s.value,'$.done') NOT IN ('true','false')
    OR coalesce(json_type(s.value,'$.kg'),'null') NOT IN ('null','integer','real')
    OR json_extract(s.value,'$.kg') NOT BETWEEN 0 AND 100000
    OR coalesce(json_type(s.value,'$.reps'),'null') NOT IN ('null','integer')
    OR json_extract(s.value,'$.reps') NOT BETWEEN 1 AND 100000
    OR (json_extract(s.value,'$.done') AND json_extract(s.value,'$.reps') IS NULL)
)
BEGIN SELECT RAISE(ABORT, 'Check the weight and repetitions in each set.'); END;
CREATE TRIGGER exercise_sets_update BEFORE UPDATE OF sets ON workout_exercise
WHEN EXISTS (
  SELECT 1 FROM json_each(new.sets) s WHERE s.type <> 'object'
    OR json_type(s.value,'$.done') IS NULL OR json_type(s.value,'$.done') NOT IN ('true','false')
    OR coalesce(json_type(s.value,'$.kg'),'null') NOT IN ('null','integer','real')
    OR json_extract(s.value,'$.kg') NOT BETWEEN 0 AND 100000
    OR coalesce(json_type(s.value,'$.reps'),'null') NOT IN ('null','integer')
    OR json_extract(s.value,'$.reps') NOT BETWEEN 1 AND 100000
    OR (json_extract(s.value,'$.done') AND json_extract(s.value,'$.reps') IS NULL)
)
BEGIN SELECT RAISE(ABORT, 'Check the weight and repetitions in each set.'); END;

CREATE TABLE medicine (
  id       BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind     TEXT GENERATED ALWAYS AS ('medicine') VIRTUAL,
  low_at   INTEGER CHECK (low_at >= 0 AND low_at <= 1000000),
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE
) STRICT;

CREATE TABLE medicine_plan (
  medicine_id BLOB NOT NULL REFERENCES medicine(id) ON DELETE CASCADE,
  starts_on   TEXT NOT NULL CHECK (date(starts_on) IS starts_on),
  dose        TEXT NOT NULL CHECK (length(trim(dose)) BETWEEN 1 AND 200),
  note        TEXT CHECK (note IS NULL OR length(note) <= 4096),
  rule        TEXT NOT NULL CHECK (length(rule) BETWEEN 1 AND 300),
  times       TEXT NOT NULL CHECK (json_valid(times) AND json_type(times) = 'array' AND json_array_length(times) BETWEEN 1 AND 24),
  supply      INTEGER CHECK (supply BETWEEN 0 AND 1000000),
  PRIMARY KEY (medicine_id, starts_on)
) STRICT;
CREATE INDEX medicine_stock ON medicine_plan(medicine_id, starts_on) WHERE supply IS NOT NULL;

CREATE TABLE medicine_dose (
  medicine_id BLOB NOT NULL REFERENCES medicine(id) ON DELETE CASCADE,
  day         TEXT NOT NULL CHECK (date(day) IS day),
  slot        TEXT NOT NULL CHECK (slot GLOB '[0-2][0-9]:[0-5][0-9]' AND slot < '24:00'),
  status      TEXT NOT NULL,
  status_domain TEXT GENERATED ALWAYS AS ('dose_status') VIRTUAL,
  at          INTEGER NOT NULL CHECK (at >= 0),
  FOREIGN KEY (status, status_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  PRIMARY KEY (medicine_id, day, slot)
) STRICT;
CREATE INDEX dose_by_status ON medicine_dose(status, status_domain);
CREATE INDEX doses_taken ON medicine_dose(medicine_id, day) WHERE status = 'taken';

CREATE TABLE cycle_day (
  id         BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind       TEXT GENERATED ALWAYS AS ('cycle_day') VIRTUAL,
  day        TEXT NOT NULL UNIQUE CHECK (date(day) IS day),
  ordinal    INTEGER GENERATED ALWAYS AS (CAST(strftime('%s',day) AS INTEGER) / 86400) VIRTUAL,
  bleeding   TEXT NOT NULL,
  bleeding_domain TEXT GENERATED ALWAYS AS ('cycle_bleeding') VIRTUAL,
  feelings   TEXT NOT NULL CHECK (json_valid(feelings) AND json_type(feelings) = 'array' AND json_array_length(feelings) <= 8),
  note       TEXT CHECK (note IS NULL OR length(note) <= 4096),
  FOREIGN KEY (bleeding, bleeding_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE
) STRICT;
CREATE INDEX cycle_by_bleeding ON cycle_day(bleeding, bleeding_domain);
CREATE INDEX cycle_bleeding ON cycle_day(ordinal) WHERE bleeding <> 'none';
CREATE INDEX period_days ON cycle_day(day) WHERE bleeding <> 'none';

CREATE TABLE food_entry (
  id         BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind       TEXT GENERATED ALWAYS AS ('food_entry') VIRTUAL,
  day        TEXT NOT NULL CHECK (date(day) IS day),
  meal       TEXT NOT NULL,
  meal_domain TEXT GENERATED ALWAYS AS ('meal') VIRTUAL,
  meal_order INTEGER GENERATED ALWAYS AS (CASE meal WHEN 'breakfast' THEN 1 WHEN 'lunch' THEN 2 WHEN 'dinner' THEN 3 ELSE 4 END) VIRTUAL,
  amount     TEXT CHECK (amount IS NULL OR length(trim(amount)) BETWEEN 1 AND 200),
  kcal       REAL CHECK (kcal BETWEEN 0 AND 1000000),
  protein_g  REAL CHECK (protein_g BETWEEN 0 AND 1000000),
  carbs_g    REAL CHECK (carbs_g BETWEEN 0 AND 1000000),
  fat_g      REAL CHECK (fat_g BETWEEN 0 AND 1000000),
  FOREIGN KEY (meal, meal_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE
) STRICT;
CREATE INDEX food_meal_code ON food_entry(meal, meal_domain);
CREATE INDEX food_by_meal ON food_entry(day, meal_order, id);
CREATE INDEX food_by_day ON food_entry(day, id);

-- One figure per person, day and metric. `stated_value` is what the health store last reported;
-- `manual_value` is an explicit member override ("Set daily total") that stays until cleared
-- ("Use phone's value"). `value` is `COALESCE(manual_value, stated_value)`.
CREATE TABLE measurement (
  person_id    BLOB NOT NULL REFERENCES person(id) ON DELETE CASCADE CHECK (length(person_id) = 16),
  day          TEXT NOT NULL CHECK (date(day) IS day),
  metric       TEXT NOT NULL,
  cadence      TEXT GENERATED ALWAYS AS ('total') VIRTUAL,
  manual_value REAL,
  stated_value REAL,
  value        REAL GENERATED ALWAYS AS (COALESCE(manual_value, stated_value)) VIRTUAL,
  origin_id    BLOB REFERENCES origin(id) ON DELETE NO ACTION CHECK (origin_id IS NULL OR length(origin_id) = 16),
  PRIMARY KEY (person_id, day, metric),
  CHECK (manual_value IS NOT NULL OR stated_value IS NOT NULL),
  CHECK ((origin_id IS NULL) = (stated_value IS NULL)),
  FOREIGN KEY (metric, cadence) REFERENCES health_metric(code, cadence) ON DELETE NO ACTION
) STRICT, WITHOUT ROWID;
CREATE INDEX measurement_by_metric ON measurement(metric, person_id, day);
CREATE INDEX measurement_by_origin ON measurement(origin_id) WHERE origin_id IS NOT NULL;
CREATE TRIGGER measurement_bounds_on_insert BEFORE INSERT ON measurement
  WHEN EXISTS (
    SELECT 1 FROM health_metric m
     WHERE m.code = new.metric
       AND ((m.min_value IS NOT NULL AND (new.manual_value < m.min_value OR new.stated_value < m.min_value))
         OR (m.max_value IS NOT NULL AND (new.manual_value > m.max_value OR new.stated_value > m.max_value)))
  )
  BEGIN SELECT RAISE(ABORT, 'a daily total is outside its metric bounds'); END;
CREATE TRIGGER measurement_bounds_on_update BEFORE UPDATE OF metric, manual_value, stated_value ON measurement
  WHEN EXISTS (
    SELECT 1 FROM health_metric m
     WHERE m.code = new.metric
       AND ((m.min_value IS NOT NULL AND (new.manual_value < m.min_value OR new.stated_value < m.min_value))
         OR (m.max_value IS NOT NULL AND (new.manual_value > m.max_value OR new.stated_value > m.max_value)))
  )
  BEGIN SELECT RAISE(ABORT, 'a daily total is outside its metric bounds'); END;

-- F1, A12, L6: a reading is one measurement taken at a moment (weight, blood pressure, glucose,
-- temperature): an ENTITY kind, so it has trash, restore, Delete forever and earlier versions, and a
-- followed one follows its phone store through `source` (the `health` system yields it). Guards, so
-- thousands of readings do not flood the vault: its `entity.title` is empty (the kind's
-- `may_be_named` is 0, so the key refuses a title) and the screen formats the figure in the
-- member's units; it is not a link end (`entity_kind.linkable`), not a `[[...]]` target, not in search
-- (the writer never queues it); `value` has no `>= 0` check (a difference can be negative).
CREATE TABLE reading (
  id         BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind       TEXT GENERATED ALWAYS AS ('reading') VIRTUAL,
  person_id  BLOB NOT NULL REFERENCES person(id) ON DELETE NO ACTION CHECK (length(person_id) = 16),
  metric     TEXT NOT NULL,
  cadence    TEXT GENERATED ALWAYS AS ('reading') VIRTUAL,
  at         INTEGER NOT NULL,
  offset_min INTEGER CHECK (offset_min IS NULL OR offset_min BETWEEN -1080 AND 1080),
  water_day  TEXT GENERATED ALWAYS AS (CASE WHEN metric = 'water_ml' THEN date(at / 1000.0 + offset_min * 60, 'unixepoch') END) VIRTUAL,
  sleep_on   TEXT CHECK (sleep_on IS NULL OR date(sleep_on) IS sleep_on),
  value      REAL NOT NULL,
  value2     REAL,
  has_value2 INTEGER GENERATED ALWAYS AS (value2 IS NOT NULL) VIRTUAL,
  context    TEXT CHECK (context IS NULL OR length(trim(context)) > 0),
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE,
  FOREIGN KEY (metric, cadence, has_value2) REFERENCES health_metric(code, cadence, has_value2) ON DELETE NO ACTION
) STRICT;
CREATE INDEX water_by_day ON reading(person_id, water_day, at, id) WHERE metric = 'water_ml';
CREATE INDEX water_by_size ON reading(person_id, context, at, id) WHERE metric = 'water_ml';
CREATE INDEX reading_by_person ON reading(person_id, metric, at, id);
CREATE INDEX reading_by_metric ON reading(metric, person_id, at, id);
CREATE TRIGGER reading_bounds_insert BEFORE INSERT ON reading
  WHEN EXISTS (
    SELECT 1 FROM health_metric WHERE code = new.metric
       AND (new.value < min_value OR new.value > max_value))
  BEGIN SELECT RAISE(ABORT, 'reading outside declared bounds'); END;

CREATE TRIGGER reading_bounds_update BEFORE UPDATE OF metric, value ON reading
  WHEN EXISTS (
    SELECT 1 FROM health_metric WHERE code = new.metric
       AND (new.value < min_value OR new.value > max_value))
  BEGIN SELECT RAISE(ABORT, 'reading outside declared bounds'); END;

-- L2: a journal entry is a note with a date: `journal_on` (NULL: an ordinary note) replaces "a note
-- `about` the owner". Linking a note about yourself no longer moves it to Journal, and an entry can be
-- backdated. The notebook is the note's HOME (`entity.parent_id`).
CREATE TABLE note (
  id            BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind          TEXT GENERATED ALWAYS AS ('note') VIRTUAL,
  -- K11: the size budget of the words (64 KiB today) is the command's on purpose: a budget the
  -- product may tune is not an integrity rule, and a CHECK would freeze it behind a rebuild of `note`.
  body          TEXT NOT NULL DEFAULT '',
  format        TEXT NOT NULL DEFAULT 'markdown',
  format_domain TEXT GENERATED ALWAYS AS ('note_format') VIRTUAL,
  -- A trusted Core-foundation marker; ordinary command input cannot set it. Saved edits clear it.
  teaching_starter INTEGER NOT NULL DEFAULT 0 CHECK (teaching_starter IN (0,1)),
  journal_on    TEXT CHECK (date(journal_on) IS journal_on),
  sort_title    TEXT NOT NULL DEFAULT 'Untitled',
  -- O-18: a journal entry's mood, the member's own word; only an entry has one.
  mood          TEXT CHECK (mood IS NULL OR (length(trim(mood)) > 0 AND journal_on IS NOT NULL)),
  properties    TEXT CHECK (properties IS NULL OR (json_valid(properties) AND json_type(properties) IS 'object')),
  import_key    TEXT CHECK (import_key IS NULL OR length(trim(import_key)) > 0),
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE,
  FOREIGN KEY (format, format_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION
) STRICT;
CREATE INDEX note_by_format ON note(format, id);
CREATE INDEX note_by_journal    ON note(journal_on, id) WHERE journal_on IS NOT NULL;
CREATE INDEX note_by_sort_title ON note(sort_title COLLATE NOCASE, id);
CREATE UNIQUE INDEX note_by_import_key ON note(import_key) WHERE import_key IS NOT NULL;

-- H2: an image or file placed inside a note's body is a CHILD of the note, not an item: in no list,
-- search result or trash, cascading with the note, its earlier versions kept through `revision_blob`
-- (slot `asset:<id>`). Mirrors `message_part`. A file the member wants as an item in its own
-- right is still a document `attached` to the note.
CREATE TABLE note_asset (
  id         BLOB PRIMARY KEY CHECK (length(id) = 16),
  note_id    BLOB NOT NULL REFERENCES note(id) ON DELETE CASCADE CHECK (length(note_id) = 16),
  blob       BLOB NOT NULL REFERENCES blob(hash) ON DELETE NO ACTION CHECK (length(blob) = 32),
  name       TEXT NOT NULL CHECK (length(trim(name)) > 0),
  media_type TEXT NOT NULL CHECK (length(trim(media_type)) > 0),
  position   REAL NOT NULL DEFAULT 0
) STRICT;
CREATE INDEX note_asset_by_note ON note_asset(note_id, position, id);
CREATE INDEX note_asset_by_blob ON note_asset(blob);

CREATE TABLE pdf_signature (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  rev INTEGER NOT NULL CHECK (rev > 0),
  sealed TEXT CHECK (sealed IS NULL OR
    (length(sealed) BETWEEN 60 AND 524288 AND substr(sealed, 1, 4) = 'lk1:'
     AND (length(sealed) - 4) % 4 = 0 AND substr(sealed, 5) NOT GLOB '*[^A-Za-z0-9+/=]*'))
) STRICT;

-- A document sits in one folder, inside one item as its capture, or at the top level (`entity.parent_id`);
-- trashing a folder takes its contents with it (`trashed_by`). Sibling folders may repeat a name.
CREATE TABLE document (
  id             BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind           TEXT GENERATED ALWAYS AS ('document') VIRTUAL,
  blob           BLOB NOT NULL REFERENCES blob(hash) ON DELETE NO ACTION CHECK (length(blob) = 32),
  media_type      TEXT NOT NULL CHECK (length(trim(media_type)) > 0),
  original_name   TEXT,
  file_created_at INTEGER CHECK (file_created_at IS NULL OR file_created_at >= 0),
  expires_on      TEXT CHECK (expires_on IS NULL OR date(expires_on) IS expires_on),
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE
) STRICT;
CREATE INDEX document_by_blob ON document(blob, id);
CREATE INDEX document_by_media_type ON document(media_type, id);
CREATE INDEX document_by_expires_on ON document(expires_on, id) WHERE expires_on IS NOT NULL;
CREATE TRIGGER document_edit_clears_its_snooze AFTER UPDATE OF expires_on ON document
  WHEN new.expires_on IS NOT old.expires_on
  BEGIN UPDATE reminder SET snoozed_until = NULL WHERE entity_id = new.id AND snoozed_until IS NOT NULL; END;
CREATE TRIGGER reminder_needs_an_expiry BEFORE INSERT ON reminder
  WHEN EXISTS (SELECT 1 FROM document WHERE id = new.entity_id AND expires_on IS NULL)
  BEGIN SELECT RAISE(ABORT, 'a reminder counts back from an expiry date: this document has none'); END;
CREATE TRIGGER document_without_an_expiry_has_no_reminders AFTER UPDATE OF expires_on ON document
  WHEN new.expires_on IS NULL
  BEGIN DELETE FROM reminder WHERE entity_id = new.id; END;

-- A11, H1, H3: a photo. `blob` is no longer UNIQUE (identity is never taken from a value; "a
-- re-offered photograph commits once" is the command's, by the blob's hash read through the index
-- below). A camera roll is a followed store with tombstones, so a trashed photo stays trashed after a
-- rescan. `lat`/`lon` are where it was taken; `place_id` is a NAMED place only and a photo no longer
-- creates a place titled with a coordinate. `motion_blob` is a Live/Motion Photo's clip.
CREATE TABLE photo (
  id          BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind        TEXT GENERATED ALWAYS AS ('photo') VIRTUAL,
  blob        BLOB NOT NULL REFERENCES blob(hash) ON DELETE NO ACTION CHECK (length(blob) = 32),
  media_type  TEXT NOT NULL CHECK (length(trim(media_type)) > 0 AND lower(media_type) NOT GLOB 'audio/*'),
  form        TEXT NOT NULL,
  form_domain TEXT GENERATED ALWAYS AS ('photo_form') VIRTUAL,
  taken_at    INTEGER,
  effective_at INTEGER NOT NULL,
  offset_min  INTEGER CHECK (offset_min IS NULL OR offset_min BETWEEN -1080 AND 1080),
  width       INTEGER CHECK (width IS NULL OR width > 0),
  height      INTEGER CHECK (height IS NULL OR height > 0),
  duration_s  REAL CHECK (duration_s IS NULL OR duration_s >= 0),
  lat         REAL CHECK (lat IS NULL OR lat BETWEEN -90 AND 90),
  lon         REAL CHECK (lon IS NULL OR lon BETWEEN -180 AND 180),
  motion_blob BLOB REFERENCES blob(hash) ON DELETE NO ACTION CHECK (motion_blob IS NULL OR length(motion_blob) = 32),
  motion_duration_s REAL CHECK (motion_duration_s IS NULL OR motion_duration_s >= 0),
  companion_blob BLOB REFERENCES blob(hash) ON DELETE NO ACTION CHECK (companion_blob IS NULL OR length(companion_blob) = 32),
  companion_media_type TEXT CHECK (companion_media_type IS NULL OR length(trim(companion_media_type)) > 0),
  exif        TEXT CHECK (exif IS NULL OR json_valid(exif)),
  edit_params TEXT CHECK (edit_params IS NULL OR json_valid(edit_params)),
  burst       TEXT,
  edited_from BLOB REFERENCES photo(id) ON DELETE NO ACTION CHECK (edited_from IS NULL OR length(edited_from) = 16),
  place_id    BLOB REFERENCES place(id) ON DELETE NO ACTION CHECK (place_id IS NULL OR length(place_id) = 16),
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE,
  CHECK ((lat IS NULL) = (lon IS NULL)),
  CHECK (motion_duration_s IS NULL OR motion_blob IS NOT NULL),
  CHECK ((companion_blob IS NULL) = (companion_media_type IS NULL)),
  CHECK (edited_from IS NULL OR edited_from <> id),
  FOREIGN KEY (form, form_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION
) STRICT;
CREATE INDEX photo_by_effective   ON photo(effective_at, id);
CREATE INDEX photo_by_blob        ON photo(blob);
CREATE INDEX photo_by_form        ON photo(form, effective_at, id);
CREATE INDEX photo_by_motion      ON photo(motion_blob) WHERE motion_blob IS NOT NULL;
CREATE INDEX photo_by_companion   ON photo(companion_blob) WHERE companion_blob IS NOT NULL;
CREATE INDEX photo_by_place       ON photo(place_id, effective_at DESC, id DESC) WHERE place_id IS NOT NULL;
CREATE INDEX photo_by_edited_from ON photo(edited_from) WHERE edited_from IS NOT NULL;
CREATE INDEX photo_by_burst       ON photo(burst, effective_at, id) WHERE burst IS NOT NULL;
CREATE INDEX photo_by_taken_dims  ON photo(taken_at, width, height) WHERE taken_at IS NOT NULL AND width IS NOT NULL AND height IS NOT NULL;
-- A photograph is never an edit of its own edit: lineage has no loops, as a home has none
-- (`entity_home_is_acyclic`). A new row cannot close a loop (nothing names it yet).
CREATE TRIGGER photo_lineage_is_acyclic BEFORE UPDATE OF edited_from ON photo
  WHEN new.edited_from IS NOT NULL
  BEGIN
    SELECT RAISE(ABORT, 'that photograph is already an edit of this one: lineage has no loops')
     WHERE EXISTS (
       WITH RECURSIVE ancestors(id) AS (
         SELECT new.edited_from
         UNION
         SELECT p.edited_from FROM photo p JOIN ancestors a ON p.id = a.id WHERE p.edited_from IS NOT NULL)
       SELECT 1 FROM ancestors WHERE id = new.id);
  END;

CREATE TABLE account (
  id            BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind          TEXT GENERATED ALWAYS AS ('account') VIRTUAL,
  type          TEXT NOT NULL,
  type_domain   TEXT GENERATED ALWAYS AS (CASE WHEN loan_first_minor IS NULL THEN 'account_type' ELSE 'loan_type' END) VIRTUAL,
  currency      TEXT NOT NULL CHECK (length(currency) = 3 AND currency GLOB '[A-Z][A-Z][A-Z]'),
  -- Where the account stood on `opening_on`, SIGNED (a card owes: negative). The balance on any day is
  -- this plus the posted lines AFTER `opening_on`, derived at read time.
  opening_minor INTEGER NOT NULL DEFAULT 0,
  opening_on    TEXT CHECK (date(opening_on) IS opening_on),
  on_budget     INTEGER NOT NULL DEFAULT 1 CHECK (on_budget IN (0,1)),
  loan_first_minor INTEGER,
  loan_rate_bps INTEGER,
  loan_payment_minor INTEGER,
  loan_payment_day INTEGER,
  loan_paying_id BLOB REFERENCES account(id) ON DELETE SET NULL CHECK (loan_paying_id IS NULL OR length(loan_paying_id) = 16),
  CHECK (loan_paying_id IS NULL OR loan_paying_id <> id),
  CHECK ((loan_first_minor IS NULL AND loan_rate_bps IS NULL AND loan_payment_minor IS NULL
           AND loan_payment_day IS NULL AND loan_paying_id IS NULL)
      OR (coalesce(loan_first_minor,0) > 0 AND coalesce(loan_rate_bps,-1) >= 0
          AND coalesce(loan_payment_minor,0) > 0 AND coalesce(loan_payment_day,0) BETWEEN 1 AND 31)),
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE,
  -- An opening balance that is not nothing is as of a day: without it no one can say which lines it already holds.
  CHECK (opening_minor = 0 OR opening_on IS NOT NULL),
  FOREIGN KEY (type, type_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION
) STRICT;
CREATE INDEX loan_by_paying_account ON account(loan_paying_id, id) WHERE loan_paying_id IS NOT NULL;
CREATE INDEX account_by_type ON account(type, id);
CREATE UNIQUE INDEX account_by_currency ON account(currency, id);

CREATE TABLE goal (
  id             BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind           TEXT GENERATED ALWAYS AS ('goal') VIRTUAL,
  target_minor   INTEGER NOT NULL CHECK (target_minor > 0),
  by_day         TEXT CHECK (date(by_day) IS by_day),
  starting_minor INTEGER NOT NULL CHECK (starting_minor >= 0),
  monthly_minor  INTEGER CHECK (monthly_minor > 0),
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE
) STRICT;

CREATE TABLE goal_entry (
  goal_id       BLOB NOT NULL REFERENCES goal(id) ON DELETE CASCADE,
  entry_id      BLOB NOT NULL CHECK (length(entry_id) = 16),
  day           TEXT NOT NULL CHECK (date(day) IS day),
  amount_minor  INTEGER NOT NULL CHECK (amount_minor <> 0),
  PRIMARY KEY (goal_id, entry_id)
) STRICT;
CREATE INDEX goal_entry_by_day ON goal_entry(goal_id, day, entry_id);

-- A line is `entered` from a 'statement' or by 'hand'; its source never changes, except a hand line confirmed as
-- a statement line. Any field of either may be edited; a followed statement keeps the member's edit and shows
-- the statement's figure. A foreign-currency purchase keeps what was charged in `original_*`. The line's
-- categories are `txn_split`, never a column here.
CREATE TABLE txn (
  id            BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind          TEXT GENERATED ALWAYS AS ('transaction') VIRTUAL,
  account_id    BLOB NOT NULL REFERENCES account(id) ON DELETE NO ACTION CHECK (length(account_id) = 16),
  posted_on     TEXT NOT NULL CHECK (date(posted_on) IS posted_on),
  amount_minor  INTEGER NOT NULL,
  status        TEXT NOT NULL DEFAULT 'posted',
  status_domain TEXT GENERATED ALWAYS AS ('txn_status') VIRTUAL,
  entered       TEXT NOT NULL DEFAULT 'statement' CHECK (entered IN ('statement','hand')),
  memo          TEXT,
  check_number  TEXT CHECK (check_number IS NULL OR length(trim(check_number)) > 0),
  value_date    TEXT CHECK (value_date IS NULL OR date(value_date) IS value_date),
  original_amount_minor INTEGER,
  original_currency     TEXT CHECK (original_currency IS NULL OR (length(original_currency) = 3 AND original_currency GLOB '[A-Z][A-Z][A-Z]')),
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE,
  FOREIGN KEY (status, status_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  CHECK ((original_amount_minor IS NULL) = (original_currency IS NULL))
) STRICT;
CREATE INDEX txn_by_account_day  ON txn(account_id, posted_on, id);
CREATE UNIQUE INDEX txn_by_day          ON txn(posted_on, id);
CREATE INDEX txn_hand_by_account ON txn(account_id, posted_on, id) WHERE entered = 'hand';
CREATE INDEX txn_by_status       ON txn(status, id);
CREATE TRIGGER txn_entered_only_becomes_a_statement BEFORE UPDATE OF entered ON txn
  WHEN new.entered <> old.entered AND NOT (old.entered = 'hand' AND new.entered = 'statement')
  BEGIN SELECT RAISE(ABORT, 'a line''s origin never changes but a hand line confirmed as a statement line'); END;

-- One relationship per transfer: an outflow leg (amount_minor < 0) and an inflow leg
-- (amount_minor > 0) on two distinct accounts. Each transaction appears in at most one transfer
-- across both roles, and cross-currency transfers are naturally supported.
CREATE TABLE transfer (
  outflow_id BLOB NOT NULL UNIQUE REFERENCES txn(id) ON DELETE CASCADE CHECK (length(outflow_id) = 16),
  inflow_id  BLOB NOT NULL UNIQUE REFERENCES txn(id) ON DELETE CASCADE CHECK (length(inflow_id) = 16),
  made_together INTEGER NOT NULL DEFAULT 0 CHECK (made_together IN (0,1)),
  PRIMARY KEY (outflow_id, inflow_id),
  CHECK (outflow_id <> inflow_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX transfer_by_inflow ON transfer(inflow_id);
CREATE TRIGGER transfer_legs_are_valid_on_insert BEFORE INSERT ON transfer
  BEGIN
    SELECT RAISE(ABORT, 'a transaction can belong to at most one transfer')
     WHERE EXISTS (SELECT 1 FROM transfer WHERE outflow_id = new.inflow_id OR inflow_id = new.outflow_id);
    SELECT RAISE(ABORT, 'a transfer joins a negative outflow and a positive inflow on distinct accounts')
     WHERE NOT EXISTS (
       SELECT 1 FROM txn o JOIN txn i ON i.id = new.inflow_id
        WHERE o.id = new.outflow_id
          AND o.amount_minor < 0
          AND i.amount_minor > 0
          AND o.account_id <> i.account_id);
  END;
CREATE TRIGGER transfer_legs_are_valid_on_update BEFORE UPDATE ON transfer
  BEGIN
    SELECT RAISE(ABORT, 'a transaction can belong to at most one transfer')
     WHERE EXISTS (
       SELECT 1 FROM transfer
        WHERE (outflow_id = new.inflow_id OR inflow_id = new.outflow_id)
          AND NOT (outflow_id = old.outflow_id AND inflow_id = old.inflow_id));
    SELECT RAISE(ABORT, 'a transfer joins a negative outflow and a positive inflow on distinct accounts')
     WHERE NOT EXISTS (
       SELECT 1 FROM txn o JOIN txn i ON i.id = new.inflow_id
        WHERE o.id = new.outflow_id
          AND o.amount_minor < 0
          AND i.amount_minor > 0
          AND o.account_id <> i.account_id);
  END;
CREATE TRIGGER txn_in_a_transfer_keeps_its_account_and_direction BEFORE UPDATE OF account_id, amount_minor ON txn
  WHEN EXISTS (SELECT 1 FROM transfer WHERE outflow_id = old.id OR inflow_id = old.id)
   AND (new.account_id IS NOT old.account_id
        OR (new.amount_minor < 0) IS NOT (old.amount_minor < 0)
        OR new.amount_minor = 0)
  BEGIN SELECT RAISE(ABORT, 'a line in a transfer keeps its account and its direction: unlink the transfer first'); END;

-- E3: a line's categories live HERE and nowhere else. An ordinary line has one row, a split several,
-- an uncategorised line none. The parts sum to the line's amount: a rule over several rows that
-- cannot be a row-level constraint, so it is the command's and a commitment test's (a trigger would
-- fail mid-commit while the rows are written one at a time).
CREATE TABLE txn_split (
  txn_id        BLOB NOT NULL REFERENCES txn(id) ON DELETE CASCADE CHECK (length(txn_id) = 16),
  position      REAL NOT NULL,
  category_id   BLOB NOT NULL CHECK (length(category_id) = 16),
  category_kind TEXT GENERATED ALWAYS AS ('category') VIRTUAL,
  amount_minor  INTEGER NOT NULL,
  memo          TEXT,
  PRIMARY KEY (txn_id, position),
  FOREIGN KEY (category_id, category_kind) REFERENCES entity(id, kind) ON DELETE NO ACTION
) STRICT;
CREATE INDEX txn_split_by_category ON txn_split(category_id, txn_id);
CREATE INDEX split_by_txn_category ON txn_split(txn_id, category_id);

-- E2: a hand line and a statement line the member said are NOT the same money. A dismissed pair is
-- never proposed again (`txn::proposed_matches` leaves it out); purging either line takes the
-- dismissal with it, and so does confirming the hand line against another statement line.
CREATE TABLE txn_match_dismissal (
  hand_id      BLOB NOT NULL REFERENCES txn(id) ON DELETE CASCADE CHECK (length(hand_id) = 16),
  statement_id BLOB NOT NULL REFERENCES txn(id) ON DELETE CASCADE CHECK (length(statement_id) = 16),
  PRIMARY KEY (hand_id, statement_id),
  CHECK (hand_id <> statement_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX txn_match_dismissal_by_statement ON txn_match_dismissal(statement_id, hand_id);
CREATE TRIGGER txn_match_dismissal_is_a_hand_line_against_a_statement_line BEFORE INSERT ON txn_match_dismissal
  WHEN NOT EXISTS (SELECT 1 FROM txn h JOIN txn s ON s.account_id = h.account_id
                    WHERE h.id = new.hand_id AND h.entered = 'hand'
                      AND s.id = new.statement_id AND s.entered = 'statement')
  BEGIN SELECT RAISE(ABORT, 'a dismissal is a hand line against a statement line of one account'); END;

CREATE TABLE money_repeat (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  account_id BLOB NOT NULL REFERENCES account(id) ON DELETE CASCADE CHECK (length(account_id) = 16),
  to_account_id BLOB REFERENCES account(id) ON DELETE CASCADE CHECK (to_account_id IS NULL OR length(to_account_id) = 16),
  source_id BLOB REFERENCES txn(id) ON DELETE SET NULL CHECK (source_id IS NULL OR length(source_id) = 16),
  revision INTEGER NOT NULL CHECK (revision > 0),
  stopped_on TEXT CHECK (date(stopped_on) IS stopped_on),
  snoozed_day TEXT CHECK (date(snoozed_day) IS snoozed_day),
  snoozed_until INTEGER CHECK (snoozed_until >= 0),
  CHECK (account_id <> to_account_id),
  CHECK ((snoozed_day IS NULL) = (snoozed_until IS NULL))
) STRICT;
CREATE INDEX money_repeat_by_account ON money_repeat(account_id, id);
CREATE INDEX money_repeat_by_destination ON money_repeat(to_account_id, id) WHERE to_account_id IS NOT NULL;
CREATE INDEX money_repeat_by_source ON money_repeat(source_id) WHERE source_id IS NOT NULL;

CREATE TABLE money_repeat_term (
  repeat_id BLOB NOT NULL REFERENCES money_repeat(id) ON DELETE CASCADE CHECK (length(repeat_id) = 16),
  revision INTEGER NOT NULL CHECK (revision > 0),
  effective_on TEXT NOT NULL CHECK (date(effective_on) IS effective_on),
  starts_on TEXT NOT NULL CHECK (date(starts_on) IS starts_on),
  rrule TEXT NOT NULL CHECK (length(rrule) BETWEEN 1 AND 512),
  mode TEXT NOT NULL,
  mode_domain TEXT GENERATED ALWAYS AS ('repeat_mode') VIRTUAL,
  title TEXT NOT NULL CHECK (length(trim(title)) BETWEEN 1 AND 200),
  memo TEXT CHECK (length(memo) <= 2000),
  amount_minor INTEGER NOT NULL CHECK (amount_minor <> 0 AND amount_minor > -9223372036854775808),
  to_amount_minor INTEGER CHECK (to_amount_minor IS NULL OR (to_amount_minor > 0 AND amount_minor < 0 AND category_id IS NULL)),
  category_id BLOB REFERENCES grouping(id) ON DELETE SET NULL CHECK (category_id IS NULL OR length(category_id) = 16),
  FOREIGN KEY (mode, mode_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  PRIMARY KEY (repeat_id, effective_on, revision)
) STRICT, WITHOUT ROWID;
CREATE INDEX money_repeat_terms_by_mode ON money_repeat_term(mode, mode_domain);
CREATE INDEX money_repeat_terms_by_window ON money_repeat_term(effective_on || ':' || revision, repeat_id);
CREATE INDEX money_repeat_terms_by_revision ON money_repeat_term(repeat_id, revision);
CREATE INDEX money_repeat_terms_by_category ON money_repeat_term(category_id) WHERE category_id IS NOT NULL;

CREATE TABLE money_repeat_day (
  repeat_id BLOB NOT NULL REFERENCES money_repeat(id) ON DELETE CASCADE CHECK (length(repeat_id) = 16),
  day TEXT NOT NULL CHECK (date(day) IS day),
  revision INTEGER NOT NULL CHECK (revision >= 0),
  decision TEXT,
  decision_domain TEXT GENERATED ALWAYS AS ('repeat_decision') VIRTUAL,
  txn_id BLOB UNIQUE REFERENCES txn(id) ON DELETE SET NULL CHECK (txn_id IS NULL OR length(txn_id) = 16),
  other_id BLOB UNIQUE REFERENCES txn(id) ON DELETE SET NULL CHECK (other_id IS NULL OR length(other_id) = 16),
  CHECK (txn_id <> other_id),
  CHECK (decision IS NOT NULL OR (txn_id IS NULL AND other_id IS NULL)),
  FOREIGN KEY (decision, decision_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  PRIMARY KEY (repeat_id, day)
) STRICT, WITHOUT ROWID;
CREATE INDEX money_repeat_day_by_decision ON money_repeat_day(decision, decision_domain);
CREATE INDEX money_repeat_day_by_revision ON money_repeat_day(repeat_id, revision, day);
CREATE INDEX money_repeat_day_by_auto ON money_repeat_day(repeat_id, day) WHERE decision = 'auto';

-- B1: a budget and a rule belong to their category but are not part of its snapshot (setting a budget
-- writes no copy of the category's other budgets or rules). Keyed by `(category_id, month, currency)`
-- so multi-currency budgets keep one budget per category, month, and ISO currency code.
CREATE TABLE budget (
  category_id   BLOB NOT NULL CHECK (length(category_id) = 16),
  category_kind TEXT GENERATED ALWAYS AS ('category') VIRTUAL,
  month         TEXT NOT NULL CHECK (date(month || '-01') IS month || '-01'),
  currency      TEXT NOT NULL DEFAULT 'USD' CHECK (length(currency) = 3 AND currency GLOB '[A-Z][A-Z][A-Z]'),
  amount_minor  INTEGER NOT NULL CHECK (amount_minor >= 0),
  carry         INTEGER NOT NULL DEFAULT 0 CHECK (carry IN (0,1)),
  PRIMARY KEY (category_id, month, currency),
  FOREIGN KEY (category_id, category_kind) REFERENCES entity(id, kind) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;
CREATE INDEX budget_by_month ON budget(month, category_id, currency);

CREATE TABLE loan_payment (
  loan_id BLOB NOT NULL REFERENCES account(id) ON DELETE CASCADE CHECK (length(loan_id) = 16),
  month TEXT NOT NULL CHECK (length(month) = 7 AND date(month || '-01') IS month || '-01'),
  outflow_id BLOB NOT NULL UNIQUE REFERENCES txn(id) ON DELETE CASCADE CHECK (length(outflow_id) = 16),
  inflow_id BLOB NOT NULL UNIQUE REFERENCES txn(id) ON DELETE CASCADE CHECK (length(inflow_id) = 16),
  interest_id BLOB NOT NULL UNIQUE REFERENCES txn(id) ON DELETE CASCADE CHECK (length(interest_id) = 16),
  created_here INTEGER NOT NULL CHECK (created_here IN (0, 1)),
  PRIMARY KEY (loan_id, month),
  CHECK (outflow_id <> inflow_id AND interest_id NOT IN (outflow_id, inflow_id))
) STRICT, WITHOUT ROWID;

CREATE TABLE checkpoint (
  account_id    BLOB NOT NULL REFERENCES account(id) ON DELETE CASCADE CHECK (length(account_id) = 16),
  day           TEXT NOT NULL CHECK (date(day) IS day),
  balance_minor INTEGER NOT NULL,
  PRIMARY KEY (account_id, day)
) STRICT, WITHOUT ROWID;

CREATE TABLE rule (
  id                BLOB PRIMARY KEY CHECK (length(id) = 16),
  scope             TEXT NOT NULL DEFAULT 'transaction',
  scope_domain      TEXT GENERATED ALWAYS AS (
    CASE WHEN account_id IS NULL AND amount_currency IS NULL AND category_id IS NULL
    THEN 'rule_scope' ELSE 'money_rule_scope' END
  ) VIRTUAL,
  enabled           INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0,1)),
  amount_currency   TEXT CHECK (amount_currency IS NULL OR amount_currency GLOB '[A-Z][A-Z][A-Z]'),
  match_mode        TEXT NOT NULL,
  match_mode_domain TEXT GENERATED ALWAYS AS ('rule_match_mode') VIRTUAL,
  account_id        BLOB REFERENCES account(id) ON DELETE CASCADE CHECK (account_id IS NULL OR length(account_id) = 16),
  match_text        TEXT NOT NULL CHECK (length(trim(match_text)) > 0),
  min_minor         INTEGER CHECK (min_minor IS NULL OR min_minor >= 0),
  max_minor         INTEGER CHECK (max_minor IS NULL OR max_minor >= 0),
  -- The name the line shows once the rule has run: the payee, not the bank's words (which stay in
  -- `source.stated`). NULL leaves the line's name alone.
  display_name      TEXT CHECK (display_name IS NULL OR length(trim(display_name)) > 0),
  category_id       BLOB CHECK (category_id IS NULL OR length(category_id) = 16),
  category_kind     TEXT GENERATED ALWAYS AS ('category') VIRTUAL,
  action_json       TEXT CHECK (action_json IS NULL OR (json_valid(action_json) AND json_type(action_json) IS 'object')),
  position          REAL NOT NULL,
  created_at        INTEGER NOT NULL CHECK (created_at >= 0),
  FOREIGN KEY (account_id, amount_currency) REFERENCES account(id, currency) ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED,
  CHECK ((min_minor IS NOT NULL OR max_minor IS NOT NULL) = (amount_currency IS NOT NULL)),

  CHECK (min_minor IS NULL OR max_minor IS NULL OR min_minor <= max_minor),
  CHECK (category_id IS NOT NULL OR action_json IS NOT NULL),
  FOREIGN KEY (scope, scope_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  FOREIGN KEY (match_mode, match_mode_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  FOREIGN KEY (category_id, category_kind) REFERENCES entity(id, kind) ON DELETE CASCADE
) STRICT;
CREATE INDEX rule_by_account    ON rule(account_id) WHERE account_id IS NOT NULL;
CREATE INDEX rule_by_category   ON rule(category_id) WHERE category_id IS NOT NULL;
CREATE INDEX rule_by_created    ON rule(created_at, id);
CREATE INDEX rule_by_match_mode ON rule(match_mode, id);
CREATE INDEX rule_by_scope      ON rule(scope, id);

-- L5: a chat is an ordinary trashable entity: trash, restore and Delete forever are `entity`'s,
-- like every kind's. Nothing here is special.
CREATE TABLE thread (
  id           BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind         TEXT GENERATED ALWAYS AS ('thread') VIRTUAL,
  scope        TEXT,
  turn_context BLOB,
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE
) STRICT;

CREATE TABLE message (
  thread_id      BLOB NOT NULL REFERENCES thread(id) ON DELETE CASCADE CHECK (length(thread_id) = 16),
  ordinal        INTEGER NOT NULL CHECK (ordinal >= 0),
  role           TEXT NOT NULL CHECK (role IN ('user','assistant')),
  text           TEXT NOT NULL,
  outcome        TEXT NOT NULL CHECK (outcome IN ('sent','answered','stopped','refused','proposed','applied','dismissed','stale','failed')),
  refusal        TEXT,
  refusal_domain TEXT GENERATED ALWAYS AS ('message_refusal') VIRTUAL,
  notice         TEXT,
  notice_domain  TEXT GENERATED ALWAYS AS ('message_notice') VIRTUAL,
  -- What kind of answer this is and the days it is about, as Chat's core wrote it. The items it
  -- names are its cards, so no word of an item is here.
  reply          TEXT CHECK (reply IS NULL OR json_valid(reply)),
  -- A question asked again (an edit, a Try again): the ordinal of the first version's question. The
  -- first version has none, so a group of versions is named by its first question.
  revises        INTEGER CHECK (revises IS NULL OR revises >= 0),
  version_group  INTEGER GENERATED ALWAYS AS (CASE WHEN role = 'user' THEN coalesce(revises, ordinal) END) VIRTUAL,
  created_at     INTEGER NOT NULL CHECK (created_at >= 0),
  updated_at     INTEGER NOT NULL CHECK (updated_at >= 0),
  PRIMARY KEY (thread_id, ordinal),
  CHECK ((role = 'user') = (outcome = 'sent')),
  CHECK (revises IS NULL OR (role = 'user' AND revises < ordinal)),
  CHECK ((outcome = 'refused') = (refusal IS NOT NULL)),
  CHECK (role = 'assistant' OR (notice IS NULL AND reply IS NULL)),
  FOREIGN KEY (refusal, refusal_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  FOREIGN KEY (notice, notice_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION
) STRICT;
CREATE INDEX message_by_refusal ON message(refusal, thread_id) WHERE refusal IS NOT NULL;
CREATE INDEX message_by_notice  ON message(notice, thread_id)  WHERE notice  IS NOT NULL;
-- The versions of one question, oldest first: how many there are and which is the newest.
-- Reader: `chat.versions`, and the count and newest of `chat.messages`.
CREATE INDEX message_by_version_group ON message(thread_id, version_group, ordinal) WHERE role = 'user';
-- L5, A1: a chat holds at most one proposal waiting on a tap: a new message dismisses the one before it.
-- Reader: `chat_proposal_waiting` and the dismissal `thread.save_turn` makes before it writes.
CREATE UNIQUE INDEX message_one_proposal_waiting ON message(thread_id) WHERE outcome = 'proposed';
CREATE TRIGGER message_is_not_born_settled BEFORE INSERT ON message
  WHEN new.outcome IN ('applied','dismissed','stale','failed')
  BEGIN SELECT RAISE(ABORT, 'a message is proposed before it is settled: it is not born applied, dismissed, stale or failed'); END;
CREATE TRIGGER message_outcome_settles_once BEFORE UPDATE OF outcome ON message
  WHEN new.outcome IS NOT old.outcome
  BEGIN
    SELECT RAISE(ABORT, 'a told answer does not change: only a proposal settles, and once')
     WHERE old.outcome <> 'proposed';
    SELECT RAISE(ABORT, 'a proposal settles as applied, dismissed, stale or failed')
     WHERE new.outcome NOT IN ('applied','dismissed','stale','failed');
  END;

-- Each message has two independently ordered lists. Position is local to a list.
CREATE TABLE message_part (
  thread_id BLOB NOT NULL CHECK (length(thread_id) = 16),
  ordinal   INTEGER NOT NULL,
  part      TEXT NOT NULL CHECK (part IN ('card', 'attachment', 'step')),
  position  REAL NOT NULL CHECK (position >= 0),
  entity_id BLOB REFERENCES entity(id) ON DELETE SET NULL CHECK (entity_id IS NULL OR length(entity_id) = 16),
  form      TEXT CHECK (form IN ('photo', 'document', 'image')),
  label     TEXT,
  thumb     BLOB REFERENCES blob(hash) ON DELETE NO ACTION CHECK (thumb IS NULL OR length(thumb) = 32),
  qualifier TEXT CHECK (qualifier IS NULL OR (length(qualifier) <= 24 AND qualifier GLOB '[a-z]*' AND qualifier NOT GLOB '*[^a-z_]*')),
  PRIMARY KEY (thread_id, ordinal, position, part),
  FOREIGN KEY (thread_id, ordinal) REFERENCES message(thread_id, ordinal) ON DELETE CASCADE,
  CHECK ((part = 'attachment') = (form IS NOT NULL)),
  CHECK (qualifier IS NULL OR part IN ('card', 'step')),
  CHECK (part <> 'step' OR qualifier IS NOT NULL),
  CHECK ((form IS 'image') = (thumb IS NOT NULL)),
  CHECK ((form IS 'image') = (label IS NOT NULL)),
  CHECK (form IS NOT 'image' OR entity_id IS NULL)
) STRICT;
CREATE INDEX message_part_by_entity ON message_part(entity_id) WHERE entity_id IS NOT NULL;
CREATE INDEX message_part_by_thumb ON message_part(thumb) WHERE thumb IS NOT NULL;
-- An answer is said again from its cards, so the sentence kept beside them goes with an item that is
-- deleted forever.
CREATE TRIGGER message_forgets_a_deleted_item AFTER UPDATE OF entity_id ON message_part
  WHEN new.entity_id IS NULL AND old.entity_id IS NOT NULL AND new.part = 'card'
  BEGIN
    UPDATE message SET text = ''
     WHERE thread_id = new.thread_id AND ordinal = new.ordinal AND reply IS NOT NULL;
  END;

-- ---------------------------------------------------------------------------------------------
-- Locker: an app like every other (K). Its item is an entity of its own kind with the vault's
-- title, stamps, trash, tags, links (K1), attachments (K10) and `[[title]]` (K6); the one thing that
-- differs is that sensitive field values are sealed under `K` (`lk1:` ciphertext, never indexed,
-- never in a derivative, never plaintext; K4). Exactly FOUR tables (I5): item, field, passkey, key.
-- Addresses, aliases, the memo and attachments-as-sealed-files are all fields.
-- ---------------------------------------------------------------------------------------------

CREATE TABLE locker_item (
  id          BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind        TEXT GENERATED ALWAYS AS ('locker_item') VIRTUAL,
  type        TEXT NOT NULL,
  type_domain TEXT GENERATED ALWAYS AS ('locker_type') VIRTUAL,
  compromised INTEGER NOT NULL DEFAULT 0 CHECK (compromised IN (0,1)),
  reprompt    INTEGER NOT NULL DEFAULT 0 CHECK (reprompt IN (0,1)),
  -- When the core last opened one of this item's sealed cells (#1146). A use is not an edit: stamping
  -- it does not move the entity's `updated_at` and makes no revision. (I3: `password_set_at` and
  -- `memo` are gone: a secret's age is `locker_item_field.value_set_at`, the memo is the `notes` field.)
  last_used_at INTEGER CHECK (last_used_at IS NULL OR last_used_at >= 0),
  UNIQUE (id, type),
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE,
  FOREIGN KEY (type, type_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION
) STRICT;
CREATE INDEX locker_item_by_type ON locker_item(type, id);
CREATE INDEX locker_item_by_used ON locker_item(last_used_at, id) WHERE last_used_at IS NOT NULL;

-- Authoritative mapping from Locker item type and built-in field key to storage kind and
-- cardinality, so SQLite physically refuses storing a built-in secret in plaintext `value_text`.
CREATE TABLE locker_builtin_field (
  item_type        TEXT NOT NULL,
  item_type_domain TEXT GENERATED ALWAYS AS ('locker_type') VIRTUAL,
  field_key        TEXT NOT NULL CHECK (length(field_key) > 0),
  kind             TEXT NOT NULL CHECK (kind IN ('text','sealed','url','date','otp','file')),
  single           INTEGER NOT NULL CHECK (single IN (0, 1)),
  PRIMARY KEY (item_type, field_key),
  UNIQUE (item_type, field_key, kind, single),
  FOREIGN KEY (item_type, item_type_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION
) STRICT, WITHOUT ROWID;

-- I2-I5, I7, I8. Every type's fields (built-in, template, custom) live uniformly here.
--   item_type  matches the owning `locker_item.type` via composite FK; together with `field_key`,
--              `kind`, and `single`, built-in fields are constrained by `locker_builtin_field`.
--   field_key  stable for the built-in keys of all 15 types (NULL for custom and template fields).
--   kind       SQL checks the column shape by `kind`:
--                sealed, otp   value_sealed + key_id               (an otp field is a one-time-code seed)
--                file          value_blob + value_sealed + key_id  (I7: the file's name and media type are sealed
--                              in value_sealed; the bytes are `lkf1` chunked AES-256-GCM under K in the blob store)
--                text, url, date  value_text, plain (a `date` can carry a reminder, I8)
--   single     one row per item for this key (a login's `password`); 0 lets an item hold several (urls, aliases).
--   claimed    an alias: the value is held by ONE item vault-wide (a trashed item keeps its alias until purged).
--   value_set_at  when a secret's value last changed (I3): every secret has an age, not only a password.
-- No hash is ever stored inside `value_sealed` or `value_text`; `value_blob` is the one foreign key.
CREATE TABLE locker_item_field (
  id           BLOB PRIMARY KEY CHECK (length(id) = 16),
  item_id      BLOB NOT NULL CHECK (length(item_id) = 16),
  item_type    TEXT NOT NULL,
  field_key    TEXT CHECK (field_key IS NULL OR length(field_key) > 0),
  single       INTEGER NOT NULL DEFAULT 0 CHECK (single IN (0,1)),
  claimed      INTEGER NOT NULL DEFAULT 0 CHECK (claimed IN (0,1)),
  section      TEXT NOT NULL DEFAULT '',
  label        TEXT NOT NULL,
  kind         TEXT NOT NULL CHECK (kind IN ('text','sealed','url','date','otp','file')),
  value_text   TEXT,
  match_mode   TEXT CHECK (match_mode IS NULL OR match_mode IN ('domain', 'host', 'starts_with', 'exact', 'regex', 'never')),
  value_sealed TEXT,
  value_blob   BLOB REFERENCES blob(hash) ON DELETE NO ACTION CHECK (value_blob IS NULL OR length(value_blob) = 32),
  key_id       TEXT REFERENCES locker_key(key_id) ON DELETE NO ACTION DEFERRABLE INITIALLY DEFERRED,
  value_set_at INTEGER CHECK (value_set_at IS NULL OR value_set_at >= 0),
  position     REAL NOT NULL DEFAULT 0,
  created_at   INTEGER NOT NULL CHECK (created_at >= 0),
  updated_at   INTEGER NOT NULL CHECK (updated_at >= 0),
  dated        INTEGER GENERATED ALWAYS AS (CASE WHEN kind = 'date' THEN 1 END) VIRTUAL,
  UNIQUE (id, item_id),
  UNIQUE (id, dated),
  FOREIGN KEY (item_id, item_type) REFERENCES locker_item(id, type) ON DELETE CASCADE ON UPDATE CASCADE,
  FOREIGN KEY (item_type, field_key) REFERENCES locker_builtin_field(item_type, field_key) ON DELETE NO ACTION,
  CHECK ((kind IN ('sealed','otp','file')) = (value_sealed IS NOT NULL)),
  CHECK ((kind IN ('sealed','otp','file')) = (key_id IS NOT NULL)),
  CHECK ((kind IN ('sealed','otp','file')) = (value_set_at IS NOT NULL)),
  CHECK ((kind = 'file') = (value_blob IS NOT NULL)),
  CHECK (kind NOT IN ('sealed','otp','file') OR value_text IS NULL),
  CHECK (match_mode IS NULL OR kind = 'url'),
  CHECK (
    kind <> 'date'
    OR date(value_text) IS value_text
    OR (length(value_text) = 7 AND date(value_text || '-01') IS value_text || '-01')
  ),
  CHECK (single = 0 OR field_key IS NOT NULL),
  CHECK (claimed = 0 OR (kind = 'text' AND value_text IS NOT NULL))
) STRICT;
CREATE INDEX locker_item_field_by_item ON locker_item_field(item_id, position, id);
CREATE INDEX field_code_items ON locker_item_field(kind, item_id) WHERE kind = 'otp';
CREATE INDEX locker_item_field_by_type_key ON locker_item_field(item_type, field_key);
CREATE UNIQUE INDEX locker_item_field_single ON locker_item_field(item_id, field_key) WHERE single = 1;
CREATE UNIQUE INDEX locker_item_field_claimed ON locker_item_field(value_text COLLATE NOCASE) WHERE claimed = 1;
CREATE INDEX locker_item_field_urls ON locker_item_field(kind, item_id) WHERE kind = 'url';
CREATE INDEX locker_item_field_by_key  ON locker_item_field(key_id) WHERE key_id IS NOT NULL;
CREATE INDEX locker_item_field_by_blob ON locker_item_field(value_blob) WHERE value_blob IS NOT NULL;
CREATE TRIGGER locker_item_field_matches_builtin_on_insert BEFORE INSERT ON locker_item_field
  WHEN new.field_key IS NOT NULL
   AND NOT EXISTS (
     SELECT 1 FROM locker_builtin_field b
      WHERE b.item_type = new.item_type AND b.field_key = new.field_key
        AND b.kind = new.kind AND b.single = new.single
   )
  BEGIN SELECT RAISE(ABORT, 'a built-in Locker field must match its type''s storage kind and cardinality'); END;
CREATE TRIGGER locker_item_field_matches_builtin_on_update BEFORE UPDATE OF item_type, field_key, kind, single ON locker_item_field
  WHEN new.field_key IS NOT NULL
   AND NOT EXISTS (
     SELECT 1 FROM locker_builtin_field b
      WHERE b.item_type = new.item_type AND b.field_key = new.field_key
        AND b.kind = new.kind AND b.single = new.single
   )
  BEGIN SELECT RAISE(ABORT, 'a built-in Locker field must match its type''s storage kind and cardinality'); END;
CREATE TRIGGER locker_date_edit_clears_its_snooze AFTER UPDATE OF value_text ON locker_item_field
  WHEN new.kind = 'date' AND new.value_text IS NOT old.value_text
  BEGIN UPDATE reminder SET snoozed_until = NULL WHERE field_id = new.id AND snoozed_until IS NOT NULL; END;

-- I6: an item can hold several passkeys. `private_key` is `lk1:` ciphertext (the history keeps only
-- that ciphertext, K3); `rp_id` is plain and searched (I1).
CREATE TABLE locker_item_passkey (
  id            BLOB PRIMARY KEY CHECK (length(id) = 16),
  item_id       BLOB NOT NULL REFERENCES locker_item(id) ON DELETE CASCADE CHECK (length(item_id) = 16),
  rp_id         TEXT NOT NULL CHECK (length(trim(rp_id)) > 0),
  rp_name       TEXT,
  user_handle   TEXT,
  user_name     TEXT,
  display_name  TEXT,
  credential_id TEXT,
  algorithm     TEXT,
  private_key   TEXT,
  last_used_at  INTEGER CHECK (last_used_at IS NULL OR last_used_at >= 0),
  created_at    INTEGER NOT NULL CHECK (created_at >= 0),
  updated_at    INTEGER NOT NULL CHECK (updated_at >= 0),
  key_id        TEXT REFERENCES locker_key(key_id) ON DELETE NO ACTION DEFERRABLE INITIALLY DEFERRED,
  CHECK ((private_key IS NULL) = (key_id IS NULL))
) STRICT;
CREATE INDEX locker_item_passkey_by_item ON locker_item_passkey(item_id, id);
CREATE INDEX locker_item_passkey_by_rp   ON locker_item_passkey(rp_id, item_id);
CREATE UNIQUE INDEX locker_item_passkey_by_rp_cred ON locker_item_passkey(rp_id, credential_id) WHERE credential_id IS NOT NULL;
CREATE INDEX locker_item_passkey_by_key  ON locker_item_passkey(key_id) WHERE key_id IS NOT NULL;

CREATE TABLE locker_key (
  key_id     TEXT PRIMARY KEY,
  created_at INTEGER NOT NULL CHECK (created_at >= 0),
  generation INTEGER NOT NULL DEFAULT 0 CHECK (generation >= 0),
  retired_at INTEGER CHECK (retired_at IS NULL OR retired_at >= 0)
) STRICT;

INSERT INTO entity_kind (code, linkable, may_be_top, may_be_named, may_be_unnamed) VALUES
  ('person',1,1,1,0), ('place',1,1,1,0), ('event',1,0,1,1), ('task',1,1,1,0), ('workout',1,1,1,1),
  ('touch',1,1,1,1), ('reading',0,1,0,1), ('note',1,1,1,1), ('document',1,1,1,0), ('photo',1,1,1,1),
  ('account',1,1,1,1), ('goal',0,0,1,0), ('transaction',1,1,1,1), ('thread',0,1,1,0), ('locker_item',1,1,1,1),
  ('tag',0,1,1,1), ('category',0,1,1,1), ('workout_kind',0,1,1,1), ('touch_kind',0,1,1,1), ('relation',0,1,1,1),
  ('notebook',0,1,1,1), ('folder',0,1,1,0), ('album',0,1,1,0), ('list',0,1,1,1), ('task_list',0,1,1,1),
  ('medicine',0,1,1,0),
  ('cycle_day',0,1,0,1),
  ('food_entry',0,1,1,0),
  ('calendar',0,1,1,1), ('task_filter',0,1,1,0), ('widget',0,1,1,0);

-- Where each kind may sit. A concept's parent is of its own kind.
INSERT INTO home_shape (kind, home_kind, shallow) VALUES
  ('goal', 'account', 0),
  ('photo', 'transaction', 0),
  ('photo', 'event', 0),
  ('photo', 'workout', 0),
  ('photo', 'note', 0),
  ('photo', 'task', 0),
  ('photo', 'person', 0),
  ('document', 'transaction', 0),
  ('document', 'event', 0),
  ('document', 'workout', 0),
  ('document', 'note', 0),
  ('document', 'task', 0),
  ('document', 'person', 0),
  ('folder','folder',0), ('notebook','notebook',0), ('document','folder',0), ('note','notebook',0),
  ('event','calendar',0), ('task','task_list',0), ('task','task',1), ('tag','tag',0),
  ('category','category',0), ('workout_kind','workout_kind',0), ('touch_kind','touch_kind',0);

INSERT INTO concept_kind (code) VALUES
  ('tag'), ('category'), ('workout_kind'), ('touch_kind'), ('relation');
INSERT INTO vocab (domain, code) VALUES
  ('repeat_mode','auto'), ('repeat_mode','ask'),
  ('repeat_decision','auto'), ('repeat_decision','add'), ('repeat_decision','change'),
  ('exercise_muscle','arms'), ('exercise_muscle','back'), ('exercise_muscle','chest'),
  ('exercise_muscle','core'), ('exercise_muscle','legs'), ('exercise_muscle','shoulders'), ('exercise_muscle','full_body'),
  ('dose_status','taken'), ('dose_status','skipped'),
  ('cycle_bleeding','none'), ('cycle_bleeding','light'), ('cycle_bleeding','medium'), ('cycle_bleeding','heavy'),
  ('meal','breakfast'), ('meal','lunch'), ('meal','dinner'), ('meal','snacks'),
  ('container_kind','notebook'), ('container_kind','folder'), ('container_kind','album'),
  ('container_kind','list'), ('container_kind','task_list'), ('container_kind','calendar'),
  ('palette','blue'), ('palette','mustard'), ('palette','violet'), ('palette','petrol'),
  ('palette','indigo'), ('palette','graphite'), ('palette','raspberry'), ('palette','orchid'),
  ('palette','rose'), ('palette','amber'), ('palette','ochre'), ('palette','forest'), ('palette','teal'),
  ('palette','slate'),
  ('arrival_via','picker'), ('arrival_via','vcard'), ('arrival_via','markdown'), ('arrival_via','csv'),
  ('arrival_via','scan'), ('arrival_via','upload'), ('arrival_via','share'), ('arrival_via','ics'),
  ('arrival_via','apple_health'), ('arrival_via','camera'),
  ('contact_point_kind','phone'), ('contact_point_kind','email'), ('contact_point_kind','address'),
  ('contact_point_kind','url'), ('contact_point_kind','handle'), ('contact_point_kind','social'), ('contact_point_kind','im'),
  ('photo_form','photo'), ('photo_form','video'), ('photo_form','scan'),
  ('account_type','checking'), ('account_type','savings'), ('account_type','credit_card'),
  ('loan_type','loan'),
  ('account_type','cash'), ('account_type','loan'), ('account_type','investment'),
  ('account_type','asset'),
  ('locker_type','login'), ('locker_type','card'), ('locker_type','note'), ('locker_type','identity'),
  ('locker_type','wifi'), ('locker_type','password'), ('locker_type','ssh_key'),
  ('locker_type','api_credential'), ('locker_type','passport'), ('locker_type','bank_account'),
  ('locker_type','driving_licence'), ('locker_type','software_licence'), ('locker_type','crypto_wallet'),
  ('locker_type','membership'), ('locker_type','document'),
  ('message_refusal','no_tool_fits'), ('message_refusal','query_failed'), ('message_refusal','unparsable'),
  ('message_refusal','model_absent'), ('message_refusal','model_failed'),
  ('message_refusal','vision_absent'), ('message_refusal','attachment_unsupported'),
  ('message_refusal','attachment_unreadable'), ('message_refusal','attachment_too_large'),
  ('message_notice','doc_truncated'),
  ('person_form','person'), ('person_form','org'), ('person_form','group'), ('person_form','pet'),
  ('event_status','confirmed'), ('event_status','tentative'), ('event_status','cancelled'),
  ('event_availability','busy'), ('event_availability','free'), ('event_availability','tentative'),
  ('event_guest_role','required'), ('event_guest_role','optional'), ('event_guest_role','non-participant'),
  ('event_guest_status','needs-action'), ('event_guest_status','accepted'), ('event_guest_status','declined'), ('event_guest_status','tentative'),
  ('task_anchor','scheduled'), ('task_anchor','completion'),
  ('widget_size','small'), ('widget_size','medium'), ('widget_size','large'),
  ('widget_layout','single'), ('widget_layout','my_day'), ('widget_layout','week'), ('widget_layout','mix'),
  ('task_filter_due','any'), ('task_filter_due','overdue'), ('task_filter_due','today'),
  ('task_filter_due','week'), ('task_filter_due','month'), ('task_filter_due','none'),
  ('task_filter_sort','date'), ('task_filter_sort','priority'), ('task_filter_sort','name'),
  ('note_format','markdown'), ('note_format','plain'),
  ('txn_status','pending'), ('txn_status','posted'), ('txn_status','reconciled'),
  ('rule_match_mode','is'), ('rule_match_mode','contains'), ('rule_match_mode','matches'),
  ('activity_kind', 'touch'), ('exercise_kind', 'workout'),
  ('money_rule_scope', 'transaction'),
  ('rule_scope','transaction'), ('rule_scope','note'), ('rule_scope','document'),
  ('rule_scope','task'), ('rule_scope','event'), ('rule_scope','photo');


INSERT INTO arrival_via_kind (via, entity_kind) VALUES
  ('picker','photo'), ('camera','photo'), ('scan','photo'), ('vcard','person'), ('markdown','note'), ('csv','person'), ('csv','locker_item'),
  ('csv','transaction'), ('scan','document'), ('upload','document'),
  ('share','document'), ('share','photo'), ('share','note'), ('ics','event'),
  ('apple_health','workout'), ('apple_health','reading');

-- The followed stores. A camera roll is one; the one-shot arrivals above are not.
INSERT INTO origin_system (code, fills_kind, can_retire, on_device) VALUES
  ('contacts',        NULL,       1, 1),
  ('calendar',        'calendar', 1, 1),
  ('phone_reminders', 'task_list', 1, 1),
  ('files',           'folder',   1, 1),
  ('health',          NULL,       1, 1),
  ('camera_roll',     NULL,       1, 1),
  ('statement',       'account',  0, 0);

INSERT INTO source_shape (system, entity_kind) VALUES
  ('contacts','person'), ('calendar','event'), ('files','document'), ('health','workout'),
  ('health','reading'), ('camera_roll','photo'), ('phone_reminders','task'), ('statement','transaction');

INSERT INTO derivative_variant (code, has_out) VALUES
  ('thumb',1), ('preview',1), ('poster',1), ('text',0), ('caption',0), ('phash',0), ('thumbhash',0);

INSERT INTO person_date_kind (code, single) VALUES ('birthday', 1), ('anniversary', 0), ('other', 0);
INSERT INTO reminder_target (kind, via_child) VALUES ('event', 0), ('task', 0), ('document', 0), ('person', 1), ('locker_item', 1), ('medicine', 0);

INSERT INTO health_metric (code, cadence, has_value2, unit, min_value, max_value) VALUES
  ('steps',               'total',   0, 'count',       0,    NULL),
  ('sleep_min',           'total',   0, 'min',         0,    NULL),
  ('sleep_core_min',      'total',   0, 'min',         0,    NULL),
  ('sleep_deep_min',      'total',   0, 'min',         0,    NULL),
  ('sleep_rem_min',       'total',   0, 'min',         0,    NULL),
  ('sleep_awake_min',     'total',   0, 'min',         0,    NULL),
  ('sleep_in_bed_min',    'total',   0, 'min',         0,    NULL),
  ('active_energy_kcal',  'total',   0, 'kcal',        0,    NULL),
  ('basal_energy_kcal',   'total',   0, 'kcal',        0,    NULL),
  ('exercise_min',        'total',   0, 'min',         0,    NULL),
  ('stand_hours',         'total',   0, 'hr',          0,    NULL),
  ('flights_climbed',     'total',   0, 'count',       0,    NULL),
  ('distance_walk_run_m', 'total',   0, 'm',           0,    NULL),
  ('resting_hr_bpm',      'total',   0, 'bpm',         0,    NULL),
  ('lowest_hr_bpm',       'total',   0, 'bpm',         0,    NULL),
  ('highest_hr_bpm',      'total',   0, 'bpm',         0,    NULL),
  ('hrv_sdnn_ms',         'reading', 0, 'ms',          0,    NULL),
  ('spo2_pct',            'reading', 0, '%',           0,    100),
  ('respiratory_rate_bpm','reading', 0, 'breaths/min', 0,    NULL),
  ('vo2_max',             'reading', 0, 'mL/kg/min',   0,    NULL),
  ('weight_kg',           'reading', 0, 'kg',          NULL, NULL),
  ('height_cm',           'reading', 0, 'cm',          0,    NULL),
  ('bmi',                 'reading', 0, 'kg/m2',       0,    NULL),
  ('body_fat_pct',        'reading', 0, '%',           0,    100),
  ('lean_body_mass_kg',   'reading', 0, 'kg',          0,    NULL),
  ('blood_pressure',      'reading', 1, 'mmHg',        NULL, NULL),
  ('glucose_mmol',        'reading', 0, 'mmol/L',      NULL, NULL),
  ('body_temp_c',         'reading', 0, 'degC',        NULL, NULL),
  ('water_ml',            'reading', 0, 'ml',             1, 1000000),
  ('water_total_ml',      'total',   0, 'ml',             0, NULL);

-- `*` is any linkable kind.
INSERT INTO edge_shape (rel, from_kind, to_kind, label_kind, ordered, anchored) VALUES
  ('contains', 'album',       'photo',    NULL,       1, 0),
  ('contains', 'list',        'person',   NULL,       1, 0),
  ('tagged',   '*',           'tag',      NULL,       0, 0),
  ('about',    'note',        '*',        NULL,       0, 1),
  ('about',    'task',        '*',        NULL,       0, 0),
  ('about',    'document',    'person',   NULL,       0, 0),
  ('about',    'locker_item', '*',        NULL,       0, 0),
  ('attached',    '*',           'document', NULL,       0, 0),
  ('attached',    '*',           'photo',    NULL,       0, 0),
  ('with',     'workout',     'person',   NULL,       0, 0),
  ('with',     'touch',       'person',   NULL,       0, 0),
  ('with',     'transaction',         'person',   NULL,       0, 0),
  ('with',     'locker_item', 'person',   NULL,       0, 0),
  ('related',  'person',      'person',   'relation', 0, 0),
  ('depicts',  'photo',       'person',   NULL,       0, 0),
  ('linked',   '*',           '*',        NULL,       0, 0);

-- The seeded entities, parents first within one statement (a foreign key is checked when the
-- statement ends). A seed with a parent is of its parent's kind.
INSERT INTO entity (id, kind, title, parent_id, parent_kind, created_at, updated_at)
  SELECT column1, column2, column3, column4, CASE WHEN column4 IS NULL THEN NULL ELSE column2 END,
         1792540800000, 1792540800000
    FROM (VALUES
      (X'0bf9c4db812e88239728c898dd2b7003', 'category', 'Income', NULL),
      (X'05e267de13718f2193a81484be0bd13b', 'category', 'Housing', NULL),
      (X'a30ef5a0c7d286acba1710e6d72a04f4', 'category', 'Utilities', NULL),
      (X'50f94fce9e40843395ed13754572e9fb', 'category', 'Food', NULL),
      (X'caa13f7f37478904ad21a55a2a9ccecb', 'category', 'Transport', NULL),
      (X'61086f3e84bc8d2b834d4b0cb7f6b47c', 'category', 'Shopping', NULL),
      (X'f8f461af66818f69a589dafb3b11d89e', 'category', 'Health', NULL),
      (X'a6309cf02aed818ead7789c584a33bc5', 'category', 'Fun and travel', NULL),
      (X'c80d77305ac58613a8e085033b82c8af', 'category', 'Fees and taxes', NULL),
      (X'9b2978e5a93a8d99942fa782499d130b', 'category', 'Pay', X'0bf9c4db812e88239728c898dd2b7003'),
      (X'9e7f0aabfc978f41961d803848efb1bb', 'category', 'Other income', X'0bf9c4db812e88239728c898dd2b7003'),
      (X'f1110f8e97c08e7b8d84dfb03458db38', 'category', 'Rent or mortgage', X'05e267de13718f2193a81484be0bd13b'),
      (X'3f4441c3fb168c40bea9077f40f236bf', 'category', 'Home and repairs', X'05e267de13718f2193a81484be0bd13b'),
      (X'0c16615b12798911b2f7d340556aac7d', 'category', 'Power, gas and water', X'a30ef5a0c7d286acba1710e6d72a04f4'),
      (X'd14b18d0a6d187ce92df5fb661430ed8', 'category', 'Phone and internet', X'a30ef5a0c7d286acba1710e6d72a04f4'),
      (X'515a0c8221128ff3b119c4fa1f342ba0', 'category', 'Groceries', X'50f94fce9e40843395ed13754572e9fb'),
      (X'd6e70b16fa3d8cdb9e7f637278f26eee', 'category', 'Dining out', X'50f94fce9e40843395ed13754572e9fb'),
      (X'cc39b07613018d29806fd0f12ae693d2', 'category', 'Fuel', X'caa13f7f37478904ad21a55a2a9ccecb'),
      (X'b2b0643126068ec98f45db106d030c15', 'category', 'Transit and rideshare', X'caa13f7f37478904ad21a55a2a9ccecb'),
      (X'24e1b3589c6686fbace5a1987787b618', 'category', 'Clothes and household', X'61086f3e84bc8d2b834d4b0cb7f6b47c'),
      (X'8f6943e33e238fe1a62abcffd62767dd', 'category', 'Health care', X'f8f461af66818f69a589dafb3b11d89e'),
      (X'03100282b4dc833895f3c34d7878af22', 'category', 'Subscriptions', X'a6309cf02aed818ead7789c584a33bc5'),
      (X'b67ce73dba1183bdbd8ec37a57d7ac76', 'category', 'Entertainment and travel', X'a6309cf02aed818ead7789c584a33bc5'),
      (X'fcfd3c9d7a5a8d09a855558035ce9acb', 'category', 'Interest', NULL),
      (X'582f32d1948d86c69031257bc3e4d2b0', 'workout_kind', 'Run', NULL),
      (X'2230246d20df882ab550f6bc058bf9fd', 'workout_kind', 'Walk', NULL),
      (X'21814a05693187e883de71157a826508', 'workout_kind', 'Cycle', NULL),
      (X'fa698ec7b94788d396a48deabfc29037', 'workout_kind', 'Strength', NULL),
      (X'7e65459824bd83489364d1aed39543ff', 'workout_kind', 'Swim', NULL),
      (X'12ff789d9e9b80d3a76254926e6d464f', 'workout_kind', 'Hike', NULL),
      (X'bda243e6a2e6857fa40ee5797c43bffa', 'workout_kind', 'Yoga', NULL),
      (X'58e77a02b5068d5dada16531c129639c', 'workout_kind', 'Other', NULL),
      (X'8f250942aeb28207aa405a852cb89455', 'touch_kind', 'Message', NULL),
      (X'3eba7d250ea3845a96bf67cff39a7857', 'touch_kind', 'Call', NULL),
      (X'cc2c7947f6db860eb92cecf2f640a66c', 'touch_kind', 'Met up', NULL),
      (X'e0a3272e3f478f7a8d781e5fdf689b29', 'relation', 'Related', NULL),
      (X'6adeb0b854e4854fb2de638db9ea7460', 'calendar', 'Calendar', NULL));

INSERT INTO grouping (is_label, id, kind, key, color) VALUES
  (1, X'0bf9c4db812e88239728c898dd2b7003', 'category', 'income', NULL),
  (1, X'05e267de13718f2193a81484be0bd13b', 'category', 'housing', NULL),
  (1, X'a30ef5a0c7d286acba1710e6d72a04f4', 'category', 'utilities', NULL),
  (1, X'50f94fce9e40843395ed13754572e9fb', 'category', 'food', NULL),
  (1, X'caa13f7f37478904ad21a55a2a9ccecb', 'category', 'transport', NULL),
  (1, X'61086f3e84bc8d2b834d4b0cb7f6b47c', 'category', 'shopping', NULL),
  (1, X'f8f461af66818f69a589dafb3b11d89e', 'category', 'health', NULL),
  (1, X'a6309cf02aed818ead7789c584a33bc5', 'category', 'fun', NULL),
  (1, X'c80d77305ac58613a8e085033b82c8af', 'category', 'fees', NULL),
  (1, X'9b2978e5a93a8d99942fa782499d130b', 'category', 'income.pay', NULL),
  (1, X'9e7f0aabfc978f41961d803848efb1bb', 'category', 'income.other', NULL),
  (1, X'f1110f8e97c08e7b8d84dfb03458db38', 'category', 'housing.rent', NULL),
  (1, X'3f4441c3fb168c40bea9077f40f236bf', 'category', 'housing.home', NULL),
  (1, X'0c16615b12798911b2f7d340556aac7d', 'category', 'utilities.bills', NULL),
  (1, X'd14b18d0a6d187ce92df5fb661430ed8', 'category', 'utilities.phone', NULL),
  (1, X'515a0c8221128ff3b119c4fa1f342ba0', 'category', 'food.groceries', NULL),
  (1, X'd6e70b16fa3d8cdb9e7f637278f26eee', 'category', 'food.dining', NULL),
  (1, X'cc39b07613018d29806fd0f12ae693d2', 'category', 'transport.fuel', NULL),
  (1, X'b2b0643126068ec98f45db106d030c15', 'category', 'transport.transit', NULL),
  (1, X'24e1b3589c6686fbace5a1987787b618', 'category', 'shopping.general', NULL),
  (1, X'8f6943e33e238fe1a62abcffd62767dd', 'category', 'health.care', NULL),
  (1, X'03100282b4dc833895f3c34d7878af22', 'category', 'fun.subscriptions', NULL),
  (1, X'b67ce73dba1183bdbd8ec37a57d7ac76', 'category', 'fun.entertainment', NULL),
  (1, X'fcfd3c9d7a5a8d09a855558035ce9acb', 'category', 'fees.interest', NULL),
  (1, X'582f32d1948d86c69031257bc3e4d2b0', 'workout_kind', 'run', NULL),
  (1, X'2230246d20df882ab550f6bc058bf9fd', 'workout_kind', 'walk', NULL),
  (1, X'21814a05693187e883de71157a826508', 'workout_kind', 'cycle', NULL),
  (1, X'fa698ec7b94788d396a48deabfc29037', 'workout_kind', 'strength', NULL),
  (1, X'7e65459824bd83489364d1aed39543ff', 'workout_kind', 'swim', NULL),
  (1, X'12ff789d9e9b80d3a76254926e6d464f', 'workout_kind', 'hike', NULL),
  (1, X'bda243e6a2e6857fa40ee5797c43bffa', 'workout_kind', 'yoga', NULL),
  (1, X'58e77a02b5068d5dada16531c129639c', 'workout_kind', 'other', NULL),
  (1, X'8f250942aeb28207aa405a852cb89455', 'touch_kind', 'message', NULL),
  (1, X'3eba7d250ea3845a96bf67cff39a7857', 'touch_kind', 'call', NULL),
  (1, X'cc2c7947f6db860eb92cecf2f640a66c', 'touch_kind', 'met up', NULL),
  (1, X'e0a3272e3f478f7a8d781e5fdf689b29', 'relation', 'related', NULL);
INSERT INTO grouping (id, kind) VALUES (X'6adeb0b854e4854fb2de638db9ea7460', 'calendar');

INSERT INTO locker_builtin_field (item_type, field_key, kind, single) VALUES
  ('login','username','text',1), ('login','password','sealed',1), ('login','otp_seed','otp',1),
  ('login','recovery_codes','sealed',1),
  ('login','url','url',0), ('login','notes','sealed',1), ('login','alias','text',0),
  ('card','cardholder','text',1), ('card','card_number','sealed',1), ('card','expiry','date',1),
  ('card','cvv','sealed',1), ('card','brand','text',1),
  ('card','pin','sealed',1), ('card','valid_from','date',1), ('card','issuing_bank','text',1), ('card','billing_address','text',1),
  ('card','url','url',0), ('card','notes','sealed',1), ('card','alias','text',0),
  ('note','content','sealed',1),
  ('note','url','url',0), ('note','notes','sealed',1), ('note','alias','text',0),
  ('identity','full_name','text',1), ('identity','honorific','text',1), ('identity','first_name','text',1),
  ('identity','middle_name','text',1), ('identity','last_name','text',1), ('identity','username','text',1),
  ('identity','company','text',1), ('identity','date_of_birth','date',1), ('identity','email','text',1),
  ('identity','phone','text',1), ('identity','address','text',1), ('identity','address_line_two','text',1),
  ('identity','city','text',1), ('identity','state','text',1), ('identity','postal_code','text',1),
  ('identity','country','text',1), ('identity','national_id','sealed',1),
  ('identity','passport_number','sealed',1), ('identity','licence_number','sealed',1),
  ('identity','url','url',0), ('identity','notes','sealed',1), ('identity','alias','text',0),
  ('wifi','network','text',1), ('wifi','password','sealed',1),
  ('wifi','security','text',1), ('wifi','admin_username','text',1), ('wifi','admin_password','sealed',1),
  ('wifi','url','url',0), ('wifi','notes','sealed',1), ('wifi','alias','text',0),
  ('password','password','sealed',1),
  ('password','url','url',0), ('password','notes','sealed',1), ('password','alias','text',0),
  ('ssh_key','private_key','sealed',1), ('ssh_key','key_passphrase','sealed',1),
  ('ssh_key','public_key','text',1), ('ssh_key','fingerprint','text',1),
  ('ssh_key','host','text',1), ('ssh_key','user','text',1),
  ('ssh_key','url','url',0), ('ssh_key','notes','sealed',1), ('ssh_key','alias','text',0),
  ('api_credential','api_key_id','text',1), ('api_credential','secret','sealed',1),
  ('api_credential','endpoint','url',1), ('api_credential','environment','text',1),
  ('api_credential','expires','date',1),
  ('api_credential','url','url',0), ('api_credential','notes','sealed',1), ('api_credential','alias','text',0),
  ('passport','passport_number','sealed',1), ('passport','full_name','text',1),
  ('passport','nationality','text',1), ('passport','date_of_birth','date',1),
  ('passport','issued','date',1), ('passport','expires','date',1), ('passport','place_of_issue','text',1),
  ('passport','url','url',0), ('passport','notes','sealed',1), ('passport','alias','text',0),
  ('bank_account','account_holder','text',1), ('bank_account','account_number','sealed',1),
  ('bank_account','sort_code','sealed',1), ('bank_account','iban','sealed',1),
  ('bank_account','bic','text',1), ('bank_account','bank','text',1),
  ('bank_account','account_type','text',1), ('bank_account','routing_number','text',1),
  ('bank_account','pin','sealed',1), ('bank_account','branch_address','text',1), ('bank_account','branch_phone','text',1),
  ('bank_account','url','url',0), ('bank_account','notes','sealed',1), ('bank_account','alias','text',0),
  ('driving_licence','licence_number','sealed',1), ('driving_licence','full_name','text',1),
  ('driving_licence','date_of_birth','date',1), ('driving_licence','issued','date',1),
  ('driving_licence','expires','date',1), ('driving_licence','issuing_authority','text',1),
  ('driving_licence','classes','text',1),
  ('driving_licence','url','url',0), ('driving_licence','notes','sealed',1), ('driving_licence','alias','text',0),
  ('software_licence','licence_key','sealed',1), ('software_licence','product','text',1),
  ('software_licence','version','text',1), ('software_licence','registered_to','text',1),
  ('software_licence','purchased','date',1), ('software_licence','expires','date',1),
  ('software_licence','order_reference','text',1),
  ('software_licence','url','url',0), ('software_licence','notes','sealed',1), ('software_licence','alias','text',0),
  ('crypto_wallet','recovery_phrase','sealed',1), ('crypto_wallet','private_key','sealed',1),
  ('crypto_wallet','wallet_passphrase','sealed',1), ('crypto_wallet','public_address','text',1),
  ('crypto_wallet','network','text',1), ('crypto_wallet','wallet_software','text',1),
  ('crypto_wallet','url','url',0), ('crypto_wallet','notes','sealed',1), ('crypto_wallet','alias','text',0),
  ('membership','member_number','text',1), ('membership','organisation','text',1),
  ('membership','tier','text',1), ('membership','member_since','date',1),
  ('membership','expires','date',1), ('membership','pin','sealed',1),
  ('membership','url','url',0), ('membership','notes','sealed',1), ('membership','alias','text',0),
  ('document','reference','text',1), ('document','issued_by','text',1),
  ('document','issued','date',1), ('document','expires','date',1),
  ('document','url','url',0), ('document','notes','sealed',1), ('document','alias','text',0);
