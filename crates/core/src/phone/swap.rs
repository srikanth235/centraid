//! Replacing the vault a phone holds with a restored one, so a crash or a refusal at any step
//! leaves the old copy or the new one, never neither.
//!
//! The old vault, its backup ledger and its search index are set aside under `.replaced`
//! names, and a journal beside the vault file says how far the swap got: `aside` (old copy
//! moved, new not in place), `placed` (new vault in place, not yet opened and verified),
//! `opened` (new vault opened and verified, only deletions left). Recovery runs before the vault
//! is opened: `aside` and `placed` put the old copy back, `opened` finishes the deletion. Every
//! step is idempotent, so a recovery killed halfway is finished by the next one.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use centraid_vault::backup::state::DeviceState;

use crate::error::{CoreError, Result};

const ASIDE: &str = ".replaced";
const JOURNAL: &str = ".swap";

/// The swaps this process is running between `begin` and the end of its recovery or `settle`.
/// A launch-time recovery must leave these alone, or it would undo a restore under its feet.
static RUNNING: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

fn running(kept: &Path) -> bool {
    RUNNING
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .contains(kept)
}

fn mark_running(kept: &Path, on: bool) {
    let mut set = RUNNING.lock().unwrap_or_else(PoisonError::into_inner);
    if on {
        set.insert(kept.to_owned());
    } else {
        set.remove(kept);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Aside,
    Placed,
    Opened,
}

impl State {
    const fn word(self) -> &'static str {
        match self {
            Self::Aside => "aside",
            Self::Placed => "placed",
            Self::Opened => "opened",
        }
    }
}

fn io(what: &str, path: &Path, error: &std::io::Error) -> CoreError {
    CoreError::Invariant {
        context: format!("{what} {}: {error}", path.display()),
    }
}

fn tagged(path: &Path, tag: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(tag);
    PathBuf::from(name)
}

fn dir_of(kept: &Path) -> &Path {
    kept.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

fn sync_dir(kept: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        let dir = dir_of(kept);
        std::fs::File::open(dir)
            .and_then(|handle| handle.sync_all())
            .map_err(|error| io("syncing", dir, &error))?;
    }
    #[cfg(not(unix))]
    let _ = kept;
    Ok(())
}

fn is_family(kept: &Path, candidate: &Path) -> bool {
    let Some(name) = candidate.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    if name.contains(ASIDE) || name.ends_with(JOURNAL) {
        return false;
    }
    let sidecar = |base: &Path| {
        base.file_name()
            .and_then(|base| base.to_str())
            .and_then(|base| name.strip_prefix(base))
            .is_some_and(|rest| matches!(rest, "" | "-wal" | "-shm" | "-journal"))
    };
    sidecar(kept)
        || sidecar(&DeviceState::path_for(kept))
        || centraid_vault::index::is_index_file(kept, candidate)
}

fn family(kept: &Path) -> Result<Vec<PathBuf>> {
    let dir = dir_of(kept);
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|error| io("listing", dir, &error))? {
        let path = entry.map_err(|error| io("listing", dir, &error))?.path();
        if is_family(kept, &path) {
            found.push(path);
        }
    }
    found.sort();
    Ok(found)
}

fn asides(kept: &Path) -> Result<Vec<PathBuf>> {
    let dir = dir_of(kept);
    let mut found = Vec::new();
    let listing = match std::fs::read_dir(dir) {
        Ok(listing) => listing,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(found),
        Err(error) => return Err(io("listing", dir, &error)),
    };
    for entry in listing {
        let path = entry.map_err(|error| io("listing", dir, &error))?.path();
        let original = path
            .to_str()
            .and_then(|text| text.strip_suffix(ASIDE))
            .map(PathBuf::from);
        if original.is_some_and(|original| is_family(kept, &original)) {
            found.push(path);
        }
    }
    found.sort();
    Ok(found)
}

