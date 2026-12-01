CREATE TABLE discovery_removal (
  slot INTEGER PRIMARY KEY CHECK (slot BETWEEN 0 AND 7),
  gateway_id TEXT NOT NULL
) STRICT;
