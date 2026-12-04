-- The sidecar is rebuilt from the vault whenever its physical version changes.
DROP TABLE IF EXISTS search_vocab;
DROP TABLE IF EXISTS search_past_vocab;
DROP TABLE IF EXISTS search;
DROP TABLE IF EXISTS search_past;
DROP TABLE IF EXISTS search_doc;
DROP TABLE IF EXISTS search_past_doc;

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
CREATE INDEX search_entry_title ON search_entry(folded_title, kind, rowid);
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
) WITHOUT ROWID;
CREATE TABLE search_word (
  entity_n INTEGER NOT NULL,
  term TEXT NOT NULL,
  kind_mask INTEGER NOT NULL,
  sources INTEGER NOT NULL DEFAULT 1,
  PRIMARY KEY(entity_n, term)
) WITHOUT ROWID;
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
