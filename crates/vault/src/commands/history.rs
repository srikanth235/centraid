//! `history.*`: put an earlier value back (#1185).
//!
//! History itself is not a command: the commit door keeps every record's earlier state
//! ([`crate::history`]). What a member does with it is two verbs, both ordinary writes that make a
//! version of their own, so a restore is undone by restoring again (and a third keeps words a stale save
//! could not):
//!
//! - `history.restore_version`: the record goes back to what version `seq` held, field by field
//!   and row by row, its home included when that home is still a live holder that may hold it
//!   (else the record stays where it is and `entity.parent_id` is named in `kept_current`).
//! - `history.keep_version`: the words a refused stale save held, kept as the newest earlier version beside
//!   the record as it is (the record is not changed). Each kept field is `table.column`; a sealed cell
//!   and a column that names bytes are refused.
//! - `history.undo`: the record goes back to its newest earlier version, "undo the last change".
//!   It is the generic inverse of every edit; it is not idempotent (twice undoes then redoes).
//!   Given `seq` it undoes THAT change and nothing else: the version is the newest, or the record is
//!   back to what that change left (a later change was taken back), or no later change touched a
//!   field that change moved (a star, a tag or an edit of another field since): then the fields it
//!   changed go back and the rest stays. A record whose same fields were changed again since is
//!   refused ([`CHANGED_SINCE`]) rather than losing the later change.
//!
//! `history.restore_many` is Undo: it puts several records back in one commit, a holder before what
//! it holds (a list's sections come back before the tasks that sit under them, whatever order Undo
//! names them in). An item naming the record's newest version (`seq` = `expected_rev`, the version
//! the undone change wrote) takes that version back with the change: an Undo leaves no version of
//! its own, while a restore from Earlier versions is one.
//!
//! The versions are read with [`crate::history::earlier_versions`] through [`crate::Vault::read`].

use rusqlite::OptionalExtension;
use serde_json::json;

use crate::commands::entity::lookup_live;
use crate::commands::money;
use crate::commands::{CommandCondition, CommandCtx, CommandDefinition, Idempotency};
use crate::error::Result;
use crate::history::{self, Scope};

fn alive(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    Ok(lookup_live(ctx.connection(), ctx.required_str("id")?)?.err())
}

fn newest(ctx: &CommandCtx<'_, '_>) -> Result<Option<i64>> {
    newest_for(ctx, ctx.required_str("id")?)
}

fn newest_for(ctx: &CommandCtx<'_, '_>, id: &str) -> Result<Option<i64>> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    Ok(ctx.connection().query_row(
        "SELECT MAX(seq) FROM revision WHERE entity_id = ?1",
        [id_bytes],
        |row| row.get(0),
    )?)
}

fn revision_head(ctx: &CommandCtx<'_, '_>, id: &str) -> Result<i64> {
    crate::history::edit_version(ctx.connection(), id)
}

fn pre_restore(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    pre_restore_pair(
        ctx,
        ctx.required_str("id")?,
        ctx.input["seq"].as_i64().unwrap_or_default(),
        false,
    )
}

fn pre_restore_pair(
    ctx: &CommandCtx<'_, '_>,
    id: &str,
    seq: i64,
    require_task_home: bool,
) -> Result<Option<String>> {
    if let Some(sentence) = lookup_live(ctx.connection(), id)?.err() {
        return Ok(Some(sentence));
    }
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let held: i64 = ctx.connection().query_row(
        "SELECT COUNT(*) FROM revision WHERE entity_id = ?1 AND seq = ?2",
        rusqlite::params![id_bytes, seq],
        |row| row.get(0),
    )?;
    if held == 0 {
        return Ok(Some("That version is no longer here.".to_owned()));
    }
    let connection = ctx.connection();
    let (Some(wanted), Some(now)) = (
        history::version_state(connection, id, seq)?,
        history::current_state(connection, id)?,
    ) else {
        return Ok(None);
    };
    // Earlier versions may keep a missing home. The editor's Undo promises the whole
    // move, including the section, or none of the save can be taken back.
    if require_task_home && let Some(task) = wanted.get("task") {
        let parent = wanted["entity"]["parent_id"].as_str();
        if let Some(sentence) =
            super::entity::home_refusal(connection, crate::model::Kind::Task, Some(id), parent)?
        {
            return Ok(Some(sentence));
        }
        if let Some(sentence) =
            super::task::section_refusal(ctx, parent, task["section_id"].as_str())?
        {
            return Ok(Some(sentence));
        }
    }
    let fixed = STATEMENT_FIXED.iter().any(|column| {
        wanted["txn"].get(column) != now["txn"].get(column) && now["txn"].get(column).is_some()
    });
    if fixed && is_statement_line(connection, id)? {
        return Ok(Some(STATEMENT_LINE_SAYS.to_owned()));
    }
    if let (Some(payer), Some(currency)) = (
        wanted
            .pointer("/account/loan_paying_id")
            .and_then(serde_json::Value::as_str),
        wanted
            .pointer("/account/currency")
            .and_then(serde_json::Value::as_str),
    ) && let Some(reason) = super::loan::payer_check(connection, id, currency, payer)?
    {
        return Ok(Some(reason));
    }
    if let Some(was) = history::other_currency(&wanted, &now)
        && let Some(sentence) = crate::commands::money::rescale_sentence(connection, id, was)?
    {
        return Ok(Some(sentence));
    }
    let category: bool = connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM entity WHERE id = ?1 AND kind = 'category')",
        [id_bytes],
        |row| row.get(0),
    )?;
    if category
        && wanted.pointer("/entity/title") != now.pointer("/entity/title")
        && let Some(title) = wanted
            .pointer("/entity/title")
            .and_then(serde_json::Value::as_str)
    {
        return crate::commands::money::category_retitle_refusal(connection, id, title);
    }
    Ok(None)
}

