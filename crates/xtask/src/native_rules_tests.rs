//! Demonstrated reds for the native rules: each rule over a fixture tree that
//! must be caught, and one that must be clean.

use std::fs;
use std::path::Path;

use super::*;
use crate::rules::RuleState;
use crate::testing::fixture_dir;

fn write(root: &Path, relative: &str, contents: &str) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().expect("a parent")).expect("create fixture dirs");
    fs::write(path, contents).expect("write fixture");
}

fn findings(report: &RuleReport) -> String {
    report.findings.join("\n")
}

#[test]
fn room_confirmation_cannot_bypass_the_shared_confirm_sheet() {
    let root = fixture_dir("native-confirmation-red");
    write(
        &root,
        "mobile/iosApp/Sources/Kit/RoomBlocks.swift",
        "struct RoomConfirmBlock { KitInkButton(); KitLink(); .confirmationDialog(\"Delete?\") }\n// MARK: - Menu\n",
    );
    write(
        &root,
        "mobile/androidApp/src/main/kotlin/dev/centraid/android/room/RoomBlocks.kt",
        "internal fun RoomConfirmBlock { ChoiceStack { InkButton() }; AlertDialog(\"Delete?\") }\ninternal fun RoomMenuBlock() {}\n",
    );
    write(
        &root,
        "mobile/iosApp/Sources/Kit/Sheets.swift",
        "struct ConfirmSheet { SheetPrimary(destructive: destructive, identifier: confirmSelectorID); SheetOutline(identifier: cancelSelectorID) }\n/// A REFUSAL TOLD IN A SHEET\n",
    );
    write(
        &root,
        "mobile/androidApp/src/main/kotlin/dev/centraid/android/kit/Sheets.kt",
        "internal fun ConfirmSheet( confirm.warning; confirm.body; ChoiceStack { InkButton(destructive = confirm.class_ == RoomConfirmClass.ROOM_CONFIRM_CLASS_OUTLINED) } )\nA REFUSAL TOLD IN A SHEET\n",
    );
    let report = native_room_confirmation(&root);
    let text = findings(&report);
    assert!(report.findings.len() >= 4, "{text}");
    assert!(text.contains("confirmationDialog"), "{text}");
    assert!(text.contains("AlertDialog"), "{text}");
    assert!(text.contains("ConfirmSheet("), "{text}");
}

#[test]
fn destructive_room_confirms_delegate_to_complete_shared_sheets() {
    let root = fixture_dir("native-confirmation-green");
    write(
        &root,
        "mobile/iosApp/Sources/Kit/RoomBlocks.swift",
        "struct RoomConfirmBlock { ConfirmSheet(confirm, onConfirm: { onTap(confirm.confirmSelectorID) }, onDismiss: { onTap(confirm.cancelSelectorID) }) }\n// MARK: - Menu\n",
    );
    write(
        &root,
        "mobile/androidApp/src/main/kotlin/dev/centraid/android/room/RoomBlocks.kt",
        "internal fun RoomConfirmBlock { ConfirmSheet(confirm, onTap) }\ninternal fun RoomMenuBlock() {}\n",
    );
    write(
        &root,
        "mobile/iosApp/Sources/Kit/Sheets.swift",
        "struct ConfirmSheet { let warning; let bodyText; SheetPrimary(destructive: destructive, identifier: confirmSelectorID); SheetOutline(identifier: cancelSelectorID) }\n/// A REFUSAL TOLD IN A SHEET\n",
    );
    write(
        &root,
        "mobile/androidApp/src/main/kotlin/dev/centraid/android/kit/Sheets.kt",
        "internal fun ConfirmSheet( confirm.warning; confirm.body; ChoiceStack( ) { InkButton(destructive = confirm.class_ == RoomConfirmClass.ROOM_CONFIRM_CLASS_OUTLINED, onPress = { onTap(confirm.confirm_selector_id) }); clickable { onTap(confirm.cancel_selector_id) } } )\nA REFUSAL TOLD IN A SHEET\n",
    );
    let report = native_room_confirmation(&root);
    assert!(report.findings.is_empty(), "{}", findings(&report));
}

