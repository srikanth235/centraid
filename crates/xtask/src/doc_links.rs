use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::process::Command;

use anyhow::{Context as _, Result, anyhow};

/// A path component that marks a build or dependency tree, never documentation.
const SKIPPED_COMPONENTS: [&str; 4] = ["node_modules", "target", ".git", "dist"];

#[derive(Debug, PartialEq, Eq)]
pub struct Finding {
    pub file: String,
    pub line: usize,
    pub dest: String,
    pub why: String,
}

impl Finding {
    /// `file:line: (destination) why` — the shape an editor can jump to.
    pub fn render(&self) -> String {
        format!("{}:{}: ({}) {}", self.file, self.line, self.dest, self.why)
    }
}

#[derive(Debug, Default)]
pub struct Report {
    pub files: usize,
    pub links: usize,
    pub anchors: usize,
    pub findings: Vec<Finding>,
}

impl Report {
    /// The block printed on failure and written to `findings.txt`.
    pub fn block(&self) -> String {
        let mut out = String::new();
        for finding in &self.findings {
            let _ = writeln!(out, "{}", finding.render());
        }
        out
    }

    pub fn summary(&self) -> String {
        format!(
            "{} markdown/rule file(s), {} relative link(s), {} anchor(s)",
            self.files, self.links, self.anchors
        )
    }
}

/// Check the repository at `root`.
pub fn check(root: &Path) -> Result<Report> {
    let files = repository_files(root)?;
    let scan: Vec<String> = files
        .iter()
        .filter(|path| is_scanned(path))
        .filter(|path| {
            // A symlink (`CLAUDE.md` is one) is its target, which is scanned
            // under its own name.
            fs::symlink_metadata(root.join(path)).is_ok_and(|meta| !meta.file_type().is_symlink())
        })
        .cloned()
        .collect();
    let read = |path: &str| fs::read(root.join(path)).ok().map(lossy);
    let mut report = check_files(&files, &scan, &read);
    report.findings.extend(context_policy(&scan, &read));
    Ok(report)
}

fn context_policy(documents: &[String], read: &dyn Fn(&str) -> Option<String>) -> Vec<Finding> {
    const ROOT_BYTES: usize = 2_048;
    const TOTAL_BYTES: usize = 131_072;
    let mut findings = Vec::new();
    let mut contents = BTreeMap::new();
    for document in documents {
        match read(document) {
            Some(source) => {
                contents.insert(document.clone(), source);
            }
            None => findings.push(Finding {
                file: document.clone(),
                line: 1,
                dest: document.clone(),
                why: "cannot read instruction/document text".to_owned(),
            }),
        }
    }
    let total = contents.values().map(String::len).sum::<usize>();
    if total > TOTAL_BYTES {
        findings.push(Finding {
            file: "AGENTS.md".to_owned(),
            line: 1,
            dest: "Markdown context".to_owned(),
            why: format!("{total} bytes exceeds the {TOTAL_BYTES}-byte repository text budget"),
        });
    }
    if let Some(root) = contents.get("AGENTS.md")
        && root.len() > ROOT_BYTES
    {
        findings.push(Finding {
            file: "AGENTS.md".to_owned(),
            line: 1,
            dest: "AGENTS.md".to_owned(),
            why: format!(
                "{} bytes exceeds the {ROOT_BYTES}-byte instruction router budget",
                root.len()
            ),
        });
    }
    let mut reachable = BTreeSet::new();
    let mut pending = ["AGENTS.md".to_owned(), "README.md".to_owned()].to_vec();
    while let Some(file) = pending.pop() {
        if !reachable.insert(file.clone()) {
            continue;
        }
        let Some(source) = contents.get(&file) else {
            continue;
        };
        for link in extract(source) {
            let destination = link.dest.trim();
            if is_external(destination) {
                continue;
            }
            let path = destination.split('#').next().unwrap_or("");
            let path = path.split('?').next().unwrap_or("");
            if let Some(target) = resolve(&file, &percent_decode(path))
                && contents.contains_key(&target)
                && !reachable.contains(&target)
            {
                pending.push(target);
            }
        }
    }
    for document in documents {
        if !reachable.contains(document) {
            findings.push(Finding {
                file: document.clone(),
                line: 1,
                dest: document.clone(),
                why: "document is unreachable from AGENTS.md or README.md; add an exact task pointer or remove it".to_owned(),
            });
        }
    }
    findings
}

