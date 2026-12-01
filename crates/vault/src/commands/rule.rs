//! `rule.*`: "a line matching this goes in that category" (#1099, seam S2).
//!
//! A rule matches by **what the line's words say** (the statement's own text,
//! kept in `source.stated`, so renaming a line never changes what matches it) —
//! `is`, `contains` or `matches` (a wildcard: `*` any run, `?` one character,
//! everything else literal; no regex) — and optionally by an amount range on the
//! **magnitude** and by account. The pattern is one JSON value on the row:
//! `{"match", "text", "min", "max", "account"}`, the keys a rule does not use
//! left out.
//!
//! All matching rules apply, ordered by `(specificity, position, id)` ascending;
//! the last one to set the category wins, so the most specific rule decides and
//! a tie goes to the later position. Specificity is the kind's weight (three for
//! `is`, two for `matches`, one for `contains`) plus one for each of the lower
//! bound, the upper bound and the account that is set.
//!
//! A rule may also carry a **display name**: the payee, as the member wants to read it. Applying the
//! rule retitles a line it decides (the last matching rule that has a name wins, as for the
//! category) whose title is still the bank's words; a title the member chose stays unless `overwrite`
//! says to replace it. The bank's words are never touched: they stay in `source.stated`, and the
//! match reads them.
//!
//! A rule is a row of its own (`rule`), not part of its category's snapshot (B1): adding or editing
//! one writes no copy of the category's other rules or its budgets. Its pattern is a JSON object the
//! vault defines, so it carries `"v":1`; the table refuses a pattern without a way to match, a
//! look-for text, or an amount range that is negative or upside down.
//!
//! `apply` and `centraid_apps_money::rules` implement ONE spec, independently,
//! and a test in the app crate runs both against the same fixture.

use serde_json::{Value as Json, json};

use crate::commands::money::{fileable, is_live};
use crate::commands::{CommandCondition, CommandCtx, CommandDefinition, Idempotency, Risk};
use crate::error::Result;
use crate::model::Kind;

/// The words a pattern's `match` takes.
pub const MATCH_KINDS: [&str; 3] = ["is", "contains", "matches"];

/// A description as a rule sees it: trimmed, runs of whitespace collapsed to one
/// space, ASCII upper-cased (anything else is left as written). Whitespace is
/// Rust's `char::is_whitespace` (Unicode `White_Space`).
#[must_use]
pub fn normalise(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_uppercase()
}

/// `*` is any run (including none), `?` is exactly one character, everything
/// else is literal; the whole string must match.
#[must_use]
pub fn wildcard_matches(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let (mut p, mut t) = (0usize, 0usize);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == text[t]) && pattern[p] != '*' {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some((p, t));
            p += 1;
        } else if let Some((star_p, star_t)) = star {
            p = star_p + 1;
            t = star_t + 1;
            star = Some((star_p, star_t + 1));
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}

/// One rule, loaded.
#[derive(Debug, Clone)]
pub struct Rule {
    pub id: String,
    pub kind: String,
    /// Already [`normalise`]d.
    pub text: String,
    pub min: Option<i64>,
    pub max: Option<i64>,
    pub account: Option<String>,
    pub category: String,
    /// The name a matched line shows, when the rule has one.
    pub display_name: Option<String>,
    pub position: f64,
}

impl Rule {
    /// `is` weighs 3, `matches` 2, `contains` 1, plus 1 for each of the lower
    /// bound, the upper bound and the account that is set.
    #[must_use]
    pub fn specificity(&self) -> i64 {
        let kind = match self.kind.as_str() {
            "is" => 3,
            "matches" => 2,
            _ => 1,
        };
        kind + i64::from(self.min.is_some())
            + i64::from(self.max.is_some())
            + i64::from(self.account.is_some())
    }

