//! Each wikilink has its own token. A picked token names one item, a typed one can
//! match several. Inactive picks survive text removal so undo can restore them.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension};

use crate::commands::entity::{lookup_live, with_rev};
use crate::commands::{CommandCondition, CommandCtx, CommandDefinition, Idempotency};
use crate::error::Result;
use crate::model::Kind;

/// The most mentions one text compiles to: one pathological body cannot write thousands of rows.
pub const MAX_MENTIONS: i64 = 200;

/// The most `mentions` pins one command may carry.
pub const MAX_PINS: usize = 200;

/// `mentions`: the schema fragment of a command whose text takes `@` picks, a property of each
/// command that writes one of [`FIELDS`].
macro_rules! pins_property {
    () => {
        r#""mentions": {
          "type": "array", "maxItems": 200,
          "description": "Items picked from the @ sheet: each `[[title]]` in the words named here means that item.",
          "items": {
            "type": "object", "required": ["title", "id"], "additionalProperties": false,
            "properties": { "title": { "type": "string", "minLength": 1 }, "id": { "type": "string", "minLength": 1 } }
          }
        }"#
    };
}
pub(crate) use pins_property;

/// Where one field's words are kept.
#[derive(Clone, Copy)]
enum Store {
    Column(&'static str, &'static str),
    DocumentText,
}

/// Every prose field that takes mentions, by kind and slot. Titles, names and structured values
/// are never here (owner, 2026-12-04).
const FIELDS: [(Kind, &str, Store); 14] = [
    (Kind::Note, "", Store::Column("note", "body")),
    (Kind::Note, "mood", Store::Column("note", "mood")),
    (Kind::Event, "", Store::Column("event", "description")),
    (Kind::Event, "location", Store::Column("event", "location")),
    (Kind::Task, "", Store::Column("task", "description")),
    (Kind::Touch, "", Store::Column("activity", "notes")),
    (Kind::Workout, "", Store::Column("activity", "notes")),
    (Kind::Transaction, "", Store::Column("txn", "memo")),
    (Kind::Person, "role", Store::Column("person", "role")),
    (Kind::Person, "org", Store::Column("person", "org")),
    (
        Kind::Person,
        "nickname",
        Store::Column("person", "nickname"),
    ),
    (Kind::Person, "met", Store::Column("person", "met")),
    (
        Kind::Reading,
        "context",
        Store::Column("reading", "context"),
    ),
    (Kind::Document, "", Store::DocumentText),
];

/// Every text of an item, read in one statement: its kind, then one column per [`FIELDS`] row in
/// order (each `NULL` unless the item is of that row's kind), then whether it holds rows.
const TEXTS: &str = "SELECT e.kind,
        n.body, n.mood, ev.description, ev.location, t.description, tc.notes, w.notes, x.memo,
        p.role, p.org, p.nickname, p.met, r.context,
        (SELECT d.text FROM document doc
           JOIN derivative d ON d.blob = doc.blob AND d.variant = 'text'
          WHERE doc.id = e.id AND doc.media_type LIKE 'text/%'),
        EXISTS (SELECT 1 FROM mention m WHERE m.source_id = e.id)
   FROM entity e
   LEFT JOIN note n ON n.id = e.id
   LEFT JOIN event ev ON ev.id = e.id
   LEFT JOIN task t ON t.id = e.id
   LEFT JOIN activity tc ON tc.kind = 'touch' AND tc.id = e.id
   LEFT JOIN activity w ON w.kind = 'workout' AND w.id = e.id
   LEFT JOIN txn x ON x.id = e.id
   LEFT JOIN person p ON p.id = e.id
   LEFT JOIN reading r ON r.id = e.id
  WHERE e.id = ?1";

/// Whether a kind keeps words a mention can live in.
fn has_words(kind: Kind) -> bool {
    FIELDS.iter().any(|(k, _, _)| *k == kind)
}

/// A pin the member's pick staged on this commit.
#[derive(Debug, Clone)]
pub struct StagedPin {
    pub source: String,
    pub slot: String,
    pub title: String,
    pub target: String,
}

/// Stage the pins `ctx.input.mentions` carries for every field of `source`, a `kind`: a pick is
/// a title and an item, and it binds wherever in the item's words that title is written.
///
/// # Errors
/// Whatever SQLite refused.
pub fn stage_item_pins(ctx: &CommandCtx<'_, '_>, source: &str, kind: Kind) -> Result<()> {
    for (_, slot, _) in FIELDS.iter().filter(|(k, _, _)| *k == kind) {
        stage_pins(ctx, source, slot)?;
    }
    Ok(())
}

/// Stage the pins `ctx.input.mentions` carries for the words of `source` in `slot` (`""` for the
/// item's own words, an occurrence's `original_start` for its description). A pin whose item is
/// not there, is not linkable or is the source itself is dropped: the words keep
/// their `[[title]]` and mean what the title means.
///
/// # Errors
/// Whatever SQLite refused.
pub fn stage_pins(ctx: &CommandCtx<'_, '_>, source: &str, slot: &str) -> Result<()> {
    let Some(pins) = ctx.input.get("mentions").and_then(|pins| pins.as_array()) else {
        return Ok(());
    };
    for pin in pins {
        let (Some(title), Some(id)) = (
            pin.get("title").and_then(|t| t.as_str()),
            pin.get("id").and_then(|t| t.as_str()),
        ) else {
            continue;
        };
        if id == source {
            continue;
        }
        let Some(bytes) = crate::id::try_parse_id_bytes(id) else {
            continue;
        };
        if pinnable(ctx.connection(), &bytes)? {
            ctx.tx.stage_pin(StagedPin {
                source: source.to_owned(),
                slot: slot.to_owned(),
                title: title.trim().to_owned(),
                target: id.to_owned(),
            });
        }
    }
    Ok(())
}

