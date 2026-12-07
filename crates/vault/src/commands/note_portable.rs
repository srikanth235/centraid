//! NOTES THAT LEAVE AND ENTER AS MARKDOWN (#1173, item 14): the parse of a Markdown or
//! text file, the Obsidian dialect included, and the archive an export writes.
//!
//! Pure functions. The commands that use them (`note.import`, `note.export`) own what
//! reaches the vault.
//!
//! - **A file is a note.** Its title is its file name without the extension (an Obsidian
//!   vault's convention) unless front matter says `title:`; its folder, if it had one
//!   below the picked root, is its notebook (the top folder only); its words are the file
//!   without the front matter.
//! - **`[[links]]` become mentions.** The note command rebuilds a note's `mention` rows from its
//!   words on every save; the parse only has to normalise Obsidian's `[[Title|alias]]` and
//!   `[[Title#Heading]]` to `[[Title]]`, because the vault resolves a title and nothing
//!   narrower.
//! - **A dated note is a journal entry.** Front matter `journal: 2026-03-01` is the note's
//!   `journal_on` and `mood:` its mood (read only beside a day), and an export writes both back.
//! - **An asset travels beside its note**: `<Folder>/<Stem>.assets/<name>`. On import such a
//!   file (the shell hands it over as a held blob, not text) joins the note of that stem.
//! - **`#tags` become tags.** An inline `#tag` outside code (not a heading: a `#` followed
//!   by a space is one), and front matter `tags:` in any of its three spellings. The
//!   `#tag` stays in the words, as Obsidian keeps it.
//! - **Export keeps `[[…]]` as written** and writes one `.md` file per note into a stored
//!   (uncompressed) archive, in a folder per notebook, so a vault round-trips.

use std::collections::BTreeSet;

use crate::portable::zip::ZipWriter;

/// One file as the shell read it: a path relative to the picked folder (or just a name)
/// and its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFile {
    pub path: String,
    pub text: String,
    /// The hash of the bytes the shell has put in the content store, for a file that is not text
    /// (an asset). `None` for a text file.
    pub blob: Option<String>,
    pub media_type: Option<String>,
}

/// A file read as a note.
#[derive(Debug, Clone, PartialEq)]
pub struct Parsed {
    pub title: String,
    pub body: String,
    pub tags: Vec<String>,
    pub notebook: Option<String>,
    pub notebook_path: Vec<String>,
    pub journal_on: Option<String>,
    pub mood: Option<String>,
    pub properties: Option<serde_json::Value>,
}

const EXTENSIONS: [&str; 3] = ["md", "markdown", "txt"];
/// The longest a tag label may be (the vault's own ceiling for a label).
const TAG_MAX: usize = 60;

/// Whether the path names a file this import reads.
#[must_use]
pub fn is_readable(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    !name.starts_with('.')
        && name
            .rsplit_once('.')
            .is_some_and(|(_, ext)| EXTENSIONS.iter().any(|e| e.eq_ignore_ascii_case(ext)))
}

