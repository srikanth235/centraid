SELECT name, digest, size, created_at_ms, held_at_ms, purge_after_ms, damaged_at_ms
FROM object INDEXED BY object_held
WHERE vault = ?1 AND name > ?2 AND held_at_ms IS NOT NULL
ORDER BY name
LIMIT ?3