/// Whether a pick may be pinned: a linkable item. A Locker item is one; a mention holds its title,
/// never its sealed values.
fn pinnable(connection: &Connection, target: &[u8]) -> Result<bool> {
    Ok(connection
        .prepare_cached(
            "SELECT 1 FROM entity e JOIN entity_kind k ON k.code = e.kind
              WHERE e.id = ?1 AND k.linkable = 1",
        )?
        .exists([target])?)
}

// ---------------------------------------------------------------------------
// The words
// ---------------------------------------------------------------------------

/// Every `[[title]]` a text names, in the order they appear, each occurrence once.
///
/// A wikilink is `[[` … `]]` on ONE line with something between. Anything else is text: an
/// unclosed `[[` is skipped rather than swallowing what follows it, and when a second `[[` opens
/// before the first closes the second is the link. Titles are trimmed; `[[Plan]]` and `[[ plan ]]`
/// are two occurrences of one title, and both are kept (a text may name a thing twice). Nothing in
/// a code block is a link. In a table cell the bar before an alias is written `\|`.
fn parse_wikilink(inner: &str) -> (&str, Option<&str>) {
    let (before_pipe, alias) = inner
        .split_once('|')
        .map_or((inner, None), |(left, right)| {
            (
                left.strip_suffix('\\').unwrap_or(left),
                Some(right.trim()).filter(|s| !s.is_empty()),
            )
        });
    let target = before_pipe
        .split_once('#')
        .map_or(before_pipe, |(left, _)| left)
        .trim();
    (target, alias)
}

#[must_use]
pub fn wikilinks(body: &str) -> Vec<String> {
    let mut titles: Vec<String> = Vec::new();
    if !body.contains("[[") {
        return titles;
    }
    let code = crate::rich_text::fenced(body);
    for (index, line) in body.lines().enumerate() {
        if code.iter().any(|lines| lines.contains(&index)) {
            continue;
        }
        let mut rest = line;
        while let Some(open) = rest.find("[[") {
            let after = &rest[open + 2..];
            let Some(close) = after.find("]]") else {
                break;
            };
            let inner = &after[..close];
            if let Some(reopened) = inner.rfind("[[") {
                // The second `[[` opened before the first closed: it is the link.
                rest = &rest[open + 2 + reopened..];
                continue;
            }
            let (title, _) = parse_wikilink(inner);
            if !title.is_empty() {
                titles.push(title.to_owned());
            }
            rest = &after[close + 2..];
        }
    }
    titles
}

/// `body` with every `[[title]]` (or `[[title|alias]]`, `[[title#anchor]]`, `![[title]]`) whose
/// trimmed target is in `titles` written as its alias or plain title. The scan is
/// [`wikilinks`]'s, so what it unlinks is exactly what a mention row was made from.
fn unwikilink(body: &str, indices: &HashSet<i64>) -> String {
    let mut index = 0;
    let mut out = String::with_capacity(body.len());
    let code = crate::rich_text::fenced(body);
    for (at, line) in body.split_inclusive('\n').enumerate() {
        if code.iter().any(|lines| lines.contains(&at)) {
            out.push_str(line);
            continue;
        }
        let mut rest = line;
        loop {
            let Some(open) = rest.find("[[") else {
                out.push_str(rest);
                break;
            };
            let after = &rest[open + 2..];
            let Some(close) = after.find("]]") else {
                out.push_str(rest);
                break;
            };
            let inner = &after[..close];
            if let Some(reopened) = inner.rfind("[[") {
                out.push_str(&rest[..open + 2 + reopened]);
                rest = &rest[open + 2 + reopened..];
                continue;
            }
            let (title, alias) = parse_wikilink(inner);
            let unlink = !title.is_empty() && indices.contains(&index);
            index += i64::from(!title.is_empty());
            if unlink {
                let bang = usize::from(rest[..open].ends_with('!'));
                out.push_str(&rest[..open - bang]);
                out.push_str(alias.unwrap_or(title));
            } else {
                out.push_str(&rest[..open + 2 + close + 2]);
            }
            rest = &after[close + 2..];
        }
    }
    out
}

/// Every text of an entity by slot, whether or not it holds a `[[`, its kind, and whether it
/// holds mention rows already.
fn texts(connection: &Connection, id: &[u8]) -> Result<(String, BTreeMap<String, String>, bool)> {
    let row = connection
        .prepare_cached(TEXTS)?
        .query_row([id], |row| {
            let kind: String = row.get(0)?;
            let mut found = BTreeMap::new();
            for (at, (field_kind, slot, _)) in FIELDS.iter().enumerate() {
                if field_kind.as_str() == kind
                    && let Some(text) = row.get::<_, Option<String>>(at + 1)?
                {
                    found.insert((*slot).to_owned(), text);
                }
            }
            Ok((kind, found, row.get(FIELDS.len() + 1)?))
        })
        .optional()?;
    Ok(row.unwrap_or_default())
}

/// The descriptions of an event's occurrences that hold a `[[`, by slot.
fn occurrence_words(connection: &Connection, id: &[u8]) -> Result<BTreeMap<String, String>> {
    let mut found = BTreeMap::new();
    let mut occurrences = connection.prepare_cached(
        "SELECT original_start, description FROM occurrence
          WHERE series_id = ?1 AND description LIKE '%[[%'",
    )?;
    for row in occurrences.query_map([id], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })? {
        let (slot, text) = row?;
        found.insert(slot, text);
    }
    Ok(found)
}

/// Every text of an entity, by slot, whether or not it holds a `[[`.
fn words_all(connection: &Connection, id: &[u8]) -> Result<(BTreeMap<String, String>, bool)> {
    let (kind, mut found, held) = texts(connection, id)?;
    if kind == Kind::Event.as_str() {
        found.extend(occurrence_words(connection, id)?);
    }
    Ok((found, held))
}