#[derive(serde::Deserialize)]
struct RestoreManyItem {
    id: String,
    seq: i64,
    expected_rev: i64,
}

#[derive(serde::Deserialize)]
struct TrashManyItem {
    id: String,
    expected_rev: i64,
    /// Not left in the trash: the member never made it, the change being taken back did.
    #[serde(default)]
    erase: bool,
}

#[derive(serde::Deserialize)]
struct StatementLayoutUndo {
    account_id: String,
    expected_layout: serde_json::Value,
    restore_layout: serde_json::Value,
}

#[derive(serde::Deserialize)]
struct CheckpointUndo {
    account_id: String,
    day: String,
    expected_balance: Option<String>,
    restore_balance: Option<String>,
}

#[derive(serde::Deserialize)]
struct MeasurementUndo {
    person_id: String,
    day: String,
    metric: String,
    expected_current: Option<MeasurementState>,
    restore: Option<MeasurementState>,
}

#[derive(serde::Deserialize)]
struct MeasurementState {
    #[serde(default)]
    value: Option<f64>,
    #[serde(default)]
    manual_value: Option<f64>,
    stated: Option<f64>,
    origin_id: Option<String>,
}

impl MeasurementState {
    fn effective_manual(&self) -> Option<f64> {
        if self.manual_value.is_some() {
            return self.manual_value;
        }
        if self.stated.is_none() {
            return self.value;
        }
        match (self.value, self.stated) {
            (Some(v), Some(s)) if v.to_bits() != s.to_bits() => Some(v),
            _ => None,
        }
    }
}

#[derive(serde::Deserialize)]
struct BudgetUndo {
    category_id: String,
    month: String,
    currency: String,
    expected_current: Option<BudgetState>,
    restore: Option<BudgetState>,
}

#[derive(serde::Deserialize)]
struct BudgetState {
    amount: String,
    carry: bool,
}

#[derive(serde::Deserialize)]
struct TaskStarUndo {
    id: String,
    expected_rev: i64,
    starred: bool,
    expected_starred_at: Option<i64>,
}

#[derive(serde::Deserialize)]
struct RestoreManyInput {
    task_star: Option<TaskStarUndo>,
    #[serde(default)]
    require_task_home: bool,
    #[serde(default)]
    items: Vec<RestoreManyItem>,
    #[serde(default)]
    trash_items: Vec<TrashManyItem>,
    #[serde(default)]
    statement_layouts: Vec<StatementLayoutUndo>,
    #[serde(default)]
    checkpoints: Vec<CheckpointUndo>,
    #[serde(default)]
    measurements: Vec<MeasurementUndo>,
    #[serde(default)]
    budgets: Vec<BudgetUndo>,
}

/// A statement import may contain up to 20,000 lines. Undo handles those targets
/// in bounded chunks, but keeps the whole request in the command transaction.
pub const RESTORE_MANY_MAX_TARGETS: usize = 20_000;
const RESTORE_MANY_CHUNK: usize = 500;

fn trash_roots(ctx: &CommandCtx<'_, '_>, items: &[TrashManyItem]) -> Result<Vec<String>> {
    let targets: std::collections::BTreeSet<&str> =
        items.iter().map(|item| item.id.as_str()).collect();
    let mut roots = Vec::new();
    for item in items {
        let item_bytes = crate::id::parse_id_bytes(&item.id)?;
        let mut parent: Option<String> = ctx.connection().query_row(
            "SELECT parent_id FROM entity WHERE id = ?1",
            [item_bytes],
            |row| crate::id::get_opt_id(row, 0),
        )?;
        let mut root = true;
        let mut ancestors = std::collections::BTreeSet::new();
        while let Some(parent_id) = parent {
            if targets.contains(parent_id.as_str()) {
                root = false;
                break;
            }
            if !ancestors.insert(parent_id.clone()) {
                return Err(crate::error::VaultError::Invariant {
                    context: "entity parent chain contains a cycle".to_owned(),
                });
            }
            let parent_bytes = crate::id::parse_id_bytes(&parent_id)?;
            parent = ctx.connection().query_row(
                "SELECT parent_id FROM entity WHERE id = ?1",
                [parent_bytes],
                |row| crate::id::get_opt_id(row, 0),
            )?;
        }
        if root {
            roots.push(item.id.clone());
        }
    }
    Ok(roots)
}

