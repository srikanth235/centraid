-- ==== <stem>.index.db (its own ladder, application_id 0x43454958 'CEIX') ====
-- A15: DERIVED DATA, in an attached `<stem>.index.db` founded from its own ladder (registered in
-- `crates/xtask/src/ddl_rules.rs` with its own `application_id` and `user_version`). Nothing a member
-- made: a rebuild rewrites every table here from `vault.db`, a restore rebuilds it, and it is never
-- in a snapshot, in staging or in the dirty-range record. `search_owed` (in `vault.db`) is
-- the queue of what this file owes. There are no foreign keys across the two files: rows here name
-- vault rows by `entity.n` (never reused, A18) or by a reminder's id. `derivative` stays in
-- `vault.db` (re-running OCR over every document after a restore is hours of work).

CREATE TABLE search_entry (
  rowid INTEGER PRIMARY KEY,
  id BLOB NOT NULL UNIQUE,
  kind TEXT NOT NULL,
  app TEXT NOT NULL,
  flags INTEGER NOT NULL,
  sort_at INTEGER NOT NULL,
  touched_at INTEGER NOT NULL DEFAULT 0,
  display_title TEXT NOT NULL,
  folded_title TEXT NOT NULL DEFAULT '',
  summary_json TEXT NOT NULL,
  document_digest BLOB,
  body_text TEXT NOT NULL,
  context_text TEXT NOT NULL,
  facets TEXT NOT NULL,
  scope TEXT NOT NULL
) STRICT;
CREATE INDEX search_entry_title ON search_entry(kind, folded_title, rowid);
CREATE INDEX search_entry_mention_title ON search_entry(folded_title, kind, rowid) WHERE flags & 32 != 0;
CREATE INDEX search_entry_recent ON search_entry(touched_at DESC, rowid DESC) WHERE flags & 32 != 0;
-- Contentless-delete tombstones bypass FTS secure-delete; the writer supplies original tokens (#1244).
CREATE VIRTUAL TABLE search USING fts5(
  scope, title, facets, body, context,
  content = '', prefix = '2 3',
  tokenize = "unicode61 remove_diacritics 2 tokenchars '_'");
INSERT INTO search(search, rank) VALUES ('secure-delete', 1);
CREATE VIRTUAL TABLE search_vocab USING fts5vocab(search, row);
CREATE TABLE search_part (
  rowid INTEGER PRIMARY KEY,
  entity_n INTEGER NOT NULL,
  ordinal INTEGER NOT NULL,
  page INTEGER NOT NULL DEFAULT 0,
  title TEXT NOT NULL,
  body TEXT NOT NULL,
  UNIQUE(entity_n, ordinal)
) STRICT;
CREATE TABLE search_lexicon (
  rowid INTEGER PRIMARY KEY,
  term TEXT NOT NULL UNIQUE,
  kind_mask INTEGER NOT NULL,
  docs INTEGER NOT NULL
) STRICT;
CREATE TABLE search_lexicon_kind (
  term TEXT NOT NULL, kind_mask INTEGER NOT NULL, docs INTEGER NOT NULL,
  PRIMARY KEY(term, kind_mask)
) STRICT, WITHOUT ROWID;
CREATE TABLE search_word (
  entity_n INTEGER NOT NULL,
  term TEXT NOT NULL,
  kind_mask INTEGER NOT NULL,
  sources INTEGER NOT NULL DEFAULT 1,
  PRIMARY KEY(entity_n, term)
) STRICT, WITHOUT ROWID;
CREATE INDEX search_word_by_term ON search_word(term, kind_mask);
CREATE VIRTUAL TABLE search_gram USING fts5(
  text, kind, content = '',
  tokenize = 'trigram remove_diacritics 1');
INSERT INTO search_gram(search_gram, rank) VALUES ('secure-delete', 1);
CREATE TABLE search_history_state (
  entity_n INTEGER PRIMARY KEY, revision_seq INTEGER NOT NULL
) STRICT;
CREATE TABLE search_history_word (
  rowid INTEGER PRIMARY KEY,
  entity_n INTEGER NOT NULL,
  term TEXT NOT NULL,
  UNIQUE(entity_n, term)
) STRICT;
CREATE TABLE search_history_body (
  rowid INTEGER PRIMARY KEY,
  entity_n INTEGER NOT NULL,
  terms BLOB NOT NULL,
  UNIQUE(entity_n, terms)
) STRICT;
CREATE VIRTUAL TABLE search_past USING fts5(
  scope, title, facets, body, context,
  content = '', prefix = '2 3',
  tokenize = "unicode61 remove_diacritics 2 tokenchars '_'");
INSERT INTO search_past(search_past, rank) VALUES ('secure-delete', 1);
CREATE VIRTUAL TABLE search_past_vocab USING fts5vocab(search_past, row);
CREATE TABLE search_past_doc (
  rowid INTEGER PRIMARY KEY,
  entity_n INTEGER NOT NULL,
  revision_seq INTEGER NOT NULL,
  scope TEXT NOT NULL,
  title TEXT NOT NULL,
  facets TEXT NOT NULL,
  body_id INTEGER REFERENCES search_history_body(rowid),
  UNIQUE(entity_n, revision_seq)
) STRICT;
CREATE INDEX search_past_doc_by_body ON search_past_doc(body_id) WHERE body_id IS NOT NULL;
CREATE VIEW search_past_text AS
SELECT d.rowid, d.entity_n, d.revision_seq, d.scope, d.title, d.facets,
       coalesce((SELECT group_concat(w.term, ' ' ORDER BY member.key)
                   FROM search_history_body b, json_each(b.terms) member
                   JOIN search_history_word w ON w.rowid = member.value
                  WHERE b.rowid = d.body_id), '') AS body
  FROM search_past_doc d;

-- ALERTS (#1188, A5): the index of "what fires next". One row per reminder (D2): the writer keeps
-- `fire_key`, the moment of its next firing, at every commit that touches the item, so the
-- notification service reads "the next 48" off `alert_by_fire` whatever the vault's size. `timing`
-- says how `fire_key` reads: 'fixed' is a UTC instant, 'floating' a wall clock. A repeating item holds
-- its NEXT firing and the launch and idle passes move it on. A snoozed one fires at its snooze. A
-- medicine holds one row per dose still to record, so a phone left closed for days still rings each.
CREATE TABLE alert (
  reminder_id BLOB NOT NULL CHECK (length(reminder_id) = 16),
  -- The owning entity's `n` (never reused, A18): a purge leaves no reminder to name, only the number.
  n           INTEGER NOT NULL,
  timing      TEXT NOT NULL CHECK (timing IN ('fixed','floating')),
  fire_key    TEXT NOT NULL CHECK (CASE timing WHEN 'fixed' THEN strftime('%Y-%m-%dT%H:%M:%fZ', fire_key) IS fire_key ELSE strftime('%Y-%m-%dT%H:%M', fire_key) IS fire_key END),
  repeats     INTEGER NOT NULL DEFAULT 0 CHECK (repeats IN (0,1)),
  PRIMARY KEY (reminder_id, fire_key)
) STRICT, WITHOUT ROWID;
-- Reader: the notification service's "next firings".
CREATE INDEX alert_by_fire ON alert(timing, fire_key, reminder_id);
-- Reader: rewriting or removing one entity's alerts (the writer's side).
CREATE INDEX alert_by_entity ON alert(n, reminder_id);

-- A16, H3: the spatial index over PHOTOS and PLACES: one point each, `n` is the entity's `n`. The map
-- reads a viewport as one R-tree query and joins `entity` for the kind.
CREATE VIRTUAL TABLE geo USING rtree(n, min_lon, max_lon, min_lat, max_lat);

-- What this file is a copy of, as one row of typed columns (a singleton, not a table of names and values).
--   self_id          the vault's owner person: a file that belongs to another vault is rebuilt, not trusted.
--   tokenizer        the version of `text::index_words`: a tokenizer change rebuilds the file.
--   built_at         when the last full rebuild finished, on the vault's clock.
--   ready            1 once the rebuild has committed every chunk; 0 while a rebuild is in progress.
--   built_through_n  highest `entity.n` whose FTS chunk has committed during a rebuild.
CREATE TABLE index_state (
  id              INTEGER PRIMARY KEY CHECK (id = 1),
  self_id         TEXT NOT NULL CHECK (length(trim(self_id)) > 0),
  tokenizer       INTEGER NOT NULL CHECK (tokenizer >= 1),
  built_at        TEXT NOT NULL CHECK (strftime('%Y-%m-%dT%H:%M:%fZ', built_at) IS built_at),
  ready           INTEGER NOT NULL DEFAULT 0 CHECK (ready IN (0, 1)),
  built_through_n INTEGER NOT NULL DEFAULT 0 CHECK (built_through_n >= 0)
) STRICT;