/// What an entity's words are now, by slot: only a text with a `[[` in it can compile to a row.
/// Also whether the entity holds mention rows already.
fn words(connection: &Connection, id: &[u8]) -> Result<(BTreeMap<String, String>, bool)> {
    let (kind, mut found, held) = texts(connection, id)?;
    found.retain(|_, text| text.contains("[["));
    if kind == Kind::Event.as_str() {
        found.extend(occurrence_words(connection, id)?);
    }
    Ok((found, held))
}

// ---------------------------------------------------------------------------
// Compiling
// ---------------------------------------------------------------------------

/// The live items a title names: every linkable kind's, by the title folded as SQLite's `NOCASE`
/// does, through `entity_by_title_nocase`. `CROSS JOIN` keeps the few linkable kinds as the
/// outer loop: left to itself the planner scans every entity. An item never names itself.
pub(crate) const NAMED_BY: &str = "SELECT e.id FROM entity_kind k
       CROSS JOIN entity e ON e.kind = k.code
      WHERE k.linkable = 1 AND e.title = ?2 COLLATE NOCASE AND e.deleted_at IS NULL AND e.id <> ?1
      ORDER BY e.created_at, e.id";
pub(crate) const RESOLVE_WAITING_SQL: &str =
    "INSERT OR IGNORE INTO mention_match(token_id, source_id, target_id, binding)
    SELECT m.token_id, m.source_id, ?1, 0 FROM mention m INDEXED BY mention_by_words
    WHERE m.token_index IS NOT NULL AND m.source_id <> ?1
    AND m.wikilink = (SELECT title FROM entity WHERE id = ?1) COLLATE NOCASE
    AND NOT EXISTS (SELECT 1 FROM mention_match x JOIN entity t ON t.id = x.target_id
                    WHERE x.token_id=m.token_id AND (x.binding <> 0 OR t.deleted_at IS NULL))
    AND EXISTS (SELECT 1 FROM entity e JOIN entity_kind k ON k.code = e.kind
                WHERE e.id = ?1 AND k.linkable = 1 AND e.deleted_at IS NULL)";

type Pins = HashMap<String, Vec<Vec<u8>>>;

fn rebuild(
    connection: &Connection,
    source: &[u8],
    slot: &str,
    text: Option<&str>,
    staged: &Pins,
) -> Result<()> {
    let mut held = connection.prepare_cached(
        "SELECT wikilink,token_id FROM mention WHERE source_id=?1 AND slot=?2
         ORDER BY token_index IS NULL, token_index, rowid",
    )?;
    let mut tokens = HashMap::<String, std::collections::VecDeque<Vec<u8>>>::new();
    for pair in held.query_map(rusqlite::params![source, slot], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
    })? {
        let (title, token) = pair?;
        tokens
            .entry(title.to_lowercase())
            .or_default()
            .push_back(token);
    }
    connection.execute("UPDATE mention SET token_index=NULL WHERE source_id=?1 AND slot=?2 AND token_index IS NOT NULL",rusqlite::params![source,slot])?;
    let mut named = connection.prepare_cached(&format!(
        "INSERT OR IGNORE INTO mention_match(token_id,source_id,target_id,binding)
         SELECT ?3, ?1, id, 0 FROM ({NAMED_BY} LIMIT ?4)"
    ))?;
    let mut bind = connection.prepare_cached(
        "INSERT INTO mention_match(token_id,source_id,target_id,binding) VALUES (?1,?2,?3,?4)
         ON CONFLICT(token_id,target_id) DO NOTHING",
    )?;
    let mut seen = HashMap::<String, usize>::new();
    let mut remaining = MAX_MENTIONS;
    for (index, title) in (0_i64..).zip(wikilinks(text.unwrap_or_default())) {
        if remaining == 0 {
            break;
        }
        let key = title.to_lowercase();
        let offset = seen.entry(key.clone()).or_default();
        let picked = staged.get(&key).and_then(|picks| picks.get(*offset));
        *offset += 1;
        let previous = tokens
            .get_mut(&key)
            .and_then(std::collections::VecDeque::pop_front);
        let repeated = previous.is_none() && *offset > 1;
        let token = if let Some(old) = previous {
            connection.execute(
                "UPDATE mention SET token_index=?1, wikilink=?2 WHERE token_id=?3",
                rusqlite::params![index, title, old],
            )?;
            old
        } else {
            connection.query_row("INSERT INTO mention(token_id,source_id,slot,token_index,wikilink) VALUES(randomblob(16),?1,?2,?3,?4) RETURNING token_id",
                rusqlite::params![source,slot,index,title],|r|r.get(0))?
        };
        // Typing the same words again inherits a single unambiguous pick.
        let inherited: Option<Vec<u8>> =
            if repeated && picked.is_none() {
                connection.query_row(
                "SELECT min(x.target_id) FROM mention m JOIN mention_match x USING(token_id)
                 WHERE m.source_id=?1 AND m.slot=?2 AND m.token_index IS NOT NULL
                   AND m.wikilink=?3 COLLATE NOCASE AND x.binding=1
                 HAVING min(x.target_id)=max(x.target_id)",
                rusqlite::params![source, slot, title], |r| r.get(0)
            ).optional()?
            } else {
                None
            };
        if let Some(target) = picked.map(AsRef::<[u8]>::as_ref).or(inherited.as_deref()) {
            connection.execute("DELETE FROM mention_match WHERE token_id=?1", [&token])?;
            bind.execute(rusqlite::params![token, source, target, 1])?;
            remaining -= 1;
            continue;
        }
        // A match in Trash stays: restoring the item mends the link without an edit here.
        connection.execute(
            "DELETE FROM mention_match WHERE token_id=?1 AND binding=0
                AND EXISTS (SELECT 1 FROM entity t WHERE t.id=target_id AND t.deleted_at IS NULL)",
            [&token],
        )?;
        let (fixed, held_count): (bool, i64) = connection.query_row(
            "SELECT ifnull(max(binding=1),0), count(*) FROM mention_match WHERE token_id=?1",
            [&token],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let before = remaining;
        remaining = (remaining - held_count).max(0);
        if !fixed && remaining > 0 {
            let added = named.execute(rusqlite::params![source, title, token, remaining])?;
            remaining -= i64::try_from(added).unwrap_or(remaining);
        }
        if before == remaining {
            remaining -= 1;
        }
    }
    connection.execute("DELETE FROM mention WHERE source_id=?1 AND slot=?2 AND token_index IS NULL
        AND NOT EXISTS(SELECT 1 FROM mention_match x WHERE x.token_id=mention.token_id AND binding<>0)",
        rusqlite::params![source,slot])?;
    Ok(())
}