    /// Does this rule match a line? `normalised` is the line's description after
    /// [`normalise`]; `magnitude` is its amount without the sign.
    #[must_use]
    pub fn matches(&self, normalised: &str, magnitude: i64, account_id: &str) -> bool {
        let text_ok = match self.kind.as_str() {
            "is" => normalised == self.text,
            "contains" => normalised.contains(&self.text),
            _ => wildcard_matches(&self.text, normalised),
        };
        text_ok
            && self.min.is_none_or(|min| magnitude >= min)
            && self.max.is_none_or(|max| magnitude <= max)
            && self.account.as_deref().is_none_or(|id| id == account_id)
    }
}

/// What a rule is made of, before it is stored: the words a member typed.
struct Draft {
    kind: String,
    text: String,
    min: Option<i64>,
    max: Option<i64>,
    account: Option<String>,
    category: String,
    display_name: Option<String>,
}

fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Rule> {
    let match_text: String = row.get(2)?;
    Ok(Rule {
        id: crate::id::get_id(row, 0)?,
        kind: row.get(1)?,
        text: normalise(&match_text),
        min: row.get(3)?,
        max: row.get(4)?,
        account: crate::id::get_opt_id(row, 8)?,
        category: crate::id::get_id(row, 5)?,
        display_name: row.get(6)?,
        position: row.get(7)?,
    })
}

