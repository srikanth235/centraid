SELECT vault, request_sig, token_hash, kind, epoch, created_at_ms
FROM grant_receipt
WHERE vault = ?1 AND request_sig = ?2
