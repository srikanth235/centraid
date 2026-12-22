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
//! All matching rules apply in reverse [`Rule::by_priority`] order; the last one
//! to set the category wins, so the most specific rule decides and a tie goes to
//! the earlier position. Specificity is the kind's weight (three for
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

pub use crate::lookups::RULE_SCOPE as SCOPES;
use crate::lookups::RuleMatchMode;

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
    pub scope: String,
    pub enabled: bool,
    pub kind: String,
    /// Already [`normalise`]d.
    pub text: String,
    pub min: Option<i64>,
    pub max: Option<i64>,
    pub account: Option<String>,
    pub amount_currency: Option<String>,
    pub category: Option<String>,
    /// The name a matched line shows, when the rule has one.
    pub display_name: Option<String>,
    pub action_json: Option<Json>,
    pub position: f64,
}

impl Rule {
    /// `is` weighs 3, `matches` 2, `contains` 1, plus 1 for each of the lower
    /// bound, the upper bound and the account that is set.
    #[must_use]
    pub fn specificity(&self) -> i64 {
        let kind = match RuleMatchMode::parse(&self.kind) {
            Some(RuleMatchMode::Is) => 3,
            Some(RuleMatchMode::Matches) => 2,
            Some(RuleMatchMode::Contains) | None => 1,
        };
        kind + i64::from(self.min.is_some())
            + i64::from(self.max.is_some())
            + i64::from(self.account.is_some())
    }

    /// The deciding rule sorts first: the most specific, then the earlier position.
    #[must_use]
    pub fn by_priority(&self, other: &Self) -> std::cmp::Ordering {
        other
            .specificity()
            .cmp(&self.specificity())
            .then(self.position.total_cmp(&other.position))
            .then_with(|| self.id.cmp(&other.id))
    }

    /// Does this rule match a line? `normalised` is the line's description after
    /// [`normalise`]; `magnitude` is its amount without the sign.
    #[must_use]
    pub fn matches(
        &self,
        normalised: &str,
        magnitude: i64,
        account_id: &str,
        currency: &str,
    ) -> bool {
        let text_ok = match RuleMatchMode::parse(&self.kind) {
            Some(RuleMatchMode::Is) => normalised == self.text,
            Some(RuleMatchMode::Contains) => normalised.contains(&self.text),
            Some(RuleMatchMode::Matches) | None => wildcard_matches(&self.text, normalised),
        };
        text_ok
            && self.min.is_none_or(|min| magnitude >= min)
            && self.max.is_none_or(|max| magnitude <= max)
            && self
                .amount_currency
                .as_deref()
                .is_none_or(|c| c == currency)
            && self.account.as_deref().is_none_or(|id| id == account_id)
    }
}

/// What a rule is made of, before it is stored: the words a member typed.
struct Draft {
    scope: String,
    enabled: bool,
    kind: String,
    text: String,
    min: Option<i64>,
    max: Option<i64>,
    account: Option<String>,
    category: Option<String>,
    display_name: Option<String>,
    action_json: Option<Json>,
}

// Pin global bounds to the vault currency at creation, even if the default later changes.
fn amount_currency(
    ctx: &CommandCtx<'_, '_>,
    draft: &Draft,
    previous: Option<&Rule>,
) -> Result<Option<String>> {
    if draft.min.is_none() && draft.max.is_none() {
        return Ok(None);
    }
    if let Some(account) = &draft.account {
        return Ok(Some(ctx.connection().query_row(
            "SELECT currency FROM account WHERE id = ?1",
            [crate::id::parse_id_bytes(account)?],
            |row| row.get(0),
        )?));
    }
    if let Some(currency) = previous.and_then(|rule| rule.amount_currency.clone()) {
        return Ok(Some(currency));
    }
    Ok(Some(ctx.connection().query_row(
        "SELECT currency FROM vault",
        [],
        |row| row.get(0),
    )?))
}

fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Rule> {
    let match_text: String = row.get(4)?;
    let raw_action: Option<String> = row.get(9)?;
    let action_json = raw_action.and_then(|s| serde_json::from_str::<Json>(&s).ok());
    Ok(Rule {
        id: crate::id::get_id(row, 0)?,
        scope: row.get(1)?,
        enabled: row.get::<_, i64>(2)? != 0,
        kind: row.get(3)?,
        text: normalise(&match_text),
        min: row.get(5)?,
        max: row.get(6)?,
        account: crate::id::get_opt_id(row, 11)?,
        amount_currency: row.get(12)?,
        category: crate::id::get_opt_id(row, 7)?,
        display_name: row.get(8)?,
        action_json,
        position: row.get(10)?,
    })
}

/// Every enabled rule for `scope`, in the order they apply.
pub fn load_for_scope(connection: &rusqlite::Connection, scope: &str) -> Result<Vec<Rule>> {
    let mut rules: Vec<Rule> = connection
        .prepare(
            "SELECT id, scope, enabled, match_mode, match_text, min_minor, max_minor,
                    category_id, display_name, action_json, position, account_id, amount_currency
               FROM rule
              WHERE scope = ?1 AND enabled = 1",
        )?
        .query_map([scope], from_row)?
        .collect::<rusqlite::Result<_>>()?;
    rules.sort_by(|a, b| b.by_priority(a));
    Ok(rules)
}

/// Every enabled transaction rule, in the order they apply.
pub fn load(connection: &rusqlite::Connection) -> Result<Vec<Rule>> {
    load_for_scope(connection, "txn")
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
    let enabled = match stated("enabled").and_then(Json::as_bool) {
        Some(flag) => flag,
        None => base.is_none_or(|rule| rule.enabled),
    };
    let action_json = match stated("action_json") {
        None => base.and_then(|rule| rule.action_json.clone()),
        Some(Json::Null) => None,
        Some(value) => Some(value.clone()),
    };
    Draft {
        scope: text("scope", base.map(|rule| rule.scope.clone()))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "txn".to_owned()),
        enabled,
        kind: text("match", base.map(|rule| rule.kind.clone())).unwrap_or_default(),
        text: text("text", held_text.map(str::to_owned)).unwrap_or_default(),
        min: int("min", base.and_then(|rule| rule.min)),
        max: int("max", base.and_then(|rule| rule.max)),
        account: text("account_id", base.and_then(|rule| rule.account.clone())),
        category: text("category_id", base.and_then(|rule| rule.category.clone())),
        display_name: text(
            "display_name",
            base.and_then(|rule| rule.display_name.clone()),
        ),
        action_json,
    }
}