/// Every rule, in the order they apply.
pub fn load(connection: &rusqlite::Connection) -> Result<Vec<Rule>> {
    let mut rules: Vec<Rule> = connection
        .prepare(
            "SELECT id, match_mode, match_text, min_minor, max_minor, category_id, display_name, position, account_id FROM rule",
        )?
        .query_map([], from_row)?
        .collect::<rusqlite::Result<_>>()?;
    rules.sort_by(|a, b| {
        a.specificity()
            .cmp(&b.specificity())
            .then(a.position.total_cmp(&b.position))
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(rules)
}

/// The draft a command states, over the stored one when it edits.
fn draft(ctx: &CommandCtx<'_, '_>, base: Option<&Rule>, held_text: Option<&str>) -> Draft {
    let stated = |key: &str| ctx.input.get(key);
    let text = |key: &str, held: Option<String>| match stated(key) {
        None => held,
        Some(value) => value.as_str().map(|text| text.trim().to_owned()),
    };
    let int = |key: &str, held: Option<i64>| match stated(key) {
        None => held,
        Some(value) => value.as_i64(),
    };
    Draft {
        kind: text("match", base.map(|rule| rule.kind.clone())).unwrap_or_default(),
        text: text("text", held_text.map(str::to_owned)).unwrap_or_default(),
        min: int("min", base.and_then(|rule| rule.min)),
        max: int("max", base.and_then(|rule| rule.max)),
        account: text("account_id", base.and_then(|rule| rule.account.clone())),
        category: text("category_id", base.map(|rule| rule.category.clone())).unwrap_or_default(),
        display_name: text(
            "display_name",
            base.and_then(|rule| rule.display_name.clone()),
        ),
    }
}

fn judge(ctx: &CommandCtx<'_, '_>, draft: &Draft, moved: bool) -> Result<Option<String>> {
    let connection = ctx.connection();
    if draft.text.is_empty() {
        return Ok(Some("A rule needs something to look for.".to_owned()));
    }
    if let (Some(min), Some(max)) = (draft.min, draft.max)
        && min > max
    {
        return Ok(Some(
            "The smallest amount is more than the largest.".to_owned(),
        ));
    }
    if draft.display_name.as_deref().is_some_and(str::is_empty) {
        return Ok(Some("A name needs a letter in it.".to_owned()));
    }
    if draft.min.is_some_and(|min| min < 0) || draft.max.is_some_and(|max| max < 0) {
        return Ok(Some("An amount range is never negative.".to_owned()));
    }
    if let Some(account) = &draft.account
        && !is_live(connection, account, Kind::Account)?
    {
        return Ok(Some("There is no Money account with that id.".to_owned()));
    }
    // A rule that already files under an archived category may be edited in
    // another way; only a new choice of category must be a live one.
    if moved {
        return fileable(connection, &draft.category);
    }
    Ok(None)
}

fn stored(ctx: &CommandCtx<'_, '_>, id: &str) -> Result<Option<(Rule, String)>> {
    use rusqlite::OptionalExtension;
    let Some(id_bytes) = crate::id::try_parse_id_bytes(id) else {
        return Ok(None);
    };
    Ok(ctx
        .connection()
        .query_row(
            "SELECT id, match_mode, match_text, min_minor, max_minor, category_id, display_name, position, account_id
               FROM rule WHERE id = ?1",
            [id_bytes],
            |row| Ok((from_row(row)?, row.get::<_, String>(2)?)),
        )
        .optional()?)
}

fn pre_add(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    if let Some(id) = ctx.optional_str("id")
        && stored(ctx, id)?.is_some()
    {
        return Ok(Some("A rule with that id already exists.".to_owned()));
    }
    judge(ctx, &draft(ctx, None, None), true)
}

#[derive(serde::Deserialize)]
struct AddRuleInput {
    id: Option<String>,
    #[serde(rename = "match")]
    kind: String,
    text: String,
    min: Option<i64>,
    max: Option<i64>,
    account_id: Option<String>,
    category_id: String,
    display_name: Option<String>,
    position: Option<f64>,
}

fn add(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: AddRuleInput = ctx.parse_input()?;
    let draft = Draft {
        kind: input.kind.trim().to_owned(),
        text: input.text.trim().to_owned(),
        min: input.min,
        max: input.max,
        account: input.account_id.map(|s| s.trim().to_owned()),
        category: input.category_id.trim().to_owned(),
        display_name: input.display_name.map(|s| s.trim().to_owned()),
    };
    let id = input.id.unwrap_or_else(|| ctx.next_id());
    let position: f64 = match input.position {
        Some(position) => position,
        None => ctx.connection().query_row(
            "SELECT COALESCE(MAX(position), -1) + 1 FROM rule",
            [],
            |row| row.get(0),
        )?,
    };
    ctx.connection().execute(
        "INSERT INTO rule (id, match_mode, match_text, min_minor, max_minor, category_id, display_name, position, created_at, account_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        rusqlite::params![
            crate::id::parse_id_bytes(&id)?,
            draft.kind,
            draft.text,
            draft.min,
            draft.max,
            crate::id::parse_id_bytes(&draft.category)?,
            draft.display_name,
            position,
            ctx.now_ms,
            crate::id::parse_opt_id_bytes(draft.account.as_deref())?,
        ],
    )?;
    Ok(json!({ "id": id, "position": position }))
}

fn pre_edit(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let Some((rule, held_text)) = stored(ctx, ctx.required_str("id")?)? else {
        return Ok(Some("There is no such rule.".to_owned()));
    };
    if let Some(expected) = ctx.input.get("expected_current") {
        let expected_mode = expected.get("match_mode").and_then(Json::as_str);
        let expected_text = expected.get("match_text").and_then(Json::as_str);
        let expected_min = expected.get("min_minor").and_then(|v| {
            if v.is_null() {
                Some(None)
            } else {
                v.as_i64().map(Some)
            }
        });
        let expected_max = expected.get("max_minor").and_then(|v| {
            if v.is_null() {
                Some(None)
            } else {
                v.as_i64().map(Some)
            }
        });
        let expected_category = expected.get("category_id").and_then(Json::as_str);
        let expected_name = expected.get("display_name").and_then(|value| {
            if value.is_null() {
                Some(None)
            } else {
                value.as_str().map(Some)
            }
        });
        let expected_position = expected.get("position").and_then(Json::as_f64);
        let matches = expected_mode == Some(rule.kind.as_str())
            && expected_text == Some(held_text.as_str())
            && expected_min.unwrap_or(rule.min) == rule.min
            && expected_max.unwrap_or(rule.max) == rule.max
            && expected
                .get("account_id")
                .is_none_or(|v| v.as_str() == rule.account.as_deref())
            && expected_category == Some(rule.category.as_str())
            && expected_name.is_some_and(|expected| expected == rule.display_name.as_deref())
            && expected_position
                .is_some_and(|expected| expected.to_bits() == rule.position.to_bits());
        if !matches {
            return Ok(Some(
                "It changed somewhere else since you opened it".to_owned(),
            ));
        }
    }
    let moved = ctx.input.get("category_id").is_some();
    judge(ctx, &draft(ctx, Some(&rule), Some(&held_text)), moved)
}

#[derive(serde::Deserialize)]
struct EditRuleInput {
    id: String,
    #[serde(
        rename = "match",
        default,
        deserialize_with = "crate::commands::deserialize_patch"
    )]
    kind: Option<Option<String>>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    text: Option<Option<String>>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    min: Option<Option<i64>>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    max: Option<Option<i64>>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    account_id: Option<Option<String>>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    category_id: Option<Option<String>>,
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    display_name: Option<Option<String>>,
    position: Option<f64>,
}

