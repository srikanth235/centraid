//! THE DEBUG-ONLY ADOPT FAILURE (`.claude/skills/backup/harness.md`). A restore that claimed the
//! vault on the gateway and then could not install it on this phone's own disk draws
//! `RestoreUnfinished`; nothing a gateway does makes the phone's disk fail. A debug build fails
//! the install when the member's shelf holds a file of this name, so the claim lands for real and
//! only the phone's own half is refused. A release build looks at nothing: `fails` there is
//! `false`, and `crates/xtask/src/dev_paths.rs` fails the gate if the name is found in a release
//! output or read outside a `debug_assertions` function.

use std::path::Path;

#[cfg(debug_assertions)]
#[must_use]
pub fn fails(vault_file: &Path) -> bool {
    vault_file
        .parent()
        .and_then(Path::parent)
        .is_some_and(|shelf| shelf.join("centraid-dev-restore-adopt-fail").is_file())
}

#[cfg(not(debug_assertions))]
#[must_use]
pub const fn fails(_vault_file: &Path) -> bool {
    false
}