/// Read one file as a note; none for a file this import does not read or one with no
/// words and no name.
#[must_use]
pub fn parse(file: &SourceFile) -> Option<Parsed> {
    if file.blob.is_some() || !is_readable(&file.path) {
        return None;
    }
    let (front, rest) = split_front_matter(&file.text);
    let normalized = file.path.replace('\\', "/");
    let mut parts: Vec<&str> = normalized
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    let name = parts.pop()?;
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem).trim();
    let notebook_path: Vec<String> = if parts.iter().any(|folder| folder.trim().starts_with('.')) {
        Vec::new()
    } else {
        parts
            .iter()
            .map(|folder| (*folder).trim())
            .filter(|folder| !folder.is_empty())
            .map(str::to_owned)
            .collect()
    };
    let notebook = notebook_path.last().cloned();
    let mut title = stem.to_owned();
    let mut tags: Vec<String> = Vec::new();
    let mut journal_on = None;
    let mut mood = None;
    let mut properties = None;
    if let Some(front) = front {
        journal_on = front_value(front, "journal").filter(|day| !day.is_empty());
        mood = front_value(front, "mood").filter(|mood| !mood.trim().is_empty());
        if let Some(named) = front_value(front, "title").filter(|named| !named.is_empty()) {
            title = named;
        }
        tags.extend(front_tags(front));
        properties = front_properties(front);
    }
    let body = rest.trim_matches(['\r', '\n']).to_owned();
    tags.extend(inline_tags(&body));
    let mut seen = BTreeSet::new();
    tags.retain(|tag| seen.insert(tag.to_lowercase()));
    if title.is_empty() && body.trim().is_empty() {
        return None;
    }
    if title.is_empty() {
        title = body.lines().next().unwrap_or_default().trim().to_owned();
    }
    Some(Parsed {
        title: title.chars().take(1000).collect(),
        body,
        tags,
        notebook,
        notebook_path,
        journal_on,
        mood,
        properties,
    })
}

/// Where an asset file belongs: `(the note's folder path, the note's stem)` for a path like
/// `Trip/Paris.assets/pic.png` or `Work/2026/Paris.assets/pic.png`, with the asset's own name.
/// `None` for any other path.
#[must_use]
pub fn asset_owner(path: &str) -> Option<((Option<String>, String), String)> {
    let normalized = path.replace('\\', "/");
    let mut parts: Vec<&str> = normalized
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    let name = parts.pop()?;
    let holder = parts.pop()?;
    let stem = holder.strip_suffix(ASSETS_SUFFIX)?;
    let folder = (!parts.is_empty()).then(|| {
        parts
            .iter()
            .map(|folder| (*folder).trim())
            .collect::<Vec<_>>()
            .join("/")
    });
    Some(((folder, stem.trim().to_lowercase()), name.to_owned()))
}

/// The note a parsed file would be, as an asset's owner key: the same `(folder path, stem)` pair.
#[must_use]
pub fn owner_key(path: &str) -> Option<(Option<String>, String)> {
    let normalized = path.replace('\\', "/");
    let mut parts: Vec<&str> = normalized
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    let name = parts.pop()?;
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let folder = (!parts.is_empty()).then(|| {
        parts
            .iter()
            .map(|folder| (*folder).trim())
            .collect::<Vec<_>>()
            .join("/")
    });
    Some((folder, stem.trim().to_lowercase()))
}

/// The folder an exported note's assets sit in, beside it.
pub const ASSETS_SUFFIX: &str = ".assets";

/// `---` … `---` at the very top, if there is one.
fn split_front_matter(text: &str) -> (Option<&str>, &str) {
    let trimmed = text.strip_prefix('\u{feff}').unwrap_or(text);
    let Some(rest) = trimmed
        .strip_prefix("---\n")
        .or_else(|| trimmed.strip_prefix("---\r\n"))
    else {
        return (None, trimmed);
    };
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim_end() == "---" {
            return (Some(&rest[..offset]), &rest[offset + line.len()..]);
        }
        offset += line.len();
    }
    (None, trimmed)
}

fn unquote(value: &str) -> &str {
    let value = value.trim();
    value
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
        .unwrap_or(value)
}

fn front_value(front: &str, key: &str) -> Option<String> {
    front.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        (name.trim().eq_ignore_ascii_case(key)).then(|| decoded(value))
    })
}

/// A front-matter value: a double-quoted JSON string (what an export writes, so a title with
/// quotes, line breaks or backslashes comes back whole), else the plain or quoted text an
/// Obsidian file carries.
fn decoded(value: &str) -> String {
    let value = value.trim();
    if value.starts_with('"')
        && let Ok(text) = serde_json::from_str::<String>(value)
    {
        return text;
    }
    unquote(value).to_owned()
}

