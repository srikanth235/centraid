//! The `native-shell-parity` register (#1152): every field of the screens protos that
//! the two shells do not both read, with why. See [`crate::native_parity`].
//!
//! A row is `("Message.field", status)`. A [`platform`] row says the other platform has no such
//! thing; the reason is the row's. A [`gap`] row says a lane owes the missing read, or (lane F)
//! that nothing reads the field and a decision to consume or delete it is owed. A [`rust_only`]
//! row says Rust writes the field and Rust reads it back, or hands it from one screen or service
//! to another, so no shell is owed anything; a [`runtime`] row says the runtime itself originates
//! or consumes it. Both hold only while no shell spells the field (`_named` when a shell spells
//! the NAME for an unrelated symbol, said in the reason). A closed gap
//! is deleted here in the commit that closes it; new internal fields record their actual Rust consumers.

use crate::native_parity::{
    Entry, Missing, Shell, gap, platform, runtime, runtime_named, rust_only, rust_only_named,
};

/// One reason, several rows.
const ALERT_LIMITS: &str = "Android lets the member switch an app's notification channel off and revoke exact alarms; iOS has one grant and no channel, and its triggers are exact";

/// One reason, several rows.
const DOZE: &str =
    "Doze and the battery-optimisation exemption are Android settings; iOS has no setting to open";

/// One reason, several rows.
const EDITED_IN_PLACE: &str = "MediaStore reports an item edited in place under its old id; PhotoKit reports an edit as a change to the asset (`hasAdjustments`), so iOS asks the core nothing about a prior";

/// One reason, several rows.
const RUNTIME_EVENT: &str = "the runtime builds this event itself (screens/src/runtime.rs) and hands it to every screen that matches it; no shell sends it";

/// One reason, several rows.
const ASSIST_RUST_ONLY: &str = "Rust screens and core (`crates/core/src/assist`) exchange this assist.proto field directly; native shells draw Room blocks, and any matching app or loaded name belongs to another model";

