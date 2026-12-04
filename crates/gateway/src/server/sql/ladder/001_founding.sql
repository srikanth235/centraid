-- THE GATEWAY'S OWN STATE, rung 1 (#1080, #1191). Applied once, when state.db is founded;
-- a later change is a later rung, never an edit of this one once released.
--
-- Read the columns as the answer to "what does a gateway know?": public keys,
-- epochs, signatures the vault key made, the BLAKE3 of credentials, device
-- labels, keyed object names it cannot invert, digests of ciphertext, sizes
-- and its own clock. No plaintext, no plaintext hash and no key has a column
-- to arrive in.

CREATE TABLE catalog_origin (
  id INTEGER PRIMARY KEY CHECK(id=1),
  identity BLOB NOT NULL CHECK(length(identity)=16)
) STRICT;

CREATE TABLE vault (
  catalog_id BLOB NOT NULL CHECK(length(catalog_id)=16),
  catalog_sequence INTEGER NOT NULL CHECK(catalog_sequence>=0),
  catalog_hash BLOB NOT NULL CHECK(length(catalog_hash)=32),
  vault         BLOB    PRIMARY KEY CHECK (length(vault) = 32),
  writer_epoch  INTEGER NOT NULL CHECK (writer_epoch >= 1),
  paired_at_ms  INTEGER NOT NULL,
  moved_at_ms   INTEGER,
  generation    INTEGER NOT NULL DEFAULT 0 CHECK (generation >= 0),
  writes        INTEGER NOT NULL DEFAULT 0 CHECK (writes >= 0),
  frozen_at_ms  INTEGER
) STRICT;

CREATE TABLE catalog_history (
  vault BLOB NOT NULL REFERENCES vault(vault) ON DELETE CASCADE,
  sequence INTEGER NOT NULL CHECK(sequence>=0),
  hash BLOB NOT NULL CHECK(length(hash)=32),
  PRIMARY KEY(vault,sequence)
) STRICT, WITHOUT ROWID;

CREATE TABLE token (
  token_hash    BLOB    PRIMARY KEY CHECK (length(token_hash) = 32),
  vault         BLOB    NOT NULL REFERENCES vault (vault) ON DELETE CASCADE,
  epoch         INTEGER NOT NULL CHECK (epoch >= 0),
  kind          TEXT    NOT NULL CHECK (kind IN ('secret', 'claim', 'read')),
  label         TEXT    NOT NULL,
  created_at_ms INTEGER NOT NULL,
  CHECK ((kind = 'read') = (epoch = 0)
         AND (kind <> 'secret' OR epoch = 1)
         AND (kind <> 'claim' OR epoch >= 2))
) STRICT;

CREATE INDEX token_by_vault ON token (vault, created_at_ms, token_hash);

-- The prune of abandoned read-only restore tokens by age.
CREATE INDEX token_read_by_time ON token (created_at_ms) WHERE kind = 'read';

-- What a takeover leaves of a token it revoked: the hash, so the old phone
-- still hears "moved". Never the token.
CREATE TABLE revoked_token (
  token_hash    BLOB    PRIMARY KEY CHECK (length(token_hash) = 32),
  vault         BLOB    NOT NULL REFERENCES vault (vault) ON DELETE CASCADE,
  epoch         INTEGER NOT NULL CHECK (epoch >= 0),
  revoked_at_ms INTEGER NOT NULL
) STRICT;

CREATE INDEX revoked_token_by_vault ON revoked_token (vault, revoked_at_ms, token_hash);

-- The prune by age.
CREATE INDEX revoked_token_by_time ON revoked_token (revoked_at_ms);

-- The trim at a claim keeps the highest epochs first, so a writer's tombstone
-- (epoch 1 or more) outlives any number of read grants' (epoch 0).
CREATE INDEX revoked_token_by_keep ON revoked_token (vault, epoch DESC, revoked_at_ms DESC, token_hash DESC);

-- The last claim a vault accepted, signed, so every MOVED can carry it.
CREATE TABLE claim (
  vault         BLOB    PRIMARY KEY REFERENCES vault (vault) ON DELETE CASCADE,
  epoch         INTEGER NOT NULL CHECK (epoch >= 2),
  head_seen     BLOB    CHECK (head_seen IS NULL OR length(head_seen) = 32),
  nonce         BLOB    NOT NULL CHECK (length(nonce) = 40),
  token_hash    BLOB    NOT NULL CHECK (length(token_hash) = 32),
  signature     BLOB    NOT NULL CHECK (length(signature) = 64),
  claimed_at_ms INTEGER NOT NULL
) STRICT;

-- Provenance of every accepted pair/claim/read grant so an exact retry after
-- a dropped reply can answer with the token's current status.
CREATE TABLE grant_receipt (
  vault         BLOB    NOT NULL REFERENCES vault (vault) ON DELETE CASCADE,
  request_sig   BLOB    NOT NULL CHECK (length(request_sig) = 64),
  token_hash    BLOB    NOT NULL CHECK (length(token_hash) = 32),
  kind          TEXT    NOT NULL CHECK (kind IN ('secret', 'claim', 'read')),
  epoch         INTEGER NOT NULL CHECK (epoch >= 0),
  created_at_ms INTEGER NOT NULL,
  PRIMARY KEY (vault, request_sig)
) STRICT, WITHOUT ROWID;

