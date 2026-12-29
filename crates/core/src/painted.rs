//! Copies of PDFs with their marks and form values painted into the pages, for a phone whose own
//! renderer draws neither. A copy is a cache: it is made when a page is drawn and gone at the next start.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use centraid_vault::bytes::BlobStore;

const LARGEST: u64 = 8 << 20;
const KEPT: usize = 8;
static NEXT: AtomicU64 = AtomicU64::new(0);

fn folder(staging: &Path) -> PathBuf {
    staging.parent().unwrap_or(staging).join("painted-pdfs")
}

pub(crate) fn clear(staging: &Path) {
    let _ = std::fs::remove_dir_all(folder(staging));
}

/// The painted copy of the held PDF `hash`; `None` when its own file already shows everything.
pub(crate) fn copy_of(store: &dyn BlobStore, hash: &str) -> Option<PathBuf> {
    let folder = folder(&store.staging_dir()?);
    let path = folder.join(format!("{hash}.pdf"));
    if path.is_file() {
        return Some(path);
    }
    if store.size(hash).ok()? > LARGEST {
        return None;
    }
    let copy = centraid_vault::pdf::painted(&store.get(hash).ok()?)?;
    std::fs::create_dir_all(&folder).ok()?;
    let part = folder.join(format!(
        "{hash}.{}.{}.part",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let landed = std::fs::write(&part, copy).and_then(|()| std::fs::rename(&part, &path));
    if landed.is_err() {
        let _ = std::fs::remove_file(&part);
        return None;
    }
    keep_newest(&folder);
    Some(path)
}

fn keep_newest(folder: &Path) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    let mut held: Vec<(SystemTime, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .collect();
    held.sort_by_key(|(when, _)| std::cmp::Reverse(*when));
    for (_, path) in held.into_iter().skip(KEPT) {
        let _ = std::fs::remove_file(path);
    }
}