#[test]
fn health_native_reader_cannot_gain_write_permissions_or_apis() {
    let root = fixture_dir("health-readonly-red");
    write(
        &root,
        "mobile/iosApp/Sources/RoomStore.swift",
        "import HealthKit\nfunc setPhoneWatch() { enableBackgroundDelivery(.hourly) }\nprivate static func healthSnapshot(health.requestAuthorization(toShare: [stepsType], read: readTypes); health.saveObject(sample); HKAnchoredObjectQuery(); HKStatisticsCollectionQuery())",
    );
    write(
        &root,
        "mobile/androidApp/src/main/kotlin/dev/centraid/android/session/HealthFollowReader.kt",
        "internal object HealthFollowReader { getReadPermission(StepsRecord::class); client.readRecords(request); aggregateGroupByPeriod(request); client.insertRecords(records) }",
    );
    write(
        &root,
        "mobile/androidApp/src/main/AndroidManifest.xml",
        "<manifest><uses-permission android:name=\"android.permission.health.READ_STEPS\"/><uses-permission android:name=\"android.permission.health.WRITE_STEPS\"/></manifest>",
    );
    let report = health_read_only(&root);
    let text = findings(&report);
    assert!(report.findings.len() >= 4, "{text}");
    assert!(text.contains("toShare: []"), "{text}");
    assert!(text.contains("saveObject"), "{text}");
    assert!(text.contains("insertRecords"), "{text}");
    assert!(text.contains("WRITE_"), "{text}");
    assert!(text.contains("enableBackgroundDelivery"), "{text}");
}

#[test]
fn selected_health_data_is_read_only_on_both_native_shells() {
    let root = fixture_dir("health-readonly-green");
    write(
        &root,
        "mobile/iosApp/Sources/RoomStore.swift",
        "import HealthKit\nprivate static func healthSnapshot(health.requestAuthorization(toShare: [], read: readTypes); HKAnchoredObjectQuery(); HKStatisticsCollectionQuery())",
    );
    write(
        &root,
        "mobile/androidApp/src/main/kotlin/dev/centraid/android/session/HealthFollowReader.kt",
        "internal object HealthFollowReader { getReadPermission(StepsRecord::class); client.readRecords(request); aggregateGroupByPeriod(request) }",
    );
    write(
        &root,
        "mobile/androidApp/src/main/AndroidManifest.xml",
        "<manifest><uses-permission android:name=\"android.permission.health.READ_STEPS\"/></manifest>",
    );
    let report = health_read_only(&root);
    assert!(report.findings.is_empty(), "{}", findings(&report));
}

// ---- no-kmp-shared ----

#[test]
fn every_way_back_for_the_kmp_module_is_caught() {
    let root = fixture_dir("native-kmp-red");
    write(
        &root,
        "mobile/shared/src/commonMain/kotlin/A.kt",
        "package a\n",
    );
    write(
        &root,
        "mobile/settings.gradle.kts",
        "include(\":core\", \":shared\")\n",
    );
    write(
        &root,
        "mobile/iosApp/Sources/A.swift",
        "import SwiftUI\nimport CentraidShared\n",
    );
    write(
        &root,
        "mobile/androidApp/src/main/kotlin/B.kt",
        "package b\n\nimport dev.centraid.shared.kit.KitWords\n",
    );
    write(
        &root,
        "mobile/iosApp/project.yml",
        "      - framework: CentraidShared.xcframework\n",
    );
    write(
        &root,
        ".github/workflows/lane.yml",
        "      run: ./gradlew :shared:jvmTest\n",
    );
    let report = no_kmp_shared(&root);
    let text = findings(&report);
    assert_eq!(report.findings.len(), 6, "{text}");
    for expected in [
        "mobile/shared exists",
        "mobile/settings.gradle.kts:1",
        "A.swift:2: names `import CentraidShared`",
        "B.kt:3: names `dev.centraid.shared`",
        "project.yml:1: names the `CentraidShared` framework",
        "lane.yml:1: names the `:shared` Gradle module",
    ] {
        assert!(text.contains(expected), "{expected} missing from\n{text}");
    }
}

#[test]
fn a_shell_without_the_kmp_module_is_clean_and_a_comment_may_name_it() {
    let root = fixture_dir("native-kmp-green");
    write(
        &root,
        "mobile/settings.gradle.kts",
        "include(\":core\", \":androidApp\")\n",
    );
    write(
        &root,
        "mobile/iosApp/Sources/A.swift",
        "// once `import CentraidShared`\nimport SwiftUI\n",
    );
    write(
        &root,
        "mobile/iosApp/project.yml",
        "# CentraidShared is gone (#1135)\nname: Centraid\n",
    );
    let report = no_kmp_shared(&root);
    assert!(report.findings.is_empty(), "{}", findings(&report));
}