fn edit(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: EditRuleInput = ctx.parse_input()?;
    let Some((rule, held_text)) = stored(ctx, &input.id)? else {
        return Ok(json!({ "id": input.id, "changed": false }));
    };
    let trim_opt = |v: Option<String>| v.map(|s| s.trim().to_owned());
    let draft = Draft {
        kind: input
            .kind
            .as_ref()
            .map(|v| trim_opt(v.clone()))
            .unwrap_or_else(|| Some(rule.kind.clone()))
            .unwrap_or_default(),
        text: input
            .text
            .as_ref()
            .map(|v| trim_opt(v.clone()))
            .unwrap_or_else(|| Some(held_text.clone()))
            .unwrap_or_default(),
        min: input.min.unwrap_or(rule.min),
        max: input.max.unwrap_or(rule.max),
        account: input
            .account_id
            .as_ref()
            .map(|v| trim_opt(v.clone()))
            .unwrap_or_else(|| rule.account.clone()),
        category: input
            .category_id
            .as_ref()
            .map(|v| trim_opt(v.clone()))
            .unwrap_or_else(|| Some(rule.category.clone()))
            .unwrap_or_default(),
        display_name: input
            .display_name
            .as_ref()
            .map(|v| trim_opt(v.clone()))
            .unwrap_or_else(|| rule.display_name.clone()),
    };
    let position = input.position.unwrap_or(rule.position);
    let current_category = draft.category.clone();
    let current_display_name = draft.display_name.clone();
    let changed = ctx.connection().execute(
        "UPDATE rule
            SET match_mode = ?2, match_text = ?3, min_minor = ?4, max_minor = ?5,
                category_id = ?6, display_name = ?7, position = ?8, account_id = ?9
          WHERE id = ?1
            AND (match_mode, match_text, min_minor, max_minor, category_id, display_name, position, account_id)
                IS NOT (?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        rusqlite::params![
            crate::id::parse_id_bytes(&input.id)?,
            &draft.kind,
            &draft.text,
            draft.min,
            draft.max,
            crate::id::parse_id_bytes(&current_category)?,
            &current_display_name,
            position,
            crate::id::parse_opt_id_bytes(draft.account.as_deref())?,
        ],
    )? > 0;
    // A rule is no record, so the history keeps none: the answer names what each field the
    // command stated held before, and the same edit with those values takes it back.
    let replaced = changed.then(|| {
        let mut map = serde_json::Map::new();
        if input.kind.is_some() {
            map.insert("match".to_owned(), json!(rule.kind));
        }
        if input.text.is_some() {
            map.insert("text".to_owned(), json!(held_text));
        }
        if input.min.is_some() {
            map.insert("min".to_owned(), json!(rule.min));
        }
        if input.max.is_some() {
            map.insert("max".to_owned(), json!(rule.max));
        }
        if input.account_id.is_some() {
            map.insert("account_id".to_owned(), json!(rule.account));
        }
        if input.category_id.is_some() {
            map.insert("category_id".to_owned(), json!(rule.category));
        }
        if input.display_name.is_some() {
            map.insert("display_name".to_owned(), json!(rule.display_name));
        }
        if input.position.is_some() {
            map.insert("position".to_owned(), json!(rule.position));
        }
        map.insert(
            "expected_current".to_owned(),
            json!({
                "match_mode": draft.kind,
                "match_text": draft.text,
                "min_minor": draft.min,
                "account_id": draft.account,
                "max_minor": draft.max,
                "category_id": current_category,
                "display_name": current_display_name,
                "position": position
            }),
        );
        Json::Object(map)
    });
    Ok(json!({ "id": input.id, "changed": changed, "replaced": replaced }))
}

#[derive(serde::Deserialize)]
struct DeleteRuleInput {
    id: String,
}

fn delete(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: DeleteRuleInput = ctx.parse_input()?;
    let before = stored(ctx, &input.id)?.map(|(rule, _)| {
        json!({
            "id": rule.id,
            "match": rule.kind,
            "text": rule.text,
            "min": rule.min,
            "max": rule.max,
            "account_id": rule.account,
            "category_id": rule.category,
            "display_name": rule.display_name,
            "position": rule.position,
        })
    });
    // Deleting what is not there is the same end state as deleting it.
    let deleted = match crate::id::try_parse_id_bytes(&input.id) {
        Some(id_bytes) => {
            ctx.connection()
                .execute("DELETE FROM rule WHERE id = ?1", [id_bytes])?
                > 0
        }
        None => false,
    };
    Ok(json!({ "deleted": deleted, "replaced": before.filter(|_| deleted) }))
}

fn pre_apply(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    Ok(match ctx.optional_str("id") {
        Some(id) if stored(ctx, id)?.is_none() => Some("There is no such rule.".to_owned()),
        _ => None,
    })
}

#[derive(serde::Deserialize)]
struct ApplyRuleInput {
    id: Option<String>,
    overwrite: Option<bool>,
}

/// File the member's history by the rules: every line a rule matches that has no
/// category (or, with `overwrite`, one category; a split line is never refiled) takes the category the deciding
/// rule names. With an `id`, only lines that rule matches are touched.
fn apply(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: ApplyRuleInput = ctx.parse_input()?;
    let only = input.id.as_deref();
    let overwrite = input.overwrite.unwrap_or(false);
    let rules = load(ctx.connection())?;
    type History = (String, String, i64, Option<String>, i64, String, String);
    let lines: Vec<History> = ctx
        .connection()
        .prepare(
            "SELECT t.id, t.account_id, abs(t.amount_minor),
                    (SELECT p.category_id FROM txn_split p WHERE p.txn_id = t.id ORDER BY p.position LIMIT 1),
                    (SELECT COUNT(*) FROM txn_split p WHERE p.txn_id = t.id),
                    COALESCE(s.stated_title, e.title), e.title
               FROM txn t JOIN entity e ON e.id = t.id
               LEFT JOIN source s ON s.entity_id = t.id
              WHERE e.deleted_at IS NULL
              ORDER BY t.id",
        )?
        .query_map([], |row| {
            Ok((
                crate::id::get_id(row, 0)?,
                crate::id::get_id(row, 1)?,
                row.get(2)?,
                crate::id::get_opt_id(row, 3)?,
                row.get(4)?,
                row.get(5)?,
                row.get(6)?,
            ))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let (mut matched, mut recategorised, mut renamed) = (0usize, 0usize, 0usize);
    for (id, account, magnitude, held, parts, words, title) in lines {
        let text = normalise(&words);
        let mut decided: Option<&str> = None;
        let mut named: Option<&str> = None;
        let mut asked = only.is_none();
        for rule in rules
            .iter()
            .filter(|rule| rule.matches(&text, magnitude, &account))
        {
            asked |= only == Some(rule.id.as_str());
            decided = Some(&rule.category);
            named = rule.display_name.as_deref().or(named);
        }
        let Some(category) = decided.filter(|_| asked) else {
            continue;
        };
        matched += 1;
        // A line the member split is theirs: a rule files only a line with one category or none.
        if parts <= 1
            && (overwrite || held.is_none())
            && held.as_deref() != Some(category)
            && crate::commands::txn::file_whole(ctx.connection(), &id, category)?
        {
            recategorised += 1;
        }
        // The bank's words are the line's name until the member or a rule gives it another.
        if let Some(name) = named
            && (overwrite || title == words)
            && title != name
            && ctx.connection().execute(
                "UPDATE entity SET title = ?2 WHERE id = ?1",
                rusqlite::params![crate::id::parse_id_bytes(&id)?, name],
            )? > 0
        {
            renamed += 1;
        }
    }
    Ok(json!({ "matched": matched, "recategorised": recategorised, "renamed": renamed }))
}

/// A statement line the vault has just added takes the payee the rules name for it: the last
/// matching rule with a display name decides, as for the category. The title still holds the bank's
/// words (the statement states them in `source.stated`, which this never touches). Only an ADDED
/// line runs this, so a re-import never takes a name the member has since changed.
pub(crate) fn name_new_line(ctx: &CommandCtx<'_, '_>, id: &str) -> Result<()> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let (account, magnitude, words): (String, i64, String) = ctx.connection().query_row(
        "SELECT t.account_id, abs(t.amount_minor), e.title
           FROM txn t JOIN entity e ON e.id = t.id WHERE t.id = ?1",
        [id_bytes],
        |row| Ok((crate::id::get_id(row, 0)?, row.get(1)?, row.get(2)?)),
    )?;
    let text = normalise(&words);
    let named = load(ctx.connection())?
        .into_iter()
        .filter(|rule| rule.matches(&text, magnitude, &account))
        .filter_map(|rule| rule.display_name)
        .next_back();
    if let Some(name) = named.filter(|name| *name != words) {
        ctx.connection().execute(
            "UPDATE entity SET title = ?2 WHERE id = ?1",
            rusqlite::params![id_bytes, &name],
        )?;
    }
    Ok(())
}

/// The properties a rule's commands share, written once.
macro_rules! rule_properties {
    () => {
        r#""match": { "enum": ["is", "contains", "matches"] },
        "text": { "type": "string", "minLength": 1, "maxLength": 200 },
        "min": { "type": ["integer", "null"], "minimum": 0 },
        "max": { "type": ["integer", "null"], "minimum": 0 },
        "account_id": { "type": ["string", "null"], "minLength": 1 },
        "category_id": { "type": "string", "minLength": 1 },
        "display_name": { "type": ["string", "null"], "maxLength": 80 },
        "position": { "type": "number", "minimum": 0 }"#
    };
}

const ADD_SCHEMA: &str = concat!(
    r#"{ "type": "object", "required": ["match", "text", "category_id"],
        "additionalProperties": false,
        "properties": { "id": { "type": "string", "minLength": 1 }, "#,
    rule_properties!(),
    " } }"
);

const EDIT_SCHEMA: &str = concat!(
    r#"{ "type": "object", "required": ["id"], "additionalProperties": false,
        "properties": { "id": { "type": "string", "minLength": 1 }, "#,
    rule_properties!(),
    r#", "expected_current": {
          "type": "object", "required": ["match_mode", "match_text", "category_id", "display_name", "position"],
          "additionalProperties": false,
          "properties": {
            "match_mode": { "enum": ["is", "contains", "matches"] },
            "match_text": { "type": "string", "minLength": 1 },
            "min_minor": { "type": ["integer", "null"], "minimum": 0 },
            "max_minor": { "type": ["integer", "null"], "minimum": 0 },
            "account_id": { "type": ["string", "null"] },
            "category_id": { "type": "string", "minLength": 1 },
            "display_name": { "type": ["string", "null"] },
            "position": { "type": "number", "minimum": 0 }
          }
        }"#,
    " } }"
);

#[must_use]
pub fn definitions() -> Vec<CommandDefinition> {
    const ADD: &[CommandCondition] = &[CommandCondition {
        predicate: "rule_is_new_and_sound",
        check: pre_add,
    }];
    const EDIT: &[CommandCondition] = &[CommandCondition {
        predicate: "rule_exists_and_is_sound",
        check: pre_edit,
    }];
    const APPLY: &[CommandCondition] = &[CommandCondition {
        predicate: "rule_exists",
        check: pre_apply,
    }];
    let mut apply_rules = CommandDefinition::plain(
        "rule.apply",
        "rule",
        r#"{
          "type": "object",
          "additionalProperties": false,
          "properties": {
            "id": { "type": "string", "minLength": 1 },
            "overwrite": { "type": "boolean" }
          }
        }"#,
        Idempotency::Idempotent,
        APPLY,
        apply,
    );
    apply_rules.risk = Risk::Medium;
    vec![
        CommandDefinition::plain("rule.add", "rule", ADD_SCHEMA, Idempotency::Once, ADD, add),
        CommandDefinition::plain(
            "rule.edit",
            "rule",
            EDIT_SCHEMA,
            Idempotency::Idempotent,
            EDIT,
            edit,
        ),
        CommandDefinition::plain(
            "rule.delete",
            "rule",
            r#"{
              "type": "object",
              "required": ["id"],
              "additionalProperties": false,
              "properties": { "id": { "type": "string", "minLength": 1 } }
            }"#,
            Idempotency::Idempotent,
            &[],
            delete,
        ),
        apply_rules,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(kind: &str, text: &str) -> Rule {
        Rule {
            id: "r".to_owned(),
            kind: kind.to_owned(),
            text: normalise(text),
            min: None,
            max: None,
            account: None,
            category: "category:food".to_owned(),
            display_name: None,
            position: 0.0,
        }
    }

    #[test]
    fn a_description_is_trimmed_collapsed_and_ascii_uppercased() {
        assert_eq!(
            normalise("  Whole   Foods\u{a0}Mkt é "),
            "WHOLE FOODS MKT é"
        );
    }

    #[test]
    fn a_wildcard_is_whole_string_with_star_and_question_mark() {
        assert!(wildcard_matches("AMZN*", "AMZN MKTP US"));
        assert!(wildcard_matches("A?C", "ABC"));
        assert!(!wildcard_matches("A?C", "AC"));
        assert!(!wildcard_matches("AMZN", "AMZN MKTP"));
        assert!(wildcard_matches("*", ""));
    }

    #[test]
    fn specificity_weighs_the_kind_and_each_bound() {
        let mut bounded = rule("is", "x");
        assert_eq!(bounded.specificity(), 3);
        bounded.min = Some(1);
        bounded.account = Some("a".to_owned());
        assert_eq!(bounded.specificity(), 5);
        assert_eq!(rule("contains", "x").specificity(), 1);
        assert_eq!(rule("matches", "x").specificity(), 2);
    }

    #[test]
    fn a_rule_matches_text_amount_and_account() {
        let mut found = rule("contains", "coffee");
        found.min = Some(100);
        found.max = Some(900);
        found.account = Some("card".to_owned());
        assert!(found.matches("BLUE COFFEE CO", 450, "card"));
        assert!(!found.matches("BLUE COFFEE CO", 50, "card"));
        assert!(!found.matches("BLUE COFFEE CO", 450, "cash"));
        assert!(!found.matches("BLUE TEA CO", 450, "card"));
    }
}