fn import_layout(connection: &rusqlite::Connection, account_id: &str) -> Result<serde_json::Value> {
    let account_bytes = crate::id::parse_id_bytes(account_id)?;
    let stored: Option<String> = connection
        .query_row(
            "SELECT config FROM origin WHERE system = 'statement' AND fills = ?1",
            [account_bytes],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    let Some(stored) = stored else {
        return Ok(serde_json::Value::Null);
    };
    let mut layout: serde_json::Value =
        serde_json::from_str(&stored).map_err(|_| crate::error::VaultError::Invariant {
            context: "a statement import profile is not valid JSON".to_owned(),
        })?;
    if let Some(object) = layout.as_object_mut() {
        object.remove("v");
    }
    Ok(layout)
}

fn pre_import_metadata(
    ctx: &CommandCtx<'_, '_>,
    input: &RestoreManyInput,
) -> Result<Option<String>> {
    if input.statement_layouts.len() > 1 || input.checkpoints.len() > 1 {
        return Ok(Some("Couldn’t undo this import.".to_owned()));
    }
    let statement_account = input
        .statement_layouts
        .first()
        .map(|item| item.account_id.as_str())
        .or_else(|| {
            input
                .checkpoints
                .first()
                .map(|item| item.account_id.as_str())
        });
    if statement_account.is_some_and(|account_id| {
        input
            .checkpoints
            .iter()
            .any(|item| item.account_id != account_id)
    }) {
        return Ok(Some("Couldn’t undo this import.".to_owned()));
    }
    let mut accounts = std::collections::BTreeSet::new();
    for item in &input.statement_layouts {
        if !item.restore_layout.is_null() {
            let valid = serde_json::from_value::<crate::commands::txn_import::SavedProfile>(
                item.restore_layout.clone(),
            )
            .is_ok_and(|profile| profile.is_valid());
            if !valid {
                return Ok(Some(
                    "Couldn’t restore the saved columns for this account.".to_owned(),
                ));
            }
        }
        if !accounts.insert(item.account_id.as_str()) {
            return Ok(Some("Couldn’t undo this import.".to_owned()));
        }
        let Some(entity) = crate::commands::entity::find(ctx.connection(), &item.account_id)?
        else {
            return Ok(Some("That account is no longer here.".to_owned()));
        };
        if entity.kind != crate::model::Kind::Account || entity.deleted_at.is_some() {
            return Ok(Some("That account is no longer here.".to_owned()));
        }
        let account_bytes = crate::id::parse_id_bytes(&item.account_id)?;
        let origin_exists: bool = ctx.connection().query_row(
            "SELECT EXISTS(SELECT 1 FROM origin WHERE system = 'statement' AND fills = ?1)",
            [account_bytes],
            |row| row.get(0),
        )?;
        if !origin_exists {
            return Ok(Some(CHANGED_SINCE.to_owned()));
        }
        let held = import_layout(ctx.connection(), &item.account_id)?;
        if held != item.expected_layout {
            return Ok(Some(CHANGED_SINCE.to_owned()));
        }
    }
    let mut checkpoint_keys = std::collections::BTreeSet::new();
    for item in &input.checkpoints {
        if !crate::commands::money::is_day(ctx.connection(), &item.day)? {
            return Ok(Some("Couldn’t undo this import.".to_owned()));
        }
        if !checkpoint_keys.insert((item.account_id.as_str(), item.day.as_str())) {
            return Ok(Some("Couldn’t undo this import.".to_owned()));
        }
        let Some(entity) = crate::commands::entity::find(ctx.connection(), &item.account_id)?
        else {
            return Ok(Some("That account is no longer here.".to_owned()));
        };
        if entity.kind != crate::model::Kind::Account || entity.deleted_at.is_some() {
            return Ok(Some("That account is no longer here.".to_owned()));
        }
        let account_bytes = crate::id::parse_id_bytes(&item.account_id)?;
        let held: Option<i64> = ctx
            .connection()
            .query_row(
                "SELECT balance_minor FROM checkpoint WHERE account_id = ?1 AND day = ?2",
                rusqlite::params![account_bytes, item.day],
                |row| row.get(0),
            )
            .optional()?;
        let currency = money::account_currency(ctx.connection(), &item.account_id)?;
        let balance = |raw: &str| money::signed(raw, &currency);
        item.restore_balance.as_deref().map(balance).transpose()?;
        if held != item.expected_balance.as_deref().map(balance).transpose()? {
            return Ok(Some(CHANGED_SINCE.to_owned()));
        }
    }
    Ok(None)
}

fn pre_restore_many(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let input: RestoreManyInput = ctx.parse_input()?;
    let mut total = input.items.len().saturating_add(input.trash_items.len());
    if let Some(star) = &input.task_star
        && !input.items.iter().any(|item| item.id == star.id)
    {
        total = total.saturating_add(1);
    }
    if total == 0
        && input.statement_layouts.is_empty()
        && input.checkpoints.is_empty()
        && input.measurements.is_empty()
        && input.budgets.is_empty()
    {
        return Ok(Some(
            "Choose at least one record to restore or remove.".to_owned(),
        ));
    }
    if total > RESTORE_MANY_MAX_TARGETS {
        return Ok(Some(format!(
            "At most {RESTORE_MANY_MAX_TARGETS} records can be restored at once."
        )));
    }
    if let Some(star) = &input.task_star {
        // Stars have no revision. Check the instant as well, so clearing and
        // starring again doesn't let an old Undo remove the newer star.
        let current: Option<Option<i64>> = ctx
            .connection()
            .query_row(
                "SELECT starred_at FROM entity
                 WHERE id = ?1 AND kind = 'task' AND deleted_at IS NULL",
                [crate::id::parse_id_bytes(&star.id)?],
                |row| row.get(0),
            )
            .optional()?;
        if star.starred == star.expected_starred_at.is_some()
            || current != Some(star.expected_starred_at)
            || revision_head(ctx, &star.id)? != star.expected_rev
        {
            return Ok(Some(CHANGED_SINCE.to_owned()));
        }
    }
    if let Some(sentence) = pre_import_metadata(ctx, &input)? {
        return Ok(Some(sentence));
    }
    if input.measurements.len() > 1 || input.budgets.len() > 1 {
        return Ok(Some("Couldn’t undo that in one step.".to_owned()));
    }
    let mut measurement_keys = std::collections::BTreeSet::new();
    for item in &input.measurements {
        if !measurement_keys.insert((
            item.person_id.as_str(),
            item.day.as_str(),
            item.metric.as_str(),
        )) {
            return Ok(Some("Couldn’t undo that in one step.".to_owned()));
        }
        let person_bytes = crate::id::parse_id_bytes(&item.person_id)?;
        let live_person: bool = ctx.connection().query_row(
            "SELECT EXISTS(SELECT 1 FROM entity WHERE id = ?1 AND kind = 'person' AND deleted_at IS NULL)",
            [person_bytes],
            |row| row.get(0),
        )?;
        let valid_day: bool =
            ctx.connection()
                .query_row("SELECT date(?1) IS ?1", [&item.day], |row| row.get(0))?;
        let metric_is_total: bool = ctx.connection().query_row(
            "SELECT EXISTS(SELECT 1 FROM health_metric WHERE code = ?1 AND cadence = 'total')",
            [&item.metric],
            |row| row.get(0),
        )?;
        if !live_person || !valid_day || !metric_is_total {
            return Ok(Some(CHANGED_SINCE.to_owned()));
        }
        let held: Option<(Option<f64>, Option<f64>, Option<String>)> = ctx
            .connection()
            .query_row(
                "SELECT manual_value, stated_value, origin_id FROM measurement WHERE person_id = ?1 AND day = ?2 AND metric = ?3",
                rusqlite::params![person_bytes, item.day, item.metric],
                |row| Ok((row.get(0)?, row.get(1)?, crate::id::get_opt_id(row, 2)?)),
            )
            .optional()?;
        let expected = item.expected_current.as_ref().map(|state| {
            (
                state.effective_manual(),
                state.stated,
                state.origin_id.as_deref(),
            )
        });
        if !same_measurement_state(held, expected) {
            return Ok(Some(CHANGED_SINCE.to_owned()));
        }
    }
    let mut budget_keys = std::collections::BTreeSet::new();
    for item in &input.budgets {
        if !budget_keys.insert((item.category_id.as_str(), item.month.as_str())) {
            return Ok(Some("Couldn’t undo that in one step.".to_owned()));
        }
        let valid_month: bool = ctx.connection().query_row(
            "SELECT date(?1 || '-01') IS (?1 || '-01')",
            [&item.month],
            |row| row.get(0),
        )?;
        if !valid_month
            || !crate::commands::money::is_live(
                ctx.connection(),
                &item.category_id,
                crate::model::Kind::Category,
            )?
        {
            return Ok(Some(CHANGED_SINCE.to_owned()));
        }
        let category_bytes = crate::id::parse_id_bytes(&item.category_id)?;
        let held: Option<(i64, bool)> = ctx
            .connection()
            .query_row(
                "SELECT amount_minor, carry FROM budget WHERE category_id = ?1 AND month = ?2 AND currency = ?3",
                rusqlite::params![category_bytes, item.month, item.currency],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let state = |state: &BudgetState| {
            money::parse(&state.amount, &item.currency).map(|n| (n, state.carry))
        };
        item.restore.as_ref().map(state).transpose()?;
        let expected = item.expected_current.as_ref().map(state).transpose()?;
        if held != expected {
            return Ok(Some(CHANGED_SINCE.to_owned()));
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    let trash_targets: std::collections::BTreeSet<&str> = input
        .trash_items
        .iter()
        .map(|item| item.id.as_str())
        .collect();
    for chunk in input.items.chunks(RESTORE_MANY_CHUNK) {
        for item in chunk {
            if !seen.insert(item.id.as_str()) {
                return Ok(Some("Couldn’t undo that in one step.".to_owned()));
            }
            if let Some(sentence) =
                pre_restore_pair(ctx, &item.id, item.seq, input.require_task_home)?
            {
                return Ok(Some(sentence));
            }
            if history::edit_version(ctx.connection(), &item.id)? != item.expected_rev {
                return Ok(Some(CHANGED_SINCE.to_owned()));
            }
        }
    }
    for chunk in input.trash_items.chunks(RESTORE_MANY_CHUNK) {
        for item in chunk {
            if !seen.insert(item.id.as_str()) {
                return Ok(Some("Couldn’t undo that in one step.".to_owned()));
            }
            let Some(found) = crate::commands::entity::find(ctx.connection(), &item.id)? else {
                return Ok(Some("That record is no longer here.".to_owned()));
            };
            if found.deleted_at.is_some() {
                return Ok(Some(CHANGED_SINCE.to_owned()));
            }
            if !found.kind.has_trash() {
                return Ok(Some("That can’t be moved to Trash.".to_owned()));
            }
            if let Some(sentence) = crate::commands::entity::protected(ctx.connection(), &found)? {
                return Ok(Some(sentence));
            }
            if revision_head(ctx, &item.id)? != item.expected_rev {
                return Ok(Some(CHANGED_SINCE.to_owned()));
            }
        }
    }
    for root in trash_roots(ctx, &input.trash_items)? {
        let closure = crate::commands::entity::trash_closure(
            ctx.connection(),
            &root,
            RESTORE_MANY_MAX_TARGETS,
        )?;
        if closure.len() > RESTORE_MANY_MAX_TARGETS
            || closure
                .iter()
                .any(|id| !trash_targets.contains(id.as_str()))
        {
            return Ok(Some(
                "More was added after this import, so it can’t be undone in one step.".to_owned(),
            ));
        }
    }
    Ok(None)
}

fn same_measurement_state(
    left: Option<(Option<f64>, Option<f64>, Option<String>)>,
    right: Option<(Option<f64>, Option<f64>, Option<&str>)>,
) -> bool {
    match (left, right) {
        (
            Some((manual, stated, origin)),
            Some((expected_manual, expected_stated, expected_origin)),
        ) => {
            same_optional_float(manual, expected_manual)
                && same_optional_float(stated, expected_stated)
                && origin.as_deref() == expected_origin
        }
        (None, None) => true,
        _ => false,
    }
}

fn same_optional_float(left: Option<f64>, right: Option<f64>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => left.to_bits() == right.to_bits(),
        (None, None) => true,
        _ => false,
    }
}

/// Stable order in which everything comes after whatever in the batch holds it, at any depth: a
/// record restored before its holder would find what it points at inside the holder still gone.
pub(crate) fn holders_first<T>(
    ctx: &CommandCtx<'_, '_>,
    items: Vec<T>,
    id_of: impl Fn(&T) -> &str,
) -> Result<Vec<T>> {
    let mut home = ctx
        .connection()
        .prepare_cached("SELECT parent_id FROM entity WHERE id = ?1")?;
    let batch: std::collections::BTreeSet<String> =
        items.iter().map(|item| id_of(item).to_owned()).collect();
    let mut ordered = Vec::with_capacity(items.len());
    for item in items {
        let mut at = id_of(&item).to_owned();
        let mut seen = std::collections::BTreeSet::new();
        let mut depth = 0_usize;
        while seen.insert(at.clone()) {
            let id_bytes = crate::id::parse_id_bytes(&at)?;
            let Some(parent) = home
                .query_row([id_bytes.as_slice()], |row| crate::id::get_opt_id(row, 0))
                .optional()?
                .flatten()
            else {
                break;
            };
            depth += usize::from(batch.contains(&parent));
            at = parent;
        }
        ordered.push((depth, item));
    }
    ordered.sort_by_key(|(depth, _)| *depth);
    Ok(ordered.into_iter().map(|(_, item)| item).collect())
}

fn restore_many(ctx: &CommandCtx<'_, '_>) -> Result<serde_json::Value> {
    let input: RestoreManyInput = ctx.parse_input()?;
    if let Some(star) = &input.task_star {
        let command = if star.starred {
            "flag.set"
        } else {
            "flag.clear"
        };
        (ctx.apply)(command, json!({ "id": star.id, "flag": "starred" }))?;
    }
    let mut restored = Vec::new();
    let ordered = holders_first(ctx, input.items.iter().collect(), |item| &item.id)?;
    for chunk in ordered.chunks(RESTORE_MANY_CHUNK) {
        for item in chunk {
            let result = history::restore_version(ctx, &item.id, item.seq, Scope::All)?.unwrap_or(
                history::Restored {
                    restored: false,
                    kept_current: Vec::new(),
                },
            );
            if newest_for(ctx, &item.id)? == Some(item.seq) {
                history::unwind(ctx.tx, &item.id, item.seq)?;
            }
            restored.push(serde_json::json!({
                "id": item.id,
                "seq": item.seq,
                "restored": result.restored,
                "kept_current": result.kept_current,
            }));
        }
    }
    if !input.items.is_empty() {
        let has_member_item: bool = ctx.connection().query_row(
            "SELECT EXISTS (
               SELECT 1 FROM entity e
                 LEFT JOIN note n ON n.id = e.id
                WHERE e.deleted_at IS NULL
                  AND e.id <> (SELECT self_id FROM vault WHERE id = 1)
                  AND e.kind NOT IN (SELECT code FROM concept_kind)
                  AND e.kind NOT IN ('notebook', 'folder', 'album', 'list', 'task_list', 'calendar')
                  AND (e.kind <> 'note' OR COALESCE(n.teaching_starter, 0) = 0)
             )",
            [],
            |row| row.get::<_, i64>(0),
        )? != 0;
        if !has_member_item {
            ctx.connection().execute(
                "UPDATE vault SET first_member_item_at = NULL WHERE id = 1",
                [],
            )?;
        }
    }
    let stamp = crate::commands::entity::trash_stamp(ctx)?;
    let mut trashed = Vec::new();
    let roots = trash_roots(ctx, &input.trash_items)?;
    for chunk in roots.chunks(RESTORE_MANY_CHUNK) {
        for id in chunk {
            crate::commands::entity::trash_one(ctx, id, &stamp, &mut trashed)?;
        }
    }
    for item in input.trash_items.iter().filter(|item| item.erase) {
        crate::commands::entity::purge_one(ctx, &item.id, &mut Vec::new())?;
    }
    let mut layouts = Vec::new();
    for item in &input.statement_layouts {
        let account_bytes = crate::id::parse_id_bytes(&item.account_id)?;
        let stored = if item.restore_layout.is_null() {
            None
        } else {
            let mut layout = item.restore_layout.clone();
            if let Some(object) = layout.as_object_mut() {
                object.insert("v".to_owned(), serde_json::json!(1));
            }
            Some(layout.to_string())
        };
        ctx.connection().execute(
            "UPDATE origin SET config = ?2 WHERE system = 'statement' AND fills = ?1",
            rusqlite::params![account_bytes, stored],
        )?;
        layouts.push(item.account_id.clone());
    }
    let mut checkpoints = Vec::new();
    for item in &input.checkpoints {
        let account_bytes = crate::id::parse_id_bytes(&item.account_id)?;
        if let Some(raw) = &item.restore_balance {
            let currency = money::account_currency(ctx.connection(), &item.account_id)?;
            let balance = money::signed(raw, &currency)?;
            ctx.connection().execute(
                "INSERT INTO checkpoint(account_id, day, balance_minor) VALUES (?1, ?2, ?3)
                 ON CONFLICT(account_id, day) DO UPDATE SET balance_minor = excluded.balance_minor",
                rusqlite::params![account_bytes, item.day, balance],
            )?;
        } else {
            ctx.connection().execute(
                "DELETE FROM checkpoint WHERE account_id = ?1 AND day = ?2",
                rusqlite::params![account_bytes, item.day],
            )?;
        }
        checkpoints.push(serde_json::json!({ "account_id": item.account_id, "day": item.day }));
    }
    for item in &input.measurements {
        let person_bytes = crate::id::parse_id_bytes(&item.person_id)?;
        if let Some(state) = &item.restore {
            let origin_bytes = crate::id::parse_opt_id_bytes(state.origin_id.as_deref())?;
            ctx.connection().execute(
                "INSERT INTO measurement (person_id, day, metric, manual_value, stated_value, origin_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(person_id, day, metric) DO UPDATE SET
                   manual_value = excluded.manual_value, stated_value = excluded.stated_value, origin_id = excluded.origin_id",
                rusqlite::params![person_bytes, item.day, item.metric, state.effective_manual(), state.stated, origin_bytes],
            )?;
        } else {
            ctx.connection().execute(
                "DELETE FROM measurement WHERE person_id = ?1 AND day = ?2 AND metric = ?3",
                rusqlite::params![person_bytes, item.day, item.metric],
            )?;
        }
    }
    for item in &input.budgets {
        let category_bytes = crate::id::parse_id_bytes(&item.category_id)?;
        if let Some(state) = &item.restore {
            ctx.connection().execute(
                "INSERT INTO budget (category_id, month, currency, amount_minor, carry)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(category_id, month, currency) DO UPDATE SET
                   amount_minor = excluded.amount_minor, carry = excluded.carry",
                rusqlite::params![
                    category_bytes,
                    item.month,
                    item.currency,
                    money::parse(&state.amount, &item.currency)?,
                    state.carry
                ],
            )?;
        } else {
            ctx.connection().execute(
                "DELETE FROM budget WHERE category_id = ?1 AND month = ?2 AND currency = ?3",
                rusqlite::params![category_bytes, item.month, item.currency],
            )?;
        }
    }
    Ok(
        serde_json::json!({ "items": restored, "trashed": trashed, "statement_layouts": layouts, "checkpoints": checkpoints, "measurements": input.measurements.iter().map(|item| json!({"person_id": item.person_id, "day": item.day, "metric": item.metric})).collect::<Vec<_>>(), "budgets": input.budgets.iter().map(|item| json!({"category_id": item.category_id, "month": item.month, "currency": item.currency})).collect::<Vec<_>>() }),
    )
}

/// The columns of a line the bank stated that are never edited.
const STATEMENT_FIXED: [&str; 5] = [
    "account_id",
    "posted_on",
    "amount_minor",
    "original_amount_minor",
    "original_currency",
];

/// What a restore or an undo says when it would put the bank's figures back to what a hand line
/// said before a statement confirmed it.
const STATEMENT_LINE_SAYS: &str =
    "The bank stated this line, so its day, amount and account stay the bank's.";

fn is_statement_line(connection: &rusqlite::Connection, id: &str) -> Result<bool> {
    let id_bytes = crate::id::parse_id_bytes(id)?;
    Ok(connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM txn WHERE id = ?1 AND entered = 'statement')",
        [id_bytes],
        |row| row.get(0),
    )?)
}