/// THE COMMIT DOOR'S STEP: compile the words of every entity the commit changed whose words
/// differ from the last commit's (or that a pin was staged for). `snapshot` is the database as the
/// last commit left it.
///
/// # Errors
/// Whatever SQLite refused.
pub(crate) fn derive(
    connection: &Connection,
    snapshot: &Connection,
    owed: &BTreeSet<String>,
    pins: &[StagedPin],
) -> Result<()> {
    let mut staged: HashMap<(String, String), Pins> = HashMap::new();
    for pin in pins {
        if let Some(target) = crate::id::try_parse_id_bytes(&pin.target) {
            staged
                .entry((pin.source.clone(), pin.slot.clone()))
                .or_default()
                .entry(pin.title.to_lowercase())
                .or_default()
                .push(target.to_vec());
        }
    }
    let mut work: BTreeSet<&String> = owed.iter().collect();
    work.extend(staged.keys().map(|(source, _)| source));
    for id in work {
        let Some(bytes) = crate::id::try_parse_id_bytes(id) else {
            continue;
        };
        let (now, held) = words(connection, &bytes)?;
        if now.is_empty() && !held {
            continue;
        }
        let before = words(snapshot, &bytes)?.0;
        let held_slots: BTreeSet<String> = if held {
            connection
                .prepare_cached("SELECT slot FROM mention WHERE source_id = ?1")?
                .query_map([bytes.as_slice()], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?
        } else {
            BTreeSet::new()
        };
        let none = HashMap::new();
        for slot in now.keys().chain(held_slots.iter()).collect::<BTreeSet<_>>() {
            let pinned = staged.get(&(id.clone(), slot.clone())).unwrap_or(&none);
            let text = now.get(slot);
            if text.is_some()
                && held_slots.contains(slot)
                && before.get(slot) == text
                && pinned.is_empty()
            {
                continue;
            }
            rebuild(connection, &bytes, slot, text.map(String::as_str), pinned)?;
        }
    }
    Ok(())
}

/// THE HOOK the kernel calls when an item is made, renamed or restored: point every mention waiting
/// for this item's title at it, if it is a live linkable item. A mention whose only matches are in
/// Trash is waiting too. A trashed item, a reading, a chat, a
/// container or a label is never a target (`entity_kind.linkable`). Reads `mention_by_words`,
/// the waiting rows by their words, and nothing else of the vault's texts.
pub(crate) fn resolve_waiting(ctx: &CommandCtx<'_, '_>, id: &str) -> Result<()> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    ctx.connection().execute(RESOLVE_WAITING_SQL, [id_bytes])?;
    Ok(())
}

// ---------------------------------------------------------------------------
// `link.remove_mention`
// ---------------------------------------------------------------------------

#[derive(serde::Deserialize)]
struct RemoveMentionInput {
    source: String,
    target: String,
}

fn pre_remove_mention(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let source = match lookup_live(ctx.connection(), ctx.required_str("source")?)? {
        Err(sentence) => return Ok(Some(sentence)),
        Ok(found) => found,
    };
    if !has_words(source.kind) {
        return Ok(Some(format!(
            "A {} has no words to mention anything in.",
            source.kind.noun()
        )));
    }
    let target = crate::id::parse_id_bytes(ctx.required_str("target")?)?;
    let there: i64 = ctx.connection().query_row(
        "SELECT COUNT(*) FROM entity WHERE id = ?1",
        [target],
        |row| row.get(0),
    )?;
    Ok((there == 0).then(|| "That item is not in the vault.".to_owned()))
}

/// `link.remove_mention`: turn the `[[title]]` of one item's words that names `target` back into
/// the plain title, in whichever text holds it (the item's own words and each of an event's
/// occurrences). Only the occurrences whose mention row points at the target are rewritten; the
/// words are the source, so the mention rows follow at the commit. A title two live items carry is
/// one occurrence in the words, so it stops naming both.
fn remove_mention(ctx: &CommandCtx<'_, '_>) -> Result<serde_json::Value> {
    let input: RemoveMentionInput = ctx.parse_input()?;
    let source = crate::id::parse_id_bytes(&input.source)?;
    let target = crate::id::parse_id_bytes(&input.target)?;
    let changed = unlink(ctx, &input.source, &source, &target)?;
    with_rev(
        ctx,
        &input.source,
        serde_json::json!({ "id": input.source, "unlinked": changed }),
    )
}

