-- The device state of a phone's backup (#1209, spec §6.1): derived, never inside the vault, and
-- rebuilt from the gateways' answers, so a reset costs a re-pair and a re-ask. There is no outbox:
-- what a gateway is owed is the difference between two trees, not a list kept on the side. The
-- gateway token is not here (E12): the shell keeps it.

CREATE TABLE gateway (
  gateway_id      TEXT PRIMARY KEY CHECK (length(gateway_id) BETWEEN 1 AND 64),
  addrs           TEXT NOT NULL,
  relay_url       TEXT CHECK (relay_url IS NULL OR length(relay_url) > 0),
  relay_custom    INTEGER NOT NULL DEFAULT 0 CHECK (relay_custom IN (0, 1) AND (relay_custom = 0 OR relay_url IS NOT NULL)),
  label           TEXT NOT NULL,
  epoch           INTEGER NOT NULL CHECK (epoch >= 1),
  generation      INTEGER NOT NULL DEFAULT 0 CHECK (generation >= 0),
  -- The head this phone last confirmed there: records are held whole. `conf_ms` is when.
  conf            BLOB CHECK (conf IS NULL OR length(conf) = 32),
  conf_ms         INTEGER,
  -- The roots whose thumbnails and originals are confirmed whole there.
  troot           BLOB CHECK (troot IS NULL OR length(troot) = 32),
  troot_ms        INTEGER,
  oroot           BLOB CHECK (oroot IS NULL OR length(oroot) = 32),
  oroot_ms        INTEGER,
  reach           TEXT NOT NULL DEFAULT 'ok' CHECK (reach IN
                    ('ok', 'unreachable', 'untrusted', 'too_old', 'pair_again', 'moved', 'frozen', 'busy')),
  moved_epoch     INTEGER CHECK ((reach = 'moved') = (moved_epoch IS NOT NULL)),
  reach_ms        INTEGER,
  paired_ms       INTEGER NOT NULL,
  sample_counter  INTEGER NOT NULL DEFAULT 0 CHECK (sample_counter >= 0),
  scrub_cursor    BLOB CHECK (scrub_cursor IS NULL OR length(scrub_cursor) = 32),
  directory_dirty INTEGER NOT NULL DEFAULT 1 CHECK (directory_dirty IN (0, 1)),
  -- The last head that did not match `conf` went backwards (a lower writer position, or no head, or
  -- not a successor of `conf`): the gateway reads as rolled back until a new head is confirmed there.
  regressed           INTEGER NOT NULL DEFAULT 0 CHECK (regressed IN (0, 1)),
  collected_ms        INTEGER NOT NULL DEFAULT 0 CHECK (collected_ms >= 0),
  held_count          INTEGER NOT NULL DEFAULT 0 CHECK (held_count >= 0),
  held_purge_at_ms    INTEGER CHECK (held_purge_at_ms IS NULL OR held_purge_at_ms >= 0),
  refusal_code        INTEGER,
  damaged_flag        INTEGER NOT NULL DEFAULT 0 CHECK (damaged_flag IN (0, 1)),
  sample_checked      INTEGER NOT NULL DEFAULT 0 CHECK (sample_checked >= 0),
  sample_of           INTEGER NOT NULL DEFAULT 0 CHECK (sample_of >= 0),
  manifest_unreadable INTEGER NOT NULL DEFAULT 0 CHECK (manifest_unreadable IN (0, 1)),
  discovery_slot      INTEGER CHECK (discovery_slot IS NULL OR discovery_slot BETWEEN 0 AND 7),
  discovery_dirty     INTEGER NOT NULL DEFAULT 1 CHECK (discovery_dirty IN (0, 1)),
  discovery_published_ms INTEGER CHECK (discovery_published_ms IS NULL OR discovery_published_ms >= 0),
  claim_owed          INTEGER NOT NULL DEFAULT 0 CHECK (claim_owed IN (0, 1)),
  checked_ms          INTEGER CHECK (checked_ms IS NULL OR checked_ms >= 0),
  checked_head        BLOB CHECK (checked_head IS NULL OR length(checked_head) = 32),
  checked_bytes       INTEGER NOT NULL DEFAULT 0 CHECK (checked_bytes >= 0),
  CHECK ((conf IS NULL) = (conf_ms IS NULL)),
  CHECK ((troot IS NULL) = (troot_ms IS NULL)),
  CHECK ((oroot IS NULL) = (oroot_ms IS NULL))
) STRICT;
CREATE UNIQUE INDEX gateway_discovery_slot ON gateway(discovery_slot) WHERE discovery_slot IS NOT NULL;

-- The tree nodes of every root a gateway's `conf`, `troot` or `oroot` names, the newest snapshot
-- and the snapshots retention keeps. A node is a pure function of its content, so its plaintext
-- is all that is kept: the sealed object is rebuilt from it.
CREATE TABLE node (
  name      BLOB PRIMARY KEY CHECK (length(name) = 32),
  plaintext BLOB NOT NULL CHECK (length(plaintext) > 0)
) STRICT, WITHOUT ROWID;

-- Files in the staging area (§6.4): sealed vault ranges between the pin and their confirmation,
-- and originals whose bytes only the OS photo library holds.
CREATE TABLE staged (
  name BLOB PRIMARY KEY CHECK (length(name) = 32),
  path TEXT NOT NULL CHECK (length(path) > 0),
  size INTEGER NOT NULL CHECK (size >= 0)
) STRICT, WITHOUT ROWID;

