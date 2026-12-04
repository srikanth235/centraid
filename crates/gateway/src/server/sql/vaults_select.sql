SELECT vault, writer_epoch, paired_at_ms, moved_at_ms, generation, writes, frozen_at_ms, catalog_id, catalog_sequence, catalog_hash
FROM vault WHERE vault > ?1 ORDER BY vault LIMIT ?2
