INSERT INTO head (vault, name, set_at_ms)
VALUES (?1, ?2, ?3)
ON CONFLICT (vault) DO UPDATE SET
  name = excluded.name,
  set_at_ms = excluded.set_at_ms
