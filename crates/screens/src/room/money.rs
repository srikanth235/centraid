use std::collections::{BTreeMap, BTreeSet};

use super::mint_uuid_v7;
use super::screen::LastPage;
use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::{entity as entity_reads, money as reads};
use centraid_domain::money::{
    self as fmt_money, BUDGET_HISTORY, BudgetMonth, CURRENCIES as CURRENCY_CODES, carried_into,
    currency_name, shift_ym,
};
use centraid_domain::read::{Args, Read};
use centraid_vault::commands::money as money_input;
use centraid_vault::commands::txn_import::{
    self as statement_import, ImportRow, SignChoice, csv as statement_csv, date::DateOrder,
    ofx as statement_ofx,
};
use centraid_vault::lookups::AccountType;
use serde_json::{Map, Value, json};

use super::Ui;
use super::blocks::{self, Confirm, glyph};
use super::door::Door;
use super::field::Fields;
use super::first;
use super::form::{self, Explicit, Save};
use super::frame::{self, room};
use super::item_menu::{self, ItemMenu};
use super::screen::{Build, Event, Input, Offer, Outcome, Registry, RoomScreen};
use super::search_view;
use super::selector::{Act, Handler, Sel};
use crate::strings::{
    Locale, fill, home as home_words, money as words, naming as naming_words, shared,
};

fn read_all_currency_pages<R: 'static>(
    b: &mut Build<'_>,
    read: &Read<R>,
    base: Args,
) -> Result<Vec<R>, super::door::Refused> {
    const MAX_CURRENCIES: usize = 26 * 26 * 26;
    read_all_up_to(b, read, &base, MAX_CURRENCIES)
}

type CategoryTotals = BTreeMap<String, BTreeMap<String, i64>>;

fn category_totals(
    b: &mut Build<'_>,
    window: &Args,
) -> Result<CategoryTotals, super::door::Refused> {
    let mut totals = CategoryTotals::new();
    let mut seen = BTreeSet::new();
    let mut args = window.clone();
    loop {
        let answer = b.run(&reads::CATEGORY_AMOUNTS, &args)?;
        for row in answer.rows {
            let amount = totals
                .entry(row.category)
                .or_default()
                .entry(row.currency)
                .or_default();
            *amount = amount
                .checked_add(row.total_minor)
                .ok_or_else(|| super::door::Refused(shared::read_failed(EN)))?;
        }
        let Some(next) = answer.next else {
            return Ok(totals);
        };
        if !seen.insert(next.clone()) {
            return Err(super::door::Refused(shared::read_failed(EN)));
        }
        args = window.clone().after(next);
    }
}

pub(super) fn read_all_app_pages<R: 'static>(
    b: &mut Build<'_>,
    read: &Read<R>,
) -> Result<Vec<R>, super::door::Refused> {
    read_all_pages(b, read, Args::new())
}

pub(super) fn read_all_pages<R: 'static>(
    b: &mut Build<'_>,
    read: &Read<R>,
    base: Args,
) -> Result<Vec<R>, super::door::Refused> {
    const MAX_ROWS: usize = 100_000;
    read_all_up_to(b, read, &base, MAX_ROWS)
}

fn read_all_up_to<R: 'static>(
    b: &mut Build<'_>,
    read: &Read<R>,
    args: &Args,
    max: usize,
) -> Result<Vec<R>, super::door::Refused> {
    let answer = b.pages(read, args, max + 1, LastPage::Keep)?;
    if answer.rows.len() > max {
        return Err(super::door::Refused(shared::read_failed(EN)));
    }
    Ok(answer.rows)
}

pub const MONEY: &str = "money";
pub const SPENDING: &str = "money/spending";
pub const CASHFLOW: &str = "money/cashflow";
pub const NEW_TXN: &str = "money/new";
pub const NEW_REPEATING: &str = "money/new/repeating";
pub const IMPORT_CSV: &str = "money/import-csv";
pub const ACCOUNTS: &str = "money/accounts";
const ADDED_ACCOUNT: &str = "new";
pub const NEW_ACCOUNT: &str = "money/account/new";
pub const BUDGETS: &str = "money/budgets";
const NEW_BUDGET: &str = "money/budget/new";
pub const RULES: &str = "money/rules";
pub const CATEGORIES: &str = "money/categories";
const NEW_RULE: &str = "money/rules/new";
const NEW_CATEGORY: &str = "money/categories/new";
pub const CATEGORIES_RULES: &str = "money/categories-rules";
pub const EXPORT: &str = "money/export";
pub const TRASH: &str = "money/trash";
const BUDGET: &str = "money/budget";
const CATEGORIZE: &str = "money/categorize/";
const PICK_CATEGORY: &str = "money/pick-category/";

mod ahead;
mod entry;
mod goal;
mod loan;
mod repeat;
pub(super) mod report;
mod transfer;

use super::money_metrics::Plans;
use super::repeat_sheet::{Plan, RepeatSheet};
pub(super) use ahead::RECURRING;
use centraid_domain::apps::money::repeats::REPEAT_OF_TXN;
use entry::TypedMoney;
pub(super) use goal::GOALS_PAGE;
pub(super) use loan::LOANS_PAGE;
pub(super) use repeat::{DUE, repeat_words, waiting_count, waiting_row};

const EN: Locale = Locale::En;
const LOCALE_TAG: &str = "en-US";
const VIEW_PREF_KEY: &str = "view.money";
const MAX_TEXT: usize = 200;
/// How many readable lines the import preview lists; unreadable lines are always listed.
const CSV_PREVIEW_ROWS: usize = 20;

const FILTER_UNCATEGORIZED: &str = "filter/uncategorized";
const FILTER_PENDING: &str = "filter/pending";
const FILTER_TRANSFERS: &str = "filter/transfers";

trait FieldsExt {
    fn set_str(&mut self, name: &str, value: &str);
}

impl FieldsExt for Fields {
    fn set_str(&mut self, name: &str, value: &str) {
        self.get_or(name, "");
        if let Some(field) = self.get_mut(name) {
            field.set(value);
        }
    }
}

#[must_use]
pub fn registry() -> Registry {
    Registry::new()
        .exact(MONEY, || Box::new(ActivityRoom::default()))
        .exact(SPENDING, || Box::new(SpendingRoom::default()))
        .exact(CASHFLOW, || Box::new(CashflowRoom::default()))
        .exact(NEW_TXN, || Box::new(TxnForm::new_txn()))
        .exact(NEW_REPEATING, || Box::new(TxnForm::repeating()))
        .exact(RECURRING, || Box::new(ahead::ComingUpRoom))
        .exact(DUE, || Box::new(repeat::DueRoom))
        .exact(IMPORT_CSV, || Box::new(CsvImportRoom::default()))
        .exact(ACCOUNTS, || Box::new(AccountsRoom))
        .exact(NEW_ACCOUNT, || Box::new(AccountForm::default()))
        .exact(BUDGETS, || Box::new(BudgetsRoom))
        .exact(NEW_BUDGET, || Box::new(BudgetSheet::new()))
        .exact(RULES, || Box::new(RulesRoom::default()))
        .exact(NEW_RULE, || {
            Box::new(RulesRoom {
                adding: true,
                ..RulesRoom::default()
            })
        })
        .exact(CATEGORIES, || Box::new(CategoriesRoom::default()))
        .exact(NEW_CATEGORY, || {
            Box::new(CategoriesRoom {
                adding: true,
                ..CategoriesRoom::default()
            })
        })
        .exact(CATEGORIES_RULES, || Box::new(CategoriesRulesRoom))
        .exact(EXPORT, || Box::new(ExportRoom))
        .with(Box::new(|key| {
            if let Some((category, month)) = key
                .strip_prefix("money/budget/")
                .and_then(|rest| rest.split_once('/'))
                && let Some((month, currency)) = month.split_once('/')
                && let Some((y, m)) = month.split_once('-')
                && let (Ok(year), Ok(month)) = (y.parse::<i32>(), m.parse::<u32>())
                && (1..=12).contains(&month)
            {
                return Some(Box::new(BudgetSheet::of(category, (year, month), currency)));
            }
            if let Some((mode, current)) = key
                .strip_prefix(PICK_CATEGORY)
                .and_then(|rest| rest.split_once('/'))
            {
                return Some(Box::new(CategoryPick {
                    current: current.to_owned(),
                    none: mode == "any",
                }));
            }
            if let Some(ids) = key.strip_prefix(CATEGORIZE) {
                return super::organize::parse_ids(ids)
                    .map(|ids| Box::new(TxnCategorySheet::new(ids)) as Box<dyn RoomScreen>);
            }
            if let Some(rest) = key.strip_prefix("money/txn/") {
                if let Some(page) = super::versions::resolve("money/txn", rest, &words::title(EN)) {
                    return Some(page);
                }
                if let Some(id) = rest.strip_suffix("/edit") {
                    return Some(Box::new(TxnForm::edit_txn(id.to_owned())));
                }
                if let Some(id) = rest.strip_suffix("/repeat") {
                    return Some(Box::new(repeat::RepeatFrom::of(id, false)));
                }
                if let Some(id) = rest.strip_suffix("/repeat/weekly") {
                    return Some(Box::new(repeat::RepeatFrom::of(id, true)));
                }
                if let Some(id) = rest.strip_suffix("/transfer") {
                    return Some(Box::new(TransferSheet { id: id.to_owned() }));
                }
                if let Some(id) = rest.strip_suffix("/category") {
                    return Some(Box::new(TxnCategorySheet::new(vec![id.to_owned()])));
                }
                return Some(Box::new(TxnDetailRoom {
                    id: rest.to_owned(),
                    not_them: BTreeSet::new(),
                }));
            }
            if let Some(id) = key.strip_prefix("money/repeat/") {
                return Some(Box::new(repeat::PaymentForm::of(id, None)));
            }
            if let Some((id, day)) = key
                .strip_prefix("money/due/")
                .and_then(|rest| rest.split_once('/'))
            {
                return Some(Box::new(repeat::PaymentForm::of(id, Some(day))));
            }
            if let Some(rest) = key.strip_prefix("money/account/") {
                if let Some(held) = rest.strip_prefix("new/currency/") {
                    return Some(Box::new(CurrencyRoom::new(ADDED_ACCOUNT, held)));
                }
                if let Some(id) = rest.strip_suffix("/edit") {
                    return Some(Box::new(AccountForm {
                        editing: Some(id.to_owned()),
                        ..AccountForm::default()
                    }));
                }
                if let Some(id) = rest.strip_suffix("/currency") {
                    return Some(Box::new(CurrencyRoom::new(id, "")));
                }
                if let Some((id, day)) = rest.split_once("/statement/") {
                    return Some(Box::new(StatementDays {
                        account: id.to_owned(),
                        day: day.to_owned(),
                    }));
                }
                if let Some(id) = rest.strip_suffix("/checkpoint") {
                    return Some(Box::new(CheckpointForm::new(id.to_owned())));
                }
                if let Some(page) = loan::resolve(rest) {
                    return Some(page);
                }
                return Some(Box::new(AccountDetailRoom {
                    id: rest.to_owned(),
                    loaded: 50,
                    extra: TypedMoney::default(),
                }));
            }
            if let Some(rest) = key.strip_prefix("money/category/") {
                if let Some(id) = rest.strip_suffix("/delete") {
                    return Some(Box::new(CategoryDelete { id: id.to_owned() }));
                }
                if let Some((from, into)) = rest.split_once("/merge/") {
                    return Some(Box::new(CategoryMergeConfirm {
                        from: from.to_owned(),
                        into: into.to_owned(),
                        choices: BTreeMap::new(),
                        carries: BTreeMap::new(),
                        conflicts: Vec::new(),
                    }));
                }
                if let Some(id) = rest.strip_suffix("/merge") {
                    return Some(Box::new(CategoryMergePick { id: id.to_owned() }));
                }
            }
            if let Some(id) = key
                .strip_prefix("money/rule/")
                .and_then(|rest| rest.strip_suffix("/edit"))
            {
                return Some(Box::new(RuleEditForm::new(id.to_owned())));
            }
            None
        }))
        .exact(LOANS_PAGE, || Box::new(loan::LoansRoom))
        .with(Box::new(goal::resolve))
        .with(Box::new(report::resolve))
        .merge(super::money_metrics::registry())
}

fn draft_key_for(door: &dyn Door, kind: &str) -> Option<String> {
    let vault = door.vault_id();
    if vault.is_empty() {
        None
    } else {
        Some(format!("draft.{vault}.{kind}"))
    }
}

fn draft_key(door: &dyn Door) -> Option<String> {
    draft_key_for(door, "transaction")
}

fn last_used_account(door: &dyn Door) -> Option<String> {
    let text = door.device_get(VIEW_PREF_KEY)?;
    let parsed: Value = serde_json::from_str(&text).ok()?;
    parsed
        .get("account")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn save_last_used_account(door: &dyn Door, account_id: &str) {
    if !account_id.is_empty() {
        let _ = door.device_put(
            VIEW_PREF_KEY,
            &json!({ "v": 1, "account": account_id }).to_string(),
        );
    }
}

pub(super) fn fmt_minor(minor: i64, currency: &str) -> String {
    let exp = u32::from(fmt_money::minor_units(currency));
    crate::kit::money::display(&fmt_money::Amount::new(minor, currency, exp), LOCALE_TAG)
}

fn activity_row(
    sel: &mut Sel,
    ui: &Ui,
    txn: &reads::TxnSummary,
    selecting: bool,
) -> wire::RoomBlock {
    let tap = if selecting {
        Handler::Pick(txn.id.clone())
    } else {
        Handler::Open(format!("money/txn/{}", txn.id))
    };
    let menu = txn_row_menu(sel, txn);
    txn_look(sel, &format!("row/{}", txn.id), txn, tap)
        .selected(ui.is_picked(&txn.id))
        .menu(menu)
        .swipe(
            sel,
            &format!("row/{}/trash", txn.id),
            &shared::trash_move(EN),
            Handler::Act(Act::new("entity.trash", json!({ "ids": [txn.id] }))),
        )
        .into_block()
}

fn txn_words(txn: &reads::TxnSummary) -> String {
    if txn.transfer {
        return words::transfer_meta(EN);
    }
    match txn.category_title.as_deref() {
        Some(category) => format!("{category} · {}", txn.account_title),
        None => txn.account_title.clone(),
    }
}

/// A payment's row on a page that has no day headings: its day leads the line.
pub(super) fn dated_look(
    sel: &mut Sel,
    key: &str,
    txn: &reads::TxnSummary,
    tap: Handler,
    today: &str,
) -> blocks::Row {
    let day = crate::kit::civil::short(EN, &txn.posted_on, today);
    let meta = format!("{day} · {}", txn_words(txn));
    txn_look(sel, key, txn, tap).meta(&meta)
}

/// Money in is green with a +, money out plain: one rule for a payment and for a net.
pub(super) fn flow_look(minor: i64, currency: &str) -> (String, wire::RoomTone) {
    let tone = if minor > 0 {
        wire::RoomTone::Net
    } else {
        wire::RoomTone::Neutral
    };
    (fmt_minor_signed(minor, currency), tone)
}

fn flow_columns(inflow: i64, outflow: i64, currency: &str) -> Vec<wire::RoomFigureColumn> {
    let (net, tone) = flow_look(inflow.saturating_sub(outflow), currency);
    [
        (
            words::overview_in(EN),
            fmt_minor(inflow, currency),
            wire::RoomTone::Neutral,
        ),
        (
            words::overview_out(EN),
            fmt_minor(outflow, currency),
            wire::RoomTone::Neutral,
        ),
        (words::overview_net(EN), net, tone),
    ]
    .into_iter()
    .map(|(label, value, tone)| wire::RoomFigureColumn {
        label,
        value,
        tone: tone as i32,
    })
    .collect()
}

pub(super) fn payee(title: &str) -> String {
    if title.trim().is_empty() {
        words::no_payee(EN)
    } else {
        title.to_owned()
    }
}

/// What a payment's row says, without its menu and swipe.
pub(super) fn txn_look(
    sel: &mut Sel,
    key: &str,
    txn: &reads::TxnSummary,
    tap: Handler,
) -> blocks::Row {
    let (amount, tone) = if txn.transfer {
        (
            fmt_minor(txn.amount_minor.saturating_abs(), &txn.currency),
            wire::RoomTone::Neutral,
        )
    } else {
        flow_look(txn.amount_minor, &txn.currency)
    };
    let mark = if txn.transfer {
        blocks::tinted_glyph_mark("Transfer", "app.money")
    } else if let Some(category) = txn.category_id.as_deref() {
        blocks::tinted_glyph_mark(category_icon(category), category_hue(category))
    } else if txn.title.trim().is_empty() {
        blocks::tinted_glyph_mark("Coin", "app.money")
    } else {
        blocks::initials_mark(&merchant_initial(&txn.title), "", false)
    };
    let title = if txn.transfer && txn.title.trim().is_empty() {
        words::section_transfer(EN)
    } else {
        payee(&txn.title)
    };
    let mut row = blocks::row(sel, key, &title, tap)
        .meta(&txn_words(txn))
        .mark(mark)
        .amount(&amount, tone)
        .chips_inline();
    if txn.transfer {
        row = row.dimmed();
    } else if txn.category_id.is_none() {
        row = row.chip(blocks::chip(
            &words::no_category_chip(EN),
            wire::RoomTone::Warning,
        ));
    }
    if txn.expected {
        row = row.chip(blocks::chip(
            &words::expected_chip(EN),
            wire::RoomTone::Neutral,
        ));
    }
    if txn.status == "pending" {
        row = row.pending().chip(blocks::chip(
            &words::pending_chip(EN),
            wire::RoomTone::Warning,
        ));
    }
    row
}

/// A category's mark on Activity: the stock categories by their key, and a member's own a tag.
fn category_icon(category_id: &str) -> &'static str {
    let key = category_id.strip_prefix("category:").unwrap_or("");
    match key.split('.').collect::<Vec<_>>().as_slice() {
        ["food", "dining"] => "Cup",
        ["food", ..] => "Cart",
        ["income", ..] => "ArrowUp",
        ["housing", ..] => "Home",
        ["utilities", "phone"] => "Phone",
        ["utilities", ..] => "Bolt",
        ["transport", ..] => "MapPin",
        ["health", ..] => "Heart",
        ["fun", "subscriptions"] => "Repeat",
        ["fun", ..] => "Music",
        ["fees", ..] => "Receipt",
        _ => "Tag",
    }
}

/// The tile colour of a category: the board's green for food and money in, red for eating out, and
/// one fixed hue per group; a category of the member's own takes its id's.
fn category_hue(category_id: &str) -> &'static str {
    let key = category_id.strip_prefix("category:").unwrap_or("");
    match key.split('.').collect::<Vec<_>>().as_slice() {
        ["food", "dining"] | ["health", ..] => "rose",
        ["food", ..] | ["income", ..] => "forest",
        ["housing", ..] | ["fees", ..] => "slate",
        ["utilities", ..] => "amber",
        ["transport", ..] => "indigo",
        ["fun", ..] => "violet",
        _ => centraid_design::identity_hue_key(category_id),
    }
}

/// The merchant's first letter, as main's Money rows wear it: `?` for a blank title.
pub(super) fn merchant_initial(title: &str) -> String {
    title
        .chars()
        .find(|c| c.is_alphanumeric())
        .map_or_else(|| "?".to_owned(), |c| c.to_uppercase().collect())
}

/// The month menu over Activity ("November 2026"): the twelve months up to this one.
fn month_choice(door: &dyn Door, sel: &mut Sel, (year, month): (i32, u32)) -> wire::RoomBlock {
    let (cy, cm) = current_ym(door);
    let options = (0..12)
        .map(|back| {
            let (y, m) = shift_ym(cy, cm, -back);
            blocks::option(
                &ym_string(y, m),
                &month_title(y, m),
                (y, m) == (year, month),
            )
        })
        .collect();
    blocks::choice_block(blocks::choice(
        sel,
        "month",
        &words::month_choice(EN),
        wire::RoomChoiceStyle::Link,
        false,
        options,
        "month",
    ))
}

fn month_title(year: i32, month: u32) -> String {
    crate::kit::civil::month_year(EN, &ym_string(year, month))
}

#[derive(Default)]
struct MonthTotal {
    inflow: i64,
    outflow: i64,
    planned: i64,
    used: i64,
}

/// What the budgeted categories spent: the only spending a budget is compared with.
fn spent_in_budgets(
    budgets: &[reads::BudgetRow],
    totals: &CategoryTotals,
) -> Result<BTreeMap<String, i64>, super::door::Refused> {
    let mut used: BTreeMap<String, i64> = BTreeMap::new();
    for budget in budgets {
        let spent = totals
            .get(&budget.category_id)
            .and_then(|amounts| amounts.get(&budget.currency))
            .map_or(0, |amount| amount.saturating_neg().max(0));
        let total = used.entry(budget.currency.clone()).or_default();
        *total = total
            .checked_add(spent)
            .ok_or_else(|| super::door::Refused(shared::read_failed(EN)))?;
    }
    Ok(used)
}

/// The month's overview card (PartFigure month) and the Need-a-category line: for the currency used
/// most, spent with the plan bar and the pace tick (this month only), planned and left, days left,
/// and In, Out and Net; then a line for each other currency. Nothing is added across currencies.
fn month_overview(
    b: &mut Build<'_>,
    (year, month): (i32, u32),
    from_day: &str,
    to_day: &str,
    pending: bool,
) -> Vec<wire::RoomBlock> {
    let Ok(order) = currencies(b) else {
        return Vec::new();
    };
    let window = Args::new()
        .text("from_day", from_day)
        .text("to_day", to_day);
    let Ok(flows) = read_all_currency_pages(b, &reads::CASHFLOW_WINDOW, window.clone()) else {
        return Vec::new();
    };
    let mut totals: BTreeMap<String, MonthTotal> = BTreeMap::new();
    for flow in flows {
        let total = totals.entry(flow.currency).or_default();
        total.inflow = flow.inflow_minor;
        total.outflow = flow.outflow_minor;
    }
    let Ok(budgets) = read_all_pages(
        b,
        &reads::BUDGETS_FOR_MONTH,
        Args::new().text("month", ym_string(year, month)),
    ) else {
        return Vec::new();
    };
    if !budgets.is_empty() {
        let Ok(used) = category_totals(b, &window.text("account", ""))
            .and_then(|spent| spent_in_budgets(&budgets, &spent))
        else {
            return Vec::new();
        };
        for budget in budgets {
            let total = totals.entry(budget.currency).or_default();
            total.planned = total.planned.saturating_add(budget.amount_minor);
        }
        for (currency, spent) in used {
            totals.entry(currency).or_default().used = spent;
        }
    }
    let mut totals = by_use(totals, &order);
    let (currency, total) = totals.remove(0);
    let MonthTotal {
        inflow,
        outflow,
        planned,
        used,
    } = total;
    let (cy, cm) = current_ym(b.door);
    let this_month = (year, month) == (cy, cm);
    let (_, last) = month_bounds(year, month);
    let days_in_month: u32 = last.get(8..10).and_then(|d| d.parse().ok()).unwrap_or(30);
    let today = b.door.today();
    let day_of_month: u32 = today.get(8..10).and_then(|d| d.parse().ok()).unwrap_or(1);

    let mut figure = wire::RoomFigure {
        label: fill(
            &words::spent_in(EN),
            &[("month", &crate::kit::civil::month_name(EN, month))],
        ),
        value: fmt_minor(outflow, &currency),
        ..Default::default()
    };
    if planned > 0 {
        let spent_bp = used.saturating_mul(10_000) / planned;
        figure.plan_bp = Some(u32::try_from(spent_bp.clamp(0, 10_000)).unwrap_or(10_000));
        if this_month {
            figure.pace_bp = Some(day_of_month * 10_000 / days_in_month.max(1));
            figure.trailing =
                words::days_left(EN, u64::from(days_in_month.saturating_sub(day_of_month)));
        }
        figure.caption = planned_words(planned, used, &currency);
    }
    figure.columns = flow_columns(inflow, outflow, &currency);
    let mut out = vec![blocks::figure_block(figure)];
    let others: Vec<wire::RoomBlock> = totals
        .iter()
        .map(|(code, total)| {
            let flow = fill(
                &words::overview_line(EN),
                &[
                    ("in", &fmt_minor(total.inflow, code)),
                    (
                        "net",
                        &fmt_minor_signed(total.inflow.saturating_sub(total.outflow), code),
                    ),
                ],
            );
            let meta = if total.planned > 0 {
                format!(
                    "{flow} · {}",
                    planned_words(total.planned, total.used, code)
                )
            } else {
                flow
            };
            blocks::still_row(
                &mut b.sel,
                &format!("overview/{code}"),
                &fill(&words::spent_in(EN), &[("month", code)]),
            )
            .meta(&meta)
            .amount(&fmt_minor(total.outflow, code), wire::RoomTone::Neutral)
            .into_block()
        })
        .collect();
    if !others.is_empty() {
        out.push(
            blocks::section(&mut b.sel, "section/currencies", "")
                .style(wire::RoomSectionStyle::Card)
                .blocks(others)
                .into_block(),
        );
    }
    let note = pending.then(|| small_note(&words::pending_total_policy(EN)));
    let note_first = b.door.platform() == "ios";
    if note_first {
        out.extend(note.clone());
    }

    if let Some(count) = super::money_metrics::review_count(b).filter(|count| *count > 0) {
        out.push(
            blocks::row(
                &mut b.sel,
                "review-banner",
                &words::review_title(EN),
                Handler::Open(super::money_metrics::REVIEW.to_owned()),
            )
            .mark(blocks::initials_mark(
                &count.to_string(),
                "state.amber",
                false,
            ))
            .a11y(&fill(
                &words::review_banner(EN),
                &[("n", &count.to_string())],
            ))
            .boxed("amber")
            .into_block(),
        );
    }
    if !note_first {
        out.extend(note);
    }
    out
}

fn planned_words(planned: i64, spent: i64, currency: &str) -> String {
    let left = planned.saturating_sub(spent);
    let (sentence, key) = if left >= 0 {
        (words::planned_left(EN), "left")
    } else {
        (words::planned_over(EN), "over")
    };
    fill(
        &sentence,
        &[
            ("planned", &fmt_minor(planned, currency)),
            (key, &fmt_minor(left.saturating_abs(), currency)),
        ],
    )
}

fn small_note(text: &str) -> wire::RoomBlock {
    blocks::figure_block(wire::RoomFigure {
        bare: true,
        caption: text.to_owned(),
        ..Default::default()
    })
}

/// What a money field reported, in minor units. `None` for text that is not yet an amount.
fn entered_minor(input: &Input, currency: &str) -> Option<i64> {
    match input {
        Input::Integer(minor) => Some(*minor),
        Input::Text(text) if matches!(text.trim(), "" | "-") => Some(0),
        Input::Text(text) => fmt_money::parse_signed(
            &crate::kit::typed::plain(text)?,
            u32::from(fmt_money::minor_units(currency)),
            LOCALE_TAG,
        ),
        _ => None,
    }
}

/// Whether text that gave no amount is written as one: then only its size was wrong.
fn well_formed(text: &str, currency: &str) -> bool {
    let zeros: String = text
        .chars()
        .map(|c| if c.is_ascii_digit() { '0' } else { c })
        .collect();
    entered_minor(&Input::Text(zeros), currency) == Some(0)
}

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
enum AmountEdit {
    #[default]
    Valid,
    Invalid(String),
    TooLarge(String),
    CurrencyMismatch {
        minor: i64,
        places: u8,
    },
}

impl AmountEdit {
    fn restored(fields: &Value) -> Self {
        fields.get("amount_edit").map_or(Self::Valid, |edit| {
            serde_json::from_value(edit.clone()).unwrap_or_else(|_| Self::Invalid(String::new()))
        })
    }

    fn valid(&self) -> bool {
        matches!(self, Self::Valid)
    }

    fn change_places(&mut self, minor: &mut i64, raw: &mut Option<i64>, old: u8, new: u8) {
        let (original, places) = match self {
            Self::Valid => (raw.unwrap_or(*minor), old),
            Self::CurrencyMismatch { minor, places } => (*minor, *places),
            Self::Invalid(_) | Self::TooLarge(_) => return,
        };
        let numerator = i128::from(original) * 10_i128.pow(u32::from(new));
        if let Some(denominator) = 10_i128.checked_pow(u32::from(places))
            && numerator % denominator == 0
            && let Ok(scaled) = i64::try_from(numerator / denominator)
        {
            *self = Self::Valid;
            *minor = scaled.checked_abs().unwrap_or_default();
            *raw = (scaled == i64::MIN).then_some(scaled);
        } else {
            *self = Self::CurrencyMismatch {
                minor: original,
                places,
            };
            *minor = 0;
            *raw = None;
        }
    }

    fn read(&mut self, input: &Input, currency: &str) -> Option<i64> {
        let minor = entered_minor(input, currency);
        match (minor, input) {
            (Some(_), _) => *self = Self::Valid,
            (None, Input::Text(text)) if well_formed(text, currency) => {
                *self = Self::TooLarge(text.clone());
            }
            (None, Input::Text(text)) => *self = Self::Invalid(text.clone()),
            _ => {}
        }
        minor
    }

    fn magnitude(&mut self, input: &Input, currency: &str) -> Option<i64> {
        let minor = self.read(input, currency)?.checked_abs();
        if minor.is_none() {
            *self = Self::TooLarge(match input {
                Input::Text(text) => text.clone(),
                _ => String::new(),
            });
        }
        minor
    }

    fn field(
        &self,
        sel: &mut Sel,
        name: &str,
        label: &str,
        minor: i64,
        currency: &str,
        display: &str,
    ) -> form::Field {
        let exponent = u32::from(fmt_money::minor_units(currency));
        let field = form::money(sel, name, label, minor, currency, exponent, display);
        match self {
            Self::Valid => field,
            Self::CurrencyMismatch { minor, places } => {
                let amount = fmt_money::amount_text(*minor, u32::from(*places));
                field.money_entry(&amount).error(&fill(
                    &words::field_amount_currency(EN),
                    &[("amount", &amount), ("currency", currency)],
                ))
            }
            Self::Invalid(text) => field
                .money_entry(text)
                .error(&words::field_amount_invalid(EN)),
            Self::TooLarge(text) => {
                let field = if text.is_empty() {
                    field
                } else {
                    field.money_entry(text)
                };
                field.error(&words::field_amount_too_large(EN))
            }
        }
    }
}

fn count_word(count: usize) -> String {
    const WORDS: [&str; 8] = [
        "two", "three", "four", "five", "six", "seven", "eight", "nine",
    ];
    count
        .checked_sub(2)
        .and_then(|at| WORDS.get(at))
        .map_or_else(|| count.to_string(), |word| (*word).to_owned())
}

/// The last four characters of the account id a statement prints.
fn printed_mask(printed: &statement_ofx::OfxStatement) -> Option<String> {
    let id: Vec<char> = printed
        .acct_id
        .as_deref()
        .unwrap_or_default()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    (!id.is_empty()).then(|| {
        format!(
            "••{}",
            id[id.len().saturating_sub(4)..].iter().collect::<String>()
        )
    })
}

/// The mask and currency a statement prints, after what the member's account is called.
fn printed_detail(printed: &statement_ofx::OfxStatement, type_word: Option<String>) -> String {
    let facts = [type_word, printed_mask(printed)]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ");
    match &printed.currency {
        Some(currency) if facts.is_empty() => currency.clone(),
        Some(currency) => format!("{facts} · {currency}"),
        None => facts,
    }
}

/// An account the file holds but the vault does not: what the statement prints and no name.
fn printed_account(index: usize, printed: &statement_ofx::OfxStatement) -> String {
    let kind = match printed.kind {
        statement_ofx::AccountKind::Bank => words::csv_ofx_bank(EN),
        statement_ofx::AccountKind::Card => words::csv_ofx_card(EN),
    };
    let detail = printed_detail(printed, None);
    if detail.is_empty() {
        format!("{kind} {}", index + 1)
    } else {
        format!("{kind}\n{detail}")
    }
}

/// An account of the vault the file's statement belongs to: its name, then what the file prints.
fn matched_account(
    printed: &statement_ofx::OfxStatement,
    account: &reads::AccountSummary,
) -> String {
    let detail = printed_detail(
        printed,
        AccountType::parse(&account.account_type).and_then(account_type_word),
    );
    if detail.is_empty() {
        account.title.clone()
    } else {
        format!("{}\n{detail}", account.title)
    }
}

pub(super) fn fmt_minor_signed(minor: i64, currency: &str) -> String {
    let exp = u32::from(fmt_money::minor_units(currency));
    crate::kit::money::display_signed(&fmt_money::Amount::new(minor, currency, exp), LOCALE_TAG)
}

fn valid_civil_day(day: &str) -> bool {
    crate::kit::civil::epoch_day_of(day).is_some()
}

fn current_ym(door: &dyn Door) -> (i32, u32) {
    let today = door.today();
    let part = |range: std::ops::Range<usize>| today.get(range).and_then(|part| part.parse().ok());
    (part(0..4).unwrap_or(1970), part(5..7).unwrap_or(1) as u32)
}

fn ym_string(year: i32, month: u32) -> String {
    format!("{year:04}-{month:02}")
}

fn month_bounds(year: i32, month: u32) -> (String, String) {
    let last_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            let leap = (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0);
            if leap { 29 } else { 28 }
        }
        _ => 30,
    };
    (
        format!("{year:04}-{month:02}-01"),
        format!("{year:04}-{month:02}-{last_day:02}"),
    )
}

/// This month's spending as Home's Money widget words it, a finished amount for each currency, the
/// one used most first. Nothing is added across currencies.
pub(super) fn month_spend(b: &mut Build<'_>) -> Result<Vec<String>, String> {
    let (y, m) = current_ym(b.door);
    let (from_day, to_day) = month_bounds(y, m);
    let spent: BTreeMap<String, i64> = read_all_currency_pages(
        b,
        &reads::CASHFLOW_WINDOW,
        Args::new()
            .text("from_day", &from_day)
            .text("to_day", &to_day),
    )
    .map_err(|_| shared::read_failed(EN))?
    .into_iter()
    .filter(|row| row.outflow_minor > 0)
    .map(|row| (row.currency, row.outflow_minor))
    .collect();
    if spent.is_empty() {
        return Ok(Vec::new());
    }
    let order = currencies(b).map_err(|_| shared::read_failed(EN))?;
    Ok(by_use(spent, &order)
        .into_iter()
        .map(|(currency, outflow)| {
            crate::kit::money::compact(
                &fmt_money::Amount::new(
                    outflow,
                    &currency,
                    u32::from(fmt_money::minor_units(&currency)),
                ),
                LOCALE_TAG,
            )
        })
        .collect())
}

fn short_month_label(year: i32, month: u32) -> String {
    format!("{} {year}", crate::kit::civil::month_short(EN, month))
}

fn try_vault_currency(b: &mut Build<'_>) -> Result<String, super::door::Refused> {
    let answer = b.run(&reads::VAULT_CURRENCY, &Args::new())?;
    answer
        .rows
        .into_iter()
        .next()
        .map(|row| row.currency)
        .ok_or_else(|| super::door::Refused(shared::read_failed(EN)))
}

