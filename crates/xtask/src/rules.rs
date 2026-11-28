//! Structural rules — the invariants from #1020 that no compiler can hold.
//!
//! Four of them, one per invariant in the issue's *Execution plan → Invariants*:
//! SQL confinement, the five-symbol C ABI, no listening TCP socket, and no
//! platform import in the JVM binding's `mobile/core/src/commonMain`. The native
//! shells' own rules (#1135) are [`crate::native_rules`], run with these.
//!
//! **These are file walks and hand-rolled scanners, not parse trees.** The
//! issue rules that tree-sitter owns structural rules; it is not here yet,
//! because the four rules below are answerable from string literals, attribute
//! lines and import lines, and a parser would cost the `local` loop more than
//! the precision is worth today. When a rule needs to know what an expression
//! *means*, that is the commit that adds tree-sitter. Until then the scanners
//! are unit-tested against fixtures that must be caught (see the tests below) —
//! a rule with no demonstrated red is a claim, not a gate.
//!
//! Three of the four have a subject that does not exist yet (`crates/core-ffi`
//! in wave 2, `mobile/` in wave 3). They are live from day one and report
//! PENDING with the wave that lands their subject, rather than being written
//! later: a rule added after the code it constrains has to be argued for, and a
//! rule that was always there is just true.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

/// Where SQL is allowed to appear. Everywhere else under `crates/` a SQL
/// keyword in a string literal is a finding (#1020 invariant).
const SQL_ALLOWED_ROOTS: [&str; 4] = [
    "crates/ontology",
    "crates/vault",
    "crates/search",
    "crates/domain",
];

/// `crates/xtask` is exempt from the two source-scanning rules because it
/// **holds their patterns**: the keyword table below and the listener patterns
/// in `listener_hits` are string literals in this very crate, so scanning the
/// gate runner with its own rules would report the rules themselves. The
/// exemption is one named directory, greppable, and the runner ships no product
/// surface — it is not shipped in any artifact and opens no socket.
const RULE_RUNNER: &str = "crates/xtask";

/// The keywords that make a string literal SQL. Uppercase and case-sensitive on
/// purpose: `"delete the draft"` in a copy string is English, `"DELETE FROM"` is
/// a statement, and matching case-insensitively would drown the rule in prose.
const SQL_KEYWORDS: [&str; 6] = [
    "SELECT",
    "INSERT",
    "UPDATE",
    "DELETE",
    "CREATE TABLE",
    "PRAGMA",
];

/// The C ABI's exact symbol count (#1020: `open`, `call`, `next_event`, `free`,
/// `close`). Tighten-only in the sense that matters: it is an equality, so both
/// a sixth symbol and a lost fifth are findings.
const ABI_SYMBOLS: usize = 5;

/// Imports that make a `commonMain` file platform-specific.
const PLATFORM_IMPORT_PREFIXES: [&str; 8] = [
    "android.",
    "androidx.",
    "java.",
    "javax.",
    "kotlin.native.",
    "kotlinx.cinterop",
    "platform.",
    "co.touchlab.",
];

/// One rule's verdict.
pub struct RuleReport {
    pub name: &'static str,
    pub state: RuleState,
    pub findings: Vec<String>,
    /// Anything about the scan a reader needs to make sense of the file count —
    /// notably how many files a rule skipped BY DESIGN. Without it
    /// `sql-confinement` reports "0 files scanned" on a tree full of SQL,
    /// because every one of those files is in an allowed crate, and a reader
    /// cannot tell that from a rule that is silently not running.
    pub note: String,
    /// Lines `cargo xtask rules` prints under a passing rule: known debt a
    /// rule lists, which is not a finding.
    pub details: Vec<String>,
}

pub enum RuleState {
    /// The rule's subject exists and was scanned. Carries the file count.
    Applied(usize),
    /// The rule's subject is not in the tree yet. Carries the wave that lands it.
    Pending(String),
}

impl RuleReport {
    pub(crate) fn applied(name: &'static str, scanned: usize, findings: Vec<String>) -> Self {
        Self {
            name,
            state: RuleState::Applied(scanned),
            findings,
            note: String::new(),
            details: Vec::new(),
        }
    }

    pub(crate) fn with_note(mut self, note: String) -> Self {
        self.note = note;
        self
    }

    pub(crate) fn pending(name: &'static str, reason: &str) -> Self {
        Self {
            name,
            state: RuleState::Pending(reason.to_owned()),
            findings: Vec::new(),
            note: String::new(),
            details: Vec::new(),
        }
    }

    /// The one line this rule prints, whatever its verdict.
    pub fn line(&self) -> String {
        match (&self.state, self.findings.len()) {
            (RuleState::Pending(reason), _) => {
                format!("PENDING {} — {reason}", self.name)
            }
            (RuleState::Applied(scanned), 0) => {
                format!(
                    "ok      {} — {scanned} file(s) scanned, clean{}",
                    self.name, self.note
                )
            }
            (RuleState::Applied(scanned), count) => {
                format!(
                    "FAIL    {} — {count} finding(s) in {scanned} file(s) scanned{}",
                    self.name, self.note
                )
            }
        }
    }
}

