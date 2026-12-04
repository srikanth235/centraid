INSERT INTO vault (vault, writer_epoch, paired_at_ms, moved_at_ms, generation, writes, frozen_at_ms, catalog_id, catalog_sequence, catalog_hash)
VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
ON CONFLICT (vault) DO UPDATE SET
  writer_epoch = excluded.writer_epoch,
  paired_at_ms = excluded.paired_at_ms,
  moved_at_ms = excluded.moved_at_ms,
  generation = excluded.generation,
  writes = excluded.writes,
  frozen_at_ms = excluded.frozen_at_ms,
  catalog_id=excluded.catalog_id,
  catalog_sequence=excluded.catalog_sequence,
  catalog_hash=excluded.catalog_hash