CREATE INDEX grant_receipt_by_time ON grant_receipt (created_at_ms);

-- A nonce is stateless (R2): POST nonce writes nothing, and a row exists only
-- for a nonce a request with a valid signature spent. It names no vault.
CREATE TABLE nonce_spent (
  nonce         BLOB    PRIMARY KEY CHECK (length(nonce) = 16),
  issued_at_ms  INTEGER NOT NULL
) STRICT;

CREATE INDEX nonce_spent_by_time ON nonce_spent (issued_at_ms);

CREATE TABLE pairing_secret (
  secret_hash   BLOB    PRIMARY KEY CHECK (length(secret_hash) = 32),
  created_at_ms INTEGER NOT NULL,
  expires_at_ms INTEGER NOT NULL,
  used_at_ms    INTEGER,
  used_by       BLOB    CHECK (used_by IS NULL OR length(used_by) = 32),
  CHECK ((used_at_ms IS NULL) = (used_by IS NULL))
) STRICT;

CREATE INDEX pairing_secret_by_creation ON pairing_secret (created_at_ms, secret_hash);

-- The unspent secrets only, by expiry: "the oldest live one", "how many are
-- live" and "the expired ones" are each a seek. Order by expiry is order by
-- creation, the lifetime being fixed.
CREATE INDEX pairing_secret_unspent ON pairing_secret (expires_at_ms, secret_hash)
  WHERE used_at_ms IS NULL;

-- The spent ones, by when they were spent, for the prune.
CREATE INDEX pairing_secret_spent ON pairing_secret (used_at_ms)
  WHERE used_at_ms IS NOT NULL;

CREATE TABLE object (
  vault            BLOB    NOT NULL REFERENCES vault (vault) ON DELETE CASCADE,
  name             BLOB    NOT NULL CHECK (length(name) = 32),
  digest           BLOB    NOT NULL CHECK (length(digest) = 32),
  size             INTEGER NOT NULL CHECK (size >= 0),
  pack_id          BLOB    NOT NULL CHECK (length(pack_id) = 16),
  pack_pos         INTEGER NOT NULL CHECK (pack_pos >= 0),
  created_at_ms     INTEGER NOT NULL,
  held_at_ms       INTEGER,
  purge_after_ms   INTEGER,
  damaged_at_ms    INTEGER,
  PRIMARY KEY (vault, name),
  CHECK ((held_at_ms IS NULL) = (purge_after_ms IS NULL))
) STRICT, WITHOUT ROWID;

CREATE INDEX object_by_purge ON object (purge_after_ms, vault, name)
  WHERE purge_after_ms IS NOT NULL;

-- The held objects of a vault, by name: `held`, undo, unfreeze, purge-now.
CREATE INDEX object_held ON object (vault, name) WHERE held_at_ms IS NOT NULL;

-- Every object in physical packfile order: scrub and compaction walk each
-- packfile sequentially without table scans or temporary sorts.
CREATE INDEX object_by_pack ON object (vault, pack_id, pack_pos);

-- One row per signed head ever accepted that is still kept: a copy of the
-- record, and the hold of its manifest when that is held.
CREATE TABLE snapshot (
  vault            BLOB    NOT NULL REFERENCES vault (vault) ON DELETE CASCADE,
  name             BLOB    NOT NULL CHECK (length(name) = 32),
  taken_at_ms      INTEGER NOT NULL,
  registered_at_ms INTEGER NOT NULL,
  epoch            INTEGER NOT NULL,
  generation       INTEGER NOT NULL,
  writes           INTEGER NOT NULL,
  prev             BLOB    CHECK (prev IS NULL OR length(prev) = 32),
  signature        BLOB    NOT NULL CHECK (length(signature) = 64),
  held_at_ms       INTEGER,
  purge_after_ms   INTEGER,
  PRIMARY KEY (vault, name),
  FOREIGN KEY (vault, name) REFERENCES object (vault, name),
  CHECK ((held_at_ms IS NULL) = (purge_after_ms IS NULL))
) STRICT, WITHOUT ROWID;

-- The held snapshots of a vault.
CREATE INDEX snapshot_held ON snapshot (vault, name) WHERE held_at_ms IS NOT NULL;

-- The head points at its snapshot; signed fields live in snapshot alone.
CREATE TABLE head (
  vault         BLOB    PRIMARY KEY REFERENCES vault (vault) ON DELETE CASCADE,
  name          BLOB    NOT NULL CHECK (length(name) = 32),
  set_at_ms     INTEGER NOT NULL,
  FOREIGN KEY (vault, name) REFERENCES snapshot (vault, name)
) STRICT;

-- One opaque signed Pkarr discovery packet per vault, re-announced hourly by
-- the gateway without holding any signing or decryption key.
CREATE TABLE discovery_packet (
  vault         BLOB    PRIMARY KEY REFERENCES vault (vault) ON DELETE CASCADE,
  slot          INTEGER NOT NULL CHECK (slot = 0),
  packet        BLOB    NOT NULL CHECK (length(packet) <= 1000),
  updated_ms    INTEGER NOT NULL
) STRICT;
