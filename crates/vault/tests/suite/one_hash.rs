//! ONE HASH: `sha256` appears in the Rust tree only where an allowlist says why
//! (#1025 S4, D-1025-S4-1/-5).
//!
//! The defect S4 closed was the native-host stage door computing SHA-256 over a
//! capture and handing it to a column the vault keeps UNIQUE on BLAKE3. Its
//! other half, *every writer of a hash column goes through `content_digest`*, is
//! now the schema's: every column that holds a hash is a foreign key into
//! `blob(hash)` (`tests/commitments.rs`), whose CHECK refuses anything but 64
//! lowercase hex, so a writer cannot file a second name for one photograph
//! without the engine refusing it.
//!
//! The allowlist is tiny and each entry carries its reason, because an
//! allowlist without reasons is a place to hide the next one. The scan is not
//! clever, and that is the point: a clever scan is one somebody silences.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the repository root resolves")
}

fn crates_root() -> PathBuf {
    repository_root().join("crates")
}

/// Every root of Rust source this repository ships.
///
/// One root, `crates/`, since the hosted adapter left (#1029, scope amendment
/// 2026-09-21). A file under it is named in the allowlist by its path from the
/// repository root.
fn source_roots() -> Vec<PathBuf> {
    vec![crates_root()]
}

fn rust_files() -> Vec<PathBuf> {
    let mut found = Vec::new();
    for root in source_roots() {
        walk(&root, &mut found);
    }
    found.sort();
    assert!(found.len() > 200, "only {} files were scanned", found.len());
    found
}

fn walk(dir: &Path, into: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            // `target/` is build output and is not source anybody wrote.
            if path.file_name().is_some_and(|name| name == "target") {
                continue;
            }
            walk(&path, into);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            into.push(path);
        }
    }
}

