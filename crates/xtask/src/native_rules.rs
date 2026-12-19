//! Structural checks over the native shells.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::rules::{RuleReport, SourceScan, relative};

/// Every native rule, in a stable order.
pub fn all(root: &Path) -> Vec<RuleReport> {
    vec![
        sqlite_page_flag(root),
        native_spells_no_screen_id(root),
        native_names_no_command(root),
        walker_platform_law(root),
        health_read_only(root),
        status_line_no_close_key(root),
        one_keyboard_toolbar(root),
        form_save_gate(root),
        skeleton_is_neutral(root),
    ]
}

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

/// The iOS app's hand-written Swift: the shell (`Sources`, without protoc's
/// `Generated/`), the widget extension (`Widgets`) and the code both targets
/// share (`Shared`).
fn swift_sources(root: &Path, scan: &mut SourceScan) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = ["Sources", "Widgets", "Shared", "ShareExtension"]
        .iter()
        .flat_map(|dir| scan.files(&root.join(format!("mobile/iosApp/{dir}")), &["swift"]))
        .filter(|path| !relative(root, path).contains("/Sources/Generated/"))
        .collect();
    out.sort();
    out
}

/// The Compose shell's production Kotlin.
fn compose_sources(root: &Path, scan: &mut SourceScan) -> Vec<PathBuf> {
    scan.files(&root.join("mobile/androidApp/src/main"), &["kt"])
}

/// The text with every `//` line comment cut, line by line. Crude on purpose
/// (a `//` inside a string is cut too), and the same cut the Kotest specs made.
fn without_line_comments(source: &str) -> String {
    source
        .lines()
        .map(|line| line.find("//").map_or(line, |at| &line[..at]))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Lines that are not comments, numbered from 1.
fn code_lines(source: &str) -> Vec<(usize, &str)> {
    source
        .lines()
        .enumerate()
        .filter(|(_, line)| {
            let trimmed = line.trim_start();
            !(trimmed.starts_with("//") || trimmed.starts_with('*') || trimmed.starts_with("/*"))
        })
        .map(|(index, line)| (index + 1, line))
        .collect()
}

fn calls(text: &str, needle: &str) -> Vec<usize> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut from = 0usize;
    while let Some(offset) = text.get(from..).and_then(|rest| rest.find(needle)) {
        let at = from + offset;
        let before = at.checked_sub(1).map(|prev| bytes[prev]);
        if !before.is_some_and(|byte| byte.is_ascii_alphanumeric() || byte == b'_') {
            out.push(at);
        }
        from = at + needle.len();
    }
    out
}

/// Every `"…"` literal on a line (no escapes inside a native id or key).
fn quoted(line: &str) -> Vec<&str> {
    line.split('"').skip(1).step_by(2).collect()
}

// ---------------------------------------------------------------------------
// The lane's own gates: what #1135 deleted stays deleted
// ---------------------------------------------------------------------------

/// `sqlite-page-flag` — the snapshot reads the vault through `sqlite_dbpage` (#1191 B11), which
/// the bundled SQLite compiles only with `-DSQLITE_ENABLE_DBPAGE_VTAB`, and `libsqlite3-sys`
/// takes its extra flags from the one variable `LIBSQLITE3_FLAGS`. So the repo's
/// `.cargo/config.toml` sets it under `[env]`, and no workflow, script or Nix shell sets the
/// variable without the flag (a value set there would replace the repo's and build a core that
/// cannot take a snapshot).
pub fn sqlite_page_flag(root: &Path) -> RuleReport {
    let mut scan = SourceScan::default();
    const NAME: &str = "sqlite-page-flag";
    const FLAG: &str = "SQLITE_ENABLE_DBPAGE_VTAB";
    const VARIABLE: &str = "LIBSQLITE3_FLAGS";
    let mut findings = Vec::new();
    let config = scan.read(&root.join(".cargo/config.toml"));
    let configured = config.lines().any(|line| {
        let line = line.trim();
        !line.starts_with('#') && line.starts_with(VARIABLE) && line.contains(FLAG)
    });
    if !configured {
        findings.push(format!(
            ".cargo/config.toml: [env] does not set {VARIABLE} to include -D{FLAG}; the snapshot cannot read pages without it"
        ));
    }
    let mut scanned = vec![root.join(".cargo/config.toml")];
    for (dir, extensions) in [
        (".github", &["yml", "yaml", "sh"][..]),
        ("scripts", &["mjs", "js", "ts", "sh"][..]),
        (
            "mobile",
            &["sh", "yml", "yaml", "kts", "gradle", "swift"][..],
        ),
        ("deploy", &["sh", "yml", "yaml", "nix"][..]),
    ] {
        scanned.extend(scan.files(&root.join(dir), extensions));
    }
    let flake = root.join("flake.nix");
    if scan.exists(&flake) {
        scanned.push(flake);
    }
    for file in scanned.iter().skip(1) {
        let rel = relative(root, file);
        for (number, line) in scan.read(file).lines().enumerate() {
            let trimmed = line.trim_start();
            if trimmed.starts_with('#') || trimmed.starts_with("//") {
                continue;
            }
            if line.contains(VARIABLE) && !line.contains(FLAG) {
                findings.push(format!(
                    "{rel}:{}: sets {VARIABLE} without -D{FLAG}, which would replace the repo's value (#1191)",
                    number + 1
                ));
            }
        }
    }
    scan.applied(NAME, scanned.len(), findings)
}