fn lossy(bytes: Vec<u8>) -> String {
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Does this path's markdown get checked?
pub fn is_scanned(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let document = [".md", ".mdc", ".mdx"]
        .iter()
        .any(|suffix| lower.ends_with(suffix))
        || matches!(
            lower.rsplit('/').next(),
            Some(".cursorrules" | ".windsurfrules")
        );
    if !document {
        return false;
    }
    !path
        .split('/')
        .any(|component| SKIPPED_COMPONENTS.contains(&component))
}

/// Every path git would show on a pull request: tracked, plus untracked and not
/// ignored. Anything not on disk (a deleted-but-unstaged file) is dropped.
fn repository_files(root: &Path) -> Result<BTreeSet<String>> {
    let output = Command::new("git")
        .args([
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "-z",
        ])
        .current_dir(root)
        .output()
        .context("spawn `git ls-files`")?;
    if !output.status.success() {
        return Err(anyhow!(
            "`git ls-files` exited {}: links are resolved against the files git knows about, \
             so a tree with no git cannot be checked",
            output.status.code().unwrap_or(-1)
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .split('\0')
        .filter(|path| !path.is_empty())
        .filter(|path| fs::symlink_metadata(root.join(path)).is_ok())
        .map(str::to_owned)
        .collect())
}

/// The check, over plain data. `files` is every file in the repository, `scan`
/// the markdown among them to check, and `read` returns a file's text.
pub fn check_files(
    files: &BTreeSet<String>,
    scan: &[String],
    read: &dyn Fn(&str) -> Option<String>,
) -> Report {
    let mut directories: BTreeSet<&str> = BTreeSet::new();
    for file in files {
        let mut rest = file.as_str();
        while let Some((parent, _)) = rest.rsplit_once('/') {
            directories.insert(parent);
            rest = parent;
        }
    }
    let mut anchors: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut report = Report::default();
    for file in scan {
        let Some(text) = read(file) else { continue };
        report.files += 1;
        let mut in_comment = false;
        for (line, source) in prose_lines(&text) {
            let visible = strip_comments(source, &mut in_comment);
            let marked_target = visible.contains("(target)");
            for path in backticked_paths(&visible) {
                let Some(target) = repository_path(file, &path, files, &directories) else {
                    continue;
                };
                if !marked_target
                    && !files.contains(&target)
                    && !directories.contains(target.as_str())
                {
                    report.findings.push(Finding {
                        file: file.clone(),
                        line,
                        dest: path,
                        why: format!("{target} does not exist in the repository"),
                    });
                }
            }
        }
        for link in extract(&text) {
            let dest = link.dest.trim();
            if dest.is_empty() || is_external(dest) {
                continue;
            }
            report.links += 1;
            let (raw_path, fragment) = match dest.split_once('#') {
                Some((path, fragment)) => (path, fragment),
                None => (dest, ""),
            };
            let raw_path = raw_path.split('?').next().unwrap_or("");
            let path = percent_decode(raw_path);
            let Some(target) = resolve(file, &path) else {
                report.findings.push(Finding {
                    file: file.clone(),
                    line: link.line,
                    dest: dest.to_owned(),
                    why: "climbs out of the repository".to_owned(),
                });
                continue;
            };
            let is_file = files.contains(&target);
            let is_dir = target.is_empty() || directories.contains(target.as_str());
            if !is_file && !is_dir {
                report.findings.push(Finding {
                    file: file.clone(),
                    line: link.line,
                    dest: dest.to_owned(),
                    why: format!("{target} does not exist in the repository"),
                });
                continue;
            }
            let fragment = percent_decode(fragment);
            if fragment.is_empty()
                || !is_file
                || !target.to_ascii_lowercase().ends_with(".md")
                || is_line_anchor(&fragment)
            {
                continue;
            }
            report.anchors += 1;
            let known = anchors.entry(target.clone()).or_insert_with(|| {
                read(&target)
                    .map(|text| anchors_of(&text))
                    .unwrap_or_default()
            });
            if !known.contains(&fragment.to_lowercase()) {
                report.findings.push(Finding {
                    file: file.clone(),
                    line: link.line,
                    dest: dest.to_owned(),
                    why: format!("{target} has no heading or anchor `#{fragment}`"),
                });
            }
        }
    }
    report
}

/// Backticked inline-code spans, used for repository path citations in prose.
fn backticked_paths(line: &str) -> Vec<String> {
    let chars: Vec<char> = line.chars().collect();
    let mut paths = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '`' {
            i += 1;
            continue;
        }
        let run = chars[i..].iter().take_while(|c| **c == '`').count();
        let start = i + run;
        let mut j = start;
        let mut close = None;
        while j < chars.len() {
            if chars[j] == '`' {
                let length = chars[j..].iter().take_while(|c| **c == '`').count();
                if length == run {
                    close = Some(j);
                    break;
                }
                j += length;
            } else {
                j += 1;
            }
        }
        if let Some(end) = close {
            let value: String = chars[start..end].iter().collect();
            let after = end + run;
            let is_link_label =
                chars.get(after) == Some(&']') && chars.get(after + 1) == Some(&'(');
            if value.contains('/') && !is_link_label {
                paths.push(value);
            }
            i = end + run;
        } else {
            break;
        }
    }
    paths
}

/// A path citation that looks repository-rooted, normalized for an optional line suffix.
fn repository_path(
    markdown_file: &str,
    value: &str,
    files: &BTreeSet<String>,
    directories: &BTreeSet<&str>,
) -> Option<String> {
    let mut value = value.trim().trim_end_matches([',', ';', ')', ']', '}']);
    if let Some((path, line)) = value.rsplit_once(':') {
        let line_number = line.split_once('-').map_or(line, |(first, _)| first);
        if !line_number.is_empty() && line_number.chars().all(|c| c.is_ascii_digit()) {
            value = path;
        }
    }
    if let Some(rest) = value.strip_prefix("/workspace/centraid/") {
        value = rest;
    } else if value.starts_with('/') {
        return None;
    }
    value = value.strip_prefix("./").unwrap_or(value);
    value = value.trim_end_matches('/');
    let value = value.split('#').next().unwrap_or(value);
    if value.is_empty()
        || value.chars().any(char::is_whitespace)
        || value.contains(['*', '?', '[', ']', '{', '}', '<', '>'])
        || value.contains("...")
        || value.contains("::")
    {
        return None;
    }
    let root = value.split('/').next()?;
    // `reports/` names generated local/CI evidence and published dataset
    // artifacts, not source-tree files. It is gitignored by policy; references
    // to those output paths in bundle documentation must not be mistaken for
    // stale repository citations.
    if root == "reports" {
        return None;
    }
    // Keep repository-root recognition independent of today's directory
    // contents. Otherwise deleting a top-level tree (for example
    // `packages/test-kit`) makes the stale citation look like an ordinary
    // crate-relative example and silently removes it from the gate.
    const ROOTS: &[&str] = &[
        ".claude",
        ".githooks",
        ".github",
        ".vscode",
        "contracts",
        "copy",
        "crates",
        "design",
        "deploy",
        "docs",
        "mobile",
        "packages",
        "scripts",
        "tests",
    ];
    let known_root = ROOTS.contains(&root)
        || files
            .iter()
            .any(|file| file.starts_with(&format!("{root}/")))
        || directories
            .iter()
            .any(|directory| *directory == root || directory.starts_with(&format!("{root}/")));
    let package_relative_root = matches!(root, "src" | "tests" | "test" | "include" | "benches");
    if known_root && !package_relative_root {
        return Some(value.to_owned());
    }
    let parent = markdown_file
        .rsplit_once('/')
        .map_or("", |(parent, _)| parent);
    let local = if parent.is_empty() {
        value.to_owned()
    } else {
        format!("{parent}/{value}")
    };
    if files.contains(&local) || directories.contains(local.as_str()) {
        return Some(local);
    }
    let suffix = format!("/{value}");
    if let Some(existing) = files
        .iter()
        .map(String::as_str)
        .find(|file| file.ends_with(&suffix))
        .or_else(|| {
            directories
                .iter()
                .copied()
                .find(|dir| dir.ends_with(&suffix))
        })
    {
        return Some(existing.to_owned());
    }
    let crate_relative = package_relative_root;
    let crate_doc = markdown_file.starts_with("crates/")
        || markdown_file.starts_with("mobile/")
        || markdown_file.starts_with("scripts/");
    (crate_relative && crate_doc).then_some(local)
}

/// A scheme (`https:`, `mailto:`) or a protocol-relative `//`.
fn is_external(dest: &str) -> bool {
    if dest.starts_with("//") {
        return true;
    }
    let mut chars = dest.chars();
    if !chars.next().is_some_and(|c| c.is_ascii_alphabetic()) {
        return false;
    }
    for c in chars {
        if c == ':' {
            return true;
        }
        if !(c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-')) {
            return false;
        }
    }
    false
}

/// `#L10` and `#L10-L20`: GitHub resolves them in the browser, against lines.
fn is_line_anchor(fragment: &str) -> bool {
    let Some(rest) = fragment.strip_prefix('L') else {
        return fragment.starts_with(":~:");
    };
    let digits = |text: &str| !text.is_empty() && text.chars().all(|c| c.is_ascii_digit());
    match rest.split_once("-L") {
        Some((from, to)) => digits(from) && digits(to),
        None => digits(rest),
    }
}

/// The repository-relative path a link from `file` names; `None` if it climbs
/// out of the repository. The empty string is the repository root.
fn resolve(file: &str, path: &str) -> Option<String> {
    if path.is_empty() {
        return Some(file.to_owned());
    }
    let mut parts: Vec<&str> = if path.starts_with('/') {
        Vec::new()
    } else {
        let mut parts: Vec<&str> = file.split('/').collect();
        parts.pop();
        parts
    };
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            normal => parts.push(normal),
        }
    }
    Some(parts.join("/"))
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(high), Some(low)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            out.push(high * 16 + low);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Extracting links
// ---------------------------------------------------------------------------

#[derive(Debug, PartialEq, Eq)]
pub struct Link {
    pub line: usize,
    pub dest: String,
}

/// An opening or closing code fence: three or more backticks or tildes.
/// Returns the character and the run length.
fn fence(line: &str) -> Option<(char, usize)> {
    let trimmed = line.trim_start();
    let first = trimmed.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let run = trimmed.chars().take_while(|c| *c == first).count();
    (run >= 3).then_some((first, run))
}

/// Walks a document's lines outside fenced code, yielding `(number, line)`.
///
/// A closing fence needs the same character, at least the opening length, and
/// nothing after it. Fences inside list items are indented, so any indentation
/// counts as a fence: the alternative reads a fenced example's `[x](y)` as a
/// link.
fn prose_lines(text: &str) -> Vec<(usize, &str)> {
    let mut open: Option<(char, usize)> = None;
    let mut out = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if let Some((character, run)) = fence(line) {
            match open {
                None => {
                    open = Some((character, run));
                    continue;
                }
                Some((open_character, open_run))
                    if character == open_character
                        && run >= open_run
                        && line.trim().chars().all(|c| c == character) =>
                {
                    open = None;
                    continue;
                }
                Some(_) => {}
            }
        }
        if open.is_none() {
            out.push((index + 1, line));
        }
    }
    out
}