/// What an undo that names its version says when the record has changed again since.
pub const CHANGED_SINCE: &str = "This has changed since, so it can’t be undone.";

fn pre_undo(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    if let Some(sentence) = alive(ctx)? {
        return Ok(Some(sentence));
    }
    let Some(newest) = newest(ctx)? else {
        return Ok(Some(
            "There is no earlier version to go back to.".to_owned(),
        ));
    };
    let seq = ctx
        .input
        .get("seq")
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(newest);
    let id = ctx.required_str("id")?;
    if let Some(changes) = history::changes_by(ctx.connection(), id, seq)?
        && changes.iter().any(|change| {
            STATEMENT_FIXED
                .iter()
                .any(|column| change.field == format!("txn.{column}"))
        })
        && is_statement_line(ctx.connection(), id)?
    {
        return Ok(Some(STATEMENT_LINE_SAYS.to_owned()));
    }
    if seq != newest && !changed_back_since(ctx, seq)? {
        // A later change to OTHER fields (a star, a tag, another edit) does not stand in the way
        // of taking this one back; one to the same field does, because undoing would lose it.
        let held = history::changes_by(ctx.connection(), id, seq)?.is_some();
        if !held || history::changed_since(ctx.connection(), id, seq)? {
            return Ok(Some(CHANGED_SINCE.to_owned()));
        }
    }
    let Some(wanted) = history::version_state(ctx.connection(), id, seq)? else {
        return Ok(Some(CHANGED_SINCE.to_owned()));
    };
    let id_bytes = crate::id::parse_id_bytes(id)?;
    let category: bool = ctx.connection().query_row(
        "SELECT EXISTS (SELECT 1 FROM entity WHERE id = ?1 AND kind = 'category')",
        [id_bytes],
        |row| row.get(0),
    )?;
    let Some(now) = history::current_state(ctx.connection(), id)? else {
        return Ok(None);
    };
    if let Some(was) = history::other_currency(&wanted, &now)
        && let Some(sentence) = crate::commands::money::rescale_sentence(ctx.connection(), id, was)?
    {
        return Ok(Some(sentence));
    }
    if category
        && wanted.pointer("/entity/title") != now.pointer("/entity/title")
        && let Some(title) = wanted
            .pointer("/entity/title")
            .and_then(serde_json::Value::as_str)
    {
        return crate::commands::money::category_retitle_refusal(ctx.connection(), id, title);
    }
    Ok(None)
}