/// The currencies the member keeps money in, the one used most in the last year first. Never empty:
/// with no account yet it is the phone's own, or the vault's.
fn currencies(b: &mut Build<'_>) -> Result<Vec<String>, super::door::Refused> {
    let today = b.door.today();
    let from_day = centraid_domain::civil::shift_day(&today, -365).unwrap_or(today);
    let mut used = read_all_currency_pages(
        b,
        &reads::CURRENCIES,
        Args::new().text("from_day", &from_day),
    )?;
    used.sort_by(|a, b| {
        b.line_count
            .cmp(&a.line_count)
            .then_with(|| a.currency.cmp(&b.currency))
    });
    if used.is_empty() {
        let phone = b.door.currency();
        return Ok(vec![if phone.is_empty() {
            try_vault_currency(b)?
        } else {
            phone
        }]);
    }
    Ok(used.into_iter().map(|row| row.currency).collect())
}

fn main_currency(b: &mut Build<'_>) -> Result<String, super::door::Refused> {
    Ok(currencies(b)?.remove(0))
}

/// Figures kept by currency, the one used most first; the first of `order` alone when there are none.
fn by_use<T: Default>(mut held: BTreeMap<String, T>, order: &[String]) -> Vec<(String, T)> {
    let mut out: Vec<(String, T)> = order
        .iter()
        .filter_map(|code| held.remove_entry(code))
        .collect();
    out.extend(held);
    if out.is_empty()
        && let Some(first) = order.first()
    {
        out.push((first.clone(), T::default()));
    }
    out
}

fn currency_label(code: &str) -> String {
    currency_name(code).map_or_else(|| code.to_owned(), |name| format!("{code} · {name}"))
}

fn account_type_word(kind: AccountType) -> Option<String> {
    Some(match kind {
        AccountType::Checking => words::type_checking(EN),
        AccountType::Savings => words::type_savings(EN),
        AccountType::CreditCard => words::type_credit(EN),
        AccountType::Cash => words::type_cash(EN),
        AccountType::Investment => words::type_investment(EN),
        AccountType::Loan => words::type_loan(EN),
        AccountType::Asset => return None,
    })
}

/// Whether the account is one the member owes on, so its balance is asked for as an amount owed.
fn owes(code: &str) -> bool {
    [AccountType::CreditCard, AccountType::Loan]
        .iter()
        .any(|kind| kind.as_str() == code)
}

fn account_type_label(code: &str) -> String {
    AccountType::parse(code)
        .and_then(account_type_word)
        .unwrap_or_else(|| crate::strings::enum_words(code))
}

pub(super) fn money_band(sel: &mut Sel, active_tab: &str) -> wire::RoomBand {
    let tabs = vec![
        frame::tab(
            sel,
            "tab/activity",
            &words::tab_activity(EN),
            "ListDots",
            active_tab == MONEY,
        ),
        frame::tab(
            sel,
            "tab/spending",
            &words::tab_spending(EN),
            "Pie",
            active_tab == SPENDING,
        ),
        frame::tab(
            sel,
            "tab/cashflow",
            &words::tab_cashflow(EN),
            "BarChart2",
            active_tab == CASHFLOW,
        ),
    ];
    use super::more::row;
    let more_items = vec![
        row(
            sel,
            "more/accounts",
            &words::more_accounts(EN),
            &words::more_accounts_meta(EN),
            "Card",
            Handler::Open(ACCOUNTS.to_owned()),
        ),
        row(
            sel,
            "more/categories-rules",
            &words::more_categories_rules(EN),
            &words::more_categories_rules_meta(EN),
            "Tag",
            Handler::Open(CATEGORIES_RULES.to_owned()),
        ),
        row(
            sel,
            "more/plans",
            &words::more_plans(EN),
            &words::more_plans_meta(EN),
            "BarChart2",
            Handler::Open(BUDGETS.to_owned()),
        ),
        row(
            sel,
            "more/import",
            &words::more_import_csv(EN),
            &words::more_import_meta(EN),
            "Download",
            Handler::Open(IMPORT_CSV.to_owned()),
        ),
        row(
            sel,
            "more/export",
            &words::more_export(EN),
            &words::more_export_meta(EN),
            "Upload",
            Handler::Open(EXPORT.to_owned()),
        ),
        super::more::trash(sel, Handler::Open(TRASH.to_owned())),
    ];
    let more_menu = super::more::sheet(sel, &words::title(EN), Vec::new(), more_items);
    let mut band = frame::band(
        tabs,
        Some(Handler::Tag("nav:home".to_owned())),
        Some(Handler::SearchOpen),
        sel,
    );
    band.more_selector_id = sel.anchor("band/more");
    band.more = Some(more_menu);
    band
}

pub(super) fn handle_band_nav(tag: &str) -> Option<Outcome> {
    match tag {
        "nav:home" => Some(Outcome::replace(super::shell::HOME)),
        "tab:tab/activity" => Some(Outcome::replace(MONEY)),
        "tab:tab/spending" => Some(Outcome::replace(SPENDING)),
        "tab:tab/cashflow" => Some(Outcome::replace(CASHFLOW)),
        _ => None,
    }
}

fn txn_menu<'a>(
    sel: &'a mut Sel,
    at: &str,
    id: &str,
    starred: bool,
    transfer: bool,
) -> ItemMenu<'a> {
    let page = format!("money/txn/{id}");
    let (label, handler) = if transfer {
        (
            words::menu_unlink_transfer(EN),
            Handler::Act(Act::new("transaction.unlink_transfer", json!({ "id": id }))),
        )
    } else {
        (
            words::menu_link_transfer(EN),
            Handler::Open(format!("{page}/transfer")),
        )
    };
    ItemMenu::new(sel, at, id)
        .share()
        .star(starred)
        .tag()
        .link()
        .own("transfer", &label, "Transfer", handler)
        .history(&page)
}

fn txn_row_menu(sel: &mut Sel, txn: &reads::TxnSummary) -> wire::RoomMenu {
    let id = &txn.id;
    txn_menu(
        sel,
        &format!("row/{id}/menu"),
        id,
        txn.starred_at.is_some(),
        txn.transfer,
    )
    .select(id)
    .trash(item_menu::to_trash(id, false))
    .build()
}

pub(super) fn share(e: &mut Event<'_>, id: &str) -> Outcome {
    let reader = match e.door.reader() {
        Ok(reader) => reader,
        Err(_) => return Outcome::refuse(&shared::read_failed(EN)),
    };
    let detail = match reader.run(&reads::TXN_BY_ID, &Args::new().text("id", id)) {
        Ok(answer) => answer.rows.into_iter().next(),
        Err(_) => return Outcome::refuse(&shared::read_failed(EN)),
    };
    match detail {
        Some(txn) => super::export::share(
            &txn.title,
            "transaction",
            txn.memo.as_deref(),
            &words::shared(EN),
        ),
        None => Outcome::refuse(&words::txn_not_found(EN)),
    }
}

#[derive(Default)]
struct ActivityRoom {
    /// The month on show; this month until the member picks another.
    year_month: Option<(i32, u32)>,
    loaded: usize,
    account_filter: Option<String>,
    category_filter: Option<String>,
    /// The count of commits when Categorize opened: a choice made since ends the selection.
    categorizing: Option<u64>,
}

impl ActivityRoom {
    fn page_size(&self) -> usize {
        self.loaded.max(50)
    }
}

fn first_open(b: &mut Build<'_>) -> wire::RoomBlock {
    first::first_open(
        b,
        first::FirstOpen {
            app: "money",
            icon: "Coin",
            hue: "app.money",
            sentence: home_words::first_open_money(EN),
            action: (
                Handler::Open(IMPORT_CSV.to_owned()),
                words::more_import_csv(EN),
                "Download",
            ),
            also: Some((Handler::Open(NEW_TXN.to_owned()), words::new_txn_title(EN))),
        },
    )
}

fn search_results(b: &mut Build<'_>, key: &str) -> Option<wire::Room> {
    search_view::page(
        b,
        key,
        search_view::Results {
            title: &words::title(EN),
            placeholder: &words::search_placeholder(EN),
            kinds: &["transaction", "account"],
            hue: "app.money",
        },
        |b, key| money_band(&mut b.sel, key),
        |b| Ok(search_view::rows(b, false)),
    )
}