// ---------------------------------------------------------------------------
// The shells' sources
// ---------------------------------------------------------------------------

/// Every screen id the Rust registries register (`Registry::with(ID, …)`),
/// resolved through the `const ID: &str = "…"` in the same file.
fn registered_screen_ids(root: &Path, scan: &mut SourceScan) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    for file in scan.files(&root.join("crates/screens/src"), &["rs"]) {
        let source = scan.read(&file);
        let mut consts = std::collections::BTreeMap::new();
        for line in source.lines() {
            let trimmed = line
                .trim_start()
                .trim_start_matches("pub ")
                .trim_start_matches("pub(crate) ");
            if let Some(rest) = trimmed.strip_prefix("const ")
                && let Some((name, value)) = rest.split_once(": &str = \"")
                && let Some(value) = value.strip_suffix("\";")
            {
                consts.insert(name.trim().to_owned(), value.to_owned());
            }
        }
        for at in calls(&source, ".with(") {
            let argument = source[at + ".with(".len()..]
                .trim_start()
                .split(',')
                .next()
                .unwrap_or_default()
                .trim();
            if let Some(literal) = argument
                .strip_prefix('"')
                .and_then(|rest| rest.strip_suffix('"'))
            {
                ids.insert(literal.to_owned());
            } else if let Some(value) = consts.get(argument) {
                ids.insert(value.clone());
            }
        }
    }
    ids.retain(|id| id.contains('.'));
    ids
}

/// `native-spells-no-screen-id` — a screen id is Rust's (`Registry::with`);
/// the shells draw a `Route` they were given and never spell a destination
/// (docs/screens.md "Conventions"). Was `ShellRoutingStatedOnceSpec`, whose
/// constants were the KMP module's.
pub fn native_spells_no_screen_id(root: &Path) -> RuleReport {
    let mut scan = SourceScan::default();
    const NAME: &str = "native-spells-no-screen-id";
    let ids = registered_screen_ids(root, &mut scan);
    if ids.is_empty() {
        return scan.pending(NAME, "no Rust screen registry under crates/screens/src");
    }
    let mut sources = swift_sources(root, &mut scan);
    sources.extend(compose_sources(root, &mut scan));
    let mut findings = Vec::new();
    if !ids.contains("backup.home") {
        findings.push(format!(
            "the registry scan read {} id(s) and missed backup.home; it stopped reading `Registry::with`",
            ids.len()
        ));
    }
    for file in &sources {
        let rel = relative(root, file);
        for (line, text) in code_lines(&scan.read(file)) {
            for literal in quoted(text) {
                if ids.contains(literal) {
                    findings.push(format!(
                        "{rel}:{line}: spells the screen id \"{literal}\"; a shell pushes the `Route` Rust put in the view"
                    ));
                }
            }
        }
    }
    scan.applied(NAME, sources.len(), findings)
        .with_note(format!(" ({} registered screen id(s))", ids.len()))
}