fn write_journal(kept: &Path, state: State, tag: &str, names: &[String]) -> Result<()> {
    use std::io::Write as _;
    let journal = tagged(kept, JOURNAL);
    let temp = tagged(kept, ".swap.tmp");
    let mut text = String::from(state.word());
    text.push('\n');
    text.push_str(tag);
    for name in names {
        text.push('\n');
        text.push_str(name);
    }
    {
        let mut file =
            std::fs::File::create(&temp).map_err(|error| io("writing", &temp, &error))?;
        file.write_all(text.as_bytes())
            .and_then(|()| file.sync_all())
            .map_err(|error| io("writing", &temp, &error))?;
    }
    std::fs::rename(&temp, &journal).map_err(|error| io("writing", &journal, &error))?;
    sync_dir(kept)
}

fn read_journal(kept: &Path) -> Result<Option<(State, String, Vec<String>)>> {
    let journal = tagged(kept, JOURNAL);
    let text = match std::fs::read_to_string(&journal) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io("reading", &journal, &error)),
    };
    let mut lines = text.lines();
    let state = match lines.next() {
        Some("aside") => State::Aside,
        Some("placed") => State::Placed,
        Some("opened") => State::Opened,
        _ => {
            return Err(CoreError::Invariant {
                context: format!("{} names no known step", journal.display()),
            });
        }
    };
    let Some(tag) = lines.next().filter(|tag| tag.starts_with(ASIDE)) else {
        return Err(CoreError::Invariant {
            context: format!("{} names no set-aside tag", journal.display()),
        });
    };
    Ok(Some((
        state,
        tag.to_owned(),
        lines.map(str::to_owned).collect(),
    )))
}

fn remove(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(io("removing", path, &error)),
    }
}

fn restore_old(kept: &Path, tag: &str, names: &[String]) -> Result<()> {
    let dir = dir_of(kept);
    for name in names {
        let original = dir.join(name);
        let aside = tagged(&original, tag);
        if aside.exists() {
            remove(&original)?;
            std::fs::rename(&aside, &original)
                .map_err(|error| io("restoring", &original, &error))?;
        }
    }
    for path in family(kept)? {
        let listed = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| names.iter().any(|listed| listed == name));
        if !listed {
            remove(&path)?;
        }
    }
    sync_dir(kept)
}

fn delete_old(kept: &Path, tag: &str, names: &[String]) -> Result<()> {
    let dir = dir_of(kept);
    for name in names {
        remove(&tagged(&dir.join(name), tag))?;
    }
    sync_dir(kept)
}

fn clear_journal(kept: &Path) -> Result<()> {
    remove(&tagged(kept, JOURNAL))?;
    remove(&tagged(kept, ".swap.tmp"))?;
    sync_dir(kept)
}

/// Put the interrupted swap right: the old copy back, or the deletion finished. Nothing to do
/// when no swap was interrupted. A set-aside copy with no journal is put back only when no
/// vault file stands in its place, and is left untouched beside one that does.
///
/// # Errors
/// A file that could not be moved or removed. Running it again continues.
pub(crate) fn recover(kept: &Path) -> Result<()> {
    mark_running(kept, false);
    match read_journal(kept)? {
        Some((State::Opened, tag, names)) => {
            delete_old(kept, &tag, &names)?;
            clear_journal(kept)
        }
        Some((State::Aside | State::Placed, tag, names)) => {
            restore_old(kept, &tag, &names)?;
            clear_journal(kept)
        }
        None => {
            let stray = asides(kept)?;
            if stray.is_empty() || kept.exists() {
                return Ok(());
            }
            let names: Vec<String> = stray
                .iter()
                .filter_map(|path| path.to_str()?.strip_suffix(ASIDE))
                .filter_map(|path| Path::new(path).file_name()?.to_str().map(str::to_owned))
                .collect();
            restore_old(kept, ASIDE, &names)
        }
    }
}

/// A killed process forgets what it was running: the tests' way to say "the next launch".
#[cfg(test)]
pub(crate) fn forget_running(kept: &Path) {
    mark_running(kept, false);
}

/// [`recover`] for the launch: a swap this process is still running is left alone. The restored
/// copy a cut-short swap never placed goes: nothing will place it now, and it is a vault's size.
///
/// # Errors
/// As [`recover`]. The caller must then neither open, found nor clear away this vault.
pub(crate) fn recover_at_launch(kept: &Path) -> Result<()> {
    if running(kept) {
        return Ok(());
    }
    let cut_short = matches!(
        read_journal(kept)?,
        Some((State::Aside | State::Placed, _, _))
    );
    recover(kept)?;
    if cut_short {
        super::restore::discard_unplaced(kept);
    }
    Ok(())
}