/// Whether the record is, now, what the change that made version `seq` left it as: later changes
/// were made and then taken back (a gesture of two writes is taken back last write first, and the
/// second of those finds the record as the first left it), so the change can still be undone and
/// nothing later is lost.
fn changed_back_since(ctx: &CommandCtx<'_, '_>, seq: i64) -> Result<bool> {
    let id = ctx.required_str("id")?;
    let connection = ctx.connection();
    let (Some(after), Some(now)) = (
        history::version_state(connection, id, seq + 1)?,
        history::current_state(connection, id)?,
    ) else {
        return Ok(false);
    };
    let canonical = |state: &serde_json::Value| crate::canonical::canonical_json(state).ok();
    Ok(canonical(&after).is_some() && canonical(&after) == canonical(&now))
}

fn answer(id: &str, seq: i64, restored: Option<history::Restored>) -> serde_json::Value {
    let restored = restored.unwrap_or(history::Restored {
        restored: false,
        kept_current: Vec::new(),
    });
    serde_json::json!({
        "id": id,
        "seq": seq,
        "restored": restored.restored,
        "kept_current": restored.kept_current,
    })
}

#[derive(serde::Deserialize)]
struct RestoreVersionInput {
    id: String,
    seq: Option<i64>,
}

fn restore_version(ctx: &CommandCtx<'_, '_>) -> Result<serde_json::Value> {
    let input: RestoreVersionInput = ctx.parse_input()?;
    let seq = input.seq.unwrap_or_default();
    Ok(answer(
        &input.id,
        seq,
        history::restore_version(ctx, &input.id, seq, Scope::All)?,
    ))
}

