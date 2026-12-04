DELETE FROM catalog_history WHERE vault=?1 AND (sequence<?2 OR sequence>?3)