/// Set the vault at `kept`, its ledger and its index aside, after putting right any swap that
/// was interrupted.
///
/// # Errors
/// A leftover copy that cannot be recovered, or a file that cannot be moved: what was moved is
/// put back first.
pub(crate) fn begin(kept: &Path) -> Result<()> {
    recover(kept)?;
    set_aside(kept).inspect_err(|_| {
        if let Err(recovery) = recover(kept) {
            tracing::error!(%recovery, "the vault could not be put back; launch will");
        }
    })
}

fn set_aside(kept: &Path) -> Result<()> {
    let moving = family(kept)?;
    let names: Vec<String> = moving
        .iter()
        .filter_map(|path| path.file_name()?.to_str().map(str::to_owned))
        .collect();
    let mut tag = ASIDE.to_owned();
    let mut n = 1_u32;
    while moving.iter().any(|path| tagged(path, &tag).exists()) {
        tag = format!("{ASIDE}.{n}");
        n += 1;
    }
    mark_running(kept, true);
    write_journal(kept, State::Aside, &tag, &names)?;
    for path in moving {
        let aside = tagged(&path, &tag);
        std::fs::rename(&path, &aside).map_err(|error| io("setting aside", &path, &error))?;
    }
    sync_dir(kept)
}

fn advance(kept: &Path, to: State) -> Result<()> {
    match read_journal(kept)? {
        Some((_, tag, names)) => write_journal(kept, to, &tag, &names),
        None => Ok(()),
    }
}

/// The restored vault stands where the old one did.
///
/// # Errors
/// The journal could not be written.
pub(crate) fn placed(kept: &Path) -> Result<()> {
    advance(kept, State::Placed)
}

/// The restored vault opened and verified: only deletions are left, and a crash now keeps it.
///
/// # Errors
/// The journal could not be written.
pub(crate) fn opened(kept: &Path) -> Result<()> {
    advance(kept, State::Opened)
}

