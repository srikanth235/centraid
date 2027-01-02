//! Generate the Rust types for the protobuf package (#1020, D-1020-C5).
//!
//! `protox` parses the `.proto` tree in pure Rust and produces the
//! `FileDescriptorSet`; `prost-build` turns that into Rust. There is
//! deliberately no `protoc` on the path here — the common brief's registry
//! table records that this machine has none, and a build that shells out to a
//! binary nobody installed is a build that works on one laptop.
//!
//! `buf` is NOT in this path either. `buf.gen.yaml` at the repository root is
//! documentation of what the other languages generate; the Rust codegen is this
//! file, so a contributor without `buf` can still build the workspace while
//! `buf lint` / `buf breaking` stay gate steps rather than build steps.

use std::path::PathBuf;

/// Every file in the tree, named rather than globbed: a `.proto` that is not on
/// this list is a file nothing generates from, and a glob would hide that.
/// `tests/tree.rs` asserts the list and the directory agree.
const PROTOS: [&str; 30] = [
    "proto/centraid/core/v1/value.proto",
    "proto/centraid/core/v1/room.proto",
    "proto/centraid/core/v1/locker_fill.proto",
    "proto/centraid/core/v1/locker_filler.proto",
    "proto/centraid/core/v1/query.proto",
    "proto/centraid/core/v1/content.proto",
    "proto/centraid/core/v1/change.proto",
    "proto/centraid/core/v1/handshake.proto",
    "proto/centraid/core/v1/error.proto",
    "proto/centraid/core/v1/envelope.proto",
    // Founding a vault over the ABI (#1029 W5, hand-off 1). Its own file rather
    // than an `act`, because founding is the act that writes the rows the
    // command plane's gate order reads.
    "proto/centraid/core/v1/vault.proto",
    // The phone's two flows (#1029 W15): drain, and restore from 24 words,
    // with pairing and the backup status the shell draws beside them. Its own
    // file for the reason `vault.proto` has one — none of the four can be a
    // registered command, and the reasons differ per verb, so they are stated
    // where a shell author reads them.
    "proto/centraid/core/v1/phone.proto",
    // The originals on this phone and the albums whose originals stay (#1029,
    // the photos port). Its own file for `phone.proto`'s reason: the keep list
    // is a fact about the phone's disk and cannot be a registered command.
    "proto/centraid/core/v1/originals.proto",
    // The chat's history, as reads (R-CHAT-1): threads, one thread's messages
    // and whether a card's row is still there.
    "proto/centraid/core/v1/chat.proto",
    // The shell's own reads, run in the core: the chat's history and the vault's holdings.
    "proto/centraid/core/v1/app_query.proto",
    // THE ONE READ AND THE ONE WRITE (#1135): `load(app, query, params)` and
    // `act(app, action, input)`, spoken through each app's manifest.
    "proto/centraid/core/v1/action.proto",
    // THE SCREEN RUNTIME'S WIRE (#1135, lane C2): route stacks, events, view
    // states and effects, spoken through three arms of the one `Envelope`.
    // The route (a leaf, so a view can name one), the shared view vocabulary
    // (a leaf), Agenda's screens, and the runtime's own wire that imports them.
    "proto/centraid/core/v1/route.proto",
    "proto/centraid/core/v1/kit_screens.proto",
    // The chat screen (#1135, lane I): the shell's 1600-1699 arms.
    "proto/centraid/core/v1/chat_screens.proto",
    // The phone imports (#1135, lane I): the shell's 1700-1899 arms.
    "proto/centraid/core/v1/imports_screens.proto",
    // Vault plumbing (#1135, lane H2): the generic secret/core-call effects and
    // the custody, pairing, backup and pass screens that speak them.
    "proto/centraid/core/v1/plumbing_screens.proto",
    "proto/centraid/core/v1/custody_screens.proto",
    "proto/centraid/core/v1/pair_screens.proto",
    "proto/centraid/core/v1/backup_screens.proto",
    // Notifications (#1173, Agenda wave 1c): a leaf, imported by `passes_screens.proto`
    // (the member's answer is a shell fact) and `screens.proto` (the effect).
    "proto/centraid/core/v1/notify_screens.proto",
    "proto/centraid/core/v1/passes_screens.proto",
    // The vaults this phone holds (#1135, lane H2): the `holdings` query's
    // answer, imported by `app_query.proto`.
    "proto/centraid/core/v1/vault_screens.proto",
    // The shell's own screens (#1135, lane H1): Home.
    "proto/centraid/core/v1/shell_home_screens.proto",
    "proto/centraid/core/v1/screens.proto",
    // The on-device chat: a session, a question and a stream of events, over
    // reads an app already answers. Its own file because a turn is neither a
    // command nor a page read.
    "proto/centraid/core/v1/assist.proto",
];