/// Write the plain title back for every `[[title]]` of `source` that names `target`.
fn unlink(ctx: &CommandCtx<'_, '_>, source_id: &str, source: &[u8], target: &[u8]) -> Result<bool> {
    let connection = ctx.connection();
    let named: Vec<(String, i64)> = connection
        .prepare_cached(
            "SELECT m.slot, m.token_index FROM mention m JOIN mention_match x USING (token_id)
              WHERE m.source_id = ?1 AND x.target_id = ?2 AND m.token_index IS NOT NULL",
        )?
        .query_map(rusqlite::params![source, target], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut by_slot: BTreeMap<String, HashSet<i64>> = BTreeMap::new();
    for (slot, index) in named {
        by_slot.entry(slot).or_default().insert(index);
    }
    let (now, _) = words(connection, source)?;
    let mut changed = false;
    for (slot, indices) in &by_slot {
        let Some(text) = now.get(slot) else {
            continue;
        };
        let rewritten = unwikilink(text, indices);
        if rewritten == *text {
            continue;
        }
        for index in indices {
            connection.execute("UPDATE mention SET token_index=NULL WHERE source_id=?1 AND slot=?2 AND token_index=?3",rusqlite::params![source,slot,index])?;
        }
        changed |= set_words(ctx, source_id, source, slot, &rewritten)?;
    }
    if changed {
        ctx.touch(source_id)?;
        crate::commands::note::clear_teaching_starter(ctx, source_id)?;
    }
    Ok(changed)
}

/// A purged item is no longer anything a mention can name: every text that pinned or resolved to
/// it reads as the plain title, in the same commit.
pub(crate) fn unlink_purged(ctx: &CommandCtx<'_, '_>, target: &[u8]) -> Result<()> {
    let sources: Vec<Vec<u8>> = ctx
        .connection()
        .prepare_cached("SELECT DISTINCT source_id FROM mention_match WHERE target_id = ?1")?
        .query_map([target], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for source in sources {
        let id = crate::id::format_id_bytes(&source)?;
        unlink(ctx, &id, &source, target)?;
    }
    Ok(())
}

/// `text` with every plain occurrence of `title` written as `[[title]]`: exact (the same letters),
/// on word boundaries, and never inside a `[[…]]` that is already there.
fn wikify(text: &str, title: &str) -> String {
    if title.trim().is_empty() {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len() + 4);
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(open) = rest.find("[[")
            && let Some(close) = rest[open..].find("]]")
            && rest.find(title).is_none_or(|at| at > open)
        {
            let end = open + close + 2;
            out.push_str(&rest[..end]);
            rest = &rest[end..];
            continue;
        }
        let Some(at) = rest.find(title) else {
            out.push_str(rest);
            break;
        };
        let before = rest[..at].chars().next_back();
        let after = rest[at + title.len()..].chars().next();
        let bounded =
            !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric);
        out.push_str(&rest[..at]);
        if bounded {
            out.push_str("[[");
            out.push_str(title);
            out.push_str("]]");
        } else {
            out.push_str(title);
        }
        rest = &rest[at + title.len()..];
    }
    out
}

/// `link.add_mention`: link the plain name of `target` in `source`'s words: each exact, whole-word
/// occurrence becomes `[[Title]]` pinned to the target, in whichever text holds it. It only ever
/// follows a member's tap on a suggestion; nothing links by itself.
fn add_mention(ctx: &CommandCtx<'_, '_>) -> Result<serde_json::Value> {
    let input: RemoveMentionInput = ctx.parse_input()?;
    let source = crate::id::parse_id_bytes(&input.source)?;
    let title: String = ctx.connection().query_row(
        "SELECT title FROM entity WHERE id = ?1",
        [crate::id::parse_id_bytes(&input.target)?],
        |row| row.get(0),
    )?;
    let (now, _) = words_all(ctx.connection(), &source)?;
    let mut changed = false;
    for (slot, text) in &now {
        let linked = wikify(text, &title);
        if linked != *text && set_words(ctx, &input.source, &source, slot, &linked)? {
            changed = true;
            stage_pin_for(ctx, &input.source, slot, &title, &input.target);
        }
    }
    if changed {
        ctx.touch(&input.source)?;
    }
    with_rev(
        ctx,
        &input.source,
        serde_json::json!({ "id": input.source, "linked": changed }),
    )
}

fn stage_pin_for(ctx: &CommandCtx<'_, '_>, source: &str, slot: &str, title: &str, target: &str) {
    ctx.tx.stage_pin(StagedPin {
        source: source.to_owned(),
        slot: slot.to_owned(),
        title: title.to_owned(),
        target: target.to_owned(),
    });
}

fn pre_add_mention(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    if let Some(sentence) = pre_remove_mention(ctx)? {
        return Ok(Some(sentence));
    }
    let title: String = ctx.connection().query_row(
        "SELECT title FROM entity WHERE id = ?1",
        [crate::id::parse_id_bytes(ctx.required_str("target")?)?],
        |row| row.get(0),
    )?;
    let source = crate::id::parse_id_bytes(ctx.required_str("source")?)?;
    let (found, _) = words_all(ctx.connection(), &source)?;
    let names = found
        .values()
        .any(|text| !title.is_empty() && wikify(text, &title) != *text);
    Ok((!names).then(|| format!("“{title}” is not written out in its words.")))
}

fn set_words(
    ctx: &CommandCtx<'_, '_>,
    id: &str,
    id_bytes: &[u8],
    slot: &str,
    text: &str,
) -> Result<bool> {
    let connection = ctx.connection();
    let kind: String =
        connection.query_row("SELECT kind FROM entity WHERE id = ?1", [id_bytes], |row| {
            row.get(0)
        })?;
    let Some((_, _, store)) = FIELDS
        .iter()
        .find(|(k, s, _)| k.as_str() == kind && *s == slot)
    else {
        return Ok(kind == Kind::Event.as_str()
            && connection.execute(
                "UPDATE occurrence SET description = ?3 WHERE series_id = ?1 AND original_start = ?2",
                rusqlite::params![id_bytes, slot, text],
            )? > 0);
    };
    let changed = match *store {
        Store::Column(table, column) => {
            connection.execute(
                &format!("UPDATE {table} SET {column} = ?2 WHERE id = ?1 AND {column} <> ?2"),
                rusqlite::params![id_bytes, text],
            )? > 0
        }
        Store::DocumentText => crate::commands::document::set_text(ctx, id, text)?,
    };
    if changed && kind == Kind::Note.as_str() {
        crate::commands::note::sync_sort_title(connection, id)?;
    }
    Ok(changed)
}