/// Delete the old copy and the journal.
///
/// # Errors
/// A file that could not be removed; recovery finishes it.
pub(crate) fn settle(kept: &Path) -> Result<()> {
    match read_journal(kept)? {
        Some((State::Opened, ..)) => recover(kept),
        _ => {
            mark_running(kept, false);
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: [(&str, &[u8]); 6] = [
        ("vault.db", b"old vault"),
        ("vault.db-wal", b"old wal"),
        ("vault.state.db", b"old ledger"),
        ("vault.state.db-wal", b"old ledger wal"),
        ("vault.index.db", b"old index"),
        ("vault.index.db-shm", b"old index shm"),
    ];

    fn lay(dir: &Path, files: &[(&str, &[u8])]) {
        for (name, bytes) in files {
            std::fs::write(dir.join(name), bytes).expect("written");
        }
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut found: Vec<String> = std::fs::read_dir(dir)
            .expect("a directory")
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .collect();
        found.sort();
        found
    }

    fn snapshot(dir: &Path) -> Vec<(String, Vec<u8>)> {
        names(dir)
            .into_iter()
            .map(|name| {
                let bytes = std::fs::read(dir.join(&name)).expect("reads");
                (name, bytes)
            })
            .collect()
    }

    fn put_new_in_place(dir: &Path) {
        lay(
            dir,
            &[
                ("vault.db", b"new vault"),
                ("vault.state.db", b"new ledger"),
                ("vault.state.db-shm", b"new ledger shm"),
                ("vault.index.db", b"new index"),
            ],
        );
    }

    fn started() -> (tempfile::TempDir, PathBuf, Vec<(String, Vec<u8>)>) {
        let dir = tempfile::tempdir().expect("a directory");
        lay(dir.path(), &OLD);
        let kept = dir.path().join("vault.db");
        let before = snapshot(dir.path());
        (dir, kept, before)
    }

    #[test]
    fn begin_sets_the_vault_its_ledger_and_its_index_aside() {
        let (dir, kept, _) = started();
        begin(&kept).expect("begins");
        assert!(!kept.exists());
        assert!(!dir.path().join("vault.state.db").exists());
        assert!(!dir.path().join("vault.index.db-shm").exists());
        assert!(dir.path().join("vault.state.db.replaced").exists());
        assert!(dir.path().join("vault.index.db-shm.replaced").exists());
    }

    #[test]
    fn a_kill_after_the_set_aside_puts_the_old_copy_back_at_launch() {
        let (dir, kept, before) = started();
        begin(&kept).expect("begins");
        recover(&kept).expect("recovers");
        assert_eq!(snapshot(dir.path()), before);
    }

    #[test]
    fn the_launch_after_a_kill_keeps_no_restored_copy_that_was_never_placed() {
        let (dir, kept, before) = started();
        lay(
            dir.path(),
            &[
                ("vault.db.restoring", b"restored vault"),
                ("vault.db.state.db", b"its ledger"),
            ],
        );
        begin(&kept).expect("begins");
        assert!(dir.path().join("vault.db.restoring").exists());
        forget_running(&kept);
        recover_at_launch(&kept).expect("recovers");
        assert_eq!(snapshot(dir.path()), before);
    }

    #[test]
    fn a_kill_after_the_new_vault_is_placed_puts_the_old_copy_back() {
        let (dir, kept, before) = started();
        begin(&kept).expect("begins");
        put_new_in_place(dir.path());
        placed(&kept).expect("placed");
        recover(&kept).expect("recovers");
        assert_eq!(snapshot(dir.path()), before);
    }

    #[test]
    fn a_kill_after_the_new_vault_opened_finishes_the_deletion_and_keeps_the_new_one() {
        let (dir, kept, _) = started();
        begin(&kept).expect("begins");
        put_new_in_place(dir.path());
        placed(&kept).expect("placed");
        opened(&kept).expect("opened");
        recover(&kept).expect("recovers");
        assert_eq!(
            names(dir.path()),
            [
                "vault.db",
                "vault.index.db",
                "vault.state.db",
                "vault.state.db-shm"
            ]
        );
        assert_eq!(std::fs::read(&kept).expect("reads"), b"new vault");
    }

    #[test]
    fn settling_deletes_the_old_copy_and_the_journal() {
        let (dir, kept, _) = started();
        begin(&kept).expect("begins");
        put_new_in_place(dir.path());
        placed(&kept).expect("placed");
        opened(&kept).expect("opened");
        settle(&kept).expect("settles");
        assert_eq!(
            names(dir.path()),
            [
                "vault.db",
                "vault.index.db",
                "vault.state.db",
                "vault.state.db-shm"
            ]
        );
    }

    #[test]
    fn recovery_killed_halfway_and_run_again_gives_the_same_result() {
        for state in ["aside", "placed"] {
            let (dir, kept, before) = started();
            begin(&kept).expect("begins");
            if state == "placed" {
                put_new_in_place(dir.path());
                placed(&kept).expect("placed");
            }
            std::fs::remove_file(dir.path().join("vault.db")).ok();
            std::fs::rename(
                dir.path().join("vault.db.replaced"),
                dir.path().join("vault.db"),
            )
            .expect("one file was put back before the kill");
            recover(&kept).expect("recovers");
            assert_eq!(snapshot(dir.path()), before, "{state}");
            recover(&kept).expect("recovers twice");
            assert_eq!(snapshot(dir.path()), before, "{state}, again");
        }
    }

    #[test]
    fn finishing_killed_halfway_and_run_again_keeps_the_new_vault() {
        let (dir, kept, _) = started();
        begin(&kept).expect("begins");
        put_new_in_place(dir.path());
        placed(&kept).expect("placed");
        opened(&kept).expect("opened");
        std::fs::remove_file(dir.path().join("vault.db.replaced")).expect("one deletion done");
        recover(&kept).expect("recovers");
        recover(&kept).expect("recovers twice");
        assert_eq!(std::fs::read(&kept).expect("reads"), b"new vault");
        assert!(
            names(dir.path())
                .iter()
                .all(|name| !name.contains("replaced"))
        );
    }

    #[test]
    fn a_leftover_old_copy_is_recovered_before_a_new_set_aside_never_deleted() {
        let (dir, kept, before) = started();
        begin(&kept).expect("begins");
        begin(&kept).expect("a second begin recovers the first");
        recover(&kept).expect("recovers");
        assert_eq!(snapshot(dir.path()), before);
    }

    #[test]
    fn nothing_to_recover_changes_nothing() {
        let (dir, kept, before) = started();
        recover(&kept).expect("recovers");
        opened(&kept).expect("no journal, no mark");
        settle(&kept).expect("no journal, nothing to delete");
        assert_eq!(snapshot(dir.path()), before);
    }

    #[test]
    fn a_launch_leaves_a_swap_this_process_is_running_alone() {
        let (dir, kept, before) = started();
        begin(&kept).expect("begins");
        let aside = snapshot(dir.path());
        recover_at_launch(&kept).expect("leaves it");
        assert_eq!(snapshot(dir.path()), aside, "between begin and placed");
        put_new_in_place(dir.path());
        placed(&kept).expect("placed");
        let placed_files = snapshot(dir.path());
        recover_at_launch(&kept).expect("leaves it");
        assert_eq!(
            snapshot(dir.path()),
            placed_files,
            "between placed and opened"
        );
        opened(&kept).expect("opened");
        let opened_files = snapshot(dir.path());
        recover_at_launch(&kept).expect("leaves it");
        assert_eq!(snapshot(dir.path()), opened_files, "after opened");
        settle(&kept).expect("settles");
        assert_eq!(std::fs::read(&kept).expect("reads"), b"new vault");

        let (dir, kept, before_again) = started();
        assert_eq!(before, before_again);
        begin(&kept).expect("begins");
        recover(&kept).expect("the restore itself puts it back");
        recover_at_launch(&kept).expect("nothing left to leave alone");
        assert_eq!(snapshot(dir.path()), before);
    }

    #[test]
    fn a_copy_set_aside_with_no_journal_beside_a_vault_is_left_alone_and_never_overwritten() {
        let dir = tempfile::tempdir().expect("a directory");
        lay(
            dir.path(),
            &[
                ("vault.db", b"vault"),
                ("vault.db.replaced", b"someone's older copy"),
            ],
        );
        let kept = dir.path().join("vault.db");
        recover(&kept).expect("the app still opens");
        recover_at_launch(&kept).expect("the app still opens");
        assert_eq!(
            std::fs::read(dir.path().join("vault.db.replaced")).expect("reads"),
            b"someone's older copy"
        );
        begin(&kept).expect("a restore is not refused");
        assert_eq!(
            std::fs::read(dir.path().join("vault.db.replaced")).expect("reads"),
            b"someone's older copy"
        );
        put_new_in_place(dir.path());
        placed(&kept).expect("placed");
        opened(&kept).expect("opened");
        settle(&kept).expect("settles");
        assert_eq!(
            std::fs::read(dir.path().join("vault.db.replaced")).expect("reads"),
            b"someone's older copy"
        );
        assert_eq!(std::fs::read(&kept).expect("reads"), b"new vault");

        let dir = tempfile::tempdir().expect("a directory");
        lay(
            dir.path(),
            &[
                ("vault.db", b"vault"),
                ("vault.db.replaced", b"someone's older copy"),
            ],
        );
        let kept = dir.path().join("vault.db");
        begin(&kept).expect("begins");
        recover(&kept).expect("puts the vault back");
        assert_eq!(std::fs::read(&kept).expect("reads"), b"vault");
        assert_eq!(
            std::fs::read(dir.path().join("vault.db.replaced")).expect("reads"),
            b"someone's older copy"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_set_aside_that_fails_is_undone_and_is_not_left_running() {
        use std::os::unix::fs::PermissionsExt as _;
        let (dir, kept, before) = started();
        let mode = |bits| {
            std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(bits))
                .expect("permissions");
        };
        mode(0o500);
        let answer = begin(&kept);
        mode(0o700);
        assert!(answer.is_err());
        assert!(!running(&kept), "a launch may recover it");
        assert_eq!(snapshot(dir.path()), before);
    }

    #[test]
    fn a_directory_that_does_not_exist_has_nothing_to_recover() {
        let dir = tempfile::tempdir().expect("a directory");
        let kept = dir.path().join("not-yet").join("vault.db");
        recover(&kept).expect("nothing to do");
        recover_at_launch(&kept).expect("nothing to do");
    }
}
