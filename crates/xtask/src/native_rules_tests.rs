//! Demonstrated reds for the native rules: each rule over a fixture tree that
//! must be caught, and one that must be clean.

use std::fs;
use std::path::Path;

use super::*;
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
fn health_native_reader_cannot_gain_write_permissions_or_apis() {
    let root = fixture_dir("health-readonly-red");
    write(
        &root,
        "mobile/iosApp/Resources/Info.plist",
        "<plist><dict><key>NSHealthShareUsageDescription</key><string>r</string><key>NSHealthUpdateUsageDescription</key><string>w</string></dict></plist>",
    );
    write(
        &root,
        "mobile/iosApp/Sources/RoomStore.swift",
        "import HealthKit\nfunc bad() { health.requestAuthorization(toShare: [stepsType], read: readTypes); health.saveObject(sample); health.save(sample) }\n",
    );
    write(
        &root,
        "mobile/androidApp/src/main/kotlin/dev/centraid/android/session/HealthFollowReader.kt",
        "internal object HealthFollowReader { fun bad() { client.insertRecords(records); client.deleteRecords(req) } }",
    );
    write(
        &root,
        "mobile/androidApp/src/main/AndroidManifest.xml",
        "<manifest><uses-permission android:name=\"android.permission.health.READ_STEPS\"/><uses-permission android:name=\"android.permission.health.WRITE_STEPS\"/></manifest>",
    );
    let report = health_read_only(&root);
    let text = findings(&report);
    assert!(report.findings.len() >= 5, "{text}");
    assert!(text.contains("NSHealthUpdateUsageDescription"), "{text}");
    assert!(text.contains("toShare: []"), "{text}");
    assert!(text.contains("saveObject"), "{text}");
    assert!(text.contains("insertRecords"), "{text}");
    assert!(text.contains("WRITE_"), "{text}");
}

