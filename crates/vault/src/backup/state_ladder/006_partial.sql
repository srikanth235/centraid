CREATE TABLE partial_receipt (
    gateway_id TEXT NOT NULL REFERENCES gateway(gateway_id) ON DELETE CASCADE,
    hash BLOB NOT NULL CHECK(length(hash)=32),
    class INTEGER NOT NULL CHECK(class IN (2,3)),
    name BLOB NOT NULL CHECK(length(name)=32),
    PRIMARY KEY(gateway_id,hash,class,name)
) STRICT, WITHOUT ROWID;
CREATE TRIGGER clear_partial_receipts AFTER UPDATE OF conf ON gateway WHEN NEW.conf IS NULL
BEGIN DELETE FROM partial_receipt WHERE gateway_id=NEW.gateway_id; END;