/// `tags: [a, b]`, `tags: a, b` and a list of `- a` lines under `tags:`.
fn front_tags(front: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_list = false;
    for line in front.lines() {
        if let Some((name, value)) = line.split_once(':')
            && !line.starts_with(' ')
            && !line.starts_with('-')
        {
            in_list = false;
            if name.trim().eq_ignore_ascii_case("tags") || name.trim().eq_ignore_ascii_case("tag") {
                let value = value.trim();
                if value.is_empty() {
                    in_list = true;
                } else if value.starts_with('[')
                    && let Ok(tags) = serde_json::from_str::<Vec<String>>(value)
                {
                    out.extend(tags.into_iter().map(|tag| clean_tag(&tag)));
                } else {
                    let value = value.trim_start_matches('[').trim_end_matches(']');
                    out.extend(value.split(',').map(|tag| clean_tag(unquote(tag))));
                }
            }
        } else if in_list && let Some(item) = line.trim().strip_prefix('-') {
            out.push(clean_tag(unquote(item)));
        }
    }
    out.into_iter().filter(|tag| !tag.is_empty()).collect()
}

fn is_reserved_front_key(key: &str) -> bool {
    matches!(
        key.to_ascii_lowercase().as_str(),
        "title" | "tags" | "tag" | "journal" | "mood"
    )
}

fn parse_yaml_scalar(raw: &str) -> serde_json::Value {
    let trimmed = raw.trim();
    if trimmed.starts_with('"')
        && let Ok(text) = serde_json::from_str::<String>(trimmed)
    {
        return serde_json::Value::String(text);
    }
    if trimmed.starts_with('\'') && trimmed.ends_with('\'') && trimmed.len() >= 2 {
        return serde_json::Value::String(unquote(trimmed).to_owned());
    }
    if trimmed.eq_ignore_ascii_case("true") {
        return serde_json::Value::Bool(true);
    }
    if trimmed.eq_ignore_ascii_case("false") {
        return serde_json::Value::Bool(false);
    }
    if trimmed.eq_ignore_ascii_case("null") || trimmed == "~" {
        return serde_json::Value::Null;
    }
    if let Ok(n) = trimmed.parse::<i64>() {
        return serde_json::Value::Number(n.into());
    }
    if trimmed.contains('.')
        && let Ok(f) = trimmed.parse::<f64>()
        && f.is_finite()
        && let Some(num) = serde_json::Number::from_f64(f)
    {
        return serde_json::Value::Number(num);
    }
    serde_json::Value::String(trimmed.to_owned())
}

fn parse_yaml_value(raw: &str) -> serde_json::Value {
    let trimmed = raw.trim();
    if trimmed.starts_with('[') && trimmed.ends_with(']') {
        if let Ok(val @ serde_json::Value::Array(_)) = serde_json::from_str(trimmed) {
            return val;
        }
        let inner = &trimmed[1..trimmed.len() - 1];
        let items = inner
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(parse_yaml_scalar)
            .collect();
        return serde_json::Value::Array(items);
    }
    parse_yaml_scalar(trimmed)
}

fn front_properties(front: &str) -> Option<serde_json::Value> {
    let mut map = serde_json::Map::new();
    let mut current_list_key: Option<String> = None;
    let mut current_list: Vec<serde_json::Value> = Vec::new();
    let flush = |key_slot: &mut Option<String>,
                 items: &mut Vec<serde_json::Value>,
                 out: &mut serde_json::Map<String, serde_json::Value>| {
        if let Some(key) = key_slot.take()
            && !items.is_empty()
        {
            out.insert(key, serde_json::Value::Array(std::mem::take(items)));
        } else {
            items.clear();
        }
    };
    for line in front.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if !line.starts_with([' ', '\t', '-'])
            && let Some((name, value)) = line.split_once(':')
        {
            flush(&mut current_list_key, &mut current_list, &mut map);
            let key = name.trim();
            if key.is_empty() || is_reserved_front_key(key) {
                continue;
            }
            let raw = value.trim();
            if raw.is_empty() {
                current_list_key = Some(key.to_owned());
            } else {
                map.insert(key.to_owned(), parse_yaml_value(raw));
            }
        } else if current_list_key.is_some()
            && let Some(item) = trimmed.strip_prefix('-')
        {
            current_list.push(parse_yaml_scalar(item));
        }
    }
    flush(&mut current_list_key, &mut current_list, &mut map);
    (!map.is_empty()).then_some(serde_json::Value::Object(map))
}