/// Messages that carry a secret out of Locker or into it: `src/lib.rs` says what each may print.
const HELD_BACK: [&str; 8] = [
    ".centraid.core.v1.LockerFillCopy",
    ".centraid.core.v1.LockerSaveAsk",
    ".centraid.core.v1.LockerPasskeyClient",
    ".centraid.core.v1.ShellFillLogin",
    ".centraid.core.v1.ShellPasskeyMade",
    ".centraid.core.v1.ShellPasskeySigned",
    ".centraid.core.v1.ShellShowSealedFile",
    ".centraid.core.v1.ShellScanned",
];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    for proto in PROTOS {
        println!("cargo:rerun-if-changed={proto}");
    }
    // A new file in the tree changes the answer of `tests/tree.rs` even when no
    // listed file changed, so the directory is watched too.
    println!("cargo:rerun-if-changed=proto");

    let descriptors = protox::compile(PROTOS, ["proto"])?;

    let out: PathBuf = std::env::var("OUT_DIR")?.into();
    prost_build::Config::new()
        .out_dir(&out)
        // Boxed where one oneof arm dwarfs its siblings, so a small message
        // does not carry the largest arm's size inline (`large_enum_variant`).
        .boxed(".centraid.core.v1.ViewState.kind.chat")
        .boxed(".centraid.core.v1.RoomBlock.kind.chat_thread")
        .boxed(".centraid.core.v1.RoomBlock.kind.row")
        .boxed(".centraid.core.v1.RoomBlock.kind.photo_grid")
        .boxed(".centraid.core.v1.RoomBlock.kind.photo_crop")
        .boxed(".centraid.core.v1.RoomBlock.kind.note_editor")
        .boxed(".centraid.core.v1.RoomPhotoMark.kind.words")
        .boxed(".centraid.core.v1.RoomHero.title_edit")
        .boxed(".centraid.core.v1.RoomHero.body_edit")
        .boxed(".centraid.core.v1.RoomHero.mark_menu")
        .boxed(".centraid.core.v1.RoomTags.input")
        .boxed(".centraid.core.v1.RoomNoteEditor.tags")
        .boxed(".centraid.core.v1.RoomBlock.kind.row")
        .boxed(".centraid.core.v1.BackupHomeState.body.data")
        .boxed(".centraid.core.v1.Response.kind.app_query")
        .boxed(".centraid.core.v1.AppQueryResponse.answer.shell_backup_status")
        .boxed(".centraid.core.v1.Request.kind.load")
        .boxed(".centraid.core.v1.Request.kind.act")
        .boxed(".centraid.core.v1.StageRequest.kind.begin")
        .boxed(".centraid.core.v1.Response.kind.load")
        .boxed(".centraid.core.v1.Response.kind.act")
        .boxed(".centraid.core.v1.Request.kind.screen")
        .boxed(".centraid.core.v1.Response.kind.screen")
        .boxed(".centraid.core.v1.ShellEffect.kind.store_read")
        .boxed(".centraid.core.v1.ShellEffect.kind.render_edit")
        .boxed(".centraid.core.v1.ShellEffect.kind.pin_widget")
        .boxed(".centraid.core.v1.Event.kind.screen")
        .boxed(".centraid.core.v1.Event.kind.room")
        .boxed(".centraid.core.v1.Event.kind.notify")
        .boxed(".centraid.core.v1.Response.kind.notify")
        .boxed(".centraid.core.v1.AssistSent.outcome.answered")
        .boxed(".centraid.core.v1.AssistEvent.kind.answer")
        .skip_debug(HELD_BACK)
        .compile_fds(descriptors)?;
    Ok(())
}
