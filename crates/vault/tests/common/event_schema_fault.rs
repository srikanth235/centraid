//! Typed schema-fault fixture for tests that need one registered event read to fail.

use std::path::Path;

/// Hides only the event table until [`Self::restore`] or drop.
pub struct HiddenEventTable {
    connection: rusqlite::Connection,
    restored: bool,
}

impl HiddenEventTable {
    pub fn hide(path: impl AsRef<Path>) -> rusqlite::Result<Self> {
        let connection = rusqlite::Connection::open(path)?;
        connection.execute_batch("ALTER TABLE event RENAME TO event_retry_hidden")?;
        Ok(Self {
            connection,
            restored: false,
        })
    }

    pub fn restore(mut self) -> rusqlite::Result<()> {
        self.restore_table()?;
        self.restored = true;
        Ok(())
    }

    fn restore_table(&self) -> rusqlite::Result<()> {
        self.connection
            .execute_batch("ALTER TABLE event_retry_hidden RENAME TO event")
    }
}

impl Drop for HiddenEventTable {
    fn drop(&mut self) {
        if !self.restored {
            let _ = self.restore_table();
        }
    }
}