/// Every link destination in `text`: inline links and images, reference
/// definitions, and `href`/`src` attributes of embedded HTML. Fenced code,
/// inline code and HTML comments are not searched.
pub fn extract(text: &str) -> Vec<Link> {
    let mut links = Vec::new();
    let mut in_comment = false;
    for (number, line) in prose_lines(text) {
        let visible = strip_comments(line, &mut in_comment);
        let masked = mask_code_spans(&visible);
        if let Some(dest) = definition(&masked) {
            links.push(Link { line: number, dest });
            continue;
        }
        for dest in inline_destinations(&masked) {
            links.push(Link { line: number, dest });
        }
        for dest in attribute_values(&masked, &["href", "src"]) {
            links.push(Link { line: number, dest });
        }
    }
    links
}

/// The line with `<!-- … -->` removed, across lines.
fn strip_comments(line: &str, in_comment: &mut bool) -> String {
    let mut out = String::new();
    let mut rest = line;
    loop {
        if *in_comment {
            match rest.find("-->") {
                Some(at) => {
                    *in_comment = false;
                    rest = &rest[at + 3..];
                }
                None => return out,
            }
        } else {
            match rest.find("<!--") {
                Some(at) => {
                    out.push_str(&rest[..at]);
                    *in_comment = true;
                    rest = &rest[at + 4..];
                }
                None => {
                    out.push_str(rest);
                    return out;
                }
            }
        }
    }
}

