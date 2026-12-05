-- This fixture must stay outside LADDER: migration tests append it to prove transaction rollback.
CREATE TABLE drill_upgrade_scratch (
  id    TEXT PRIMARY KEY,
  label TEXT NOT NULL
) STRICT;

INSERT INTO drill_upgrade_scratch (id, label) VALUES ('half', 'the upgrade got this far');

INSERT INTO drill_upgrade_scratch (id, label) VALUES ('boom', NULL);