-- Where a hash's bytes are on this device: the app's own content store, or one or more OS photo
-- library assets under identifiers only the shell resolves. Multiple locators per hash are kept
-- so removing one duplicate asset leaves the remaining locator(s) available.
CREATE TABLE local_bytes (
  seq    INTEGER PRIMARY KEY AUTOINCREMENT,
  hash   BLOB NOT NULL CHECK (length(hash) = 32),
  source TEXT NOT NULL CHECK (source IN ('os', 'store')),
  ref    TEXT NOT NULL DEFAULT '' CHECK ((source = 'os') = (ref <> '')),
  edited INTEGER NOT NULL DEFAULT 0 CHECK (edited IN (0, 1) AND (edited = 0 OR source = 'os')),
  UNIQUE (hash, source, ref)
) STRICT;
CREATE INDEX local_bytes_by_hash ON local_bytes(hash, seq DESC);

-- The sealed chunk refs of a content blob (class 2 = thumbnails, class 3 = originals), kept so
-- OS-only originals, freed-up cloud-only blobs, and toggled video exclusions keep their refs
-- without re-reading local bytes (spec §5).
CREATE TABLE blob_chunk (
  hash    BLOB    NOT NULL CHECK (length(hash) = 32),
  class   INTEGER NOT NULL CHECK (class IN (2, 3)),
  idx     INTEGER NOT NULL CHECK (idx >= 0),
  name    BLOB    NOT NULL CHECK (length(name) = 32),
  digest  BLOB    NOT NULL CHECK (length(digest) = 32),
  len     INTEGER NOT NULL CHECK (len > 0),
  profile INTEGER NOT NULL DEFAULT 0 CHECK (profile IN (0, 1)),
  PRIMARY KEY (hash, class, idx)
) STRICT, WITHOUT ROWID;

-- Vault 64 KiB ranges folded from an oversized WAL when unpaired or offline (spec §5, R5):
-- unioned into the next snapshot's dirty set and cleared once recorded.
CREATE TABLE dirty_range (
  range_index INTEGER PRIMARY KEY CHECK (range_index >= 0),
  noted_ms    INTEGER NOT NULL CHECK (noted_ms >= 0)
) STRICT;

-- The one row of what the snapshot reads need to remember: the newest snapshot's root, how many
-- snapshots since a full read (and when it was), the pages written during the last pin (which the
-- next snapshot reads although the checkpoint has since moved them out of the WAL), and the
-- fingerprint of the main vault file after the last checkpoint so any checkpoint made behind the
-- core's back (including a clean close) forces a full read on the next snapshot.
CREATE TABLE device (
  id             INTEGER PRIMARY KEY CHECK (id = 1),
  newest         BLOB CHECK (newest IS NULL OR length(newest) = 32),
  newest_ms      INTEGER,
  since_full     INTEGER NOT NULL DEFAULT 0 CHECK (since_full >= 0),
  full_ms        INTEGER,
  carry          BLOB NOT NULL DEFAULT x'' CHECK (length(carry) % 4 = 0),
  disk_mark      BLOB CHECK (disk_mark IS NULL OR length(disk_mark) = 32),
  exclude_videos INTEGER NOT NULL DEFAULT 0 CHECK (exclude_videos IN (0, 1)),
  CHECK ((newest IS NULL) = (newest_ms IS NULL))
) STRICT;

INSERT INTO device (id) VALUES (1);

-- Names a member's Undo lifted the hold on (E6): collection does not delete them again until
-- `until_ms`, so an Undo is not undone by the next pass.
CREATE TABLE undone (
  gateway_id TEXT NOT NULL REFERENCES gateway (gateway_id) ON DELETE CASCADE,
  name       BLOB NOT NULL CHECK (length(name) = 32),
  until_ms   INTEGER NOT NULL,
  PRIMARY KEY (gateway_id, name)
) STRICT, WITHOUT ROWID;

-- Divergent offline checkpoints preserved when a previously unreachable gateway reconnects:
-- retention keeps every object reachable from these roots until explicitly cleared.
CREATE TABLE pinned_checkpoint (
  gateway_id TEXT NOT NULL REFERENCES gateway (gateway_id) ON DELETE CASCADE,
  root_name  BLOB NOT NULL CHECK (length(root_name) = 32),
  noted_ms   INTEGER NOT NULL CHECK (noted_ms >= 0),
  PRIMARY KEY (gateway_id, root_name)
) STRICT, WITHOUT ROWID;

CREATE TABLE discovery_removal (
  slot INTEGER PRIMARY KEY CHECK (slot BETWEEN 0 AND 7),
  gateway_id TEXT NOT NULL
) STRICT;

CREATE TABLE media_receipt (
    gateway_id TEXT NOT NULL REFERENCES gateway(gateway_id) ON DELETE CASCADE,
    root BLOB NOT NULL CHECK (length(root) = 32),
    hash BLOB NOT NULL CHECK (length(hash) = 32),
    class INTEGER NOT NULL CHECK (class IN (2, 3)),
    PRIMARY KEY (gateway_id, root, class, hash)
) STRICT, WITHOUT ROWID;

CREATE TABLE record_attempt (
    gateway_id TEXT PRIMARY KEY REFERENCES gateway(gateway_id) ON DELETE CASCADE,
    target BLOB NOT NULL CHECK (length(target) = 32)
) STRICT, WITHOUT ROWID;
