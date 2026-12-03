use super::{Name, Plane, Store};
use centraid_vault::backup::store::NameCheck;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

fn base(plane: &Plane, id: &str) -> PathBuf {
    plane
        .vault_file
        .with_extension("check-progress")
        .join(blake3::hash(id.as_bytes()).to_hex().as_str())
}

pub(in crate::phone) fn clear(plane: &Plane, id: &str) {
    let _ = fs::remove_dir_all(base(plane, id));
}

pub(in crate::phone) struct Reads {
    dir: PathBuf,
    remaining: AtomicU64,
}

impl Reads {
    pub(super) fn resume(
        plane: &Plane,
        store: &dyn Store,
        head: &Name,
        spare: u64,
    ) -> Option<Self> {
        let dir = base(plane, store.gateway_id()).join(head.to_hex());
        if !dir.is_dir() {
            clear(plane, store.gateway_id());
        }
        fs::create_dir_all(&dir).ok()?;
        Some(Self {
            dir,
            remaining: AtomicU64::new(spare),
        })
    }

    pub(in crate::phone) fn read(&self, store: &dyn Store, name: &Name) -> Option<Vec<u8>> {
        let mut bytes = fs::read(self.dir.join(name.to_hex())).ok()?;
        let end = bytes.len().checked_sub(32)?;
        if blake3::hash(&bytes[..end]).as_bytes() != &bytes[end..] {
            return None;
        }
        // A catalog entry can outlive the bytes on disk. Reuse a download only
        // after the gateway has read and checked its copy again.
        if store.check_name(name).ok()? != NameCheck::Intact {
            return None;
        }
        bytes.truncate(end);
        Some(bytes)
    }

    pub(in crate::phone) fn keep(&self, name: &Name, bytes: &[u8]) {
        let cost = bytes.len() as u64 + 4096;
        if self
            .remaining
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                n.checked_sub(cost)
            })
            .is_err()
        {
            return;
        }
        let mut sealed = bytes.to_vec();
        sealed.extend_from_slice(blake3::hash(bytes).as_bytes());
        let tmp = self.dir.join("incoming");
        if fs::write(&tmp, sealed).is_ok() {
            let _ = fs::rename(tmp, self.dir.join(name.to_hex()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use centraid_media::sealed::{self, Class};
    use centraid_vault::backup::store::{MemoryStore, Outgoing};

    #[test]
    fn interrupted_reads_follow_the_head_and_require_current_holdings() {
        let dir = tempfile::tempdir().unwrap();
        let plane = Plane::of(&dir.path().join("vault.db"));
        let store = MemoryStore::new("desk");
        let head = Name::from_bytes([1; 32]);
        let keys = centraid_vault::backup::naming::keys_from_root(&[7; 32]);
        let object = sealed::seal(&keys, Class::Originals, b"photo").unwrap();
        let name = object.name;
        store
            .bundle(&[Outgoing::of(name, object.object.clone())])
            .unwrap();
        let resume = |head| Reads::resume(&plane, &store, &head, 1 << 20).unwrap();
        resume(head).keep(&name, &object.object);
        assert_eq!(
            resume(head).read(&store, &name),
            Some(object.object.clone())
        );
        assert!(
            resume(Name::from_bytes([2; 32]))
                .read(&store, &name)
                .is_none()
        );
        resume(head).keep(&name, &object.object);
        assert!(store.lose_bytes(&name));
        assert!(resume(head).read(&store, &name).is_none());
    }
}
