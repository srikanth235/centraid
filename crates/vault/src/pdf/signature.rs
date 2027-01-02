use super::{Drawing, Error, Result};
use crate::custody::{decrypt_under_locker_key, encrypt_under_locker_key};
use rusqlite::{Connection, OptionalExtension};
use zeroize::Zeroizing;

const KEY_ID: &str = "pdf-signature-v1";
const CELL: &str = "docs.signature";

#[derive(Clone, PartialEq, Eq)]
pub struct SignatureKey(Zeroizing<[u8; 32]>);

impl std::fmt::Debug for SignatureKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SignatureKey")
    }
}

pub struct SavedSignature {
    pub rev: i64,
    pub drawing: Option<Drawing>,
}

impl SignatureKey {
    #[must_use]
    pub fn derive(root: &[u8; 32]) -> Self {
        Self(Zeroizing::new(blake3::derive_key(
            "centraid/docs/pdf-signature/v1",
            root,
        )))
    }

    pub fn seal(&self, drawing: &Drawing) -> Result<String> {
        drawing.validate()?;
        let plain = Zeroizing::new(serde_json::to_string(drawing).map_err(|_| Error::Drawing)?);
        let token = encrypt_under_locker_key(&self.0[..], KEY_ID, CELL, &plain)
            .map_err(|_| Error::Signature)?;
        if token.len() > 524_288 {
            return Err(Error::Large);
        }
        Ok(token)
    }

    fn open(&self, token: &str) -> Result<Drawing> {
        let plain = Zeroizing::new(
            decrypt_under_locker_key(&self.0[..], KEY_ID, CELL, token)
                .map_err(|_| Error::Signature)?,
        );
        let drawing: Drawing = serde_json::from_str(&plain).map_err(|_| Error::Signature)?;
        drawing.validate()?;
        Ok(drawing)
    }
}

fn current(db: &Connection) -> crate::Result<(i64, Option<String>)> {
    Ok(db
        .query_row(
            "SELECT rev, sealed FROM pdf_signature WHERE id = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .unwrap_or_default())
}

impl crate::Vault {
    pub fn pdf_signature(&self, key: &SignatureKey) -> crate::Result<SavedSignature> {
        self.read(|db| {
            let (rev, token) = current(db)?;
            Ok(SavedSignature {
                rev,
                drawing: token.as_deref().map(|s| key.open(s)).transpose()?,
            })
        })
    }
}

pub(crate) fn set_signature(
    db: &Connection,
    key: &SignatureKey,
    expected_rev: i64,
    sealed: Option<&str>,
) -> crate::Result<serde_json::Value> {
    let (rev, previous) = current(db)?;
    if rev != expected_rev {
        return Err(Error::Stale.into());
    }
    if let Some(s) = sealed {
        key.open(s)?;
    }
    if sealed == previous.as_deref() {
        return Ok(serde_json::json!({"rev":rev,"changed":false}));
    }
    let rev = rev.checked_add(1).ok_or(Error::Large)?;
    db.execute(
        "INSERT INTO pdf_signature(id, rev, sealed) VALUES (1, ?1, ?2)
        ON CONFLICT(id) DO UPDATE SET rev = excluded.rev, sealed = excluded.sealed",
        rusqlite::params![rev, sealed],
    )?;
    Ok(
        serde_json::json!({"rev":rev,"changed":true,"replaced":{"expected_rev":rev,"sealed":previous}}),
    )
}
