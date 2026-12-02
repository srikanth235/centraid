INSERT INTO claim (vault, epoch, head_seen, nonce, token_hash, signature, claimed_at_ms)
VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
ON CONFLICT (vault) DO UPDATE SET
  epoch = excluded.epoch,
  head_seen = excluded.head_seen,
  nonce = excluded.nonce,
  token_hash = excluded.token_hash,
  signature = excluded.signature,
  claimed_at_ms = excluded.claimed_at_ms
