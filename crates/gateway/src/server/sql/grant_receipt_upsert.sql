INSERT INTO grant_receipt (vault, request_sig, token_hash, kind, epoch, created_at_ms)
VALUES (?1, ?2, ?3, ?4, ?5, ?6)
ON CONFLICT (vault, request_sig) DO NOTHING