/// The line with every inline code span replaced by spaces, so a `[x](y)`
/// shown as code is not read as a link. An unclosed run of backticks is text.
fn mask_code_spans(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '`' {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let run = chars[i..].iter().take_while(|c| **c == '`').count();
        let after = i + run;
        let mut j = after;
        let mut close = None;
        while j < chars.len() {
            if chars[j] == '`' {
                let length = chars[j..].iter().take_while(|c| **c == '`').count();
                if length == run {
                    close = Some(j + length);
                    break;
                }
                j += length;
            } else {
                j += 1;
            }
        }
        match close {
            Some(end) => {
                out.extend(std::iter::repeat_n(' ', end - i));
                i = end;
            }
            None => {
                out.extend(std::iter::repeat_n('`', run));
                i = after;
            }
        }
    }
    out
}

/// `[label]: destination "title"` at the start of a line.
fn definition(line: &str) -> Option<String> {
    let indent = line.len() - line.trim_start().len();
    if indent > 3 {
        return None;
    }
    let rest = line.trim_start().strip_prefix('[')?;
    let close = rest.find("]:")?;
    if close == 0 || rest[..close].contains(['[', ']']) {
        return None;
    }
    let after = rest[close + 2..].trim_start();
    if after.is_empty() {
        return None;
    }
    if let Some(inner) = after.strip_prefix('<') {
        return inner.find('>').map(|end| inner[..end].to_owned());
    }
    Some(after.split_whitespace().next()?.to_owned())
}

/// The destination of every `](…)` on the line.
fn inline_destinations(line: &str) -> Vec<String> {
    let bytes = line.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < bytes.len() {
        if bytes[i] == b']' && bytes[i + 1] == b'(' && (i == 0 || bytes[i - 1] != b'\\') {
            let (dest, next) = destination(line, i + 2);
            if let Some(dest) = dest {
                out.push(dest);
            }
            i = next.max(i + 2);
        } else {
            i += 1;
        }
    }
    out
}

/// A link destination starting at byte `start` (just after the `(`): either
/// `<…>`, or a run with balanced parentheses ending at whitespace or the `)`.
/// Returns it and the index to resume from.
fn destination(line: &str, start: usize) -> (Option<String>, usize) {
    let rest = &line[start..];
    let trimmed = rest.trim_start();
    let offset = start + (rest.len() - trimmed.len());
    if let Some(inner) = trimmed.strip_prefix('<') {
        return match inner.find('>') {
            Some(end) => (Some(inner[..end].to_owned()), offset + 1 + end + 1),
            None => (None, offset + 1),
        };
    }
    let mut depth = 0usize;
    let mut end = trimmed.len();
    for (at, c) in trimmed.char_indices() {
        match c {
            '(' => depth += 1,
            ')' if depth == 0 => {
                end = at;
                break;
            }
            ')' => depth -= 1,
            c if c.is_whitespace() => {
                end = at;
                break;
            }
            _ => {}
        }
    }
    let dest = &trimmed[..end];
    if dest.is_empty() {
        (None, offset + end)
    } else {
        (Some(dest.to_owned()), offset + end)
    }
}