/// `native-names-no-command` — a write is a Rust screen's `act` through the
/// generated catalogue; no shell's production source names a vault command
/// (`contracts/schema/vault-commands.txt`, which `crates/vault/tests/
/// command_list.rs` keeps equal to the registry). Was
/// `ShellCommandsExistSpec`, which held the KMP module's command literals to
/// the same registry.
pub fn native_names_no_command(root: &Path) -> RuleReport {
    let mut scan = SourceScan::default();
    const NAME: &str = "native-names-no-command";
    let registry = scan.read(&root.join("contracts/schema/vault-commands.txt"));
    let commands: BTreeSet<&str> = registry
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    if commands.is_empty() {
        return scan.pending(NAME, "no contracts/schema/vault-commands.txt");
    }
    let mut sources = swift_sources(root, &mut scan);
    sources.extend(compose_sources(root, &mut scan));
    let binding = root.join("mobile/core/src");
    if scan.exists(&binding) {
        for set in scan.entries(&binding) {
            if set.file_name().to_string_lossy().ends_with("Main") {
                sources.extend(scan.files(&set.path(), &["kt"]));
            }
        }
    }
    sources.sort();
    let mut findings = Vec::new();
    for file in &sources {
        let rel = relative(root, file);
        for (line, text) in code_lines(&scan.read(file)) {
            for literal in quoted(text) {
                if commands.contains(literal) {
                    findings.push(format!(
                        "{rel}:{line}: names the vault command \"{literal}\"; the shell sends no command, a Rust screen acts"
                    ));
                }
            }
        }
    }
    scan.applied(NAME, sources.len(), findings)
        .with_note(format!(" ({} registered command(s))", commands.len()))
}

