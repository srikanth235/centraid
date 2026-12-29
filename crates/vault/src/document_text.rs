//! Local text extraction only visits files already admitted as documents.
//! The derivative itself is the completion marker, shared by duplicate imports.

use crate::bytes::Located;
use crate::{Result, Vault, blob};

const ROWS: i64 = 192;
const FILES: usize = 8;
const MAX_TEXT_BYTES: usize = 1 << 20;

#[derive(Default)]
pub struct DocumentTextPage {
    pub files: Vec<DocumentTextFile>,
    pub next_before_row: i64,
}

pub struct DocumentTextFile {
    pub hash: String,
    pub path: std::path::PathBuf,
    pub pdf: bool,
}

fn is_pdf(media_type: &str) -> Option<bool> {
    match blob::base_media_type(media_type).as_str() {
        "application/pdf" => Some(true),
        "image/jpeg" | "image/png" | "image/webp" | "image/heic" | "image/heif" | "image/avif"
        | "image/tiff" | "image/bmp" => Some(false),
        _ => None,
    }
}

impl Vault {
    /// Read at most one bounded window even if the whole library is already indexed.
    ///
    /// # Errors
    /// Returns a database error if the vault cannot enumerate its documents.
    pub fn documents_without_text(&self, before_row: i64) -> Result<DocumentTextPage> {
        let Some(store) = self.blobs() else {
            return Ok(DocumentTextPage::default());
        };
        self.read(|db| {
            let mut page = DocumentTextPage::default();
            let mut query = db.prepare_cached(
                "SELECT d.rowid, d.blob, d.media_type, e.deleted_at IS NULL
                        AND NOT EXISTS (SELECT 1 FROM derivative t WHERE t.blob=d.blob AND t.variant='text')
                   FROM document d JOIN entity e ON e.id=d.id
                  WHERE d.rowid < ?1 ORDER BY d.rowid DESC LIMIT ?2",
            )?;
            let upper = if before_row == 0 { i64::MAX } else { before_row };
            let mut rows = query.query(rusqlite::params![upper, ROWS])?;
            let mut visited = 0;
            while let Some(row) = rows.next()? {
                visited += 1;
                page.next_before_row = row.get(0)?;
                if !row.get::<_, bool>(3)? {
                    continue;
                }
                let Some(pdf) = is_pdf(&row.get::<_, String>(2)?) else {
                    continue;
                };
                let hash = blob::encode_hash(&row.get::<_, Vec<u8>>(1)?);
                if page.files.iter().any(|file| file.hash == hash) || blob::is_sealed(db, &hash)? {
                    continue;
                }
                if let Ok(Located::Store(path)) = store.locate(&hash) {
                    page.files.push(DocumentTextFile { hash, path, pdf });
                    if page.files.len() == FILES {
                        return Ok(page);
                    }
                }
            }
            if visited < ROWS {
                page.next_before_row = 0;
            }
            Ok(page)
        })
    }

    /// A result may arrive after a trash, replacement, or another text writer.
    /// Recheck under the same transaction and never edit the document itself.
    ///
    /// # Errors
    /// Returns a database error if the vault cannot store or index the derivative.
    pub fn accept_document_text(&self, hash: &str, text: &str) -> Result<Vec<String>> {
        let Some(bytes) = blob::decode_hash(hash) else {
            return Ok(Vec::new());
        };
        if text.len() > MAX_TEXT_BYTES || text.contains('\0') {
            return Ok(Vec::new());
        }
        let now = self.clock().now_text();
        let commit = self.commit(|tx| {
            tx.set_producer("derivative.write");
            let db = tx.connection();
            if blob::is_sealed(db, hash)?
                || db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM derivative WHERE blob=?1 AND variant='text')",
                    [bytes.as_slice()],
                    |row| row.get::<_, bool>(0),
                )?
            {
                return Ok(());
            }
            let mut owners = db.prepare_cached(
                "SELECT d.id, d.media_type FROM document d JOIN entity e ON d.id=e.id
                  WHERE d.blob=?1 AND e.deleted_at IS NULL",
            )?;
            let mut rows = owners.query([bytes.as_slice()])?;
            let mut ids = Vec::new();
            while let Some(row) = rows.next()? {
                if is_pdf(&row.get::<_, String>(1)?).is_some() {
                    ids.push(crate::id::get_id(row, 0)?);
                }
            }
            if !ids.is_empty() {
                blob::write_derivative(db, &now, hash, "text", None, Some(text))?;
                for owner in ids {
                    tx.mark_for_index(&owner);
                }
            }
            Ok(())
        })?;
        Ok(commit.tables)
    }
}
