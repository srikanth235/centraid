//! GitHub Actions pins and workflow policy.

use std::fs;
use std::path::Path;

use anyhow::{Context, Result};

/// What a gate step needs to report: a verdict and one line.
pub struct Verdict {
    pub ok: bool,
    pub line: String,
    /// Every finding, for the artifact file.
    pub findings: Vec<String>,
}

/// Every `uses:` under `.github/` names a local action (`./…`) or pins a
/// 40-hex commit SHA. A tag is mutable, so a tag pin hands the step to
/// whoever can move the tag; Dependabot keeps the SHAs current.
pub fn action_pins(root: &Path) -> Result<Verdict> {
    let mut files = Vec::new();
    collect_yaml(&root.join(".github"), &mut files)?;
    files.sort();
    let mut findings = Vec::new();
    for file in &files {
        let text = fs::read_to_string(file).with_context(|| format!("read {}", file.display()))?;
        let name = file
            .strip_prefix(root)
            .unwrap_or(file)
            .to_string_lossy()
            .replace('\\', "/");
        for (index, line) in text.lines().enumerate() {
            let line = line.trim_start().trim_start_matches("- ");
            let Some(reference) = line.strip_prefix("uses:") else {
                continue;
            };
            let reference = reference
                .split('#')
                .next()
                .unwrap_or_default()
                .trim()
                .trim_matches(|c| c == '"' || c == '\'');
            if reference.starts_with("./") {
                continue;
            }
            let pinned = reference.rsplit_once('@').is_some_and(|(_, sha)| {
                sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit())
            });
            if !pinned {
                findings.push(format!(
                    "{name}:{}: `{reference}` is not pinned to a commit SHA",
                    index + 1
                ));
            }
        }
    }
    let line = format!(
        "{} YAML file(s) under .github, every action SHA-pinned",
        files.len()
    );
    Ok(Verdict {
        ok: findings.is_empty(),
        line: if findings.is_empty() {
            line
        } else {
            format!("{} unpinned action(s)", findings.len())
        },
        findings,
    })
}

fn collect_yaml(dir: &Path, out: &mut Vec<std::path::PathBuf>) -> Result<()> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_yaml(&path, out)?;
        } else if path
            .extension()
            .is_some_and(|end| end == "yml" || end == "yaml")
        {
            out.push(path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("a scratch tree");
        fs::create_dir_all(dir.path().join(".github/workflows")).unwrap();
        dir
    }

    #[test]
    fn a_tag_pinned_action_is_a_finding_and_a_sha_or_local_one_is_not() {
        let dir = scratch();
        fs::write(
            dir.path().join(".github/workflows/a.yml"),
            "jobs:\n  a:\n    steps:\n      - uses: actions/checkout@v4\n      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1\n      - uses: ./.github/actions/setup\n",
        )
        .unwrap();
        let verdict = action_pins(dir.path()).unwrap();
        assert!(!verdict.ok);
        assert_eq!(verdict.findings.len(), 1, "{:?}", verdict.findings);
        assert!(
            verdict.findings[0].contains("a.yml:4"),
            "{:?}",
            verdict.findings
        );
    }
}