/// `walker-platform-law` — the camera-roll walker's platform facts (#1080, the
/// walker; R-1127-4, R-1127-5; D-1025-S7-77). What a walk DOES with the
/// answers is Rust's (`crates/screens/tests/imports_camera_roll.rs`); what the
/// shell's performer of `RollPage`/`LibraryStage`/`LibraryDerivatives` must
/// and must never do is held here. The refusals hold on every source; the
/// platform calls a performer must make are held once the shell performs
/// `RollPage`.
pub fn walker_platform_law(root: &Path) -> RuleReport {
    let mut scan = SourceScan::default();
    const NAME: &str = "walker-platform-law";
    let swift = swift_sources(root, &mut scan);
    let compose = compose_sources(root, &mut scan);
    if swift.is_empty() && compose.is_empty() {
        return scan.pending(NAME, "no native shell sources");
    }
    let mut code = |paths: &[PathBuf]| -> String {
        paths
            .iter()
            .map(|path| {
                scan.read(path)
                    .lines()
                    .map(|line| line.find("//").map_or(line, |at| &line[..at]))
                    .filter(|line| !line.trim_start().starts_with('*'))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let ios = code(&swift);
    let android = code(&compose);
    let mut findings = Vec::new();
    let mut refuse = |text: &str, platform: &str, needle: &str, why: &str| {
        if text.contains(needle) {
            findings.push(format!("{platform}: `{needle}` — {why}"));
        }
    };
    refuse(
        &ios,
        "iOS",
        "writeData(for:",
        "a temporary copy of a library original",
    );
    refuse(
        &ios,
        "iOS",
        "centraid-stage-",
        "a temporary copy of a library original",
    );
    refuse(
        &ios,
        "iOS",
        "isNetworkAccessAllowed = true",
        "an iCloud download hard-coded on",
    );
    refuse(
        &ios,
        "iOS",
        "deletedLocalIdentifiers",
        "a deletion from the library read as news for the vault (R-1127-4)",
    );
    refuse(
        &ios,
        "iOS",
        "\"OffsetTime\"",
        "the file's last-change zone read in place of the shutter's (D-1025-S7-77)",
    );
    refuse(
        &android,
        "Android",
        "TAG_OFFSET_TIME)",
        "the file's last-change zone read in place of the shutter's (D-1025-S7-77)",
    );
    refuse(
        &android,
        "Android",
        ".available()",
        "a length guessed from what reads without blocking; size from the descriptor",
    );
    refuse(
        &android,
        "Android",
        "ASC LIMIT",
        "Android 11 refuses LIMIT in a MediaStore sort order",
    );
    for (text, platform) in [(&ios, "iOS"), (&android, "Android")] {
        refuse(
            text,
            platform,
            "capturedUtcOffsetMinutes = 0",
            "an asset described with a hard-coded zero offset",
        );
        refuse(
            text,
            platform,
            "captured_utc_offset_minutes = 0",
            "an asset described with a hard-coded zero offset",
        );
        refuse(
            text,
            platform,
            "osEdited",
            "an edited asset marked at the stage door",
        );
    }
    // A hand-off the member asked for (Share, Download, Edit) may copy a library original
    // into a temporary file, through the one function each shell keeps for it. The walker
    // never does: a call from any other file is a copy the member did not ask for.
    let hand_offs: [(&[PathBuf], &str, &str, &[&str]); 2] = [
        (&swift, "iOS", "exportOriginal(", &["ShelfCopyExport.swift"]),
        (
            &compose,
            "Android",
            "copyLibraryOriginal(",
            &["PhotoShelfCopies.kt"],
        ),
    ];
    for (paths, platform, call, allowed) in hand_offs {
        for path in paths {
            let text = code(std::slice::from_ref(path));
            let calls = text.matches(call).count()
                - text.matches(&format!("func {call}")).count()
                - text.matches(&format!("fun {call}")).count();
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            if calls > 0 && !allowed.contains(&name) {
                findings.push(format!(
                    "{platform}: `{call}` in {name} — a library original is copied only for a hand-off the member asked for"
                ));
            }
        }
    }
    let performs = |text: &str| {
        text.contains("rollPage") || text.contains("RollPage") || text.contains("roll_page")
    };
    let mut pending = Vec::new();
    let mut require =
        |text: &str, platform: &str, needles: &[(&str, &str)], findings: &mut Vec<String>| {
            if !performs(text) {
                pending.push(platform.to_owned());
                return;
            }
            for (needle, why) in needles {
                if !text.contains(needle) {
                    findings.push(format!("{platform}: no `{needle}` — {why}"));
                }
            }
        };
    require(
        &ios,
        "iOS",
        &[
            (
                "requestData(for:",
                "a resource streams straight out of Photos, with no copy",
            ),
            (
                "cancelDataRequest(",
                "a stage that refused half way lets go of the Photos request",
            ),
            (
                "isNetworkAccessAllowed = ",
                "iCloud is reached only when the walker says it may",
            ),
            (
                "hasAdjustments",
                "an edited asset stages its current rendition",
            ),
            (
                "modificationDate",
                "an edit's ref names the version it was read at",
            ),
            (
                "fetchPersistentChanges(since:",
                "additions are found by the persistent change token",
            ),
            (
                "insertedLocalIdentifiers",
                "additions are found by the persistent change token",
            ),
            (
                "updatedLocalIdentifiers",
                "an edit made in Photos is an updated asset",
            ),
            ("currentChangeToken", "the next walk starts from the token"),
            (
                "OffsetTimeOriginal",
                "the capture's offset is the shutter's EXIF tag",
            ),
            (
                "PHContentEditingInputRequestOptions",
                "the offset is read through Photos' own URL",
            ),
            (
                "requestImage(for:",
                "the derivatives are drawn by the platform",
            ),
        ],
        &mut findings,
    );
    require(
        &android,
        "Android",
        &[
            (
                "MediaStore.Files.getContentUri(",
                "photographs and videos are walked together",
            ),
            ("MEDIA_TYPE_IMAGE", "photographs are walked"),
            ("MEDIA_TYPE_VIDEO", "videos are walked"),
            (
                "MediaStore.MediaColumns.DATE_MODIFIED",
                "an item edited in place is found by its DATE_MODIFIED",
            ),
            ("statSize", "the size comes from the descriptor"),
            (
                "MediaStore.setRequireOriginal(",
                "the camera's location is kept in the backed-up bytes",
            ),
            (
                "TAG_OFFSET_TIME_ORIGINAL",
                "the capture's offset is the shutter's EXIF tag",
            ),
            (
                "loadThumbnail(",
                "the derivatives are drawn by the platform",
            ),
        ],
        &mut findings,
    );
    let note = if pending.is_empty() {
        String::new()
    } else {
        format!(
            " (the performer's calls pend {}: no RollPage performer yet)",
            pending.join(" and ")
        )
    };
    scan.applied(NAME, swift.len() + compose.len(), findings)
        .with_note(note)
}

/// `health-read-only` — both native shells' manifests, Info.plists, entitlements, and source files
/// may request read access only and must never hold Health write permissions or write APIs.
pub fn health_read_only(root: &Path) -> RuleReport {
    let mut scan = SourceScan::default();
    const NAME: &str = "health-read-only";
    let plists = scan.files(&root.join("mobile/iosApp"), &["plist", "entitlements"]);
    let swift = swift_sources(root, &mut scan);
    let manifest = root.join("mobile/androidApp/src/main/AndroidManifest.xml");
    let kotlin = compose_sources(root, &mut scan);

    let mut scanned = plists.len() + swift.len() + kotlin.len();
    if scan.exists(&manifest) {
        scanned += 1;
    }
    if scanned == 0 {
        return scan.pending(NAME, "no native Health manifests or sources");
    }

    let mut findings = Vec::new();
    for file in &plists {
        let rel = relative(root, file);
        let text = scan.read(file);
        if text.contains("NSHealthUpdateUsageDescription") {
            findings.push(format!(
                "{rel}: declares `NSHealthUpdateUsageDescription`; Health integration is read-only"
            ));
        }
    }

    for file in &swift {
        let rel = relative(root, file);
        let code = without_line_comments(&scan.read(file));
        if !(code.contains("import HealthKit") || code.contains("HKHealthStore")) {
            continue;
        }
        for forbidden in [
            "saveObject(",
            "deleteObject(",
            "deleteObjects(",
            "enableBackgroundDelivery(",
            ".save(",
        ] {
            if code.contains(forbidden) {
                findings.push(format!(
                    "{rel}: HealthKit write/delivery API `{forbidden}` is forbidden"
                ));
            }
        }
        for at in calls(&code, "requestAuthorization(") {
            let slice = &code[at..code.len().min(at + 160)];
            let call = slice.split(')').next().unwrap_or(slice);
            if call.contains("toShare:") && !call.contains("toShare: []") {
                findings.push(format!(
                    "{rel}: HealthKit `requestAuthorization` must pass `toShare: []`"
                ));
            }
        }
    }

    if scan.exists(&manifest) {
        let text = scan.read(&manifest);
        if text.contains("android.permission.health.WRITE_") {
            findings.push(
                "mobile/androidApp/src/main/AndroidManifest.xml: declares `android.permission.health.WRITE_*`; Health Connect is read-only"
                    .to_owned(),
            );
        }
    }

    for file in &kotlin {
        let rel = relative(root, file);
        let code = without_line_comments(&scan.read(file));
        for forbidden in ["insertRecords(", "updateRecords(", "deleteRecords("] {
            if code.contains(forbidden) {
                findings.push(format!(
                    "{rel}: Health Connect write API `{forbidden}` is forbidden"
                ));
            }
        }
    }

    scan.applied(NAME, scanned, findings)
}

// ---------------------------------------------------------------------------
// The #1284 round's rulings that a scan can hold
// ---------------------------------------------------------------------------

/// The body of the proto `message <name> { … }`, if there is one.
fn proto_message<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let head = format!("message {name} {{");
    let start = text.find(&head)? + head.len();
    let end = text[start..].find("\n}")? + start;
    Some(&text[start..end])
}

/// `status-line-no-close-key` — no status line has a ✕ (design behaviour, "Status line"): neither
/// status message carries a close or dismiss field, and neither shell's status line draws a close
/// glyph. A line goes by a swipe and the accessibility "Dismiss" action, which no field is needed for.
pub fn status_line_no_close_key(root: &Path) -> RuleReport {
    let mut scan = SourceScan::default();
    const NAME: &str = "status-line-no-close-key";
    let mut scanned = 0;
    let mut findings = Vec::new();
    for (file, message) in [
        ("kit_screens.proto", "StatusLine"),
        ("room.proto", "RoomStatusLine"),
    ] {
        let path = root
            .join("crates/api-proto/proto/centraid/core/v1")
            .join(file);
        if !scan.exists(&path) {
            continue;
        }
        let text = scan.read(&path);
        let Some(body) = proto_message(&text, message) else {
            continue;
        };
        scanned += 1;
        for line in body.lines() {
            let lower = line.to_ascii_lowercase();
            if ["close", "dismiss", "cancel", "clear"]
                .iter()
                .any(|word| lower.contains(word))
                && !line.trim_start().starts_with("//")
            {
                findings.push(format!(
                    "{file}: `{message}` carries `{}`; a status line has no close key",
                    line.trim()
                ));
            }
        }
    }
    let swift = root.join("mobile/iosApp/Sources/Kit/StatusLineView.swift");
    if scan.exists(&swift) {
        scanned += 1;
        let code = without_line_comments(&scan.read(&swift));
        for glyph in ["xmark", "\"Close\"", "\"close\""] {
            if code.contains(glyph) {
                findings.push(format!(
                    "mobile/iosApp/Sources/Kit/StatusLineView.swift: draws `{glyph}`; a status line has no close key"
                ));
            }
        }
    }
    let rooms = root.join("mobile/androidApp/src/main/kotlin/dev/centraid/android/kit/Rooms.kt");
    if scan.exists(&rooms) {
        scanned += 1;
        let code = without_line_comments(&scan.read(&rooms));
        for at in calls(&code, "fun StatusLine(") {
            let body = &code[at..code[at..].find("\n}\n").map_or(code.len(), |end| at + end)];
            for glyph in [
                "Icons.Filled.Close",
                "Icons.Default.Close",
                "Close",
                "\"close\"",
            ] {
                if body.contains(glyph) {
                    findings.push(format!(
                        "mobile/androidApp/.../kit/Rooms.kt: `StatusLine` draws `{glyph}`; a status line has no close key"
                    ));
                }
            }
        }
    }
    if scanned == 0 {
        return scan.pending(NAME, "no status line sources");
    }
    scan.applied(NAME, scanned, findings)
}

/// `one-keyboard-toolbar` — the toolbar above the keyboard is the kit's one glass capsule
/// (`KitKeyboardToolbar` on iOS, `KeyboardToolbar` on Compose), and a screen chooses its actions.
/// No other keyboard accessory: no `.keyboard` toolbar placement, input accessory, `UIToolbar` or
/// hand-built keyboard bar in Swift, and no second keyboard or IME bar composable in Kotlin.
pub fn one_keyboard_toolbar(root: &Path) -> RuleReport {
    let mut scan = SourceScan::default();
    const NAME: &str = "one-keyboard-toolbar";
    const SWIFT_HOME: &str = "mobile/iosApp/Sources/Kit/Controls.swift";
    const KOTLIN_HOME: &str =
        "mobile/androidApp/src/main/kotlin/dev/centraid/android/room/NoteEditorCanvas.kt";
    let swift = swift_sources(root, &mut scan);
    let compose = compose_sources(root, &mut scan);
    if swift.is_empty() && compose.is_empty() {
        return scan.pending(NAME, "no native shell sources");
    }
    let mut findings = Vec::new();
    for file in &swift {
        let rel = relative(root, file);
        let code = without_line_comments(&scan.read(file));
        for forbidden in [
            "placement: .keyboard",
            "inputAccessoryView",
            "inputAccessory",
            "UIToolbar",
        ] {
            if code.contains(forbidden) {
                findings.push(format!(
                    "{rel}: `{forbidden}` is a second keyboard toolbar; use `KitKeyboardToolbar`"
                ));
            }
        }
        if rel != SWIFT_HOME {
            for (number, line) in code.lines().enumerate() {
                let trimmed = line.trim_start();
                if ["struct ", "final class ", "class "]
                    .iter()
                    .any(|keyword| trimmed.starts_with(keyword))
                    && trimmed.contains("Keyboard")
                    && ["Toolbar", "Bar", "Accessory"]
                        .iter()
                        .any(|word| trimmed.contains(word))
                {
                    findings.push(format!(
                        "{rel}:{}: declares a keyboard bar of its own; use `KitKeyboardToolbar`",
                        number + 1
                    ));
                }
            }
        }
    }
    for file in &compose {
        let rel = relative(root, file);
        if rel == KOTLIN_HOME {
            continue;
        }
        let code = without_line_comments(&scan.read(file));
        for (number, line) in code.lines().enumerate() {
            let trimmed = line.trim_start();
            let Some(name) = trimmed
                .find("fun ")
                .map(|at| &trimmed[at + 4..])
                .and_then(|rest| rest.split('(').next())
            else {
                continue;
            };
            let lower = name.to_ascii_lowercase();
            if (lower.contains("keyboard") || lower.contains("ime"))
                && ["toolbar", "bar", "accessory"]
                    .iter()
                    .any(|word| lower.contains(word))
            {
                findings.push(format!(
                    "{rel}:{}: `{name}` is a keyboard bar of its own; use `KeyboardToolbar`",
                    number + 1
                ));
            }
        }
    }
    scan.applied(NAME, swift.len() + compose.len(), findings)
}

/// `form-save-gate` — Save is off until a field changes, in every structured form. The gate lives in
/// `room/form.rs` (`explicit` ANDs `dirty`), so a screen cannot build its own explicit Save: the
/// wire `RoomExplicitSave` is constructed in that one file and nowhere else in the screens crate.
pub fn form_save_gate(root: &Path) -> RuleReport {
    let mut scan = SourceScan::default();
    const NAME: &str = "form-save-gate";
    const HOME: &str = "crates/screens/src/room/form.rs";
    let sources = scan.files(&root.join("crates/screens/src"), &["rs"]);
    if sources.is_empty() {
        return scan.pending(NAME, "no screens sources");
    }
    let mut findings = Vec::new();
    for file in &sources {
        let rel = relative(root, file);
        if rel == HOME || rel.ends_with("/snapshot.rs") {
            continue;
        }
        let code = without_line_comments(&scan.read(file));
        for (number, line) in code.lines().enumerate() {
            if line.contains("RoomExplicitSave {") {
                findings.push(format!(
                    "{rel}:{}: builds `RoomExplicitSave` by hand; go through `form::explicit` (Save off until dirty) or `form::done`",
                    number + 1
                ));
            }
        }
    }
    scan.applied(NAME, sources.len(), findings)
}

/// `skeleton-is-neutral` — a loading placeholder is the neutral `skel` surface fill and wears no
/// accent or hue: the kit's `RowSkeleton` and its bars (Swift and Compose) name the `skel` role
/// and none of accent, tint, hue or an app colour.
pub fn skeleton_is_neutral(root: &Path) -> RuleReport {
    let mut scan = SourceScan::default();
    const NAME: &str = "skeleton-is-neutral";
    let sources = [
        (
            "mobile/iosApp/Sources/Kit/ReadStates.swift",
            vec!["struct RowSkeleton"],
        ),
        (
            "mobile/androidApp/src/main/kotlin/dev/centraid/android/kit/ReadState.kt",
            vec!["fun RowSkeleton(", "fun SkeletonBar("],
        ),
    ];
    let mut scanned = 0;
    let mut findings = Vec::new();
    for (file, heads) in sources {
        let path = root.join(file);
        if !scan.exists(&path) {
            continue;
        }
        scanned += 1;
        let code = without_line_comments(&scan.read(&path));
        let mut skel = false;
        for head in heads {
            let Some(at) = code.find(head) else {
                findings.push(format!(
                    "{file}: `{head}` is gone; the rule cannot see the placeholder"
                ));
                continue;
            };
            let body = &code[at..code[at..].find("\n}\n").map_or(code.len(), |end| at + end)];
            skel |= body.contains("\"skel\"");
            for word in [
                "accent", "Accent", "tint", "Tint", "hue", "Hue", "appColor", "ink",
            ] {
                if body.contains(word) {
                    findings.push(format!(
                        "{file}: `{head}` names `{word}`; a placeholder wears no accent or hue"
                    ));
                }
            }
        }
        if !skel {
            findings.push(format!(
                "{file}: the placeholder does not fill with the neutral `skel` role"
            ));
        }
    }
    if scanned == 0 {
        return scan.pending(NAME, "no read-state sources");
    }
    scan.applied(NAME, scanned, findings)
}

#[cfg(test)]
#[path = "native_rules_tests.rs"]
mod tests;
