INSERT INTO discovery_packet (vault, slot, packet, updated_ms)
VALUES (?1, ?2, ?3, ?4)
ON CONFLICT (vault) DO UPDATE SET
  slot = excluded.slot,
  packet = excluded.packet,
  updated_ms = excluded.updated_ms