// ---- no-command-request ----

#[test]
fn a_command_request_on_the_wire_is_caught() {
    let root = fixture_dir("native-command-red");
    let proto = "crates/api-proto/proto/centraid/core/v1";
    write(
        &root,
        &format!("{proto}/command.proto"),
        "message Command {}\n",
    );
    write(
        &root,
        &format!("{proto}/envelope.proto"),
        "import \"centraid/core/v1/command.proto\";\nmessage Request {\n  oneof kind {\n    Command command = 5;\n  }\n}\n",
    );
    let report = no_command_request(&root);
    assert_eq!(report.findings.len(), 3, "{}", findings(&report));
    assert!(findings(&report).contains("envelope.proto:4"));
}

#[test]
fn an_envelope_without_a_command_arm_is_clean() {
    let root = fixture_dir("native-command-green");
    write(
        &root,
        "crates/api-proto/proto/centraid/core/v1/envelope.proto",
        "// the Command request was 5 (#1135)\nmessage Request {\n  reserved 5;\n  oneof kind {\n    Hello hello = 1;\n  }\n}\n",
    );
    let report = no_command_request(&root);
    assert!(matches!(report.state, RuleState::Applied(1)));
    assert!(report.findings.is_empty(), "{}", findings(&report));
}

// ---- native-accessibility ----

fn accessible_tree(name: &str) -> std::path::PathBuf {
    let root = fixture_dir(name);
    for index in 0..4 {
        write(
            &root,
            &format!("mobile/androidApp/src/main/kotlin/K{index}.kt"),
            "fun k() { Icon(painter, contentDescription = label) }\n",
        );
    }
    for index in 0..3 {
        write(
            &root,
            &format!("mobile/iosApp/Sources/S{index}.swift"),
            "Image(systemName: \"x\")\n    .accessibilityHidden(true)\n",
        );
    }
    root
}

#[test]
fn an_unlabelled_icon_on_either_surface_is_caught() {
    let root = accessible_tree("native-a11y-red");
    write(
        &root,
        "mobile/androidApp/src/main/kotlin/Bad.kt",
        "fun bad() {\n    Icon(painter, contentDescription = null)\n}\nfun worse() { Image(painter) }\n",
    );
    write(
        &root,
        "mobile/iosApp/Sources/Bad.swift",
        "Button { } label: { Image(systemName: \"trash\") }\n",
    );
    let report = native_accessibility(&root);
    let text = findings(&report);
    assert_eq!(report.findings.len(), 3, "{text}");
    assert!(text.contains("Bad.kt: Image( with no contentDescription"));
    assert!(text.contains("Bad.kt:2: contentDescription = null without"));
    assert!(text.contains("Bad.swift: Image(systemName:)"));
}

#[test]
fn labelled_icons_and_a_decorative_null_are_clean_and_a_comment_is_not_code() {
    let root = accessible_tree("native-a11y-green");
    write(
        &root,
        "mobile/androidApp/src/main/kotlin/Ok.kt",
        "fun ok() {\n    // Image(painter) in a comment\n    CentraidIcon(key)\n    Icon(painter, contentDescription = null) // decorative: the label says it\n}\n",
    );
    write(
        &root,
        "mobile/iosApp/Design/Theme.swift",
        "Image(systemName: \"emitted\")\n",
    );
    let report = native_accessibility(&root);
    assert!(report.findings.is_empty(), "{}", findings(&report));
}

fn room_a11y_fixture(name: &str) -> std::path::PathBuf {
    let root = fixture_dir(name);
    write(
        &root,
        "mobile/iosApp/Sources/Kit/RoomBlocks.swift",
        "struct RoomChipView { KitWords.removeChip(label: chip.label) }\nstruct RoomMarkView {}\nstruct RoomRowBlock { .accessibilityAction(named: Text(KitWords.toggleMark(label: row.title))) { onTap(markSelectorID) }; check.selectorID }\nstruct RoomFactsBlock { KitWords.reveal(label: fact.label); KitWords.copy(label: fact.label) }\nstruct RoomChoiceBlock {}\n",
    );
    write(
        &root,
        "mobile/iosApp/Sources/Kit/RoomFormBlocks.swift",
        "private struct RoomSecretField { KitWords.reveal(label: label) }\nprivate struct RoomPickField {}\n",
    );
    root
}

