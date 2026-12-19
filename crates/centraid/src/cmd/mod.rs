//! `doctor` checks a named data directory. Operator diagnostics go to stderr and JSON to stdout.

pub mod doctor;

use std::path::{Path, PathBuf};

pub fn vault_dir_in(data_dir: &Path) -> PathBuf {
    data_dir.join("vault")
}

pub fn sole_vault_file(data_dir: &Path) -> Result<PathBuf, String> {
    let root = vault_dir_in(data_dir);
    let entries = std::fs::read_dir(&root)
        .map_err(|error| format!("cannot list {}: {error}", root.display()))?;
    let mut found = None;
    let mut count = 0_usize;
    for entry in entries {
        let path = entry
            .map_err(|error| format!("cannot list {}: {error}", root.display()))?
            .path();
        let inspect = |error| format!("cannot inspect {}: {error}", path.display());
        if !path.metadata().map_err(inspect)?.is_dir() {
            continue;
        }
        let candidate = path.join("vault.db");
        match candidate.metadata() {
            Ok(meta) if meta.is_file() => {
                found = Some(candidate);
                count += 1;
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(inspect(error)),
        }
    }
    if count > 1 {
        return Err(format!(
            "{} holds {count} vaults — point --data-dir at a directory holding one",
            root.display()
        ));
    }
    found.ok_or_else(|| format!("no vault under {}", root.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_data_directory_layout_is_stated_once() {
        let root = Path::new("/srv/centraid");
        assert_eq!(vault_dir_in(root), Path::new("/srv/centraid/vault"));
    }

    #[test]
    fn a_data_directory_with_two_vaults_is_refused_rather_than_guessed_at() {
        let dir = tempfile::tempdir().unwrap();
        assert!(sole_vault_file(dir.path()).is_err());
        for id in ["v1", "v2"] {
            let vault = vault_dir_in(dir.path()).join(id);
            std::fs::create_dir_all(&vault).unwrap();
            std::fs::write(vault.join("vault.db"), b"").unwrap();
        }
        let error = sole_vault_file(dir.path()).unwrap_err();
        assert!(error.contains("holds 2 vaults"), "{error}");
        std::fs::remove_dir_all(vault_dir_in(dir.path()).join("v2")).unwrap();
        #[cfg(unix)]
        {
            let broken = vault_dir_in(dir.path()).join("broken");
            std::os::unix::fs::symlink(&broken, &broken).unwrap();
            assert!(sole_vault_file(dir.path()).is_err());
            std::fs::remove_file(broken).unwrap();
        }
        assert!(
            sole_vault_file(dir.path())
                .unwrap()
                .ends_with("v1/vault.db")
        );
    }
}