/// **The release gateway does not link the test harness** (#1191, E14). The
/// harness spawns a real gateway with knobs no member should ever have (a
/// clock that moves, a disk that reads full), so `server::harness` sits behind
/// the `test-harness` cargo feature, which no default feature, no other
/// feature and no ordinary dependency turns on: only a `[dev-dependencies]`
/// entry may name it.
pub fn gateway_harness_out_of_release(root: &Path) -> RuleReport {
    const NAME: &str = "gateway-harness-out-of-release";
    let gateway = root.join("crates/gateway");
    let (Ok(manifest), Ok(module)) = (
        fs::read_to_string(gateway.join("Cargo.toml")),
        fs::read_to_string(gateway.join("src/server/mod.rs")),
    ) else {
        return RuleReport::pending(NAME, "no crates/gateway yet");
    };
    let mut others = Vec::new();
    for path in source_files(&root.join("crates"), "toml") {
        if path.ends_with("gateway/Cargo.toml") || !path.ends_with("Cargo.toml") {
            continue;
        }
        if let Ok(text) = fs::read_to_string(&path) {
            others.push((relative(root, &path), text));
        }
    }
    let consulted: Vec<(String, String)> = ["store.rs", "http.rs"]
        .iter()
        .filter_map(|file| {
            let path = gateway.join("src/server").join(file);
            fs::read_to_string(&path)
                .ok()
                .map(|text| (relative(root, &path), text))
        })
        .collect();
    let scanned = 2 + others.len() + consulted.len();
    RuleReport::applied(
        NAME,
        scanned,
        harness_leaks(&manifest, &module, &others, &consulted),
    )
}

/// What puts the harness in a release build, as findings.
pub fn harness_leaks(
    gateway_manifest: &str,
    server_module: &str,
    other_manifests: &[(String, String)],
    consulted: &[(String, String)],
) -> Vec<String> {
    const GATE: &str = "#[cfg(feature = \"test-harness\")]";
    let mut findings = Vec::new();
    for module in ["harness", "knobs"] {
        let declaration = format!("pub mod {module};");
        let gated = server_module
            .lines()
            .collect::<Vec<_>>()
            .windows(2)
            .any(|pair| pair[0].trim() == GATE && pair[1].trim() == declaration);
        if !gated {
            findings.push(format!(
                "crates/gateway/src/server/mod.rs: `{declaration}` is not directly behind `{GATE}`"
            ));
        }
    }
    // Where the store and the routes consult the test knobs, the attribute
    // is within a few lines above.
    for (path, text) in consulted {
        let lines: Vec<&str> = text.lines().collect();
        for (index, line) in lines.iter().enumerate() {
            let code = line.trim();
            if code.starts_with("//") || !code.contains("knobs") {
                continue;
            }
            let from = index.saturating_sub(8);
            if !lines[from..=index].iter().any(|above| above.trim() == GATE) {
                findings.push(format!(
                    "{path}:{}: `knobs` is consulted outside `{GATE}`, so the release gateway would carry the test knobs",
                    index + 1
                ));
            }
        }
    }
    findings.extend(feature_mentions(
        "crates/gateway/Cargo.toml",
        gateway_manifest,
        true,
    ));
    for (path, text) in other_manifests {
        findings.extend(feature_mentions(path, text, false));
    }
    findings
}

/// Every line naming `test-harness` outside a `[dev-dependencies]` section.
/// In the gateway's own manifest the feature's definition is the one other
/// line allowed.
fn feature_mentions(path: &str, manifest: &str, own: bool) -> Vec<String> {
    let mut section = String::new();
    let mut found = Vec::new();
    for (index, line) in manifest.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            section = trimmed.to_owned();
            continue;
        }
        if trimmed.starts_with('#') || !trimmed.contains("test-harness") {
            continue;
        }
        let definition = own && section == "[features]" && trimmed.starts_with("test-harness =");
        if section != "[dev-dependencies]" && !definition {
            found.push(format!(
                "{path}:{}: `test-harness` named in {section}; only a dev-dependency may turn it on, so the release gateway cannot link the harness",
                index + 1
            ));
        }
    }
    found
}

/// Every rule, in a stable order.
pub fn all(root: &Path) -> Vec<RuleReport> {
    vec![
        sql_confinement(root),
        abi_symbol_count(root),
        no_listening_socket(root),
        commonmain_no_platform_import(root),
        gateway_harness_out_of_release(root),
        vault_connections_do_not_checkpoint(root),
    ]
    .into_iter()
    .chain(crate::native_rules::all(root))
    .chain(crate::ddl_rules::all(root))
    .chain(crate::lists::all(root))
    .chain([
        crate::page_state::page_state(root),
        crate::room_promises::report(root),
        crate::data_pin::data_pin(root),
        crate::copy_rules::rule_report(root),
        crate::journey_rules::rule_report(root),
        crate::skill_rules::rule_report(root),
    ])
    .collect()
}

/// `cargo xtask rules` — the rules on their own, for the edit-run loop.
pub fn print_report(root: &Path) -> bool {
    let reports = all(root);
    let mut ok = true;
    for report in &reports {
        println!("  {}", report.line());
        for detail in &report.details {
            println!("        {detail}");
        }
        for finding in &report.findings {
            println!("        {finding}");
            ok = false;
        }
    }
    ok
}