#[test]
fn room_actions_use_their_catalogued_accessibility_labels_once() {
    let root = room_a11y_fixture("native-room-a11y-green");
    let report = native_room_accessibility_labels(&root);
    assert!(report.findings.is_empty(), "{}", findings(&report));
}

#[test]
fn room_accessibility_rule_catches_duplicate_or_missing_labels() {
    let root = room_a11y_fixture("native-room-a11y-red");
    write(
        &root,
        "mobile/iosApp/Sources/Kit/RoomBlocks.swift",
        "struct RoomChipView { KitWords.removeChip(label: chip.label); KitWords.removeChip(label: chip.label) }\nstruct RoomMarkView {}\nstruct RoomRowBlock { .accessibilityAction(named: Text(KitWords.toggleMark(label: row.title))) { onTap(markSelectorID) }; check.selectorID }\nstruct RoomFactsBlock { KitWords.reveal(label: fact.label) }\nstruct RoomChoiceBlock {}\n",
    );
    let report = native_room_accessibility_labels(&root);
    let text = findings(&report);
    assert_eq!(report.findings.len(), 2, "{text}");
    assert!(text.contains("RoomChipView` must contain"), "{text}");
    assert!(text.contains("catalogued copy label"), "{text}");
}

#[test]
fn a_lint_over_too_few_files_is_a_finding() {
    let root = fixture_dir("native-a11y-empty");
    write(&root, "mobile/iosApp/Sources/One.swift", "import SwiftUI\n");
    assert_eq!(native_accessibility(&root).findings.len(), 1);
}

// ---- no-tasks-namespace ----

#[test]
fn a_tasks_namespace_anywhere_on_the_phone_is_caught() {
    let root = fixture_dir("native-tasks-red");
    write(&root, "copy/tasks.json", "{}");
    write(
        &root,
        "mobile/androidApp/src/main/kotlin/dev/centraid/android/tasks/T.kt",
        "package dev.centraid.android.tasks\n",
    );
    write(
        &root,
        "mobile/core/src/commonMain/kotlin/A.kt",
        "val app = \"tasks\"\nconst val TASKS = 1\n",
    );
    write(
        &root,
        "mobile/iosApp/Sources/R.swift",
        "let route = \"tasks.home\"\n",
    );
    let report = no_tasks_namespace(&root);
    let text = findings(&report);
    assert_eq!(report.findings.len(), 6, "{text}");
    assert!(text.contains("copy/tasks.json"));
    assert!(text.contains("android/tasks: a `tasks` directory"));
    assert!(text.contains("T.kt:1"));
    assert!(text.contains("A.kt:1") && text.contains("A.kt:2"));
    assert!(text.contains("R.swift:1"));
}

#[test]
fn agenda_words_and_a_test_set_are_not_a_tasks_namespace() {
    let root = fixture_dir("native-tasks-green");
    write(
        &root,
        "mobile/core/src/commonMain/kotlin/A.kt",
        "// \"tasks\" left with #1128\nval board = tasks_board\nval tab = \"agenda.todo_list\"\n",
    );
    write(
        &root,
        "mobile/core/src/jvmTest/kotlin/TasksSpec.kt",
        "val app = \"tasks\"\n",
    );
    write(
        &root,
        "mobile/iosApp/Sources/R.swift",
        "let label = \"Tasks\"\n",
    );
    let report = no_tasks_namespace(&root);
    assert!(report.findings.is_empty(), "{}", findings(&report));
}

// ---- native-spells-no-screen-id ----

fn registry(root: &Path) {
    write(
        root,
        "crates/screens/src/agenda/mod.rs",
        "pub const HOME: &str = \"calendar.home\";\npub fn registry() -> Registry { Registry::default().with(HOME, home::build) }\n",
    );
    write(
        root,
        "crates/screens/src/backup/mod.rs",
        "pub fn registry() -> Registry { Registry::default().with(\"backup.home\", build) }\n",
    );
}

#[test]
fn a_shell_that_spells_a_screen_id_is_caught() {
    let root = fixture_dir("native-screen-id-red");
    registry(&root);
    write(
        &root,
        "mobile/iosApp/Sources/Shell.swift",
        "if route.screen == \"calendar.home\" { }\n",
    );
    write(
        &root,
        "mobile/androidApp/src/main/kotlin/Shell.kt",
        "when (screen) { \"backup.home\" -> Backup() }\n",
    );
    let report = native_spells_no_screen_id(&root);
    let text = findings(&report);
    assert_eq!(report.findings.len(), 2, "{text}");
    assert!(text.contains("Shell.swift:1: spells the screen id \"calendar.home\""));
    assert!(text.contains("Shell.kt:1"));
}