/// A file's name as the allowlist spells it.
///
/// Under `crates/` the prefix is stripped, which is what every existing entry
/// was written against; anywhere else — `gateway/`, today — the path is relative
/// to the repository root, so the two roots cannot collide on a name.
fn relative(path: &Path) -> String {
    path.strip_prefix(crates_root())
        .or_else(|_| path.strip_prefix(repository_root()))
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

// ------------------------------------------------------ THE WRITER SWEEP ----

/// Where `sha256` may still appear under `crates/`, and why.
///
/// Three crates and one reason wearing three coats — "somebody else's
/// protocol", in each case a protocol whose hash is fixed by its own
/// specification and cannot be restated in BLAKE3 without ceasing to be that
/// protocol:
const SHA256_ALLOWED: &[(&str, &str)] = &[
    (
        "core/src/assist/asset.rs",
        "the digest of the two model files the chat downloads is SHA-256 because \
         that is what their publisher states for them (Hugging Face's LFS object \
         id): the value is someone else's, checked against the bytes that arrived. \
         It names nothing inside a vault, and no digest Centraid defines for itself \
         is SHA-256",
    ),
    (
        "core/src/assist/files.rs",
        "carries `AssistFile.sha256` from `asset.rs` to the shell, which hashes the \
         file that arrived, and its tests build a model record whose digests are the \
         published files' SHA-256; same reason as `asset.rs`",
    ),
    (
        "core/src/locker_fill/passkey.rs",
        "WebAuthn fixes SHA-256 for the client data hash, the relying party id hash \
         and the ES256 signature, and the website checks all three. It names nothing \
         inside a vault",
    ),
    (
        "core/tests/suite/locker_fill.rs",
        "plays the website that checks a passkey's answer, with another library; same \
         reason as `core/src/locker_fill/passkey.rs`",
    ),
    (
        "core/src/locker_fill/browsers.rs",
        "writes the list of trusted browsers Android's credential library reads, whose own \
         key is `cert_fingerprint_sha256`: the digest is Android's, of the certificate an \
         app is signed by. It hashes nothing",
    ),
    (
        "vault/src/commands/locker/addresses.rs",
        "says in two comments that Android names an app by the SHA-256 of its signing \
         certificate, which a saved `androidapp://` address carries; same reason as \
         `core/src/locker_fill/browsers.rs`. It hashes nothing",
    ),
    (
        "assist/tests/suite/model_record.rs",
        "tests the model record, whose digest is the published file's SHA-256; same \
         reason as `assist/src/record.rs`",
    ),
    (
        "screens/tests/suite/room_chat_live.rs",
        "builds model records whose digests are the published files' SHA-256 to \
         drive Chat's update and update-needed states; same reason as \
         `assist/tests/suite/model_record.rs`. It hashes nothing inside a vault",
    ),
    (
        "xtask/src/dev_paths.rs",
        "names the environment variable a developer sets to the published SHA-256 of a \
         local model file; same reason as `assist/src/record.rs`",
    ),
    (
        "xtask/src/main.rs",
        "documents the `model-pin` command, which writes the published model file's \
         SHA-256 (the digest its publisher states) into the record; same reason as \
         `assist/src/record.rs`",
    ),
    (
        "xtask/src/model_fake.rs",
        "`cargo xtask model-fake` stages stand-in model files with a record whose \
         digests are SHA-256, the digest the publisher states for a model file; \
         same reason as `xtask/src/model_pin.rs`. It hashes nothing inside a vault",
    ),
    (
        "xtask/src/model_pin.rs",
        "`cargo xtask model-pin` computes the SHA-256 of the model file you name for \
         the record, the digest the publisher states for it; same reason as \
         `assist/src/record.rs`. It hashes nothing inside a vault",
    ),
    (
        "xtask/src/artifact.rs",
        "`cargo xtask artifact-key` hashes the tree into a GitHub Actions cache \
         key. It names nothing inside a vault and GitHub's cache is not ours",
    ),
    (
        "assist/src/bundle.rs",
        "the bundle manifest pins each model file by the SHA-256 its publisher states for it (`AssetPin.sha256`), and the adapter lineage carries that base digest; same reason as `core/src/assist/asset.rs`. It hashes nothing inside a vault",
    ),
    (
        "assist-llama/src/adapter.rs",
        "reads and checks the `centraid.base_sha256` and `centraid.dataset_sha256` keys of an adapter's GGUF metadata, where the trainer recorded the base model's published SHA-256; same reason as `assist/src/bundle.rs`",
    ),
    (
        "assist-llama/src/cartridge.rs",
        "keys a saved prompt snapshot by the base and adapter model files' published SHA-256 (`base_sha256`, `adapter_sha256`), so a snapshot never outlives the files it was made with; same reason as `assist/src/bundle.rs`",
    ),
    (
        "assist-llama/src/engine.rs",
        "finds the loaded model files in the bundle by their published SHA-256 file names and builds the cartridge key from them; same reason as `assist/src/bundle.rs`",
    ),
    (
        "assist-llama/src/generate.rs",
        "its tests build a cartridge key whose digests are model files' published SHA-256; same reason as `assist-llama/src/cartridge.rs`",
    ),
    (
        "assist/src/model.rs",
        "declares the cartridge key's `base_sha256` and `adapter_sha256` fields, the model files' published SHA-256; same reason as `assist-llama/src/cartridge.rs`",
    ),
    (
        "assist/tests/suite/multiturn_sets.rs",
        "its fixtures fill the cartridge key's SHA-256 fields with placeholders; same reason as `assist-llama/src/cartridge.rs`",
    ),
    (
        "screens/src/room/chat_live.rs",
        "hands the shell the model file's published SHA-256 (`AssistFile.sha256`) it verifies the download against; same reason as `core/src/assist/files.rs`",
    ),
    (
        "xtask/src/assist_drift.rs",
        "`cargo xtask assist-drift` compares an adapter's recorded base SHA-256 with the one the model manifest pins, both the publisher's digest; same reason as `assist/src/bundle.rs`",
    ),
];

/// `sha256` survives in exactly the places that wrote down why.
///
/// The scan matches case-insensitively and takes `SHA-256` and `SHA256` too, so
/// prose cannot re-introduce the ambiguity the rename removed. A file that
/// EXPLAINS the supersession is allowed to name the old function — the marker is
/// `#1025 S4` or `D-1025-S4`, which is a citation a reader can follow, not a
/// silencer.
#[test]
fn sha256_appears_only_where_an_allowlist_says_why() {
    let allowed: BTreeSet<&str> = SHA256_ALLOWED.iter().map(|(file, _)| *file).collect();
    let mut findings: Vec<String> = Vec::new();

    for path in rust_files() {
        let file = relative(&path);
        if allowed.contains(file.as_str()) {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("a source file reads");
        for (number, line) in text.lines().enumerate() {
            let lowered = line.to_ascii_lowercase().replace('-', "");
            if !lowered.contains("sha256") {
                continue;
            }
            // A line that CITES the ruling is explaining the move, not making
            // it. So is a whole file that does: the explanations run to several
            // lines and a per-line marker would be noise.
            if line.contains("#1025 S4")
                || line.contains("D-1025-S4")
                || text.contains("#1025 S4")
                || text.contains("D-1025-S4")
            {
                continue;
            }
            findings.push(format!("{file}:{}: {}", number + 1, line.trim()));
        }
    }

    assert!(
        findings.is_empty(),
        "ONE HASH (#1025 S4, D-1025-S4-5). These lines name SHA-256 outside the \
         allowlist and without citing the ruling that superseded it. Move the \
         site to BLAKE3, or — if it is genuinely somebody else's protocol — add \
         the file to SHA256_ALLOWED with the reason:\n{}",
        findings.join("\n")
    );
}

/// The allowlist names files that exist and that still mention SHA-256.
///
/// An allowlist entry for a file that stopped needing one is an exemption
/// nobody is looking at.
#[test]
fn every_allowlisted_file_still_needs_its_exemption() {
    for (file, reason) in SHA256_ALLOWED {
        // A `gateway/…` entry is relative to the repository root; everything
        // else is relative to `crates/`. See `relative`.
        let path = if file.starts_with("gateway/") {
            repository_root().join(file)
        } else {
            crates_root().join(file)
        };
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("{file} is allowlisted and unreadable: {error}"));
        assert!(
            text.to_ascii_lowercase()
                .replace('-', "")
                .contains("sha256"),
            "{file} no longer names SHA-256; drop its allowlist entry ({reason})"
        );
    }
}
