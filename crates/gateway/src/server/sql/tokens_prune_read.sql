SELECT token_hash, vault FROM token WHERE kind = 'read' AND created_at_ms <= ?1
