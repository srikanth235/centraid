ALTER TABLE gateway ADD COLUMN sampled_ms INTEGER NOT NULL DEFAULT 0;
ALTER TABLE device ADD COLUMN pruned_ms INTEGER NOT NULL DEFAULT 0;
ALTER TABLE device ADD COLUMN media_generation INTEGER NOT NULL DEFAULT 0;
ALTER TABLE device ADD COLUMN listed_generation INTEGER NOT NULL DEFAULT -1;
ALTER TABLE device ADD COLUMN library_cursor TEXT NOT NULL DEFAULT '';
CREATE INDEX local_bytes_by_ref ON local_bytes(ref, hash) WHERE source = 'os';
ALTER TABLE device ADD COLUMN coverage_revision INTEGER NOT NULL DEFAULT 0;
CREATE TABLE changed_content (
    hash BLOB PRIMARY KEY CHECK (length(hash)=32),
    generation INTEGER NOT NULL
) STRICT, WITHOUT ROWID;
CREATE TABLE pending_content (
    hash BLOB PRIMARY KEY CHECK (length(hash) = 32),
    class INTEGER NOT NULL CHECK (class IN (2,3)),
    size INTEGER NOT NULL,
    media_type TEXT NOT NULL,
    video INTEGER NOT NULL,
    prepare INTEGER NOT NULL
) STRICT, WITHOUT ROWID;
CREATE INDEX content_to_prepare ON pending_content(class, video, hash) WHERE prepare=1;
ALTER TABLE media_receipt RENAME TO previous_receipt;
CREATE TABLE media_receipt (
    gateway_id TEXT NOT NULL REFERENCES gateway(gateway_id) ON DELETE CASCADE,
    hash BLOB NOT NULL CHECK (length(hash) = 32),
    class INTEGER NOT NULL CHECK (class IN (2, 3)),
    PRIMARY KEY (gateway_id, hash, class)
) STRICT, WITHOUT ROWID;
INSERT INTO media_receipt SELECT m.gateway_id,m.hash,m.class FROM previous_receipt m
    JOIN gateway g ON g.gateway_id=m.gateway_id AND g.conf=m.root;
DROP TABLE previous_receipt;
CREATE TRIGGER clear_receipts AFTER UPDATE OF conf ON gateway WHEN NEW.conf IS NULL
BEGIN DELETE FROM media_receipt WHERE gateway_id=NEW.gateway_id; END;
CREATE TRIGGER coverage_local_bytes_insert AFTER INSERT ON local_bytes
BEGIN UPDATE device SET coverage_revision=coverage_revision+1 WHERE id=1; END;
CREATE TRIGGER coverage_local_bytes_delete AFTER DELETE ON local_bytes
BEGIN UPDATE device SET coverage_revision=coverage_revision+1 WHERE id=1; END;
CREATE TRIGGER coverage_media_receipt_insert AFTER INSERT ON media_receipt
BEGIN UPDATE device SET coverage_revision=coverage_revision+1 WHERE id=1; END;
CREATE TRIGGER coverage_media_receipt_delete AFTER DELETE ON media_receipt
BEGIN UPDATE device SET coverage_revision=coverage_revision+1 WHERE id=1; END;
