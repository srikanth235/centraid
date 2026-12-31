use rusqlite::params;

use crate::{CommitResult, Result, Vault, id::parse_id_bytes};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct CreationPlace {
    pub lat_e2: i32,
    pub lon_e2: i32,
}

impl Vault {
    /// # Errors
    /// Returns the vault error when the item ID or the write is invalid.
    pub fn set_creation_place(
        &self,
        id: &str,
        place: Option<CreationPlace>,
    ) -> Result<CommitResult<bool>> {
        let id = parse_id_bytes(id)?;
        let now = self.clock().now_ms();
        self.commit(|tx| {
            tx.set_producer("creation_place");
            let changed = if let Some(place) = place {
                tx.connection().execute(
                    "INSERT INTO creation_place (entity_id,entity_kind,lat_e2,lon_e2)
                     SELECT e.id,e.kind,?2,?3 FROM entity e
                      WHERE e.id=?1 AND e.deleted_at IS NULL
                        AND e.created_at BETWEEN ?4 AND ?5
                        AND NOT EXISTS (SELECT 1 FROM source WHERE entity_id=e.id)
                        AND CASE e.kind
                          WHEN 'note' THEN e.arrived_via IS NULL
                          WHEN 'document' THEN e.arrived_via='scan'
                          WHEN 'photo' THEN e.arrived_via IN ('camera','scan') AND EXISTS (
                            SELECT 1 FROM photo p WHERE p.id=e.id AND p.lat IS NULL AND p.place_id IS NULL)
                          WHEN 'transaction' THEN e.arrived_via IS NULL AND EXISTS (
                            SELECT 1 FROM txn t WHERE t.id=e.id AND t.entered='hand' AND t.amount_minor < 0)
                          WHEN 'workout' THEN e.arrived_via IS NULL AND EXISTS (
                            SELECT 1 FROM activity a WHERE a.id=e.id AND a.place_id IS NULL
                              AND a.starts BETWEEN e.created_at - 900000 AND e.created_at)
                          WHEN 'touch' THEN e.arrived_via IS NULL AND EXISTS (
                            SELECT 1 FROM activity a WHERE a.id=e.id AND a.place_id IS NULL AND a.starts BETWEEN ?4 AND ?5)
                          ELSE 0 END
                     ON CONFLICT(entity_id) DO NOTHING",
                    params![id.as_slice(), place.lat_e2, place.lon_e2, now.saturating_sub(60_000), now],
                )?
            } else {
                tx.connection().execute(
                    "DELETE FROM creation_place WHERE entity_id=?1
                      AND EXISTS (SELECT 1 FROM entity WHERE id=?1 AND deleted_at IS NULL)",
                    [id.as_slice()],
                )?
            };
            Ok(changed != 0)
        })
    }
}