fn clean_tag(raw: &str) -> String {
    raw.trim()
        .trim_start_matches('#')
        .chars()
        .take(TAG_MAX)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn is_tag_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '/')
}

/// Every `#tag` outside a fenced block and an inline code span.
fn inline_tags(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut fenced = false;
    for line in body.lines() {
        if line.trim_start().starts_with("```") || line.trim_start().starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        let mut in_code = false;
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            if c == '`' {
                in_code = !in_code;
            } else if c == '#'
                && !in_code
                && (i == 0 || chars[i - 1].is_whitespace() || matches!(chars[i - 1], '(' | ','))
                && chars
                    .get(i + 1)
                    .is_some_and(|n| n.is_alphabetic() || *n == '_')
            {
                let mut j = i + 1;
                while j < chars.len() && is_tag_char(chars[j]) {
                    j += 1;
                }
                let tag: String = chars[i + 1..j].iter().collect();
                let tag = tag.trim_end_matches(['/', '-']).to_owned();
                if !tag.is_empty() {
                    out.push(clean_tag(&tag));
                }
                i = j;
                continue;
            }
            i += 1;
        }
    }
    out
}

/// Paths/names referenced by `![[embed]]` and Markdown `[...](path)` / `![...](path)` links,
/// excluding external URLs and fragment-only anchors.
#[must_use]
pub fn referenced_assets(body: &str) -> Vec<String> {
    let mut refs = Vec::new();
    for line in body.lines() {
        let mut rest = line;
        while let Some(open) = rest.find("![[") {
            let after = &rest[open + 3..];
            let Some(close) = after.find("]]") else {
                break;
            };
            let inner = &after[..close];
            let target = inner
                .split(['|', '#'])
                .next()
                .unwrap_or(inner)
                .trim()
                .trim_start_matches("./")
                .trim_start_matches('/');
            if !target.is_empty() && !target.contains('\n') {
                refs.push(target.to_owned());
            }
            rest = &after[close + 2..];
        }
        let mut md = line;
        while let Some(open) = md.find("](") {
            let after = &md[open + 2..];
            let Some(close) = after.find(')') else {
                break;
            };
            let inner = after[..close].trim();
            let raw_path = if let Some(stripped) = inner.strip_prefix('<') {
                stripped.split('>').next().unwrap_or(stripped).trim()
            } else {
                inner.split_whitespace().next().unwrap_or("")
            };
            let lower = raw_path.to_ascii_lowercase();
            let external = lower.starts_with("http://")
                || lower.starts_with("https://")
                || lower.starts_with("mailto:")
                || raw_path.starts_with('#');
            let clean = raw_path
                .replace("%20", " ")
                .trim_start_matches("./")
                .trim_start_matches('/')
                .to_owned();
            if !external && !clean.is_empty() {
                refs.push(clean);
            }
            md = &after[close + 1..];
        }
    }
    refs
}

// ---------------------------------------------------------------------------
// The export archive
// ---------------------------------------------------------------------------

/// The most bytes a stem keeps: file systems cap a name at 255 bytes, and a member's own
/// extension and a duplicate's ` 2` have to fit after it.
const STEM_BYTES: usize = 200;

/// The most characters a stem keeps.
const STEM_CHARS: usize = 120;

