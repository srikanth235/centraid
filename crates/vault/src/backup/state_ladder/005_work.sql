CREATE TABLE library_retry (
    asset TEXT PRIMARY KEY,
    reason TEXT NOT NULL,
    attempts INTEGER NOT NULL,
    due_ms INTEGER NOT NULL
) STRICT, WITHOUT ROWID;
CREATE INDEX retry_due ON library_retry(due_ms, asset);

CREATE TABLE walk (
    gateway_id TEXT NOT NULL REFERENCES gateway(gateway_id) ON DELETE CASCADE,
    purpose TEXT NOT NULL,
    target BLOB NOT NULL,
    after_name BLOB,
    enumerated INTEGER NOT NULL DEFAULT 0,
    listed INTEGER NOT NULL DEFAULT 0,
    deleted INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY(gateway_id,purpose)
) STRICT, WITHOUT ROWID;
CREATE TABLE walk_object (
    gateway_id TEXT NOT NULL, purpose TEXT NOT NULL, name BLOB NOT NULL,
    ref BLOB NOT NULL, kind INTEGER NOT NULL, pending INTEGER NOT NULL, ordinal INTEGER NOT NULL,
    PRIMARY KEY(gateway_id,purpose,name),
    UNIQUE(gateway_id,purpose,ordinal),
    FOREIGN KEY(gateway_id,purpose) REFERENCES walk(gateway_id,purpose) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;
CREATE INDEX walk_pending ON walk_object(gateway_id,purpose,name) WHERE pending=1;
CREATE TABLE collect_candidate (
    gateway_id TEXT NOT NULL, purpose TEXT NOT NULL DEFAULT 'collect', name BLOB NOT NULL,
    PRIMARY KEY(gateway_id,purpose,name),
    FOREIGN KEY(gateway_id,purpose) REFERENCES walk(gateway_id,purpose) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;

CREATE TRIGGER coverage_retry_added AFTER INSERT ON library_retry
BEGIN UPDATE device SET coverage_revision=coverage_revision+1 WHERE id=1; END;
CREATE TRIGGER coverage_retry_removed AFTER DELETE ON library_retry
BEGIN UPDATE device SET coverage_revision=coverage_revision+1 WHERE id=1; END;
