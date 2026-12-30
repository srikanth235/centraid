//! THE ONE SITE THAT UNESCAPES. The model reads vault and OCR text with its special tokens broken
//! by a zero-width space, and may echo a name back that way; the turn engine undoes the break on
//! the model's output once, before `parse_statement`.

use std::path::{Path, PathBuf};

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path
                .file_name()
                .is_some_and(|n| n == "tests" || n == "target")
            {
                continue;
            }
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// The non-test text of a source file: everything before its `#[cfg(test)]` module.
fn product(path: &Path) -> String {
    let text = std::fs::read_to_string(path).unwrap();
    match text.find("#[cfg(test)]") {
        Some(at) => text[..at].to_owned(),
        None => text,
    }
}

fn callers(needle: &str) -> Vec<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = Vec::new();
    for krate in ["assist", "core", "screens", "vault"] {
        sources(&root.join(krate).join("src"), &mut files);
    }
    let mut found: Vec<String> = files
        .iter()
        .filter(|path| product(path).contains(needle))
        .map(|path| {
            path.strip_prefix(&root)
                .unwrap()
                .components()
                .collect::<PathBuf>()
                .display()
                .to_string()
        })
        .collect();
    found.sort();
    found
}

#[test]
fn only_the_turn_engine_hands_model_text_to_parse_statement() {
    let allowed = ["assist/src/parse.rs", "assist/src/turn.rs"];
    let found = callers("parse_statement(");
    let unexpected: Vec<&String> = found
        .iter()
        .filter(|f| !allowed.contains(&f.as_str()))
        .collect();
    assert!(
        unexpected.is_empty(),
        "parse_statement( is reached from {unexpected:?}: model text must go through turn.rs's one unescape site"
    );
}

#[test]
fn the_turn_engine_unescapes_before_parsing_statement() {
    let turn = product(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src/turn.rs"));
    let unescape = turn
        .find("escape::unescape(&generated.text)")
        .expect("turn.rs unescapes the model's output");
    let parse = turn
        .find("parse_statement(&unescaped)")
        .expect("turn.rs parses the unescaped output");
    assert!(unescape < parse);
    assert!(
        !turn.contains("parse_statement(&generated.text)"),
        "raw model output must never bypass escape::unescape"
    );
    assert_eq!(
        turn.matches("escape::unescape(").count(),
        1,
        "one site undoes the break"
    );
}
