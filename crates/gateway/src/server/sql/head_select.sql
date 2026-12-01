SELECT h.name, s.prev, s.taken_at_ms, s.epoch, s.generation, s.writes, h.set_at_ms, s.signature
FROM head h
JOIN snapshot s ON s.vault = h.vault AND s.name = h.name
WHERE h.vault = ?1