/// The quoted value of every `name="…"` / `name='…'` for the given attributes.
fn attribute_values(line: &str, names: &[&str]) -> Vec<String> {
    let lower = line.to_ascii_lowercase();
    let mut out = Vec::new();
    for name in names {
        let mut from = 0;
        while let Some(found) = lower[from..].find(name) {
            let at = from + found;
            from = at + name.len();
            let before_ok = at == 0
                || !lower.as_bytes()[at - 1].is_ascii_alphanumeric()
                    && lower.as_bytes()[at - 1] != b'-';
            let rest = &line[at + name.len()..];
            let Some(rest) = rest.trim_start().strip_prefix('=') else {
                continue;
            };
            let rest = rest.trim_start();
            let Some(quote) = rest.chars().next().filter(|c| *c == '"' || *c == '\'') else {
                continue;
            };
            if !before_ok {
                continue;
            }
            if let Some(end) = rest[1..].find(quote) {
                out.push(rest[1..1 + end].to_owned());
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Anchors
// ---------------------------------------------------------------------------

/// Every anchor a markdown document offers: each heading's GitHub slug (with
/// `-1`, `-2` on duplicates) and every `id`/`name` attribute of embedded HTML.
/// Lower-cased: GitHub matches a fragment without regard to case.
pub fn anchors_of(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    let lines = prose_lines(text);
    for (position, (_, line)) in lines.iter().enumerate() {
        let heading = atx_heading(line).or_else(|| {
            let next = lines.get(position + 1).map(|(_, next)| *next)?;
            setext_heading(line, next)
        });
        if let Some(heading) = heading {
            let slug = slug(&inline_text(heading));
            let count = seen.entry(slug.clone()).or_insert(0);
            let unique = if *count == 0 {
                slug
            } else {
                format!("{slug}-{count}")
            };
            *count += 1;
            out.insert(unique.to_lowercase());
        }
        for value in attribute_values(line, &["id", "name"]) {
            out.insert(value.to_lowercase());
        }
    }
    out
}

/// `## Heading text ##` → `Heading text`.
fn atx_heading(line: &str) -> Option<&str> {
    let indent = line.len() - line.trim_start().len();
    if indent > 3 {
        return None;
    }
    let trimmed = line.trim_start();
    let hashes = trimmed.chars().take_while(|c| *c == '#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &trimmed[hashes..];
    if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
        return None;
    }
    let rest = rest.trim();
    // An optional closing run of `#`, separated from the text by a space.
    let without = rest.trim_end_matches('#');
    if without.len() < rest.len() && (without.is_empty() || without.ends_with([' ', '\t'])) {
        return Some(without.trim_end());
    }
    Some(rest)
}

/// A paragraph line followed by `===` or `---`.
fn setext_heading<'a>(line: &'a str, next: &str) -> Option<&'a str> {
    let text = line.trim();
    if text.is_empty()
        || text.starts_with(['#', '>', '-', '*', '+', '|', '<', '=', '['])
        || text.chars().next().is_some_and(|c| c.is_ascii_digit())
    {
        return None;
    }
    let underline = next.trim();
    let indent = next.len() - next.trim_start().len();
    let bar = underline.chars().next()?;
    if indent > 3 || !(bar == '=' || bar == '-') || !underline.chars().all(|c| c == bar) {
        return None;
    }
    Some(text)
}

/// The text of a heading as rendered, which is what GitHub slugs.
pub fn inline_text(source: &str) -> String {
    let chars: Vec<char> = source.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '`' => {
                let run = chars[i..].iter().take_while(|c| **c == '`').count();
                let mut j = i + run;
                let mut close = None;
                while j < chars.len() {
                    if chars[j] == '`' {
                        let length = chars[j..].iter().take_while(|c| **c == '`').count();
                        if length == run {
                            close = Some(j);
                            break;
                        }
                        j += length;
                    } else {
                        j += 1;
                    }
                }
                match close {
                    Some(end) => {
                        let content: String = chars[i + run..end].iter().collect();
                        let trimmed = if content.starts_with(' ')
                            && content.ends_with(' ')
                            && content.trim().len() < content.len() - 1
                        {
                            &content[1..content.len() - 1]
                        } else {
                            content.as_str()
                        };
                        out.push_str(trimmed);
                        i = end + run;
                    }
                    None => {
                        out.extend(std::iter::repeat_n('`', run));
                        i += run;
                    }
                }
            }
            '\\' if chars.get(i + 1).is_some_and(char::is_ascii_punctuation) => {
                out.push(chars[i + 1]);
                i += 2;
            }
            '!' if chars.get(i + 1) == Some(&'[') => i += 1,
            '[' => match matching(&chars, i, '[', ']') {
                Some(close) => {
                    let inner: String = chars[i + 1..close].iter().collect();
                    out.push_str(&inline_text(&inner));
                    i = close + 1;
                    // A destination or a reference label after the text.
                    match chars.get(i) {
                        Some('(') => {
                            if let Some(end) = matching(&chars, i, '(', ')') {
                                i = end + 1;
                            }
                        }
                        Some('[') => {
                            if let Some(end) = matching(&chars, i, '[', ']') {
                                i = end + 1;
                            }
                        }
                        _ => {}
                    }
                }
                None => {
                    out.push('[');
                    i += 1;
                }
            },
            '<' if chars
                .get(i + 1)
                .is_some_and(|c| c.is_ascii_alphabetic() || *c == '/' || *c == '!') =>
            {
                match chars[i..].iter().position(|c| *c == '>') {
                    Some(end) => i += end + 1,
                    None => {
                        out.push('<');
                        i += 1;
                    }
                }
            }
            '*' => i += 1,
            '_' => {
                let before = i.checked_sub(1).and_then(|at| chars.get(at));
                let after = chars.get(i + 1);
                let word = |c: Option<&char>| c.is_some_and(|c| c.is_alphanumeric());
                // An underscore between two word characters is part of the word.
                if word(before) && word(after) {
                    out.push('_');
                }
                i += 1;
            }
            '&' => {
                let rest: String = chars[i..].iter().take(8).collect();
                let entities = [
                    ("&amp;", '&'),
                    ("&lt;", '<'),
                    ("&gt;", '>'),
                    ("&quot;", '"'),
                    ("&#39;", '\''),
                    ("&nbsp;", ' '),
                ];
                match entities.iter().find(|(name, _)| rest.starts_with(name)) {
                    Some((name, replacement)) => {
                        out.push(*replacement);
                        i += name.len();
                    }
                    None => {
                        out.push('&');
                        i += 1;
                    }
                }
            }
            other => {
                out.push(other);
                i += 1;
            }
        }
    }
    out
}

/// The index of the bracket that closes the one at `open`.
fn matching(chars: &[char], open: usize, opener: char, closer: char) -> Option<usize> {
    let mut depth = 0usize;
    for (at, c) in chars.iter().enumerate().skip(open) {
        if *c == '\\' {
            continue;
        }
        if *c == opener {
            depth += 1;
        } else if *c == closer {
            depth -= 1;
            if depth == 0 {
                return Some(at);
            }
        }
    }
    None
}