#[test]
fn the_widget_and_shared_swift_folders_are_scanned_and_generated_code_is_not() {
    let root = fixture_dir("native-screen-id-widgets");
    registry(&root);
    write(
        &root,
        "mobile/iosApp/Widgets/W.swift",
        "let screen = \"calendar.home\"\n",
    );
    write(
        &root,
        "mobile/iosApp/Shared/S.swift",
        "let screen = \"backup.home\"\n",
    );
    write(
        &root,
        "mobile/iosApp/Sources/Generated/G.swift",
        "let screen = \"calendar.home\"\n",
    );
    let report = native_spells_no_screen_id(&root);
    let text = findings(&report);
    assert_eq!(report.findings.len(), 2, "{text}");
    assert!(text.contains("Widgets/W.swift:1") && text.contains("Shared/S.swift:1"));
}

#[test]
fn a_shell_that_draws_the_route_it_was_given_is_clean() {
    let root = fixture_dir("native-screen-id-green");
    registry(&root);
    write(
        &root,
        "mobile/iosApp/Sources/Shell.swift",
        "// \"calendar.home\" is Rust's\nstore.push(row.route)\n",
    );
    let report = native_spells_no_screen_id(&root);
    assert!(report.findings.is_empty(), "{}", findings(&report));
}

// ---- native-names-no-command ----

#[test]
fn a_shell_that_names_a_vault_command_is_caught_and_a_test_may() {
    let root = fixture_dir("native-command-name");
    write(
        &root,
        "contracts/schema/vault-commands.txt",
        "note.create\nvault.rename\n",
    );
    write(
        &root,
        "mobile/iosApp/Sources/Notes.swift",
        "core.call(\"note.create\", input)\nlet utType = \"public.heic\"\n",
    );
    write(
        &root,
        "mobile/core/src/commonMain/kotlin/C.kt",
        "val c = \"vault.rename\"\n",
    );
    write(
        &root,
        "mobile/core/src/jvmTest/kotlin/RoundTrip.kt",
        "core.call(\"note.create\")\n",
    );
    let report = native_names_no_command(&root);
    let text = findings(&report);
    assert_eq!(report.findings.len(), 2, "{text}");
    assert!(text.contains("Notes.swift:1: names the vault command \"note.create\""));
    assert!(text.contains("C.kt:1"));
}

// ---- walker-platform-law ----

#[test]
fn a_walker_refusal_holds_on_every_source_and_the_calls_pend_the_performer() {
    let root = fixture_dir("native-walker-pending");
    write(
        &root,
        "mobile/iosApp/Sources/Roll.swift",
        "options.isNetworkAccessAllowed = true\n",
    );
    write(
        &root,
        "mobile/androidApp/src/main/kotlin/Roll.kt",
        "val size = stream.available()\n",
    );
    let report = walker_platform_law(&root);
    let text = findings(&report);
    assert_eq!(report.findings.len(), 2, "{text}");
    assert!(
        report.note.contains("pend iOS and Android"),
        "{}",
        report.note
    );
}

#[test]
fn a_performer_missing_a_platform_call_is_caught() {
    let root = fixture_dir("native-walker-red");
    write(
        &root,
        "mobile/iosApp/Sources/Roll.swift",
        "case .rollPage(let page):\n    manager.requestData(for: resource, options: options)\n    // cancelDataRequest( in a comment is not the call\n",
    );
    let report = walker_platform_law(&root);
    let text = findings(&report);
    assert!(text.contains("iOS: no `cancelDataRequest(`"), "{text}");
    assert!(!text.contains("requestData(for:"), "{text}");
    assert!(report.note.contains("pend Android"), "{}", report.note);
}

#[test]
fn a_library_original_is_copied_only_by_a_hand_off() {
    let root = fixture_dir("native-walker-hand-off");
    write(
        &root,
        "mobile/iosApp/Sources/PhoneLibrary.swift",
        "static func exportOriginal(ref: String) async -> URL? { nil }\n",
    );
    write(
        &root,
        "mobile/iosApp/Sources/PhotoEffects.swift",
        "let file = await PhoneLibrary.exportOriginal(ref: ref)\n",
    );
    write(
        &root,
        "mobile/iosApp/Sources/Roll.swift",
        "let file = await PhoneLibrary.exportOriginal(ref: ref)\n",
    );
    let report = walker_platform_law(&root);
    let text = findings(&report);
    assert_eq!(report.findings.len(), 1, "{text}");
    assert!(text.contains("in Roll.swift"), "{text}");
}

