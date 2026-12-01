SELECT vault, slot, packet, updated_ms
FROM discovery_packet
WHERE vault = ?1