/// GitHub's heading slug: lower-case, keep letters, numbers, `_` and `-`, turn
/// each space into `-`, drop everything else.
pub fn slug(text: &str) -> String {
    text.trim()
        .to_lowercase()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            '-' | '_' => Some(c),
            c if c.is_alphanumeric() || ('\u{0300}'..='\u{036f}').contains(&c) => Some(c),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo(files: &[(&str, &str)]) -> (BTreeSet<String>, BTreeMap<String, String>) {
        let names = files.iter().map(|(path, _)| (*path).to_owned()).collect();
        let texts = files
            .iter()
            .map(|(path, text)| ((*path).to_owned(), (*text).to_owned()))
            .collect();
        (names, texts)
    }

    /// Findings as `file:line why-fragment` pairs for readable assertions.
    fn run(files: &[(&str, &str)]) -> Report {
        let (names, texts) = repo(files);
        let scan: Vec<String> = names
            .iter()
            .filter(|path| is_scanned(path))
            .cloned()
            .collect();
        check_files(&names, &scan, &|path| texts.get(path).cloned())
    }

    fn broken(report: &Report) -> Vec<(String, usize, String)> {
        report
            .findings
            .iter()
            .map(|f| (f.file.clone(), f.line, f.dest.clone()))
            .collect()
    }

    #[test]
    fn a_link_to_a_file_that_does_not_exist_is_a_finding_at_its_line() {
        let report = run(&[
            (
                "docs/a.md",
                "# A\n\nSee [the trap](guides/missing.md) and [real](b.md).\n",
            ),
            ("docs/b.md", "# B\n"),
        ]);
        assert_eq!(
            broken(&report),
            [("docs/a.md".to_owned(), 3, "guides/missing.md".to_owned())]
        );
        assert!(
            report.findings[0].why.contains("docs/guides/missing.md"),
            "{}",
            report.findings[0].why
        );
        assert_eq!(report.links, 2);
    }

    #[test]
    fn a_missing_backticked_repo_path_is_a_finding_with_line_suffix_allowed() {
        let report = run(&[
            (
                "docs/a.md",
                "See `crates/missing/src/lib.rs:17` and `ordinary words/are not paths`.\n",
            ),
            ("crates/domain/src/lib.rs", ""),
        ]);
        assert_eq!(
            broken(&report),
            [(
                "docs/a.md".to_owned(),
                1,
                "crates/missing/src/lib.rs:17".to_owned()
            )]
        );
        assert!(report.findings[0].why.contains("crates/missing/src/lib.rs"));
    }

    #[test]
    fn a_missing_path_under_a_deleted_top_level_tree_is_still_a_finding() {
        let report = run(&[(
            "README.md",
            "The old helper was `packages/test-kit/src/year3-vault.ts`.\n",
        )]);
        assert_eq!(report.findings.len(), 1, "{:?}", report.findings);
        assert_eq!(
            report.findings[0].dest,
            "packages/test-kit/src/year3-vault.ts"
        );
    }

    #[test]
    fn generated_report_bundle_paths_are_not_repository_file_citations() {
        let report = run(&[(
            "crates/datagen/README.md",
            "Published build output includes `reports/run-summary.json`.\n",
        )]);
        assert!(report.findings.is_empty(), "{:?}", report.findings);
    }

    #[test]
    fn explicit_markdown_links_to_missing_reports_are_still_findings() {
        let report = run(&[(
            "docs/a.md",
            "Open the [receipt](reports/missing/receipt.txt).\n",
        )]);
        assert_eq!(report.findings.len(), 1, "{:?}", report.findings);
        assert_eq!(report.findings[0].dest, "reports/missing/receipt.txt");
    }

    #[test]
    fn absolute_external_paths_and_placeholder_examples_are_not_repo_paths() {
        let report = run(&[(
            "docs/a.md",
            "A local script writes `/data/local/tmp/run.json`; see `mobile/core/.../Bridge.kt`.\n",
        )]);
        assert!(report.findings.is_empty(), "{:?}", report.findings);
    }

    #[test]
    fn backticked_paths_in_fences_and_comments_are_not_checked() {
        let report = run(&[
            (
                "docs/a.md",
                "```\n`crates/missing/file.rs`\n```\n<!-- `crates/missing/file.rs` -->\n",
            ),
            ("crates/domain/src/lib.rs", ""),
        ]);
        assert!(report.findings.is_empty(), "{:?}", report.findings);
    }

    #[test]
    fn a_missing_backticked_path_marked_as_target_is_allowed() {
        let report = run(&[(
            "docs/a.md",
            "The future reader is `crates/new/src/lib.rs` (target).\n",
        )]);
        assert!(report.findings.is_empty(), "{:?}", report.findings);
    }

    #[test]
    fn existing_crate_relative_backticked_paths_resolve_from_the_document() {
        let report = run(&[
            ("crates/assist/README.md", "See `src/turn.rs`.\n"),
            ("crates/assist/src/turn.rs", ""),
        ]);
        assert!(report.findings.is_empty(), "{:?}", report.findings);
    }

    #[test]
    fn a_backticked_path_link_label_uses_its_link_destination_check() {
        let report = run(&[
            ("docs/a.md", "See [`src/old_name.rs`](b.md).\n"),
            ("docs/b.md", ""),
        ]);
        assert!(report.findings.is_empty(), "{:?}", report.findings);
    }

    #[test]
    fn historical_or_upstream_claims_do_not_exempt_stale_citations() {
        let report = run(&[
            (
                "docs/history.md",
                "# Historical: old tree\nThe former file was `crates/removed/src/lib.rs`.",
            ),
            (
                ".claude/skills/stack/security/general/getsentry/review/SKILL.md",
                "The upstream file was `.github/actions/setup-go/action.yaml`.",
            ),
        ]);
        assert_eq!(report.findings.len(), 2);
        assert!(
            report
                .findings
                .iter()
                .all(|finding| finding.why.contains("does not exist"))
        );
    }

    #[test]
    fn relative_paths_resolve_from_the_linking_file_and_absolute_ones_from_the_root() {
        let report = run(&[
            (
                "docs/photos/a.md",
                "[up](../../crates/x/src/lib.rs) [root](/docs/b.md) [here](./c.md) [dir](../../crates/x)\n",
            ),
            ("docs/b.md", ""),
            ("docs/photos/c.md", ""),
            ("crates/x/src/lib.rs", ""),
        ]);
        assert!(report.findings.is_empty(), "{:?}", report.findings);
    }

    #[test]
    fn a_link_that_climbs_out_of_the_repository_is_a_finding() {
        let report = run(&[("a.md", "[out](../../etc/passwd)\n")]);
        assert_eq!(report.findings.len(), 1);
        assert!(report.findings[0].why.contains("climbs out"));
    }

    #[test]
    fn a_heading_anchor_resolves_and_a_missing_one_does_not() {
        let report = run(&[
            (
                "a.md",
                "[ok](b.md#the-local-gate-loop) [bad](b.md#no-such-heading) [self](#intro) [selfbad](#nope)\n\n# Intro\n",
            ),
            ("b.md", "# B\n\n## The `local` gate loop\n"),
        ]);
        assert_eq!(
            broken(&report),
            [
                ("a.md".to_owned(), 1, "b.md#no-such-heading".to_owned()),
                ("a.md".to_owned(), 1, "#nope".to_owned())
            ]
        );
        assert_eq!(report.anchors, 4);
    }

    #[test]
    fn slugs_follow_githubs_rules() {
        for (heading, want) in [
            ("The local gate loop", "the-local-gate-loop"),
            (
                "`cargo xtask artifact-key` (#1020, D-1020-G2)",
                "cargo-xtask-artifact-key-1020-d-1020-g2",
            ),
            ("Decisions — lane B2 (#1020)", "decisions--lane-b2-1020"),
            ("Q&A: what's _new_?", "qa-whats-new"),
            ("snake_case_name stays", "snake_case_name-stays"),
            (
                "**Bold** and *italic* and [a link](x.md)",
                "bold-and-italic-and-a-link",
            ),
            ("Image ![alt text](a.png) here", "image-alt-text-here"),
            ("Rust & C++ <sup>2</sup>", "rust--c-2"),
            ("Ünïcode Straße", "ünïcode-straße"),
            ("trailing hashes ##", "trailing-hashes"),
            ("keep `_underscored_` code", "keep-_underscored_-code"),
        ] {
            let heading_line = format!("## {heading}\n");
            let found = anchors_of(&heading_line);
            assert!(
                found.contains(want),
                "{heading:?}: wanted {want:?}, got {found:?}"
            );
        }
    }

    #[test]
    fn duplicate_headings_get_numeric_suffixes() {
        let found = anchors_of("# Notes\n\n## Notes\n\n### Notes\n");
        assert_eq!(
            found.into_iter().collect::<Vec<_>>(),
            ["notes", "notes-1", "notes-2"]
        );
    }

    #[test]
    fn setext_headings_and_explicit_html_anchors_count() {
        let found = anchors_of(
            "Title\n=====\n\nSub head\n--------\n\n<a id=\"v1-gate\"></a>\n\n<a name='Old'></a>\n",
        );
        assert!(found.contains("title"));
        assert!(found.contains("sub-head"));
        assert!(found.contains("v1-gate"));
        assert!(found.contains("old"));
    }

    #[test]
    fn anchor_matching_ignores_case_and_percent_encoding() {
        let report = run(&[
            ("a.md", "[x](b.md#THE-heading) [y](b.md#the%2Dheading)\n"),
            ("b.md", "# The Heading\n"),
        ]);
        assert!(report.findings.is_empty(), "{:?}", report.findings);
    }

    #[test]
    fn fragments_into_non_markdown_and_line_anchors_are_not_checked() {
        let report = run(&[
            (
                "a.md",
                "[src](x.rs#L10-L20) [md](b.md#L7) [dir](docs#anything) [t](b.md#:~:text=hi)\n",
            ),
            ("x.rs", ""),
            ("b.md", ""),
            ("docs/c.md", ""),
        ]);
        assert!(report.findings.is_empty(), "{:?}", report.findings);
    }

    #[test]
    fn external_links_are_skipped_without_a_network() {
        let report = run(&[(
            "a.md",
            "[a](https://example.org/x) [b](mailto:x@y.z) [c](//cdn.example/x.js) [d](tel:123) <https://auto.link>\n",
        )]);
        assert!(report.findings.is_empty());
        assert_eq!(report.links, 0);
    }

    #[test]
    fn code_in_every_form_is_not_a_link() {
        let report = run(&[(
            "a.md",
            "```md\n[fenced](nowhere.md)\n```\n\nInline `[code](nowhere.md)` and ``double `[x](y.md)` ticks``.\n\n~~~\n[tilde](nowhere.md)\n~~~\n\n    ```\n  [indented fence](nowhere.md)\n    ```\n\n<!-- [comment](nowhere.md)\nstill [comment](nowhere.md) -->\n\n[after](missing.md)\n",
        )]);
        assert_eq!(
            broken(&report),
            [("a.md".to_owned(), 18, "missing.md".to_owned())]
        );
    }

    #[test]
    fn a_longer_fence_is_not_closed_by_a_shorter_one() {
        let report = run(&[(
            "a.md",
            "````\n```\n[still code](nowhere.md)\n```\n````\n[live](missing.md)\n",
        )]);
        assert_eq!(
            broken(&report),
            [("a.md".to_owned(), 6, "missing.md".to_owned())]
        );
    }

    #[test]
    fn reference_definitions_angle_brackets_titles_and_query_strings_are_read() {
        let report = run(&[
            (
                "a.md",
                "[ref]: b.md\n[angle]: <my file.md> \"Title\"\n[bad]: gone.md\n\n[inline](<my file.md> \"t\") [enc](my%20file.md) [q](b.md?plain=1) [paren](c(1).md)\n",
            ),
            ("b.md", ""),
            ("my file.md", ""),
            ("c(1).md", ""),
        ]);
        assert_eq!(
            broken(&report),
            [("a.md".to_owned(), 3, "gone.md".to_owned())]
        );
    }

    #[test]
    fn html_href_and_src_are_links_too() {
        let report = run(&[
            (
                "a.md",
                "<a href=\"b.md\">ok</a> <img src='gone.png' alt=x> <a data-href=\"also-not.md\">x</a>\n",
            ),
            ("b.md", ""),
        ]);
        assert_eq!(
            broken(&report),
            [("a.md".to_owned(), 1, "gone.png".to_owned())]
        );
    }

    #[test]
    fn a_link_nested_in_an_image_link_yields_both_destinations() {
        let found = extract("[![badge](img/b.svg)](https://ci.example/run)\n");
        assert_eq!(
            found.iter().map(|l| l.dest.as_str()).collect::<Vec<_>>(),
            ["img/b.svg", "https://ci.example/run"]
        );
    }

    #[test]
    fn a_directory_is_a_valid_target_and_a_different_case_is_not() {
        let report = run(&[
            (
                "a.md",
                "[dir](crates/x/) [dir2](crates/x) [case](Crates/x)\n",
            ),
            ("crates/x/lib.rs", ""),
        ]);
        assert_eq!(
            broken(&report),
            [("a.md".to_owned(), 1, "Crates/x".to_owned())]
        );
    }

    #[test]
    fn the_unscanned_trees_are_exactly_the_declared_ones() {
        assert!(is_scanned("docs/decisions.md"));
        assert!(is_scanned("README.md"));
        assert!(is_scanned("crates/xtask/README.md"));
        assert!(!is_scanned("docs/notes.txt"));
        assert!(!is_scanned("web/node_modules/x/README.md"));
        assert!(!is_scanned("target/doc/x.md"));
    }

    #[test]
    fn destinations_with_a_balanced_parenthesis_and_no_destination_do_not_derail_a_line() {
        let found = extract("[a](x(1).md) then [b]() then [c](y.md \"title\") and f(x)[0](z.md)\n");
        assert_eq!(
            found.iter().map(|l| l.dest.as_str()).collect::<Vec<_>>(),
            ["x(1).md", "y.md", "z.md"]
        );
    }
}