#[derive(serde::Deserialize)]
struct UndoInput {
    id: String,
    seq: Option<i64>,
}

fn undo(ctx: &CommandCtx<'_, '_>) -> Result<serde_json::Value> {
    let input: UndoInput = ctx.parse_input()?;
    // The change the caller named (still undoable: see `pre_undo`), else the newest.
    let seq = match input.seq {
        Some(seq) => seq,
        None => newest(ctx)?.unwrap_or_default(),
    };
    // The newest change, or one the record is back to (a later change was taken back): the whole
    // version. Any other named change is taken back alone, the fields it changed and nothing else.
    let whole = newest(ctx)? == Some(seq) || changed_back_since(ctx, seq)?;
    let restored = if whole {
        history::restore_version(ctx, &input.id, seq, Scope::All)?
    } else {
        history::restore_changes(ctx, &input.id, seq)?
    };
    Ok(answer(&input.id, seq, restored))
}

fn fields(ctx: &CommandCtx<'_, '_>) -> serde_json::Map<String, serde_json::Value> {
    ctx.input
        .get("fields")
        .and_then(serde_json::Value::as_object)
        .cloned()
        .unwrap_or_default()
}

/// The record is there (in the trash or not: a record trashed elsewhere keeps the words that
/// were being written to it) and each field is one its history keeps. A sealed cell of a Locker
/// item is never one: the vault holds no key, so a secret the member typed is not kept this way (the
/// overlay refuses it), and a Locker item's plain fields are kept like any other record's.
fn pre_keep(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    history::overlay_refusal(ctx.connection(), ctx.required_str("id")?, &fields(ctx))
}