#[test]
fn selected_health_data_is_read_only_on_both_native_shells() {
    let root = fixture_dir("health-readonly-green");
    write(
        &root,
        "mobile/iosApp/Resources/Info.plist",
        "<plist><dict><key>NSHealthShareUsageDescription</key><string>read</string></dict></plist>",
    );
    write(
        &root,
        "mobile/iosApp/Sources/RoomStore.swift",
        "import HealthKit\nprivate static func healthSnapshot() { health.requestAuthorization(toShare: [], read: readTypes) }\n",
    );
    write(
        &root,
        "mobile/androidApp/src/main/kotlin/dev/centraid/android/session/HealthFollowReader.kt",
        "internal object HealthFollowReader { fun ok() { client.readRecords(request) } }",
    );
    write(
        &root,
        "mobile/androidApp/src/main/AndroidManifest.xml",
        "<manifest><uses-permission android:name=\"android.permission.health.READ_STEPS\"/></manifest>",
    );
    let report = health_read_only(&root);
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
        "mobile/iosApp/Sources/ShelfCopyExport.swift",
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

#[test]
fn a_status_line_close_key_is_caught() {
    let root = fixture_dir("status-close-red");
    write(
        &root,
        "crates/api-proto/proto/centraid/core/v1/kit_screens.proto",
        "message StatusLine {\n  string sentence = 1;\n  string close_selector_id = 2;\n}\n",
    );
    write(
        &root,
        "mobile/iosApp/Sources/Kit/StatusLineView.swift",
        "struct StatusLineView { var body: some View { Image(systemName: \"xmark\") } }",
    );
    write(
        &root,
        "mobile/androidApp/src/main/kotlin/dev/centraid/android/kit/Rooms.kt",
        "fun StatusLine(status: String) {\n    Icon(Icons.Default.Close)\n}\n",
    );
    let text = findings(&status_line_no_close_key(&root));
    assert!(text.contains("close_selector_id"), "{text}");
    assert!(text.contains("xmark"), "{text}");
    assert!(text.contains("Close"), "{text}");
}

#[test]
fn a_status_line_without_a_close_key_is_clean() {
    let root = fixture_dir("status-close-green");
    write(
        &root,
        "crates/api-proto/proto/centraid/core/v1/room.proto",
        "message RoomStatusLine {\n  string sentence = 1;\n  string action_label = 2;\n}\n",
    );
    write(
        &root,
        "mobile/iosApp/Sources/Kit/StatusLineView.swift",
        "struct StatusLineView { var body: some View { Text(sentence) } }",
    );
    assert!(status_line_no_close_key(&root).findings.is_empty());
}

#[test]
fn a_second_keyboard_toolbar_is_caught() {
    let root = fixture_dir("keyboard-toolbar-red");
    write(
        &root,
        "mobile/iosApp/Sources/Kit/Controls.swift",
        "struct KitKeyboardToolbar<Key: View>: View {}",
    );
    write(
        &root,
        "mobile/iosApp/Sources/Screen.swift",
        "struct S { var body: some View { f.toolbar { ToolbarItemGroup(placement: .keyboard) { } } } }\nstruct MyKeyboardBar: View {}",
    );
    write(
        &root,
        "mobile/androidApp/src/main/kotlin/dev/centraid/android/room/NoteEditorCanvas.kt",
        "internal fun KeyboardToolbar() {}",
    );
    write(
        &root,
        "mobile/androidApp/src/main/kotlin/dev/centraid/android/room/Other.kt",
        "fun ImeActionBar() {}",
    );
    let text = findings(&one_keyboard_toolbar(&root));
    assert!(text.contains("placement: .keyboard"), "{text}");
    assert!(
        text.contains("Screen.swift:2: declares a keyboard bar"),
        "{text}"
    );
    assert!(text.contains("ImeActionBar"), "{text}");
    assert!(!text.contains("Controls.swift"), "{text}");
    assert!(!text.contains("NoteEditorCanvas.kt"), "{text}");
}

#[test]
fn a_hand_built_explicit_save_is_caught() {
    let root = fixture_dir("form-save-red");
    write(
        &root,
        "crates/screens/src/room/form.rs",
        "fn done() -> wire::RoomExplicitSave { wire::RoomExplicitSave { save_enabled: true } }",
    );
    write(
        &root,
        "crates/screens/src/room/people.rs",
        "fn f() { let s = wire::RoomExplicitSave { save_enabled: true }; }",
    );
    let report = form_save_gate(&root);
    let text = findings(&report);
    assert_eq!(report.findings.len(), 1, "{text}");
    assert!(text.contains("people.rs"), "{text}");
}

#[test]
fn an_accent_loading_placeholder_is_caught() {
    let root = fixture_dir("skeleton-red");
    write(
        &root,
        "mobile/iosApp/Sources/Kit/ReadStates.swift",
        "struct RowSkeleton: View {\n    var body: some View { Rectangle().fill(Theme.color(\"accent\", scheme)) }\n}\n",
    );
    write(
        &root,
        "mobile/androidApp/src/main/kotlin/dev/centraid/android/kit/ReadState.kt",
        "fun RowSkeleton() { SkeletonBar() }\nfun SkeletonBar() { Box(Modifier.background(centraidColor(\"skel\"))) }\n",
    );
    let text = findings(&skeleton_is_neutral(&root));
    assert!(text.contains("names `accent`"), "{text}");
    assert!(text.contains("neutral `skel`"), "{text}");
}

#[test]
fn a_neutral_loading_placeholder_is_clean() {
    let root = fixture_dir("skeleton-green");
    write(
        &root,
        "mobile/iosApp/Sources/Kit/ReadStates.swift",
        "struct RowSkeleton: View {\n    var body: some View { Rectangle().fill(Theme.color(\"skel\", scheme)) }\n}\n",
    );
    assert!(skeleton_is_neutral(&root).findings.is_empty());
}

#[test]
fn an_unreadable_source_cannot_pass_a_native_rule() {
    let root = fixture_dir("unreadable-native-source");
    let dir = root.join("mobile/iosApp/Sources");
    fs::create_dir_all(&dir).expect("source directory");
    fs::write(dir.join("Unreadable.swift"), [0xff]).expect("invalid UTF-8 fixture");
    let report = one_keyboard_toolbar(&root);
    assert!(findings(&report).contains("Unreadable.swift"));
}
