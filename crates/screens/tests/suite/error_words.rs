//! What reaches a member when something fails: a plain sentence, with the technical detail kept
//! beside it for logs.

use centraid_vault::CommandStatus;
use serde_json::{Value, json};

use crate::room_support::phone;

fn refusal(handle: &centraid_core::Handle, name: &str, input: &Value) -> (String, String) {
    let outcome = handle
        .command(name, input, &format!("{name}/{input}"))
        .expect("the command answers");
    assert_ne!(outcome.status, CommandStatus::Executed, "{name} {input}");
    (
        outcome.reason.expect("a refusal says why"),
        outcome.detail.unwrap_or_default(),
    )
}

#[test]
fn a_refused_command_says_a_sentence_and_keeps_the_detail() {
    let dir = tempfile::tempdir().expect("temp dir");
    let handle = phone(dir.path(), "error-words");

    let (reason, detail) = refusal(
        &handle,
        "account.add",
        &json!({ "title": "a".repeat(81), "type": "cash" }),
    );
    assert_eq!(reason, centraid_vault::error::TOO_LONG);
    assert!(detail.contains("/title"), "{detail}");

    let (reason, detail) = refusal(
        &handle,
        "account.add",
        &json!({ "title": "Cash", "type": "cash", "no_such_field": true }),
    );
    assert_eq!(reason, centraid_vault::error::COULD_NOT_SAVE);
    assert!(detail.contains("no_such_field"), "{detail}");

    let (reason, detail) = refusal(
        &handle,
        "account.add",
        &json!({ "id": "not-an-id", "title": "Cash", "type": "cash" }),
    );
    assert_eq!(reason, centraid_vault::error::COULD_NOT_SAVE);
    assert!(!detail.is_empty());

    let (reason, _) = refusal(
        &handle,
        "event.propose",
        &json!({
            "title": "Lunch",
            "starts": "2026-11-26T13:00",
            "ends": "2026-11-26T12:00",
            "zone": "Europe/Paris",
        }),
    );
    assert_eq!(reason, "An event must end after it starts.");
}

#[test]
fn no_shared_sentence_reads_like_a_log_line() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files: Vec<_> = std::fs::read_dir(root.join("src/strings"))
        .expect("the catalogs")
        .map(|entry| entry.expect("a catalog").path())
        .collect();
    files.push(root.join("../core/src/words.rs"));
    let mut read = 0;
    let mut bad = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file).expect("a catalog reads");
        for line in text.lines().map(str::trim_start) {
            if !(line.starts_with("plain ") || line.starts_with("counted ")) {
                continue;
            }
            read += 1;
            let said = without_holes(line.split_once('=').expect("an entry").1);
            let lower = said.to_lowercase();
            let snake = said
                .as_bytes()
                .windows(3)
                .any(|w| w[1] == b'_' && w[0].is_ascii_alphabetic() && w[2].is_ascii_alphabetic());
            if said.contains('`')
                || snake
                || ["could not be", "invalid", "refused"]
                    .iter()
                    .any(|word| lower.contains(word))
            {
                bad.push(line.to_owned());
            }
        }
    }
    assert!(read > 1000, "only {read} entries were read");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

fn without_holes(text: &str) -> String {
    let mut depth = 0;
    text.chars()
        .filter(|c| {
            match c {
                '{' => depth += 1,
                '}' => depth -= 1,
                _ => return depth == 0,
            }
            false
        })
        .collect()
}