fn judge(ctx: &CommandCtx<'_, '_>, draft: &Draft, moved: bool) -> Result<Option<String>> {
    let connection = ctx.connection();
    if !SCOPES.contains(&draft.scope.as_str()) {
        return Ok(Some(format!("Unknown rule scope '{}'.", draft.scope)));
    }
    if draft.text.is_empty() {
        return Ok(Some("A rule needs something to look for.".to_owned()));
    }
    if draft.category.is_none() && draft.action_json.is_none() {
        return Ok(Some("A rule needs a category or an action.".to_owned()));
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
    if draft.scope != "txn"
        && (draft.category.is_some()
            || draft.account.is_some()
            || draft.min.is_some()
            || draft.max.is_some())
    {
        return Ok(Some(
            "Categories, accounts and amount bounds only apply to transaction rules.".to_owned(),
        ));
    }
    if let Some(action) = &draft.action_json {
        let Some(obj) = action.as_object() else {
            return Ok(Some("A rule's action must be an object.".to_owned()));
        };
        if let Some(tag) = obj.get("tag")
            && tag.as_str().is_none_or(|s| s.trim().is_empty())
        {
            return Ok(Some("A tag action needs a non-empty tag name.".to_owned()));
        }
        if let Some(star) = obj.get("star")
            && !star.is_boolean()
        {
            return Ok(Some("A star action must be a boolean.".to_owned()));
        }
        for key in ["display_name", "title"] {
            if let Some(v) = obj.get(key)
                && v.as_str().is_none_or(|s| s.trim().is_empty())
            {
                return Ok(Some(format!("A {key} action needs a non-empty string.")));
            }
        }
    }
    if let Some(account) = &draft.account
        && !is_live(connection, account, Kind::Account)?
    {
        return Ok(Some("There is no Money account with that id.".to_owned()));
    }
    // A rule that already files under an archived category may be edited in
    // another way; only a new choice of category must be a live one.
    if moved && let Some(category) = &draft.category {
        return fileable(connection, category);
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
            "SELECT id, scope, enabled, match_mode, match_text, min_minor, max_minor,
                    category_id, display_name, action_json, position, account_id, amount_currency
               FROM rule WHERE id = ?1",
            [id_bytes],
            |row| Ok((from_row(row)?, row.get::<_, String>(4)?)),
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
    scope: Option<String>,
    enabled: Option<bool>,
    #[serde(rename = "match")]
    kind: String,
    text: String,
    min: Option<i64>,
    max: Option<i64>,
    account_id: Option<String>,
    category_id: Option<String>,
    display_name: Option<String>,
    action_json: Option<Json>,
    position: Option<f64>,
}

fn add(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: AddRuleInput = ctx.parse_input()?;
    let scope = input
        .scope
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("txn")
        .to_owned();
    let enabled = input.enabled.unwrap_or(true);
    let draft = Draft {
        scope: scope.clone(),
        enabled,
        kind: input.kind.trim().to_owned(),
        text: input.text.trim().to_owned(),
        min: input.min,
        max: input.max,
        account: input.account_id.map(|s| s.trim().to_owned()),
        category: input.category_id.map(|s| s.trim().to_owned()),
        display_name: input.display_name.map(|s| s.trim().to_owned()),
        action_json: input.action_json,
    };
    let id = input.id.unwrap_or_else(|| ctx.next_id());
    let position: f64 = match input.position {
        Some(position) => position,
        None => ctx.connection().query_row(
            "SELECT COALESCE(MAX(position), -1) + 1 FROM rule WHERE scope = ?1",
            [&scope],
            |row| row.get(0),
        )?,
    };
    let action_text = draft.action_json.as_ref().map(Json::to_string);
    ctx.connection().execute(
        "INSERT INTO rule (id, scope, enabled, match_mode, match_text, min_minor, max_minor,
                           category_id, display_name, action_json, position, created_at, account_id, amount_currency)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        rusqlite::params![
            crate::id::parse_id_bytes(&id)?,
            draft.scope,
            i64::from(draft.enabled),
            draft.kind,
            draft.text,
            draft.min,
            draft.max,
            crate::id::parse_opt_id_bytes(draft.category.as_deref())?,
            draft.display_name,
            action_text,
            position,
            ctx.now_ms,
            crate::id::parse_opt_id_bytes(draft.account.as_deref())?,
            amount_currency(ctx, &draft, None)?,
        ],
    )?;
    Ok(json!({ "id": id, "position": position, "scope": scope, "enabled": enabled }))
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
        let expected_category = expected.get("category_id").and_then(|value| {
            if value.is_null() {
                Some(None)
            } else {
                value.as_str().map(Some)
            }
        });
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
            && expected
                .get("scope")
                .is_none_or(|v| v.as_str() == Some(rule.scope.as_str()))
            && expected
                .get("enabled")
                .is_none_or(|v| v.as_bool() == Some(rule.enabled))
            && expected_min.unwrap_or(rule.min) == rule.min
            && expected_max.unwrap_or(rule.max) == rule.max
            && expected
                .get("account_id")
                .is_none_or(|v| v.as_str() == rule.account.as_deref())
            && expected_category == Some(rule.category.as_deref())
            && expected_name.is_some_and(|expected| expected == rule.display_name.as_deref())
            && expected.get("action_json").is_none_or(|v| {
                if v.is_null() {
                    rule.action_json.is_none()
                } else {
                    rule.action_json.as_ref() == Some(v)
                }
            })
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
    scope: Option<String>,
    enabled: Option<bool>,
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
    #[serde(default, deserialize_with = "crate::commands::deserialize_patch")]
    action_json: Option<Option<Json>>,
    position: Option<f64>,
}

fn edit(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: EditRuleInput = ctx.parse_input()?;
    let Some((rule, held_text)) = stored(ctx, &input.id)? else {
        return Ok(json!({ "id": input.id, "changed": false }));
    };
    let trim_opt = |v: Option<String>| v.map(|s| s.trim().to_owned());
    let draft = Draft {
        scope: input
            .scope
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&rule.scope)
            .to_owned(),
        enabled: input.enabled.unwrap_or(rule.enabled),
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
            .unwrap_or_else(|| rule.category.clone()),
        display_name: input
            .display_name
            .as_ref()
            .map(|v| trim_opt(v.clone()))
            .unwrap_or_else(|| rule.display_name.clone()),
        action_json: input
            .action_json
            .clone()
            .unwrap_or_else(|| rule.action_json.clone()),
    };
    let position = input.position.unwrap_or(rule.position);
    let current_category = draft.category.clone();
    let current_display_name = draft.display_name.clone();
    let action_text = draft.action_json.as_ref().map(Json::to_string);
    let changed = ctx.connection().execute(
        "UPDATE rule
            SET scope = ?2, enabled = ?3, match_mode = ?4, match_text = ?5,
                min_minor = ?6, max_minor = ?7, category_id = ?8, display_name = ?9,
                action_json = ?10, position = ?11, account_id = ?12, amount_currency = ?13
          WHERE id = ?1
            AND (scope, enabled, match_mode, match_text, min_minor, max_minor,
                 category_id, display_name, action_json, position, account_id, amount_currency)
                IS NOT (?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        rusqlite::params![
            crate::id::parse_id_bytes(&input.id)?,
            &draft.scope,
            i64::from(draft.enabled),
            &draft.kind,
            &draft.text,
            draft.min,
            draft.max,
            crate::id::parse_opt_id_bytes(current_category.as_deref())?,
            &current_display_name,
            action_text,
            position,
            crate::id::parse_opt_id_bytes(draft.account.as_deref())?,
            amount_currency(ctx, &draft, Some(&rule))?,
        ],
    )? > 0;
    // A rule is no record, so the history keeps none: the answer names what each field the
    // command stated held before, and the same edit with those values takes it back.
    let replaced = changed.then(|| {
        let mut map = serde_json::Map::new();
        if input.scope.is_some() {
            map.insert("scope".to_owned(), json!(rule.scope));
        }
        if input.enabled.is_some() {
            map.insert("enabled".to_owned(), json!(rule.enabled));
        }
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
        if input.action_json.is_some() {
            map.insert("action_json".to_owned(), json!(rule.action_json));
        }
        if input.position.is_some() {
            map.insert("position".to_owned(), json!(rule.position));
        }
        let mut expected_current = serde_json::Map::from_iter([
            ("match_mode".to_owned(), json!(draft.kind)),
            ("match_text".to_owned(), json!(draft.text)),
            ("min_minor".to_owned(), json!(draft.min)),
            ("account_id".to_owned(), json!(draft.account)),
            ("max_minor".to_owned(), json!(draft.max)),
            ("category_id".to_owned(), json!(current_category)),
            ("display_name".to_owned(), json!(current_display_name)),
            ("position".to_owned(), json!(position)),
        ]);
        if draft.scope != "txn" || input.scope.is_some() {
            expected_current.insert("scope".to_owned(), json!(draft.scope));
        }
        if !draft.enabled || input.enabled.is_some() {
            expected_current.insert("enabled".to_owned(), json!(draft.enabled));
        }
        if draft.action_json.is_some() || input.action_json.is_some() {
            expected_current.insert("action_json".to_owned(), json!(draft.action_json));
        }
        map.insert(
            "expected_current".to_owned(),
            Json::Object(expected_current),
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
            "scope": rule.scope,
            "enabled": rule.enabled,
            "match": rule.kind,
            "text": rule.text,
            "min": rule.min,
            "max": rule.max,
            "account_id": rule.account,
            "category_id": rule.category,
            "display_name": rule.display_name,
            "action_json": rule.action_json,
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
    let scope = ctx.optional_str("scope");
    if let Some(scope) = scope
        && !SCOPES.contains(&scope)
    {
        return Ok(Some(format!("Unknown rule scope '{scope}'.")));
    }
    if let Some(id) = ctx.optional_str("id") {
        let Some((rule, _)) = stored(ctx, id)? else {
            return Ok(Some("There is no such rule.".to_owned()));
        };
        if let Some(scope) = scope
            && rule.scope != scope
        {
            return Ok(Some(format!(
                "Rule belongs to scope '{}', not '{scope}'.",
                rule.scope
            )));
        }
    }
    Ok(None)
}

#[derive(serde::Deserialize)]
struct ApplyRuleInput {
    id: Option<String>,
    scope: Option<String>,
    overwrite: Option<bool>,
}

fn apply_action_effects(
    ctx: &CommandCtx<'_, '_>,
    id: &str,
    id_bytes: &[u8; 16],
    actions: &[&Json],
    starred: bool,
) -> Result<(bool, bool)> {
    let mut star_target: Option<bool> = None;
    let mut tags: Vec<&str> = Vec::new();
    for action in actions {
        if let Some(star) = action.get("star").and_then(Json::as_bool) {
            star_target = Some(star);
        }
        if let Some(tag) = action
            .get("tag")
            .and_then(Json::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            tags.push(tag);
        }
    }
    let mut changed_star = false;
    match star_target {
        Some(true) if !starred => {
            changed_star = ctx.connection().execute(
                "UPDATE entity SET starred_at = ?2 WHERE id = ?1 AND starred_at IS NULL",
                rusqlite::params![id_bytes, ctx.now_ms],
            )? > 0;
        }
        Some(false) if starred => {
            changed_star = ctx.connection().execute(
                "UPDATE entity SET starred_at = NULL WHERE id = ?1 AND starred_at IS NOT NULL",
                [id_bytes],
            )? > 0;
        }
        _ => {}
    }
    let mut tagged = false;
    for tag in tags {
        let tag_id = crate::commands::tag::ensure_concept(ctx, Kind::Tag, tag)?;
        let tag_bytes = crate::id::parse_id_bytes(&tag_id)?;
        if ctx.connection().execute(
            "INSERT OR IGNORE INTO edge (from_id, rel, to_id, created_at) VALUES (?1, 'tagged', ?2, ?3)",
            rusqlite::params![id_bytes, tag_bytes, ctx.now_ms],
        )? > 0
        {
            ctx.mark_for_index(id);
            tagged = true;
        }
    }
    Ok((changed_star, tagged))
}

/// Apply enabled rules for a scope: transaction rules file and rename statement lines;
/// non-transaction rules (`note`, `document`, `task`, `event`, `photo`) apply `action_json`
/// (`star`, `tag`, `display_name`/`title`) to live entities of that kind.
fn apply(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: ApplyRuleInput = ctx.parse_input()?;
    let only = input.id.as_deref();
    let overwrite = input.overwrite.unwrap_or(false);
    let scope = match input.scope.as_deref() {
        Some(scope) => scope.to_owned(),
        None => match only {
            Some(id) => stored(ctx, id)?
                .map(|(rule, _)| rule.scope)
                .unwrap_or_else(|| "txn".to_owned()),
            None => "txn".to_owned(),
        },
    };
    let rules = load_for_scope(ctx.connection(), &scope)?;
    if scope != "txn" {
        let entities: Vec<(String, String, bool)> = ctx
            .connection()
            .prepare(
                "SELECT id, title, starred_at IS NOT NULL
                   FROM entity
                  WHERE kind = ?1 AND deleted_at IS NULL
                  ORDER BY id",
            )?
            .query_map([&scope], |row| {
                Ok((crate::id::get_id(row, 0)?, row.get(1)?, row.get(2)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let (mut matched, mut updated, mut renamed) = (0usize, 0usize, 0usize);
        for (id, title, starred) in entities {
            let text = normalise(&title);
            let mut named: Option<&str> = None;
            let mut actions: Vec<&Json> = Vec::new();
            let mut asked = only.is_none();
            let mut any_match = false;
            for rule in rules.iter().filter(|rule| rule.matches(&text, 0, "", "")) {
                any_match = true;
                asked |= only == Some(rule.id.as_str());
                named = rule
                    .display_name
                    .as_deref()
                    .or_else(|| {
                        rule.action_json
                            .as_ref()
                            .and_then(|a| a.get("display_name").or_else(|| a.get("title")))
                            .and_then(Json::as_str)
                    })
                    .or(named);
                if let Some(action) = &rule.action_json {
                    actions.push(action);
                }
            }
            if !any_match || !asked {
                continue;
            }
            matched += 1;
            let id_bytes = crate::id::parse_id_bytes(&id)?;
            let (changed_star, tagged) =
                apply_action_effects(ctx, &id, &id_bytes, &actions, starred)?;
            let mut entity_updated = changed_star || tagged;
            if let Some(name) = named
                && overwrite
                && title != name
                && ctx.connection().execute(
                    "UPDATE entity SET title = ?2 WHERE id = ?1",
                    rusqlite::params![id_bytes, name],
                )? > 0
            {
                ctx.mark_for_index(&id);
                renamed += 1;
                entity_updated = true;
            }
            if entity_updated {
                updated += 1;
            }
        }
        return Ok(json!({
            "scope": scope,
            "matched": matched,
            "updated": updated,
            "recategorised": 0,
            "renamed": renamed,
        }));
    }

    type History = (
        String,
        String,
        i64,
        Option<String>,
        i64,
        String,
        String,
        bool,
        String,
    );
    let lines: Vec<History> = ctx
        .connection()
        .prepare(
            "SELECT t.id, t.account_id, abs(t.amount_minor),
                    (SELECT p.category_id FROM txn_split p WHERE p.txn_id = t.id ORDER BY p.position LIMIT 1),
                    (SELECT COUNT(*) FROM txn_split p WHERE p.txn_id = t.id),
                    COALESCE(s.stated_title, e.title), e.title, e.starred_at IS NOT NULL, a.currency
               FROM txn t JOIN account a ON a.id=t.account_id JOIN entity e ON e.id = t.id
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
                row.get(7)?, row.get(8)?,
            ))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let (mut matched, mut recategorised, mut renamed, mut updated) =
        (0usize, 0usize, 0usize, 0usize);
    for (id, account, magnitude, held, parts, words, title, starred, currency) in lines {
        let text = normalise(&words);
        let mut decided: Option<&str> = None;
        let mut named: Option<&str> = None;
        let mut actions: Vec<&Json> = Vec::new();
        let mut asked = only.is_none();
        let mut any_match = false;
        for rule in rules
            .iter()
            .filter(|rule| rule.matches(&text, magnitude, &account, &currency))
        {
            any_match = true;
            asked |= only == Some(rule.id.as_str());
            if let Some(category) = rule.category.as_deref() {
                decided = Some(category);
            }
            named = rule
                .display_name
                .as_deref()
                .or_else(|| {
                    rule.action_json
                        .as_ref()
                        .and_then(|a| a.get("display_name").or_else(|| a.get("title")))
                        .and_then(Json::as_str)
                })
                .or(named);
            if let Some(action) = &rule.action_json {
                actions.push(action);
            }
        }
        if !any_match || !asked {
            continue;
        }
        matched += 1;
        let mut row_updated = false;
        // A line the member split is theirs: a rule files only a line with one category or none.
        if let Some(category) = decided
            && parts <= 1
            && (overwrite || held.is_none())
            && held.as_deref() != Some(category)
            && crate::commands::txn::file_whole(ctx.connection(), &id, category)?
        {
            recategorised += 1;
            row_updated = true;
        }
        let id_bytes = crate::id::parse_id_bytes(&id)?;
        // The bank's words are the line's name until the member or a rule gives it another.
        if let Some(name) = named
            && (overwrite || title == words)
            && title != name
            && ctx.connection().execute(
                "UPDATE entity SET title = ?2 WHERE id = ?1",
                rusqlite::params![id_bytes, name],
            )? > 0
        {
            renamed += 1;
            row_updated = true;
        }
        if !actions.is_empty() {
            let (changed_star, tagged) =
                apply_action_effects(ctx, &id, &id_bytes, &actions, starred)?;
            row_updated |= changed_star || tagged;
        }
        if row_updated {
            updated += 1;
        }
    }
    Ok(json!({
        "scope": scope,
        "matched": matched,
        "updated": updated,
        "recategorised": recategorised,
        "renamed": renamed,
    }))
}

/// A statement line the vault has just added takes the payee the rules name for it: the last
/// matching rule with a display name decides, as for the category. The title still holds the bank's
/// words (the statement states them in `source.stated`, which this never touches). Only an ADDED
/// line runs this, so a re-import never takes a name the member has since changed.
pub(crate) fn name_new_line(ctx: &CommandCtx<'_, '_>, id: &str) -> Result<()> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let (account, magnitude, words, currency): (String, i64, String, String) = ctx.connection().query_row(
        "SELECT t.account_id, abs(t.amount_minor), e.title, a.currency
           FROM txn t JOIN account a ON a.id=t.account_id JOIN entity e ON e.id = t.id WHERE t.id = ?1",
        [id_bytes],
        |row| Ok((crate::id::get_id(row, 0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    )?;
    let text = normalise(&words);
    let named = load(ctx.connection())?
        .into_iter()
        .filter(|rule| rule.matches(&text, magnitude, &account, &currency))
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
        concat!(
            r#""scope": { "enum": "#,
            $crate::lookups::vocab_json!(rule_scope),
            r#" },
        "enabled": { "type": "boolean" },
        "match": { "enum": "#,
            $crate::lookups::vocab_json!(rule_match_mode),
            r#" },
        "text": { "type": "string", "minLength": 1, "maxLength": 200 },
        "min": { "type": ["integer", "null"], "minimum": 0 },
        "max": { "type": ["integer", "null"], "minimum": 0 },
        "account_id": { "type": ["string", "null"], "minLength": 1 },
        "category_id": { "type": ["string", "null"], "minLength": 1 },
        "display_name": { "type": ["string", "null"], "maxLength": 80 },
        "action_json": { "type": ["object", "null"] },
        "position": { "type": "number", "minimum": 0 }"#
        )
    };
}

const ADD_SCHEMA: &str = concat!(
    r#"{ "type": "object", "required": ["match", "text"],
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
            "scope": { "enum": "#,
    crate::lookups::vocab_json!(rule_scope),
    r#" },
            "enabled": { "type": "boolean" },
            "match_mode": { "enum": "#,
    crate::lookups::vocab_json!(rule_match_mode),
    r#" },
            "match_text": { "type": "string", "minLength": 1 },
            "min_minor": { "type": ["integer", "null"], "minimum": 0 },
            "max_minor": { "type": ["integer", "null"], "minimum": 0 },
            "account_id": { "type": ["string", "null"] },
            "category_id": { "type": ["string", "null"], "minLength": 1 },
            "display_name": { "type": ["string", "null"] },
            "action_json": { "type": ["object", "null"] },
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
        concat!(
            r#"{
          "type": "object",
          "additionalProperties": false,
          "properties": {
            "id": { "type": "string", "minLength": 1 },
            "scope": { "enum": "#,
            crate::lookups::vocab_json!(rule_scope),
            r#" },
            "overwrite": { "type": "boolean" }
          }
        }"#
        ),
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
            scope: "txn".to_owned(),
            enabled: true,
            kind: kind.to_owned(),
            text: normalise(text),
            min: None,
            max: None,
            account: None,
            amount_currency: None,
            category: Some("category:food".to_owned()),
            display_name: None,
            action_json: None,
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
        found.amount_currency = Some("USD".to_owned());
        assert!(!found.matches("BLUE COFFEE CO", 450, "card", "EUR"));
        assert!(found.matches("BLUE COFFEE CO", 450, "card", "USD"));
        assert!(!found.matches("BLUE COFFEE CO", 50, "card", "USD"));
        assert!(!found.matches("BLUE COFFEE CO", 450, "cash", "USD"));
        assert!(!found.matches("BLUE TEA CO", 450, "card", "USD"));
    }
}
