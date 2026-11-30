//! **#1214, S-1.** A shelf whose vault file is damaged opens as damaged, never as a phone with no
//! vault: an empty shelf is first run, and first run founds a new vault over the member's data.

use std::path::{Path, PathBuf};

use centraid_core::{Core, CoreConfig, CoreError, ShelfConfig};

fn founded(root: &Path) -> PathBuf {
    let home = root.join("a1b2c3");
    std::fs::create_dir_all(&home).expect("a home");
    let path = home.join("vault.db");
    let core = Core::open(CoreConfig::new(&path)).expect("founds");
    drop(core);
    centraid_vault::pagesource::fold_wal(&path).expect("folds");
    path
}

fn damaged(path: &Path) {
    let mut bytes = std::fs::read(path).expect("reads");
    let end = bytes.len().min(16 * 1024);
    bytes[..end].fill(0xa5);
    std::fs::write(path, &bytes).expect("damages");
}

fn is_damaged(opened: Result<centraid_core::Handle, CoreError>) -> bool {
    matches!(
        opened,
        Err(CoreError::Vault(centraid_vault::VaultError::Damaged { .. }))
    )
}

#[test]
fn a_shelf_holding_a_damaged_vault_opens_as_damaged_and_leaves_the_file_as_it_was() {
    let root = tempfile::tempdir().expect("a directory");
    let path = founded(root.path());
    assert!(
        Core::open(CoreConfig::fronting(ShelfConfig::new(root.path()))).is_ok(),
        "a healthy shelf opens"
    );
    damaged(&path);
    let before = std::fs::read(&path).expect("reads");
    assert!(
        is_damaged(Core::open(CoreConfig::fronting(ShelfConfig::new(
            root.path()
        )))),
        "a damaged vault is never an empty shelf"
    );
    assert_eq!(std::fs::read(&path).expect("reads"), before, "untouched");
    assert!(
        Core::open(CoreConfig::fronting(ShelfConfig::new(root.path())).without_vault()).is_ok(),
        "the restore's handle still opens"
    );
    assert_eq!(std::fs::read(&path).expect("reads"), before, "untouched");
}
