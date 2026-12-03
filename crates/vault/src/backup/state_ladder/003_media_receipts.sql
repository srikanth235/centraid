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