/// Names a file may not have on Windows, whatever its extension (`CON.txt` is as reserved as `CON`).
const RESERVED: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// A control character, or an invisible one that reorders or hides text (the bidirectional marks,
/// the zero-width space, the byte-order mark). The zero-width JOINER and NON-JOINER are not among
/// them: they are part of how a family emoji is one glyph and how Persian and Indic words are
/// spelled, and no file system refuses them.
fn is_unprintable(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{200B}' | '\u{200E}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}'
                | '\u{2066}'..='\u{2069}' | '\u{FEFF}'
        )
}

/// `text` cut to at most `chars` characters and `bytes` bytes, never inside a character.
fn cut(text: &str, chars: usize, bytes: usize) -> &str {
    let mut end = 0;
    for (count, (at, c)) in text.char_indices().enumerate() {
        if count == chars || at + c.len_utf8() > bytes {
            break;
        }
        end = at + c.len_utf8();
    }
    &text[..end]
}

/// A name with every character a platform refuses made safe, uncut: separators, reserved
/// characters and control characters are `-`, the ends lose spaces and dots (Windows drops
/// them), and a reserved device name (`CON`, `NUL`, `COM1`, ...) gets a `_` after its base.
fn cleaned(title: &str) -> String {
    let swapped: String = title
        .chars()
        .map(|c| {
            if is_unprintable(c)
                || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            {
                '-'
            } else {
                c
            }
        })
        .collect();
    let trimmed = swapped.trim().trim_matches('.').trim();
    let (base, rest) = trimmed.split_once('.').unwrap_or((trimmed, ""));
    if RESERVED
        .iter()
        .any(|name| base.trim_end().eq_ignore_ascii_case(name))
    {
        let rest = if rest.is_empty() {
            String::new()
        } else {
            format!(".{rest}")
        };
        return format!("{base}_{rest}");
    }
    trimmed.to_owned()
}

/// A name safe as a file name on every platform: no separators or reserved characters, no control
/// characters, no reserved device name, no leading or trailing dot or space, and short enough for
/// any file system. `Untitled` when nothing is left.
#[must_use]
pub fn file_stem(title: &str) -> String {
    let whole = cleaned(title);
    let kept = cut(&whole, STEM_CHARS, STEM_BYTES).trim_end_matches(['.', ' ']);
    if kept.is_empty() {
        "Untitled".to_owned()
    } else {
        kept.to_owned()
    }
}

/// A document's file name: [`file_stem`]'s rules, with its extension kept when the name has to be
/// cut (`<long name>.pdf` stays a PDF).
#[must_use]
pub fn file_name(title: &str) -> String {
    let whole = cleaned(title);
    let (stem, extension) = match whole.rsplit_once('.') {
        Some((stem, extension))
            if !stem.trim().is_empty()
                && (1..=12).contains(&extension.chars().count())
                && extension.chars().all(char::is_alphanumeric) =>
        {
            (stem, format!(".{extension}"))
        }
        _ => (whole.as_str(), String::new()),
    };
    let room = STEM_BYTES.saturating_sub(extension.len());
    let stem = cut(stem, STEM_CHARS, room).trim_end_matches(['.', ' ']);
    if stem.is_empty() {
        format!("Untitled{extension}")
    } else {
        format!("{stem}{extension}")
    }
}

/// One entry of the archive.
pub struct Entry {
    pub path: String,
    pub bytes: Vec<u8>,
}

/// A ZIP archive of `entries`, stored (not compressed): every reader opens it. A small archive
/// built in memory through the shared streaming writer ([`crate::portable::zip`]), which a large
/// export uses to write a file instead. Names are UTF-8 (general purpose flag bit 11).
#[must_use]
pub fn zip(entries: &[Entry]) -> Vec<u8> {
    let mut writer = ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for entry in entries {
        // A `Vec` sink and an in-memory reader of the declared length cannot fail.
        let _ = writer.add(
            &entry.path,
            entry.bytes.len() as u64,
            entry.bytes.as_slice(),
        );
    }
    writer
        .finish()
        .map(std::io::Cursor::into_inner)
        .unwrap_or_default()
}

