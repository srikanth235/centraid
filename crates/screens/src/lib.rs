//! The screen runtime (#1135, lane C2): every decision a person sees is made in
//! Rust. Screen state, finished strings, counts, navigation and timers live
//! here; SwiftUI and Compose draw `ViewState`, send `ScreenEvent`s and perform
//! `Effect`s (`screens.proto`).

pub mod backup;
pub mod catalog;
pub mod custody;
pub mod effect_reason;
pub mod field;
pub mod kit;
pub mod pairing;
pub mod passes;
pub mod proof;
pub mod registry;
pub mod room;
pub mod runtime;
pub mod screen;
pub mod shell;
pub mod strings;
pub mod testing;
pub mod vault;

pub use registry::Registry;
pub use runtime::Runtime;
pub use screen::{Ctx, Environment, Screen};

/// The runtime the shells attach: every app's screens and the shell's own, and
/// one tab, `home`, rooted at Home (`shell`). An app opens as a page pushed on
/// that tab, so back returns to Home; the chat and the backup add their own tabs
/// beside it, and the phone imports are three hidden ones after them
/// (`imports::roots`). The band follows the places it knows among the tabs.
#[must_use]
pub fn standard() -> Runtime {
    assemble().0
}

/// [`standard`], and the shelf of vaults its screens and the core share
/// (`vault`): the shell's core is bound to it by [`attach`].
#[must_use]
pub fn assemble() -> (Runtime, std::sync::Arc<vault::Shelf>) {
    // The vault plumbing's one cache of what the shell keeps secret: custody,
    // pairing, the backup screen and the pass service all read the same one.
    let secrets = custody::secrets::VaultSecrets::new();
    let shelf = vault::Shelf::new(&secrets);
    // The words screens found, restore and re-key through the shelf, and the
    // pass service asks it which vaults are held and for one's own core.
    let keeper = custody::keeper::KeeperSlot::with(shelf.clone());
    secrets.conductor().use_holdings(shelf.clone());
    let runtime = Runtime::new(
        Registry::default()
            .with(proof::NAME, proof::build)
            .merge(shell::registry(&secrets))
            .merge(custody::registry_with(&secrets, &keeper))
            .merge(pairing::registry(&secrets))
            .merge(backup::registry(&secrets))
            .merge(passes::registry(&secrets))
            .merge(vault::registry(&shelf, &secrets)),
        // THE PHONE IMPORTS ARE HIDDEN TAB ROOTS, NOT SERVICES: the shell sends
        // them its events and forwards their views, so it must see their instances and their views, which a
        // service never shows it. The band words only the places it knows, so
        // they stay out of it; a vault switch reopens them for the vault in front.
        [vec![
            (shell::TAB.to_owned(), shell::routes::home()),
            (shell::band::BACKUP.to_owned(), backup::routes::home()),
        ]]
        .concat(),
    )
    .with_units(&secrets)
    .with_band(shell::band::view)
    .with_services(
        [
            passes::services(),
            custody::services(),
            vault::services(),
            backup::alerts::services(),
        ]
        .concat(),
    );
    (runtime, shelf)
}

/// Attach [`standard`] to a core. `centraid_open` calls this.
pub fn attach(handle: &centraid_core::Handle) {
    attach_with(handle, std::sync::Arc::new(vault::default_prepare));
}

/// [`attach`], with how each core the shelf opens is made ready (the byte
/// store, an engine the core crate cannot link). A core opened as the door to a
/// shelf of vaults is bound to the shelf; any other is a single-vault core.
pub fn attach_with(handle: &centraid_core::Handle, prepare: vault::Prepare) {
    let (runtime, shelf) = assemble();
    handle.attach_screens(std::sync::Arc::new(runtime));
    handle.attach_rooms(std::sync::Arc::new(room::RoomRuntime::new(
        room::shell::registry(),
    )));
    let words = std::sync::Arc::new(room::notify_words::Catalogue::default());
    // A shelf forwards Notify requests and child commit events to the vault core
    // in front. Give each opened child its own scheduler and device-backed widget
    // snapshots; the front core has no vault to read or write. What the shell says
    // of the phone (its zone) is shared, so a vault opened after it spoke hears it.
    let said = centraid_core::notify::Said::default();
    handle.attach_notify_sharing(words.clone(), said.clone());
    let child_prepare = prepare_with_notify(prepare, words, said);
    shelf.bind(handle, child_prepare);
}

/// Add the per-vault notification scheduler to the preparation path used by
/// the production shelf. Kept as one shared wrapper so shelf harnesses exercise
/// the same child setup as `attach_with`.
#[doc(hidden)]
pub fn prepare_with_notify(
    prepare: vault::Prepare,
    words: std::sync::Arc<room::notify_words::Catalogue>,
    said: centraid_core::notify::Said,
) -> vault::Prepare {
    std::sync::Arc::new(move |child| {
        prepare(child);
        child.attach_notify_sharing(words.clone(), said.clone());
    })
}