#[cfg(test)]
mod context_policy_tests {
    use super::*;

    fn policy(documents: &[(&str, String)]) -> Vec<Finding> {
        let documents = documents
            .iter()
            .map(|(path, source)| ((*path).to_owned(), source.clone()))
            .collect::<BTreeMap<_, _>>();
        context_policy(&documents.keys().cloned().collect::<Vec<_>>(), &|path| {
            documents.get(path).cloned()
        })
    }

    #[test]
    fn instruction_graph_requires_a_reachable_exact_pointer() {
        let findings = policy(&[
            ("AGENTS.md", "[domain](rules/domain.md)".to_owned()),
            ("rules/domain.md", "[copy](copy.md)".to_owned()),
            ("rules/copy.md", "taste".to_owned()),
            ("unused/a.md", "[cycle](b.md)".to_owned()),
            ("unused/b.md", "[cycle](a.md)".to_owned()),
        ]);
        assert_eq!(findings.len(), 2);
        assert!(
            findings
                .iter()
                .all(|finding| finding.file.starts_with("unused/"))
        );
    }

    #[test]
    fn directory_links_and_code_examples_do_not_route_to_documents() {
        let findings = policy(&[
            ("README.md", "[directory](rules/)\n`[example](rules/domain.md)`\n```md\n[example](rules/domain.md)\n```".to_owned()),
            ("rules/domain.md", "rule".to_owned()),
        ]);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].file, "rules/domain.md");
    }

    #[test]
    fn context_budgets_count_bytes_with_inclusive_limits() {
        assert!(policy(&[("AGENTS.md", "x".repeat(2_048))]).is_empty());
        let too_large = policy(&[("AGENTS.md", "é".repeat(1_025))]);
        assert_eq!(too_large.len(), 1);
        assert!(too_large[0].why.contains("router budget"));
        assert!(policy(&[("README.md", "x".repeat(131_072))]).is_empty());
        let too_large = policy(&[("README.md", "x".repeat(131_073))]);
        assert_eq!(too_large.len(), 1);
        assert!(too_large[0].why.contains("repository text budget"));
    }

    #[test]
    fn unreadable_context_cannot_pass() {
        let findings = context_policy(&["AGENTS.md".to_owned()], &|_| None);
        assert!(
            findings
                .iter()
                .any(|finding| finding.why.contains("cannot read"))
        );
    }
}