pub const REGISTER: &[Entry] = &[
    (
        "AssistRequest.chip_tap",
        rust_only(
            "room/chat_live.rs sends Kind::ChipTap; core/assist/mod.rs::answer dispatches it to chip_tap",
        ),
    ),
    (
        "AssistStarted.session_id",
        rust_only(
            "core/assist/mod.rs starts the session; room/chat_live.rs::ensure_session keeps its ID",
        ),
    ),
    (
        "AssistSendRequest.session_id",
        rust_only(
            "room/chat_live.rs sends the session ID; core/assist/mod.rs looks up that session for the request",
        ),
    ),
    (
        "AssistChipTapRequest.session_id",
        rust_only(
            "room/chat_live.rs sends the session ID; core/assist/mod.rs looks up that session for the request",
        ),
    ),
    (
        "AssistCancelRequest.session_id",
        rust_only(
            "room/chat_live.rs sends the session ID; core/assist/mod.rs looks up that session for the request",
        ),
    ),
    (
        "AssistConfirmRequest.session_id",
        rust_only(
            "room/chat_live.rs sends the session ID; core/assist/mod.rs looks up that session for the request",
        ),
    ),
    (
        "AssistDismissRequest.session_id",
        rust_only(
            "room/chat_live.rs sends the session ID; core/assist/mod.rs looks up that session for the request",
        ),
    ),
    (
        "AssistSendRequest.turn_id",
        rust_only(
            "room/chat_live.rs assigns next_turn_id; core/assist/mod.rs uses it for correlated AssistEvents",
        ),
    ),
    (
        "AssistSendRequest.tz",
        rust_only(
            "room/chat_live.rs supplies tz(door); core/assist/mod.rs send and chip_tap resolve civil dates with it",
        ),
    ),
    (
        "AssistChipTapRequest.turn_id",
        rust_only(
            "room/chat_live.rs assigns next_turn_id; core/assist/mod.rs uses it for correlated AssistEvents",
        ),
    ),
    (
        "AssistChipTapRequest.tz",
        rust_only(
            "room/chat_live.rs supplies tz(door); core/assist/mod.rs send and chip_tap resolve civil dates with it",
        ),
    ),
    (
        "AssistChipTapRequest.chip_id",
        rust_only(
            "room/chat_live.rs sends the selected chip ID; core/assist/mod.rs::chip_tap finds that chip",
        ),
    ),
    (
        "AssistAnswer.guide",
        rust_only(
            "core/assist/mod.rs returns the guide; room/chat_live.rs builds its RoomChatItem route and title",
        ),
    ),
    (
        "AssistEvent.session_id",
        rust_only(
            "core/assist/mod.rs::emit identifies the event; room/chat_live.rs::on_assist filters its session and locates its turn",
        ),
    ),
    (
        "AssistEvent.turn_id",
        rust_only(
            "core/assist/mod.rs::emit identifies the event; room/chat_live.rs::on_assist filters its session and locates its turn",
        ),
    ),
    (
        "AssistStartRequest.app",
        rust_only_named(ASSIST_RUST_ONLY, Missing::Ios),
    ),
    (
        "AssistSuggestRequest.app",
        rust_only_named(ASSIST_RUST_ONLY, Missing::Ios),
    ),
    (
        "AssistCard.app",
        rust_only_named(ASSIST_RUST_ONLY, Missing::Ios),
    ),
    (
        "AssistActivity.app",
        rust_only_named(ASSIST_RUST_ONLY, Missing::Ios),
    ),
    (
        "AssistUndo.app",
        rust_only_named(ASSIST_RUST_ONLY, Missing::Ios),
    ),
    ("AssistCard.entity", rust_only(ASSIST_RUST_ONLY)),
    (
        "AssistEvent.loaded",
        rust_only_named(ASSIST_RUST_ONLY, Missing::Android),
    ),
    (
        "ShellBackupStatus.now_ms",
        rust_only_named(
            "Rust backup/reading.rs consumes the phone clock; Swift's nowMs belongs to notification scheduling",
            Missing::Android,
        ),
    ),
    (
        "ScheduleNotifications.live_ids",
        platform(
            Shell::Android,
            "Android retains late inexact alarms while their reminders are live; iOS schedules exact triggers",
        ),
    ),
    ("NavEvent.pop_to_root", gap("B", Missing::Android)),
    ("ScreenEvent.home", gap("B", Missing::Android)),
    ("DataChanged.tables", runtime(RUNTIME_EVENT)),
    ("Holdings.loaded", gap("F", Missing::Android)),
    // Platform, Android only: iOS has no such thing.
    (
        "BackupHomeData.battery_label",
        platform(Shell::Android, DOZE),
    ),
    (
        "BackupHomeData.battery_sentence",
        platform(Shell::Android, DOZE),
    ),
    (
        "LibraryStage.changed_in_place",
        platform(Shell::Android, EDITED_IN_PLACE),
    ),
    (
        "LongRun.channel_name",
        platform(
            Shell::Android,
            "a notification channel is Android; iOS keeps the screen awake and uses BGContinuedProcessingTask for a long run",
        ),
    ),
    (
        "ScheduleNotifications.channel_name",
        platform(
            Shell::Android,
            "a notification channel is Android; iOS's notification centre has no channel to name",
        ),
    ),
    (
        "NotificationsScheduled.backup_channel_off",
        platform(Shell::Android, ALERT_LIMITS),
    ),
    (
        "NotificationsScheduled.backup_channel_shown",
        platform(Shell::Android, ALERT_LIMITS),
    ),
    (
        "ScheduleNotifications.backup_channel_name",
        platform(Shell::Android, ALERT_LIMITS),
    ),
    (
        "NotificationsScheduled.channel_off",
        platform(Shell::Android, ALERT_LIMITS),
    ),
    (
        "NotificationsScheduled.channel_shown",
        platform(Shell::Android, ALERT_LIMITS),
    ),
    (
        "NotificationsScheduled.exact_denied",
        platform(Shell::Android, ALERT_LIMITS),
    ),
    // Platform, iOS only: Android has no such thing.
    ("HeldFrozen.since", gap("F", Missing::Android)),
    ("HeldFrozen.unacked", gap("F", Missing::Both)),
    ("HeldVault.keyed", gap("F", Missing::Both)),
    // Rust only: Rust writes it and reads it back, or hands it from one screen or service to another.
    (
        "AssistRequest.dismiss",
        rust_only_named(
            "Rust screens/core handle AssistRequest.dismiss; Swift's `dismiss` is SwiftUI's environment action",
            Missing::Android,
        ),
    ),
    ("AssistRequest.plan", rust_only(ASSIST_RUST_ONLY)),
    (
        "AssistLoadRequest.detach",
        rust_only_named(
            "Rust screens/core handle AssistLoadRequest.detach; Kotlin's `detach` is `RustRoot.detach`, another symbol",
            Missing::Ios,
        ),
    ),
    (
        "AssistSendRequest.detach",
        rust_only_named(
            "Rust screens/core handle AssistSendRequest.detach; Kotlin's `detach` is `RustRoot.detach`, another symbol",
            Missing::Ios,
        ),
    ),
    (
        "AssistSendRequest.focused_entity_id",
        rust_only_named(
            "Rust screens/core handle AssistSendRequest.focused_entity_id; a shell's spelling of the name is another symbol",
            Missing::Both,
        ),
    ),
    (
        "AssistSendRequest.visible_entity_ids",
        rust_only_named(
            "Rust screens/core handle AssistSendRequest.visible_entity_ids; a shell's spelling of the name is another symbol",
            Missing::Both,
        ),
    ),
    (
        "AssistAnswer.found_nothing",
        rust_only_named(
            "Rust screens/core handle AssistAnswer.found_nothing; a shell's `found_nothing` is another symbol",
            Missing::Both,
        ),
    ),
    (
        "AssistEvent.saved",
        rust_only_named(
            "Rust screens/core handle AssistEvent.saved; a shell's `saved` is another symbol",
            Missing::Both,
        ),
    ),
    (
        "AssistSaved.thread_title",
        rust_only_named(
            "Rust screens/core handle AssistSaved.thread_title; a shell's `threadTitle` is another symbol",
            Missing::Both,
        ),
    ),
    (
        "AssistPlan.mock",
        rust_only_named(
            "Rust screens/core handle AssistPlan.mock; a shell's `mock` is the DEBUG launch hook, another symbol",
            Missing::Both,
        ),
    ),
    (
        "AssistResponse.started",
        rust_only_named(
            "Rust screens/core handle AssistResponse.started; Kotlin's `started` is another symbol",
            Missing::Ios,
        ),
    ),
    (
        "AssistResponse.sent",
        rust_only_named(
            "Rust screens/core handle AssistResponse.sent; Swift's `sent` is another symbol",
            Missing::Android,
        ),
    ),
    ("AssistResponse.ack", rust_only(ASSIST_RUST_ONLY)),
    ("AssistResponse.settled", rust_only(ASSIST_RUST_ONLY)),
    ("AssistResponse.plan", rust_only(ASSIST_RUST_ONLY)),
    ("AssistStatus.model_bytes", rust_only(ASSIST_RUST_ONLY)),
    ("AssistStatus.projector_bytes", rust_only(ASSIST_RUST_ONLY)),
    ("AssistStarted.scope_app", rust_only(ASSIST_RUST_ONLY)),
    ("AssistSendRequest.regenerate", rust_only(ASSIST_RUST_ONLY)),
    ("AssistAttachment.vault_photo", rust_only(ASSIST_RUST_ONLY)),
    ("AssistAttachment.vault_doc", rust_only(ASSIST_RUST_ONLY)),
    (
        "AssistVaultPhoto.asset_id",
        rust_only_named(
            "Rust screens/core resolve AssistVaultPhoto.asset_id; Kotlin's `asset_id` is another symbol",
            Missing::Ios,
        ),
    ),
    ("AssistVaultDoc.doc_id", rust_only(ASSIST_RUST_ONLY)),
    ("AssistSuggestions.prompts", rust_only(ASSIST_RUST_ONLY)),
    (
        "AssistSent.answered",
        rust_only_named(
            "Rust screens/core handle AssistSent.answered; Swift's `answered` is another symbol",
            Missing::Android,
        ),
    ),
    ("AssistSent.thread_title", rust_only(ASSIST_RUST_ONLY)),
    (
        "AssistAnswer.notices",
        rust_only_named(
            "Rust screens/core handle AssistAnswer.notices; Kotlin's `notices` is another symbol",
            Missing::Ios,
        ),
    ),
    ("AssistCard.qualifier", rust_only(ASSIST_RUST_ONLY)),
    (
        "AssistAttachment.image_bytes",
        rust_only_named(
            "Chat's photo rides as a staged ShellPickedItem with ocr_lines; no shell builds AssistImageBytes",
            Missing::Both,
        ),
    ),
    (
        "AssistImageBytes.mime",
        rust_only_named(
            "Chat's photo rides as a staged ShellPickedItem; Kotlin's `mime` is another symbol",
            Missing::Ios,
        ),
    ),
    ("AssistActivity.tool", rust_only(ASSIST_RUST_ONLY)),
    ("AssistPending.pending_id", rust_only(ASSIST_RUST_ONLY)),
    ("AssistPending.verbs", rust_only(ASSIST_RUST_ONLY)),
    (
        "AssistConfirmRequest.pending_id",
        rust_only(ASSIST_RUST_ONLY),
    ),
    (
        "AssistDismissRequest.pending_id",
        rust_only(ASSIST_RUST_ONLY),
    ),
    ("AssistSettled.pending_id", rust_only(ASSIST_RUST_ONLY)),
    ("AssistPlanRequest.intent", rust_only(ASSIST_RUST_ONLY)),
    ("AssistPlanRequest.mobile_data", rust_only(ASSIST_RUST_ONLY)),
    ("AssistPlan.stand", rust_only(ASSIST_RUST_ONLY)),
    ("AssistPlan.load_path", rust_only(ASSIST_RUST_ONLY)),
    (
        "AssistPlan.offer",
        rust_only_named(
            "Rust screens/core handle AssistPlan.offer; Swift's `offer` is another symbol",
            Missing::Android,
        ),
    ),
    ("AssistPlan.offer_bytes", rust_only(ASSIST_RUST_ONLY)),
    (
        "AssistPlan.delete",
        rust_only_named(
            "Rust screens/core handle AssistPlan.delete; Kotlin's `delete` is File.delete",
            Missing::Ios,
        ),
    ),
    ("AssistPlan.fetch", rust_only(ASSIST_RUST_ONLY)),
    ("AssistPlan.need_bytes", rust_only(ASSIST_RUST_ONLY)),
    ("AssistPlan.update_needed", rust_only(ASSIST_RUST_ONLY)),
    ("AssistFinishedRequest.which", rust_only(ASSIST_RUST_ONLY)),
    (
        "Held.drainable",
        rust_only(
            "the vault shelf's roster for the pass conductor, service to service (vault/shelf.rs to passes/service.rs to passes/conductor.rs)",
        ),
    ),
    (
        "HeldVault.frozen",
        rust_only(
            "the `shell.holdings` answer is read by Rust only (vault/service.rs reads `is_some()`); no shell mentions holdings",
        ),
    ),
    (
        "Holdings.vaults",
        rust_only(
            "the `shell.holdings` answer is read by Rust only (vault/service.rs tells the pass conductor which vault is held); the vault picker that read it in the shells is gone (#1209, R1)",
        ),
    ),
    (
        "VaultsHeld.vaults",
        rust_only(
            "the vault service tells the pass conductor by name (vault/service.rs to passes/service.rs); no shell sends it",
        ),
    ),
    // Runtime: the runtime itself originates or consumes it.
    (
        "Announce.topic",
        runtime(
            "screens emit it and runtime.rs relays it into `ScreenEvent.announced` for Rust services (custody/filing.rs); neither shell reads the topic",
        ),
    ),
    (
        "Announced.topic",
        runtime(
            "runtime.rs synthesises it from `Announce.topic` for Rust services (custody/filing.rs); neither shell reads it",
        ),
    ),
    (
        "ScreenEvent.announced",
        runtime(
            "runtime.rs synthesises it when a shell fact is announced, and custody/filing.rs reads it; no shell sends it",
        ),
    ),
    (
        "ScreenEvent.appeared",
        runtime(
            "the runtime sends it to a screen when it opens (runtime.rs) and every screen matches it; no shell sends it",
        ),
    ),
    ("ScreenEvent.data_changed", runtime(RUNTIME_EVENT)),
    ("ScreenEvent.environment_changed", runtime(RUNTIME_EVENT)),
    ("ScreenEvent.off_thread_done", runtime(RUNTIME_EVENT)),
    ("ScreenEvent.left", runtime(RUNTIME_EVENT)),
    ("ScreenEvent.tab_hidden", runtime(RUNTIME_EVENT)),
    (
        "ScreenEvent.screen_opened",
        runtime(
            "runtime.rs synthesises it for services only (vault/service.rs reads it); no shell sends it",
        ),
    ),
    (
        "ScreenEvent.signalled",
        runtime(
            "the pass conductor posts it and the pass service reads it (passes/conductor.rs, passes/service.rs); no shell sends it",
        ),
    ),
    ("ScreenEvent.timer_fired", runtime(RUNTIME_EVENT)),
    (
        "ScreenJobDone.job",
        runtime_named(
            "the core builds the off-thread job's answer itself (core/src/screens.rs); no shell is involved. `android.app.job` is another symbol",
            Missing::Ios,
        ),
    ),
    (
        "TimerFired.timer",
        runtime(
            "runtime.rs writes the timer's name and the screens compare it (agenda/calendar.rs, ...); no shell sends it",
        ),
    ),
];
