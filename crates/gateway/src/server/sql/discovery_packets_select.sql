SELECT vault, slot, packet, updated_ms
FROM discovery_packet
WHERE vault > ?1
ORDER BY vault
LIMIT ?2