#[derive(serde::Deserialize)]
struct KeepVersionInput {
    id: String,
    fields: serde_json::Map<String, serde_json::Value>,
}

fn keep_version(ctx: &CommandCtx<'_, '_>) -> Result<serde_json::Value> {
    let input: KeepVersionInput = ctx.parse_input()?;
    let overlay = input.fields;
    let kept = history::keep_overlay(
        ctx.connection(),
        &input.id,
        &overlay,
        &ctx.now,
        &ctx.settling_as(),
    )?;
    Ok(match kept {
        history::Kept::Version(seq) => {
            serde_json::json!({ "id": input.id, "kept": true, "seq": seq })
        }
        history::Kept::Same => serde_json::json!({ "id": input.id, "kept": false }),
    })
}

const KEEP: &[CommandCondition] = &[CommandCondition {
    predicate: "the record is there and each field is one its history keeps",
    check: pre_keep,
}];

const RESTORE: &[CommandCondition] = &[CommandCondition {
    predicate: "the record is live and the version is in its history",
    check: pre_restore,
}];

const RESTORE_MANY: &[CommandCondition] = &[CommandCondition {
    predicate: "every record is live and each version is in its history",
    check: |ctx| money::checked(pre_restore_many(ctx)),
}];

const UNDO: &[CommandCondition] = &[CommandCondition {
    predicate: "the record is live and has an earlier version",
    check: pre_undo,
}];