/// Render every finding across every rule as one block, for the gate artifact.
pub fn findings_block(reports: &[RuleReport]) -> String {
    let mut out = String::new();
    for report in reports {
        let _ = writeln!(out, "{}", report.line());
        for detail in &report.details {
            let _ = writeln!(out, "    {detail}");
        }
        for finding in &report.findings {
            let _ = writeln!(out, "    {finding}");
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Rule 1 — SQL only under crates/{ontology,vault,search} and crates/domain
// ---------------------------------------------------------------------------

pub fn sql_confinement(root: &Path) -> RuleReport {
    const NAME: &str = "sql-confinement";
    let crates = root.join("crates");
    if !crates.is_dir() {
        return RuleReport::pending(NAME, "no crates/ directory yet");
    }
    let files = source_files(&crates, "rs");
    let mut scanned = 0usize;
    let mut allowed = 0usize;
    let mut exempt = 0usize;
    let mut findings = Vec::new();
    for file in &files {
        let rel = relative(root, file);
        if rel.starts_with(RULE_RUNNER) {
            exempt += 1;
            continue;
        }
        if SQL_ALLOWED_ROOTS
            .iter()
            .any(|allowed_root| rel.starts_with(allowed_root))
        {
            allowed += 1;
            continue;
        }
        scanned += 1;
        let Ok(source) = fs::read_to_string(file) else {
            continue;
        };
        let mut hit = BTreeSet::new();
        for literal in string_literals(&source) {
            for keyword in SQL_KEYWORDS {
                if word_at(&literal, keyword) {
                    hit.insert(keyword);
                }
            }
        }
        if !hit.is_empty() {
            let words: Vec<&str> = hit.into_iter().collect();
            findings.push(format!(
                "{rel}: string literal contains SQL ({}). SQL lives only under {} — a query outside them means a crate reached past its layer (#1020)",
                words.join(", "),
                SQL_ALLOWED_ROOTS.join(", ")
            ));
        }
    }
    RuleReport::applied(NAME, scanned, findings).with_note(format!(
        " ({allowed} in the allowed crates, {exempt} in the rule runner)"
    ))
}

// ---------------------------------------------------------------------------
// Rule 2 — the C ABI exports exactly five symbols
// ---------------------------------------------------------------------------

pub fn abi_symbol_count(root: &Path) -> RuleReport {
    const NAME: &str = "abi-five-symbols";
    let ffi = root.join("crates/core-ffi");
    if !ffi.is_dir() {
        return RuleReport::pending(
            NAME,
            "crates/core-ffi lands in wave 2 lane D; the rule is live and will count then",
        );
    }
    let files = source_files(&ffi, "rs");
    let mut symbols: Vec<String> = Vec::new();
    for file in &files {
        if let Ok(source) = fs::read_to_string(file) {
            symbols.extend(exported_c_symbols(&source));
        }
    }
    symbols.sort();
    let mut findings = Vec::new();
    if symbols.len() != ABI_SYMBOLS {
        findings.push(format!(
            "crates/core-ffi exports {} `extern \"C\"` symbol(s), not {ABI_SYMBOLS}: [{}]. The ABI is open/call/next_event/free/close and nothing else (#1020)",
            symbols.len(),
            symbols.join(", ")
        ));
    }
    RuleReport::applied(NAME, files.len(), findings)
}

/// Every `#[no_mangle] pub extern "C" fn` name in one Rust source file.
///
/// Attribute and signature are on different lines in every real formatting of
/// this, so the scanner looks ahead from the attribute past comments and
/// further attributes to the first signature line.
///
/// The line has to *be* the attribute, not merely mention it. Every export in
/// `crates/core-ffi` carries a ``// SAFETY: `no_mangle` exports this…``
/// comment above its attribute, and a plain substring test counted that
/// comment as a second attribute for the same signature — five exports read as
/// ten, and the rule failed on a clean tree (#1029).
pub fn exported_c_symbols(source: &str) -> Vec<String> {
    let lines: Vec<&str> = source.lines().collect();
    let mut names = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let attribute = line.trim();
        if !(attribute.starts_with("#[") && attribute.contains("no_mangle")) {
            continue;
        }
        for ahead in lines.iter().skip(index + 1).take(6) {
            let trimmed = ahead.trim();
            if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with('#') {
                continue;
            }
            if trimmed.contains("extern \"C\"")
                && let Some(name) = function_name(trimmed)
            {
                names.push(name);
            }
            break;
        }
    }
    names
}

fn function_name(signature: &str) -> Option<String> {
    let after = signature.split("fn ").nth(1)?;
    let name: String = after
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    if name.is_empty() { None } else { Some(name) }
}

// ---------------------------------------------------------------------------
// Rule 3 — nothing but the gateway accepts an inbound connection
// ---------------------------------------------------------------------------

/// THE ONE FILE THAT IS ALLOWED TO ACCEPT, AND WHY.
///
/// The phone is the vault and a client: it opens no inbound socket. The
/// gateway a member runs on their own machine exists to be the thing the
/// phone dials ([#1080](https://github.com/srikanth235/centraid/issues/1080)),
/// so its one listener is the rule's one exemption. A gateway that did not
/// listen would not be a gateway.
///
/// **The rule is pointed, not relaxed.** It still scans every crate, it still
/// scans every other file inside the gateway's own crate — its test harness,
/// its routes, its integration tests — and the exemption is ONE FILE rather
/// than a crate or a directory. A second listener, in that crate or any
/// other, is a finding. That names where the socket is instead of only
/// asserting there is none.
///
/// The rule's subject is the sentence **"the phone dials; it accepts no
/// inbound connection"** (#1029, scope amendment 2026-09-21), and its patterns
/// follow it rather than one transport: see [`listener_hits`].
///
/// A file lands here only with a reason, and
/// [`tests::the_listener_allowlist_has_no_dead_entries`] fails if an entry
/// stops accepting — an exemption nobody is looking at is how the next one gets
/// added quietly.
const LISTENER_ALLOWED: &[(&str, &str)] = &[(
    "crates/gateway/src/server/serve.rs",
    "THE GATEWAY'S LISTENER (#1080). The phone opens a TLS connection \
     straight to the gateway the member runs; this file binds its one TCP \
     port, completes each TLS handshake and answers the LAN's Bonjour \
     queries, and hands every connection to \
     `crates/gateway/src/server/http.rs`, which decides nothing: every \
     rule it serves is `crates/gateway/src/rules`'. The rest of the crate, \
     its harness and its tests are scanned like any other file",
)];

pub fn no_listening_socket(root: &Path) -> RuleReport {
    const NAME: &str = "no-listening-socket";
    let crates = root.join("crates");
    if !crates.is_dir() {
        return RuleReport::pending(NAME, "no crates/ directory yet");
    }
    let files = source_files(&crates, "rs");
    let mut scanned = 0usize;
    let mut exempt = 0usize;
    let mut allowed = 0usize;
    let mut findings = Vec::new();
    for file in &files {
        let rel = relative(root, file);
        if rel.starts_with(RULE_RUNNER) {
            exempt += 1;
            continue;
        }
        if LISTENER_ALLOWED.iter().any(|(path, _)| *path == rel) {
            allowed += 1;
            continue;
        }
        scanned += 1;
        let Ok(source) = fs::read_to_string(file) else {
            continue;
        };
        for (line, pattern) in listener_hits(&source) {
            findings.push(format!(
                "{rel}:{line}: `{pattern}`. The phone dials; it accepts no inbound connection (#1029, scope amendment 2026-09-21). The only thing in this product that accepts one is the gateway a member runs on their own laptop, confined to {} (#1020, #1029 §3)",
                LISTENER_ALLOWED
                    .iter()
                    .map(|(path, _)| *path)
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    RuleReport::applied(NAME, scanned, findings).with_note(format!(
        " ({exempt} in the rule runner, {allowed} named in the listener allowlist)"
    ))
}

/// Every place a source file could accept an inbound connection.
///
/// ## WHAT IS SCANNED, AND WHY EACH PATTERN IS THERE
///
/// | Pattern | What it would be |
/// |---|---|
/// | `TcpListener::bind`, `tokio::net::TcpListener` | a TCP listener, the rule's original subject |
/// | `.alpns(` | a QUIC endpoint offering a protocol for an inbound handshake to negotiate |
/// | `.accept()` | an accept loop, on any carrier |
///
/// The phone's client (`crates/gateway/src/client`) opens a TCP stream to
/// an address and completes a TLS handshake on it, and that is a dialler: it
/// binds no listener, offers nothing to an inbound handshake and accepts
/// nothing. No QUIC stack is linked since #1080 removed the iroh transport;
/// the `.alpns(` pattern stays so that one arriving is a finding rather than a
/// listener this rule cannot see — which is how the rule came to be restated
/// in the first place: a grep for `TcpListener` alone cannot see a QUIC
/// listener at all.
///
/// ## THE `blob-door` ESCAPE HATCH IS GONE, AND IT WAS ALREADY DEAD (#1029 W13)
///
/// This used to skip any hit inside a `#[cfg(feature = "blob-door")]` item,
/// tracked by brace depth, and both the rule's own message and the constitution
/// described the blob door as "the only listener the product may ever have".
/// **No crate in this workspace declares a `blob-door` feature** — `grep -rn
/// blob-door --include=Cargo.toml` is empty — so nothing could be gated by it
/// and the branch exempted nothing. What it did do is stand there as a way to
/// exempt a listener by typing one attribute above it, with no allowlist row,
/// no reason and nobody reading it.
///
/// The rule is stricter without it: the ONE way to land a listener is a row in
/// [`LISTENER_ALLOWED`], which carries a reason and which
/// [`tests::the_listener_allowlist_has_no_dead_entries`] fails on when it stops
/// accepting. An exemption somebody has to write down is an exemption somebody
/// can read.
pub fn listener_hits(source: &str) -> Vec<(usize, &'static str)> {
    const PATTERNS: [&str; 4] = [
        "TcpListener::bind",
        "tokio::net::TcpListener",
        ".alpns(",
        ".accept()",
    ];
    source
        .lines()
        .enumerate()
        .filter_map(|(index, line)| {
            let code = line.split("//").next().unwrap_or(line);
            // One hit per line: `tokio::net::TcpListener::bind(…)` matches two
            // patterns, and one line of code is one finding.
            PATTERNS
                .iter()
                .find(|pattern| code.contains(**pattern))
                .map(|pattern| (index + 1, *pattern))
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Rule — the core owns the vault's checkpoints (#1209, R5)
// ---------------------------------------------------------------------------

/// Where the vault's code opens a database that is not the vault file: its own state, the word
/// index, a test's scratch. Each is a named file with a reason, so an exemption is one somebody
/// wrote down.
const OTHER_DATABASES: [(&str, &str); 2] = [
    (
        "crates/vault/src/backup/state.rs",
        "the backup's device state, `<stem>.state.db`",
    ),
    ("crates/vault/src/words.rs", "the word list's own database"),
];

/// The text that proves a file stops SQLite's own checkpoints on the connection it opens.
const NO_AUTOCHECKPOINT: &str = "\"wal_autocheckpoint\", 0";

/// **Every connection to the vault file sets `wal_autocheckpoint = 0`.** The snapshot reads only the
/// ranges the WAL's frames name (`backup::wal`), which is true only while nothing but the core
/// folds the WAL into the file, after a snapshot. A connection that opened the vault with SQLite's
/// default would checkpoint on its own, and the next snapshot would miss what it moved.
///
/// The rule reads each non-test file of `crates/vault/src` and `crates/core/src` that opens a
/// connection (`Connection::open(`, `Connection::open_with_flags(`; an in-memory database is not
/// the vault) and requires the file to set the pragma, unless it is one of [`OTHER_DATABASES`].
pub fn vault_connections_do_not_checkpoint(root: &Path) -> RuleReport {
    const NAME: &str = "vault-connections-do-not-checkpoint";
    let mut scanned = 0usize;
    let mut findings = Vec::new();
    for dir in ["crates/vault/src", "crates/core/src"] {
        for file in source_files(&root.join(dir), "rs") {
            let rel = relative(root, &file);
            if OTHER_DATABASES.iter().any(|(path, _)| *path == rel) {
                continue;
            }
            let Ok(source) = fs::read_to_string(&file) else {
                continue;
            };
            // Test modules open scratch databases of their own; the rule reads the product code.
            let product = source.split("#[cfg(test)]").next().unwrap_or(&source);
            let opens: Vec<usize> = product
                .lines()
                .enumerate()
                .filter(|(_, line)| {
                    let code = line.split("//").next().unwrap_or(line);
                    code.contains("Connection::open(")
                        || code.contains("Connection::open_with_flags(")
                })
                .map(|(index, _)| index + 1)
                .collect();
            if opens.is_empty() {
                continue;
            }
            scanned += 1;
            if !product.contains(NO_AUTOCHECKPOINT) {
                findings.push(format!(
                    "{rel}:{}: opens a connection to a database but never sets `wal_autocheckpoint = 0`. The core owns the vault's checkpoints (R5): a connection that checkpoints on its own hides pages from the next snapshot's dirty set. Set it on the connection, or name the file in OTHER_DATABASES if it is not the vault",
                    opens[0]
                ));
            }
        }
    }
    RuleReport::applied(NAME, scanned, findings)
}

// ---------------------------------------------------------------------------
// Rule 4 — the JVM binding's commonMain has no platform import
// ---------------------------------------------------------------------------

pub fn commonmain_no_platform_import(root: &Path) -> RuleReport {
    const NAME: &str = "commonmain-no-platform-import";
    // `mobile/core`'s `commonMain` is the ABI binding's shared half: a JNA
    // `Pointer` or a `kotlinx.cinterop` import leaking into it is platform code
    // where only the protocol belongs (#1020 wave 3 lane E). `no-kmp-shared`
    // keeps the deleted `:shared` module deleted (#1135).
    let dir = root.join("mobile/core/src/commonMain");
    if !dir.is_dir() {
        return RuleReport::pending(NAME, "no mobile/core/src/commonMain");
    }
    let files = source_files(&dir, "kt");
    let mut findings = Vec::new();
    for file in &files {
        let rel = relative(root, file);
        let Ok(source) = fs::read_to_string(file) else {
            continue;
        };
        for (line, import) in platform_imports(&source) {
            findings.push(format!(
                "{rel}:{line}: `import {import}` is platform code in commonMain; expect/actual is the seam (#1020)"
            ));
        }
    }
    RuleReport::applied(NAME, files.len(), findings)
}

pub fn platform_imports(source: &str) -> Vec<(usize, String)> {
    let mut hits = Vec::new();
    for (index, line) in source.lines().enumerate() {
        let trimmed = line.trim();
        let Some(target) = trimmed.strip_prefix("import ") else {
            continue;
        };
        let target = target.trim();
        if PLATFORM_IMPORT_PREFIXES
            .iter()
            .any(|prefix| target.starts_with(prefix))
        {
            hits.push((index + 1, target.to_owned()));
        }
    }
    hits
}

// ---------------------------------------------------------------------------
// Shared scanners
// ---------------------------------------------------------------------------

/// Every file with the given extension under `dir`, sorted, skipping build and
/// dependency output so the walk is deterministic and cheap.
pub fn source_files(dir: &Path, extension: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    walk(dir, extension, &mut found);
    found.sort();
    found
}

fn walk(dir: &Path, extension: &str, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if path.is_dir() {
            if matches!(name.as_ref(), "target" | "node_modules" | ".git" | "build") {
                continue;
            }
            walk(&path, extension, out);
        } else if path.extension().is_some_and(|found| found == extension) {
            out.push(path);
        }
    }
}

pub(crate) fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// Every string literal in a Rust source file, with comments excluded.
///
/// Handles `"…"` (with escapes) and raw strings (`r"…"`, `r#"…"#`), and skips
/// line and nested block comments — which is the whole reason the rule reads
/// literals rather than grepping the file: a keyword in a doc comment about SQL
/// is not SQL.
pub fn string_literals(source: &str) -> Vec<String> {
    let bytes = source.as_bytes();
    let mut out = Vec::new();
    let mut index = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'/' if bytes.get(index + 1) == Some(&b'/') => {
                while index < bytes.len() && bytes[index] != b'\n' {
                    index += 1;
                }
            }
            b'/' if bytes.get(index + 1) == Some(&b'*') => {
                index += 2;
                let mut depth = 1usize;
                while index < bytes.len() && depth > 0 {
                    if bytes[index] == b'/' && bytes.get(index + 1) == Some(&b'*') {
                        depth += 1;
                        index += 2;
                    } else if bytes[index] == b'*' && bytes.get(index + 1) == Some(&b'/') {
                        depth -= 1;
                        index += 2;
                    } else {
                        index += 1;
                    }
                }
            }
            b'r' if !is_ident_byte(index.checked_sub(1).map(|prev| bytes[prev])) => {
                if let Some((literal, next)) = raw_string_at(source, index) {
                    out.push(literal);
                    index = next;
                } else {
                    index += 1;
                }
            }
            b'"' => {
                index += 1;
                let start = index;
                while index < bytes.len() {
                    if bytes[index] == b'\\' {
                        index += 2;
                        continue;
                    }
                    if bytes[index] == b'"' {
                        break;
                    }
                    index += 1;
                }
                let end = index.min(bytes.len());
                out.push(source[start..end].to_owned());
                index += 1;
            }
            _ => index += 1,
        }
    }
    out
}

fn is_ident_byte(byte: Option<u8>) -> bool {
    byte.is_some_and(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

/// A raw string starting at `index` (`r`, then `#`s, then `"`), and the byte
/// index just past its terminator.
fn raw_string_at(source: &str, index: usize) -> Option<(String, usize)> {
    let bytes = source.as_bytes();
    let mut cursor = index + 1;
    let mut hashes = 0usize;
    while bytes.get(cursor) == Some(&b'#') {
        hashes += 1;
        cursor += 1;
    }
    if bytes.get(cursor) != Some(&b'"') {
        return None;
    }
    cursor += 1;
    let start = cursor;
    while cursor < bytes.len() {
        if bytes[cursor] == b'"' {
            let mut seen = 0usize;
            let mut after = cursor + 1;
            while seen < hashes && bytes.get(after) == Some(&b'#') {
                seen += 1;
                after += 1;
            }
            if seen == hashes {
                return Some((source[start..cursor].to_owned(), after));
            }
        }
        cursor += 1;
    }
    None
}

/// `needle` appears in `haystack` on word boundaries.
pub fn word_at(haystack: &str, needle: &str) -> bool {
    let bytes = haystack.as_bytes();
    let mut from = 0usize;
    while let Some(offset) = haystack.get(from..).and_then(|rest| rest.find(needle)) {
        let start = from + offset;
        let end = start + needle.len();
        let before_ok = start == 0 || !is_ident_byte(Some(bytes[start - 1]));
        let after_ok = end >= bytes.len() || !is_ident_byte(Some(bytes[end]));
        if before_ok && after_ok {
            return true;
        }
        from = start + 1;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::fixture_dir;

    #[test]
    fn string_literals_skip_comments_and_read_raw_strings() {
        let source = r##"
// SELECT in a line comment is not SQL
/* SELECT in a block comment is not either /* nested */ still not */
fn query() -> &'static str { "SELECT 1" }
fn raw() -> &'static str { r#"INSERT INTO t VALUES (1)"# }
fn escaped() -> &'static str { "a \" quote" }
"##;
        let literals = string_literals(source);
        assert!(literals.iter().any(|literal| literal == "SELECT 1"));
        assert!(
            literals
                .iter()
                .any(|literal| literal == "INSERT INTO t VALUES (1)")
        );
        assert!(literals.iter().any(|literal| literal.contains("quote")));
        assert!(!literals.iter().any(|literal| literal.contains("comment")));
    }

    #[test]
    fn word_boundaries_are_respected() {
        assert!(word_at("SELECT 1", "SELECT"));
        assert!(word_at("x = CREATE TABLE t", "CREATE TABLE"));
        assert!(!word_at("DESELECTED", "SELECT"));
        assert!(!word_at("UPDATED_AT", "UPDATE"));
    }

    // ---- demonstrated reds, one per rule ----

    #[test]
    fn sql_outside_the_allowed_crates_is_caught() {
        let root = fixture_dir("sql-red");
        write(
            &root,
            "crates/net/src/lib.rs",
            "fn q() { let _ = \"SELECT 1 FROM rows\"; }",
        );
        write(
            &root,
            "crates/vault/src/lib.rs",
            "fn q() { let _ = \"SELECT 1 FROM rows\"; }",
        );
        let report = sql_confinement(&root);
        assert_eq!(report.findings.len(), 1, "{:?}", report.findings);
        assert!(report.findings[0].contains("crates/net/src/lib.rs"));
        assert!(report.findings[0].contains("SELECT"));
    }

    #[test]
    fn sql_inside_the_allowed_crates_is_clean() {
        let root = fixture_dir("sql-green");
        write(
            &root,
            "crates/domain/src/lib.rs",
            "fn q() { let _ = \"SELECT 1\"; }",
        );
        write(
            &root,
            "crates/net/src/lib.rs",
            "/// SELECT is discussed here only\nfn q() {}",
        );
        assert!(sql_confinement(&root).findings.is_empty());
    }

    #[test]
    fn a_sixth_abi_symbol_is_caught() {
        let root = fixture_dir("abi-red");
        let mut source = String::new();
        for name in ["open", "call", "next_event", "free", "close", "extra"] {
            source.push_str(&format!(
                "#[no_mangle]\npub extern \"C\" fn centraid_{name}() {{}}\n"
            ));
        }
        write(&root, "crates/core-ffi/src/lib.rs", &source);
        let report = abi_symbol_count(&root);
        assert_eq!(report.findings.len(), 1);
        assert!(report.findings[0].contains("6 `extern \"C\"` symbol(s)"));
    }

    #[test]
    fn exactly_five_abi_symbols_is_clean() {
        let root = fixture_dir("abi-green");
        let mut source = String::new();
        for name in ["open", "call", "next_event", "free", "close"] {
            source.push_str(&format!(
                "#[no_mangle]\npub extern \"C\" fn centraid_{name}() {{}}\n"
            ));
        }
        write(&root, "crates/core-ffi/src/lib.rs", &source);
        assert!(abi_symbol_count(&root).findings.is_empty());
    }

    #[test]
    fn a_safety_comment_naming_the_attribute_is_not_a_second_symbol() {
        // The real `crates/core-ffi/src/lib.rs` shape: a SAFETY comment that
        // spells `no_mangle` sits above the attribute it explains. Counting
        // the comment as an attribute doubled every export (#1029).
        let source = "\
// SAFETY: `no_mangle` exports this under its `centraid_`-prefixed name, which
// is the one the shells link.
#[unsafe(no_mangle)]
pub extern \"C\" fn centraid_open() {}
";
        assert_eq!(
            exported_c_symbols(source),
            vec!["centraid_open".to_string()]
        );
    }

    #[test]
    fn the_abi_rule_is_pending_until_the_crate_lands() {
        let root = fixture_dir("abi-pending");
        write(&root, "crates/net/src/lib.rs", "fn nothing() {}");
        let report = abi_symbol_count(&root);
        assert!(matches!(report.state, RuleState::Pending(_)));
        assert!(report.findings.is_empty());
    }

    /// **EVERY listener is a hit**, including one wearing the retired
    /// `blob-door` attribute — no crate declares that feature, so the branch
    /// that used to exempt it was an escape hatch nothing could reach and
    /// anybody could type (#1029 W13, finding 24). The allowlist is the one way
    /// through, and it has reasons in it.
    #[test]
    fn every_listener_is_a_hit_including_one_wearing_the_retired_attribute() {
        let source = "\
fn open() {
    let _ = TcpListener::bind(\"0.0.0.0:0\");
}
#[cfg(feature = \"blob-door\")]
fn door() {
    let _ = TcpListener::bind(\"0.0.0.0:8443\");
}
";
        let hits = listener_hits(source);
        assert_eq!(hits.len(), 2, "{hits:?}");
        assert_eq!(hits[0].0, 2);
        assert_eq!(hits[1].0, 6);
    }

    #[test]
    fn the_listener_rule_reports_the_file_and_line() {
        let root = fixture_dir("listener-red");
        write(
            &root,
            "crates/net/src/lib.rs",
            "fn serve() {\n    let _ = tokio::net::TcpListener::bind(\"0.0.0.0:1\");\n}\n",
        );
        let report = no_listening_socket(&root);
        assert_eq!(report.findings.len(), 1);
        assert!(report.findings[0].contains("crates/net/src/lib.rs:2"));
    }

    /// THE ALLOWLIST IS ONE FILE, NOT A CRATE (#1080). `serve.rs` binds and
    /// accepts; the same lines anywhere else in the gateway's crate — the test
    /// harness, a route, an integration test — are findings, which is the
    /// property that makes this a pointed rule rather than a relaxed one.
    #[test]
    fn a_second_listener_in_the_gateway_crate_is_still_caught() {
        let root = fixture_dir("listener-gateway");
        write(
            &root,
            "crates/gateway/src/server/serve.rs",
            "async fn bind() {\n    let _ = TcpListener::bind(\"0.0.0.0:8443\").await;\n    \
             let _ = listener.accept().await;\n}\n",
        );
        for sneaky in [
            "crates/gateway/src/server/harness.rs",
            "crates/gateway/tests/conformance_wire.rs",
        ] {
            write(
                &root,
                sneaky,
                "async fn other() {\n    let _ = tokio::net::TcpListener::bind(\"127.0.0.1:0\").await;\n}\n",
            );
        }
        let report = no_listening_socket(&root);
        assert_eq!(report.findings.len(), 2, "{:?}", report.findings);
        assert!(
            report.findings[0].contains("crates/gateway/src/server/harness.rs:2"),
            "{:?}",
            report.findings
        );
        assert!(
            report.findings[1].contains("crates/gateway/tests/conformance_wire.rs:2"),
            "{:?}",
            report.findings
        );
    }

    /// THE RESTATED RULE'S OWN TEST (#1029, scope amendment 2026-09-21).
    ///
    /// "The phone dials; it accepts no inbound connection." A phone-side
    /// endpoint that **offers an ALPN** or **calls `accept`** is doing the two
    /// things an endpoint has to do on purpose to become a listener, and each
    /// is a finding even though neither is a `TcpListener`.
    #[test]
    fn a_phone_endpoint_that_offers_an_alpn_or_accepts_is_a_finding() {
        for (what, line) in [
            (
                "offering an ALPN",
                "    let endpoint = Endpoint::builder(presets::N0).alpns(vec![ALPN.to_vec()]);",
            ),
            (
                "calling accept",
                "    while let Some(incoming) = endpoint.accept().await {}",
            ),
        ] {
            let root = fixture_dir(&format!("listener-client-{}", what.replace(' ', "-")));
            write(
                &root,
                "crates/core/src/phone/link.rs",
                &format!("async fn dial() {{\n{line}\n}}\n"),
            );
            let report = no_listening_socket(&root);
            assert_eq!(
                report.findings.len(),
                1,
                "{what} went unnoticed: {:?}",
                report.findings
            );
            assert!(
                report.findings[0].contains("crates/core/src/phone/link.rs:2"),
                "{:?}",
                report.findings
            );
            assert!(
                report.findings[0].contains("accepts no inbound connection"),
                "the finding must say what the rule is: {:?}",
                report.findings
            );
        }
    }

    /// AND THE SHAPE THE PHONE ACTUALLY TAKES IS CLEAN. A TCP stream to an
    /// address and a TLS handshake on it is a dialler — a rule that called it
    /// a listener would be a rule nobody could ship the phone under.
    #[test]
    fn a_dial_only_client_is_not_a_listener() {
        let root = fixture_dir("listener-client-green");
        write(
            &root,
            "crates/core/src/phone/link.rs",
            "async fn dial() {\n    let stream = TcpStream::connect(addr).await?;\n    \
             connector.connect(server_name, stream).await\n}\n",
        );
        assert!(
            no_listening_socket(&root).findings.is_empty(),
            "a dialler is not a listener"
        );
    }

    /// An allowlisted file that stopped accepting is an exemption nobody is
    /// looking at, which is how the next one gets added quietly.
    #[test]
    fn a_vault_connection_that_checkpoints_on_its_own_is_caught() {
        let root = fixture_dir("autocheckpoint-red");
        write(
            &root,
            "crates/vault/src/file.rs",
            "fn open() { let c = Connection::open(path); c.pragma_update(None, \"wal_autocheckpoint\", 0); }",
        );
        write(
            &root,
            "crates/core/src/phone.rs",
            "fn peek() { let c = rusqlite::Connection::open(vault_file); }\n#[cfg(test)]\nmod t { fn x() { Connection::open(a); } }",
        );
        write(
            &root,
            "crates/vault/src/backup/state.rs",
            "fn state() { Connection::open(path); }",
        );
        let report = vault_connections_do_not_checkpoint(&root);
        assert_eq!(report.findings.len(), 1, "{:?}", report.findings);
        assert!(report.findings[0].contains("crates/core/src/phone.rs:1"));
        assert!(
            matches!(report.state, RuleState::Applied(2)),
            "the vault's own and the offender"
        );
    }

    #[test]
    fn the_listener_allowlist_has_no_dead_entries() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .expect("the workspace root resolves");
        for (path, reason) in LISTENER_ALLOWED {
            let source = fs::read_to_string(root.join(path))
                .unwrap_or_else(|error| panic!("{path} is allowlisted and unreadable: {error}"));
            assert!(
                !listener_hits(&source).is_empty(),
                "{path} no longer accepts an inbound connection; drop its allowlist entry ({reason})"
            );
        }
    }

    #[test]
    fn a_platform_import_in_commonmain_is_caught() {
        let root = fixture_dir("commonmain-red");
        write(
            &root,
            "mobile/core/src/commonMain/kotlin/Money.kt",
            "package money\n\nimport android.os.Bundle\nimport kotlin.time.Duration\n",
        );
        let report = commonmain_no_platform_import(&root);
        assert_eq!(report.findings.len(), 1, "{:?}", report.findings);
        assert!(report.findings[0].contains("android.os.Bundle"));
    }

    #[test]
    fn commonmain_without_platform_imports_is_clean() {
        let root = fixture_dir("commonmain-green");
        write(
            &root,
            "mobile/core/src/commonMain/kotlin/Money.kt",
            "package money\n\nimport kotlinx.coroutines.flow.StateFlow\n",
        );
        assert!(commonmain_no_platform_import(&root).findings.is_empty());
    }

    #[test]
    fn a_harness_that_could_reach_the_release_gateway_is_caught() {
        let gated = "mod x;\n#[cfg(feature = \"test-harness\")]\npub mod harness;\n#[cfg(feature = \"test-harness\")]\npub mod knobs;\n";
        let manifest = "[features]\ndefault = [\"server\"]\ntest-harness = [\"server\"]\n[dev-dependencies]\ncentraid-gateway = { path = \".\", features = [\"test-harness\"] }\n";
        assert!(harness_leaks(manifest, gated, &[], &[]).is_empty());
        let ungated = "pub mod harness;\n";
        assert_eq!(harness_leaks(manifest, ungated, &[], &[]).len(), 2);
        let leaky_store = vec![(
            "store.rs".to_owned(),
            "fn stage() {\n    if self.knobs.full {}\n}\n".to_owned(),
        )];
        assert_eq!(harness_leaks(manifest, gated, &[], &leaky_store).len(), 1);
        let gated_store = vec![(
            "store.rs".to_owned(),
            "fn stage() {\n    #[cfg(feature = \"test-harness\")]\n    if self.knobs.full {}\n}\n"
                .to_owned(),
        )];
        assert!(harness_leaks(manifest, gated, &[], &gated_store).is_empty());
        let default_on =
            "[features]\ndefault = [\"server\", \"test-harness\"]\ntest-harness = [\"server\"]\n";
        assert_eq!(harness_leaks(default_on, gated, &[], &[]).len(), 1);
        let ordinary = ("crates/core/Cargo.toml".to_owned(), "[dependencies]\ncentraid-gateway = { path = \"../gateway\", features = [\"test-harness\"] }\n".to_owned());
        assert_eq!(harness_leaks(manifest, gated, &[ordinary], &[]).len(), 1);
        let dev = ("crates/core/Cargo.toml".to_owned(), "[dev-dependencies]\ncentraid-gateway = { path = \"../gateway\", features = [\"test-harness\"] }\n".to_owned());
        assert!(harness_leaks(manifest, gated, &[dev], &[]).is_empty());
    }

    fn write(root: &Path, relative: &str, contents: &str) {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().expect("a parent")).expect("create fixture dirs");
        fs::write(path, contents).expect("write fixture");
    }
}