// ---- native-effect-reasons ----

fn reasons_tree(name: &str, kotlin: &str, swift: &str) -> std::path::PathBuf {
    let root = fixture_dir(name);
    write(
        &root,
        EFFECT_REASONS,
        "pub const DENIED: &str = \"denied\";\npub const FAILED: &str = \"failed\";\n",
    );
    write(
        &root,
        "mobile/androidApp/src/main/kotlin/EffectReason.kt",
        "object EffectReason {\n    const val DENIED = \"denied\"\n    const val FAILED = \"failed\"\n}\n",
    );
    write(
        &root,
        "mobile/iosApp/Sources/EffectReason.swift",
        "enum EffectReason {\n    static let denied = \"denied\"\n    static let failed = \"failed\"\n}\n",
    );
    write(&root, "mobile/androidApp/src/main/kotlin/Fx.kt", kotlin);
    write(&root, "mobile/iosApp/Sources/Fx.swift", swift);
    root
}

#[test]
fn english_passed_as_a_reason_is_caught() {
    let root = reasons_tree(
        "native-reasons-red",
        "fun a() = failed(\"the calendar could not be read\")\n",
        "failed.reason = \"calendar access not given\"\n",
    );
    let report = native_effect_reasons(&root);
    assert_eq!(report.findings.len(), 2, "{}", findings(&report));
}

#[test]
fn a_helper_that_drifts_from_the_rust_codes_is_caught() {
    let root = reasons_tree("native-reasons-drift", "", "");
    write(
        &root,
        "mobile/iosApp/Sources/EffectReason.swift",
        "enum EffectReason {\n    static let denied = \"refused\"\n    static let failed = \"failed\"\n}\n",
    );
    let report = native_effect_reasons(&root);
    assert_eq!(report.findings.len(), 1, "{}", findings(&report));
}

#[test]
fn codes_from_the_helper_are_clean() {
    let root = reasons_tree(
        "native-reasons-green",
        "fun a() = failed(EffectReason.DENIED)\nval t = reason = EffectReason.FAILED\n",
        "failed.reason = EffectReason.denied\nlet x = failure(EffectReason.failed)\n",
    );
    let report = native_effect_reasons(&root);
    assert!(report.findings.is_empty(), "{}", findings(&report));
    assert!(matches!(report.state, RuleState::Applied(2)));
}

// ---- sqlite-page-flag ----

#[test]
fn a_script_that_replaces_the_page_flag_is_caught() {
    let root = fixture_dir("sqlite-flag-red");
    write(
        &root,
        ".cargo/config.toml",
        "[env]\nLIBSQLITE3_FLAGS = \"-DSQLITE_ENABLE_DBSTAT_VTAB\"\n",
    );
    write(
        &root,
        ".github/workflows/build.yml",
        "      env:\n        LIBSQLITE3_FLAGS: -DSQLITE_ENABLE_FTS5\n",
    );
    write(
        &root,
        "mobile/scripts/core.sh",
        "export LIBSQLITE3_FLAGS=\"-DSQLITE_ENABLE_DBPAGE_VTAB -DSQLITE_ENABLE_FTS5\"\n",
    );
    let report = sqlite_page_flag(&root);
    let text = findings(&report);
    assert_eq!(report.findings.len(), 2, "{text}");
    assert!(text.contains(".cargo/config.toml"), "{text}");
    assert!(text.contains(".github/workflows/build.yml:2"), "{text}");
}

#[test]
fn the_page_flag_set_everywhere_it_is_set_is_clean() {
    let root = fixture_dir("sqlite-flag-clean");
    write(
        &root,
        ".cargo/config.toml",
        "[env]\nLIBSQLITE3_FLAGS = \"-DSQLITE_ENABLE_DBPAGE_VTAB\"\n",
    );
    write(
        &root,
        "mobile/scripts/core.sh",
        "export LIBSQLITE3_FLAGS=\"-DSQLITE_ENABLE_DBPAGE_VTAB -DSQLITE_ENABLE_FTS5\"\n",
    );
    let report = sqlite_page_flag(&root);
    assert!(report.findings.is_empty(), "{}", findings(&report));
}