#[must_use]
pub fn definitions() -> Vec<CommandDefinition> {
    const REMOVE_MENTION: &[CommandCondition] = &[CommandCondition {
        predicate: "source_is_live_with_words_and_target_is_an_item",
        check: pre_remove_mention,
    }];
    const ADD_MENTION: &[CommandCondition] = &[CommandCondition {
        predicate: "source_is_live_and_writes_the_targets_name_out",
        check: pre_add_mention,
    }];
    vec![
        CommandDefinition::plain(
            "link.add_mention",
            "link",
            r#"{
          "type": "object",
          "required": ["source", "target"],
          "additionalProperties": false,
          "properties": {
            "source": { "type": "string", "minLength": 1 },
            "target": { "type": "string", "minLength": 1 }
          }
        }"#,
            Idempotency::Idempotent,
            ADD_MENTION,
            add_mention,
        ),
        CommandDefinition::plain(
            "link.remove_mention",
            "link",
            r#"{
          "type": "object",
          "required": ["source", "target"],
          "additionalProperties": false,
          "properties": {
            "source": { "type": "string", "minLength": 1 },
            "target": { "type": "string", "minLength": 1 }
          }
        }"#,
            Idempotency::Idempotent,
            REMOVE_MENTION,
            remove_mention,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::{NAMED_BY, RESOLVE_WAITING_SQL, wikify, wikilinks};

    #[test]
    fn a_plain_name_is_linked_whole_word_exact_and_never_inside_a_link() {
        assert_eq!(wikify("Ask Ana and ana", "Ana"), "Ask [[Ana]] and ana");
        assert_eq!(wikify("Banana, Ana.", "Ana"), "Banana, [[Ana]].");
        assert_eq!(wikify("[[Ana]] and Ana", "Ana"), "[[Ana]] and [[Ana]]");
        assert_eq!(
            wikify("see [[Ana Diaz]] then Ana", "Ana"),
            "see [[Ana Diaz]] then [[Ana]]"
        );
        assert_eq!(wikify("nothing", ""), "nothing");
    }

    #[test]
    fn a_wikilink_is_two_brackets_on_one_line_with_something_between() {
        assert_eq!(
            wikilinks("see [[Plan]] and [[ plan ]] and [[Mum]]"),
            ["Plan", "plan", "Mum"]
        );
        assert!(wikilinks("[[]] [[   ]] [[unclosed").is_empty());
        assert!(wikilinks("[[one\ntwo]]").is_empty());
        assert_eq!(wikilinks("[[a [[b]]"), ["b"]);
    }

    #[test]
    fn mention_resolution_plans_the_production_title_lookup() {
        let directory = tempfile::tempdir().expect("a directory");
        let vault =
            crate::Vault::create(directory.path().join("vault.db")).expect("a founded schema");
        let plan = vault
            .read(|connection| {
                let mut statement =
                    connection.prepare(&format!("EXPLAIN QUERY PLAN {NAMED_BY}"))?;
                let rows = statement
                    .query_map(rusqlite::params!["note:source", "Target"], |row| {
                        row.get::<_, String>(3)
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(rows.join("\n"))
            })
            .expect("the production query has a plan");
        assert!(plan.contains("entity_by_title_nocase"), "{plan}");
        assert!(!plan.contains("SCAN e"), "{plan}");
    }

    #[test]
    fn waiting_mentions_use_the_production_word_indexed_update() {
        let directory = tempfile::tempdir().expect("a directory");
        let vault =
            crate::Vault::create(directory.path().join("vault.db")).expect("a founded schema");
        let plan = vault
            .read(|connection| {
                let mut statement =
                    connection.prepare(&format!("EXPLAIN QUERY PLAN {RESOLVE_WAITING_SQL}"))?;
                let rows = statement
                    .query_map(rusqlite::params!["person:target"], |row| {
                        row.get::<_, String>(3)
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(rows.join("\n"))
            })
            .expect("the production update has a plan");
        assert!(plan.contains("mention_by_words"), "{plan}");
        assert!(!plan.contains("SCAN mention"), "{plan}");
    }
}

/// A year-3-sized vault: the commit door's step does bounded work, counted in statements, never in
/// seconds. A text no one edited costs the door nothing beyond one read per changed item, an edit
/// costs the same however large the vault is, and the reads it makes are the ones the plans test.
#[cfg(test)]
mod year_three {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use rusqlite::trace::{TraceEvent, TraceEventCodes};
    use serde_json::json;

    use crate::commands::Registry;
    use crate::model::Kind;
    use crate::{Command, CommandStatus, Principal, Vault};

    struct Year {
        _directory: tempfile::TempDir,
        vault: Vault,
        registry: Registry,
        people: Vec<String>,
        notes: Vec<String>,
        tasks: Vec<String>,
    }

    fn count_statements<T>(vault: &Vault, action: impl FnOnce() -> T) -> (T, usize) {
        let statements = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&statements);
        vault
            .with_exclusive_connection(|connection| {
                connection.trace_v2(
                    TraceEventCodes::SQLITE_TRACE_STMT,
                    Some(move |event: TraceEvent<'_>| {
                        // The search index file's own pages are the index's to bound, not the door's.
                        if matches!(&event, TraceEvent::Stmt(_, text) if !text.contains("'ix'")) {
                            seen.fetch_add(1, Ordering::Relaxed);
                        }
                    }),
                )
            })
            .expect("installed the statement trace");
        let result = action();
        vault
            .with_exclusive_connection(|connection| {
                connection.trace_v2(TraceEventCodes::empty(), None::<fn(TraceEvent<'_>)>)
            })
            .expect("removed the statement trace");
        (result, statements.load(Ordering::Relaxed))
    }

    fn run(year: &Year, name: &str, input: serde_json::Value) -> serde_json::Value {
        let outcome = year
            .vault
            .execute(
                &year.registry,
                &Principal::owner("test"),
                &Command::new(name, input),
            )
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(
            outcome.status,
            CommandStatus::Executed,
            "{name}: {outcome:?}"
        );
        outcome.output
    }

    /// People, notes and tasks in bulk; every fifth note and every tenth task names two people.
    /// Founding commits thousands of owed items at once, so the door's step runs over all of them.
    fn found(people: usize, notes: usize, tasks: usize) -> (Year, usize) {
        let directory = tempfile::tempdir().expect("a directory");
        let vault = Vault::create(directory.path().join("vault.db")).expect("a founded vault");
        let now = vault.clock().now_text();
        let ids =
            |count: usize| -> Vec<String> { (0..count).map(|_| vault.ids().next()).collect() };
        let (people, notes, tasks) = (ids(people), ids(notes), ids(tasks));
        // Both fixtures resolve both tokens, including the per-target integrity triggers.
        let roster = people.len();
        let list = vault.ids().next();
        let (founded, statements) = count_statements(&vault, || {
            vault
                .commit(|tx| {
                    let connection = tx.connection();
                    tx.insert_entity_in(&list, Kind::TaskList, "Home", None, &now)?;
                    connection.execute(
                        "INSERT INTO grouping (id, kind) VALUES (?1, 'task_list')",
                        [crate::id::parse_id_bytes(&list)?],
                    )?;
                    for (n, id) in people.iter().enumerate() {
                        tx.insert_entity(id, Kind::Person, &format!("Person {n}"), &now)?;
                        connection.execute(
                            "INSERT INTO person (id) VALUES (?1)",
                            [crate::id::parse_id_bytes(id)?],
                        )?;
                    }
                    for (n, id) in notes.iter().enumerate() {
                        tx.insert_entity(id, Kind::Note, &format!("Note {n}"), &now)?;
                        let body = if n % 5 == 0 {
                            format!(
                                "with [[Person {}]] and [[Person {}]]",
                                n % roster,
                                (n + 1) % roster
                            )
                        } else {
                            "plain words".to_owned()
                        };
                        connection.execute(
                            "INSERT INTO note (id, body) VALUES (?1, ?2)",
                            rusqlite::params![crate::id::parse_id_bytes(id)?, body],
                        )?;
                    }
                    for (n, id) in tasks.iter().enumerate() {
                        tx.insert_entity_in(
                            id,
                            Kind::Task,
                            &format!("Task {n}"),
                            Some(&list),
                            &now,
                        )?;
                        let words = (n % 10 == 0).then(|| {
                            format!(
                                "ask [[Person {}]] and [[Person {}]]",
                                n % roster,
                                (n + 2) % roster
                            )
                        });
                        connection.execute(
                            "INSERT INTO task (id, description) VALUES (?1, ?2)",
                            rusqlite::params![crate::id::parse_id_bytes(id)?, words],
                        )?;
                    }
                    Ok(())
                })
                .expect("the year lands")
        });
        drop(founded);
        let year = Year {
            _directory: directory,
            vault,
            registry: Registry::with_system_commands().expect("the registry"),
            people,
            notes,
            tasks,
        };
        (year, statements)
    }

    fn mention_rows(year: &Year) -> i64 {
        year.vault
            .read(|c| Ok(c.query_row("SELECT COUNT(*) FROM mention", [], |r| r.get(0))?))
            .expect("a count")
    }

    #[test]
    fn the_door_does_bounded_work_whatever_the_size_of_the_vault() {
        let (small, _) = found(30, 100, 50);
        let (big, founding) = found(300, 3_000, 1_500);
        // 600 notes and 150 tasks have words; each names two people: 1_500 rows.
        assert_eq!(mention_rows(&big), (600 + 150) * 2);
        let _ = founding;
        // The door's step alone, over every item of the year at once, against an empty "before"
        // so every text compiles again. It is linear and nothing else: an item without words
        // costs one read; a text with words costs the same constant, however many items the vault
        // holds. The constant is read off the small vault and must price the big one exactly.
        let door = |year: &Year| {
            let owed: std::collections::BTreeSet<String> = year
                .people
                .iter()
                .chain(&year.notes)
                .chain(&year.tasks)
                .cloned()
                .collect();
            let before = tempfile::tempdir().expect("a directory");
            let empty = Vault::create(before.path().join("vault.db")).expect("an empty vault");
            let (derived, statements) = count_statements(&year.vault, || {
                let (now, then) = (year.vault.connection(), empty.connection());
                super::derive(&now, &then, &owed, &[])
            });
            derived.expect("the door's step");
            (owed.len(), statements)
        };
        let ((small_items, small_door), (big_items, big_door)) = (door(&small), door(&big));
        let (small_texts, big_texts) = (20 + 5, 600 + 150);
        let per_text = (small_door - (small_items - small_texts)) / small_texts;
        assert_eq!(
            small_door,
            (small_items - small_texts) + small_texts * per_text,
            "a text costs a constant {per_text} statements"
        );
        assert_eq!(
            big_door,
            (big_items - big_texts) + big_texts * per_text,
            "the door is linear in the items changed and constant per text: {big_door} for {big_items}"
        );
        assert!(per_text <= 24, "a text costs {per_text} statements");

        let statements = |year: &Year, name: &str, input: serde_json::Value| {
            count_statements(&year.vault, || run(year, name, input)).1
        };
        // An edit that adds two mentions costs the same in either vault.
        let edit = |year: &Year| {
            statements(
                year,
                "note.edit",
                json!({ "id": year.notes[1], "body": "now [[Person 1]] and [[Person 2]]" }),
            )
        };
        // The first commit of a session opens the read snapshot the door compares against; measure
        // the steady state.
        for year in [&small, &big] {
            run(
                year,
                "note.edit",
                json!({ "id": year.notes[11], "body": "warm [[Person 3]]" }),
            );
        }
        let (a, b) = (edit(&small), edit(&big));
        assert_eq!(
            a, b,
            "a note's edit is bounded by its words, not by the vault"
        );
        // The bulk seed leaves the large vault's tasks beyond INLINE_COMMIT. Compare
        // replacements after both tasks have indexed words to remove.
        let retitle = |year: &Year, title: &str| {
            statements(
                year,
                "task.edit",
                json!({ "id": year.tasks[10], "title": title }),
            )
        };
        let indexed = retitle(&small, "Prepare");
        let pending = retitle(&big, "Prepare");
        assert!(
            pending <= indexed,
            "initial index {pending} vs replacement {indexed}"
        );
        assert_eq!(retitle(&small, "Retitled"), retitle(&big, "Retitled"));
        // A pick pins one of two items sharing a title, in a vault of any size.
        let twin = {
            let id = big.people[7].clone();
            run(
                &big,
                "entity.retitle",
                json!({ "id": id, "title": "Person 8" }),
            );
            id
        };
        let pinned = statements(
            &big,
            "note.edit",
            json!({ "id": big.notes[2], "body": "[[Person 8]]",
                    "mentions": [{ "title": "Person 8", "id": twin }] }),
        );
        assert!(pinned <= b + 6, "{pinned} against {b}");
        let held: Vec<Option<Vec<u8>>> = big
            .vault
            .read(|c| {
                Ok(
                    c.prepare("SELECT CASE WHEN x.binding IN (1, 2) THEN x.target_id END FROM mention m LEFT JOIN mention_match x USING (token_id) WHERE m.token_index IS NOT NULL AND m.source_id = ?1")?
                        .query_map([crate::id::parse_id_bytes(&big.notes[2])?], |r| r.get(0))?
                        .collect::<rusqlite::Result<_>>()?,
                )
            })
            .expect("rows");
        assert_eq!(held.len(), 1, "two Person 8s, one row: {held:?}");
        assert_eq!(
            held[0].as_deref(),
            Some(crate::id::parse_id_bytes(&twin).unwrap().as_slice())
        );
    }

    /// Every statement the door runs per item is served by a key: no scan of a table the
    /// vault's years fill, and no temporary B-tree.
    #[test]
    fn the_door_reads_by_key() {
        let (year, _) = found(30, 100, 50);
        let statements = [
            "SELECT e.kind,
                    COALESCE(n.body, ev.description, t.description, tc.notes, w.notes, x.memo),
                    EXISTS (SELECT 1 FROM mention m WHERE m.source_id = e.id)
               FROM entity e
               LEFT JOIN note n ON n.id = e.id
               LEFT JOIN event ev ON ev.id = e.id
               LEFT JOIN task t ON t.id = e.id
               LEFT JOIN activity tc ON tc.kind = 'touch' AND tc.id = e.id
               LEFT JOIN activity w ON w.kind = 'workout' AND w.id = e.id
               LEFT JOIN txn x ON x.id = e.id
              WHERE e.id = ?1",
            "SELECT original_start, description FROM occurrence
              WHERE series_id = ?1 AND description LIKE '%[[%'",
            "SELECT slot FROM mention WHERE source_id = ?1",
            "SELECT m.wikilink, x.target_id FROM mention m JOIN mention_match x USING (token_id)
              WHERE m.source_id = ?1 AND m.slot = ?2 AND m.token_index IS NOT NULL AND x.binding IN (1, 2)",
            "DELETE FROM mention WHERE source_id = ?1 AND slot = ?2",
            "SELECT m.slot, m.token_index FROM mention m JOIN mention_match x USING (token_id)
              WHERE m.source_id = ?1 AND x.target_id = ?2 AND m.token_index IS NOT NULL",
            "SELECT 1 FROM entity e JOIN entity_kind k ON k.code = e.kind
              WHERE e.id = ?1 AND k.linkable = 1",
        ];
        year.vault
            .read(|connection| {
                for sql in statements {
                    let mut plan = connection.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
                    let rows = plan
                        .query_map(
                            rusqlite::params_from_iter(
                                [vec![0_u8; 16], vec![0_u8; 16]]
                                    .into_iter()
                                    .take(sql.matches('?').count()),
                            ),
                            |row| row.get::<_, String>(3),
                        )?
                        .collect::<rusqlite::Result<Vec<_>>>()?;
                    let plan = rows.join("\n");
                    assert!(!plan.contains("TEMP B-TREE"), "{sql}\n{plan}");
                    for scanned in [
                        "SCAN e",
                        "SCAN n",
                        "SCAN t",
                        "SCAN ev",
                        "SCAN occurrence",
                        "SCAN mention",
                    ] {
                        assert!(!plan.contains(scanned), "{sql}\n{plan}");
                    }
                }
                Ok(())
            })
            .expect("plans");
    }

    /// An earlier version of the words comes back and its links with it; an Undo of the edit that
    /// removed the words does too. Both are commits like any other, so the door compiles them.
    #[test]
    fn a_restored_version_and_an_undo_recompile_their_words() {
        let (year, _) = found(30, 100, 50);
        let note = year.notes[3].clone();
        run(
            &year,
            "note.edit",
            json!({ "id": note, "body": "see [[Person 4]]" }),
        );
        let held = || mention_rows(&year);
        let with = held();
        run(&year, "note.edit", json!({ "id": note, "body": "plain" }));
        assert_eq!(held(), with - 1);
        let seq: i64 = year
            .vault
            .read(|c| {
                Ok(c.query_row(
                    "SELECT seq FROM revision WHERE entity_id = ?1 AND body = 'see [[Person 4]]'",
                    [crate::id::parse_id_bytes(&note)?],
                    |r| r.get(0),
                )?)
            })
            .expect("the earlier version");
        run(
            &year,
            "note.restore_version",
            json!({ "id": note, "seq": seq }),
        );
        assert_eq!(held(), with, "the words came back with their link");
    }
}