/// The text of one exported note: its title as a heading when its words do not start with
/// one, and its tags as a front-matter list, so a re-import finds them again. Links stay
/// as written.
#[must_use]
pub fn markdown_of(
    title: &str,
    body: &str,
    tags: &[String],
    journal_on: Option<&str>,
    mood: Option<&str>,
) -> String {
    markdown_of_with_properties(title, body, tags, journal_on, mood, None)
}

/// Same as [`markdown_of`], preserving custom YAML frontmatter properties when present.
#[must_use]
pub fn markdown_of_with_properties(
    title: &str,
    body: &str,
    tags: &[String],
    journal_on: Option<&str>,
    mood: Option<&str>,
    properties: Option<&serde_json::Value>,
) -> String {
    let mut out = String::new();
    // The title is the file's name, and a name loses what a file system refuses and is cut short:
    // when it would not read back as the title, the file says the title itself.
    let named = file_stem(title) != title.trim();
    // A body beginning with a BOM is normalized by the importer before it checks
    // for front matter. An empty header keeps the body from being reinterpreted.
    let body_needs_front_matter =
        body.starts_with('\u{feff}') || body.starts_with("---\n") || body.starts_with("---\r\n");
    let extra_props: std::collections::BTreeMap<&str, &serde_json::Value> = properties
        .and_then(serde_json::Value::as_object)
        .map(|obj| {
            obj.iter()
                .filter(|(k, _)| !is_reserved_front_key(k))
                .map(|(k, v)| (k.as_str(), v))
                .collect()
        })
        .unwrap_or_default();
    if named
        || !tags.is_empty()
        || journal_on.is_some()
        || !extra_props.is_empty()
        || body_needs_front_matter
    {
        out.push_str("---\n");
        if named {
            out.push_str("title: ");
            out.push_str(&serde_json::to_string(title).unwrap_or_default());
            out.push('\n');
        }
        if let Some(day) = journal_on {
            out.push_str("journal: ");
            out.push_str(day);
            out.push('\n');
            if let Some(mood) = mood {
                out.push_str("mood: ");
                out.push_str(&serde_json::to_string(mood).unwrap_or_default());
                out.push('\n');
            }
        }
        if !tags.is_empty() {
            out.push_str("tags: ");
            out.push_str(&serde_json::to_string(tags).unwrap_or_else(|_| "[]".to_owned()));
            out.push('\n');
        }
        for (key, value) in extra_props {
            out.push_str(key);
            out.push_str(": ");
            out.push_str(&serde_json::to_string(value).unwrap_or_else(|_| "null".to_owned()));
            out.push('\n');
        }
        out.push_str("---\n\n");
    }
    out.push_str(body.trim_end());
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, text: &str) -> SourceFile {
        SourceFile {
            path: path.to_owned(),
            text: text.to_owned(),
            blob: None,
            media_type: None,
        }
    }

    #[test]
    fn an_obsidian_file_is_a_note_with_its_links_and_tags() {
        let parsed = parse(&file(
            "Travel/Paris trip.md",
            "---\ntags: [trip, france]\n---\n# Paris\nSee [[Hotel|the hotel]] and [[Plan#Day 1]] #food #trip\n```\n#not-a-tag\n```\nUse `#code` not.\n",
        ))
        .expect("a note");
        assert_eq!(parsed.title, "Paris trip");
        assert_eq!(parsed.notebook.as_deref(), Some("Travel"));
        assert_eq!(parsed.tags, ["trip", "france", "food"]);
        assert!(parsed.body.starts_with("# Paris"));
        assert!(
            parsed.body.contains("[[Hotel|the hotel]]") && parsed.body.contains("[[Plan#Day 1]]")
        );
        assert!(!parsed.body.contains("---"));
    }

    #[test]
    fn a_journal_entrys_day_and_mood_leave_and_come_back() {
        let text = markdown_of(
            "Tuesday",
            "A walk.",
            &[],
            Some("2026-03-03"),
            Some("calm: mostly"),
        );
        let parsed = parse(&file("Tuesday.md", &text)).expect("a note");
        assert_eq!(parsed.journal_on.as_deref(), Some("2026-03-03"));
        assert_eq!(parsed.mood.as_deref(), Some("calm: mostly"));
        assert_eq!(parsed.body, "A walk.");
        let plain = markdown_of("Plain", "Words.", &[], None, Some("calm"));
        assert!(!plain.contains("mood"), "only an entry carries a mood");
    }

    #[test]
    fn a_heading_is_not_a_tag_and_a_front_matter_list_is_read() {
        let parsed = parse(&file(
            "n.md",
            "---\ntitle: \"Named\"\ntags:\n  - a\n  - b\n---\n# Heading\n## Two\nissue #12 stays text? #a1\n",
        ))
        .expect("a note");
        assert_eq!(parsed.title, "Named");
        assert_eq!(parsed.tags, ["a", "b", "a1"]);
        assert_eq!(parsed.notebook, None);
    }

    #[test]
    fn other_files_are_not_read() {
        assert!(parse(&file("image.png", "x")).is_none());
        assert!(parse(&file(".hidden.md", "x")).is_none());
        assert!(parse(&file("plain.TXT", "words")).is_some());
    }

    #[test]
    fn the_archive_is_a_valid_stored_zip() {
        let bytes = zip(&[
            Entry {
                path: "A.md".to_owned(),
                bytes: b"hello".to_vec(),
            },
            Entry {
                path: "Trip/B.md".to_owned(),
                bytes: b"[[A]]".to_vec(),
            },
        ]);
        assert_eq!(&bytes[..4], b"PK\x03\x04");
        // End of central directory: two entries.
        let end = bytes.len() - 22;
        assert_eq!(&bytes[end..end + 4], b"PK\x05\x06");
        assert_eq!(u16::from_le_bytes([bytes[end + 10], bytes[end + 11]]), 2);
        // The first entry's CRC is the CRC of "hello".
        let mut crc = flate2::Crc::new();
        crc.update(b"hello");
        assert_eq!(
            u32::from_le_bytes([bytes[14], bytes[15], bytes[16], bytes[17]]),
            crc.sum()
        );
        assert!(bytes.windows(5).any(|w| w == b"hello"));
        assert_eq!(file_stem("a/b: c?"), "a-b- c-");
        // A family emoji and a Persian word keep their joiners: the name is the same text.
        let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";
        assert_eq!(file_stem(family), family);
        let persian = "\u{645}\u{6CC}\u{200C}\u{62E}\u{648}\u{627}\u{647}\u{645}";
        assert_eq!(file_stem(persian), persian);
        assert_eq!(file_stem("  "), "Untitled");
    }

    #[test]
    fn a_stem_has_no_separator_control_character_or_reserved_name() {
        assert_eq!(file_stem("a/b\\c"), "a-b-c");
        assert_eq!(file_stem("tab\there\u{7}\u{202E}x"), "tab-here--x");
        assert_eq!(file_stem("../../etc/passwd"), "-..-etc-passwd");
        assert_eq!(file_stem(".."), "Untitled");
        assert_eq!(file_stem("report. "), "report");
        for reserved in ["CON", "nul", "Aux", "com1", "LPT9"] {
            assert_eq!(file_stem(reserved), format!("{reserved}_"));
        }
        assert_eq!(file_stem("CON.txt"), "CON_.txt");
        assert_eq!(file_stem("Console"), "Console");
        assert_eq!(file_stem("COM10"), "COM10");
        // Cut by characters and by bytes, never inside a character, never ending in a dot.
        assert_eq!(file_stem(&"a".repeat(300)).chars().count(), STEM_CHARS);
        let wide = file_stem(&"日".repeat(300));
        assert!(wide.len() <= STEM_BYTES && wide.chars().all(|c| c == '日'));
        assert_eq!(
            file_stem(&format!("{}. x", "a".repeat(119))),
            "a".repeat(119)
        );
    }

    #[test]
    fn a_document_name_keeps_its_extension_when_it_is_cut() {
        assert_eq!(file_name("Receipt.pdf"), "Receipt.pdf");
        assert_eq!(file_name("a/b.pdf"), "a-b.pdf");
        assert_eq!(file_name("NUL.pdf"), "NUL_.pdf");
        assert_eq!(file_name(".pdf"), "pdf");
        let long = file_name(&format!("{}.pdf", "x".repeat(400)));
        assert!(
            long.ends_with(".pdf") && long.chars().count() <= STEM_CHARS + 4,
            "{long}"
        );
        let wide = file_name(&format!("{}.jpeg", "日".repeat(300)));
        assert!(
            wide.ends_with(".jpeg") && wide.len() <= STEM_BYTES,
            "{}",
            wide.len()
        );
        assert_eq!(file_name("  "), "Untitled");
    }

    #[test]
    fn a_title_a_file_name_cannot_hold_is_written_in_the_file_and_read_back_whole() {
        for title in [
            "a/b: \"c\" <d>|e",
            "Line\none",
            "x".repeat(300).as_str(),
            "plain",
        ] {
            let text = markdown_of(title, "Body", &[], None, None);
            let parsed = parse(&SourceFile {
                path: format!("{}.md", file_stem(title)),
                text,
                blob: None,
                media_type: None,
            })
            .expect("a note");
            assert_eq!(parsed.title, title);
            assert_eq!(parsed.body, "Body");
        }
        assert_eq!(
            markdown_of("plain", "Body", &[], None, None),
            "Body\n",
            "a plain title adds nothing"
        );
    }

    #[test]
    fn markdown_round_trip_preserves_front_matter_lookalikes_and_comma_tags() {
        for body in ["---\nMeeting notes\n---\nAgenda", "---\n\n# Heading\n\n---"] {
            let tags = vec!["work, urgent".to_owned()];
            let text = markdown_of("plain", body, &tags, None, None);
            let parsed = parse(&SourceFile {
                path: "plain.md".to_owned(),
                text,
                blob: None,
                media_type: None,
            })
            .expect("a note");
            assert_eq!(parsed.body, body);
            assert_eq!(parsed.tags, tags);
        }
    }

    #[test]
    fn frontmatter_properties_nested_paths_and_embedded_assets_round_trip() {
        let props = serde_json::json!({
            "status": "active",
            "rating": 5,
            "published": true,
            "aliases": ["Alpha", "Beta"],
            "owners": ["Ada", "Lin"]
        });
        let text = markdown_of_with_properties(
            "Project Plan",
            "See [[Spec#Milestones|milestones]] and ![[diagram.png]].\n![alt](<Attachments/shot 1.png>)",
            &[],
            None,
            None,
            Some(&props),
        );
        let parsed = parse(&file("Work/2026/Project Plan.md", &text)).expect("a note");
        assert_eq!(parsed.notebook_path, ["Work", "2026"]);
        assert_eq!(parsed.notebook.as_deref(), Some("2026"));
        assert!(parsed.body.contains("[[Spec#Milestones|milestones]]"));
        assert!(parsed.body.contains("![[diagram.png]]"));
        let parsed_props = parsed.properties.expect("properties parsed");
        assert_eq!(parsed_props["status"], "active");
        assert_eq!(parsed_props["rating"], 5);
        assert_eq!(parsed_props["published"], true);
        assert_eq!(
            parsed_props["aliases"],
            serde_json::json!(["Alpha", "Beta"])
        );
        assert_eq!(parsed_props["owners"], serde_json::json!(["Ada", "Lin"]));
        assert_eq!(
            referenced_assets(&parsed.body),
            vec![
                "diagram.png".to_owned(),
                "Attachments/shot 1.png".to_owned()
            ]
        );
    }
}
