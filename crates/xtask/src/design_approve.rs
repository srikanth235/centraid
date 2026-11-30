//! `design/mockups/APPROVED.toml`: the SHA-256 of each light board the owner has approved
//! (#1214). `cargo xtask design --approve <Name>…` records a board's hash; `--check` fails on a
//! board that changed since, a light board with no entry, and an entry with no board. Until the
//! first approval writes the file, there is nothing to hold the boards to.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};

use crate::design_render::light_boards;

const MOCKUPS: &str = "design/mockups";
const FILE: &str = "APPROVED.toml";
const HEADER: &str = "# The SHA-256 of each light board as the owner approved it. Written by\n# `cargo xtask design --approve <Name>…`; `cargo xtask design --check` fails when a board differs.\n";

fn hash(dir: &Path, name: &str) -> Result<String> {
    let path = dir.join(format!("{name}.dc.html"));
    let bytes = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
    Ok(Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

fn load(dir: &Path) -> Result<Option<BTreeMap<String, String>>> {
    let path = dir.join(FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).with_context(|| format!("reading {}", path.display())),
    };
    #[derive(serde::Deserialize)]
    struct Approved {
        #[serde(default)]
        boards: BTreeMap<String, String>,
    }
    let parsed: Approved =
        toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
    Ok(Some(parsed.boards))
}

fn write(dir: &Path, boards: &BTreeMap<String, String>) -> Result<()> {
    let mut text = format!("{HEADER}\n[boards]\n");
    for (name, sha) in boards {
        text.push_str(&format!("{name} = \"{sha}\"\n"));
    }
    std::fs::write(dir.join(FILE), text)?;
    Ok(())
}

/// Every way the boards differ from `APPROVED.toml`; empty when the file is absent.
///
/// # Errors
/// An unreadable board, `canvas.json` or `APPROVED.toml`.
pub fn check(root: &Path) -> Result<Vec<String>> {
    check_dir(&root.join(MOCKUPS))
}

fn check_dir(dir: &Path) -> Result<Vec<String>> {
    let Some(approved) = load(dir)? else {
        return Ok(Vec::new());
    };
    let boards = light_boards(dir)?;
    let mut problems = Vec::new();
    for board in &boards {
        match approved.get(&board.name) {
            None => problems.push(format!("{}: not approved", board.name)),
            Some(sha) if *sha != hash(dir, &board.name)? => {
                problems.push(format!("{}: changed since it was approved", board.name));
            }
            Some(_) => {}
        }
    }
    for name in approved.keys() {
        if !boards.iter().any(|b| &b.name == name) {
            problems.push(format!(
                "{name}: approved, but there is no such light board"
            ));
        }
    }
    Ok(problems)
}

/// Record the current hash of each named light board, and drop entries whose board is gone.
///
/// # Errors
/// A name that is not a light board, or an unwritable file.
pub fn approve(root: &Path, names: &[String]) -> Result<()> {
    approve_dir(&root.join(MOCKUPS), names)
}

fn approve_dir(dir: &Path, names: &[String]) -> Result<()> {
    let boards = light_boards(dir)?;
    let mut approved = load(dir)?.unwrap_or_default();
    approved.retain(|name, _| boards.iter().any(|b| &b.name == name));
    for name in names {
        let name = name.strip_suffix(".dc.html").unwrap_or(name);
        if !boards.iter().any(|b| b.name == name) {
            bail!("{name} is not a light board in canvas.json");
        }
        approved.insert(name.to_owned(), hash(dir, name)?);
    }
    write(dir, &approved)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> tempfile::TempDir {
        let tmp = tempfile::tempdir().unwrap();
        let canvas = r#"{"boards":{
            "A.dc.html":{"page":"light","w":390,"h":844},
            "B.dc.html":{"page":"light","w":390,"h":844},
            "ADark.dc.html":{"page":"dark","w":390,"h":844}}}"#;
        std::fs::write(tmp.path().join("canvas.json"), canvas).unwrap();
        for name in ["A", "B", "ADark"] {
            std::fs::write(tmp.path().join(format!("{name}.dc.html")), name).unwrap();
        }
        tmp
    }

    #[test]
    fn without_the_file_every_board_passes() {
        let tmp = tree();
        assert!(check_dir(tmp.path()).unwrap().is_empty());
    }

    #[test]
    fn an_approved_board_passes_until_it_changes() {
        let tmp = tree();
        approve_dir(tmp.path(), &["A".into(), "B.dc.html".into()]).unwrap();
        assert!(check_dir(tmp.path()).unwrap().is_empty());
        let text = std::fs::read_to_string(tmp.path().join(FILE)).unwrap();
        assert!(text.contains("A = \""), "{text}");
        assert!(!text.contains("ADark"), "{text}");

        std::fs::write(tmp.path().join("A.dc.html"), "A, edited").unwrap();
        assert_eq!(
            check_dir(tmp.path()).unwrap(),
            ["A: changed since it was approved"]
        );
        approve_dir(tmp.path(), &["A".into()]).unwrap();
        assert!(check_dir(tmp.path()).unwrap().is_empty());
    }

    #[test]
    fn an_unlisted_board_and_a_stale_entry_both_fail() {
        let tmp = tree();
        approve_dir(tmp.path(), &["A".into()]).unwrap();
        assert_eq!(check_dir(tmp.path()).unwrap(), ["B: not approved"]);
        let text = std::fs::read_to_string(tmp.path().join(FILE)).unwrap();
        std::fs::write(tmp.path().join(FILE), format!("{text}Gone = \"00\"\n")).unwrap();
        assert!(
            check_dir(tmp.path())
                .unwrap()
                .contains(&"Gone: approved, but there is no such light board".to_owned())
        );
        approve_dir(tmp.path(), &["B".into()]).unwrap();
        assert!(check_dir(tmp.path()).unwrap().is_empty());
    }

    #[test]
    fn approving_a_name_that_is_not_a_light_board_fails() {
        let tmp = tree();
        assert!(approve_dir(tmp.path(), &["ADark".into()]).is_err());
        assert!(!tmp.path().join(FILE).exists());
    }
}