#[must_use]
pub fn definitions() -> Vec<CommandDefinition> {
    vec![
        CommandDefinition::plain(
            "history.restore_version",
            "history",
            r#"{
              "type": "object",
              "required": ["id", "seq"],
              "additionalProperties": false,
              "properties": {
                "id": { "type": "string", "minLength": 1 },
                "seq": { "type": "integer", "minimum": 1 }
              }
            }"#,
            Idempotency::Idempotent,
            RESTORE,
            restore_version,
        ),
        CommandDefinition::plain(
            "history.restore_many",
            "history",
            concat!(
                r##"{
              "type": "object",
            "required": [],
              "additionalProperties": false,
              "$defs": {
                "statement_layout": "##,
                crate::commands::txn_import::layout_schema!(),
                r##",
                "budget_state": {
                  "oneOf": [
                    { "type": "null" },
                    {
                      "type": "object", "required": ["amount", "carry"],
                      "additionalProperties": false,
                      "properties": {
                        "amount": { "type": "string", "minLength": 1 },
                        "carry": { "type": "boolean" }
                      }
                    }
                  ]
                },
                "measurement_state": {
                  "oneOf": [
                    { "type": "null" },
                    {
                      "type": "object", "required": ["value", "stated", "origin_id"],
                      "additionalProperties": false,
                      "properties": {
                        "value": { "type": "number", "minimum": 0 },
                        "manual_value": { "type": ["number", "null"], "minimum": 0 },
                        "stated": { "type": ["number", "null"], "minimum": 0 },
                        "origin_id": { "type": ["string", "null"], "minLength": 1 }
                      }
                    }
                  ]
                }
              },
              "properties": {
                "require_task_home": { "type": "boolean" },
                "task_star": {
                  "type": "object", "required": ["id", "expected_rev", "starred", "expected_starred_at"],
                  "additionalProperties": false,
                  "properties": {
                    "id": { "type": "string", "minLength": 1 },
                    "expected_rev": { "type": "integer", "minimum": 0 },
                    "starred": { "type": "boolean" },
                    "expected_starred_at": { "type": ["integer", "null"] }
                  }
                },
                "items": {
                  "type": "array", "maxItems": 20000,
                  "items": {
                    "type": "object", "required": ["id", "seq", "expected_rev"],
                    "additionalProperties": false,
                    "properties": {
                      "id": { "type": "string", "minLength": 1 },
                      "seq": { "type": "integer", "minimum": 1 },
                      "expected_rev": { "type": "integer", "minimum": 1 }
                    }
                  }
                },
                "trash_items": {
                  "type": "array", "maxItems": 20000,
                  "items": {
                    "type": "object", "required": ["id", "expected_rev"],
                    "additionalProperties": false,
                    "properties": {
                      "id": { "type": "string", "minLength": 1 },
                      "expected_rev": { "type": "integer", "minimum": 0 },
                      "erase": { "type": "boolean" }
                    }
                  }
                },
                "statement_layouts": {
                  "type": "array", "maxItems": 200,
                  "items": {
                    "type": "object", "required": ["account_id", "expected_layout", "restore_layout"],
                    "additionalProperties": false,
                    "properties": {
                      "account_id": { "type": "string", "minLength": 1 },
                      "expected_layout": { "$ref": "#/$defs/statement_layout" },
                      "restore_layout": { "$ref": "#/$defs/statement_layout" }
                    }
                  }
                },
                "checkpoints": {
                  "type": "array", "maxItems": 200,
                  "items": {
                    "type": "object", "required": ["account_id", "day", "expected_balance", "restore_balance"],
                    "additionalProperties": false,
                    "properties": {
                      "account_id": { "type": "string", "minLength": 1 },
                      "day": { "type": "string", "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}$" },
                      "expected_balance": { "type": ["string", "null"], "minLength": 1 },
                      "restore_balance": { "type": ["string", "null"], "minLength": 1 }
                    }
                  }
                },
                "measurements": {
                  "type": "array", "maxItems": 200,
                  "items": {
                    "type": "object",
                    "required": ["person_id", "day", "metric", "expected_current", "restore"],
                    "additionalProperties": false,
                    "properties": {
                      "person_id": { "type": "string", "minLength": 1 },
                      "day": { "type": "string", "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}$" },
                      "metric": { "type": "string", "minLength": 1 },
                      "expected_current": { "$ref": "#/$defs/measurement_state" },
                      "restore": { "$ref": "#/$defs/measurement_state" }
                    }
                  }
                },
                "budgets": {
                  "type": "array", "maxItems": 200,
                  "items": {
                    "type": "object",
                    "required": ["category_id", "month", "currency", "expected_current", "restore"],
                    "additionalProperties": false,
                    "properties": {
                      "category_id": { "type": "string", "minLength": 1 },
                      "month": { "type": "string", "pattern": "^[0-9]{4}-[0-9]{2}$" },
                      "currency": { "type": "string", "pattern": "^[A-Z]{3}$" },
                      "expected_current": { "$ref": "#/$defs/budget_state" },
                      "restore": { "$ref": "#/$defs/budget_state" }
                    }
                  }
                }
              }
            }"##
            ),
            Idempotency::Idempotent,
            RESTORE_MANY,
            restore_many,
        ),
        CommandDefinition::plain(
            "history.keep_version",
            "history",
            r#"{
              "type": "object",
              "required": ["id", "fields"],
              "additionalProperties": false,
              "properties": {
                "id": { "type": "string", "minLength": 1 },
                "fields": { "type": "object", "minProperties": 1 }
              }
            }"#,
            Idempotency::Once,
            KEEP,
            keep_version,
        ),
        CommandDefinition::plain(
            "history.undo",
            "history",
            r#"{
              "type": "object",
              "required": ["id"],
              "additionalProperties": false,
              "properties": {
                "id": { "type": "string", "minLength": 1 },
                "seq": { "type": "integer", "minimum": 1 }
              }
            }"#,
            Idempotency::Once,
            UNDO,
            undo,
        ),
    ]
}