impl RoomScreen for ActivityRoom {
    fn key(&self) -> String {
        MONEY.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if let Some(mut found) = search_results(b, MONEY) {
            let filtered =
                b.ui.filtering() || self.account_filter.is_some() || self.category_filter.is_some();
            if let Some(header) = found
                .header
                .as_mut()
                .filter(|header| filtered && header.subtitle.is_empty())
            {
                header.subtitle = words::search_all(EN);
            }
            return found;
        }
        let accounts = match read_all_app_pages(b, &reads::ACCOUNTS) {
            Ok(rows) => rows,
            Err(refused) => {
                return room(wire::RoomKind::AppPlace, MONEY)
                    .title(&words::title(EN))
                    .band(money_band(&mut b.sel, MONEY))
                    .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let categories = match read_all_app_pages(b, &reads::CATEGORIES) {
            Ok(rows) => rows,
            Err(refused) => {
                return room(wire::RoomKind::AppPlace, MONEY)
                    .title(&words::title(EN))
                    .band(money_band(&mut b.sel, MONEY))
                    .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let uncategorized_only = b.ui.is_filtered(FILTER_UNCATEGORIZED);
        let pending_only = b.ui.is_filtered(FILTER_PENDING);
        let transfers_only = b.ui.is_filtered(FILTER_TRANSFERS);
        let (year, month) = *self.year_month.get_or_insert_with(|| current_ym(b.door));
        let (from_day, to_day) = month_bounds(year, month);
        let query_args = Args::new()
            .day("from_day", &from_day)
            .day("to_day", &to_day)
            .text("account_id", self.account_filter.as_deref().unwrap_or(""))
            .text("category_id", self.category_filter.as_deref().unwrap_or(""))
            .int("pending_only", if pending_only { 1 } else { 0 })
            .int("uncategorized_only", if uncategorized_only { 1 } else { 0 })
            .int("transfers_only", if transfers_only { 1 } else { 0 })
            .text("title", "");
        let activity = if self
            .account_filter
            .as_deref()
            .is_some_and(|id| !id.is_empty())
        {
            &reads::ACCOUNT_ACTIVITY_FILTERED
        } else {
            &reads::TXN_ACTIVITY_FILTERED
        };
        let answer = b.selectable(activity, &query_args, self.page_size(), |row| {
            (&row.id, row.starred_at.is_some())
        });

        let answer = match answer {
            Ok(ans) => ans,
            Err(refused) => {
                return room(wire::RoomKind::AppPlace, MONEY)
                    .title(&words::title(EN))
                    .band(money_band(&mut b.sel, MONEY))
                    .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };

        let filtered = answer.rows.clone();

        if self
            .categorizing
            .is_some_and(|opened| opened != b.door.undo_generation())
        {
            self.categorizing = None;
            b.ui.select_mode(false);
        }
        let selecting = b.ui.selecting();
        let all_ids: Vec<String> = filtered.iter().map(|t| t.id.clone()).collect();
        b.list(all_ids);

        let mut account_items = vec![{
            let mut item = blocks::menu_item(
                &mut b.sel,
                "filter/account/all",
                &words::filter_all_accounts(EN),
                Handler::Tag("filter:account:all".to_owned()),
            );
            item.checked = self.account_filter.is_none();
            item
        }];
        for acc in &accounts {
            let mut item = blocks::menu_item(
                &mut b.sel,
                &format!("filter/account/{}", acc.id),
                &acc.title,
                Handler::Tag(format!("filter:account:{}", acc.id)),
            );
            item.checked = self.account_filter.as_deref() == Some(acc.id.as_str());
            account_items.push(item);
        }

        let category_items = vec![{
            let mut item = blocks::menu_item(
                &mut b.sel,
                "filter/category/all",
                &words::filter_all_categories(EN),
                Handler::Tag("filter:category:all".to_owned()),
            );
            item.checked = self.category_filter.is_none();
            item
        }];
        let mut category_sections = vec![blocks::menu_section(
            &words::filter_section_category(EN),
            category_items,
        )];
        for (group, members) in category_groups(&categories) {
            let items = members
                .iter()
                .map(|cat| {
                    let mut item = blocks::menu_item(
                        &mut b.sel,
                        &format!("filter/category/{}", cat.id),
                        &cat.title,
                        Handler::Tag(format!("filter:category:{}", cat.id)),
                    );
                    item.checked = self.category_filter.as_deref() == Some(cat.id.as_str());
                    item
                })
                .collect();
            category_sections.push(blocks::menu_section(&group_title(group), items));
        }

        let mut uncat_item = blocks::menu_item(
            &mut b.sel,
            FILTER_UNCATEGORIZED,
            &words::no_category_chip(EN),
            Handler::Filter(FILTER_UNCATEGORIZED.to_owned()),
        );
        uncat_item.checked = uncategorized_only;
        let mut pending_item = blocks::menu_item(
            &mut b.sel,
            FILTER_PENDING,
            &words::filter_pending(EN),
            Handler::Filter(FILTER_PENDING.to_owned()),
        );
        pending_item.checked = pending_only;
        let mut transfers_item = blocks::menu_item(
            &mut b.sel,
            FILTER_TRANSFERS,
            &words::filter_transfers(EN),
            Handler::Filter(FILTER_TRANSFERS.to_owned()),
        );
        transfers_item.checked = transfers_only;

        let mut filters = vec![
            blocks::menu_section(
                &words::filter_section_show(EN),
                vec![uncat_item, pending_item, transfers_item],
            ),
            blocks::menu_section(&words::filter_section_account(EN), account_items),
        ];
        filters.extend(category_sections);

        let account_label = self.account_filter.as_ref().and_then(|id| {
            accounts
                .iter()
                .find(|account| &account.id == id)
                .map(|account| account.title.as_str())
        });
        let category_label = self.category_filter.as_ref().and_then(|id| {
            categories
                .iter()
                .find(|category| &category.id == id)
                .map(|category| category.title.as_str())
        });
        let scope_label = match (account_label, category_label) {
            (Some(account), Some(category)) => Some(fill(
                &words::filter_scope_account_category(EN),
                &[("account", account), ("category", category)],
            )),
            (Some(account), None) => Some(account.to_owned()),
            (None, Some(category)) => Some(category.to_owned()),
            (None, None) => None,
        };

        let funnel = blocks::menu("money/filter", Vec::new(), &mut b.sel);
        let frame = room(wire::RoomKind::AppPlace, MONEY).title(&words::title(EN));
        let mut frame = if filtered.is_empty() {
            frame.filter(&mut b.sel, funnel, filters, b.ui)
        } else {
            frame.filter_select(&mut b.sel, funnel, filters, b.ui)
        }
        .filter_count(filtered.len(), answer.next.is_some())
        .key(
            &mut b.sel,
            "key/add",
            wire::RoomKeyRole::Add,
            "Plus",
            &words::new_txn_title(EN),
            Handler::Open(NEW_TXN.to_owned()),
        )
        .search(&mut b.sel, b.ui, &words::search_placeholder(EN));

        if let Some(label) = scope_label {
            frame = frame.scope(&mut b.sel, &label, Handler::Tag("scope:clear".to_owned()));
        }

        if selecting {
            let picked: Vec<String> = b.ui.picked().map(str::to_owned).collect();
            let mut actions = vec![
                blocks::menu_item(
                    &mut b.sel,
                    "selection/categorize",
                    &words::menu_categorize(EN),
                    Handler::Tag("bulk:categorize".to_owned()),
                ),
                blocks::menu_item(
                    &mut b.sel,
                    "selection/organize",
                    &shared::organize(EN),
                    super::selecting::page(&picked, super::organize::route),
                ),
            ];
            actions.extend(super::organize::move_item(
                &mut b.sel,
                "selection/move",
                "transaction",
                &picked,
            ));
            let mut trash = blocks::menu_item(
                &mut b.sel,
                "selection/trash",
                &shared::trash_move(EN),
                Handler::Tag("bulk:trash".to_owned()),
            );
            trash.destructive = true;
            actions.push(trash);
            let label = words::selected_count(EN, b.ui.picked_count() as u64);
            frame = frame.selection(&mut b.sel, b.ui, &label, actions);
        } else {
            frame = frame.band(money_band(&mut b.sel, MONEY));
        }

        let blocks_out = if filtered.is_empty() {
            let has_filters = self.account_filter.is_some()
                || self.category_filter.is_some()
                || uncategorized_only
                || pending_only
                || transfers_only;
            if has_filters && answer.next.is_some() {
                let mut section =
                    blocks::section(&mut b.sel, "section/activity", &words::tab_activity(EN));
                section = section.next_page(&mut b.sel, "section/activity/next");
                vec![section.into_block()]
            } else if has_filters {
                let mut clear = blocks::action(
                    &mut b.sel,
                    "filters/clear",
                    &shared::kit_clear_filters(EN),
                    "SortFilter",
                    Handler::Tag("filters:clear".to_owned()),
                );
                clear.quiet = true;
                vec![blocks::empty(
                    glyph("Search", "app.money"),
                    &words::empty_filtered(EN),
                    Some(clear),
                )]
            } else if first::holds(b, "transaction") {
                vec![blocks::empty(
                    glyph("Coin", "app.money"),
                    &fill(
                        &words::empty_month(EN),
                        &[("month", &crate::kit::civil::month_name(EN, month))],
                    ),
                    None,
                )]
            } else {
                vec![first_open(b)]
            }
        } else {
            const ACTIVITY_DAY: &str = "section/activity/";
            b.day_clock(|door, room| {
                let Some(wire::room::State::Ready(ready)) = &mut room.state else {
                    return;
                };
                let today = door.today();
                for block in &mut ready.blocks {
                    if let Some(wire::room_block::Kind::Section(section)) = &mut block.kind
                        && let Some(day) = section.selector_id.strip_prefix(ACTIVITY_DAY)
                    {
                        section.heading = crate::kit::civil::heading(EN, day, &today);
                    }
                }
            });
            let today = b.door.today();
            let mut days: Vec<(String, Vec<&reads::TxnSummary>)> = Vec::new();
            for txn in &filtered {
                match days.last_mut() {
                    Some((day, list)) if *day == txn.posted_on => list.push(txn),
                    _ => days.push((txn.posted_on.clone(), vec![txn])),
                }
            }
            let order = currencies(b).unwrap_or_default();
            let last = days.len().saturating_sub(1);
            let mut sections = Vec::with_capacity(days.len());
            for (index, (day, txns)) in days.into_iter().enumerate() {
                let rows: Vec<wire::RoomBlock> = txns
                    .iter()
                    .map(|txn| activity_row(&mut b.sel, b.ui, txn, selecting))
                    .collect();
                let complete = index < last || answer.next.is_none();
                let mut sums: BTreeMap<String, i64> = BTreeMap::new();
                for txn in txns.iter().filter(|txn| complete && !txn.transfer) {
                    *sums.entry(txn.currency.clone()).or_default() += txn.amount_minor;
                }
                let total = if sums.is_empty() {
                    String::new()
                } else {
                    by_use(sums, &order)
                        .iter()
                        .map(|(currency, minor)| fmt_minor_signed(*minor, currency))
                        .collect::<Vec<_>>()
                        .join(" · ")
                };
                let id = format!("{ACTIVITY_DAY}{day}");
                let mut section = blocks::section(
                    &mut b.sel,
                    &id,
                    &crate::kit::civil::heading(EN, &day, &today),
                )
                .style(wire::RoomSectionStyle::Day)
                .count_label(&total)
                .blocks(rows);
                if index == last && answer.next.is_some() {
                    section = section.next_page(&mut b.sel, &format!("{id}/next"));
                }
                sections.push(section.into_block());
            }
            sections
        };

        let has_filters = self.account_filter.is_some()
            || self.category_filter.is_some()
            || uncategorized_only
            || pending_only
            || transfers_only;
        let mut blocks_out = blocks_out;
        if !selecting && (!filtered.is_empty() || first::holds(b, "transaction")) {
            let mut head = vec![month_choice(b.door, &mut b.sel, (year, month))];
            if !has_filters {
                let pending = filtered.iter().any(|txn| txn.status == "pending");
                head.extend(month_overview(
                    b,
                    (year, month),
                    &from_day,
                    &to_day,
                    pending,
                ));
            }
            blocks_out.splice(0..0, head);
        }
        frame.ready(blocks_out).build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = handle_band_nav(tag) {
            return outcome;
        }
        if tag == "month"
            && let Input::Option(value) = input
            && let Some((y, m)) = value.split_once('-')
            && let (Ok(y), Ok(m)) = (y.parse::<i32>(), m.parse::<u32>())
        {
            self.year_month = Some((y, m));
            self.loaded = 0;
            return Outcome::default();
        }
        if tag == "filters:clear" {
            e.ui.clear_filters();
        }
        if tag == "scope:clear" || tag == "filters:clear" {
            self.account_filter = None;
            self.category_filter = None;
            return Outcome::default();
        }
        if tag == "filter:account:all" {
            self.account_filter = None;
            return Outcome::default();
        }
        if let Some(id) = tag.strip_prefix("filter:account:") {
            self.account_filter = Some(id.to_owned());
            return Outcome::default();
        }
        if tag == "filter:category:all" {
            self.category_filter = None;
            return Outcome::default();
        }
        if let Some(id) = tag.strip_prefix("filter:category:") {
            self.category_filter = Some(id.to_owned());
            return Outcome::default();
        }
        if tag == "bulk:categorize" {
            let ids: Vec<&str> = e.ui.picked().collect();
            if ids.is_empty() {
                return Outcome::default();
            }
            self.categorizing = Some(e.door.undo_generation());
            return Outcome::push(&format!("{CATEGORIZE}{}", ids.join(",")));
        }
        if tag == "bulk:trash" {
            let ids: Vec<String> = e.ui.picked().map(str::to_owned).collect();
            if ids.is_empty() {
                return Outcome::default();
            }
            return match e.door.act(&Act::new("entity.trash", json!({ "ids": ids }))) {
                Ok(done) => {
                    e.ui.select_mode(false);
                    Outcome::done(&done.sentence, done.undo)
                }
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        if tag.starts_with("next:") {
            self.loaded = self.page_size().saturating_add(50);
        }
        Outcome::default()
    }
}

#[derive(Default)]
struct SpendingRoom {
    year_month: Option<(i32, u32)>,
    account_filter: Option<String>,
}

impl SpendingRoom {
    fn ym(&mut self, door: &dyn Door) -> (i32, u32) {
        *self.year_month.get_or_insert_with(|| current_ym(door))
    }
}

/// How many categories a currency card names before the rest fold into "Other categories".
const SPENDING_NAMED: usize = 3;

/// The bar's segments by place: the board's petrol, blue and mustard, then grey for the rest.
const SPENDING_HUES: [&str; SPENDING_NAMED] = ["petrol", "blue", "mustard"];

impl RoomScreen for SpendingRoom {
    fn key(&self) -> String {
        SPENDING.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if let Some(found) = search_results(b, SPENDING) {
            return found;
        }
        let (year, month) = self.ym(b.door);
        let (from_day, to_day) = month_bounds(year, month);
        let failed = |b: &mut Build<'_>, reason: &str| {
            room(wire::RoomKind::AppPlace, SPENDING)
                .title(&words::spending_title(EN))
                .band(money_band(&mut b.sel, SPENDING))
                .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
                .failed(&mut b.sel, reason, &shared::kit_retry(EN))
                .build()
        };
        let order = match currencies(b) {
            Ok(order) => order,
            Err(refused) => return failed(b, &refused.0),
        };
        let categories = match read_all_app_pages(b, &reads::CATEGORIES) {
            Ok(rows) => rows,
            Err(refused) => return failed(b, &refused.0),
        };
        let accounts = match read_all_app_pages(b, &reads::ACCOUNTS) {
            Ok(rows) => rows,
            Err(refused) => return failed(b, &refused.0),
        };
        let account = self.account_filter.clone().unwrap_or_default();
        let budgets = match read_all_pages(
            b,
            &reads::BUDGETS_FOR_MONTH,
            Args::new().text("month", ym_string(year, month)),
        ) {
            Ok(rows) => rows,
            Err(refused) => return failed(b, &refused.0),
        };

        #[derive(Default)]
        struct CurrencySpend {
            spent: i64,
            budget: i64,
            used: i64,
            categories: Vec<(String, String, i64)>,
            uncategorized: i64,
        }
        let mut groups: BTreeMap<String, CurrencySpend> = BTreeMap::new();
        for budget in budgets.iter().filter(|_| account.is_empty()) {
            let group = groups.entry(budget.currency.clone()).or_default();
            let Some(total) = group.budget.checked_add(budget.amount_minor) else {
                return failed(b, &shared::read_failed(EN));
            };
            group.budget = total;
        }
        let window = Args::new()
            .text("account", &account)
            .text("from_day", &from_day)
            .text("to_day", &to_day);
        let mut totals = match category_totals(b, &window) {
            Ok(totals) => totals,
            Err(refused) => return failed(b, &refused.0),
        };
        if account.is_empty() {
            match spent_in_budgets(&budgets, &totals) {
                Ok(used) => {
                    for (code, spent) in used {
                        groups.entry(code).or_default().used = spent;
                    }
                }
                Err(refused) => return failed(b, &refused.0),
            }
        }
        for cat in &categories {
            for (code, amount) in totals.remove(&cat.id).unwrap_or_default() {
                let spent = amount.saturating_neg().max(0);
                if spent == 0 {
                    continue;
                }
                let group = groups.entry(code).or_default();
                let Some(total) = group.spent.checked_add(spent) else {
                    return failed(b, &shared::read_failed(EN));
                };
                group.spent = total;
                group
                    .categories
                    .push((cat.id.clone(), cat.title.clone(), spent));
            }
        }
        let uncategorized = match read_all_currency_pages(b, &reads::SPENDING_UNCATEGORIZED, window)
        {
            Ok(rows) => rows,
            Err(refused) => return failed(b, &refused.0),
        };
        for row in uncategorized {
            let spent = row.total_minor.checked_neg().map_or(i64::MAX, |v| v.max(0));
            let group = groups.entry(row.currency).or_default();
            let (Some(total), Some(none)) = (
                group.spent.checked_add(spent),
                group.uncategorized.checked_add(spent),
            ) else {
                return failed(b, &shared::read_failed(EN));
            };
            group.spent = total;
            group.uncategorized = none;
        }

        let mut blocks_out = vec![month_choice(b.door, &mut b.sel, (year, month))];
        for (code, mut group) in by_use(groups, &order) {
            let mut figure = wire::RoomFigure {
                value: fmt_minor(group.spent, &code),
                ..Default::default()
            };
            if group.budget > 0 {
                figure.caption = planned_words(group.budget, group.used, &code);
            }
            group
                .categories
                .sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(&b.1)));
            let fold = group.categories.len() > SPENDING_NAMED + 1;
            let named = if fold {
                SPENDING_NAMED
            } else {
                group.categories.len()
            };
            let share = |amount: i64, hue: &str| wire::RoomShare {
                share_bp: u32::try_from(amount.saturating_mul(10_000) / group.spent.max(1))
                    .unwrap_or(10_000),
                hue_key: hue.to_owned(),
            };
            let mut segments: Vec<wire::RoomShare> = group.categories[..named]
                .iter()
                .enumerate()
                .map(|(place, (_, _, spent))| {
                    share(*spent, SPENDING_HUES[place % SPENDING_HUES.len()])
                })
                .collect();
            if fold {
                let rest = group.categories[named..]
                    .iter()
                    .fold(0_i64, |sum, (_, _, spent)| sum.saturating_add(*spent));
                segments.push(share(rest, "graphite"));
            }
            if group.uncategorized > 0 {
                segments.push(share(group.uncategorized, ""));
            }
            figure.segments = segments;
            let mut rows = vec![blocks::figure_block(figure)];
            for (id, title, spent) in &group.categories[..named] {
                let row_id = format!("spending/{code}/{id}");
                let row = blocks::row(
                    &mut b.sel,
                    &row_id,
                    title,
                    Handler::Open(format!("{BUDGET}/{id}/{}/{code}", ym_string(year, month))),
                );
                rows.push(
                    row.amount(&fmt_minor(*spent, &code), wire::RoomTone::Neutral)
                        .into_block(),
                );
            }
            if fold {
                let rest = group.categories[named..]
                    .iter()
                    .fold(0_i64, |sum, (_, _, spent)| sum.saturating_add(*spent));
                rows.push(
                    blocks::still_row(
                        &mut b.sel,
                        &format!("spending/{code}/other"),
                        &words::spending_other_categories(EN),
                    )
                    .amount(&fmt_minor(rest, &code), wire::RoomTone::Neutral)
                    .into_block(),
                );
            }
            if group.uncategorized > 0 {
                rows.push(
                    blocks::still_row(
                        &mut b.sel,
                        &format!("spending/{code}/uncategorized"),
                        &words::no_category_chip(EN),
                    )
                    .amount(
                        &fmt_minor(group.uncategorized, &code),
                        wire::RoomTone::Neutral,
                    )
                    .into_block(),
                );
            }
            blocks_out.push(
                blocks::section(&mut b.sel, &format!("section/currency/{code}"), &code)
                    .style(wire::RoomSectionStyle::Card)
                    .blocks(rows)
                    .into_block(),
            );
        }

        if first::holds(b, "transaction") {
            let row = blocks::row(
                &mut b.sel,
                "spending/report",
                &words::report_title(EN),
                Handler::Open(report::REPORT.to_owned()),
            )
            .meta(&words::report_row(EN))
            .chevron()
            .into_block();
            blocks_out.push(
                blocks::section(&mut b.sel, "section/report", "")
                    .block(row)
                    .into_block(),
            );
        }
        by_account_page(
            b,
            SPENDING,
            &words::spending_title(EN),
            &accounts,
            &account,
            blocks_out,
        )
    }

    fn on(&mut self, _e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = handle_band_nav(tag) {
            return outcome;
        }
        if let Some(id) = tag.strip_prefix("filter:account:") {
            self.account_filter = (id != "all").then(|| id.to_owned());
        }
        if tag == "month"
            && let Input::Option(value) = input
            && let Some((y, m)) = value.split_once('-')
            && let (Ok(y), Ok(m)) = (y.parse::<i32>(), m.parse::<u32>())
        {
            self.year_month = Some((y, m));
        }
        Outcome::default()
    }
}

fn by_account_page(
    b: &mut Build<'_>,
    key: &str,
    title: &str,
    accounts: &[reads::AccountSummary],
    account: &str,
    content: Vec<wire::RoomBlock>,
) -> wire::Room {
    let content = if first::holds(b, "transaction") {
        content
    } else {
        vec![first_open(b)]
    };
    let mut items = vec![blocks::menu_item(
        &mut b.sel,
        "filter/account/all",
        &words::filter_all_accounts(EN),
        Handler::Tag("filter:account:all".to_owned()),
    )];
    items[0].checked = account.is_empty();
    for acc in accounts {
        let mut item = blocks::menu_item(
            &mut b.sel,
            &format!("filter/account/{}", acc.id),
            &acc.title,
            Handler::Tag(format!("filter:account:{}", acc.id)),
        );
        item.checked = acc.id == account;
        items.push(item);
    }
    let menu = blocks::menu(
        &format!("{key}/filter"),
        vec![blocks::menu_section(
            &words::filter_section_account(EN),
            items,
        )],
        &mut b.sel,
    );
    let (menu, filters) = super::frame::split_filters(menu, usize::MAX);
    let mut frame = room(wire::RoomKind::AppPlace, key)
        .title(title)
        .filter(&mut b.sel, menu, filters, b.ui)
        .key(
            &mut b.sel,
            "key/add",
            wire::RoomKeyRole::Add,
            "Plus",
            &words::new_txn_title(EN),
            Handler::Open(NEW_TXN.to_owned()),
        )
        .band(money_band(&mut b.sel, key))
        .search(&mut b.sel, b.ui, &words::search_placeholder(EN));
    if let Some(chosen) = accounts.iter().find(|acc| acc.id == account) {
        frame = frame.scope(
            &mut b.sel,
            &chosen.title,
            Handler::Tag("filter:account:all".to_owned()),
        );
    }
    frame.ready(content).build()
}

type MonthFlows = BTreeMap<String, BTreeMap<i32, reads::CashflowTotal>>;

fn cashflow_months(
    b: &mut Build<'_>,
    account: &str,
    months: &[(i32, String, String)],
) -> Result<MonthFlows, super::door::Refused> {
    let mut by_currency = MonthFlows::new();
    for (index, from_day, to_day) in months {
        if account.is_empty() {
            let rows = read_all_currency_pages(
                b,
                &reads::CASHFLOW_WINDOW,
                Args::new()
                    .text("from_day", from_day)
                    .text("to_day", to_day),
            )?;
            for row in rows {
                by_currency
                    .entry(row.currency.clone())
                    .or_default()
                    .insert(*index, row);
            }
            continue;
        }
        let lines = read_all_pages(
            b,
            &reads::ACCOUNT_ACTIVITY_FILTERED,
            Args::new()
                .day("from_day", from_day)
                .day("to_day", to_day)
                .text("account_id", account)
                .text("category_id", "")
                .int("pending_only", 0)
                .int("uncategorized_only", 0)
                .int("transfers_only", 0)
                .text("title", ""),
        )?;
        for line in lines
            .into_iter()
            .filter(|line| line.status == "posted" && !line.transfer)
        {
            let flow = by_currency
                .entry(line.currency.clone())
                .or_default()
                .entry(*index)
                .or_insert_with(|| reads::CashflowTotal {
                    currency: line.currency.clone(),
                    inflow_minor: 0,
                    outflow_minor: 0,
                    line_count: 0,
                });
            flow.line_count = flow.line_count.saturating_add(1);
            if line.amount_minor > 0 {
                flow.inflow_minor = flow.inflow_minor.saturating_add(line.amount_minor);
            } else {
                flow.outflow_minor = flow.outflow_minor.saturating_sub(line.amount_minor);
            }
        }
    }
    Ok(by_currency)
}

#[derive(Default)]
struct BudgetSheet {
    adding: bool,
    category_id: String,
    ym: Option<(i32, u32)>,
    currency: String,
    edit: AmountEdit,
    amount: Option<i64>,
    typed: bool,
    carry: Option<bool>,
    average: i64,
    category: String,
}

impl BudgetSheet {
    fn new() -> Self {
        Self {
            adding: true,
            ..Self::default()
        }
    }

    fn of(category_id: &str, ym: (i32, u32), currency: &str) -> Self {
        Self {
            category_id: category_id.to_owned(),
            ym: Some(ym),
            currency: currency.to_owned(),
            ..Self::default()
        }
    }

    fn title(&self) -> String {
        if self.adding || self.category.is_empty() {
            words::budget_new(EN)
        } else {
            fill(&words::budget_title(EN), &[("category", &self.category)])
        }
    }

    fn failed(&self, b: &mut Build<'_>, reason: &str) -> wire::Room {
        room(wire::RoomKind::Sheet, &self.key())
            .title(&self.title())
            .failed(&mut b.sel, reason, &shared::kit_retry(EN))
            .build()
    }

    fn month_of(
        b: &mut Build<'_>,
        category_id: &str,
        currency: &str,
        (year, month): (i32, u32),
    ) -> Result<BudgetMonth, super::door::Refused> {
        let (from_day, to_day) = month_bounds(year, month);
        let spent = read_all_currency_pages(
            b,
            &reads::MONTHLY_CATEGORY,
            Args::new()
                .text("account", "")
                .text("category", category_id)
                .text("from_day", &from_day)
                .text("to_day", &to_day),
        )?
        .into_iter()
        .filter(|row| row.currency == currency)
        .fold(0_i64, |sum, row| {
            sum.saturating_add(row.total_minor.saturating_neg().max(0))
        });
        let budget = b
            .run(
                &reads::BUDGET_STATE,
                &Args::new()
                    .text("category", category_id)
                    .text("month", ym_string(year, month))
                    .text("currency", currency),
            )?
            .rows
            .into_iter()
            .next()
            .map(|row| (row.amount_minor, row.carry));
        Ok(BudgetMonth { budget, spent })
    }

    fn currency_field(&self, sel: &mut Sel, order: &[String]) -> Option<wire::RoomField> {
        (self.adding && order.len() > 1).then(|| {
            form::choice(
                sel,
                "currency",
                &words::field_currency(EN),
                wire::RoomChoiceStyle::Menu,
                order
                    .iter()
                    .map(|code| blocks::option(code, &currency_label(code), *code == self.currency))
                    .collect(),
            )
            .build()
        })
    }
}

impl RoomScreen for BudgetSheet {
    fn key(&self) -> String {
        match self.ym {
            Some((year, month)) if !self.adding => format!(
                "{BUDGET}/{}/{}/{}",
                self.category_id,
                ym_string(year, month),
                self.currency
            ),
            _ => NEW_BUDGET.to_owned(),
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let ym = *self.ym.get_or_insert_with(|| current_ym(b.door));
        let read = currencies(b).and_then(|order| {
            read_all_app_pages(b, &reads::CATEGORIES).map(|categories| (order, categories))
        });
        let (order, categories) = match read {
            Ok(both) => both,
            Err(refused) => return self.failed(b, &refused.0),
        };
        if self.currency.is_empty() {
            self.currency.clone_from(&order[0]);
        }
        let currency = self.currency.clone();
        let mut fields = Vec::new();
        if self.adding {
            fields.push(
                category_field(
                    &mut b.sel,
                    "category",
                    &categories,
                    &self.category_id,
                    &words::choose_category(EN),
                )
                .build(),
            );
            fields.extend(self.currency_field(&mut b.sel, &order));
        }
        if self.category_id.is_empty() {
            let amount = self.amount.unwrap_or_default();
            fields.push(
                self.edit
                    .field(
                        &mut b.sel,
                        "amount",
                        &words::budget_each_month(EN),
                        amount,
                        &currency,
                        &fmt_minor(amount, &currency),
                    )
                    .build(),
            );
            let save = self.save_key(&mut b.sel, false, self.typed);
            return room(wire::RoomKind::Sheet, &self.key())
                .title(&self.title())
                .ready(vec![form::form(fields, Vec::new(), save)])
                .build();
        }
        let Some(category) = categories.iter().find(|row| row.id == self.category_id) else {
            return self.failed(b, &shared::read_failed(EN));
        };
        self.category.clone_from(&category.title);
        let mut history = Vec::new();
        for back in (1..=BUDGET_HISTORY).rev() {
            match Self::month_of(b, &self.category_id, &currency, shift_ym(ym.0, ym.1, -back)) {
                Ok(month) => history.push(month),
                Err(refused) => return self.failed(b, &refused.0),
            }
        }
        let this = match Self::month_of(b, &self.category_id, &currency, ym) {
            Ok(month) => month,
            Err(refused) => return self.failed(b, &refused.0),
        };
        let unit = 10_i64.pow(u32::from(fmt_money::minor_units(&currency)));
        let total = history
            .iter()
            .fold(0_i64, |sum, month| sum.saturating_add(month.spent));
        self.average = (total / i64::from(BUDGET_HISTORY)).saturating_add(unit / 2) / unit * unit;
        let prefill = this.budget.unwrap_or((self.average, false));
        let amount = *self.amount.get_or_insert(prefill.0);
        let carry = *self.carry.get_or_insert(prefill.1);
        let carried_in = carried_into(&history);
        let left = amount
            .saturating_add(carried_in)
            .saturating_sub(this.spent)
            .max(0);
        let next = if carry {
            amount.saturating_add(left)
        } else {
            amount
        };
        let (next_y, next_m) = shift_ym(ym.0, ym.1, 1);

        let mut lines: Vec<wire::RoomBlock> = [
            (
                "budget/average-line",
                words::budget_average(EN),
                self.average,
            ),
            ("budget/spent", words::budget_spent(EN), this.spent),
            ("budget/carried", words::budget_carried(EN), carried_in),
        ]
        .into_iter()
        .map(|(id, label, amount)| {
            blocks::still_row(&mut b.sel, id, &label)
                .amount(&fmt_minor(amount, &currency), wire::RoomTone::Neutral)
                .into_block()
        })
        .collect();
        fields.push(
            self.edit
                .field(
                    &mut b.sel,
                    "amount",
                    &words::budget_each_month(EN),
                    amount,
                    &currency,
                    &fmt_minor(amount, &currency),
                )
                .accessory(blocks::action(
                    &mut b.sel,
                    "budget/average",
                    &words::budget_use_average(EN),
                    "",
                    Handler::Tag("budget:average".to_owned()),
                ))
                .build(),
        );
        fields.push(
            form::toggle(&mut b.sel, "carry", &words::budget_carry(EN), carry)
                .hint(&words::budget_carry_hint(EN))
                .build(),
        );
        let save = self.save_key(
            &mut b.sel,
            self.edit.valid() && amount > 0 && this.budget != Some((amount, carry)),
            self.typed && (amount, carry) != prefill,
        );
        lines.push(
            blocks::still_row(&mut b.sel, "budget/next", &month_title(next_y, next_m))
                .meta(&if carry {
                    words::budget_next_carries(EN)
                } else {
                    words::budget_next_plain(EN)
                })
                .amount(&fmt_minor(next, &currency), wire::RoomTone::Neutral)
                .into_block(),
        );
        let mut content = vec![
            form::ready_to_type(form::form(fields, Vec::new(), save), this.budget.is_none()),
            blocks::section(&mut b.sel, "section/month", &month_title(ym.0, ym.1))
                .blocks(lines)
                .into_block(),
        ];
        if this.budget.is_some() {
            let mut remove = blocks::destructive(
                &mut b.sel,
                "budget/remove",
                &words::budget_remove(EN),
                "",
                Handler::Tag("budget:remove".to_owned()),
            );
            remove.link = true;
            content.push(blocks::action_stack(vec![remove]));
        }
        room(wire::RoomKind::Sheet, &self.key())
            .title(&self.title())
            .ready(content)
            .build()
    }

    fn on_answer(&mut self, _: &dyn Door, answer: &str) {
        if answer.is_empty() || answer == self.category_id {
            return;
        }
        self.category_id = answer.to_owned();
        if !self.typed {
            self.edit = AmountEdit::Valid;
            self.amount = None;
            self.carry = None;
        }
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        let ym = *self.ym.get_or_insert_with(|| current_ym(e.door));
        let (amount, sentence) = match tag {
            "category" => return Outcome::push(&pick_route(&self.category_id, false)),
            "currency" => {
                if let Input::Option(code) = input {
                    self.currency.clone_from(code);
                    if !self.typed {
                        self.amount = None;
                        self.carry = None;
                    }
                }
                return Outcome::default();
            }
            "amount" => {
                if let Some(minor) = self.edit.read(input, &self.currency) {
                    self.amount = Some(minor.max(0));
                }
                self.typed = true;
                return Outcome::default();
            }
            "carry" => {
                if let Input::Flag(on) = input {
                    self.carry = Some(*on);
                    self.typed = true;
                }
                return Outcome::default();
            }
            "budget:average" => {
                self.edit = AmountEdit::Valid;
                self.amount = Some(self.average);
                self.typed = true;
                return Outcome::default();
            }
            "cancel" => return Outcome::pop(),
            "budget:save" if self.edit.valid() && !self.category_id.is_empty() => (
                json!(money_input::decimal(
                    self.amount.unwrap_or(0),
                    &self.currency
                )),
                words::budget_saved(EN),
            ),
            "budget:remove" => (Value::Null, words::budget_removed(EN)),
            _ => return Outcome::default(),
        };
        let mut input = json!({
            "month": ym_string(ym.0, ym.1),
            "category_id": self.category_id,
            "currency": self.currency,
            "amount": amount,
        });
        if !amount.is_null()
            && let Some(map) = input.as_object_mut()
        {
            map.insert("carry".to_owned(), json!(self.carry.unwrap_or(false)));
        }
        match e.door.act(&Act::new("budget.set", input)) {
            Ok(done) => Outcome {
                nav: super::screen::Nav::Pop,
                ..Outcome::done(&fill(&sentence, &[("category", &self.category)]), done.undo)
            },
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

impl BudgetSheet {
    fn save_key(&self, sel: &mut Sel, enabled: bool, dirty: bool) -> Save {
        Save::Explicit(form::done(
            sel,
            Explicit {
                save_label: &shared::kit_save(EN),
                save: Handler::Tag("budget:save".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Tag("cancel".to_owned()),
                save_enabled: enabled,
                dirty,
                drafted: false,
            },
        ))
    }
}

#[cfg(test)]
mod budget_tests {
    use super::Input;
    use super::{BudgetMonth, carried_into, entered_minor};

    #[test]
    fn money_fields_clear_to_zero_and_refuse_malformed_amounts() {
        for (text, expected) in [
            ("", Some(0)),
            ("-", Some(0)),
            ("  -  ", Some(0)),
            ("-5", Some(-500)),
            ("- 5", None),
            ("1 234.56", None),
            ("1\u{a0}234.56", None),
            ("5.", None),
            ("12.3.4", None),
            ("1,234,56", None),
            ("1,23,456.78", Some(12_345_678)),
            ("1,234.50", Some(123_450)),
        ] {
            assert_eq!(
                entered_minor(&Input::Text(text.to_owned()), "INR"),
                expected,
                "{text:?}"
            );
        }
    }

    #[test]
    fn opening_fields_keep_the_account_currency_and_owed_direction() {
        use super::{AccountForm, AccountType, TypedMoney, json};

        let mut form = AccountForm {
            default_currency: "KWD".to_owned(),
            opening: TypedMoney::typed("-12.345"),
            ..AccountForm::default()
        };
        form.fields.reset("opening_on", "2026-11-01");
        assert_eq!(
            form.opening_fields("bank"),
            json!({"id":"bank", "opening":"-12.345", "opening_on":"2026-11-01"})
        );
        form.fields.reset("currency", "JPY");
        form.account_type = AccountType::CreditCard.as_str().to_owned();
        form.opening = TypedMoney::typed("12345");
        assert_eq!(
            form.opening_fields("card"),
            json!({"id":"card", "opening":"12345", "opening_on":"2026-11-01", "opening_owed":true})
        );
    }

    #[test]
    fn carried_money_is_what_each_carrying_month_left() {
        let month = |budget, spent| BudgetMonth { budget, spent };
        assert_eq!(carried_into(&[]), 0);
        assert_eq!(carried_into(&[month(Some((10_000, true)), 7_000)]), 3_000);
        assert_eq!(
            carried_into(&[
                month(Some((10_000, true)), 7_000),
                month(Some((5_000, true)), 6_000)
            ]),
            2_000,
            "a carrying month passes on what it was handed too"
        );
        assert_eq!(
            carried_into(&[
                month(Some((10_000, true)), 7_000),
                month(Some((5_000, false)), 0)
            ]),
            0,
            "a month that does not carry stops the chain"
        );
        assert_eq!(
            carried_into(&[month(Some((1_000, true)), 9_000)]),
            0,
            "never negative"
        );
        assert_eq!(carried_into(&[month(None, 0)]), 0);
    }
}

#[derive(Default)]
struct CashflowRoom {
    readout_point_id: String,
    year_month: Option<(i32, u32)>,
    account_filter: Option<String>,
}

impl RoomScreen for CashflowRoom {
    fn key(&self) -> String {
        CASHFLOW.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if let Some(found) = search_results(b, CASHFLOW) {
            return found;
        }
        let (end_y, end_m) = *self.year_month.get_or_insert_with(|| current_ym(b.door));
        let account = self.account_filter.clone().unwrap_or_default();
        let failed = |b: &mut Build<'_>, reason: &str| {
            room(wire::RoomKind::AppPlace, CASHFLOW)
                .title(&words::cashflow_title(EN))
                .band(money_band(&mut b.sel, CASHFLOW))
                .search(&mut b.sel, b.ui, &words::search_placeholder(EN))
                .failed(&mut b.sel, reason, &shared::kit_retry(EN))
                .build()
        };
        let order = match currencies(b) {
            Ok(order) => order,
            Err(refused) => return failed(b, &refused.0),
        };
        let accounts = match read_all_app_pages(b, &reads::ACCOUNTS) {
            Ok(rows) => rows,
            Err(refused) => return failed(b, &refused.0),
        };
        let mut months = Vec::new();
        let mut windows = Vec::new();
        for offset in -5..=0 {
            let (y, m) = shift_ym(end_y, end_m, offset);
            let (from_day, to_day) = month_bounds(y, m);
            let index = offset + 5;
            windows.push((index, from_day, to_day));
            months.push((
                index,
                short_month_label(y, m),
                ym_string(y, m),
                crate::kit::civil::month_short(EN, m),
            ));
        }
        let by_currency = match cashflow_months(b, &account, &windows) {
            Ok(flows) => flows,
            Err(refused) => return failed(b, &refused.0),
        };
        let mut blocks_out = vec![month_choice(b.door, &mut b.sel, (end_y, end_m))];
        for (currency, flows) in by_use(by_currency, &order) {
            let first = flows
                .iter()
                .find(|(_, flow)| flow.inflow_minor != 0 || flow.outflow_minor != 0)
                .map_or(0, |(index, _)| *index);
            let months = || months.iter().filter(move |(index, ..)| *index >= first);
            let mut inflow_points = Vec::new();
            let mut outflow_points = Vec::new();
            let mut any = false;
            let mut latest = (0_i64, 0_i64);
            for (index, label, key, _) in months() {
                let (inflow, outflow) = flows
                    .get(index)
                    .map_or((0, 0), |cf| (cf.inflow_minor, cf.outflow_minor));
                any |= inflow != 0 || outflow != 0;
                latest = (inflow, outflow);
                let x = f64::from(*index);
                for (points, id, value, word) in [
                    (&mut inflow_points, "in", inflow, words::overview_in(EN)),
                    (&mut outflow_points, "out", outflow, words::overview_out(EN)),
                ] {
                    let shown = fmt_minor(value, &currency);
                    points.push(wire::RoomChartPoint {
                        id: format!("{id}:{key}"),
                        x,
                        y: value as f64,
                        y_low: 0.0,
                        y_high: 0.0,
                        x_label: label.clone(),
                        y_label: format!("{word} · {shown}"),
                        a11y_label: format!("{label} {word}: {shown}"),
                        running: false,
                    });
                }
            }
            let (inflow, outflow) = latest;
            let Some(net) = inflow.checked_sub(outflow) else {
                return failed(b, &shared::read_failed(EN));
            };
            let chart_sel = blocks::canvas(
                &mut b.sel,
                &format!("chart/cashflow/{currency}"),
                &format!("chart:cashflow:{currency}"),
            );
            let series = if any {
                vec![
                    wire::RoomChartSeries {
                        id: format!("inflow:{currency}"),
                        label: words::overview_in(EN),
                        hue_key: "petrol".to_owned(),
                        mark: wire::RoomChartMark::Bar as i32,
                        stack: String::new(),
                        points: inflow_points,
                    },
                    wire::RoomChartSeries {
                        id: format!("outflow:{currency}"),
                        label: words::overview_out(EN),
                        hue_key: "red".to_owned(),
                        mark: wire::RoomChartMark::Bar as i32,
                        stack: String::new(),
                        points: outflow_points,
                    },
                ]
            } else {
                Vec::new()
            };
            let chart = blocks::chart(wire::RoomChart {
                selector_id: chart_sel,
                summary: words::cashflow_chart_summary(EN, months().count() as u64),
                series,
                x_ticks: months()
                    .map(|(index, _, _, tick)| wire::RoomChartTick {
                        at: f64::from(*index),
                        label: tick.clone(),
                    })
                    .collect(),
                y_ticks: Vec::new(),
                rules: Vec::new(),
                readout_point_id: self
                    .readout_point_id
                    .strip_prefix(&format!("{currency}|"))
                    .unwrap_or_default()
                    .to_owned(),
                empty_sentence: words::cashflow_empty(EN),
                bare: false,
                compact: true,
            });
            let selected_month = self
                .readout_point_id
                .strip_prefix(&format!("{currency}|"))
                .and_then(|point_id| point_id.rsplit_once(':').map(|(_, month)| month));
            let selected = selected_month.and_then(|selected| {
                months()
                    .find(|(_, _, key, _)| key == selected)
                    .map(|(index, _, _, tick)| {
                        let (inflow, outflow) = flows
                            .get(index)
                            .map_or((0, 0), |flow| (flow.inflow_minor, flow.outflow_minor));
                        (tick.clone(), inflow, outflow)
                    })
            });
            let (figure_label, figure_inflow, figure_outflow) = selected
                .unwrap_or_else(|| (crate::kit::civil::month_short(EN, end_m), inflow, outflow));
            let month = blocks::figure_block(wire::RoomFigure {
                label: figure_label,
                columns: flow_columns(figure_inflow, figure_outflow, &currency),
                ..Default::default()
            });
            blocks_out.push(
                blocks::section(
                    &mut b.sel,
                    &format!("section/currency/{currency}"),
                    &currency,
                )
                .count_label(&fill(
                    &words::cashflow_net_caption(EN),
                    &[("amount", &fmt_minor_signed(net, &currency))],
                ))
                .style(wire::RoomSectionStyle::Card)
                .blocks(vec![
                    small_note(&words::cashflow_chart_summary(EN, months().count() as u64)),
                    chart,
                    month,
                ])
                .into_block(),
            );
        }

        by_account_page(
            b,
            CASHFLOW,
            &words::cashflow_title(EN),
            &accounts,
            &account,
            blocks_out,
        )
    }

    fn on(&mut self, _e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = handle_band_nav(tag) {
            return outcome;
        }
        if let Some(id) = tag.strip_prefix("filter:account:") {
            self.account_filter = (id != "all").then(|| id.to_owned());
        }
        if tag == "month"
            && let Input::Option(value) = input
            && let Some((y, m)) = value.split_once('-')
            && let (Ok(y), Ok(m)) = (y.parse::<i32>(), m.parse::<u32>())
        {
            self.year_month = Some((y, m));
            self.readout_point_id.clear();
        }
        if let Some(currency) = tag.strip_prefix("chart:cashflow:")
            && let Input::Canvas(wire::room_canvas_event::Kind::ChartScrub(scrub)) = input
        {
            self.readout_point_id = format!("{currency}|{}", scrub.point_id);
        }
        Outcome::default()
    }
}

/// What the bank wrote for a line: the line's own text, else the title its statement gave.
fn bank_text(source: &reads::TxnSource) -> Option<String> {
    let stated: Value = serde_json::from_str(&source.stated).unwrap_or_default();
    stated
        .pointer("/line/description")
        .and_then(Value::as_str)
        .or(source.stated_title.as_deref())
        .filter(|text| !text.trim().is_empty())
        .map(str::to_owned)
}

struct TxnDetailRoom {
    id: String,
    /// The people "Not them" was tapped for: proposed again only when the page is opened again.
    not_them: BTreeSet<String>,
}

impl RoomScreen for TxnDetailRoom {
    fn key(&self) -> String {
        format!("money/txn/{}", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        macro_rules! required_rows {
            ($read:expr, $args:expr) => {
                match b.all($read, &$args) {
                    Ok(rows) => rows,
                    Err(_) => {
                        return room(wire::RoomKind::PushedPage, &self.key())
                            .title(&words::txn_detail_title(EN))
                            .back(&mut b.sel, &words::title(EN))
                            .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                            .build();
                    }
                }
            };
        }
        let id = Args::new().text("id", &self.id);
        let revision = match b.run(&entity_reads::REVISION_HEAD, &id) {
            Ok(answer) => answer.rows.into_iter().next(),
            Err(_) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::txn_detail_title(EN))
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                    .build();
            }
        };
        let txn = match b.run(&reads::TXN_BY_ID, &id) {
            Ok(ans) => ans.rows.into_iter().next(),
            Err(refused) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::txn_detail_title(EN))
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let Some(txn) = txn else {
            return room(wire::RoomKind::PushedPage, &self.key())
                .title(&words::txn_detail_title(EN))
                .back(&mut b.sel, &words::title(EN))
                .ready(vec![blocks::empty(
                    glyph("Coin", "app.money"),
                    &words::txn_not_found(EN),
                    None,
                )])
                .build();
        };

        let splits = required_rows!(&reads::TXN_SPLITS, Args::new().text("txn", &self.id));
        let sources = required_rows!(&reads::TXN_SOURCES, Args::new().text("txn", &self.id));
        let transfers = required_rows!(&reads::TXN_TRANSFER, Args::new().text("txn", &self.id));
        let attached = required_rows!(&entity_reads::ATTACHMENTS, Args::new().text("id", &self.id));
        let (shown, tone) = flow_look(txn.amount_minor, &txn.currency);
        let amount_str = fmt_minor(txn.amount_minor, &txn.currency);
        let starred = txn.starred_at.is_some();
        let recorded = super::location::recorded(b, &self.id);
        let repeat = required_rows!(&REPEAT_OF_TXN, Args::new().text("txn", &self.id)).pop();
        let sent = transfers.is_empty() || txn.amount_minor < 0;
        let page_menu = txn_menu(&mut b.sel, "menu", &self.id, starred, !transfers.is_empty())
            .location(recorded)
            .trash(item_menu::to_trash(&self.id, true))
            .build();

        let mut direction = vec![if txn.amount_minor > 0 {
            words::money_in(EN)
        } else {
            words::money_out(EN)
        }];
        if txn.status == "pending" {
            direction.push(words::pending_chip(EN));
        }
        let direction = direction.join(" · ");
        let mut chips = Vec::new();
        if splits.is_empty() && transfers.is_empty() {
            chips.push(blocks::chip(
                &words::no_category_chip(EN),
                wire::RoomTone::Warning,
            ));
        }
        if txn.expected {
            chips.push(blocks::chip(
                &words::expected_chip(EN),
                wire::RoomTone::Neutral,
            ));
        }
        let mut blocks_out = vec![blocks::figure_block(wire::RoomFigure {
            value: format!("{shown} {direction}"),
            tone: tone as i32,
            value_parts: vec![
                blocks::figure_part(&shown, false),
                blocks::figure_part(&direction, true),
            ],
            mono: true,
            bare: true,
            chips,
            ..Default::default()
        })];

        let mut facts = vec![
            blocks::fact(
                &words::field_account(EN),
                &txn.account_title,
                wire::RoomFactKind::Text,
            ),
            blocks::fact(
                &words::field_posted(EN),
                &crate::kit::civil::short(EN, &txn.posted_on, &b.door.today()),
                wire::RoomFactKind::Date,
            ),
        ];
        if let Some(bank) = sources.iter().find_map(bank_text) {
            facts.push(blocks::fact(
                &words::field_bank_wrote(EN),
                &bank,
                wire::RoomFactKind::Mono,
            ));
        }
        if let (Some(orig_minor), Some(orig_cur)) =
            (txn.original_amount_minor, txn.original_currency.as_deref())
        {
            facts.push(blocks::fact(
                &words::field_currency(EN),
                &fmt_minor(orig_minor, orig_cur),
                wire::RoomFactKind::Money,
            ));
        }
        if let Some(check) = txn
            .check_number
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            facts.push(blocks::fact(
                &words::field_check_number(EN),
                check,
                wire::RoomFactKind::Mono,
            ));
        }
        if let Some(value_date) = txn
            .value_date
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            facts.push(blocks::fact(
                &words::field_value_date(EN),
                &crate::kit::civil::short(EN, value_date, &b.door.today()),
                wire::RoomFactKind::Date,
            ));
        }
        if let Some(repeat) = &repeat {
            let mut fact = blocks::fact(
                &words::field_repeat(EN),
                &repeat_words(&repeat.term.rrule),
                wire::RoomFactKind::Text,
            );
            fact.open_selector_id = b.sel.on(
                "fact/repeat",
                Handler::Open(format!("money/repeat/{}", repeat.id)),
            );
            facts.push(fact);
        } else if sent && splits.len() < 2 {
            facts.push(wire::RoomFact {
                open_selector_id: b.sel.on(
                    "fact/repeat",
                    Handler::Open(format!("money/txn/{}/repeat", self.id)),
                ),
                ..blocks::fact(
                    &words::field_repeat(EN),
                    &words::repeat_never(EN),
                    wire::RoomFactKind::Text,
                )
            });
        }
        let memo = txn.memo.as_deref().unwrap_or_default();
        if let Some(head) = &revision {
            facts.push(
                super::inline::Edit::new("transaction.edit", &self.id, head.seq)
                    .hint(&words::add_memo(EN))
                    .paragraph(b, "memo", memo, &words::field_memo(EN), MAX_TEXT),
            );
        } else if !memo.is_empty() {
            facts.push(blocks::fact(
                &words::field_memo(EN),
                memo,
                wire::RoomFactKind::Text,
            ));
        }
        blocks_out.push(blocks::inline_facts(facts));
        if txn.expected {
            blocks_out.push(blocks::footnote(&words::expected_fact(EN)));
        }
        if let Ok(block) = super::organize::tag_block(b, std::slice::from_ref(&self.id), false) {
            blocks_out.push(block);
        }
        if splits.len() <= 1 {
            let category = splits.first().map_or_else(
                || words::no_category_chip(EN),
                |split| split.category_title.clone(),
            );
            blocks_out.push(
                blocks::row(
                    &mut b.sel,
                    "category/set",
                    &words::field_category(EN),
                    Handler::Open(format!("money/txn/{}/category", self.id)),
                )
                .trailing(&category, wire::RoomTone::Neutral)
                .chevron()
                .into_block(),
            );
        }
        let stated: Vec<String> = sources
            .iter()
            .filter_map(|src| serde_json::from_str::<Value>(&src.stated).ok())
            .filter_map(|stated| {
                stated
                    .pointer("/line/description")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .collect();
        let mut texts: Vec<&str> = stated.iter().map(String::as_str).collect();
        texts.push(&txn.title);
        blocks_out.extend(super::person_links::with_blocks(
            b,
            &self.id,
            &texts,
            &self.not_them,
        ));

        if splits.len() > 1 {
            let split_rows: Vec<wire::RoomBlock> = splits
                .iter()
                .enumerate()
                .map(|(i, sp)| {
                    let mut row =
                        blocks::still_row(&mut b.sel, &format!("split/{i}"), &sp.category_title)
                            .amount(
                                &fmt_minor(sp.amount_minor, &txn.currency),
                                wire::RoomTone::Neutral,
                            );
                    if let Some(m) = sp.memo.as_deref().filter(|s| !s.is_empty()) {
                        row = row.meta(m);
                    }
                    row.into_block()
                })
                .collect();
            blocks_out.push(
                blocks::section(&mut b.sel, "section/splits", &words::section_splits(EN))
                    .blocks(split_rows)
                    .into_block(),
            );
        }

        if let Some(tr) = transfers.first() {
            let (other_id, other_title, account, other_minor, other_cur, other_day) =
                if tr.a_id == self.id {
                    (
                        &tr.b_id,
                        &tr.b_title,
                        &tr.b_account,
                        tr.b_minor,
                        &tr.b_currency,
                        &tr.b_day,
                    )
                } else {
                    (
                        &tr.a_id,
                        &tr.a_title,
                        &tr.a_account,
                        tr.a_minor,
                        &tr.a_currency,
                        &tr.a_day,
                    )
                };
            let tr_row = blocks::row(
                &mut b.sel,
                &format!("transfer/{other_id}"),
                &payee(other_title),
                Handler::Open(format!("money/txn/{other_id}")),
            )
            .meta(&format!(
                "{account} · {}",
                crate::kit::civil::short(EN, other_day, &b.door.today())
            ))
            .amount(&fmt_minor(other_minor, other_cur), wire::RoomTone::Neutral)
            .into_block();
            blocks_out.push(
                blocks::section(&mut b.sel, "section/transfer", &words::section_transfer(EN))
                    .trailing(blocks::action(
                        &mut b.sel,
                        "transfer/unlink",
                        &words::menu_unlink_transfer(EN),
                        "Link",
                        Handler::Act(Act::new(
                            "transaction.unlink_transfer",
                            json!({ "id": self.id }),
                        )),
                    ))
                    .block(tr_row)
                    .into_block(),
            );
        }

        if let Some(src) = sources.first() {
            let mut says_fields = Vec::new();
            if let Ok(stated_json) = serde_json::from_str::<Value>(&src.stated) {
                if let Some(stated_minor) = stated_json.get("amount_minor").and_then(Value::as_i64)
                    && stated_minor != txn.amount_minor
                {
                    says_fields.push(blocks::says_field(
                        &mut b.sel,
                        "says/amount",
                        &words::field_amount(EN),
                        &fmt_minor(stated_minor, &txn.currency),
                        &amount_str,
                        Handler::Tag(format!("take:amount:{}:{stated_minor}", txn.currency)),
                    ));
                }
                if let Some(stated_day) = stated_json.get("posted_on").and_then(Value::as_str)
                    && stated_day != txn.posted_on
                {
                    says_fields.push(blocks::says_field(
                        &mut b.sel,
                        "says/date",
                        &words::field_date(EN),
                        &crate::kit::civil::short(EN, stated_day, &b.door.today()),
                        &crate::kit::civil::short(EN, &txn.posted_on, &b.door.today()),
                        Handler::Tag(format!("take:date:{stated_day}")),
                    ));
                }
            }
            if !says_fields.is_empty() {
                blocks_out.push(blocks::says(
                    wire::RoomSaysSource::Statement,
                    &words::says_heading(EN),
                    says_fields,
                    &words::says_take(EN),
                ));
            }
        }

        // The typed attachment read combines parent-owned captures with explicit edge links and
        // deduplicates a capture that is also attached by an edge.
        let att_rows: Vec<wire::RoomRow> = attached
            .iter()
            .map(|item| {
                super::attachments::item(
                    &mut b.sel,
                    item,
                    Handler::Open(super::home::route_for_entity(&item.kind, &item.id)),
                    "money",
                )
            })
            .collect();
        let attach_menu = super::attachments::add_menu(b);
        blocks_out.push(blocks::attachments(att_rows, Some(attach_menu)));

        let mut around = None;
        if let Ok(connected) = super::link_picker::connected(b, &self.id) {
            blocks_out.extend(connected.linked);
            around = connected.around;
        }

        let rev_count = revision.map_or(0, |head| head.count);
        if rev_count > 0 {
            let count_u32 = u32::try_from(rev_count).unwrap_or(u32::MAX);
            blocks_out.push(blocks::earlier_versions(
                &mut b.sel,
                count_u32,
                Handler::Open(format!("money/txn/{}/versions", self.id)),
            ));
        }

        if let Some(via) = txn.arrived_via.as_deref() {
            let line = match (via, txn.arrived_label.as_deref()) {
                ("csv", Some(file)) if !file.is_empty() => {
                    fill(&words::origin_csv_file(EN), &[("file", file)])
                }
                ("csv", _) => words::origin_csv(EN),
                _ => words::origin_statement(EN),
            };
            blocks_out.push(blocks::origin(&mut b.sel, &line, None));
        } else if txn.entered == "statement" {
            blocks_out.push(blocks::origin(
                &mut b.sel,
                &words::origin_statement(EN),
                None,
            ));
        }
        blocks_out.extend(around);

        room(wire::RoomKind::PushedPage, &self.key())
            .title(&payee(&txn.title))
            .back(&mut b.sel, &words::title(EN))
            .menu_key(&mut b.sel, "key/menu", &shared::menu_more(EN), page_menu)
            .key(
                &mut b.sel,
                "key/edit",
                wire::RoomKeyRole::Word,
                "",
                &words::menu_edit(EN),
                Handler::Open(format!("money/txn/{}/edit", self.id)),
            )
            .ready(blocks_out)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(outcome) = super::organize::tag_on(e, std::slice::from_ref(&self.id), tag) {
            return outcome;
        }
        if let Some(outcome) = super::person_links::refuse_with(&mut self.not_them, tag) {
            return outcome;
        }
        if let Some(outcome) = super::link_picker::handle(e, tag, &self.id) {
            return outcome;
        }
        if let Some(outcome) = super::attachments::on(e, tag, input, &self.id) {
            return outcome;
        }
        if let Some((currency, amount_str)) = tag
            .strip_prefix("take:amount:")
            .and_then(|tag| tag.split_once(':'))
            && let Ok(minor) = amount_str.parse::<i64>()
        {
            return match e.door.act(&Act::new(
                "transaction.edit",
                json!({
                    "id": self.id,
                    "amount": money_input::magnitude(minor, currency),
                    "flow": money_input::flow(minor),
                }),
            )) {
                Ok(done) => Outcome::done(&words::statement_taken(EN), done.undo),
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        if let Some(day) = tag.strip_prefix("take:date:") {
            return match e.door.act(&Act::new(
                "transaction.edit",
                json!({ "id": self.id, "posted_on": day }),
            )) {
                Ok(done) => Outcome::done(&words::statement_taken(EN), done.undo),
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        Outcome::default()
    }
}

struct TransferSheet {
    id: String,
}

impl TransferSheet {
    fn sides(&self, b: &mut Build<'_>) -> Result<Vec<reads::TransferSide>, super::door::Refused> {
        let own = b
            .run(&reads::TXN_BY_ID, &Args::new().text("id", &self.id))?
            .rows
            .into_iter()
            .next()
            .ok_or_else(|| super::door::Refused(shared::read_failed(EN)))?;
        let mut sides =
            read_all_pages(b, &reads::TRANSFER_SIDES, Args::new().text("txn", &self.id))?;
        let day = |day: &str| crate::kit::civil::epoch_day_of(day).unwrap_or_default();
        let from = day(&own.posted_on);
        sides.sort_by_key(|side| day(&side.posted_on).abs_diff(from));
        Ok(sides)
    }
}

impl RoomScreen for TransferSheet {
    fn key(&self) -> String {
        format!("money/txn/{}/transfer", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let sheet = room(wire::RoomKind::Sheet, &self.key())
            .title(&words::transfer_title(EN))
            .back_from(b, &words::title(EN));
        let sides = match self.sides(b) {
            Ok(sides) => sides,
            Err(refused) => {
                return sheet
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        if sides.is_empty() {
            return sheet
                .ready(vec![blocks::empty(
                    glyph("Link", "app.money"),
                    &words::transfer_none(EN),
                    None,
                )])
                .build();
        }
        let rows: Vec<wire::RoomBlock> = sides
            .iter()
            .map(|side| {
                blocks::row(
                    &mut b.sel,
                    &format!("side/{}", side.id),
                    &payee(&side.title),
                    Handler::Tag(format!("link:{}", side.id)),
                )
                .meta(&format!(
                    "{} · {}",
                    side.account_title,
                    crate::kit::civil::short(EN, &side.posted_on, &b.door.today())
                ))
                .amount(
                    &fmt_minor_signed(side.amount_minor, &side.currency),
                    wire::RoomTone::Neutral,
                )
                .into_block()
            })
            .collect();
        sheet
            .ready(vec![
                blocks::section(&mut b.sel, "section/sides", "")
                    .blocks(rows)
                    .into_block(),
            ])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        let Some(other) = tag.strip_prefix("link:") else {
            return Outcome::default();
        };
        match e.door.act(&Act::new(
            "transaction.link_transfer",
            json!({ "id": self.id, "other_id": other }),
        )) {
            Ok(done) => Outcome {
                nav: super::screen::Nav::Pop,
                ..Outcome::done(&words::transfer_linked(EN), done.undo)
            },
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

fn pick_route(current: &str, none: bool) -> String {
    let mode = if none { "any" } else { "one" };
    format!("{PICK_CATEGORY}{mode}/{current}")
}

fn category_field(
    sel: &mut Sel,
    name: &str,
    categories: &[reads::CategoryRow],
    chosen: &str,
    unset: &str,
) -> form::Field {
    let title = categories
        .iter()
        .find(|category| category.id == chosen)
        .map_or(unset, |category| category.title.as_str());
    form::item_pick(sel, name, &words::field_category(EN), title, "category")
}

/// The categories by group, each with its mark: what every choice of a category lists.
fn category_sections(
    sel: &mut Sel,
    categories: &[reads::CategoryRow],
    current: Option<&str>,
    tap: impl Fn(&reads::CategoryRow) -> Handler,
) -> Vec<wire::RoomBlock> {
    category_groups(categories)
        .into_iter()
        .enumerate()
        .map(|(index, (group, members))| {
            let rows: Vec<wire::RoomBlock> = members
                .into_iter()
                .map(|category| {
                    blocks::row(
                        sel,
                        &format!("pick/{}", category.id),
                        &category.title,
                        tap(category),
                    )
                    .mark(blocks::tinted_glyph_mark(
                        category_icon(&category.id),
                        category_hue(&category.id),
                    ))
                    .selected(current == Some(category.id.as_str()))
                    .into_block()
                })
                .collect();
            blocks::section(sel, &format!("section/group/{index}"), &group_title(group))
                .style(wire::RoomSectionStyle::Eyebrow)
                .blocks(rows)
                .into_block()
        })
        .collect()
}

fn pick_tag(category: &reads::CategoryRow) -> Handler {
    Handler::Tag(format!("pick:{}", category.id))
}

fn no_category_row(sel: &mut Sel, selected: bool) -> wire::RoomBlock {
    let row = blocks::row(
        sel,
        "pick/none",
        &words::no_category_chip(EN),
        Handler::Tag("pick:".to_owned()),
    )
    .selected(selected)
    .into_block();
    blocks::section(sel, "section/none", "")
        .block(row)
        .into_block()
}

/// The category sheet of a form: the choice is the answer the form is given.
struct CategoryPick {
    current: String,
    none: bool,
}

impl RoomScreen for CategoryPick {
    fn key(&self) -> String {
        pick_route(&self.current, self.none)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let read = read_all_app_pages(b, &reads::CATEGORIES);
        let sheet = room(wire::RoomKind::Sheet, &self.key())
            .title(&words::category_sheet_title(EN))
            .back_from(b, &words::title(EN));
        let categories = match read {
            Ok(rows) => rows,
            Err(refused) => {
                return sheet
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let mut content = Vec::new();
        if self.none {
            content.push(no_category_row(&mut b.sel, self.current.is_empty()));
        }
        content.extend(category_sections(
            &mut b.sel,
            &categories,
            Some(&self.current),
            pick_tag,
        ));
        sheet.ready(content).build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        tag.strip_prefix("pick:")
            .map_or_else(Outcome::default, Outcome::answer)
    }
}

struct TxnCategorySheet {
    ids: Vec<String>,
    expected_rev: Option<i64>,
}

impl TxnCategorySheet {
    fn new(ids: Vec<String>) -> Self {
        Self {
            ids,
            expected_rev: None,
        }
    }

    /// Which payment is being filed, or how many.
    fn named(&self, b: &mut Build<'_>) -> wire::RoomBlock {
        let one = match self.ids.as_slice() {
            [id] => b
                .run(&reads::TXN_BY_ID, &Args::new().text("id", id))
                .ok()
                .and_then(|answer| answer.rows.into_iter().next()),
            _ => None,
        };
        let Some(txn) = one else {
            return blocks::quiet(&words::txn_count(EN, self.ids.len() as u64));
        };
        let day = crate::kit::civil::short(EN, &txn.posted_on, &b.door.today());
        let (amount, tone) = flow_look(txn.amount_minor, &txn.currency);
        blocks::still_row(&mut b.sel, "payment", &payee(&txn.title))
            .meta(&format!("{day} · {}", txn.account_title))
            .amount(&amount, tone)
            .into_block()
    }

    /// The payee's other transactions that have no category, offered once one of them is filed.
    fn offer(&self, door: &dyn Door, category: &str, title: &str) -> Option<Offer> {
        let [id] = self.ids.as_slice() else {
            return None;
        };
        let reader = door.reader().ok()?;
        let payee = reader
            .run(&reads::TXN_BY_ID, &Args::new().text("id", id))
            .ok()?
            .rows
            .into_iter()
            .next()?
            .title;
        if payee.trim().is_empty() {
            return None;
        }
        // The first line also consumes an Undo target. Never promise to file
        // all payments if one Undo cannot cover the full set.
        let mut others = Vec::new();
        let mut args = Args::new().text("payee", &payee);
        loop {
            let page = reader.run(&reads::PAYEE_UNFILED, &args).ok()?;
            others.extend(page.rows);
            if others.len() >= centraid_vault::commands::history::RESTORE_MANY_MAX_TARGETS {
                return None;
            }
            let Some(next) = page.next else { break };
            args = args.after(next);
        }
        if others.is_empty() {
            return None;
        }
        // Keep the first payment filed. Only the unfiled peers need a new write.
        Some(Offer {
            label: fill(&words::category_same_for_all(EN), &[("payee", &payee)]),
            acts: others
                .chunks(centraid_vault::commands::txn::CATEGORIZE_MAX)
                .map(|lines| {
                    let ids: Vec<_> = lines.iter().map(|line| &line.id).collect();
                    let expected: BTreeMap<_, _> = lines.iter().map(|line| (&line.id, line.revision)).collect();
                    Act::new(
                        "transaction.categorize",
                        json!({ "ids": ids, "category_id": category, "expected_unfiled": expected }),
                    )
                })
                .collect(),
            done: fill(
                &words::category_same_done(EN),
                &[("payee", &payee), ("category", title)],
            ),
        })
    }
}

impl RoomScreen for TxnCategorySheet {
    fn key(&self) -> String {
        match self.ids.as_slice() {
            [id] => format!("money/txn/{id}/category"),
            ids => format!("{CATEGORIZE}{}", ids.join(",")),
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let read = read_all_app_pages(b, &reads::CATEGORIES).and_then(|categories| {
            let [id] = self.ids.as_slice() else {
                return Ok((categories, None));
            };
            // Read before the splits and keep the first revision across redraws.
            // A later category choice must never flatten splits made elsewhere.
            if self.expected_rev.is_none() {
                let head = b.run(&entity_reads::REVISION_HEAD, &Args::new().text("id", id))?;
                self.expected_rev = Some(
                    head.rows
                        .first()
                        .ok_or_else(|| super::door::Refused(shared::read_failed(EN)))?
                        .seq,
                );
            }
            let parts = b.run(&reads::TXN_SPLITS, &Args::new().text("txn", id))?;
            if parts.rows.len() > 1 {
                // The detail page no longer offers this picker for a split transaction.
                return Err(super::door::Refused(shared::write_refused(EN)));
            }
            Ok((categories, Some(parts.rows)))
        });
        let (categories, splits) = match read {
            Ok(both) => both,
            Err(refused) => {
                return room(wire::RoomKind::Sheet, &self.key())
                    .title(&words::category_sheet_title(EN))
                    .back_from(b, &words::title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let current = match splits.as_deref() {
            Some([one]) => Some(one.category_id.as_str()),
            _ => None,
        };
        let mut blocks_out = vec![
            self.named(b),
            no_category_row(&mut b.sel, splits.as_ref().is_some_and(Vec::is_empty)),
        ];
        blocks_out.extend(category_sections(
            &mut b.sel,
            &categories,
            current,
            pick_tag,
        ));
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::category_sheet_title(EN))
            .back_from(b, &words::title(EN))
            .ready(blocks_out)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        let Some(category) = tag.strip_prefix("pick:") else {
            return Outcome::default();
        };
        let category = (!category.is_empty()).then_some(category);
        let mut input = json!({ "ids": self.ids, "category_id": category });
        if let Some(revision) = self.expected_rev {
            input["expected_rev"] = json!(revision);
        }
        match e.door.act(&Act::new("transaction.categorize", input)) {
            Ok(done) => {
                let title = category.and_then(|id| {
                    let answer = e
                        .door
                        .reader()
                        .ok()?
                        .run(&reads::CATEGORY_BY_ID, &Args::new().text("id", id))
                        .ok()?;
                    answer.rows.into_iter().next().map(|row| row.title)
                });
                let offer = match (category, &title) {
                    (Some(category), Some(title)) if done.undo => {
                        self.offer(e.door, category, title)
                    }
                    _ => None,
                };
                let sentence = match (category, title) {
                    (None, _) => words::category_removed(EN),
                    (Some(_), Some(title)) => {
                        fill(&words::filed_under(EN), &[("category", &title)])
                    }
                    (Some(_), None) => words::category_set(EN),
                };
                Outcome {
                    nav: super::screen::Nav::Pop,
                    offer,
                    ..Outcome::done(&sentence, done.undo)
                }
            }
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

fn known_lines(
    b: &mut Build<'_>,
    account: &str,
    rows: &[ImportRow],
) -> Result<BTreeSet<String>, super::door::Refused> {
    let mut known = BTreeSet::new();
    if account.is_empty() {
        return Ok(known);
    }
    let read = &reads::STATEMENT_KNOWN;
    for batch in rows.chunks(read.decl.bound) {
        let mut args = Args::new().text("account", account);
        // Repeat keys in the final batch. IN ignores duplicates and no placeholder can match another line.
        for (param, row) in read.decl.params[1..].iter().zip(batch.iter().cycle()) {
            args = args.text(param.name, &row.external_id);
        }
        known.extend(b.run(read, &args)?.rows);
    }
    Ok(known)
}

#[derive(Clone, Default)]
struct SplitDraft {
    edit: AmountEdit,
    category_id: String,
    amount_minor: i64,
    raw_amount_minor: Option<i64>,
    memo: String,
}

impl SplitDraft {
    fn magnitude(&self) -> i128 {
        self.raw_amount_minor
            .map_or(i128::from(self.amount_minor), i128::from)
            .abs()
    }

    fn blank(&self) -> bool {
        self.category_id.is_empty() && self.magnitude() == 0
    }

    fn complete(&self) -> bool {
        !self.category_id.is_empty() && self.magnitude() > 0
    }
}

enum TxnPick {
    Account,
    Category,
    Split(usize),
}

struct TxnForm {
    editing_id: Option<String>,
    expected_rev: Option<i64>,
    loaded: bool,
    fields: Fields,
    amount_minor: i64,
    currency: String,
    raw_amount_minor: Option<i64>,
    edit: AmountEdit,
    is_income: bool,
    transfer: Option<transfer::Move>,
    repeating: bool,
    plan: Option<Plan>,
    sheet: Option<RepeatSheet>,
    account_id: String,
    status: String,
    splits: BTreeMap<usize, SplitDraft>,
    next_split: usize,
    splits_edited: bool,
    split_typed: bool,
    category_id: String,
    category_chosen: bool,
    held_category: String,
    part_memo: String,
    picking: Option<TxnPick>,
    more: bool,
    dirty: bool,
    drafted: bool,
    resumed: bool,
    error: Option<String>,
    title_error: Option<String>,
    date_error: Option<String>,
    value_date_error: Option<String>,
}

impl TxnForm {
    fn has_changes(&self) -> bool {
        self.dirty || (self.editing_id.is_none() && (self.is_income || self.transfer.is_some()))
    }

    fn amounts_valid(&self) -> bool {
        self.edit.valid() && self.splits.values().all(|split| split.edit.valid())
    }

    fn left_to_split(&self) -> i128 {
        let amount = self
            .raw_amount_minor
            .map_or(i128::from(self.amount_minor), i128::from)
            .abs();
        amount
            - self
                .splits
                .values()
                .map(SplitDraft::magnitude)
                .sum::<i128>()
    }

    fn parts_match(&self) -> bool {
        self.splits.is_empty()
            || (self.left_to_split() == 0
                && self
                    .splits
                    .values()
                    .all(|split| split.blank() || split.complete()))
    }

    fn parts_note(&self) -> (String, wire::RoomTone) {
        let left = self.left_to_split();
        let amount = fmt_minor(
            i64::try_from(left.abs()).unwrap_or(i64::MAX),
            &self.currency,
        );
        if left < 0 {
            (
                fill(&words::split_too_much(EN), &[("amount", &amount)]),
                wire::RoomTone::Warning,
            )
        } else if left > 0 || self.parts_match() {
            (
                fill(&words::split_left(EN), &[("amount", &amount)]),
                wire::RoomTone::Neutral,
            )
        } else {
            (words::split_incomplete(EN), wire::RoomTone::Neutral)
        }
    }

    fn page_title(&self) -> String {
        if self.editing_id.is_some() {
            words::edit_txn_title(EN)
        } else if self.repeating {
            words::repeat_new(EN)
        } else {
            words::new_txn_title(EN)
        }
    }

    fn new_txn() -> Self {
        Self {
            editing_id: None,
            expected_rev: None,
            loaded: false,
            fields: Fields::default(),
            amount_minor: 0,
            currency: String::new(),
            raw_amount_minor: None,
            edit: AmountEdit::default(),
            is_income: false,
            transfer: None,
            repeating: false,
            plan: None,
            sheet: None,
            account_id: String::new(),
            status: "posted".to_owned(),
            splits: BTreeMap::new(),
            next_split: 0,
            splits_edited: false,
            split_typed: false,
            category_id: String::new(),
            category_chosen: false,
            held_category: String::new(),
            part_memo: String::new(),
            picking: None,
            more: false,
            dirty: false,
            drafted: false,
            resumed: false,
            error: None,
            title_error: None,
            date_error: None,
            value_date_error: None,
        }
    }

    fn edit_txn(id: String) -> Self {
        Self {
            editing_id: Some(id),
            ..Self::new_txn()
        }
    }

    fn persist_draft(&mut self, door: &dyn Door) {
        if self.editing_id.is_some() {
            return;
        }
        let Some(key) = draft_key(door) else {
            return;
        };
        let splits_json: Vec<Value> = self
            .splits
            .values()
            .map(|s| {
                json!({
                    "category_id": s.category_id,
                    "amount_minor": s.amount_minor,
                    "amount_edit": s.edit,
                    "memo": s.memo,
                })
            })
            .collect();
        let mut map = Map::new();
        map.insert("amount_minor".to_owned(), json!(self.amount_minor));
        map.insert("currency".to_owned(), json!(self.currency));
        map.insert("amount_edit".to_owned(), json!(self.edit));
        map.insert("is_income".to_owned(), json!(self.is_income));
        map.insert("transfer".to_owned(), json!(self.transfer));
        map.insert("plan".to_owned(), json!(self.plan));
        map.insert("account_id".to_owned(), json!(self.account_id));
        map.insert("status".to_owned(), json!(self.status));
        map.insert(
            "title".to_owned(),
            json!(self.fields.get_or("title", "").value()),
        );
        map.insert(
            "date".to_owned(),
            json!(self.fields.get_or("date", "").value()),
        );
        map.insert(
            "memo".to_owned(),
            json!(self.fields.get_or("memo", "").value()),
        );
        map.insert(
            "check_number".to_owned(),
            json!(self.fields.get_or("check_number", "").value()),
        );
        map.insert(
            "value_date".to_owned(),
            json!(self.fields.get_or("value_date", "").value()),
        );
        map.insert("splits".to_owned(), Value::Array(splits_json));
        map.insert("split_typed".to_owned(), json!(self.split_typed));
        map.insert("category_id".to_owned(), json!(self.category_id));
        map.insert("category_chosen".to_owned(), json!(self.category_chosen));
        map.insert("route".to_owned(), json!(NEW_TXN));
        let payload = json!({
            "v": 1,
            "kind": "transaction",
            "fields": Value::Object(map),
            "saved_at": door.now_ms(),
        });
        if door.device_put(&key, &payload.to_string()).is_ok() {
            self.drafted = true;
        }
    }

    fn clear_draft(&mut self, door: &dyn Door) {
        if let Some(key) = draft_key(door) {
            let _ = door.device_delete(&key);
        }
        self.drafted = false;
    }

    fn restore_draft(&mut self, door: &dyn Door) -> bool {
        if self.editing_id.is_some() {
            return false;
        }
        let Some(key) = draft_key(door) else {
            return false;
        };
        let Some(text) = door.device_get(&key) else {
            return false;
        };
        let Ok(parsed) = serde_json::from_str::<Value>(&text) else {
            return false;
        };
        let Some(fields) = parsed.get("fields").and_then(Value::as_object) else {
            return false;
        };
        self.edit = AmountEdit::restored(&parsed["fields"]);
        if let Some(currency) = fields.get("currency").and_then(Value::as_str) {
            currency.clone_into(&mut self.currency);
        }
        if let Some(minor) = fields.get("amount_minor").and_then(Value::as_i64) {
            self.amount_minor = minor;
        }
        if let Some(inc) = fields.get("is_income").and_then(Value::as_bool) {
            self.is_income = inc;
        }
        self.transfer = fields
            .get("transfer")
            .and_then(|held| serde_json::from_value(held.clone()).ok());
        self.plan = fields
            .get("plan")
            .and_then(|held| serde_json::from_value(held.clone()).ok())
            .flatten()
            .or(self.plan.take());
        if let Some(acc) = fields.get("account_id").and_then(Value::as_str) {
            self.account_id = acc.to_owned();
        }
        if let Some(st) = fields.get("status").and_then(Value::as_str) {
            self.status = st.to_owned();
        }
        if let Some(id) = fields.get("category_id").and_then(Value::as_str) {
            self.category_id = id.to_owned();
        }
        self.category_chosen = fields
            .get("category_chosen")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        for name in ["title", "date", "memo", "check_number", "value_date"] {
            if let Some(val) = fields.get(name).and_then(Value::as_str) {
                self.fields.set_str(name, val);
            }
        }
        if let Some(arr) = fields.get("splits").and_then(Value::as_array) {
            self.splits = arr
                .iter()
                .map(|item| {
                    let raw_amount_minor = item
                        .get("amount_minor")
                        .and_then(Value::as_i64)
                        .unwrap_or(0);
                    let magnitude = raw_amount_minor.checked_abs();
                    SplitDraft {
                        edit: AmountEdit::restored(item),
                        category_id: item
                            .get("category_id")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                        amount_minor: magnitude.unwrap_or_default(),
                        raw_amount_minor: magnitude.is_none().then_some(raw_amount_minor),
                        memo: item
                            .get("memo")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                    }
                })
                .enumerate()
                .collect();
        }
        self.split_typed = fields.get("split_typed").and_then(Value::as_bool) == Some(true);
        self.dirty = true;
        self.drafted = true;
        true
    }
}

impl RoomScreen for TxnForm {
    fn key(&self) -> String {
        match &self.editing_id {
            Some(id) => format!("money/txn/{id}/edit"),
            None if self.repeating => NEW_REPEATING.to_owned(),
            None => NEW_TXN.to_owned(),
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if let Some(sheet) = &self.sheet {
            return sheet.room(b, &self.key());
        }
        let accounts = match read_all_app_pages(b, &reads::ACCOUNTS) {
            Ok(rows) => rows,
            Err(refused) => {
                return room(wire::RoomKind::Editor, &self.key())
                    .title(&words::edit_txn_title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let categories = match read_all_app_pages(b, &reads::CATEGORIES) {
            Ok(rows) => rows,
            Err(refused) => {
                return room(wire::RoomKind::Editor, &self.key())
                    .title(&words::edit_txn_title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };

        if !self.loaded {
            self.loaded = true;
            if let Some(id) = &self.editing_id {
                let revision =
                    match b.run(&entity_reads::REVISION_HEAD, &Args::new().text("id", id)) {
                        Ok(answer) => answer.rows.into_iter().next(),
                        Err(_) => None,
                    };
                let Some(revision) = revision else {
                    self.loaded = false;
                    return room(wire::RoomKind::Editor, &self.key())
                        .title(&words::edit_txn_title(EN))
                        .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                        .build();
                };
                self.expected_rev = Some(revision.seq);
                let txn = match b.run(&reads::TXN_BY_ID, &Args::new().text("id", id)) {
                    Ok(answer) => answer.rows.into_iter().next(),
                    Err(_) => None,
                };
                let Some(txn) = txn else {
                    self.loaded = false;
                    return room(wire::RoomKind::Editor, &self.key())
                        .title(&words::edit_txn_title(EN))
                        .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                        .build();
                };
                let splits = match b.run(&reads::TXN_SPLITS, &Args::new().text("txn", id)) {
                    Ok(answer) => answer.rows,
                    Err(_) => {
                        self.loaded = false;
                        return room(wire::RoomKind::Editor, &self.key())
                            .title(&words::edit_txn_title(EN))
                            .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                            .build();
                    }
                };
                let magnitude = txn.amount_minor.checked_abs();
                self.amount_minor = magnitude.unwrap_or_default();
                self.raw_amount_minor = magnitude.is_none().then_some(txn.amount_minor);
                self.is_income = txn.amount_minor > 0;
                self.account_id = txn.account_id;
                self.status = txn.status;
                self.fields.set_str("title", &txn.title);
                self.fields.set_str("date", &txn.posted_on);
                self.fields
                    .set_str("memo", txn.memo.as_deref().unwrap_or_default());
                self.fields.set_str(
                    "check_number",
                    txn.check_number.as_deref().unwrap_or_default(),
                );
                self.fields
                    .set_str("value_date", txn.value_date.as_deref().unwrap_or_default());
                let mut splits = splits;
                if self.raw_amount_minor.is_none() && splits.len() == 1 {
                    let only = splits.remove(0);
                    self.held_category.clone_from(&only.category_id);
                    self.category_id = only.category_id;
                    self.part_memo = only.memo.unwrap_or_default();
                }
                self.splits = splits
                    .into_iter()
                    .map(|s| {
                        let magnitude = s.amount_minor.checked_abs();
                        SplitDraft {
                            edit: AmountEdit::default(),
                            category_id: s.category_id,
                            amount_minor: magnitude.unwrap_or_default(),
                            raw_amount_minor: magnitude.is_none().then_some(s.amount_minor),
                            memo: s.memo.unwrap_or_default(),
                        }
                    })
                    .enumerate()
                    .collect();
                self.more = !self.splits.is_empty()
                    || self.status == "pending"
                    || ["memo", "check_number", "value_date"]
                        .iter()
                        .any(|name| !self.fields.get_or(name, "").value().is_empty());
            } else {
                self.resumed = self.restore_draft(b.door);
                if !self.resumed {
                    self.fields.set_str("date", &b.door.today());
                }
                if self.account_id.is_empty() {
                    self.account_id = last_used_account(b.door)
                        .filter(|id| accounts.iter().any(|a| &a.id == id))
                        .or_else(|| accounts.first().map(|a| a.id.clone()))
                        .unwrap_or_default();
                }
            }
            self.more = self.more || !self.splits.is_empty();
            self.next_split = self.splits.len();
        }

        if self.editing_id.is_none() && !self.category_chosen {
            let payee = self.fields.get_or("title", "").value().trim().to_owned();
            self.category_id = if payee.is_empty() {
                String::new()
            } else {
                match b.run(&reads::PAYEE_CATEGORY, &Args::new().text("payee", &payee)) {
                    Ok(answer) => answer.rows.into_iter().next().flatten(),
                    Err(_) => None,
                }
                .filter(|id| categories.iter().any(|c| &c.id == id))
                .unwrap_or_default()
            };
        }

        if self.editing_id.is_none() && self.account_id.is_empty() && !accounts.is_empty() {
            self.account_id = last_used_account(b.door)
                .filter(|id| accounts.iter().any(|account| &account.id == id))
                .or_else(|| accounts.first().map(|account| account.id.clone()))
                .unwrap_or_default();
            if !self.account_id.is_empty() {
                self.persist_draft(b.door);
            }
        }

        let title = self.page_title();

        let currency = if let Some(currency) = accounts
            .iter()
            .find(|a| a.id == self.account_id)
            .map(|a| a.currency.clone())
        {
            currency
        } else {
            match main_currency(b) {
                Ok(currency) => currency,
                Err(refused) => {
                    return room(wire::RoomKind::Editor, &self.key())
                        .title(&words::new_txn_title(EN))
                        .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                        .build();
                }
            }
        };
        let from = fmt_money::minor_units(&self.currency);
        let to = fmt_money::minor_units(&currency);
        if !self.currency.is_empty() && from != to {
            self.splits_edited |= !self.splits.is_empty() || !self.category_id.is_empty();
            self.edit
                .change_places(&mut self.amount_minor, &mut self.raw_amount_minor, from, to);
            for split in self.splits.values_mut() {
                split.edit.change_places(
                    &mut split.amount_minor,
                    &mut split.raw_amount_minor,
                    from,
                    to,
                );
            }
        }
        let signed_minor = self.raw_amount_minor.unwrap_or_else(|| {
            if self.is_income {
                self.amount_minor
            } else {
                -self.amount_minor
            }
        });
        let display = if self.raw_amount_minor.is_some() {
            fmt_minor_signed(signed_minor, &currency)
        } else if self.transfer.is_some() {
            fmt_minor(self.amount_minor, &currency)
        } else {
            fmt_minor(signed_minor, &currency)
        };

        self.currency.clone_from(&currency);
        let amount_name = self
            .transfer
            .as_ref()
            .map_or_else(|| "amount".to_owned(), |held| held.named("amount"));
        let mut amount_field = self
            .edit
            .field(
                &mut b.sel,
                &amount_name,
                &words::field_amount(EN),
                self.raw_amount_minor.unwrap_or(self.amount_minor),
                &currency,
                &display,
            )
            .required();
        if let Some(err) = &self.error {
            amount_field = amount_field.error(err);
        }

        let direction_field = form::choice(
            &mut b.sel,
            "direction",
            &words::field_direction(EN),
            wire::RoomChoiceStyle::Segmented,
            self.directions(),
        )
        .label_hidden();
        if self.transfer.is_some() {
            let fields = vec![direction_field.build(), amount_field.build()];
            return self.transfer_page(b, &accounts, fields);
        }

        let account_options: Vec<wire::RoomOption> = accounts
            .iter()
            .map(|a| blocks::option(&a.id, &a.title, a.id == self.account_id))
            .collect();
        let account_field = (!accounts.is_empty()).then(|| {
            form::choice(
                &mut b.sel,
                "account",
                &words::field_account(EN),
                wire::RoomChoiceStyle::Menu,
                account_options,
            )
            .required()
        });

        let (party_label, party_hint) = if self.is_income {
            (words::field_payer(EN), words::field_payer_hint(EN))
        } else {
            (words::field_payee(EN), words::field_payee_hint(EN))
        };
        let mut title_field = form::text(
            &mut b.sel,
            &mut self.fields,
            "title",
            &party_label,
            wire::RoomTextKind::Line,
            "",
            MAX_TEXT,
        )
        .hint(&party_hint);
        if let Some(error) = &self.title_error {
            title_field = title_field.error(error);
        }
        let date_value = self
            .fields
            .get_or("date", &b.door.today())
            .value()
            .to_owned();
        let mut date_field = form::moment(
            &mut b.sel,
            b.door,
            "date",
            &words::field_date(EN),
            form::When::Day(&date_value),
        );
        if let Some(err) = &self.date_error {
            date_field = date_field.error(err);
        }
        self.fields.takes_mentions("memo");
        let memo_sheet = super::mention::field_sheet_in(b, &self.fields, "memo");
        let memo_field = form::text(
            &mut b.sel,
            &mut self.fields,
            "memo",
            &words::field_memo(EN),
            wire::RoomTextKind::Line,
            "",
            MAX_TEXT,
        )
        .hint(&words::field_memo_hint(EN))
        .mentions(memo_sheet);
        let check_field = form::text(
            &mut b.sel,
            &mut self.fields,
            "check_number",
            &words::field_check_number(EN),
            wire::RoomTextKind::Line,
            "",
            100,
        )
        .hint(&words::field_none(EN));
        let value_date_value = self.fields.get_or("value_date", "").value().to_owned();
        let mut value_date_field = form::moment(
            &mut b.sel,
            b.door,
            "value_date",
            &words::field_value_date(EN),
            form::When::Day(&value_date_value),
        )
        .when_empty(&words::value_date_same(EN));
        if let Some(err) = &self.value_date_error {
            value_date_field = value_date_field.error(err);
        }
        let status_field = form::choice(
            &mut b.sel,
            "status",
            &words::field_status(EN),
            wire::RoomChoiceStyle::Menu,
            vec![
                blocks::option(
                    "posted",
                    &words::status_posted(EN),
                    self.status != "pending",
                ),
                blocks::option(
                    "pending",
                    &words::status_pending(EN),
                    self.status == "pending",
                ),
            ],
        );

        let split_groups: Vec<wire::RoomFieldGroup> = self
            .splits
            .iter()
            .map(|(key, sp)| {
                let cat_field = category_field(
                    &mut b.sel,
                    &format!("split_cat_{key}"),
                    &categories,
                    &sp.category_id,
                    &words::choose_category(EN),
                )
                .build();
                let sp_display = sp.raw_amount_minor.map_or_else(
                    || fmt_minor(sp.amount_minor, &currency),
                    |minor| fmt_minor_signed(minor, &currency),
                );
                let amt_field = sp
                    .edit
                    .field(
                        &mut b.sel,
                        &format!("split_amt_{key}"),
                        &words::field_amount(EN),
                        sp.raw_amount_minor.unwrap_or(sp.amount_minor),
                        &currency,
                        &sp_display,
                    )
                    .build();
                form::row_group(
                    &format!("split/{key}"),
                    vec![cat_field, amt_field],
                    Handler::Tag(format!("split:remove:{key}")),
                    &mut b.sel,
                )
            })
            .collect();

        let mut splits_repeat = form::repeat(
            &mut b.sel,
            "repeat/splits",
            &words::repeat_splits(EN),
            split_groups,
            &words::add_split(EN),
            Handler::Tag("split:add".to_owned()),
        );
        if let Some(add) = splits_repeat.add.as_mut() {
            add.quiet = true;
        }
        if !self.splits.is_empty() && self.amounts_valid() {
            let (note, tone) = self.parts_note();
            splits_repeat.note = note;
            splits_repeat.note_tone = tone as i32;
        }

        let save = Save::Explicit(form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_save(EN),
                save: Handler::Tag("save".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Tag("cancel".to_owned()),
                save_enabled: self.amount_minor > 0
                    && !self.account_id.is_empty()
                    && self.amounts_valid()
                    && self.parts_match(),
                dirty: self.has_changes(),
                drafted: self.drafted,
            },
        ));

        let mut fields = vec![direction_field.build(), amount_field.build()];
        fields.push(title_field.build());
        if self.splits.is_empty() {
            fields.push(
                category_field(
                    &mut b.sel,
                    "category",
                    &categories,
                    &self.category_id,
                    &words::no_category_chip(EN),
                )
                .build(),
            );
        }
        if let Some(account) = account_field {
            fields.push(account.build());
        }
        fields.push(date_field.build());
        fields.extend(self.repeat_field(&mut b.sel));
        let mut more_field = form::disclosure(
            &mut b.sel,
            "more",
            &words::field_more_details(EN),
            self.more,
        )
        .build();
        more_field.starts_group = true;
        fields.push(more_field);
        let mut repeats = Vec::new();
        if self.more {
            fields.extend([
                memo_field.build(),
                status_field.build(),
                check_field.build(),
                value_date_field.build(),
            ]);
        }
        if self.more || !self.splits.is_empty() {
            repeats.push(splits_repeat);
        }
        let mut content = Vec::new();
        if accounts.is_empty() {
            let mut rows = vec![menu_row(
                &mut b.sel,
                "field/add_account",
                &words::add_account_row(EN),
                &fill(&words::add_account_to_save(EN), &[("currency", &currency)]),
                "Card",
                Handler::Tag("add_account".to_owned()),
            )];
            if self.editing_id.is_none() {
                rows.push(menu_row(
                    &mut b.sel,
                    "new/import",
                    &words::more_import_csv(EN),
                    &words::more_import_meta(EN),
                    "Download",
                    Handler::Open(IMPORT_CSV.to_owned()),
                ));
            }
            content.extend(menu_section(b, rows));
        } else if self.editing_id.is_none() {
            let mut import = blocks::action(
                &mut b.sel,
                "new/import",
                &words::more_import_csv(EN),
                "",
                Handler::Open(IMPORT_CSV.to_owned()),
            );
            import.link = true;
            content.push(blocks::action_stack(vec![import]));
        }
        content.push(form::ready_to_type(
            form::stacked(form::form(fields, repeats, save)),
            self.editing_id.is_none(),
        ));
        room(wire::RoomKind::Editor, &self.key())
            .title(&title)
            .ready(content)
            .build()
    }

    fn on_answer(&mut self, door: &dyn Door, answer: &str) {
        match self.picking.take() {
            Some(TxnPick::Account) => self.take_account(answer),
            Some(TxnPick::Split(part)) => {
                if let Some(split) = self.splits.get_mut(&part) {
                    answer.clone_into(&mut split.category_id);
                    self.splits_edited = true;
                }
            }
            Some(TxnPick::Category) => {
                answer.clone_into(&mut self.category_id);
                self.category_chosen = true;
            }
            None => return,
        }
        self.dirty = true;
        self.persist_draft(door);
    }

    fn take_words(&mut self, e: &mut Event<'_>, words: &str) {
        self.on(e, "title", &Input::Text(super::home_add::one_line(words)));
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(picked) = super::mention::pick(&mut self.fields, "memo", tag) {
            if picked {
                self.dirty = true;
                self.persist_draft(e.door);
            }
            return Outcome::default();
        }
        if let Some(outcome) = self
            .on_repeat(e, tag, input)
            .or_else(|| self.on_transfer(e, tag, input))
        {
            return outcome;
        }
        let tag = transfer::field_of(tag);
        match tag {
            "add_account" => {
                self.picking = Some(TxnPick::Account);
                Outcome::push(NEW_ACCOUNT)
            }
            "more" => {
                if let Input::Flag(on) = input {
                    self.more = *on;
                }
                Outcome::default()
            }
            "category" => {
                self.picking = Some(TxnPick::Category);
                Outcome::push(&pick_route(&self.category_id, true))
            }
            "amount" => {
                self.error = None;
                if let Some(magnitude) = self.edit.magnitude(input, &self.currency) {
                    self.amount_minor = magnitude;
                    self.raw_amount_minor = None;
                    if self.splits.len() == 1
                        && !self.split_typed
                        && let Some(only) = self.splits.values_mut().next()
                    {
                        only.amount_minor = magnitude;
                        only.raw_amount_minor = None;
                        self.splits_edited = true;
                    }
                }
                self.dirty = true;
                self.persist_draft(e.door);
                Outcome::default()
            }
            "direction" => {
                if let Input::Option(opt) = input {
                    let is_income = opt == "income";
                    if self.editing_id.is_none() && (opt == "transfer") != self.transfer.is_some() {
                        self.transfer = (opt == "transfer").then(transfer::Move::default);
                        if self.is_income == is_income && self.has_changes() {
                            self.persist_draft(e.door);
                        }
                    }
                    if self.raw_amount_minor.is_some() && is_income != self.is_income {
                        self.edit = AmountEdit::TooLarge(String::new());
                    } else if is_income != self.is_income {
                        self.is_income = is_income;
                        self.splits_edited |= !self.splits.is_empty();
                        if self.editing_id.is_some() {
                            self.dirty = true;
                        } else if self.has_changes() {
                            self.persist_draft(e.door);
                        } else if self.drafted {
                            self.clear_draft(e.door);
                        }
                    }
                }
                Outcome::default()
            }
            "account" => {
                if let Input::Option(opt) = input {
                    self.account_id = opt.clone();
                    self.dirty = true;
                    self.persist_draft(e.door);
                }
                Outcome::default()
            }
            "status" => {
                if let Input::Option(opt) = input {
                    self.status = opt.clone();
                    self.dirty = true;
                    self.persist_draft(e.door);
                }
                Outcome::default()
            }
            "date" => {
                let value = match input {
                    Input::Moment(value) | Input::Text(value) => value.as_str(),
                    _ => return Outcome::default(),
                };
                self.fields.set_str("date", value);
                self.date_error = (!valid_civil_day(value)).then(|| shared::date_invalid(EN));
                self.dirty = true;
                self.error = None;
                self.persist_draft(e.door);
                Outcome::default()
            }
            "value_date" => {
                let value = match input {
                    Input::Moment(value) | Input::Text(value) => value.trim(),
                    _ => return Outcome::default(),
                };
                self.fields.set_str("value_date", value);
                self.value_date_error = (!value.is_empty() && !valid_civil_day(value))
                    .then(|| shared::date_invalid(EN));
                self.dirty = true;
                self.error = None;
                self.persist_draft(e.door);
                Outcome::default()
            }
            "title" | "memo" | "check_number" => {
                if let Input::Text(text) = input {
                    if tag == "title" {
                        self.title_error = None;
                    }
                    self.fields.set_str(tag, text);
                    self.fields.read_trigger(tag);
                    self.dirty = true;
                    self.persist_draft(e.door);
                }
                Outcome::default()
            }
            "split:add" => {
                if self.splits.is_empty() && !self.category_id.is_empty() {
                    self.splits.insert(
                        self.next_split,
                        SplitDraft {
                            category_id: std::mem::take(&mut self.category_id),
                            amount_minor: self.amount_minor,
                            memo: std::mem::take(&mut self.part_memo),
                            ..SplitDraft::default()
                        },
                    );
                    self.next_split += 1;
                    self.category_chosen = true;
                }
                let left = i64::try_from(self.left_to_split().max(0)).unwrap_or_default();
                self.splits.insert(
                    self.next_split,
                    SplitDraft {
                        amount_minor: left,
                        ..SplitDraft::default()
                    },
                );
                self.next_split += 1;
                self.splits_edited = true;
                self.dirty = true;
                self.persist_draft(e.door);
                Outcome::default()
            }
            "cancel" => {
                if self.editing_id.is_none() {
                    self.clear_draft(e.door);
                }
                Outcome::pop()
            }
            "save" => self.save(e),
            other => {
                let key = |prefix: &str| other.strip_prefix(prefix)?.parse::<usize>().ok();
                if let Some(id) = key("split:remove:") {
                    if self.splits.remove(&id).is_none() {
                        return Outcome::default();
                    }
                } else if let Some(id) = key("split_cat_")
                    && let Some(split) = self.splits.get(&id)
                {
                    self.picking = Some(TxnPick::Split(id));
                    return Outcome::push(&pick_route(&split.category_id, false));
                } else if let Some(id) = key("split_amt_")
                    && let Some(split) = self.splits.get_mut(&id)
                {
                    if let Some(magnitude) = split.edit.magnitude(input, &self.currency) {
                        split.amount_minor = magnitude;
                        split.raw_amount_minor = None;
                    }
                    self.split_typed = true;
                    self.error = None;
                } else {
                    return Outcome::default();
                }
                self.splits_edited = true;
                self.dirty = true;
                self.persist_draft(e.door);
                Outcome::default()
            }
        }
    }
}

impl TxnForm {
    fn save(&mut self, e: &mut Event<'_>) -> Outcome {
        let posted_on = self.fields.get_or("date", "").value().trim();
        if !valid_civil_day(posted_on) {
            self.date_error = Some(shared::date_invalid(EN));
            return Outcome::default();
        }
        self.date_error = None;
        let value_date = self
            .fields
            .get_or("value_date", "")
            .value()
            .trim()
            .to_owned();
        if !value_date.is_empty() && !valid_civil_day(&value_date) {
            self.value_date_error = Some(shared::date_invalid(EN));
            return Outcome::default();
        }
        self.value_date_error = None;
        if !self.amounts_valid() || !self.parts_match() {
            return Outcome::default();
        }
        if self.raw_amount_minor.is_none() && self.amount_minor <= 0 {
            self.error = Some(words::field_amount_required(EN));
            return Outcome::default();
        }
        if self.account_id.is_empty() {
            self.error = Some(words::field_account_required(EN));
            return Outcome::default();
        }
        if self.transfer.is_some() {
            return self.save_transfer(e);
        }
        if self.plan.is_some() {
            if !self.splits.is_empty() {
                return Outcome::refuse(&words::repeat_split(EN));
            }
            if self.fields.get_or("title", "").value().trim().is_empty() {
                self.title_error = Some(words::repeat_name_needed(EN));
                return Outcome::default();
            }
        }
        let signed = self.raw_amount_minor.unwrap_or_else(|| {
            if self.is_income {
                self.amount_minor
            } else {
                -self.amount_minor
            }
        });
        let amount = money_input::magnitude(signed, &self.currency);
        let flow = money_input::flow(signed);
        let sign_mult: i64 = if self.is_income { 1 } else { -1 };

        let whole = (self.splits.is_empty() && !self.category_id.is_empty()).then(|| SplitDraft {
            category_id: self.category_id.clone(),
            amount_minor: self.amount_minor,
            raw_amount_minor: self.raw_amount_minor,
            memo: self.part_memo.clone(),
            ..SplitDraft::default()
        });
        let splits_json: Vec<Value> = self
            .splits
            .values()
            .filter(|split| split.complete())
            .chain(&whole)
            .map(|s| {
                let amount_minor = s
                    .raw_amount_minor
                    .unwrap_or_else(|| s.amount_minor * sign_mult);
                let mut obj = json!({
                    "category_id": s.category_id,
                    "amount": money_input::magnitude(amount_minor, &self.currency),
                    "flow": money_input::flow(amount_minor),
                });
                if !s.memo.is_empty()
                    && let Some(m) = obj.as_object_mut()
                {
                    m.insert("memo".to_owned(), json!(s.memo));
                }
                obj
            })
            .collect();

        let title = self.fields.get_or("title", "").value().trim().to_owned();
        let date = self.fields.get_or("date", "").value().trim().to_owned();
        let memo = self.fields.get_or("memo", "").value().trim().to_owned();
        let check_number = self
            .fields
            .get_or("check_number", "")
            .value()
            .trim()
            .to_owned();

        if let Some(id) = &self.editing_id {
            let Some(expected_rev) = self.expected_rev else {
                return Outcome::refuse(&shared::read_failed(EN));
            };
            let mut input = json!({
                "id": id,
                "expected_rev": expected_rev,
                "title": title,
                "account_id": self.account_id,
                "posted_on": date,
                "amount": amount,
                "flow": flow,
                "status": self.status,
            });
            if let Some(obj) = input.as_object_mut() {
                if self.raw_amount_minor.is_some() {
                    obj.remove("amount");
                    obj.remove("flow");
                }
                obj.insert("mentions".to_owned(), self.fields.pins("memo"));
                if !memo.is_empty() {
                    obj.insert("memo".to_owned(), json!(memo));
                }
                obj.insert(
                    "check_number".to_owned(),
                    if check_number.is_empty() {
                        Value::Null
                    } else {
                        json!(check_number)
                    },
                );
                obj.insert(
                    "value_date".to_owned(),
                    if value_date.is_empty() {
                        Value::Null
                    } else {
                        json!(value_date)
                    },
                );
                if self.splits_edited || self.category_id != self.held_category {
                    obj.insert("splits".to_owned(), Value::Array(splits_json));
                }
            }
            let done = match e.door.act(&Act::new("transaction.edit", input)) {
                Ok(done) => done,
                Err(refused) => return Outcome::refuse(&refused.0),
            };
            save_last_used_account(e.door, &self.account_id);
            Outcome {
                nav: super::screen::Nav::Pop,
                status: Some(super::screen::Status {
                    sentence: done.sentence,
                    undo: done.undo,
                    refused: false,
                    seq: 0,
                }),
                ..Outcome::default()
            }
        } else {
            let id = mint_uuid_v7(e.door.now_ms());
            let mut input = json!({
                "id": id,
                "account_id": self.account_id,
                "posted_on": date,
                "amount": amount,
                "flow": flow,
                "status": self.status,
            });
            if let Some(obj) = input.as_object_mut() {
                if !title.is_empty() {
                    obj.insert("title".to_owned(), json!(title));
                }
                obj.insert("mentions".to_owned(), self.fields.pins("memo"));
                if !memo.is_empty() {
                    obj.insert("memo".to_owned(), json!(memo));
                }
                if !check_number.is_empty() {
                    obj.insert("check_number".to_owned(), json!(check_number));
                }
                if !value_date.is_empty() {
                    obj.insert("value_date".to_owned(), json!(value_date));
                }
                if !splits_json.is_empty() {
                    obj.insert("splits".to_owned(), Value::Array(splits_json));
                }
            }
            let written = Act::new("transaction.add", input);
            if self.plan.is_some() {
                let mut payment = json!({"title": title, "amount": amount, "flow": flow});
                if !self.category_id.is_empty() {
                    payment["category_id"] = json!(self.category_id);
                }
                if !memo.is_empty() {
                    payment["memo"] = json!(memo);
                }
                return self.save_repeating(e, written, None, &payment);
            }
            match e.door.act(&written) {
                Ok(done) => {
                    save_last_used_account(e.door, &self.account_id);
                    self.clear_draft(e.door);
                    let mut out = Outcome::done(&done.sentence, done.undo);
                    out.nav = super::screen::Nav::Pop;
                    if signed < 0
                        && date == e.door.today()
                        && (value_date.is_empty() || value_date == date)
                        && !self.resumed
                    {
                        super::location::capture(e.door, &done, out)
                    } else {
                        out
                    }
                }
                Err(refused) => Outcome::refuse(&refused.0),
            }
        }
    }
}

/// The columns a member has named so far.
#[derive(Default)]
struct ToldColumns {
    date: Option<usize>,
    description: Option<usize>,
    amount: Option<usize>,
    money_in: Option<usize>,
}

fn or_choose(mut options: Vec<wire::RoomOption>) -> Vec<wire::RoomOption> {
    if !options.iter().any(|option| option.selected) {
        options.insert(0, blocks::option("", &words::csv_choose(EN), true));
    }
    options
}

impl ToldColumns {
    fn answer(&self, layout: &str) -> Option<statement_csv::Columns> {
        Some(statement_csv::Columns {
            layout: layout.to_owned(),
            date: self.date?,
            description: self.description?,
            amount: self.amount?,
            money_in: self.money_in,
        })
    }

    fn slot(&mut self, name: &str) -> Option<&mut Option<usize>> {
        match name {
            "date" => Some(&mut self.date),
            "description" => Some(&mut self.description),
            "amount" => Some(&mut self.amount),
            "money_in" => Some(&mut self.money_in),
            _ => None,
        }
    }

    fn fields(&self, sel: &mut Sel, names: &[String]) -> Vec<wire::RoomBlock> {
        [
            ("date", words::csv_date_col(EN), self.date),
            ("description", words::csv_desc_col(EN), self.description),
            ("amount", words::csv_amount_col(EN), self.amount),
            ("money_in", words::csv_credit_col(EN), self.money_in),
        ]
        .into_iter()
        .map(|(id, label, chosen)| {
            let same = (id == "money_in")
                .then(|| blocks::option("", &words::csv_same_col(EN), chosen.is_none()));
            let options =
                same.into_iter()
                    .chain(names.iter().enumerate().map(|(at, name)| {
                        blocks::option(&at.to_string(), name, chosen == Some(at))
                    }))
                    .collect();
            let options = or_choose(options);
            blocks::choice_block(blocks::choice(
                sel,
                &format!("csv/column/{id}"),
                &label,
                wire::RoomChoiceStyle::Menu,
                false,
                options,
                &format!("csv:column:{id}"),
            ))
        })
        .collect()
    }
}

/// What every account's statements say about these lines of a file.
fn statement_homes(
    b: &mut Build<'_>,
    rows: &[ImportRow],
) -> Result<Vec<reads::StatementHome>, super::door::Refused> {
    let read = &reads::STATEMENT_HOMES;
    let sample = sampled(rows);
    let mut args = Args::new();
    for (at, param) in read.decl.params.iter().enumerate() {
        let id = sample
            .get(at % sample.len().max(1))
            .map_or("", |row| row.external_id.as_str());
        args = args.text(param.name, id);
    }
    read_all_pages(b, read, args)
}

fn sampled(rows: &[ImportRow]) -> Vec<&ImportRow> {
    let step = (rows.len() / reads::STATEMENT_SAMPLE).max(1);
    rows.iter()
        .step_by(step)
        .take(reads::STATEMENT_SAMPLE)
        .collect()
}

struct CsvImportRoom {
    loaded: bool,
    account_id: String,
    account_picked: bool,
    profile_account_id: String,
    saved_profile: Option<statement_csv::SavedProfile>,
    remember_layout: bool,
    picked_bytes: Vec<u8>,
    picked_kind: String,
    date_order: Option<DateOrder>,
    sign_choice: Option<SignChoice>,
    /// The file's columns, once it has asked which is which.
    asked: Option<statement_import::ColumnsQuestion>,
    told: ToldColumns,
    /// Whether this file has been matched to the account it belongs to.
    placed: bool,
    ofx_statement: Option<usize>,
    file_label: String,
    import_rows: Vec<ImportRow>,
    unreadable: usize,
    import_source: String,
    import_checkpoint: Option<statement_import::Checkpoint>,
    import_layout: Option<statement_csv::SavedProfile>,
    import_result: Option<ImportDone>,
    import_into: (String, String),
}

impl Default for CsvImportRoom {
    fn default() -> Self {
        Self {
            loaded: false,
            account_id: String::new(),
            account_picked: false,
            profile_account_id: String::new(),
            saved_profile: None,
            remember_layout: false,
            picked_bytes: Vec::new(),
            picked_kind: String::new(),
            date_order: None,
            sign_choice: None,
            asked: None,
            told: ToldColumns::default(),
            placed: false,
            ofx_statement: None,
            file_label: "statement.csv".to_owned(),
            import_rows: Vec::new(),
            unreadable: 0,
            import_source: "csv".to_owned(),
            import_checkpoint: None,
            import_layout: None,
            import_result: None,
            import_into: Default::default(),
        }
    }
}

impl CsvImportRoom {
    fn input_bytes(&self) -> Vec<u8> {
        self.picked_bytes.clone()
    }

    /// What was answered about the last file says nothing about the next one.
    fn forget_answers(&mut self) {
        self.date_order = None;
        self.sign_choice = None;
        self.asked = None;
        self.told = ToldColumns::default();
        self.placed = false;
        self.account_picked = false;
        self.ofx_statement = None;
        self.remember_layout = false;
    }

    fn start_page(b: &mut Build<'_>) -> wire::Room {
        let mut pick = blocks::action(
            &mut b.sel,
            "csv/pick",
            &words::csv_choose_file(EN),
            "",
            Handler::Tag("csv:pick".to_owned()),
        );
        pick.primary = true;
        room(wire::RoomKind::PushedPage, IMPORT_CSV)
            .title(&words::csv_title(EN))
            .back(&mut b.sel, &words::title(EN))
            .ready(vec![
                blocks::section(&mut b.sel, "section/start", "")
                    .style(wire::RoomSectionStyle::Card)
                    .blocks(vec![
                        blocks::prose(&words::csv_start_body(EN)),
                        blocks::action_stack(vec![pick]),
                    ])
                    .into_block(),
            ])
            .build()
    }

    fn failed_page(b: &mut Build<'_>, refused: &super::door::Refused) -> wire::Room {
        room(wire::RoomKind::PushedPage, IMPORT_CSV)
            .title(&words::csv_title(EN))
            .back(&mut b.sel, &words::title(EN))
            .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
            .build()
    }

    fn file_facts(&self, statement: Option<&statement_import::Statement>, today: &str) -> String {
        let mut facts = vec![self.picked_kind.to_uppercase()];
        let days = || {
            statement?
                .readable()
                .map(|(_, row)| row.posted_on.as_str())
                .fold(None, |span: Option<(&str, &str)>, day| {
                    span.map_or(Some((day, day)), |(first, last)| {
                        Some((first.min(day), last.max(day)))
                    })
                })
        };
        if let Some((first, last)) = days() {
            facts.push(if first == last {
                crate::kit::civil::short(EN, first, today)
            } else {
                crate::kit::civil::days(EN, first, last, today)
            });
        }
        facts.join(" · ")
    }

    fn counts(statement: &statement_import::Statement, known: &BTreeSet<String>) -> String {
        let readable: Vec<&ImportRow> = statement.readable().map(|(_, row)| row).collect();
        let already = readable
            .iter()
            .filter(|row| known.contains(&row.external_id))
            .count();
        let mut seen = BTreeSet::new();
        let twice = readable
            .iter()
            .filter(|row| {
                !seen.insert((
                    row.posted_on.as_str(),
                    row.signed_minor(),
                    row.description.as_str(),
                ))
            })
            .count();
        [
            (readable.len() - already, words::csv_new(EN)),
            (already, words::csv_already_in_count(EN)),
            (twice, words::csv_twice(EN)),
            (
                statement.rows.len() - readable.len(),
                words::csv_cant_read_count(EN),
            ),
        ]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, words)| fill(&words, &[("n", &n.to_string())]))
        .collect::<Vec<_>>()
        .join(" · ")
    }

    fn parse_csv(&self, currency: &str) -> Result<statement_import::Statement, String> {
        let bytes = self.input_bytes();
        let mut options = self.saved_profile.as_ref().map_or_else(
            || statement_csv::CsvOptions::new(currency),
            |profile| statement_csv::CsvOptions::from_saved(currency, profile),
        );
        if self.date_order.is_some() {
            options.date_order = self.date_order;
        }
        if self.sign_choice.is_some() {
            options.sign = self.sign_choice;
        }
        if let Some(told) = self
            .asked
            .as_ref()
            .and_then(|asked| self.told.answer(&asked.layout))
        {
            options.columns = Some(told);
        }
        statement_csv::read_csv(&bytes, &options).map_err(|error| error.to_string())
    }

    /// The account that already holds this file, else the one that keeps its layout.
    fn home_of_file(
        &self,
        b: &mut Build<'_>,
        currency: &str,
    ) -> Result<Option<String>, super::door::Refused> {
        let options = statement_csv::CsvOptions::new(currency);
        let Ok(read) = statement_csv::read_csv(&self.picked_bytes, &options) else {
            return Ok(None);
        };
        let layout = read
            .profile
            .as_ref()
            .map(|profile| profile.fingerprint.as_str())
            .or(read.columns.as_ref().map(|asked| asked.layout.as_str()));
        let homes = statement_homes(b, &Self::preview_rows(&read))?;
        Ok(homes
            .iter()
            .filter(|home| home.held > 0)
            .max_by_key(|home| home.held)
            .or_else(|| {
                homes.iter().find(|home| {
                    home.layout
                        .as_deref()
                        .and_then(|raw| {
                            serde_json::from_str::<statement_csv::SavedProfile>(raw).ok()
                        })
                        .is_some_and(|saved| Some(saved.header_fingerprint.as_str()) == layout)
                })
            })
            .map(|home| home.account_id.clone()))
    }

    /// The line that says another account already holds this file.
    fn held_elsewhere(
        &self,
        b: &mut Build<'_>,
        rows: &[ImportRow],
    ) -> Result<Option<String>, super::door::Refused> {
        let homes = statement_homes(b, rows)?;
        let other = homes
            .iter()
            .filter(|home| home.held > 0 && home.account_id != self.account_id)
            .max_by_key(|home| home.held);
        Ok(other.map(|home| {
            let whole = usize::try_from(home.held).unwrap_or_default() >= sampled(rows).len();
            let sentence = if whole && self.unreadable == 0 {
                words::csv_file_already_in(EN)
            } else {
                words::csv_rows_already_in(EN)
            };
            fill(&sentence, &[("account", &home.title)])
        }))
    }

    fn preview_rows(statement: &statement_import::Statement) -> Vec<ImportRow> {
        statement
            .rows
            .iter()
            .filter_map(|row| row.result.as_ref().ok().cloned())
            .collect()
    }
}

impl RoomScreen for CsvImportRoom {
    fn key(&self) -> String {
        IMPORT_CSV.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        self.import_rows.clear();
        self.unreadable = 0;
        self.import_checkpoint = None;
        self.import_layout = None;
        let accounts = match read_all_app_pages(b, &reads::ACCOUNTS) {
            Ok(rows) => rows,
            Err(refused) => {
                return Self::failed_page(b, &refused);
            }
        };
        if !self.loaded {
            self.loaded = true;
            self.account_id = last_used_account(b.door)
                .filter(|id| accounts.iter().any(|account| &account.id == id))
                .or_else(|| accounts.first().map(|account| account.id.clone()))
                .unwrap_or_default();
        }
        if !self.placed && !self.picked_bytes.is_empty() && self.picked_kind != "ofx" {
            self.placed = true;
            let currency = accounts
                .iter()
                .find(|account| account.id == self.account_id)
                .map(|account| account.currency.clone());
            if let Some(currency) = currency
                && let Ok(Some(home)) = self.home_of_file(b, &currency)
            {
                self.account_id = home;
            }
        }
        if self.profile_account_id != self.account_id {
            self.saved_profile = if self.account_id.is_empty() {
                None
            } else {
                match b.run(
                    &reads::ACCOUNT_LAYOUT,
                    &Args::new().text("account", &self.account_id),
                ) {
                    Ok(answer) => answer
                        .rows
                        .into_iter()
                        .next()
                        .and_then(|layout| layout.config)
                        .and_then(|raw| {
                            serde_json::from_str::<statement_csv::SavedProfile>(&raw).ok()
                        }),
                    Err(refused) => {
                        return Self::failed_page(b, &refused);
                    }
                }
            };
            self.profile_account_id.clone_from(&self.account_id);
        }
        let selected_account = accounts
            .iter()
            .find(|account| account.id == self.account_id);
        let mut currency = if let Some(account) = selected_account {
            account.currency.clone()
        } else {
            match main_currency(b) {
                Ok(currency) => currency,
                Err(refused) => {
                    return Self::failed_page(b, &refused);
                }
            }
        };
        let bytes = self.input_bytes();
        let has_input = !bytes.is_empty();
        if let Some(done) = &self.import_result {
            return done.page(b, &self.file_label);
        }
        if !has_input {
            return Self::start_page(b);
        }
        let is_ofx = self.picked_kind == "ofx";
        let mut statement = None;
        let mut parse_error = None;
        // Each statement the file holds, with the member's account it belongs to when one does.
        let mut printed = Vec::<(statement_ofx::OfxStatement, Option<String>)>::new();

        if has_input && is_ofx {
            match statement_ofx::read_ofx(&bytes) {
                Err(error) => parse_error = Some(error.to_string()),
                Ok(file) => {
                    let account_refs = match read_all_app_pages(b, &reads::ACCOUNT_IMPORT_REFS) {
                        Ok(rows) => rows,
                        Err(refused) => {
                            return Self::failed_page(b, &refused);
                        }
                    }
                    .into_iter()
                    .map(|account| {
                        let mask = account.external_ref.as_deref().and_then(|reference| {
                            let digits: String = reference
                                .chars()
                                .filter(char::is_ascii_alphanumeric)
                                .collect();
                            (digits.len() >= 4).then(|| digits[digits.len() - 4..].to_owned())
                        });
                        statement_import::AccountRef {
                            account_id: account.account_id,
                            currency: account.currency,
                            external_ref: account.external_ref,
                            mask,
                        }
                    })
                    .collect::<Vec<_>>();
                    printed = file
                        .statements
                        .into_iter()
                        .map(|found| {
                            let account = statement_ofx::resolve_account(&found, &account_refs)
                                .ok()
                                .map(|account| account.account_id.clone());
                            (found, account)
                        })
                        .collect();
                    if printed.len() == 1 {
                        self.ofx_statement = Some(0);
                    }
                    if let Some((chosen, known)) =
                        self.ofx_statement.and_then(|index| printed.get(index))
                    {
                        if let Some(known) = known {
                            self.account_id.clone_from(known);
                        }
                        let account = accounts.iter().find(|account| {
                            (known.is_some() || self.account_picked)
                                && account.id == self.account_id
                        });
                        match account {
                            Some(account) => {
                                currency.clone_from(&account.currency);
                                match statement_ofx::check_currency(chosen, &account.currency) {
                                    Ok(()) => statement = Some(chosen.statement.clone()),
                                    Err(refusal) => parse_error = Some(refusal.sentence()),
                                }
                            }
                            None => parse_error = Some(words::csv_ofx_no_match(EN)),
                        }
                    }
                }
            }
        } else if has_input {
            match self.parse_csv(&currency) {
                Ok(parsed) => {
                    if parsed.columns.is_some() {
                        self.asked.clone_from(&parsed.columns);
                    }
                    statement = Some(parsed);
                }
                Err(error) => parse_error = Some(error),
            }
        }

        let mut blocks_out = Vec::new();
        let file_row = blocks::row(
            &mut b.sel,
            "csv/pick",
            &self.file_label,
            Handler::Tag("csv:pick".to_owned()),
        )
        .meta(&self.file_facts(statement.as_ref(), &b.door.today()))
        .trailing(&words::csv_choose_another(EN), wire::RoomTone::Neutral)
        .into_block();
        let mut file_blocks = vec![file_row];
        let chosen_unknown = self
            .ofx_statement
            .and_then(|index| printed.get(index))
            .is_some_and(|(_, known)| known.is_none());
        let show_account = !is_ofx || printed.len() <= 1 || chosen_unknown;
        if show_account && accounts.is_empty() {
            file_blocks.push(
                blocks::row(
                    &mut b.sel,
                    "csv/new_account",
                    &words::new_account_title(EN),
                    Handler::Tag("csv:new_account".to_owned()),
                )
                .add()
                .into_block(),
            );
        } else if show_account {
            let mut options: Vec<wire::RoomOption> = accounts
                .iter()
                .map(|account| {
                    blocks::option(
                        &account.id,
                        &account.title,
                        account.id == self.account_id && (self.account_picked || !chosen_unknown),
                    )
                })
                .collect();
            options.push(blocks::option(
                ADDED_ACCOUNT,
                &words::new_account_title(EN),
                false,
            ));
            file_blocks.push(blocks::choice_block(blocks::choice(
                &mut b.sel,
                "csv/account",
                &words::csv_into(EN),
                wire::RoomChoiceStyle::Menu,
                false,
                or_choose(options),
                "csv:account",
            )));
        }

        blocks_out.push(
            blocks::section(&mut b.sel, "section/file", "")
                .blocks(file_blocks)
                .style(wire::RoomSectionStyle::Card)
                .into_block(),
        );
        let choosing_statement = printed.len() > 1;
        if choosing_statement {
            let options = printed
                .iter()
                .enumerate()
                .map(|(index, (found, known))| {
                    let label = known
                        .as_ref()
                        .and_then(|id| accounts.iter().find(|account| account.id == *id))
                        .map_or_else(
                            || printed_account(index, found),
                            |account| matched_account(found, account),
                        );
                    blocks::option(
                        &index.to_string(),
                        &label,
                        self.ofx_statement == Some(index),
                    )
                })
                .collect();
            blocks_out.push(blocks::prose(&fill(
                &words::csv_ofx_many(EN),
                &[("count", &count_word(printed.len()))],
            )));
            blocks_out.push(blocks::prose(&words::csv_ofx_many_body(EN)));
            blocks_out.push(blocks::choice_block(blocks::choice(
                &mut b.sel,
                "csv/ofx_statement",
                &words::csv_ofx_account(EN),
                wire::RoomChoiceStyle::Radio,
                false,
                options,
                "csv:ofx_statement",
            )));
        }

        if let Some(asked) = &self.asked {
            blocks_out.push(
                blocks::section(
                    &mut b.sel,
                    "section/columns",
                    &words::csv_columns_question(EN),
                )
                .style(wire::RoomSectionStyle::Card)
                .blocks(self.told.fields(&mut b.sel, &asked.names))
                .into_block(),
            );
        }

        let mut form_fields = Vec::new();
        let mut show_remember_layout = false;

        let mut can_import = false;
        let mut new_row_count = 0_u64;
        let mut waits_for = parse_error.unwrap_or_else(|| words::csv_need_statement(EN));
        if let Some(parsed) = statement {
            self.import_source = parsed.source.as_str().to_owned();
            self.import_checkpoint = parsed.checkpoint.clone();
            self.import_layout = parsed
                .profile
                .as_ref()
                .and_then(statement_csv::CsvProfile::to_saved);
            if parsed.columns.is_some() {
                waits_for = words::csv_need_columns(EN);
            } else if let Some(question) = parsed.question.as_ref() {
                waits_for = words::csv_need_date_order(EN);
                blocks_out.push(blocks::prose(&words::csv_choose_date_order(EN)));
                let options = question
                    .options
                    .iter()
                    .map(|order| {
                        let (value, label) = match order {
                            DateOrder::Mdy => ("mdy", words::csv_order_mdy(EN)),
                            DateOrder::Dmy => ("dmy", words::csv_order_dmy(EN)),
                            DateOrder::Ymd => ("ymd", words::csv_order_ymd(EN)),
                            DateOrder::Ask => ("ask", words::csv_date_order(EN)),
                        };
                        blocks::option(value, &label, self.date_order == Some(*order))
                    })
                    .collect();
                blocks_out.push(blocks::choice_block(blocks::choice(
                    &mut b.sel,
                    "csv/date_order",
                    &words::csv_date_order(EN),
                    wire::RoomChoiceStyle::Segmented,
                    false,
                    options,
                    "csv:date_order",
                )));
            } else {
                let account_title = accounts
                    .iter()
                    .find(|account| account.id == self.account_id)
                    .map_or("", |account| account.title.as_str());
                self.import_into = (account_title.to_owned(), currency.clone());
                let rows = Self::preview_rows(&parsed);
                self.unreadable = parsed.rows.len() - rows.len();
                let known = match known_lines(b, &self.account_id, &rows) {
                    Ok(known) => known,
                    Err(refused) => {
                        return Self::failed_page(b, &refused);
                    }
                };
                if !is_ofx {
                    match self.held_elsewhere(b, &rows) {
                        Ok(said) => blocks_out.extend(said.map(|said| blocks::prose(&said))),
                        Err(refused) => {
                            return Self::failed_page(b, &refused);
                        }
                    }
                }
                self.import_rows = rows;
                new_row_count = u64::try_from(
                    self.import_rows
                        .iter()
                        .filter(|row| !known.contains(&row.external_id))
                        .count(),
                )
                .unwrap_or_default();
                let counts = Self::counts(&parsed, &known);
                let mut rows = Vec::new();
                for row in &parsed.rows {
                    let block = match &row.result {
                        Err(reason) => blocks::still_row(
                            &mut b.sel,
                            &format!("preview/line/{}", row.line),
                            &fill(&words::csv_row_line(EN), &[("line", &row.line.to_string())]),
                        )
                        .meta(reason.sentence())
                        .chip(blocks::chip(
                            &words::csv_cant_read(EN),
                            wire::RoomTone::Alert,
                        )),
                        Ok(_) if rows.len() >= CSV_PREVIEW_ROWS => continue,
                        Ok(read) => {
                            let amount = read.signed_minor();
                            let tone = if amount > 0 {
                                wire::RoomTone::Net
                            } else {
                                wire::RoomTone::Neutral
                            };
                            let row = blocks::still_row(
                                &mut b.sel,
                                &format!("preview/line/{}", row.line),
                                &read.description,
                            )
                            .meta(&crate::kit::civil::short(
                                EN,
                                &read.posted_on,
                                &b.door.today(),
                            ))
                            .amount(&fmt_minor_signed(amount, &currency), tone);
                            if known.contains(&read.external_id) {
                                row.chip(blocks::chip(
                                    &words::csv_already_in(EN),
                                    wire::RoomTone::Neutral,
                                ))
                            } else {
                                row
                            }
                        }
                    };
                    rows.push(block.into_block());
                }
                if !rows.is_empty() {
                    blocks_out.push(
                        blocks::section(&mut b.sel, "section/preview", &counts)
                            .blocks(rows)
                            .into_block(),
                    );
                }
                can_import = !self.import_rows.is_empty() && !self.account_id.is_empty();
                waits_for = if self.import_rows.is_empty() {
                    words::csv_need_rows(EN)
                } else {
                    words::csv_need_account(EN)
                };
            }
            if parsed
                .warnings
                .contains(&statement_import::Warning::SignGuessed)
                && self.sign_choice.is_none()
            {
                blocks_out.push(blocks::prose(&words::csv_sign_question(EN)));
                blocks_out.push(blocks::choice_block(blocks::choice(
                    &mut b.sel,
                    "csv/sign_choice",
                    &words::csv_sign_mode(EN),
                    wire::RoomChoiceStyle::Segmented,
                    false,
                    vec![
                        blocks::option("normal", &words::csv_sign_signed(EN), false),
                        blocks::option("flip", &words::csv_sign_flip(EN), false),
                    ],
                    "csv:sign_choice",
                )));
                if can_import {
                    waits_for = words::csv_need_sign(EN);
                }
                can_import = false;
            }
            show_remember_layout = self.import_layout.is_some() && self.import_source == "csv";
        }
        if show_remember_layout {
            form_fields.push(
                form::toggle(
                    &mut b.sel,
                    "save-layout",
                    &words::csv_remember_layout(EN),
                    self.remember_layout,
                )
                .hint(&words::csv_remember_note(EN))
                .build(),
            );
        }

        let import_label = if choosing_statement && self.ofx_statement.is_none() {
            words::csv_review_rows(EN)
        } else if self.import_rows.is_empty() || !can_import {
            words::csv_import(EN)
        } else if new_row_count == 0 {
            words::csv_check_for_changes(EN)
        } else {
            words::csv_import_rows(EN, new_row_count)
        };
        let explanation = if !can_import {
            waits_for
        } else if new_row_count == 0 {
            words::csv_no_new_rows_explanation(EN)
        } else {
            words::csv_new_rows_explanation(EN)
        };
        if !form_fields.is_empty() {
            blocks_out.push(form::form(form_fields, Vec::new(), Save::None));
        }
        let mut import = blocks::action(
            &mut b.sel,
            "csv/import",
            &import_label,
            "",
            Handler::Tag("csv:import".to_owned()),
        );
        import.primary = true;
        import.enabled = can_import;
        room(wire::RoomKind::PushedPage, IMPORT_CSV)
            .title(&if choosing_statement && self.ofx_statement.is_none() {
                words::csv_choose_account_title(EN)
            } else {
                words::csv_title(EN)
            })
            .back(&mut b.sel, &words::title(EN))
            .foot(import)
            .foot_text("", &explanation)
            .ready(blocks_out)
            .build()
    }

    fn on_answer(&mut self, _: &dyn Door, answer: &str) {
        answer.clone_into(&mut self.account_id);
        self.account_picked = true;
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match tag {
            "csv:done" => Outcome::pop(),
            "csv:undo" => {
                let held = self.import_result.as_ref().and_then(|done| done.undo_at);
                if held != Some(e.door.undo_generation()) {
                    return Outcome::refuse(&words::csv_undo_gone(EN));
                }
                match e.door.undo() {
                    Ok(_) => Outcome {
                        nav: super::screen::Nav::Pop,
                        status: Some(super::screen::Status {
                            sentence: words::csv_undone(EN),
                            undo: false,
                            refused: false,
                            seq: 0,
                        }),
                        ..Outcome::default()
                    },
                    Err(refused) => Outcome::refuse(&refused.0),
                }
            }
            "csv:pick" => Outcome::effect(
                "csv:pick:result",
                wire::shell_effect::Kind::PickFile(wire::ShellPickFile {
                    types: vec![
                        "text/csv".to_owned(),
                        "application/x-ofx".to_owned(),
                        "application/ofx".to_owned(),
                        "application/x-qfx".to_owned(),
                        "text/plain".to_owned(),
                        ".csv".to_owned(),
                        ".ofx".to_owned(),
                        ".qfx".to_owned(),
                    ],
                    multiple: false,
                    temporary: false,
                }),
            ),
            "csv:pick:result" => {
                self.import_result = None;
                let Input::Effect(result) = input else {
                    return Outcome::default();
                };
                match result.outcome.as_ref() {
                    Some(wire::shell_effect_result::Outcome::Failed(failed))
                        if failed.cancelled =>
                    {
                        Outcome::default()
                    }
                    Some(wire::shell_effect_result::Outcome::Picked(picked)) => {
                        let Some(file) = picked.items.first() else {
                            return Outcome::default();
                        };
                        let Some(staged) = file.stage_handle.as_ref() else {
                            return Outcome::refuse(&shared::attachment_unavailable(EN));
                        };
                        let lower = file.name.to_ascii_lowercase();
                        let ofx = file.media_type.to_ascii_lowercase().contains("ofx")
                            || file.media_type.to_ascii_lowercase().contains("qfx")
                            || lower.ends_with(".ofx")
                            || lower.ends_with(".qfx");
                        let csv = file.media_type.eq_ignore_ascii_case("text/csv")
                            || lower.ends_with(".csv");
                        if !ofx && !csv {
                            return Outcome::refuse(&shared::attachment_unavailable(EN));
                        }
                        let bytes = match e.door.held_bytes(&staged.content_hash, 8_388_608) {
                            Ok(bytes) if bytes.is_empty() => {
                                return Outcome::refuse(
                                    &statement_import::Refusal::Empty.to_string(),
                                );
                            }
                            Ok(bytes) => bytes,
                            Err(_) => return Outcome::refuse(&shared::attachment_unavailable(EN)),
                        };
                        self.picked_bytes = bytes;
                        self.picked_kind = if ofx { "ofx" } else { "csv" }.to_owned();
                        self.file_label = file
                            .name
                            .rsplit(['/', '\\'])
                            .next()
                            .unwrap_or("statement")
                            .chars()
                            .take(120)
                            .collect();
                        self.forget_answers();
                        Outcome::default()
                    }
                    _ => Outcome::refuse(&shared::attachment_unavailable(EN)),
                }
            }
            "csv:new_account" => Outcome::push(NEW_ACCOUNT),
            "csv:account" => {
                if let Input::Option(option) = input {
                    if option == ADDED_ACCOUNT {
                        return Outcome::push(NEW_ACCOUNT);
                    }
                    self.import_result = None;
                    self.account_id.clone_from(option);
                    self.account_picked = true;
                }
                Outcome::default()
            }
            "csv:date_order" => {
                if let Input::Option(option) = input {
                    self.import_result = None;
                    self.date_order = match option.as_str() {
                        "mdy" => Some(DateOrder::Mdy),
                        "dmy" => Some(DateOrder::Dmy),
                        "ymd" => Some(DateOrder::Ymd),
                        _ => None,
                    };
                }
                Outcome::default()
            }
            "csv:sign_choice" => {
                if let Input::Option(option) = input {
                    self.import_result = None;
                    self.sign_choice = match option.as_str() {
                        "normal" => Some(SignChoice::DebitsNegative),
                        "flip" => Some(SignChoice::DebitsPositive),
                        _ => None,
                    };
                }
                Outcome::default()
            }
            "save-layout" => {
                if let Input::Flag(on) = input {
                    self.import_result = None;
                    self.remember_layout = *on;
                }
                Outcome::default()
            }
            "csv:ofx_statement" => {
                if let Input::Option(option) = input {
                    self.import_result = None;
                    self.ofx_statement = option.parse().ok();
                }
                Outcome::default()
            }
            other if other.starts_with("csv:column:") => {
                if let Input::Option(option) = input
                    && let Some(slot) = self.told.slot(&other["csv:column:".len()..])
                {
                    self.import_result = None;
                    *slot = option.parse().ok();
                }
                Outcome::default()
            }
            "csv:cancel" => Outcome::pop(),
            "csv:import" => {
                if self.import_rows.is_empty() || self.account_id.is_empty() {
                    return Outcome::refuse(&words::csv_no_rows(EN));
                }
                let currency = &self.import_into.1;
                let rows = self
                    .import_rows
                    .iter()
                    .map(|row| {
                        let minor = row.signed_minor();
                        json!({
                            "external_id": row.external_id,
                            "posted_on": row.posted_on,
                            "amount": money_input::magnitude(minor, currency),
                            "flow": money_input::flow(minor),
                            "description": row.description,
                            "memo": row.memo,
                            "check_number": row.check_number,
                            "bank_type": row.bank_type,
                            "source": self.import_source,
                        })
                    })
                    .collect::<Vec<_>>();
                let mut command = json!({"account_id": self.account_id, "rows": rows});
                if let Some(checkpoint) = &self.import_checkpoint {
                    command["checkpoint"] = json!({
                        "as_of": checkpoint.as_of,
                        "balance": money_input::decimal(checkpoint.balance_minor, currency),
                    });
                }
                if self.remember_layout
                    && let Some(layout) = &self.import_layout
                {
                    command["layout"] = json!(layout);
                }
                match e.door.act(&Act::new("transaction.import", command)) {
                    Ok(done) => {
                        save_last_used_account(e.door, &self.account_id);
                        let tally = ["added", "matched", "updated", "unchanged"].map(|key| {
                            done.output
                                .as_ref()
                                .and_then(|output| output.get(key))
                                .and_then(Value::as_u64)
                                .unwrap_or_default()
                        });
                        let changed = done.supersedes_undo;
                        self.import_result = Some(ImportDone {
                            unreadable: self.unreadable,
                            changed,
                            tally,
                            account: self.import_into.0.clone(),
                            undo_at: (changed && done.undo).then(|| e.door.undo_generation()),
                        });
                        self.picked_bytes.clear();
                        Outcome::default()
                    }
                    Err(refused) => Outcome::refuse(&refused.0),
                }
            }
            _ => Outcome::default(),
        }
    }
}

/// What the import did, as `MoneyImportDone` and `MoneyImportUnchanged` draw it.
struct ImportDone {
    unreadable: usize,
    changed: bool,
    tally: [u64; 4],
    account: String,
    /// The door's count of commits when the import landed; Undo import takes back that commit alone.
    undo_at: Option<u64>,
}

impl ImportDone {
    fn sentence(&self, file: &str) -> String {
        let [added, matched, updated, unchanged] = self.tally;
        let account = &self.account;
        let summary = if added > 0 {
            fill(&words::csv_done_added(EN, added), &[("account", account)])
        } else if self.changed {
            fill(
                &words::csv_done_updated(EN, matched + updated),
                &[("account", account)],
            )
        } else if self.unreadable > 0 {
            fill(&words::csv_rows_already_in(EN), &[("account", account)])
        } else if unchanged > 0 {
            fill(
                &words::csv_done_duplicate(EN),
                &[("file", file), ("account", account)],
            )
        } else {
            fill(&words::csv_done_unchanged(EN), &[("account", account)])
        };
        if self.unreadable == 0 {
            return summary;
        }
        let skipped = fill(
            &words::csv_cant_read_count(EN),
            &[("n", &self.unreadable.to_string())],
        );
        format!("{summary} {skipped}.")
    }

    fn page(&self, b: &mut Build<'_>, file: &str) -> wire::Room {
        let mut actions = vec![wire::RoomAction {
            primary: true,
            ..blocks::action(
                &mut b.sel,
                "csv/done",
                &words::csv_done(EN),
                "",
                Handler::Tag("csv:done".to_owned()),
            )
        }];
        if self.undo_at == Some(b.door.undo_generation()) {
            let mut undo = blocks::action(
                &mut b.sel,
                "csv/undo",
                &words::csv_undo_import(EN),
                "",
                Handler::Tag("csv:undo".to_owned()),
            );
            undo.link = true;
            actions.push(undo);
        }
        room(wire::RoomKind::PushedPage, IMPORT_CSV)
            .title(&words::csv_title(EN))
            .back(&mut b.sel, &words::title(EN))
            .ready(vec![
                blocks::hero(&self.sentence(file)).block(),
                blocks::action_stack(actions),
            ])
            .build()
    }
}

#[derive(Default)]
struct AccountsRoom;

/// One account as the Accounts board draws it: its balance today and its last statement check.
struct AccountLine {
    acc: reads::AccountSummary,
    balance: i64,
    mask: Option<String>,
    statement: Statement,
}

enum Statement {
    None,
    Matches(String),
    Off(Gap),
}

/// A statement balance the transactions here do not come to.
struct Gap {
    day: String,
    /// The last statement before it with the same gap or none: what is off came after it.
    since: String,
    stated: i64,
    here: i64,
}

impl Gap {
    fn words(&self, currency: &str, today: &str) -> String {
        let minor = self.here.saturating_sub(self.stated);
        let sentence = if minor < 0 {
            words::statement_less(EN)
        } else {
            words::statement_more(EN)
        };
        fill(
            &sentence,
            &[
                ("amount", &fmt_minor(minor.saturating_abs(), currency)),
                (
                    "day",
                    &crate::kit::civil::short_in_line(EN, &self.day, today),
                ),
            ],
        )
    }
}

/// How many earlier statements are asked where a gap began.
const STATEMENTS_BACK: usize = 12;

/// The posted total after `day`.
fn posted_after(b: &mut Build<'_>, account: &str, day: &str) -> Result<i64, String> {
    b.run(
        &reads::ACCOUNT_BALANCE,
        &Args::new().text("account", account).text("after_day", day),
    )
    .map(|answer| {
        answer
            .rows
            .into_iter()
            .next()
            .map_or(0, |row| row.total_minor)
    })
    .map_err(|refused| refused.0)
}

fn balance_of(b: &mut Build<'_>, acc: &reads::AccountSummary) -> Result<i64, String> {
    let since_open = posted_after(b, &acc.id, acc.opening_on.as_deref().unwrap_or_default())?;
    acc.opening_minor
        .checked_add(since_open)
        .ok_or_else(|| shared::read_failed(EN))
}

/// Whether the transactions here come to the newest statement balance, or to `on` when it names one.
fn statement_of(
    b: &mut Build<'_>,
    acc: &reads::AccountSummary,
    balance: i64,
    on: Option<&str>,
) -> Result<Statement, String> {
    let opened = acc.opening_on.clone().unwrap_or_default();
    let mut stated = b
        .run(&reads::CHECKPOINTS, &Args::new().text("account", &acc.id))
        .map_err(|refused| refused.0)?
        .rows
        .into_iter()
        .filter(|cp| cp.day >= opened && on.is_none_or(|on| cp.day.as_str() <= on));
    let Some(newest) = stated.next() else {
        return Ok(Statement::None);
    };
    let here = balance - posted_after(b, &acc.id, &newest.day)?;
    if here == newest.balance_minor {
        return Ok(Statement::Matches(crate::kit::civil::short_in_line(
            EN,
            &newest.day,
            &b.door.today(),
        )));
    }
    let mut since = opened.clone();
    for earlier in stated.take(STATEMENTS_BACK) {
        let then = balance - posted_after(b, &acc.id, &earlier.day)?;
        if then - earlier.balance_minor != here - newest.balance_minor {
            since = earlier.day;
            break;
        }
    }
    Ok(Statement::Off(Gap {
        day: newest.day,
        since,
        stated: newest.balance_minor,
        here,
    }))
}

impl AccountsRoom {
    fn failed(b: &mut Build<'_>, why: &str) -> wire::Room {
        room(wire::RoomKind::PushedPage, ACCOUNTS)
            .title(&words::accounts_title(EN))
            .back(&mut b.sel, &words::title(EN))
            .failed(&mut b.sel, why, &shared::kit_retry(EN))
            .build()
    }

    fn line(
        b: &mut Build<'_>,
        acc: reads::AccountSummary,
        masks: &[reads::AccountImportRef],
    ) -> Result<AccountLine, String> {
        let balance = balance_of(b, &acc)?;
        let statement = statement_of(b, &acc, balance, None)?;
        let mask = masks
            .iter()
            .find(|m| m.account_id == acc.id)
            .and_then(|m| m.external_ref.as_deref())
            .map(|r| r.chars().filter(char::is_ascii_digit).collect::<String>())
            .filter(|digits| digits.len() >= 4)
            .map(|digits| format!("••{}", &digits[digits.len() - 4..]));
        Ok(AccountLine {
            acc,
            balance,
            mask,
            statement,
        })
    }

    fn row(sel: &mut Sel, line: &AccountLine, today: &str) -> wire::RoomBlock {
        let acc = &line.acc;
        let mut about: Vec<String> = Vec::new();
        if let Some(mask) = &line.mask {
            about.push(mask.clone());
        }
        about.push(account_type_label(&acc.account_type));
        about.push(acc.currency.clone());
        let statement = match &line.statement {
            Statement::None => words::statement_none(EN),
            Statement::Matches(day) => fill(&words::statement_matches(EN), &[("day", day)]),
            Statement::Off(gap) => gap.words(&acc.currency, today),
        };
        blocks::row(
            sel,
            &format!("account/{}", acc.id),
            &acc.title,
            Handler::Open(format!("money/account/{}", acc.id)),
        )
        .snippet(&about.join(" · "))
        .meta(&statement)
        .amount(
            &fmt_minor(line.balance, &acc.currency),
            wire::RoomTone::Neutral,
        )
        .into_block()
    }
}

impl RoomScreen for AccountsRoom {
    fn key(&self) -> String {
        ACCOUNTS.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let mut all = match read_all_app_pages(b, &reads::ACCOUNTS) {
            Ok(rows) => rows,
            Err(refused) => return Self::failed(b, &refused.0),
        };
        match read_all_app_pages(b, &reads::ACCOUNTS_ARCHIVED) {
            Ok(rows) => all.extend(rows),
            Err(refused) => return Self::failed(b, &refused.0),
        }
        let masks = read_all_app_pages(b, &reads::ACCOUNT_IMPORT_REFS).unwrap_or_default();

        if all.is_empty() {
            let empty = blocks::empty(
                glyph("Coin", "app.money"),
                &words::accounts_empty_body(EN),
                Some(blocks::action(
                    &mut b.sel,
                    "empty/add",
                    &words::add_account(EN),
                    "Plus",
                    Handler::Open(NEW_ACCOUNT.to_owned()),
                )),
            );
            return room(wire::RoomKind::PushedPage, ACCOUNTS)
                .title(&words::accounts_title(EN))
                .back(&mut b.sel, &words::title(EN))
                .ready(vec![empty])
                .build();
        }

        let mut lines = Vec::with_capacity(all.len());
        for acc in all {
            match Self::line(b, acc, &masks) {
                Ok(line) => lines.push(line),
                Err(why) => return Self::failed(b, &why),
            }
        }

        let order = match currencies(b) {
            Ok(order) => order,
            Err(refused) => return Self::failed(b, &refused.0),
        };
        let mut worth: BTreeMap<String, i64> = BTreeMap::new();
        for line in lines.iter().filter(|l| l.acc.archived_at.is_none()) {
            let total = worth.entry(line.acc.currency.clone()).or_default();
            *total = total.saturating_add(line.balance);
        }
        let worth = by_use(worth, &order);
        let mut figure = wire::RoomFigure {
            label: words::net_worth(EN),
            ..Default::default()
        };
        if let [(currency, total)] = worth.as_slice() {
            figure.value = fmt_minor(*total, currency);
        } else {
            figure.caption = words::net_worth_note(EN);
            figure.columns = worth
                .iter()
                .map(|(currency, total)| wire::RoomFigureColumn {
                    label: currency.clone(),
                    value: fmt_minor(*total, currency),
                    tone: wire::RoomTone::Neutral as i32,
                })
                .collect();
        }
        let mut blocks_out = vec![blocks::figure_block(figure)];

        let today = b.door.today();
        for (group, id, heading) in [
            (
                Some(true),
                "section/on-budget",
                words::accounts_on_budget(EN),
            ),
            (
                Some(false),
                "section/off-budget",
                words::accounts_off_budget(EN),
            ),
            (None, "section/archived", words::accounts_archived(EN)),
        ] {
            let rows: Vec<wire::RoomBlock> = lines
                .iter()
                .filter(|l| group == l.acc.archived_at.is_none().then_some(l.acc.on_budget))
                .map(|l| Self::row(&mut b.sel, l, &today))
                .collect();
            if !rows.is_empty() {
                blocks_out.push(
                    blocks::section(&mut b.sel, id, &heading)
                        .style(wire::RoomSectionStyle::Eyebrow)
                        .blocks(rows)
                        .into_block(),
                );
            }
        }

        room(wire::RoomKind::PushedPage, ACCOUNTS)
            .title(&words::accounts_title(EN))
            .back(&mut b.sel, &words::title(EN))
            .key(
                &mut b.sel,
                "key/add",
                wire::RoomKeyRole::Add,
                "Plus",
                &words::add_account(EN),
                Handler::Open(NEW_ACCOUNT.to_owned()),
            )
            .ready(blocks_out)
            .build()
    }
}

struct AccountForm {
    route: &'static str,
    editing: Option<String>,
    fields: Fields,
    account_type: String,
    default_currency: String,
    opening: TypedMoney,
    held: Option<reads::AccountSummary>,
    counted: BTreeMap<String, i64>,
    loaded: bool,
    dirty: bool,
    drafted: bool,
}

/// The balance an account starts from, signed as the vault keeps it.
type Opening = Option<(i64, String)>;

impl Default for AccountForm {
    fn default() -> Self {
        Self {
            route: NEW_ACCOUNT,
            editing: None,
            fields: Fields::default(),
            account_type: AccountType::Checking.as_str().to_owned(),
            default_currency: String::new(),
            opening: TypedMoney::default(),
            held: None,
            counted: BTreeMap::new(),
            loaded: false,
            dirty: false,
            drafted: false,
        }
    }
}

impl AccountForm {
    fn title(&self) -> String {
        if self.editing.is_some() {
            words::edit_account_title(EN)
        } else if self.route == NEW_ACCOUNT {
            words::new_account_title(EN)
        } else {
            words::loan_new(EN)
        }
    }

    fn load(&mut self, b: &mut Build<'_>, id: &str) -> Result<bool, super::door::Refused> {
        let found = b.run(&reads::ACCOUNT_BY_ID, &Args::new().text("id", id))?;
        let Some(account) = found.rows.into_iter().next() else {
            return Ok(false);
        };
        self.fields.set_str("currency", &account.currency);
        if !self.loaded {
            self.loaded = true;
            let number = read_all_app_pages(b, &reads::ACCOUNT_IMPORT_REFS)?
                .into_iter()
                .find(|held| held.account_id == id)
                .and_then(|held| held.external_ref)
                .unwrap_or_default();
            self.fields.set_str("title", &account.title);
            self.fields.set_str("number", &number);
            self.account_type.clone_from(&account.account_type);
            if let Some(minor) = account.opening_balance() {
                let shown = if owes(&account.account_type) {
                    minor.saturating_neg()
                } else {
                    minor
                };
                self.opening = TypedMoney::of(shown, &account.currency);
            }
            self.fields.set_str(
                "opening_on",
                &account.opening_on.clone().unwrap_or_else(|| b.door.today()),
            );
        }
        if self
            .held
            .as_ref()
            .is_some_and(|held| held.currency != account.currency)
        {
            self.counted.clear();
        }
        self.held = Some(account);
        Ok(true)
    }

    fn currency(&self) -> String {
        self.fields
            .get("currency")
            .map_or(&*self.default_currency, |held| held.value())
            .to_owned()
    }

    fn opening_day(&self) -> String {
        self.fields
            .get("opening_on")
            .map(|day| day.value().trim().to_owned())
            .unwrap_or_default()
    }

    fn opening(&self) -> Opening {
        let minor = self.opening.minor(&self.currency())?;
        let minor = if owes(&self.account_type) {
            minor.checked_neg()?
        } else {
            minor
        };
        Some((minor, self.opening_day()))
    }

    fn held_opening(&self) -> Opening {
        let held = self.held.as_ref()?;
        Some((held.opening_balance()?, held.opening_on.clone()?))
    }

    fn day_error(&self, today: &str) -> Option<String> {
        if self.opening.empty() {
            return None;
        }
        let day = self.opening_day();
        if !valid_civil_day(&day) {
            Some(shared::date_invalid(EN))
        } else if day.as_str() > today {
            Some(words::opening_day_ahead(EN))
        } else {
            None
        }
    }

    fn ready(&self, today: &str) -> bool {
        !self
            .fields
            .get("title")
            .is_none_or(|title| title.value().trim().is_empty())
            && self.opening.valid(&self.currency())
            && self.day_error(today).is_none()
    }

    fn counted_after(
        &mut self,
        b: &mut Build<'_>,
        account: &str,
        opening: &Opening,
    ) -> Result<i64, String> {
        let (minor, day) = opening.clone().unwrap_or_default();
        let since = match self.counted.get(&day) {
            Some(since) => *since,
            None => {
                let since = posted_after(b, account, &day)?;
                self.counted.insert(day, since);
                since
            }
        };
        minor
            .checked_add(since)
            .ok_or_else(|| shared::read_failed(EN))
    }

    /// What saving does to the balance the member sees now, when it changes it.
    fn balance_change(&mut self, b: &mut Build<'_>) -> Option<String> {
        let account = self.editing.clone()?;
        let (now, next) = (self.held_opening(), self.opening());
        if now == next || !self.ready(&b.door.today()) {
            return None;
        }
        let currency = self.currency();
        let before = self.counted_after(b, &account, &now).ok()?;
        let after = self.counted_after(b, &account, &next).ok()?;
        Some(fill(
            &words::opening_changes(EN),
            &[
                ("before", &fmt_minor(before, &currency)),
                ("after", &fmt_minor(after, &currency)),
            ],
        ))
    }

    fn opening_fields(&self, id: &str) -> Value {
        let currency = self.currency();
        match self.opening() {
            None => json!({ "id": id, "opening": "0" }),
            Some((minor, day)) if owes(&self.account_type) && minor <= 0 => json!({
                "id": id,
                "opening": money_input::magnitude(minor, &currency),
                "opening_owed": true,
                "opening_on": day,
            }),
            Some((minor, day)) => json!({
                "id": id, "opening": money_input::decimal(minor, &currency), "opening_on": day
            }),
        }
    }

    fn persist_draft(&mut self, door: &dyn Door) {
        if self.editing.is_some() {
            return;
        }
        let Some(key) = draft_key_for(door, "account") else {
            return;
        };
        let title = self.fields.get_or("title", "").value().trim().to_owned();
        let currency = self
            .fields
            .get_or("currency", &self.default_currency)
            .value()
            .to_owned();
        let meaningful = !title.is_empty()
            || !self.opening.empty()
            || self.account_type != AccountType::Checking.as_str()
            || currency != self.default_currency;
        if !meaningful {
            let _ = door.device_delete(&key);
            self.drafted = false;
            return;
        }
        let record = json!({
            "v": 1,
            "kind": "account",
            "fields": {
                "route": NEW_ACCOUNT,
                "title": title,
                "account_type": self.account_type,
                "currency": currency,
                "opening": self.opening.text(),
                "opening_on": self.opening_day(),
            },
            "saved_at": door.now_ms(),
        });
        self.drafted = door.device_put(&key, &record.to_string()).is_ok();
    }

    fn clear_draft(&mut self, door: &dyn Door) {
        if let Some(key) = draft_key_for(door, "account") {
            let _ = door.device_delete(&key);
        }
        self.drafted = false;
    }
}

impl RoomScreen for AccountForm {
    fn key(&self) -> String {
        self.editing.as_ref().map_or_else(
            || self.route.to_owned(),
            |id| format!("money/account/{id}/edit"),
        )
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let phone = b.door.currency();
        let default_currency = match main_currency(b) {
            Ok(_) if !phone.is_empty() => phone,
            Ok(currency) => currency,
            Err(refused) => {
                return room(wire::RoomKind::Editor, &self.key())
                    .title(&self.title())
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        self.default_currency.clone_from(&default_currency);
        if let Some(id) = self.editing.clone() {
            let frame = room(wire::RoomKind::Editor, &self.key()).title(&self.title());
            match self.load(b, &id) {
                Ok(true) => {}
                Ok(false) => {
                    return frame
                        .ready(vec![blocks::empty(
                            glyph("Coin", "app.money"),
                            &words::account_not_found(EN),
                            None,
                        )])
                        .build();
                }
                Err(refused) => {
                    return frame
                        .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                        .build();
                }
            }
        }
        if !self.loaded {
            self.loaded = true;
            self.fields.set_str("opening_on", &b.door.today());
            if let Some(key) = draft_key_for(b.door, "account")
                && let Some(raw) = b.door.device_get(&key)
                && let Ok(value) = serde_json::from_str::<Value>(&raw)
                && value.get("v").and_then(Value::as_i64) == Some(1)
                && value.get("kind").and_then(Value::as_str) == Some("account")
                && let Some(fields) = value.get("fields").and_then(Value::as_object)
            {
                if let Some(title) = fields.get("title").and_then(Value::as_str) {
                    self.fields.set_str("title", title);
                }
                if let Some(currency) = fields.get("currency").and_then(Value::as_str) {
                    self.fields.set_str("currency", currency);
                }
                if let Some(account_type) = fields.get("account_type").and_then(Value::as_str)
                    && AccountType::parse(account_type)
                        .and_then(account_type_word)
                        .is_some()
                {
                    self.account_type = account_type.to_owned();
                }
                if let Some(opening) = fields.get("opening").and_then(Value::as_str) {
                    self.opening = TypedMoney::typed(opening);
                }
                if let Some(day) = fields.get("opening_on").and_then(Value::as_str) {
                    self.fields.set_str("opening_on", day);
                }
                self.drafted = self.fields.get("title").is_some()
                    || self.fields.get("currency").is_some()
                    || !self.opening.empty()
                    || self.account_type != AccountType::Checking.as_str();
                self.dirty = self.drafted;
            }
        }
        let name = form::text(
            &mut b.sel,
            &mut self.fields,
            "title",
            &words::field_account_name(EN),
            wire::RoomTextKind::Line,
            "",
            MAX_TEXT,
        )
        .required();
        let kind = form::choice(
            &mut b.sel,
            "type",
            &words::field_account_type(EN),
            wire::RoomChoiceStyle::Menu,
            AccountType::ALL
                .into_iter()
                .filter_map(|kind| {
                    let code = kind.as_str();
                    Some(blocks::option(
                        code,
                        &account_type_word(kind)?,
                        self.account_type == code,
                    ))
                })
                .collect(),
        );
        let currency = form::item_pick(
            &mut b.sel,
            "currency",
            &words::field_currency(EN),
            &currency_label(self.fields.get_or("currency", &default_currency).value()),
            "currency",
        );
        let number = form::text(
            &mut b.sel,
            &mut self.fields,
            "number",
            &words::field_account_number(EN),
            wire::RoomTextKind::Line,
            "",
            64,
        )
        .hint(&words::field_account_number_hint(EN));
        let today = b.door.today();
        let label = if owes(&self.account_type) {
            words::field_opening_owed(EN)
        } else {
            words::field_opening(EN)
        };
        let mut opening = self
            .opening
            .field(&mut b.sel, "opening", &label, &self.currency())
            .build();
        opening.starts_group = true;
        let mut opening_on = form::moment(
            &mut b.sel,
            b.door,
            "opening_on",
            &words::field_opening_on(EN),
            form::When::Day(&self.opening_day()),
        );
        if let Some(error) = self.day_error(&today) {
            opening_on = opening_on.error(&error);
        }
        let note = self
            .balance_change(b)
            .unwrap_or_else(|| words::opening_note(EN));
        let save = Save::Explicit(form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_save(EN),
                save: Handler::Tag("save".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Tag("cancel".to_owned()),
                save_enabled: self.ready(&today),
                dirty: self.dirty,
                drafted: self.drafted,
            },
        ));
        room(wire::RoomKind::Editor, &self.key())
            .title(&self.title())
            .ready(vec![
                form::ready_to_type(
                    form::stacked(form::form(
                        vec![
                            name.build(),
                            kind.build(),
                            currency.build(),
                            number.build(),
                            opening,
                            opening_on.build(),
                        ],
                        Vec::new(),
                        save,
                    )),
                    self.editing.is_none(),
                ),
                blocks::footnote(&note),
            ])
            .build()
    }

    fn on_answer(&mut self, door: &dyn Door, answer: &str) {
        self.fields.set_str("currency", answer);
        self.dirty = true;
        self.persist_draft(door);
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match tag {
            "currency" => Outcome::push(&match &self.editing {
                Some(id) => format!("money/account/{id}/currency"),
                None => format!(
                    "{NEW_ACCOUNT}/currency/{}",
                    self.fields
                        .get_or("currency", &self.default_currency)
                        .value()
                ),
            }),
            "title" | "number" => {
                if let Input::Text(text) = input {
                    self.fields.set_str(tag, text);
                    self.dirty = true;
                    self.persist_draft(e.door);
                }
                Outcome::default()
            }
            "opening" => {
                let currency = self.currency();
                self.opening.take(input, &currency);
                self.dirty = true;
                self.persist_draft(e.door);
                Outcome::default()
            }
            "opening_on" => {
                if let Input::Moment(day) | Input::Text(day) = input {
                    self.fields.set_str("opening_on", day);
                    self.dirty = true;
                    self.persist_draft(e.door);
                }
                Outcome::default()
            }
            "type" => {
                if let Input::Option(opt) = input {
                    self.account_type = opt.clone();
                    self.dirty = true;
                    self.persist_draft(e.door);
                }
                Outcome::default()
            }
            "cancel" => {
                self.clear_draft(e.door);
                Outcome::pop()
            }
            "save" => {
                if !self.ready(&e.door.today()) {
                    return Outcome::default();
                }
                let title = self.fields.get_or("title", "").value().trim().to_owned();
                let number = self.fields.get_or("number", "").value().trim().to_owned();
                if let Some(id) = &self.editing {
                    let mut input = if self.opening() == self.held_opening() {
                        json!({ "id": id })
                    } else {
                        self.opening_fields(id)
                    };
                    input["title"] = json!(title);
                    input["type"] = json!(self.account_type);
                    input["external_ref"] = json!(Some(number).filter(|number| !number.is_empty()));
                    return match e.door.act(&Act::new("account.edit", input)) {
                        Ok(done) => Outcome {
                            nav: super::screen::Nav::Pop,
                            ..Outcome::done(&done.sentence, done.undo)
                        },
                        Err(refused) => Outcome::refuse(&refused.0),
                    };
                }
                let currency = self
                    .fields
                    .get_or("currency", &self.default_currency)
                    .value()
                    .to_owned();
                let id = mint_uuid_v7(e.door.now_ms());
                let mut input = if self.opening.empty() {
                    json!({ "id": id })
                } else {
                    self.opening_fields(&id)
                };
                input["title"] = json!(title);
                input["type"] = json!(self.account_type);
                input["currency"] = json!(currency);
                if !number.is_empty() {
                    input["external_ref"] = json!(number);
                }
                match e.door.act(&Act::new("account.add", input)) {
                    Ok(done) => {
                        save_last_used_account(e.door, &id);
                        self.clear_draft(e.door);
                        Outcome {
                            nav: super::screen::Nav::Answer(id),
                            ..Outcome::done(&done.sentence, done.undo)
                        }
                    }
                    Err(refused) => Outcome::refuse(&refused.0),
                }
            }
            _ => Outcome::default(),
        }
    }
}

struct AccountDetailRoom {
    id: String,
    loaded: usize,
    extra: TypedMoney,
}

impl RoomScreen for AccountDetailRoom {
    fn key(&self) -> String {
        format!("money/account/{}", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let acc = match b.run(&reads::ACCOUNT_BY_ID, &Args::new().text("id", &self.id)) {
            Ok(ans) => ans.rows.into_iter().next(),
            Err(refused) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::accounts_title(EN))
                    .back(&mut b.sel, &words::accounts_title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let Some(acc) = acc else {
            return room(wire::RoomKind::PushedPage, &self.key())
                .title(&words::accounts_title(EN))
                .back(&mut b.sel, &words::accounts_title(EN))
                .ready(vec![blocks::empty(
                    glyph("Coin", "app.money"),
                    &words::account_not_found(EN),
                    None,
                )])
                .build();
        };

        let standing = balance_of(b, &acc).and_then(|balance| {
            statement_of(b, &acc, balance, None).map(|statement| (balance, statement))
        });
        let (balance, statement) = match standing {
            Ok(standing) => standing,
            Err(why) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::accounts_title(EN))
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &why, &shared::kit_retry(EN))
                    .build();
            }
        };
        let line_count = match b.run(
            &reads::ACCOUNT_LINES,
            &Args::new().text("account", &self.id),
        ) {
            Ok(answer) => answer.rows.into_iter().next().map_or(0, |head| head.count),
            Err(refused) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::accounts_title(EN))
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let checkpoints = match b.run(&reads::CHECKPOINTS, &Args::new().text("account", &self.id)) {
            Ok(answer) => answer.rows,
            Err(refused) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::accounts_title(EN))
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let txns = match b.reload(
            &reads::TXN_BY_ACCOUNT,
            &Args::new().text("account", &self.id),
            self.loaded.max(50),
        ) {
            Ok(answer) => answer.rows,
            Err(refused) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::accounts_title(EN))
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };

        let archived = acc.archived_at.is_some();
        let archive_act = if archived {
            Act::new(
                "flag.clear/archived",
                json!({ "flag": "archived", "ids": [self.id] }),
            )
        } else {
            Act::new(
                "flag.set/archived",
                json!({ "flag": "archived", "ids": [self.id] }),
            )
        };
        let trash_handler = if line_count > 0 {
            super::trash::move_question("money", &self.id)
        } else {
            item_menu::to_trash(&self.id, true)
        };
        let page = self.key();
        let (archive_label, archive_icon) = if archived {
            (words::menu_unarchive(EN), "Reset")
        } else {
            (words::menu_archive(EN), "Archive")
        };
        let mut menu = ItemMenu::new(&mut b.sel, "menu", &self.id);
        if loan::is_loan(&acc.account_type) {
            menu = menu.own(
                "loan",
                &words::loan_terms(EN),
                "Card",
                Handler::Open(format!("{page}/loan")),
            );
        }
        let menu = menu
            .own(
                "edit",
                &words::edit_account_title(EN),
                "Pencil",
                Handler::Open(format!("{page}/edit")),
            )
            .own(
                "currency",
                &words::menu_currency(EN),
                "Coin",
                Handler::Open(format!("{page}/currency")),
            )
            .own(
                "checkpoint",
                &words::menu_checkpoint(EN),
                "CheckCircle",
                Handler::Open(format!("{page}/checkpoint")),
            )
            .own(
                "archive",
                &archive_label,
                archive_icon,
                Handler::Act(archive_act),
            )
            .trash(trash_handler)
            .build();

        let mut about = vec![account_type_label(&acc.account_type), acc.currency.clone()];
        if archived {
            about.insert(0, words::archived_chip(EN));
        }

        let today = b.door.today();
        let mut blocks_out = if loan::is_loan(&acc.account_type) {
            match loan::top(b, &self.id, &self.extra) {
                Ok(top) => top,
                Err(refused) => {
                    return room(wire::RoomKind::PushedPage, &self.key())
                        .title(&words::accounts_title(EN))
                        .back(&mut b.sel, &words::title(EN))
                        .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                        .build();
                }
            }
        } else {
            vec![blocks::figure(
                &words::account_balance_label(EN),
                &fmt_minor(balance, &acc.currency),
                &words::txn_count(EN, u64::try_from(line_count).unwrap_or(0)),
                wire::RoomTone::Neutral,
            )]
        };

        if let Statement::Off(gap) = &statement {
            let row = blocks::row(
                &mut b.sel,
                "statement/days",
                &gap.words(&acc.currency, &today),
                Handler::Open(format!("{page}/statement/{}", gap.day)),
            )
            .meta(&words::statement_days_row(EN))
            .chevron()
            .into_block();
            blocks_out.push(
                blocks::section(&mut b.sel, "section/statement", "")
                    .block(row)
                    .into_block(),
            );
        }

        match goal::aside_row(b, &acc.id, balance, &acc.currency) {
            Ok(row) => blocks_out.extend(row),
            Err(refused) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::accounts_title(EN))
                    .back(&mut b.sel, &words::title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        }

        if !checkpoints.is_empty() {
            let cp_rows: Vec<wire::RoomBlock> = checkpoints
                .iter()
                .map(|cp| {
                    blocks::still_row(
                        &mut b.sel,
                        &format!("cp/{}", cp.day),
                        &crate::kit::civil::short(EN, &cp.day, &today),
                    )
                    .amount(
                        &fmt_minor(cp.balance_minor, &acc.currency),
                        wire::RoomTone::Neutral,
                    )
                    .into_block()
                })
                .collect();
            blocks_out.push(
                blocks::section(
                    &mut b.sel,
                    "section/checkpoints",
                    &words::account_checkpoints_heading(EN),
                )
                .blocks(cp_rows)
                .into_block(),
            );
        }

        if !txns.is_empty() {
            let txn_rows: Vec<wire::RoomBlock> = txns
                .iter()
                .map(|t| {
                    dated_look(
                        &mut b.sel,
                        &format!("txn/{}", t.id),
                        t,
                        Handler::Open(format!("money/txn/{}", t.id)),
                        &today,
                    )
                    .into_block()
                })
                .collect();
            blocks_out.push(
                blocks::section(
                    &mut b.sel,
                    "section/txns",
                    &words::account_recent_heading(EN),
                )
                .blocks(txn_rows)
                .into_block(),
            );
        }

        room(wire::RoomKind::PushedPage, &self.key())
            .title(&acc.title)
            .subtitle(&about.join(" · "))
            .back(&mut b.sel, &words::accounts_title(EN))
            .menu_key(&mut b.sel, "key/menu", &shared::menu_more(EN), menu)
            .ready(blocks_out)
            .build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if tag == "extra"
            && let Input::Text(typed) = input
        {
            self.extra = TypedMoney::typed(typed);
        }
        Outcome::default()
    }
}

/// The transactions between the last statement that agrees and the one that does not.
struct StatementDays {
    account: String,
    day: String,
}

impl StatementDays {
    fn content(&self, b: &mut Build<'_>) -> Result<Vec<wire::RoomBlock>, String> {
        let acc = b
            .run(
                &reads::ACCOUNT_BY_ID,
                &Args::new().text("id", &self.account),
            )
            .map_err(|refused| refused.0)?
            .rows
            .into_iter()
            .next()
            .ok_or_else(|| shared::read_failed(EN))?;
        let balance = balance_of(b, &acc)?;
        let today = b.door.today();
        let gap = match statement_of(b, &acc, balance, Some(&self.day))? {
            Statement::Off(gap) => gap,
            Statement::None => return Ok(vec![blocks::quiet(&words::statement_none(EN))]),
            Statement::Matches(day) => {
                return Ok(vec![blocks::quiet(&fill(
                    &words::statement_matches(EN),
                    &[("day", &day)],
                ))]);
            }
        };
        let from = crate::kit::civil::plus_days(&gap.since, 1).unwrap_or_default();
        let rows: Vec<wire::RoomBlock> = read_all_pages(
            b,
            &reads::ACCOUNT_ACTIVITY_FILTERED,
            Args::new()
                .day(
                    "from_day",
                    if from.is_empty() { "0001-01-01" } else { &from },
                )
                .day("to_day", &gap.day)
                .text("account_id", &self.account)
                .text("category_id", "")
                .int("pending_only", 0)
                .int("uncategorized_only", 0)
                .int("transfers_only", 0)
                .text("title", ""),
        )
        .map_err(|refused| refused.0)?
        .iter()
        .map(|txn| {
            dated_look(
                &mut b.sel,
                &format!("txn/{}", txn.id),
                txn,
                Handler::Open(format!("money/txn/{}", txn.id)),
                &today,
            )
            .into_block()
        })
        .collect();
        let said = fill(
            &words::statement_days_body(EN),
            &[
                (
                    "day",
                    &crate::kit::civil::short_in_line(EN, &gap.day, &today),
                ),
                ("stated", &fmt_minor(gap.stated, &acc.currency)),
                ("here", &fmt_minor(gap.here, &acc.currency)),
            ],
        );
        let mut content = vec![blocks::prose(&said)];
        if rows.is_empty() {
            content.push(blocks::quiet(&words::statement_days_empty(EN)));
        } else {
            content.push(
                blocks::section(
                    &mut b.sel,
                    "section/txns",
                    &crate::kit::civil::days(
                        EN,
                        if from.is_empty() { &gap.day } else { &from },
                        &gap.day,
                        &today,
                    ),
                )
                .blocks(rows)
                .into_block(),
            );
        }
        Ok(content)
    }
}

impl RoomScreen for StatementDays {
    fn key(&self) -> String {
        format!("money/account/{}/statement/{}", self.account, self.day)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let content = self.content(b);
        let page = room(wire::RoomKind::PushedPage, &self.key())
            .title(&words::statement_days_title(EN))
            .back(&mut b.sel, &words::accounts_title(EN));
        match content {
            Ok(content) => page.ready(content).build(),
            Err(why) => page
                .failed(&mut b.sel, &why, &shared::kit_retry(EN))
                .build(),
        }
    }
}

struct CurrencyRoom {
    id: String,
    held: String,
    wanted: Option<String>,
}

impl CurrencyRoom {
    fn new(id: &str, held: &str) -> Self {
        Self {
            id: id.to_owned(),
            held: held.to_owned(),
            wanted: None,
        }
    }

    fn row(sel: &mut Sel, code: &str, name: &str, held: bool) -> wire::RoomBlock {
        blocks::row(
            sel,
            &format!("currency/{code}"),
            name,
            Handler::Tag(format!("currency:pick:{code}")),
        )
        .trailing(code, wire::RoomTone::Neutral)
        .selected(held)
        .into_block()
    }
}

impl RoomScreen for CurrencyRoom {
    fn key(&self) -> String {
        if self.id == ADDED_ACCOUNT {
            format!("{NEW_ACCOUNT}/currency/{}", self.held)
        } else {
            format!("money/account/{}/currency", self.id)
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let title = if self.id == ADDED_ACCOUNT {
            words::field_currency(EN)
        } else {
            words::currency_title(EN)
        };
        let sheet = room(wire::RoomKind::Sheet, &self.key())
            .title(&title)
            .back_from(b, &words::title(EN));
        if self.id != ADDED_ACCOUNT {
            match b.run(&reads::ACCOUNT_BY_ID, &Args::new().text("id", &self.id)) {
                Ok(answer) => match answer.rows.into_iter().next() {
                    Some(account) => self.held = account.currency,
                    None => {
                        return sheet
                            .ready(vec![blocks::empty(
                                glyph("Coin", "app.money"),
                                &words::account_not_found(EN),
                                None,
                            )])
                            .build();
                    }
                },
                Err(refused) => {
                    return sheet
                        .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                        .build();
                }
            }
        }
        if let Some(wanted) = &self.wanted {
            let title = fill(&words::currency_confirm_title(EN), &[("currency", wanted)]);
            let confirm = blocks::confirm(
                &mut b.sel,
                Confirm {
                    class: wire::RoomConfirmClass::Outlined,
                    title: &title,
                    body: &fill(&words::currency_confirm_body(EN), &[("currency", wanted)]),
                    warning: "",
                    confirm_label: &words::currency_confirm_action(EN),
                    confirm: Handler::Tag("currency:apply".to_owned()),
                    cancel_label: &shared::kit_cancel(EN),
                    cancel: Handler::Tag("currency:back".to_owned()),
                },
            );
            return room(wire::RoomKind::Sheet, &self.key())
                .title(&title)
                .ready(vec![confirm])
                .build();
        }

        let used = match currencies(b) {
            Ok(used) => used,
            Err(refused) => {
                return sheet
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let mut first: Vec<String> = Vec::new();
        for code in used.into_iter().chain([b.door.currency()]) {
            if !first.contains(&code) {
                first.push(code);
            }
        }
        let term =
            b.ui.fields
                .value("search")
                .unwrap_or("")
                .trim()
                .to_lowercase();
        let search = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "search",
            "",
            wire::RoomTextKind::Search,
            "",
            60,
        )
        .hint(&words::currency_search(EN))
        .build();
        let mut content = vec![form::form(vec![search], Vec::new(), Save::None)];
        let found = |code: &str, name: &str| {
            code.to_lowercase().starts_with(&term) || name.to_lowercase().contains(&term)
        };
        let sel = &mut b.sel;
        let firsts: Vec<wire::RoomBlock> = first
            .iter()
            .filter_map(|code| Some((code.as_str(), currency_name(code)?)))
            .filter(|(code, name)| found(code, name))
            .map(|(code, name)| Self::row(sel, code, name, code == self.held))
            .collect();
        let mut by_name = CURRENCY_CODES.to_vec();
        by_name.sort_unstable_by_key(|(_, name)| *name);
        let rest: Vec<wire::RoomBlock> = by_name
            .iter()
            .filter(|(code, name)| !first.iter().any(|held| held == code) && found(code, name))
            .map(|(code, name)| Self::row(sel, code, name, *code == self.held))
            .collect();
        if firsts.is_empty() && rest.is_empty() {
            content.push(blocks::no_match(
                "app.money",
                b.ui.fields.value("search").unwrap_or("").trim(),
            ));
        }
        for (id, heading, rows) in [
            ("section/first", String::new(), firsts),
            ("section/rest", words::currency_all(EN), rest),
        ] {
            if !rows.is_empty() {
                content.push(
                    blocks::section(&mut b.sel, id, &heading)
                        .blocks(rows)
                        .into_block(),
                );
            }
        }
        sheet.ready(content).build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if let Some(code) = tag.strip_prefix("currency:pick:") {
            if self.id == ADDED_ACCOUNT {
                return Outcome::answer(code);
            }
            if code == self.held {
                return Outcome::pop();
            }
            self.wanted = Some(code.to_owned());
            return Outcome::default();
        }
        match (tag, self.wanted.take()) {
            ("currency:apply", Some(wanted)) => {
                match e.door.act(&Act::new(
                    "account.edit/currency",
                    json!({ "id": self.id, "currency": wanted }),
                )) {
                    Ok(done) => Outcome {
                        nav: super::screen::Nav::Pop,
                        ..Outcome::done(&words::currency_changed(EN), done.undo)
                    },
                    Err(refused) => Outcome::refuse(&refused.0),
                }
            }
            _ => Outcome::default(),
        }
    }
}

struct CheckpointForm {
    edit: AmountEdit,
    id: String,
    fields: Fields,
    balance_minor: i64,
    currency: String,
    loaded: bool,
    dirty: bool,
    drafted: bool,
    date_error: Option<String>,
}

impl CheckpointForm {
    fn new(id: String) -> Self {
        Self {
            edit: AmountEdit::default(),
            id,
            fields: Fields::default(),
            balance_minor: 0,
            currency: String::new(),
            loaded: false,
            dirty: false,
            drafted: false,
            date_error: None,
        }
    }

    fn persist_draft(&mut self, door: &dyn Door) {
        let Some(key) = draft_key_for(door, "checkpoint") else {
            return;
        };
        let day = self.fields.get_or("day", "").value().trim().to_owned();
        let route = self.key();
        let record = json!({
            "v": 1,
            "kind": "checkpoint",
            "fields": {
                "route": route,
                "account_id": self.id,
                "balance_minor": self.balance_minor,
                "amount_edit": self.edit,
                "day": day,
            },
            "saved_at": door.now_ms(),
        });
        self.drafted = door.device_put(&key, &record.to_string()).is_ok();
    }

    fn clear_draft(&mut self, door: &dyn Door) {
        if let Some(key) = draft_key_for(door, "checkpoint") {
            let _ = door.device_delete(&key);
        }
        self.drafted = false;
    }
}

impl RoomScreen for CheckpointForm {
    fn key(&self) -> String {
        format!("money/account/{}/checkpoint", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if !self.loaded {
            self.loaded = true;
            self.fields.set_str("day", &b.door.today());
            if let Some(key) = draft_key_for(b.door, "checkpoint")
                && let Some(raw) = b.door.device_get(&key)
                && let Ok(value) = serde_json::from_str::<Value>(&raw)
                && value.get("v").and_then(Value::as_i64) == Some(1)
                && value.get("kind").and_then(Value::as_str) == Some("checkpoint")
                && let Some(fields) = value.get("fields").and_then(Value::as_object)
                && fields.get("account_id").and_then(Value::as_str) == Some(self.id.as_str())
            {
                if let Some(day) = fields.get("day").and_then(Value::as_str) {
                    self.fields.set_str("day", day);
                }
                self.edit = AmountEdit::restored(&value["fields"]);
                if let Some(balance) = fields.get("balance_minor").and_then(Value::as_i64) {
                    self.balance_minor = balance;
                }
                self.dirty = true;
                self.drafted = true;
            }
        }
        let currency = match b.run(&reads::ACCOUNT_BY_ID, &Args::new().text("id", &self.id)) {
            Ok(answer) => match answer.rows.into_iter().next() {
                Some(account) => account.currency,
                None => {
                    return room(wire::RoomKind::Sheet, &self.key())
                        .title(&words::checkpoint_title(EN))
                        .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                        .build();
                }
            },
            Err(refused) => {
                return room(wire::RoomKind::Sheet, &self.key())
                    .title(&words::checkpoint_title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        self.currency.clone_from(&currency);
        let amt = self.edit.field(
            &mut b.sel,
            "balance",
            &words::account_balance_label(EN),
            self.balance_minor,
            &currency,
            &fmt_minor(self.balance_minor, &currency),
        );
        let day_value = self
            .fields
            .get_or("day", &b.door.today())
            .value()
            .to_owned();
        let mut day = form::moment(
            &mut b.sel,
            b.door,
            "day",
            &words::field_date(EN),
            form::When::Day(&day_value),
        );
        if let Some(err) = &self.date_error {
            day = day.error(err);
        }
        let save = Save::Explicit(form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_save(EN),
                save: Handler::Tag("save".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Tag("cancel".to_owned()),
                save_enabled: self.edit.valid(),
                dirty: self.dirty,
                drafted: self.drafted,
            },
        ));
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::checkpoint_title(EN))
            .ready(vec![form::ready_to_type(
                form::form(vec![amt.build(), day.build()], Vec::new(), save),
                true,
            )])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match tag {
            "balance" => {
                if let Some(minor) = self.edit.read(input, &self.currency) {
                    self.balance_minor = minor;
                }
                self.dirty = true;
                self.persist_draft(e.door);
                Outcome::default()
            }
            "day" => {
                if let Input::Moment(text) | Input::Text(text) = input {
                    self.fields.set_str("day", text);
                    self.date_error = (!valid_civil_day(text)).then(|| shared::date_invalid(EN));
                    self.dirty = true;
                    self.persist_draft(e.door);
                }
                Outcome::default()
            }
            "cancel" => {
                self.clear_draft(e.door);
                Outcome::pop()
            }
            "save" if self.edit.valid() => {
                let day = self.fields.get_or("day", "").value().trim().to_owned();
                if !valid_civil_day(&day) {
                    self.date_error = Some(shared::date_invalid(EN));
                    return Outcome::default();
                }
                match e.door.act(&Act::new(
                    "checkpoint.add",
                    json!({
                        "account_id": self.id,
                        "day": day,
                        "balance": money_input::decimal(self.balance_minor, &self.currency),
                    }),
                )) {
                    Ok(done) => {
                        self.clear_draft(e.door);
                        Outcome {
                            nav: super::screen::Nav::Pop,
                            status: Some(super::screen::Status {
                                sentence: words::checkpoint_saved(EN),
                                undo: done.undo,
                                refused: false,
                                seq: 0,
                            }),
                            ..Outcome::default()
                        }
                    }
                    Err(refused) => Outcome::refuse(&refused.0),
                }
            }
            _ => Outcome::default(),
        }
    }
}

struct BudgetsRoom;

impl BudgetsRoom {
    fn content(b: &mut Build<'_>) -> Result<Vec<wire::RoomBlock>, super::door::Refused> {
        let (year, month) = current_ym(b.door);
        let month_key = ym_string(year, month);
        let (from_day, to_day) = month_bounds(year, month);
        let budgets = read_all_pages(
            b,
            &reads::BUDGETS_FOR_MONTH,
            Args::new().text("month", &month_key),
        )?;
        if budgets.is_empty() {
            return Ok(vec![blocks::empty(
                glyph("Sliders", "app.money"),
                &words::budgets_empty_body(EN),
                None,
            )]);
        }
        let window = Args::new()
            .text("account", "")
            .text("from_day", &from_day)
            .text("to_day", &to_day);
        let totals = category_totals(b, &window)?;
        let mut rows = Vec::with_capacity(budgets.len());
        for bg in &budgets {
            let spent = totals
                .get(&bg.category_id)
                .and_then(|group| group.get(&bg.currency))
                .map_or(0, |amount| amount.saturating_neg().max(0));
            let tone = if spent > bg.amount_minor {
                wire::RoomTone::Warning
            } else {
                wire::RoomTone::Neutral
            };
            let mut row = blocks::row(
                &mut b.sel,
                &format!("budget/{}/{}", bg.category_id, bg.currency),
                &bg.category_title,
                Handler::Open(format!(
                    "{BUDGET}/{}/{month_key}/{}",
                    bg.category_id, bg.currency
                )),
            )
            .amount(&fmt_minor(spent, &bg.currency), tone)
            .plan(
                &fill(
                    &words::spending_of_budget(EN),
                    &[("amount", &fmt_minor(bg.amount_minor, &bg.currency))],
                ),
                u32::try_from(spent.saturating_mul(10_000) / bg.amount_minor.max(1))
                    .unwrap_or(u32::MAX),
            );
            if bg.carry {
                row = row.chips_inline().chip(blocks::chip(
                    &words::budget_carry(EN),
                    wire::RoomTone::Accent,
                ));
            }
            rows.push(row.into_block());
        }
        Ok(vec![
            blocks::section(&mut b.sel, "section/budgets", &month_title(year, month))
                .blocks(rows)
                .into_block(),
        ])
    }
}

impl RoomScreen for BudgetsRoom {
    fn key(&self) -> String {
        BUDGETS.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let content = Self::content(b);
        let page = room(wire::RoomKind::PushedPage, BUDGETS)
            .title(&words::more_plans(EN))
            .back(&mut b.sel, &words::title(EN));
        match content {
            Ok(mut content) => {
                content.insert(
                    0,
                    super::money_metrics::plans_switch(&mut b.sel, Plans::Budgets),
                );
                page.key(
                    &mut b.sel,
                    "key/add",
                    wire::RoomKeyRole::Add,
                    "Plus",
                    &words::budget_new(EN),
                    Handler::Open(NEW_BUDGET.to_owned()),
                )
                .ready(content)
                .build()
            }
            Err(refused) => page
                .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                .build(),
        }
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        super::money_metrics::plans_swap(tag, input, Plans::Budgets).unwrap_or_default()
    }
}

struct RulesRoom {
    /// The new-rule sheet the header's + opens, rather than the list.
    adding: bool,
    fields: Fields,
    match_kind: String,
    category_id: String,
    loaded: bool,
    dirty: bool,
    drafted: bool,
}

impl Default for RulesRoom {
    fn default() -> Self {
        Self {
            adding: false,
            fields: Fields::default(),
            match_kind: "contains".to_owned(),
            category_id: String::new(),
            loaded: false,
            dirty: false,
            drafted: false,
        }
    }
}

impl RulesRoom {
    fn persist_draft(&mut self, door: &dyn Door) {
        let Some(key) = draft_key_for(door, "rule") else {
            return;
        };
        let text = self.fields.get_or("text", "").value().trim().to_owned();
        let display = self.fields.get_or("display", "").value().trim().to_owned();
        if text.is_empty() && display.is_empty() {
            let _ = door.device_delete(&key);
            self.drafted = false;
            return;
        }
        let record = json!({
            "v": 1,
            "kind": "rule",
            "fields": {
                "route": NEW_RULE,
                "text": text,
                "display": display,
                "match": self.match_kind,
                "category_id": self.category_id,
            },
            "saved_at": door.now_ms(),
        });
        self.drafted = door.device_put(&key, &record.to_string()).is_ok();
    }

    fn restore_draft(&mut self, door: &dyn Door, categories: &[reads::CategoryRow]) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        let Some(key) = draft_key_for(door, "rule") else {
            return;
        };
        let Some(raw) = door.device_get(&key) else {
            return;
        };
        let Ok(value) = serde_json::from_str::<Value>(&raw) else {
            return;
        };
        if value.get("v").and_then(Value::as_i64) != Some(1)
            || value.get("kind").and_then(Value::as_str) != Some("rule")
        {
            return;
        }
        let Some(fields) = value.get("fields").and_then(Value::as_object) else {
            return;
        };
        if fields.get("route").and_then(Value::as_str) != Some(NEW_RULE) {
            return;
        }
        if let Some(text) = fields.get("text").and_then(Value::as_str) {
            self.fields.set_str("text", text);
        }
        if let Some(display) = fields.get("display").and_then(Value::as_str) {
            self.fields.set_str("display", display);
        }
        if let Some(matcher) = fields.get("match").and_then(Value::as_str)
            && centraid_vault::lookups::RuleMatchMode::CODES.contains(&matcher)
        {
            self.match_kind = matcher.to_owned();
        }
        if let Some(category) = fields.get("category_id").and_then(Value::as_str)
            && categories.iter().any(|row| row.id == category)
        {
            self.category_id = category.to_owned();
        }
        self.drafted = !self.fields.get_or("text", "").value().trim().is_empty()
            || !self.fields.get_or("display", "").value().trim().is_empty();
        self.dirty = self.drafted;
    }

    fn clear_draft(&mut self, door: &dyn Door) {
        if let Some(key) = draft_key_for(door, "rule") {
            let _ = door.device_delete(&key);
        }
        self.drafted = false;
    }

    fn add_sheet(&mut self, b: &mut Build<'_>, categories: &[reads::CategoryRow]) -> wire::Room {
        let match_field = form::choice(
            &mut b.sel,
            "match",
            &words::field_rule_match(EN),
            wire::RoomChoiceStyle::Menu,
            match_options(&self.match_kind),
        );
        let text_field = form::text(
            &mut b.sel,
            &mut self.fields,
            "text",
            &words::field_rule_text(EN),
            wire::RoomTextKind::Line,
            "",
            MAX_TEXT,
        )
        .required();
        let display_field = form::text(
            &mut b.sel,
            &mut self.fields,
            "display",
            &words::field_rule_display(EN),
            wire::RoomTextKind::Line,
            "",
            MAX_TEXT,
        );
        let cat_field = category_field(
            &mut b.sel,
            "category",
            categories,
            &self.category_id,
            &words::choose_category(EN),
        );
        let save = Save::Explicit(form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_save(EN),
                save: Handler::Tag("rule:add".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Tag("cancel".to_owned()),
                save_enabled: !self.fields.get_or("text", "").value().trim().is_empty()
                    && !self.category_id.is_empty(),
                dirty: self.dirty,
                drafted: self.drafted,
            },
        ));
        room(wire::RoomKind::Sheet, NEW_RULE)
            .title(&words::rule_add_heading(EN))
            .back(&mut b.sel, &words::rules_title(EN))
            .ready(vec![form::ready_to_type(
                form::stacked(form::form(
                    vec![
                        match_field.build(),
                        text_field.build(),
                        display_field.build(),
                        cat_field.build(),
                    ],
                    Vec::new(),
                    save,
                )),
                true,
            )])
            .build()
    }
}

fn match_options(selected: &str) -> Vec<wire::RoomOption> {
    use centraid_vault::lookups::RuleMatchMode;
    let mut modes = RuleMatchMode::ALL;
    modes.sort_by_key(|mode| *mode != RuleMatchMode::Contains);
    modes
        .into_iter()
        .map(|mode| {
            let label = match mode {
                RuleMatchMode::Contains => words::match_contains(EN),
                RuleMatchMode::Is => words::match_is(EN),
                RuleMatchMode::Matches => words::match_matches(EN),
            };
            blocks::option(mode.as_str(), &label, selected == mode.as_str())
        })
        .collect()
}

/// "contains · files under Groceries · shown as Market Fresh · amount limits": the rule in words,
/// after its bank text.
fn rule_meta(rule: &reads::RuleRow) -> String {
    use centraid_vault::lookups::RuleMatchMode;
    let mut parts = vec![match RuleMatchMode::parse(&rule.match_mode) {
        Some(RuleMatchMode::Is) => words::rule_mode_is(EN),
        Some(RuleMatchMode::Matches) => words::rule_mode_matches(EN),
        Some(RuleMatchMode::Contains) | None => words::rule_mode_contains(EN),
    }];
    if let Some(category_title) = rule.category_title.as_deref() {
        parts.push(fill(
            &words::rule_files_under(EN),
            &[("category", category_title)],
        ));
    }
    if let Some(name) = rule.display_name.as_deref().filter(|name| !name.is_empty()) {
        parts.push(fill(&words::rule_shown_as(EN), &[("name", name)]));
    }
    if let Some(currency) = &rule.amount_currency {
        parts.push(format!("{} · {currency}", words::rule_amount_limits(EN)));
    }
    parts.join(" · ")
}

fn engine_rule(rule: &reads::RuleRow) -> centraid_vault::commands::rule::Rule {
    centraid_vault::commands::rule::Rule {
        id: rule.id.clone(),
        scope: rule.scope.clone(),
        enabled: rule.enabled,
        kind: rule.match_mode.clone(),
        text: String::new(),
        min: rule.min_minor,
        max: rule.max_minor,
        account: rule.account_id.clone(),
        amount_currency: None,
        category: None,
        display_name: None,
        action_json: None,
        position: rule.position,
    }
}

fn sort_by_priority(rules: &mut [reads::RuleRow]) {
    rules.sort_by(|a, b| engine_rule(a).by_priority(&engine_rule(b)));
}

fn rules_in_order(
    b: &mut Build<'_>,
    categories: &[reads::CategoryRow],
) -> Result<Vec<reads::RuleRow>, String> {
    let mut rules = Vec::new();
    for cat in categories {
        rules.extend(
            read_all_pages(
                b,
                &reads::RULES_BY_CATEGORY,
                Args::new().text("category", &cat.id),
            )
            .map_err(|refused| refused.0)?,
        );
    }
    sort_by_priority(&mut rules);
    Ok(rules)
}

impl RoomScreen for RulesRoom {
    fn key(&self) -> String {
        if self.adding { NEW_RULE } else { RULES }.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let categories = match read_all_app_pages(b, &reads::CATEGORIES) {
            Ok(rows) => rows,
            Err(_) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::rules_title(EN))
                    .back(&mut b.sel, &words::categories_title(EN))
                    .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                    .build();
            }
        };
        if self.adding {
            self.restore_draft(b.door, &categories);
            return self.add_sheet(b, &categories);
        }

        let all_rules = match rules_in_order(b, &categories) {
            Ok(rows) => rows,
            Err(refused) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::rules_title(EN))
                    .back(&mut b.sel, &words::categories_title(EN))
                    .failed(&mut b.sel, &refused, &shared::kit_retry(EN))
                    .build();
            }
        };

        let mut blocks_out = Vec::new();
        if all_rules.is_empty() {
            blocks_out.push(blocks::empty(
                glyph("List", "app.money"),
                &words::rules_empty_body(EN),
                None,
            ));
        } else {
            let rows: Vec<wire::RoomBlock> = all_rules
                .iter()
                .map(|r| {
                    let meta = rule_meta(r);
                    let menu = ItemMenu::new(&mut b.sel, &format!("rule/{}/menu", r.id), &r.id)
                        .own(
                            "edit",
                            &words::menu_edit(EN),
                            "Pencil",
                            Handler::Open(format!("money/rule/{}/edit", r.id)),
                        )
                        .build();
                    blocks::row(
                        &mut b.sel,
                        &format!("rule/{}", r.id),
                        &r.match_text,
                        Handler::Open(format!("money/rule/{}/edit", r.id)),
                    )
                    .title_mono()
                    .meta(&meta)
                    .menu(menu)
                    .swipe(
                        &mut b.sel,
                        &format!("rule/{}/delete", r.id),
                        &shared::kit_delete(EN),
                        Handler::Act(Act::new("rule.delete", json!({ "id": r.id }))),
                    )
                    .into_block()
                })
                .collect();
            blocks_out.push(
                blocks::section(&mut b.sel, "section/rules", "")
                    .blocks(rows)
                    .into_block(),
            );
            let mut apply = blocks::action(
                &mut b.sel,
                "rules/apply",
                &words::apply_rules(EN),
                "",
                Handler::Act(Act::new("rule.apply", json!({}))),
            );
            apply.tonal = true;
            blocks_out.push(blocks::action_stack(vec![apply]));
        }

        room(wire::RoomKind::PushedPage, RULES)
            .title(&words::rules_title(EN))
            .subtitle(&words::rules_count(EN, all_rules.len() as u64))
            .back(&mut b.sel, &words::more_categories_rules(EN))
            .key(
                &mut b.sel,
                "key/add",
                wire::RoomKeyRole::Add,
                "Plus",
                &words::rule_add_heading(EN),
                Handler::Open(NEW_RULE.to_owned()),
            )
            .ready(blocks_out)
            .build()
    }

    fn on_answer(&mut self, door: &dyn Door, answer: &str) {
        answer.clone_into(&mut self.category_id);
        self.dirty = true;
        self.persist_draft(door);
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match tag {
            "match" => {
                if let Input::Option(opt) = input {
                    self.match_kind = opt.clone();
                    self.dirty = true;
                    self.persist_draft(e.door);
                }
                Outcome::default()
            }
            "category" => Outcome::push(&pick_route(&self.category_id, false)),
            "text" | "display" => {
                if let Input::Text(text) = input {
                    self.fields.set_str(tag, text);
                    self.dirty = true;
                    self.persist_draft(e.door);
                }
                Outcome::default()
            }
            "cancel" => {
                self.clear_draft(e.door);
                Outcome::pop()
            }
            "rule:add" if self.category_id.is_empty() => {
                Outcome::refuse(&words::choose_category(EN))
            }
            "rule:add" => {
                let text = self.fields.get_or("text", "").value().trim().to_owned();
                let display = self.fields.get_or("display", "").value().trim().to_owned();
                let id = mint_uuid_v7(e.door.now_ms());
                let mut input = json!({
                    "id": id,
                    "match_mode": self.match_kind,
                    "match_text": text,
                    "category_id": self.category_id,
                });
                if !display.is_empty()
                    && let Some(obj) = input.as_object_mut()
                {
                    obj.insert("display_name".to_owned(), json!(display));
                }
                match e.door.act(&Act::new("rule.add", input)) {
                    Ok(done) => {
                        self.fields.set_str("text", "");
                        self.fields.set_str("display", "");
                        self.clear_draft(e.door);
                        let mut outcome = Outcome::done(&words::rule_saved(EN), done.undo);
                        outcome.nav = super::screen::Nav::Pop;
                        outcome
                    }
                    Err(refused) => Outcome::refuse(&refused.0),
                }
            }
            _ => Outcome::default(),
        }
    }
}

#[derive(Default)]
struct CategoriesRoom {
    /// The new-category sheet the header's + opens, rather than the list.
    adding: bool,
    group: String,
    fields: Fields,
    loaded: bool,
    dirty: bool,
    drafted: bool,
}

impl CategoriesRoom {
    fn persist_draft(&mut self, door: &dyn Door) {
        let Some(key) = draft_key_for(door, "category") else {
            return;
        };
        let name = self.fields.get_or("name", "").value().trim().to_owned();
        if name.is_empty() {
            let _ = door.device_delete(&key);
            self.drafted = false;
            return;
        }
        let record = json!({
            "v": 1,
            "kind": "category",
            "fields": { "route": NEW_CATEGORY, "name": name, "group": self.group },
            "saved_at": door.now_ms(),
        });
        self.drafted = door.device_put(&key, &record.to_string()).is_ok();
    }

    fn restore_draft(&mut self, door: &dyn Door) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        let Some(key) = draft_key_for(door, "category") else {
            return;
        };
        let Some(raw) = door.device_get(&key) else {
            return;
        };
        let Ok(value) = serde_json::from_str::<Value>(&raw) else {
            return;
        };
        if value.get("v").and_then(Value::as_i64) != Some(1)
            || value.get("kind").and_then(Value::as_str) != Some("category")
        {
            return;
        }
        let Some(fields) = value.get("fields").and_then(Value::as_object) else {
            return;
        };
        if fields.get("route").and_then(Value::as_str) != Some(NEW_CATEGORY) {
            return;
        }
        if let Some(name) = fields.get("name").and_then(Value::as_str) {
            self.fields.set_str("name", name);
            self.drafted = !name.trim().is_empty();
            self.dirty = self.drafted;
        }
        if let Some(group) = fields.get("group").and_then(Value::as_str) {
            group.clone_into(&mut self.group);
        }
    }

    fn clear_draft(&mut self, door: &dyn Door) {
        if let Some(key) = draft_key_for(door, "category") {
            let _ = door.device_delete(&key);
        }
        self.drafted = false;
    }

    fn add_sheet(&mut self, b: &mut Build<'_>) -> wire::Room {
        self.restore_draft(b.door);
        let name = form::text(
            &mut b.sel,
            &mut self.fields,
            "name",
            &words::field_category_name(EN),
            wire::RoomTextKind::Line,
            "",
            MAX_TEXT,
        )
        .required();
        let typed = self.fields.value("name").unwrap_or("").to_owned();
        let (name, free) = super::naming::judged(b, "category", &typed, None, name);
        let categories = read_all_app_pages(b, &reads::CATEGORIES).unwrap_or_default();
        let mut groups = vec![blocks::option(
            "",
            &words::category_no_group(EN),
            self.group.is_empty(),
        )];
        groups.extend(
            category_groups(&categories)
                .into_iter()
                .filter_map(|(group, _)| group)
                .map(|group| blocks::option(&group.id, &group.title, group.id == self.group)),
        );
        let group = form::choice(
            &mut b.sel,
            "group",
            &words::field_category_group(EN),
            wire::RoomChoiceStyle::Menu,
            groups,
        );
        let save = Save::Explicit(form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_save(EN),
                save: Handler::Tag("category:add".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Tag("cancel".to_owned()),
                save_enabled: free && !typed.trim().is_empty(),
                dirty: self.dirty,
                drafted: self.drafted,
            },
        ));
        room(wire::RoomKind::Sheet, NEW_CATEGORY)
            .title(&words::category_add_heading(EN))
            .back(&mut b.sel, &words::categories_title(EN))
            .ready(vec![form::ready_to_type(
                form::form(vec![name.build(), group.build()], Vec::new(), save),
                true,
            )])
            .build()
    }
}

type CategoryGroup<'a> = (Option<&'a reads::CategoryRow>, Vec<&'a reads::CategoryRow>);

fn group_title(group: Option<&reads::CategoryRow>) -> String {
    group.map_or_else(|| words::category_no_group(EN), |group| group.title.clone())
}

/// Categories as the boards group them: one group per parent, in title order, then the
/// categories with neither parent nor children under "No group".
fn category_groups(categories: &[reads::CategoryRow]) -> Vec<CategoryGroup<'_>> {
    let is_parent = |id: &str| {
        categories
            .iter()
            .any(|c| c.parent_id.as_deref() == Some(id))
    };
    let mut groups: Vec<CategoryGroup<'_>> = categories
        .iter()
        .filter(|c| c.parent_id.is_none() && is_parent(&c.id))
        .map(|parent| {
            let members = categories
                .iter()
                .filter(|c| c.parent_id.as_deref() == Some(parent.id.as_str()))
                .collect();
            (Some(parent), members)
        })
        .collect();
    let loose: Vec<&reads::CategoryRow> = categories
        .iter()
        .filter(|c| {
            c.parent_id
                .as_deref()
                .is_none_or(|p| !categories.iter().any(|o| o.id == p))
                && !is_parent(&c.id)
        })
        .collect();
    if !loose.is_empty() {
        groups.push((None, loose));
    }
    groups
}

impl RoomScreen for CategoriesRoom {
    fn key(&self) -> String {
        if self.adding {
            NEW_CATEGORY
        } else {
            CATEGORIES
        }
        .to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if self.adding {
            return self.add_sheet(b);
        }
        let categories = match read_all_app_pages(b, &reads::CATEGORIES) {
            Ok(rows) => rows,
            Err(refused) => {
                return room(wire::RoomKind::PushedPage, CATEGORIES)
                    .title(&words::categories_title(EN))
                    .back(&mut b.sel, &words::more_categories_rules(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };

        let mut blocks_out = Vec::new();
        if categories.is_empty() {
            blocks_out.push(blocks::empty(
                glyph("Tag", "app.money"),
                &words::categories_empty_body(EN),
                None,
            ));
        }
        for (index, (group, members)) in category_groups(&categories).into_iter().enumerate() {
            let rows: Vec<wire::RoomBlock> = members
                .iter()
                .map(|c| {
                    let menu = ItemMenu::new(&mut b.sel, &format!("cat/{}/menu", c.id), &c.id)
                        .own(
                            "rename",
                            &naming_words::rename(EN),
                            "Pencil",
                            Handler::Open(super::naming::rename_route(&c.id)),
                        )
                        .own(
                            "merge",
                            &words::menu_merge(EN),
                            "GitBranch",
                            Handler::Open(format!("money/category/{}/merge", c.id)),
                        )
                        .delete(Handler::Open(format!("money/category/{}/delete", c.id)))
                        .build();
                    blocks::still_row(&mut b.sel, &format!("cat/{}", c.id), &c.title)
                        .mark(blocks::tinted_glyph_mark(
                            category_icon(&c.id),
                            category_hue(&c.id),
                        ))
                        .menu_key(menu)
                        .into_block()
                })
                .collect();
            let mut section = blocks::section(
                &mut b.sel,
                &format!("section/group/{index}"),
                &group_title(group),
            )
            .style(wire::RoomSectionStyle::Eyebrow)
            .blocks(rows);
            if let Some(group) = group {
                let rename = blocks::action(
                    &mut b.sel,
                    &format!("group/{}/rename", group.id),
                    &naming_words::rename(EN),
                    "",
                    Handler::Open(super::naming::rename_route(&group.id)),
                );
                section = section.trailing(rename);
            }
            blocks_out.push(section.into_block());
        }

        room(wire::RoomKind::PushedPage, CATEGORIES)
            .title(&words::categories_title(EN))
            .back(&mut b.sel, &words::more_categories_rules(EN))
            .key(
                &mut b.sel,
                "key/add",
                wire::RoomKeyRole::Add,
                "Plus",
                &words::category_add_heading(EN),
                Handler::Open(NEW_CATEGORY.to_owned()),
            )
            .ready(blocks_out)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match tag {
            "name" => {
                if let Input::Text(text) = input {
                    self.fields.set_str("name", text);
                    self.dirty = true;
                    self.persist_draft(e.door);
                }
                Outcome::default()
            }
            "group" => {
                if let Input::Option(group) = input {
                    self.group.clone_from(group);
                    self.dirty = true;
                    self.persist_draft(e.door);
                }
                Outcome::default()
            }
            _ if tag == "cancel" || tag.starts_with("use:") => {
                self.clear_draft(e.door);
                Outcome::pop()
            }
            "category:add" => {
                let title = self.fields.get_or("name", "").value().trim().to_owned();
                let id = mint_uuid_v7(e.door.now_ms());
                let mut input = json!({ "id": id, "title": title });
                if !self.group.is_empty() {
                    input["parent_id"] = json!(self.group);
                }
                match e.door.act(&Act::new("category.add", input)) {
                    Ok(done) => {
                        self.fields.set_str("name", "");
                        self.clear_draft(e.door);
                        let mut outcome = Outcome::done(&done.sentence, done.undo);
                        outcome.nav = super::screen::Nav::Pop;
                        outcome
                    }
                    Err(refused) => Outcome::refuse(&refused.0),
                }
            }
            _ => Outcome::default(),
        }
    }
}

/// Deleting a category: what is filed under it stays, with no category.
struct CategoryDelete {
    id: String,
}

impl RoomScreen for CategoryDelete {
    fn key(&self) -> String {
        format!("money/category/{}/delete", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let read = b
            .run(&reads::CATEGORY_BY_ID, &Args::new().text("id", &self.id))
            .and_then(|answer| {
                let used = b.run(
                    &reads::CATEGORY_USE,
                    &Args::new().text("category", &self.id),
                )?;
                Ok(answer
                    .rows
                    .into_iter()
                    .next()
                    .zip(used.rows.into_iter().next()))
            });
        let Ok(Some((category, used))) = read else {
            return room(wire::RoomKind::Sheet, &self.key())
                .title(&words::categories_title(EN))
                .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                .build();
        };
        let title = fill(
            &words::category_delete_title(EN),
            &[("name", &category.title)],
        );
        let count = |n: i64| u64::try_from(n).unwrap_or_default();
        let mut body = Vec::new();
        if used.transactions > 0 {
            body.push(words::category_delete_moves(EN, count(used.transactions)));
        }
        if used.split > 0 {
            body.push(words::category_delete_split(EN, count(used.split)));
        }
        if used.budgets > 0 || used.rules > 0 {
            body.push(words::category_delete_plans(EN));
        }
        if body.is_empty() {
            body.push(words::category_delete_unused(EN));
        }
        let confirm = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Outlined,
                title: &title,
                body: &body.join(" "),
                warning: &shared::trash_cannot_undo(EN),
                confirm_label: &shared::kit_delete(EN),
                confirm: Handler::Tag("category:delete".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
            },
        );
        room(wire::RoomKind::Sheet, &self.key())
            .title(&title)
            .ready(vec![confirm])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag != "category:delete" {
            return Outcome::default();
        }
        let name = super::naming::title_of(e, &self.id);
        match e
            .door
            .act(&Act::new("category.delete", json!({ "id": self.id })))
        {
            Ok(_) => Outcome {
                nav: super::screen::Nav::Pop,
                ..Outcome::say(&fill(&words::category_deleted(EN), &[("name", &name)]))
            },
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

#[derive(Clone)]
struct RuleEditSnapshot {
    account_id: Option<String>,
    match_mode: String,
    match_text: String,
    min: Option<String>,
    max: Option<String>,
    category_id: String,
    display_name: Option<String>,
    position: f64,
}

struct RuleEditForm {
    id: String,
    loaded: bool,
    expected: Option<RuleEditSnapshot>,
    fields: Fields,
    match_kind: String,
    category_id: String,
    position: f64,
    earlier: Option<f64>,
    later: Option<f64>,
    dirty: bool,
}

impl RuleEditForm {
    fn new(id: String) -> Self {
        Self {
            id,
            loaded: false,
            expected: None,
            fields: Fields::default(),
            match_kind: "contains".to_owned(),
            category_id: String::new(),
            position: 0.0,
            earlier: None,
            later: None,
            dirty: false,
        }
    }
}

impl RoomScreen for RuleEditForm {
    fn key(&self) -> String {
        format!("money/rule/{}/edit", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let categories = match read_all_app_pages(b, &reads::CATEGORIES) {
            Ok(rows) => rows,
            Err(refused) => {
                return room(wire::RoomKind::Editor, &self.key())
                    .title(&words::rule_edit_title(EN))
                    .back(&mut b.sel, &words::rules_title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        if !self.loaded {
            let rule = match b.run(&reads::RULE_BY_ID, &Args::new().text("id", &self.id)) {
                Ok(answer) => answer.rows.into_iter().next(),
                Err(refused) => {
                    return room(wire::RoomKind::Editor, &self.key())
                        .title(&words::rule_edit_title(EN))
                        .back(&mut b.sel, &words::rules_title(EN))
                        .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                        .build();
                }
            };
            let Some(rule) = rule else {
                return room(wire::RoomKind::Editor, &self.key())
                    .title(&words::rule_edit_title(EN))
                    .back(&mut b.sel, &words::rules_title(EN))
                    .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                    .build();
            };
            if !centraid_vault::lookups::RuleMatchMode::CODES.contains(&rule.match_mode.as_str())
                || (rule.min_minor.is_some() || rule.max_minor.is_some())
                    && rule.amount_currency.is_none()
            {
                return room(wire::RoomKind::Editor, &self.key())
                    .title(&words::rule_edit_title(EN))
                    .back(&mut b.sel, &words::rules_title(EN))
                    .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                    .build();
            }
            self.fields.set_str("rule-text", &rule.match_text);
            self.fields.set_str(
                "rule-display",
                rule.display_name.as_deref().unwrap_or_default(),
            );
            self.match_kind.clone_from(&rule.match_mode);
            self.category_id = rule.category_id.clone().unwrap_or_default();
            self.position = rule.position;
            let bound = |value: Option<i64>| {
                value
                    .zip(rule.amount_currency.as_deref())
                    .map(|(minor, currency)| money_input::decimal(minor, currency))
            };
            self.expected = Some(RuleEditSnapshot {
                account_id: rule.account_id,
                match_mode: rule.match_mode,
                match_text: rule.match_text,
                min: bound(rule.min_minor),
                max: bound(rule.max_minor),
                category_id: rule.category_id.unwrap_or_default(),
                display_name: rule.display_name,
                position: rule.position,
            });
            self.loaded = true;
        }

        let mut order = match rules_in_order(b, &categories) {
            Ok(rows) => rows,
            Err(refused) => {
                return room(wire::RoomKind::Editor, &self.key())
                    .title(&words::rule_edit_title(EN))
                    .back(&mut b.sel, &words::rules_title(EN))
                    .failed(&mut b.sel, &refused, &shared::kit_retry(EN))
                    .build();
            }
        };
        if let Some(own) = order.iter_mut().find(|rule| rule.id == self.id) {
            own.position = self.position;
            own.match_mode.clone_from(&self.match_kind);
        }
        sort_by_priority(&mut order);
        let at = order
            .iter()
            .position(|rule| rule.id == self.id)
            .unwrap_or_default();
        let weight = order.get(at).map(|rule| engine_rule(rule).specificity());
        let peer = |index: Option<usize>| {
            index
                .and_then(|index| order.get(index))
                .filter(|rule| Some(engine_rule(rule).specificity()) == weight)
                .map(|rule| rule.position)
        };
        self.earlier = peer(at.checked_sub(1)).map(|next| {
            peer(at.checked_sub(2)).map_or(next - 1.0, |beyond| f64::midpoint(beyond, next))
        });
        self.later = peer(Some(at + 1)).map(|next| {
            peer(Some(at + 2)).map_or(next + 1.0, |beyond| f64::midpoint(next, beyond))
        });
        let ordinal = at + 1;

        let match_field = form::choice(
            &mut b.sel,
            "rule-match",
            &words::field_rule_match(EN),
            wire::RoomChoiceStyle::Menu,
            match_options(&self.match_kind),
        );
        let text = form::text(
            &mut b.sel,
            &mut self.fields,
            "rule-text",
            &words::field_rule_text(EN),
            wire::RoomTextKind::Line,
            "",
            MAX_TEXT,
        )
        .required();
        let display = form::text(
            &mut b.sel,
            &mut self.fields,
            "rule-display",
            &words::field_rule_display(EN),
            wire::RoomTextKind::Line,
            "",
            MAX_TEXT,
        );
        let category = category_field(
            &mut b.sel,
            "rule-category",
            &categories,
            &self.category_id,
            &words::choose_category(EN),
        );
        let mut blocks_out = vec![form::stacked(form::form(
            vec![
                match_field.build(),
                text.build(),
                display.build(),
                category.build(),
            ],
            Vec::new(),
            Save::Explicit(form::explicit(
                &mut b.sel,
                Explicit {
                    save_label: &shared::kit_save(EN),
                    save: Handler::Tag("rule/save".to_owned()),
                    cancel_label: &shared::kit_cancel(EN),
                    cancel: Handler::Tag("rule/cancel".to_owned()),
                    save_enabled: self.loaded
                        && !self
                            .fields
                            .get_or("rule-text", "")
                            .value()
                            .trim()
                            .is_empty()
                        && !self.category_id.is_empty(),
                    dirty: self.dirty,
                    drafted: false,
                },
            )),
        ))];
        blocks_out.push(
            blocks::section(
                &mut b.sel,
                "section/rule-order",
                &words::field_rule_position(EN),
            )
            .block(blocks::prose(&fill(
                &words::rule_position_line(EN),
                &[("position", &ordinal.to_string())],
            )))
            .block(blocks::round_actions(vec![
                blocks::action(
                    &mut b.sel,
                    "rule/position-up",
                    &words::rule_move_earlier(EN),
                    "ArrowUp",
                    Handler::Tag("rule:position-up".to_owned()),
                ),
                blocks::action(
                    &mut b.sel,
                    "rule/position-down",
                    &words::rule_move_later(EN),
                    "ArrowDown",
                    Handler::Tag("rule:position-down".to_owned()),
                ),
            ]))
            .into_block(),
        );
        let mut delete = blocks::destructive(
            &mut b.sel,
            "rule/delete",
            &words::rule_delete(EN),
            "",
            Handler::Act(Act::new("rule.delete", json!({ "id": self.id })).then_back()),
        );
        delete.link = true;
        blocks_out.push(blocks::action_stack(vec![delete]));
        room(wire::RoomKind::Editor, &self.key())
            .title(&words::rule_edit_title(EN))
            .subtitle(&words::rule_edit_subtitle(EN))
            .back(&mut b.sel, &words::rules_title(EN))
            .ready(blocks_out)
            .build()
    }

    fn on_answer(&mut self, _: &dyn Door, answer: &str) {
        self.dirty |= self.category_id != answer;
        answer.clone_into(&mut self.category_id);
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match tag {
            "rule-match" => {
                if let Input::Option(value) = input {
                    self.match_kind.clone_from(value);
                    self.dirty = true;
                }
                Outcome::default()
            }
            "rule-text" | "rule-display" => {
                if let Input::Text(value) = input {
                    self.fields.set_str(tag, value);
                    self.dirty = true;
                }
                Outcome::default()
            }
            "rule-category" => Outcome::push(&pick_route(&self.category_id, false)),
            "rule:position-up" => {
                if let Some(position) = self.earlier {
                    self.position = position;
                    self.dirty = true;
                }
                Outcome::default()
            }
            "rule:position-down" => {
                if let Some(position) = self.later {
                    self.position = position;
                    self.dirty = true;
                }
                Outcome::default()
            }
            "rule/cancel" => Outcome::pop(),
            "rule/save" => {
                let Some(expected) = self.expected.as_ref() else {
                    return Outcome::refuse(&shared::read_failed(EN));
                };
                let text = self
                    .fields
                    .get_or("rule-text", "")
                    .value()
                    .trim()
                    .to_owned();
                let display = self
                    .fields
                    .get_or("rule-display", "")
                    .value()
                    .trim()
                    .to_owned();
                let input = json!({
                    "id": self.id,
                    "match_mode": self.match_kind,
                    "match_text": text,
                    "category_id": self.category_id,
                    "display_name": if display.is_empty() { Value::Null } else { json!(display) },
                    "position": self.position,
                    "expected_current": {
                        "match_mode": expected.match_mode,
                        "match_text": expected.match_text,
                        "min": expected.min,
                        "account_id": expected.account_id,
                        "max": expected.max,
                        "category_id": expected.category_id,
                        "display_name": expected.display_name,
                        "position": expected.position,
                    },
                });
                match e.door.act(&Act::new("rule.edit", input)) {
                    Ok(done) if done.supersedes_undo => {
                        let mut outcome = Outcome::done(&words::rule_updated(EN), done.undo);
                        outcome.nav = super::screen::Nav::Pop;
                        outcome
                    }
                    Ok(_) => Outcome::pop(),
                    Err(refused) => Outcome::refuse(&refused.0),
                }
            }
            _ => Outcome::default(),
        }
    }
}

struct CategoryMergePick {
    id: String,
}

impl RoomScreen for CategoryMergePick {
    fn key(&self) -> String {
        format!("money/category/{}/merge", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let categories = match read_all_app_pages(b, &reads::CATEGORIES) {
            Ok(rows) => rows,
            Err(refused) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&words::categories_title(EN))
                    .back(&mut b.sel, &words::categories_title(EN))
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let Some(name) = categories
            .iter()
            .find(|c| c.id == self.id)
            .map(|c| c.title.clone())
        else {
            return room(wire::RoomKind::PushedPage, &self.key())
                .title(&words::categories_title(EN))
                .back(&mut b.sel, &words::categories_title(EN))
                .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                .build();
        };
        let others: Vec<reads::CategoryRow> = categories
            .into_iter()
            .filter(|category| category.id != self.id)
            .collect();
        let sections = category_sections(&mut b.sel, &others, None, |category| {
            Handler::Open(format!("money/category/{}/merge/{}", self.id, category.id))
        });
        room(wire::RoomKind::PushedPage, &self.key())
            .title(&fill(&words::category_merge_pick(EN), &[("name", &name)]))
            .back(&mut b.sel, &words::categories_title(EN))
            .ready(sections)
            .build()
    }
}

struct CategoryMergeConfirm {
    from: String,
    into: String,
    choices: BTreeMap<String, String>,
    carries: BTreeMap<String, bool>,
    conflicts: Vec<reads::BudgetConflict>,
}

fn possessive(name: &str) -> String {
    if name.ends_with('s') {
        format!("{name}’")
    } else {
        format!("{name}’s")
    }
}

impl RoomScreen for CategoryMergeConfirm {
    fn key(&self) -> String {
        format!("money/category/{}/merge/{}", self.from, self.into)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let from_name = match b.run(&reads::ENTITY_REF, &Args::new().text("id", &self.from)) {
            Ok(answer) => answer.rows.into_iter().next().map(|row| row.title),
            Err(_) => None,
        };
        let Some(from_name) = from_name else {
            return room(wire::RoomKind::Sheet, &self.key())
                .title(&words::category_merge_title(EN))
                .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                .build();
        };
        let into_name = match b.run(&reads::ENTITY_REF, &Args::new().text("id", &self.into)) {
            Ok(answer) => answer.rows.into_iter().next().map(|row| row.title),
            Err(_) => None,
        };
        let Some(into_name) = into_name else {
            return room(wire::RoomKind::Sheet, &self.key())
                .title(&words::category_merge_title(EN))
                .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                .build();
        };
        let title = fill(
            &words::category_merge_confirm_title(EN),
            &[("from", &from_name), ("into", &into_name)],
        );
        let body = fill(
            &words::category_merge_confirm_body(EN),
            &[("from", &from_name), ("into", &into_name)],
        );
        let conflicts = match read_all_currency_pages(
            b,
            &reads::BUDGET_CONFLICTS,
            Args::new()
                .text("source", &self.from)
                .text("destination", &self.into),
        ) {
            Ok(conflicts) => conflicts,
            Err(_) => {
                return room(wire::RoomKind::Sheet, &self.key())
                    .title(&words::category_merge_title(EN))
                    .failed(&mut b.sel, &shared::read_failed(EN), &shared::kit_retry(EN))
                    .build();
            }
        };
        self.conflicts.clone_from(&conflicts);

        if !conflicts.is_empty() {
            let currency = match try_vault_currency(b) {
                Ok(currency) => currency,
                Err(refused) => {
                    return room(wire::RoomKind::Sheet, &self.key())
                        .title(&words::category_merge_budget_title(EN))
                        .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                        .build();
                }
            };
            let mut all_resolved = true;
            let mut blocks_out = vec![blocks::prose(&words::category_merge_explain(EN))];
            for conflict in &conflicts {
                let month = conflict.month.clone();
                let row_currency = &conflict.currency;
                let state_key = if row_currency == &currency {
                    month.clone()
                } else {
                    format!("{month}/{row_currency}")
                };
                let heading = month
                    .split_once('-')
                    .and_then(|(year, number)| {
                        number
                            .parse::<u32>()
                            .ok()
                            .filter(|n| (1..=12).contains(n))
                            .map(|n| format!("{} {year}", crate::kit::civil::month_name(EN, n)))
                    })
                    .unwrap_or_else(|| month.clone());
                let heading = if row_currency == &currency {
                    heading
                } else {
                    format!("{heading} ({row_currency})")
                };
                let source_amount = fmt_minor(conflict.source_amount_minor, row_currency);
                let destination_amount = fmt_minor(conflict.destination_amount_minor, row_currency);
                let combined = conflict
                    .source_amount_minor
                    .checked_add(conflict.destination_amount_minor)
                    .map(|minor| fmt_minor(minor, row_currency));
                let selected = self
                    .choices
                    .get(&state_key)
                    .map(String::as_str)
                    .unwrap_or("");
                if selected.is_empty()
                    || (selected == "combine" && combined.is_none())
                    || (selected == "combine"
                        && conflict.source_carry != conflict.destination_carry
                        && !self.carries.contains_key(&state_key))
                {
                    all_resolved = false;
                }
                let mut options = vec![
                    blocks::option(
                        "source",
                        &fill(
                            &words::category_merge_keep(EN),
                            &[
                                ("name", &possessive(&from_name)),
                                ("amount", &source_amount),
                            ],
                        ),
                        selected == "source",
                    ),
                    blocks::option(
                        "destination",
                        &fill(
                            &words::category_merge_keep(EN),
                            &[
                                ("name", &possessive(&into_name)),
                                ("amount", &destination_amount),
                            ],
                        ),
                        selected == "destination",
                    ),
                ];
                if let Some(combined) = combined.as_deref() {
                    options.push(blocks::option(
                        "combine",
                        &fill(&words::category_merge_combine(EN), &[("amount", combined)]),
                        selected == "combine",
                    ));
                }
                let mut group =
                    blocks::section(&mut b.sel, &format!("budget/{state_key}"), &heading)
                        .style(wire::RoomSectionStyle::Card)
                        .block(blocks::choice_block(blocks::choice(
                            &mut b.sel,
                            &format!("budget/{state_key}/choice"),
                            &fill(
                                &words::category_merge_budget_choice(EN),
                                &[("month", &heading)],
                            ),
                            wire::RoomChoiceStyle::Radio,
                            false,
                            options,
                            &format!("budget-choice:{state_key}"),
                        )));
                if selected == "combine" && conflict.source_carry != conflict.destination_carry {
                    let carry = self.carries.get(&state_key).copied();
                    let carry_options = vec![
                        blocks::option(
                            "off",
                            &words::category_merge_carry_off(EN),
                            carry == Some(false),
                        ),
                        blocks::option(
                            "on",
                            &words::category_merge_carry_on(EN),
                            carry == Some(true),
                        ),
                    ];
                    let (does, not) = if conflict.source_carry {
                        (&from_name, &into_name)
                    } else {
                        (&into_name, &from_name)
                    };
                    group = group.block(blocks::prose(&fill(
                        &words::category_merge_carry_sentence(EN),
                        &[("does", does), ("not", not)],
                    )));
                    group = group.block(blocks::choice_block(blocks::choice(
                        &mut b.sel,
                        &format!("budget/{state_key}/carry"),
                        &words::category_merge_carry_choice(EN),
                        wire::RoomChoiceStyle::Segmented,
                        false,
                        carry_options,
                        &format!("budget-carry:{state_key}"),
                    )));
                }
                blocks_out.push(group.into_block());
            }
            if all_resolved {
                blocks_out.push(blocks::confirm(
                    &mut b.sel,
                    Confirm {
                        class: wire::RoomConfirmClass::Outlined,
                        title: &title,
                        body: &body,
                        warning: &words::category_merge_undo_warning(EN),
                        confirm_label: &words::category_merge_button(EN),
                        confirm: Handler::Tag("merge:yes".to_owned()),
                        cancel_label: &shared::kit_cancel(EN),
                        cancel: Handler::Back,
                    },
                ));
            } else {
                let mut resolve = blocks::action(
                    &mut b.sel,
                    "merge/unresolved",
                    &words::category_merge_button(EN),
                    "",
                    Handler::Tag("merge:unresolved".to_owned()),
                );
                resolve.enabled = false;
                resolve.primary = true;
                blocks_out.push(blocks::action_stack(vec![resolve]));
                blocks_out.push(blocks::figure_block(wire::RoomFigure {
                    bare: true,
                    note: words::category_merge_unresolved_note(EN),
                    note_tone: wire::RoomTone::Alert as i32,
                    ..Default::default()
                }));
            }
            return room(wire::RoomKind::PushedPage, &self.key())
                .title(&fill(
                    &words::category_merge_budget_title(EN),
                    &[("from", &from_name), ("into", &into_name)],
                ))
                .back(&mut b.sel, &words::categories_title(EN))
                .ready(blocks_out)
                .build();
        }

        let confirm = blocks::confirm(
            &mut b.sel,
            Confirm {
                class: wire::RoomConfirmClass::Outlined,
                title: &title,
                body: &body,
                warning: &words::category_merge_undo_warning(EN),
                confirm_label: &words::menu_merge(EN),
                confirm: Handler::Tag("merge:yes".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
            },
        );
        room(wire::RoomKind::Sheet, &self.key())
            .title(&title)
            .ready(vec![confirm])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Input::Option(value) = input {
            if let Some(month) = tag.strip_prefix("budget-choice:") {
                if matches!(value.as_str(), "source" | "destination" | "combine") {
                    self.choices.insert(month.to_owned(), value.clone());
                }
                return Outcome::default();
            }
            if let Some(month) = tag.strip_prefix("budget-carry:") {
                if let Some(value) = match value.as_str() {
                    "off" => Some(false),
                    "on" => Some(true),
                    _ => None,
                } {
                    self.carries.insert(month.to_owned(), value);
                }
                return Outcome::default();
            }
        }
        if tag == "merge:yes" {
            let mut budget_choices = Vec::with_capacity(self.conflicts.len());
            let mut seen_months = BTreeSet::new();
            let mut dup_months = BTreeSet::new();
            for conflict in &self.conflicts {
                if !seen_months.insert(&conflict.month) {
                    dup_months.insert(&conflict.month);
                }
            }
            for conflict in &self.conflicts {
                let state_key = if self.choices.contains_key(&conflict.month) {
                    conflict.month.clone()
                } else {
                    format!("{}/{}", conflict.month, conflict.currency)
                };
                let Some(choice) = self.choices.get(&state_key) else {
                    return Outcome::refuse(&words::category_merge_unresolved(EN));
                };
                let mut item = serde_json::Map::new();
                item.insert("month".to_owned(), Value::String(conflict.month.clone()));
                if !dup_months.is_empty() || conflict.currency != "USD" {
                    item.insert(
                        "currency".to_owned(),
                        Value::String(conflict.currency.clone()),
                    );
                }
                item.insert("choice".to_owned(), Value::String(choice.clone()));
                if choice == "combine" && conflict.source_carry != conflict.destination_carry {
                    let Some(carry) = self.carries.get(&state_key) else {
                        return Outcome::refuse(&words::category_merge_unresolved(EN));
                    };
                    item.insert("carry".to_owned(), Value::Bool(*carry));
                }
                budget_choices.push(Value::Object(item));
            }
            let payload = if budget_choices.is_empty() {
                json!({ "from": self.from, "into": self.into })
            } else {
                json!({ "from": self.from, "into": self.into, "budget_choices": budget_choices })
            };
            return match e.door.act(&Act::new("concept.merge", payload)) {
                Ok(done) => Outcome {
                    nav: super::screen::Nav::Replace(CATEGORIES.to_owned()),
                    status: Some(super::screen::Status {
                        sentence: done.sentence,
                        undo: done.undo,
                        refused: false,
                        seq: 0,
                    }),
                    ..Outcome::default()
                },
                Err(refused) => Outcome::refuse(&refused.0),
            };
        }
        Outcome::default()
    }
}

/// The two pages of how payments are filed.
struct CategoriesRulesRoom;

fn menu_section(b: &mut Build<'_>, rows: Vec<wire::RoomBlock>) -> Vec<wire::RoomBlock> {
    vec![
        blocks::section(&mut b.sel, "section/pages", "")
            .blocks(rows)
            .into_block(),
    ]
}

fn menu_page(
    b: &mut Build<'_>,
    key: &str,
    title: &str,
    content: Vec<wire::RoomBlock>,
) -> wire::Room {
    room(wire::RoomKind::PushedPage, key)
        .title(title)
        .back(&mut b.sel, &words::title(EN))
        .ready(content)
        .build()
}

fn menu_row(
    sel: &mut Sel,
    id: &str,
    title: &str,
    meta: &str,
    icon: &str,
    handler: Handler,
) -> wire::RoomBlock {
    blocks::row(sel, id, title, handler)
        .meta(meta)
        .mark(blocks::glyph_mark(icon, "app.money"))
        .chevron()
        .into_block()
}

impl RoomScreen for CategoriesRulesRoom {
    fn key(&self) -> String {
        CATEGORIES_RULES.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let rows = vec![
            menu_row(
                &mut b.sel,
                "page/categories",
                &words::more_categories(EN),
                &words::more_categories_meta(EN),
                "Tag",
                Handler::Open(CATEGORIES.to_owned()),
            ),
            menu_row(
                &mut b.sel,
                "page/rules",
                &words::more_rules(EN),
                &words::more_rules_meta(EN),
                "Lines",
                Handler::Open(RULES.to_owned()),
            ),
        ];
        let content = menu_section(b, rows);
        menu_page(
            b,
            CATEGORIES_RULES,
            &words::more_categories_rules(EN),
            content,
        )
    }
}

struct ExportRoom;

impl RoomScreen for ExportRoom {
    fn key(&self) -> String {
        EXPORT.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let row = menu_row(
            &mut b.sel,
            "page/export",
            &words::more_export(EN),
            &words::more_export_meta(EN),
            "Upload",
            Handler::Tag("page:export".to_owned()),
        );
        let mut content = menu_section(b, vec![row]);
        content.push(blocks::footnote(&words::export_open_note(EN)));
        menu_page(b, EXPORT, &words::export_title(EN), content)
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag == "page:export" {
            return super::export::ask(
                "transaction.export_csv",
                json!({ "day": e.door.today() }),
                &shared::owner_reason_export(EN),
            );
        }
        Outcome::default()
    }
}
